//! 字：清单里的写法（一行一段、行首缩进是级别、`**粗体**`）读成段，段写成 `a:p`。
use super::{allowed, esc};
use serde::Deserialize;
use std::fmt::Write;

/// 一段。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Line {
    pub level: u8,
    /// 字和粗不粗。
    pub runs: Vec<(String, bool)>,
}
impl Line {
    pub fn plain(&self) -> String {
        self.runs.iter().map(|(s, _)| s.as_str()).collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    Left,
    Center,
    Right,
}
impl Align {
    fn code(self) -> &'static str {
        match self {
            Self::Left => "l",
            Self::Center => "ctr",
            Self::Right => "r",
        }
    }
}

/// 写在字上的格式；`None` 的不写，跟着版式走。
#[derive(Debug, Clone, Default)]
pub(crate) struct Look {
    /// 百分之一磅。
    pub size: Option<u32>,
    pub color: Option<Paint>,
    pub align: Option<Align>,
    /// 写主题的正文字体：不在占位符里的字没有版式可跟。
    pub theme_fonts: bool,
}

/// 一种颜色：主题色（`tx1`、`accent1`）或写死的六位十六进制。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Paint {
    Theme(String),
    Rgb(String),
}
impl Paint {
    /// 清单里的写法；不认得是 `None`。
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        if let Some(hex) = s.strip_prefix('#') {
            return (hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
                .then(|| Self::Rgb(hex.to_ascii_uppercase()));
        }
        Some(Self::Theme(
            match s {
                "text1" => "tx1",
                "text2" => "tx2",
                "bg1" | "bg2" | "accent1" | "accent2" | "accent3" | "accent4" | "accent5"
                | "accent6" => s,
                _ => return None,
            }
            .into(),
        ))
    }
    pub fn xml(&self) -> String {
        match self {
            Self::Theme(role) => {
                format!(r#"<a:solidFill><a:schemeClr val="{role}"/></a:solidFill>"#)
            }
            Self::Rgb(hex) => format!(r#"<a:solidFill><a:srgbClr val="{hex}"/></a:solidFill>"#),
        }
    }
}

/// `levels` 是 false 时行首的缩进只去掉、不当级别（标题、格子）。
pub(crate) fn parse(text: &str, levels: bool) -> Vec<Line> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<_> = text
        .lines()
        .map(|line| {
            let body = line.trim_start_matches([' ', '\t']);
            let lead = &line[..line.len() - body.len()];
            let tabs = lead.matches('\t').count();
            let level = tabs + (lead.len() - tabs) / 2;
            let body: String = body.chars().filter(|c| allowed(*c)).collect();
            Line {
                level: if levels { level.min(4) as u8 } else { 0 },
                runs: bold(&body),
            }
        })
        .collect();
    if lines.is_empty() {
        lines.push(Line {
            level: 0,
            runs: vec![],
        });
    }
    lines
}

/// 拆出两边各两个星号的粗体；配不成对的、里面两头是空格的照原样。
pub(super) fn bold(mut rest: &str) -> Vec<(String, bool)> {
    let mut runs: Vec<(String, bool)> = Vec::new();
    let mut plain = String::new();
    while let Some(at) = rest.find("**") {
        let inner = &rest[at + 2..];
        let end = inner.find("**").filter(|&end| {
            let s = &inner[..end];
            !s.is_empty() && s.trim().len() == s.len()
        });
        if let Some(end) = end {
            plain.push_str(&rest[..at]);
            if !plain.is_empty() {
                runs.push((std::mem::take(&mut plain), false));
            }
            runs.push((inner[..end].into(), true));
            rest = &inner[end + 2..];
        } else {
            plain.push_str(&rest[..at + 2]);
            rest = inner;
        }
    }
    plain.push_str(rest);
    if !plain.is_empty() {
        runs.push((plain, false));
    }
    runs
}

pub(crate) fn east_asian(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(u32::from(c),
            0x1100..=0x11ff | 0x2e80..=0x303f | 0x3040..=0x30ff | 0x3100..=0x31ff | 0x3200..=0x4dbf
            | 0x4e00..=0x9fff | 0xac00..=0xd7af | 0xf900..=0xfaff | 0xfe30..=0xfe4f | 0xff00..=0xffef
            | 0x20000..=0x3ffff)
    })
}

fn props(tag: &str, text: &str, bold: bool, look: &Look) -> String {
    let mut xml = format!("<a:{tag}");
    xml.push_str(if east_asian(text) {
        r#" lang="zh-CN" altLang="en-US""#
    } else {
        r#" lang="en-US""#
    });
    if let Some(size) = look.size {
        let _ = write!(xml, r#" sz="{size}""#);
    }
    if bold {
        xml.push_str(r#" b="1""#);
    }
    let mut inner = look.color.as_ref().map(Paint::xml).unwrap_or_default();
    if look.theme_fonts {
        inner.push_str(r#"<a:latin typeface="+mn-lt"/><a:ea typeface="+mn-ea"/>"#);
    }
    if inner.is_empty() {
        xml.push_str("/>");
    } else {
        let _ = write!(xml, ">{inner}</a:{tag}>");
    }
    xml
}

/// 各段的 `a:p`。
pub(crate) fn paragraphs(lines: &[Line], look: &Look) -> String {
    let mut xml = String::new();
    for line in lines {
        xml.push_str("<a:p>");
        if line.level > 0 || look.align.is_some() {
            xml.push_str("<a:pPr");
            if line.level > 0 {
                let _ = write!(xml, r#" lvl="{}""#, line.level);
            }
            if let Some(align) = look.align {
                let _ = write!(xml, r#" algn="{}""#, align.code());
            }
            xml.push_str("/>");
        }
        for (text, bold) in &line.runs {
            let _ = write!(
                xml,
                "<a:r>{}<a:t>{}</a:t></a:r>",
                props("rPr", text, *bold, look),
                esc(text)
            );
        }
        // 空段占多高看段末的字号。
        if line.runs.is_empty() && (look.size.is_some() || look.theme_fonts) {
            xml.push_str(&props("endParaRPr", "", false, look));
        }
        xml.push_str("</a:p>");
    }
    xml
}
