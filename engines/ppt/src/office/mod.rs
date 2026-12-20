//! 借 PowerPoint、Keynote 读老格式和出页图。
#[cfg(feature = "samples")]
mod fake;
mod legacy;
mod local;
mod prepare;

#[cfg(all(test, feature = "samples", target_os = "macos"))]
pub(crate) use fake::pdf_with_text;
#[cfg(feature = "samples")]
pub use fake::{Fake, fake_pdf};
pub use local::Local;
pub use prepare::prepared;

use crate::{Document, Error, Limits, OldFormat, Open, Result};
use engine_core::{Cancel, office::App};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};

pub enum Source<'a> {
    Bytes(&'a [u8]),
    /// Keynote 的包目录。算摘要、导出分几次读它：会被改的先用 [`Held`] 存一份。
    Directory(&'a Path),
}

/// 包目录的一份快照，丢掉时删。用户可能正在存它，摘要和导出得是同一份内容，缓存才不会挂错。
pub struct Held(PathBuf);

impl Held {
    pub fn copy(from: &Path, limits: Limits, cancel: &Cancel) -> Result<Self> {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let held = Self(std::env::temp_dir().join(format!(
            "engine-ppt-held-{}-{nanos:x}-{}.key",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        )));
        let bad = |_| Error::Damaged("Keynote 包无法读取".into());
        let (mut count, mut total) = (0, 0u64);
        let mut dirs = vec![(from.to_path_buf(), held.0.clone())];
        while let Some((from, to)) = dirs.pop() {
            std::fs::create_dir(&to).map_err(bad)?;
            for entry in std::fs::read_dir(from).map_err(bad)? {
                cancel.check()?;
                let entry = entry.map_err(bad)?;
                count += 1;
                if count > limits.entries {
                    return Err(Error::TooLarge);
                }
                let ty = entry.file_type().map_err(bad)?;
                let target = to.join(entry.file_name());
                if ty.is_dir() {
                    dirs.push((entry.path(), target));
                } else if ty.is_file() {
                    let len = entry.metadata().map_err(bad)?.len();
                    total = total.checked_add(len).ok_or(Error::TooLarge)?;
                    if total > limits.total || len > limits.media {
                        return Err(Error::TooLarge);
                    }
                    std::fs::copy(entry.path(), target).map_err(bad)?;
                }
            }
        }
        Ok(held)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub trait Borrow {
    fn export(
        &self,
        app: App,
        source: Source<'_>,
        ext: &str,
        output: &str,
        cancel: &Cancel,
    ) -> Result<Vec<u8>>;
    fn cache_dir(&self) -> Option<PathBuf> {
        Some(std::env::temp_dir())
    }
}

static TOOL_BORROW: OnceLock<Box<dyn Borrow + Send + Sync>> = OnceLock::new();

pub(crate) fn tool_borrow() -> &'static dyn Borrow {
    TOOL_BORROW
        .get()
        .map_or(&Local as &dyn Borrow, |e| e.as_ref())
}

#[cfg(feature = "samples")]
pub fn use_for_tools(export: Box<dyn Borrow + Send + Sync>) -> bool {
    TOOL_BORROW.set(export).is_ok()
}

pub(crate) fn key_locked(name: &str) -> bool {
    name.rsplit('/')
        .next()
        .is_some_and(|n| n.ends_with(".iwph") || n.ends_with(".iwpv2"))
}

impl Source<'_> {
    pub fn fingerprint(&self, limits: Limits, cancel: &Cancel) -> Result<String> {
        let mut hash = Sha256::new();
        match self {
            Self::Bytes(bytes) => {
                if bytes.len() as u64 > limits.file {
                    return Err(Error::TooLarge);
                }
                hash.update(bytes);
            }
            Self::Directory(path) => {
                let bad = |_| Error::Damaged("Keynote 包无法读取".into());
                if !path.symlink_metadata().map_err(bad)?.is_dir() {
                    return Err(Error::NotPptx);
                }
                let mut dirs = vec![path.to_path_buf()];
                let mut files = vec![];
                let mut count = 0;
                while let Some(dir) = dirs.pop() {
                    cancel.check()?;
                    for entry in std::fs::read_dir(dir).map_err(bad)? {
                        let entry = entry.map_err(bad)?;
                        count += 1;
                        if count > limits.entries {
                            return Err(Error::TooLarge);
                        }
                        let ty = entry.file_type().map_err(bad)?;
                        if ty.is_dir() {
                            dirs.push(entry.path());
                        } else if ty.is_file() {
                            files.push(entry.path());
                        }
                    }
                }
                files.sort();
                let mut recognized = false;
                let mut total = 0u64;
                for file in files {
                    cancel.check()?;
                    let rel = file
                        .strip_prefix(path)
                        .map_err(|_| Error::NotPptx)?
                        .to_string_lossy();
                    if key_locked(&rel) {
                        return Err(Error::Locked);
                    }
                    recognized |= rel.starts_with("Index/")
                        || matches!(rel.as_ref(), "Index.zip" | "index.apxl" | "index.apxl.gz");
                    let len = file.metadata().map_err(bad)?.len();
                    total = total.checked_add(len).ok_or(Error::TooLarge)?;
                    if total > limits.total || len > limits.media {
                        return Err(Error::TooLarge);
                    }
                    hash.update((rel.len() as u64).to_le_bytes());
                    hash.update(rel.as_bytes());
                    hash.update(len.to_le_bytes());
                    hash.update(std::fs::read(&file).map_err(bad)?);
                }
                if !recognized {
                    return Err(Error::NotPptx);
                }
            }
        }
        Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
    }
}

pub fn open(
    source: Source<'_>,
    options: &Open,
    export: &dyn Borrow,
    cancel: &Cancel,
) -> Result<(Document, Option<Vec<u8>>)> {
    let kind = match &source {
        Source::Bytes(bytes) => match Document::open(*bytes, options) {
            Ok(doc) => return Ok((doc, None)),
            Err(Error::OldFormat(kind)) => kind,
            Err(e) => return Err(e),
        },
        Source::Directory(_) => OldFormat::Keynote,
    };
    let hash = source.fingerprint(options.limits, cancel)?;
    let (app, ext) = match kind {
        OldFormat::Ppt => {
            if let Source::Bytes(bytes) = &source
                && legacy::ppt_locked(bytes)?
            {
                return Err(Error::Locked);
            }
            (App::PowerPoint, "ppt")
        }
        OldFormat::Keynote => (App::Keynote, "key"),
    };
    let valid = |b: &[u8]| match Document::open(b, options) {
        Ok(doc) if doc.format() == crate::Format::Pptx => Ok(()),
        Err(Error::Cancelled) => Err(Error::Cancelled),
        _ => Err(Error::Office(engine_core::office::Error::Script(format!(
            "{} 导出的 .pptx 无法读取",
            app.label()
        )))),
    };
    let (bytes, cached) = cached_export(export, app, source, ext, "pptx", &hash, valid, cancel)?;
    let mut doc = Document::open(bytes.as_slice(), options)?;
    doc.converted(kind, hash, cached);
    Ok((doc, Some(bytes)))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn cached_export(
    export: &dyn Borrow,
    app: App,
    source: Source<'_>,
    ext: &str,
    output: &str,
    hash: &str,
    valid: impl Fn(&[u8]) -> Result<()>,
    cancel: &Cancel,
) -> Result<(Vec<u8>, bool)> {
    cancel.check()?;
    let path = export
        .cache_dir()
        .map(|dir| dir.join(format!("engine-ppt-{}-{hash}.{output}", app.bundle_id())));
    if let Some(path) = &path
        && let Ok(bytes) = std::fs::read(path)
        && valid(&bytes).is_ok()
    {
        if let Ok(f) = std::fs::File::options().write(true).open(path) {
            let _ = f.set_modified(std::time::SystemTime::now());
        }
        return Ok((bytes, true));
    }
    cancel.check()?;
    let bytes = export.export(app, source, ext, output, cancel)?;
    cancel.check()?;
    valid(&bytes)?;
    if let Some(path) = path {
        let tmp = path.with_extension(format!(
            "{}.{}.{}.tmp",
            output,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        if std::fs::write(&tmp, &bytes).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
        let _ = std::fs::remove_file(&tmp);
    }
    Ok((bytes, false))
}

#[cfg(all(test, feature = "samples"))]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    /// 存过快照以后用户再改包目录，摘要还是原来那份的；用完删掉。
    #[test]
    fn held_directory_does_not_follow_later_saves() {
        let dir = std::env::temp_dir().join(format!("engine-ppt-hold-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Index")).unwrap();
        std::fs::write(dir.join("Index/Document.iwa"), b"a").unwrap();
        let cancel = Cancel::new();
        let hash = |path: &Path| {
            Source::Directory(path)
                .fingerprint(Limits::default(), &cancel)
                .unwrap()
        };
        let first = hash(&dir);
        let held = Held::copy(&dir, Limits::default(), &cancel).unwrap();
        std::fs::write(dir.join("Index/Document.iwa"), b"b").unwrap();
        assert_eq!(hash(held.path()), first);
        assert_ne!(hash(&dir), first);
        let path = held.path().to_owned();
        drop(held);
        assert!(!path.exists() && dir.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pdf_cache_is_checked_and_keyed_by_source() {
        let dir = std::env::temp_dir().join(format!("engine-ppt-pdf-cache-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = Fake {
            pdf: Some(fake_pdf(1)),
            cache: Some(dir.clone()),
            ..Default::default()
        };
        let cancel = Cancel::new();
        let valid = |b: &[u8]| {
            if b.starts_with(b"%PDF") {
                Ok(())
            } else {
                Err(Error::PageMismatch)
            }
        };
        let export = |hash: &str| {
            cached_export(
                &fake,
                App::PowerPoint,
                Source::Bytes(b"x"),
                "pptx",
                "pdf",
                hash,
                valid,
                &cancel,
            )
            .unwrap()
        };
        assert!(!export("one").1);
        assert!(export("one").1);
        assert_eq!(fake.calls.load(Ordering::SeqCst), 1);
        assert!(!export("two").1);
        let path = dir.join("engine-ppt-com.microsoft.Powerpoint-one.pdf");
        std::fs::write(&path, b"broken").unwrap();
        assert!(!export("one").1);
        assert_eq!(fake.calls.load(Ordering::SeqCst), 3);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
