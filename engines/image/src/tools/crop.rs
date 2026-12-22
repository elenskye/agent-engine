//! `image_crop`：裁出转正后图片的一块交给模型看（`docs/design.md` §4）。
//!
//! - `box`（像素）和 `region`（比例）恰好给一个；框要完整落在图里。`region` 四舍五入成像素，至少 1 像素，
//!   舍入后多出图边的一两个像素收回来。
//! - 超 5000 万像素的：Mac 上经系统只画框里那块（`decode::decode_piece`，原图最多 1 亿像素）。
//! - 默认原分辨率；`zoom` > 1 时放大到不超过 `zoom` 倍；长边一律不超过 1568。PNG 超 5 MiB 再缩。
//! - `scale` = 交回宽 / 裁的宽。

use engine_core::call::{Ctx, Output, Quote, ToolError};
use serde_json::{Value, json};

use super::prep::{parse_rect, size_text};
use super::{attachment, read_input, tool_error};
use crate::Error;
use crate::limits::{MODEL_BYTES, MODEL_EDGE};
use crate::transform::{self, Rect};
use crate::{decode, encode, sniff};

pub(super) fn run(
    _: &(),
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let bad = |s: &str| tool_error(Error::BadArgs(s.into()));
    let has_box = args.get("box").is_some_and(|v| !v.is_null());
    let has_region = args.get("region").is_some_and(|v| !v.is_null());
    if has_box == has_region {
        return Err(bad("box 和 region 要恰好给一个"));
    }
    let input = read_input(args, ctx)?;
    let cancel = ctx.cancel;
    let pick = |iw: u32, ih: u32| -> Result<Rect, ToolError> {
        if has_box {
            parse_rect(&args["box"]).ok_or_else(|| bad("box 要有 x、y、w、h"))
        } else {
            region(&args["region"], iw, ih).map_err(tool_error)
        }
    };
    let probe = sniff::probe(&input.bytes).map_err(tool_error)?;
    // 超 5000 万像素的：Mac 上经系统只画框里那块（原图最多 1 亿），不先解出整张
    let (piece, iw, ih, rect, color) = if probe.over_decode_limit() && cfg!(target_os = "macos") {
        probe.check_crop_limits().map_err(tool_error)?;
        let (iw, ih) = probe.size().unwrap_or((0, 0));
        let rect = pick(iw, ih)?;
        let decoded = decode::decode_piece(&input.bytes, rect, cancel).map_err(tool_error)?;
        let color = decode::color_step(&probe, &decoded.bitmap.color);
        (decoded.bitmap.image, iw, ih, rect, color)
    } else {
        let decoded = decode::decode(&input.bytes, cancel).map_err(tool_error)?;
        let color = decode::color_step(&probe, &decoded.bitmap.color);
        let img = transform::orient(decoded.bitmap.image, decoded.probe.orientation);
        let (iw, ih) = img.dimensions();
        cancel.check()?;
        let rect = pick(iw, ih)?;
        let piece = transform::crop(&img, rect).map_err(tool_error)?;
        (piece, iw, ih, rect, color)
    };
    cancel.check()?;

    let zoom = args["zoom"].as_f64().unwrap_or(1.0).max(1.0);
    let long = rect.w.max(rect.h);
    let mut s = zoom.min(f64::from(MODEL_EDGE) / f64::from(long));
    let dims = |s: f64| -> (u32, u32) {
        if s >= 1.0 {
            let d = |v: u32| ((f64::from(v) * s).round() as u32).max(1);
            let (w, h) = (d(rect.w), d(rect.h));
            // 四舍五入后长边仍不超过 1568
            if w.max(h) > MODEL_EDGE {
                transform::fit(w, h, Some(MODEL_EDGE), None)
            } else {
                (w, h)
            }
        } else {
            transform::scaled(rect.w, rect.h, s, Some(MODEL_EDGE), None)
        }
    };
    let (mut w, mut h) = dims(s);
    let mut out = transform::resize(&piece, w, h);
    let mut png = encode::png(&out).map_err(tool_error)?;
    let mut rounds = 0;
    while png.len() > MODEL_BYTES {
        if rounds >= 6 {
            return Err(tool_error(Error::TooLarge(
                "局部图压不到 5 MiB 以内".into(),
            )));
        }
        rounds += 1;
        cancel.check()?;
        s *= ((MODEL_BYTES as f64 / png.len() as f64).sqrt() * 0.95).clamp(0.25, 0.9);
        (w, h) = dims(s);
        out = transform::resize(&piece, w, h);
        png = encode::png(&out).map_err(tool_error)?;
    }
    drop(out);
    let scale = (f64::from(w) / f64::from(rect.w) * 1000.0).round() / 1000.0;
    let name = format!("{}-crop.png", input.stem());
    let place = transform::position(rect, iw, ih);
    let mut text = format!(
        "裁了转正后 {iw}×{ih} 的图里 x {}、y {} 起 {}×{} 的一块（{place}），交回 {w}×{h} 的 PNG（{}）。",
        rect.x,
        rect.y,
        rect.w,
        rect.h,
        size_text(png.len())
    );
    if scale < 1.0 {
        text.push_str(&format!(
            "超过附件上限，缩成原分辨率的 {:.0}%。",
            scale * 100.0
        ));
    } else if scale > 1.0 {
        text.push_str(&format!("放大了 {scale} 倍。"));
    }
    // 转了 sRGB 是常事不说；没转成的颜色不准，要说
    if let Some(note) = color.filter(|c| c.contains("没转")) {
        text.push_str(&note);
        text.push('。');
    }
    let data = json!({
        "width": w,
        "height": h,
        "box": { "x": rect.x, "y": rect.y, "w": rect.w, "h": rect.h },
        "position": place,
        "scale": scale,
        "attachment": name,
    });
    Ok(Output {
        text,
        data,
        attachments: vec![attachment(name, "image/png", png)],
        ..Output::default()
    })
}

/// 比例框 → 像素框。
fn region(v: &Value, iw: u32, ih: u32) -> Result<Rect, Error> {
    let f = |k: &str| v.get(k).and_then(Value::as_f64);
    let (Some(x), Some(y), Some(w), Some(h)) = (f("x"), f("y"), f("w"), f("h")) else {
        return Err(Error::BadArgs("region 要有 x、y、w、h".into()));
    };
    if x + w > 1.0 + 1e-6 || y + h > 1.0 + 1e-6 {
        return Err(Error::BadArgs(format!(
            "region 超出图片（x + w、y + h 都不能超过 1），转正后的图是 {iw}×{ih}"
        )));
    }
    let px = |v: f64, total: u32| ((v * f64::from(total)).round() as u32).min(total);
    let axis = |start: f64, len: f64, total: u32| -> (u32, u32) {
        let len = px(len, total).max(1);
        let start = px(start, total).min(total - len);
        (start, len)
    };
    let (rx, rw) = axis(x, w, iw);
    let (ry, rh) = axis(y, h, ih);
    Ok(Rect {
        x: rx,
        y: ry,
        w: rw,
        h: rh,
    })
}
