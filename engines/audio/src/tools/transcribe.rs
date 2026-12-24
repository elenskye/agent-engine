use super::{Audio, Input, bad, error, read, rounded_end, times, track};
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
use std::{
    collections::BTreeSet,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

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
    let mut input = Input::new(args, ctx)?;
    let mut backend: Box<dyn Backend> = match &audio.backend {
        Some(factory) => factory(),
        None => Box::new(Local::new(audio.model_dir.as_deref())),
    };
    let identity = backend.identity().clone();
    let progress = |n, total| report_piece(ctx, n, total);
    let (work, outcome) = loop {
        let work = Work::new(
            audio,
            args,
            ctx,
            deadline,
            &identity,
            input,
            track,
            [start, end],
            false,
        )?;
        work.input.check()?;
        let outcome = job::run(
            &work.job(args, ctx, deadline, &progress),
            &mut || work.open(ctx),
            &mut |_| work.scan(audio, ctx, deadline, &identity),
            &mut *backend,
        );
        if work.repaired() {
            input = work.input;
            continue;
        }
        break (work, outcome.map_err(error)?);
    };
    work.input.check()?;
    render(
        &work,
        &identity,
        outcome,
        ctx,
        clock.now().saturating_sub(started),
    )
}

/// 把一条音轨从头解到尾，数出真实长度。
fn count(path: &Path, track: u32, ctx: &Ctx<'_>, deadline: Deadline<'_>) -> Result<Track, Error> {
    let progress = |completed| {
        (ctx.progress)(Progress {
            completed,
            total: None,
            message: "解码音轨".into(),
        })
    };
    progress(0);
    let mut pcm = decode::open(path, track, ctx.cancel)?;
    let max = MAX_DURATION_MS * FRAMES_PER_MS;
    let mut frames = 0;
    loop {
        if deadline.work_remaining().is_zero() {
            return Err(Error::Timeout("解码音轨超时".into()));
        }
        let amount = (max + 1 - frames).min(1_048_576);
        let n = pcm.skip(amount, ctx.cancel)?;
        frames += n;
        progress(frames);
        if frames > max {
            return Err(Error::TooLarge("音轨超过 12 小时".into()));
        }
        if n < amount {
            return Ok(Track {
                origin: pcm.origin(),
                frames,
            });
        }
    }
}

pub(super) struct Work {
    pub(super) input: Input,
    pub(super) store: Option<Store>,
    pub(super) bounds: Track,
    pub(super) track_stored: bool,
    pub(super) frames: [u64; 2],
    pub(super) settings: Settings,
    paid: bool,
    /// 存的音轨边界和文件对不上，已经换成重数出来的。
    repaired: AtomicBool,
}

