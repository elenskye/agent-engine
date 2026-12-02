//! 表注（v0.4.0 Phase 6，`docs/decisions/0011`）：规范写了 `table_note` 时，紧跟表格、以「注：」「注:」「Note:」开头的段
//! 套用新建的「RL Table Note」样式（规范的表注样子）。不挪位置、不改字。
//!
//! - 紧跟：表格后面第一个有东西的段就是它；中间只隔着空段（没字、没图）也算（站主 2026-12-01 定），空段留着不动。
//! - 以「注：」开头、却不紧跟表格的段（图注、正文里的说明……）不排，列进报告。
//! - 计划按文字认成别的样式的（`paragraph_rules`）听计划的，不排、列进报告；受保护的分节、表格和文本框里的不排。
//! - 认段落的办法排版器和核对器共用（`targets`，按排版前的文档）；套没套上由 `verify_extras` 另外核对。

use regex::Regex;
use roxmltree::Node as RNode;

use crate::outline::Outline;
use crate::package::Package;
use crate::plan::Plan;
use crate::structure::{P_ORDER, StructReport};
use crate::toc::{at_mut, para_paths};
use crate::xml::{self, El};
use crate::{NS_W, Result};

/// 表注的开头
pub fn note_re() -> Regex {
    Regex::new(r"^\s*(?:注\s*[：:]|(?i:notes?)\s*[：:])").expect("正则")
}

fn is(n: &RNode, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name && n.tag_name().namespace() == Some(NS_W)
}

fn text_of(p: RNode) -> String {
    p.descendants()
        .filter(|n| is(n, "t") && !n.ancestors().any(|a| is(&a, "txbxContent")))
        .filter_map(|n| n.text())
        .collect()
}

/// 空段：没字、没图、没公式
fn blank(p: RNode) -> bool {
    text_of(p).trim().is_empty()
        && !p.descendants().any(|n| {
            is(&n, "drawing")
                || is(&n, "pict")
                || is(&n, "object")
                || n.tag_name().name() == "oMath"
        })
}

/// 表注认出来的样子
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// 要排的表注（段落编号）
    pub notes: Vec<usize>,
    /// 以「注：」开头、不紧跟表格的段
    pub loose: Vec<usize>,
    /// 紧跟表格、但计划按文字认成了别的样式的段
    pub by_plan: Vec<usize>,
}

/// 这份文档（排版前的）里哪些段是表注。排版器和核对器共用。
pub fn targets(pkg: &Package, plan: &Plan, o: &Outline) -> Result<Found> {
    let xml = pkg.get_str("word/document.xml")?;
    let doc = crate::verify::parse(&xml)?;
    let mut out = Found::default();
    let Some(body) = doc.descendants().find(|n| is(n, "body")) else {
        return Ok(out);
    };
    let ord: std::collections::HashMap<_, usize> = body
        .descendants()
        .filter(|n| is(n, "p"))
        .enumerate()
        .map(|(i, p)| (p.id(), i + 1))
        .collect();
    let re = note_re();
    // 正文这一层（和顶层内容控件里那一层）按先后走：看见表格以后，空段不算断开
    fn level<'a>(el: RNode<'a, 'a>, out: &mut Vec<(RNode<'a, 'a>, bool)>) {
        let mut after_table = false;
        for c in el.children().filter(|c| c.is_element()) {
            if is(&c, "tbl") {
                after_table = true;
            } else if is(&c, "p") {
                out.push((c, after_table));
                if !blank(c) {
                    after_table = false;
                }
            } else if is(&c, "sdt") {
                if let Some(content) = c.children().find(|x| is(x, "sdtContent")) {
                    level(content, out);
                }
                after_table = false;
            }
        }
    }
    let mut seq = Vec::new();
    level(body, &mut seq);
    for (p, after_table) in seq {
        let Some(&n) = ord.get(&p.id()) else { continue };
        let text = text_of(p);
        if !re.is_match(&text) {
            continue;
        }
        let Some(info) = o.paragraphs.get(n - 1) else {
            continue;
        };
        if plan.is_protected(info.section) || info.in_table || info.in_textbox {
            continue;
        }
        if !after_table {
            out.loose.push(n);
        } else if plan.rule_for(&text).is_some() {
            out.by_plan.push(n);
        } else {
            out.notes.push(n);
        }
    }
    Ok(out)
}

fn q(w: &str, local: &str) -> String {
    format!("{w}:{local}")
}

/// 排表注：套 RL Table Note（排版前的段落编号，目录插段落之前做）
pub(crate) fn apply(
    doc: &mut xml::XmlDoc,
    w: &str,
    pkg: &Package,
    plan: &Plan,
    o: &Outline,
    rep: &mut StructReport,
) -> Result<()> {
    let found = targets(pkg, plan, o)?;
    let style_id = crate::outline::read_styles(pkg)?
        .0
        .into_iter()
        .find(|(_, s)| {
            s.name
                .eq_ignore_ascii_case(crate::format::TABLE_NOTE_STYLE.1)
        })
        .map(|(id, _)| id);
    let Some(sid) = style_id else {
        rep.notes
            .push("文档里没有表注样式（RL Table Note），表注没有排".into());
        return Ok(());
    };
    let body = doc
        .root
        .child_mut(&q(w, "body"))
        .ok_or_else(|| crate::Error::Missing("word/document.xml 的 body".into()))?;
    let paths = para_paths(body, w);
    for n in &found.notes {
        if let Some(p) = paths.get(n - 1).and_then(|path| at_mut(body, path)) {
            let ppr: &mut El = p.ensure_child(&q(w, "pPr"), w, &["pPr"]);
            ppr.ensure_child(&q(w, "pStyle"), w, P_ORDER)
                .set_attr(&q(w, "val"), &sid);
        }
    }
    if found.notes.is_empty() {
        rep.notes
            .push("规范要排表注，文档里没找到紧跟表格的「注：」段".into());
    }
    rep.table_notes = found.notes;
    rep.table_notes_loose = found.loose;
    rep.table_notes_by_plan = found.by_plan;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_starts() {
        let re = note_re();
        for ok in [
            "注：数据为虚构。",
            "注:",
            " 注 ：x",
            "Note: x",
            "Notes: x",
            "NOTE:",
        ] {
            assert!(re.is_match(ok), "{ok}");
        }
        for bad in ["注意：", "备注：", "批注", "Noted: x", "表 1 注："] {
            assert!(!re.is_match(bad), "{bad}");
        }
    }
}
