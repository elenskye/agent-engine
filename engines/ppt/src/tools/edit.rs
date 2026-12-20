use super::{
    tool_error,
    written::{Written, file_name, larger, refused},
};
use crate::{
    Error, Limits,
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
    if larger(ctx.files, file, limits.file) {
        return Err(tool_error(Error::TooLarge));
    }
    let bytes = super::read_file(ctx, file)?;
    let made = edit(&bytes, &spec, *limits, ctx.cancel).map_err(refused)?;
    ctx.cancel.check()?;

    let given = args["name"].as_str().filter(|n| !n.trim().is_empty());
    let name = file_name(given.unwrap_or(file));
    let check_only = args["check_only"].as_bool().unwrap_or(false);
    let total = made.pages_total;
    let count = made.items.len();
    let mut text = if check_only {
        format!("预览「{name}」：{total} 页，改 {count} 处，核对过了，没有交文件。")
    } else {
        format!(
            "改好了「{name}」：{total} 页，改了 {count} 处，没点到的地方核对过没有变。文件在附件里，存到哪由用户定。"
        )
    };
    for item in &made.items {
        let _ = write!(text, "\n- {}", line(item));
    }
    if made.items.iter().any(|item| !item.says.is_empty()) {
        let _ = write!(text, "\n现在一共 {total} 页。");
        if made.renumbered {
            text.push_str("上面没写新页码的，是改之前的页码；体检里的是改完以后的。");
        }
    }
    Ok(Written {
        name,
        check_only,
        bytes: made.bytes,
        pages_total: total,
        items: json!(made.items),
        checks: made.checks,
        warnings: made.warnings,
    }
    .output(text))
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
