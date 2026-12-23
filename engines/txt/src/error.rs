//! 错误：App 按种类分辨（`kind`），`Display` 是一句简短中文，不带路径和文件内容。
//!
//! `kind`、`hint`、`retry` 对应 engine-core 的 `ToolError`（清单里 `errors` 的三列），工具包直接映射。

use std::fmt;

use engine_core::Cancelled;

/// 本引擎的错误。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// 不是文字文件（二进制、压缩包……）。
    NotText,
    /// 认不出编码。
    UnknownEncoding,
    /// 调用方给的编码名不认识，或是本引擎不支持的编码（如 HZ）。
    BadEncodingName(String),
    /// 这种文件归别的引擎。
    OtherEngine(OtherFormat),
    /// EPUB 的正文加了密（版权保护）。
    Drm,
    /// 文件坏了。
    Damaged,
    /// 要读的范围不存在；里面是一句说明，如「第 500 行，一共 320 行」。
    BadRange(String),
    /// 文件超过上限（字节）。
    TooLarge { limit: u64 },
    /// 这里做不了：一句原因，如「RTF 只在 macOS 上能读」。
    Unsupported(&'static str),
    /// 已取消。
    Cancelled,
    /// 问法不对：正则写错、太大（core 的 `Finder::regex` 交回的一句话）。
    BadQuery(String),
    /// 这种格式只能读，不能改（EPUB、RTF）。
    ReadOnlyFormat(crate::Format),
    /// 这种编码只能读，不能照原样写回（HZ）；里面是编码名。
    ReadOnlyEncoding(String),
    /// 改出的文件没有通过核对。
    VerifyFailed,
    /// 读文件出错（只留种类，不留路径）。
    Io(std::io::ErrorKind),
}

impl Error {
    /// 给 App 和模型分辨的种类，和工具清单 `errors` 里的 `kind` 一致。
    pub fn kind(&self) -> &'static str {
        match self {
            Error::NotText => "not_text",
            Error::UnknownEncoding => "unknown_encoding",
            Error::BadEncodingName(_) => "bad_args",
            Error::OtherEngine(_) => "other_engine",
            Error::Drm => "drm",
            Error::Damaged => "damaged",
            Error::BadRange(_) => "bad_range",
            Error::TooLarge { .. } => "too_large",
            Error::Unsupported(_) => "unsupported",
            Error::Cancelled => "cancelled",
            Error::BadQuery(_) => "bad_args",
            Error::ReadOnlyFormat(_) => "read_only_format",
            Error::ReadOnlyEncoding(_) => "read_only_encoding",
            Error::VerifyFailed => "verify_failed",
            Error::Io(_) => "file",
        }
    }

    /// 给模型的下一步。
    pub fn hint(&self) -> String {
        match self {
            Error::NotText => "换一个文件，或用对应格式的工具。".into(),
            Error::UnknownEncoding => "用 encoding 参数指定编码，如 gbk、big5、shift_jis。".into(),
            Error::BadEncodingName(_) => "换成常见的编码名，如 utf-8、gbk、big5、utf-16le。".into(),
            Error::OtherEngine(f) => match f.tool() {
                Some(_) if *f == OtherFormat::Image => {
                    "用 image_ocr 认图里的字，用 image_info 看图片信息。".into()
                }
                Some(tool) if matches!(f, OtherFormat::Audio | OtherFormat::Video) => {
                    format!("用 {tool} 转成文字，用 audio_info 看时长和音轨。")
                }
                Some(tool) => format!("用 {tool} 读。"),
                None => format!("告诉用户：{}文件引擎还读不了。", f.label()),
            },
            Error::Drm => "告诉用户这本书有版权保护，请换没加密的版本。".into(),
            Error::Damaged => "告诉用户文件坏了。".into(),
            Error::BadRange(_) => "先用 txt_info 或 txt_outline 看范围。".into(),
            Error::TooLarge { .. } => "告诉用户文件太大，或请用户先拆开。".into(),
            Error::Unsupported(_) => "告诉用户这里读不了这种文件。".into(),
            Error::Cancelled => "用户取消了，不用重试。".into(),
            Error::BadQuery(_) => "照说明改好正则再找；只找字的话去掉 regex。".into(),
            Error::ReadOnlyFormat(_) => {
                "EPUB、RTF 引擎不改：告诉用户在电子书或文字编辑器里改，或另存成 .txt、.md 再改。"
                    .into()
            }
            Error::ReadOnlyEncoding(_) => "告诉用户先另存成 UTF-8 再改。".into(),
            Error::VerifyFailed => "告诉用户这次没能改；可以少改几处、分几批再试。".into(),
            Error::Io(_) => "确认路径对、文件还在、有权限读。".into(),
        }
    }

    /// 换个参数或稍后再试有没有用。
    pub fn retry(&self) -> bool {
        matches!(
            self,
            Error::UnknownEncoding
                | Error::BadEncodingName(_)
                | Error::BadRange(_)
                | Error::BadQuery(_)
        )
    }
}

