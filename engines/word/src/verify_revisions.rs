//! 修订的独立看法（1.2.0 第 9 期，设计稿 §12.8）：`word_revise` 写出前核对用，不调写入的代码。
//!
//! - **看法**（[`view`]）：一个故事部件「每条修订照给的决定（接受 / 拒绝）以后」每段的字。插入（`w:ins`、
//!   `w:moveTo`）接受了才看得见，删除（`w:del`、`w:moveFrom`）拒绝了才看得见；段落标记看不见的段和下一段并成一段
//!   （下一段在同一个容器里、中间只有书签这类标记、这一段没有分节符时；不然照旧分开）；行的插入、删除决定整行在不在。
//!   字和「读」的纯文字一样不算公式里的；另数看得见的域、公式、图片、脚注尾注引用。
//! - **修订元素**（[`rev_elements`]）：部件里 `w:` 命名空间、名字在 [`REV_NAMES`] 里的元素，按文档顺序，不算兼容副本
//!   （`mc:Fallback`）和公式控制属性（`m:ctrlPr`）里的。决定按它们在这个列表里的下标给。
//! - **没碰的段**（[`kept`]）：不含要动的修订元素、不在要动的行和表格里、前一段的段落标记不动的段，XML 原样出现在新部件里。

use std::collections::HashMap;

use roxmltree::{Document as Tree, Node, NodeId};

use crate::{NS_A, NS_M, NS_W};

const NS_MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";

/// 算修订的元素名
pub(crate) const REV_NAMES: &[&str] = &[
    "ins",
    "del",
    "moveFrom",
    "moveTo",
    "moveFromRangeStart",
    "moveFromRangeEnd",
    "moveToRangeStart",
    "moveToRangeEnd",
    "rPrChange",
    "pPrChange",
    "sectPrChange",
    "tblPrChange",
    "tcPrChange",
    "trPrChange",
    "tblGridChange",
    "numberingChange",
    "cellIns",
    "cellDel",
    "cellMerge",
];

/// 段和段之间可以夹着的标记（不挡并段）
pub(crate) const MARKERS: &[&str] = &[
    "bookmarkStart",
    "bookmarkEnd",
    "commentRangeStart",
    "commentRangeEnd",
    "moveFromRangeStart",
    "moveFromRangeEnd",
    "moveToRangeStart",
    "moveToRangeEnd",
    "permStart",
    "permEnd",
    "proofErr",
];

fn is(n: &Node, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name && n.tag_name().namespace() == Some(NS_W)
}

pub(crate) fn in_fallback(n: Node) -> bool {
    n.ancestors()
        .any(|a| a.tag_name().name() == "Fallback" && a.tag_name().namespace() == Some(NS_MC))
}

/// 部件里的修订元素，按文档顺序
pub(crate) fn rev_elements<'a, 'i>(tree: &'a Tree<'i>) -> Vec<Node<'a, 'i>> {
    tree.descendants()
        .filter(|n| {
            n.is_element()
                && n.tag_name().namespace() == Some(NS_W)
                && REV_NAMES.contains(&n.tag_name().name())
                && n.parent().is_none_or(|p| p.tag_name().name() != "ctrlPr")
                && !in_fallback(*n)
        })
        .collect()
}

/// 包着字的修订（插入、删除、移动），不是段落标记、行上的标记
fn wraps(n: Node) -> bool {
    matches!(n.tag_name().name(), "ins" | "del" | "moveFrom" | "moveTo")
        && n.parent()
            .is_none_or(|p| !matches!(p.tag_name().name(), "rPr" | "trPr"))
}

fn shows(n: Node, k: usize, accept: &dyn Fn(usize) -> bool) -> bool {
    match n.tag_name().name() {
        "ins" | "moveTo" => accept(k),
        _ => !accept(k),
    }
}

/// 一个部件按决定看到的样子
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct View {
    /// 每段的字（并了的段算一段；整行不在的段不算）
    pub(crate) paras: Vec<String>,
    /// 看得见的域（复杂域的开头、简单域）
    pub(crate) fields: usize,
    pub(crate) math: usize,
    pub(crate) pictures: usize,
    /// 脚注、尾注引用
    pub(crate) notes: usize,
}

struct Ix<'a> {
    keys: HashMap<NodeId, usize>,
    accept: &'a dyn Fn(usize) -> bool,
}

