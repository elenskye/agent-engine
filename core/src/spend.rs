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

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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
/// 账本、预占文件的锁最多等多久。
const LOCK_WAIT: Duration = Duration::from_secs(10);
/// 金额比较的容差（浮点累加和差值的小误差）。
const MONEY_EPS: f64 = 1e-9;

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

    /// 记一次（锁住账本、补换行、整行写；锁不上照旧直接追加）。
    pub fn record(&self, entry: &Entry) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        match locked(path, LOCK_WAIT) {
            Ok((mut file, bytes)) => append_serialized(&mut file, entry, needs_newline(&bytes)),
            Err(_) => {
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                let file = OpenOptions::new().create(true).append(true).open(path)?;
                append_line(file, entry)
            }
        }
    }

    /// 照用量记一次：花了钱（`usd > 0`）才记。
    pub fn record_usage(&self, app: &str, usage: &Usage) -> io::Result<()> {
        if usage.usd.is_finite() && usage.usd > 0.0 {
            self.record(&Entry::of(app, usage))
        } else {
            Ok(())
        }
    }

    /// 发出付费请求前在账本记一行估值（`estimated: true`）并刷盘。
    /// 同编号已有未结清的行什么都不做；已结清报 `AlreadyExists`。估值为 0 也记：靠这一行认出结没结过。
    pub fn begin_request(&self, id: &str, estimate: &Entry) -> io::Result<()> {
        self.begin_request_within(id, estimate, LOCK_WAIT)
    }

    /// 同 [`Book::begin_request`]，账本的锁最多等 `wait`：等不到报 `WouldBlock`，什么都没记。
    pub fn begin_request_within(
        &self,
        id: &str,
        estimate: &Entry,
        wait: Duration,
    ) -> io::Result<()> {
        if id.is_empty()
            || !estimate.usd.is_finite()
            || estimate.usd < 0.0
            || !estimate.units.is_finite()
            || estimate.units < 0.0
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "请求编号或估值无效",
            ));
        }
        let Some(path) = &self.path else {
            return Ok(());
        };
        let (mut file, bytes) = locked(path, wait)?;
        let (begin, has_done) = find_request_begin(&bytes, id);
        if has_done {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "该请求编号已结清",
            ));
        }
        if begin.is_some() {
            return Ok(());
        }
        let mut entry = estimate.clone();
        entry.estimated = true;
        let line = LedgerLine {
            entry,
            request: Some(id.to_owned()),
            done: false,
        };
        append_serialized(&mut file, &line, needs_newline(&bytes))?;
        file.sync_data()
    }

    /// 结清一笔已记估值的请求：`Some` 写实际减估值的差，`None` 确定没被受理则撤销。
    /// 已结清的同编号什么都不做。交回这次入账的差额。
    pub fn finish_request(&self, id: &str, actual: Option<&Entry>) -> io::Result<Settled> {
        self.finish_request_within(id, actual, LOCK_WAIT)
    }

    /// 同 [`Book::finish_request`]，账本的锁最多等 `wait`：等不到报 `WouldBlock`，估值留着，以后还能补结。
    pub fn finish_request_within(
        &self,
        id: &str,
        actual: Option<&Entry>,
        wait: Duration,
    ) -> io::Result<Settled> {
        if id.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "请求编号不能为空",
            ));
        }
        if let Some(actual) = actual
            && (!actual.usd.is_finite()
                || actual.usd < 0.0
                || !actual.units.is_finite()
                || actual.units < 0.0)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "实际用量或金额无效",
            ));
        }
        // 没有估值行时（账本关着、没花钱）差额就是实际用量
        let unbooked = Settled {
            first: true,
            units: actual.map_or(0.0, |a| a.units),
            usd: actual.map_or(0.0, |a| a.usd),
        };
        let Some(path) = &self.path else {
            return Ok(unbooked);
        };
        let (mut file, bytes) = locked(path, wait)?;
        let (begin, has_done) = find_request_begin(&bytes, id);
        if has_done {
            return Ok(Settled::default());
        }
        let entry = match (begin, actual) {
            (None, None) => return Ok(unbooked),
            (None, Some(actual)) if actual.usd <= 0.0 => return Ok(unbooked),
            (None, Some(actual)) => actual.clone(),
            (Some(begin), actual) => {
                let (service, unit, units, usd, estimated) = match actual {
                    Some(a) => (
                        a.service.clone(),
                        a.unit.clone(),
                        a.units - begin.units,
                        a.usd - begin.usd,
                        a.estimated,
                    ),
                    None => (begin.service, begin.unit, -begin.units, -begin.usd, false),
                };
                Entry {
                    at: begin.at,
                    app: begin.app,
                    service,
                    unit,
                    units,
                    usd,
                    estimated,
                }
            }
        };
        let settled = Settled {
            first: true,
            units: entry.units,
            usd: entry.usd,
        };
        let line = LedgerLine {
            entry,
            request: Some(id.to_owned()),
            done: true,
        };
        append_serialized(&mut file, &line, needs_newline(&bytes))?;
        file.sync_data()?;
        Ok(settled)
    }

    /// `since` 以来的各行，按时间先后；写坏的行跳过。账本在、但读不了时交回空的，
    /// 要和「没花过」分开就用 [`Book::try_entries`]。
    pub fn entries(&self, since: SystemTime) -> Vec<Entry> {
        self.try_entries(since).unwrap_or_default()
    }

    /// 同 [`Book::entries`]，账本在、但读不了时报错（没有账本仍是空的）。
    pub fn try_entries(&self, since: SystemTime) -> io::Result<Vec<Entry>> {
        self.load(since)
    }

    /// 账本不在是「没花过」；在、但读不了是错。坏的一行（写了一半、不是 UTF-8）只跳过那一行。
    /// 带 `request` 编号的行先按编号合并再按时间筛，净额 ≤ 0 的不列。
    fn load(&self, since: SystemTime) -> io::Result<Vec<Entry>> {
        let Some(path) = &self.path else {
            return Ok(vec![]);
        };
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(e),
        };
        let since = unix(since);
        let mut out = Vec::new();
        let mut by_request: BTreeMap<String, (Option<Entry>, Option<Entry>)> = BTreeMap::new();
        for raw in bytes.split(|b| *b == b'\n') {
            let Ok(line) = serde_json::from_slice::<LedgerLine>(raw) else {
                continue;
            };
            if !line.entry.usd.is_finite() {
                continue;
            }
            match line.request {
                None => {
                    if line.entry.at >= since {
                        out.push(line.entry);
                    }
                }
                Some(id) => {
                    let slot = by_request.entry(id).or_default();
                    if line.done {
                        if slot.1.is_none() {
                            slot.1 = Some(line.entry);
                        }
                    } else if slot.0.is_none() {
                        slot.0 = Some(line.entry);
                    }
                }
            }
        }
        for (_, (begin, done)) in by_request {
            let mut merged = match (begin, done) {
                (Some(mut b), None) => {
                    b.estimated = true;
                    b
                }
                (Some(b), Some(d)) => Entry {
                    at: b.at,
                    app: b.app,
                    service: d.service,
                    unit: d.unit,
                    units: b.units + d.units,
                    usd: b.usd + d.usd,
                    estimated: d.estimated,
                },
                (None, Some(d)) => d,
                (None, None) => continue,
            };
            if merged.usd.abs() < MONEY_EPS {
                merged.usd = 0.0;
            }
            if merged.units.abs() < MONEY_EPS {
                merged.units = 0.0;
            }
            if merged.usd > 0.0 && merged.at >= since {
                out.push(merged);
            }
        }
        out.sort_by_key(|e| e.at);
        Ok(out)
    }

    /// `now` 之前 24 小时所有 App 花的；时间在 `now` 之后的（系统时间拨回过）也算，宁可多算。
    pub fn spent(&self, now: SystemTime) -> f64 {
        self.spent_or(now).unwrap_or(0.0)
    }

    fn spent_or(&self, now: SystemTime) -> std::io::Result<f64> {
        Ok(self
            .load(now.checked_sub(WINDOW).unwrap_or(UNIX_EPOCH))?
            .iter()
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
        self.hold_inner(usd, asked, None)
    }

    pub fn hold_at(&self, usd: f64, asked: bool, now: SystemTime) -> Result<Hold, Why> {
        self.hold_inner(usd, asked, Some(now))
    }

    fn hold_inner(&self, usd: f64, asked: bool, now: Option<SystemTime>) -> Result<Hold, Why> {
        // 占不了时：问过的照常放行，没问过的按看得到的再判一次
        let unheld = |now, held: f64| match self.judge(Some(usd), now, held) {
            Some(why) if !asked => Err(why),
            _ => Ok(()),
        };
        if !usd.is_finite() || usd <= 0.0 || self.path.is_none() {
            return unheld(now.unwrap_or_else(SystemTime::now), 0.0).map(|()| Hold::off());
        }
        let Some(path) = self.holds_path() else {
            return unheld(now.unwrap_or_else(SystemTime::now), 0.0).map(|()| Hold::failed());
        };
        let Ok((mut file, bytes)) = locked(&path, LOCK_WAIT) else {
            let now = now.unwrap_or_else(SystemTime::now);
            return unheld(now, self.held(now)).map(|()| Hold::failed());
        };
        let now = now.unwrap_or_else(SystemTime::now);
        let open = open_holds(&bytes, unix(now));
        unheld(now, open.iter().map(|(_, usd)| usd).sum())?;
        // 没人占着：顺手清空，文件不会一直长
        let mut leading_nl = needs_newline(&bytes);
        if open.is_empty() && !bytes.is_empty() && file.set_len(0).is_ok() {
            leading_nl = false;
        }
        let id = next_hold_id(now);
        let line = HoldLine {
            id: id.clone(),
            at: unix(now),
            usd: Some(usd),
            done: false,
        };
        if write_hold_lines(&mut file, &[line], leading_nl).is_err() {
            return Ok(Hold::failed());
        }
        Ok(Hold {
            state: HoldState::Held,
            book: Some(self.clone()),
            file: Some(path),
            id,
            usd,
            asked,
        })
    }
}

