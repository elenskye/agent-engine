//! XML 小工具（读、写、核对共用）：取属性、转义和反转义、OOXML 字符串里的 `_xHHHH_`。
//! 三棵小元素树：`el` 只读、整棵读进来（概况列表上的对象）；`patch` 记原文位置、按位置换掉一段（图表）；`tree` 整棵重写、没动的照原样（样式表、窗格）。

pub(crate) mod el;
pub(crate) mod patch;
pub(crate) mod tree;

use quick_xml::events::BytesStart;

/// CT_Worksheet 里直属元素的先后（ECMA-376 §18.3.1.99）。写入器往表里插元素、核对查先后都照它；不照这个先后
/// Excel 打开时会弹修复框。
pub(crate) const WORKSHEET_ORDER: &[&str] = &[
    "sheetPr",
    "dimension",
    "sheetViews",
    "sheetFormatPr",
    "cols",
    "sheetData",
    "sheetCalcPr",
    "sheetProtection",
    "protectedRanges",
    "scenarios",
    "autoFilter",
    "sortState",
    "dataConsolidate",
    "customSheetViews",
    "mergeCells",
    "phoneticPr",
    "conditionalFormatting",
    "dataValidations",
    "hyperlinks",
    "printOptions",
    "pageMargins",
    "pageSetup",
    "headerFooter",
    "rowBreaks",
    "colBreaks",
    "customProperties",
    "cellWatches",
    "ignoredErrors",
    "smartTags",
    "drawing",
    "legacyDrawing",
    "legacyDrawingHF",
    "drawingHF",
    "picture",
    "oleObjects",
    "controls",
    "webPublishItems",
    "tableParts",
    "extLst",
];

/// CT_Workbook 里直属元素的先后（ECMA-376 §18.2.27）。
pub(crate) const WORKBOOK_ORDER: &[&str] = &[
    "fileVersion",
    "fileSharing",
    "workbookPr",
    "workbookProtection",
    "bookViews",
    "sheets",
    "functionGroups",
    "externalReferences",
    "definedNames",
    "calcPr",
    "oleSize",
    "customWorkbookViews",
    "pivotCaches",
    "smartTagPr",
    "smartTagTypes",
    "webPublishing",
    "fileRecoveryPr",
    "webPublishObjects",
    "extLst",
];

/// 一格文字最多多少个 UTF-16 单位（Excel 的上限）。
pub(crate) const MAX_TEXT: usize = 32_767;
/// 公式最多多少个字（Excel 的上限）。
pub(crate) const MAX_FORMULA: usize = 8192;

/// XML 1.0 能存的字：Tab、换行、回车以外的控制字符，和 U+FFFE、U+FFFF 都不行（写进去 Excel 会弹修复框）。
pub(crate) fn xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r') || (c >= ' ' && !matches!(c, '\u{fffe}' | '\u{ffff}'))
}

/// 请求里要写进文件的一段字：只有 XML 能存的字、不超过 32767 个字（一格的上限）。不行交一句原因。
/// 改文件的工具凡是请求能给字符串的地方都先过它。
pub(crate) fn text_ok(s: &str) -> Result<(), String> {
    if let Some(c) = s.chars().find(|c| !xml_char(*c)) {
        return Err(format!(
            "含 XML 存不了的字符（U+{:04X}，控制字符这类），去掉再写",
            c as u32
        ));
    }
    if s.encode_utf16().count() > MAX_TEXT {
        return Err(format!("超过 {MAX_TEXT} 个字"));
    }
    Ok(())
}

/// 要写进文件的公式：只有 XML 能存的字、不超过 8192 个字。
pub(crate) fn formula_ok(f: &str) -> Result<(), String> {
    if let Some(c) = f.chars().find(|c| !xml_char(*c)) {
        return Err(format!(
            "公式里含 XML 存不了的字符（U+{:04X}，控制字符这类）",
            c as u32
        ));
    }
    if f.chars().count() > MAX_FORMULA {
        return Err(format!("公式超过 {MAX_FORMULA} 个字"));
    }
    Ok(())
}

/// 属性值（按本地名找，`r:id` 写 `id`），照 XML 的规矩规范化、反转义过。
pub(crate) fn attr(e: &BytesStart, key: &str) -> Option<String> {
    e.attributes()
        .flatten()
        .find(|a| AsRef::<str>::as_ref(&a.key.local_name()) == key)
        .and_then(|a| attr_value(&a.value))
}

/// 属性值的原文 → 读到的值：照 XML 1.0 §3.3.3，原样的换行、回车、Tab 都算一个空格（`\r\n` 算一个），
/// 再反转义（`&#10;` 这样写的换行留着）。转义写错交 `None`。
pub(crate) fn attr_value(s: &str) -> Option<String> {
    let s = if s.contains(['\n', '\r', '\t']) {
        std::borrow::Cow::Owned(s.replace("\r\n", " ").replace(['\n', '\r', '\t'], " "))
    } else {
        std::borrow::Cow::Borrowed(s)
    };
    quick_xml::escape::unescape(&s).ok().map(|v| v.into_owned())
}

