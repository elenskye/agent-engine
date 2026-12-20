//! 花钱的规矩（站主 2026-11-28 定，引擎家族当时的决定，所有引擎、所有 App 一样：
//!
//! - 一次超过 [`ASK_ABOVE_USD`]（$3）或算不出这一次要花多少，先问用户；
//! - 这个服务最近 24 小时（所有 App 合计）已花的，加上这一次超过 [`DAY_LIMIT_USD`]（$20），也先问；
//! - 别的情况直接调用。一个引擎里几种付费服务各算各的。
//!
//! 账本是本机的 JSON Lines，一个服务一份：`<底>/engine-<引擎>/<服务>-ledger.jsonl`。底默认
//! `~/Library/Application Support`，所有 App 共用；环境变量 [`LEDGER_DIR_ENV`] 改底（测试、验收用）。
//! 真花了钱就由引擎的服务客户端记一行（[`Book::record`]），模拟的服务不记；App 要报告花了多少就读
//! [`Book::entries`]，不另记一份。
//!
//! 几个进程同时调同一个服务：各自按调用前的账本算，会一起越过 24 小时的线。所以真去花钱之前先**预占**
//! （[`Book::hold`]）：在账本旁边的 `<服务>-holds.jsonl` 里记一笔「正在路上的」，调用结束（成没成都算）划掉；
//! 判断要不要问时，已花的加上别人正占着的一起算。预占、划掉都在这份文件的锁里做。账本本身的格式没变，
//! 旧版本的引擎照旧读得了账本，只是看不到预占。

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::call::Usage;

/// 一次超过这么多先问。
pub const ASK_ABOVE_USD: f64 = 3.0;
/// 最近 24 小时（所有 App 合计）加上这一次超过这么多先问。
pub const DAY_LIMIT_USD: f64 = 20.0;
/// 合计的时间窗：往回滚动 24 小时。
pub const WINDOW: Duration = Duration::from_secs(24 * 60 * 60);
/// 预占最多算这么久：调用的进程被杀、没来得及划掉的，过了就不算。
pub const HOLD_FOR: Duration = Duration::from_secs(15 * 60);
/// 改共用账本的底（代替 `~/Library/Application Support`）。
pub const LEDGER_DIR_ENV: &str = "ENGINE_LEDGER_DIR";

/// 账本放在哪。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Ledger {
    /// 所有 App 共用：`$ENGINE_LEDGER_DIR`，否则 `~/Library/Application Support`。
    #[default]
    Shared,
    /// 换一个底（App 的开发版、测试），下面的布局和共用的一样。
    At(PathBuf),
    /// 不记、不读：只按单次的规矩问。
    Off,
}

impl Ledger {
    /// 账本、工具开关和调用日志共用的底；关闭时没有。
    pub fn base(&self) -> Option<PathBuf> {
        match self {
            Self::Shared => std::env::var_os(LEDGER_DIR_ENV)
                .filter(|dir| !dir.is_empty())
                .map(PathBuf::from)
                .or_else(|| {
                    std::env::var_os("HOME")
                        .map(|home| PathBuf::from(home).join("Library/Application Support"))
                }),
            Self::At(base) => Some(base.clone()),
            Self::Off => None,
        }
    }

    /// 一个引擎（短名，如 `pdf`、`web`）的一个服务（如 `Mathpix`、`tavily`）的账。
    pub fn book(&self, engine: &str, service: &str) -> Book {
        Book {
            path: self.base().map(|base| {
                base.join(format!("engine-{}", slug(engine)))
                    .join(format!("{}-ledger.jsonl", slug(service)))
            }),
            service: service.to_owned(),
        }
    }
}

/// 文件名里用的写法：小写字母、数字、`-`，别的换成 `-`。
fn slug(name: &str) -> String {
    let slug: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    if slug.is_empty() {
        "unnamed".into()
    } else {
        slug
    }
}

