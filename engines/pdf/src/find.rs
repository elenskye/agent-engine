//! 按原文件物理页查找。文字归一化及命中规则来自 engine-core。

use engine_core::find::{Finder, normalize};
pub use engine_core::find::{Found, Hit, Match, Query, Source};
use serde::{Deserialize, Serialize};

use crate::{Cancel, Document, Error, OcrOptions, edit::Rect};

#[derive(Clone, Debug)]
pub struct Options {
    /// 缺少可定位文字时是否用本机 OCR。关闭时仍可查找已有的文字层。
    pub ocr: Option<OcrOptions>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            ocr: Some(OcrOptions::default()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Location {
    pub page: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// 命中处的原 PDF 坐标框。多行各给一框，无法核实时为空。
    pub rects: Vec<Rect>,
}

/// 查找时顺带看出来的、该告诉模型的页（`pdf_find` 据此写提示），页码升序。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Notes {
    /// 文字层只有几行、页图上还有大段字不在文字层里的页（像盖了声明的扫描页）：只在文字层里找了。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hidden_text: Vec<u32>,
    /// 本机识别得不太准的页（见 [`crate::OcrText::uncertain`]）：可能漏找、找错。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub uncertain_ocr: Vec<u32>,
}

impl Notes {
    pub fn is_empty(&self) -> bool {
        self.hidden_text.is_empty() && self.uncertain_ocr.is_empty()
    }
}

/// 在指定物理页内找整句，整个范围无整句命中时找同页共现词。
/// 回调依次收到处理页数和刚处理完的物理页码。
pub fn find(
    doc: &Document,
    pages: &[u32],
    query: &Query,
    options: &Options,
    cancel: &Cancel,
    progress: &dyn Fn(usize, u32),
) -> Result<Found<Location>, Error> {
    search(doc, pages, query, options, cancel, progress, None)
}

/// 同 [`find`]，另交回该告诉模型的页。多看一眼字少的页的页图，略慢一点。
pub fn find_noted(
    doc: &Document,
    pages: &[u32],
    query: &Query,
    options: &Options,
    cancel: &Cancel,
    progress: &dyn Fn(usize, u32),
) -> Result<(Found<Location>, Notes), Error> {
    let mut notes = Notes::default();
    let found = search(
        doc,
        pages,
        query,
        options,
        cancel,
        progress,
        Some(&mut notes),
    )?;
    for pages in [&mut notes.hidden_text, &mut notes.uncertain_ocr] {
        pages.sort_unstable();
        pages.dedup();
    }
    Ok((found, notes))
}

fn search(
    doc: &Document,
    pages: &[u32],
    query: &Query,
    options: &Options,
    cancel: &Cancel,
    progress: &dyn Fn(usize, u32),
    notes: Option<&mut Notes>,
) -> Result<Found<Location>, Error> {
    cancel.check()?;
    crate::pages::check(pages, doc.page_count())?;
    let mut finder = Finder::new(query);
    if !normalize(&query.text).text.is_empty() {
        crate::sys::scan_find(doc, pages, options, cancel, progress, &mut finder, notes)?;
    }
    Ok(finder.finish())
}

/// 中日文字和全角标点：排版里一个字大约一个字号宽。
pub(crate) fn wide(ch: char) -> bool {
    matches!(ch,
        '\u{3000}'..='\u{30FF}' | '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}'
        | '\u{F900}'..='\u{FAFF}' | '\u{FF00}'..='\u{FFEF}')
}
