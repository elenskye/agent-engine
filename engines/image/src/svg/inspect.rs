//! 解析前的实体展开预算，以及 XML 树的矢量白名单。
use std::collections::HashMap;

use super::{Blocked, Found};
use crate::{Error, limits::*};
use resvg::usvg::roxmltree::{Document, Node};

const XLINK: &str = "http://www.w3.org/1999/xlink";
const XML: &str = "http://www.w3.org/XML/1998/namespace";

/// roxmltree 限制单次实体展开的深度和引用数；这里再限制整份文档的展开量。
/// `PUBLIC` / `SYSTEM` 写的外部 DTD 不取（Illustrator 等常带），交回文件头里要报告的几处
///（外部 DTD、`xml-stylesheet`），和重写矢量时能不能安全丢掉（样式表丢了会变样，不能）；外部实体、参数实体照旧拒。
pub(super) fn check_dtd(xml: &str) -> Result<Vec<(String, bool)>, Error> {
    let invalid = || Error::UnsafeSvg("DTD 格式错误".into());
    let mut notes = Vec::new();
    let mut rest = xml.trim_start();
    loop {
        if let Some(comment) = rest.strip_prefix("<!--") {
            rest = comment
                .split_once("-->")
                .ok_or_else(invalid)?
                .1
                .trim_start();
        } else if let Some(pi) = rest.strip_prefix("<?") {
            let (body, tail) = pi.split_once("?>").ok_or_else(invalid)?;
            if body.starts_with("xml-stylesheet") {
                notes.push(("xml-stylesheet 外部样式表（没取）".into(), false));
            }
            rest = tail.trim_start();
        } else {
            break;
        }
    }
    let Some(dtd) = rest.strip_prefix("<!DOCTYPE") else {
        return Ok(notes);
    };
    let dtd = doctype_header(dtd, &mut notes).ok_or_else(invalid)?;
    if dtd.starts_with('>') {
        return Ok(notes);
    }
    let mut entities = HashMap::new();
    rest = dtd[1..].trim_start();
    while !rest.starts_with(']') {
        if let Some(comment) = rest.strip_prefix("<!--") {
            rest = comment
                .split_once("-->")
                .ok_or_else(invalid)?
                .1
                .trim_start();
            continue;
        }
        // 跳过声明内带引号的内容，避免把实体值里的 > 当作声明结尾。
        let mut quote = None;
        let end = rest
            .char_indices()
            .find_map(|(i, c)| {
                if quote == Some(c) {
                    quote = None;
                } else if quote.is_none() {
                    match c {
                        '\'' | '"' => quote = Some(c),
                        '>' => return Some(i),
                        _ => {}
                    }
                }
                None
            })
            .ok_or_else(invalid)?;
        let declaration = &rest[..end];
        if let Some(entity) = declaration.strip_prefix("<!ENTITY") {
            let entity = entity.trim_start();
            // 参数实体由 DTD 解释器使用，普通 SVG 不需要。
            if entity.starts_with('%') {
                return Err(Error::UnsafeSvg("DTD 参数实体".into()));
            }
            let name_end = entity.find(char::is_whitespace).ok_or_else(invalid)?;
            let name = &entity[..name_end];
            let value = entity[name_end..].trim();
            let q = value.chars().next().ok_or_else(invalid)?;
            if !matches!(q, '\'' | '"') || !value.ends_with(q) || value.len() < 2 {
                return Err(Error::UnsafeSvg("DTD 外部实体".into()));
            }
            entities.entry(name).or_insert(&value[1..value.len() - 1]);
            if entities.len() > 4096 {
                return Err(Error::UnsafeSvg("DTD 实体声明超过 4096 个".into()));
            }
        } else if !declaration.starts_with("<!") && !declaration.starts_with("<?") {
            return Err(invalid());
        }
        rest = rest[end + 1..].trim_start();
    }
    let content = rest
        .strip_prefix(']')
        .ok_or_else(invalid)?
        .trim_start()
        .strip_prefix('>')
        .ok_or_else(invalid)?;
    let mut memo = HashMap::new();
    let (length, _) = expanded_length(content, &entities, &mut memo, 0)?;
    if length > SVG_MAX_BYTES {
        return Err(Error::TooLarge("实体展开后的 SVG 超过 10 MB".into()));
    }
    Ok(notes)
}

