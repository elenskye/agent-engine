//! 按调用方设置工具开关，记录调用并汇总用量。默认规则由 engine-cli 提供。

use crate::{
    spend::{ASK_ABOVE_USD, DAY_LIMIT_USD, Ledger, WINDOW, append_line, unix},
    tool::{Cost, ToolSpec, Writes},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader},
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallerKind {
    App,
    Agent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Caller {
    pub id: String,
    pub name: String,
    pub kind: CallerKind,
}

const CALLERS: &[(&str, &str, CallerKind)] = &[
    ("pith", "Pith", CallerKind::App),
    ("pomelo", "Pomelo", CallerKind::App),
    ("claude", "Claude", CallerKind::Agent),
    ("chatgpt", "ChatGPT", CallerKind::Agent),
    ("gemini", "Gemini", CallerKind::Agent),
    ("agy", "AGY", CallerKind::Agent),
    ("muse", "Muse", CallerKind::Agent),
    ("other", "其他", CallerKind::Agent),
];

/// context 明写时用编号，否则按 App 名识别。
pub(crate) fn identify<'a>(caller: Option<&'a str>, app: &str) -> Result<&'a str, &'static str> {
    match caller {
        Some(id) if CALLERS.iter().any(|(known, ..)| id == *known) => Ok(id),
        Some(_) => Err("不认得这个调用方编号。"),
        None if app.starts_with("Pith") => Ok("pith"),
        None if app.starts_with("Pomelo") => Ok("pomelo"),
        None => Ok("other"),
    }
}

pub enum Target<'a> {
    All,
    Engine(&'a str),
    Metered,
    Writes,
    Tools(&'a [&'a str]),
}

pub struct Rule<'a> {
    pub callers: &'a [&'a str],
    pub target: Target<'a>,
    pub on: bool,
}

impl Rule<'_> {
    fn matches(&self, caller: &str, tool: &ToolSpec) -> bool {
        self.callers.contains(&caller)
            && match self.target {
                Target::All => true,
                Target::Engine(engine) => engine_of(&tool.name) == engine,
                Target::Metered => matches!(tool.cost, Cost::Metered { .. }),
                Target::Writes => tool.effects.writes == Writes::NewBytes,
                Target::Tools(names) => names.contains(&tool.name.as_str()),
            }
    }
}

pub(crate) fn engine_of(tool: &str) -> &str {
    tool.split_once('_').map_or(tool, |(engine, _)| engine)
}

