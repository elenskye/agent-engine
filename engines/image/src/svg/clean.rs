//! 给 Office 留的矢量：从解析好的树重新写一份干净的 SVG，不交原字节（设计 §7、§9）。
//!
//! 只写白名单里的元素；DTD、处理指令、注释、`metadata`、别的命名空间的元素和属性都不写；`<a>` 写成 `<g>`
//!（文字里是 `<tspan>`），不带链接；实体已展开；内嵌图按解出来的
//! 字节重新编码；根上补全 `xmlns`、`width`、`height`、`viewBox`（缺了 Office 量不出大小）。字体、样式照原样。
//! 写完把结果再过一遍解析关和矢量关，过不了就不交。

use resvg::usvg::roxmltree::{Document, Node};

use super::{Checked, check, inspect, parse_xml, vector_check};
use crate::meta::xmp;
use crate::{Error, limits::SVG_MAX_DEPTH};

const SVG: &str = "http://www.w3.org/2000/svg";
const XLINK: &str = "http://www.w3.org/1999/xlink";
const XML: &str = "http://www.w3.org/XML/1998/namespace";

/// 过了矢量关的 SVG 重新写出来。`size` 是它自己的宽高（96 DPI 的像素），`packet` 是要放进 `metadata` 的 XMP；
/// 每张内嵌图经 `clean` 换成要写的字节，交 `None` 就照原样。
pub(crate) fn vector(
    checked: &Checked,
    size: (f64, f64),
    packet: Option<&str>,
    mut clean: impl FnMut(&[u8]) -> Result<Option<Vec<u8>>, Error>,
) -> Result<String, Error> {
    if vector_check(checked).1 != 0 {
        return Err(Error::UnsafeSvg("没过矢量关".into()));
    }
    let doc = parse_xml(checked.as_str())?;
    let mut swaps = Vec::new();
    for bytes in embedded_images(checked)? {
        if let Some(new) = clean(&bytes)? {
            swaps.push((bytes, new));
        }
    }
    let mut out = String::with_capacity(checked.as_str().len());
    out.push_str(r#"<?xml version="1.0" encoding="UTF-8"?>"#);
    out.push('\n');
    write(
        &mut out,
        doc.root_element(),
        Some((size, packet)),
        &swaps,
        0,
    );
    out.push('\n');
    if vector_check(&check(out.as_bytes())?).1 != 0 {
        return Err(Error::Internal);
    }
    Ok(out)
}

fn write(
    out: &mut String,
    node: Node<'_, '_>,
    root: Option<((f64, f64), Option<&str>)>,
    swaps: &[(Vec<u8>, Vec<u8>)],
    depth: u32,
) {
    let mut name = node.tag_name().name();
    let link = name == "a";
    if link {
        let in_text = node
            .ancestors()
            .skip(1)
            .any(|n| matches!(n.tag_name().name(), "text" | "tspan" | "textPath"));
        name = if in_text { "tspan" } else { "g" };
    }
    let known = inspect::ELEMENTS.contains(&name) || inspect::FILTERS.contains(&name);
    if !known
        || !matches!(node.tag_name().namespace(), None | Some(SVG))
        || name == "metadata"
        || depth > SVG_MAX_DEPTH
    {
        return;
    }
    out.push('<');
    out.push_str(name);
    if let Some(((w, h), _)) = root {
        attribute(out, "xmlns", SVG);
        attribute(out, "xmlns:xlink", XLINK);
        attribute(out, "width", &w.to_string());
        attribute(out, "height", &h.to_string());
        let view = node
            .attribute("viewBox")
            .map_or_else(|| format!("0 0 {w} {h}"), str::to_string);
        attribute(out, "viewBox", &view);
    }
    for a in node.attributes() {
        match (a.namespace(), a.name()) {
            (None, "href") | (Some(XLINK), "href") => {}
            (
                None,
                "target" | "download" | "ping" | "rel" | "hreflang" | "type" | "referrerpolicy",
            ) if link => {}
            (None, "width" | "height" | "viewBox") if root.is_some() => {}
            (None, key) => attribute(out, key, &inspect::strip_comments(a.value())),
            (Some(XML), "space") => attribute(out, "xml:space", a.value()),
            (Some(XML), "lang") => attribute(out, "xml:lang", a.value()),
            _ => {}
        }
    }
    // 两种写法都有时以 SVG 2 的 href 为准；统一写成老版 Office 也认的 xlink:href
    if let Some(href) = node
        .attribute("href")
        .or_else(|| node.attribute((XLINK, "href")))
        .filter(|_| !link)
    {
        attribute(out, "xlink:href", &reference(href.trim(), swaps));
    }
    if !node.has_children() && !matches!(root, Some((_, Some(_)))) {
        out.push_str("/>");
        return;
    }
    out.push('>');
    if let Some((_, Some(packet))) = root {
        out.push_str("<metadata>");
        out.push_str(packet);
        out.push_str("</metadata>");
    }
    if name == "style" {
        text(out, &inspect::strip_comments(&inspect::style_text(node)));
    } else {
        for child in node.children() {
            if child.is_text() {
                text(out, child.text().unwrap_or(""));
            } else if child.is_element() {
                write(out, child, None, swaps, depth + 1);
            }
        }
    }
    out.push_str("</");
    out.push_str(name);
    out.push('>');
}

fn attribute(out: &mut String, key: &str, value: &str) {
    out.push(' ');
    out.push_str(key);
    out.push_str("=\"");
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\t' => out.push_str("&#9;"),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn text(out: &mut String, value: &str) {
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\r' => out.push_str("&#13;"),
            c => out.push(c),
        }
    }
}

