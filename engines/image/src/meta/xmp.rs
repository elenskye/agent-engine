//! XMP 按命名空间 URI 读，编辑时只替换相关的字节范围。

use std::ops::Range;

use crate::Error;
use roxmltree::{Document, Node};

pub const AIGC: &str = "http://www.tc260.org.cn/ns/AIGC/1.0/";
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const TIFF: &str = "http://ns.adobe.com/tiff/1.0/";
const EXIF: &str = "http://ns.adobe.com/exif/1.0/";
const NOTE: &str = "http://ns.adobe.com/xmp/note/";

fn unsupported() -> Error {
    Error::MetadataUnsupported("XMP 结构无法编辑".into())
}

fn description(n: Node<'_, '_>) -> bool {
    n.has_tag_name((RDF, "Description")) && n.parent().is_some_and(|p| p.has_tag_name((RDF, "RDF")))
}

fn value_node<'a, 'i>(n: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    if n.attribute((RDF, "parseType")).is_some() {
        return None;
    }
    let mut children = n.children().filter(Node::is_element);
    let Some(child) = children.next() else {
        return Some(n);
    };
    if children.next().is_some()
        || child.tag_name().namespace() != Some(RDF)
        || !matches!(child.tag_name().name(), "Alt" | "Seq" | "Bag")
    {
        return None;
    }
    let li = child.children().find(|c| c.has_tag_name((RDF, "li")))?;
    (!li.children().any(|c| c.is_element())).then_some(li)
}

/// 容器可能附带 JPEG 风格的头、填充或 NUL，只取 XML 包。
pub(crate) fn packet(raw: &[u8]) -> Option<&str> {
    let raw = raw
        .strip_prefix(b"http://ns.adobe.com/xap/1.0/\0")
        .unwrap_or(raw);
    let xml = std::str::from_utf8(raw)
        .ok()?
        .trim_start_matches(|c: char| c == '\u{feff}' || c.is_whitespace())
        .trim_end_matches(|c: char| c == '\0' || c.is_whitespace());
    if let Some(start) = xml.find("<?xpacket begin") {
        let end = xml.rfind("<?xpacket end")?;
        if end < start {
            return None;
        }
        return Some(&xml[start..end + xml[end..].find("?>")? + 2]);
    }
    Some(xml)
}

pub fn aigc_values(xml: &str) -> Result<Vec<String>, Error> {
    let doc = Document::parse(xml.trim_end_matches('\0')).map_err(|_| unsupported())?;
    if doc.descendants().filter(Node::is_element).count() > crate::limits::MAX_XMP_ELEMENTS {
        return Err(unsupported());
    }
    aigc_in(&doc)
}

/// 标识元素里的文字。文字以外的写法（`rdf:resource`、几份 `rdf:li`、空的）搬不了，不能当成空串。
fn mark_text(n: Node<'_, '_>) -> Option<String> {
    let v = value_node(n)?;
    let plain = |n: Node<'_, '_>| {
        n.attributes()
            .all(|a| a.namespace() == Some("http://www.w3.org/XML/1998/namespace"))
    };
    let blank = |n: Node<'_, '_>| {
        n.children()
            .filter(Node::is_text)
            .all(|c| c.text().unwrap_or("").trim().is_empty())
    };
    if !plain(v) {
        return None;
    }
    if v != n {
        let list = v.parent()?;
        if !plain(n)
            || !plain(list)
            || !blank(n)
            || !blank(list)
            || list.children().filter(Node::is_element).count() != 1
        {
            return None;
        }
    }
    let text: String = v
        .children()
        .filter(Node::is_text)
        .filter_map(|c| c.text())
        .collect();
    (!text.trim().is_empty()).then_some(text)
}

