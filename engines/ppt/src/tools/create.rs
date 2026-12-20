use super::{
    tool_error,
    written::{Written, file_name, larger, refused},
};
use crate::{
    Error, Limits,
    edit::{Spec, create},
};
use engine_core::call::{Ctx, Output, Quote, ToolError};
use serde_json::{Value, json};
use std::{borrow::Cow, fmt::Write};

pub(super) fn run(
    limits: &Limits,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let name = file_name(args["name"].as_str().unwrap_or_default());
    let spec: Spec = serde_json::from_value(json!({"name": name, "pages": args["pages"]}))
        .map_err(|_| ToolError::of("bad_args"))?;
    let template = match args["template"].as_str().filter(|t| !t.trim().is_empty()) {
        Some(path) if larger(ctx.files, path, limits.file) => {
            return Err(tool_error(Error::TooLarge));
        }
        Some(path) => Cow::Owned(super::read_file(ctx, path)?),
        None => Cow::Borrowed(crate::template::builtin()),
    };
    let images = |src: &str| {
        if larger(ctx.files, src, crate::edit::MAX_IMAGE as u64) {
            return Err("超过 20 MB，请先缩小".to_owned());
        }
        ctx.files
            .read(src)
            .map_err(|_| "读不了：确认路径对、文件还在、在允许读的范围里".into())
    };
    let made = create(&template, &spec, &images, *limits, ctx.cancel).map_err(|e| {
        let mut e = refused(e);
        if ["not_pptx", "locked", "unsupported"].contains(&e.kind.as_str()) {
            e.hint = "请用户把模板另存成普通的 .pptx，或者不写 template 用自带的。".into();
        }
        e
    })?;
    ctx.cancel.check()?;

    let check_only = args["check_only"].as_bool().unwrap_or(false);
    let total = spec.pages.len();
    let mut text = if check_only {
        format!("预览「{name}」：{total} 页，核对过了，没有交文件。")
    } else {
        format!("写好了「{name}」：{total} 页，读回来核对过了。文件在附件里，存到哪由用户定。")
    };
    for (i, page) in spec.pages.iter().enumerate() {
        let mut parts: Vec<String> = made
            .items
            .iter()
            .filter(|item| item.index == i)
            .map(|item| format!("{}（{}）", item.name, item.after))
            .collect();
        if page.notes.as_ref().is_some_and(|n| !n.trim().is_empty()) {
            parts.push("备注".into());
        }
        if parts.is_empty() {
            parts.push("没放东西".into());
        }
        let _ = write!(
            text,
            "\n- 第 {} 页，{}：{}",
            i + 1,
            page.layout.trim(),
            parts.join("；")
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