/// `#id` 照写；内嵌图按查过的字节（在 `swaps` 里的换成新的）重新编成 base64。
fn reference(value: &str, swaps: &[(Vec<u8>, Vec<u8>)]) -> String {
    match inspect::data_image(value) {
        Some((kind, bytes)) => {
            let mime = match kind {
                inspect::Raster::Png => "image/png",
                inspect::Raster::Jpeg => "image/jpeg",
                inspect::Raster::Gif => "image/gif",
            };
            let new = swaps.iter().find(|(old, _)| *old == bytes);
            let bytes = new.map_or(&bytes, |(_, new)| new);
            format!("data:{mime};base64,{}", base64(bytes))
        }
        None => value.to_string(),
    }
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(TABLE[(n >> (18 - 6 * i)) as usize & 63]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn elements<'a, 'i>(doc: &'a Document<'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    doc.descendants().filter(Node::is_element)
}

/// 内嵌的 PNG、JPEG、GIF 的字节（一样的只交一份）。
pub(crate) fn embedded_images(checked: &Checked) -> Result<Vec<Vec<u8>>, Error> {
    let doc = parse_xml(checked.as_str())?;
    let mut out: Vec<Vec<u8>> = Vec::new();
    for node in elements(&doc) {
        for a in node.attributes().filter(|a| a.name() == "href") {
            if let Some((_, bytes)) = inspect::data_image(a.value().trim())
                && !out.contains(&bytes)
            {
                out.push(bytes);
            }
        }
    }
    Ok(out)
}

/// SVG 自己写的 AIGC 标识（`metadata` 里的 XMP）。
pub(crate) fn metadata_marks(checked: &Checked) -> Result<Vec<String>, Error> {
    xmp::aigc_in(&parse_xml(checked.as_str())?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_pads_every_length() {
        for (raw, coded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
        ] {
            assert_eq!(base64(raw.as_bytes()), coded);
        }
    }

    #[test]
    fn a_comment_cannot_hide_a_reference() {
        // 字符串里的「/*」不是注释：真的 CSS 会取这个地址，写出来的那份必须已经没有它
        let source = r#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"><style>a{b:"/*";fill:url(http://example.com/x);c:"*/"}</style></svg>"#;
        let written = vector(&check(source.as_bytes()).unwrap(), (9.0, 9.0), None, |_| {
            Ok(None)
        })
        .unwrap();
        assert!(!written.contains("example.com"), "{written}");
    }
}
