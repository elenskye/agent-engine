//! `image_info`：只读文件头和元数据，不解码（`docs/design.md` §4）。
//!
//! `data.metadata` 的形状：
//! ```json
//! {
//!   "exif": null 或 {
//!     "taken": "2024-05-01 10:20:30" | null,   // 有时区偏移就跟在后面
//!     "make": "…" | null, "model": "…" | null, "lens": "…" | null,
//!     "gps": null 或 {"latitude": -22.9519, "longitude": -43.2105, "altitude": 704.5 | null},
//!     "serial_numbers": {"body": true, "lens": false},
//!     "orientation": 6 | null                  // EXIF 里写的（HEIC 以外层 orientation 为准）
//!   },
//!   "icc": "Display P3" | null,
//!   "xmp": true,
//!   "notes": ["ICC 超过 16 MB，没读"]          // 没读的、读不了的，可能为空
//! }
//! ```

use engine_core::call::{Ctx, Output, Quote, ToolError};
use serde_json::{Value, json};

use super::{read_input, tool_error};
use crate::meta::{self, Metadata};
use crate::sniff::{self, Format, Probe};
use crate::{Error, office, svg};

pub(super) fn run(
    _: &(),
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let input = read_input(args, ctx)?;
    let probe = sniff::probe(&input.bytes).map_err(tool_error)?;
    ctx.cancel.check()?;
    let mut extracted = meta::extract_with(&input.bytes, &probe, ctx.cancel).map_err(tool_error)?;
    if probe.format == Format::Svg {
        // 和 image_render_svg 读的是同一份
        match svg::check(&input.bytes).and_then(|c| office::svg_marks(&c, ctx.cancel)) {
            Ok(marks) => {
                extracted.aigc = marks.aigc;
                if marks.unreadable_marker {
                    extracted
                        .notes
                        .push("SVG 内嵌的图里疑似有 AIGC 标识，读不全".into());
                }
            }
            Err(Error::Cancelled) => return Err(tool_error(Error::Cancelled)),
            Err(e) => extracted.notes.push(format!(
                "没读成 SVG 里的 AI 生成标识：{}",
                e.to_string().trim_end_matches('。')
            )),
        }
    }
    let meta = meta::summary_from_extract(&probe, &extracted);
    let mut notes = Vec::new();
    if let Some(note) = sniff::structure(&input.bytes, &probe).note() {
        notes.push(note.to_string());
    }
    let (raw_w, raw_h) = probe.raw_size.unwrap_or_else(|| {
        notes.push("SVG 没写尺寸，按 100×100 算".to_string());
        (100, 100)
    });
    let (w, h) = sniff::oriented_size(raw_w, raw_h, probe.orientation);
    let color_space = meta::color_space_name(&probe, &meta);
    let mut data = json!({
        "format": probe.format.name(),
        "raw_width": raw_w,
        "raw_height": raw_h,
        "width": w,
        "height": h,
        "orientation": probe.orientation,
        "color_space": color_space,
        "has_alpha": probe.has_alpha.unwrap_or(false),
        "frames": probe.frames,
        "metadata": metadata_json(&meta),
    });
    if let Some(d) = probe.bit_depth {
        data["bit_depth"] = json!(d);
    }
    if let Some((x, y)) = probe.dpi {
        data["dpi"] = json!({ "x": round2(x), "y": round2(y) });
    }
    let text = text(
        input.name.as_deref().unwrap_or("图片"),
        &probe,
        &meta,
        (raw_w, raw_h),
        &color_space,
        &notes,
    );
    Ok(Output {
        text,
        data,
        ..Output::default()
    })
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn round6(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}

fn metadata_json(meta: &Metadata) -> Value {
    let exif = meta.exif.as_ref().map(|e| {
        json!({
            "taken": e.taken,
            "make": e.make,
            "model": e.model,
            "lens": e.lens,
            "gps": e.gps.map(|g| json!({
                "latitude": round6(g.latitude),
                "longitude": round6(g.longitude),
                "altitude": g.altitude.map(round2),
            })),
            "serial_numbers": { "body": e.body_serial, "lens": e.lens_serial },
            "orientation": e.orientation,
        })
    });
    json!({
        "exif": exif,
        "icc": meta.icc,
        "xmp": meta.xmp,
        "notes": meta.notes,
        "aigc": meta::aigc::report(&meta.aigc),
        "c2pa": meta.c2pa.as_ref().map(|c|c.report()),
        "other": {"png_text_keys":meta.png_text_keys,"jpeg_comments":meta.jpeg_comments,
            "app13":meta.app13,"extended_xmp":meta.extended_xmp},
    })
}

/// 方向标记的中文说明。
pub(crate) fn orientation_text(o: u8) -> &'static str {
    match o {
        2 => "左右镜像",
        3 => "转 180°",
        4 => "上下镜像",
        5 => "顺时针转 90° 再左右镜像",
        6 => "顺时针转 90°",
        7 => "逆时针转 90° 再左右镜像",
        8 => "逆时针转 90°",
        _ => "正常",
    }
}

