use super::written::{edited, refused};
use crate::{
    Limits,
    edit::{EditItem, EditSpec, edit},
};
use engine_core::call::{Ctx, Output, Quote, ToolError};
use serde_json::{Value, json};
use std::fmt::Write;

pub(super) fn run(
    limits: &Limits,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let file = args["file"].as_str().unwrap_or_default();
    let spec: EditSpec = serde_json::from_value(json!({"edits": args["edits"]}))
        .map_err(|_| ToolError::of("bad_args"))?;
    let bytes = super::read_file(limits, ctx, file)?;
    let made = edit(&bytes, &spec, *limits, ctx.cancel).map_err(refused)?;
    ctx.cancel.check()?;
    Ok(edited(args, made, line))
}

fn line(item: &EditItem) -> String {
    if !item.says.is_empty() {
        return item.says.clone();
    }
    let mut at = format!("第 {} 页", item.page);
    match &item.id {
        Some(id) => {
            let _ = write!(at, " [{id}]");
        }
        None => at.push_str("备注"),
    }
    if let Some(cell) = &item.cell {
        let _ = write!(at, " {cell}");
    }
    match (item.before.as_str(), item.after.as_str()) {
        (a, b) if a == b => format!("{at}：和原来一样，没有动"),
        ("", b) => format!("{at}：写上「{b}」"),
        (a, "") => format!("{at}：清掉了「{a}」"),
        (a, b) => format!("{at}：「{a}」→「{b}」"),
    }
}
