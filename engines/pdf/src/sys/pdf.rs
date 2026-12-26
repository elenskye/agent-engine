use std::{
    cell::OnceCell,
    ffi::CStr,
    ptr::{NonNull, null_mut},
};

use objc2::AnyThread;
use objc2::rc::{Retained, autoreleasepool};
use objc2_core_graphics::{CGPDFArray, CGPDFDictionary, CGPDFDocument, CGPDFPage, CGPDFStream};
use objc2_foundation::{NSCopying, NSData, NSString};
use objc2_pdf_kit::{PDFDisplayBox, PDFDocument, PDFDocumentPermissions, PDFPage};
use zeroize::Zeroizing;

use crate::ocr::{Observation, Tables};
use crate::{Cancel, Error, Image, ImageFormat, OcrOptions};

pub(super) const OCR_TEXT_KEY: &CStr = c"EnginePDFOCRText";

// PDFDocument 自身 !Send / !Sync。
pub(crate) struct Pdf {
    document: Retained<PDFDocument>,
    bytes: Retained<NSData>,
    has_labels: bool,
    has_form: bool,
    password: Option<Zeroizing<String>>,
    owner_verified: bool,
    fingerprint: OnceCell<super::cache::Fingerprint>,
    /// 这份文件的 PDFKit 取字丢不丢连字；看过一张有连字的页就定下来，没丢就不再取 PDFium 参照。
    ligatures_lost: std::cell::Cell<Option<bool>>,
    #[cfg(feature = "pdfium")]
    pdfium: OnceCell<Option<pdfium_render::prelude::PdfDocument<'static>>>,
}