/// 写进 XML 元素的字：转义 `&`、`<`、`>`。
pub(crate) fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// 写进 XML 属性的字：再转义 `"`，换行、回车、Tab 写成字符引用（原样写会被 XML 的属性值规范化成空格）。
pub(crate) fn esc_attr(s: &str) -> String {
    let out = esc(s).replace('"', "&quot;");
    if !out.contains(['\n', '\r', '\t']) {
        return out;
    }
    out.replace('\n', "&#10;")
        .replace('\r', "&#13;")
        .replace('\t', "&#9;")
}

/// 开始标签（写入器拿到的原文）里属性 `key`（不带前缀）的值在哪（引号里面）。
pub(crate) fn value_span(tag: &str, key: &str) -> Option<(usize, usize)> {
    attr_span(tag, key).map(|(_, a, b)| (a, b))
}

/// 属性 `key` 在开始标签里的位置：(属性名前的空白起, 值起, 值止)。
pub(crate) fn attr_span(tag: &str, key: &str) -> Option<(usize, usize, usize)> {
    let bytes = tag.as_bytes();
    for (index, _) in tag.match_indices(key) {
        if index == 0 || !bytes[index - 1].is_ascii_whitespace() {
            continue;
        }
        let rest = tag[index + key.len()..].trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(quote @ ('"' | '\'')) = rest.chars().next() else {
            continue;
        };
        let start = tag.len() - rest.len() + 1;
        let end = tag[start..].find(quote)? + start;
        let mut ws = index;
        while ws > 0 && bytes[ws - 1].is_ascii_whitespace() {
            ws -= 1;
        }
        return Some((ws, start, end));
    }
    None
}

/// 改开始标签里的一个属性：`Some` 换成或加上这个值，`None` 去掉它。
pub(crate) fn set_attr(tag: &str, key: &str, value: Option<&str>) -> String {
    match (attr_span(tag, key), value) {
        (Some((_, a, b)), Some(v)) => format!("{}{}{}", &tag[..a], esc_attr(v), &tag[b..]),
        (Some((ws, _, b)), None) => format!("{}{}", &tag[..ws], &tag[b + 1..]),
        (None, None) => tag.to_string(),
        (None, Some(v)) => {
            let close = if tag.ends_with("/>") {
                tag.len() - 2
            } else {
                tag.len() - 1
            };
            format!(
                "{} {key}=\"{}\"{}",
                &tag[..close],
                esc_attr(v),
                &tag[close..]
            )
        }
    }
}

/// 开始标签里设（`Some`）或去掉（`None`）一个属性。和 `set_attr` 找属性的办法一样，写法不同：换值时
/// 一律写成 `key="…"`（原来的单引号、等号两边的空白不留），加属性前先去掉 `/>` 前的空白。
pub(crate) fn with_attr(tag: &str, key: &str, value: Option<&str>) -> String {
    if let Some((ws, _, b)) = attr_span(tag, key) {
        let s = ws + (tag[ws..].len() - tag[ws..].trim_start().len());
        return match value {
            Some(v) => format!("{}{key}=\"{}\"{}", &tag[..s], esc_attr(v), &tag[b + 1..]),
            None => format!("{}{}", &tag[..ws], &tag[b + 1..]),
        };
    }
    match value {
        None => tag.to_string(),
        Some(v) => {
            let end = if tag.ends_with("/>") {
                tag.len() - 2
            } else {
                tag.len() - 1
            };
            let head = tag[..end].trim_end();
            format!("{head} {key}=\"{}\"{}", esc_attr(v), &tag[end..])
        }
    }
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
    fn what_xml_can_hold() {
        assert!(text_ok("两行\n\t好").is_ok());
        assert!(text_ok("a\u{1}b").unwrap_err().contains("U+0001"));
        assert!(text_ok("\u{fffe}").is_err());
        assert!(text_ok(&"字".repeat(MAX_TEXT + 1)).is_err());
        assert!(formula_ok(&"1+".repeat(4097)).is_err());
        assert!(formula_ok("SUM(A1:A3)").is_ok());
        assert!(formula_ok("\u{b}").is_err());
    }

    #[test]
    fn escapes() {
        assert_eq!(unescape_text("a\r\nb\rc&#13;&amp;"), "a\nb\nc\r&");
        assert_eq!(unescape_raw("a\r\nb&amp;"), "a\r\nb&");
        assert_eq!(ooxml_unescape("a_x000D_b_x005F_x000D_"), "a\rb_x000D_");
        assert_eq!(ooxml_unescape("_xD83D__xDE00_!"), "😀!");
        assert_eq!(ooxml_unescape("no_x00escape"), "no_x00escape");
        assert_eq!(ooxml_escape("a_x000D_b"), "a_x005F_x000D_b");
        assert_eq!(esc_attr("<\"&>"), "&lt;&quot;&amp;&gt;");
        // 属性里的换行、回车、Tab 写成字符引用，读回来还是原样。
        assert_eq!(esc_attr("a\nb\r\tc"), "a&#10;b&#13;&#9;c");
        assert_eq!(unescape_raw(&esc_attr("两\n行")), "两\n行");
        assert_eq!(attr_value(&esc_attr("两\n行")).unwrap(), "两\n行");
        // 原样写的换行读回来是空格（Excel 也这样读）。
        assert_eq!(attr_value("两\r\n行\t!").unwrap(), "两 行 !");
    }
}
