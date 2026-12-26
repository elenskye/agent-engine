//! engine-pdf：Pith、Pomelo 共用的 Mac PDF 引擎。
//!
//! 设计见 `docs/design.md`，给模型的工具包和接线见 `docs/toolkit.md`。

pub mod compose;
mod document;

/// PDF 自带的题录（XMP 在前、Info 在后），每样保留各来源；挑值时跳过 `suspect` 的。
#[derive(Default, Debug, serde::Serialize)]
pub struct Bibliography {
    pub title: Vec<BibliographicValue>,
    pub authors: Vec<BibliographicValue>,
    pub doi: Vec<BibliographicValue>,
    pub date: Vec<BibliographicValue>,
    pub journal: Vec<BibliographicValue>,
    pub volume: Vec<BibliographicValue>,
    pub issue: Vec<BibliographicValue>,
    pub pages: Vec<BibliographicValue>,
    pub start_page: Vec<BibliographicValue>,
    pub end_page: Vec<BibliographicValue>,
}

/// 题录里的一个值。
#[derive(Debug, serde::Serialize)]
pub struct BibliographicValue {
    pub value: String,
    /// 从哪来：`dc:title`、`Info:Title` 这样。
    pub source: String,
    /// 像占位的（`untitled`、`Microsoft Word - …`、文件名）。
    pub suspect: bool,
}

pub mod edit;
mod error;
pub mod find;
#[cfg(target_os = "macos")]
mod ligatures;
pub mod mathpix;
pub mod ocr;
pub mod pages;
mod read;
#[cfg(feature = "samples")]
pub mod samples;
mod sys;
pub mod tools;

pub use document::{Document, Image, ImageFormat, PageBox};
pub use engine_core::Cancel;
pub use error::Error;
pub use ocr::{OcrBounds, OcrLine, OcrOptions, OcrReason, OcrText, searchable};
pub use read::{
    Content, Flow, NoTextReason, Ocr, Page, ReadOptions, Render, Summary, fragmented, read,
    read_each,
};

/// 引擎版本（App 记日志、核对钉住的 tag 用）。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    #[test]
    fn version_matches_manifest() {
        assert_eq!(super::VERSION, "1.7.1");
    }
}
