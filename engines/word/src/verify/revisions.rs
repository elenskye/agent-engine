//! 修订的独立看法（设计稿 §12.8）：`word_revise` 写出前核对用，不调写入的代码。
//!
//! - **看法**（[`view`]）：一个故事部件「每条修订照给的决定（接受 / 拒绝）以后」每段的字。插入（`w:ins`、
//!   `w:moveTo`）接受了才看得见，删除（`w:del`、`w:moveFrom`）拒绝了才看得见；段落标记看不见的段和下一段并成一段
//!   （下一段在同一个容器里、中间只有书签这类标记、这一段没有分节符时；不然照旧分开），排在第一段原来的位置
//!   （真并了以后第一段里的文本框也在这一段里面，它的段排在后面）；行的插入、删除决定整行在不在。
//!   字和「读」的纯文字一样不算公式里的（Word 在公式里换行也写 `w:br`），另数公式里的个数；另数看得见的域、公式、
//!   图片、脚注尾注引用。
//! - **修订元素**（[`rev_elements`]）：部件里 `w:` 命名空间、名字在 [`REV_NAMES`] 里的元素，按文档顺序，不算兼容副本
//!   （`mc:Fallback`）和公式控制属性（`m:ctrlPr`）里的。决定按它们在这个列表里的下标给。
//! - **没碰的段**（[`kept`]）：不含要动的修订元素、不在要动的行和表格里、前一段的段落标记不动的段，XML 原样出现在新部件里。

use std::collections::HashMap;

use roxmltree::{Document as Tree, Node, NodeId};

pub(crate) use crate::dom::in_fallback;
use crate::dom::is;
use crate::{NS_A, NS_M, NS_W};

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

/// 包着字的修订（插入、删除、移动），不是段落标记、行上的标记。「全部接受 / 全部拒绝」的看法都认它
/// （这里的 [`view`]、`compare::check::view`、读修订的 `revisions` 取字）
pub(crate) fn wraps(n: Node) -> bool {
    n.is_element()
        && n.tag_name().namespace() == Some(NS_W)
        && matches!(n.tag_name().name(), "ins" | "del" | "moveFrom" | "moveTo")
        && n.parent()
            .is_none_or(|p| !matches!(p.tag_name().name(), "rPr" | "trPr"))
}

/// 修订元素 `n` 包着的东西在接受（`accept`）或拒绝以后看不看得见：插入、移到的接受了才在，删除、移走的拒绝了才在
pub(crate) fn shown(n: Node, accept: bool) -> bool {
    match n.tag_name().name() {
        "ins" | "moveTo" => accept,
        _ => !accept,
    }
}