fn text(
    name: &str,
    probe: &Probe,
    meta: &Metadata,
    (raw_w, raw_h): (u32, u32),
    color_space: &str,
    notes: &[String],
) -> String {
    let (w, h) = sniff::oriented_size(raw_w, raw_h, probe.orientation);
    let mut lines = Vec::new();
    let format = probe.format.name().to_uppercase();
    if probe.orientation == 1 {
        lines.push(format!("**{name}**：{format}，{raw_w}×{raw_h}，方向正常"));
    } else {
        lines.push(format!(
            "**{name}**：{format}，文件里存 {raw_w}×{raw_h}，方向 {}（{}），转正后 {w}×{h}",
            probe.orientation,
            orientation_text(probe.orientation)
        ));
    }
    let mut color = vec![format!("色彩 {color_space}")];
    if let Some(d) = probe.bit_depth {
        color.push(format!("{d} 位"));
    }
    color.push(match probe.has_alpha {
        Some(true) => "有透明通道".into(),
        Some(false) => "无透明通道".into(),
        None => "透明说不准".into(),
    });
    if probe.frames > 1 || probe.blocks.apng_cover {
        color.push(format!(
            "{} 帧（别的图片工具只处理第一帧{}）",
            probe.frames,
            if probe.blocks.apng_cover {
                "；另有一张封面图，不算帧"
            } else {
                ""
            }
        ));
    }
    if let Some((x, y)) = probe.dpi {
        color.push(format!("DPI {}×{}", round2(x), round2(y)));
    }
    lines.push(color.join("，"));
    if probe.format == Format::Svg {
        lines.push("SVG：尺寸按根元素粗算；出图用 image_render_svg".into());
    }
    if let Some(e) = &meta.exif {
        let mut parts = Vec::new();
        if let Some(t) = &e.taken {
            parts.push(format!("拍摄 {t}"));
        }
        let device: Vec<&str> = [e.make.as_deref(), e.model.as_deref()]
            .into_iter()
            .flatten()
            .collect();
        if !device.is_empty() {
            parts.push(format!("设备 {}", device.join(" ")));
        }
        if let Some(l) = &e.lens {
            parts.push(format!("镜头 {l}"));
        }
        if e.body_serial || e.lens_serial {
            let which: Vec<&str> = [(e.body_serial, "机身"), (e.lens_serial, "镜头")]
                .into_iter()
                .filter(|(has, _)| *has)
                .map(|(_, n)| n)
                .collect();
            parts.push(format!("有{}序列号", which.join("和")));
        }
        if parts.is_empty() {
            parts.push("EXIF 里没有拍摄时间和设备".into());
        }
        lines.push(parts.join("；"));
        if let Some(g) = e.gps {
            let ns = if g.latitude < 0.0 { "南纬" } else { "北纬" };
            let ew = if g.longitude < 0.0 {
                "西经"
            } else {
                "东经"
            };
            let mut s = format!(
                "位置：{ns} {:.6}°、{ew} {:.6}°（纬度 {:.6}，经度 {:.6}）",
                g.latitude.abs(),
                g.longitude.abs(),
                g.latitude,
                g.longitude
            );
            if let Some(a) = g.altitude {
                s.push_str(&format!("，海拔 {} 米", round2(a)));
            }
            lines.push(s);
        }
    } else {
        lines.push("没有 EXIF".into());
    }
    lines.push(format!(
        "ICC：{}；XMP：{}",
        meta.icc.as_deref().unwrap_or("无"),
        if meta.xmp { "有" } else { "无" }
    ));
    for n in meta.notes.iter().chain(notes) {
        lines.push(format!("注意：{n}"));
    }
    if !meta.aigc.is_empty() {
        let producer = meta.aigc[0].fields["ContentProducer"].as_str();
        lines.push(match producer {
            Some(s) => format!(
                "带 AI 生成标识（ContentProducer {}）。",
                s.chars().take(80).collect::<String>()
            ),
            None => "带 AI 生成标识。".into(),
        });
        if !meta.aigc.windows(2).all(|w| w[0].fields == w[1].fields) {
            lines.push("多处 AI 生成标识不一致。".into());
        }
    }
    if meta.c2pa.is_some() {
        lines.push("带内容凭证，未验证。".into());
    }
    lines.join("\n")
}
