use super::disk::private_options;
use super::*;
use crate::{
    backend::Raw,
    merge,
    plan::{self, Plan},
};
use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
};

/// `pieces.jsonl` 的一行。付费的多记是哪次请求、第几片，强退后靠它认回来；本机的和以前写的没有。
#[derive(Serialize, Deserialize)]
struct Line {
    #[serde(flatten)]
    raw: Raw,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    request: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    piece: Option<u32>,
}

pub struct Work {
    store: Store,
    settings: Settings,
    dir: PathBuf,
    key: String,
    lock: File,
}

impl Work {
    pub(super) fn begin(store: Store, settings: Settings) -> Result<Self, Error> {
        let dir = store.recording(&settings.recording)?;
        store.mkdir(&dir)?;
        let key = settings.fingerprint();
        let lock_file = store.open_lock(&dir.join(format!("{key}.lock")))?;
        lock(&lock_file, false, Duration::ZERO)?;
        let recording_lock = store.recording_lock(&dir, true)?;
        store.touch(&recording_lock)?;
        drop(recording_lock);
        let work = Self {
            store,
            settings,
            dir,
            key,
            lock: lock_file,
        };
        work.clean_incomplete()?;
        Ok(work)
    }
    fn clean_incomplete(&self) -> Result<(), Error> {
        for path in entries(&self.dir)? {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            if let Some(original) = name.strip_suffix(".removed")
                && version_name(Path::new(original)).is_some_and(|(key, _)| key == self.key)
            {
                self.store.point(Point::Remove)?;
                fs::remove_dir_all(&path)?;
                sync_dir(&self.dir)?;
            } else if version_name(&path).is_some_and(|(key, _)| key == self.key)
                && !path.join("state.json").try_exists()?
            {
                self.store.remove_version(&path)?;
            }
        }
        Ok(())
    }
    pub fn current(&self) -> Result<Option<Finished>, Error> {
        self.store.current(&self.settings)
    }
    pub fn version(&self, id: &str) -> Result<Version, Error> {
        let version = self.store.version(&self.settings.recording, id)?;
        if version.state().settings != self.settings {
            return Err(Error::StaleCursor);
        }
        Ok(version)
    }
    /// 恢复指定的运行版，或最新的可读运行版。损坏的普通稿另起一版。
    pub fn resume(&mut self, version: Option<u32>) -> Result<Option<Draft<'_>>, Error> {
        let mut states: Vec<_> = self
            .store
            .states(&self.dir)?
            .into_iter()
            .filter(|(_, s)| {
                s.settings == self.settings
                    && s.status == Status::Running
                    && version.is_none_or(|v| v == s.version)
            })
            .collect();
        states.sort_by_key(|(_, s)| std::cmp::Reverse(s.version));
        let Some((path, state)) = states.into_iter().next() else {
            return Ok(None);
        };
        let Some(plan) = load_plan(&path, &state)? else {
            return Ok(None);
        };
        let Some(done) = self.store.read_pieces(&path, &state, true)? else {
            return Ok(None);
        };
        Ok(Some(Draft {
            work: Some(self),
            path,
            state,
            plan,
            done,
            failed: false,
        }))
    }
    fn next_version(&mut self) -> Result<u32, Error> {
        // 设置锁不能替换 inode。固定 4 字节的递增记录，刷盘之后才能建目录。
        // 写到一半被杀的尾巴没有对应版本，截掉就能重用。
        let len = self.lock.metadata()?.len();
        let complete = len / 4 * 4;
        let mut last = [0u8; 4];
        if complete >= 4 {
            self.lock.seek(SeekFrom::Start(complete - 4))?;
            self.lock.read_exact(&mut last)?;
        }
        let existing = entries(&self.dir)?
            .iter()
            .filter_map(|path| version_name(path))
            .filter(|(key, _)| *key == self.key)
            .map(|(_, v)| v)
            .max()
            .unwrap_or(0);
        let version = u32::from_le_bytes(last)
            .max(existing)
            .checked_add(1)
            .ok_or_else(|| Error::Internal("稿件版本号已用完".into()))?;
        if len != complete {
            self.store.point(Point::CounterTruncate)?;
            self.lock.set_len(complete)?;
        }
        self.lock.seek(SeekFrom::Start(complete))?;
        self.store.point(Point::Counter)?;
        self.lock.write_all(&version.to_le_bytes())?;
        self.lock.sync_all()?;
        Ok(version)
    }
    pub fn create(
        &mut self,
        plan: &Plan,
        precision: Precision,
        source: Source,
    ) -> Result<Draft<'_>, Error> {
        self.create_inner(plan, precision, source, None)
    }
    fn create_inner(
        &mut self,
        plan: &Plan,
        precision: Precision,
        source: Source,
        cloud: Option<Cloud>,
    ) -> Result<Draft<'_>, Error> {
        if plan.version != plan::VERSION || !plan_matches(&self.settings, plan) {
            return Err(Error::BadArgs("切片计划和设置不符".into()));
        }
        let version = self.next_version()?;
        let path = self.dir.join(format!("{}-{version}", self.key));
        self.store.mkdir(&path)?;
        self.store
            .atomic_json(&path.join("plan.json"), plan, "plan.json")?;
        let state = State {
            format: FORMAT,
            settings: self.settings.clone(),
            merge_version: merge::VERSION,
            precision,
            version,
            status: Status::Running,
            source,
            pieces: 0,
            committed: 0,
            created: now(),
            finished: None,
            speakers: 0,
            covers: covers(plan),
            cloud,
        };
        self.store
            .atomic_json(&path.join("state.json"), &state, "state.json")?;
        Ok(Draft {
            work: Some(self),
            path,
            state,
            plan: plan.clone(),
            done: vec![],
            failed: false,
        })
    }
}

