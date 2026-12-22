//! Vision 本机 OCR。

pub(crate) use engine_image::vision::Spans as CharacterSpans;
use engine_image::vision::{Bounds, order};

pub(crate) type Observation = (OcrLine, Bounds, CharacterSpans);

pub(crate) fn assemble(lines: Vec<Observation>) -> (OcrText, Vec<CharacterSpans>) {
    let confidence = lines
        .iter()
        .map(|(line, _, _)| line.confidence)
        .sum::<f32>()
        / lines.len().max(1) as f32;
    let (text, ordered) =
        order::assemble(lines, |(_, bounds, _)| *bounds, |(line, _, _)| &line.text);
    let (lines, spans) = ordered
        .into_iter()
        .map(|(line, _, spans)| (line, spans))
        .unzip();
    (
        OcrText {
            text,
            why: OcrReason::Requested,
            confidence,
            lines,
        },
        spans,
    )
}

/// 本机识别设置。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OcrOptions {
    /// Vision 识别使用的语言，按优先顺序列出 BCP 47 语言标记。
    pub languages: Vec<String>,
}

impl Default for OcrOptions {
    fn default() -> Self {
        Self {
            languages: ["zh-Hans", "zh-Hant", "en-US"].map(String::from).into(),
        }
    }
}

/// 识别一页的原因。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OcrReason {
    /// 调用方直接要求识别这一页。
    Requested,
    /// 文字层为空或字太少，无法代表整页。
    NoTextLayer,
    /// 文字层乱码。
    Garbled,
    /// 文字层被切成一两个字一行（Notion、网页打印成的 PDF 常见），PDFium 也没取到整行。
    Fragmented,
}

/// 一页的识别结果。
#[derive(Debug)]
pub struct OcrText {
    /// 按阅读顺序拼好的文字，栏和块之间空一行。
    pub text: String,
    pub why: OcrReason,
    /// 各行置信度的算术平均值，范围 0–1；未识别到字时为 0。
    pub confidence: f32,
    /// 按阅读顺序排列的识别行。
    pub lines: Vec<OcrLine>,
}

/// 置信度最低的一档：Vision 只给 0.3、0.5、1 三档，低于它的就是 0.3。
const LOW_LINE: f32 = 0.4;
/// 最低一档的行占识别出的字达到这个比例，这一页就算识别得不准（站主 2026-11-30 定）。
/// 真实论文做成扫描件量过：600 像素的中文页漏字 22%–45%，这一档占 22%–82%；清晰扫描不到 4%。
const UNCERTAIN_SHARE: f64 = 0.15;

impl OcrText {
    /// 这页识别得不太准，可能有错字、漏字：置信度最低一档（Vision 给 0.3）的行占识别出的字 15% 以上。
    pub fn uncertain(&self) -> bool {
        uncertain(&self.lines)
    }
}

pub(crate) fn uncertain<'a>(lines: impl IntoIterator<Item = &'a OcrLine>) -> bool {
    let (mut low, mut total) = (0, 0);
    for line in lines {
        let characters = line.text.chars().filter(|c| !c.is_whitespace()).count();
        total += characters;
        if line.confidence < LOW_LINE {
            low += characters;
        }
    }
    total > 0 && low as f64 >= UNCERTAIN_SHARE * total as f64
}

/// Vision 返回的一行文字。
#[derive(Debug, serde::Serialize)]
pub struct OcrLine {
    pub text: String,
    /// Vision 返回的置信度，范围 0–1。
    pub confidence: f32,
    pub bounds: OcrBounds,
    /// 转过、翻过来认的行的四角（PDF 坐标），查找按它给一段字的框。
    #[serde(skip)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(crate) quad: Option<engine_image::vision::Quad>,
}

/// 原 PDF 的页面坐标，左下原点，单位 pt，包含 CropBox 的偏移。
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct OcrBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// 用合成样本加载本机 OCR 模型，可以在 App 的后台任务里调用。
/// 首次加载可能需要数秒；识别失败时错误指向样本的第 1 页。
pub fn warm_up() -> Result<(), crate::Error> {
    crate::sys::warm_up(&OcrOptions::default())
}

/// 对选中的原始物理页做本机 OCR，保存为带不可见文字层的新 PDF。
///
/// 已有可用文字层、已经过本接口处理或未识别到文字的页会跳过。回调按选页顺序
/// 报告已处理的物理页码，重复页只处理一次。可用 [`crate::Content::SearchableText`] 读回识别文字。
/// 加密文档须先用权限密码打开，并通过 [`crate::edit::apply`] 明确去掉密码。
pub fn searchable(
    doc: &crate::Document,
    pages: &[u32],
    opts: &OcrOptions,
    cancel: &crate::Cancel,
    progress: &dyn Fn(u32),
) -> Result<Vec<u8>, crate::Error> {
    crate::sys::searchable(doc, pages, opts, cancel, progress)
}

#[cfg(test)]
mod tests {
    use super::{OcrBounds, OcrLine, uncertain};

    fn line(text: &str, confidence: f32) -> OcrLine {
        let bounds = OcrBounds {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        };
        OcrLine {
            text: text.into(),
            confidence,
            bounds,
            quad: None,
        }
    }

    #[test]
    fn a_page_is_uncertain_when_the_lowest_tier_holds_15_percent_of_the_characters() {
        // 0.5 一档（中文清晰扫描常见）不算低。
        assert!(!uncertain(&[
            line("北面的山脊", 0.5),
            line("东岸的薄雾", 1.0)
        ]));
        // 最低一档 3 个字 / 共 20 个字 = 15%。
        let lines = [line("abc", 0.3), line("defghijklmnopqrst", 1.0)];
        assert!(uncertain(&lines));
        let lines = [line("ab c", 0.3), line("defghijklmnopqrstu v", 1.0)];
        assert!(!uncertain(&lines), "2 / 21 不到 15%，空白不算字");
        assert!(!uncertain(&[]));
    }
}
