use std::{ptr, slice};

use objc2::{AnyThread, runtime::AnyObject};
use objc2_app_kit::{
    NSAttributedStringNSStringDrawing, NSBitmapImageFileType, NSBitmapImageRep, NSColor, NSFont,
    NSFontAttributeName, NSForegroundColorAttributeName, NSGraphicsContext,
    NSImageCompressionFactor,
};
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGBitmapContextGetBytesPerRow,
    CGBitmapContextGetData, CGBitmapContextGetHeight, CGBitmapContextGetWidth, CGColorSpace,
    CGContext, CGImageAlphaInfo,
};
use objc2_foundation::{NSAttributedString, NSDictionary, NSNumber, NSString};
use objc2_pdf_kit::{PDFDisplayBox, PDFPage};

use crate::{Error, Image, ImageFormat};

pub(super) fn render(
    page: &PDFPage,
    index: u32,
    format: ImageFormat,
    max_side: u32,
) -> Result<Image, Error> {
    let (bitmap, _) = draw_page(page, index, format, max_side)?;
    encode(&bitmap, index, format)
}

fn encode(bitmap: &CGContext, index: u32, format: ImageFormat) -> Result<Image, Error> {
    let error = || Error::Render { page: index };
    let width = CGBitmapContextGetWidth(Some(bitmap)) as u32;
    let height = CGBitmapContextGetHeight(Some(bitmap)) as u32;

    let bytes = match format {
        ImageFormat::Gray => {
            let stride = CGBitmapContextGetBytesPerRow(Some(bitmap));
            let len = stride
                .checked_mul(height as usize)
                .filter(|&len| len <= isize::MAX as usize)
                .ok_or_else(error)?;
            let data = CGBitmapContextGetData(Some(bitmap)).cast::<u8>();
            if data.is_null() || stride < width as usize {
                return Err(error());
            }
            // SAFETY: 位图拥有从首行开始的 stride × height 字节。读取时位图仍存活且不会写入。
            let data = unsafe { slice::from_raw_parts(data, len) };
            data.chunks_exact(stride)
                .flat_map(|row| row[..width as usize].iter().copied())
                .collect()
        }
        ImageFormat::Jpeg | ImageFormat::Png => {
            let cg_image = CGBitmapContextCreateImage(Some(bitmap)).ok_or_else(error)?;
            let image = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &cg_image);
            let (kind, props) = if matches!(format, ImageFormat::Jpeg) {
                let quality = NSNumber::numberWithDouble(0.85);
                // SAFETY: AppKit 提供该键，压缩质量为 0 到 1 的 NSNumber。
                let props = NSDictionary::<NSString, AnyObject>::from_slices(
                    &[unsafe { NSImageCompressionFactor }],
                    &[&quality],
                );
                (NSBitmapImageFileType::JPEG, props)
            } else {
                (NSBitmapImageFileType::PNG, NSDictionary::new())
            };
            // SAFETY: JPEG 字典只含有效的压缩质量，PNG 使用空字典。
            unsafe { image.representationUsingType_properties(kind, &props) }
                .ok_or_else(error)?
                .to_vec()
        }
    };
    Ok(Image {
        format,
        width,
        height,
        bytes,
    })
}

