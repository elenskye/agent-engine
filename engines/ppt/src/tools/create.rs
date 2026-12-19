use super::tool_error;
use crate::{
    Error, Limits,
    edit::{Refused, Spec, create},
};
use engine_core::call::{Attachment, AttachmentContent, Ctx, Files, Output, Quote, ToolError};
use serde_json::{Value, json};
use std::{borrow::Cow, fmt::Write};

const MIME: &str = "application/vnd.openxmlformats-officedocument.presentationml.presentation";

pub(super) fn run(
    limits: &Limits,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let name = file_name(args["name"].as_str().unwrap_or_default());
    let spec: Spec = serde_json::from_value(json!({"name": name, "pages": args["pages"]}))
        .map_err(|_| ToolError::of("bad_args"))?;
    let template = match args["template"].as_str().filter(|t| !t.trim().is_empty()) {
        Some(path) if larger(ctx.files, path, limits.file) => {
            return Err(tool_error(Error::TooLarge));
        }
        Some(path) => Cow::Owned(ctx.files.read(path)?),
        None => Cow::Borrowed(crate::template::builtin()),
    };
    let images = |src: &str| {
        if larger(ctx.files, src, crate::edit::MAX_IMAGE as u64) {
            return Err("超过 20 MB，请先缩小".to_owned());
        }
        ctx.files
            .read(src)
            .map_err(|_| "读不了：确认路径对、文件还在、在允许读的范围里".into())
    };
    let made = create(&template, &spec, &images, *limits, ctx.cancel).map_err(refused)?;
    ctx.cancel.check()?;

    let check_only = args["check_only"].as_bool().unwrap_or(false);
    let total = spec.pages.len();
    let mut text = if check_only {
        format!("预览「{name}」：{total} 页，核对过了，没有交文件。")
    } else {
        format!("写好了「{name}」：{total} 页，读回来核对过了。文件在附件里，存到哪由用户定。")
    };
    for (i, page) in spec.pages.iter().enumerate() {
        let mut parts: Vec<String> = made
            .items
            .iter()
            .filter(|item| item.index == i)
            .map(|item| format!("{}（{}）", item.name, item.after))
            .collect();
        if page.notes.as_ref().is_some_and(|n| !n.trim().is_empty()) {
            parts.push("备注".into());
        }
        if parts.is_empty() {
            parts.push("没放东西".into());
        }
        let _ = write!(
            text,
            "\n- 第 {} 页，{}：{}",
            i + 1,
            page.layout.trim(),
            parts.join("；")
        );
    }
    for w in &made.warnings {
        let _ = write!(text, "\n提醒：{w}");
    }
    if !made.checks.is_empty() {
        let _ = write!(text, "\n体检（估的）{} 处：", made.checks.len());
        for c in &made.checks {
            let _ = write!(text, "\n- 第 {} 页「{}」：{}", c.page, c.name, c.detail);
        }
    }
    let mut data = json!({
        "name": name,
        "pages_total": total,
        "items": made.items,
        "checks": made.checks,
        "warnings": made.warnings,
    });
    let mut attachments = vec![];
    if check_only {
        data["check_only"] = json!(true);
    } else {
        data["bytes"] = json!(made.bytes.len());
        attachments.push(Attachment {
            filename: name,
            mime_type: MIME.into(),
            content: AttachmentContent::Bytes(made.bytes),
        });
    }
    Ok(Output {
        text,
        data,
        attachments,
        ..Default::default()
    })
}

fn larger(files: &dyn Files, path: &str, limit: u64) -> bool {
    files
        .local_path(path)
        .and_then(|path| std::fs::metadata(path).ok())
        .is_some_and(|m| m.len() > limit)
}

fn refused(e: Refused) -> ToolError {
    let message = if e.reasons.len() > 1 {
        let count = e.reasons.len() + e.more;
        format!("有 {count} 处要改，没有交文件：\n{e}")
    } else {
        e.to_string()
    };
    let (hint, retry) = match e.kind {
        "cancelled" => return ToolError::of("cancelled"),
        "bad_args" => ("照上面逐条改好参数再调用。", true),
        "not_pptx" | "locked" | "unsupported" => (
            "请用户把模板另存成普通的 .pptx，或者不写 template 用自带的。",
            false,
        ),
        // 别的照清单、通用种类里的建议。
        _ => ("", false),
    };
    ToolError::new(e.kind, message, hint, retry)
}

/// 交回的文件名：去掉目录和不能用的字，补上 `.pptx`。
fn file_name(given: &str) -> String {
    let base = given.rsplit(['/', '\\']).next().unwrap_or_default().trim();
    let stem = match base.rsplit_once('.') {
        Some((stem, ext))
            if ["pptx", "potx", "pptm", "ppt"]
                .iter()
                .any(|e| ext.eq_ignore_ascii_case(e)) =>
        {
            stem
        }
        _ => base,
    };
    let stem: String = stem
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .take(60)
        .collect();
    let stem = stem.trim().trim_start_matches('.').trim();
    format!(
        "{}.pptx",
        if stem.is_empty() {
            "演示文稿"
        } else {
            stem
        }
    )
}

#[cfg(test)]
mod tests {
    use super::file_name;

    #[test]
    fn names() {
        for (given, want) in [
            ("a/b/稿子", "稿子.pptx"),
            ("..\\x:y.PPTX", "x_y.pptx"),
            ("v1.2", "v1.2.pptx"),
            (".potx", "演示文稿.pptx"),
        ] {
            assert_eq!(file_name(given), want);
        }
    }
}
