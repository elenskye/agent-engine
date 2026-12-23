use super::*;
use crate::{
    backend::Identity,
    cloud::{
        Answer, Failure, Kind, Task, TaskOptions,
        pay::{Payer, Rate, Route},
    },
    store::{Cloud, Paid, PaidPoint as Point, Upload},
    time::{Origin, RATE},
};
use engine_core::{
    call::{TempFileBuilder, Usage},
    spend::{Entry, HoldError, HoldState},
};
use sha2::{Digest, Sha256};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const REQUEST_TIME: Duration = Duration::from_secs(90);
const UPLOADED: &str = "已上传，还没交任务";
const WAITING: &str = "百炼还在转";
fn check_identity(settings: &Settings, identity: &Identity) -> Result<(), Error> {
    if settings.route != identity.route
        || settings.model != identity.model
        || settings.region != identity.region
    {
        return Err(Error::BadArgs("转写后端和设置不符".into()));
    }
    Ok(())
}
fn new_plan(
    job: &Job<'_>,
    settings: &Settings,
    source: Source,
    identity: &Identity,
    scan: &mut dyn FnMut(&Settings) -> Result<Plan, Error>,
) -> Result<Plan, Error> {
    job.cancel.check()?;
    if job.deadline.work_remaining().is_zero() {
        return Err(Error::Timeout("来不及排切片计划".into()));
    }
    let plan = scan(settings)?;
    job.cancel.check()?;
    source.check(job.source)?;
    Ok(if identity.max_piece.is_none() {
        crate::plan::long_file(plan.origin, plan.range)
    } else {
        plan
    })
}
fn unknown(paid: &Paid, stored: bool, why: String) -> Error {
    let Paid {
        id,
        start_ms,
        end_ms,
        ..
    } = paid;
    if stored {
        Error::ResultUnknown {
            id: id.clone(),
            start_ms: *start_ms,
            end_ms: *end_ms,
            why,
        }
    } else {
        Error::ResultUnknownNoStore {
            id: id.clone(),
            start_ms: *start_ms,
            end_ms: *end_ms,
            why,
        }
    }
}
fn check_unknown(states: &[(PathBuf, State)], redo: Option<&str>) -> Result<(), Error> {
    for (_, state) in states {
        if let Some(cloud) = &state.cloud {
            for paid in &cloud.requests {
                if paid.answered.is_none()
                    && paid.task.is_none()
                    && redo != Some(&paid.id)
                    && !states
                        .iter()
                        .flat_map(|(_, s)| s.cloud.iter().flat_map(|c| &c.requests))
                        .any(|p| p.replaces.as_deref() == Some(&paid.id))
                {
                    return Err(unknown(paid, true, String::new()));
                }
            }
        }
    }
    Ok(())
}
fn active_task(states: &[(PathBuf, State)]) -> Option<(&State, &Paid)> {
    states.iter().find_map(|(_, state)| {
        state
            .cloud
            .as_ref()?
            .requests
            .iter()
            .find(|p| p.task.is_some() && p.answered.is_none())
            .map(|p| (state, p))
    })
}
fn remaining(plan: &Plan, first: usize, task: bool, rate: &Rate) -> Usage {
    let mut total = rate.estimate(0);
    for piece in plan.pieces.iter().skip(first + usize::from(task)) {
        let usage = rate.estimate(piece.frames[1] - piece.frames[0]);
        total.units += usage.units;
        total.usd += usage.usd;
    }
    total
}
fn selected<'a>(
    states: &'a [(PathBuf, State)],
    cursor: Option<(&str, u32)>,
) -> Result<Option<&'a (PathBuf, State)>, Error> {
    if let Some((id, _)) = cursor {
        return states
            .iter()
            .find(|(_, s)| s.id() == id)
            .map(Some)
            .ok_or(Error::StaleCursor);
    }
    Ok(states.iter().find(|(_, s)| s.status == Status::Running))
}
/// 只读剩余片和在外任务；长文件的 scan 只需给出实际时间范围与起点。
pub fn quote(
    job: &Job<'_>,
    scan: &mut dyn FnMut(&Settings) -> Result<Plan, Error>,
    identity: &Identity,
    rate: &Rate,
    redo: Option<&str>,
) -> Result<Usage, Error> {
    let settings = job.settings.normalized();
    check_identity(&settings, identity)?;
    let cursor = job.after.map(parse_cursor).transpose()?;
    let source = Source::read(job.source)?;
    job.cancel.check()?;
    if let Some(store) = job.store {
        if let Some(f) = store.paid_cached(&settings, cursor.map(|(id, _)| id), job.fresh, false)? {
            if cursor.is_some_and(|(_, seen)| seen as usize > f.transcript.segments.len()) {
                return Err(Error::StaleCursor);
            }
            return Ok(rate.estimate(0));
        }
        let states = store.paid_states(&settings)?;
        check_unknown(&states, redo)?;
        let candidate = selected(&states, cursor)?;
        if active_task(&states).is_some() {
            if cursor.is_some_and(|(_, seen)| seen > 0) {
                return Err(Error::StaleCursor);
            }
            return Ok(rate.estimate(0));
        }
        if let Some((path, state)) = candidate {
            if let Some((plan, done)) = store.paid_plan(path, state)? {
                if cursor.is_some_and(|(_, seen)| {
                    seen as usize > merge::merge(&plan, &done, state.precision).segments.len()
                }) {
                    return Err(Error::StaleCursor);
                }
                return Ok(remaining(&plan, state.pieces as usize, false, rate));
            }
            if cursor.is_some() {
                return Err(Error::StaleCursor);
            }
        }
    } else if cursor.is_some() {
        return Err(Error::StaleCursor);
    }
    let plan = new_plan(job, &settings, source, identity, scan)?;
    check_no_store(job, identity, &plan)?;
    let usage = remaining(&plan, 0, false, rate);
    Ok(usage)
}
fn check_no_store(job: &Job<'_>, identity: &Identity, plan: &Plan) -> Result<(), Error> {
    if job.store.is_none() {
        let too_large = if identity.max_piece.is_none() {
            plan.range[1] - plan.range[0] > 7200 * u64::from(RATE)
        } else {
            Duration::from_secs(plan.pieces.len() as u64 * 6) > job.deadline.work_remaining()
        };
        if too_large {
            return Err(Error::TooLarge("没有留底，预计无法在时限内转完".into()));
        }
    }
    Ok(())
}
fn check_price(payer: &Payer<'_>, usd: f64) -> Result<(), Error> {
    if usd > payer.quoted + 1e-9 {
        return Err(Error::Denied(format!(
            "剩余报价 {usd:.6} 美元超过本次同意金额"
        )));
    }
    if usd > 0.0 && payer.hold.state() == HoldState::Failed {
        return Err(Error::Internal("记不了账".into()));
    }
    Ok(())
}
fn add_spent(payer: &mut Payer<'_>, units: f64, usd: f64, estimated: bool) {
    payer.spent.units += units;
    payer.spent.usd += usd;
    payer.spent.estimated |= estimated && (units != 0.0 || usd != 0.0);
}
// 调用方持有设置锁；只读这笔的估值与结清标记，避免重复补结计入本次用量。
fn ledger_begin(payer: &Payer<'_>, id: &str) -> Result<(Usage, bool), Error> {
    let Some(path) = payer.book.path() else {
        return Ok((payer.rate.actual(0.0), false));
    };
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok((payer.rate.actual(0.0), false));
        }
        Err(e) => return Err(e.into()),
    };
    let mut begin = None;
    for line in bytes.split(|b| *b == b'\n') {
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(line) else {
            continue;
        };
        if value["request"].as_str() != Some(id) {
            continue;
        }
        let done = value["done"].as_bool().unwrap_or(false);
        let Ok(entry) = serde_json::from_value::<Entry>(value) else {
            continue;
        };
        if done {
            return Ok((payer.rate.actual(0.0), true));
        }
        begin.get_or_insert(Usage {
            service: entry.service,
            unit: entry.unit,
            units: entry.units,
            usd: entry.usd,
            estimated: entry.estimated,
        });
    }
    Ok((begin.unwrap_or_else(|| payer.rate.actual(0.0)), false))
}
fn settle(payer: &mut Payer<'_>, paid: &Paid, actual: Option<&Usage>) -> Result<(), Error> {
    let (previous, done) = if payer.book.path().is_some() {
        ledger_begin(payer, &paid.id)?
    } else {
        (
            if paid.estimate.usd == 0.0 {
                payer.rate.actual(0.0)
            } else {
                paid.estimate.clone()
            },
            false,
        )
    };
    payer
        .book
        .finish_request(&paid.id, actual.map(|u| Entry::of(&payer.app, u)).as_ref())?;
    if !done {
        let now = actual.cloned().unwrap_or_else(|| payer.rate.actual(0.0));
        add_spent(
            payer,
            now.units - previous.units,
            now.usd - previous.usd,
            now.estimated,
        );
    }
    Ok(())
}
fn cleanup(
    work: &store::Work,
    states: &mut Vec<(PathBuf, State)>,
    payer: &mut Payer<'_>,
) -> Result<(), Error> {
    // 迁移时先写新版本；强退留下的旧版本在这里删掉。
    let mut newer_tasks = Vec::new();
    let mut replaced = Vec::new();
    let mut i = 0;
    while i < states.len() {
        let (path, state) = &mut states[i];
        if let Some(cloud) = &mut state.cloud {
            if state.pieces == 0
                && cloud
                    .requests
                    .iter()
                    .any(|p| p.task.is_some() && newer_tasks.contains(&p.id))
            {
                work.remove_version(path)?;
                states.remove(i);
                continue;
            }
            let before = cloud.requests.len();
            cloud.requests.retain(|p| !replaced.contains(&p.id));
            if before != cloud.requests.len() {
                work.save_state(path, state)?;
            }
            if let Some(cloud) = &state.cloud {
                newer_tasks.extend(
                    cloud
                        .requests
                        .iter()
                        .filter(|p| p.task.is_some())
                        .map(|p| p.id.clone()),
                );
                replaced.extend(cloud.requests.iter().filter_map(|p| p.replaces.clone()));
            }
        }
        i += 1;
    }
    let answered: Vec<_> = states
        .iter()
        .flat_map(|(_, s)| s.cloud.iter().flat_map(|c| &c.requests))
        .filter(|p| p.answered.is_some())
        .cloned()
        .collect();
    for paid in &answered {
        settle(payer, paid, paid.answered.as_ref())?;
    }
    for (path, state) in states.iter_mut() {
        if let Some(cloud) = &mut state.cloud {
            let before = cloud.requests.len();
            cloud
                .requests
                .retain(|p| !answered.iter().any(|a| a.id == p.id));
            if before != cloud.requests.len() {
                work.save_state(path, state)?;
            }
        }
    }
    check_unknown(states, payer.redo)
}
/// 有留底时持设置锁完成付费、提交和结清。
pub fn run_paid<'pcm>(
    job: &Job<'_>,
    open: &mut dyn FnMut() -> Result<Box<dyn Pcm + 'pcm>, Error>,
    scan: &mut dyn FnMut(&Settings) -> Result<Plan, Error>,
    payer: &mut Payer<'_>,
) -> Result<Outcome, Error> {
    run_paid_reporting(job, open, scan, payer, &|_| {})
}