fn default_on(caller: &str, tool: &ToolSpec, rules: &[Rule<'_>]) -> bool {
    rules
        .iter()
        .rev()
        .find(|rule| rule.matches(caller, tool))
        .is_none_or(|rule| rule.on)
}

const SWITCH_VERSION: u32 = 1;
const SWITCH_WARNING: &str = "开关文件读不了，现在用的是默认值。";

#[derive(Serialize, Deserialize)]
struct SwitchFile {
    version: u32,
    callers: BTreeMap<String, BTreeMap<String, bool>>,
}

#[derive(Default)]
pub(crate) struct Switches {
    callers: BTreeMap<String, BTreeMap<String, bool>>,
    warning: Option<&'static str>,
}

impl Switches {
    pub(crate) fn load(ledger: &Ledger) -> Self {
        ledger.base().map_or_else(Self::default, |base| {
            Self::read(&base.join("engine/callers.json")).unwrap_or(Self {
                warning: Some(SWITCH_WARNING),
                ..Self::default()
            })
        })
    }

    fn read(path: &Path) -> io::Result<Self> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e),
        };
        Ok(match serde_json::from_slice::<SwitchFile>(&bytes) {
            Ok(mut file) if file.version == SWITCH_VERSION => {
                for tools in file.callers.values_mut() {
                    for &(old, new) in crate::tool::RENAMED {
                        if let Some(on) = tools.remove(old) {
                            tools.entry(new.into()).or_insert(on);
                        }
                    }
                }
                Self {
                    callers: file.callers,
                    warning: None,
                }
            }
            _ => Self {
                callers: BTreeMap::new(),
                warning: Some(SWITCH_WARNING),
            },
        })
    }

    pub(crate) fn update(
        ledger: &Ledger,
        change: impl FnOnce(&mut Self),
    ) -> Result<Self, &'static str> {
        let base = ledger.base().ok_or("没有启用开关文件，不能修改。")?;
        let dir = base.join("engine");
        let save = || -> io::Result<Self> {
            fs::create_dir_all(&dir)?;
            // 写者串行读改写，读者只读原子替换后的文件。
            let lock = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .open(dir.join("callers.lock"))?;
            lock.lock()?;
            let path = dir.join("callers.json");
            let mut switches = Self::read(&path)?;
            change(&mut switches);
            // 改名前的版本可能还在用这份文件，它只认旧名、也只删旧名：存旧名一份，存两份会互相盖掉
            let mut stored = switches.callers.clone();
            for tools in stored.values_mut() {
                for &(old, new) in crate::tool::RENAMED {
                    if let Some(on) = tools.remove(new) {
                        tools.insert(old.into(), on);
                    }
                }
            }
            let file = SwitchFile {
                version: SWITCH_VERSION,
                callers: stored,
            };
            let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
            serde_json::to_writer_pretty(tmp.as_file_mut(), &file)?;
            tmp.persist(path)?;
            Ok(Self {
                callers: switches.callers,
                warning: None,
            })
        };
        save().map_err(|_| "开关文件写不进去。")
    }

    pub(crate) fn set(&mut self, caller: &str, tool: &ToolSpec, on: bool, rules: &[Rule<'_>]) {
        if on != default_on(caller, tool, rules) {
            self.callers
                .entry(caller.into())
                .or_default()
                .insert(tool.name.clone(), on);
        } else if let Some(tools) = self.callers.get_mut(caller) {
            tools.remove(&tool.name);
            if tools.is_empty() {
                self.callers.remove(caller);
            }
        }
    }

    pub(crate) fn reset(&mut self, caller: Option<&str>) {
        if let Some(caller) = caller {
            self.callers.remove(caller);
        } else {
            self.callers.clear();
        }
    }

    fn cell(&self, caller: &str, tool: &ToolSpec, rules: &[Rule<'_>]) -> SwitchCell {
        let default = default_on(caller, tool, rules);
        let on = self
            .callers
            .get(caller)
            .and_then(|tools| tools.get(&tool.name))
            .copied()
            .unwrap_or(default);
        SwitchCell { on, default }
    }

    pub(crate) fn disabled<'a>(
        &self,
        caller: &str,
        tools: impl IntoIterator<Item = &'a ToolSpec>,
        rules: &[Rule<'_>],
    ) -> BTreeSet<String> {
        tools
            .into_iter()
            .filter(|tool| !self.cell(caller, tool, rules).on)
            .map(|tool| tool.name.clone())
            .collect()
    }

    pub(crate) fn report<'a>(
        &self,
        tools: impl IntoIterator<Item = &'a ToolSpec>,
        rules: &[Rule<'_>],
    ) -> CallerReport {
        CallerReport {
            callers: CALLERS
                .iter()
                .map(|&(id, name, kind)| Caller {
                    id: id.into(),
                    name: name.into(),
                    kind,
                })
                .collect(),
            tools: tools
                .into_iter()
                .map(|tool| ToolSwitches {
                    name: tool.name.clone(),
                    engine: engine_of(&tool.name).into(),
                    title: tool.title.clone(),
                    writes: tool.effects.writes,
                    cost: tool.cost.clone(),
                    network: tool.effects.network,
                    callers: CALLERS
                        .iter()
                        .map(|&(id, ..)| (id.into(), self.cell(id, tool, rules)))
                        .collect(),
                })
                .collect(),
            warning: self.warning.map(str::to_owned),
        }
    }
}

/// `engine callers` 交回的完整设置表。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CallerReport {
    pub callers: Vec<Caller>,
    pub tools: Vec<ToolSwitches>,
    pub warning: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolSwitches {
    pub name: String,
    pub engine: String,
    pub title: String,
    pub writes: Writes,
    pub cost: Cost,
    pub network: bool,
    pub callers: BTreeMap<String, SwitchCell>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitchCell {
    pub on: bool,
    pub default: bool,
}

const DAY: u64 = 86_400;
const MONTH: Duration = Duration::from_secs(30 * DAY);
const RETAIN: Duration = Duration::from_secs(32 * DAY);

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct CallEntry {
    pub t: String,
    pub caller: String,
    pub app: String,
    pub tool: String,
    pub outcome: String,
    pub ms: u64,
    pub usd: f64,
}

impl CallEntry {
    pub(crate) fn record(&self, ledger: &Ledger, now: SystemTime) {
        let Some(base) = ledger.base() else {
            return;
        };
        let dir = base.join("engine/calls");
        let write = || -> io::Result<()> {
            fs::create_dir_all(&dir)?;
            let path = dir.join(format!("{}.jsonl", &self.t[..10]));
            let mut options = OpenOptions::new();
            options.append(true);
            let file = match options.clone().create_new(true).open(&path) {
                Ok(file) => {
                    if let Some(cutoff) = now.checked_sub(RETAIN) {
                        let cutoff = utc_timestamp(cutoff);
                        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
                            let name = entry.file_name();
                            if let Some(date) = name.to_str().and_then(|n| n.strip_suffix(".jsonl"))
                                && date < &cutoff[..10]
                                && valid_date(date)
                            {
                                let _ = fs::remove_file(entry.path());
                            }
                        }
                    }
                    file
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => options.open(path)?,
                Err(e) => return Err(e),
            };
            append_line(file, self)
        };
        let _ = write();
    }
}

/// `engine usage` 交回的用量。工具和调用方都有合计，工具下另有各调用方的用量。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UsageReport {
    pub tools: BTreeMap<String, ToolUsage>,
    pub callers: BTreeMap<String, Windows>,
    pub services: Vec<ServiceUsage>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolUsage {
    pub total: Windows,
    pub callers: BTreeMap<String, Windows>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Windows {
    pub last_24h: Counts,
    pub last_30d: Counts,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Counts {
    pub calls: u64,
    pub errors: u64,
    pub usd: f64,
}

impl Windows {
    fn add(&mut self, call: &CallEntry, last_day: bool) {
        let add = |counts: &mut Counts| {
            counts.calls += 1;
            counts.errors += u64::from(!matches!(call.outcome.as_str(), "ok" | "quote"));
            counts.usd += call.usd;
        };
        add(&mut self.last_30d);
        if last_day {
            add(&mut self.last_24h);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ServiceUsage {
    pub engine: String,
    pub service: String,
    pub last_24h_usd: f64,
    pub ask_above_usd: f64,
    pub day_limit_usd: f64,
}

impl UsageReport {
    pub(crate) fn read<'a>(
        ledger: &Ledger,
        tools: impl IntoIterator<Item = &'a ToolSpec>,
        now: SystemTime,
    ) -> Self {
        let mut services = BTreeSet::new();
        let caller_totals: BTreeMap<_, _> = CALLERS
            .iter()
            .map(|&(id, ..)| (id.to_owned(), Windows::default()))
            .collect();
        let mut report = Self {
            tools: tools
                .into_iter()
                .map(|tool| {
                    if let Cost::Metered { service, .. } = &tool.cost {
                        services.insert((engine_of(&tool.name), service.as_str()));
                    }
                    for rate in &tool.rates {
                        services.insert((engine_of(&tool.name), rate.service.as_str()));
                    }
                    (
                        tool.name.clone(),
                        ToolUsage {
                            total: Windows::default(),
                            callers: caller_totals.clone(),
                        },
                    )
                })
                .collect(),
            callers: caller_totals.clone(),
            services: services
                .into_iter()
                .map(|(engine, service)| ServiceUsage {
                    engine: engine.into(),
                    service: service.into(),
                    last_24h_usd: ledger.book(engine, service).spent(now),
                    ask_above_usd: ASK_ABOVE_USD,
                    day_limit_usd: DAY_LIMIT_USD,
                })
                .collect(),
        };
        let Some(base) = ledger.base() else {
            return report;
        };
        let month = utc_timestamp(now.checked_sub(MONTH).unwrap_or(UNIX_EPOCH));
        let day = utc_timestamp(now.checked_sub(WINDOW).unwrap_or(UNIX_EPOCH));
        let now = utc_timestamp(now);
        let files = fs::read_dir(base.join("engine/calls"))
            .into_iter()
            .flatten();
        for entry in files.flatten() {
            let name = entry.file_name();
            let Some(date) = name.to_str().and_then(|n| n.strip_suffix(".jsonl")) else {
                continue;
            };
            if date < &month[..10] || date > &now[..10] || !valid_date(date) {
                continue;
            }
            let Ok(file) = File::open(entry.path()) else {
                continue;
            };
            for line in BufReader::new(file).split(b'\n').map_while(Result::ok) {
                let Ok(call) = serde_json::from_slice::<CallEntry>(&line) else {
                    continue;
                };
                if call.t < month || call.t > now || !valid_timestamp(&call.t, date) {
                    continue;
                }
                let Some(caller) = report.callers.get_mut(&call.caller) else {
                    continue;
                };
                let last_day = call.t >= day;
                caller.add(&call, last_day);
                let tool = report
                    .tools
                    .entry(call.tool.clone())
                    .or_insert_with(|| ToolUsage {
                        total: Windows::default(),
                        callers: caller_totals.clone(),
                    });
                tool.total.add(&call, last_day);
                tool.callers
                    .get_mut(&call.caller)
                    .unwrap()
                    .add(&call, last_day);
            }
        }
        report
    }
}

/// RFC 3339 的 UTC 时间，到秒。窗口和文件名都用同一格式比较。
pub fn utc_timestamp(at: SystemTime) -> String {
    let secs = unix(at);
    let (days, rest) = (secs / DAY, secs % DAY);
    // Howard Hinnant 的 civil_from_days。
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

fn valid_date(date: &str) -> bool {
    let Some((year, rest)) = date.split_once('-') else {
        return false;
    };
    let Some((month, day)) = rest.split_once('-') else {
        return false;
    };
    if year.len() != 4
        || month.len() != 2
        || day.len() != 2
        || ![year, month, day]
            .iter()
            .all(|part| part.bytes().all(|c| c.is_ascii_digit()))
    {
        return false;
    }
    let (Ok(year), Ok(month), Ok(day)) = (
        year.parse::<u32>(),
        month.parse::<u32>(),
        day.parse::<u32>(),
    ) else {
        return false;
    };
    let last = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => return false,
    };
    (1..=last).contains(&day)
}

fn valid_timestamp(t: &str, date: &str) -> bool {
    let Some(time) = t
        .strip_prefix(date)
        .and_then(|s| s.strip_prefix('T'))
        .and_then(|s| s.strip_suffix('Z'))
    else {
        return false;
    };
    let mut parts = time.split(':');
    [24, 60, 60].into_iter().all(|limit| {
        parts.next().is_some_and(|part| {
            part.len() == 2
                && part.bytes().all(|c| c.is_ascii_digit())
                && part.parse::<u32>().is_ok_and(|n| n < limit)
        })
    }) && parts.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spend::Entry;
    use serde_json::{Value, json};
    use std::io::Write;

    fn demo_tool() -> ToolSpec {
        serde_json::from_str(include_str!("../examples/demo/tools/demo_meter.json")).unwrap()
    }

    #[test]
    fn caller_id_takes_precedence_over_the_app() {
        assert_eq!(identify(Some("claude"), "Pith MCP"), Ok("claude"));
        assert!(identify(Some("Claude"), "Pith MCP").is_err());
        assert!(identify(Some(""), "Pomelo").is_err());
        assert_eq!(identify(None, "Pith Dev"), Ok("pith"));
        assert_eq!(identify(None, "Pomelo 2"), Ok("pomelo"));
        assert_eq!(identify(None, "pith"), Ok("other"));
        assert_eq!(identify(None, "命令行"), Ok("other"));
    }

    #[test]
    fn the_last_matching_rule_wins() {
        let tool = demo_tool();
        let rules = [
            Rule {
                callers: &["pith"],
                target: Target::All,
                on: false,
            },
            Rule {
                callers: &["pith"],
                target: Target::Engine("demo"),
                on: true,
            },
            Rule {
                callers: &["pith"],
                target: Target::Metered,
                on: false,
            },
            Rule {
                callers: &["pith"],
                target: Target::Writes,
                on: true,
            },
            Rule {
                callers: &["pith"],
                target: Target::Tools(&["demo_meter"]),
                on: true,
            },
        ];
        assert!(default_on("pith", &tool, &[]));
        assert!(!default_on("pith", &tool, &rules[..1]));
        assert!(default_on("pith", &tool, &rules[..2]));
        assert!(!default_on("pith", &tool, &rules[..4]));
        assert!(default_on("pith", &tool, &rules));
        assert!(default_on("other", &tool, &rules));
        let mut writes = tool;
        writes.effects.writes = Writes::NewBytes;
        assert!(default_on("pith", &writes, &rules[..4]));
    }

    #[test]
    fn only_changed_cells_are_written_and_unknown_names_survive() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::At(dir.path().into());
        let tool = demo_tool();
        let path = dir.path().join("engine/callers.json");
        assert!(Switches::load(&ledger).cell("pith", &tool, &[]).on);
        fs::create_dir(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#"{"version":1,"callers":{"claude":{"future_tool":true}}}"#,
        )
        .unwrap();
        let changed = Switches::update(&ledger, |s| s.set("pith", &tool, false, &[])).unwrap();
        assert_eq!(
            changed.disabled("pith", [&tool], &[]),
            BTreeSet::from([tool.name.clone()])
        );
        let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            saved,
            json!({"version": 1, "callers":{"pith":{"demo_meter":false},"claude":{"future_tool":true}}})
        );
        Switches::update(&ledger, |s| s.set("pith", &tool, true, &[])).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            saved,
            json!({"version": 1, "callers":{"claude":{"future_tool":true}}})
        );

        fs::write(
            &path,
            r#"{"version":2,"callers":{"pith":{"demo_meter":false}}}"#,
        )
        .unwrap();
        let defaults = Switches::load(&ledger);
        assert_eq!(defaults.warning, Some(SWITCH_WARNING));
        assert!(defaults.cell("pith", &tool, &[]).on);
        let reset = Switches::update(&ledger, |s| s.reset(None)).unwrap();
        assert!(reset.warning.is_none());
        assert!(reset.callers.is_empty());
        assert!(Switches::update(&Ledger::Off, |s| s.reset(None)).is_err());
    }

    fn event(at: SystemTime, caller: &str, outcome: &str, usd: f64) -> CallEntry {
        CallEntry {
            t: utc_timestamp(at),
            caller: caller.into(),
            app: "Pith".into(),
            tool: "demo_meter".into(),
            outcome: outcome.into(),
            ms: 10,
            usd,
        }
    }

    #[test]
    fn first_call_of_the_utc_day_prunes_only_expired_date_files() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::At(dir.path().into());
        let calls = dir.path().join("engine/calls");
        fs::create_dir_all(&calls).unwrap();
        for name in [
            "1970-01-01.jsonl",
            "1970-01-02.jsonl",
            "1970-02-31.jsonl",
            "notes.jsonl",
        ] {
            fs::write(calls.join(name), "").unwrap();
        }
        let at = UNIX_EPOCH + Duration::from_secs(33 * DAY + 93);
        assert_eq!(utc_timestamp(at), "1970-02-03T00:01:33Z");
        event(at, "pith", "ok", 0.0).record(&ledger, at);
        assert!(!calls.join("1970-01-01.jsonl").exists());
        assert!(calls.join("1970-01-02.jsonl").exists());
        assert!(calls.join("1970-02-31.jsonl").exists());
        assert!(calls.join("notes.jsonl").exists());
        fs::write(calls.join("1970-01-01.jsonl"), "").unwrap();
        event(at, "pith", "ok", 0.0).record(&ledger, at);
        assert!(calls.join("1970-01-01.jsonl").exists());
        assert_eq!(
            fs::read_to_string(calls.join("1970-02-03.jsonl"))
                .unwrap()
                .lines()
                .count(),
            2
        );
    }

    #[test]
    fn usage_has_rolling_windows_and_service_totals_from_the_ledger() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::At(dir.path().into());
        let now = UNIX_EPOCH + Duration::from_secs(60 * DAY + 120);
        for (at, id, outcome, usd) in [
            (now - MONTH - Duration::from_secs(1), "claude", "ok", 1.0),
            (now - MONTH, "claude", "disabled", 0.0),
            (now - WINDOW - Duration::from_secs(1), "pith", "file", 0.25),
            (now - WINDOW, "pith", "ok", 0.5),
            (now, "claude", "quote", 0.0),
            (now + Duration::from_secs(1), "claude", "ok", 1.0),
        ] {
            event(at, id, outcome, usd).record(&ledger, at);
        }
        let calls = dir.path().join("engine/calls");
        let mut today = OpenOptions::new()
            .append(true)
            .open(calls.join("1970-03-02.jsonl"))
            .unwrap();
        today.write_all(b"not-json\n\xff\n").unwrap();
        let mut invalid = event(now, "claude", "ok", 1.0);
        invalid.t = "1970-03-02T00:00:99Z".into();
        append_line(today, &invalid).unwrap();

        let tool = demo_tool();
        let Cost::Metered { service, .. } = &tool.cost else {
            panic!("计费样本")
        };
        let book = ledger.book("demo", service);
        for (app, since, usd) in [
            ("Pith", 1, 1.25),
            ("Pomelo", DAY, 2.25),
            ("Pith", DAY + 1, 4.0),
        ] {
            book.record(&Entry {
                at: unix(now) - since,
                app: app.into(),
                service: service.clone(),
                unit: "次".into(),
                units: 1.0,
                usd,
                estimated: false,
            })
            .unwrap();
        }
        let report = UsageReport::read(&ledger, [&tool, &tool], now);
        let stats = &report.tools["demo_meter"];
        assert_eq!(
            stats.total.last_24h,
            Counts {
                calls: 2,
                errors: 0,
                usd: 0.5
            }
        );
        assert_eq!(
            stats.total.last_30d,
            Counts {
                calls: 4,
                errors: 2,
                usd: 0.75
            }
        );
        assert_eq!(
            stats.callers["pith"].last_30d,
            Counts {
                calls: 2,
                errors: 1,
                usd: 0.75
            }
        );
        assert_eq!(stats.callers["pith"], report.callers["pith"]);
        assert_eq!(stats.callers["claude"].last_30d.errors, 1);
        assert_eq!(stats.callers["pomelo"], Windows::default());
        assert_eq!(
            report.services,
            [ServiceUsage {
                engine: "demo".into(),
                service: service.clone(),
                last_24h_usd: 3.5,
                ask_above_usd: ASK_ABOVE_USD,
                day_limit_usd: DAY_LIMIT_USD,
            }]
        );
    }
}