fn shows(n: Node, k: usize, accept: &dyn Fn(usize) -> bool) -> bool {
    shown(n, accept(k))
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
    /// 公式里的字、制表符、换行（`w:` 的，不算进段的字）
    pub(crate) in_math: usize,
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

    /// 文本框里的段：装着文本框的图在看不见的修订里时，这一段跟着没了
    fn carried(&self, p: Node) -> bool {
        p.ancestors().skip(1).filter(|a| wraps(*a)).all(|a| {
            self.keys
                .get(&a.id())
                .is_none_or(|&k| shows(a, k, self.accept))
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
    view_with(xml, accept, &|_| false)
}

/// 同 [`view`]，另外不看 `skip` 说的段（整段不算）和东西（字、域、图……；清稿核对时跳过隐藏文字用）
pub(crate) fn view_with(
    xml: &str,
    accept: &dyn Fn(usize) -> bool,
    skip: &dyn Fn(Node) -> bool,
) -> Result<View, String> {
    view_marks(xml, accept, skip).map(|v| v.0)
}

/// 看得见的域结构，在一段的第几个字前面
#[derive(Clone, Debug)]
pub(crate) enum Mark {
    Begin,
    Code(String),
    Separate,
    End,
}

/// 每段的域结构，和 [`View::paras`] 一一对应：（在第几个字前面，是什么）
pub(crate) type Marks = Vec<Vec<(usize, Mark)>>;

/// 同 [`view_with`]，另给每段的域结构
pub(crate) fn view_marks(
    xml: &str,
    accept: &dyn Fn(usize) -> bool,
    skip: &dyn Fn(Node) -> bool,
) -> Result<(View, Marks), String> {
    let tree = crate::verify::parse(xml).map_err(|e| e.to_string())?;
    let ix = Ix {
        keys: index(&tree),
        accept,
    };
    let mut out = View::default();
    let mut marks: Marks = Vec::new();
    // 要并进这一段的：（排在第几个，前面几段的字）
    let mut pending: HashMap<NodeId, (usize, String)> = HashMap::new();
    for p in tree
        .descendants()
        .filter(|n| is(n, "p") && !in_fallback(*n))
    {
        if !ix.row_shown(p) || !ix.carried(p) || skip(p) {
            continue;
        }
        let (at, mut text) = pending.remove(&p.id()).unwrap_or_else(|| {
            out.paras.push(String::new());
            marks.push(Vec::new());
            (out.paras.len() - 1, String::new())
        });
        for d in own(p) {
            if !ix.visible(d, p) || skip(d) {
                continue;
            }
            let ns = d.tag_name().namespace();
            let name = d.tag_name().name();
            if ns == Some(NS_W) && in_math(d, p) {
                if matches!(name, "t" | "tab" | "br" | "cr" | "noBreakHyphen") {
                    out.in_math += 1;
                }
            } else if ns == Some(NS_W) {
                let mark = match (name, d.attribute((NS_W, "fldCharType"))) {
                    ("fldChar", Some("begin")) => Some(Mark::Begin),
                    ("fldChar", Some("separate")) => Some(Mark::Separate),
                    ("fldChar", Some("end")) => Some(Mark::End),
                    ("instrText", _) => Some(Mark::Code(d.text().unwrap_or("").into())),
                    _ => None,
                };
                marks[at].extend(mark.map(|m| (text.chars().count(), m)));
                match name {
                    "t" => text.push_str(d.text().unwrap_or("")),
                    // 删掉的字只在删除、移走里面才算（别处的 Word 不显示）
                    "delText" if in_removal(d) => text.push_str(d.text().unwrap_or("")),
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
            pending.insert(next.id(), (at, text));
            continue;
        }
        out.paras[at] = text;
    }
    // 要并的下一段没读到（不该有）：照样留着
    for (at, text) in pending.into_values() {
        out.paras[at] = text;
    }
    Ok((out, marks))
}

/// 在段 `p` 的公式里面
fn in_math(d: Node, p: Node) -> bool {
    d.ancestors()
        .skip(1)
        .take_while(|a| *a != p)
        .any(|a| a.tag_name().namespace() == Some(NS_M))
}

/// 部件里还有几个修订元素
pub(crate) fn count(xml: &str) -> Result<usize, String> {
    let tree = crate::verify::parse(xml).map_err(|e| e.to_string())?;
    Ok(rev_elements(&tree).len())
}

/// 拿掉一块内容时照样留在原处的标记：书签、批注起止、权限、移动和 customXml 的范围标记
/// （移动的范围标记是这次要做的那条移动的，就跟着去掉）
pub(crate) const HOISTED: &[&str] = &[
    "bookmarkStart",
    "bookmarkEnd",
    "commentRangeStart",
    "commentRangeEnd",
    "permStart",
    "permEnd",
    "moveFromRangeStart",
    "moveFromRangeEnd",
    "moveToRangeStart",
    "moveToRangeEnd",
    "customXmlInsRangeStart",
    "customXmlInsRangeEnd",
    "customXmlDelRangeStart",
    "customXmlDelRangeEnd",
    "customXmlMoveFromRangeStart",
    "customXmlMoveFromRangeEnd",
    "customXmlMoveToRangeStart",
    "customXmlMoveToRangeEnd",
];

/// 拿掉一块内容时，`n` 自己要留（`acted`：这个修订元素是这次要做的）：留的标记、带批注引用的 run
pub(crate) fn hoisted(n: Node, acted: &dyn Fn(Node) -> bool) -> bool {
    (n.is_element()
        && n.tag_name().namespace() == Some(NS_W)
        && HOISTED.contains(&n.tag_name().name())
        && !acted(n))
        || (is(&n, "r") && n.children().any(|c| is(&c, "commentReference")))
}

/// 拿掉 `root` 时 `d`（`root` 里面的）还在：它自己或它到 `root` 之间的祖先是留下来的
pub(crate) fn survives(d: Node, root: Node, acted: &dyn Fn(Node) -> bool) -> bool {
    for a in d.ancestors() {
        if a == root {
            return false;
        }
        if hoisted(a, acted) {
            return true;
        }
    }
    false
}

/// 在包着字的删除、移走里面
fn in_removal(n: Node) -> bool {
    n.ancestors()
        .skip(1)
        .any(|a| wraps(a) && (is(&a, "del") || is(&a, "moveFrom")))
}

/// 不在删除、移走里面的 `w:delText`、`w:delInstrText` 有几个（Word 不显示，字和域代码其实丢了）
pub(crate) fn stray(xml: &str) -> Result<usize, String> {
    let tree = crate::verify::parse(xml).map_err(|e| e.to_string())?;
    Ok(tree
        .descendants()
        .filter(|n| (is(n, "delText") || is(n, "delInstrText")) && !in_removal(*n))
        .count())
}

/// 决定：第 k 个修订元素接受（`Some(true)`）、拒绝（`Some(false)`）、不动（`None`）
pub(crate) type Decide<'a> = &'a dyn Fn(usize) -> Option<bool>;

/// 包着字的修订照决定拿掉（接受的删除、移走，拒绝的插入、移到）
fn hidden_by(n: Node, k: usize, dec: Decide) -> bool {
    wraps(n) && dec(k).is_some_and(|a| !shows(n, k, &|_| a))
}

/// 新部件该有几个修订元素：旧的减去要做的，再减去里面全拿掉、自己空了的外层（不留空的 `w:ins` / `w:del`）
pub(crate) fn expected_count(xml: &str, dec: Decide) -> Result<usize, String> {
    let tree = crate::verify::parse(xml).map_err(|e| e.to_string())?;
    let keys = index(&tree);
    let acted_node = |n: Node| keys.get(&n.id()).is_some_and(|&k| dec(k).is_some());
    fn emptied(
        n: Node,
        keys: &HashMap<NodeId, usize>,
        dec: Decide,
        acted: &dyn Fn(Node) -> bool,
    ) -> bool {
        let Some(&k) = keys.get(&n.id()) else {
            return false;
        };
        if !wraps(n) || dec(k).is_some() {
            return false;
        }
        let kids: Vec<Node> = n.children().filter(|c| c.is_element()).collect();
        !kids.is_empty()
            && kids.iter().all(|c| {
                let gone = keys.get(&c.id()).is_some_and(|&kc| hidden_by(*c, kc, dec))
                    && !c
                        .descendants()
                        .skip(1)
                        .any(|d| d.is_element() && hoisted(d, acted));
                gone || emptied(*c, keys, dec, acted)
            })
    }
    let elems = rev_elements(&tree);
    let acted = elems.iter().filter(|n| acted_node(**n)).count();
    let empty = elems
        .iter()
        .filter(|n| emptied(**n, &keys, dec, &acted_node))
        .count();
    Ok(elems.len() - acted - empty)
}

/// 属性的外层、它的格式修订、外层里不跟着格式修订走的（拒绝时照留）
const HOLDERS: &[(&str, &str, &[&str])] = &[
    ("rPr", "rPrChange", &["ins", "del", "moveFrom", "moveTo"]),
    ("pPr", "pPrChange", &["rPr", "sectPr"]),
    (
        "sectPr",
        "sectPrChange",
        &["headerReference", "footerReference"],
    ),
    ("tblPr", "tblPrChange", &[]),
    ("tcPr", "tcPrChange", &[]),
    ("trPr", "trPrChange", &["ins", "del"]),
    ("tblGrid", "tblGridChange", &[]),
];

/// 属性外层的样子：（父元素名，外层名，除了照留的那几样以外的子元素原文）。旧部件照决定算（接受的格式修订去掉，
/// 拒绝的换成里面存的旧属性；拿掉了的、里面还有别的要做的修订的不算），新部件照原样
pub(crate) fn holders(
    xml: &str,
    dec: Option<Decide>,
) -> Result<HashMap<(String, String, String), usize>, String> {
    let tree = crate::verify::parse(xml).map_err(|e| e.to_string())?;
    let keys = index(&tree);
    let acted = |n: Node| keys.get(&n.id()).and_then(|&k| dec.and_then(|d| d(k)));
    let row_gone = |tr: Node| {
        tr.children()
            .filter(|c| is(c, "trPr"))
            .flat_map(|pr| pr.children())
            .any(|m| {
                keys.get(&m.id())
                    .is_some_and(|&k| dec.is_some_and(|d| hidden_row(m, k, d)))
            })
    };
    let gone = |n: Node| {
        dec.is_some()
            && n.ancestors().any(|a| {
                keys.get(&a.id())
                    .is_some_and(|&k| dec.is_some_and(|d| hidden_by(a, k, d)))
                    || (is(&a, "tr") && row_gone(a))
                    || (is(&a, "tbl") && {
                        let trs: Vec<Node> = a.children().filter(|c| is(c, "tr")).collect();
                        !trs.is_empty() && trs.iter().all(|t| row_gone(*t))
                    })
                    || (is(&a, "pPr")
                        && a.parent().is_some_and(|p| is(&p, "p"))
                        && a.children()
                            .filter(|c| is(c, "rPr"))
                            .flat_map(|r| r.children())
                            .any(|m| {
                                m.is_element()
                                    && matches!(
                                        m.tag_name().name(),
                                        "ins" | "del" | "moveFrom" | "moveTo"
                                    )
                                    && acted(m).is_some_and(|acc| {
                                        matches!(m.tag_name().name(), "ins" | "moveTo") != acc
                                    })
                            }))
            })
    };
    let mut out: HashMap<(String, String, String), usize> = HashMap::new();
    for h in tree.descendants().filter(|n| n.is_element()) {
        let Some((name, change, keep)) = HOLDERS
            .iter()
            .find(|(h_, _, _)| is(&h, h_))
            .map(|(a, b, c)| (*a, *b, *c))
        else {
            continue;
        };
        let Some(parent) = h.parent().filter(|p| p.is_element()) else {
            continue;
        };
        if parent.tag_name().namespace() != Some(NS_W)
            || parent.tag_name().name().ends_with("Change")
            || in_fallback(h)
            || gone(h)
        {
            continue;
        }
        let ch = h.children().find(|c| is(c, change));
        let rest: Vec<Node> = h
            .children()
            .filter(|c| c.is_element() && !keep.iter().any(|k| is(c, k)))
            .collect();
        // 里面还有别的要做的修订：样子说不准，不算
        if dec.is_some()
            && rest
                .iter()
                .filter(|c| Some(**c) != ch)
                .any(|c| c.descendants().any(|d| acted(d).is_some()))
        {
            continue;
        }
        let mut sig = String::new();
        match ch.and_then(|c| acted(c).map(|a| (c, a))) {
            Some((c, false)) => {
                for o in c
                    .children()
                    .filter(|x| x.is_element())
                    .flat_map(|old| old.children().filter(|x| x.is_element()))
                {
                    sig.push_str(&xml[o.range()]);
                }
            }
            Some((c, true)) => {
                for o in rest.iter().filter(|x| **x != c) {
                    sig.push_str(&xml[o.range()]);
                }
            }
            None => {
                for o in &rest {
                    sig.push_str(&xml[o.range()]);
                }
            }
        }
        *out.entry((parent.tag_name().name().to_string(), name.to_string(), sig))
            .or_default() += 1;
    }
    Ok(out)
}

/// 行上的插入删除照决定拿掉了这一行
fn hidden_row(m: Node, k: usize, dec: Decide) -> bool {
    (is(&m, "ins") || is(&m, "del")) && dec(k).is_some_and(|a| !shows(m, k, &|_| a))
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

    /// 并了的段排在第一段的位置：第一段里的文本框真并了以后排在它后面
    #[test]
    fn a_merged_paragraph_stays_before_its_text_box() {
        let boxed = "<w:r><w:pict><w:txbxContent><w:p><w:r><w:t>框</w:t></w:r></w:p></w:txbxContent></w:pict></w:r>";
        let old = doc(&format!(
            r#"<w:p><w:pPr><w:rPr><w:del w:id="1"/></w:rPr></w:pPr><w:r><w:t>甲</w:t></w:r>{boxed}</w:p><w:p><w:r><w:t>乙</w:t></w:r></w:p>"#
        ));
        let merged = doc(&format!(
            "<w:p><w:r><w:t>甲</w:t></w:r>{boxed}<w:r><w:t>乙</w:t></w:r></w:p>"
        ));
        let got = view(&old, &|_| true).unwrap();
        assert_eq!(got.paras, ["甲乙", "框"]);
        assert_eq!(got, view(&merged, &|_| true).unwrap());
        assert_eq!(view(&old, &|_| false).unwrap().paras, ["甲", "框", "乙"]);
    }

    /// 文本框跟着装它的修订走
    #[test]
    fn a_text_box_goes_with_its_revision() {
        let xml = doc(concat!(
            r#"<w:p><w:ins w:id="1"><w:r><w:pict><w:txbxContent><w:p><w:r><w:t>框</w:t></w:r></w:p>"#,
            r#"</w:txbxContent></w:pict></w:r></w:ins><w:r><w:t>甲</w:t></w:r></w:p>"#,
        ));
        assert_eq!(view(&xml, &|_| true).unwrap().paras, ["甲", "框"]);
        assert_eq!(view(&xml, &|_| false).unwrap().paras, ["甲"]);
    }

    /// 公式里的换行不是段的字（和「读」一样），另数
    #[test]
    fn breaks_inside_formulas_are_not_text() {
        let m = r#"<m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:r><w:br/><m:t>x</m:t></m:r></m:oMath>"#;
        let v = view(
            &doc(&format!("<w:p>{m}<w:r><w:t>（1）</w:t></w:r></w:p>")),
            &|_| true,
        )
        .unwrap();
        assert_eq!((v.paras, v.math, v.in_math), (vec!["（1）".into()], 1, 1));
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