/// engine-core 解编码的错误 → 本引擎的种类（`not_text`、`unknown_encoding`、`bad_args`）。
impl From<engine_core::encoding::DecodeError> for Error {
    fn from(e: engine_core::encoding::DecodeError) -> Error {
        use engine_core::encoding::DecodeError;
        match e {
            DecodeError::NotText => Error::NotText,
            DecodeError::BadEncodingName(name) => Error::BadEncodingName(name),
            _ => Error::UnknownEncoding,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotText => f.write_str("这不是文字文件。"),
            Error::UnknownEncoding => f.write_str("认不出这份文件的编码。"),
            Error::BadEncodingName(name) => write!(f, "不认识或不支持编码「{}」。", clip(name, 40)),
            Error::OtherEngine(of) => write!(f, "这是{}文件，engine-txt 不读。", of.label()),
            Error::Drm => f.write_str("这本 EPUB 有版权保护，读不了。"),
            Error::Damaged => f.write_str("文件坏了，打不开。"),
            Error::BadRange(what) => write!(f, "没有这一段：{what}。"),
            Error::TooLarge { limit } => {
                write!(f, "文件太大（超过 {} MB）。", limit / (1024 * 1024))
            }
            Error::Unsupported(why) => write!(f, "{why}。"),
            Error::Cancelled => f.write_str("已取消。"),
            Error::BadQuery(why) => f.write_str(why),
            Error::ReadOnlyFormat(of) => write!(f, "{} 只能读，不能改。", of.label()),
            Error::ReadOnlyEncoding(name) => {
                write!(f, "{} 编码的文件只能读，不能照原样写回。", clip(name, 40))
            }
            Error::VerifyFailed => f.write_str("改出的文件没有通过核对，没有交出文件。"),
            Error::Io(kind) => f.write_str(match kind {
                std::io::ErrorKind::NotFound => "找不到这个文件。",
                std::io::ErrorKind::PermissionDenied => "没有权限读这个文件。",
                _ => "读不了这个文件。",
            }),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e.kind())
    }
}

impl From<Cancelled> for Error {
    fn from(_: Cancelled) -> Self {
        Error::Cancelled
    }
}

/// 归别的引擎的文件。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum OtherFormat {
    Html,
    Pdf,
    Word,
    /// Excel、CSV、TSV、Numbers……
    Sheet,
    Slides,
    Image,
    Audio,
    Video,
}

impl OtherFormat {
    /// 给人看的名字。
    pub fn label(self) -> &'static str {
        match self {
            OtherFormat::Html => " HTML ",
            OtherFormat::Pdf => " PDF ",
            OtherFormat::Word => " Word ",
            OtherFormat::Sheet => "表格",
            OtherFormat::Slides => "幻灯片",
            OtherFormat::Image => "图片",
            OtherFormat::Audio => "录音",
            OtherFormat::Video => "视频",
        }
    }

    /// 改这种文件的工具；引擎不改的交 `None`。
    pub fn edit_tool(self) -> Option<&'static str> {
        match self {
            OtherFormat::Pdf => Some("pdf_edit"),
            OtherFormat::Word => Some("word_edit"),
            OtherFormat::Sheet => Some("excel_edit"),
            OtherFormat::Slides => Some("ppt_edit"),
            OtherFormat::Html | OtherFormat::Image | OtherFormat::Audio | OtherFormat::Video => {
                None
            }
        }
    }

    /// 该用的工具。
    pub fn tool(self) -> Option<&'static str> {
        match self {
            OtherFormat::Html => Some("web_extract"),
            OtherFormat::Pdf => Some("pdf_read"),
            OtherFormat::Word => Some("word_read"),
            OtherFormat::Sheet => Some("excel_read"),
            OtherFormat::Slides => Some("ppt_read"),
            OtherFormat::Image => Some("image_ocr"),
            OtherFormat::Audio | OtherFormat::Video => Some("audio_transcribe"),
        }
    }
}

/// 太长的只留前 `max` 个字，截了加「…」（回显调用方的参数、原文时用）。
pub(crate) fn clip(s: &str, max: usize) -> String {
    let mut out: String = s.chars().take(max).collect();
    if s.chars().count() > max {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_is_short_chinese_without_paths() {
        let e = Error::from(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "/Users/x/secret.txt",
        ));
        assert_eq!(e.to_string(), "找不到这个文件。");
        assert_eq!(e.kind(), "file");
        assert_eq!(
            Error::OtherEngine(OtherFormat::Html).to_string(),
            "这是 HTML 文件，engine-txt 不读。"
        );
        assert_eq!(
            Error::OtherEngine(OtherFormat::Sheet).hint(),
            "用 excel_read 读。"
        );
        assert_eq!(
            Error::TooLarge {
                limit: 200 * 1024 * 1024
            }
            .to_string(),
            "文件太大（超过 200 MB）。"
        );
    }

    #[test]
    fn only_some_kinds_retry() {
        assert!(Error::UnknownEncoding.retry());
        assert!(Error::BadRange("第 9 行".into()).retry());
        assert!(!Error::NotText.retry());
        assert!(!Error::Cancelled.retry());
    }

    #[test]
    fn long_encoding_names_are_clipped() {
        let e = Error::BadEncodingName("x".repeat(100));
        assert!(e.to_string().chars().count() < 60);
    }
}