/// 账本的一行：一次真花了钱的调用。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// Unix 秒。
    pub at: u64,
    /// 哪个 App（Pith、Pomelo、命令行…）。
    pub app: String,
    pub service: String,
    pub unit: String,
    pub units: f64,
    pub usd: f64,
    /// 按估算记的（服务没报用量、上传后失败等）。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub estimated: bool,
}

impl Entry {
    /// 照一次调用的用量记一行（现在）。
    pub fn of(app: &str, usage: &Usage) -> Self {
        Self {
            at: unix(SystemTime::now()),
            app: app.to_owned(),
            service: usage.service.clone(),
            unit: usage.unit.clone(),
            units: usage.units,
            usd: usage.usd,
            estimated: usage.estimated,
        }
    }
}

/// 为什么要先问。
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Why {
    /// 算不出这一次要花多少。
    UnknownCost,
    /// 这一次超过 [`ASK_ABOVE_USD`]。
    Over { usd: f64 },
    /// 最近 24 小时已花（连别的调用正占着的）`spent`，加上这一次超过 [`DAY_LIMIT_USD`]。
    Day { spent: f64, usd: f64 },
    /// 账本在、但读不了：不知道最近 24 小时花了多少。
    NoLedger,
}

impl std::fmt::Display for Why {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownCost => f.write_str("算不出这一次要花多少。"),
            Self::Over { usd } => write!(f, "这一次预计 ${usd:.3}，超过 ${ASK_ABOVE_USD}。"),
            Self::Day { spent, usd } => write!(
                f,
                "所有 App 最近 24 小时已花 ${spent:.3}，加上这一次 ${usd:.3} 超过 ${DAY_LIMIT_USD}。"
            ),
            Self::NoLedger => f.write_str("读不了花钱的账本，不知道最近 24 小时花了多少。"),
        }
    }
}

/// 一个服务的账。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Book {
    path: Option<PathBuf>,
    service: String,
}

impl Book {
    /// 账本文件；[`Ledger::Off`] 没有。
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn service(&self) -> &str {
        &self.service
    }

