//! 错误：App 按种类分辨（`kind`），`Display` 是一句简短中文，不带路径和文件内容。
//!
//! `kind`、`hint`、`retry` 对应 engine-core 的 `ToolError`（清单里 `errors` 的三列），工具包直接映射。

use std::fmt;

use engine_core::Cancelled;

/// 本引擎的错误。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// 文件头认不出是图片。
    NotImage,
    /// 认得格式但解不开（文件坏了）；里面是一句说明，可以为空。
    DecodeFailed(String),
    /// SVG 过不了解析关（DTD 外部实体、解析不了）；里面是一句说明。
    UnsafeSvg(String),
    /// 元数据的结构认不得、改不了（要重写元数据且不能安全搬运时）；里面是一句说明。
    MetadataUnsupported(String),
    /// 写出后读回核对没过（引擎自己的错），没有交出文件；里面是一句说明。
    VerifyFailed(String),
    /// 超了上限；里面是一句说明，如「图片 80000×1000，超过单边 65535 像素」。
    TooLarge(String),
    /// 这里做不了：一句原因，如「HEIC 只在 macOS 上能解」。
    Unsupported(&'static str),
    /// 参数不对（框落到图外这类清单 Schema 管不到的）；里面是一句说明。
    BadArgs(String),
    /// 系统的文字识别这次没跑成，再调多半就好。
    OcrFailed,
    /// 引擎内部出错。
    Internal,
    /// 已取消。
    Cancelled,
    /// 读写出错（只留种类，不留路径）。
    Io(std::io::ErrorKind),
}

impl Error {
    /// 给 App 和模型分辨的种类，和工具清单 `errors` 里的 `kind` 一致。
    pub fn kind(&self) -> &'static str {
        match self {
            Error::NotImage => "not_image",
            Error::DecodeFailed(_) => "decode_failed",
            Error::UnsafeSvg(_) => "unsafe_svg",
            Error::MetadataUnsupported(_) => "metadata_unsupported",
            Error::VerifyFailed(_) => "verify_failed",
            Error::TooLarge(_) => "too_large",
            Error::Unsupported(_) => "unsupported",
            Error::BadArgs(_) => "bad_args",
            Error::OcrFailed => "ocr_failed",
            Error::Internal => "internal",
            Error::Cancelled => "cancelled",
            Error::Io(_) => "file",
        }
    }

    /// 给模型的下一步建议。
    pub fn hint(&self) -> String {
        match self {
            Error::NotImage => "检查文件格式，换一张图片。".into(),
            Error::DecodeFailed(_) => "文件可能坏了，换原图或重新导出。".into(),
            Error::UnsafeSvg(_) => "换一份不带外部实体、能正常打开的 SVG。".into(),
            Error::MetadataUnsupported(_) => {
                "看说明里是哪种结构；如需去除定位信息，先换可处理的图片格式。".into()
            }
            Error::VerifyFailed(_) => {
                "告诉用户这次没能整理；可以换 metadata 选项或格式再试。".into()
            }
            Error::TooLarge(_) => "先用 image_prep 缩小，或换一张小一些的图。".into(),
            Error::Unsupported(_) => "在 macOS 上做，或先转成 PNG / JPEG。".into(),
            Error::BadArgs(_) => "照说明改参数再调。".into(),
            Error::OcrFailed => "原样再调一次；还不行就告诉用户。".into(),
            Error::Internal => "告诉用户引擎出了错，可以再试一次。".into(),
            Error::Cancelled => "需要时重新调用。".into(),
            Error::Io(_) => "确认文件存在、可读。".into(),
        }
    }

    /// 原样再调一次有没有可能成功。
    pub fn retry(&self) -> bool {
        matches!(self, Error::Io(_) | Error::OcrFailed | Error::Internal)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let with = |f: &mut fmt::Formatter<'_>, head: &str, detail: &str| {
            if detail.is_empty() {
                write!(f, "{head}。")
            } else {
                write!(f, "{head}：{detail}")
            }
        };
        match self {
            Error::NotImage => f.write_str("这不是能读的图片。"),
            Error::DecodeFailed(d) => with(f, "图片无法解码", d),
            Error::UnsafeSvg(d) => with(f, "SVG 带外部实体或解析不了", d),
            Error::MetadataUnsupported(d) => with(f, "这份图片的元数据结构改不了", d),
            Error::VerifyFailed(d) => with(f, "整理出的图片核对不过，没有交出文件", d),
            Error::TooLarge(d) => with(f, "图片超过上限", d),
            Error::Unsupported(d) => write!(f, "{d}"),
            Error::BadArgs(d) => f.write_str(d),
            Error::OcrFailed => f.write_str("系统的文字识别这次没跑成。"),
            Error::Internal => f.write_str("引擎内部出错。"),
            Error::Cancelled => f.write_str("已取消。"),
            Error::Io(_) => f.write_str("读文件出错。"),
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