impl Pdf {
    pub(crate) fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        Self::read_bytes(bytes, None)
    }

    pub(crate) fn from_bytes_with_password(
        bytes: &[u8],
        password: &Zeroizing<String>,
    ) -> Result<Self, Error> {
        Self::read_bytes(bytes, Some(password))
    }

    fn read_bytes(bytes: &[u8], password: Option<&Zeroizing<String>>) -> Result<Self, Error> {
        // 和 Acrobat、PDFKit 一样，文件头可以出现在前 1024 字节里（前面偶尔带着下载时混进来的杂字节）。
        if !bytes[..bytes.len().min(1024)]
            .windows(5)
            .any(|w| w == b"%PDF-")
        {
            return Err(Error::NotPdf);
        }
        Self::from_data(NSData::with_bytes(bytes), password)
    }

    fn from_data(
        data: Retained<NSData>,
        password: Option<&Zeroizing<String>>,
    ) -> Result<Self, Error> {
        autoreleasepool(|_| {
            // SAFETY: NSData 拥有输入的副本。PDFKit 在当前线程创建并使用文档。
            let document = unsafe { PDFDocument::initWithData(PDFDocument::alloc(), &data) }
                .ok_or(Error::Damaged)?;
            // SAFETY: 文档已初始化，在创建它的线程检查权限及解锁。
            let (encrypted, locked) = unsafe { (document.isEncrypted(), document.isLocked()) };
            let password = password.filter(|_| encrypted);
            let mut owner_verified = false;
            if let Some(password) = password {
                // SAFETY: 文档在所属线程，密码字符串只用于本次 PDFKit 调用。
                let (unlocked, permissions) = unsafe {
                    let unlocked = document.unlockWithPassword(&NSString::from_str(password));
                    (unlocked, document.permissionsStatus())
                };
                owner_verified = permissions == PDFDocumentPermissions::Owner;
                // 仅设权限密码的文档本来就能打开，PDFKit 会对错误密码返回 true。
                if !unlocked || (!locked && !password.is_empty() && !owner_verified) {
                    return Err(Error::WrongPassword);
                }
            } else if locked {
                return Err(Error::Locked);
            }
            // SAFETY: 文档与其 Catalog 在查询期间有效，键是静态 C 字符串，出参可以为空。
            // `/Fields` 非空或带 XFA 才算有表单：很多论文带着空的 `/AcroForm`。
            let (has_labels, has_form) = unsafe { document.documentRef() }
                .map(|reference| unsafe {
                    let catalog = CGPDFDocument::catalog(Some(&reference));
                    let key = |key: &'static std::ffi::CStr| NonNull::from(key).cast();
                    let labels =
                        CGPDFDictionary::dictionary(catalog, key(c"PageLabels"), null_mut());
                    let mut form = null_mut();
                    let mut fields = null_mut();
                    let form = CGPDFDictionary::dictionary(catalog, key(c"AcroForm"), &mut form)
                        && (CGPDFDictionary::object(form, key(c"XFA"), null_mut())
                            || CGPDFDictionary::array(form, key(c"Fields"), &mut fields)
                                && CGPDFArray::count(fields) > 0);
                    (labels, form)
                })
                .unwrap_or_default();
            let pdf = Self {
                document,
                bytes: data,
                has_labels,
                has_form,
                password: password.cloned(),
                owner_verified,
                fingerprint: OnceCell::new(),
                ligatures_lost: std::cell::Cell::new(None),
                #[cfg(feature = "pdfium")]
                pdfium: OnceCell::new(),
            };
            // PDFKit 有时为坏文件返回零页文档。
            if pdf.page_count() == 0 {
                return Err(Error::Damaged);
            }
            Ok(pdf)
        })
    }

    pub(crate) fn page_count(&self) -> u32 {
        // SAFETY: 在文档所属的线程查询页数。
        unsafe { self.document.pageCount() as u32 }
    }

    pub(super) fn native(&self) -> &PDFDocument {
        &self.document
    }

    pub(super) fn has_labels(&self) -> bool {
        self.has_labels
    }

    pub(super) fn has_form(&self) -> bool {
        self.has_form
    }

    pub(super) fn owner_verified(&self) -> bool {
        self.owner_verified
    }

    pub(super) fn objects(&self) -> Result<lopdf::Document, Error> {
        if self.owner_verified {
            // PDFKit 验证权限密码后导出明文。lopdf 0.42 的旧安全处理器会把权限密码当作打开密码解内容。
            return super::objects::load(&super::password::plaintext(self)?);
        }
        super::objects::load_with(self.original_bytes(), || {
            self.password
                .as_ref()
                .map_or_else(lopdf::LoadOptions::default, |password| {
                    lopdf::LoadOptions::with_password(password.as_str())
                })
        })
    }

    pub(crate) fn original_bytes(&self) -> &[u8] {
        // SAFETY: from_bytes 创建的 NSData 是固定长度的只读副本，并与文档一起存活。
        unsafe { self.bytes.as_bytes_unchecked() }
    }

    pub(crate) fn label(&self, page: u32) -> Option<String> {
        if !self.has_labels {
            return None;
        }
        self.with_page(page, |page| Ok(label(page))).ok().flatten()
    }

    pub(crate) fn text(&self, page: u32) -> Result<String, Error> {
        let raw = self.with_page(page, |native| Ok(text(native)))?;
        Ok(self.repaired(page, raw))
    }

    pub(crate) fn page(&self, page: u32) -> Result<(Option<String>, String, bool), Error> {
        let (label, text, ocr) = self.with_page(page, |native| {
            let label = if self.has_labels { label(native) } else { None };
            if let Some(ordered) = embedded_ocr(native) {
                return Ok((label, ordered, true));
            }
            Ok((label, text(native), false))
        })?;
        if ocr {
            return Ok((label, text, true));
        }
        Ok((label, self.readable(page, text), false))
    }

    /// 读取用的字：PDFKit 的字补过连字；PDFKit 把行切碎了（`read::fragmented`）就换 PDFium 同一页的字，
    /// 前提是开了 `pdfium`、PDFium 的没碎、字数差不多。换不了就交回原样，由分类转本机识别。
    pub(super) fn readable(&self, page: u32, raw: String) -> String {
        if !crate::read::fragmented(&raw) {
            return self.repaired(page, raw);
        }
        let characters = |text: &str| text.chars().filter(|c| !c.is_whitespace()).count();
        self.reference(page)
            .map(|whole| whole.replace("\r\n", "\n").replace('\r', "\n"))
            .filter(|whole| {
                !crate::read::fragmented(whole) && characters(whole) * 10 >= characters(&raw) * 9
            })
            .unwrap_or(raw)
    }

    /// PDFKit 取丢的连字按 PDFium 同一页的字补回来；没开 `pdfium` 原样交回（`docs/decisions.md`「取字以 PDFKit 为准，开了 PDFium 只补连字、收紧中文框」）。
    pub(super) fn repaired(&self, page: u32, raw: String) -> String {
        self.ligature_reference(page, &raw)
            .and_then(|reference| crate::ligatures::repair(&raw, &reference))
            .map_or(raw, |repaired| repaired.text)
    }

    /// 补连字要用的 PDFium 参照。只有带拉丁字母的页才可能缺连字；同一份文件的正文是同一种字体，
    /// 第一张说明得了的页上没丢，后面就不再取。
    pub(super) fn ligature_reference(&self, page: u32, raw: &str) -> Option<String> {
        if !latin(raw) || self.ligatures_lost.get() == Some(false) {
            return None;
        }
        let reference = self.reference(page)?;
        if self.ligatures_lost.get().is_none() {
            self.ligatures_lost
                .set(crate::ligatures::lost(raw, &reference));
        }
        Some(reference)
    }

    /// PDFium 同一页的字：补连字的参照，也是 PDFKit 读不出或切碎时的后备。没开 `pdfium` 为 `None`。
    /// PDFium 把行尾断词的连字符交成 U+0002，换回 `-`（和 PDFKit 一样）。
    pub(super) fn reference(&self, page: u32) -> Option<String> {
        #[cfg(feature = "pdfium")]
        {
            let pdf = self.pdfium()?;
            let native = pdf.pages().get(i32::try_from(page - 1).ok()?).ok()?;
            let raw = native.text().ok()?.all().replace('\u{2}', "-");
            if crate::ligatures::circles(&raw, |_| true).is_some()
                && let Some(layer) = self.layer(page)
                && layer.merged
            {
                return Some(layer.text);
            }
            Some(raw)
        }
        #[cfg(not(feature = "pdfium"))]
        {
            let _ = page;
            None
        }
    }

    /// 同一页 PDFium 的字和字形框。
    pub(super) fn layer(&self, page: u32) -> Option<super::layer::Layer> {
        #[cfg(feature = "pdfium")]
        {
            super::layer::Layer::of(self.pdfium()?, page)
        }
        #[cfg(not(feature = "pdfium"))]
        {
            let _ = page;
            None
        }
    }

    #[cfg(feature = "pdfium")]
    fn pdfium(&self) -> Option<&pdfium_render::prelude::PdfDocument<'static>> {
        self.pdfium
            .get_or_init(|| {
                super::pdfium::open_owned(
                    self.original_bytes().to_vec(),
                    self.password.as_ref().map(|password| password.as_str()),
                )
            })
            .as_ref()
    }

    /// 文件内容的指纹，缓存用。
    pub(super) fn fingerprint(&self) -> super::cache::Fingerprint {
        *self
            .fingerprint
            .get_or_init(|| super::cache::Fingerprint::of(self.original_bytes()))
    }

    pub(crate) fn render(
        &self,
        page: u32,
        format: ImageFormat,
        max_side: u32,
    ) -> Result<Image, Error> {
        self.with_page(page, |native_page| {
            super::render::render(native_page, page, format, max_side)
        })
    }

    pub(crate) fn overview(
        &self,
        pages: &[(u32, bool)],
        max_side: u32,
        cancel: &crate::Cancel,
    ) -> Result<Image, Error> {
        super::render::overview(self, pages, max_side, cancel)
    }

    pub(crate) fn page_box(&self, page: u32) -> Result<(crate::edit::Rect, i32), Error> {
        self.with_page(page, |native_page| {
            // SAFETY: 页面在当前线程有效；和 `render` 画的是同一个 CropBox、同一个旋转。
            let (bounds, rotation) = unsafe {
                (
                    native_page.boundsForBox(PDFDisplayBox::CropBox),
                    native_page.rotation(),
                )
            };
            Ok((super::geometry::from_cg_rect(bounds), rotation as i32))
        })
    }

    /// 文字层每一行的框（PDF 坐标）。
    pub(crate) fn line_rects(&self, page: u32) -> Result<Vec<crate::edit::Rect>, Error> {
        self.with_page(page, |native_page| Ok(super::find::line_rects(native_page)))
    }

    pub(crate) fn ocr(
        &self,
        page: u32,
        options: &OcrOptions,
        character_positions: bool,
        cancel: &Cancel,
    ) -> Result<Vec<Observation>, Error> {
        let positions = if character_positions {
            super::ocr::Positions::Characters
        } else {
            super::ocr::Positions::None
        };
        self.with_page(page, |native_page| {
            super::ocr::recognize_page(native_page, page, options, positions, cancel)
        })
    }

    /// 连表格一起认，字框是查找用的那种。
    pub(crate) fn ocr_tables(
        &self,
        page: u32,
        options: &OcrOptions,
        cancel: &Cancel,
    ) -> Result<(Vec<Observation>, Tables), Error> {
        self.with_page(page, |native_page| {
            super::ocr::recognize_tables(native_page, page, options, cancel)
        })
    }

    pub(crate) fn image_counts(&self, cancel: &Cancel) -> Result<Vec<(u32, usize)>, Error> {
        autoreleasepool(|_| {
            // SAFETY: PDFKit 文档已初始化并保持存活，原生引用在当前线程使用。
            let document = unsafe { self.document.documentRef() }.ok_or(Error::Damaged)?;
            super::image_counts::image_counts(&document, cancel)
        })
    }

    pub(crate) fn split(&self, pages: &[u32], cancel: &Cancel) -> Result<Vec<u8>, Error> {
        autoreleasepool(|_| {
            // SAFETY: 通过 PDFKit 构造空文档，只在当前线程使用。
            let output = unsafe { PDFDocument::new() };
            for (position, &page) in pages.iter().enumerate() {
                cancel.check()?;
                self.with_page(page, |source| {
                    let copy = source.copy();
                    // SAFETY: copy 是独立页面，position 等于已经插入的页数，两个对象同线程。
                    unsafe { output.insertPage_atIndex(&copy, position) };
                    Ok(())
                })?;
            }
            cancel.check()?;
            // SAFETY: 输出文档及保留的页面在当前线程使用，序列化后复制数据。
            let data = unsafe { output.dataRepresentation() }.ok_or(Error::Damaged)?;
            Ok(data.to_vec())
        })
    }

    pub(super) fn with_page<T>(
        &self,
        page: u32,
        action: impl FnOnce(&PDFPage) -> Result<T, Error>,
    ) -> Result<T, Error> {
        crate::pages::check(&[page], self.page_count())?;
        autoreleasepool(|_| {
            // SAFETY: 物理页码已检查，PDFKit 用从 0 起的下标，文档和页面均在当前线程。
            let page =
                unsafe { self.document.pageAtIndex((page - 1) as usize) }.ok_or(Error::Damaged)?;
            action(&page)
        })
    }

    #[cfg(feature = "samples")]
    pub(crate) fn scan(&self, page: u32) -> Result<Vec<u8>, Error> {
        self.with_page(page, |native_page| {
            super::samples::scan_page(native_page, page)
        })
    }

    #[cfg(feature = "samples")]
    pub(super) fn with_sample_password(&self, password: &str) -> Result<Vec<u8>, Error> {
        use objc2_foundation::{NSDictionary, NSString};
        use objc2_pdf_kit::{PDFDocumentOwnerPasswordOption, PDFDocumentUserPasswordOption};

        autoreleasepool(|_| {
            let user = NSString::from_str(password);
            let owner = NSString::from_str("engine-pdf-fixture-owner");
            // SAFETY: PDFKit 导出的两个键都接受 NSString 值，文档在所属线程上序列化。
            let bytes = unsafe {
                let options = NSDictionary::<NSString, NSString>::from_slices(
                    &[
                        PDFDocumentUserPasswordOption,
                        PDFDocumentOwnerPasswordOption,
                    ],
                    &[user.as_ref(), owner.as_ref()],
                );
                self.document
                    .dataRepresentationWithOptions(options.cast_unchecked())
            };
            bytes.map(|data| data.to_vec()).ok_or(Error::Damaged)
        })
    }
}

