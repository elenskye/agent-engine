use super::{
    tool_error,
    written::{Written, file_name, larger, refused},
};
use crate::{
    Error, Limits,
    edit::{ObjectEdits, change},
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
    let spec: ObjectEdits = serde_json::from_value(json!({"edits": args["edits"]}))
        .map_err(|_| ToolError::of("bad_args"))?;
    if larger(ctx.files, file, limits.file) {
        return Err(tool_error(Error::TooLarge));
    }
    let bytes = super::read_file(ctx, file)?;
    let images = |src: &str| {
        if larger(ctx.files, src, crate::edit::MAX_IMAGE as u64) {
            return Err("超过 20 MB，请先缩小".to_owned());
        }
        ctx.files
            .read(src)
            .map_err(|_| "读不了：确认路径对、文件还在、在允许读的范围里".into())
    };
    let made = change(&bytes, &spec, &images, *limits, ctx.cancel).map_err(refused)?;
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
        let _ = write!(
            text,
            "\n- 第 {} 页 [{}]：{} → {}",
            item.page,
            item.id.as_deref().unwrap_or_default(),
            item.before,
            item.after
        );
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
