//! 磁盘上的共用目录（1.2.0，`docs/decisions/0012`）：缓存和站点间隔跨调用、跨进程有效。
//!
//! - 目录：`<底>/engine-web/`；底是 `ENGINE_CACHE_DIR`，否则 Mac 上 `~/Library/Caches`、别的平台 `$XDG_CACHE_HOME` 或 `~/.cache`。
//! - 一把锁（目录里的 `lock`，`File::lock`）：读拿共享的、写拿独占的；只在读写索引、挪文件时拿。
//!   拿不到最多等 2 秒，等不到交 `None`，调用方当这次没有缓存。
//! - 文件都先写临时文件再改名；目录 700、文件 600。出了错都不报，当没有。

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// 拿锁最多等多久。
const LOCK_WAIT: Duration = Duration::from_secs(2);

/// 共用目录的默认位置：`<底>/engine-web`。找不到家目录交 `None`。
pub fn cache_dir() -> Option<PathBuf> {
    base().map(|b| b.join("engine-web"))
}

fn base() -> Option<PathBuf> {
    let env = |k: &str| {
        std::env::var_os(k)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    if let Some(dir) = env("ENGINE_CACHE_DIR") {
        return Some(dir);
    }
    if cfg!(target_os = "macos") {
        return env("HOME").map(|h| h.join("Library/Caches"));
    }
    env("XDG_CACHE_HOME").or_else(|| env("HOME").map(|h| h.join(".cache")))
}

/// 一个共用目录。
#[derive(Debug, Clone)]
pub(crate) struct Dir {
    pub path: PathBuf,
}

/// 拿着的锁；丢掉就放开（文件关上时系统放锁）。
pub(crate) struct Guard {
    _file: File,
}

impl Dir {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    /// 拿锁：`shared` 是读锁。最多等 2 秒；`stop` 返回 true 时也不等了。拿不到交 `None`。
    pub fn lock(&self, shared: bool, stop: &dyn Fn() -> bool) -> Option<Guard> {
        self.make(&self.path).ok()?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.path.join("lock"))
            .ok()?;
        let start = Instant::now();
        loop {
            let got = if shared {
                file.try_lock_shared()
            } else {
                file.try_lock()
            };
            match got {
                Ok(()) => return Some(Guard { _file: file }),
                Err(TryLockError::WouldBlock) => {}
                Err(TryLockError::Error(_)) => return None,
            }
            if start.elapsed() >= LOCK_WAIT || stop() {
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// 建目录（700）。
    pub fn make(&self, path: &Path) -> io::Result<()> {
        if path.is_dir() {
            return Ok(());
        }
        let mut b = fs::DirBuilder::new();
        b.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            b.mode(0o700);
        }
        b.create(path)
    }

    /// 写一份临时文件（600），交回它的路径；`sub` 是放在哪个子目录。改名由调用方在锁里做。
    pub fn write_temp(&self, sub: &str, bytes: &[u8]) -> io::Result<PathBuf> {
        let dir = self.path.join(sub);
        self.make(&dir)?;
        let path = dir.join(format!("{}.tmp", unique()));
        let mut o = OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let mut f = o.open(&path)?;
        let done = f.write_all(bytes).and_then(|()| f.flush());
        if let Err(e) = done {
            let _ = fs::remove_file(&path);
            return Err(e);
        }
        Ok(path)
    }

    /// 整份换掉一个文件（写临时文件再改名）。
    pub fn replace(&self, rel: &str, bytes: &[u8]) -> io::Result<()> {
        let to = self.path.join(rel);
        let sub = Path::new(rel)
            .parent()
            .and_then(Path::to_str)
            .unwrap_or("")
            .to_string();
        let tmp = self.write_temp(&sub, bytes)?;
        fs::rename(&tmp, &to).inspect_err(|_| {
            let _ = fs::remove_file(&tmp);
        })
    }

    /// 读一个文件；没有、读不了交 `None`。
    pub fn read(&self, rel: &str) -> Option<Vec<u8>> {
        fs::read(self.path.join(rel)).ok()
    }

    /// 删掉 `sub` 里一个多小时前留下的临时文件（写到一半的进程被杀了）。
    pub fn sweep_temps(&self, sub: &str) {
        let Ok(list) = fs::read_dir(self.path.join(sub)) else {
            return;
        };
        for e in list.flatten() {
            let name = e.file_name();
            let old = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|d| d > Duration::from_secs(3600));
            if name.to_string_lossy().ends_with(".tmp") && old {
                let _ = fs::remove_file(e.path());
            }
        }
    }
}

/// 现在的 Unix 毫秒（几个进程都认的墙上时间）。
pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 不会撞的名字：进程号、纳秒、计数。
fn unique() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    format!(
        "{}-{nanos}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_exclusive_lock_keeps_others_out_until_dropped() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = Dir::new(tmp.path().join("engine-web"));
        let held = dir.lock(false, &|| false).unwrap();
        // 别的「进程」（另开一份文件）拿不到，等到 stop 就放弃
        assert!(dir.lock(true, &|| true).is_none());
        drop(held);
        let a = dir.lock(true, &|| false).unwrap();
        let b = dir.lock(true, &|| false).unwrap();
        assert!(dir.lock(false, &|| true).is_none(), "有人读着就不能写");
        drop((a, b));
        assert!(dir.lock(false, &|| false).is_some());
    }

    #[test]
    fn files_are_swapped_whole_and_private() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = Dir::new(tmp.path().join("w"));
        dir.replace("a/x.json", b"one").unwrap();
        dir.replace("a/x.json", b"two").unwrap();
        assert_eq!(dir.read("a/x.json").unwrap(), b"two");
        let left: Vec<_> = fs::read_dir(tmp.path().join("w/a")).unwrap().collect();
        assert_eq!(left.len(), 1, "临时文件改名后不留");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&tmp.path().join("w/a/x.json")), 0o600);
            assert_eq!(mode(&tmp.path().join("w")), 0o700);
        }
    }
}