/// 解析好的 XML 里的每一处标识原文（SVG 的 `metadata` 也用它读）。读不全就报错，不交空的。
pub(crate) fn aigc_in(doc: &Document<'_>) -> Result<Vec<String>, Error> {
    let mut values = Vec::new();
    for n in doc.descendants().filter(Node::is_element) {
        if let Some(a) = n.attribute((AIGC, "AIGC")) {
            if a.trim().is_empty() {
                return Err(unsupported());
            }
            values.push(a.to_string());
        }
        if n.has_tag_name((AIGC, "AIGC")) {
            values.push(mark_text(n).ok_or_else(unsupported)?);
        }
    }
    Ok(values)
}

/// 序列号、机主名，哪家的命名空间都算（大疆、微软各有自己的）。
fn serial(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.ends_with("serialnumber") || name.ends_with("ownername")
}

fn location(ns: &str, name: &str) -> bool {
    // 名字本身就说清了的不看命名空间：大疆的坐标写在自己的 `GpsLatitude` 里
    if name.get(..3).is_some_and(|s| s.eq_ignore_ascii_case("gps"))
        || serial(name)
        || matches!(
            name,
            "LocationShown"
                | "LocationCreated"
                | "CountryCode"
                | "CountryName"
                | "ProvinceState"
                | "Sublocation"
        )
    {
        return true;
    }
    match ns {
        "http://ns.adobe.com/photoshop/1.0/"
        | "http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/"
        | "http://iptc.org/std/Iptc4xmpExt/2008-02-29/" => {
            matches!(
                name,
                "City" | "State" | "Country" | "Location" | "WorldRegion"
            )
        }
        "http://ns.adobe.com/xap/1.0/" => name == "Thumbnails",
        "http://ns.adobe.com/xap/1.0/g/img/" => true,
        _ => false,
    }
}

enum Action {
    Remove,
    Set(String),
}

pub fn edit(xml: &str, w: u32, h: u32, strip: bool) -> Result<String, Error> {
    let doc = Document::parse(xml.trim_end_matches('\0')).map_err(|_| unsupported())?;
    if doc.descendants().filter(Node::is_element).count() > crate::limits::MAX_XMP_ELEMENTS {
        return Err(unsupported());
    }
    let action = |ns: &str, name: &str| {
        if (strip && location(ns, name)) || (ns == NOTE && name == "HasExtendedXMP") {
            Some(Action::Remove)
        } else {
            match (ns, name) {
                (TIFF, "Orientation") => Some(Action::Set("1".into())),
                (TIFF, "ImageWidth") | (EXIF, "PixelXDimension") => {
                    Some(Action::Set(w.to_string()))
                }
                (TIFF, "ImageLength") | (EXIF, "PixelYDimension") => {
                    Some(Action::Set(h.to_string()))
                }
                _ => None,
            }
        }
    };
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let mut removed_end = 0;
    for n in doc.descendants().filter(Node::is_element) {
        if n.range().start < removed_end {
            continue;
        }
        let name = n.tag_name();
        if let Some(a) = action(name.namespace().unwrap_or(""), name.name()) {
            if !n.parent().is_some_and(description) {
                return Err(unsupported());
            }
            match a {
                Action::Remove => {
                    let structured = matches!(
                        (name.namespace().unwrap_or(""), name.name()),
                        (
                            "http://iptc.org/std/Iptc4xmpExt/2008-02-29/",
                            "LocationShown" | "LocationCreated"
                        ) | ("http://ns.adobe.com/xap/1.0/", "Thumbnails")
                    );
                    if !structured && value_node(n).is_none() {
                        return Err(unsupported());
                    }
                    removed_end = n.range().end;
                    edits.push((n.range(), String::new()));
                    continue;
                }
                Action::Set(v) => {
                    let n = value_node(n).ok_or_else(unsupported)?;
                    let mut texts = n.children().filter(Node::is_text);
                    let text = texts.next().ok_or_else(unsupported)?;
                    if texts.next().is_some() {
                        return Err(unsupported());
                    }
                    edits.push((text.range(), v));
                }
            }
        }
        for a in n.attributes() {
            if let Some(change) = action(a.namespace().unwrap_or(""), a.name()) {
                if !description(n) {
                    return Err(unsupported());
                }
                match change {
                    Action::Remove => edits.push((a.range(), String::new())),
                    Action::Set(v) => edits.push((a.range_value(), v)),
                }
            }
        }
    }
    edits.sort_by_key(|(r, _)| std::cmp::Reverse(r.start));
    let mut out = xml.to_string();
    for (r, value) in edits {
        out.replace_range(r, &value);
    }
    if strip && has_location(&out)? {
        return Err(unsupported());
    }
    Ok(out)
}

