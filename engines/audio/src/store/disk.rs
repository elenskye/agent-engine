use super::*;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::{
    fs::{File, OpenOptions, TryLockError},
    io::Write,
    time::Instant,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Point {
    Mkdir,
    LockFile,
    Touch,
    Counter,
    CounterTruncate,
    Write(&'static str),
    Rename(&'static str),
    Sync(&'static str),
    Append,
    #[cfg(feature = "cloud")]
    Paid,
    #[cfg(feature = "cloud")]
    Begin,
    #[cfg(feature = "cloud")]
    Settle,
    #[cfg(feature = "cloud")]
    Send,
    #[cfg(feature = "cloud")]
    Answered,
    #[cfg(feature = "cloud")]
    Finish,
    #[cfg(feature = "cloud")]
    Settled,
    #[cfg(feature = "cloud")]
    Task,
    #[cfg(feature = "cloud")]
    Billed,
    #[cfg(feature = "cloud")]
    Upload,
    Truncate,
    Remove,
    RemoveMoved,
    RemoveTracks,
}

pub(super) fn entries(dir: &Path) -> Result<Vec<PathBuf>, Error> {
    let read = match fs::read_dir(dir) {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e.into()),
    };
    let mut paths = Vec::new();
    for entry in read {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            paths.push(entry.path());
        }
    }
    Ok(paths)
}
pub(super) fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>, Error> {
    match fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes).ok()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
pub(super) fn sync_dir(path: &Path) -> Result<(), Error> {
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}
pub(super) fn private_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    options.mode(0o600);
    options
}
pub(super) fn lock(file: &File, shared: bool, wait: Duration) -> Result<(), Error> {
    let start = Instant::now();
    loop {
        match if shared {
            file.try_lock_shared()
        } else {
            file.try_lock()
        } {
            Ok(()) => return Ok(()),
            Err(TryLockError::WouldBlock) if start.elapsed() < wait => {
                std::thread::sleep(Duration::from_millis(10))
            }
            Err(TryLockError::WouldBlock) => return Err(Error::Busy),
            Err(TryLockError::Error(e)) => return Err(e.into()),
        }
    }
}
impl Store {
    pub(super) fn mkdir(&self, path: &Path) -> Result<(), Error> {
        if path.is_dir() {
            return Ok(());
        }
        self.point(Point::Mkdir)?;
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        builder.mode(0o700);
        builder.create(path)?;
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            sync_dir(parent)?;
        }
        Ok(())
    }
    pub(super) fn open_lock(&self, path: &Path) -> Result<File, Error> {
        // std 的 Unix OpenOptions 默认 O_CLOEXEC（std/src/sys/fs/unix.rs, get_creation_mode/open）。
        if !path.exists() {
            self.point(Point::LockFile)?;
        }
        let file = private_options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        sync_dir(path.parent().expect("lock parent"))?;
        Ok(file)
    }
    pub(super) fn atomic_json(
        &self,
        path: &Path,
        value: &impl Serialize,
        name: &'static str,
    ) -> Result<(), Error> {
        let bytes =
            serde_json::to_vec(value).map_err(|_| Error::Internal("无法保存逐字稿".into()))?;
        let tmp = path.with_extension("tmp");
        self.point(Point::Write(name))?;
        let mut file = private_options()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        self.point(Point::Rename(name))?;
        fs::rename(&tmp, path)?;
        self.point(Point::Sync(name))?;
        sync_dir(path.parent().expect("JSON parent"))
    }
    pub(super) fn remove_version(&self, path: &Path) -> Result<(), Error> {
        self.point(Point::Remove)?;
        // 先从可见版本中移走，再删除；强杀留下的目录不会被读成稿件。
        let removed = path.with_extension("removed");
        if removed.try_exists()? {
            fs::remove_dir_all(&removed)?;
        }
        fs::rename(path, &removed)?;
        sync_dir(path.parent().expect("version parent"))?;
        self.point(Point::RemoveMoved)?;
        fs::remove_dir_all(removed)?;
        sync_dir(path.parent().expect("version parent"))
    }
}
