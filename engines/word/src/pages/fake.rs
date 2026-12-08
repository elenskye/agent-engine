//! 测试用的假导出（feature `samples`）：不开 Word 也能把 `word_pages` 走通。PDF 是代码写的（`fake_pdf`：A4，每页一个框，
//! 第 N 页框里画 N 个小方块），缩略图是这份 PDF 的第一页。真 Word 的验收在 `tests/word_app.rs`（`#[ignore]`）。

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::Export;
use crate::{Error, Result};
use engine_core::Cancel;

/// 假的 Word 和快速查看。
#[derive(Debug, Default)]
pub struct Fake {
    /// 装了 Word。
    pub word: bool,
    /// 没装 Word 时快速查看给不给缩略图。
    pub quicklook: bool,
    /// 导出的 PDF 有几页。
    pub pages: u32,
    /// 缓存放哪；`None` 不缓存。
    pub cache: Option<PathBuf>,
    /// 借了几次「Word」。
    pub exports: AtomicUsize,
    /// 要了几次缩略图。
    pub thumbnails: AtomicUsize,
    /// 交来的副本的扩展名（导出和缩略图都记）。
    pub exts: std::sync::Mutex<Vec<String>>,
}

impl Fake {
    /// 装了 Word、导出 `pages` 页、不缓存。
    pub fn word(pages: u32) -> Self {
        Self {
            word: true,
            pages,
            ..Self::default()
        }
    }
}

impl Export for Fake {
    fn word(&self) -> bool {
        self.word
    }

    fn pdf(&self, ext: &str, copy: &[u8], cancel: &Cancel) -> Result<Vec<u8>> {
        cancel.check()?;
        self.exts.lock().unwrap().push(ext.into());
        if !self.word {
            return Err(Error::AppMissing("Microsoft Word"));
        }
        // 交来的是处理过的副本：.docx 的「打开时更新域」去掉了
        if ext == "docx" && copy.windows(12).any(|w| w == b"updateFields") {
            return Err(Error::Internal("副本里还有 updateFields".into()));
        }
        self.exports.fetch_add(1, Ordering::SeqCst);
        Ok(fake_pdf(self.pages))
    }

    fn thumbnail(&self, ext: &str, _: &[u8], max_side: u32, cancel: &Cancel) -> Result<Vec<u8>> {
        cancel.check()?;
        self.exts.lock().unwrap().push(ext.into());
        if !self.quicklook {
            return Err(Error::AppMissing(
                "Microsoft Word（快速查看也没给出缩略图）",
            ));
        }
        self.thumbnails.fetch_add(1, Ordering::SeqCst);
        first_page_png(max_side)
    }

    fn cache_dir(&self) -> Option<PathBuf> {
        self.cache.clone()
    }
}

#[cfg(target_os = "macos")]
fn first_page_png(max_side: u32) -> Result<Vec<u8>> {
    let doc = engine_pdf::Document::from_bytes(&fake_pdf(1))
        .map_err(|e| Error::Internal(e.to_string()))?;
    doc.render(1, engine_pdf::ImageFormat::Png, max_side)
        .map(|i| i.bytes)
        .map_err(|e| Error::Internal(e.to_string()))
}

#[cfg(not(target_os = "macos"))]
fn first_page_png(_: u32) -> Result<Vec<u8>> {
    Err(Error::Unsupported("页图只有 Mac 上能出".into()))
}

/// 代码写的 `pages` 页 PDF（A4，没有字体）。
pub fn fake_pdf(pages: u32) -> Vec<u8> {
    let pages = pages.max(1);
    let mut objects: Vec<String> = vec![];
    objects.push("<< /Type /Catalog /Pages 2 0 R >>".into());
    let kids: Vec<String> = (0..pages).map(|i| format!("{} 0 R", 3 + i * 2)).collect();
    objects.push(format!(
        "<< /Type /Pages /Kids [{}] /Count {pages} >>",
        kids.join(" ")
    ));
    for i in 0..pages {
        let content = 4 + i * 2;
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents {content} 0 R >>"
        ));
        let mut ops = String::from("0 0 0 RG 2 w 50 50 495 742 re S\n");
        for k in 0..=i {
            ops.push_str(&format!("{} 760 20 20 re f\n", 70 + k * 30));
        }
        objects.push(format!(
            "<< /Length {} >>\nstream\n{ops}endstream",
            ops.len()
        ));
    }
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = vec![];
    for (i, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for o in offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    out
}
