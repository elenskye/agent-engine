use super::{Audio, Input, bad, error, read, times, track};
use crate::{
    Error,
    backend::{Backend, Identity, Raw, Request, local_identity},
    decode,
    job::{self, Clock, Deadline, Job, Outcome, SystemClock},
    limits::{MAX_DURATION_MS, READ_CHARS},
    plan::{self, Params},
    store::{Settings, Store, Track},
    time::{self, FRAMES_PER_MS},
    transcript::{Precision, Segment},
    vad,
};
use engine_core::call::{Attachment, AttachmentContent, Ctx, Output, Progress, Quote, ToolError};
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path};

/// 先有身份供留底查找，只有需要工作时才检查安装。
struct Local {
    identity: Identity,
    #[cfg(feature = "local-sensevoice")]
    dir: std::path::PathBuf,
    #[cfg(feature = "local-sensevoice")]
    backend: Option<crate::local::SenseVoice>,
}
impl Local {
    fn new(_dir: Option<&Path>) -> Self {
        Self {
            identity: local_identity(),
            #[cfg(feature = "local-sensevoice")]
            dir: _dir
                .map(std::path::PathBuf::from)
                .unwrap_or_else(crate::local::dir),
            #[cfg(feature = "local-sensevoice")]
            backend: None,
        }
    }
}
impl Backend for Local {
    fn identity(&self) -> &Identity {
        &self.identity
    }

    fn prepare(&mut self) -> Result<(), Error> {
        #[cfg(feature = "local-sensevoice")]
        {
            self.backend = Some(crate::local::SenseVoice::new(&self.dir)?);
            Ok(())
        }
        #[cfg(not(feature = "local-sensevoice"))]
        Err(Error::Unsupported(
            "此版本未编入 local-sensevoice 本机转写。",
        ))
    }

    fn transcribe(&mut self, _request: &Request<'_>) -> Result<Raw, Error> {
        #[cfg(feature = "local-sensevoice")]
        return self
            .backend
            .as_mut()
            .expect("prepared backend")
            .transcribe(_request);
        #[cfg(not(feature = "local-sensevoice"))]
        Err(Error::Unsupported(
            "此版本未编入 local-sensevoice 本机转写。",
        ))
    }
}

