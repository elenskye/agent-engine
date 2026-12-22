//! 错误：App 按种类分辨（`kind`），`Display` 是一句简短中文，不带路径和文件内容。

use std::fmt;

use engine_core::Cancelled;

/// 本引擎的错误。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// 认不出是音频或带音轨的视频，或解不开；里面是一句说明，可以为空。
    NotAudio(String),
    /// 视频里没有音轨，或 `track` 超出；里面是有几条。
    NoAudioTrack(u32),
    /// 没装本机转写的库或模型，或版本不对；里面是一句说明。
    NoLocalModel(String),
    /// 找不到盖住所问范围的完成稿；里面是一句说明，可以为空。
    NoTranscript(String),
    /// 同一份录音、同一种设置正在别的进程里转。
    Busy,
    /// `after` 对不上录音、稿件版本、设置或筛选条件。
    StaleCursor,
    /// 转写途中录音文件变了。
    Changed,
    /// 超了上限；里面是一句说明。
    TooLarge(String),
    /// 到时限了还没做完，做了的没留下；里面是一句说明。
    Timeout(String),
    /// 这里做不了：一句原因。
    Unsupported(&'static str),
    /// 参数不对（清单 Schema 管不到的）；里面是一句说明。
    BadArgs(String),
    /// 引擎内部出错；里面是一句说明，可以为空。
    Internal(String),
    /// 已取消。
    Cancelled,
    /// 读写出错（只留种类，不留路径）。
    Io(std::io::ErrorKind),
}

impl Error {
    /// 给 App 和模型分辨的种类，和工具清单 `errors` 里的 `kind` 一致。
    pub fn kind(&self) -> &'static str {
        match self {
            Error::NotAudio(_) => "not_audio",
            Error::NoAudioTrack(_) => "no_audio_track",
            Error::NoLocalModel(_) => "no_local_model",
            Error::NoTranscript(_) => "no_transcript",
            Error::Busy => "busy",
            Error::StaleCursor => "stale_cursor",
            Error::TooLarge(_) => "too_large",
            Error::Timeout(_) => "timeout",
            Error::Unsupported(_) => "unsupported",
            Error::BadArgs(_) => "bad_args",
            Error::Internal(_) => "internal",
            Error::Cancelled => "cancelled",
            Error::Changed | Error::Io(_) => "file",
        }
    }

    /// 给模型的下一步建议；空的由清单补（`ToolError::with_defaults`）。
    pub fn hint(&self) -> String {
        match self {
            Error::NoAudioTrack(0) => "换一份带声音的文件。".into(),
            Error::NoAudioTrack(_) => "先用 audio_info 查可用音轨，再指定 track。".into(),
            Error::NoTranscript(_) => {
                "先用 audio_info 查看已有稿，或用 audio_transcribe 转写所需时间段。".into()
            }
            Error::Changed => "等文件写完、不再变了，再重新调用。".into(),
            Error::TooLarge(_) => "用 start / end 缩小范围，或换小一些的文件。".into(),
            Error::Timeout(_) => "缩小时间范围再试。".into(),
            Error::Unsupported(_) if cfg!(target_os = "macos") => {
                "请重装启用 audio-local 的 engine；已有的 .vtt、.srt 仍然能读。".into()
            }
            Error::Unsupported(_) => "在 macOS 上做；已有的 .vtt、.srt 在哪都能读。".into(),
            Error::BadArgs(_) => "照说明改参数再调。".into(),
            Error::Io(_) => "确认文件存在、可读。".into(),
            _ => String::new(),
        }
    }

    /// 原样再调一次有没有可能成功。
    pub fn retry(&self) -> bool {
        matches!(self, Error::Busy | Error::Io(_) | Error::Internal(_))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let with = |f: &mut fmt::Formatter<'_>, head: &str, detail: &str| {
            if detail.is_empty() {
                write!(f, "{head}。")
            } else {
                write!(f, "{head}：{detail}。")
            }
        };
        match self {
            Error::NotAudio(d) => with(f, "这不是能读的音频或带音轨的视频", d),
            Error::NoAudioTrack(0) => f.write_str("这份文件里没有音轨。"),
            Error::NoAudioTrack(n) => write!(f, "没有这条音轨，一共 {n} 条。"),
            Error::NoLocalModel(d) => with(f, "这台机器用不了本机转写", d),
            Error::NoTranscript(d) => with(f, "找不到盖住所问范围的完成稿", d),
            Error::Busy => f.write_str("这份录音正在用同样的设置转写。"),
            Error::StaleCursor => f.write_str("续取参数对不上这份录音、这一版稿或原来的条件。"),
            Error::Changed => f.write_str("处理途中录音文件变了，没有交出结果。"),
            Error::TooLarge(d) => with(f, "超过上限", d),
            Error::Timeout(d) => with(f, "到时限还没做完", d),
            Error::Unsupported(d) => write!(f, "{d}"),
            Error::BadArgs(d) => f.write_str(d),
            Error::Internal(d) => with(f, "引擎内部出错", d),
            Error::Cancelled => f.write_str("已取消。"),
            Error::Io(_) => f.write_str("读写文件出错。"),
        }
    }
}

impl std::error::Error for Error {}

impl From<Cancelled> for Error {
    fn from(_: Cancelled) -> Self {
        Error::Cancelled
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e.kind())
    }
}
