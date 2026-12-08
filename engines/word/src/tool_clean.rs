//! `word_clean` 的包装（1.2.0 第 10 期）：参数 → `clean::run` → 给模型的文字和 data，新文件作附件。

use std::fmt::Write as _;

use engine_core::call::{Attachment, AttachmentContent, Ctx, Output, Quote, ToolError};
use serde_json::{Value, json};

use crate::clean::{self, Cleaned, HiddenDone, Options, Revisions};
use crate::outline;
use crate::tools::{edited_name, file_label, open_docx, tool_error_in};

const HINT: &str = "revisions 写 accept、reject 或 keep；comments、hidden、properties、title、personal、check_only 写 true 或 false；至少要清一样。";

fn bad(why: String) -> ToolError {
    ToolError::new("bad_args", why, HINT, true)
}

/// 参数 → 选项
fn options(args: &Value) -> Result<Options, ToolError> {
    let revisions = match &args["revisions"] {
        Value::Null => Revisions::Accept,
        Value::String(s) => match s.as_str() {
            "accept" => Revisions::Accept,
            "reject" => Revisions::Reject,
            "keep" => Revisions::Keep,
            _ => return Err(bad("revisions 只能写 accept、reject 或 keep".into())),
        },
        _ => return Err(bad("revisions 要写成字符串：accept、reject 或 keep".into())),
    };
    let mut o = Options {
        revisions,
        ..Options::default()
    };
    for (key, slot) in [
        ("comments", &mut o.comments),
        ("hidden", &mut o.hidden),
        ("properties", &mut o.properties),
        ("title", &mut o.title),
        ("personal", &mut o.personal),
    ] {
        match &args[key] {
            Value::Null => {}
            Value::Bool(b) => *slot = *b,
            _ => return Err(bad(format!("{key} 要写 true 或 false"))),
        }
    }
    clean::check(&o).map_err(bad)?;
    Ok(o)
}

/// 隐藏文字在哪：正文第几段，或者脚注、页眉页脚
fn place(h: &HiddenDone) -> String {
    match h.para {
        Some(n) => format!("第 {n} 段"),
        None => {
            let p = h.part.rsplit('/').next().unwrap_or("");
            if p.starts_with("footnotes") {
                "脚注里".into()
            } else if p.starts_with("endnotes") {
                "尾注里".into()
            } else if p.starts_with("header") {
                "页眉里".into()
            } else if p.starts_with("footer") {
                "页脚里".into()
            } else {
                h.part.clone()
            }
        }
    }
}

/// 一句话说去掉了什么（「接受了 5 条修订、删了 3 条批注……」）
fn summary(out: &Cleaned) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    let r = &out.removed;
    if let Some(rv) = &r.revisions
        && rv.done > 0
    {
        parts.push(format!(
            "{}了 {} 条修订",
            if rv.action == Revisions::Reject {
                "拒绝"
            } else {
                "接受"
            },
            rv.done
        ));
    }
    if let Some(c) = &r.comments {
        parts.push(if c.replies > 0 {
            format!("删了 {} 条批注（含 {} 条回复）", c.count, c.replies)
        } else {
            format!("删了 {} 条批注", c.count)
        });
    }
    let texts: Vec<&HiddenDone> = r.hidden.iter().filter(|h| h.what != "段落标记").collect();
    if !texts.is_empty() {
        let mut list: Vec<String> = texts
            .iter()
            .take(10)
            .map(|h| {
                format!(
                    "{}「{}」{}",
                    place(h),
                    outline::snippet(&h.text, 20),
                    if h.what == "整段" {
                        "整段删了"
                    } else {
                        ""
                    }
                )
            })
            .collect();
        if texts.len() > 10 {
            list.push(format!("……还有 {} 处", texts.len() - 10));
        }
        parts.push(format!(
            "去掉 {} 处隐藏文字（{}）",
            texts.len(),
            list.join("、")
        ));
    }
    let marks = r.hidden.iter().filter(|h| h.what == "段落标记").count();
    if marks > 0 {
        parts.push(format!("去掉 {marks} 个段落标记上的隐藏（段落不并）"));
    }
    if let Some(first) = r.properties.first() {
        parts.push(if r.properties.len() == 1 {
            format!("清了{}", first.name)
        } else {
            format!("清了{}等 {} 项属性", first.name, r.properties.len())
        });
    }
    parts
}

