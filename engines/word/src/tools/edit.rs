//! `word_edit` 的工具外壳：读参数、调 `edit::apply_cancellable`、写逐段对照。

use std::fmt::Write as _;

use engine_core::call::{Ctx, Output, Quote, ToolError};
use serde_json::{Value, json};

use super::{declared, edited_name, tool_error_in};

use crate::Error;
use crate::edit::{self, Edit, In};

fn place_name(p: In) -> &'static str {
    match p {
        In::Body => "正文",
        In::Footnote => "脚注",
        In::Endnote => "尾注",
        In::Header => "页眉",
        In::Footer => "页脚",
    }
}

pub(super) fn word_edit(
    _: &(),
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let edits: Vec<Edit> = serde_json::from_value(args["edits"].clone()).map_err(|e| {
        ToolError::new(
            "bad_args",
            format!("edits 的写法不对（{e}）"),
            "每处写 para、starts_with、text；脚注加 in 和 note，页眉页脚加 in、section、kind。",
            true,
        )
    })?;
    let moves: Vec<crate::moves::Move> =
        serde_json::from_value(args.get("moves").cloned().unwrap_or(json!([]))).map_err(|e| {
            ToolError::new(
                "bad_args",
                format!("moves 写法不对（{e}）"),
                "照 word_read 写原段号和开头。",
                true,
            )
        })?;
    if edits.is_empty() && moves.is_empty() {
        return Err(ToolError::new(
            "bad_args",
            "edits 是空的",
            "至少给一处改动。",
            true,
        ));
    }
    if let Some(k) = edits.iter().position(|e| e.starts_with.trim().is_empty()) {
        return Err(ToolError::new(
            "bad_args",
            format!("第 {} 处改动没写 starts_with", k + 1),
            "照 word_read 抄这一段开头的几个字，防止改错段。",
            true,
        ));
    }
    let track = args["track"].as_bool().unwrap_or(false);
    let author = args["author"]
        .as_str()
        .unwrap_or("Agent")
        .trim()
        .to_string();
    let opts = edit::Options {
        track: track.then(|| edit::Track::now(author.clone())),
    };
    if let Some(t) = &opts.track
        && let Err(e) = t.validate()
    {
        return Err(ToolError::new(
            "bad_args",
            e.to_string(),
            "author 写 1–60 个字，不要控制字符；不写就是 Agent。",
            true,
        ));
    }
    if track && !moves.is_empty() {
        return Err(ToolError::new(
            "bad_args",
            "移动不能写成修订",
            "去掉 track 或单独改字。",
            true,
        ));
    }
    let (doc, file) = super::open_docx(args, ctx, "改")?;
    let mut mapped = edits.clone();
    ctx.cancel.check()?;
    let mut plan = if moves.is_empty() {
        None
    } else {
        Some(
            crate::moves::apply(&doc, &moves, &mut mapped)
                .map_err(|e| tool_error_in("word_edit", e))?,
        )
    };
    let base = plan.as_ref().map_or(&doc, |p| &p.doc);
    let mut out = edit::apply_cancellable(base, &mapped, &opts, ctx.cancel)
        .map_err(|e| tool_error_in("word_edit", e))?;
    ctx.cancel.check()?;
    let (name, mime) = edited_name(args["name"].as_str(), &file);
    let what = |label: &str, place: In| {
        if place == In::Body || label.starts_with(place_name(place)) {
            label.to_string()
        } else {
            format!("{}（{label}）", place_name(place))
        }
    };
    let mut fields = Vec::new();
    if let Some(plan) = &mut plan {
        if out.tracked {
            return Err(super::tool_error(Error::NotEditable(
                "文档开启了修订，请先关闭再移动".into(),
            )));
        }
        if !out.parts.iter().any(|p| p == doc.main_part()) {
            out.parts.push(doc.main_part().into())
        }
        // 与题注、交叉引用和公式编号共用域重算入口。
        (out.bytes, fields) =
            crate::fields::after_edit(out.bytes, &mut out.parts, &mut out.warnings, ctx.cancel)
                .map_err(super::tool_error)?;
        for m in &mut plan.moves {
            let mut dest = m.new_para;
            for c in out
                .changed
                .iter()
                .filter(|c| c.place == In::Body && c.para < m.new_para)
            {
                dest = dest + c.added - usize::from(c.deleted);
            }
            m.new_para = dest;
        }

        for c in &mut out.changed {
            let original = edits[c.edit].para;
            if c.place == In::Body && c.para != original {
                c.label = format!("原第 {original} 段");
            }
            c.para = original;
        }
        for r in &mut out.rejected {
            let original = edits[r.edit].para;
            if r.place == In::Body && r.para != original {
                r.label = format!("原第 {original} 段");
            }
            r.para = original;
        }
    }
    let mut rejected_lines = String::new();
    for r in out.rejected.iter().take(30) {
        let _ = write!(
            rejected_lines,
            "\n- 第 {} 处（{}）：{}",
            r.edit + 1,
            what(&r.label, r.place),
            r.why
        );
    }
    if out.rejected.len() > 30 {
        let _ = write!(rejected_lines, "\n……还有 {} 处", out.rejected.len() - 30);
    }
    if out.changed.is_empty() && plan.is_none() {
        if out.rejected.is_empty() {
            return Ok(Output {
                text: "交来的文字和原文一样，没有要改的，没有交出新文件。".into(),
                data: json!({ "changed": [], "rejected": [], "parts": [] }),
                ..Output::default()
            });
        }
        let kind = out.rejected[0].kind;
        let e = match kind {
            "para_mismatch" => Error::ParaMismatch(String::new()),
            "bad_range" => Error::BadRange(String::new()),
            _ => Error::NotEditable(String::new()),
        };
        let message = format!(
            "一处都没改，没有交出新文件。没改的 {} 处：{rejected_lines}",
            out.rejected.len()
        );
        let error = ToolError::new(kind, message, e.hint(), true);
        return Err(declared("word_edit", error));
    }
    let (mut added, mut deleted) = (0, 0);
    let labels: Vec<String> = out
        .changed
        .iter()
        .map(|c| {
            added += c.added;
            deleted += usize::from(c.deleted);
            what(&c.label, c.place)
        })
        .collect();
    let shown: Vec<&str> = labels.iter().take(20).map(String::as_str).collect();
    let mut text = String::new();
    if out.tracked {
        let _ = writeln!(
            text,
            "写成了修订（作者 {author}），在 Word 的「审阅」里逐条接受或拒绝。"
        );
    }
    let _ = write!(
        text,
        "改好了「{name}」：改了 {} 段（{}{}）",
        out.changed.len(),
        shown.join("、"),
        if labels.len() > 20 { "……" } else { "" }
    );
    if out.changed.is_empty() && plan.is_some() {
        text = format!("改好了「{name}」：没有改字，移动了 {} 处", moves.len());
    }
    if added > 0 {
        let _ = write!(text, "，加了 {added} 段");
    }
    if deleted > 0 {
        if out.tracked {
            let _ = write!(
                text,
                "，标了删除 {deleted} 段（接受以后才消失，在那以前段落编号不变）"
            );
        } else {
            let _ = write!(text, "，删了 {deleted} 段");
        }
    }
    text.push('。');
    if let Some(r) = &out.revisions {
        let _ = write!(
            text,
            "\n修订：插入 {} 处、删除 {} 处、格式 {} 处、加段 {} 处、删段 {} 处。",
            r.inserted, r.deleted, r.format, r.paras_added, r.paras_deleted
        );
    }
    if !out.rejected.is_empty() {
        let _ = write!(
            text,
            "\n没改的 {} 处（别的照改了）：{rejected_lines}\n要改这几处就换个写法再调一次（编号按新文件重新 word_read）。",
            out.rejected.len()
        );
    }
    if let Some(p) = &plan {
        for m in &p.moves {
            let _ = write!(
                text,
                "\n原第 {}–{} 段移到第 {} 段。",
                m.para, m.end_para, m.new_para
            );
        }
        text.push_str("\n已核对移动前后的正文块和修订。");
    } else if out.tracked {
        text.push_str("\n核对过了：全部接受是要改成的字和格式，全部拒绝是原文；引文、域、图片、表格结构和别的部件原样。新文件在附件里，存到哪由用户定。");
    } else {
        text.push_str("\n核对过了：读回来只有这几段的字变了，引文、域、图片、表格结构和别的部件原样。直接改的，没写成 Word 的修订。新文件在附件里，存到哪由用户定。");
    }

    for w in &out.warnings {
        let _ = write!(text, "\n注意：{w}。");
    }
    let mut data = serde_json::to_value(&out).map_err(|_| ToolError::of("internal"))?;
    if let Some(plan) = &plan {
        data["moves"] = json!(plan.moves);
        data["fields"] = json!(fields);
        data["moves_order"] = json!(plan.numbers);
    }
    data["name"] = json!(name);
    let check_only = crate::preview::check_only(args);

    crate::preview::deliver(
        Some(plan.as_ref().map_or(&doc, |p| &p.doc)),
        out.bytes,
        name,
        mime,
        check_only,
        text,
        data,
        crate::origin::edits(&mapped),
        ctx.cancel,
    )
}
