use super::*;
use crate::{
    backend::Identity,
    cloud::{
        Answer, CloudError, Failure, Kind, Reported, Task, TaskOptions,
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

/// 剩余时间不到这么多就不开新请求；单个请求最多等 `REQUEST_MAX`。
const REQUEST_TIME: Duration = Duration::from_secs(90);
const REQUEST_MAX: Duration = Duration::from_secs(180);
/// 查任务、取结果最短隔这么久，服务说可以马上再来也一样。
const POLL_MIN: Duration = Duration::from_secs(2);
const UPLOADED: &str = "已上传，还没交任务";
const WAITING: &str = "百炼还在转";
const SHORT: &str = "百炼给的分句比全文少字，可能漏了几处";
const READY: &str = "百炼已转好、已付费，还没取回结果";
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
fn unknown(paid: &Paid, stored: bool, charged: bool, why: String) -> Error {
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
            charged,
            why,
        }
    } else {
        Error::ResultUnknownNoStore {
            id: id.clone(),
            start_ms: *start_ms,
            end_ms: *end_ms,
            charged,
            why,
        }
    }
}
fn is_unknown(paid: &Paid) -> bool {
    paid.answered.is_none() && paid.task.is_none()
}
/// 有几笔不明的，一次只要一个编号：先要时间最靠前的，同意过的不再要。
fn first_unknown<'a>(requests: impl Iterator<Item = &'a Paid>) -> Option<&'a Paid> {
    requests
        .filter(|p| is_unknown(p) && !p.agreed)
        .min_by_key(|p| (p.start_ms, p.end_ms))
}
fn check_unknown(states: &[(PathBuf, State)], redo: Option<&str>) -> Result<(), Error> {
    let clouds = || states.iter().filter_map(|(_, s)| s.cloud.as_ref());
    match first_unknown(clouds().flat_map(|c| &c.requests)) {
        Some(paid) if redo != Some(&paid.id) => {
            let charged = clouds().any(|c| c.billed.contains_key(&paid.id));
            Err(unknown(paid, true, charged, String::new()))
        }
        _ => Ok(()),
    }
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
        let states = store.paid_states(&settings, false)?;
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
    Ok(remaining(&plan, 0, false, rate))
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
/// 开新请求之前：这一次已花的加上剩余片的报价，明显超过用户同意的就停。取整的零头照做。
fn check_overrun(payer: &Payer<'_>, before: f64, left: f64) -> Result<(), Error> {
    let over = payer.spent.usd - before + left - payer.quoted + 1e-9;
    if over >= 0.01 && over >= payer.quoted * 0.05 {
        return Err(Error::Denied(
            "实际用量比报价多，剩下的没有发，请重新报价".into(),
        ));
    }
    Ok(())
}
fn add_spent(payer: &mut Payer<'_>, units: f64, usd: f64, estimated: bool) {
    payer.spent.units += units;
    payer.spent.usd += usd;
    payer.spent.estimated |= estimated && (units != 0.0 || usd != 0.0);
}
fn settle(payer: &mut Payer<'_>, paid: &Paid, actual: Option<&Usage>) -> Result<(), Error> {
    let entry = actual.map(|u| Entry::of(&payer.app, u));
    let mut settled = payer.book.finish_request(&paid.id, entry.as_ref())?;
    if payer.book.path().is_none() {
        // 账本关着，没有估值行可减
        settled.units -= paid.estimate.units;
        settled.usd -= paid.estimate.usd;
    }
    if settled.first {
        let estimated = actual.is_some_and(|u| u.estimated);
        add_spent(payer, settled.units, settled.usd, estimated);
    }
    Ok(())
}
/// 确定没被受理：先在状态里记成实际用量 0、连同不能再用的上传地址一次写掉，再撤账；撤不成的下次拿到设置锁时补撤。
/// `old` 是还没真发出去、要放回来的。
fn reject(
    draft: &mut Draft<'_>,
    paid: &Paid,
    old: Vec<Paid>,
    clear_upload: bool,
    payer: &mut Payer<'_>,
) -> Result<(), Error> {
    let mut cloud = draft.cloud();
    if let Some(p) = cloud.requests.iter_mut().find(|p| p.id == paid.id) {
        p.answered = Some(payer.rate.actual(0.0));
    }
    cloud.requests.extend(old);
    if clear_upload {
        cloud.upload = None;
    }
    draft.save_cloud(cloud, Point::Answered)?;
    settle(payer, paid, None)?;
    draft.remove_paid(&paid.id, false)
}
fn cleanup(
    states: &mut [(PathBuf, State)],
    work: &store::Work,
    payer: &mut Payer<'_>,
) -> Result<(), Error> {
    for (path, state) in states.iter_mut() {
        let Some(cloud) = &mut state.cloud else {
            continue;
        };
        let before = cloud.requests.len();
        for paid in &cloud.requests {
            let actual = cloud.owed(paid, false);
            if actual.is_some() {
                settle(payer, paid, actual)?;
            }
        }
        cloud.requests.retain(|p| p.answered.is_none());
        cloud.prune();
        if before != cloud.requests.len() {
            work.save_state(path, state)?;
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
    let seen = cursor.map_or(0, |(_, seen)| seen);
    if let Some(f) = store.paid_cached(&settings, cursor.map(|(id, _)| id), job.fresh, true)? {
        return cached(job, source, f, seen);
    }
    let mut work = store.begin(&settings)?;
    if let Some(f) = store.paid_cached(&settings, cursor.map(|(id, _)| id), job.fresh, true)? {
        return cached(job, source, f, seen);
    }
    let mut states = work.drop_moved()?;
    cleanup(&mut states, &work, payer)?;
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
    // 没了结的请求跟到新版里：交过的任务接着查，不明的等到发出盖住它的请求才换掉。
    let cloud = Cloud {
        requests: states
            .iter()
            .flat_map(|(_, s)| s.cloud.iter().flat_map(|c| c.requests.iter().cloned()))
            .collect(),
        upload: task.and_then(|(s, _)| s.cloud.as_ref()?.upload.clone()),
        billed: states
            .iter()
            .flat_map(|(_, s)| s.cloud.iter().flat_map(|c| c.billed.clone()))
            .collect(),
        short: false,
    };
    let draft = work.create_paid(&plan, identity.precision, source, cloud)?;
    draft.drop_moved()?;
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
) -> Result<(Paid, Vec<Paid>), Error> {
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
        token_usd: payer.rate.tokens,
        agreed: false,
        reported: None,
    };
    let mut original = draft.cloud();
    let overlapping = original
        .requests
        .iter()
        .filter(|p| p.start_ms < paid.end_ms && p.end_ms > paid.start_ms);
    // 盖住的每一笔都要有编号才发。
    if let Some(p) = first_unknown(overlapping.filter(|p| payer.redo != Some(&p.id))) {
        let missing = p.clone();
        let charged = original.billed.contains_key(&missing.id);
        let mut why = String::new();
        // 这一次给的编号记下来，不然几笔轮着要，永远凑不齐。
        if let Some(p) = original
            .requests
            .iter_mut()
            .find(|p| is_unknown(p) && payer.redo == Some(&p.id))
        {
            p.agreed = true;
            draft.save_cloud(original, Point::Settled)?;
            why = "给过编号的那一笔记下了，这一笔也同意才一起重发".into();
        }
        return Err(unknown(&missing, true, charged, why));
    }
    // 片按时间先后发：到这一片为止整段都重发过的，才由它换掉。
    let mut replaced = original.clone();
    let old = replaced
        .requests
        .extract_if(.., |p| is_unknown(p) && p.end_ms <= paid.end_ms)
        .collect();
    loop {
        paid.id = request_id(&job.settings);
        let mut cloud = replaced.clone();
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
    add_spent(payer, estimate.units, estimate.usd, true);
    draft.point(Point::Settle)?;
    let left = remaining(draft.plan(), index + 1, false, &payer.rate).usd;
    if let Err(e) = payer.hold.settle(left) {
        reject(draft, &paid, old, false, payer)?;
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
    mut old: Vec<Paid>,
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
            reject(draft, paid, old, false, payer)?;
            return Err(e);
        }
        if job.deadline.work_remaining() < REQUEST_TIME {
            reject(draft, paid, old, false, payer)?;
            return Err(Error::Timeout("付费请求剩余时间不足".into()));
        }
        draft.point(Point::Send)?;
        let timeout = || match job.deadline.work_remaining() {
            left if left < REQUEST_TIME => Duration::ZERO,
            left => left.min(REQUEST_MAX),
        };
        let result = match &mut payer.route {
            Route::Pieces(backend) => backend.send(request.unwrap(), &timeout).map(Reply::Piece),
            Route::Long { file, count } => file
                .submit(
                    &draft.cloud().upload.unwrap().url,
                    &TaskOptions {
                        language: job.settings.language.as_deref(),
                        speaker_count: *count,
                    },
                    timeout(),
                )
                .map(Reply::Task),
        };
        if !matches!(&result, Err(Failure::NotAccepted { sent: false, .. })) {
            old.clear();
        }
        payer.sent |= !matches!(&result, Err(Failure::NotAccepted { .. }));
        match result {
            Ok(reply) => return Ok(reply),
            Err(Failure::Unknown(e)) => {
                return Err(unknown(paid, job.store.is_some(), false, e.to_string()));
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
                        reject(draft, paid, old, false, payer)?;
                        return Err(e);
                    }
                    if job.deadline.work_remaining() >= REQUEST_TIME {
                        continue;
                    }
                }
                let clear_upload = matches!(payer.route, Route::Long { .. })
                    && !matches!(error.kind, Kind::Network | Kind::RateLimited);
                reject(draft, paid, old, clear_upload, payer)?;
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
    let (actual, pending) = known_usage(draft, paid, answer.used, payer);
    let mut raw = answer.raw;
    raw.usage = Some(actual.clone());
    draft.commit_paid(raw, &paid.id, actual.clone())?;
    draft.point(Point::Finish)?;
    if pending.is_some() {
        settle_actual(payer, paid, &actual, prior_estimated, new_request)?;
    }
    draft.remove_paid(&paid.id, true)
}
/// 百炼说转成功了，钱就已经付了：先记下用量、有准数就结清，再去取稿，取不到也不丢。
fn bill(
    draft: &mut Draft<'_>,
    paid: &Paid,
    used: Reported,
    payer: &mut Payer<'_>,
    prior_estimated: bool,
    new_request: bool,
) -> Result<(), Error> {
    let (mut actual, Some(reported)) = known_usage(draft, paid, used, payer) else {
        return Ok(());
    };
    // 只差时长的也等一等：钱准了，要记的秒数还没有。
    actual.estimated |= reported.seconds.is_none();
    let mut cloud = draft.cloud();
    for p in cloud.requests.iter_mut().filter(|p| p.id == paid.id) {
        p.reported = actual.estimated.then_some(reported);
    }
    cloud.billed.insert(paid.id.clone(), actual.clone());
    if cloud == draft.cloud() {
        return Ok(());
    }
    draft.save_cloud(cloud, Point::Billed)?;
    if actual.estimated {
        return Ok(());
    }
    settle_actual(payer, paid, &actual, prior_estimated, new_request)
}
/// 眼下最准的用量，和到现在报过的：时长、token 可能分几次报，各取最新的。记过准数的已经照它结清，
/// 不再换，报过的给 `None`。
fn known_usage(
    draft: &Draft<'_>,
    paid: &Paid,
    used: Reported,
    payer: &Payer<'_>,
) -> (Usage, Option<Reported>) {
    let mut cloud = draft.cloud();
    let known = cloud.billed.remove(&paid.id);
    if let Some(known) = known.as_ref().filter(|u| !u.estimated) {
        return (known.clone(), None);
    }
    let before = cloud.requests.iter().find(|p| p.id == paid.id);
    let before = before.and_then(|p| p.reported).unwrap_or(Reported {
        // 1.7.0 只记了用量：秒数和估值不同，就是报过的
        seconds: known.map(|u| u.units).filter(|s| *s != paid.estimate.units),
        tokens: None,
    });
    let reported = Reported {
        seconds: used.seconds.or(before.seconds),
        tokens: used.tokens.or(before.tokens),
    };
    (payer.rate.settled(paid, reported), Some(reported))
}
fn settle_actual(
    payer: &mut Payer<'_>,
    paid: &Paid,
    actual: &Usage,
    prior_estimated: bool,
    new_request: bool,
) -> Result<(), Error> {
    let before = (payer.spent.units, payer.spent.usd);
    settle(payer, paid, Some(actual))?;
    payer.spent.estimated = prior_estimated
        || actual.estimated && (new_request || before != (payer.spent.units, payer.spent.usd));
    Ok(())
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
    let spent_before = payer.spent.usd;
    if matches!(payer.route, Route::Long { .. }) {
        if before < plan.pieces.len() {
            note = long_file(job, &mut draft, source, open, payer, progress)?;
        }
    } else {
        process(job, &plan, before, open, REQUEST_TIME, &mut |request| {
            let prior_estimated = payer.spent.estimated;
            let left = remaining(&plan, request.index, false, &payer.rate).usd;
            check_overrun(payer, spent_before, left)?;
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
    // 新计划把那一段当成静音跳过了：整份转完就不会再重发，不留在完成稿里挡着以后重转。
    let mut cloud = draft.cloud();
    if draft.done().len() == plan.pieces.len() && cloud.requests.iter().any(is_unknown) {
        cloud.requests.retain(|p| !is_unknown(p));
        cloud.prune();
        draft.save_cloud(cloud, Point::Settled)?;
    }
    let note = note.or(draft.cloud().short.then_some(SHORT));
    finish_draft(job, draft, resumed, before, source, note)
}
fn waiting(draft: &Draft<'_>, paid: &Paid) -> &'static str {
    if draft.cloud().billed.contains_key(&paid.id) {
        READY
    } else {
        WAITING
    }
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
    progress(if draft.cloud().billed.contains_key(&paid.id) {
        "取回转写结果"
    } else {
        "百炼转写中"
    });
    let task_id = paid.task.as_deref().unwrap();
    let delay = draft.cloud().upload.map_or(0, |u| Origin::ZERO.ms(u.delay));
    let mut interval = POLL_MIN;
    let mut last_error = None;
    let mut link = None;
    let mut failed_fetches = 0;
    loop {
        job.cancel.check()?;
        if job.deadline.work_remaining().is_zero() {
            return last_error.map_or(Ok(Some(waiting(draft, &paid))), Err);
        }
        let timeout = job.deadline.work_remaining();
        let error = if let Some((url, used)) = &link {
            let fetched = file.fetch(url, delay, timeout, job.cancel);
            if let Ok(Some((raw, short))) = fetched {
                // 先于结果落盘：结果写完就断了，接着做的那次也知道要提醒
                let mut cloud = draft.cloud();
                if cloud.short != short {
                    cloud.short = short;
                    draft.save_cloud(cloud, Point::Billed)?;
                }
                let answer = Answer { raw, used: *used };
                commit_answer(draft, &paid, answer, payer, prior_estimated, new_request)?;
                return Ok(None);
            }
            // 限流的照它说的等，链接还能用；别的只再试一次，链接失效的先去换新的。
            if !matches!(&fetched, Err(e) if matches!(e.kind, Kind::RateLimited | Kind::Cancelled))
            {
                failed_fetches += 1;
                if failed_fetches == 2 {
                    return Err(Error::Cloud(CloudError::new(
                        Kind::Service,
                        "暂时取不到任务结果",
                    )));
                }
            }
            match fetched {
                Err(e) => Some(e),
                Ok(_) => {
                    link = None;
                    None
                }
            }
        } else {
            match file.poll(task_id, timeout, job.cancel) {
                Ok(Task::Waiting { .. }) => None,
                Ok(Task::Done { url, used }) => {
                    bill(draft, &paid, used, payer, prior_estimated, new_request)?;
                    link = Some((url, used));
                    continue;
                }
                Ok(Task::NoLink { used }) => {
                    bill(draft, &paid, used, payer, prior_estimated, new_request)?;
                    Some(CloudError::new(Kind::Service, "任务结果没有能用的下载链接"))
                }
                Ok(Task::Silent { used }) => {
                    let answer = Answer {
                        raw: Default::default(),
                        used,
                    };
                    commit_answer(draft, &paid, answer, payer, prior_estimated, new_request)?;
                    return Ok(None);
                }
                Ok(Task::Failed { code }) if !draft.cloud().billed.contains_key(&paid.id) => {
                    settle(payer, &paid, None)?;
                    draft.remove_paid(&paid.id, true)?;
                    payer.spent.estimated = prior_estimated;
                    // 官方：失败不收费
                    payer.sent = false;
                    return Err(Error::CloudTaskFailed(code));
                }
                // 任务没了，结果再也取不到：去掉任务编号，等用户同意才重做。没见过成功的，估值留着。
                Ok(Task::Missing | Task::Failed { .. }) => {
                    let mut cloud = draft.cloud();
                    let charged = cloud.billed.contains_key(&paid.id);
                    let (actual, pending) = known_usage(draft, &paid, Reported::default(), payer);
                    for p in cloud.requests.iter_mut().filter(|p| p.id == paid.id) {
                        p.task = None;
                    }
                    cloud.upload = None;
                    draft.save_cloud(cloud, Point::Settled)?;
                    if charged && pending.is_some() {
                        settle_actual(payer, &paid, &actual, prior_estimated, new_request)?;
                    }
                    let why = if charged {
                        ""
                    } else {
                        "百炼查不到这个任务了"
                    };
                    return Err(unknown(&paid, job.store.is_some(), charged, why.into()));
                }
                Err(e) => Some(e),
            }
        };
        let mut pause = interval;
        if let Some(e) = &error {
            if e.kind == Kind::Cancelled || e.kind == Kind::Auth && link.is_none() {
                return Err(Error::Cloud(e.clone()));
            }
            if let Some(retry_after) = e.retry_after {
                if retry_after >= job.deadline.work_remaining() {
                    return Ok(Some(waiting(draft, &paid)));
                }
                pause = retry_after.max(POLL_MIN);
            }
        }
        last_error = error.map(Error::Cloud);
        wait(job, pause)?;
        interval = (interval * 2).min(Duration::from_secs(10));
    }
}
