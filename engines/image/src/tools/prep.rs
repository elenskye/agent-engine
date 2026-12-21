//! `image_prep`：转正、裁剪、转 sRGB、缩放、转格式，交回独立副本（`docs/design.md` §4、§5）。
//!
//! - 什么都不用动（PNG / JPEG 且和要求的格式一致、方向 1、不裁、尺寸和字节在限内、sRGB 或没有 ICC、
//!   8 位、单帧）就原样交回原字节、`unchanged: true`。例外：`fit: model`、`format: auto` 的 PNG 先解码，
//!   像照片的（不透明、不像截图）转 JPEG，否则才原样交回。像素不用动时只换元数据。
//! - `format: auto`：有实际透明的、像截图的（`transform::looks_like_screenshot`，缩放前判断；原图是 JPEG 的不判）
//!   出 PNG，别的（照片，包括存成 PNG 的照片）出 JPEG。
//! - 超 5000 万像素、不裁剪的：Mac 上经系统边解边缩（`decode::decode_scaled`，原图最多 2 亿像素）；
//!   裁剪的：Mac 上经系统只画框里那块（`decode::decode_piece`，原图最多 1 亿像素）。
//! - `max_bytes`：JPEG 从 `quality` 每次降 10 到 60；还超就缩，缩的比例按超出的倍数估
//!   （√(上限/实际)×0.95，限在 0.25–0.85），每次都从缩放前的图重缩；PNG 直接缩。最多缩 8 次，仍超报 `too_large`。
//! - 交回前重新认一遍格式，核对宽高和方向是 1。
//! - 按 §6 搬运元数据，AIGC 原样保留，C2PA 只搬 JPEG 来源。

use engine_core::Cancel;
use engine_core::call::{Ctx, Output, Quote, ToolError};
use serde_json::{Value, json};

use super::info::orientation_text;
use super::{attachment, read_input, tool_error};
use crate::Error;
use crate::bitmap::{ColorSpace, RgbaImage};
use crate::limits::{MAX_OUTPUT_PIXELS, MODEL_EDGE, MODEL_PIXELS, OFFICE_EDGE};
use crate::meta::write::{self, Plan, Policy, Target};
use crate::sniff::{self, ColorModel, Format};
use crate::transform::{self, Rect};
use crate::{decode, encode, meta};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Out {
    Png,
    Jpeg,
}

impl Out {
    fn name(self) -> &'static str {
        match self {
            Out::Png => "png",
            Out::Jpeg => "jpeg",
        }
    }
    fn ext(self) -> &'static str {
        match self {
            Out::Png => "png",
            Out::Jpeg => "jpg",
        }
    }
    fn mime(self) -> &'static str {
        match self {
            Out::Png => "image/png",
            Out::Jpeg => "image/jpeg",
        }
    }
}