pub fn has_location(xml: &str) -> Result<bool, Error> {
    let doc = Document::parse(xml.trim_end_matches('\0')).map_err(|_| unsupported())?;
    Ok(doc.descendants().filter(Node::is_element).any(|n| {
        location(n.tag_name().namespace().unwrap_or(""), n.tag_name().name())
            || n.attributes()
                .any(|a| location(a.namespace().unwrap_or(""), a.name()))
    }))
}

/// 有哪几类要去掉的，属性和 [`has_location`] 一致。
#[cfg(feature = "svg")]
pub(crate) fn private(xml: &str) -> Result<super::private::Private, Error> {
    let doc = Document::parse(xml.trim_end_matches('\0')).map_err(|_| unsupported())?;
    let mut out = super::private::Private::default();
    let mut see = |ns: Option<&str>, name: &str| {
        let ns = ns.unwrap_or("");
        if !location(ns, name) {
        } else if serial(name) {
            out.serial = true;
        } else if ns.starts_with("http://ns.adobe.com/xap/") {
            out.other = true;
        } else {
            out.location = true;
        }
    };
    for n in doc.descendants().filter(Node::is_element) {
        see(n.tag_name().namespace(), n.tag_name().name());
        for a in n.attributes() {
            see(a.namespace(), a.name());
        }
    }
    Ok(out)
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\r', "&#13;")
        .replace('\n', "&#10;")
        .replace('\t', "&#9;")
}

fn property(raw: &str) -> String {
    format!(
        r#"<rdf:Description rdf:about="" xmlns:TC260="{AIGC}" TC260:AIGC="{}"/>"#,
        escape(raw)
    )
}

pub fn minimal(values: &[String]) -> String {
    let props = values.iter().map(|v| property(v)).collect::<String>();
    format!(
        r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?><x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="{RDF}">{props}</rdf:RDF></x:xmpmeta><?xpacket end="w"?>"#
    )
}

pub fn append(xml: &str, raw: &str) -> Result<String, Error> {
    let doc = Document::parse(xml.trim_end_matches('\0')).map_err(|_| unsupported())?;
    let rdf = doc
        .descendants()
        .find(|n| n.has_tag_name((RDF, "RDF")))
        .ok_or_else(unsupported)?;
    let range = rdf.range();
    let end = xml[range.clone()].rfind("</").ok_or_else(unsupported)? + range.start;
    let mut output = xml.to_string();
    // 显式声明 rdf 前缀，原包可能使用别的前缀。
    output.insert_str(
        end,
        &property(raw).replace(
            "<rdf:Description ",
            &format!("<rdf:Description xmlns:rdf=\"{RDF}\" "),
        ),
    );
    Ok(output)
}

pub fn only_aigc(xml: &str) -> bool {
    Document::parse(xml).is_ok_and(|doc| {
        doc.descendants().filter(Node::is_element).all(|n| {
            (n.has_tag_name(("adobe:ns:meta/", "xmpmeta"))
                || n.has_tag_name((RDF, "RDF"))
                || description(n))
                && n.attributes().all(|a| {
                    matches!(
                        (a.namespace(), a.name()),
                        (Some(RDF), "about") | (Some(AIGC), "AIGC")
                    )
                })
        })
    })
}