pub(super) fn draw_page(
    page: &PDFPage,
    index: u32,
    format: ImageFormat,
    max_side: u32,
) -> Result<(CFRetained<CGContext>, CGSize), Error> {
    let error = || Error::Render { page: index };
    // 画 CropBox：阅读器（Preview、PDF.js）显示的就是它，裁掉的边角不画。
    // SAFETY: 页面在文档所属线程使用，CropBox 是有效的显示框（没写时 PDFKit 用 MediaBox）。
    let (bounds, rotation) =
        unsafe { (page.boundsForBox(PDFDisplayBox::CropBox), page.rotation()) };
    let (mut w, mut h) = (bounds.size.width, bounds.size.height);
    if max_side == 0 || !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
        return Err(error());
    }
    if rotation.rem_euclid(180) == 90 {
        std::mem::swap(&mut w, &mut h);
    }
    let long_side = w.max(h);
    let width = (w / long_side * f64::from(max_side)).round().max(1.0) as u32;
    let height = (h / long_side * f64::from(max_side)).round().max(1.0) as u32;
    let bitmap = white_bitmap(width, height, format).ok_or_else(error)?;
    CGContext::scale_ctm(Some(&bitmap), f64::from(width) / w, f64::from(height) / h);
    // SAFETY: 位图和页面均在当前线程有效。PDFKit 绘制时应用 CropBox 原点、页面旋转和注释。
    unsafe { page.drawWithBox_toContext(PDFDisplayBox::CropBox, &bitmap) };
    Ok((bitmap, CGSize::new(w, h)))
}

pub(super) fn white_bitmap(
    width: u32,
    height: u32,
    format: ImageFormat,
) -> Option<CFRetained<CGContext>> {
    let (space, alpha) = match format {
        ImageFormat::Gray => (CGColorSpace::new_device_gray(), CGImageAlphaInfo::None),
        ImageFormat::Jpeg | ImageFormat::Png => (
            CGColorSpace::new_device_rgb(),
            CGImageAlphaInfo::NoneSkipLast,
        ),
    };
    let space = space?;
    // SAFETY: 空指针让 CoreGraphics 分配位图和选取行跨度。色彩空间和 alpha 布局匹配。
    let bitmap = unsafe {
        CGBitmapContextCreate(
            ptr::null_mut(),
            width as usize,
            height as usize,
            8,
            0,
            Some(&space),
            alpha.0,
        )
    }?;
    CGContext::set_gray_fill_color(Some(&bitmap), 1.0, 1.0);
    CGContext::fill_rect(
        Some(&bitmap),
        CGRect::new(CGPoint::ZERO, CGSize::new(width.into(), height.into())),
    );
    Some(bitmap)
}

// 统一尺寸的缩略格，直接绘制到总览位图；格子下面写页码，隐藏页的写红字。
pub(super) fn overview(
    pdf: &super::Pdf,
    pages: &[(u32, bool)],
    max_side: u32,
    cancel: &crate::Cancel,
) -> Result<Image, Error> {
    let bad = || Error::Render {
        page: pages.first().map_or(1, |p| p.0),
    };
    if pages.is_empty() || pages.len() > 12 || !(256..=4096).contains(&max_side) {
        return Err(bad());
    }
    let first = pdf.page_box(pages[0].0)?;
    let mut w = first.0.width;
    let mut h = first.0.height;
    if first.1.rem_euclid(180) == 90 {
        std::mem::swap(&mut w, &mut h);
    }
    if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
        return Err(bad());
    }
    // 每格留百分之十二的高度给页码。最多三列四行，页少时格子少、每格更大。
    let cols = pages.len().min(3);
    let rows = pages.len().div_ceil(3);
    let ratio = (w / h).clamp(0.2, 5.0);
    let grid_ratio = cols as f64 * ratio / rows as f64 / 1.12;
    let width = (f64::from(max_side) * grid_ratio.min(1.0)).round() as u32;
    let height = (f64::from(max_side) / grid_ratio.max(1.0)).round() as u32;
    let bitmap = white_bitmap(width, height, ImageFormat::Jpeg).ok_or_else(bad)?;
    let ctx = Some(&*bitmap);
    let (cw, ch) = (
        f64::from(width) / cols as f64,
        f64::from(height) / rows as f64,
    );
    let rect = |x, y, w, h| CGRect::new(CGPoint::new(x, y), CGSize::new(w, h));
    for (i, &(page, hidden)) in pages.iter().enumerate() {
        cancel.check()?;
        let x = (i % cols) as f64 * cw;
        let y = (rows - 1 - i / cols) as f64 * ch;
        let label = (ch * 0.12).max(5.0);
        let margin = (cw.min(ch) * 0.025).max(1.0);
        pdf.with_page(page, |native| {
            // SAFETY: PDFPage 及绘图上下文限当前线程使用。
            let (bounds, rotation) = unsafe {
                (
                    native.boundsForBox(PDFDisplayBox::CropBox),
                    native.rotation(),
                )
            };
            let (mut pw, mut ph) = (bounds.size.width, bounds.size.height);
            if rotation.rem_euclid(180) == 90 {
                std::mem::swap(&mut pw, &mut ph);
            }
            if !pw.is_finite() || !ph.is_finite() || pw <= 0.0 || ph <= 0.0 {
                return Err(bad());
            }
            let scale = ((cw - 2.0 * margin) / pw).min((ch - label - 2.0 * margin) / ph);
            let (dw, dh) = (pw * scale, ph * scale);
            let (left, bottom) = (x + (cw - dw) / 2.0, y + label + (ch - label - dh) / 2.0);
            CGContext::save_g_state(ctx);
            CGContext::clip_to_rect(ctx, rect(left, bottom, dw, dh));
            CGContext::translate_ctm(ctx, left, bottom);
            CGContext::scale_ctm(ctx, scale, scale);
            // SAFETY: 同上，页面和位图都只在当前线程用。
            unsafe { native.drawWithBox_toContext(PDFDisplayBox::CropBox, &bitmap) };
            CGContext::restore_g_state(ctx);
            CGContext::set_gray_stroke_color(ctx, 0.7, 1.0);
            CGContext::stroke_rect_with_width(ctx, rect(left, bottom, dw, dh), 1.0);
            Ok(())
        })?;
        let name = if hidden {
            format!("{page}（隐藏）")
        } else {
            page.to_string()
        };
        caption(&bitmap, &name, hidden, x + cw / 2.0, y, label, cw);
    }
    encode(&bitmap, pages[0].0, ImageFormat::Jpeg)
}

