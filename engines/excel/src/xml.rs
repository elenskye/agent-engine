//! XML 小工具（读、写、核对共用）：取属性、转义和反转义、OOXML 字符串里的 `_xHHHH_`。
//! 两棵小元素树：`patch` 记原文位置、按位置换掉一段（图表）；`tree` 整棵重写、没动的照原样（样式表、窗格）。

pub(crate) mod patch;
pub(crate) mod tree;

use quick_xml::events::BytesStart;

/// 属性值（按本地名找，`r:id` 写 `id`），反转义过。
pub(crate) fn attr(e: &BytesStart, key: &str) -> Option<String> {
    e.attributes()
        .flatten()
        .find(|a| AsRef::<str>::as_ref(&a.key.local_name()) == key)
        .and_then(|a| {
            quick_xml::escape::unescape(&a.value)
                .ok()
                .map(|v| v.into_owned())
        })
}

/// 写进 XML 元素的字：转义 `&`、`<`、`>`。
pub(crate) fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// 写进 XML 属性的字：再转义 `"`。
pub(crate) fn esc_attr(s: &str) -> String {
    esc(s).replace('"', "&quot;")
}

/// 元素里的字（读 .xlsx 用）：先照 XML 的规矩把原样的换行（`\r\n`、`\r`）统一成 `\n`，再反转义（`&#13;` 这样写的回车留着）。
/// Excel 会把格子里的换行原样写成 `\r\n`。
pub(crate) fn unescape_text(s: &str) -> String {
    let s = if s.contains('\r') {
        std::borrow::Cow::Owned(s.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        std::borrow::Cow::Borrowed(s)
    };
    quick_xml::escape::unescape(&s).map_or_else(|_| s.to_string(), |c| c.into_owned())
}

/// OOXML 字符串里的 `_xHHHH_`（一个 UTF-16 单元，如 `_x000D_` 是回车）换回字；`_x005F_` 是字面的下划线。
pub(crate) fn ooxml_unescape(s: &str) -> String {
    if !s.contains("_x") {
        return s.to_string();
    }
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut units: Vec<u16> = vec![];
    let mut i = 0;
    let flush = |units: &mut Vec<u16>, out: &mut String| {
        if !units.is_empty() {
            out.push_str(&String::from_utf16_lossy(units));
            units.clear();
        }
    };
    while i < b.len() {
        if b[i] == b'_'
            && i + 7 <= b.len()
            && b[i + 1] == b'x'
            && b[i + 6] == b'_'
            && b[i + 2..i + 6].iter().all(u8::is_ascii_hexdigit)
        {
            let unit = u16::from_str_radix(&s[i + 2..i + 6], 16).unwrap_or(0xFFFD);
            units.push(unit);
            i += 7;
            continue;
        }
        flush(&mut units, &mut out);
        let ch = s[i..].chars().next().unwrap_or('\u{FFFD}');
        out.push(ch);
        i += ch.len_utf8().max(1);
    }
    flush(&mut units, &mut out);
    out
}

/// 只反转义，不动换行：公式、名称、图表里的字照原样写回时用。和 `unescape_text` 分开：那份把原样的换行
/// 统一成 `\n`，用在这里会改掉写回文件的字节。
pub(crate) fn unescape_raw(s: &str) -> String {
    quick_xml::escape::unescape(s).map_or_else(|_| s.to_string(), |c| c.to_string())
}

/// 文字里本来就有的 `_xHHHH_` 前面加 `_x005F`，免得 Excel 读成转义的字。
pub(crate) fn ooxml_escape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut last = 0;
    for (i, _) in s.match_indices("_x") {
        if b.len() >= i + 7 && b[i + 6] == b'_' && b[i + 2..i + 6].iter().all(u8::is_ascii_hexdigit)
        {
            out.push_str(&s[last..i]);
            out.push_str("_x005F");
            last = i;
        }
    }
    out.push_str(&s[last..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes() {
        assert_eq!(unescape_text("a\r\nb\rc&#13;&amp;"), "a\nb\nc\r&");
        assert_eq!(unescape_raw("a\r\nb&amp;"), "a\r\nb&");
        assert_eq!(ooxml_unescape("a_x000D_b_x005F_x000D_"), "a\rb_x000D_");
        assert_eq!(ooxml_unescape("_xD83D__xDE00_!"), "😀!");
        assert_eq!(ooxml_unescape("no_x00escape"), "no_x00escape");
        assert_eq!(ooxml_escape("a_x000D_b"), "a_x005F_x000D_b");
        assert_eq!(esc_attr("<\"&>"), "&lt;&quot;&amp;&gt;");
    }
}