impl Ix<'_> {
    /// 这个东西（字、域、图）在 `p` 里看不看得见：外面包着的修订都放它出来
    fn visible(&self, n: Node, p: Node) -> bool {
        for a in n.ancestors().skip(1) {
            if a == p {
                break;
            }
            if let Some(&k) = self.keys.get(&a.id())
                && wraps(a)
                && !shows(a, k, self.accept)
            {
                return false;
            }
        }
        true
    }

    /// 整行在不在
    fn row_shown(&self, p: Node) -> bool {
        p.ancestors().filter(|a| is(a, "tr")).all(|tr| {
            tr.children()
                .filter(|c| is(c, "trPr"))
                .flat_map(|pr| pr.children())
                .filter(|m| is(m, "ins") || is(m, "del"))
                .all(|m| {
                    self.keys
                        .get(&m.id())
                        .is_none_or(|&k| shows(m, k, self.accept))
                })
        })
    }

    /// 段落标记在不在
    fn mark_shown(&self, p: Node) -> bool {
        p.children()
            .filter(|c| is(c, "pPr"))
            .flat_map(|pr| pr.children().filter(|c| is(c, "rPr")))
            .flat_map(|r| r.children())
            .filter(|m| {
                m.is_element()
                    && matches!(m.tag_name().name(), "ins" | "del" | "moveFrom" | "moveTo")
            })
            .all(|m| {
                self.keys
                    .get(&m.id())
                    .is_none_or(|&k| shows(m, k, self.accept))
            })
    }
}

/// 段落标记没了时和它并的下一段：同一个容器里紧跟着的段（中间只有标记），这一段没有分节符
pub(crate) fn merge_target<'a, 'i>(p: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    let sect = p
        .children()
        .filter(|c| is(c, "pPr"))
        .any(|pr| pr.children().any(|c| is(&c, "sectPr")));
    if sect {
        return None;
    }
    let next = p
        .next_siblings()
        .skip(1)
        .filter(|s| s.is_element())
        .find(|s| {
            !(s.tag_name().namespace() == Some(NS_W) && MARKERS.contains(&s.tag_name().name()))
        })?;
    is(&next, "p").then_some(next)
}

/// 段落自己的东西（不算里面文本框的段、段落属性、兼容副本）
fn own<'a, 'i>(p: Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    p.descendants().skip(1).filter(move |d| {
        d.is_element()
            && d.ancestors()
                .skip(1)
                .find(|a| is(a, "p"))
                .is_some_and(|a| a == p)
            && !d
                .ancestors()
                .any(|a| is(&a, "pPr") && a.parent() == Some(p))
            && !in_fallback(*d)
    })
}

fn index(tree: &Tree) -> HashMap<NodeId, usize> {
    rev_elements(tree)
        .iter()
        .enumerate()
        .map(|(k, n)| (n.id(), k))
        .collect()
}

/// 一个部件按决定看到的样子。`accept(k)`：第 k 个修订元素（[`rev_elements`] 的下标）接受还是拒绝
pub(crate) fn view(xml: &str, accept: &dyn Fn(usize) -> bool) -> Result<View, String> {
    let tree = crate::verify::parse(xml).map_err(|e| e.to_string())?;
    let ix = Ix {
        keys: index(&tree),
        accept,
    };
    let mut out = View::default();
    let mut pending: HashMap<NodeId, String> = HashMap::new();
    for p in tree
        .descendants()
        .filter(|n| is(n, "p") && !in_fallback(*n))
    {
        if !ix.row_shown(p) {
            continue;
        }
        let mut text = pending.remove(&p.id()).unwrap_or_default();
        for d in own(p) {
            if !ix.visible(d, p) {
                continue;
            }
            let ns = d.tag_name().namespace();
            let name = d.tag_name().name();
            if ns == Some(NS_W) {
                match name {
                    "t" | "delText" => text.push_str(d.text().unwrap_or("")),
                    "tab" => text.push('\t'),
                    "br" | "cr" => text.push('\n'),
                    "noBreakHyphen" => text.push('-'),
                    "fldSimple" => out.fields += 1,
                    "fldChar" if d.attribute((NS_W, "fldCharType")) == Some("begin") => {
                        out.fields += 1
                    }
                    "footnoteReference" | "endnoteReference" => out.notes += 1,
                    _ => {}
                }
            } else if ns == Some(NS_M) {
                if name == "oMath" {
                    out.math += 1;
                }
            } else if ns == Some(NS_A) && name == "blip" {
                out.pictures += 1;
            }
        }
        if !ix.mark_shown(p)
            && let Some(next) = merge_target(p)
        {
            pending.insert(next.id(), text);
            continue;
        }
        out.paras.push(text);
    }
    // 要并的下一段没读到（不该有）：照样留着
    let mut rest: Vec<String> = pending.into_values().collect();
    rest.sort();
    out.paras.extend(rest);
    Ok(out)
}

