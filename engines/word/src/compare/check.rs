//! `word_compare` 写出前的核对（另一条路：只用 roxmltree 读，不调写入的代码）。
//!
//! - **两种看法**（[`view`]）：正文部件「修订全部接受 / 全部拒绝」以后每段的字。插入（`w:ins`）接受了才看得见，
//!   删除（`w:del`）拒绝了才看得见；段落标记看不见的段并进同一个容器里紧跟的下一段（中间只有书签这类标记、
//!   这一段没有分节符）；行标记决定整行在不在。字照「读」的纯文字取（`w:t`、删除里的 `w:delText`、制表符、换行）。
//! - **对上**：结果「全部接受」每段的字 = 新稿每段的字（全文，连文本框、内容控件里的）；「全部拒绝」= 旧稿每段的字，
//!   只除掉说好没写成修订的几处（旧稿没了的表格行、表格，删不成修订的段：按旧稿段的序号给；写不成插入段落标记的
//!   几处会多出空段：给个数）；文本框、块级内容控件里的段两边都不比（引擎没碰）。
//! - **别的**：正文以外的部件逐字节一样、不多不少；修订元素只有 `w:ins`、`w:del`，个数是写了的，作者、时间是给的，
//!   `w:id` 互不重、也不和新稿里任何一个 `w:id` 重；`w:del` 里没有 `w:t`，删除以外没有 `w:delText`。

use std::collections::{BTreeSet, HashMap, HashSet};

use roxmltree::{Document as Tree, Node, NodeId};

use crate::document::Document;
use crate::package::Package;
use crate::{NS_W, outline};

const NS_MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";

/// 段和段之间可以夹着的标记（不挡并段）
const MARKERS: &[&str] = &[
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

/// 写的那一方说好的
pub(crate) struct Claim<'a> {
    /// 旧稿里没写成修订的段（序号见 [`ordinals`]）
    pub(crate) dropped: &'a BTreeSet<usize>,
    /// 全部拒绝时会多出来的空段
    pub(crate) extra_empty: usize,
    /// 写了几个修订元素
    pub(crate) marks: usize,
    pub(crate) author: &'a str,
    pub(crate) date: &'a str,
}

fn is(n: &Node, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name && n.tag_name().namespace() == Some(NS_W)
}

fn in_fallback(n: Node) -> bool {
    n.ancestors()
        .any(|a| a.tag_name().name() == "Fallback" && a.tag_name().namespace() == Some(NS_MC))
}

/// 文本框、块级内容控件、customXml 里的段（对比不碰它们）
pub(crate) fn zoned(p: Node) -> bool {
    p.ancestors()
        .skip(1)
        .any(|a| is(&a, "txbxContent") || is(&a, "sdt") || is(&a, "customXml"))
}

/// 旧稿每段在「全部拒绝」比对里的序号：不在兼容副本、不在文本框和块级内容控件里的段，按文档顺序从 0 起。
/// 交回 段的开头（字节）→ 序号
pub(crate) fn ordinals(tree: &Tree) -> HashMap<usize, usize> {
    tree.descendants()
        .filter(|n| is(n, "p") && !in_fallback(*n) && !zoned(*n))
        .enumerate()
        .map(|(i, p)| (p.range().start, i))
        .collect()
}

/// 修订的包壳（不是段落标记、行标记上的）
fn wraps(n: Node) -> bool {
    (is(&n, "ins") || is(&n, "del"))
        && n.parent()
            .is_none_or(|p| !matches!(p.tag_name().name(), "rPr" | "trPr"))
}

fn shown(n: Node, accept: bool) -> bool {
    if n.tag_name().name() == "ins" {
        accept
    } else {
        !accept
    }
}

/// 段落标记在不在
fn mark_shown(p: Node, accept: bool) -> bool {
    p.children()
        .filter(|c| is(c, "pPr"))
        .flat_map(|pr| pr.children().filter(|c| is(c, "rPr")))
        .flat_map(|r| r.children())
        .filter(|m| is(m, "ins") || is(m, "del"))
        .all(|m| shown(m, accept))
}

