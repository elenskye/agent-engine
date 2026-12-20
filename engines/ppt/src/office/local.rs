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
        let (docs, save) = match (app, output) {
            (App::PowerPoint, "pdf") => (
                "presentations",
                "save presentation i in (POSIX file (item 2 of argv)) as save as PDF",
            ),
            (App::PowerPoint, "pptx") => (
                "presentations",
                "save presentation i in (POSIX file (item 2 of argv)) as save as Open XML presentation",
            ),
            (App::Keynote, "pdf") => (
                "documents",
                "export document i to (POSIX file (item 2 of argv)) as PDF with properties {skipped slides:true}",
            ),
            (App::Keynote, "pptx") => (
                "documents",
                "export document i to (POSIX file (item 2 of argv)) as Microsoft PowerPoint",
            ),
            _ => return Err(Error::BadArgs),
        };
        let doc = if app == App::PowerPoint {
            "presentation"
        } else {
            "document"
        };
        let id = app.bundle_id();
        let wait = format!(
            "on run argv\nset deadline to (current date) + 60\ntell application id \"{id}\"\nwith timeout of 60 seconds\nrepeat until (current date) > deadline\nrepeat with i from 1 to count of {docs}\nif name of {doc} i is (item 1 of argv) then return \"ok\"\nend repeat\ndelay 0.2\nend repeat\nreturn \"missing\"\nend timeout\nend tell\nend run"
        );
        let name = Slot::name(&path);
        if slot
            .script(&wait, &[&name], Duration::from_secs(61))
            .map_err(convert)?
            != "ok"
        {
            return Err(Error::Office(OfficeError::Stuck(app)));
        }
        let script = format!(
            "on run argv\ntell application id \"{id}\"\nwith timeout of 110 seconds\nrepeat with i from 1 to count of {docs}\nif name of {doc} i is (item 1 of argv) then\n{save}\nreturn \"ok\"\nend if\nend repeat\nreturn \"missing\"\nend timeout\nend tell\nend run"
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
        slot.read(&out).map_err(convert)
    }
}