/// 只有带拉丁字母的页才可能缺连字。
pub(super) fn latin(text: &str) -> bool {
    text.bytes().any(|byte| byte.is_ascii_alphabetic())
}

pub(super) fn embedded_ocr(page: &PDFPage) -> Option<String> {
    // SAFETY: 字典和流都属于当前页的 CoreGraphics 对象，在取出流数据前保持存活。
    let embedded = unsafe {
        page.pageRef().and_then(|reference| {
            let dictionary = CGPDFPage::dictionary(Some(&reference));
            let mut stream = null_mut();
            let key = NonNull::from(OCR_TEXT_KEY).cast();
            if CGPDFDictionary::stream(dictionary, key, &mut stream) {
                CGPDFStream::data(stream, null_mut())
            } else {
                None
            }
        })
    };
    embedded
        .and_then(|data| String::from_utf8(data.to_vec()).ok())
        .filter(|text| !text.trim().is_empty())
}

pub(super) fn label(page: &PDFPage) -> Option<String> {
    // SAFETY: 调用者在有效页面的当前线程和 autorelease pool 内读取标签。
    unsafe { page.label() }.map(|label| label.to_string())
}

pub(super) fn circles(page: &PDFPage, raw: &str) -> Option<crate::ligatures::Repaired> {
    crate::ligatures::circles(raw, |at| {
        let i = raw[..at].encode_utf16().count();
        // SAFETY: 原文两个 BMP 字均在当前页的 UTF-16 范围内。
        unsafe {
            if i + 1 >= page.numberOfCharacters() {
                return false;
            }
            let a = super::geometry::from_cg_rect(page.characterBoundsAtIndex(i as isize));
            let b = super::geometry::from_cg_rect(page.characterBoundsAtIndex(i as isize + 1));
            super::geometry::intersection(a, b).is_some_and(|r| {
                r.width > 0.4 * a.width.min(b.width) && r.height > 0.5 * a.height.min(b.height)
            })
        }
    })
}

pub(super) fn text(page: &PDFPage) -> String {
    let raw = raw_text(page);
    circles(page, &raw).map_or(raw, |r| r.text)
}

pub(super) fn raw_text(page: &PDFPage) -> String {
    // SAFETY: 调用者在有效页面的当前线程和 autorelease pool 内读取文字层。
    unsafe { page.string() }
        .map(|text| text.to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_pdf_and_truncated_header() {
        assert!(matches!(Pdf::from_bytes(b"just text"), Err(Error::NotPdf)));
        assert!(matches!(
            Pdf::from_bytes(b"%PDF-1.4\n"),
            Err(Error::Damaged)
        ));
        let mut late_header = vec![b' '; 1020];
        late_header.extend_from_slice(b"%PDF-");
        assert!(matches!(Pdf::from_bytes(&late_header), Err(Error::NotPdf)));
    }
}