/// 部件里还有几个修订元素
pub(crate) fn count(xml: &str) -> Result<usize, String> {
    let tree = crate::verify::parse(xml).map_err(|e| e.to_string())?;
    Ok(rev_elements(&tree).len())
}

/// 没碰的段原样：旧部件里不含要动的修订元素（`acted(k)`）、不在要动的行和表格里、前一段的段落标记不动的段，
/// XML 按先后原样出现在新部件里。不对交回哪一段
pub(crate) fn kept(old: &str, new: &str, acted: &dyn Fn(usize) -> bool) -> Result<(), String> {
    let tree = crate::verify::parse(old).map_err(|e| e.to_string())?;
    let keys = index(&tree);
    let hit = |n: Node| keys.get(&n.id()).is_some_and(|&k| acted(k));
    let top: Vec<Node> = tree
        .descendants()
        .filter(|n| is(n, "p") && !n.ancestors().skip(1).any(|a| is(&a, "p")))
        .collect();
    let mut at = 0;
    let mut prev_mark = false;
    for (i, p) in top.iter().enumerate() {
        let own_hit = p.descendants().any(hit);
        // 在要动的行里，或者同一张表格里有行要删（整张表格可能没了）
        let table_hit = p.ancestors().filter(|a| is(a, "tbl")).any(|t| {
            t.descendants()
                .filter(|d| is(d, "trPr") || is(d, "tblPr") || is(d, "tblGrid"))
                .any(|pr| pr.descendants().any(hit))
        });
        let mark = p
            .children()
            .filter(|c| is(c, "pPr"))
            .flat_map(|pr| pr.children().filter(|c| is(c, "rPr")))
            .any(|r| r.children().any(hit));
        let touched = own_hit || table_hit || prev_mark;
        prev_mark = mark;
        if touched {
            continue;
        }
        let raw = &old[p.range()];
        match new[at..].find(raw) {
            Some(k) => at += k + raw.len(),
            None => {
                return Err(format!("没动的第 {} 段（按部件里的顺序）XML 变了", i + 1));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;

    fn doc(body: &str) -> String {
        format!(r#"<w:document {W}><w:body>{body}</w:body></w:document>"#)
    }

    #[test]
    fn views_follow_the_decisions() {
        let xml = doc(concat!(
            r#"<w:p><w:r><w:t>a</w:t></w:r><w:ins w:id="1"><w:r><w:t>b</w:t></w:r></w:ins>"#,
            r#"<w:del w:id="2"><w:r><w:delText>c</w:delText></w:r></w:del></w:p>"#,
            r#"<w:p><w:pPr><w:rPr><w:del w:id="3"/></w:rPr></w:pPr><w:r><w:t>d</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:t>e</w:t></w:r></w:p>"#,
        ));
        let all = view(&xml, &|_| true).unwrap();
        assert_eq!(all.paras, ["ab", "de"]);
        let none = view(&xml, &|_| false).unwrap();
        assert_eq!(none.paras, ["ac", "d", "e"]);
        let mixed = view(&xml, &|k| k == 1).unwrap();
        assert_eq!(mixed.paras, ["a", "d", "e"]);
        assert_eq!(count(&xml).unwrap(), 3);
    }

    #[test]
    fn untouched_paragraphs_must_stay() {
        let old = doc(
            r#"<w:p><w:r><w:t>a</w:t></w:r></w:p><w:p><w:ins w:id="1"><w:r><w:t>b</w:t></w:r></w:ins></w:p>"#,
        );
        let good = doc(r#"<w:p><w:r><w:t>a</w:t></w:r></w:p><w:p><w:r><w:t>b</w:t></w:r></w:p>"#);
        let bad = doc(r#"<w:p><w:r><w:t>x</w:t></w:r></w:p><w:p><w:r><w:t>b</w:t></w:r></w:p>"#);
        assert!(kept(&old, &good, &|_| true).is_ok());
        assert!(kept(&old, &bad, &|_| true).is_err());
    }
}
