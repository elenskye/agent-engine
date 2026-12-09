//! `word_table`（1.2.0 第 11 期，`decisions/0020`）的工具外壳：读参数、调 `table_edit::apply`、写报告。
//! 改表格本身在 `table_edit`，表题在 `caption`。

use std::fmt::Write as _;

use engine_core::call::{Ctx, Output, Quote, ToolError};
use serde_json::{Value, json};

use crate::table_edit::{self, TableOp};
use crate::tools::{edited_name, manifest_hint, open_docx, tool_error_in};

const HINT: &str = "每处写 op 和 table（word_outline 或 word_read 的「表格 N」；用户说的「表 2」是题注号，先在 word_outline 里对上），可加 was（表题或第一行某一格的开头）：insert_rows 写 after_row、rows；delete_rows 写 which；insert_columns 写 after_col（可加 texts、width_cm）；delete_columns 写 which；set_cells 写 cells（row、col、text，可加 was）；delete 必写 was。新表格 create 写 para、starts_with、head 或 rows（可加 look、caption、caption_style、widths_cm）。";

pub(crate) fn word_table(
    _: &(),
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    if args["ops"].is_null() {
        return Err(ToolError::new(
            "bad_args",
            "没给 ops：word_table 只管改表格，看表格用 word_read".to_string(),
            HINT,
            true,
        ));
    }
    let raw = crate::op_fields::clean(&args["ops"], &crate::op_fields::TABLE)
        .map_err(|why| ToolError::new("bad_args", why, HINT, true))?;
    let ops: Vec<TableOp> = serde_json::from_value(raw)
        .map_err(|e| ToolError::new("bad_args", format!("ops 的写法不对（{e}）"), HINT, true))?;
    table_edit::check(&ops).map_err(|why| ToolError::new("bad_args", why, HINT, true))?;
    let (doc, file) = open_docx(args, ctx, "改")?;
    let out =
        table_edit::apply(&doc, &ops, ctx.cancel).map_err(|e| tool_error_in("word_table", e))?;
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
        let hint = manifest_hint("word_table", kind).unwrap_or_default();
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
    let labels: Vec<&str> = out.changed.iter().map(|c| c.label.as_str()).collect();
    let mut text = if labels.len() <= 3 {
        format!("改好了「{name}」：{}。", labels.join("；"))
    } else {
        let mut t = format!("改好了「{name}」：{} 处。", labels.len());
        for c in out.changed.iter().take(40) {
            let _ = write!(t, "\n- 第 {} 处：{}", c.op + 1, c.label);
        }
        if out.changed.len() > 40 {
            let _ = write!(t, "\n……还有 {} 处", out.changed.len() - 40);
        }
        t
    };
    if !out.tables.is_empty() {
        let shapes: Vec<String> = out
            .tables
            .iter()
            .map(|s| match s.was {
                Some(w) if w != s.table => {
                    format!("表格 {}（原表格 {w}）{} 行 {} 列", s.table, s.rows, s.cols)
                }
                _ => format!("表格 {} {} 行 {} 列", s.table, s.rows, s.cols),
            })
            .collect();
        let _ = write!(text, "\n改完：{}。", shapes.join("，"));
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
    text.push_str("\n核对过了：表格外的段一字不差，动过的表格逐格读回来和上面一样、每行的格数和列宽表对得上，别的部件原样。表格编号按新文件重新 word_read。新文件在附件里，存到哪由用户定。");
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
        crate::origin::tables(&ops),
        ctx.cancel,
    )
}