pub(super) fn run(
    _: &(),
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let input = read_input(args, ctx)?;
    let bytes = &input.bytes;
    let probe = sniff::probe(bytes).map_err(tool_error)?;
    // 超 5000 万像素的：不裁剪时 Mac 上边解边缩（最多 2 亿），交回的图本来就要缩到 4000 万以内
    let crop_given = !args["crop"].is_null();
    let big = probe.over_decode_limit() && cfg!(target_os = "macos");
    // 超 5000 万像素的：裁剪时 Mac 上只画框里那块（最多 1 亿）
    let piece = big && crop_given;
    let scaled = big && !crop_given;
    if scaled {
        probe.check_scaled_limits().map_err(tool_error)?;
    } else if piece {
        probe.check_crop_limits().map_err(|e| {
            let mut e = tool_error(e);
            e.hint =
                "超 1 亿像素的图不能直接裁：先不带 crop 用 image_prep 缩小，再在缩小的图上裁。"
                    .into();
            e
        })?;
    } else {
        probe.check_limits().map_err(tool_error)?;
    }
    if probe.format == Format::Svg {
        return Err(tool_error(Error::BadArgs(
            "SVG 先用 image_render_svg 画成 PNG，再处理".into(),
        )));
    }
    ctx.cancel.check()?;
    let original = meta::extract(bytes, &probe);
    ctx.cancel.check()?;
    let meta = meta::summary_from_extract(&probe, &original);

    let (preset_edge, preset_pixels) = match args["fit"].as_str() {
        Some("model") => (Some(MODEL_EDGE), Some(MODEL_PIXELS)),
        Some("office") => (Some(OFFICE_EDGE), None),
        _ => (None, None),
    };
    let max_edge = min_opt(preset_edge, args["max_edge"].as_u64().map(clamp_u32));
    let max_pixels = Some(
        min_opt(preset_pixels, args["max_pixels"].as_u64())
            .unwrap_or(MAX_OUTPUT_PIXELS)
            .min(MAX_OUTPUT_PIXELS),
    );
    let max_bytes = args["max_bytes"].as_u64().map(|v| v as usize);
    let quality = args["quality"].as_u64().unwrap_or(85).clamp(60, 100) as u8;
    let policy = Policy::parse(args["metadata"].as_str().unwrap_or("keep"));
    let crop = parse_rect(&args["crop"]);
    if crop_given && crop.is_none() {
        return Err(tool_error(Error::BadArgs("crop 要有 x、y、w、h".into())));
    }
    let requested = match args["format"].as_str() {
        Some("png") => Some(Out::Png),
        Some("jpeg") => Some(Out::Jpeg),
        _ => None,
    };

    // 原样交回？
    let (raw_w, raw_h) = probe.raw_size.unwrap_or((0, 0));
    let source_out = match probe.format {
        Format::Png => Some(Out::Png),
        Format::Jpeg => Some(Out::Jpeg),
        _ => None,
    };
    let icc_ok = match meta.icc.as_deref() {
        None => true,
        Some(n) => {
            meta::is_srgb_name(n) || (!cfg!(target_os = "macos") && probe.color != ColorModel::Cmyk)
        }
    };
    let unchanged = source_out.is_some()
        && requested.is_none_or(|r| Some(r) == source_out)
        && probe.orientation == 1
        && crop.is_none()
        && transform::fit(raw_w, raw_h, max_edge, max_pixels) == (raw_w, raw_h)
        && icc_ok
        && probe.color != ColorModel::Cmyk
        && probe.bit_depth.unwrap_or(8) <= 8
        && probe.frames == 1;
    // 给模型看的、原图是 PNG 的：像照片的也转 JPEG（站主 2026-12-21 定），要先解码看像不像，
    // 透明的、像截图的仍原样交回
    let photo_check = unchanged
        && args["fit"].as_str() == Some("model")
        && requested.is_none()
        && probe.format == Format::Png;
    let unchanged_output = || -> Result<Option<Output>, ToolError> {
        ctx.cancel.check()?;
        let out = source_out.unwrap_or(Out::Png);
        // 原名的扩展名和实际格式对不上（存成 .jpg 的 PNG）就换成对的
        let ext_ok = input.name.as_deref().is_some_and(|n| {
            let lower = n.to_ascii_lowercase();
            match out {
                Out::Png => lower.ends_with(".png"),
                Out::Jpeg => lower.ends_with(".jpg") || lower.ends_with(".jpeg"),
            }
        });
        let name = match &input.name {
            Some(n) if ext_ok => n.clone(),
            _ => format!("{}.{}", input.stem(), out.ext()),
        };
        let (encoded, report, steps, unchanged) = if policy == Policy::Keep {
            if max_bytes.is_some_and(|max| bytes.len() > max) {
                return Ok(None);
            }
            (
                bytes.to_vec(),
                write::unchanged_report(&original),
                Vec::<String>::new(),
                true,
            )
        } else {
            let target = Target {
                format: probe.format,
                width: raw_w,
                height: raw_h,
                converted_srgb: false,
                pixels_changed: false,
            };
            let mut plan =
                write::plan(&original, probe.format, policy, &target).map_err(tool_error)?;
            if max_bytes.is_some_and(|max| plan.blocks.len() >= max) {
                return Err(tool_error(Error::TooLarge(format!(
                    "元数据占 {} 字节，达到 max_bytes",
                    plan.blocks.len()
                ))));
            }
            // 边界已截断的容器不能原地替换，解码器能读时重新编码。
            if probe.blocks.malformed_at.is_some() {
                return Ok(None);
            }
            let encoded = plan.replace(bytes, probe.format).map_err(tool_error)?;
            plan.verify(&encoded, &original, probe.format, raw_w, raw_h)
                .map_err(tool_error)?;
            if encoded == *bytes {
                (
                    encoded,
                    write::unchanged_report(&original),
                    Vec::new(),
                    true,
                )
            } else {
                (
                    encoded,
                    plan.report,
                    vec!["只改了元数据，像素没动".into()],
                    false,
                )
            }
        };
        ctx.cancel.check()?;
        if max_bytes.is_some_and(|max| encoded.len() > max) {
            return Ok(None);
        }
        let data = json!({
            "width": raw_w,
            "height": raw_h,
            "format": out.name(),
            "bytes": encoded.len(),
            "attachment": name,
            "steps": steps,
            "metadata": report,
            "unchanged": unchanged,
        });
        let mut text = format!(
            "{}（{} {raw_w}×{raw_h}，{}）。附件 {name}。",
            if unchanged {
                "不用改：原文件逐字节交回"
            } else {
                "只改了元数据，像素没动"
            },
            out.name().to_uppercase(),
            size_text(encoded.len())
        );
        if !original.aigc.is_empty() {
            text.push_str("带 AI 生成标识。");
            if data["metadata"]["aigc"]["consistent"] == false {
                text.push_str("多处标识不一致。");
            }
        }
        if let Some(note) = data["metadata"]["c2pa"]["note"].as_str() {
            text.push_str(note);
            text.push('。');
        }
        Ok(Some(Output {
            text,
            data,
            attachments: vec![attachment(name, out.mime(), encoded)],
            ..Output::default()
        }))
    };
    if unchanged
        && !photo_check
        && let Some(output) = unchanged_output()?
    {
        return Ok(output);
    }

    let cancel = ctx.cancel;
    let mut steps = Vec::new();
    let decoded = if piece {
        let r = crop.unwrap_or(Rect {
            x: 0,
            y: 0,
            w: 0,
            h: 0,
        });
        steps.push(format!(
            "原图 {raw_w}×{raw_h} 超过 5000 万像素，经系统只解要裁的那块"
        ));
        decode::decode_piece(bytes, r, cancel)
    } else if scaled {
        let (ow, oh) = probe.size().unwrap_or((raw_w, raw_h));
        let (tw, th) = transform::fit(ow, oh, max_edge, max_pixels);
        steps.push(format!(
            "原图 {raw_w}×{raw_h} 超过 5000 万像素，经系统边解边缩"
        ));
        decode::decode_scaled(bytes, tw.max(th), cancel)
    } else {
        decode::decode(bytes, cancel)
    }
    .map_err(tool_error)?;
    let decoded_probe = decoded.probe;
    let bitmap = decoded.bitmap;
    let converted_srgb = matches!(&bitmap.color, ColorSpace::Converted(_))
        || (cfg!(target_os = "macos")
            && (piece || scaled || matches!(probe.format, Format::Heic | Format::Avif)));
    let probe = &decoded_probe;
    if probe.frames > 1 {
        steps.push(format!("只取第一帧（共 {} 帧）", probe.frames));
    }
    if bitmap.source_depth > 8 {
        steps.push(format!("{} 位转 8 位", bitmap.source_depth));
    }
    match &bitmap.color {
        ColorSpace::Converted(from) => steps.push(format!("从 {from} 转成 sRGB")),
        ColorSpace::Unconverted(from) => {
            steps.push(format!("带 {from} 的 ICC，没转 sRGB（只在 macOS 上能转）"))
        }
        _ => {}
    }
    let mut img = bitmap.image;
    // decode_piece 交回的已经转正、裁好
    if probe.orientation != 1 && !piece {
        img = transform::orient(img, probe.orientation);
        steps.push(format!(
            "按方向 {} 转正（{}）",
            probe.orientation,
            orientation_text(probe.orientation)
        ));
    }
    cancel.check()?;
    if piece && probe.orientation != 1 {
        steps.push(format!(
            "按方向 {} 转正（{}）",
            probe.orientation,
            orientation_text(probe.orientation)
        ));
    }
    if let Some(r) = crop {
        if !piece {
            img = transform::crop(&img, r).map_err(tool_error)?;
        }
        steps.push(format!("裁剪（x {}、y {} 起 {}×{}）", r.x, r.y, r.w, r.h));
        cancel.check()?;
    }
    // 像不像截图在缩之前判断：缩放的插值会多出颜色、少了相同的相邻像素
    let auto = requested.is_none() && probe.format != Format::Jpeg;
    let screenshot = auto && transform::looks_like_screenshot(&img);
    let (fw, fh) = transform::fit(img.width(), img.height(), max_edge, max_pixels);
    if (fw, fh) != img.dimensions() {
        img = transform::resize(&img, fw, fh);
        steps.push(format!("缩到 {fw}×{fh}"));
        cancel.check()?;
    }

    let transparent = img.pixels().any(|p| p[3] != 255);
    if photo_check
        && (transparent || screenshot)
        && let Some(output) = unchanged_output()?
    {
        return Ok(output);
    }
    // 原图是 PNG 的照片（AI 出图常这样）也出 JPEG（站主 2026-12-21 定）
    let out = requested.unwrap_or(if transparent || screenshot {
        Out::Png
    } else {
        Out::Jpeg
    });
    if out == Out::Jpeg && transparent {
        steps.push("透明处铺白底".into());
    }
    let expect = if out == Out::Png {
        Format::Png
    } else {
        Format::Jpeg
    };
    let plan_for = |w, h| {
        write::plan(
            &original,
            probe.format,
            policy,
            &Target {
                format: expect,
                width: w,
                height: h,
                converted_srgb,
                pixels_changed: true,
            },
        )
    };
    let (encoded, w, h, mut plan) =
        encode_within(&img, out, quality, max_bytes, &mut steps, cancel, plan_for)
            .map_err(tool_error)?;
    cancel.check()?;
    plan.verify(&encoded, &original, expect, w, h)
        .map_err(tool_error)?;
    cancel.check()?;
    drop(img);

    let name = format!("{}.{}", input.stem(), out.ext());
    let data = json!({
        "width": w,
        "height": h,
        "format": out.name(),
        "bytes": encoded.len(),
        "attachment": name,
        "steps": steps,
        "metadata": plan.report,
        "unchanged": false,
    });
    let mut text = format!(
        "交回 {name}：{} {w}×{h}，{}。做了：{}。",
        out.name().to_uppercase(),
        size_text(encoded.len()),
        steps.join("、")
    );
    if crop_given && (!original.aigc.is_empty() || original.c2pa.is_some()) {
        text.push_str("显式角标可能被裁掉。");
    }
    if !original.aigc.is_empty() {
        text.push_str("AI 生成标识已保留。");
        if data["metadata"]["aigc"]["consistent"] == false {
            text.push_str("多处标识不一致。");
        }
    }
    if let Some(note) = data["metadata"]["c2pa"]["note"].as_str() {
        text.push_str(note);
        text.push('。');
    }
    // 长图整张缩小后字会糊：提醒分段看
    let (ow, oh) = probe.size().unwrap_or((w, h));
    if ow.max(oh) >= 3 * ow.min(oh) && u64::from(w) * 2 < u64::from(ow) {
        text.push_str(
            "长图整张缩小后小字看不清：要看字，用 image_crop 按 region 一段一段看原分辨率。",
        );
    }
    Ok(Output {
        text,
        data,
        attachments: vec![attachment(name, out.mime(), encoded)],
        ..Output::default()
    })
}

/// 编码；给了 `max_bytes` 就照 §5 降质量、缩尺寸，直到放得下。交回字节和最终宽高。
fn encode_within(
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
            let format = if out == Out::Png {
                Format::Png
            } else {
                Format::Jpeg
            };
            return Ok((plan.replace(&bytes, format)?, w, h, plan));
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

fn min_opt<T: Ord>(a: Option<T>, b: Option<T>) -> Option<T> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

fn clamp_u32(v: u64) -> u32 {
    v.min(u64::from(u32::MAX)) as u32
}

pub(super) fn parse_rect(v: &Value) -> Option<Rect> {
    let n = |k: &str| v.get(k)?.as_u64().map(clamp_u32);
    Some(Rect {
        x: n("x")?,
        y: n("y")?,
        w: n("w")?,
        h: n("h")?,
    })
}

pub(super) fn size_text(n: usize) -> String {
    if n >= 1024 * 1024 {
        format!("{:.1} MB", n as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.1} KB", n as f64 / 1024.0)
    }
}
