//! 一次调用的转写流程，解码和排计划由调用方提供。

#[cfg(test)]
mod tests;

use crate::{
    Cancel, Error,
    backend::{Backend, Request},
    limits::{CALL_BUDGET, CALL_RESERVE},
    merge,
    pcm::Pcm,
    plan::Plan,
    store::{self, Draft, Finished, Settings, Source, State, Status, Store, Transcript, Version},
    time::Frame,
    transcript::Segment,
};
use serde::Serialize;
use std::{
    path::Path,
    time::{Duration, Instant},
};

/// 单调时间，起点由调用方提供。
pub trait Clock {
    fn now(&self) -> Duration;
    fn sleep(&self, d: Duration) {
        std::thread::sleep(d);
    }
}
pub struct SystemClock(Instant);
impl Default for SystemClock {
    fn default() -> Self {
        Self(Instant::now())
    }
}
impl Clock for SystemClock {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }
}

#[cfg(any(test, feature = "samples"))]
#[derive(Default)]
pub struct FakeClock(std::sync::Mutex<Duration>);
#[cfg(any(test, feature = "samples"))]
impl FakeClock {
    pub fn advance(&self, by: Duration) {
        let mut now = self.0.lock().unwrap();
        *now = now.saturating_add(by);
    }
}
#[cfg(any(test, feature = "samples"))]
impl Clock for FakeClock {
    fn now(&self) -> Duration {
        *self.0.lock().unwrap()
    }
    fn sleep(&self, d: Duration) {
        self.advance(d);
    }
}

#[derive(Clone, Copy)]
pub struct Deadline<'a> {
    clock: &'a dyn Clock,
    start: Duration,
}
impl<'a> Deadline<'a> {
    pub fn new(clock: &'a dyn Clock, start: Duration) -> Self {
        Self { clock, start }
    }
    pub fn remaining(&self) -> Duration {
        CALL_BUDGET.saturating_sub(self.clock.now().saturating_sub(self.start))
    }
    pub fn work_remaining(&self) -> Duration {
        self.remaining().saturating_sub(CALL_RESERVE)
    }
}

pub struct Job<'a> {
    pub store: Option<&'a Store>,
    /// 已按实测音轨边界归一的设置。
    pub settings: Settings,
    pub source: &'a Path,
    pub fresh: bool,
    pub after: Option<&'a str>,
    pub deadline: Deadline<'a>,
    pub cancel: &'a Cancel,
    pub progress: &'a dyn Fn(usize, usize),
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Next {
    pub after: String,
    pub fresh: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// 完整稿供 VTT；`from` 是游标后第一段的下标，从它起交给模型。
    Done {
        transcript: Transcript,
        from: usize,
        cached: bool,
        note: Option<&'static str>,
    },
    Partial {
        id: String,
        segments: Vec<Segment>,
        total: u32,
        done_ms: u64,
        next: Next,
        note: Option<&'static str>,
    },
}

