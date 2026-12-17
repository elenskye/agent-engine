//! `word_compare`（`docs/decisions.md`「对比和清稿」）的工具外壳：读两份文件、调 `compare::run_with`、写报告。
//! 对比本身在 `compare`。

use std::fmt::Write as _;

use engine_core::call::{Attachment, AttachmentContent, Ctx, Output, Quote, ToolError};
use serde_json::{Value, json};

use super::{DATA_NOTE, edited_name, file_label, tool_error, tool_error_in};
use crate::compare::{self, Item, Kind, Options};
use crate::{Document, Error};

/// 报告里逐条列出的最多几处（清单全部在 data 里）
const LIST: usize = 20;
/// 报告里每处一行最多几个字
const LINE: usize = 120;

pub(crate) fn word_compare(
    _: &(),
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let bad = |why: String| {
        ToolError::new(
            "bad_args",
            why,
            "old 写改之前的 .docx、new 写改之后的 .docx；author 是 1–60 个字、不带换行。",
            true,
        )
    };
    let path = |key: &str| -> Result<String, ToolError> {
        match args[key].as_str().map(str::trim) {
            Some(s) if !s.is_empty() => Ok(s.to_string()),
            _ => Err(bad(format!("{key} 要写 .docx 的路径"))),
        }
    };
    let (old_file, new_file) = (path("old")?, path("new")?);
    let author = match &args["author"] {
        Value::Null => "Agent".to_string(),
        Value::String(s) => s.clone(),
        _ => return Err(bad("author 要写成文字".into())),
    };
    let opts = Options::now(author);
    opts.validate().map_err(|e| bad(e.to_string()))?;
    let check_only = args["check_only"].as_bool().unwrap_or(false);
    let old = open(&old_file, ctx, "旧稿")?;
    let new = open(&new_file, ctx, "新稿")?;
    let out = compare::run_with(&old, &new, &opts, ctx.cancel)
        .map_err(|e| tool_error_in("word_compare", e))?;

    let c = &out.counts;
    let (olabel, nlabel) = (file_label(&old_file), file_label(&new_file));
    let mut text = if out.same {
        format!("「{olabel}」和「{nlabel}」正文和表格里的字一样，没有要写的修订，没出新文件。")
    } else {
        let tail = if check_only {
            format!(
                "写成文件会是 {} 条修订（只列了清单，没出文件；去掉 check_only 再调就交回文件）。",
                out.revisions
            )
        } else {
            format!(
                "写成 {} 条修订（作者 {}），在 Word 的「审阅」里逐条看。",
                out.revisions, opts.author
            )
        };
        format!(
            "对比好了：改了 {} 段、加了 {} 段、删了 {} 段，{tail}",
            c.changed, c.added, c.deleted
        )
    };
    if c.format > 0 {
        let _ = write!(text, "另有 {} 段字一样、格式不同（没写成修订）。", c.format);
    }
    let shown: Vec<&Item> = out
        .items
        .iter()
        .filter(|it| it.kind != Kind::Unmarked)
        .collect();
    for it in shown.iter().take(LIST) {
        let _ = write!(text, "\n- {}", clip(&line(it), LINE));
    }
    if shown.len() > LIST {
        let _ = write!(
            text,
            "\n……还有 {} 处（全部在 data.items 里）",
            shown.len() - LIST
        );
    }
    let unmarked: Vec<&Item> = out
        .items
        .iter()
        .filter(|it| it.kind == Kind::Unmarked)
        .collect();
    if !unmarked.is_empty() {
        let _ = write!(
            text,
            "\n不同、但没写成修订的 {} 处（全部拒绝看不回旧稿的这几处，请用户自己看）：",
            unmarked.len()
        );
        for it in unmarked.iter().take(LIST) {
            let _ = write!(text, "\n- {}", clip(&line(it), LINE));
        }
        if unmarked.len() > LIST {
            let _ = write!(text, "\n……还有 {} 处", unmarked.len() - LIST);
        }
    }
    for w in &out.warnings {
        let _ = write!(text, "\n提醒：{w}");
    }
    let mut data = serde_json::to_value(&out).map_err(|_| ToolError::of("internal"))?;
    // 和别的写工具一样每条带 op、index（整次一项：compare、0），见 `origin`
    if let Some(items) = data["items"].as_array_mut() {
        for it in items.iter_mut().filter_map(Value::as_object_mut) {
            it.insert("op".into(), json!("compare"));
            it.insert("index".into(), json!(0));
        }
    }
    let mut attachments = Vec::new();
    if !out.bytes.is_empty() {
        text.push_str("\n核对过了：新文件全部接受和新稿一样，全部拒绝和旧稿一样（清单里列出的例外除外），别的部件原样。");
        let given = args["name"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let stem = nlabel
            .rsplit_once('.')
            .map_or(nlabel, |(s, _)| s)
            .to_string();
        let (name, mime) = edited_name(Some(given.unwrap_or(&format!("{stem}-对比"))), &new_file);
        if check_only {
            text = format!("只预览「{name}」，没交文件：{text}");
            data["check_only"] = json!(true);
        } else {
            text.push_str(&format!(
                "\n新文件「{name}」在附件里，以新稿为底；存到哪由用户定。"
            ));
            if new.package().is_strict() {
                let _ = write!(text, "\n{}", crate::document::STRICT_NOTICE);
            }
            data["name"] = json!(name);
            data["bytes"] = json!(out.bytes.len());
            attachments.push(Attachment {
                filename: name,
                mime_type: mime.into(),
                content: AttachmentContent::Bytes(out.bytes),
            });
        }
    }
    let _ = write!(text, "\n{DATA_NOTE}");
    Ok(Output {
        text,
        data,
        attachments,
        ..Output::default()
    })
}

/// 读一份、打开；旧格式报 `not_docx`
fn open(file: &str, ctx: &Ctx<'_>, which: &str) -> Result<Document, ToolError> {
    let bytes = ctx.files.read(file)?;
    ctx.cancel.check()?;
    Document::open(&bytes).map_err(|e| match e {
        Error::NotDocx { .. } => ToolError::new(
            "not_docx",
            format!(
                "{which}「{}」{e}：只能对比 Word 文件（.docx）",
                file_label(file)
            ),
            ".doc、.rtf、.odt 先用 word_update 转成 .docx（要装 Word），Pages 请用户导出成 .docx；只读文字的话用 word_read。",
            false,
        ),
        e => tool_error(e),
    })
}

/// 报告里的一行
fn line(it: &Item) -> String {
    let (b, a) = if it.before.is_empty() || it.after.is_empty() {
        (clip(&it.before, 50), clip(&it.after, 50))
    } else {
        crate::revisions::clip_change(&it.before, &it.after, 50)
    };
    let note = it
        .note
        .as_deref()
        .map(|n| format!("（{n}）"))
        .unwrap_or_default();
    match it.kind {
        Kind::Changed => format!("{}：「{b}」→「{a}」{note}", it.label),
        Kind::Added => format!("{}，加：「{a}」{note}", it.label),
        Kind::Deleted => format!("{}，删：「{b}」{note}", it.label),
        Kind::Format => format!("{}：「{a}」{note}", it.label),
        Kind::Unmarked if a.is_empty() => format!("{}：「{b}」{note}", it.label),
        Kind::Unmarked if b.is_empty() => format!("{}：「{a}」{note}", it.label),
        Kind::Unmarked => format!("{}：「{b}」→「{a}」{note}", it.label),
    }
}

/// 最多留 n 个字，多了加省略号
fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let mut out: String = s.chars().take(n.saturating_sub(1)).collect();
    out.push('…');
    out
}