    /// 记一次（追加一整行；几个 App 同时写也不会写坏一行）。
    pub fn record(&self, entry: &Entry) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        append_line(file, entry)
    }

    /// 照用量记一次：花了钱（`usd > 0`）才记。
    pub fn record_usage(&self, app: &str, usage: &Usage) -> std::io::Result<()> {
        if usage.usd.is_finite() && usage.usd > 0.0 {
            self.record(&Entry::of(app, usage))
        } else {
            Ok(())
        }
    }

    /// `since` 以来的各行，按时间先后；读不了、写坏的行跳过。
    pub fn entries(&self, since: SystemTime) -> Vec<Entry> {
        self.load(since).unwrap_or_default()
    }

    /// 账本不在是「没花过」；在、但读不了是错。坏的一行（写了一半、不是 UTF-8）只跳过那一行。
    fn load(&self, since: SystemTime) -> std::io::Result<Vec<Entry>> {
        let Some(path) = &self.path else {
            return Ok(vec![]);
        };
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(e),
        };
        let since = unix(since);
        let mut out: Vec<Entry> = bytes
            .split(|b| *b == b'\n')
            .filter_map(|line| serde_json::from_slice::<Entry>(line).ok())
            .filter(|e| e.at >= since && e.usd.is_finite())
            .collect();
        out.sort_by_key(|e| e.at);
        Ok(out)
    }

    /// `now` 之前 24 小时所有 App 花的。
    pub fn spent(&self, now: SystemTime) -> f64 {
        self.spent_or(now).unwrap_or(0.0)
    }

    fn spent_or(&self, now: SystemTime) -> std::io::Result<f64> {
        Ok(self
            .load(now.checked_sub(WINDOW).unwrap_or(UNIX_EPOCH))?
            .iter()
            .filter(|e| unix(now) >= e.at)
            .map(|e| e.usd.max(0.0))
            .sum())
    }

    /// 别的调用正占着的（预占了、还没结束、没过期的）。
    pub fn held(&self, now: SystemTime) -> f64 {
        let Some(path) = self.holds_path() else {
            return 0.0;
        };
        std::fs::read(path).map_or(0.0, |bytes| {
            open_holds(&bytes, unix(now))
                .iter()
                .map(|(_, usd)| usd)
                .sum()
        })
    }

    fn holds_path(&self) -> Option<PathBuf> {
        let path = self.path.as_ref()?;
        let name = path.file_name()?.to_str()?.strip_suffix("-ledger.jsonl")?;
        Some(path.with_file_name(format!("{name}-holds.jsonl")))
    }

    /// 这一次（`usd`，算不出时 `None`）要不要先问用户、为什么。不花钱的不问。
    pub fn approval(&self, usd: Option<f64>) -> Option<Why> {
        self.approval_at(usd, SystemTime::now())
    }

    pub fn approval_at(&self, usd: Option<f64>, now: SystemTime) -> Option<Why> {
        self.judge(usd, now, self.held(now))
    }

    fn judge(&self, usd: Option<f64>, now: SystemTime, held: f64) -> Option<Why> {
        let usd = match usd {
            Some(usd) if usd.is_finite() && usd >= 0.0 => usd,
            _ => return Some(Why::UnknownCost),
        };
        if usd == 0.0 {
            return None;
        }
        if usd > ASK_ABOVE_USD {
            return Some(Why::Over { usd });
        }
        let Ok(spent) = self.spent_or(now) else {
            return Some(Why::NoLedger);
        };
        let spent = spent + held;
        (spent + usd > DAY_LIMIT_USD).then_some(Why::Day { spent, usd })
    }

    /// 真去花钱之前预占 `usd`，交回的 [`Hold`] 丢掉时划掉（调用结束，成没成都一样；真花的由
    /// [`Book::record`] 记进账本）。`asked` 是用户已经为这一次点过头：只占、不再判断。没问过的在锁里
    /// 连别人正占着的一起再判一次，要问就交回原因、不占。预占的文件用不了（目录不可写）时不占、照常放行：
    /// 那时账本也记不进去，和没有预占以前一样。
    pub fn hold(&self, usd: f64, asked: bool) -> Result<Hold, Why> {
        self.hold_at(usd, asked, SystemTime::now())
    }

    pub fn hold_at(&self, usd: f64, asked: bool, now: SystemTime) -> Result<Hold, Why> {
        let none = Hold {
            file: None,
            id: String::new(),
        };
        // 占不了时：问过的照常放行，没问过的按看得到的再判一次
        let unheld = |held: f64| match self.judge(Some(usd), now, held) {
            Some(why) if !asked => Err(why),
            _ => Ok(()),
        };
        let path = match self.holds_path() {
            Some(path) if usd.is_finite() && usd > 0.0 => path,
            _ => return unheld(0.0).map(|()| none),
        };
        let Ok((mut file, bytes)) = locked(&path) else {
            return unheld(self.held(now)).map(|()| none);
        };
        let open = open_holds(&bytes, unix(now));
        unheld(open.iter().map(|(_, usd)| usd).sum())?;
        // 没人占着：顺手清空，文件不会一直长
        if open.is_empty() && !bytes.is_empty() {
            let _ = file.set_len(0);
        }
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = format!(
            "{}-{:x}-{}",
            std::process::id(),
            now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos()),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        let line = HoldLine {
            id: id.clone(),
            at: unix(now),
            usd: Some(usd),
            done: false,
        };
        if write_line(&mut file, &line).is_err() {
            return Ok(none);
        }
        Ok(Hold {
            file: Some(path),
            id,
        })
    }
}

/// 一笔预占；丢掉时划掉。
#[derive(Debug)]
#[must_use = "丢掉就是划掉这笔预占：要留到调用结束"]
pub struct Hold {
    file: Option<PathBuf>,
    id: String,
}

impl Drop for Hold {
    fn drop(&mut self) {
        let Some(path) = self.file.take() else {
            return;
        };
        let Ok((mut file, bytes)) = locked(&path) else {
            return;
        };
        let now = unix(SystemTime::now());
        if open_holds(&bytes, now).iter().all(|(id, _)| *id == self.id) {
            // 除了自己没人占着
            let _ = file.set_len(0);
        } else {
            let line = HoldLine {
                id: std::mem::take(&mut self.id),
                at: now,
                usd: None,
                done: true,
            };
            let _ = write_line(&mut file, &line);
        }
    }
}

