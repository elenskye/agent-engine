//! 样式表：每种格子样式的数字格式，复制一份换成日期或百分比，写回时接在 `cellXfs` 后面。
use super::*;

/// 普通日期和两位小数百分比的 numFmtId。
pub(super) const FMT_DATE: u32 = 14;
pub(super) const FMT_PERCENT: u32 = 10;

#[derive(Debug, Clone, Default)]
pub(super) struct Styles {
    /// 每个格子样式的 numFmtId 和原 XML。
    pub(super) xfs: Vec<(u32, String)>,
    pub(super) custom: HashMap<u32, String>,
    /// 原有样式数量。
    pub(super) read: usize,
}

/// 自定义格式是不是日期。和 `value::code_kind` 分开：那份另认只有时间的格式、只看第一段，
/// 拿来判断要不要补日期样式会改写出的字节（逐字节对照 Pomelo）。
pub(super) fn is_date_code(code: &str) -> bool {
    let mut plain = String::new();
    let mut chars = code.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                for x in chars.by_ref() {
                    if x == '"' {
                        break;
                    }
                }
            }
            '[' => {
                for x in chars.by_ref() {
                    if x == ']' {
                        break;
                    }
                }
            }
            '\\' => {
                chars.next();
            }
            c => plain.push(c.to_ascii_lowercase()),
        }
    }
    plain != "general" && plain.contains(['y', 'm', 'd', 'h', 's'])
}

impl Styles {
    pub(super) fn parse(xml: &str) -> Result<Styles, String> {
        let mut out = Styles::default();
        let mut r = Reader::from_str(xml);
        let mut in_xfs = false;
        loop {
            let at = r.buffer_position() as usize;
            match r.read_event() {
                Ok(Event::Start(e)) if e.local_name().as_ref() == "cellXfs" => in_xfs = true,
                Ok(Event::End(e)) if e.local_name().as_ref() == "cellXfs" => in_xfs = false,
                Ok(Event::Empty(e)) if e.local_name().as_ref() == "numFmt" => {
                    if let (Some(id), Some(code)) = (
                        attr(&e, "numFmtId").and_then(|v| v.parse().ok()),
                        attr(&e, "formatCode"),
                    ) {
                        out.custom.insert(id, code);
                    }
                }
                Ok(Event::Empty(e)) if in_xfs && e.local_name().as_ref() == "xf" => {
                    let id = attr(&e, "numFmtId")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0);
                    out.xfs
                        .push((id, xml[at..r.buffer_position() as usize].to_string()));
                }
                Ok(Event::Start(e)) if in_xfs && e.local_name().as_ref() == "xf" => {
                    let id = attr(&e, "numFmtId")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0);
                    let end = e.to_end().into_owned();
                    r.read_to_end(end.name()).map_err(|_| bad())?;
                    out.xfs
                        .push((id, xml[at..r.buffer_position() as usize].to_string()));
                }
                Ok(Event::Eof) => break,
                Err(_) => return Err(bad()),
                _ => {}
            }
        }
        out.read = out.xfs.len();
        Ok(out)
    }
    pub(super) fn fmt(&self, s: Option<u32>) -> u32 {
        self.xfs.get(s.unwrap_or(0) as usize).map_or(0, |x| x.0)
    }
    /// 内置号段同 `value::builtin_kind`，自定义的走 `is_date_code`（为什么不合见那里）。
    pub(super) fn is_date(&self, s: Option<u32>) -> bool {
        let id = self.fmt(s);
        matches!(id, 14..=22 | 27..=36 | 45..=47 | 50..=58)
            || self.custom.get(&id).is_some_and(|c| is_date_code(c))
    }
    pub(super) fn is_percent(&self, s: Option<u32>) -> bool {
        let id = self.fmt(s);
        matches!(id, 9 | 10) || self.custom.get(&id).is_some_and(|c| c.contains('%'))
    }
    /// 复制基础样式并替换数字格式，已有相同样式时直接复用。
    pub(super) fn with_fmt(&mut self, base: Option<u32>, fmt: u32) -> Option<u32> {
        let xml = self.xfs.get(base.unwrap_or(0) as usize)?.1.clone();
        let mut r = Reader::from_str(xml.as_str());
        let Ok(Event::Start(e) | Event::Empty(e)) = r.read_event() else {
            return None;
        };
        let start_end = r.buffer_position() as usize;
        let attrs = raw_attrs(&e, &["numFmtId", "applyNumberFormat"]);
        let closes = xml[..start_end].ends_with("/>");
        let tag = e.name().as_ref().to_string();
        let new = format!(
            "<{tag} numFmtId=\"{fmt}\" applyNumberFormat=\"1\"{attrs}{}{}",
            if closes { "/>" } else { ">" },
            &xml[start_end..]
        );
        if let Some(i) = self.xfs.iter().position(|x| x.1 == new) {
            return Some(i as u32);
        }
        self.xfs.push((fmt, new));
        Some(self.xfs.len() as u32 - 1)
    }
}

pub(super) fn with_new_xfs(xml: &str, styles: &Styles) -> String {
    let added: String = styles.xfs[styles.read..]
        .iter()
        .map(|x| x.1.as_str())
        .collect();
    let Some(close) = xml
        .find("</cellXfs>")
        .or_else(|| xml.find(":cellXfs>").and_then(|i| xml[..i].rfind("</")))
    else {
        return xml.to_string();
    };
    let mut out = format!("{}{added}{}", &xml[..close], &xml[close..]);
    if let Some(at) = out.find("cellXfs ")
        && let Some(c) = out[at..].find("count=\"").map(|i| at + i + 7)
        && let Some(e) = out[c..].find('"').map(|i| c + i)
    {
        out.replace_range(c..e, &styles.xfs.len().to_string());
    }
    out
}
