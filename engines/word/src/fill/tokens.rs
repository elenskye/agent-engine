//! 占位标记和 run：在可编辑的 XML 树（`crate::xml`）上认 `{{…}}`、按字切开 run，让一个标记正好占几个整的 run。
//!
//! 一层「行内容器」（段、超链接、修订的插入、行内内容控件的 `sdtContent`……）只看它直接的 run；套着的容器各算各的，
//! 标记不能跨容器（跨了不认）。字照「读」：`w:t` 的字、`w:tab` 是 `\t`、`w:br` / `w:cr` 是 `\n`、
//! `w:noBreakHyphen` 是 `-`，别的不算字。

use std::sync::OnceLock;

use regex::Regex;

use crate::xml::{El, Node, escape_text, unescape};

/// 一个标记
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Tok {
    Var(String),
    Open(String),
    Inv(String),
    Close(String),
}

impl Tok {
    pub(super) fn key(&self) -> &str {
        match self {
            Tok::Var(k) | Tok::Open(k) | Tok::Inv(k) | Tok::Close(k) => k,
        }
    }

    pub(super) fn shown(&self) -> String {
        match self {
            Tok::Var(k) => format!("{{{{{k}}}}}"),
            Tok::Open(k) => format!("{{{{#{k}}}}}"),
            Tok::Inv(k) => format!("{{{{^{k}}}}}"),
            Tok::Close(k) => format!("{{{{/{k}}}}}"),
        }
    }
}

fn token_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\{\{\s*([#^/]?)\s*([^{}\t\n]+?)\s*\}\}").expect("正则"))
}

/// 字里的标记：（第几个字起、到第几个字前，标记）
pub(super) fn find_tokens(text: &str) -> Vec<(usize, usize, Tok)> {
    let mut out = Vec::new();
    for c in token_re().captures_iter(text) {
        let m = c.get(0).expect("整个");
        let key = c[2].trim().to_string();
        if key.is_empty() {
            continue;
        }
        let tok = match &c[1] {
            "#" => Tok::Open(key),
            "^" => Tok::Inv(key),
            "/" => Tok::Close(key),
            _ => Tok::Var(key),
        };
        let s = text[..m.start()].chars().count();
        let e = s + m.as_str().chars().count();
        out.push((s, e, tok));
    }
    out
}

/// 字里还有没有标记的样子（核对用）
pub(crate) fn tokens_in(text: &str) -> Vec<(String, char)> {
    token_re()
        .captures_iter(text)
        .map(|c| (c[2].trim().to_string(), c[1].chars().next().unwrap_or(' ')))
        .collect()
}

// ---------- 树上的小工具 ----------

pub(super) fn is(el: &El, w: &str, local: &str) -> bool {
    el.prefix() == w && el.local() == local
}

pub(super) fn qn(w: &str, local: &str) -> String {
    format!("{w}:{local}")
}

pub(super) fn child<'a>(el: &'a El, w: &str, local: &str) -> Option<&'a El> {
    el.els().find(|e| is(e, w, local))
}

pub(super) fn child_mut<'a>(el: &'a mut El, w: &str, local: &str) -> Option<&'a mut El> {
    el.els_mut().find(|e| is(e, w, local))
}

/// `w:val`
pub(super) fn val<'a>(el: &'a El, w: &str) -> Option<&'a str> {
    el.attr(&qn(w, "val"))
}

/// `w:t` 里的字
pub(super) fn t_text(t: &El) -> String {
    let mut raw = String::new();
    for c in &t.children {
        if let Node::Raw(s) = c {
            match s
                .strip_prefix("<![CDATA[")
                .and_then(|x| x.strip_suffix("]]>"))
            {
                Some(inner) => raw.push_str(&escape_text(inner)),
                None if s.starts_with("<!--") || s.starts_with("<?") => {}
                None => raw.push_str(s),
            }
        }
    }
    unescape(&raw)
}

/// 一个新的 `w:t`
pub(super) fn new_t(w: &str, text: &str) -> El {
    let mut t = El::new(qn(w, "t")).with_attr("xml:space", "preserve");
    t.children.push(Node::Raw(escape_text(text)));
    t
}