/// `<!DOCTYPE` 之后：根名，可选的 `PUBLIC "…" "…"` 或 `SYSTEM "…"`。交回从 `[` 或 `>` 起的剩余部分。
fn doctype_header<'a>(dtd: &'a str, notes: &mut Vec<(String, bool)>) -> Option<&'a str> {
    let rest = dtd.strip_prefix(char::is_whitespace)?.trim_start();
    let name_end = rest.find(|c: char| c.is_whitespace() || c == '[' || c == '>')?;
    if name_end == 0 {
        return None;
    }
    let mut rest = rest[name_end..].trim_start();
    let quoted = |s: &'a str| -> Option<&'a str> {
        let q = s.chars().next().filter(|q| matches!(q, '\'' | '"'))?;
        let close = s[1..].find(q)?;
        Some(s[close + 2..].trim_start())
    };
    let ids = if let Some(tail) = rest.strip_prefix("PUBLIC") {
        Some(quoted(quoted(tail.trim_start())?)?)
    } else if let Some(tail) = rest.strip_prefix("SYSTEM") {
        Some(quoted(tail.trim_start())?)
    } else {
        None
    };
    if let Some(tail) = ids {
        notes.push(("外部 DTD（没取）".into(), true));
        rest = tail;
    }
    (rest.starts_with('[') || rest.starts_with('>')).then_some(rest)
}

fn expanded_length<'a>(
    text: &'a str,
    entities: &HashMap<&'a str, &'a str>,
    memo: &mut HashMap<&'a str, (usize, usize)>,
    depth: usize,
) -> Result<(usize, usize), Error> {
    if depth > 10 {
        return Err(Error::UnsafeSvg("实体展开超过 10 层".into()));
    }
    let mut parts = text.split('&');
    let mut length = parts.next().unwrap_or("").len();
    let mut references = 0;
    for part in parts {
        let replacement = if let Some((name, tail)) = part.split_once(';')
            && let Some(value) = entities.get(name)
        {
            let size = if let Some(size) = memo.get(name) {
                *size
            } else {
                let size = expanded_length(value, entities, memo, depth + 1)?;
                memo.insert(name, size);
                size
            };
            references += size.1 + 1;
            if references > 1_000_000 {
                return Err(Error::UnsafeSvg("实体展开超过 100 万次引用".into()));
            }
            size.0 + tail.len()
        } else {
            part.len() + 1
        };
        length += replacement;
        if length > SVG_MAX_BYTES {
            return Err(Error::TooLarge("实体展开后的 SVG 超过 10 MB".into()));
        }
    }
    Ok((length, references))
}

pub(super) const ELEMENTS: &[&str] = &[
    "svg",
    "g",
    "defs",
    "symbol",
    "use",
    "path",
    "rect",
    "circle",
    "ellipse",
    "line",
    "polyline",
    "polygon",
    "text",
    "tspan",
    "textPath",
    "linearGradient",
    "radialGradient",
    "stop",
    "clipPath",
    "mask",
    "pattern",
    "filter",
    "image",
    "marker",
    "title",
    "desc",
    "metadata",
    "style",
];

pub(super) const FILTERS: &[&str] = &[
    "feDropShadow",
    "feGaussianBlur",
    "feOffset",
    "feBlend",
    "feFlood",
    "feComposite",
    "feMerge",
    "feMergeNode",
    "feTile",
    "feImage",
    "feComponentTransfer",
    "feFuncR",
    "feFuncG",
    "feFuncB",
    "feFuncA",
    "feColorMatrix",
    "feConvolveMatrix",
    "feMorphology",
    "feDisplacementMap",
    "feTurbulence",
    "feDiffuseLighting",
    "feSpecularLighting",
    "feDistantLight",
    "fePointLight",
    "feSpotLight",
];

pub(super) struct Inspection {
    pub blocked: Found,
    pub unsupported: Found,
    pub vector_only: Found,
    /// 画的时候忽略、重写矢量时丢掉的链接，不挡矢量。
    pub links: Found,
}

/// 编辑器自己的命名空间（Inkscape、sodipodi、Illustrator……）：画的时候整棵不理，重写时丢掉。
/// 网页的元素不算，照旧挡。
fn editor_element(node: Node<'_, '_>) -> bool {
    !matches!(
        node.tag_name().namespace(),
        None | Some("http://www.w3.org/2000/svg" | "http://www.w3.org/1999/xhtml")
    )
}

