use super::{DATA_NOTE, converted_note, fence, load, scope, tool_error};
use crate::Limits;
use engine_core::{
    call::{Ctx, Output, Quote, ToolError},
    find::{Match, Query},
};
use serde_json::Value;
use std::fmt::Write;

pub(super) fn run(
    limits: &Limits,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let query: Query =
        serde_json::from_value(args.clone()).map_err(|_| ToolError::of("bad_args"))?;
    if query.text.trim().is_empty() {
        return Err(ToolError::of("bad_args"));
    }
    let doc = load(limits, args, ctx)?;
    let found = doc.find(&query, &scope(args, ctx)?).map_err(tool_error)?;
    let mut text = match (found.total, found.hits.first().map(|h| h.how)) {
        (0, _) if !doc.deck().warnings.is_empty() => "已读出的内容没有找到。".to_string(),
        (0, _) => "没有找到。换个说法、少几个词，或去掉范围再试。".to_string(),
        (total, Some(Match::Words)) => format!("整句没有找到，按词找到 {total} 处："),
        (total, _) => format!("找到 {total} 处："),
    };
    if !found.hits.is_empty() {
        let _ = write!(text, "\n{DATA_NOTE}\n<file-text>");
        let flat = |s: &str| fence(&crate::read::render::flat(s));
        for hit in &found.hits {
            let _ = write!(
                text,
                "\n- {}：{}**{}**{}",
                flat(&hit.location.label),
                flat(&hit.before),
                flat(&hit.matched),
                flat(&hit.after)
            );
        }
        text.push_str("\n</file-text>");
    }
    if found.truncated {
        let _ = write!(
            text,
            "\n一共 {} 处，只列了前 {} 处。",
            found.total,
            found.hits.len()
        );
    }
    let mut data = serde_json::to_value(found).map_err(|_| ToolError::of("internal"))?;
    let warnings = &doc.deck().warnings;
    if !warnings.is_empty() {
        text.push_str("\n文稿有读取警告，查找结果可能不完整。");
        let listed: Vec<_> = warnings
            .iter()
            .take(30)
            .map(|w| crate::find::clip(w, 200))
            .collect();
        for warning in &listed {
            let _ = write!(text, "\n- {}", fence(warning));
        }
        if warnings.len() > listed.len() {
            let _ = write!(
                text,
                "\n另有 {} 条读取警告。",
                warnings.len() - listed.len()
            );
            data["warnings_total"] = serde_json::json!(warnings.len());
        }
        data["warnings"] = serde_json::json!(listed);
    }
    converted_note(&doc, &mut data, &mut text);
    Ok(Output {
        text,
        data,
        ..Default::default()
    })
}
