//! `image_prep` 和 `office::prepare` 共用的收尾：编码、写元数据、压到体积以内（`docs/design.md` §5）。

use engine_core::Cancel;

use crate::bitmap::RgbaImage;
use crate::meta::write::Plan;
use crate::sniff::Format;
use crate::{Error, encode, transform};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Out {
    Png,
    Jpeg,
}

impl Out {
    pub(crate) fn format(self) -> Format {
        match self {
            Out::Png => Format::Png,
            Out::Jpeg => Format::Jpeg,
        }
    }
}

/// 编码；给了 `max_bytes` 就照 §5 降质量、缩尺寸，直到放得下。交回字节和最终宽高。
pub(crate) fn encode_within(
    base: &RgbaImage,
    out: Out,
    quality: u8,
    max_bytes: Option<usize>,
    steps: &mut Vec<String>,
    cancel: &Cancel,
    plan_for: impl Fn(u32, u32) -> Result<Plan, Error>,
) -> Result<(Vec<u8>, u32, u32, Plan), Error> {
    let mut q = quality;
    let mut scale = 1.0f64;
    let mut shrunk: Option<RgbaImage> = None;
    let mut shrinks = 0;
    steps.push(match out {
        Out::Png => "编成 PNG".into(),
        Out::Jpeg => format!("编成 JPEG（质量 {q}）"),
    });
    loop {
        cancel.check()?;
        let img = shrunk.as_ref().unwrap_or(base);
        let (w, h) = img.dimensions();
        let mut plan = plan_for(w, h)?;
        let metadata_size = plan.blocks.len();
        let budget = match max_bytes {
            Some(max) if max <= metadata_size => {
                return Err(Error::TooLarge(format!(
                    "元数据占 {metadata_size} 字节，达到 max_bytes（{max} 字节）"
                )));
            }
            Some(max) => Some(max - metadata_size),
            None => None,
        };
        let bytes = match out {
            Out::Png => encode::png(img)?,
            Out::Jpeg => encode::jpeg(img, q)?,
        };
        if budget.is_none_or(|max| bytes.len() <= max) {
            return Ok((plan.replace(&bytes, out.format())?, w, h, plan));
        }
        let max = budget.unwrap_or(0);
        if out == Out::Jpeg && q > 60 {
            q = q.saturating_sub(10).max(60);
            steps.push(format!("为体积降到质量 {q}"));
            continue;
        }
        let factor = ((max as f64 / bytes.len() as f64).sqrt() * 0.95).clamp(0.25, 0.85);
        scale *= factor;
        let (nw, nh) = transform::scaled(base.width(), base.height(), scale, None, None);
        if shrinks >= 8 || (nw, nh) == (w, h) || (nw < 8 && nh < 8) {
            return Err(Error::TooLarge(format!(
                "压到 {w}×{h}、{} 字节仍超过 max_bytes（{max} 字节）",
                bytes.len()
            )));
        }
        shrinks += 1;
        cancel.check()?;
        shrunk = Some(transform::resize(base, nw, nh));
        steps.push(format!("为体积缩到 {nw}×{nh}"));
    }
}
