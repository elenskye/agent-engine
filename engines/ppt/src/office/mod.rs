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
        for attempt in 0..2 {
            let before = match snapshot_entries(from, limits, cancel) {
                Ok(entries) => entries,
                Err(Error::Damaged(_)) if attempt == 0 => continue,
                Err(e) => return Err(e),
            };
            std::fs::create_dir(&held.0).map_err(bad)?;
            let copied = before.iter().try_for_each(|entry| -> Result<()> {
                cancel.check()?;
                let source = from.join(&entry.path);
                let target = held.0.join(&entry.path);
                let kind = std::fs::symlink_metadata(&source).map_err(bad)?.file_type();
                if entry.directory && kind.is_dir() {
                    std::fs::create_dir(&target).map_err(bad)?;
                } else if !entry.directory && kind.is_file() {
                    std::fs::copy(source, target).map_err(bad)?;
                } else {
                    return Err(Error::Damaged("Keynote 文稿正在保存，请稍后再试".into()));
                }
                Ok(())
            });
            cancel.check()?;
            let after = snapshot_entries(from, limits, cancel);
            if copied.is_ok() && after.as_ref().is_ok_and(|entries| *entries == before) {
                return Ok(held);
            }
            match after {
                Err(Error::TooLarge) => return Err(Error::TooLarge),
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                _ => {}
            }
            if attempt == 0 {
                std::fs::remove_dir_all(&held.0).map_err(bad)?;
            }
        }
        Err(Error::Damaged("Keynote 文稿正在保存，请稍后再试".into()))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

#[derive(PartialEq, Eq)]
struct SnapshotEntry {
    path: PathBuf,
    directory: bool,
    size: u64,
    modified: std::time::SystemTime,
}

/// 复制前后取同一份清单：相对路径、类型、大小和修改时间。
fn snapshot_entries(from: &Path, limits: Limits, cancel: &Cancel) -> Result<Vec<SnapshotEntry>> {
    let bad = |_| Error::Damaged("Keynote 包无法读取".into());
    if !from.symlink_metadata().map_err(bad)?.is_dir() {
        return Err(Error::NotPptx);
    }
    let mut dirs = vec![from.to_path_buf()];
    let mut entries = Vec::new();
    let (mut count, mut total) = (0, 0u64);
    while let Some(dir) = dirs.pop() {
        cancel.check()?;
        for entry in std::fs::read_dir(dir).map_err(bad)? {
            cancel.check()?;
            let entry = entry.map_err(bad)?;
            count += 1;
            if count > limits.entries {
                return Err(Error::TooLarge);
            }
            let meta = entry.path().symlink_metadata().map_err(bad)?;
            if meta.is_dir() {
                dirs.push(entry.path());
            } else if meta.is_file() {
                total = total.checked_add(meta.len()).ok_or(Error::TooLarge)?;
                if total > limits.total || meta.len() > limits.media {
                    return Err(Error::TooLarge);
                }
            } else {
                continue;
            }
            entries.push(SnapshotEntry {
                path: entry
                    .path()
                    .strip_prefix(from)
                    .map_err(|_| Error::NotPptx)?
                    .to_path_buf(),
                directory: meta.is_dir(),
                size: meta.len(),
                modified: meta.modified().map_err(bad)?,
            });
        }
    }
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(entries)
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
    fn export_within(
        &self,
        app: App,
        source: Source<'_>,
        ext: &str,
        output: &str,
        max: u64,
        cancel: &Cancel,
    ) -> Result<Vec<u8>> {
        let bytes = self.export(app, source, ext, output, cancel)?;
        if bytes.len() as u64 > max {
            return Err(Error::TooLarge);
        }
        Ok(bytes)
    }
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
        Err(Error::TooLarge) => Err(Error::TooLarge),
        _ => Err(Error::Office(engine_core::office::Error::Script(format!(
            "{} 导出的 .pptx 无法读取",
            app.label()
        )))),
    };
    let (bytes, cached) = cached_export(
        export,
        app,
        source,
        ext,
        "pptx",
        &hash,
        options.limits.file,
        valid,
        cancel,
    )?;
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
    max: u64,
    valid: impl Fn(&[u8]) -> Result<()>,
    cancel: &Cancel,
) -> Result<(Vec<u8>, bool)> {
    cancel.check()?;
    let path = export
        .cache_dir()
        .map(|dir| dir.join(format!("engine-ppt-{}-{hash}.{output}", app.bundle_id())));
    if let Some(path) = &path {
        match engine_core::office::read_within(path, max) {
            Ok(bytes) => match valid(&bytes) {
                Ok(()) => {
                    if let Ok(f) = std::fs::File::options().write(true).open(path) {
                        let _ = f.set_modified(std::time::SystemTime::now());
                    }
                    return Ok((bytes, true));
                }
                Err(Error::TooLarge) => return Err(Error::TooLarge),
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(_) => {}
            },
            Err(e) if e.kind() == std::io::ErrorKind::FileTooLarge => return Err(Error::TooLarge),
            Err(_) => {}
        }
    }
    cancel.check()?;
    let bytes = export.export_within(app, source, ext, output, max, cancel)?;
    cancel.check()?;
    if bytes.len() as u64 > max {
        return Err(Error::TooLarge);
    }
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
    fn held_directory_rejects_continuous_saves() {
        let dir =
            std::env::temp_dir().join(format!("engine-ppt-hold-changing-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Index")).unwrap();
        let changing = dir.join("Index/Document.iwa");
        std::fs::write(&changing, b"start").unwrap();
        for i in 0..500 {
            std::fs::write(dir.join("Index").join(format!("{i}.iwa")), b"x").unwrap();
        }
        let stop = std::sync::atomic::AtomicBool::new(false);
        let result = std::thread::scope(|scope| {
            let writer = scope.spawn(|| {
                let mut i = 0u64;
                while !stop.load(Ordering::Relaxed) {
                    i += 1;
                    std::fs::write(&changing, i.to_le_bytes()).unwrap();
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            });
            let result = Held::copy(&dir, Limits::default(), &Cancel::new());
            stop.store(true, Ordering::Relaxed);
            writer.join().unwrap();
            result
        });
        std::fs::remove_dir_all(dir).unwrap();
        assert!(matches!(result, Err(Error::Damaged(_))));
    }

    #[test]
    fn oversized_cache_is_rejected_before_validation() {
        let dir =
            std::env::temp_dir().join(format!("engine-ppt-cache-limit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("engine-ppt-com.microsoft.Powerpoint-over.pdf");
        std::fs::File::create(&path)
            .unwrap()
            .set_len(1 << 30)
            .unwrap();
        let fake = Fake {
            cache: Some(dir.clone()),
            ..Default::default()
        };
        let result = cached_export(
            &fake,
            App::PowerPoint,
            Source::Bytes(b"x"),
            "pptx",
            "pdf",
            "over",
            16,
            |_| panic!("超限文件不应交给校验"),
            &Cancel::new(),
        );
        std::fs::remove_dir_all(dir).unwrap();
        assert!(matches!(result, Err(Error::TooLarge)));
        assert_eq!(fake.calls.load(Ordering::SeqCst), 0);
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
                Limits::default().file,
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
