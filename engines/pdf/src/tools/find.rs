use std::collections::BTreeSet;
use std::fmt::Write;

use engine_core::find::{Match, Query, Source, one_line};
use serde_json::{Value, json};

use crate::mathpix;

use super::{Ctx, Output, Quote, ToolError, decode, languages, open_main, report};

pub(super) fn find(
    _: &mathpix::Options,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let doc = open_main(args, ctx)?;
    let query: Query = decode(args, "请提供要查找的词或语句。")?;
    let total = doc.page_count();
    let selected = crate::pages::parse(args["pages"].as_str(), total, total as usize)?;
    let options = crate::find::Options {
        ocr: (args["ocr"] == true).then(|| languages(args)),
    };
    let (found, notes) = crate::find::find_noted(
        &doc,
        &selected,
        &query,
        &options,
        ctx.cancel,
        &|completed, page| {
            report(
                ctx,
                completed,
                selected.len(),
                format!("已查找第 {page} 页。"),
            );
        },
    )?;

    let mut text = match (found.total, found.hits.first().map(|hit| hit.how)) {
        (0, _) => "没有找到。".into(),
        (total, Some(Match::Words)) => {
            // 按词时每个词各算一处，模型更需要知道是哪几页。
            let pages = found
                .hits
                .iter()
                .map(|hit| hit.location.page)
                .collect::<BTreeSet<_>>();
            format!(
                "整句没有找到。改按词找：第 {} 页{}同时出现这些词，共 {total} 处。",
                crate::pages::list(&pages.into_iter().collect::<Vec<_>>()),
                if found.truncated { "等" } else { "" }
            )
        }
        (total, _) => format!("找到 {total} 处。"),
    };
    for hit in &found.hits {
        let at = &hit.location;
        let label = at
            .label
            .as_ref()
            .map_or_else(String::new, |label| format!("（{label}）"));
        let source = if hit.source == Source::Ocr {
            "〔本机识别〕"
        } else {
            ""
        };
        let _ = write!(
            text,
            "\n- 第 {} 页{label}{source}　{}**{}**{}",
            at.page,
            one_line(&hit.before),
            one_line(&hit.matched),
            one_line(&hit.after)
        );
    }
    if found.truncated {
        let _ = write!(
            text,
            "\n\n只列了前 {} 处，可缩小页范围或提高 max_hits。",
            found.hits.len()
        );
    }
    if !notes.hidden_text.is_empty() {
        let _ = write!(
            text,
            "\n\n提示：第 {} 页的文字层只有几行，页图上还有大段字不在文字层里（像是扫描页），这几页只在文字层里找了。要找正文，用 pdf_ocr 识别这几页，或用 pdf_mathpix。",
            crate::pages::list(&notes.hidden_text)
        );
    }
    if !notes.uncertain_ocr.is_empty() {
        let _ = write!(
            text,
            "\n\n提示：第 {} 页本机识别的置信度偏低，可能漏找、找错；要准的话用 pdf_mathpix 识别这几页（要花钱）。",
            crate::pages::list(&notes.uncertain_ocr)
        );
    }
    let mut data = json!(found);
    if !notes.is_empty() {
        data["notes"] = json!(notes);
    }
    Ok(Output {
        text,
        data,
        ..Output::default()
    })
}