/// [`Book::finish_request`] 的结果：这次入账的差额（实际减估值，可以是负的）。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Settled {
    /// 这次才结清；早就结过的是 `false`，差额为 0。
    pub first: bool,
    pub units: f64,
    pub usd: f64,
}

/// 预占把手的状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldState {
    /// 已在预占文件里占住。
    Held,
    /// 不需要占（账本关掉、金额为 0、或已减到 0）。
    Off,
    /// 该占却没写进预占文件（短工具照常放行，长任务见它就不开始）。
    Failed,
}

/// 调整或续期预占失败的原因。
#[derive(Debug)]
pub enum HoldError {
    Io(io::Error),
    Ask(Why),
}

impl std::fmt::Display for HoldError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(_) => f.write_str("预占文件读写失败。"),
            Self::Ask(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for HoldError {}

/// 一笔预占；丢掉时划掉。
#[derive(Debug)]
#[must_use = "丢掉就是划掉这笔预占：要留到调用结束"]
pub struct Hold {
    state: HoldState,
    book: Option<Book>,
    file: Option<PathBuf>,
    id: String,
    usd: f64,
    asked: bool,
}

impl Hold {
    pub(crate) fn off() -> Self {
        Self {
            state: HoldState::Off,
            book: None,
            file: None,
            id: String::new(),
            usd: 0.0,
            asked: false,
        }
    }

    fn failed() -> Self {
        Self {
            state: HoldState::Failed,
            book: None,
            file: None,
            id: String::new(),
            usd: 0.0,
            asked: false,
        }
    }

    pub fn state(&self) -> HoldState {
        self.state
    }

    /// 按现在的金额续期。
    pub fn renew(&mut self) -> Result<(), HoldError> {
        self.settle_inner(self.usd, None, LOCK_WAIT)
    }

    #[cfg(test)]
    fn renew_at(&mut self, now: SystemTime) -> Result<(), HoldError> {
        self.settle_at(self.usd, now)
    }

    /// 同 [`Hold::renew`]，时间由调用方给，锁最多等 `wait`：等不到报 `Io(WouldBlock)`，预占原样。
    pub fn renew_within(&mut self, now: SystemTime, wait: Duration) -> Result<(), HoldError> {
        self.settle_within(self.usd, now, wait)
    }

    /// 把预占减到 `remaining_usd`（剩余要花的上界）并续期；只能减不能加，减到 0 会划掉并转为 `Off`。
    pub fn settle(&mut self, remaining_usd: f64) -> Result<(), HoldError> {
        self.settle_inner(remaining_usd, None, LOCK_WAIT)
    }

    #[cfg(test)]
    fn settle_at(&mut self, remaining_usd: f64, now: SystemTime) -> Result<(), HoldError> {
        self.settle_inner(remaining_usd, Some(now), LOCK_WAIT)
    }

    /// 同 [`Hold::settle`]，时间由调用方给，锁最多等 `wait`：等不到报 `Io(WouldBlock)`，预占原样。
    pub fn settle_within(
        &mut self,
        remaining_usd: f64,
        now: SystemTime,
        wait: Duration,
    ) -> Result<(), HoldError> {
        self.settle_inner(remaining_usd, Some(now), wait)
    }

    /// 和丢掉一样划掉，锁最多等 `wait`；等不到就留着，过 [`HOLD_FOR`] 不算。
    pub fn release_within(mut self, wait: Duration) {
        self.release(wait);
    }

    fn settle_inner(
        &mut self,
        remaining_usd: f64,
        now: Option<SystemTime>,
        wait: Duration,
    ) -> Result<(), HoldError> {
        match self.state {
            HoldState::Off => return Ok(()),
            HoldState::Failed => {
                return Err(HoldError::Io(io::Error::other("预占未能写入")));
            }
            HoldState::Held => {}
        }
        if !remaining_usd.is_finite() || remaining_usd < 0.0 || remaining_usd > self.usd + MONEY_EPS
        {
            return Err(HoldError::Io(io::Error::new(
                io::ErrorKind::InvalidInput,
                "预占剩余金额无效",
            )));
        }
        let remaining = if remaining_usd < MONEY_EPS {
            0.0
        } else {
            remaining_usd.min(self.usd)
        };
        let path = self.file.as_ref().expect("Held 必有预占文件");
        let book = self.book.as_ref().expect("Held 必有账本");
        let (mut file, bytes) = locked(path, wait).map_err(HoldError::Io)?;
        let now = now.unwrap_or_else(SystemTime::now);
        let now_secs = unix(now);
        let open = open_holds(&bytes, now_secs);
        let mine_alive = open.iter().any(|(id, _)| *id == self.id);

        if remaining == 0.0 {
            if !mine_alive && !self.asked {
                let spent = book
                    .spent_or(now)
                    .map_err(|_| HoldError::Ask(Why::NoLedger))?
                    + open.iter().map(|(_, usd)| usd).sum::<f64>();
                if spent > DAY_LIMIT_USD {
                    return Err(HoldError::Ask(Why::Day { spent, usd: 0.0 }));
                }
            }
            if mine_alive {
                if open.iter().all(|(id, _)| *id == self.id) {
                    if !bytes.is_empty() {
                        file.set_len(0).map_err(HoldError::Io)?;
                    }
                } else {
                    let done = HoldLine {
                        id: self.id.clone(),
                        at: now_secs,
                        usd: None,
                        done: true,
                    };
                    write_hold_lines(&mut file, &[done], needs_newline(&bytes))
                        .map_err(HoldError::Io)?;
                }
            }
            self.state = HoldState::Off;
            self.book = None;
            self.file = None;
            self.id.clear();
            self.usd = 0.0;
            return Ok(());
        }

        if mine_alive {
            // 先写新编号再划掉旧编号：中间态只会短暂多算，旧版本任何时刻读到的占额都不会少于真实剩余
            let new_id = next_hold_id(now);
            let lines = [
                HoldLine {
                    id: new_id.clone(),
                    at: now_secs,
                    usd: Some(remaining),
                    done: false,
                },
                HoldLine {
                    id: self.id.clone(),
                    at: now_secs,
                    usd: None,
                    done: true,
                },
            ];
            write_hold_lines(&mut file, &lines, needs_newline(&bytes)).map_err(HoldError::Io)?;
            self.id = new_id;
            self.usd = remaining;
            return Ok(());
        }

        // 自己那笔已过期或不见了：没问过用户的连别人占着的一起重新判，要问就不改文件
        let other_held: f64 = open.iter().map(|(_, usd)| usd).sum();
        if !self.asked
            && let Some(why) = book.judge(Some(remaining), now, other_held)
        {
            return Err(HoldError::Ask(why));
        }
        let mut leading_nl = needs_newline(&bytes);
        if open.is_empty() && !bytes.is_empty() && file.set_len(0).is_ok() {
            leading_nl = false;
        }
        let new_id = next_hold_id(now);
        let line = HoldLine {
            id: new_id.clone(),
            at: now_secs,
            usd: Some(remaining),
            done: false,
        };
        write_hold_lines(&mut file, &[line], leading_nl).map_err(HoldError::Io)?;
        self.id = new_id;
        self.usd = remaining;
        Ok(())
    }

    fn release(&mut self, wait: Duration) {
        let Some(path) = self.file.take() else {
            return;
        };
        let Ok((mut file, bytes)) = locked(&path, wait) else {
            return;
        };
        let now = unix(SystemTime::now());
        if open_holds(&bytes, now).iter().all(|(id, _)| *id == self.id) {
            // 除了自己没人占着
            if !bytes.is_empty() {
                let _ = file.set_len(0);
            }
        } else {
            let line = HoldLine {
                id: std::mem::take(&mut self.id),
                at: now,
                usd: None,
                done: true,
            };
            let _ = write_hold_lines(&mut file, &[line], needs_newline(&bytes));
        }
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.release(Duration::from_secs(1));
    }
}

/// 账本的一行：`Entry` 加上待结算请求的可选字段，旧版本解析 `Entry` 会自动忽略新字段。
#[derive(Serialize, Deserialize)]
struct LedgerLine {
    #[serde(flatten)]
    entry: Entry,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    request: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    done: bool,
}

fn find_request_begin(bytes: &[u8], id: &str) -> (Option<Entry>, bool) {
    let mut begin = None;
    let mut done = false;
    for raw in bytes.split(|b| *b == b'\n') {
        let Ok(line) = serde_json::from_slice::<LedgerLine>(raw) else {
            continue;
        };
        if line.request.as_deref() != Some(id) {
            continue;
        }
        if line.done {
            done = true;
        } else if begin.is_none() {
            begin = Some(line.entry);
        }
    }
    (begin, done)
}

fn next_hold_id(now: SystemTime) -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    format!(
        "{}-{:x}-{}",
        std::process::id(),
        now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos()),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    )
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