/// 样式里有没有按元素名 `a`、`g`、`tspan` 选的：`<a>` 重写时换了名字，这种样式会跟着变。
fn selects_renamed(css: &str) -> bool {
    let plain = strip_comments(css);
    plain.split('}').any(|rule| {
        let selector = rule.rsplit_once('{').map_or(rule, |(head, _)| head);
        let word = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_');
        let mut before = ' ';
        let mut rest = selector;
        while let Some(start) = rest.find(word) {
            if let Some(c) = rest[..start].chars().last() {
                before = c;
            }
            let tail = &rest[start..];
            let end = tail.find(|c| !word(c)).unwrap_or(tail.len());
            if matches!(&tail[..end], "a" | "g" | "tspan")
                && !matches!(before, '.' | '#' | ':' | '[' | '=' | '"' | '\'')
            {
                return true;
            }
            before = ' ';
            rest = &tail[end..];
        }
        false
    })
}

pub(super) fn inspect(doc: &Document<'_>) -> Result<Inspection, Error> {
    let mut blocked = Found::default();
    let mut unsupported = Found::default();
    let mut vector_only = Found::default();
    let mut links = Found::default();
    let renamed = doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "style")
        .any(|n| selects_renamed(&style_text(n)));
    let mut embedded = 0;
    let mut expanded = 0;
    let mut elements = 0;
    for node in doc.descendants() {
        if node.is_text() {
            expanded += node.text().unwrap_or("").len();
        }
        if !node.is_element() {
            continue;
        }
        elements += 1;
        if elements > SVG_MAX_ELEMENTS {
            return Err(Error::TooLarge("SVG 元素超过 20 万个".into()));
        }
        if node.ancestors().filter(|n| n.is_element()).count() > SVG_MAX_DEPTH as usize {
            return Err(Error::TooLarge("SVG 嵌套超过 64 层".into()));
        }
        // metadata 里的（Illustrator 的 RDF、Inkscape 的版权块）和编辑器自己的元素不画也不进 Office，只计大小
        if editor_element(node)
            || node
                .ancestors()
                .skip(1)
                .any(|a| a.is_element() && (a.tag_name().name() == "metadata" || editor_element(a)))
        {
            expanded += node.attributes().map(|a| a.value().len()).sum::<usize>();
            if expanded > SVG_MAX_BYTES {
                return Err(Error::TooLarge("XML 展开后的文字和属性超过 10 MB".into()));
            }
            continue;
        }
        let name = node.tag_name().name();
        let place = |reason: String| Blocked {
            element: elements,
            reason,
        };
        let svg_ns = matches!(
            node.tag_name().namespace(),
            None | Some("http://www.w3.org/2000/svg")
        );
        if name.starts_with("animate")
            || name == "set"
            || (name.starts_with("fe") && !FILTERS.contains(&name))
        {
            unsupported.push(place(format!("{} 元素", short(name))));
        } else if svg_ns && name == "a" {
            // 重写时换成 g（文字里是 tspan），不带链接
            if renamed {
                vector_only.push(place("a 元素（样式按元素名选）".into()));
            }
        } else if !svg_ns || name == "switch" {
            // 画的时候网页元素不理、switch 会挑一支，写进 Office 都说不准
            vector_only.push(place(format!("{} 元素", short(name))));
        } else if !ELEMENTS.contains(&name) && !FILTERS.contains(&name) {
            blocked.push(place(format!("{} 元素", short(name))));
        }
        for attr in node.attributes() {
            expanded += attr.value().len();
            if expanded > SVG_MAX_BYTES {
                return Err(Error::TooLarge("XML 展开后的文字和属性超过 10 MB".into()));
            }
            let key = attr.name();
            let value = attr.value();
            // 编辑器自己的属性重写时丢掉；叫 href 的照旧查
            if !matches!(attr.namespace(), None | Some(XLINK | XML)) && key != "href" {
                continue;
            }
            if key.to_ascii_lowercase().starts_with("on") {
                blocked.push(place(format!("{} 属性", short(key))));
            }
            if attr.namespace() == Some(XML) && key == "base" {
                if !value.trim().is_empty() {
                    blocked.push(place("xml:base 外部基准地址".into()));
                }
            } else if key == "href" {
                if let Some(reason) = reference(value, name == "image", &mut embedded)? {
                    let found = place(format!("href {reason}"));
                    if svg_ns && name == "a" {
                        links.push(found);
                    } else {
                        blocked.push(found);
                    }
                }
            } else {
                css(value, &mut embedded, &mut blocked, elements)?;
            }
        }
        if name == "style" {
            let css_text = style_text(node);
            css(&css_text, &mut embedded, &mut blocked, elements)?;
        }
    }
    if expanded > SVG_MAX_BYTES {
        return Err(Error::TooLarge("XML 展开后的文字和属性超过 10 MB".into()));
    }
    Ok(Inspection {
        blocked,
        unsupported,
        vector_only,
        links,
    })
}