/// 预占文件的一行：占（带 `usd`）或划掉（`done`）。
#[derive(Serialize, Deserialize)]
struct HoldLine {
    id: String,
    at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    usd: Option<f64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    done: bool,
}

/// 打开（没有就建）并锁住预占文件，交回它现在的内容。锁随文件句柄放开。
fn locked(path: &Path) -> std::io::Result<(File, Vec<u8>)> {
    use std::io::Read;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(path)?;
    file.lock()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok((file, bytes))
}

fn write_line(file: &mut File, line: &HoldLine) -> std::io::Result<()> {
    let mut bytes = serde_json::to_vec(line).map_err(std::io::Error::other)?;
    bytes.push(b'\n');
    file.write_all(&bytes)
}

/// 还占着的各笔（编号、美元）：占了、没划掉、没过期。
fn open_holds(bytes: &[u8], now: u64) -> Vec<(String, f64)> {
    let mut open: Vec<(String, f64)> = Vec::new();
    for line in bytes.split(|b| *b == b'\n') {
        let Ok(line) = serde_json::from_slice::<HoldLine>(line) else {
            continue;
        };
        if line.done {
            open.retain(|(id, _)| *id != line.id);
        } else if let Some(usd) = line.usd
            && usd.is_finite()
            && usd > 0.0
            && line.at <= now
            && now - line.at < HOLD_FOR.as_secs()
        {
            open.push((line.id, usd));
        }
    }
    open
}

pub(crate) fn append_line(mut file: File, entry: &impl Serialize) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(entry).map_err(std::io::Error::other)?;
    line.push(b'\n');
    file.write_all(&line)
}

