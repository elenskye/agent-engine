//! `image_render_svg`。
use engine_core::call::{Ctx, Output, Quote, ToolError};
use serde_json::{Value, json};

use super::{attachment, read_input, tool_error};
use crate::svg::{self, RenderOptions};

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
    let rendered = svg::render(&input.bytes, &options, ctx.cancel).map_err(|e| {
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
        }),
        attachments: vec![attachment(filename, "image/png", rendered.png)],
        ..Default::default()
    })
}
