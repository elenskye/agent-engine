//! 本机 Vision 文字识别，和各平台共用的阅读顺序整理。

pub mod order;
#[cfg(any(target_os = "macos", test))]
mod tiles;

use crate::Error;
use engine_core::Cancel;

/// Vision 的归一化坐标（0–1，左下原点）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// 每个字符在显示方向上的左右边界，单位为行宽的比例。
pub type Spans = Vec<(f64, f64)>;

/// 原文的字节区间对应行宽的哪一段。只有行框时交回 None。
pub fn span_range(text: &str, range: std::ops::Range<usize>, spans: &Spans) -> Option<(f64, f64)> {
    let first = text[..range.start].chars().count();
    let last = first + text[range].chars().count().checked_sub(1)?;
    let left = spans.get(first)?.0.clamp(0.0, 1.0);
    let right = spans.get(last)?.1.clamp(left, 1.0);
    (right > left).then_some((left, right))
}

/// Vision 返回的一行文字。
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub text: String,
    /// Vision 返回的置信度，范围 0–1。
    pub confidence: f32,
    pub bounds: Bounds,
    /// 按 Unicode 字符（含空白）排列；取不到要求精度的字框时为空。
    pub spans: Spans,
}

/// 字符位置的精度要求。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Positions {
    /// 只要行框。
    None,
    /// 写入文字层要求独立字框；只有词框时交回空 spans。
    Characters,
    /// 查找可接受相邻字符共用同一词框。
    Search,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Options {
    /// Vision 识别使用的语言，按优先顺序列出 BCP 47 语言标记。
    pub languages: Vec<String>,
    pub positions: Positions,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            languages: ["zh-Hans", "zh-Hant", "en-US"].map(String::from).into(),
            positions: Positions::None,
        }
    }
}

/// 8 位 DeviceGray 位图，白底、无 alpha，首行在上；每行占 stride 字节。
/// pixels 至少有 stride × height 字节。
pub struct Gray<'a> {
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub pixels: &'a [u8],
}

/// 一次 Vision 请求，略去空白行，保留 Vision 返回的行序。
pub fn recognize(gray: &Gray<'_>, options: &Options) -> Result<Vec<Line>, Error> {
    #[cfg(target_os = "macos")]
    {
        crate::sys::vision::recognize(gray, options, false)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (gray, options);
        Err(Error::Unsupported("本机文字识别只在 macOS 上可用。"))
    }
}

/// 整图识别后按需切块补漏；长条图直接切块。框始终相对于整图，保留原识别行序。
pub fn read(gray: &Gray<'_>, options: &Options, cancel: &Cancel) -> Result<Vec<Line>, Error> {
    #[cfg(target_os = "macos")]
    {
        tiles::read(gray, options, cancel, recognize, |gray, options| {
            crate::sys::vision::recognize(gray, options, true)
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = cancel;
        recognize(gray, options)
    }
}

/// 用合成样本加载本机 OCR 模型，首次加载可能需要数秒。
pub fn warm_up(options: &Options) -> Result<(), Error> {
    #[cfg(target_os = "macos")]
    {
        crate::sys::vision::warm_up(options)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = options;
        Err(Error::Unsupported("本机文字识别只在 macOS 上可用。"))
    }
}
