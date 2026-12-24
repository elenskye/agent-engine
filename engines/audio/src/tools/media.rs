use super::{Audio, Input, bad, error, rounded_end, times, track};
use crate::{
    Error,
    decode::{self, Format},
    limits::MAX_DURATION_MS,
    store::{Status, Store, Track},
    time::{self, FRAMES_PER_MS, RATE},
};
use engine_core::call::{
    Attachment, AttachmentContent, Ctx, NamedTempFile, Output, Quote, TempFileBuilder, ToolError,
};
use serde_json::{Value, json};
use std::path::Path;

pub(super) fn info(
    audio: &Audio,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let input = Input::new(args, ctx)?;
    if input.subtitle_extension() {
        return Err(ToolError::new(
            "not_audio",
            "这是字幕文件。",
            "用 audio_read 读字幕。",
            false,
        ));
    }
    let media = decode::info(&input.path, ctx.cancel).map_err(error)?;
    let mut data = serde_json::to_value(&media).expect("音轨信息");
    if media.bitrate.is_none() {
        data.as_object_mut().unwrap().remove("bitrate");
    }
    let mut text = format!(
        "{}，{}，{} Hz，{} 声道，{} 条音轨",
        time::label(media.duration_ms),
        media.codec,
        media.sample_rate,
        media.channels,
        media.tracks.len()
    );
    if let Some(bitrate) = media.bitrate {
        text.push_str(&format!("，{bitrate} bps"));
    }
    for t in &media.tracks {
        text.push_str(&format!(
            "\n音轨 {}：{}，{} Hz，{} 声道，{}–{}{}",
            t.n,
            t.codec,
            t.sample_rate,
            t.channels,
            time::label(t.start_ms),
            time::label(t.start_ms + t.duration_ms),
            t.language
                .as_ref()
                .map(|l| format!("，{l}"))
                .unwrap_or_default()
        ));
    }
    if !media.metadata.is_empty() {
        text.push_str("\n元数据：");
        for (key, value) in &media.metadata {
            text.push_str(&format!("\n{key}：{value}"));
        }
    }
    for chapter in &media.chapters {
        text.push_str(&format!(
            "\n章节 {}–{}：{}",
            time::label(chapter.start_ms),
            time::label(chapter.end_ms),
            chapter.title
        ));
    }
    let mut transcripts = vec![];
    if let Some(store) = Store::at(&audio.ledger) {
        for (state, done_ms) in store.summaries(&input.recording).map_err(error)? {
            let complete = state.status == Status::Done;
            text.push_str(&format!(
                "\n稿件 {}：{} / {}，{}–{}，{} 个说话人，{}",
                state.id(),
                state.settings.route,
                state.settings.model,
                time::label(state.covers[0]),
                time::label(state.covers[1]),
                state.speakers,
                if complete {
                    "已完成".into()
                } else {
                    format!("转到 {}", time::label(done_ms))
                }
            ));
            let mut item = json!({"id":state.id(),"route":state.settings.route,"model":state.settings.model,"track":state.settings.track,"range":state.covers,"speakers":state.speakers,"speaker_enabled":state.settings.speakers,"complete":complete,"done_ms":done_ms});
            // 同一段录音的几版稿靠这几样分得开
            let settings = &state.settings;
            if let Some(language) = &settings.language {
                text.push_str(&format!("，语言 {language}"));
                item["language"] = json!(language);
            }
            if let Some(count) = settings.speaker_count {
                text.push_str(&format!("，提示 {count} 人"));
                item["speaker_count_hint"] = json!(count);
            }
            if let Some(region) = &settings.region {
                text.push_str(&format!("，地域 {region}"));
                item["region"] = json!(region);
            }
            if let Some(cloud) = &state.cloud {
                let pending: Vec<_> = cloud
                    .requests
                    .iter()
                    .filter(|p| p.answered.is_none())
                    .collect();
                if !pending.is_empty() {
                    for request in &pending {
                        let paid = cloud.billed.contains_key(&request.id);
                        text.push_str(match (request.task.is_some(), paid) {
                            (true, true) => "，百炼已转好、已付费，还没取回结果",
                            (true, false) => "，百炼还在转",
                            (false, true) => "，有一次已付费、结果取不到",
                            (false, false) => "，有一次请求结果不明",
                        });
                    }
                    item["requests"] = json!(pending.iter().map(|p| &p.id).collect::<Vec<_>>());
                }
            }
            transcripts.push(item);
        }
    }
    if transcripts.is_empty() {
        text.push_str("\n没有留底稿。");
    }
    data["transcripts"] = json!(transcripts);
    input.check()?;
    Ok(Output {
        text,
        data,
        ..Default::default()
    })
}