pub(crate) fn run_paid_reporting<'pcm>(
    job: &Job<'_>,
    open: &mut dyn FnMut() -> Result<Box<dyn Pcm + 'pcm>, Error>,
    scan: &mut dyn FnMut(&Settings) -> Result<Plan, Error>,
    payer: &mut Payer<'_>,
    progress: &dyn Fn(&str),
) -> Result<Outcome, Error> {
    let identity = match &payer.route {
        Route::Pieces(p) => p.identity(),
        Route::Long { file, .. } => file.identity(),
    }
    .clone();
    let settings = job.settings.normalized();
    check_identity(&settings, &identity)?;
    let source = Source::read(job.source)?;
    let cursor = job.after.map(parse_cursor).transpose()?;
    job.cancel.check()?;
    let Some(store) = job.store else {
        if cursor.is_some() {
            return Err(Error::StaleCursor);
        }
        let plan = new_plan(job, &settings, source, &identity, scan)?;
        check_no_store(job, &identity, &plan)?;
        check_price(payer, remaining(&plan, 0, false, &payer.rate).usd)?;
        let draft = Draft::ephemeral(settings, &plan, identity.precision, source);
        return execute(job, draft, None, source, open, payer, progress);
    };
    if let Some(f) = store.paid_cached(&settings, cursor.map(|(id, _)| id), job.fresh, true)? {
        source.check(job.source)?;
        return finished(f, cursor.map_or(0, |(_, seen)| seen), true);
    }
    let mut work = store.begin(&settings)?;
    if let Some(f) = store.paid_cached(&settings, cursor.map(|(id, _)| id), job.fresh, true)? {
        source.check(job.source)?;
        return finished(f, cursor.map_or(0, |(_, seen)| seen), true);
    }
    let mut states = work.paid_states()?;
    cleanup(&work, &mut states, payer)?;
    let selected = selected(&states, cursor)?;
    let task = active_task(&states);
    let candidate = if let Some((state, _)) = task {
        states.iter().find(|(_, s)| s.id() == state.id())
    } else {
        selected
    };
    if task.is_some() && cursor.is_some_and(|(_, seen)| seen > 0) {
        return Err(Error::StaleCursor);
    }
    if let Some((_, state)) = candidate
        && let Some(draft) = work.resume(Some(state.version))?
    {
        check_price(
            payer,
            remaining(
                draft.plan(),
                draft.done().len(),
                task.is_some(),
                &payer.rate,
            )
            .usd,
        )?;
        if let Some((_, paid)) = task {
            draft.remove_migrated(&states, &paid.id)?;
        }
        return execute(
            job,
            draft,
            Some(cursor.map_or(0, |(_, seen)| seen)),
            source,
            open,
            payer,
            progress,
        );
    }
    if cursor.is_some() && task.is_none() {
        return Err(Error::StaleCursor);
    }
    let plan = new_plan(job, &settings, source, &identity, scan)?;
    check_price(payer, remaining(&plan, 0, task.is_some(), &payer.rate).usd)?;
    let cloud = task
        .map(|(s, p)| Cloud {
            requests: vec![p.clone()],
            upload: s.cloud.as_ref().unwrap().upload.clone(),
        })
        .unwrap_or_default();
    let draft = work.create_paid(&plan, identity.precision, source, cloud)?;
    if let Some((_, paid)) = task {
        draft.remove_migrated(&states, &paid.id)?;
    }
    execute(job, draft, None, source, open, payer, progress)
}
fn request_id(settings: &Settings) -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let digest = Sha256::digest(
        format!(
            "{}-{now}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed),
            settings.fingerprint()
        )
        .as_bytes(),
    );
    digest[..8].iter().map(|b| format!("{b:02x}")).collect()
}
fn begin(
    job: &Job<'_>,
    draft: &mut Draft<'_>,
    source: Source,
    index: usize,
    payer: &mut Payer<'_>,
) -> Result<(Paid, Option<(PathBuf, Paid)>), Error> {
    job.cancel.check()?;
    source.check(job.source)?;
    let prior_estimated = payer.spent.estimated;
    let piece = &draft.plan().pieces[index];
    let estimate = payer.rate.estimate(piece.frames[1] - piece.frames[0]);
    let mut paid = Paid {
        id: String::new(),
        piece: index as u32,
        estimate: estimate.clone(),
        start_ms: draft.plan().origin.ms(piece.frames[0]),
        end_ms: draft.plan().origin.ms(piece.frames[1]),
        task: None,
        answered: None,
        replaces: None,
    };
    let old = match payer.redo {
        Some(id) => draft.redo_request(id)?,
        None => None,
    };
    paid.replaces = old.as_ref().map(|(_, p)| p.id.clone());
    let original = draft.cloud();
    loop {
        paid.id = request_id(&job.settings);
        let mut cloud = original.clone();
        cloud
            .requests
            .retain(|p| paid.replaces.as_ref() != Some(&p.id));
        cloud.requests.push(paid.clone());
        draft.save_cloud(cloud, Point::Paid)?;
        draft.point(Point::Begin)?;
        match payer
            .book
            .begin_request(&paid.id, &Entry::of(&payer.app, &estimate))
        {
            Ok(()) => break,
            Err(e) => {
                draft.save_cloud(original.clone(), Point::Settled)?;
                if e.kind() != std::io::ErrorKind::AlreadyExists {
                    return Err(e.into());
                }
            }
        }
    }
    if estimate.usd != 0.0 {
        add_spent(payer, estimate.units, estimate.usd, true);
    }
    draft.point(Point::Settle)?;
    let left = remaining(draft.plan(), index + 1, false, &payer.rate).usd;
    if let Err(e) = payer.hold.settle(left) {
        let settled = settle(payer, &paid, None);
        draft.save_cloud(original, Point::Settled)?;
        settled?;
        payer.spent.estimated = prior_estimated;
        return Err(match e {
            HoldError::Ask(why) => Error::Denied(why.to_string()),
            HoldError::Io(_) => Error::Internal("记不了账".into()),
        });
    }
    Ok((paid, old))
}
fn wait(job: &Job<'_>, delay: Duration) -> Result<(), Error> {
    let start = job.deadline.clock.now();
    loop {
        job.cancel.check()?;
        let left = delay
            .saturating_sub(job.deadline.clock.now().saturating_sub(start))
            .min(job.deadline.work_remaining());
        if left.is_zero() {
            return Ok(());
        }
        job.deadline
            .clock
            .sleep(left.min(Duration::from_millis(200)));
    }
}
enum Reply {
    Piece(Answer),
    Task(String),
}
fn send(
    job: &Job<'_>,
    draft: &mut Draft<'_>,
    source: Source,
    paid: &Paid,
    mut old: Option<(PathBuf, Paid)>,
    request: Option<&Request<'_>>,
    payer: &mut Payer<'_>,
) -> Result<Reply, Error> {
    let mut retries = 0;
    loop {
        if let Err(e) = job
            .cancel
            .check()
            .map_err(Error::from)
            .and_then(|()| source.check(job.source))
        {
            let settled = settle(payer, paid, None);
            draft.restore_paid(&paid.id, old.take(), false)?;
            settled?;
            return Err(e);
        }
        if job.deadline.work_remaining() < REQUEST_TIME {
            let settled = settle(payer, paid, None);
            draft.restore_paid(&paid.id, old.take(), false)?;
            settled?;
            return Err(Error::Timeout("付费请求剩余时间不足".into()));
        }
        draft.point(Point::Send)?;
        if retries == 0
            && let Some(id) = &paid.replaces
            && let Err(e) = draft.remove_redo(id)
        {
            let settled = settle(payer, paid, None);
            draft.restore_paid(&paid.id, old.take(), false)?;
            settled?;
            return Err(e);
        }
        let timeout = job.deadline.work_remaining().min(Duration::from_secs(180));
        let result = match &mut payer.route {
            Route::Pieces(backend) => backend.send(request.unwrap(), timeout).map(Reply::Piece),
            Route::Long { file, count } => file
                .submit(
                    &draft.cloud().upload.unwrap().url,
                    &TaskOptions {
                        language: job.settings.language.as_deref(),
                        speaker_count: *count,
                    },
                    timeout,
                )
                .map(Reply::Task),
        };
        if !matches!(&result, Err(Failure::NotAccepted { sent: false, .. })) {
            old = None;
        }
        match result {
            Ok(reply) => return Ok(reply),
            Err(Failure::Unknown(e)) => {
                return Err(unknown(paid, job.store.is_some(), e.to_string()));
            }
            Err(Failure::NotAccepted {
                error,
                retry_after,
                again,
                ..
            }) => {
                let delay = retry_after.unwrap_or(Duration::from_secs(1 << retries));
                if again
                    && retries < 3
                    && job.deadline.work_remaining() >= REQUEST_TIME.saturating_add(delay)
                {
                    retries += 1;
                    if let Err(e) = wait(job, delay) {
                        let settled = settle(payer, paid, None);
                        draft.restore_paid(&paid.id, old.take(), false)?;
                        settled?;
                        return Err(e);
                    }
                    if job.deadline.work_remaining() >= REQUEST_TIME {
                        continue;
                    }
                }
                let settled = settle(payer, paid, None);
                let clear_upload = matches!(payer.route, Route::Long { .. })
                    && !matches!(error.kind, Kind::Network | Kind::RateLimited);
                draft.restore_paid(&paid.id, old.take(), clear_upload)?;
                settled?;
                return Err(Error::Cloud(error));
            }
        }
    }
}
fn commit_answer(
    draft: &mut Draft<'_>,
    paid: &Paid,
    answer: Answer,
    payer: &mut Payer<'_>,
    prior_estimated: bool,
    new_request: bool,
) -> Result<(), Error> {
    let actual = answer
        .seconds
        .map(|s| Usage {
            service: paid.estimate.service.clone(),
            unit: paid.estimate.unit.clone(),
            units: s,
            usd: s * if paid.estimate.units == 0.0 {
                payer.rate.usd_per_unit
            } else {
                paid.estimate.usd / paid.estimate.units
            },
            estimated: false,
        })
        .unwrap_or_else(|| paid.estimate.clone());
    let mut raw = answer.raw;
    raw.usage = Some(actual.clone());
    draft.commit_paid(raw, &paid.id, actual.clone())?;
    draft.point(Point::Finish)?;
    let before = (payer.spent.units, payer.spent.usd);
    settle(payer, paid, Some(&actual))?;
    payer.spent.estimated = prior_estimated
        || actual.estimated && (new_request || before != (payer.spent.units, payer.spent.usd));
    draft.remove_paid(&paid.id, true)
}
fn execute<'pcm>(
    job: &Job<'_>,
    mut draft: Draft<'_>,
    resumed: Option<u32>,
    source: Source,
    open: &mut dyn FnMut() -> Result<Box<dyn Pcm + 'pcm>, Error>,
    payer: &mut Payer<'_>,
    progress: &dyn Fn(&str),
) -> Result<Outcome, Error> {
    let plan = draft.plan().clone();
    let before = draft.done().len();
    let seen = resumed.unwrap_or(0);
    if seen as usize
        > merge::merge(&plan, draft.done(), draft.state().precision)
            .segments
            .len()
    {
        return Err(Error::StaleCursor);
    }
    let mut note = None;
    if matches!(payer.route, Route::Long { .. }) {
        if before < plan.pieces.len() {
            note = long_file(job, &mut draft, source, open, payer, progress)?;
        }
    } else {
        process(job, &plan, before, open, REQUEST_TIME, &mut |request| {
            let prior_estimated = payer.spent.estimated;
            let (paid, old) = begin(job, &mut draft, source, request.index, payer)?;
            let reply = send(job, &mut draft, source, &paid, old, Some(request), payer);
            if reply.is_err() && !draft.cloud().requests.iter().any(|p| p.id == paid.id) {
                payer.spent.estimated = prior_estimated;
            }
            let Reply::Piece(answer) = reply? else {
                unreachable!()
            };
            commit_answer(&mut draft, &paid, answer, payer, prior_estimated, true)?;
            source.check(job.source)
        })?;
    }
    if job.store.is_none() && draft.done().len() != plan.pieces.len() {
        return Err(timeout());
    }
    finish_draft(job, draft, resumed, before, source, note)
}
struct TimedPcm<'a> {
    pcm: &'a mut dyn Pcm,
    deadline: Deadline<'a>,
}
impl Pcm for TimedPcm<'_> {
    fn origin(&self) -> Origin {
        self.pcm.origin()
    }
    fn read(&mut self, out: &mut [i16]) -> Result<usize, Error> {
        if self.deadline.work_remaining().is_zero() {
            return Err(Error::Timeout("压缩音频超时".into()));
        }
        self.pcm.read(out)
    }
}
fn long_file<'pcm>(
    job: &Job<'_>,
    draft: &mut Draft<'_>,
    source: Source,
    open: &mut dyn FnMut() -> Result<Box<dyn Pcm + 'pcm>, Error>,
    payer: &mut Payer<'_>,
    progress: &dyn Fn(&str),
) -> Result<Option<&'static str>, Error> {
    let Route::Long { file, .. } = payer.route else {
        unreachable!()
    };
    let prior_estimated = payer.spent.estimated;
    let mut cloud = draft.cloud();
    let new_request = !cloud.requests.iter().any(|p| p.task.is_some());
    let paid = if let Some(paid) = cloud.requests.iter().find(|p| p.task.is_some()) {
        paid.clone()
    } else {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        if cloud.upload.as_ref().is_none_or(|u| u.expires <= now) {
            let mut builder = TempFileBuilder::new();
            builder.prefix("engine-audio-");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                builder.permissions(std::fs::Permissions::from_mode(0o700));
            }
            let dir = builder.tempdir()?;
            let path = dir.path().join("audio.m4a");
            let mut pcm = open()?;
            if pcm.origin() != draft.plan().origin {
                return Err(Error::Changed);
            }
            let [start, end] = draft.plan().range;
            progress("压缩音频");
            let exported = file.encode(
                &mut TimedPcm {
                    pcm: pcm.as_mut(),
                    deadline: job.deadline,
                },
                start..end,
                &path,
                job.cancel,
            );
            job.cancel.check()?;
            if job.deadline.work_remaining().is_zero() {
                return Err(Error::Timeout("压缩音频超时".into()));
            }
            let exported = exported?;
            source.check(job.source)?;
            progress("上传音频");
            let url = file
                .upload_with_clock(
                    &path,
                    &|| job.deadline.work_remaining(),
                    job.cancel,
                    job.deadline.clock,
                )
                .map_err(|e| {
                    if e.kind == Kind::Timeout || job.deadline.work_remaining().is_zero() {
                        Error::Timeout("上传音频超时".into())
                    } else {
                        Error::Cloud(e)
                    }
                })?;
            source.check(job.source)?;
            cloud.upload = Some(Upload {
                url,
                expires: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs()
                    + 47 * 3600,
                delay: exported.delay,
                frames: exported.frames,
            });
            draft.save_cloud(cloud.clone(), Point::Upload)?;
        }
        if job.deadline.work_remaining() < REQUEST_TIME {
            return Ok(Some(UPLOADED));
        }
        let (mut paid, old) = begin(job, draft, source, 0, payer)?;
        let reply = send(job, draft, source, &paid, old, None, payer);
        if reply.is_err() && !draft.cloud().requests.iter().any(|p| p.id == paid.id) {
            payer.spent.estimated = prior_estimated;
        }
        let Reply::Task(task) = reply? else {
            unreachable!()
        };
        paid.task = Some(task);
        cloud = draft.cloud();
        cloud
            .requests
            .iter_mut()
            .find(|p| p.id == paid.id)
            .unwrap()
            .task = paid.task.clone();
        draft.save_cloud(cloud, Point::Task)?;
        paid
    };
    progress("百炼转写中");
    let task_id = paid.task.as_deref().unwrap();
    let delay = draft.cloud().upload.map_or(0, |u| Origin::ZERO.ms(u.delay));
    let mut interval = Duration::from_secs(2);
    let mut last_error = None;
    loop {
        job.cancel.check()?;
        if job.deadline.work_remaining().is_zero() {
            return last_error.map_or(Ok(Some(WAITING)), Err);
        }
        let mut poll_delay = interval;
        match file.poll(task_id, job.deadline.work_remaining(), job.cancel) {
            Ok(Task::Waiting { .. }) => last_error = None,
            Ok(Task::Done { url, seconds }) => {
                let raw = match file.fetch(&url, delay, job.deadline.work_remaining(), job.cancel) {
                    Ok(raw) => (raw, seconds),
                    Err(_) => match file
                        .poll(task_id, job.deadline.work_remaining(), job.cancel)
                        .map_err(Error::Cloud)?
                    {
                        Task::Done { url, seconds } => (
                            file.fetch(&url, delay, job.deadline.work_remaining(), job.cancel)
                                .map_err(|error| {
                                    Error::Cloud(if error.kind == Kind::Cancelled {
                                        error
                                    } else {
                                        crate::cloud::CloudError::new(
                                            Kind::Service,
                                            "暂时取不到任务结果",
                                        )
                                    })
                                })?,
                            seconds,
                        ),
                        _ => {
                            return Err(Error::Cloud(crate::cloud::CloudError::new(
                                Kind::Service,
                                "暂时取不到任务结果",
                            )));
                        }
                    },
                };
                commit_answer(
                    draft,
                    &paid,
                    Answer {
                        raw: raw.0,
                        seconds: raw.1,
                    },
                    payer,
                    prior_estimated,
                    new_request,
                )?;
                return Ok(None);
            }
            Ok(Task::Silent { seconds }) => {
                commit_answer(
                    draft,
                    &paid,
                    Answer {
                        raw: Default::default(),
                        seconds,
                    },
                    payer,
                    prior_estimated,
                    new_request,
                )?;
                return Ok(None);
            }
            Ok(Task::Failed { code }) => {
                settle(payer, &paid, None)?;
                draft.remove_paid(&paid.id, true)?;
                payer.spent.estimated = prior_estimated;
                return Err(Error::CloudTaskFailed(code));
            }
            Ok(Task::Missing) => {
                settle(payer, &paid, Some(&paid.estimate))?;
                draft.remove_paid(&paid.id, true)?;
                return Err(Error::CloudTaskFailed("查不到任务".into()));
            }
            Err(e) if matches!(e.kind, Kind::Auth | Kind::Cancelled) => {
                return Err(Error::Cloud(e));
            }
            Err(e) => {
                if let Some(retry_after) = e.retry_after {
                    if retry_after >= job.deadline.work_remaining() {
                        return Ok(Some(WAITING));
                    }
                    poll_delay = retry_after;
                }
                last_error = Some(Error::Cloud(e));
            }
        }
        wait(job, poll_delay)?;
        interval = (interval * 2).min(Duration::from_secs(10));
    }
}
