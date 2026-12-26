//! XML 树：按 URI 归一名称，展开兼容性分支。
use crate::{Error, Result};
use std::collections::HashMap;

// Office Open XML 的命名空间及 PowerPoint 支持的扩展（按任务书实测清单）。
const NS: &[(&str, &str)] = &[
    (
        "p",
        "http://schemas.openxmlformats.org/presentationml/2006/main",
    ),
    ("a", "http://schemas.openxmlformats.org/drawingml/2006/main"),
    (
        "r",
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
    ),
    (
        "c",
        "http://schemas.openxmlformats.org/drawingml/2006/chart",
    ),
    (
        "dgm",
        "http://schemas.openxmlformats.org/drawingml/2006/diagram",
    ),
    (
        "m",
        "http://schemas.openxmlformats.org/officeDocument/2006/math",
    ),
    (
        "mc",
        "http://schemas.openxmlformats.org/markup-compatibility/2006",
    ),
    (
        "ct",
        "http://schemas.openxmlformats.org/package/2006/content-types",
    ),
    (
        "rel",
        "http://schemas.openxmlformats.org/package/2006/relationships",
    ),
    (
        "p14",
        "http://schemas.microsoft.com/office/powerpoint/2010/main",
    ),
    (
        "p15",
        "http://schemas.microsoft.com/office/powerpoint/2012/main",
    ),
    (
        "p16",
        "http://schemas.microsoft.com/office/powerpoint/2015/main",
    ),
    (
        "p16r2",
        "http://schemas.microsoft.com/office/powerpoint/2015/12/main",
    ),
    (
        "p16r3",
        "http://schemas.microsoft.com/office/powerpoint/2016/4/main",
    ),
    (
        "p16r4",
        "http://schemas.microsoft.com/office/powerpoint/2016/8/main",
    ),
    (
        "p16r5",
        "http://schemas.microsoft.com/office/powerpoint/2017/3/main",
    ),
    (
        "p16r6",
        "http://schemas.microsoft.com/office/powerpoint/2017/9/main",
    ),
    (
        "p16r7",
        "http://schemas.microsoft.com/office/powerpoint/2017/12/main",
    ),
    (
        "p159",
        "http://schemas.microsoft.com/office/powerpoint/2015/09/main",
    ),
    (
        "aink",
        "http://schemas.microsoft.com/office/drawing/2016/ink",
    ),
    (
        "a16c",
        "http://schemas.microsoft.com/office/drawing/2016/compatibility",
    ),
    (
        "a16r3",
        "http://schemas.microsoft.com/office/drawing/2016/3/main",
    ),
    (
        "a16r4",
        "http://schemas.microsoft.com/office/drawing/2016/4/main",
    ),
    (
        "a16r5",
        "http://schemas.microsoft.com/office/drawing/2016/5/main",
    ),
    (
        "p188",
        "http://schemas.microsoft.com/office/powerpoint/2018/8/main",
    ),
    (
        "a14",
        "http://schemas.microsoft.com/office/drawing/2010/main",
    ),
    (
        "a16",
        "http://schemas.microsoft.com/office/drawing/2014/main",
    ),
    (
        "a16r2",
        "http://schemas.microsoft.com/office/drawing/2015/06/main",
    ),
    (
        "asvg",
        "http://schemas.microsoft.com/office/drawing/2016/SVG/main",
    ),
    (
        "am3d",
        "http://schemas.microsoft.com/office/drawing/2017/model3d",
    ),
    (
        "cx",
        "http://schemas.microsoft.com/office/drawing/2014/chartex",
    ),
    (
        "cx1",
        "http://schemas.microsoft.com/office/drawing/2015/9/8/chartex",
    ),
    (
        "cx2",
        "http://schemas.microsoft.com/office/drawing/2015/10/21/chartex",
    ),
    (
        "cx3",
        "http://schemas.microsoft.com/office/drawing/2016/5/9/chartex",
    ),
    (
        "cx4",
        "http://schemas.microsoft.com/office/drawing/2016/5/10/chartex",
    ),
    (
        "cx5",
        "http://schemas.microsoft.com/office/drawing/2016/5/11/chartex",
    ),
    (
        "cx6",
        "http://schemas.microsoft.com/office/drawing/2016/5/12/chartex",
    ),
    (
        "cx7",
        "http://schemas.microsoft.com/office/drawing/2016/5/13/chartex",
    ),
    (
        "cx8",
        "http://schemas.microsoft.com/office/drawing/2016/5/14/chartex",
    ),
    (
        "dsp",
        "http://schemas.microsoft.com/office/drawing/2008/diagram",
    ),
    (
        "ac",
        "http://schemas.microsoft.com/office/drawing/2013/main/command",
    ),
    (
        "pc",
        "http://schemas.microsoft.com/office/powerpoint/2013/main/command",
    ),
];
fn prefix(uri: &str) -> Option<&'static str> {
    NS.iter()
        .find_map(|&(p, u)| (u == uri).then_some(p))
        .or_else(|| {
            let suffix = uri.strip_prefix("http://purl.oclc.org/ooxml/")?;
            Some(match suffix {
                "presentationml/main" => "p",
                "drawingml/main" => "a",
                "officeDocument/relationships" => "r",
                "drawingml/chart" => "c",
                "drawingml/diagram" => "dgm",
                "officeDocument/math" => "m",
                _ => return None,
            })
        })
}
const MAX_NAMESPACE: usize = 1024;