fn load_plan(path: &Path, state: &State) -> Result<Option<Plan>, Error> {
    if state.merge_version != merge::VERSION || state.status != Status::Running {
        return Ok(None);
    }
    let Some(plan) = read_json::<Plan>(&path.join("plan.json"))? else {
        return Ok(None);
    };
    if plan.version != plan::VERSION
        || !plan_matches(&state.settings, &plan)
        || state.covers != covers(&plan)
        || state.pieces as usize > plan.pieces.len()
    {
        return Ok(None);
    }
    Ok(Some(plan))
}

impl Store {
    fn read_pieces(
        &self,
        path: &Path,
        state: &State,
        recover: bool,
    ) -> Result<Option<Vec<Raw>>, Error> {
        let file = match private_options()
            .read(true)
            .write(recover)
            .open(path.join("pieces.jsonl"))
        {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok((state.committed == 0 && state.pieces == 0).then(Vec::new));
            }
            Err(e) => return Err(e.into()),
        };
        let len = file.metadata()?.len();
        if len < state.committed {
            return Ok(None);
        }
        let mut lines = BufReader::new((&file).take(state.committed));
        let mut done = Vec::new();
        let mut line = Vec::new();
        while lines.read_until(b'\n', &mut line)? > 0 {
            if line.last() != Some(&b'\n') {
                return Ok(None);
            }
            let Ok(raw) = serde_json::from_slice::<Raw>(&line) else {
                return Ok(None);
            };
            done.push(raw);
            line.clear();
        }
        if done.len() != state.pieces as usize {
            return Ok(None);
        }
        if recover && len > state.committed {
            self.point(Point::Truncate)?;
            file.set_len(state.committed)?;
            file.sync_all()?;
        }
        Ok(Some(done))
    }

    /// 结果写完了、状态没来得及改就断了：尾行对得上还没结果的那次请求，就在 `state` 里补提交，
    /// 等着结清。对不上、不完整的不管，由 [`Work::resume`] 截掉。`sync` 是接着要写状态，先刷盘。
    pub(super) fn recover_tail(
        &self,
        path: &Path,
        state: &mut State,
        sync: bool,
    ) -> Result<(), Error> {
        let Some(cloud) = &mut state.cloud else {
            return Ok(());
        };
        if state.status != Status::Running || cloud.requests.iter().all(|p| p.answered.is_some()) {
            return Ok(());
        }
        let mut file = match private_options()
            .read(true)
            .write(sync)
            .open(path.join("pieces.jsonl"))
        {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        file.seek(SeekFrom::Start(state.committed))?;
        let mut bytes = Vec::new();
        BufReader::new(&file).read_until(b'\n', &mut bytes)?;
        if bytes.last() != Some(&b'\n') {
            return Ok(());
        }
        let Ok(Line {
            raw: Raw {
                usage: Some(actual),
                ..
            },
            request: Some(id),
            piece: Some(piece),
        }) = serde_json::from_slice(&bytes)
        else {
            return Ok(());
        };
        let Some(paid) = cloud.requests.iter_mut().find(|p| {
            p.id == id && p.answered.is_none() && p.piece == piece && piece == state.pieces
        }) else {
            return Ok(());
        };
        if sync {
            file.sync_all()?;
        }
        paid.answered = Some(actual);
        state.pieces += 1;
        state.committed += bytes.len() as u64;
        Ok(())
    }
}

