//! 本机 Vision 文字识别，和各平台共用的阅读顺序整理。

pub mod barcodes;
pub mod documents;
pub mod order;
#[cfg(any(target_os = "macos", test))]
mod pose;
pub mod tables;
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

/// 一行文字的四角（归一化坐标），从文字自己的左上角起：左上、右上、右下、左下。
pub type Quad = [(f64, f64); 4];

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
    /// 主方向转正以后的框，只用来排先后；没歪就和 `bounds` 一样。
    pub place: Bounds,
    /// 四角。`read` 只在转过、翻过来认的，或横躺、颠倒的行给，这时 `spans` 是沿文字方向量的。
    pub quad: Option<Quad>,
}

impl Line {
    /// 原文里一段字的框；没有逐字的位置就给整行。
    pub fn part(&self, range: std::ops::Range<usize>) -> Bounds {
        let Some((left, right)) = span_range(&self.text, range, &self.spans) else {
            return self.bounds;
        };
        match self.quad {
            Some(quad) => quad_part(quad, left, right),
            None => Bounds {
                x: self.bounds.x + self.bounds.width * left,
                width: self.bounds.width * (right - left),
                ..self.bounds
            },
        }
    }
}

/// 沿文字方向截一段（`from`、`to` 是行宽的比例）的外框。
pub fn quad_part(quad: Quad, from: f64, to: f64) -> Bounds {
    around(part(quad, from, to))
}

/// 四角的外框。
fn around(quad: Quad) -> Bounds {
    let low = |v: [f64; 4]| v.into_iter().fold(f64::INFINITY, f64::min);
    let high = |v: [f64; 4]| v.into_iter().fold(f64::NEG_INFINITY, f64::max);
    let (xs, ys) = (quad.map(|p| p.0), quad.map(|p| p.1));
    Bounds {
        x: low(xs),
        y: low(ys),
        width: high(xs) - low(xs),
        height: high(ys) - low(ys),
    }
}

/// 沿文字方向截一段，`from`、`to` 是行宽的比例。
fn part(quad: Quad, from: f64, to: f64) -> Quad {
    let along =
        |a: (f64, f64), b: (f64, f64), t: f64| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
    [
        along(quad[0], quad[1], from),
        along(quad[0], quad[1], to),
        along(quad[3], quad[2], to),
        along(quad[3], quad[2], from),
    ]
}

/// 一张图的识别结果。
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    /// 保留识别的行序，先后由 `order` 排。
    pub lines: Vec<Line>,
    /// 图里的文字偏了多少度（逆时针为正，-180–180），按它转正后排的先后；没歪就是 0。
    pub turned: f64,
    /// 图是镜像的，左右翻过来认的。
    pub mirrored: bool,
    /// 按图片排先后时用哪种规则。
    pub layout: order::Layout,
    /// 竖排的列，`Options::vertical` 开着才有，由 `documents::place` 插进排好的横排里。
    pub columns: documents::Columns,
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
    /// 横躺、斜拍、镜像的图转正、翻过来再认。写文字层时关掉：那里的字只能照页面的方向放。
    pub straighten: bool,
    /// 补上竖排中文（另放 `Page::columns`）。要开 `documents`；写进文字层、只认横排的路线关掉。
    pub vertical: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            languages: ["zh-Hans", "zh-Hant", "en-US"].map(String::from).into(),
            positions: Positions::None,
            straighten: true,
            vertical: false,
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

/// 一次 Vision 请求，略去空白行，保留 Vision 返回的行序。只在排队等着识别时能取消。
pub fn recognize(gray: &Gray<'_>, options: &Options, cancel: &Cancel) -> Result<Vec<Line>, Error> {
    #[cfg(target_os = "macos")]
    {
        crate::sys::vision::recognize(gray, options, false, cancel)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (gray, options, cancel);
        Err(Error::Unsupported("本机文字识别只在 macOS 上可用。"))
    }
}

/// 整图识别后按需切块补漏；长条图直接切块；颠倒、斜拍、镜像的转正再认。框始终相对于原图，保留原识别行序。
pub fn read(gray: &Gray<'_>, options: &Options, cancel: &Cancel) -> Result<Page, Error> {
    #[cfg(target_os = "macos")]
    {
        pose::read(
            gray,
            options,
            cancel,
            |gray, options| recognize(gray, options, cancel),
            |gray, options| crate::sys::vision::recognize(gray, options, true, cancel),
            documents::System { options, cancel },
        )
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (gray, options, cancel);
        Err(Error::Unsupported("本机文字识别只在 macOS 上可用。"))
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