pub(super) fn prep(
    _: &Audio,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let input = Input::new(args, ctx)?;
    let track = track(args)?;
    let [start, end] = times(args)?;
    let mut pcm = decode::open(&input.path, track, ctx.cancel).map_err(error)?;
    let origin = pcm.origin();
    let frames = pcm
        .skip(MAX_DURATION_MS * FRAMES_PER_MS + 1, ctx.cancel)
        .map_err(error)?;
    if frames > MAX_DURATION_MS * FRAMES_PER_MS {
        return Err(error(Error::TooLarge("时长超过 12 小时".into())));
    }
    let first = origin.ms(0);
    let last = origin.ms(frames);
    let end = rounded_end(end, last);
    // 不写范围的不在这里查：不到半毫秒的录音起止取整后一样，按帧才看得出有没有。
    if start.is_some_and(|a| a < first || a >= last)
        || end.is_some_and(|b| b <= start.unwrap_or(first) || b > last)
    {
        return Err(bad(format!(
            "裁切范围不合法，这条音轨从 {} 到 {}",
            time::label(first),
            time::label(last)
        )));
    }
    let range = Track { origin, frames }.normalize(start, end);
    let Some([from, to]) = range
        .ok()
        .map(|r| r.unwrap_or([0, frames]))
        .filter(|[a, b]| a < b)
    else {
        return Err(bad(format!(
            "所选范围没有采样帧，这条音轨从 {} 到 {}",
            time::label(first),
            time::label(last)
        )));
    };
    let (format, ext, mime) = if args["format"] == "m4a" {
        (Format::M4a, "m4a", "audio/mp4")
    } else {
        (Format::Wav16k, "wav", "audio/wav")
    };
    drop(pcm);
    let mut pcm = decode::open(&input.path, track, ctx.cancel).map_err(error)?;
    let temp = TempFileBuilder::new()
        .prefix("engine-audio-")
        .suffix(&format!(".{ext}"))
        .tempfile()
        .map_err(|e| error(e.into()))?;
    // AudioToolbox 要求输出路径尚不存在，先在私有临时目录写。
    let mut builder = TempFileBuilder::new();
    builder.prefix("engine-audio-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let dir = builder.tempdir().map_err(|e| error(e.into()))?;
    let encoded = dir.path().join(format!("audio.{ext}"));
    let exported =
        decode::export(&mut *pcm, from..to, format, &encoded, ctx.cancel).map_err(error)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&encoded, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| error(e.into()))?;
    }
    let path = temp.into_temp_path();
    std::fs::rename(&encoded, &path).map_err(|e| error(e.into()))?;
    let temp = NamedTempFile::from_parts(
        std::fs::File::open(&path).map_err(|e| error(e.into()))?,
        path,
    );
    input.check()?;
    let stem = Path::new(&input.name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("audio");
    let filename = if start.is_none() && end.is_none() {
        format!("{stem}.{ext}")
    } else {
        format!("{stem}-{}-{}.{ext}", origin.ms(from), origin.ms(to))
    };
    let duration_ms = (exported.frames + FRAMES_PER_MS / 2) / FRAMES_PER_MS;
    Ok(Output {
        text: format!(
            "已转换音轨 {track}，{}，16 kHz 单声道。",
            time::label(duration_ms)
        ),
        data: json!({"format":format,"duration_ms":duration_ms,"sample_rate":RATE,"channels":1,"attachment":filename}),
        attachments: vec![Attachment {
            filename,
            mime_type: mime.into(),
            content: AttachmentContent::TempFile(temp),
        }],
        ..Default::default()
    })
}
