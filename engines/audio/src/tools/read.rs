use super::{Audio, Input, bad, error, rounded_end, times, track};
use crate::{
    Error, decode,
    limits::{MAX_FILE_BYTES, READ_CHARS},
    store::{Store, Version},
    time,
    transcript::Segment,
};
use engine_core::{
    call::{Ctx, Output, Quote, ToolError},
    find::{Source, one_line},
};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, fs};

#[derive(Debug, Serialize)]
struct Filter {
    track: u32,
    time: [Option<u64>; 2],
    segments: Option<[u32; 2]>,
    speaker: Option<String>,
}

impl Filter {
    fn parse(args: &Value) -> Result<Self, ToolError> {
        let time = times(args)?;
        if time[1] == Some(0) || matches!(time, [Some(a), Some(b)] if a >= b) {
            return Err(bad("结束时间须晚于开始时间"));
        }
        let segments = args["segments"]
            .as_str()
            .map(|s| {
                let parse = |n: &str| n.parse::<u32>().ok().filter(|n| *n > 0);
                let range = if let Some((a, b)) = s.split_once('-') {
                    parse(a).zip(if b.is_empty() {
                        Some(u32::MAX)
                    } else {
                        parse(b)
                    })
                } else {
                    parse(s).map(|n| (n, n))
                };
                range
                    .filter(|(a, b)| a <= b)
                    .map(|(a, b)| [a, b])
                    .ok_or_else(|| bad("段号范围应为 2-5、3 或 10-，从 1 起"))
            })
            .transpose()?;
        if segments.is_some() && time.iter().any(Option::is_some) {
            return Err(bad("segments 和 start / end 只能选一种"));
        }
        Ok(Self {
            track: track(args)?,
            time,
            segments,
            speaker: args["speaker"].as_str().map(str::to_owned),
        })
    }

    fn fingerprint(&self) -> String {
        Sha256::digest(serde_json::to_vec(self).expect("筛选条件"))[..4]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn matches(&self, s: &Segment) -> bool {
        self.segments.is_none_or(|r| r[0] <= s.n && s.n <= r[1])
            && self.time[0]
                .is_none_or(|a| s.end_ms > a || s.start_ms == s.end_ms && s.start_ms == a)
            && self.time[1].is_none_or(|b| s.start_ms < b)
            && self
                .speaker
                .as_ref()
                .is_none_or(|speaker| s.speaker.as_ref() == Some(speaker))
    }
}

/// 续页游标，写成 `<稿件>.<筛选条件的指纹>.<已给几段>`：模型要原样抄，越短越不容易错。
/// 稿件是留底的稿件编号；字幕没有编号，用文件指纹的前 12 位。
pub(super) struct Cursor {
    document: String,
    filter: String,
    seen: usize,
}

impl Cursor {
    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.rsplitn(3, '.');
        let seen = parts.next()?.parse().ok()?;
        let filter = parts.next()?.to_owned();
        let document = parts.next()?.to_owned();
        Some(Self {
            document,
            filter,
            seen,
        })
    }

    /// 从 `id` 那一版稿的第 `seen + 1` 段接着读整份。
    pub(super) fn whole(id: &str, track: u32, seen: usize) -> String {
        let filter = Filter {
            track,
            time: [None; 2],
            segments: None,
            speaker: None,
        };
        Self::text(id, &filter, seen)
    }

    fn text(document: &str, filter: &Filter, seen: usize) -> String {
        format!("{document}.{}.{seen}", filter.fingerprint())
    }
}

pub(super) struct Document {
    pub segments: Vec<Segment>,
    id: Option<String>,
    route: String,
    pub(super) precision: String,
    range: [u64; 2],
    pub source: Source,
}

