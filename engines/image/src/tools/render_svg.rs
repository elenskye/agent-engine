//! `image_render_svg`。
use engine_core::call::{Ctx, Output, Quote, ToolError};
use serde_json::{Value, json};

use super::{attachment, read_input, tool_error};
use crate::meta::write::{self, Policy, Target};
use crate::office::svg_marks;
use crate::sniff::Format;
use crate::svg::{self, RenderOptions};
use crate::{Cancel, Error, meta};

/// 画好的 PNG，带上 SVG 自己的和内嵌图里的 AIGC 标识；没有标识的字节不动。
fn draw(
    bytes: &[u8],
    options: &RenderOptions,
    cancel: &Cancel,
) -> Result<(svg::Rendered, Value), Error> {
    let checked = svg::check(bytes)?;
    let marks = svg_marks(&checked, cancel)?;
    let mut rendered = svg::render_checked(&checked, options, cancel)?;
    let (width, height) = (rendered.width, rendered.height);
    let target = Target {
        format: Format::Png,
        width,
        height,
        converted_srgb: false,
        pixels_changed: true,
    };
    let mut plan = write::plan(&marks, Format::Svg, Policy::Keep, &target)?;
    if !marks.aigc.is_empty() {
        rendered.png = plan.replace(&rendered.png, Format::Png)?;
        plan.verify(&rendered.png, &marks, Format::Png, width, height)?;
    }
    Ok((rendered, meta::aigc::report(&marks.aigc)))
}

pub(super) fn run(
    _: &(),
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let input = read_input(args, ctx)?;
    let options = RenderOptions {
        width: args["width"].as_u64().map(|n| n as u32),
        height: args["height"].as_u64().map(|n| n as u32),
        dpi: args["dpi"].as_f64(),
        background: args["background"].as_str().map(str::to_string),
    };
    let (rendered, aigc) = draw(&input.bytes, &options, ctx.cancel).map_err(|e| {
        let mut e = tool_error(e);
        if e.kind == "too_large" {
            e.hint = "出图超限就调小 width、height 或 dpi；SVG 本身超限（文件、元素、嵌套、内嵌图）就换一份简单些的。".into();
        }
        e
    })?;
    let filename = format!("{}.png", input.stem());
    let blocked: Vec<String> = rendered.blocked.iter().map(ToString::to_string).collect();
    let mut text = format!(
        "PNG {}×{}，{} 字节。",
        rendered.width,
        rendered.height,
        rendered.png.len()
    );
    for (label, list, total) in [
        ("用到的字体", &rendered.fonts, rendered.fonts.len()),
        (
            "找不到的字体",
            &rendered.missing_fonts,
            rendered.missing_fonts.len(),
        ),
        ("忽略的内容", &blocked, rendered.blocked_total),
        (
            "不支持的特性",
            &rendered.unsupported_features,
            rendered.unsupported_total,
        ),
    ] {
        if !list.is_empty() {
            text += &format!(
                "\n{label}：{}",
                list.iter().take(20).cloned().collect::<Vec<_>>().join("；")
            );
            if total > 20 {
                text += &format!("（共 {total} 处，data 里列前 {}）", list.len());
            }
        }
    }
    if aigc["marks"].as_array().is_some_and(|m| !m.is_empty()) {
        text += "\nAI 生成标识已带到 PNG 里。";
        if aigc["consistent"] == false {
            text += "多处标识不一致。";
        }
    }
    Ok(Output {
        text,
        data: json!({
            "width": rendered.width,
            "height": rendered.height,
            "format": "png",
            "bytes": rendered.png.len(),
            "attachment": filename,
            "fonts": rendered.fonts,
            "missing_fonts": rendered.missing_fonts,
            "blocked": blocked,
            "blocked_total": rendered.blocked_total,
            "unsupported_features": rendered.unsupported_features,
            "unsupported_total": rendered.unsupported_total,
            "aigc": aigc,
        }),
        attachments: vec![attachment(filename, "image/png", rendered.png)],
        ..Default::default()
    })
}
