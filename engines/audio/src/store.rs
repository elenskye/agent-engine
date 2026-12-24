//! 逐字稿留底。设置锁串行提交，录音锁保护读取和清理。

mod disk;
#[cfg(test)]
pub(crate) mod tests;
mod work;

use crate::{
    Error,
    time::{Frame, Origin},
    transcript::{Precision, Segment},
};
#[cfg(any(test, feature = "samples"))]
pub use disk::Point as FaultPoint;
#[cfg(feature = "cloud")]
pub(crate) use disk::Point as PaidPoint;
use disk::{Point, entries, lock, read_json, sync_dir};
use engine_core::spend::Ledger;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
pub use work::{Draft, Work};

pub const FORMAT: u32 = 1;

/// 顺序读文件计算录音指纹，监测处理期间的变化。
pub fn fingerprint_file(path: &Path, cancel: &crate::Cancel) -> Result<String, Error> {
    let source = Source::read(path)?;
    if source.bytes > crate::limits::MAX_FILE_BYTES {
        return Err(Error::TooLarge("文件超过 4 GB".into()));
    }
    let mut file = fs::File::open(path)?;
    let mut sha = Sha256::new();
    let mut buffer = [0u8; 65536];
    loop {
        cancel.check()?;
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        sha.update(&buffer[..n]);
    }
    source.check(path)?;
    Ok(sha.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub recording: String,
    pub route: String,
    pub model: String,
    pub region: Option<String>,
    pub language: Option<String>,
    pub track: u32,
    /// 整条为 None；其余是 Track::normalize 得到的绝对帧范围。
    pub range: Option<[Frame; 2]>,
    pub speakers: bool,
    pub speaker_count: Option<u8>,
}

impl Settings {
    pub fn normalized(&self) -> Self {
        let mut s = self.clone();
        if s.language.as_deref() == Some("auto") {
            s.language = None;
        }
        s
    }
    pub fn fingerprint(&self) -> String {
        // 字段顺序及 null 的写法由 Settings 和固定指纹测试约束。
        Sha256::digest(serde_json::to_vec(&self.normalized()).expect("settings JSON"))
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub bytes: u64,
    pub modified_ns: i128,
}
impl Source {
    pub fn read(path: &Path) -> Result<Self, Error> {
        let m = fs::metadata(path)?;
        let modified_ns = match m.modified()?.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_nanos() as i128,
            Err(e) => -(e.duration().as_nanos() as i128),
        };
        Ok(Self {
            bytes: m.len(),
            modified_ns,
        })
    }
    pub fn check(self, path: &Path) -> Result<(), Error> {
        if Self::read(path).ok() == Some(self) {
            Ok(())
        } else {
            Err(Error::Changed)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Running,
    Done,
}

/// 不认识的字段（即使 format 相同）也拒读、拒写、保留原件。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub format: u32,
    pub settings: Settings,
    pub merge_version: u32,
    pub precision: Precision,
    pub version: u32,
    pub status: Status,
    pub source: Source,
    pub pieces: u32,
    pub committed: u64,
    /// Unix 时间，毫秒。
    pub created: u64,
    pub finished: Option<u64>,
    pub speakers: u32,
    pub covers: [u64; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud: Option<Cloud>,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cloud {
    pub requests: Vec<Paid>,
    pub upload: Option<Upload>,
    /// 百炼说转成功了、结果还没取回来的：请求编号 → 用量。报了准数的已经照它结清，估的等取回来再结。
    /// 对应的请求没了任务编号，就是再也取不到了。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub billed: BTreeMap<String, engine_core::call::Usage>,
    /// 取回的分句比全文少字，头一次交回完成稿时要提醒。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub short: bool,
}
impl Cloud {
    /// 这一笔现在能结清的用量。估的先不结，结了就改不了；任务没了、整版要删（`last`）才照估的结。
    pub(crate) fn owed<'a>(
        &'a self,
        paid: &'a Paid,
        last: bool,
    ) -> Option<&'a engine_core::call::Usage> {
        paid.answered.as_ref().or_else(|| {
            let known = self.billed.get(&paid.id)?;
            (last || paid.task.is_none() || !known.estimated).then_some(known)
        })
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Paid {
    pub id: String,
    pub piece: u32,
    pub estimate: engine_core::call::Usage,
    pub start_ms: u64,
    pub end_ms: u64,
    pub task: Option<String>,
    /// 有结局、等着结清的实际用量；确定没被受理的记 0。
    pub answered: Option<engine_core::call::Usage>,
    /// 按 token 收费的，提交那时输入、输出各多少美元一个。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_usd: Option<[f64; 2]>,
    /// 结果不明，用户同意过重发，在等同一片盖住的另几笔。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub agreed: bool,
    /// 百炼说转成功了、用量还没报齐的：到现在报过的。1.7.0 的状态里没有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported: Option<Reported>,
}
/// 文件转写里服务回报的用量，没报的是 `None`。
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reported {
    pub seconds: Option<f64>,
    /// 输入、输出 token。
    pub tokens: Option<[u64; 2]>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Upload {
    pub url: String,
    pub expires: u64,
    pub delay: Frame,
    pub frames: Frame,
}
impl State {
    pub fn id(&self) -> String {
        format!("{}-{}", &self.settings.fingerprint()[..12], self.version)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transcript {
    pub id: String,
    pub recording_sha256: String,
    pub route: String,
    pub model: String,
    pub language: Option<String>,
    pub track: u32,
    pub range: [u64; 2],
    pub speakers: bool,
    pub format: u32,
    pub segments: Vec<Segment>,
}
impl Transcript {
    pub fn from_state(state: &State, segments: Vec<Segment>, speakers: u32) -> Self {
        Self {
            id: state.id(),
            recording_sha256: state.settings.recording.clone(),
            route: state.settings.route.clone(),
            model: state.settings.model.clone(),
            language: state.settings.language.clone(),
            track: state.settings.track,
            range: state.covers,
            speakers: speakers > 0,
            format: FORMAT,
            segments,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finished {
    pub state: State,
    pub transcript: Transcript,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Version {
    Running(State),
    Done(Finished),
}
impl Version {
    pub fn state(&self) -> &State {
        match self {
            Self::Running(s) => s,
            Self::Done(f) => &f.state,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    pub origin: Origin,
    pub frames: Frame,
}
impl Track {
    pub fn normalize(
        self,
        start: Option<u64>,
        end: Option<u64>,
    ) -> Result<Option<[Frame; 2]>, Error> {
        if end == Some(0) || start.zip(end).is_some_and(|(a, b)| b <= a) {
            return Err(Error::BadArgs("结束时间须晚于开始时间".into()));
        }
        let a = start
            .filter(|&ms| ms > self.origin.ms(0))
            .map_or(0, |ms| self.origin.frame(ms).min(self.frames));
        let b = end
            .filter(|&ms| ms < self.origin.ms(self.frames))
            .map_or(self.frames, |ms| self.origin.frame(ms).min(self.frames));
        if start.is_none() && end.is_none() || a == 0 && b == self.frames && b > 0 {
            return Ok(None);
        }
        if b <= a {
            return Err(Error::BadArgs("所选范围没有音频".into()));
        }
        Ok(Some([a, b]))
    }
}

/// 清理一份录音：几份删了、几份留下（有没了结的付费请求，或状态读不懂）、几份正在用没碰。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cleared {
    pub removed: usize,
    pub kept: usize,
    pub busy: usize,
}

#[derive(Clone, Debug)]
pub struct Listing {
    pub recording: String,
    pub versions: usize,
    /// 清理的结果；只列清单时都是 0。
    pub cleared: Cleared,
    pub duration_ms: u64,
    pub routes: Vec<String>,
    pub last_used: SystemTime,
}

#[cfg(any(test, feature = "samples"))]
type FaultHook = dyn Fn(FaultPoint) -> Result<(), Error> + Send + Sync;

#[derive(Clone)]
pub struct Store {
    root: PathBuf,
    ledger: Ledger,
    #[cfg(any(test, feature = "samples"))]
    fault: Option<std::sync::Arc<FaultHook>>,
}

impl Store {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            ledger: Ledger::Off,
            #[cfg(any(test, feature = "samples"))]
            fault: None,
        }
    }
    pub fn at(ledger: &Ledger) -> Option<Self> {
        ledger.base().map(|p| {
            let mut store = Self::new(p.join("engine-audio/transcripts"));
            store.ledger = ledger.clone();
            store
        })
    }
    #[cfg(any(test, feature = "samples"))]
    pub fn with_fault(
        mut self,
        fault: impl Fn(FaultPoint) -> Result<(), Error> + Send + Sync + 'static,
    ) -> Self {
        self.fault = Some(std::sync::Arc::new(fault));
        self
    }
    fn point(&self, point: Point) -> Result<(), Error> {
        #[cfg(any(test, feature = "samples"))]
        if let Some(fault) = &self.fault {
            return fault(point);
        }
        let _ = point;
        Ok(())
    }
    fn recording(&self, recording: &str) -> Result<PathBuf, Error> {
        if !hash_name(recording) {
            return Err(Error::BadArgs("录音指纹无效".into()));
        }
        Ok(self.root.join(recording))
    }
    fn recording_lock(&self, dir: &Path, shared: bool) -> Result<fs::File, Error> {
        let file = self.open_lock(&dir.join(".lock"))?;
        lock(&file, shared, Duration::from_secs(2))?;
        Ok(file)
    }
    fn touch(&self, file: &fs::File) -> Result<(), Error> {
        self.point(Point::Touch)?;
        file.set_modified(SystemTime::now())?;
        Ok(())
    }
    pub fn begin(&self, settings: &Settings) -> Result<Work, Error> {
        Work::begin(self.clone(), settings.normalized())
    }
    pub fn tracks(&self, recording: &str) -> Result<BTreeMap<u32, Track>, Error> {
        self.tracks_with_touch(recording, true)
    }
    pub(crate) fn tracks_with_touch(
        &self,
        recording: &str,
        touch: bool,
    ) -> Result<BTreeMap<u32, Track>, Error> {
        let dir = self.recording(recording)?;
        if !dir.exists() {
            return Ok(BTreeMap::new());
        }
        // 报价只读原子写入的音轨边界，不改变录音的最后使用时间。
        let _lock = if touch {
            let lock = self.recording_lock(&dir, true)?;
            self.touch(&lock)?;
            Some(lock)
        } else {
            None
        };
        Ok(read_json(&dir.join("tracks.json"))?.unwrap_or_default())
    }
    pub fn save_track(&self, recording: &str, track: u32, value: Track) -> Result<(), Error> {
        let dir = self.recording(recording)?;
        self.mkdir(&dir)?;
        let lock = self.recording_lock(&dir, false)?;
        let path = dir.join("tracks.json");
        let mut tracks: BTreeMap<u32, Track> = read_json(&path)?.unwrap_or_default();
        tracks.insert(track, value);
        self.atomic_json(&path, &tracks, "tracks.json")?;
        self.touch(&lock)
    }
    /// 每种设置最新一版的概况，运行版用已提交的片计算进度。
    pub fn summaries(&self, recording: &str) -> Result<Vec<(State, u64)>, Error> {
        let dir = self.recording(recording)?;
        if !dir.exists() {
            return Ok(vec![]);
        }
        let lock = self.recording_lock(&dir, true)?;
        self.touch(&lock)?;
        let mut latest = BTreeMap::<String, (PathBuf, State)>::new();
        for (path, state) in self.states(&dir)? {
            let key = state.settings.fingerprint();
            if latest
                .get(&key)
                .is_none_or(|(_, old)| state.version > old.version)
            {
                latest.insert(key, (path, state));
            }
        }
        latest
            .into_values()
            .map(|(path, state)| {
                let done = if state.status == Status::Done {
                    state.covers[1]
                } else {
                    let plan = read_json::<crate::plan::Plan>(&path.join("plan.json"))?;
                    plan.map_or(state.covers[0], |p| {
                        p.pieces
                            .get(state.pieces as usize)
                            .map_or(state.covers[1], |piece| p.origin.ms(piece.frames[0]))
                    })
                };
                Ok((state, done))
            })
            .collect()
    }
    pub fn current(&self, settings: &Settings) -> Result<Option<Finished>, Error> {
        let settings = settings.normalized();
        let dir = self.recording(&settings.recording)?;
        if !dir.exists() {
            return Ok(None);
        }
        let lock = self.recording_lock(&dir, true)?;
        self.touch(&lock)?;
        let mut candidates = self.states(&dir)?;
        candidates.sort_by_key(|(_, s)| std::cmp::Reverse(s.version));
        for (path, state) in candidates {
            if state.status == Status::Done
                && state.settings == settings
                && let Some(f) = read_finished(&path, state)?
            {
                return Ok(Some(f));
            }
        }
        Ok(None)
    }
    pub fn best(
        &self,
        recording: &str,
        track: u32,
        range: Option<[u64; 2]>,
    ) -> Result<Option<Finished>, Error> {
        let dir = self.recording(recording)?;
        if !dir.exists() {
            return Ok(None);
        }
        let lock = self.recording_lock(&dir, true)?;
        self.touch(&lock)?;
        let mut candidates = self.states(&dir)?;
        candidates.retain(|(_, s)| s.status == Status::Done && s.settings.track == track);
        // 每种设置只比较最高的完成版本；若稿件坏了再看前一版。
        candidates.sort_by_key(|(_, s)| std::cmp::Reverse(s.version));
        let mut latest = BTreeMap::<String, Vec<(PathBuf, State)>>::new();
        for (path, state) in candidates {
            latest
                .entry(state.settings.fingerprint())
                .or_default()
                .push((path, state));
        }
        loop {
            let winner = latest
                .iter()
                .filter_map(|(key, versions)| versions.first().map(|(_, s)| (key, s)))
                .filter(|(_, s)| range.is_none_or(|r| s.covers[0] <= r[0] && s.covers[1] >= r[1]))
                .max_by_key(|(key, s)| {
                    let full = range.is_none() && s.settings.range.is_none();
                    let length = if range.is_none() && !full {
                        s.covers[1].saturating_sub(s.covers[0])
                    } else {
                        0
                    };
                    (full, length, s.speakers > 0, s.finished, *key)
                })
                .map(|(key, _)| key.clone());
            let Some(key) = winner else {
                return Ok(None);
            };
            let (path, state) = latest.get_mut(&key).expect("candidate").remove(0);
            if let Some(f) = read_finished(&path, state)? {
                return Ok(Some(f));
            }
        }
    }
    /// 短编号可能冲突；只有唯一命中且磁盘完整指纹一致时才认。
    pub fn version(&self, recording: &str, id: &str) -> Result<Version, Error> {
        let dir = self.recording(recording)?;
        if !dir.exists() {
            return Err(Error::StaleCursor);
        }
        let lock = self.recording_lock(&dir, true)?;
        self.touch(&lock)?;
        let mut found = None;
        for (path, state) in self.states(&dir)? {
            if state.id() != id {
                continue;
            }
            if found.is_some() {
                return Err(Error::StaleCursor);
            }
            found = Some(match state.status {
                Status::Running => Version::Running(state),
                Status::Done => {
                    Version::Done(read_finished(&path, state)?.ok_or(Error::StaleCursor)?)
                }
            });
        }
        found.ok_or(Error::StaleCursor)
    }
    fn states(&self, dir: &Path) -> Result<Vec<(PathBuf, State)>, Error> {
        let mut result = Vec::new();
        for path in entries(dir)? {
            if let Some(state) = read_state(&path)? {
                result.push((path, state));
            }
        }
        Ok(result)
    }
    pub fn list(&self) -> Result<Vec<Listing>, Error> {
        self.list_inner(false)
    }
    fn list_inner(&self, include_incomplete: bool) -> Result<Vec<Listing>, Error> {
        let mut result = Vec::new();
        for dir in entries(&self.root)? {
            let Some(recording) = dir
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|s| hash_name(s))
            else {
                continue;
            };
            let lock = self.recording_lock(&dir, true)?;
            let states = self.states(&dir)?;
            let versions = if include_incomplete {
                version_dirs(&dir)?.values().map(Vec::len).sum()
            } else {
                states.len()
            };
            if versions == 0
                && !(include_incomplete
                    && (dir.join("tracks.json").exists() || dir.join("tracks.tmp").exists()))
            {
                continue;
            }
            let mut routes: Vec<_> = states
                .iter()
                .map(|(_, s)| s.settings.route.clone())
                .collect();
            routes.sort();
            routes.dedup();
            let tracks: BTreeMap<u32, Track> =
                read_json(&dir.join("tracks.json"))?.unwrap_or_default();
            let duration_ms = tracks
                .values()
                .map(|t| t.origin.ms(t.frames).saturating_sub(t.origin.ms(0)))
                .chain(
                    states
                        .iter()
                        .map(|(_, s)| s.covers[1].saturating_sub(s.covers[0])),
                )
                .max()
                .unwrap_or(0);
            result.push(Listing {
                recording: recording.into(),
                versions,
                cleared: Cleared::default(),
                duration_ms,
                routes,
                last_used: lock.metadata()?.modified()?,
            });
        }
        result.sort_by(|a, b| a.recording.cmp(&b.recording));
        Ok(result)
    }
    /// 先列候选；执行时在录音排他锁内再核对截止时间。
    pub fn clear(&self, older_than: Option<SystemTime>, yes: bool) -> Result<Vec<Listing>, Error> {
        let mut candidates = self.list_inner(true)?;
        candidates.retain(|r| older_than.is_none_or(|cutoff| r.last_used < cutoff));
        if yes {
            for row in &mut candidates {
                row.cleared = self.purge(&row.recording, older_than, false)?;
                let Cleared {
                    removed,
                    kept,
                    busy,
                } = row.cleared;
                row.versions = removed + kept + busy;
            }
            candidates.retain(|r| r.versions > 0);
        }
        Ok(candidates)
    }
    pub fn forget(&self, recording: &str) -> Result<Cleared, Error> {
        self.purge(recording, None, true)
    }
    fn purge(
        &self,
        recording: &str,
        cutoff: Option<SystemTime>,
        forget: bool,
    ) -> Result<Cleared, Error> {
        let mut cleared = Cleared::default();
        let dir = self.recording(recording)?;
        if !dir.exists() {
            return Ok(cleared);
        }
        let recording_lock = self.recording_lock(&dir, false)?;
        if let Some(cutoff) = cutoff
            && recording_lock.metadata()?.modified()? >= cutoff
        {
            // 列完清单又有人用了
            cleared.busy = version_dirs(&dir)?.values().map(Vec::len).sum();
            return Ok(cleared);
        }
        for (key, paths) in version_dirs(&dir)? {
            let file = self.open_lock(&dir.join(format!("{key}.lock")))?;
            match lock(&file, false, Duration::ZERO) {
                Ok(()) => {}
                Err(Error::Busy) => {
                    cleared.busy += paths.len();
                    continue;
                }
                Err(e) => return Err(e),
            }
            for path in paths {
                if removed_name(&path).is_some() {
                    self.point(Point::RemoveMoved)?;
                    fs::remove_dir_all(&path)?;
                    sync_dir(&dir)?;
                } else {
                    // 未知格式、未知字段或损坏的状态保留，不能判断其是否待结清。
                    let mut state = read_state(&path)?;
                    if let Some(state) = &mut state {
                        self.recover_tail(&path, state, false)?;
                    }
                    if state.is_none()
                        && path.join("state.json").exists()
                        && (!forget
                            || read_json::<serde_json::Value>(&path.join("state.json"))?.is_some())
                    {
                        cleared.kept += 1;
                        continue;
                    }
                    if let Some(state) = state
                        && let Some(cloud) = state.cloud
                    {
                        let book = self.ledger.book("audio", &state.settings.route);
                        for paid in &cloud.requests {
                            if let Some(actual) = cloud.owed(paid, forget) {
                                book.finish_request(
                                    &paid.id,
                                    Some(&engine_core::spend::Entry::of("audio", actual)),
                                )?;
                            }
                        }
                        if !forget && cloud.requests.iter().any(|p| p.answered.is_none()) {
                            cleared.kept += 1;
                            continue;
                        }
                    }
                    self.remove_version(&path)?;
                }
                cleared.removed += 1;
            }
        }
        if cleared.busy == 0 && cleared.kept == 0 && entries(&dir)?.is_empty() {
            for name in ["tracks.json", "tracks.tmp"] {
                let path = dir.join(name);
                if path.exists() {
                    self.point(Point::RemoveTracks)?;
                    fs::remove_file(path)?;
                    sync_dir(&dir)?;
                }
            }
        }
        Ok(cleared)
    }
}

fn hash_name(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn version_name(path: &Path) -> Option<(&str, u32)> {
    let (key, ver) = path.file_name()?.to_str()?.split_once('-')?;
    let version: u32 = ver.parse().ok()?;
    (hash_name(key) && version > 0 && ver == version.to_string()).then_some((key, version))
}
fn removed_name(path: &Path) -> Option<(&str, u32)> {
    version_name(Path::new(
        path.file_name()?.to_str()?.strip_suffix(".removed")?,
    ))
}
/// 一份录音下的各版，按设置分组；读不懂的、删到一半的也算。
fn version_dirs(dir: &Path) -> Result<BTreeMap<String, Vec<PathBuf>>, Error> {
    let mut groups = BTreeMap::<String, Vec<PathBuf>>::new();
    for path in entries(dir)? {
        if let Some((key, _)) = version_name(&path).or_else(|| removed_name(&path)) {
            groups.entry(key.into()).or_default().push(path);
        }
    }
    Ok(groups)
}
fn read_state(path: &Path) -> Result<Option<State>, Error> {
    let Some((key, version)) = version_name(path) else {
        return Ok(None);
    };
    Ok(read_json::<State>(&path.join("state.json"))?.filter(|s| {
        s.format == FORMAT
            && s.version == version
            && s.settings.fingerprint() == key
            && path
                .parent()
                .and_then(Path::file_name)
                .and_then(|n| n.to_str())
                == Some(&s.settings.recording)
    }))
}
fn read_finished(path: &Path, state: State) -> Result<Option<Finished>, Error> {
    let Some(mut transcript) = read_json::<Transcript>(&path.join("transcript.json"))? else {
        return Ok(None);
    };
    let segments = std::mem::take(&mut transcript.segments);
    if transcript != Transcript::from_state(&state, vec![], state.speakers) {
        return Ok(None);
    }
    transcript.segments = segments;
    Ok(Some(Finished { state, transcript }))
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
