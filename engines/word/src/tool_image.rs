//! `word_image`（1.2.0 第 11 期，`decisions/0021`）的工具外壳：读参数和图片文件、调 `images::apply`、写报告。
//! 列出图片归 `word_outline`（`images`）。

use std::collections::BTreeMap;
use std::fmt::Write as _;

use engine_core::call::{Ctx, Output, Quote, ToolError};
use serde_json::{Value, json};

use crate::images::{self, ImageOp, OpKind};
use crate::tools::{edited_name, manifest_hint, open_docx, tool_error_in};

const HINT: &str = "replace 写 image、src（可加 was、fit、width_cm、alt）；insert 写 para、starts_with、src（可加 width_cm、alt、caption、caption_style）；delete 写 image（可加 was；with_caption: false 不删图题）。image 是 word_outline 列的「图片 N」的 N（用户说的「图 3」是题注号，先在 word_outline 里对上），was 是图题开头几个字。";

pub(crate) fn word_image(
    _: &(),
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    if args["ops"].is_null() {
        return Err(ToolError::new(
            "bad_args",
            "没给 ops：word_image 只管换、插、删图片，列出图片用 word_outline".to_string(),
            HINT,
            true,
        ));
    }
    let raw = crate::op_fields::clean(&args["ops"], &crate::op_fields::IMAGE)
        .map_err(|why| ToolError::new("bad_args", why, HINT, true))?;
    let ops: Vec<ImageOp> = serde_json::from_value(raw).map_err(|e| {
        ToolError::new(
            "bad_args",
            format!("ops 的写法不对（{}）", crate::error::json_why(&e)),
            HINT,
            true,
        )
    })?;
    images::edit::check(&ops).map_err(|why| ToolError::new("bad_args", why, HINT, true))?;
    let (doc, file) = open_docx(args, ctx, "改")?;
    // 新图：经 App 读（和别的文件一样只读 App 允许的）
    let mut media: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for src in ops.iter().filter_map(|o| o.src.as_deref()) {
        if media.contains_key(src) {
            continue;
        }
        let bytes = ctx.files.read(src).map_err(|_| {
            ToolError::new(
                "file",
                format!("读不了图片「{}」", crate::tools::file_label(src)),
                "确认图片的路径对、文件还在、App 允许读它。",
                false,
            )
        })?;
        ctx.cancel.check()?;
        media.insert(src.to_string(), bytes);
    }
    let out = images::apply_cancellable(&doc, &ops, &media, ctx.cancel)
        .map_err(|e| tool_error_in("word_image", e))?;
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
        let hint = manifest_hint("word_image", kind).unwrap_or_default();
        return Err(ToolError::new(
            kind,
            format!(
                "一处都没做，没有交出新文件。没做的 {} 处：{rejected_lines}",
                out.rejected.len()
            ),
            hint,
            !matches!(kind, "not_editable" | "bad_image"),
        ));
    }
    let (name, mime) = edited_name(args["name"].as_str(), &file);
    let mut text = format!("改好了「{name}」：");
    let lines: Vec<&str> = out.changed.iter().map(|c| c.label.as_str()).collect();
    if lines.len() == 1 {
        let _ = write!(text, "{}。", lines[0]);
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
    let moved = out.changed.iter().any(|c| c.what != OpKind::Replace.name());
    if moved {
        text.push_str("\n提醒：图片编号变了（word_outline 重新列）。");
    }
    if let Some(s) = crate::patch::shift_note(&out.shifts) {
        let _ = write!(text, "\n提醒：{s}");
    }
    for w in &out.warnings {
        let _ = write!(text, "\n提醒：{w}");
    }
    text.push_str("\n核对过了：图片以外的段一字不差，换的、插的图读回来大小和文件都对，删的没了，关系和内容类型齐全，别的部件原样。新文件在附件里，存到哪由用户定。");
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
        crate::origin::images(&ops),
        ctx.cancel,
    )
}
