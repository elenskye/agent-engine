//! `word_note`（1.2.0 第 12 期，`decisions/0023`）的工具外壳：读参数、调 `notes::apply`、写报告。
//! 列脚注、尾注归 `word_read`。

use std::fmt::Write as _;

use engine_core::call::{Ctx, Output, Quote, ToolError};
use serde_json::{Value, json};

use crate::notes::{self, NoteOp};
use crate::tools::{edited_name, manifest_hint, open_docx, tool_error_in};

const HINT: &str = "每处写 op：add 写 para、starts_with、text（可加 after 或 before、occurrence、in）；edit 写 note、text（可加 was、in）；delete 写 note（可加 was、in）。note 是 word_read 的「脚注 N」的 N，in 是 footnote（默认）或 endnote（和 word_edit 一样）。";

pub(crate) fn word_note(
    _: &(),
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    if args["ops"].is_null() {
        return Err(ToolError::new(
            "bad_args",
            "没给 ops：word_note 只管加、改、删脚注和尾注，看脚注用 word_read".to_string(),
            HINT,
            true,
        ));
    }
    let raw = crate::op_fields::clean(&args["ops"], &crate::op_fields::NOTE)
        .map_err(|why| ToolError::new("bad_args", why, HINT, true))?;
    let ops: Vec<NoteOp> = serde_json::from_value(raw).map_err(|e| {
        ToolError::new(
            "bad_args",
            format!("ops 的写法不对（{}）", crate::error::json_why(&e)),
            HINT,
            true,
        )
    })?;
    notes::check(&ops).map_err(|why| ToolError::new("bad_args", why, HINT, true))?;
    let (doc, file) = open_docx(args, ctx, "改")?;
    let out = notes::apply(&doc, &ops, ctx.cancel).map_err(|e| tool_error_in("word_note", e))?;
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
        let hint = manifest_hint("word_note", kind).unwrap_or_default();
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
    let _ = write!(
        text,
        "\n改完一共 {} 条脚注、{} 条尾注。",
        out.totals.footnotes, out.totals.endnotes
    );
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
    text.push_str("\n核对过了：正文每段的字除了脚注标记一字不差，脚注条数正好增减，新加、改的脚注读回来字对，引用和脚注一一对应，别的部件原样。新文件在附件里，存到哪由用户定。");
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
        crate::origin::notes(&ops),
        ctx.cancel,
    )
}
