use super::{Borrow, Source};
use crate::{Error, Result};
use engine_core::{Cancel, office::App};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

pub struct Fake {
    pub pdf: Option<Vec<u8>>,
    pub pptx: Option<Vec<u8>>,
    pub cache: Option<PathBuf>,
    pub calls: AtomicUsize,
}
impl Default for Fake {
    fn default() -> Self {
        Self {
            pdf: None,
            pptx: None,
            cache: None,
            calls: AtomicUsize::new(0),
        }
    }
}
impl Borrow for Fake {
    fn export(
        &self,
        app: App,
        source: Source<'_>,
        _: &str,
        output: &str,
        cancel: &Cancel,
    ) -> Result<Vec<u8>> {
        cancel.check()?;
        self.calls.fetch_add(1, Ordering::SeqCst);
        if output == "pptx" {
            return self.pptx.clone().ok_or(Error::NoOffice(app));
        }
        if let Some(pdf) = &self.pdf {
            return Ok(pdf.clone());
        }
        let bytes = if app == App::Keynote {
            self.pptx.as_deref().ok_or(Error::NoOffice(app))?
        } else if let Source::Bytes(bytes) = source {
            bytes
        } else {
            return Err(Error::NoOffice(app));
        };
        let doc = crate::Document::open(bytes, &Default::default())?;
        Ok(fake_pdf(doc.deck().pages.len() as u32))
    }
    fn cache_dir(&self) -> Option<PathBuf> {
        self.cache.clone()
    }
}

/// 代码写的 `pages` 页 PDF（A4，没有字体）。
pub fn fake_pdf(pages: u32) -> Vec<u8> {
    pdf_with_text(pages, &[])
}
pub(crate) fn pdf_with_text(pages: u32, text: &[&str]) -> Vec<u8> {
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
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >> /Contents {content} 0 R >>"
        ));
        let mut ops = String::from("0 0 0 RG 2 w 50 50 495 742 re S\n");
        for k in 0..=i.min(12) {
            ops.push_str(&format!("{} 760 20 20 re f\n", 70 + k * 30));
        }
        if let Some(text) = text.get(i as usize) {
            ops.push_str(&format!("BT /F1 14 Tf 50 700 Td ({text}) Tj ET\n"));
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