/// scan 只在新建时调用；open 交回从第 0 帧开始的顺读 PCM。
pub fn run<'pcm>(
    job: &Job<'_>,
    open: &mut dyn FnMut() -> Result<Box<dyn Pcm + 'pcm>, Error>,
    scan: &mut dyn FnMut(&Settings) -> Result<Plan, Error>,
    backend: &mut dyn Backend,
) -> Result<Outcome, Error> {
    let source = Source::read(job.source)?;
    let settings = job.settings.normalized();
    let identity = backend.identity();
    if settings.route != identity.route
        || settings.model != identity.model
        || settings.region != identity.region
    {
        return Err(Error::BadArgs("转写后端和设置不符".into()));
    }
    let precision = identity.precision;
    let cursor = job.after.map(parse_cursor).transpose()?;
    job.cancel.check()?;
    let Some(store) = job.store else {
        if cursor.is_some() {
            return Err(Error::StaleCursor);
        }
        if job.deadline.work_remaining().is_zero() {
            return Err(timeout());
        }
        backend.prepare()?;
        let plan = scan(&settings)?;
        job.cancel.check()?;
        let mut done = vec![];
        process(job, &plan, 0, open, Duration::ZERO, &mut |request| {
            let raw = backend.transcribe(request)?;
            source.check(job.source)?;
            done.push(raw);
            Ok(())
        })?;
        if done.len() != plan.pieces.len() {
            return Err(timeout());
        }
        let merged = merge::merge(&plan, &done, precision);
        source.check(job.source)?;
        let state = State {
            format: store::FORMAT,
            settings,
            merge_version: merge::VERSION,
            precision,
            version: 0,
            status: Status::Done,
            source,
            pieces: done.len() as u32,
            committed: 0,
            created: 0,
            finished: None,
            speakers: merged.speakers,
            covers: plan.range.map(|f| plan.origin.ms(f)),
            cloud: None,
        };
        let mut transcript = Transcript::from_state(&state, merged.segments, merged.speakers);
        transcript.id.clear();
        return Ok(Outcome::Done {
            transcript,
            from: 0,
            cached: false,
            note: None,
        });
    };
    // 完成稿可以在另一进程重转时直接读取。
    if let Some((id, seen)) = cursor {
        let version = store.version(&settings.recording, id)?;
        if version.state().settings != settings {
            return Err(Error::StaleCursor);
        }
        if let Version::Done(f) = version {
            return cached(job, source, f, seen);
        }
    } else if !job.fresh
        && let Some(f) = store.current(&settings)?
    {
        return cached(job, source, f, 0);
    }
    let mut work = store.begin(&settings)?;
    // 查完到拿锁之间，别的进程可能刚完成。
    let (version, seen) = if let Some((id, seen)) = cursor {
        match work.version(id)? {
            Version::Done(f) => return cached(job, source, f, seen),
            Version::Running(s) => (Some(s.version), seen),
        }
    } else {
        if !job.fresh
            && let Some(f) = work.current()?
        {
            return cached(job, source, f, 0);
        }
        (None, 0)
    };
    if let Some(draft) = work.resume(version)? {
        // 只差合并的不用后端
        if draft.done().len() < draft.plan().pieces.len() {
            backend.prepare()?;
        }
        return run_draft(job, draft, Some(seen), source, open, backend);
    }
    if version.is_some() {
        return Err(Error::StaleCursor);
    }
    if job.deadline.work_remaining().is_zero() {
        return Err(Error::Timeout("来不及排切片计划".into()));
    }
    backend.prepare()?;
    let plan = scan(&settings)?;
    job.cancel.check()?;
    source.check(job.source)?;
    let draft = work.create(&plan, precision, source)?;
    run_draft(job, draft, None, source, open, backend)
}

/// 留底里的完成稿：读完再看文件变没变、到没到时限。
fn cached(job: &Job<'_>, source: Source, f: Finished, seen: u32) -> Result<Outcome, Error> {
    source.check(job.source)?;
    if job.deadline.remaining().is_zero() {
        return Err(timeout());
    }
    finished(f, seen, true, None)
}

/// 续转的游标 `<稿>.<分段规则>.<已给到第几段>`。
pub(crate) fn cursor(id: &str, seen: u32) -> String {
    engine_core::cursor::encode(&format!("{id}.{}", merge::RULES), '.', seen)
}

/// 别的规则分的段（1.7.0 及以前的游标没写）数不到一起：当一段都没给过，宁可重复也不漏。
fn parse_cursor(after: &str) -> Result<(&str, u32), Error> {
    let number = |text: &str| text.parse::<u32>().map_err(|_| Error::StaleCursor);
    let (rest, seen) = engine_core::cursor::decode::<u32>(after, '.').ok_or(Error::StaleCursor)?;
    let Some((id, rules)) = rest.split_once('.') else {
        return Ok((rest, 0));
    };
    let same = number(rules)? == merge::RULES;
    Ok((id, if same { seen } else { 0 }))
}
fn finished(
    f: Finished,
    seen: u32,
    cached: bool,
    note: Option<&'static str>,
) -> Result<Outcome, Error> {
    let from = seen as usize;
    if from > f.transcript.segments.len() {
        return Err(Error::StaleCursor);
    }
    Ok(Outcome::Done {
        transcript: f.transcript,
        from,
        cached,
        note,
    })
}
fn timeout() -> Error {
    Error::Timeout("没有留底，已做的没有保存".into())
}

/// `resumed`：接着做时已经给到第几段；新建的是 `None`。
fn run_draft<'pcm>(
    job: &Job<'_>,
    mut draft: Draft<'_>,
    resumed: Option<u32>,
    source: Source,
    open: &mut dyn FnMut() -> Result<Box<dyn Pcm + 'pcm>, Error>,
    backend: &mut dyn Backend,
) -> Result<Outcome, Error> {
    let plan = draft.plan().clone();
    let precision = draft.state().precision;
    let seen = resumed.unwrap_or(0);
    let before = draft.done().len();
    if seen > 0 && merge::merge(&plan, draft.done(), precision).segments.len() < seen as usize {
        return Err(Error::StaleCursor);
    }
    process(
        job,
        &plan,
        draft.done().len(),
        open,
        Duration::ZERO,
        &mut |request| {
            let raw = backend.transcribe(request)?;
            source.check(job.source)?;
            draft.commit(raw)
        },
    )?;
    finish_draft(job, draft, resumed, before, source, None)
}

