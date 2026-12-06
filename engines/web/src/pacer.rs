//! 同一站点两次请求的间隔（[`HostPacer`]）：App 持有一份，几次抓取共用。
//!
//! 两种存法（1.2.0，`docs/decisions/0012`）：内存里的（`new`，Pith 隔 1.5 s）；磁盘上的（`on_disk`、`shared`，
//! 几次调用、几个进程共用，`engine` 命令隔 1 s）。磁盘上的拿不到锁时退回内存里的，只管这一个进程。

use crate::Error;
use crate::store::{Dir, now_ms};
use engine_core::Cancel;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const FILE: &str = "pacer.json";
const VERSION: u32 = 1;

/// 同一站点两次请求之间至少隔多久。要不要用由 App 定。
pub struct HostPacer {
    gap: Duration,
    next: Mutex<HashMap<String, Instant>>,
    disk: Option<Dir>,
}

#[derive(Serialize, Deserialize)]
struct Times {
    version: u32,
    /// 主机 → 下一次最早能请求的时间（Unix 毫秒）。
    hosts: BTreeMap<String, u64>,
}

impl HostPacer {
    /// 内存里的：只管这一个进程。
    pub fn new(gap: Duration) -> Self {
        Self {
            gap,
            next: Mutex::new(HashMap::new()),
            disk: None,
        }
    }

    /// 记在磁盘目录 `dir` 里的（1.2.0）：几次调用、几个进程共用。
    pub fn on_disk(dir: impl Into<PathBuf>, gap: Duration) -> Self {
        Self {
            disk: Some(Dir::new(dir.into())),
            ..Self::new(gap)
        }
    }

    /// 记在默认目录（[`crate::cache_dir`]）里的；找不到家目录交 `None`。
    pub fn shared(gap: Duration) -> Option<Self> {
        crate::cache_dir().map(|d| Self::on_disk(d, gap))
    }

    /// 等到可以请求这个站点为止；等的时候每 50 ms 查一次取消。
    pub fn wait(&self, host: &str, cancel: &Cancel) -> Result<(), Error> {
        let until = self
            .disk
            .as_ref()
            .and_then(|d| self.reserve_on_disk(d, host, cancel))
            .unwrap_or_else(|| self.reserve(host));
        while Instant::now() < until {
            cancel.check().map_err(|_| Error::Cancelled)?;
            std::thread::sleep(
                Duration::from_millis(50).min(until.saturating_duration_since(Instant::now())),
            );
        }
        Ok(())
    }

    /// 内存里排一个位置：交回什么时候能请求。
    fn reserve(&self, host: &str) -> Instant {
        let mut next = self.next.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let at = next.get(host).copied().filter(|t| *t > now).unwrap_or(now);
        next.insert(
            host.to_string(),
            at.checked_add(self.gap).unwrap_or_else(|| later(self.gap)),
        );
        at
    }

    /// 磁盘上排一个位置（独占锁里读、改、写回）；拿不到锁交 `None`。
    fn reserve_on_disk(&self, dir: &Dir, host: &str, cancel: &Cancel) -> Option<Instant> {
        let _guard = dir.lock(false, &|| cancel.is_cancelled())?;
        let mut times = dir
            .read(FILE)
            .and_then(|b| serde_json::from_slice::<Times>(&b).ok())
            .filter(|t| t.version == VERSION)
            .unwrap_or(Times {
                version: VERSION,
                hosts: BTreeMap::new(),
            });
        let now = now_ms();
        let gap = u64::try_from(self.gap.as_millis()).unwrap_or(u64::MAX);
        let at = slot(times.hosts.get(host).copied(), now, gap);
        // 过去了的不留；比「现在 + 间隔」还晚的是坏值（时钟往回调过、文件写坏了）也不留
        times
            .hosts
            .retain(|_, t| *t > now && *t <= now.saturating_add(gap));
        times.hosts.insert(host.to_string(), at.saturating_add(gap));
        let json = serde_json::to_vec(&times).ok()?;
        dir.replace(FILE, &json).ok()?;
        // at 不会比「现在 + 间隔」晚：最多等一个间隔
        Some(later(Duration::from_millis(
            at.saturating_sub(now).min(gap),
        )))
    }
}

/// 现在起过 `d` 的时刻；大得加不上时（间隔给得离谱）封在一年以后，不 panic。
fn later(d: Duration) -> Instant {
    let now = Instant::now();
    now.checked_add(d)
        .or_else(|| now.checked_add(Duration::from_secs(365 * 24 * 3600)))
        .unwrap_or(now)
}

/// 这一次什么时候能请求（Unix 毫秒）：记的时间在「现在」和「现在 + 间隔」之间才照它，过去了的照现在；
/// 比「现在 + 间隔」还晚的是坏值（系统时钟往回调过，或文件写坏了），丢掉、照现在。
fn slot(recorded: Option<u64>, now: u64, gap: u64) -> u64 {
    match recorded {
        Some(t) if t > now && t <= now.saturating_add(gap) => t,
        _ => now,
    }
}