fn name(uri: Option<&str>, local: &str, budget: &mut usize) -> Result<String> {
    if uri.is_some_and(|u| u.len() > MAX_NAMESPACE) {
        return Err(Error::TooLarge);
    }
    let len = local.len() + uri.map_or(0, |u| prefix(u).map_or(u.len() + 2, |p| p.len() + 1));
    *budget = budget.checked_sub(len).ok_or(Error::TooLarge)?;
    Ok(match uri {
        None => local.into(),
        Some(u) => match prefix(u) {
            Some(p) => format!("{p}:{local}"),
            None => {
                format!("{{{u}}}{local}")
            }
        },
    })
}

#[derive(Debug)]
pub(crate) struct El {
    pub name: String,
    pub(crate) attrs: HashMap<String, String>,
    pub text: String,
    pub children: Vec<El>,
    pub alternate: bool,
    pub strict: bool,
}
impl El {
    /// PowerPoint 补的默认项要逐项相同。多一个属性、子节点或未识别的兼容分支都算改过。
    pub fn exact(&self, name: &str, attrs: &[(&str, &str)], kids: usize) -> bool {
        self.name == name
            && self.attrs.len() == attrs.len()
            && attrs.iter().all(|(k, v)| self.attr(k) == Some(*v))
            && self.children.len() == kids
            && self.text.trim().is_empty()
            && !self.alternate
    }

    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs.get(key).map(String::as_str)
    }
    pub fn val<T: std::str::FromStr>(&self, key: &str) -> Option<T> {
        self.attr(key)?.parse().ok()
    }
    pub fn percent(&self, key: &str) -> Option<i64> {
        let value = self.attr(key)?;
        if let Some(n) = value.strip_suffix('%') {
            let n = n.parse::<f64>().ok()? * 1000.0;
            return n.is_finite().then(|| n.round() as i64);
        }
        value.parse().ok()
    }
    pub fn flag(&self, key: &str) -> bool {
        matches!(self.attr(key), Some("1" | "true" | "on"))
    }
    pub fn child(&self, name: &str) -> Option<&El> {
        self.children.iter().find(|e| e.name == name)
    }
    pub fn kids<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a El> {
        self.children.iter().filter(move |e| e.name == name)
    }
    pub fn path(&self, names: &[&str]) -> Option<&El> {
        names.iter().try_fold(self, |e, n| e.child(n))
    }
    pub fn descendants(&self) -> impl Iterator<Item = &El> {
        let mut stack = vec![self];
        std::iter::from_fn(move || {
            let e = stack.pop()?;
            stack.extend(e.children.iter().rev());
            Some(e)
        })
    }
}

