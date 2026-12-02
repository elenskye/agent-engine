//! `edit::Rect`（PDF 坐标）的检查、和 CoreGraphics 的换算，加涂黑、核对用的几个小算法（开 `pdfium` 才编）。

use objc2_core_foundation::CGRect;
#[cfg(feature = "pdfium")]
use objc2_core_foundation::{CGPoint, CGSize};

use crate::Error;
use crate::edit::Rect;

#[cfg(feature = "pdfium")]
pub(crate) fn right(r: Rect) -> f64 {
    r.x + r.width
}

#[cfg(feature = "pdfium")]
pub(crate) fn top(r: Rect) -> f64 {
    r.y + r.height
}

#[cfg(feature = "pdfium")]
pub(crate) fn expand(r: Rect, by: f64) -> Rect {
    Rect {
        x: r.x - by,
        y: r.y - by,
        width: r.width + 2.0 * by,
        height: r.height + 2.0 * by,
    }
}

#[cfg(feature = "pdfium")]
pub(crate) fn intersection(a: Rect, b: Rect) -> Option<Rect> {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let width = right(a).min(right(b)) - x;
    let height = top(a).min(top(b)) - y;
    (width > 0.0 && height > 0.0).then_some(Rect {
        x,
        y,
        width,
        height,
    })
}

#[cfg(feature = "pdfium")]
pub(crate) fn contains(a: Rect, b: Rect) -> bool {
    a.x <= b.x && a.y <= b.y && right(a) >= right(b) && top(a) >= top(b)
}

#[cfg(feature = "pdfium")]
pub(crate) fn to_cg_rect(r: Rect) -> CGRect {
    CGRect::new(CGPoint::new(r.x, r.y), CGSize::new(r.width, r.height))
}

pub(crate) fn from_cg_rect(r: CGRect) -> Rect {
    Rect {
        x: r.origin.x,
        y: r.origin.y,
        width: r.size.width,
        height: r.size.height,
    }
}

/// 框的四个数和右边、上边都是有限数，宽高为正；不是就报 `InvalidGeometry`。
pub(crate) fn check(rect: &Rect) -> Result<(), Error> {
    if [
        rect.x,
        rect.y,
        rect.width,
        rect.height,
        rect.x + rect.width,
        rect.y + rect.height,
    ]
    .into_iter()
    .all(f64::is_finite)
        && rect.width > 0.0
        && rect.height > 0.0
    {
        Ok(())
    } else {
        Err(Error::InvalidGeometry)
    }
}