fn finish_draft(
    job: &Job<'_>,
    draft: Draft<'_>,
    resumed: Option<u32>,
    before: usize,
    source: Source,
    note: Option<&'static str>,
) -> Result<Outcome, Error> {
    let plan = draft.plan();
    let precision = draft.state().precision;
    let seen = resumed.unwrap_or(0);
    let merged = merge::merge(plan, draft.done(), precision);
    source.check(job.source)?;
    if draft.done().len() == plan.pieces.len() {
        let f = draft.finish(merged.segments, merged.speakers)?;
        return finished(f, seen, false, note);
    }
    let id = draft.state().id();
    let total = merged.segments.len() as u32;
    let segments = merged
        .segments
        .get(seen as usize..)
        .ok_or(Error::StaleCursor)?
        .to_vec();
    // 光是读到上次停的地方就用完了时间：再调也一样，不能让模型一直调下去。
    if note.is_none() && resumed.is_some() && draft.done().len() == before && segments.is_empty() {
        return Err(Error::Timeout("时限内没能再转完一片".into()));
    }
    Ok(Outcome::Partial {
        next: Next {
            after: cursor(&id, total),
            fresh: false,
        },
        id,
        segments,
        total,
        done_ms: merged.done_ms,
        note,
    })
}

fn process<'pcm>(
    job: &Job<'_>,
    plan: &Plan,
    first: usize,
    open: &mut dyn FnMut() -> Result<Box<dyn Pcm + 'pcm>, Error>,
    minimum: Duration,
    step: &mut dyn FnMut(&Request<'_>) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut pcm = None;
    let mut at: Frame = 0;
    let mut previous = Vec::<i16>::new();
    let mut times = std::collections::VecDeque::<Duration>::new();
    for (index, piece) in plan.pieces.iter().enumerate().skip(first) {
        job.cancel.check()?;
        let budget = job.deadline.work_remaining();
        let estimate = if times.is_empty() {
            Duration::ZERO
        } else {
            times.iter().sum::<Duration>() / times.len() as u32
        };
        if budget.is_zero() || minimum.max(estimate) > budget {
            break;
        }
        let start = job.deadline.clock.now();
        if pcm.is_none() {
            pcm = Some(open()?);
        }
        let reader = pcm.as_mut().expect("opened PCM");
        if reader.origin() != plan.origin {
            return Err(Error::Changed);
        }
        let [begin, end] = piece.frames;
        let overlap = at.saturating_sub(begin) as usize;
        if overlap > previous.len() || end < at && overlap > 0 {
            return Err(Error::Internal("切片计划不能顺读".into()));
        }
        while begin > at {
            let block = (begin - at).min(1_048_576);
            if reader.skip(block, job.cancel)? != block {
                return Err(Error::Changed);
            }
            at += block;
            if job.deadline.work_remaining().is_zero() {
                return Ok(());
            }
        }
        let mut samples = previous[previous.len() - overlap..].to_vec();
        samples.resize((end - begin) as usize, 0);
        let mut filled = overlap;
        while filled < samples.len() {
            job.cancel.check()?;
            let limit = samples.len().min(filled + 16384);
            let n = reader.read(&mut samples[filled..limit])?;
            if n == 0 {
                return Err(Error::Changed);
            }
            filled += n;
            if job.deadline.work_remaining().is_zero() {
                return Ok(());
            }
        }
        (job.progress)(index + 1, plan.pieces.len());
        // 报进度也会花时间，放在它后面看
        let budget = job.deadline.work_remaining();
        if budget.is_zero() || minimum.max(estimate) > budget {
            break;
        }
        step(&Request {
            index,
            pcm: &samples,
            language: job.settings.language.as_deref().filter(|l| *l != "auto"),
            cancel: job.cancel,
        })?;

        at = end;
        // 下片可能复用当前位置之前的一小段。
        let keep = plan
            .pieces
            .get(index + 1)
            .map_or(0, |next| end.saturating_sub(next.frames[0])) as usize;
        if keep > samples.len() {
            return Err(Error::Internal("切片重叠超出范围".into()));
        }
        previous = samples[samples.len() - keep..].to_vec();
        if times.len() == 3 {
            times.pop_front();
        }
        times.push_back(job.deadline.clock.now().saturating_sub(start));
    }
    Ok(())
}

#[cfg(feature = "cloud")]
mod paid;
#[cfg(feature = "tools")]
pub(crate) use paid::run_paid_reporting;
#[cfg(feature = "cloud")]
pub use paid::{quote, run_paid};