fn row_shown(p: Node, accept: bool) -> bool {
    p.ancestors().filter(|a| is(a, "tr")).all(|tr| {
        tr.children()
            .filter(|c| is(c, "trPr"))
            .flat_map(|pr| pr.children())
            .filter(|m| is(m, "ins") || is(m, "del"))
            .all(|m| shown(m, accept))
    })
}

fn merge_target<'a, 'i>(p: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    if p.children()
        .filter(|c| is(c, "pPr"))
        .any(|pr| pr.children().any(|c| is(&c, "sectPr")))
    {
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

/// 一个正文部件全部接受（`accept`）或全部拒绝以后每段的字；`zones` 为假时不列文本框、块级内容控件里的段
pub(crate) fn view(xml: &str, accept: bool, zones: bool) -> Result<Vec<String>, String> {
    let tree = outline::parse(xml).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let mut pending: HashMap<NodeId, String> = HashMap::new();
    for p in tree
        .descendants()
        .filter(|n| is(n, "p") && !in_fallback(*n))
    {
        if !row_shown(p, accept) {
            continue;
        }
        let mut text = pending.remove(&p.id()).unwrap_or_default();
        for d in p.descendants().skip(1) {
            if !d.is_element() || d.tag_name().namespace() != Some(NS_W) {
                continue;
            }
            // 只算这一段自己的（不算文本框里的段、段落属性、兼容副本）
            if d.ancestors().skip(1).find(|a| is(a, "p")) != Some(p)
                || d.ancestors().any(|a| is(&a, "pPr"))
                || in_fallback(d)
            {
                continue;
            }
            let hidden = d
                .ancestors()
                .skip(1)
                .take_while(|a| *a != p)
                .any(|a| wraps(a) && !shown(a, accept));
            if hidden {
                continue;
            }
            match d.tag_name().name() {
                "t" => text.push_str(d.text().unwrap_or("")),
                "delText" if d.ancestors().any(|a| is(&a, "del")) => {
                    text.push_str(d.text().unwrap_or(""))
                }
                "tab" => text.push('\t'),
                "br" | "cr" => text.push('\n'),
                "noBreakHyphen" => text.push('-'),
                _ => {}
            }
        }
        if !mark_shown(p, accept)
            && let Some(next) = merge_target(p)
        {
            pending.insert(next.id(), text);
            continue;
        }
        if zones || !zoned(p) {
            out.push(text);
        }
    }
    let mut rest: Vec<String> = pending.into_values().collect();
    rest.sort();
    out.extend(rest);
    Ok(out)
}

fn first_diff(a: &[String], b: &[String]) -> String {
    let i = (0..a.len().min(b.len()))
        .find(|i| a[*i] != b[*i])
        .unwrap_or(a.len().min(b.len()));
    let at = |v: &[String]| {
        v.get(i)
            .map(|s| outline::snippet(s, 40))
            .unwrap_or_else(|| "（没有）".into())
    };
    format!("第 {} 段应该是「{}」，结果是「{}」", i + 1, at(a), at(b))
}

/// 全部 `w:id`（各部件）
fn all_ids(pkg: &Package) -> HashSet<String> {
    let mut ids = HashSet::new();
    for name in pkg.names() {
        if !name.ends_with(".xml") {
            continue;
        }
        let Ok(xml) = pkg.get_str(name) else {
            continue;
        };
        let Ok(tree) = outline::parse(&xml) else {
            continue;
        };
        for n in tree.descendants().filter(|n| n.is_element()) {
            if let Some(v) = n.attribute((NS_W, "id")) {
                ids.insert(v.trim().to_string());
            }
        }
    }
    ids
}

/// 核对写出的文件。`old_xml` 是旧稿（全部接受以后）的正文部件，`new` 是新稿
pub(crate) fn check(
    old_xml: &str,
    new: &Document,
    out: &[u8],
    claim: &Claim,
) -> Result<(), String> {
    let doc = Document::open(out).map_err(|e| format!("结果打不开：{e}"))?;
    let (np, op) = (new.package(), doc.package());
    let main = new.main_part();
    if doc.main_part() != main {
        return Err("结果的正文部件换了".into());
    }
    // 正文以外逐字节一样，部件不多不少
    for e in &np.entries {
        match op.get(&e.name) {
            None => return Err(format!("部件 {} 不见了", e.name)),
            Some(b) if e.name != main && b != e.data.as_slice() => {
                return Err(format!("部件 {} 不该变", e.name));
            }
            _ => {}
        }
    }
    if op.entries.len() != np.entries.len() {
        return Err("部件多了".into());
    }
    let new_xml = np.get_str(main).map_err(|e| e.to_string())?;
    let out_xml = op.get_str(main).map_err(|e| e.to_string())?;

    // 全部接受 = 新稿
    let want = view(&new_xml, true, true)?;
    let got = view(&out_xml, true, true)?;
    if want != got {
        return Err(format!(
            "全部接受以后和新稿不一样（{}）",
            first_diff(&want, &got)
        ));
    }
    // 全部拒绝 = 旧稿（除掉说好的几处）
    let old_view = view(old_xml, true, false)?;
    let want: Vec<String> = old_view
        .into_iter()
        .enumerate()
        .filter(|(i, _)| !claim.dropped.contains(i))
        .map(|(_, s)| s)
        .collect();
    let got = view(&out_xml, false, false)?;
    let mut budget = claim.extra_empty;
    let (mut i, mut j) = (0, 0);
    while i < got.len() || j < want.len() {
        if i < got.len() && j < want.len() && got[i] == want[j] {
            i += 1;
            j += 1;
        } else if i < got.len() && got[i].is_empty() && budget > 0 {
            budget -= 1;
            i += 1;
        } else {
            return Err(format!(
                "全部拒绝以后和旧稿不一样（{}）",
                first_diff(&want[j.min(want.len())..], &got[i.min(got.len())..])
            ));
        }
    }

    // 修订元素
    let tree = outline::parse(&out_xml).map_err(|e| e.to_string())?;
    let existing = all_ids(np);
    let mut seen: HashSet<&str> = HashSet::new();
    let mut marks = 0;
    for n in tree
        .descendants()
        .filter(|n| n.is_element() && !in_fallback(*n))
    {
        let name = n.tag_name().name();
        if n.tag_name().namespace() != Some(NS_W) {
            continue;
        }
        match name {
            "ins" | "del" => {
                marks += 1;
                if n.attribute((NS_W, "author")) != Some(claim.author)
                    || n.attribute((NS_W, "date")) != Some(claim.date)
                {
                    return Err("有修订的作者或时间不是给的".into());
                }
                let id = n.attribute((NS_W, "id")).unwrap_or("").trim();
                if id.is_empty() || !seen.insert(id) || existing.contains(id) {
                    return Err(format!("修订的 w:id「{id}」重了"));
                }
                if wraps(n) && name == "del" && n.descendants().any(|d| is(&d, "t")) {
                    return Err("删除修订里有没改成 delText 的字".into());
                }
            }
            "delText" if !n.ancestors().any(|a| is(&a, "del")) => {
                return Err("删除修订以外有 delText".into());
            }
            "moveFrom" | "moveTo" | "rPrChange" | "pPrChange" | "sectPrChange" | "tblPrChange"
            | "tcPrChange" | "trPrChange" | "tblGridChange" | "numberingChange" | "cellIns"
            | "cellDel" | "cellMerge" => {
                return Err(format!("多了不该有的修订元素 {name}"));
            }
            _ => {}
        }
    }
    if marks != claim.marks {
        return Err(format!(
            "修订元素应该有 {} 个，结果有 {marks} 个",
            claim.marks
        ));
    }
    Ok(())
}
