//! 写超链接（`excel_edit` 的 `links`）：表尾 `<hyperlinks>` 里加、换、删一条；外部的网址写进表的关系
//! （`TargetMode="External"`），没人再用的超链接关系去掉。`<hyperlinks>` 没有时按 CT_Worksheet 的先后插入，
//! 一条不剩时去掉。
use super::parts::{LINK_REL, Parts, rel_prefix, tail_tree, tail_with};
use super::*;

/// 表上的一个超链接。
pub(super) struct SheetLink {
    /// `ref` 原文。
    pub(super) at: String,
    /// 认得出的范围 (首列, 首行, 末列, 末行)。
    pub(super) area: Option<(u32, u32, u32, u32)>,
    pub(super) rid: Option<String>,
    /// 原文。
    pub(super) raw: String,
}

/// 表尾里的超链接，照文件里的先后。
pub(super) fn sheet_links(tail: &str) -> Result<Vec<SheetLink>, String> {
    let (root, wrapped, _) = tail_tree(tail)?;
    let Some(list) = root.child("hyperlinks") else {
        return Ok(vec![]);
    };
    Ok(list
        .kids("hyperlink")
        .map(|h| {
            let at = h.attr("ref").unwrap_or_default().to_string();
            SheetLink {
                area: Area::parse(&at.to_ascii_uppercase().replace('$', "")).map(|a| a.bounds()),
                at,
                rid: h.attr("id").map(str::to_string),
                raw: h.raw(&wrapped).to_string(),
            }
        })
        .collect())
}

/// 改的时候一条超链接：(范围, 关系编号, 原文)。
type Entry = (Option<(u32, u32, u32, u32)>, Option<String>, String);

/// 一张表上的超链接改动（`Op::Link`）：改表尾和表的关系。
pub(super) fn write_links(
    sheet: &mut Sheet,
    edits: &[(u32, u32, Option<&NewLink>)],
    parts: &mut Parts<'_, '_>,
) -> Result<(), Fail> {
    if edits.is_empty() {
        return Ok(());
    }
    let p = sheet.pfx.clone();
    let mut list: Vec<Entry> = sheet_links(&sheet.tail)?
        .into_iter()
        .map(|l| (l.area, l.rid, l.raw))
        .collect();
    let old_ids: Vec<String> = list.iter().filter_map(|l| l.1.clone()).collect();
    let mut r = None;
    for &(col, row, link) in edits {
        let here = Some((col, row, col, row));
        let at = list.iter().position(|l| l.0 == here);
        let Some(link) = link else {
            if let Some(k) = at {
                list.remove(k);
            }
            continue;
        };
        let mut attrs = format!(" ref=\"{}\"", cell_name(col, row));
        let mut rid = None;
        if let Some(url) = &link.url {
            let r = match &r {
                Some(r) => r,
                None => r.insert(rel_prefix(&mut sheet.head)?),
            };
            let id = parts.add_rel(&sheet.part, LINK_REL, url, true)?;
            attrs.push_str(&format!(" {r}id=\"{}\"", esc_attr(&id)));
            rid = Some(id);
        }
        if let Some(l) = &link.location {
            attrs.push_str(&format!(" location=\"{}\"", esc_attr(l)));
        }
        if let Some(t) = &link.tip {
            attrs.push_str(&format!(" tooltip=\"{}\"", esc_attr(t)));
        }
        if let Some(d) = &link.display {
            attrs.push_str(&format!(" display=\"{}\"", esc_attr(d)));
        }
        let el = (here, rid, format!("<{p}hyperlink{attrs}/>"));
        match at {
            Some(k) => list[k] = el,
            None => list.push(el),
        }
    }
    let new = if list.is_empty() {
        String::new()
    } else {
        let items: String = list.iter().map(|l| l.2.as_str()).collect();
        format!("<{p}hyperlinks>{items}</{p}hyperlinks>")
    };
    sheet.tail = tail_with(&sheet.tail, "hyperlinks", &new)?;
    sheet.changed = true;
    // 换掉、删掉的超链接用的外部关系：没人再用就去掉。
    let now: Vec<&String> = list.iter().filter_map(|l| l.1.as_ref()).collect();
    let mut gone = vec![];
    for id in old_ids {
        if now.contains(&&id) || gone.contains(&id) {
            continue;
        }
        if parts
            .rel(&sheet.part, &id)?
            .is_some_and(|(ty, _, _)| ty.ends_with("/hyperlink"))
        {
            gone.push(id);
        }
    }
    parts.drop_rels(&sheet.part, &gone)?;
    Ok(())
}

/// 表尾里去掉筛选里的排序状态和表上的 `sortState`（排序以后顺序变了）。
pub(super) fn without_sort_state(tail: &str) -> Result<String, String> {
    let (root, _, shift) = tail_tree(tail)?;
    let mut spans = vec![];
    if let Some(s) = root.child("sortState") {
        spans.push((s.start, s.end));
    }
    if let Some(f) = root.child("autoFilter") {
        for s in f.kids("sortState") {
            spans.push((s.start, s.end));
        }
    }
    let mut out = tail.to_string();
    spans.sort_unstable();
    for (a, b) in spans.into_iter().rev() {
        out.replace_range(a + shift..b + shift, "");
    }
    Ok(out)
}

/// 网址写进关系的 `Target` 之前按 URI 的规矩编码：不用编码的字母数字、`-._~` 和保留字符（`:/?#@!$&'()*+,;=`）
/// 照留，已有的 `%XX` 照留，别的（空格、汉字、`[]{}`、`"`、`<>`、单独的 `%` 这类）按 UTF-8 写成 `%XX`。
pub(super) fn uri(url: &str) -> String {
    let bytes = url.as_bytes();
    let mut out = String::with_capacity(url.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let escaped = b == b'%'
            && bytes.get(i + 1).is_some_and(u8::is_ascii_hexdigit)
            && bytes.get(i + 2).is_some_and(u8::is_ascii_hexdigit);
        if escaped {
            out.push_str(&url[i..i + 3]);
            i += 3;
            continue;
        }
        if b.is_ascii_alphanumeric() || b"-._~:/?#@!$&'()*+,;=".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod uri_tests {
    use super::uri;

    #[test]
    fn urls_are_percent_encoded_once() {
        assert_eq!(
            uri("https://a.example/路径 x?q=1&r=[2]"),
            "https://a.example/%E8%B7%AF%E5%BE%84%20x?q=1&r=%5B2%5D"
        );
        assert_eq!(
            uri("https://a.example/a%20b%zz{}"),
            "https://a.example/a%20b%25zz%7B%7D"
        );
        assert_eq!(
            uri("mailto:someone@example.invalid"),
            "mailto:someone@example.invalid"
        );
    }
}
