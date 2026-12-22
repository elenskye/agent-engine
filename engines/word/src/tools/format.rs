//! `word_format`、`word_count`、`word_style` 的工具外壳：读规范和计划、调 `format` / `checks` / `style`、写报告。

use std::fmt::Write as _;

use engine_core::call::{Ctx, Output, Quote, ToolError};
use serde_json::{Value, json};

use super::{edited_name, file_label, open_docx, tool_error};
use crate::Error;

/// 规范、计划、样式这些 JSON 参数读不进来：报 `bad_spec`，说清哪个参数、出错原文，建议指向这个工具的长说明
fn bad_json(which: &str, tool: &str, e: serde_json::Error) -> ToolError {
    ToolError::new(
        "bad_spec",
        format!("{which}写得不对（{}）", crate::spec::explain(&e)),
        format!("照出错的字段改了再试；字段表见 engine describe {tool}。"),
        true,
    )
}

pub(super) fn word_format(
    _: &(),
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let spec: crate::spec::Spec = serde_json::from_value(args["spec"].clone())
        .map_err(|e| bad_json("规范（spec）", "word_format", e))?;
    let mut plan: crate::plan::Plan = match args.get("plan") {
        Some(v) if !v.is_null() => serde_json::from_value(v.clone())
            .map_err(|e| bad_json("计划（plan）", "word_format", e))?,
        _ => crate::plan::Plan::default(),
    };
    plan.compile().map_err(tool_error)?;
    let (doc, file) = open_docx(args, ctx, "排")?;
    let mut out =
        crate::format::run_cancellable(&doc, &spec, &plan, ctx.cancel).map_err(tool_error)?;
    ctx.cancel.check()?;
    let Some(bytes) = out.bytes.take() else {
        let list: Vec<String> = out
            .problems
            .iter()
            .take(10)
            .map(|p| format!("- {}：{}（{}）", p.part, p.kind, p.detail))
            .collect();
        return Err(ToolError::new(
            "verify_failed",
            format!(
                "排出的文件核对不过，没有交出文件。保真问题 {} 处：\n{}",
                out.problems.len(),
                list.join("\n")
            ),
            Error::VerifyFailed(String::new()).hint(),
            false,
        ));
    };
    let (name, mime) = edited_name(args["name"].as_str(), &file);
    let mut text = out.markdown.trim_end().to_string();
    let _ = write!(
        text,
        "\n\n---\n\n排好的「{name}」在附件里，存到哪由用户定；原文件没动。目录、页码引用这些域显示的页码是旧的，用 word_update 借 Word 更新（没装 Word 时在 Word 里全选后按 F9）{}。",
        if spec.update_fields_on_open {
            "，这份规范打开了 update_fields_on_open，Word 打开时会自己更新"
        } else {
            ""
        }
    );
    let data = json!({
        "name": name,
        "report": serde_json::to_value(&out.report).map_err(|_| ToolError::of("internal"))?,
        "checks": serde_json::to_value(&out.checks).map_err(|_| ToolError::of("internal"))?,
        "failed": out.failed(),
    });
    let check_only = crate::preview::check_only(args);
    crate::preview::deliver(
        Some(&doc),
        bytes,
        name,
        mime,
        check_only,
        text,
        data,
        crate::origin::whole("format"),
        ctx.cancel,
    )
}

