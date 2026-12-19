//! 两件写文件的工具共用的：文件名、拒绝怎么说、交回什么。
use crate::{check::Finding, edit::Refused};
use engine_core::call::{Attachment, AttachmentContent, Files, Output, ToolError};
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
                filename: self.name,
                mime_type: MIME.into(),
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

pub(super) fn larger(files: &dyn Files, path: &str, limit: u64) -> bool {
    files
        .local_path(path)
        .and_then(|path| std::fs::metadata(path).ok())
        .is_some_and(|m| m.len() > limit)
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
