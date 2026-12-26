//! `word_update`（`docs/decisions.md`「借本机 Word 和 Pages」）的工具外壳：读参数、借 Word（`update::run`）、写报告。

use std::fmt::Write as _;

use engine_core::call::{Ctx, Output, Quote, ToolError};
use serde_json::{Value, json};

use super::{edited_name, tool_error_in};
use crate::update::{self, Options, Outcome};

const HINT: &str = "what 写 [\"toc\", \"fields\"] 里的几样（不写是都做，[] 只数页数）；skip 写不搬的域种类，如 [\"DATE\", \"TIME\"]。";
const DOCX_MIME: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";

pub(crate) fn word_update(
    _: &(),
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let bad = |why: String| ToolError::new("bad_args", why, HINT, true);
    let mut opts = Options::default();
    if let Some(what) = args.get("what").filter(|v| !v.is_null()) {
        let list = what
            .as_array()
            .ok_or_else(|| bad("what 要写成数组".into()))?;
        opts.toc = false;
        opts.fields = false;
        for w in list {
            match w.as_str() {
                Some("toc") => opts.toc = true,
                Some("fields") => opts.fields = true,
                _ => return Err(bad(format!("what 里的「{w}」不认：只有 toc、fields"))),
            }
        }
    }
    if let Some(skip) = args.get("skip").filter(|v| !v.is_null()) {
        let list = skip
            .as_array()
            .ok_or_else(|| bad("skip 要写成数组".into()))?;
        opts.skip = list
            .iter()
            .map(|s| {
                s.as_str()
                    .map(|s| s.trim().to_ascii_uppercase())
                    .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric()))
                    .ok_or_else(|| bad(format!("skip 里的「{s}」不是域的种类")))
            })
            .collect::<Result<_, _>>()?;
    }
    let file = args["file"].as_str().unwrap_or_default().to_string();
    let bytes = ctx.files.read(&file)?;
    ctx.cancel.check()?;

    if crate::preview::check_only(args)
        && (opts.toc || opts.fields)
        && crate::sniff(&bytes) == crate::Format::Docx
        && crate::Document::open(&bytes)
            .map_err(super::tool_error)?
            .package()
            .is_strict()
    {
        return Err(super::tool_error(crate::Error::Unsupported(
            "Strict 预览不借 Word 转换，请先另存为常规 .docx。".into(),
        )));
    }
    let out = update::run(&bytes, &opts, update::word(), ctx.cancel)
        .map_err(|e| tool_error_in("word_update", e))?;
    ctx.cancel.check()?;
    let short = file.rsplit(['/', '\\']).next().unwrap_or("").to_string();
    let pages = pages_line(&out);
    if !(opts.toc || opts.fields) {
        let mut text = format!("「{short}」{pages}");
        if let Some(w) = out.words {
            let _ = write!(text, "Word 数的字数 {w}。");
        }
        text.push_str("这次只数页数，没更新、没交文件。");
        let data = serde_json::to_value(&out).map_err(|_| ToolError::of("internal"))?;
        return Ok(Output {
            text,
            data,
            ..Output::default()
        });
    }
    let (name, mime) = match out.converted {
        Some(_) => (update::docx_name(args["name"].as_str(), &file), DOCX_MIME),
        None => edited_name(args["name"].as_str(), &file),
    };
    let mut text = report(&out, &name, &pages);
    let strict = crate::Document::open(&bytes).is_ok_and(|d| d.package().is_strict());
    if out.converted.is_none() && strict {
        text.push_str(crate::document::STRICT_NOTICE);
    }
    let mut data = serde_json::to_value(&out).map_err(|_| ToolError::of("internal"))?;
    if strict {
        data["strict_conversion"] = json!(if out.converted.is_some() {
            "word"
        } else {
            "engine"
        });
    }
    data["name"] = json!(name);
    let base = out
        .base
        .as_deref()
        .map(crate::Document::open)
        .transpose()
        .map_err(super::tool_error)?;
    let bytes = out.bytes.unwrap_or_default();
    crate::preview::deliver(
        base.as_ref(),
        bytes,
        name,
        mime,
        crate::preview::check_only(args),
        text,
        data,
        crate::origin::whole("update"),
        ctx.cancel,
    )
}