/// 打开（没有就建）并锁住文件，交回它现在的内容。锁随文件句柄放开。
fn locked(path: &Path, timeout: Duration) -> io::Result<(File, Vec<u8>)> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(path)?;
    let started = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) => {
                let left = timeout.saturating_sub(started.elapsed());
                if left.is_zero() {
                    return Err(io::Error::from(io::ErrorKind::WouldBlock));
                }
                std::thread::sleep(left.min(Duration::from_millis(20)));
            }
            Err(std::fs::TryLockError::Error(e)) => return Err(e),
        }
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok((file, bytes))
}

fn needs_newline(bytes: &[u8]) -> bool {
    !bytes.is_empty() && !bytes.ends_with(b"\n")
}

fn append_serialized(
    file: &mut File,
    entry: &impl Serialize,
    leading_newline: bool,
) -> io::Result<()> {
    let mut buf = Vec::new();
    if leading_newline {
        buf.push(b'\n');
    }
    serde_json::to_writer(&mut buf, entry).map_err(io::Error::other)?;
    buf.push(b'\n');
    file.write_all(&buf)
}

fn write_hold_lines(file: &mut File, lines: &[HoldLine], leading_newline: bool) -> io::Result<()> {
    let mut buf = Vec::new();
    if leading_newline {
        buf.push(b'\n');
    }
    for line in lines {
        serde_json::to_writer(&mut buf, line).map_err(io::Error::other)?;
        buf.push(b'\n');
    }
    file.write_all(&buf)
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
            && line.at < now.saturating_add(60)
            && now.saturating_sub(line.at) < HOLD_FOR.as_secs()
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
        assert!(broken.entries(UNIX_EPOCH).is_empty());
        assert!(broken.try_entries(UNIX_EPOCH).is_err());
        let missing = ledger.book("web", "never-used");
        assert!(missing.try_entries(UNIX_EPOCH).unwrap().is_empty());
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

    fn entry_at(at: u64, app: &str, usd: f64, estimated: bool) -> Entry {
        Entry {
            at,
            app: app.into(),
            service: "bailian".into(),
            unit: "sec".into(),
            units: usd * 100.0,
            usd,
            estimated,
        }
    }

    /// 照抄旧版本的逐行解析（只认 `Entry`，忽略多出的字段；算门槛时负数不计）。
    fn old_load_entries(bytes: &[u8], since: u64) -> Vec<Entry> {
        let mut out: Vec<Entry> = bytes
            .split(|b| *b == b'\n')
            .filter_map(|line| serde_json::from_slice::<Entry>(line).ok())
            .filter(|e| e.at >= since && e.usd.is_finite())
            .collect();
        out.sort_by_key(|e| e.at);
        out
    }

    fn old_spent(bytes: &[u8], now: SystemTime) -> f64 {
        let since = unix(now.checked_sub(WINDOW).unwrap_or(UNIX_EPOCH));
        old_load_entries(bytes, since)
            .iter()
            .filter(|e| unix(now) >= e.at)
            .map(|e| e.usd.max(0.0))
            .sum()
    }

    /// 照抄旧版本的 `open_holds`（按行累加未划掉且未过期的占额）。
    fn old_held(bytes: &[u8], now: u64) -> f64 {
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
        open.iter().map(|(_, usd)| usd).sum()
    }

    #[test]
    fn pending_requests_settle_revoke_direct_zero_and_reject_reuse() {
        let (_dir, ledger) = temp();
        let book = ledger.book("audio", "bailian");
        let now = UNIX_EPOCH + Duration::from_secs(10 * 24 * 3600);
        let t = unix(now) - 60;

        // 估值 → 实际更多
        book.begin_request("more", &entry_at(t, "Pith", 0.5, false))
            .unwrap();
        let before = book.entries(UNIX_EPOCH);
        assert_eq!(before.len(), 1);
        assert!(before[0].estimated, "未结清的估值必须标 estimated");
        assert!((book.spent(now) - 0.5).abs() < MONEY_EPS);

        // 同编号未结清时重记不重复写、不翻倍
        book.begin_request("more", &entry_at(t, "Pith", 0.5, true))
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(book.path().unwrap())
                .unwrap()
                .lines()
                .count(),
            1
        );
        assert!((book.spent(now) - 0.5).abs() < MONEY_EPS);

        book.finish_request("more", Some(&entry_at(t + 10, "Pomelo", 0.8, false)))
            .unwrap();
        let lines_after_first_finish = std::fs::read_to_string(book.path().unwrap())
            .unwrap()
            .lines()
            .count();
        // 结两次和一次一样
        book.finish_request("more", Some(&entry_at(t + 20, "Pomelo", 9.9, false)))
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(book.path().unwrap())
                .unwrap()
                .lines()
                .count(),
            lines_after_first_finish
        );
        // 结清过的同编号再记报 AlreadyExists
        assert_eq!(
            book.begin_request("more", &entry_at(t, "Pith", 0.5, true))
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );

        // 估值 → 实际更少
        book.begin_request("less", &entry_at(t + 1, "Pith", 0.5, true))
            .unwrap();
        book.finish_request("less", Some(&entry_at(t + 10, "Pith", 0.2, false)))
            .unwrap();

        // 估值 → 实际一样
        book.begin_request("same", &entry_at(t + 2, "Pith", 0.4, true))
            .unwrap();
        book.finish_request("same", Some(&entry_at(t + 10, "Pith", 0.4, false)))
            .unwrap();
        assert_eq!(
            book.begin_request("same", &entry_at(t + 2, "Pith", 0.4, true))
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );

        // 估值 → 撤销后不列，再记同编号报 AlreadyExists
        book.begin_request("revoke", &entry_at(t + 3, "Pith", 0.7, true))
            .unwrap();
        book.finish_request("revoke", None).unwrap();
        assert_eq!(
            book.begin_request("revoke", &entry_at(t + 3, "Pith", 0.7, true))
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );

        // 没有估值直接结清也不丢；None 和 0 不写
        book.finish_request("direct", Some(&entry_at(t + 4, "Pith", 0.6, false)))
            .unwrap();
        book.finish_request("direct", Some(&entry_at(t + 5, "Pith", 5.0, false)))
            .unwrap();
        book.finish_request("direct_none", None).unwrap();
        book.finish_request("direct_zero", Some(&entry_at(t + 4, "Pith", 0.0, false)))
            .unwrap();

        // 估值为 0，后续结清有金额则照记
        book.begin_request("zero", &entry_at(t + 5, "Pith", 0.0, true))
            .unwrap();
        book.finish_request("zero", Some(&entry_at(t + 5, "Pith", 0.3, false)))
            .unwrap();

        // 非法估值和非法实际值报 InvalidInput
        for bad in [-0.1, f64::NAN, f64::INFINITY] {
            assert_eq!(
                book.begin_request("bad", &entry_at(t, "Pith", bad, true))
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::InvalidInput
            );
            assert_eq!(
                book.finish_request("bad", Some(&entry_at(t, "Pith", bad, false)))
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::InvalidInput
            );
        }
        assert_eq!(
            book.begin_request("", &entry_at(t, "Pith", 0.1, true))
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );

        let entries = book.entries(UNIX_EPOCH);
        let summary: Vec<(u64, &str, bool, f64)> = entries
            .iter()
            .map(|e| (e.at, e.app.as_str(), e.estimated, (e.usd * 100.0).round()))
            .collect();
        assert_eq!(
            summary,
            vec![
                (t, "Pith", false, 80.0),
                (t + 1, "Pith", false, 20.0),
                (t + 2, "Pith", false, 40.0),
                (t + 4, "Pith", false, 60.0),
                (t + 5, "Pith", false, 30.0),
            ]
        );
        assert!((book.spent(now) - 2.3).abs() < MONEY_EPS);

        // Ledger::Off 直接成功
        let off = Ledger::Off.book("audio", "bailian");
        off.begin_request("x", &entry_at(t, "Pith", 1.0, true))
            .unwrap();
        off.finish_request("x", Some(&entry_at(t, "Pith", 1.0, false)))
            .unwrap();
    }

    #[test]
    fn finish_request_reports_the_difference_once() {
        let (_dir, ledger) = temp();
        let book = ledger.book("audio", "bailian");
        let t = unix(SystemTime::now());
        let diff = |units: f64, usd: f64| Settled {
            first: true,
            units,
            usd,
        };
        for (id, estimate, actual, expected) in [
            ("less", 0.5, Some(0.25), diff(-25.0, -0.25)),
            ("revoked", 0.5, None, diff(-50.0, -0.5)),
            ("free", 0.0, Some(0.0), diff(0.0, 0.0)),
        ] {
            let actual = actual.map(|usd| entry_at(t, "Pith", usd, false));
            book.begin_request(id, &entry_at(t, "Pith", estimate, true))
                .unwrap();
            assert_eq!(book.finish_request(id, actual.as_ref()).unwrap(), expected);
            assert_eq!(
                book.finish_request(id, actual.as_ref()).unwrap(),
                Settled::default()
            );
        }
        // 没有估值行：差额就是实际
        let actual = entry_at(t, "Pith", 0.5, false);
        for book in [&book, &Ledger::Off.book("audio", "bailian")] {
            assert_eq!(
                book.finish_request("direct", Some(&actual)).unwrap(),
                diff(50.0, 0.5)
            );
        }
        assert_eq!(book.entries(UNIX_EPOCH).len(), 2);
    }

    #[test]
    fn finish_request_within_gives_up_and_keeps_the_estimate() {
        let (_dir, ledger) = temp();
        let book = ledger.book("audio", "bailian");
        let now = SystemTime::now();
        book.begin_request("live", &entry_at(unix(now), "Pith", 0.5, true))
            .unwrap();
        let actual = entry_at(unix(now), "Pith", 0.25, false);
        let lock = File::open(book.path().unwrap()).unwrap();
        lock.lock().unwrap();
        let start = Instant::now();
        let err = book
            .finish_request_within("live", Some(&actual), Duration::from_millis(200))
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
        assert!(start.elapsed() < Duration::from_secs(1));
        drop(lock);
        assert_eq!(book.spent(now), 0.5);
        assert!(book.finish_request("live", Some(&actual)).unwrap().first);
        assert_eq!(book.spent(now), 0.25);
    }

    #[test]
    fn waiting_for_a_lock_stops_when_told_and_changes_nothing() {
        let (_dir, ledger) = temp();
        let book = ledger.book("audio", "bailian");
        let now = SystemTime::now();
        let wait = Duration::from_millis(50);
        let entry = entry_at(unix(now), "Pith", 0.5, true);
        let mut hold = book.hold_at(2.0, false, now).unwrap();
        book.begin_request("one", &entry).unwrap();

        let files = [book.path().unwrap().to_owned(), book.holds_path().unwrap()];
        let locks = files.map(|path| {
            let file = File::open(path).unwrap();
            file.lock().unwrap();
            file
        });
        let start = Instant::now();
        let busy = |e: io::Error| assert_eq!(e.kind(), io::ErrorKind::WouldBlock);
        busy(book.begin_request_within("two", &entry, wait).unwrap_err());
        for result in [
            hold.renew_within(now, wait),
            hold.settle_within(1.0, now, wait),
        ] {
            let Err(HoldError::Io(e)) = result else {
                panic!("{result:?}")
            };
            busy(e);
        }
        drop(locks);
        assert_eq!((book.spent(now), book.held(now)), (0.5, 2.0));
        hold.settle_within(1.0, now, wait).unwrap();
        assert_eq!(book.held(now), 1.0);

        let lock = File::open(book.holds_path().unwrap()).unwrap();
        lock.lock().unwrap();
        hold.release_within(wait);
        assert!(start.elapsed() < Duration::from_millis(900));
        drop(lock);
        assert_eq!(book.held(now), 1.0, "等不到就留着");
        let hold = book.hold_at(0.5, false, now).unwrap();
        hold.release_within(wait);
        assert_eq!(book.held(now), 1.0);
    }

    #[test]
    fn spending_recorded_before_the_clock_went_back_still_counts() {
        let (_dir, ledger) = temp();
        let book = ledger.book("audio", "bailian");
        let now = SystemTime::now();
        let hold = book.hold_at(2.0, false, now).unwrap();
        book.begin_request("r", &entry_at(unix(now), "Pith", 19.0, true))
            .unwrap();
        drop(hold);
        let earlier = now - Duration::from_secs(3600);
        assert!(matches!(
            book.hold_at(2.0, false, earlier),
            Err(Why::Day { .. })
        ));
    }

    #[test]
    fn pending_request_time_uses_begin_across_window_boundaries() {
        let (_dir, ledger) = temp();
        let book = ledger.book("audio", "bailian");
        let now = UNIX_EPOCH + Duration::from_secs(10 * 24 * 3600);
        let window_start = now - WINDOW;
        let ws = unix(window_start);
        let now_s = unix(now);

        // 估值在窗口外（早 1 秒），结清时间在窗口内 → 算窗口外
        book.begin_request("outside", &entry_at(ws - 1, "Pith", 1.0, true))
            .unwrap();
        book.finish_request("outside", Some(&entry_at(now_s - 60, "Pith", 1.5, false)))
            .unwrap();
        assert_eq!(book.spent(now), 0.0);
        assert!(book.entries(window_start).is_empty());
        assert_eq!(book.entries(UNIX_EPOCH)[0].at, ws - 1);

        // 反过来：估值刚好在窗口下界内，结清在 now 之后 → 算窗口内
        book.begin_request("edge_in", &entry_at(ws, "Pith", 0.5, true))
            .unwrap();
        book.finish_request("edge_in", Some(&entry_at(now_s + 120, "Pith", 0.7, false)))
            .unwrap();
        assert!((book.spent(now) - 0.7).abs() < MONEY_EPS);

        // 估值刚好在 now 上界，结清时间早于窗口 → 算窗口内
        book.begin_request("edge_now", &entry_at(now_s, "Pith", 0.4, true))
            .unwrap();
        book.finish_request("edge_now", Some(&entry_at(ws - 100, "Pith", 0.3, false)))
            .unwrap();
        assert!((book.spent(now) - 1.0).abs() < MONEY_EPS);

        // 估值在 now 之后 1 秒（系统时间拨回过）→ 照算
        book.begin_request("future", &entry_at(now_s + 1, "Pith", 2.0, true))
            .unwrap();
        book.finish_request("future", Some(&entry_at(now_s - 30, "Pith", 2.0, false)))
            .unwrap();
        assert!((book.spent(now) - 3.0).abs() < MONEY_EPS);

        // 即使文件里 done 行自带窗口内时间，load 也会先按编号合并再按 begin 时间筛
        let mut f = OpenOptions::new()
            .append(true)
            .open(book.path().unwrap())
            .unwrap();
        let manual_begin = LedgerLine {
            entry: entry_at(ws - 10, "Pith", 1.0, true),
            request: Some("manual".into()),
            done: false,
        };
        let manual_done = LedgerLine {
            entry: entry_at(now_s - 10, "Pith", 0.5, false),
            request: Some("manual".into()),
            done: true,
        };
        append_serialized(&mut f, &manual_begin, false).unwrap();
        append_serialized(&mut f, &manual_done, false).unwrap();
        assert!((book.spent(now) - 3.0).abs() < MONEY_EPS);
    }

    #[test]
    fn old_ledger_reader_reads_new_format_with_exact_net_and_conservative_threshold() {
        let (_dir, ledger) = temp();
        let book = ledger.book("audio", "bailian");
        let now = UNIX_EPOCH + Duration::from_secs(10 * 24 * 3600);
        let t = unix(now) - 600;
        let outside = unix(now - WINDOW) - 10;

        book.record(&entry_at(t, "Pith", 18.0, false)).unwrap();
        // 未结清 0.5
        book.begin_request("open", &entry_at(t + 1, "Pith", 0.5, true))
            .unwrap();
        // 结清变多 0.3 -> 0.5
        book.begin_request("up", &entry_at(t + 2, "Pith", 0.3, true))
            .unwrap();
        book.finish_request("up", Some(&entry_at(t + 20, "Pith", 0.5, false)))
            .unwrap();
        // 结清变少 0.8 -> 0.2（旧读法不计负数，多算 0.6）
        book.begin_request("down", &entry_at(t + 3, "Pith", 0.8, true))
            .unwrap();
        book.finish_request("down", Some(&entry_at(t + 30, "Pith", 0.2, false)))
            .unwrap();
        // 撤销 0.4 -> None（旧读法多算 0.4）
        book.begin_request("cancel", &entry_at(t + 4, "Pith", 0.4, true))
            .unwrap();
        book.finish_request("cancel", None).unwrap();
        // 窗口外记估值、窗口内结清：两行都沿用 begin.at，旧版本同样筛在窗口外
        book.begin_request("old_win", &entry_at(outside, "Pith", 2.0, true))
            .unwrap();
        book.finish_request("old_win", Some(&entry_at(t + 5, "Pith", 2.5, false)))
            .unwrap();

        let bytes = std::fs::read(book.path().unwrap()).unwrap();
        let non_empty_lines = bytes
            .split(|b| *b == b'\n')
            .filter(|l| !l.is_empty())
            .count();
        let old_all = old_load_entries(&bytes, 0);
        assert_eq!(old_all.len(), non_empty_lines, "旧版本逐行解析不能丢行");

        let since = unix(now - WINDOW);
        let old_window_net: f64 = old_load_entries(&bytes, since).iter().map(|e| e.usd).sum();
        let new_spent = book.spent(now);
        assert!((new_spent - 19.2).abs() < MONEY_EPS);
        assert!(
            (old_window_net - new_spent).abs() < MONEY_EPS,
            "旧读法净额应一致: old={old_window_net}, new={new_spent}"
        );

        let old_threshold_spent = old_spent(&bytes, now);
        assert!(
            (old_threshold_spent - 20.2).abs() < MONEY_EPS,
            "旧读法算门槛应为 20.2: {old_threshold_spent}"
        );
        assert!(old_threshold_spent >= new_spent - MONEY_EPS);
        // 新版本觉得还能花 0.5（19.2 + 0.5 <= 20），旧版本已超 20 会先问：只多不少
        assert_eq!(book.approval_at(Some(0.5), now), None);
        assert!(old_threshold_spent + 0.5 > DAY_LIMIT_USD);
    }

    #[test]
    fn half_written_last_line_does_not_swallow_next_write_in_ledger_or_holds() {
        let (_dir, ledger) = temp();
        let book = ledger.book("audio", "bailian");
        let now = SystemTime::now();
        let t = unix(now) - 30;
        let ledger_path = book.path().unwrap().to_path_buf();
        let holds_path = book.holds_path().unwrap();

        // 账本：record / begin / finish 前都有没换行的半行
        book.record(&entry_at(t, "Pith", 1.0, false)).unwrap();
        OpenOptions::new()
            .append(true)
            .open(&ledger_path)
            .unwrap()
            .write_all(br#"{"at":1,"app":"Pi"#)
            .unwrap();
        book.record(&entry_at(t + 1, "Pith", 0.5, false)).unwrap();
        assert!((book.spent(now) - 1.5).abs() < MONEY_EPS);

        OpenOptions::new()
            .append(true)
            .open(&ledger_path)
            .unwrap()
            .write_all(br#"{"at":2,"broken"#)
            .unwrap();
        book.begin_request("r1", &entry_at(t + 2, "Pith", 0.8, true))
            .unwrap();
        assert!((book.spent(now) - 2.3).abs() < MONEY_EPS);

        OpenOptions::new()
            .append(true)
            .open(&ledger_path)
            .unwrap()
            .write_all(br#"{"at":3,"half"#)
            .unwrap();
        book.finish_request("r1", Some(&entry_at(t + 3, "Pith", 0.6, false)))
            .unwrap();
        assert!((book.spent(now) - 2.1).abs() < MONEY_EPS);

        // 预占文件：hold / settle / drop 前都有没换行的半行，占额绝不会变成 0
        let mut h1 = book.hold_at(2.0, false, now).unwrap();
        OpenOptions::new()
            .append(true)
            .open(&holds_path)
            .unwrap()
            .write_all(br#"{"id":"broken","at":1"#)
            .unwrap();
        assert!((book.held(now) - 2.0).abs() < MONEY_EPS);

        let h2 = book.hold_at(1.0, false, now).unwrap();
        assert!((book.held(now) - 3.0).abs() < MONEY_EPS);

        OpenOptions::new()
            .append(true)
            .open(&holds_path)
            .unwrap()
            .write_all(br#"{"id":"half2"#)
            .unwrap();
        h1.settle_at(1.2, now).unwrap();
        assert!((book.held(now) - 2.2).abs() < MONEY_EPS);

        OpenOptions::new()
            .append(true)
            .open(&holds_path)
            .unwrap()
            .write_all(br#"{"id":"half3"#)
            .unwrap();
        drop(h1);
        assert!((book.held(now) - 1.0).abs() < MONEY_EPS);
        drop(h2);
        assert_eq!(book.held(now), 0.0);
    }

    #[test]
    fn concurrent_begin_finish_and_record_keep_exact_total_and_no_broken_lines() {
        let (_dir, ledger) = temp();
        let book = ledger.book("audio", "bailian");
        let now = UNIX_EPOCH + Duration::from_secs(10 * 24 * 3600);
        let t = unix(now) - 60;
        let barrier = std::sync::Barrier::new(12);

        std::thread::scope(|scope| {
            for worker in 0..8 {
                let book = book.clone();
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    for i in 0..10 {
                        let id = format!("req-{i}");
                        let est = entry_at(t + i, "Pith", (i + 1) as f64 * 0.2, true);
                        let act = entry_at(t + i, "Pith", (i + 1) as f64 * 0.1, false);
                        if worker % 2 == 0 {
                            match book.begin_request(&id, &est) {
                                Ok(()) => {}
                                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                                Err(e) => panic!("意外错误: {e}"),
                            }
                            book.finish_request(&id, Some(&act)).unwrap();
                        } else {
                            book.finish_request(&id, Some(&act)).unwrap();
                            match book.begin_request(&id, &est) {
                                Ok(()) => {}
                                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                                Err(e) => panic!("意外错误: {e}"),
                            }
                        }
                    }
                });
            }
            for _ in 0..4 {
                let book = book.clone();
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    for _ in 0..5 {
                        book.record(&entry_at(t, "Pomelo", 0.05, false)).unwrap();
                    }
                });
            }
        });

        let bytes = std::fs::read(book.path().unwrap()).unwrap();
        for line in bytes.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
            serde_json::from_slice::<LedgerLine>(line)
                .unwrap_or_else(|e| panic!("出现坏行 {:?}: {e}", String::from_utf8_lossy(line)));
        }
        // 10 个请求: (1+..+10)*0.1 = 5.5；4*5 条旧式 record: 1.0；合计 6.5
        assert!((book.spent(now) - 6.5).abs() < MONEY_EPS);
        assert_eq!(book.entries(UNIX_EPOCH).len(), 30);
    }

    #[test]
    fn hold_settle_reduces_renews_forbids_increase_and_zeroes_to_off() {
        let (_dir, ledger) = temp();
        let book = ledger.book("audio", "bailian");
        let t0 = UNIX_EPOCH + Duration::from_secs(10 * 24 * 3600);

        let mut hold = book.hold_at(3.0, false, t0).unwrap();
        assert_eq!(hold.state(), HoldState::Held);
        assert!((book.held(t0) - 3.0).abs() < MONEY_EPS);

        // 减到剩余
        hold.settle_at(2.0, t0).unwrap();
        assert!((book.held(t0) - 2.0).abs() < MONEY_EPS);

        // 重复调同一个数不多扣
        hold.settle_at(2.0, t0).unwrap();
        assert!((book.held(t0) - 2.0).abs() < MONEY_EPS);

        // 不能加、不能负、不能非有限
        for bad in [2.01, -0.01, f64::NAN, f64::INFINITY] {
            match hold.settle_at(bad, t0) {
                Err(HoldError::Io(e)) if e.kind() == io::ErrorKind::InvalidInput => {}
                other => panic!("对 {bad} 应报 InvalidInput，实际 {other:?}"),
            }
        }
        assert!((book.held(t0) - 2.0).abs() < MONEY_EPS);

        // 过了 HOLD_FOR 的一半续一次，再过一半（相对 t0 已满 HOLD_FOR）还算着
        let t1 = t0 + HOLD_FOR / 2;
        hold.renew_at(t1).unwrap();
        let t2 = t1 + HOLD_FOR / 2;
        assert!((book.held(t2) - 2.0).abs() < MONEY_EPS);
        assert_eq!(book.held(t1 + HOLD_FOR), 0.0);

        // 减到 0 划掉并变成 Off
        hold.settle_at(0.0, t2).unwrap();
        assert_eq!(hold.state(), HoldState::Off);
        assert_eq!(book.held(t2), 0.0);
        // Off 时再调 settle / renew 直接成功
        hold.settle_at(1.0, t2).unwrap();
        hold.renew_at(t2).unwrap();

        // 账本关掉或金额为 0 交回 Off
        let zero = book.hold_at(0.0, false, t0).unwrap();
        assert_eq!(zero.state(), HoldState::Off);
        let mut off = Ledger::Off
            .book("audio", "bailian")
            .hold_at(2.0, false, t0)
            .unwrap();
        assert_eq!(off.state(), HoldState::Off);
        off.settle_at(1.5, t0).unwrap();
    }

    #[test]
    fn contended_locks_timeout_and_drop_is_bounded() {
        let (_dir, ledger) = temp();
        let book = ledger.book("audio", "bailian");
        let hold = book.hold(1.0, true).unwrap();
        let path = book.holds_path().unwrap();
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        lock.lock().unwrap();
        let err = locked(&path, Duration::from_millis(50)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
        let start = Instant::now();
        let guard = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            drop(lock);
        });
        drop(hold);
        let elapsed = start.elapsed();
        guard.join().unwrap();
        assert!(elapsed < Duration::from_millis(1500), "{elapsed:?}");
    }

    #[test]
    fn future_hold_survives_clock_skew() {
        let (_dir, ledger) = temp();
        let book = ledger.book("audio", "bailian");
        let now = SystemTime::now();
        let _other = book
            .hold_at(19.0, true, now + Duration::from_secs(1))
            .unwrap();
        assert!(matches!(
            book.hold_at(2.0, false, now),
            Err(Why::Day { .. })
        ));
        assert_eq!(book.held(now), 19.0);
    }

    #[test]
    fn expired_last_hold_rechecks_daily_limit() {
        let (_dir, ledger) = temp();
        let book = ledger.book("audio", "bailian");
        let now = SystemTime::now();
        let mut hold = book.hold_at(2.0, false, now).unwrap();
        book.record(&at(now, 0, "test", 21.0)).unwrap();
        assert!(matches!(
            hold.settle_at(0.0, now + HOLD_FOR),
            Err(HoldError::Ask(Why::Day { .. }))
        ));
    }

    #[test]
    fn hold_settle_after_expiry_rejudges_unasked_without_touching_file_and_reholds_asked() {
        let (_dir, ledger) = temp();
        let book = ledger.book("audio", "bailian");
        let t0 = UNIX_EPOCH + Duration::from_secs(10 * 24 * 3600);
        let t1 = t0 + HOLD_FOR;
        book.record(&entry_at(unix(t0), "Pith", 17.0, false))
            .unwrap();

        let mut unasked = book.hold_at(2.0, false, t0).unwrap();
        let mut asked = book.hold_at(2.5, true, t0).unwrap();

        // 过期后别人占走 1.5：账本 17 + 别人 1.5 = 18.5
        let other = book.hold_at(1.5, false, t1).unwrap();
        let holds_path = book.holds_path().unwrap();
        let before_bytes = std::fs::read(&holds_path).unwrap();

        // 没问过的重判：18.5 + 2.0 > 20 → Ask，且预占文件一字节不变
        match unasked.settle_at(2.0, t1) {
            Err(HoldError::Ask(Why::Day { spent, usd })) => {
                assert!((spent - 18.5).abs() < MONEY_EPS);
                assert!((usd - 2.0).abs() < MONEY_EPS);
            }
            other => panic!("应报 Ask(Day)，实际 {other:?}"),
        }
        assert_eq!(std::fs::read(&holds_path).unwrap(), before_bytes);

        // 减到不超线的数就能重占
        unasked.settle_at(1.0, t1).unwrap();
        assert!((book.held(t1) - 2.5).abs() < MONEY_EPS);

        // 问过的过期后直接重占，即使已超 20
        asked.settle_at(2.5, t1).unwrap();
        assert!((book.held(t1) - 5.0).abs() < MONEY_EPS);

        // 避免 Drop 用真实当前时间把假时间测试文件清空前干扰（这里断言已做完）
        drop((unasked, asked, other));
    }

    #[test]
    fn hold_unwritable_reports_failed_and_io_keeping_old_id() {
        let (_dir, ledger) = temp();
        let book = ledger.book("audio", "bailian");
        let now = SystemTime::now();
        let holds_path = book.holds_path().unwrap();

        // 预占路径是目录（不可写）→ Failed，settle / renew 报 Io
        std::fs::create_dir_all(&holds_path).unwrap();
        let mut failed = book.hold_at(1.0, false, now).unwrap();
        assert_eq!(failed.state(), HoldState::Failed);
        assert!(matches!(failed.settle_at(0.5, now), Err(HoldError::Io(_))));
        assert!(matches!(failed.renew_at(now), Err(HoldError::Io(_))));
        std::fs::remove_dir(&holds_path).unwrap();

        // 占上之后预占文件变只读 → settle 报 Io，把手仍指旧编号
        let mut hold = book.hold_at(2.0, false, now).unwrap();
        assert_eq!(hold.state(), HoldState::Held);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let orig = std::fs::metadata(&holds_path).unwrap().permissions();
            std::fs::set_permissions(&holds_path, std::fs::Permissions::from_mode(0o444)).unwrap();
            let err = hold.settle_at(1.0, now);
            std::fs::set_permissions(&holds_path, orig).unwrap();
            assert!(matches!(err, Err(HoldError::Io(_))));
        }
        assert_eq!(hold.state(), HoldState::Held);
        assert!((book.held(now) - 2.0).abs() < MONEY_EPS);
        hold.settle_at(1.0, now).unwrap();
        assert!((book.held(now) - 1.0).abs() < MONEY_EPS);
        drop(hold);
        assert_eq!(book.held(now), 0.0);
    }

    #[test]
    fn old_hold_reader_never_sees_less_than_remaining_at_any_prefix() {
        let (_dir, ledger) = temp();
        let book = ledger.book("audio", "bailian");
        let now = SystemTime::now();
        let holds_path = book.holds_path().unwrap();

        let mut hold = book.hold_at(3.0, false, now).unwrap();
        let before_len = std::fs::read(&holds_path).unwrap().len();
        hold.settle_at(1.2, now).unwrap();
        let after = std::fs::read(&holds_path).unwrap();

        let mut saw_overlap = false;
        for cut in before_len..=after.len() {
            let seen = old_held(&after[..cut], unix(now));
            assert!(
                seen >= 1.2 - MONEY_EPS,
                "前缀 {cut}/{} 旧读法只看到 {seen}，少于真实剩余 1.2",
                after.len()
            );
            if (seen - 4.2).abs() < MONEY_EPS {
                saw_overlap = true;
            }
        }
        assert!(saw_overlap, "应先写新占额再划掉旧占额");
        assert!((old_held(&after, unix(now)) - 1.2).abs() < MONEY_EPS);
        drop(hold);
    }

    #[test]
    fn concurrent_holds_settle_to_exact_total() {
        let (_dir, ledger) = temp();
        let book = ledger.book("audio", "bailian");
        let now = SystemTime::now();
        let holds: Vec<Hold> = (0..8)
            .map(|_| book.hold_at(2.0, true, now).unwrap())
            .collect();
        assert!((book.held(now) - 16.0).abs() < MONEY_EPS);

        let barrier = std::sync::Barrier::new(8);
        let settled: Vec<Hold> = std::thread::scope(|scope| {
            let tasks: Vec<_> = holds
                .into_iter()
                .enumerate()
                .map(|(i, mut hold)| {
                    let barrier = &barrier;
                    scope.spawn(move || {
                        barrier.wait();
                        hold.settle_at(1.5, now).unwrap();
                        hold.settle_at(1.0, now).unwrap();
                        if i < 6 {
                            hold.settle_at(0.5, now).unwrap();
                        } else {
                            hold.settle_at(0.0, now).unwrap();
                        }
                        hold
                    })
                })
                .collect();
            tasks.into_iter().map(|t| t.join().unwrap()).collect()
        });

        assert!((book.held(now) - 3.0).abs() < MONEY_EPS);
        assert_eq!(settled[0].state(), HoldState::Held);
        assert_eq!(settled[6].state(), HoldState::Off);
        drop(settled);
        assert_eq!(book.held(now), 0.0);
    }
}
