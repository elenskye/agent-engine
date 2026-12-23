use super::{
    Audio, Input, bad, error, times, track,
    transcribe::{self, Work},
};
use crate::{
    backend::Identity,
    cloud::{
        self, Flash, LongFile, OpenAi,
        pay::{Payer, Rate, Route},
        transport::UreqTransport,
    },
    job::{self, Clock, Deadline, SystemClock},
    plan::Plan,
    time::RATE,
};
use engine_core::{
    call::{Bound, Ctx, Output, Progress, Quote, ToolError, Units, Zeroizing},
    spend::{Hold, Ledger},
};
use serde_json::Value;
use std::sync::Arc;

/// 绑在报价上的：执行时对不上就要重新报价。
struct Quoted {
    work: Work,
    identity: Identity,
    rate: Rate,
    plan: Option<Plan>,
}

fn select(
    audio: &Audio,
    args: &Value,
    ctx: &Ctx<'_>,
) -> Result<(Identity, Zeroizing<String>, Rate), ToolError> {
    let speakers = args["speakers"].as_bool().unwrap_or(false);
    let service = args["service"]
        .as_str()
        .unwrap_or(if speakers || args["language"] != "en" {
            "bailian"
        } else {
            "openai"
        });
    if speakers && service == "openai" {
        return Err(bad("OpenAI 不支持区分说话人，请用百炼。"));
    }
    if !speakers && args["speaker_count"].is_number() {
        return Err(bad("speaker_count 要配 speakers: true。"));
    }
    if let Some(redo) = args["redo_unknown"].as_str()
        && (redo.len() != 16
            || !redo
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
    {
        return Err(bad("redo_unknown 应为 16 位小写十六进制请求编号。"));
    }
    let identity = match (service, speakers) {
        ("bailian", true) => cloud::long_identity(audio.region),
        ("bailian", false) => cloud::flash_identity(audio.region),
        _ => cloud::openai_identity(),
    };
    let name = if service == "bailian" {
        "百炼 (bailian)"
    } else {
        "OpenAI (openai)"
    };
    let other = if service == "bailian" {
        "openai"
    } else {
        "bailian"
    };
    let key = ctx
        .keys
        .get(service)
        .filter(|k| !k.trim().is_empty())
        .ok_or_else(|| {
            let mut hint = format!("请用户在设置里填上{name}密钥。");
            if !speakers && ctx.keys.contains(other) {
                hint.push_str(&format!("也可以显式指定 service=\"{other}\"。"));
            }
            ToolError::new("auth", format!("没有{name}密钥。"), hint, false)
        })?;
    let key = Zeroizing::new(key.trim().to_owned());
    let unit = cloud::unit(service, audio.region);
    let default = cloud::RATES
        .iter()
        .find(|(s, u, _)| *s == service && *u == unit)
        .unwrap()
        .2;
    let rate = Rate {
        service: service.into(),
        unit: unit.into(),
        usd_per_unit: ctx.prices.get(service, unit).unwrap_or(default),
        tokens: cloud::token_rates(service, audio.region).map(|[i, o]| {
            let [input, output] = cloud::TOKEN_UNITS;
            [
                ctx.prices.get(service, input).unwrap_or(i),
                ctx.prices.get(service, output).unwrap_or(o),
            ]
        }),
    };
    Ok((identity, key, rate))
}

pub(super) fn route(
    audio: &Audio,
    args: &Value,
    ctx: &Ctx<'_>,
) -> Result<(Units, Option<Bound>), ToolError> {
    let (identity, _, rate) = select(audio, args, ctx)?;
    let system = SystemClock::default();
    let clock: &dyn Clock = audio.clock.as_deref().map_or(&system as &dyn Clock, |c| c);
    let deadline = Deadline::new(clock, audio.clock_start.unwrap_or_else(|| clock.now()));
    let track = track(args)?;
    let range = times(args)?;
    let mut input = Input::new(args, ctx)?;
    let progress = |n, total| transcribe::report_piece(ctx, n, total);
    let (work, plan, usage) = loop {
        let work = Work::new(
            audio, args, ctx, deadline, &identity, input, track, range, true,
        )?;
        work.input.check()?;
        let mut plan = None;
        let usage = job::quote(
            &work.job(args, ctx, deadline, &progress),
            &mut |_| {
                let scanned = work.scan(audio, ctx, deadline, &identity)?;
                plan = Some(scanned.clone());
                Ok(scanned)
            },
            &identity,
            &rate,
            args["redo_unknown"].as_str(),
        );
        if work.repaired() {
            input = work.input;
            continue;
        }
        break (work, plan, usage.map_err(error)?);
    };
    work.input.check()?;
    let units = Units {
        service: usage.service,
        unit: usage.unit,
        units: usage.units,
    };
    let quoted = Quoted {
        work,
        identity,
        rate,
        plan,
    };
    Ok((units, Some(Arc::new(quoted))))
}

pub(super) fn run(
    audio: &Audio,
    args: &Value,
    ctx: &Ctx<'_>,
    quote: Option<&Quote>,
    bound: Option<&Bound>,
    hold: &mut Hold,
) -> Result<Output, ToolError> {
    let (identity, key, rate) = select(audio, args, ctx)?;
    let system = SystemClock::default();
    let clock: &dyn Clock = audio.clock.as_deref().map_or(&system as &dyn Clock, |c| c);
    let started = audio.clock_start.unwrap_or_else(|| clock.now());
    let deadline = Deadline::new(clock, started);
    let denied = |why: &str| Err(error(crate::Error::Denied(why.into())));
    let Some(quoted) = bound.and_then(|b| b.downcast_ref::<Quoted>()) else {
        return denied("没有这一次的报价，请重新报价");
    };
    let work = &quoted.work;
    if Input::new(args, ctx)?.recording != work.input.recording {
        return denied("录音在报价后变了，请重新报价");
    }
    if quoted.identity != identity || quoted.rate != rate {
        return denied("服务或单价在报价后变了，请重新报价");
    }
    let mut plan = quoted.plan.clone();
    work.input.check()?;
    if !work.track_stored
        && let Some(store) = &work.store
    {
        store
            .save_track(&work.input.recording, work.settings.track, work.bounds)
            .map_err(error)?;
    }
    let transport = audio
        .transport
        .clone()
        .unwrap_or_else(|| Arc::new(UreqTransport::new()));
    let ledger = if transport.is_simulated() {
        Ledger::Off
    } else {
        audio.ledger.clone()
    };
    let book = ledger.book("audio", &rate.service);
    let mut pieces: Box<dyn cloud::Pieces>;
    let long;
    let route = if work.settings.speakers {
        long = LongFile::new(key, audio.region, transport);
        Route::Long {
            file: &long,
            count: work.settings.speaker_count,
        }
    } else {
        pieces = if identity.route == "openai" {
            Box::new(OpenAi::new(key, transport))
        } else {
            Box::new(Flash::new(key, audio.region, transport))
        };
        Route::Pieces(pieces.as_mut())
    };
    let spent = rate.actual(0.0);
    let mut payer = Payer {
        route,
        rate,
        book,
        app: audio.app.clone(),
        hold,
        quoted: quote.map_or(0.0, |q| q.usd),
        redo: args["redo_unknown"].as_str(),
        spent,
        sent: false,
    };
    let progress = |n, total| transcribe::report_piece(ctx, n, total);
    let outcome = job::run_paid_reporting(
        &work.job(args, ctx, deadline, &progress),
        &mut || work.open(ctx),
        &mut |_| match plan.take() {
            Some(plan) => Ok(plan),
            None => work.scan(audio, ctx, deadline, &identity),
        },
        &mut payer,
        &|message| {
            (ctx.progress)(Progress {
                completed: 0,
                total: None,
                message: message.into(),
            })
        },
    );
    let sent = payer.sent;
    let usage = (payer.spent.usd != 0.0 || payer.spent.units != 0.0).then_some(payer.spent);
    let mut out = outcome
        .map_err(error)
        .and_then(|outcome| {
            work.input.check()?;
            transcribe::render(
                work,
                &identity,
                outcome,
                ctx,
                clock.now().saturating_sub(started),
            )
        })
        .map_err(|mut e| {
            if work.store.is_none() && sent && e.kind != "result_unknown" {
                e.retry = false;
                e.hint = "没有留底，再调会从头重新付费。".into();
            }
            e.with_usage(usage.clone())
        })?;
    let usd = usage.as_ref().map_or(0.0, |u| u.usd);
    // 单声道分说话人，服务建议两小时以内。
    if work.settings.speakers && work.frames[1] - work.frames[0] > 7200 * u64::from(RATE) {
        out.text
            .push_str("\n录音超过两小时，说话人可能分不准，可以分段转。");
    }
    if usd == 0.0 {
        out.text.push_str("\n没有新花费。");
    } else if usd < 0.0 {
        out.text
            .push_str(&format!("\n没有新花费，冲回上次多记的 ${:.6}。", -usd));
    } else {
        out.text.push_str(&format!("\n本次 ${usd:.6}。"));
    }
    out.usage = usage;
    Ok(out)
}