fn pages_line(out: &Outcome) -> String {
    let mut s = format!("一共 {} 页（Word 数的）", out.pages);
    if out.sections.len() > 1 {
        let parts: Vec<String> = out
            .sections
            .iter()
            .map(|x| format!("第 {} 节到第 {} 页", x.section, x.last_page))
            .collect();
        let _ = write!(s, "，{}", parts.join("、"));
    }
    s.push('。');
    s
}

fn report(out: &Outcome, name: &str, pages: &str) -> String {
    let mut text = format!("改好了「{name}」：");
    if let Some(f) = out.converted {
        if f == crate::Format::Docx {
            text.push_str("借 Word 将 Strict 另存为常规 .docx；");
        } else {
            let _ = write!(text, "从 {} 转成了 .docx（Word 存的整份）；", f.label());
        }
    }
    let _ = write!(
        text,
        "借 Word 更新了 {} 个目录、{} 处域的结果，{}",
        out.tocs.len(),
        out.fields.len(),
        pages
    );
    if out.tocs.is_empty() && out.fields.is_empty() {
        text.push_str("\n目录和域本来就是最新的，内容没变。");
    }
    for t in &out.tocs {
        let at = t.para.map_or_else(
            || "页眉页脚或脚注里".to_string(),
            |p| format!("第 {p} 段起"),
        );
        let _ = write!(
            text,
            "\n目录（{at}「{}」）：{} 段 → {} 段",
            t.code, t.paras_before, t.paras_after
        );
        let head: Vec<&str> = t.entries.iter().take(8).map(String::as_str).collect();
        if !head.is_empty() {
            let _ = write!(text, "，前几条：{}", head.join("；"));
        }
    }
    if !out.fields.is_empty() {
        text.push_str("\n前后变了的域：");
        for f in out.fields.iter().take(20) {
            let at = f.para.map_or_else(String::new, |p| format!("第 {p} 段"));
            let _ = write!(text, "\n- {at}「{}」：{} → {}", f.code, f.before, f.after);
        }
        if out.fields.len() > 20 {
            let _ = write!(text, "\n- ……还有 {} 处", out.fields.len() - 20);
        }
    }
    if !out.skipped.is_empty() {
        let _ = write!(text, "\n没搬的 {} 处（原件里照旧）：", out.skipped.len());
        for s in out.skipped.iter().take(20) {
            let at = s
                .para
                .map_or_else(|| s.part.clone(), |p| format!("第 {p} 段"));
            let _ = write!(text, "\n- {at}「{}」：{}", s.code, s.why);
        }
        if out.skipped.len() > 20 {
            let _ = write!(text, "\n- ……还有 {} 处", out.skipped.len() - 20);
        }
    }
    if out.kept > 0 {
        let _ = write!(
            text,
            "\n按 skip 没搬的 {} 处（日期这类一更新就变的）。",
            out.kept
        );
    }
    if out.per_page > 0 {
        let _ = write!(
            text,
            "\n页眉页脚里的页码、章名这类 {} 处每页不同，没搬，Word 打开时自己算。",
            out.per_page
        );
    }
    if !out.bookmarks.is_empty() {
        let _ = write!(
            text,
            "\n目录指向的 {} 个标题原来没有书签，加上了（字不变）。",
            out.bookmarks.len()
        );
    }
    if !out.styles.is_empty() {
        let _ = write!(
            text,
            "\n原件没有的样式照 Word 的补上了：{}。",
            out.styles.join("、")
        );
    }
    for w in &out.warnings {
        let _ = write!(text, "\n提醒：{w}");
    }
    text.push_str("\n段落编号是更新之前的；目录换了以后后面的段号会变，接着改之前重新 word_read。");
    text.push_str("\n核对过了：只搬了目录和域的结果，别的段一字不差、别的部件原样、域代码一个没少。新文件在附件里，存到哪由用户定。");
    text
}
