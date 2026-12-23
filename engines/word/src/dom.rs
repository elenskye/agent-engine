//! roxmltree 节点的几个小判断，读、写、核对共用（只是认元素、取属性，不带抽取逻辑：核对的「另一条路」指的是
//! 解析器和抽取各走各的，这几行共用不碍事）。

use roxmltree::Node;

use crate::NS_W;

/// markup-compatibility（`mc:AlternateContent`、`mc:Fallback`）
pub(crate) const NS_MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";

/// W 命名空间里叫 `name` 的元素
pub(crate) fn is(n: &Node, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name && n.tag_name().namespace() == Some(NS_W)
}

/// `ns` 命名空间里叫 `name` 的元素
pub(crate) fn is_ns(n: &Node, ns: &str, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name && n.tag_name().namespace() == Some(ns)
}

/// 第一个叫 `name` 的 W 子元素
pub(crate) fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| is(c, name))
}

/// W 命名空间的属性
pub(crate) fn wattr<'a>(n: Node<'a, '_>, name: &str) -> Option<&'a str> {
    n.attribute((NS_W, name))
}

/// `w:val`
pub(crate) fn wval<'a>(n: Node<'a, '_>) -> Option<&'a str> {
    n.attribute((NS_W, "val"))
}

/// 开关属性（`w:b`、`w:vanish` 这类）开着：没写 `w:val` 或写的不是 0 / false / off / none
pub(crate) fn on(n: Node) -> bool {
    !matches!(wval(n), Some("0" | "false" | "off" | "none"))
}

/// 开关属性的值（`w:default` 这类没写就是关的）写的是开：1 / true / on
pub(crate) fn yes(v: Option<&str>) -> bool {
    matches!(v, Some("1" | "true" | "on"))
}

/// 在 `mc:Fallback`（兼容副本）里
pub(crate) fn in_fallback(n: Node) -> bool {
    n.ancestors().any(|a| is_ns(&a, NS_MC, "Fallback"))
}

/// 元素在原文里的限定名（带前缀，如 `w:p`）
pub(crate) fn qname(src: &str, n: Node) -> String {
    src[n.range().start + 1..]
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != '/' && *c != '>')
        .collect()
}