/// run 里一个元素算几个字、是什么字
fn piece_chars(el: &El, w: &str) -> Option<String> {
    if el.prefix() != w {
        return None;
    }
    match el.local() {
        "t" => Some(t_text(el)),
        "tab" => Some("\t".into()),
        "br" | "cr" => Some("\n".into()),
        "noBreakHyphen" => Some("-".into()),
        _ => None,
    }
}

/// run 的字
pub(super) fn run_text(r: &El, w: &str) -> String {
    r.els().filter_map(|e| piece_chars(e, w)).collect()
}

/// 一层行内容器直接的 run 的字，和每个字在第几个子节点里
pub(super) fn own_chars(el: &El, w: &str) -> (String, Vec<usize>) {
    let mut text = String::new();
    let mut at = Vec::new();
    for (i, c) in el.children.iter().enumerate() {
        if let Node::El(e) = c
            && is(e, w, "r")
        {
            for ch in run_text(e, w).chars() {
                text.push(ch);
                at.push(i);
            }
        }
    }
    (text, at)
}

/// 行内容器：段里能套 run 的那几种（删掉的 `w:del`、`w:moveFrom` 不算）
pub(super) fn is_inline_box(el: &El, w: &str) -> bool {
    el.prefix() == w
        && matches!(
            el.local(),
            "hyperlink" | "ins" | "smartTag" | "customXml" | "fldSimple" | "moveTo" | "dir" | "bdo"
        )
}

/// 在第 `at` 个字处切开（落在 run 中间就把 run 切成两个，两半照抄 run 属性），交回是否切了
pub(super) fn split_at(children: &mut Vec<Node>, w: &str, at: usize) {
    let mut seen = 0;
    for i in 0..children.len() {
        let Node::El(e) = &children[i] else { continue };
        if !is(e, w, "r") {
            continue;
        }
        let n = run_text(e, w).chars().count();
        if seen < at && at < seen + n {
            let (a, b) = split_run(e, w, at - seen);
            children[i] = Node::El(a);
            children.insert(i + 1, Node::El(b));
            return;
        }
        seen += n;
        if seen >= at {
            return;
        }
    }
}

/// 把 run 在第 `k` 个字处切成两个
fn split_run(r: &El, w: &str, k: usize) -> (El, El) {
    let mut left = r.clone();
    let mut right = r.clone();
    left.children.clear();
    right.children.clear();
    let mut seen = 0;
    let mut gone = false;
    for c in &r.children {
        let Node::El(e) = c else {
            if gone {
                right.children.push(c.clone());
            } else {
                left.children.push(c.clone());
            }
            continue;
        };
        if is(e, w, "rPr") {
            left.children.push(c.clone());
            right.children.push(c.clone());
            continue;
        }
        let chars = piece_chars(e, w).map(|s| s.chars().collect::<Vec<_>>());
        let n = chars.as_ref().map_or(0, Vec::len);
        if gone {
            right.children.push(c.clone());
        } else if seen + n <= k {
            left.children.push(c.clone());
            seen += n;
            if seen == k && n > 0 {
                gone = true;
            }
        } else {
            // 切在这个 w:t 里
            let chars = chars.unwrap_or_default();
            let off = k - seen;
            let a: String = chars[..off].iter().collect();
            let b: String = chars[off..].iter().collect();
            left.children.push(Node::El(new_t(w, &a)));
            right.children.push(Node::El(new_t(w, &b)));
            gone = true;
        }
    }
    (left, right)
}

/// 一串字写成 run 里的元素：`\n` 换行、`\t` 制表符，XML 里不能有的控制字符去掉
pub(super) fn text_pieces(w: &str, text: &str) -> Vec<Node> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let flush = |out: &mut Vec<Node>, buf: &mut String| {
        if !buf.is_empty() {
            out.push(Node::El(new_t(w, buf)));
            buf.clear();
        }
    };
    let text = text.replace("\r\n", "\n");
    for ch in text.chars() {
        match ch {
            '\n' | '\r' => {
                flush(&mut out, &mut buf);
                out.push(Node::El(El::new(qn(w, "br"))));
            }
            '\t' => {
                flush(&mut out, &mut buf);
                out.push(Node::El(El::new(qn(w, "tab"))));
            }
            c if (c as u32) < 0x20 || matches!(c, '\u{FFFE}' | '\u{FFFF}') => {}
            c => buf.push(c),
        }
    }
    flush(&mut out, &mut buf);
    out
}

