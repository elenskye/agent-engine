use super::{DATA_NOTE, converted_note, fence, load, scope, tool_error};
use crate::{Limits, read::ReadOptions};
use engine_core::call::{Ctx, Output, Quote, ToolError};
use serde_json::{Value, json};
use std::fmt::Write;

pub(super) fn run(
    limits: &Limits,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let doc = load(limits, args, ctx)?;
    let reading = doc
        .read(&ReadOptions {
            scope: scope(args, ctx)?,
            images: args["images"].as_bool().unwrap_or(false),
            max_chars: args["max_chars"].as_u64().unwrap_or(20_000) as usize,
            after: args["after"].as_str().map(str::to_owned),
        })
        .map_err(tool_error)?;
    let mut text = format!("{}\n{DATA_NOTE}\n", reading.heading);
    for context in &reading.context {
        let _ = writeln!(text, "{}", fence(context));
    }
    text.push_str("<file-text>\n");
    for context in &reading.continuation {
        let _ = writeln!(text, "{}", fence(context));
    }
    text.push_str(&reading.text);
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str("</file-text>");
    let mut data = json!({"pages_total": reading.pages_total, "pages": reading.pages, "warnings": reading.warnings});
    let next = reading.next.map(|cursor| {
        data["next"] = json!(cursor);
        let param = json!({"after":cursor});
        let _ = write!(text, "\n没读完。接着读：ppt_read 加参数 {param}");
        param
    });
    converted_note(&doc, &mut data, &mut text);
    Ok(Output {
        text,
        data,
        next,
        attachments: reading.attachments,
        ..Default::default()
    })
}