/// 清稿（1.2.0 第 10 期）
pub(crate) fn word_clean(
    _: &(),
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let o = options(args)?;
    let check_only = match &args["check_only"] {
        Value::Null => false,
        Value::Bool(b) => *b,
        _ => return Err(bad("check_only 要写 true 或 false".into())),
    };
    let (doc, file) = open_docx(args, ctx, "清")?;
    let out = clean::run(&doc, &o).map_err(|e| tool_error_in("word_clean", e))?;
    ctx.cancel.check()?;
    let (name, mime) = edited_name(args["name"].as_str(), &file);
    let mut data = serde_json::to_value(&out).map_err(|_| ToolError::of("internal"))?;
    data["name"] = json!(name);
    // 交出去的文件多大；只核对、本来就干净时没交文件，是 0
    data["bytes"] = json!(if check_only { 0 } else { out.bytes.len() });
    data["check_only"] = json!(check_only);

    let mut text = String::new();
    if out.clean {
        let label = file_label(&file);
        let kept = out
            .removed
            .revisions
            .as_ref()
            .filter(|r| r.action == Revisions::Keep && r.left > 0)
            .map(|r| format!("（修订照参数没动，还有 {} 条）", r.left))
            .unwrap_or_default();
        if out.rejected.is_empty() {
            let _ = write!(
                text,
                "「{label}」本来就干净{kept}：照这次的参数没有要去掉的，没交新文件。"
            );
        } else {
            let _ = write!(
                text,
                "「{label}」没清掉什么：{} 条修订引擎做不了，别的本来就干净，没交新文件。",
                out.rejected.len()
            );
        }
    } else {
        let s = summary(&out).join("、");
        if check_only {
            let _ = write!(
                text,
                "检查过「{name}」，照这次的参数清会是这样：{s}。没交文件（check_only）。"
            );
        } else {
            let _ = write!(text, "清好了「{name}」：{s}。");
        }
        if let Some(rv) = &out.removed.revisions
            && rv.action == Revisions::Keep
            && rv.left > 0
        {
            let _ = write!(text, "\n修订照参数没动（还有 {} 条）。", rv.left);
        }
        if out.removed.personal {
            text.push_str("\n另开了「存盘时去掉个人信息」：以后在 Word 里存盘也不写作者和时间。");
        }
    }
    if !out.rejected.is_empty() {
        let _ = write!(
            text,
            "\n没做的 {} 条修订（留在文件里，请用户在 Word 里处理）：",
            out.rejected.len()
        );
        for r in out.rejected.iter().take(30) {
            let _ = write!(text, "\n- 修订 {}（{}）：{}", r.revision, r.what, r.why);
        }
    }
    for w in &out.warnings {
        let _ = write!(text, "\n提醒：{w}");
    }
    if let Some(note) = crate::patch::shift_note(&out.shifts) {
        let _ = write!(text, "\n{note}");
    }
    if out.clean {
        return Ok(Output {
            text,
            data,
            ..Output::default()
        });
    }
    text.push_str("\n核对过了：每段看得见的字和原来一样（去掉的只是隐藏文字），批注、修订、属性都清干净了，没动的部件原样。");
    if check_only {
        return Ok(Output {
            text,
            data,
            ..Output::default()
        });
    }
    text.push_str("新文件在附件里，存到哪由用户定。");
    Ok(Output {
        text,
        data,
        attachments: vec![Attachment {
            filename: name,
            mime_type: mime.into(),
            content: AttachmentContent::Bytes(out.bytes),
        }],
        ..Output::default()
    })
}