impl Document {
    fn load(
        audio: &Audio,
        input: &Input,
        filter: &Filter,
        cursor: Option<&Cursor>,
        ctx: &Ctx<'_>,
    ) -> Result<Self, ToolError> {
        if input.subtitle()? {
            if filter.track != 1 {
                // audio_info 不收字幕，不能照音轨超出那样叫人去查
                return Err(ToolError::new(
                    "no_audio_track",
                    "字幕文件不分音轨。",
                    "去掉 track 再调。",
                    false,
                ));
            }
            if cursor.is_some_and(|c| c.document != input.recording[..12]) {
                return Err(error(Error::StaleCursor));
            }
            let bytes = fs::read(&input.path).map_err(|e| error(e.into()))?;
            let parsed = engine_txt::subtitles(
                &bytes,
                &engine_txt::Options {
                    max_bytes: MAX_FILE_BYTES,
                    cancel: ctx.cancel.clone(),
                    ..Default::default()
                },
            )
            .map_err(|e| {
                let (message, hint) = match e.kind() {
                    "unknown_encoding" => (e.to_string(), "另存成 UTF-8 字幕再读。".into()),
                    "damaged" => (
                        "读不懂这份字幕：一条都没认出来。".into(),
                        "时间行应形如 00:00:01.000 --> 00:00:02.000；改好或换一份字幕再读。".into(),
                    ),
                    _ => (e.to_string(), e.hint()),
                };
                ToolError::new(e.kind(), message, hint, e.retry())
            })?;
            let mut segments = vec![];
            for cue in parsed.cues {
                for voice in cue.voices {
                    segments.push(Segment {
                        n: segments.len() as u32 + 1,
                        start_ms: cue.start_ms,
                        end_ms: cue.end_ms.max(cue.start_ms),
                        speaker: voice.speaker,
                        text: voice.text,
                        seam: false,
                        words: vec![],
                    });
                }
            }
            let range = [
                segments.iter().map(|s| s.start_ms).min().unwrap_or(0),
                segments.iter().map(|s| s.end_ms).max().unwrap_or(0),
            ];
            return Ok(Self {
                segments,
                id: None,
                route: "subtitle".into(),
                precision: "subtitle".into(),
                range,
                source: Source::Text,
            });
        }
        let missing = || {
            error(if cursor.is_some() {
                Error::StaleCursor
            } else {
                // 没有这条音轨时别说成没有稿，叫人去转也转不了
                match decode::info(&input.path, ctx.cancel) {
                    Ok(media) if filter.track as usize > media.tracks.len() => {
                        Error::NoAudioTrack(media.tracks.len() as u32)
                    }
                    Err(e @ (Error::NoAudioTrack(_) | Error::Cancelled)) => e,
                    _ => Error::NoTranscript(String::new()),
                }
            })
        };
        let store = Store::at(&audio.ledger).ok_or_else(missing)?;
        let f = if let Some(cursor) = cursor {
            match store
                .version(&input.recording, &cursor.document)
                .map_err(error)?
            {
                Version::Done(f) if f.state.settings.track == filter.track => f,
                _ => return Err(error(Error::StaleCursor)),
            }
        } else {
            let range = match filter.time {
                [None, None] => None,
                [a, b] => {
                    let tracks = store.tracks(&input.recording).map_err(error)?;
                    let (bounds, whole) = if let Some(t) = tracks.get(&filter.track) {
                        ([t.origin.ms(0), t.origin.ms(t.frames)], true)
                    } else {
                        let state = store
                            .best(&input.recording, filter.track, None)
                            .map_err(error)?
                            .ok_or_else(missing)?
                            .state;
                        (state.covers, state.settings.range.is_none())
                    };
                    // 只盖住一段的稿，它的终点不是音轨的终点。
                    let b = if whole { rounded_end(b, bounds[1]) } else { b };
                    Some([a.unwrap_or(bounds[0]), b.unwrap_or(bounds[1])])
                }
            };
            if range.is_some_and(|[a, b]| a >= b) {
                return Err(missing());
            }
            store
                .best(&input.recording, filter.track, range)
                .map_err(error)?
                .ok_or_else(missing)?
        };
        let precision = match f.state.precision {
            crate::transcript::Precision::Sentence => "sentence",
            crate::transcript::Precision::Segment => "segment",
        };
        Ok(Self {
            segments: f.transcript.segments,
            id: Some(f.transcript.id),
            route: f.transcript.route,
            precision: precision.into(),
            range: f.transcript.range,
            source: Source::Asr,
        })
    }

    pub(super) fn precision_label(&self) -> &str {
        match self.precision.as_str() {
            "sentence" => "句级",
            "segment" => "段级",
            _ => "字幕时间",
        }
    }

    pub(super) fn speakers(&self) -> BTreeSet<&str> {
        self.segments
            .iter()
            .filter_map(|s| s.speaker.as_deref())
            .collect()
    }
}

