//! `word_fill`（1.2.0 第 12 期，`decisions/0022`）的工具外壳：读参数、调 `fill::apply`、写报告。
//! 填本身在 `fill`。

use std::fmt::Write as _;

use engine_core::call::{Ctx, Output, Quote, ToolError};
use serde_json::{Value, json};

use crate::fill::{self, FillArgs, Hit};
use crate::tools::{edited_name, open_docx, tool_error_in};

const HINT: &str = "填占位和内容控件给 values（key → 值，区块给数组或布尔）；照模板第 N 段写一串行给 lines（每行 like、text，可加 replace）。两种一次给一种。";

fn keys(list: &[Hit], max: usize) -> String {
    let mut out: Vec<String> = list
        .iter()
        .take(max)
        .map(|h| {
            if h.count > 1 {
                format!("{} ×{}", h.key, h.count)
            } else {
                h.key.clone()
            }
        })
        .collect();
    if list.len() > max {
        out.push(format!("……共 {} 个", list.len()));
    }
    out.join("、")
}

pub(crate) fn word_fill(
    _: &(),
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let fa: FillArgs = serde_json::from_value(args.clone())
        .map_err(|e| ToolError::new("bad_args", format!("参数的写法不对（{e}）"), HINT, true))?;
    if fa.values.is_none() && fa.lines.is_none() {
        return Err(ToolError::new(
            "bad_args",
            "没给 values 也没给 lines：word_fill 只管填模板，看模板用 word_read".to_string(),
            HINT,
            true,
        ));
    }
    let (doc, file) = open_docx(args, ctx, "填")?;
    let out = fill::apply(&doc, &fa, ctx.cancel).map_err(|e| tool_error_in("word_fill", e))?;
    ctx.cancel.check()?;
    let (name, mime) = edited_name(args["name"].as_str(), &file);
    let mut text = format!("写好了「{name}」：");
    if out.mode == "lines" {
        let span = out.replaced.expect("照段落写都有范围");
        let n = span.to - span.from + 1;
        let _ = write!(
            text,
            "照模板的段写了 {} 行，换掉了正文第 {}–{} 段（{n} 段）。",
            out.lines.unwrap_or(0),
            span.from,
            span.to
        );
    } else {
        let _ = write!(text, "填了 {} 处", out.filled_count());
        if !out.filled.is_empty() {
            let _ = write!(text, "（{}）", keys(&out.filled, 20));
        }
        if !out.blocks.is_empty() {
            let shown: Vec<String> = out
                .blocks
                .iter()
                .take(20)
                .map(|b| {
                    let name = if b.inverted {
                        format!("^{}", b.key)
                    } else {
                        b.key.clone()
                    };
                    match (b.copies, b.times) {
                        (0, _) => format!("{name} 去掉"),
                        (c, t) if c == t => format!("{name} 出 {c} 份"),
                        (c, _) => format!("{name} 重复成 {c} 份"),
                    }
                })
                .collect();
            let _ = write!(text, "，区块 {} 个：{}", out.blocks.len(), shown.join("、"));
        }
        text.push('。');
        if !out.unfilled.is_empty() {
            let _ = write!(
                text,
                "\n没填的（没给值，原样留着）：{}。",
                keys(&out.unfilled, 30)
            );
        }
        if !out.blanked.is_empty() {
            let _ = write!(text, "\n没给值、填成空的：{}。", out.blanked.join("、"));
        }
        if !out.unused.is_empty() {
            let _ = write!(
                text,
                "\n给了没用上的 key：{}（模板里没有这个名字的占位、区块或内容控件）。",
                out.unused.join("、")
            );
        }
    }
    if !out.rejected.is_empty() {
        let _ = write!(text, "\n没做的 {} 处（别的照做了）：", out.rejected.len());
        for r in out.rejected.iter().take(30) {
            let _ = write!(text, "\n- {}：{}", r.key, r.why);
        }
    }
    for w in &out.warnings {
        let _ = write!(text, "\n提醒：{w}");
    }
    if let Some(note) = crate::patch::shift_note(&out.shifts) {
        let _ = write!(text, "\n{note}");
    }
    if let Some(s) = crate::fields::report(&out.fields) {
        text.push_str(&s);
    }
    if out.mode == "lines" {
        text.push_str("\n核对过了：范围外的段一字不差，新写的段照样板的段落样式，分节属性留着，别的部件原样。新文件在附件里，存到哪由用户定。");
    } else {
        text.push_str("\n核对过了：填过的地方没剩下 {{…}}，每个值读得回来，模板以外的段一字不差，别的部件原样。新文件在附件里，存到哪由用户定。");
    }
    let mut data = serde_json::to_value(&out).map_err(|_| ToolError::of("internal"))?;
    data["name"] = json!(name);
    data["filled_count"] = json!(out.filled_count());
    let check_only = crate::preview::check_only(args);
    crate::preview::deliver(
        Some(&doc),
        out.bytes,
        name,
        mime,
        check_only,
        text,
        data,
        crate::origin::whole("fill"),
        ctx.cancel,
    )
}