fn short(value: &str) -> String {
    value.chars().take(80).collect()
}

fn reference(value: &str, image: bool, embedded: &mut usize) -> Result<Option<String>, Error> {
    let value = value.trim();
    if value.starts_with('#') && value.len() > 1 && !image {
        return Ok(None);
    }
    if value
        .get(..5)
        .is_some_and(|p| p.eq_ignore_ascii_case("data:"))
    {
        // 编码长度本身受 SVG 文件上限；按解码后的数据量累计。
        if let Some((kind, bytes)) = data_image(value) {
            *embedded += bytes.len();
            if *embedded > SVG_MAX_EMBEDDED_BYTES {
                return Err(Error::TooLarge("SVG 内嵌数据合计超过 20 MB".into()));
            }
            if let Some((w, h)) = raster_size(kind, &bytes) {
                if !size_allowed(w, h) {
                    return Err(Error::TooLarge("内嵌图片像素超过上限".into()));
                }
                return Ok(None);
            }
        }
        return Ok(Some("内嵌数据（仅支持 PNG、JPEG、GIF）".into()));
    }
    if let Some((scheme, tail)) = value.split_once("://")
        && matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https")
    {
        let host = tail.split(['/', '?', '#']).next().unwrap_or("");
        let host = host.rsplit('@').next().unwrap_or("");
        return Ok(Some(format!("外链 {}", short(host))));
    }
    if let Some(tail) = value.strip_prefix("//") {
        let host = tail.split(['/', '?', '#']).next().unwrap_or("");
        return Ok(Some(format!(
            "外链 {}",
            short(host.rsplit('@').next().unwrap_or(""))
        )));
    }
    Ok(Some("本机文件或其他外部引用".into()))
}

/// `style` 元素里的样式文字。
pub(super) fn style_text(node: Node<'_, '_>) -> String {
    node.children().filter_map(|child| child.text()).collect()
}

/// 去掉 CSS 注释。检查的和写进干净 SVG 的是同一份结果，注释里藏不了没查过的引用。
pub(super) fn strip_comments(value: &str) -> String {
    let mut plain = String::with_capacity(value.len());
    let mut rest = value;
    while let Some((before, after)) = rest.split_once("/*") {
        plain.push_str(before);
        rest = after.split_once("*/").map_or("", |(_, tail)| tail);
    }
    plain.push_str(rest);
    plain
}

/// CSS 的引用既可能出现在属性，也可能在 style 元素。转义的 CSS 拒绝留矢量，
/// 避免无法识别的引用写法进入 Office；绘图仍由 usvg 的资源解析器处理。
fn css(
    value: &str,
    embedded: &mut usize,
    blocked: &mut Found,
    element: usize,
) -> Result<(), Error> {
    let mut report = |reason| blocked.push(Blocked { element, reason });
    if value.contains('\\') {
        report("CSS 转义写法".into());
    }
    let plain = strip_comments(value);
    let lower = plain.to_ascii_lowercase();
    // 不经 url() 也能写地址的两种函数
    for name in ["image-set(", "src("] {
        if lower.contains(name) {
            report(format!("CSS {name})"));
        }
    }
    let mut cursor = 0;
    while cursor < lower.len() {
        let tail = &lower[cursor..];
        let pos = tail.find("url(");
        let import = tail.find("@import");
        if let Some(i) = import
            && pos.is_none_or(|p| i < p)
        {
            let start = cursor + i + 7;
            let value = plain[start..].trim_start();
            if let Some(q) = value.chars().next().filter(|q| matches!(q, '\'' | '"')) {
                let href = value[1..].split(q).next().unwrap_or("");
                let reason = reference(href, false, embedded)?.unwrap_or("样式导入".into());
                report(format!("CSS @import {reason}"));
            } else {
                report("CSS @import".into());
            }
            cursor = start;
            continue;
        }
        let Some(pos) = pos else { break };
        let start = cursor + pos + 4;
        let href = plain[start..]
            .split(')')
            .next()
            .unwrap_or("")
            .trim()
            .trim_matches(['\'', '"']);
        if let Some(reason) = reference(href, false, embedded)? {
            report(format!("CSS url() {reason}"));
        }
        cursor = start
            + plain[start..]
                .find(')')
                .map_or(plain.len() - start, |i| i + 1);
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) enum Raster {
    Png,
    Jpeg,
    Gif,
}

pub(super) fn raster_kind(mime: &str, bytes: &[u8]) -> Option<Raster> {
    match mime.to_ascii_lowercase().as_str() {
        "image/png" if bytes.starts_with(b"\x89PNG\r\n\x1a\n") => Some(Raster::Png),
        "image/jpeg" | "image/jpg" if bytes.starts_with(&[0xff, 0xd8]) => Some(Raster::Jpeg),
        "image/gif" if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") => {
            Some(Raster::Gif)
        }
        _ => None,
    }
}