pub(super) fn plan_matches(settings: &Settings, plan: &Plan) -> bool {
    let [start, end] = plan.range;
    start <= end
        && (!settings.speakers
            || settings.route != "bailian"
            || settings.model != crate::backend::LONG_MODEL
            || plan.vad == "none"
                && ((start == end && plan.pieces.is_empty())
                    || plan.pieces.len() == 1
                        && plan.pieces[0].frames == plan.range
                        && plan.pieces[0].speech.is_empty()
                        && plan.pieces[0].cut == [None, None]))
        && settings.range.map_or(start == 0, |r| r == plan.range)
        && plan.pieces.iter().all(|p| {
            let [a, b] = p.frames;
            start <= a
                && a < b
                && b <= end
                && p.speech.iter().all(|s| a <= s[0] && s[0] < s[1] && s[1] <= b)
                && p.speech.windows(2).all(|s| s[0][1] <= s[1][0])
        })
        && plan.pieces.first().is_none_or(|p| p.cut[0].is_none())
        && plan.pieces.last().is_none_or(|p| p.cut[1].is_none())
        // 一片比一片靠后；只有强切的两片重叠，切点在重叠正中。
        && plan.pieces.windows(2).all(|p| {
            let ([a, b], [c, d]) = (p[0].frames, p[1].frames);
            a < c
                && b < d
                && p[0].cut[1] == p[1].cut[0]
                && p[0].cut[1].map_or(b <= c, |cut| c < cut && cut < b && cut - c == b - cut)
        })
}
fn covers(plan: &Plan) -> [u64; 2] {
    plan.range.map(|frame| plan.origin.ms(frame))
}

/// 借用设置锁的拥有者，直到稿件交回，锁都不会提前释放。
pub struct Draft<'w> {
    work: Option<&'w mut Work>,
    path: PathBuf,
    state: State,
    plan: Plan,
    done: Vec<Raw>,
    failed: bool,
}
impl Draft<'_> {
    pub fn state(&self) -> &State {
        &self.state
    }
    pub fn plan(&self) -> &Plan {
        &self.plan
    }
    pub fn done(&self) -> &[Raw] {
        &self.done
    }
    pub fn commit(&mut self, raw: Raw) -> Result<(), Error> {
        self.commit_inner(raw, None)
    }
    fn commit_inner(
        &mut self,
        raw: Raw,
        answered: Option<(&str, engine_core::call::Usage)>,
    ) -> Result<(), Error> {
        if self.failed || self.done.len() >= self.plan.pieces.len() {
            return Err(Error::Internal("稿件不能再提交片".into()));
        }
        // 写到中途出错，必须重新打开，从磁盘提交点恢复。
        self.failed = true;
        let line = Line {
            raw,
            request: answered.as_ref().map(|(id, _)| (*id).to_owned()),
            piece: answered.as_ref().map(|_| self.state.pieces),
        };
        let mut bytes =
            serde_json::to_vec(&line).map_err(|_| Error::Internal("无法保存片结果".into()))?;
        let raw = line.raw;
        bytes.push(b'\n');
        let mut state = self.state.clone();
        state.pieces += 1;
        if let Some((id, actual)) = answered {
            let paid = state
                .cloud
                .as_mut()
                .unwrap()
                .requests
                .iter_mut()
                .find(|p| p.id == id)
                .unwrap();
            paid.answered = Some(actual);
        }
        let Some(work) = &self.work else {
            self.state = state;
            self.done.push(raw);
            self.failed = false;
            return Ok(());
        };
        let store = &work.store;
        store.point(Point::Append)?;
        let mut file = private_options()
            .append(true)
            .create(true)
            .open(self.path.join("pieces.jsonl"))?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        state.committed += bytes.len() as u64;
        #[cfg(feature = "cloud")]
        if state.cloud.is_some() {
            store.point(Point::Answered)?;
        }
        store.atomic_json(&self.path.join("state.json"), &state, "state.json")?;
        self.state = state;
        self.done.push(raw);
        self.failed = false;
        Ok(())
    }
    pub fn finish(self, segments: Vec<Segment>, speakers: u32) -> Result<Finished, Error> {
        if self.failed || self.done.len() != self.plan.pieces.len() {
            return Err(Error::Internal("稿件还没转完".into()));
        }
        let mut transcript = Transcript::from_state(&self.state, segments, speakers);
        let Some(work) = self.work else {
            let mut state = self.state;
            state.status = Status::Done;
            state.speakers = speakers;
            transcript.id.clear();
            return Ok(Finished { state, transcript });
        };
        let store = &work.store;
        let path = self.path.join("transcript.json");
        if read_json::<Transcript>(&path)?.as_ref() != Some(&transcript) {
            store.atomic_json(&path, &transcript, "transcript.json")?;
        }
        let mut state = self.state;
        state.status = Status::Done;
        state.finished = Some(now());
        state.speakers = speakers;
        store.atomic_json(&self.path.join("state.json"), &state, "state.json")?;
        Ok(Finished { state, transcript })
    }
}

