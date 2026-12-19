//! 照原文的字节范围改 XML：只换动到的那一截，别的字节不动。不带 PPT 专属的类型。
use super::esc;
use roxmltree::Node;
use std::ops::Range;

pub(super) type Patch = (Range<usize>, String);

/// 按原文的范围换掉几截。范围不许重叠（`Session` 收集时查过）。
pub(super) fn patch(text: &str, mut patches: Vec<Patch>) -> String {
    // 稳定排序：插在同一处的照加进来的先后；插在一截前面的排在换掉这一截的前面。
    patches.sort_by_key(|(range, _)| (range.start, range.end));
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (range, new) in patches {
        out.push_str(&text[at..range.start]);
        out.push_str(&new);
        at = range.end;
    }
    out.push_str(&text[at..]);
    out
}

/// 最外层符合 `gone` 的元素。
pub(super) fn select<'a, 'i>(
    node: Node<'a, 'i>,
    gone: &dyn Fn(Node<'a, 'i>) -> bool,
    out: &mut Vec<Node<'a, 'i>>,
) {
    for child in node.children().filter(|n| n.is_element()) {
        if gone(child) {
            out.push(child);
        } else {
            select(child, gone, out);
        }
    }
}

/// 去掉符合的元素；一个都没有（或读不出来）是 `None`。
pub(super) fn strip(text: &str, gone: impl Fn(Node<'_, '_>) -> bool) -> Option<String> {
    let doc = roxmltree::Document::parse(text).ok()?;
    let mut found = Vec::new();
    select(doc.root_element(), &|n| gone(n), &mut found);
    let patches: Vec<Patch> = found.iter().map(|n| (n.range(), String::new())).collect();
    (!patches.is_empty()).then(|| patch(text, patches))
}

pub(super) fn kids<'a, 'i>(
    node: Node<'a, 'i>,
    ns: &'static str,
    name: &'static str,
) -> impl Iterator<Item = Node<'a, 'i>> {
    node.children().filter(move |n| n.has_tag_name((ns, name)))
}
pub(super) fn kid<'a, 'i>(
    node: Node<'a, 'i>,
    ns: &'static str,
    name: &'static str,
) -> Option<Node<'a, 'i>> {
    kids(node, ns, name).next()
}