pub(super) fn run(
    audio: &Audio,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let system = SystemClock::default();
    let clock: &dyn Clock = audio.clock.as_deref().map_or(&system as &dyn Clock, |c| c);
    let started = audio.clock_start.unwrap_or_else(|| clock.now());
    let deadline = Deadline::new(clock, started);
    let track = track(args)?;
    let [start, end] = times(args)?;
    let input = Input::new(args, ctx)?;
    let store = Store::at(&audio.ledger);
    let mut backend: Box<dyn Backend> = match &audio.backend {
        Some(factory) => factory(),
        None => Box::new(Local::new(audio.model_dir.as_deref())),
    };
    let identity = backend.identity().clone();
    let stored_track = store
        .as_ref()
        .map(|s| s.tracks(&input.recording))
        .transpose()
        .map_err(error)?
        .and_then(|mut tracks| tracks.remove(&track));
    let bounds = match stored_track {
        Some(bounds) => bounds,
        None => {
            (ctx.progress)(Progress {
                completed: 0,
                total: None,
                message: "解码音轨".into(),
            });
            let mut pcm = decode::open(&input.path, track, ctx.cancel).map_err(error)?;
            let origin = pcm.origin();
            let max = MAX_DURATION_MS * FRAMES_PER_MS;
            let mut frames = 0;
            loop {
                if deadline.work_remaining().is_zero() {
                    return Err(error(Error::Timeout("解码音轨超时".into())));
                }
                let amount = (max + 1 - frames).min(1_048_576);
                let n = pcm.skip(amount, ctx.cancel).map_err(error)?;
                frames += n;
                (ctx.progress)(Progress {
                    completed: frames,
                    total: None,
                    message: "解码音轨".into(),
                });
                if frames > max {
                    return Err(error(Error::TooLarge("音轨超过 12 小时".into())));
                }
                if n < amount {
                    break;
                }
            }
            let bounds = Track { origin, frames };
            input.check()?;
            if let Some(store) = &store {
                store
                    .save_track(&input.recording, track, bounds)
                    .map_err(error)?;
            }
            bounds
        }
    };
    let first = bounds.origin.ms(0);
    let last = bounds.origin.ms(bounds.frames);
    let range_error = || {
        bad(format!(
            "转写范围不合法，这条音轨从 {} 到 {}（{}–{} 毫秒）",
            time::label(first),
            time::label(last),
            first,
            last
        ))
    };
    if start.is_some_and(|a| a < first || a >= last)
        || end.is_some_and(|b| b >= last + 1000 || b <= first)
    {
        return Err(range_error());
    }
    let range = bounds.normalize(start, end).map_err(|_| range_error())?;
    let frames = range.unwrap_or([0, bounds.frames]);
    let covers = frames.map(|f| bounds.origin.ms(f));
    let settings = Settings {
        recording: input.recording.clone(),
        route: identity.route.clone(),
        model: identity.model.clone(),
        region: identity.region.clone(),
        language: args["language"]
            .as_str()
            .filter(|s| *s != "auto")
            .map(str::to_owned),
        track,
        range,
        speakers: false,
        speaker_count: None,
    };
    let open = || {
        input.source.check(&input.path)?;
        (ctx.progress)(Progress {
            completed: 0,
            total: None,
            message: "解码音轨".into(),
        });
        decode::open(&input.path, track, ctx.cancel)
    };
    let mut scan = |_: &Settings| {
        let mut pcm = open()?;
        (ctx.progress)(Progress {
            completed: 0,
            total: Some(bounds.frames),
            message: "检测语音".into(),
        });
        let mut reported = 0;
        let activity = vad::scan_until(
            &mut *pcm,
            MAX_DURATION_MS * FRAMES_PER_MS,
            ctx.cancel,
            &mut |n| {
                if deadline.work_remaining().is_zero() {
                    return Err(Error::Timeout("检测语音超时".into()));
                }
                if n - reported >= 16_000 * 30 || n == bounds.frames {
                    reported = n;
                    (ctx.progress)(Progress {
                        completed: n,
                        total: Some(bounds.frames),
                        message: "检测语音".into(),
                    });
                }
                Ok(())
            },
        )?;
        if pcm.origin() != bounds.origin || activity.frames != bounds.frames {
            return Err(Error::Changed);
        }
        if deadline.work_remaining().is_zero() {
            return Err(Error::Timeout("检测语音超时".into()));
        }
        let plan = plan::build(
            &activity,
            vad::NAME,
            bounds.origin,
            frames,
            identity.max_piece,
            &audio.vad_params.unwrap_or(Params::DEFAULT),
        );
        // 无留底时按实测速度的约一半预估，超预算就不开始推理。
        if store.is_none() {
            let speech_frames: u64 = plan.pieces.iter().map(|p| p.frames[1] - p.frames[0]).sum();
            if speech_frames as f64 / 16000.0 / 30.0 > deadline.work_remaining().as_secs_f64() {
                return Err(Error::TooLarge("没有留底，预计无法在时限内转完".into()));
            }
        }
        Ok(plan)
    };
    let progress = |n, total| {
        (ctx.progress)(Progress {
            completed: n as u64,
            total: Some(total as u64),
            message: format!("转写第 {n}/{total} 片"),
        })
    };
    input.check()?;
    let outcome = job::run(
        &Job {
            store: store.as_ref(),
            settings: settings.clone(),
            source: &input.path,
            fresh: args["fresh"].as_bool().unwrap_or(false),
            after: args["after"].as_str(),
            deadline,
            cancel: ctx.cancel,
            progress: &progress,
        },
        &mut { open },
        &mut scan,
        &mut *backend,
    )
    .map_err(error)?;
    input.check()?;
    let (id, segments, total, cached, done_ms, mut next, transcript) = match outcome {
        Outcome::Done {
            transcript,
            segments,
            cached,
        } => (
            transcript.id.clone(),
            segments,
            transcript.segments.len() as u32,
            cached,
            covers[1],
            None,
            Some(transcript),
        ),
        Outcome::Partial {
            id,
            segments,
            total,
            done_ms,
            next,
            ..
        } => (id, segments, total, false, done_ms, Some(json!(next)), None),
    };
    let done = transcript.is_some();
    let precision = match identity.precision {
        Precision::Sentence => "句级",
        Precision::Segment => "段级",
    };
    let mut text = format!(
        "{}–{}，时长 {}，累计 {} 段，{} / {}，{}，用时 {:.1} 秒。",
        time::label(covers[0]),
        time::label(covers[1]),
        time::label(covers[1] - covers[0]),
        total,
        identity.route,
        precision,
        if cached {
            "使用之前转好的稿"
        } else {
            "本次转写"
        },
        clock.now().saturating_sub(started).as_secs_f64()
    );
    if !done {
        text.push_str(&format!(
            "\n转到 {}，尚未完成；将 next 原样合并进原参数再调，audio_read 须等转完。",
            time::label(done_ms)
        ));
    } else if total == 0 {
        text.push_str("\n没有听到说话。");
    }
    let mut read_after = None;
    let mut page = Vec::new();
    let mut chars = text.chars().count();
    for segment in &segments {
        ctx.cancel.check()?;
        let speaker = segment
            .speaker
            .as_ref()
            .map(|s| format!("{s}："))
            .unwrap_or_default();
        let line = format!(
            "\n[{}] {}{}",
            time::label(segment.start_ms),
            speaker,
            engine_core::find::one_line(&segment.text)
        );
        let count = line.chars().count().max(segment.text.chars().count());
        if chars + count + 100 > READ_CHARS {
            break;
        }
        chars += count;
        text.push_str(&line);
        page.push(Segment {
            words: vec![],
            ..segment.clone()
        });
    }
    if page.len() < segments.len() {
        let from = segments[page.len()].n;
        if store.is_none() {
            text.push_str(&format!(
                "\n其余从 VTT 附件的第 {from} 段起用 audio_read 读取。"
            ));
        } else if done {
            // 绑住这一版：同一份录音可能还有别的稿，光写段号会读到那一份去
            let after = read::Cursor::whole(&id, track, from as usize - 1);
            text.push_str(&format!(
                "\n其余从第 {from} 段起：调 audio_read，file、track 照旧，加 after=\"{after}\"。"
            ));
            read_after = Some(after);
        }
        if !done {
            next =
                Some(json!({"after":format!("{id}.{}", segments[page.len()].n - 1),"fresh":false}));
        }
    }
    let speakers = transcript
        .as_ref()
        .map(|t| t.segments.as_slice())
        .unwrap_or(&segments)
        .iter()
        .filter_map(|s| s.speaker.as_deref())
        .collect::<BTreeSet<_>>()
        .len();
    let mut data = json!({"id":id,"route":identity.route,"model":identity.model,"language":settings.language.as_deref().unwrap_or("auto"),
        "track":track,"start_ms":covers[0],"end_ms":covers[1],"duration_ms":covers[1]-covers[0],"precision":identity.precision,
        "speaker_count":speakers,"segments":page,"total":total,"cached":cached,"status":if done {"done"} else {"partial"},"done_ms":done_ms});
    if let Some(after) = read_after {
        data["read_after"] = json!(after);
    }
    let mut attachments = vec![];
    if let Some(transcript) = transcript {
        let stem = Path::new(&input.name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("audio");
        let filename = format!("{stem}.vtt");
        attachments.push(Attachment {
            filename: filename.clone(),
            mime_type: "text/vtt".into(),
            content: AttachmentContent::Bytes(
                crate::transcript::vtt(&transcript.segments).into_bytes(),
            ),
        });
        data["attachment"] = json!(filename);
    }
    Ok(Output {
        text,
        data,
        attachments,
        next,
        ..Default::default()
    })
}