// 只检查图头，不分配像素，svg feature 不依赖 codecs。
pub(super) fn raster_size(kind: Raster, bytes: &[u8]) -> Option<(u32, u32)> {
    let be16 = |i| {
        Some(u32::from(u16::from_be_bytes(
            bytes.get(i..i + 2)?.try_into().ok()?,
        )))
    };
    let le16 = |i| {
        Some(u32::from(u16::from_le_bytes(
            bytes.get(i..i + 2)?.try_into().ok()?,
        )))
    };
    let be32 = |i| Some(u32::from_be_bytes(bytes.get(i..i + 4)?.try_into().ok()?));
    match kind {
        Raster::Png => {
            if bytes.get(12..16)? != b"IHDR" {
                return None;
            }
            Some((be32(16)?, be32(20)?))
        }
        Raster::Gif => {
            let canvas = (le16(6)?, le16(8)?);
            if !size_allowed(canvas.0, canvas.1) {
                return Some(canvas);
            }
            let flags = *bytes.get(10)?;
            let mut at = 13;
            if flags & 0x80 != 0 {
                at += 3 * (2usize << (flags & 7));
            }
            loop {
                match *bytes.get(at)? {
                    0x2c => return Some((le16(at + 5)?, le16(at + 7)?)),
                    0x21 => {
                        at += 2;
                        loop {
                            let n = usize::from(*bytes.get(at)?);
                            at += n + 1;
                            if n == 0 {
                                break;
                            }
                        }
                    }
                    _ => return None,
                }
            }
        }
        Raster::Jpeg => {
            let mut i = 2;
            while bytes.get(i) == Some(&0xff) {
                i += 1;
                while bytes.get(i) == Some(&0xff) {
                    i += 1;
                }
                let marker = *bytes.get(i)?;
                i += 1;
                if matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
                    return Some((be16(i + 5)?, be16(i + 3)?));
                }
                if marker == 0xda || marker == 0xd9 {
                    return None;
                }
                let length = be16(i)? as usize;
                if length < 2 {
                    return None;
                }
                i += length;
            }
            None
        }
    }
}

pub(super) fn size_allowed(w: u32, h: u32) -> bool {
    w > 0
        && h > 0
        && w <= MAX_EDGE
        && h <= MAX_EDGE
        && u64::from(w) * u64::from(h) <= MAX_OUTPUT_PIXELS
}

/// data URL 只认三个明确的 MIME，解码后再按图头确认。
pub(super) fn data_image(value: &str) -> Option<(Raster, Vec<u8>)> {
    let (header, payload) = value.get(5..)?.split_once(',')?;
    let mime = header.split(';').next()?;
    let mut decoded = Vec::with_capacity(payload.len());
    let mut chars = payload.bytes();
    while let Some(b) = chars.next() {
        if b == b'%' {
            let high = (chars.next()? as char).to_digit(16)?;
            let low = (chars.next()? as char).to_digit(16)?;
            decoded.push((high * 16 + low) as u8);
        } else {
            decoded.push(b);
        }
    }
    if header.to_ascii_lowercase().ends_with(";base64") {
        let mut out = Vec::with_capacity(decoded.len() / 4 * 3);
        let mut bits = 0u32;
        let mut count = 0;
        for b in decoded {
            let n = match b {
                b'A'..=b'Z' => b - b'A',
                b'a'..=b'z' => b - b'a' + 26,
                b'0'..=b'9' => b - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' => break,
                b if b.is_ascii_whitespace() => continue,
                _ => return None,
            };
            bits = (bits << 6) | u32::from(n);
            count += 6;
            if count >= 8 {
                count -= 8;
                out.push((bits >> count) as u8);
            }
        }
        decoded = out;
    }
    Some((raster_kind(mime, &decoded)?, decoded))
}