pub(super) fn selected(
    audio: &Audio,
    args: &Value,
    ctx: &Ctx<'_>,
) -> Result<(Document, Vec<usize>), ToolError> {
    let filter = Filter::parse(args)?;
    let input = Input::new(args, ctx)?;
    let doc = Document::load(audio, &input, &filter, None, ctx)?;
    input.check()?;
    let selected = doc
        .segments
        .iter()
        .enumerate()
        .filter(|(_, s)| filter.matches(s))
        .map(|(i, _)| i)
        .collect();
    Ok((doc, selected))
}

pub(super) fn run(
    audio: &Audio,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let filter = Filter::parse(args)?;
    let input = Input::new(args, ctx)?;
    let cursor = args["after"]
        .as_str()
        .map(|s| Cursor::parse(s).ok_or_else(|| error(Error::StaleCursor)))
        .transpose()?;
    if cursor
        .as_ref()
        .is_some_and(|c| c.filter != filter.fingerprint())
    {
        return Err(error(Error::StaleCursor));
    }
    let doc = Document::load(audio, &input, &filter, cursor.as_ref(), ctx)?;
    let selected: Vec<_> = doc.segments.iter().filter(|s| filter.matches(s)).collect();
    let total = selected.len();
    let seen = cursor.map_or(0, |c| c.seen);
    let remaining = selected
        .get(seen..)
        .ok_or_else(|| error(Error::StaleCursor))?;
    let speakers = doc.speakers();
    let mut text = format!(
        "{}–{}，共 {} 段，{} 个说话人，{} / {}。",
        time::label(doc.range[0]),
        time::label(doc.range[1]),
        total,
        speakers.len(),
        doc.route,
        doc.precision_label()
    );
    if total == 0 {
        if filter
            .speaker
            .as_ref()
            .is_some_and(|s| !speakers.contains(s.as_str()))
        {
            text.push_str(&format!(
                "\n没有这个说话人。已有说话人：{}。",
                if speakers.is_empty() {
                    "无".into()
                } else {
                    speakers.iter().copied().collect::<Vec<_>>().join("、")
                }
            ));
        } else {
            text.push_str("\n所选范围没有段。");
        }
    }
    let mut chars = 0;
    let mut page = vec![];
    for s in remaining {
        ctx.cancel.check()?;
        let speaker = s
            .speaker
            .as_ref()
            .map(|s| format!(" {s}："))
            .unwrap_or_else(|| " ".into());
        // 一段就超过一页的只给开头，data 里也一样
        let omitted = s.text.chars().count().saturating_sub(READ_CHARS);
        let shown: String = if omitted > 0 {
            s.text.chars().take(READ_CHARS).collect()
        } else {
            s.text.clone()
        };
        let mut line = format!(
            "\n[{}]{}{}",
            time::label(s.start_ms),
            speaker,
            one_line(&shown)
        );
        if omitted > 0 {
            let how = if doc.id.is_some() {
                "用 audio_find 定位；整段原文在转写交回的 .vtt 附件里"
            } else {
                "用 txt_read 读原字幕文件，或用 audio_find 定位"
            };
            line.push_str(&format!(
                "…\n（第 {} 段还有 {omitted} 字没给：{how}。）",
                s.n
            ));
        }
        let len = line.chars().count();
        if !page.is_empty() && chars + len > READ_CHARS {
            break;
        }
        chars += len;
        text.push_str(&line);
        // 逐字时间只给 audio_find 细化命中处，一页交出去会大几十倍。
        let mut segment = json!(Segment {
            words: vec![],
            text: shown,
            ..(*s).clone()
        });
        if omitted > 0 {
            segment["omitted_chars"] = json!(omitted);
        }
        page.push(segment);
    }
    let end = seen + page.len();
    let truncated = end < total;
    let next = truncated.then(|| {
        let document = doc.id.as_deref().unwrap_or(&input.recording[..12]);
        json!({"after": Cursor::text(document, &filter, end)})
    });
    if truncated {
        text.push_str("\n还有后续段，传入 next 续取。");
    }
    let mut data = json!({"route":doc.route,"precision":doc.precision,"segments":page,"total":total,"truncated":truncated});
    if let Some(id) = doc.id {
        data["id"] = json!(id);
    }
    input.check()?;
    Ok(Output {
        text,
        data,
        next,
        ..Default::default()
    })
}
