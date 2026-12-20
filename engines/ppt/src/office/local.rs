use super::{Borrow, Source};
use crate::{Error, Result};
use engine_core::{
    Cancel,
    office::{App, Error as OfficeError, Slot},
};
use std::time::Duration;

pub struct Local;

impl Borrow for Local {
    fn export(
        &self,
        app: App,
        source: Source<'_>,
        ext: &str,
        output: &str,
        cancel: &Cancel,
    ) -> Result<Vec<u8>> {
        self.export_within(
            app,
            source,
            ext,
            output,
            crate::Limits::default().file,
            cancel,
        )
    }

    fn export_within(
        &self,
        app: App,
        source: Source<'_>,
        ext: &str,
        output: &str,
        max: u64,
        cancel: &Cancel,
    ) -> Result<Vec<u8>> {
        let convert = |e| match e {
            OfficeError::Unsupported | OfficeError::NotInstalled(_) => Error::NoOffice(app),
            OfficeError::Cancelled => Error::Cancelled,
            e => Error::Office(e),
        };
        let mut slot = Slot::take(app, cancel).map_err(convert)?;
        let path = match source {
            Source::Bytes(bytes) => slot.put(ext, bytes),
            Source::Directory(path) => slot.put_dir(ext, path),
        }
        .map_err(convert)?;
        let out = slot.reserve_empty(output).map_err(convert)?;
        slot.open(&path).map_err(convert)?;
        if app == App::PowerPoint && output == "pptx" {
            slot.renamed(&out);
        }
        let save = match (app, output) {
            (App::PowerPoint, "pdf") => {
                "save presentation n in (POSIX file (item 2 of argv)) as save as PDF"
            }
            (App::PowerPoint, "pptx") => {
                "save presentation n in (POSIX file (item 2 of argv)) as save as Open XML presentation"
            }
            (App::Keynote, "pdf") => {
                "export document n to (POSIX file (item 2 of argv)) as PDF with properties {skipped slides:true}"
            }
            (App::Keynote, "pptx") => {
                "export document n to (POSIX file (item 2 of argv)) as Microsoft PowerPoint"
            }
            _ => return Err(Error::BadArgs),
        };
        let doc = if app == App::PowerPoint {
            "presentation"
        } else {
            "document"
        };
        let id = app.bundle_id();
        let wait = format!(
            "on run argv\nset deadline to (current date) + 60\ntell application id \"{id}\"\nwith timeout of 60 seconds\nrepeat until (current date) > deadline\nif exists {doc} (item 1 of argv) then return \"ok\"\ndelay 0.2\nend repeat\nreturn \"missing\"\nend timeout\nend tell\nend run"
        );
        let name = Slot::name(&path);
        if slot
            .script(&wait, &[&name], Duration::from_secs(61))
            .map_err(convert)?
            != "ok"
        {
            return Err(Error::Office(OfficeError::Stuck(app)));
        }
        // 一律按名字取：先按序号认、再按序号存，中间有文稿关掉，序号就会落到用户的文稿上。
        let script = format!(
            "on run argv\nset n to item 1 of argv\ntell application id \"{id}\"\nwith timeout of 110 seconds\nif not (exists {doc} n) then return \"missing\"\n{save}\nreturn \"ok\"\nend timeout\nend tell\nend run"
        );
        let result = slot
            .script(
                &script,
                &[&name, &out.to_string_lossy()],
                Duration::from_secs(120),
            )
            .map_err(convert)?;
        if result != "ok" {
            return Err(Error::Office(OfficeError::Script(format!(
                "{} 找不到副本",
                app.label()
            ))));
        }
        engine_core::office::read_within(&out, max).map_err(|e| {
            if e.kind() == std::io::ErrorKind::FileTooLarge {
                Error::TooLarge
            } else {
                Error::Office(OfficeError::Io(e.kind().to_string()))
            }
        })
    }
}
