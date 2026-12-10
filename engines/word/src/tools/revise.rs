//! `word_revise` 的工具外壳：接受、拒绝修订。

use std::fmt::Write as _;

use engine_core::call::{Ctx, Output, Quote, ToolError};
use serde_json::{Value, json};

use super::{edited_name, open_docx, tool_error_in};
use crate::find;

/// 接受、拒绝修订
pub(super) fn word_revise(
    _: &(),
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    use crate::revise::{self, Action, ReviseOps};
    const HINT: &str = "accept、reject 写修订编号（word_read 修订一节的「修订 N」），all 写 accept 或 reject；only_author、paras 要和 all 一起用，only_author 照 word_read 修订一节列的作者名原样抄。";
    let bad = |why: String| ToolError::new("bad_args", why, HINT, true);
    if !args["author"].is_null() {
        return Err(bad(
            "author 改名叫 only_author 了：只动这个人的修订，照 word_read 修订一节列的作者名原样抄"
                .into(),
        ));
    }
    let numbers = |key: &str| -> Result<Vec<usize>, ToolError> {
        match &args[key] {
            Value::Null => Ok(Vec::new()),
            Value::Array(list) => list
                .iter()
                .map(|v| {
                    v.as_u64()
                        .map(|n| n as usize)
                        .ok_or_else(|| bad(format!("{key} 里要写修订编号（正整数）")))
                })
                .collect(),
            _ => Err(bad(format!("{key} 要写成编号的数组，如 [3, 4]"))),
        }
    };
    let all = match args["all"].as_str() {
        None if args["all"].is_null() => None,
        Some("accept") => Some(Action::Accept),
        Some("reject") => Some(Action::Reject),
        _ => return Err(bad("all 只能写 accept 或 reject".into())),
    };
    let paras = match args["paras"].as_str().map(str::trim) {
        Some(s) if !s.is_empty() => Some(find::paras(s).map_err(|e| bad(e.to_string()))?),
        _ => None,
    };
    let ops = ReviseOps {
        accept: numbers("accept")?,
        reject: numbers("reject")?,
        all,
        author: args["only_author"].as_str().map(String::from),
        paras,
    };
    revise::check(&ops).map_err(bad)?;
    let (doc, file) = open_docx(args, ctx, "改")?;
    let out = revise::apply_cancellable(&doc, &ops, ctx.cancel)
        .map_err(|e| tool_error_in("word_revise", e))?;
    ctx.cancel.check()?;
    let (name, mime) = edited_name(args["name"].as_str(), &file);
    let count = |a: Action| out.changed.iter().filter(|c| c.action == a).count();
    let summary: Vec<String> = [(Action::Accept, "接受了"), (Action::Reject, "拒绝了")]
        .iter()
        .filter(|(a, _)| count(*a) > 0)
        .map(|(a, zh)| format!("{zh} {} 条", count(*a)))
        .collect();
    let mut text = format!("改好了「{name}」：{}。", summary.join("、"));
    for c in out.changed.iter().take(60) {
        let with = c
            .with
            .map(|n| format!("（和修订 {n} 是一次移动，一起{}）", c.action.label()))
            .unwrap_or_default();
        let _ = write!(
            text,
            "\n- 修订 {}（{}，{}，{}）：{}{with}",
            c.revision,
            c.kind,
            c.label,
            crate::revisions::author_label(&c.author),
            c.action.label()
        );
    }
    if out.changed.len() > 60 {
        let _ = write!(text, "\n……还有 {} 条", out.changed.len() - 60);
    }
    if !out.rejected.is_empty() {
        let _ = write!(text, "\n没做的 {} 条（别的照做了）：", out.rejected.len());
        for r in out.rejected.iter().take(30) {
            let _ = write!(text, "\n- 修订 {}：{}", r.revision, r.why);
        }
    }
    let _ = write!(
        text,
        "\n{}",
        if out.left == 0 && out.in_comments > 0 {
            format!(
                "正文、脚注、页眉页脚里没有修订了；批注里还有 {} 处修订，这个工具不处理（请在 Word 里处理）。",
                out.in_comments
            )
        } else if out.left == 0 {
            "新文件里没有修订了。".to_string()
        } else {
            format!(
                "新文件里还剩 {} 条修订（编号按新文件重新 word_read）。",
                out.left
            )
        }
    );
    for w in &out.warnings {
        let _ = write!(text, "\n提醒：{w}");
    }
    if let Some(note) = crate::patch::shift_note(&out.shifts) {
        let _ = write!(text, "\n{note}");
    }
    text.push_str("\n核对过了：新文件全部接受、全部拒绝两种看法每段的字都和说好的一样，没动的段和别的部件原样。新文件在附件里，存到哪由用户定。");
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
        crate::origin::revise(&ops),
        ctx.cancel,
    )
}