pub(crate) fn unix(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> (tempfile::TempDir, Ledger) {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::At(dir.path().join("nested"));
        (dir, ledger)
    }

    fn at(now: SystemTime, ago: u64, app: &str, usd: f64) -> Entry {
        Entry {
            at: unix(now) - ago,
            app: app.into(),
            service: "Mathpix".into(),
            unit: "page".into(),
            units: usd / 0.005,
            usd,
            estimated: false,
        }
    }

    #[test]
    fn one_call_above_three_dollars_or_unknown_asks() {
        let (_dir, ledger) = temp();
        let book = ledger.book("pdf", "Mathpix");
        assert_eq!(book.approval(Some(0.0)), None);
        assert_eq!(book.approval(Some(3.0)), None);
        assert_eq!(book.approval(Some(3.005)), Some(Why::Over { usd: 3.005 }));
        assert_eq!(book.approval(None), Some(Why::UnknownCost));
        assert_eq!(book.approval(Some(f64::NAN)), Some(Why::UnknownCost));
        assert_eq!(book.approval(Some(-1.0)), Some(Why::UnknownCost));
    }

    #[test]
    fn the_last_day_of_every_app_counts_and_rolls() {
        let (_dir, ledger) = temp();
        let book = ledger.book("pdf", "Mathpix");
        let now = UNIX_EPOCH + Duration::from_secs(10 * 24 * 3600);
        book.record(&at(now, 25 * 3600, "Peck", 3.0)).unwrap(); // 一天以前的不算
        book.record(&at(now, 3600, "Pomelo", 9.6)).unwrap();
        book.record(&at(now, 60, "Pith", 9.6)).unwrap();
        OpenOptions::new()
            .append(true)
            .open(book.path().unwrap())
            .unwrap()
            .write_all(b"not json\n")
            .unwrap();
        assert!((book.spent(now) - 19.2).abs() < 1e-9);
        assert_eq!(book.approval_at(Some(0.8), now), None);
        let Some(Why::Day { spent, usd }) = book.approval_at(Some(0.85), now) else {
            panic!("要问")
        };
        assert!((spent - 19.2).abs() < 1e-9 && usd == 0.85);
        // Pomelo 那一笔滚出窗口以后不再算
        let later = now + Duration::from_secs(24 * 3600 - 3600 + 1);
        assert_eq!(book.approval_at(Some(0.85), later), None);
        let apps: Vec<String> = book
            .entries(UNIX_EPOCH)
            .into_iter()
            .map(|e| e.app)
            .collect();
        assert_eq!(apps, ["Peck", "Pomelo", "Pith"]);
        assert!(
            Why::Day {
                spent: 19.2,
                usd: 0.85
            }
            .to_string()
            .contains("最近 24 小时已花 $19.200")
        );
    }

    #[test]
    fn services_and_engines_keep_separate_books() {
        let (dir, ledger) = temp();
        let mathpix = ledger.book("pdf", "Mathpix");
        let tavily = ledger.book("web", "tavily");
        let now = SystemTime::now();
        mathpix.record(&at(now, 0, "Pomelo", 19.9)).unwrap();
        assert_eq!(tavily.approval_at(Some(0.4), now), None);
        assert!(mathpix.approval_at(Some(0.4), now).is_some());
        assert_eq!(
            mathpix.path().unwrap(),
            dir.path().join("nested/engine-pdf/mathpix-ledger.jsonl")
        );
        assert_eq!(
            tavily.path().unwrap(),
            dir.path().join("nested/engine-web/tavily-ledger.jsonl")
        );
    }

    #[test]
    fn usage_is_recorded_only_when_it_cost_money_and_off_records_nothing() {
        let (_dir, ledger) = temp();
        let book = ledger.book("web", "tavily");
        let usage = |usd| Usage {
            service: "tavily".into(),
            unit: "credit".into(),
            units: usd / 0.008,
            usd,
            estimated: true,
        };
        book.record_usage("Peck", &usage(0.0)).unwrap();
        book.record_usage("Peck", &usage(0.016)).unwrap();
        let entries = book.entries(UNIX_EPOCH);
        assert_eq!(entries.len(), 1);
        assert!(entries[0].estimated && entries[0].unit == "credit");

        let off = Ledger::Off.book("web", "tavily");
        off.record_usage("Peck", &usage(1.0)).unwrap();
        assert!(off.path().is_none() && off.entries(UNIX_EPOCH).is_empty());
        assert_eq!(off.approval(Some(0.4)), None);
    }

    #[test]
    fn holds_count_until_dropped_and_leave_the_ledger_alone() {
        let (_dir, ledger) = temp();
        let book = ledger.book("web", "tavily");
        let now = SystemTime::now();
        book.record(&at(now, 60, "Pith", 12.0)).unwrap();
        let ledger_before = std::fs::read(book.path().unwrap()).unwrap();

        // 账本里 12，别人正占着 3 + 3：再来 2.5 就过线，占不上
        let a = book.hold_at(3.0, false, now).unwrap();
        let b = book.hold_at(3.0, false, now).unwrap();
        assert_eq!(book.held(now), 6.0);
        assert_eq!(
            book.hold_at(2.5, false, now).unwrap_err(),
            Why::Day {
                spent: 18.0,
                usd: 2.5
            }
        );
        // 准备阶段的判断也看得到别人占着的；已花的那个数只读账本
        assert_eq!(
            book.approval_at(Some(2.5), now),
            Some(Why::Day {
                spent: 18.0,
                usd: 2.5
            })
        );
        assert_eq!(book.spent(now), 12.0);
        // 用户点过头的只占、不再判断
        let c = book.hold_at(2.5, true, now).unwrap();
        assert_eq!(book.held(now), 8.5);

        drop(a);
        assert_eq!(book.held(now), 5.5);
        drop(c);
        assert!(book.hold_at(2.5, false, now).is_ok(), "这一笔随手就划掉了");
        assert_eq!(book.held(now), 3.0);
        drop(b);
        // 都划掉了：预占的文件清空，账本一个字节没动
        let holds = book.path().unwrap().with_file_name("tavily-holds.jsonl");
        assert_eq!(std::fs::read(&holds).unwrap(), b"");
        assert_eq!(std::fs::read(book.path().unwrap()).unwrap(), ledger_before);
        assert_eq!(book.entries(UNIX_EPOCH).len(), 1);
    }

    #[test]
    fn a_hold_left_by_a_killed_process_expires() {
        let (_dir, ledger) = temp();
        let book = ledger.book("web", "tavily");
        let now = SystemTime::now();
        let stale = book.hold_at(3.0, false, now - HOLD_FOR).unwrap();
        std::mem::forget(stale);
        let fresh = book
            .hold_at(3.0, false, now - Duration::from_secs(60))
            .unwrap();
        std::mem::forget(fresh);
        assert_eq!(book.held(now), 3.0);
        assert_eq!(book.held(now + HOLD_FOR), 0.0);
        // 没人占着了：下一笔顺手清空文件
        let hold = book.hold_at(1.0, false, now + HOLD_FOR).unwrap();
        let holds = book.path().unwrap().with_file_name("tavily-holds.jsonl");
        assert_eq!(std::fs::read_to_string(&holds).unwrap().lines().count(), 1);
        drop(hold);
    }

    #[test]
    fn processes_racing_for_the_last_dollars_do_not_all_pass() {
        let (_dir, ledger) = temp();
        let book = ledger.book("web", "tavily");
        let now = SystemTime::now();
        book.record(&at(now, 60, "Pith", 11.0)).unwrap();
        // 还剩 9：十二个同时来、每个 3，最多三个不用问
        let barrier = std::sync::Barrier::new(12);
        let passed = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..12)
                .map(|_| {
                    scope.spawn(|| {
                        barrier.wait();
                        book.hold_at(3.0, false, now).ok()
                    })
                })
                .collect();
            handles
                .into_iter()
                .filter_map(|h| h.join().unwrap())
                .collect::<Vec<_>>()
        });
        assert_eq!(passed.len(), 3);
        assert_eq!(book.held(now), 9.0);
    }

    #[test]
    fn a_ledger_that_cannot_be_read_asks_and_a_broken_line_only_loses_itself() {
        let (_dir, ledger) = temp();
        let book = ledger.book("web", "tavily");
        let now = SystemTime::now();
        book.record(&at(now, 60, "Pith", 19.0)).unwrap();
        // 中间夹一行不是 UTF-8 的、一行写了一半的：别的行照算
        let mut bytes = std::fs::read(book.path().unwrap()).unwrap();
        bytes.extend_from_slice(b"\xff\xfe garbage\n{\"at\":1,\"app\"\n");
        std::fs::write(book.path().unwrap(), &bytes).unwrap();
        book.record(&at(now, 30, "Pomelo", 0.5)).unwrap();
        assert_eq!(book.spent(now), 19.5);
        assert!(matches!(
            book.approval_at(Some(1.0), now),
            Some(Why::Day { .. })
        ));

        // 账本的位置上是个读不了的东西（这里用目录）：不当成没花过
        let broken = ledger.book("web", "parallel");
        std::fs::create_dir_all(broken.path().unwrap()).unwrap();
        assert_eq!(broken.approval_at(Some(1.0), now), Some(Why::NoLedger));
        assert_eq!(broken.hold_at(1.0, false, now).unwrap_err(), Why::NoLedger);
        assert!(
            broken.hold_at(1.0, true, now).is_ok(),
            "用户点过头的照常放行"
        );
        assert_eq!(broken.spent(now), 0.0);
        // 不花钱的、关掉账本的不受影响
        assert_eq!(broken.approval_at(Some(0.0), now), None);
        assert!(Ledger::Off.book("web", "parallel").hold(2.0, false).is_ok());
    }

    #[test]
    fn names_become_safe_file_names() {
        let book = Ledger::At("/base".into()).book("PDF", "Mathpix API/v3");
        assert_eq!(
            book.path().unwrap(),
            Path::new("/base/engine-pdf/mathpix-api-v3-ledger.jsonl")
        );
    }
}