impl Work {
    /// 存的音轨边界坏了，排计划时重数、存好了：照新的边界再来一次。
    pub(super) fn repaired(&self) -> bool {
        self.repaired.load(Ordering::Relaxed)
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        audio: &Audio,
        args: &Value,
        ctx: &Ctx<'_>,
        deadline: Deadline<'_>,
        identity: &Identity,
        input: Input,
        track: u32,
        [start, end]: [Option<u64>; 2],
        paid: bool,
    ) -> Result<Self, ToolError> {
        let store = Store::at(&audio.ledger);
        let stored_track = store
            .as_ref()
            .map(|s| s.tracks_with_touch(&input.recording, !paid))
            .transpose()
            .map_err(error)?
            .and_then(|mut tracks| tracks.remove(&track));
        let bounds = match stored_track {
            Some(bounds) => bounds,
            None => {
                let bounds = count(&input.path, track, ctx, deadline).map_err(error)?;
                input.check()?;
                if !paid && let Some(store) = &store {
                    store
                        .save_track(&input.recording, track, bounds)
                        .map_err(error)?;
                }
                bounds
            }
        };
        let first = bounds.origin.ms(0);
        let last = bounds.origin.ms(bounds.frames);
        let end = rounded_end(end, last);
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
            || end.is_some_and(|b| b > last || b <= first)
        {
            return Err(range_error());
        }
        let range = bounds.normalize(start, end).map_err(|_| range_error())?;
        let frames = range.unwrap_or([0, bounds.frames]);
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
            speakers: paid && args["speakers"].as_bool().unwrap_or(false),
            speaker_count: if paid {
                args["speaker_count"].as_u64().map(|n| n as u8)
            } else {
                None
            },
        };
        Ok(Self {
            input,
            store,
            bounds,
            track_stored: stored_track.is_some(),
            frames,
            settings,
            paid,
            repaired: AtomicBool::new(false),
        })
    }

    pub(super) fn open(&self, ctx: &Ctx<'_>) -> Result<Box<dyn crate::pcm::Pcm>, Error> {
        self.input.source.check(&self.input.path)?;
        (ctx.progress)(Progress {
            completed: 0,
            total: None,
            message: "解码音轨".into(),
        });
        decode::open(&self.input.path, self.settings.track, ctx.cancel)
    }

    /// 重数出来的和存的边界对不上：文件没变，就是存的坏了；不换掉，以后每次都会停在这里。
    fn verify(&self, counted: Track) -> Result<(), Error> {
        if counted == self.bounds {
            return Ok(());
        }
        self.input.source.check(&self.input.path)?;
        if self.track_stored
            && let Some(store) = &self.store
        {
            store.save_track(&self.settings.recording, self.settings.track, counted)?;
            self.repaired.store(true, Ordering::Relaxed);
        }
        Err(Error::Changed)
    }

    pub(super) fn scan(
        &self,
        audio: &Audio,
        ctx: &Ctx<'_>,
        deadline: Deadline<'_>,
        identity: &Identity,
    ) -> Result<plan::Plan, Error> {
        if identity.max_piece.is_none() && self.paid {
            // 长文件不检测语音，存的边界要另外数一遍：短了就少转一截。
            if self.track_stored {
                let path = &self.input.path;
                self.verify(count(path, self.settings.track, ctx, deadline)?)?;
            }
            return Ok(plan::long_file(self.bounds.origin, self.frames));
        }
        let bounds = self.bounds;
        let frames = self.frames;
        let mut pcm = self.open(ctx)?;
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
        let counted = Track {
            origin: pcm.origin(),
            frames: activity.frames,
        };
        self.verify(counted)?;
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
        // 无留底时本机转写按实测速度的约一半预估。
        if !self.paid && self.store.is_none() {
            let speech_frames: u64 = plan.pieces.iter().map(|p| p.frames[1] - p.frames[0]).sum();
            if speech_frames as f64 / 16000.0 / 30.0 > deadline.work_remaining().as_secs_f64() {
                return Err(Error::TooLarge("没有留底，预计无法在时限内转完".into()));
            }
        }
        Ok(plan)
    }

    pub(super) fn job<'a>(
        &'a self,
        args: &'a Value,
        ctx: &Ctx<'a>,
        deadline: Deadline<'a>,
        progress: &'a dyn Fn(usize, usize),
    ) -> Job<'a> {
        Job {
            store: self.store.as_ref(),
            settings: self.settings.clone(),
            source: &self.input.path,
            fresh: args["fresh"].as_bool().unwrap_or(false),
            after: args["after"].as_str(),
            deadline,
            cancel: ctx.cancel,
            progress,
        }
    }
}

pub(super) fn report_piece(ctx: &Ctx<'_>, n: usize, total: usize) {
    (ctx.progress)(Progress {
        completed: n as u64,
        total: Some(total as u64),
        message: format!("转写第 {n}/{total} 片"),
    })
}

pub(super) fn render(
    work: &Work,
    identity: &Identity,
    outcome: Outcome,
    ctx: &Ctx<'_>,
    elapsed: std::time::Duration,
) -> Result<Output, ToolError> {
    let settings = &work.settings;
    let track = settings.track;
    let mut fresh = vec![];
    let (id, from, total, cached, covers, done_ms, mut next, transcript, note) = match outcome {
        Outcome::Done {
            transcript,
            from,
            cached,
            note,
        } => (
            transcript.id.clone(),
            from,
            transcript.segments.len() as u32,
            cached,
            transcript.range,
            transcript.range[1],
            None,
            Some(transcript),
            note,
        ),
        Outcome::Partial {
            id,
            segments,
            total,
            done_ms,
            next,
            note,
        } => {
            fresh = segments;
            (
                id,
                0,
                total,
                false,
                work.frames.map(|f| work.bounds.origin.ms(f)),
                done_ms,
                Some(json!(next)),
                None,
                note,
            )
        }
    };
    let segments = transcript
        .as_ref()
        .map_or(&fresh[..], |t| &t.segments[from..]);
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
        elapsed.as_secs_f64()
    );
    if !done {
        text.push_str(&format!(
            "\n转到 {}，尚未完成；将 next 原样合并进原参数再调，audio_read 须等转完。",
            time::label(done_ms)
        ));
    } else if total == 0 {
        text.push_str("\n没有听到说话。");
    }
    if let Some(note) = note {
        text.push_str(&format!("\n{note}。"));
    }
    let mut read_after = None;
    let mut page = Vec::new();
    let mut chars = text.chars().count();
    for segment in segments {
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
        if work.store.is_none() {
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
            next = Some(
                json!({"after":crate::job::cursor(&id, segments[page.len()].n - 1),"fresh":false}),
            );
        }
    }
    let speakers = transcript
        .as_ref()
        .map(|t| t.segments.as_slice())
        .unwrap_or(segments)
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
        let stem = Path::new(&work.input.name)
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
