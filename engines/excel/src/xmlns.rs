//! 命名空间前缀（`docs/decisions.md`「复制表和别的程序写的文件」）：别的程序写的部件里，SpreadsheetML 的主命名空间可能绑在前缀上
//! （`<x:worksheet xmlns:x="…/main">`、`<x:row>`）。写入器都按默认命名空间写，要改的部件读进来时先改写成默认
//! 命名空间（元素名去掉前缀、根上声明 `xmlns`），再走原来的写入器；没改的部件按原字节复制，不经这里。
//! 只看根元素：根不带前缀的原样交回（不复制）。属性上的前缀、`mc:Ignorable` 里提到的前缀不动；前缀的声明留着
//! （没用到也不碍事；核对那一份同样留着，两边改写出来的根标签一样）。

use std::borrow::Cow;

/// SpreadsheetML 的主命名空间（transitional）。
pub(crate) const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

/// 认不出的写法：主命名空间带前缀，但默认命名空间（根上或里面的元素上）另有所指，去掉前缀会换了意思。
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Fail;

/// 根元素的开始标签：(名字, 整个标签)。跳过声明、注释、处理指令。
fn root_tag(xml: &str) -> Option<(&str, &str)> {
    let mut i = 0;
    let b = xml.as_bytes();
    loop {
        let lt = i + xml[i..].find('<')?;
        let rest = &xml[lt..];
        if rest.starts_with("<?") {
            i = lt + rest.find("?>")? + 2;
        } else if rest.starts_with("<!--") {
            i = lt + rest.find("-->")? + 3;
        } else if rest.starts_with("<!") {
            i = lt + rest.find('>')? + 1;
        } else {
            let end = lt + tag_end(&xml[lt..])?;
            let name_end = (lt + 1..end)
                .find(|&k| matches!(b[k], b' ' | b'\t' | b'\r' | b'\n' | b'/' | b'>'))
                .unwrap_or(end);
            return Some((&xml[lt + 1..name_end], &xml[lt..end]));
        }
    }
}

/// 从 `<` 起到标签结束的 `>`（含）的长度；属性值里的 `>` 不算。
fn tag_end(s: &str) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (k, &c) in s.as_bytes().iter().enumerate() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == b'"' || c == b'\'' => quote = Some(c),
            None if c == b'>' => return Some(k + 1),
            None => {}
        }
    }
    None
}

/// 一个开始标签里的命名空间声明：(前缀, 地址)，默认命名空间的前缀是空串。一个属性一个属性地走，值里的字不算。
fn declarations(tag: &str) -> Vec<(&str, &str)> {
    let mut out = vec![];
    let mut rest = tag.find(char::is_whitespace).map_or("", |k| &tag[k..]);
    while let Some((key, tail)) = rest.split_once('=') {
        let tail = tail.trim_start();
        let Some(q) = tail.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
            break;
        };
        let Some((value, next)) = tail[1..].split_once(q) else {
            break;
        };
        match key.trim().strip_prefix("xmlns") {
            Some("") => out.push(("", value)),
            Some(p) if p.starts_with(':') => out.push((&p[1..], value)),
            _ => {}
        }
        rest = next;
    }
    out
}