fn convert<'a, 'input: 'a>(
    node: roxmltree::Node<'a, 'input>,
    alternate: bool,
    depth: usize,
    budget: &mut usize,
) -> Result<Vec<El>> {
    if depth > 256 {
        return Err(Error::Damaged("XML 层次过深".into()));
    }
    let tag = node.tag_name();
    let name = name(tag.namespace(), tag.name(), budget)?;
    if name == "mc:AlternateContent" {
        let choice = node
            .children()
            .filter(|n| n.is_element())
            .find(|n| {
                n.tag_name().namespace().and_then(prefix) == Some("mc")
                    && n.tag_name().name() == "Choice"
                    && n.attribute("Requires").is_some_and(|r| {
                        !r.trim().is_empty()
                            && r.split_whitespace().all(|p| {
                                n.lookup_namespace_uri(Some(p))
                                    .is_some_and(crate::mce::understood)
                            })
                    })
            })
            .or_else(|| {
                node.children().find(|n| {
                    n.is_element()
                        && n.tag_name().namespace().and_then(prefix) == Some("mc")
                        && n.tag_name().name() == "Fallback"
                })
            });
        let mut out = Vec::new();
        if let Some(branch) = choice {
            for child in branch.children().filter(|n| n.is_element()) {
                out.extend(convert(child, true, depth + 1, budget)?);
            }
        }
        return Ok(out);
    }
    *budget = budget
        .checked_sub(std::mem::size_of::<El>())
        .ok_or(Error::TooLarge)?;
    let mut children = Vec::new();
    for child in node.children().filter(|n| n.is_element()) {
        children.extend(convert(child, alternate, depth + 1, budget)?);
    }
    let attrs = node
        .attributes()
        .map(|a| {
            *budget = budget
                .checked_sub(a.value().len() + std::mem::size_of::<(String, String)>())
                .ok_or(Error::TooLarge)?;
            Ok((
                self::name(a.namespace(), a.name(), budget)?,
                a.value().to_owned(),
            ))
        })
        .collect::<Result<_>>()?;
    let text_len = node
        .children()
        .filter(|n| n.is_text())
        .filter_map(|n| n.text())
        .map(str::len)
        .sum();
    *budget = budget.checked_sub(text_len).ok_or(Error::TooLarge)?;
    Ok(vec![El {
        name,
        attrs,
        text: node
            .children()
            .filter(|n| n.is_text())
            .filter_map(|n| n.text())
            .collect(),
        children,
        alternate,
        strict: tag
            .namespace()
            .is_some_and(|s| s.starts_with("http://purl.oclc.org/ooxml/")),
    }])
}
pub(crate) fn decode(bytes: &[u8]) -> Result<std::borrow::Cow<'_, str>> {
    let damaged = || Error::Damaged("XML 无法解析".into());
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        if !bytes.len().is_multiple_of(2) {
            return Err(damaged());
        }
        let little = bytes[0] == 0xff;
        let units: Vec<_> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| {
                if little {
                    u16::from_le_bytes([b[0], b[1]])
                } else {
                    u16::from_be_bytes([b[0], b[1]])
                }
            })
            .collect();
        String::from_utf16(&units)
            .map(Into::into)
            .map_err(|_| damaged())
    } else {
        std::str::from_utf8(bytes)
            .map(|s| s.trim_start_matches('\u{feff}').into())
            .map_err(|_| damaged())
    }
}
pub(crate) fn parse(bytes: &[u8], nodes_left: &mut usize) -> Result<El> {
    parse_budget(bytes, nodes_left, &mut (256 * 1024 * 1024))
}
pub(crate) fn parse_budget(bytes: &[u8], nodes_left: &mut usize, budget: &mut usize) -> Result<El> {
    let damaged = || Error::Damaged("XML 无法解析".into());
    let text = decode(bytes)?;
    let text = text.as_ref();
    // 先流式检查所有分支的深度和节点数，包括未选择的兼容性分支。
    let mut reader = quick_xml::Reader::from_str(text);
    reader.config_mut().expand_empty_elements = true;
    let mut depth = 0usize;
    loop {
        use quick_xml::events::Event;
        match reader.read_event().map_err(|_| damaged())? {
            Event::Start(e) | Event::Empty(e) => {
                *nodes_left = nodes_left.checked_sub(1).ok_or(Error::TooLarge)?;
                if depth >= 256 {
                    return Err(Error::Damaged("XML 层次过深".into()));
                }
                if e.name().as_ref().len() > 1024 {
                    return Err(Error::TooLarge);
                }
                for a in e.attributes() {
                    let a = a.map_err(|_| damaged())?;
                    if (a.key.as_ref() == "xmlns" || a.key.as_ref().starts_with("xmlns:"))
                        && a.value.len() > MAX_NAMESPACE
                    {
                        return Err(Error::TooLarge);
                    }
                    if a.key.as_ref().len() > 1024 {
                        return Err(Error::TooLarge);
                    }
                }
                depth += 1;
            }
            Event::End(_) => {
                depth = depth.checked_sub(1).ok_or_else(damaged)?;
            }
            Event::DocType(_) => return Err(Error::Damaged("XML 带 DTD".into())),
            Event::Eof => break,
            _ => {}
        }
    }
    let doc = roxmltree::Document::parse_with_options(
        text,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 2_000_000,
            ..Default::default()
        },
    )
    .map_err(|_| damaged())?;
    convert(doc.root_element(), false, 0, budget)?
        .pop()
        .ok_or_else(damaged)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f2_expanded_namespace_names_debit_budget() {
        let xml = format!(
            "<root xmlns:x='urn:{}'>{}</root>",
            "x".repeat(512),
            "<x:e x:a='one'/>".repeat(10)
        );
        let mut budget = 2048;
        assert!(matches!(
            parse_budget(xml.as_bytes(), &mut 100, &mut budget),
            Err(Error::TooLarge)
        ));
        assert!(budget < 2048);
        assert!(parse_budget(xml.as_bytes(), &mut 100, &mut 30000).is_ok());
    }
}