/// 放在 `at` 里面的新元素怎么写名字：前缀（带冒号），和要在新元素上自己声明的。
pub(super) fn qualify(at: Node<'_, '_>, ns: &str, prefix: &str) -> (String, String) {
    match at.namespaces().find(|n| n.uri() == ns) {
        Some(n) => (
            n.name().map_or(String::new(), |p| format!("{p}:")),
            String::new(),
        ),
        None => (
            format!("{prefix}:"),
            format!(r#" xmlns:{prefix}="{}""#, esc(ns)),
        ),
    }
}

/// 名字写到哪、开始标签到哪、是不是 `<a/>`：都是全文里的位置。
pub(super) struct Tag {
    pub name: Range<usize>,
    /// `>`（或 `/>`）之后。
    pub end: usize,
    pub empty: bool,
}
pub(super) fn tag(text: &str, node: Node<'_, '_>) -> Tag {
    let start = node.range().start + 1;
    let bytes = text.as_bytes();
    let mut name = start;
    while !matches!(bytes[name], b' ' | b'\t' | b'\r' | b'\n' | b'/' | b'>') {
        name += 1;
    }
    let mut end = name;
    let mut quote = None;
    // 属性值里可以有 `>`。
    while quote.is_some() || bytes[end] != b'>' {
        match (quote, bytes[end]) {
            (None, b @ (b'"' | b'\'')) => quote = Some(b),
            (Some(q), b) if q == b => quote = None,
            _ => {}
        }
        end += 1;
    }
    Tag {
        name: start..name,
        end: end + 1,
        empty: bytes[end - 1] == b'/',
    }
}

/// 改一个不带前缀的属性；`None` 是去掉。本来就是这样的不动。
pub(super) fn set_attr(
    text: &str,
    node: Node<'_, '_>,
    name: &str,
    value: Option<&str>,
) -> Option<Patch> {
    match (node.attribute_node(name), value) {
        (None, None) => None,
        (Some(old), Some(new)) => {
            (old.value() != new).then(|| (old.range_value(), esc(new).into()))
        }
        (Some(old), None) => {
            let range = old.range();
            let before = &text[..range.start];
            Some((before.trim_end().len()..range.end, String::new()))
        }
        (None, Some(new)) => {
            let at = tag(text, node).name.end;
            Some((at..at, format!(r#" {name}="{}""#, esc(new))))
        }
    }
}

/// 加在一个元素里面的最前（`first`）或最后；是 `<a/>` 的拆开。
pub(super) fn inside(text: &str, node: Node<'_, '_>, first: bool, xml: String) -> Patch {
    let open = tag(text, node);
    if open.empty {
        let name = &text[open.name];
        return (open.end - 2..open.end, format!(">{xml}</{name}>"));
    }
    let at = if first {
        open.end
    } else {
        let range = node.range();
        range.start + text[range].rfind("</").unwrap_or_default()
    };
    (at..at, xml)
}

/// 写好的一个元素放进 `at` 里面：那里没有（或另有所指）的前缀，声明补在它自己身上。
pub(super) fn declare(at: Node<'_, '_>, spaces: &[(&str, &str)], xml: &str) -> String {
    let decl: String = spaces
        .iter()
        .filter(|(prefix, uri)| at.lookup_namespace_uri(Some(prefix)) != Some(uri))
        .map(|(prefix, uri)| format!(r#" xmlns:{prefix}="{}""#, esc(uri)))
        .collect();
    let end = xml.find([' ', '>', '/']).unwrap_or(xml.len());
    format!("{}{decl}{}", &xml[..end], &xml[end..])
}

/// 把一个元素抄到 `dest` 里面：改几处（`patches` 是全文里的位置），可以改名；
/// 外面几层声明、`dest` 那里没有的前缀补在它自己身上。
pub(super) fn copy(
    text: &str,
    node: Node<'_, '_>,
    dest: Node<'_, '_>,
    rename: Option<&str>,
    mut patches: Vec<Patch>,
) -> String {
    let range = node.range();
    let open = tag(text, node);
    if let Some(name) = rename {
        patches.push((open.name.clone(), name.into()));
        if !open.empty {
            let close = range.start + text[range.clone()].rfind("</").unwrap_or_default() + 2;
            patches.push((close..close + open.name.len(), name.into()));
        }
    }
    let mut decl = String::new();
    for ns in node.parent().iter().flat_map(|p| p.namespaces()) {
        let same = |n: Node<'_, '_>| {
            n.namespaces()
                .any(|o| o.name() == ns.name() && o.uri() == ns.uri())
        };
        // 自己身上重新声明过的，写着了，不用补。
        if ns.name() != Some("xml") && same(node) && !same(dest) {
            let name = ns.name().map_or(String::new(), |n| format!(":{n}"));
            decl.push_str(&format!(r#" xmlns{name}="{}""#, esc(ns.uri())));
        }
    }
    if !decl.is_empty() {
        patches.push((open.name.end..open.name.end, decl));
    }
    for (r, _) in &mut patches {
        *r = r.start - range.start..r.end - range.start;
    }
    patch(&text[range], patches)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attributes_are_set_in_place() {
        let text = "<x a = '1'  b=\"a>b\"/>";
        let doc = roxmltree::Document::parse(text).unwrap();
        let root = doc.root_element();
        let after = |p: Option<Patch>| patch(text, p.into_iter().collect());
        assert_eq!(
            after(set_attr(text, root, "a", Some("2"))),
            "<x a = '2'  b=\"a>b\"/>"
        );
        assert_eq!(after(set_attr(text, root, "a", Some("1"))), text);
        assert_eq!(after(set_attr(text, root, "b", None)), "<x a = '1'/>");
        assert_eq!(after(set_attr(text, root, "c", None)), text);
        assert_eq!(
            after(set_attr(text, root, "c", Some("<"))),
            "<x c=\"&lt;\" a = '1'  b=\"a>b\"/>"
        );
        assert!(tag(text, root).empty && tag(text, root).end == text.len());
    }

    #[test]
    fn copies_carry_their_prefixes() {
        let text = r#"<r xmlns:q="u:a"><p xmlns:w="u:w"><q:c w:k="1"><w:d/></q:c></p><to/><to2 xmlns:w="u:other"/></r>"#;
        let doc = roxmltree::Document::parse(text).unwrap();
        let find = |name: &str| {
            doc.descendants()
                .find(|n| n.tag_name().name() == name)
                .unwrap()
        };
        let c = find("c");
        assert_eq!(
            copy(text, c, find("to"), Some("q:e"), vec![]),
            r#"<q:e xmlns:w="u:w" w:k="1"><w:d/></q:e>"#
        );
        assert!(copy(text, c, find("to2"), None, vec![]).contains(r#"xmlns:w="u:w""#));
        assert_eq!(
            copy(text, c, c, None, vec![]),
            r#"<q:c w:k="1"><w:d/></q:c>"#
        );
        assert_eq!(
            qualify(find("to"), "u:a", "a"),
            ("q:".into(), String::new())
        );
        assert_eq!(
            qualify(find("to"), "u:w", "w"),
            ("w:".into(), r#" xmlns:w="u:w""#.into())
        );
    }
}