/// 主命名空间带前缀时整份改写成默认命名空间；根不带前缀（或带的不是主命名空间）的原样交回。
pub(crate) fn unprefix(xml: &str) -> Result<Cow<'_, str>, Fail> {
    let Some((root, tag)) = root_tag(xml) else {
        return Ok(Cow::Borrowed(xml));
    };
    let Some((prefix, _)) = root.split_once(':') else {
        return Ok(Cow::Borrowed(xml));
    };
    let decls = declarations(tag);
    if !decls.iter().any(|&(p, uri)| p == prefix && uri == MAIN) {
        return Ok(Cow::Borrowed(xml));
    }
    // 整份里绑在主命名空间上的前缀；同一个前缀别处另有所指、默认命名空间另有所指，都认不出
    let (mut prefixes, mut others) = (vec![prefix], vec![]);
    let mut i = 0;
    while let Some(k) = xml[i..].find('<') {
        let lt = i + k;
        let rest = &xml[lt..];
        if let Some(skip) = skipped(rest) {
            i = lt + skip;
            continue;
        }
        let Some(len) = tag_end(rest) else { break };
        if !rest.starts_with("</") {
            for (p, uri) in declarations(&rest[..len]) {
                if p.is_empty() && uri != MAIN {
                    return Err(Fail);
                }
                let seen = if uri == MAIN {
                    &mut prefixes
                } else {
                    &mut others
                };
                if !p.is_empty() && !seen.contains(&p) {
                    seen.push(p);
                }
            }
        }
        i = lt + len;
    }
    if prefixes.iter().any(|p| others.contains(p)) {
        return Err(Fail);
    }

    let mut out = String::with_capacity(xml.len() + MAIN.len() + 10);
    let mut i = 0;
    let mut root_done = false;
    while let Some(k) = xml[i..].find('<') {
        let lt = i + k;
        out.push_str(&xml[i..lt]);
        let rest = &xml[lt..];
        if let Some(skip) = skipped(rest) {
            out.push_str(&rest[..skip]);
            i = lt + skip;
            continue;
        }
        let Some(len) = tag_end(rest) else {
            out.push_str(rest);
            i = xml.len();
            break;
        };
        let tag = &rest[..len];
        let (open, body) = match tag.strip_prefix("</") {
            Some(b) => ("</", b),
            None => ("<", &tag[1..]),
        };
        let body = match prefixes.iter().find(|p| {
            body.strip_prefix(**p)
                .is_some_and(|rest| rest.starts_with(':'))
        }) {
            Some(p) => &body[p.len() + 1..],
            None => body,
        };
        out.push_str(open);
        if !root_done && open == "<" {
            root_done = true;
            let n = body
                .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
                .unwrap_or(body.len());
            out.push_str(&body[..n]);
            if !decls.iter().any(|(p, _)| p.is_empty()) {
                out.push_str(" xmlns=\"");
                out.push_str(MAIN);
                out.push('"');
            }
            out.push_str(&body[n..]);
        } else {
            out.push_str(body);
        }
        i = lt + len;
    }
    out.push_str(&xml[i..]);
    Ok(Cow::Owned(out))
}

