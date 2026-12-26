//! 写文件的工具共用的：文件名、拒绝怎么说、交回什么。
use crate::{
    check::Finding,
    edit::{EditItem, Edited, Refused},
};
use engine_core::call::{Attachment, AttachmentContent, Output, ToolError};
use serde_json::{Value, json};
use std::fmt::Write;

const MIME: &str = "application/vnd.openxmlformats-officedocument.presentationml.presentation";

pub(super) struct Written {
    pub name: String,
    pub check_only: bool,
    pub bytes: Vec<u8>,
    pub pages_total: usize,
    pub items: Value,
    pub checks: Vec<Finding>,
    pub warnings: Vec<String>,
}
impl Written {
    /// `text` 是开头和逐条写的；提醒、体检接在后面。
    pub fn output(self, mut text: String) -> Output {
        for w in &self.warnings {
            let _ = write!(text, "\n提醒：{w}");
        }
        if !self.checks.is_empty() {
            let _ = write!(text, "\n体检（估的）{} 处：", self.checks.len());
            for c in &self.checks {
                let _ = write!(text, "\n- 第 {} 页「{}」：{}", c.page, c.name, c.detail);
            }
        }
        let mut data = json!({
            "name": self.name,
            "pages_total": self.pages_total,
            "items": self.items,
            "checks": self.checks,
            "warnings": self.warnings,
        });
        let mut attachments = vec![];
        if self.check_only {
            data["check_only"] = json!(true);
        } else {
            data["bytes"] = json!(self.bytes.len());
            attachments.push(Attachment {
                filename: self.name.clone(),
                mime_type: if self.name.ends_with(".pptm") {
                    "application/vnd.ms-powerpoint.presentation.macroEnabled.12"
                } else {
                    MIME
                }
                .into(),
                content: AttachmentContent::Bytes(self.bytes),
            });
        }
        Output {
            text,
            data,
            attachments,
            ..Default::default()
        }
    }
}

/// 改已有文稿的三件工具交回的：开头，逐条（`line` 写），页码变了的说一句，再接提醒和体检。
pub(super) fn edited(args: &Value, made: Edited, line: fn(&EditItem) -> String) -> Output {
    let given = args["name"].as_str().filter(|n| !n.trim().is_empty());
    let mut name = file_name(given.or(args["file"].as_str()).unwrap_or_default());
    if made.format == crate::Format::Pptm {
        name.pop();
        name.push('m');
    }
    let check_only = args["check_only"].as_bool().unwrap_or(false);
    let total = made.pages_total;
    let count = made.items.len();
    let mut text = if check_only {
        format!("预览「{name}」：{total} 页，改 {count} 处，核对过了，没有交文件。")
    } else {
        format!(
            "改好了「{name}」：{total} 页，改了 {count} 处，没点到的地方核对过没有变。文件在附件里，存到哪由用户定。"
        )
    };
    for item in &made.items {
        let _ = write!(text, "\n- {}", line(item));
    }
    if made.items.iter().any(|item| !item.says.is_empty()) {
        let _ = write!(text, "\n现在一共 {total} 页。");
        if made.renumbered {
            text.push_str("上面没写新页码的，是改之前的页码；体检里的是改完以后的。");
        }
    }
    Written {
        name,
        check_only,
        bytes: made.bytes,
        pages_total: total,
        items: json!(made.items),
        checks: made.checks,
        warnings: made.warnings,
    }
    .output(text)
}

/// 元素、图表改了一处。
pub(super) fn element_line(item: &EditItem) -> String {
    format!(
        "第 {} 页 [{}]：{} → {}",
        item.page,
        item.id.as_deref().unwrap_or_default(),
        item.before,
        item.after
    )
}

/// 清单里有的种类，建议照清单的。
pub(super) fn refused(e: Refused) -> ToolError {
    let message = if e.reasons.len() > 1 {
        let count = e.reasons.len() + e.more;
        format!("有 {count} 处要改，没有交文件：\n{e}")
    } else {
        e.to_string()
    };
    let (hint, retry) = match e.kind {
        "cancelled" => return ToolError::of("cancelled"),
        "bad_args" => ("照上面逐条改好参数再调用。", true),
        _ => ("", false),
    };
    ToolError::new(e.kind, message, hint, retry)
}

/// 交回的文件名：去掉目录和不能用的字，补上 `.pptx`。
pub(super) fn file_name(given: &str) -> String {
    let base = given.rsplit(['/', '\\']).next().unwrap_or_default().trim();
    let stem = match base.rsplit_once('.') {
        Some((stem, ext))
            if ["pptx", "potx", "pptm", "potm", "ppt"]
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