/// 照 `like`（一个 run）写一个带 `text` 的新 run：run 属性照抄，内容换掉
pub(super) fn run_like(like: &El, w: &str, text: &str) -> El {
    let mut r = like.clone();
    r.children
        .retain(|c| matches!(c, Node::El(e) if is(e, w, "rPr")));
    r.children.extend(text_pieces(w, text));
    r
}

/// 一个新 run：给 rPr（可以没有）
pub(super) fn new_run(w: &str, rpr: Option<&El>, text: &str) -> El {
    let mut r = El::new(qn(w, "r"));
    if let Some(p) = rpr {
        r.children.push(Node::El(p.clone()));
    }
    r.children.extend(text_pieces(w, text));
    r
}

/// 元素里（往下找）有没有某种
pub(super) fn has_any(el: &El, w: &str, locals: &[&str]) -> bool {
    el.has_descendant(&|e: &El| e.prefix() == w && locals.contains(&e.local()))
}

/// 段落去掉也不丢东西：没有分节、图、域、脚注批注引用、书签、内容控件、公式这类
pub(super) fn droppable(p: &El, w: &str) -> bool {
    !has_any(
        p,
        w,
        &[
            "sectPr",
            "drawing",
            "pict",
            "object",
            "fldChar",
            "fldSimple",
            "footnoteReference",
            "endnoteReference",
            "commentReference",
            "commentRangeStart",
            "commentRangeEnd",
            "bookmarkStart",
            "bookmarkEnd",
            "sdt",
            "sym",
            "ins",
            "del",
        ],
    ) && !p.has_descendant(&|e: &El| e.local() == "oMath" || e.local() == "oMathPara")
}

/// 段里除了字还有图、公式这类看得见的东西
pub(super) fn has_things(p: &El, w: &str) -> bool {
    has_any(p, w, &["drawing", "pict", "object", "sym"])
        || p.has_descendant(&|e: &El| e.local() == "oMath")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_read_all_four_kinds() {
        let got = find_tokens("甲{{ name }}乙{{#items}}{{.}}{{/items}}{{^none}}x{{/none}}{{}}");
        let toks: Vec<Tok> = got.iter().map(|t| t.2.clone()).collect();
        assert_eq!(
            toks,
            vec![
                Tok::Var("name".into()),
                Tok::Open("items".into()),
                Tok::Var(".".into()),
                Tok::Close("items".into()),
                Tok::Inv("none".into()),
                Tok::Close("none".into()),
            ]
        );
        assert_eq!((got[0].0, got[0].1), (1, 11));
    }

    #[test]
    fn a_run_splits_inside_its_text() {
        let doc = crate::xml::parse(
            r#"<w:p xmlns:w="x"><w:r><w:rPr><w:b/></w:rPr><w:t>ab</w:t><w:tab/><w:t>cd</w:t></w:r></w:p>"#,
        )
        .unwrap();
        let mut kids = doc.root.children.clone();
        split_at(&mut kids, "w", 4);
        split_at(&mut kids, "w", 1);
        let texts: Vec<String> = kids
            .iter()
            .filter_map(|n| match n {
                Node::El(e) => Some(run_text(e, "w")),
                _ => None,
            })
            .collect();
        assert_eq!(texts, vec!["a", "b\tc", "d"]);
        let mut root = doc.root.clone();
        root.children = kids;
        let xml = crate::xml::XmlDoc {
            prolog: String::new(),
            root,
            epilog: String::new(),
            ns: Default::default(),
        }
        .to_xml();
        assert_eq!(xml.matches("<w:b/>").count(), 3, "{xml}");
    }
}