impl std::fmt::Debug for HostPacer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostPacer")
            .field("gap", &self.gap)
            .field("dir", &self.disk.as_ref().map(|d| &d.path))
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pacer_spaces_requests_to_the_same_site() {
        let pacer = HostPacer::new(Duration::from_millis(120));
        let cancel = Cancel::new();
        let start = Instant::now();
        pacer.wait("example.com", &cancel).unwrap();
        pacer.wait("other.example", &cancel).unwrap();
        assert!(start.elapsed() < Duration::from_millis(60), "不同站点不等");
        pacer.wait("example.com", &cancel).unwrap();
        assert!(start.elapsed() >= Duration::from_millis(110));
        cancel.cancel();
        assert_eq!(
            pacer.wait("example.com", &cancel).unwrap_err(),
            Error::Cancelled
        );
    }

    #[test]
    fn pacers_on_the_same_dir_space_each_other() {
        let tmp = tempfile::tempdir().unwrap();
        // 两份指同一个目录：当两个进程
        let a = HostPacer::on_disk(tmp.path(), Duration::from_millis(150));
        let b = HostPacer::on_disk(tmp.path(), Duration::from_millis(150));
        let cancel = Cancel::new();
        let start = Instant::now();
        a.wait("example.com", &cancel).unwrap();
        b.wait("other.example", &cancel).unwrap();
        assert!(start.elapsed() < Duration::from_millis(100), "别的网站不等");
        b.wait("example.com", &cancel).unwrap();
        assert!(
            start.elapsed() >= Duration::from_millis(140),
            "另一份也照着等"
        );
        let times: Times =
            serde_json::from_slice(&std::fs::read(tmp.path().join(FILE)).unwrap()).unwrap();
        assert!(times.hosts.contains_key("example.com"));
    }

    #[test]
    fn slots_never_lie_further_than_one_gap_ahead() {
        assert_eq!(slot(None, 1_000, 100), 1_000);
        assert_eq!(slot(Some(500), 1_000, 100), 1_000, "过去了的");
        assert_eq!(slot(Some(1_060), 1_000, 100), 1_060, "照记的等");
        assert_eq!(slot(Some(1_100), 1_000, 100), 1_100);
        assert_eq!(slot(Some(1_101), 1_000, 100), 1_000, "时钟往回调过");
        assert_eq!(slot(Some(u64::MAX), u64::MAX - 10, 100), u64::MAX, "不溢出");
        assert_eq!(slot(Some(u64::MAX), 1_000, u64::MAX), u64::MAX);
    }

    #[test]
    fn a_clock_turned_back_or_a_broken_file_does_not_stall() {
        let tmp = tempfile::tempdir().unwrap();
        let gap = Duration::from_millis(100);
        let now = now_ms();
        // 时钟往回调了一小时：记的时间在一小时以后；另一个主机的值写坏了
        let times = Times {
            version: VERSION,
            hosts: BTreeMap::from([
                ("example.com".to_string(), now + 3_600_000),
                ("broken.example".to_string(), u64::MAX),
            ]),
        };
        std::fs::write(tmp.path().join(FILE), serde_json::to_vec(&times).unwrap()).unwrap();
        let pacer = HostPacer::on_disk(tmp.path(), gap);
        let cancel = Cancel::new();
        let start = Instant::now();
        pacer.wait("example.com", &cancel).unwrap();
        pacer.wait("broken.example", &cancel).unwrap();
        assert!(
            start.elapsed() < Duration::from_millis(80),
            "坏值丢掉，不等"
        );
        let saved: Times =
            serde_json::from_slice(&std::fs::read(tmp.path().join(FILE)).unwrap()).unwrap();
        let later = now_ms() + gap.as_millis() as u64;
        assert!(
            saved.hosts.values().all(|t| *t <= later),
            "{:?}",
            saved.hosts
        );
        // 下一次照新记的正常排开
        pacer.wait("example.com", &cancel).unwrap();
        assert!(start.elapsed() >= Duration::from_millis(90));
        assert!(start.elapsed() < Duration::from_millis(400));
        // 间隔大得离谱也不溢出
        let huge = HostPacer::on_disk(tmp.path(), Duration::MAX);
        let in_memory = HostPacer::new(Duration::MAX);
        in_memory.wait("huge.example", &Cancel::new()).unwrap();
        cancel.cancel();
        huge.wait("huge.example", &Cancel::new()).unwrap();
        assert_eq!(huge.wait("huge.example", &cancel), Err(Error::Cancelled));
    }

    #[test]
    fn a_held_lock_falls_back_to_this_process() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = Dir::new(tmp.path().to_path_buf());
        let held = dir.lock(false, &|| false).unwrap();
        let pacer = HostPacer::on_disk(tmp.path(), Duration::from_millis(50));
        let cancel = Cancel::new();
        // 拿不到锁：等过 2 秒照内存的规矩，不报错
        pacer.wait("example.com", &cancel).unwrap();
        drop(held);
        assert!(!tmp.path().join(FILE).exists());
    }
}
