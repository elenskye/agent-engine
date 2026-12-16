//! `word_comment` 的工具外壳：加、回复、标已解决、删批注；列批注归 `word_read`。

use std::fmt::Write as _;

use engine_core::call::{Ctx, Output, Quote, ToolError};
use serde_json::{Value, json};

use super::{edited_name, manifest_hint, open_docx, tool_error_in};

/// 改批注：加、回复、标已解决、删；列批注用 word_read
pub(super) fn word_comment(
    _: &(),
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    use crate::comments::{self, CommentOp, Stamp};
    const HINT: &str = "add 写 para、starts_with、text（可加 quote、occurrence）；reply 写 comment、text；resolve 写 comment（done: false 重新打开）；delete 写 comment。列批注用 word_read。";
    if args["ops"].is_null() {
        return Err(ToolError::new(
            "bad_args",
            "没给 ops：word_comment 只管改批注，列批注用 word_read".to_string(),
            HINT,
            true,
        ));
    }
    let raw = crate::op_fields::clean(&args["ops"], &crate::op_fields::COMMENT)
        .map_err(|why| ToolError::new("bad_args", why, HINT, true))?;
    let ops: Vec<CommentOp> = serde_json::from_value(raw)
        .map_err(|e| ToolError::new("bad_args", format!("ops 的写法不对（{e}）"), HINT, true))?;
    let author = args["author"].as_str().unwrap_or("Agent");
    comments::check(&ops, author).map_err(|why| ToolError::new("bad_args", why, HINT, true))?;
    let (doc, file) = open_docx(args, ctx, "改")?;
    let out = comments::apply_batch(&doc, &ops, &Stamp::now(author), ctx.cancel, true)
        .map_err(|e| tool_error_in("word_comment", e))?;
    ctx.cancel.check()?;
    if !out.rejected.is_empty() {
        let failed: Vec<_> = out
            .rejected
            .iter()
            .filter(|r| r.kind != "batch_not_applied")
            .cloned()
            .collect();
        let skipped: Vec<_> = out
            .rejected
            .iter()
            .filter(|r| r.kind == "batch_not_applied")
            .cloned()
            .collect();
        let first = failed.first().unwrap_or(&out.rejected[0]);
        let check_only = crate::preview::check_only(args);
        if !check_only {
            let mut text = String::from("有批注操作失败，整批未应用。请修正后从原文件重试整批。");
            for r in &failed {
                let _ = write!(text, "\n- 第 {} 处（{}）：{}", r.op + 1, r.what, r.why);
            }
            if !skipped.is_empty() {
                let _ = write!(text, "\n另有 {} 项本可执行，随整批取消。", skipped.len());
            }
            let kind = first.kind;
            let hint = manifest_hint("word_comment", kind).unwrap_or_default();
            return Err(ToolError::new(kind, text, hint, kind != "not_editable"));
        }
        let mut text = String::from("有批注操作失败，整批未应用。请修正后从原文件重试整批。");
        let shown = failed.len().min(30);
        for r in failed.iter().take(shown) {
            let _ = write!(text, "\n- 第 {} 处（{}）：{}", r.op + 1, r.what, r.why);
        }
        if failed.len() > shown {
            let _ = write!(
                text,
                "\n其余 {} 项失败原因见 data.rejected。",
                failed.len() - shown
            );
        }
        if !skipped.is_empty() {
            let _ = write!(text, "\n另有 {} 项本可执行，随整批取消。", skipped.len());
        }
        let mut out = out;
        out.rejected = failed.into_iter().chain(skipped).collect();
        let mut data = serde_json::to_value(&out).map_err(|_| ToolError::of("internal"))?;
        data["check_only"] = json!(true);
        return Ok(Output {
            text,
            data,
            ..Output::default()
        });
    }
    let (name, mime) = edited_name(args["name"].as_str(), &file);
    let count = |what: &str| out.changed.iter().filter(|c| c.what == what).count();
    let summary: Vec<String> = [
        ("add", "加了"),
        ("reply", "回复"),
        ("resolve", "标已解决或重新打开"),
        ("delete", "删了"),
    ]
    .iter()
    .filter(|(k, _)| count(k) > 0)
    .map(|(k, zh)| format!("{zh} {} 处", count(k)))
    .collect();
    let mut text = format!("改好了「{name}」：{}。", summary.join("、"));
    for c in out.changed.iter().take(40) {
        let _ = write!(text, "\n- 第 {} 处：{}", c.op + 1, c.label);
    }
    if out.changed.len() > 40 {
        let _ = write!(text, "\n……还有 {} 处", out.changed.len() - 40);
    }
    for w in &out.warnings {
        let _ = write!(text, "\n提醒：{w}");
    }
    text.push_str("\n核对过了：正文的字一字不差，批注读回来和上面一样，几个批注部件之间对得上，别的部件原样。新文件在附件里，存到哪由用户定。");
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
        crate::origin::comments(&ops),
        ctx.cancel,
    )
}