pub(super) fn word_count(
    _: &(),
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    use crate::checks::{self, Kind, Method};
    let items: Vec<(Kind, Option<f64>, Option<f64>, Method)> = match args["items"].as_array() {
        Some(list) if !list.is_empty() => list
            .iter()
            .map(|i| {
                let kind: Kind = serde_json::from_value(i["kind"].clone()).map_err(|_| {
                    ToolError::new(
                        "bad_args",
                        format!("不认得的检查项：{}", i["kind"]),
                        "kind 只能是 abstract_zh_chars、keywords_count、references_count、caption_by_chapter、word_count。",
                        true,
                    )
                })?;
                // 摘要字数的数法：不写是 pith，别的项写了也不看
                let method = match i.get("method").filter(|m| !m.is_null()) {
                    None => Method::Pith,
                    Some(m) => serde_json::from_value(m.clone()).map_err(|_| {
                        ToolError::new(
                            "bad_args",
                            format!("不认得的数法：{m}"),
                            "method 只能是 pith（默认）或 word（照 Word「字数统计」的算法）。",
                            true,
                        )
                    })?,
                };
                Ok((kind, i["min"].as_f64(), i["max"].as_f64(), method))
            })
            .collect::<Result<_, ToolError>>()?,
        _ => [
            Kind::AbstractZhChars,
            Kind::KeywordsCount,
            Kind::ReferencesCount,
            Kind::CaptionByChapter,
            Kind::WordCount,
        ]
        .into_iter()
        .map(|k| (k, None, None, Method::Pith))
        .collect(),
    };
    let (doc, file) = open_docx(args, ctx, "检查")?;
    let o = doc.outline().map_err(tool_error)?;
    let mut text = format!("检查了「{}」（只数、不改）：", file_label(&file));
    let mut list = Vec::new();
    for (kind, min, max, method) in items {
        ctx.cancel.check()?;
        let out =
            checks::run_with(doc.package(), &o, kind, min, max, method).map_err(tool_error)?;
        // 数个数的几项没给范围时只报数，不打勾（图表按章编号不要范围）
        let judged = kind == Kind::CaptionByChapter || min.is_some() || max.is_some();
        let mark = match out.ok {
            Some(true) if judged => " ✓",
            Some(false) => " ✗",
            _ => "",
        };
        let _ = write!(
            text,
            "\n- {}：{}{mark}（{}）",
            kind.label(),
            out.value,
            out.detail.replace("规范没给出范围", "没给范围")
        );
        let mut v = serde_json::to_value(&out).map_err(|_| ToolError::of("internal"))?;
        v["label"] = json!(kind.label());
        list.push(v);
    }
    if list.iter().any(|v| v["ok"].is_null()) {
        text.push_str("\n没找到的项请用户自己看，或用 word_find 找到位置再告诉用户；不要自己估。");
    }
    Ok(Output {
        text,
        data: json!({ "items": list }),
        ..Output::default()
    })
}

pub(super) fn word_style(
    _: &(),
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    use crate::style::{self, PageSet, StyleSet};
    let styles: Vec<StyleSet> = match args.get("styles") {
        Some(v) if !v.is_null() => serde_json::from_value(v.clone())
            .map_err(|e| bad_json("样式（styles）", "word_style", e))?,
        _ => Vec::new(),
    };
    let page: Option<PageSet> = match args.get("page") {
        Some(v) if !v.is_null() => Some(
            serde_json::from_value(v.clone())
                .map_err(|e| bad_json("页面（page）", "word_style", e))?,
        ),
        _ => None,
    };
    let (doc, file) = open_docx(args, ctx, "改")?;
    let out =
        style::apply_cancellable(&doc, &styles, page.as_ref(), ctx.cancel).map_err(tool_error)?;
    ctx.cancel.check()?;
    let (name, mime) = edited_name(args["name"].as_str(), &file);
    let mut text = format!("改好了「{name}」：");
    if out.parts.is_empty() {
        text.push_str("样式和页面本来就是这样，文件没有变化。");
    }
    let (made, kept): (Vec<_>, Vec<_>) = out.styles.iter().partition(|s| s.created);
    if !kept.is_empty() {
        let list: Vec<String> = kept
            .iter()
            .map(|s| {
                if s.asked.eq_ignore_ascii_case(&s.name) {
                    format!("{}（{} 段在用）", s.name, s.paragraphs)
                } else {
                    format!(
                        "{}（文档里叫 {}，{} 段在用）",
                        s.asked, s.name, s.paragraphs
                    )
                }
            })
            .collect();
        let _ = write!(text, "改了样式 {}。", list.join("、"));
    }
    if !made.is_empty() {
        let list: Vec<String> = made
            .iter()
            .map(|s| format!("{}（{}）", s.asked, s.name))
            .collect();
        let _ = write!(
            text,
            "文档里原来没有、这次新建了 {}（还没有段落用它们）。",
            list.join("、")
        );
    }
    if out.runs_cleaned + out.paragraphs_cleaned > 0 {
        let _ = write!(
            text,
            "用这些样式的段落里和样式冲突的直接格式清掉了（run {} 处、段落 {} 处），加粗斜体这类有含义的没动。",
            out.runs_cleaned, out.paragraphs_cleaned
        );
    }
    if out.sections > 0 {
        let _ = write!(text, "页面改了 {} 节。", out.sections);
    }
    for w in &out.warnings {
        let _ = write!(text, "\n注意：{w}");
    }
    let _ = write!(
        text,
        "\n核对过了：文字一字不差，样式和页面 {} 项都生效。新文件在附件里，存到哪由用户定；原文件没动。",
        out.checks.len()
    );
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
        crate::origin::whole("style"),
        ctx.cancel,
    )
}