/// 注释、CDATA、处理指令、DOCTYPE：整段跳过的长度。
fn skipped(rest: &str) -> Option<usize> {
    if rest.starts_with("<!--") {
        Some(rest.find("-->").map_or(rest.len(), |k| k + 3))
    } else if rest.starts_with("<![CDATA[") {
        Some(rest.find("]]>").map_or(rest.len(), |k| k + 3))
    } else if rest.starts_with("<?") {
        Some(rest.find("?>").map_or(rest.len(), |k| k + 2))
    } else if rest.starts_with("<!") {
        Some(rest.find('>').map_or(rest.len(), |k| k + 1))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_parts_come_back_borrowed() {
        let xml =
            format!("<?xml version=\"1.0\"?><worksheet xmlns=\"{MAIN}\"><sheetData/></worksheet>");
        assert!(matches!(unprefix(&xml), Ok(Cow::Borrowed(_))));
        // 前缀绑的不是主命名空间
        let xml = "<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"/>";
        assert!(matches!(unprefix(xml), Ok(Cow::Borrowed(_))));
    }

    #[test]
    fn prefixed_elements_lose_the_prefix() {
        let xml = format!(
            "<?xml version=\"1.0\"?>\n<x:worksheet xmlns:x=\"{MAIN}\" xmlns:r=\"R\"><x:sheetData><x:row r=\"1\"><x:c r=\"A1\" t=\"inlineStr\"><x:is><x:t>a &lt;x:b&gt;</x:t></x:is></x:c></x:row><!-- <x:c/> --><x:row/></x:sheetData><x:hyperlinks><x:hyperlink ref=\"A1\" r:id=\"rId1\"/></x:hyperlinks></x:worksheet>"
        );
        let out = unprefix(&xml).unwrap();
        assert_eq!(
            out,
            format!(
                "<?xml version=\"1.0\"?>\n<worksheet xmlns=\"{MAIN}\" xmlns:x=\"{MAIN}\" xmlns:r=\"R\"><sheetData><row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>a &lt;x:b&gt;</t></is></c></row><!-- <x:c/> --><row/></sheetData><hyperlinks><hyperlink ref=\"A1\" r:id=\"rId1\"/></hyperlinks></worksheet>"
            )
        );
    }

    #[test]
    fn attributes_with_gt_and_other_prefixes_stay() {
        let xml = format!(
            "<s:worksheet xmlns:s='{MAIN}' xmlns:mc=\"M\" mc:Ignorable=\"x14ac\"><s:c f=\"a>b\"/><mc:AlternateContent><mc:Choice/></mc:AlternateContent></s:worksheet>"
        );
        let out = unprefix(&xml).unwrap();
        assert!(out.starts_with("<worksheet xmlns=\"{MAIN}\" xmlns:s='{MAIN}' xmlns:mc=\"M\" mc:Ignorable=\"x14ac\">".replace("{MAIN}", MAIN).as_str()));
        assert!(out.contains(
            "<c f=\"a>b\"/><mc:AlternateContent><mc:Choice/></mc:AlternateContent></worksheet>"
        ));
    }

    #[test]
    fn a_default_namespace_meaning_something_else_fails() {
        let xml = format!(
            "<x:worksheet xmlns:x=\"{MAIN}\" xmlns=\"urn:other\"><x:sheetData/></x:worksheet>"
        );
        assert_eq!(unprefix(&xml), Err(Fail));
        let xml = format!(
            "<x:worksheet xmlns:x=\"{MAIN}\"><x:extLst><ext xmlns=\"urn:other\"/></x:extLst></x:worksheet>"
        );
        assert_eq!(unprefix(&xml), Err(Fail));
        // 同一个前缀在里面另有所指
        let xml =
            format!("<x:worksheet xmlns:x=\"{MAIN}\"><x:a xmlns:x=\"urn:other\"/></x:worksheet>");
        assert_eq!(unprefix(&xml), Err(Fail));
        // 先别有所指、里面才绑回主命名空间的也认不出
        let xml = format!(
            "<x:worksheet xmlns:x=\"{MAIN}\"><a xmlns:y=\"urn:other\"/><y:b xmlns:y=\"{MAIN}\"/></x:worksheet>"
        );
        assert_eq!(unprefix(&xml), Err(Fail));
        // 默认命名空间也是主命名空间：照样去掉前缀，不再声明一次
        let xml = format!(
            "<x:worksheet xmlns=\"{MAIN}\" xmlns:x=\"{MAIN}\"><x:sheetData/><cols/></x:worksheet>"
        );
        assert_eq!(
            unprefix(&xml).unwrap(),
            format!(
                "<worksheet xmlns=\"{MAIN}\" xmlns:x=\"{MAIN}\"><sheetData/><cols/></worksheet>"
            )
        );
    }

    #[test]
    fn declarations_are_only_read_from_start_tags() {
        // 正文、注释、CDATA、别的属性的值里写着像声明的字，都不是声明
        for inside in [
            "<x:t>xmlns:x=\"示例\"</x:t>",
            "<x:t>xmlns:x=中文</x:t>",
            "<!-- <a xmlns:x=\"urn:other\"/> --><x:t/>",
            "<x:t><![CDATA[<a xmlns:x=\"urn:other\"/>]]></x:t>",
            "<x:c f=\"a xmlns:x='urn:other'\"/>",
            "<x:c f=\"a xmlns='urn:other'\"/>",
        ] {
            let xml = format!("<x:sst xmlns:x=\"{MAIN}\">{inside}</x:sst>");
            let want = inside.replace("<x:", "<").replace("</x:", "</");
            assert_eq!(
                unprefix(&xml).unwrap(),
                format!("<sst xmlns=\"{MAIN}\" xmlns:x=\"{MAIN}\">{want}</sst>")
            );
        }
    }
}
