use std::slice;

use engine_image::vision::tables::{self, Table};
use engine_image::vision::{self, Bounds, Gray, Line, Options};
use objc2_core_foundation::{CGAffineTransform, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGAffineTransformInvert, CGBitmapContextGetBytesPerRow, CGBitmapContextGetData,
    CGBitmapContextGetHeight, CGBitmapContextGetWidth, CGRectApplyAffineTransform,
};
use objc2_pdf_kit::{PDFDisplayBox, PDFPage};

use crate::ocr::{Observation, PageTable, Tables};
use crate::{Error, ImageFormat, OcrBounds, OcrLine, OcrOptions};

pub(super) use engine_image::vision::Positions;

use super::render::draw_page;

pub(super) fn recognize_page(
    page: &PDFPage,
    index: u32,
    options: &OcrOptions,
    positions: Positions,
    cancel: &crate::Cancel,
) -> Result<Vec<Observation>, Error> {
    recognize(page, index, options, positions, false, cancel).map(|(lines, _)| lines)
}

/// 连表格一起认。
pub(super) fn recognize_tables(
    page: &PDFPage,
    index: u32,
    options: &OcrOptions,
    cancel: &crate::Cancel,
) -> Result<(Vec<Observation>, Tables), Error> {
    recognize(page, index, options, Positions::Search, true, cancel)
}

fn recognize(
    page: &PDFPage,
    index: u32,
    options: &OcrOptions,
    positions: Positions,
    with_tables: bool,
    cancel: &crate::Cancel,
) -> Result<(Vec<Observation>, Tables), Error> {
    let (bitmap, display_size) = draw_page(page, index, ImageFormat::Gray, 2400)?;
    let error = || Error::Render { page: index };
    let width = CGBitmapContextGetWidth(Some(&bitmap)) as u32;
    let height = CGBitmapContextGetHeight(Some(&bitmap)) as u32;
    let stride = CGBitmapContextGetBytesPerRow(Some(&bitmap));
    let len = stride
        .checked_mul(height as usize)
        .filter(|&len| len <= isize::MAX as usize)
        .ok_or_else(error)?;
    let data = CGBitmapContextGetData(Some(&bitmap)).cast::<u8>();
    if data.is_null() || stride < width as usize {
        return Err(error());
    }
    // SAFETY: 位图拥有 stride × height 字节，识别期间仍存活且不会写入。
    let pixels = unsafe { slice::from_raw_parts(data, len) };
    let gray = Gray {
        width,
        height,
        stride,
        pixels,
    };
    let options = Options {
        languages: options.languages.clone(),
        positions,
        straighten: positions != Positions::Characters,
        vertical: false,
    };
    let failed = |e| match e {
        engine_image::Error::BadArgs(_) => error(),
        engine_image::Error::Cancelled => Error::Cancelled,
        _ => Error::Ocr { page: index },
    };
    let read = vision::read(&gray, &options, cancel).map_err(failed)?;
    let found = if with_tables && tables::available() {
        Some(tables::read(&gray, &read, &options, cancel).map_err(failed)?)
    } else {
        None
    };
    // SAFETY: 页面在文档所属线程使用，CropBox 与绘图使用的显示框相同。
    let display_to_pdf =
        CGAffineTransformInvert(unsafe { page.transformForBox(PDFDisplayBox::CropBox) });
    let tables = found.map_or(Tables::Unavailable, |found| {
        let convert = |bounds| to_pdf(bounds, display_size, display_to_pdf);
        let page_table = |table: Table| {
            let outside = |up: bool| {
                let (top, bottom) = (table.bounds.y + table.bounds.height, table.bounds.y);
                let lines = read
                    .lines
                    .iter()
                    .map(|l| l.bounds.y + l.bounds.height / 2.0);
                lines
                    .filter(|&y| if up { y > top } else { y < bottom })
                    .count()
            };
            PageTable {
                bounds: convert(table.bounds),
                cells: table.cells.iter().map(|c| convert(c.bounds)).collect(),
                above: outside(true),
                below: outside(false),
                table,
            }
        };
        Tables::Found(found.into_iter().map(page_table).collect())
    });
    let lines = read
        .lines
        .into_iter()
        .map(|line| to_observation(line, display_size, display_to_pdf))
        .collect();
    Ok((lines, tables))
}

/// 归一化的框换成 PDF 坐标。
fn to_pdf(b: Bounds, display_size: CGSize, display_to_pdf: CGAffineTransform) -> OcrBounds {
    let display = CGRect::new(
        CGPoint::new(b.x * display_size.width, b.y * display_size.height),
        CGSize::new(b.width * display_size.width, b.height * display_size.height),
    );
    let pdf = CGRectApplyAffineTransform(display, display_to_pdf);
    OcrBounds {
        x: pdf.origin.x,
        y: pdf.origin.y,
        width: pdf.size.width,
        height: pdf.size.height,
    }
}

fn to_observation(
    line: Line,
    display_size: CGSize,
    display_to_pdf: CGAffineTransform,
) -> Observation {
    let t = display_to_pdf;
    let quad = line.quad.map(|quad| {
        quad.map(|(x, y)| {
            let (x, y) = (x * display_size.width, y * display_size.height);
            (t.a * x + t.c * y + t.tx, t.b * x + t.d * y + t.ty)
        })
    });
    (
        OcrLine {
            text: line.text,
            confidence: line.confidence,
            bounds: to_pdf(line.bounds, display_size, display_to_pdf),
            quad,
        },
        line.place,
        line.spans,
    )
}

pub(crate) fn warm_up(options: &OcrOptions) -> Result<(), Error> {
    vision::warm_up(&Options {
        languages: options.languages.clone(),
        ..Options::default()
    })
    .map_err(|_| Error::Ocr { page: 1 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::Rect;

    #[test]
    fn fixed_observation_on_rotated_page() {
        let spans = vec![(0.0, 0.125), (0.125, 0.25), (0.25, 0.625), (0.625, 1.0)];
        let visual = vision::Bounds {
            x: 0.125,
            y: 0.25,
            width: 0.5,
            height: 0.0625,
        };
        let transform = CGAffineTransform {
            a: 0.0,
            b: -1.0,
            c: 1.0,
            d: 0.0,
            tx: 10.0,
            ty: 700.0,
        };
        let observation = to_observation(
            Line {
                text: "A 😀B".into(),
                confidence: 0.5,
                bounds: visual,
                spans: spans.clone(),
                place: visual,
                quad: None,
            },
            CGSize::new(640.0, 480.0),
            transform,
        );
        let (result, ordered_spans) = crate::ocr::assemble(vec![observation]);
        assert_eq!(result.text, "A 😀B");
        assert_eq!(result.confidence, 0.5);
        assert_eq!(ordered_spans, [spans]);
        let line = &result.lines[0];
        assert_eq!(
            line.bounds,
            OcrBounds {
                x: 130.0,
                y: 300.0,
                width: 30.0,
                height: 320.0
            }
        );
        assert_eq!(
            super::super::find::ocr_rect(
                &line.text,
                2..6,
                line.bounds,
                &ordered_spans[0],
                transform.a,
                transform.b
            ),
            Rect {
                x: 130.0,
                y: 420.0,
                width: 30.0,
                height: 120.0
            }
        );
        assert_eq!(
            super::super::find::ocr_rect(
                &line.text,
                1..6,
                line.bounds,
                &ordered_spans[0],
                transform.a,
                transform.b
            ),
            Rect {
                x: 130.0,
                y: 420.0,
                width: 30.0,
                height: 160.0
            }
        );
    }
}