#[cfg(feature = "cloud")]
impl Work {
    pub(crate) fn paid_states(&self) -> Result<Vec<(PathBuf, State)>, Error> {
        self.store.paid_states(&self.settings, true)
    }
    pub(crate) fn save_state(&self, path: &Path, state: &State) -> Result<(), Error> {
        self.store
            .atomic_json(&path.join("state.json"), state, "state.json")
    }
    /// 没了结的请求只留在版本最新的那份状态里，旧版里的同一笔去掉。因此空了、也没有转好的片的旧版整个删掉：
    /// 留着的话，旧 `after` 会把它当成没付过钱的再交一次。搬到一半被强退的，下次也在这里收拾。
    pub(crate) fn drop_moved(&self) -> Result<Vec<(PathBuf, State)>, Error> {
        let mut moved = Vec::new();
        let mut kept = Vec::new();
        for (path, mut state) in self.paid_states()? {
            if let Some(cloud) = &mut state.cloud {
                let before = cloud.requests.len();
                cloud.requests.retain(|p| !moved.contains(&p.id));
                moved.extend(cloud.requests.iter().map(|p| p.id.clone()));
                if cloud.requests.len() != before {
                    cloud.prune();
                    if state.pieces == 0 && cloud.requests.is_empty() {
                        self.store.remove_version(&path)?;
                        continue;
                    }
                    self.save_state(&path, &state)?;
                }
            }
            kept.push((path, state));
        }
        Ok(kept)
    }
    pub(crate) fn create_paid(
        &mut self,
        plan: &Plan,
        precision: Precision,
        source: Source,
        cloud: Cloud,
    ) -> Result<Draft<'_>, Error> {
        self.create_inner(plan, precision, source, Some(cloud))
    }
}
#[cfg(feature = "cloud")]
impl Draft<'_> {
    pub(crate) fn ephemeral(
        settings: Settings,
        plan: &Plan,
        precision: Precision,
        source: Source,
    ) -> Self {
        Self {
            work: None,
            path: PathBuf::new(),
            state: State {
                format: FORMAT,
                settings,
                merge_version: merge::VERSION,
                precision,
                version: 0,
                status: Status::Running,
                source,
                pieces: 0,
                committed: 0,
                created: 0,
                finished: None,
                speakers: 0,
                covers: covers(plan),
                cloud: Some(Cloud::default()),
            },
            plan: plan.clone(),
            done: vec![],
            failed: false,
        }
    }
    pub(crate) fn point(&self, point: Point) -> Result<(), Error> {
        self.work
            .as_ref()
            .map_or(Ok(()), |work| work.store.point(point))
    }
    pub(crate) fn save_cloud(&mut self, cloud: Cloud, point: Point) -> Result<(), Error> {
        self.point(point)?;
        let mut state = self.state.clone();
        state.cloud = Some(cloud);
        if let Some(work) = &self.work {
            work.save_state(&self.path, &state)?;
        }
        self.state = state;
        Ok(())
    }
    pub(crate) fn cloud(&self) -> Cloud {
        self.state.cloud.clone().unwrap_or_default()
    }
    pub(crate) fn commit_paid(
        &mut self,
        raw: Raw,
        id: &str,
        actual: engine_core::call::Usage,
    ) -> Result<(), Error> {
        self.commit_inner(raw, Some((id, actual)))
    }
    pub(crate) fn remove_paid(&mut self, id: &str, clear_upload: bool) -> Result<(), Error> {
        let mut cloud = self.cloud();
        cloud.requests.retain(|p| p.id != id);
        cloud.prune();
        if clear_upload {
            cloud.upload = None;
        }
        self.save_cloud(cloud, Point::Settled)
    }
    pub(crate) fn drop_moved(&self) -> Result<(), Error> {
        self.work
            .as_ref()
            .map_or(Ok(()), |work| work.drop_moved().map(|_| ()))
    }
}

