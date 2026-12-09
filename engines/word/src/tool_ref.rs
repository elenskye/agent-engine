//! `word_ref`（1.2.0 第 12 期，`decisions/0025`）的工具外壳：读参数、调 `refs::apply`、写报告。
//! 列题注、书签、交叉引用、超链接归 `word_outline`。

use std::fmt::Write as _;

use engine_core::call::{Ctx, Output, Quote, ToolError};
use serde_json::{Value, json};

use crate::refs::{self, RefOp};
use crate::tools::{edited_name, manifest_hint, open_docx, tool_error_in};

const HINT: &str = "每处写 op：add_caption 写 table 或 image、title（可加 label、position、caption_style）；delete_caption 写 para、starts_with；add_bookmark 写 para、starts_with、bookmark（可加 quote）；delete_bookmark 写 bookmark；add_cross_ref 写 para、starts_with、to（caption、bookmark、note 选一个），可加 after 或 before、show；add_link 写 para、starts_with、quote、url 或 bookmark；edit_link 写 link 和要改的 url、bookmark、text（新字）、tooltip；delete_link 写 link（word_outline 的「超链接 N」的 N）。";

pub(crate) fn word_ref(
    _: &(),
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    if args["ops"].is_null() {
        return Err(ToolError::new(
            "bad_args",
            "没给 ops：word_ref 只管加删题注、书签、交叉引用、超链接，看有哪些用 word_outline"
                .to_string(),
            HINT,
            true,
        ));
    }
    let raw = crate::op_fields::clean(&args["ops"], &crate::op_fields::REF)
        .map_err(|why| ToolError::new("bad_args", why, HINT, true))?;
    let ops: Vec<RefOp> = serde_json::from_value(raw).map_err(|e| {
        ToolError::new(
            "bad_args",
            format!("ops 的写法不对（{}）", crate::error::json_why(&e)),
            HINT,
            true,
        )
    })?;
    refs::check(&ops).map_err(|why| ToolError::new("bad_args", why, HINT, true))?;
    let (doc, file) = open_docx(args, ctx, "改")?;
    let out = refs::apply(&doc, &ops, ctx.cancel).map_err(|e| tool_error_in("word_ref", e))?;
    ctx.cancel.check()?;

    let mut rejected_lines = String::new();
    for r in out.rejected.iter().take(30) {
        let _ = write!(
            rejected_lines,
            "\n- 第 {} 处（{}）：{}",
            r.op + 1,
            r.what,
            r.why
        );
    }
    if out.rejected.len() > 30 {
        let _ = write!(rejected_lines, "\n……还有 {} 处", out.rejected.len() - 30);
    }
    if out.changed.is_empty() {
        let kind = out.rejected.first().map_or("bad_range", |r| r.kind);
        let hint = manifest_hint("word_ref", kind).unwrap_or_default();
        return Err(ToolError::new(
            kind,
            format!(
                "一处都没做，没有交出新文件。没做的 {} 处：{rejected_lines}",
                out.rejected.len()
            ),
            hint,
            kind != "not_editable",
        ));
    }
    let (name, mime) = edited_name(args["name"].as_str(), &file);
    let mut text = format!("改好了「{name}」：");
    if out.changed.len() == 1 {
        let _ = write!(text, "{}。", out.changed[0].label);
    } else {
        for c in out.changed.iter().take(40) {
            let _ = write!(text, "\n- 第 {} 处：{}", c.op + 1, c.label);
        }
        if out.changed.len() > 40 {
            let _ = write!(text, "\n……还有 {} 处", out.changed.len() - 40);
        }
    }
    if !out.rejected.is_empty() {
        let _ = write!(
            text,
            "\n没做的 {} 处（别的照做了）：{rejected_lines}",
            out.rejected.len()
        );
    }
    for w in &out.warnings {
        let _ = write!(text, "\n提醒：{w}");
    }
    if let Some(note) = crate::patch::shift_note(&out.shifts) {
        let _ = write!(text, "\n{note}");
    }
    text.push_str("\n核对过了：去掉域以后每段的字除了说好的一字不差，书签成对不重，新引用指着在的书签、显示的和指着的对得上，超链接的目标在，别的部件原样。新文件在附件里，存到哪由用户定。");
    if let Some(s) = crate::fields::report(&out.fields) {
        text.push_str(&s);
    }
    let mut data = serde_json::to_value(&out).map_err(|_| ToolError::of("internal"))?;
    data["name"] = json!(name);
    let check_only = crate::preview::check_only(args);
    crate::preview::deliver(
        Some(&doc),
        out.bytes,
        name,
        mime,
        check_only,
        text,
        data,
        crate::origin::refs(&ops),
        ctx.cancel,
    )
}