/// 在格子里居中写页码，字号同时受格子的宽度和行高限制。
fn caption(
    bitmap: &CGContext,
    text: &str,
    red: bool,
    center: f64,
    bottom: f64,
    height: f64,
    width: f64,
) {
    let font_size = (height * 0.7).min((width - 2.0).max(1.0) / text.chars().count() as f64);
    let font = NSFont::systemFontOfSize(font_size);
    let color = if red {
        NSColor::colorWithSRGBRed_green_blue_alpha(0.8, 0.12, 0.12, 1.0)
    } else {
        NSColor::colorWithSRGBRed_green_blue_alpha(0.1, 0.1, 0.1, 1.0)
    };
    // SAFETY: 字体、颜色、图形上下文都只在当前线程用；状态成对保存、恢复。
    unsafe {
        let attributes = NSDictionary::<NSString, AnyObject>::from_slices(
            &[NSFontAttributeName, NSForegroundColorAttributeName],
            &[&font, &color],
        );
        let text = NSAttributedString::initWithString_attributes(
            NSAttributedString::alloc(),
            &NSString::from_str(text),
            Some(&attributes),
        );
        let size = text.size();
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(
            &NSGraphicsContext::graphicsContextWithCGContext_flipped(bitmap, false),
        ));
        text.drawAtPoint(CGPoint::new(
            center - size.width / 2.0,
            bottom + (height - size.height) / 2.0,
        ));
        NSGraphicsContext::restoreGraphicsState_class();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_overview_caption_stays_in_its_cell() {
        let bitmap = white_bitmap(64, 20, ImageFormat::Gray).unwrap();
        caption(&bitmap, "12（隐藏）", true, 32.0, 0.0, 8.0, 12.0);
        let image = encode(&bitmap, 1, ImageFormat::Gray).unwrap();
        let mut ink = false;
        for row in image.bytes.as_chunks::<64>().0 {
            for (x, pixel) in row.iter().enumerate() {
                if *pixel < 250 {
                    ink = true;
                    assert!((26..38).contains(&x), "页码越过格子边缘");
                }
            }
        }
        assert!(ink);
    }
}