#[cfg(feature = "cloud")]
impl Cloud {
    /// 请求了结了，它的实际用量也不用再留。
    pub(crate) fn prune(&mut self) {
        let Self {
            requests, billed, ..
        } = self;
        billed.retain(|id, _| requests.iter().any(|p| p.id == *id));
    }
}
#[cfg(feature = "cloud")]
impl Store {
    /// 各版的状态，新的在前；写完了没记上的结果已经认回来。只看的（报价）`for_write` 给 `false`。
    pub(crate) fn paid_states(
        &self,
        settings: &Settings,
        for_write: bool,
    ) -> Result<Vec<(PathBuf, State)>, Error> {
        let key = settings.fingerprint();
        let mut result = vec![];
        for path in entries(&self.recording(&settings.recording)?)? {
            if version_name(&path).is_some_and(|(k, _)| k == key) {
                match read_state(&path)? {
                    Some(mut s) => {
                        self.recover_tail(&path, &mut s, for_write)?;
                        result.push((path, s));
                    }
                    None if path.join("state.json").exists() => {
                        // 写坏的 forget 能删；JSON 好的是别的版本写的，forget 也留着（可能有没结清的请求）。
                        let newer =
                            read_json::<serde_json::Value>(&path.join("state.json"))?.is_some();
                        return Err(Error::Internal(
                            if newer {
                                "有一版稿是别的版本的 engine 写的，先升级 engine"
                            } else {
                                "有一版稿的状态写坏了，先用 engine transcripts forget 清掉"
                            }
                            .into(),
                        ));
                    }
                    None => {}
                }
            }
        }
        result.sort_by_key(|(_, s)| std::cmp::Reverse(s.version));
        Ok(result)
    }
    pub(crate) fn paid_plan(
        &self,
        path: &Path,
        state: &State,
    ) -> Result<Option<(Plan, Vec<Raw>)>, Error> {
        let Some(plan) = load_plan(path, state)? else {
            return Ok(None);
        };
        Ok(self
            .read_pieces(path, state, false)?
            .map(|done| (plan, done)))
    }
    pub(crate) fn paid_cached(
        &self,
        settings: &Settings,
        after: Option<&str>,
        fresh: bool,
        touch: bool,
    ) -> Result<Option<Finished>, Error> {
        let dir = self.recording(&settings.recording)?;
        let _lock = if touch && dir.exists() {
            let lock = self.recording_lock(&dir, true)?;
            self.touch(&lock)?;
            Some(lock)
        } else {
            None
        };
        let mut states = self.states(&dir)?;
        if let Some(id) = after {
            let mut matching = states.iter().filter(|(_, state)| state.id() == id);
            if let Some((_, state)) = matching.next()
                && (state.settings != *settings || matching.next().is_some())
            {
                return Err(Error::StaleCursor);
            }
        }
        states.sort_by_key(|(_, s)| std::cmp::Reverse(s.version));
        for (path, state) in states {
            if state.settings != *settings || after.is_some_and(|id| state.id() != id) {
                continue;
            }
            if state.status == Status::Done
                && (after.is_some() || !fresh)
                && let Some(finished) = read_finished(&path, state)?
            {
                return Ok(Some(finished));
            }
        }
        Ok(None)
    }
}
