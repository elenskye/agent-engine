//! 音频工具包，清单在 tools/。
mod cloud;
mod find;
mod media;
mod read;
mod transcribe;

use crate::{Error, limits::MAX_FILE_BYTES, store, time};
use engine_core::{
    call::{Ctx, Handler, NamedTempFile, Output, TempFileBuilder, ToolError, Toolkit},
    spend::Ledger,
    tool::ToolSpec,
};
use serde_json::{Map, Value};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Duration,
};

#[derive(Clone, Default)]
pub struct Audio {
    pub ledger: Ledger,
    pub app: String,
    pub region: crate::cloud::Region,
    pub transport: Option<Arc<dyn crate::cloud::transport::Transport>>,
    pub model_dir: Option<PathBuf>,
    pub backend: Option<Arc<dyn Fn() -> Box<dyn crate::backend::Backend> + Send + Sync>>,
    pub clock: Option<Arc<dyn crate::job::Clock + Send + Sync>>,
    /// 命令行在造工具包时指定起算点，库调用默认从执行时起算。
    pub clock_start: Option<Duration>,
    pub vad_params: Option<crate::plan::Params>,
}

impl Audio {
    pub fn from_context(
        app: &str,
        ledger: Ledger,
        audio: &Map<String, Value>,
    ) -> Result<Self, String> {
        let mut out = Self {
            app: app.into(),
            ledger,
            ..Self::default()
        };
        for (key, value) in audio {
            match (
                key.as_str(),
                value.as_str().and_then(crate::cloud::Region::from_name),
            ) {
                ("bailian_region", Some(region)) => out.region = region,
                _ => {
                    return Err(format!(
                        "context 的 audio 里有不认得的「{key}」，或者它的值不对。"
                    ));
                }
            }
        }
        Ok(out)
    }
}

pub fn toolkit() -> Toolkit<Audio> {
    toolkit_with(Audio::default())
}

pub fn toolkit_with(audio: Audio) -> Toolkit<Audio> {
    let manifest = [
        include_str!("../../tools/audio_info.json"),
        include_str!("../../tools/audio_prep.json"),
        include_str!("../../tools/audio_read.json"),
        include_str!("../../tools/audio_find.json"),
        include_str!("../../tools/audio_transcribe.json"),
        include_str!("../../tools/audio_transcribe_cloud.json"),
    ]
    .iter()
    .map(|s| serde_json::from_str(s).expect("工具清单"))
    .collect();
    let ledger = if audio.transport.as_ref().is_some_and(|t| t.is_simulated()) {
        Ledger::Off
    } else {
        audio.ledger.clone()
    };
    Toolkit::new(
        audio,
        manifest,
        [
            ("audio_info", Handler::new(media::info)),
            ("audio_prep", Handler::new(media::prep)),
            ("audio_read", Handler::new(read::run)),
            ("audio_find", Handler::new(find::run)),
            ("audio_transcribe", Handler::new(transcribe::run)),
            (
                "audio_transcribe_cloud",
                Handler::held(cloud::run, cloud::route),
            ),
        ],
    )
    .expect("清单和实现一一对应")
    .with_ledger(ledger)
}

fn shared() -> &'static Toolkit<Audio> {
    static TOOLKIT: OnceLock<Toolkit<Audio>> = OnceLock::new();
    TOOLKIT.get_or_init(toolkit)
}

pub fn manifest() -> Vec<ToolSpec> {
    shared().manifest().to_vec()
}

pub fn call(name: &str, args: &Value, ctx: &Ctx<'_>) -> Result<Output, ToolError> {
    shared().call(name, args, ctx)
}

fn error(e: Error) -> ToolError {
    if matches!(e, Error::StaleCursor) {
        return engine_core::cursor::stale();
    }
    ToolError::new(e.kind(), e.to_string(), e.hint(), e.retry())
}

fn bad(message: impl Into<String>) -> ToolError {
    error(Error::BadArgs(message.into()))
}

struct Input {
    path: PathBuf,
    name: String,
    _temp: Option<NamedTempFile>,
    source: store::Source,
    recording: String,
}

impl Input {
    fn new(args: &Value, ctx: &Ctx<'_>) -> Result<Self, ToolError> {
        let file = args["file"].as_str().unwrap_or_default();
        let name = file
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("audio")
            .to_owned();
        let (path, temp) = if let Some(path) = ctx.files.local_path(file) {
            (path, None)
        } else {
            let bytes = ctx.files.read(file)?;
            if bytes.len() as u64 > MAX_FILE_BYTES {
                return Err(error(Error::TooLarge("文件超过 4 GB".into())));
            }
            let suffix = Path::new(&name)
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| format!(".{e}"))
                .unwrap_or_default();
            let mut temp = TempFileBuilder::new()
                .prefix("engine-audio-")
                .suffix(&suffix)
                .tempfile()
                .map_err(|e| error(e.into()))?;
            temp.write_all(&bytes).map_err(|e| error(e.into()))?;
            (temp.path().to_owned(), Some(temp))
        };
        let source = store::Source::read(&path).map_err(error)?;
        let recording = store::fingerprint_file(&path, ctx.cancel).map_err(error)?;
        source.check(&path).map_err(error)?;
        Ok(Self {
            path,
            name,
            _temp: temp,
            source,
            recording,
        })
    }

    fn subtitle_extension(&self) -> bool {
        [Path::new(&self.name), self.path.as_path()]
            .iter()
            .any(|path| {
                path.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "srt" | "vtt"))
            })
    }

    fn subtitle(&self) -> Result<bool, ToolError> {
        if self.subtitle_extension() {
            return Ok(true);
        }
        let mut buf = [0; 9];
        let n = fs::File::open(&self.path)
            .and_then(|mut f| f.read(&mut buf))
            .map_err(|e| error(e.into()))?;
        let head = &buf[..n];
        Ok(head
            .strip_prefix(b"\xef\xbb\xbf")
            .unwrap_or(head)
            .starts_with(b"WEBVTT"))
    }

    fn check(&self) -> Result<(), ToolError> {
        self.source.check(&self.path).map_err(error)
    }
}

fn track(args: &Value) -> Result<u32, ToolError> {
    u32::try_from(args["track"].as_u64().unwrap_or(1)).map_err(|_| bad("音轨编号太大"))
}

/// 结束时间超过音轨终点不到一秒的，是按显示的时间往上取整来的：算到终点。
fn rounded_end(end: Option<u64>, last: u64) -> Option<u64> {
    end.map(|b| if b < last + 1000 { b.min(last) } else { b })
}

/// `[start, end)` 在不在所问的时间里：起止相同的当一个时间点，算起点、不算终点（和 engine-txt 按时间读字幕一样）。
fn overlaps(start: u64, end: u64, [from, to]: [Option<u64>; 2]) -> bool {
    from.is_none_or(|a| end > a || start == end && start >= a) && to.is_none_or(|b| start < b)
}

fn times(args: &Value) -> Result<[Option<u64>; 2], ToolError> {
    let parse = |key: &str| {
        args[key]
            .as_str()
            .map(|s| time::parse(s).ok_or_else(|| bad(format!("{key} 时间写法不对"))))
            .transpose()
    };
    let (start, end) = (parse("start")?, parse("end")?);
    Ok([start, end])
}
