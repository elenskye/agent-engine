//! 修订的接受和拒绝（设计稿 §12.8）：`word_revise` 的实现。只交回新文件的字节。
//!
//! - **挑哪几条**：按编号（`accept`、`reject`，「修订 N」的 N，`word_read` 修订一节列的），或 `all` 全部接受 / 拒绝
//!   （可以只要某个人的、某几段里的）；点名的照点名，其余照 `all`。移动的两头一起处理：点了一头就带上另一头。
//! - **怎么改**（照 Word）：插入接受去壳、拒绝连字删；删除接受连字删、拒绝去壳并把 `w:delText` 换回 `w:t`；
//!   段落标记的删除接受、插入拒绝都是并段（用后一段的段落属性，前一段的字接在前面）；格式修订接受去掉
//!   `*PrChange`、拒绝换回里面存的旧属性；行的插入拒绝、删除接受是删掉这一行（行删光了连表格一起删）。
//!   删掉的字里夹着的书签、批注起止、批注引用挪到原处留着，不留半截；域的 `fldChar` 不成对的不做。
//! - **只改该改的**：按 roxmltree 的字节位置重写要动的元素，别的字节原样；没碰的部件原样。
//! - **核对**（`verify_revised`，另一条路）：`verify::revisions` 的两种看法（全部接受、全部拒绝）——新文件的看法要
//!   等于旧文件「点名的照点名、其余全接受 / 全拒绝」的看法（每段的字，域、公式、图片、脚注引用的个数）；没碰的段
//!   XML 原样；书签、批注引用不少；别的部件逐字节一样。`revisions::scan` 只用来把编号换成要做的元素：还在的每个修订
//!   元素另按名字、`w:id`、作者、日期认（做了的不剩、没动的不变），scan 说的作者和种类和元素上写的对过；新文件还剩
//!   几条由 scan 数，另一条路读出的元素都得算进某一条。核对不过报 `verify_failed`、不交文件。

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use engine_core::Cancel;
use roxmltree::{Node, NodeId};
use serde::{Deserialize, Serialize};

use crate::document::Document;
use crate::dom::{child, is};
use crate::outline;
use crate::patch::{self, Shift};
use crate::read::{Container, Reading};
use crate::revisions::{self, Fam, Raw, Role, Scan};
use crate::verify::revisions as vr;
use crate::{Error, NS_W, Result};

/// 接受还是拒绝
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Accept,
    Reject,
}

impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Action::Accept => "接受",
            Action::Reject => "拒绝",
        }
    }
}

/// 这次要做的（`word_revise` 的参数）
#[derive(Clone, Debug, Default)]
pub struct ReviseOps {
    /// 接受这几条（「修订 N」的 N）
    pub accept: Vec<usize>,
    /// 拒绝这几条
    pub reject: Vec<usize>,
    /// 其余的全部接受或全部拒绝
    pub all: Option<Action>,
    /// 配合 `all`：只动这个人的
    pub author: Option<String>,
    /// 配合 `all`：只动这几段里的（正文段落编号，两头都含；脚注尾注里的按引用它的段）
    pub paras: Option<Vec<(usize, usize)>>,
}

/// 照做了的一条
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RevDone {
    pub revision: usize,
    pub action: Action,
    /// 种类（插入、删除……）
    pub kind: &'static str,
    pub label: String,
    pub author: String,
    /// 移动的另一头是跟着这一条一起做的
    #[serde(skip_serializing_if = "Option::is_none")]
    pub with: Option<usize>,
}

/// 没做的一条
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RevRefused {
    pub revision: usize,
    /// 修订的种类（插入、删除……；没有这一条时是空的）
    pub what: &'static str,
    /// 错误种类：`bad_range`、`not_editable`
    pub kind: &'static str,
    pub why: String,
}

/// `word_revise` 的结果
#[derive(Clone, Debug, Serialize)]
pub struct Revised {
    /// 新文件；一条都没做时是空的
    #[serde(skip)]
    pub bytes: Vec<u8>,
    pub changed: Vec<RevDone>,
    pub rejected: Vec<RevRefused>,
    /// 新文件里还剩几条修订
    pub left: usize,
    /// 改了的部件
    pub parts: Vec<String>,
    /// 段落编号的变化（按改之前的编号）
    pub shifts: Vec<Shift>,
    pub warnings: Vec<String>,
    /// 批注部件里的修订元素（这个工具不处理，`left` 里不算）
    #[serde(skip_serializing_if = "is_zero")]
    pub in_comments: usize,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// 参数对不对：不对交回一句原因（工具报 `bad_args`）
pub fn check(o: &ReviseOps) -> std::result::Result<(), String> {
    if o.accept.is_empty() && o.reject.is_empty() && o.all.is_none() {
        return Err("accept、reject、all 至少给一样".into());
    }
    if let Some(n) = o.accept.iter().find(|n| o.reject.contains(n)) {
        return Err(format!("修订 {n} 又要接受又要拒绝，只能选一样"));
    }
    if o.all.is_none() && (o.author.is_some() || o.paras.is_some()) {
        return Err("only_author、paras 是给 all 筛的，要和 all 一起用".into());
    }
    if o.author.as_deref().is_some_and(|a| a.trim().is_empty()) {
        return Err("only_author 是空的：照 word_read 修订一节列的作者名原样抄，或者不写".into());
    }
    Ok(())
}

/// 修订在正文第几段：正文的是它的段，脚注、尾注里的是引用它的段，页眉页脚的没有
fn anchor(reading: &Reading, rev: &revisions::Revision) -> Option<usize> {
    match &rev.container {
        Container::Body | Container::Table { .. } | Container::TextBox => Some(rev.para),
        c @ (Container::Footnote { .. } | Container::Endnote { .. }) => reading
            .notes
            .iter()
            .find(|p| &p.container == c)
            .and_then(|p| p.at),
        _ => None,
    }
}

pub fn apply(doc: &Document, ops: &ReviseOps) -> Result<Revised> {
    apply_cancellable(doc, ops, &Cancel::new())
}

/// 同 [`apply`]，逐部件查 `cancel`（工具包用）：取消了报 `Cancelled`，不交文件
pub fn apply_cancellable(doc: &Document, ops: &ReviseOps, cancel: &Cancel) -> Result<Revised> {
    apply_with(doc, ops, true, cancel)
}

/// 同 [`apply`]；`strict: false` 时一条都没做成也交回结果（`bytes` 是空的，`rejected` 列着每一条），清稿用
pub(crate) fn apply_with(
    doc: &Document,
    ops: &ReviseOps,
    strict: bool,
    cancel: &Cancel,
) -> Result<Revised> {
    apply_impl(doc, ops, strict, cancel, None)
}

/// 按接受后的段落顺序，记每段由原部件中哪些段组成（字节位置）。
pub(crate) type Origins = BTreeMap<String, Vec<Vec<usize>>>;

pub(crate) fn accept_mapped(doc: &Document, cancel: &Cancel) -> Result<(Revised, Origins)> {
    let mut origins = Origins::new();
    let revised = apply_impl(
        doc,
        &ReviseOps {
            all: Some(Action::Accept),
            ..ReviseOps::default()
        },
        false,
        cancel,
        Some(&mut origins),
    )?;
    Ok((revised, origins))
}

fn apply_impl(
    doc: &Document,
    ops: &ReviseOps,
    strict: bool,
    cancel: &Cancel,
    mut origins: Option<&mut Origins>,
) -> Result<Revised> {
    cancel.check()?;
    check(ops).map_err(Error::BadRange)?;
    let pkg = doc.package();
    let main = doc.main_part().to_string();
    let scan = revisions::scan(pkg, &main)?;
    if scan.is_empty() {
        return Err(Error::NoRevisions);
    }
    let reading = patch::read_all(doc)?;
    let total = scan.len();
    let info = |n: usize| reading.revisions.iter().find(|r| r.index == n);

    // 挑：点名的照点名，其余照 all
    let mut rejected: Vec<RevRefused> = Vec::new();
    let mut decided: BTreeMap<usize, Action> = BTreeMap::new();
    for (list, act) in [(&ops.accept, Action::Accept), (&ops.reject, Action::Reject)] {
        for &n in list {
            if n == 0 || n > total {
                rejected.push(RevRefused {
                    revision: n,
                    what: "",
                    kind: "bad_range",
                    why: format!("没有修订 {n}：一共 {total} 条"),
                });
            } else {
                decided.insert(n, act);
            }
        }
    }
    if let Some(act) = ops.all {
        let mut hit = 0;
        for r in &scan.revs {
            if let Some(a) = &ops.author
                && r.author.trim() != a.trim()
            {
                continue;
            }
            if let Some(ranges) = &ops.paras {
                let at = info(r.index).and_then(|x| anchor(&reading, x));
                if !at.is_some_and(|a| ranges.iter().any(|(x, y)| a >= *x && a <= *y)) {
                    continue;
                }
            }
            hit += 1;
            decided.entry(r.index).or_insert(act);
        }
        if hit == 0 && decided.is_empty() {
            let mut authors: Vec<&str> = scan.revs.iter().map(|r| r.author.as_str()).collect();
            authors.sort();
            authors.dedup();
            return Err(Error::BadRange(format!(
                "没有符合条件的修订（文档里修订的作者：{}）",
                authors
                    .iter()
                    .map(|a| revisions::author_label(a))
                    .collect::<Vec<_>>()
                    .join("、")
            )));
        }
    }
    // 移动的两头一起
    let mut with: BTreeMap<usize, usize> = BTreeMap::new();
    let mut clashed: BTreeSet<usize> = BTreeSet::new();
    for (n, act) in decided.clone() {
        let Some(p) = scan.revs[n - 1].partner else {
            continue;
        };
        if clashed.contains(&n) {
            continue;
        }
        match decided.get(&p) {
            None => {
                decided.insert(p, act);
                with.insert(p, n);
            }
            Some(a) if *a != act => {
                for k in [n.min(p), n.max(p)] {
                    decided.remove(&k);
                    clashed.insert(k);
                    rejected.push(RevRefused {
                        revision: k,
                        what: "移动",
                        kind: "bad_range",
                        why: format!(
                            "修订 {} 和修订 {} 是一次移动的两头，要一起接受或一起拒绝",
                            n.min(p),
                            n.max(p)
                        ),
                    });
                }
            }
            _ => {}
        }
    }

    // 按部件改
    let mut by_part: BTreeMap<String, Vec<(&Raw, Action)>> = BTreeMap::new();
    for (n, act) in &decided {
        let r = &scan.revs[n - 1];
        by_part.entry(r.part.clone()).or_default().push((r, *act));
    }
    let mut new_pkg = pkg.clone();
    let mut done: BTreeMap<usize, Action> = BTreeMap::new();
    let mut parts: Vec<String> = Vec::new();
    let mut shifts: Vec<Shift> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    for (part, list) in &by_part {
        cancel.check()?;
        let src = pkg.get_str(part)?;
        // 部件里的修订元素、移动范围标记（字节位置）→ 编号
        let owner: HashMap<usize, usize> = scan
            .revs
            .iter()
            .filter(|r| r.part == *part)
            .flat_map(|r| {
                r.pieces
                    .iter()
                    .map(|p| p.at)
                    .chain(r.ranges.iter().copied())
                    .map(move |at| (at, r.index))
            })
            .collect();
        let out = revise_part(&src, list, &owner, origins.is_some(), cancel)
            .map_err(|e| e.in_part(part))?;
        for (n, kind, why) in out.refused {
            rejected.push(RevRefused {
                revision: n,
                what: scan.revs[n - 1].kind.label(),
                kind,
                why,
            });
        }
        for n in &out.done {
            done.insert(*n, decided[n]);
        }
        if out.done.is_empty() {
            continue;
        }
        if *part == main {
            let tree = outline::parse(&src)?;
            let numbers: HashMap<usize, usize> = tree
                .descendants()
                .find(|n| is(n, "body"))
                .map(|b| {
                    b.descendants()
                        .filter(|d| is(d, "p"))
                        .enumerate()
                        .map(|(i, p)| (p.range().start, i + 1))
                        .collect()
                })
                .unwrap_or_default();
            for (at, merged) in &out.gone {
                if let Some(no) = numbers.get(at) {
                    shifts.push(Shift {
                        after: if *merged { *no } else { no - 1 },
                        by: -1,
                    });
                }
            }
        }
        if let Some(origins) = &mut origins {
            origins.insert(part.clone(), out.origins);
        }
        warnings.extend(out.warnings);
        new_pkg.set(part, out.xml.into_bytes());
        parts.push(part.clone());
    }
    rejected.sort_by_key(|r| r.revision);
    if done.is_empty() && !strict {
        return Ok(Revised {
            bytes: Vec::new(),
            changed: Vec::new(),
            rejected,
            left: total,
            parts: Vec::new(),
            shifts: Vec::new(),
            warnings: Vec::new(),
            in_comments: 0,
        });
    }
    if done.is_empty() {
        return Err(none_done(&rejected));
    }
    cancel.check()?;
    let bytes = new_pkg.write()?;
    let all_done = done.len() == total;
    let left = verify_with(doc, &scan, &done, &bytes, all_done).map_err(Error::VerifyFailed)?;
    let changed = done
        .iter()
        .map(|(n, act)| {
            let r = &scan.revs[n - 1];
            RevDone {
                revision: *n,
                action: *act,
                kind: r.kind.label(),
                label: info(*n).map_or_else(String::new, |x| x.label.clone()),
                author: r.author.clone(),
                with: with.get(n).copied(),
            }
        })
        .collect();
    shifts.sort_by_key(|s| s.after);
    let in_comments = match pkg.get_str("word/comments.xml") {
        Ok(x) if revisions::maybe_revisions(&x) => vr::count(&x).unwrap_or(0),
        _ => 0,
    };
    Ok(Revised {
        in_comments,
        bytes,
        changed,
        rejected,
        left,
        parts,
        shifts,
        warnings,
    })
}

/// 一条都没做成：报第一条的错误种类，原因里列出每一条
fn none_done(rejected: &[RevRefused]) -> Error {
    let Some(first) = rejected.first() else {
        return Error::BadRange("没有要做的修订".into());
    };
    let why = rejected
        .iter()
        .map(|r| format!("修订 {}：{}", r.revision, r.why))
        .collect::<Vec<_>>()
        .join("；");
    match first.kind {
        "not_editable" => Error::NotEditable(why),
        _ => Error::BadRange(why),
    }
}

// ---------- 一个部件 ----------

struct PartOut {
    xml: String,
    done: Vec<usize>,
    refused: Vec<(usize, &'static str, String)>,
    /// 没了的段（原文开头，是不是并进下一段的）
    gone: Vec<(usize, bool)>,
    origins: Vec<Vec<usize>>,
    warnings: Vec<String>,
}

/// 接受以后这块拿掉（删除、移走），拒绝以后这块拿掉（插入、移到）
fn removes(f: Fam, act: Action) -> bool {
    f.removes() == (act == Action::Accept)
}

/// 段落标记没了要和下一段并：下一段（中间只有书签这类标记）。并不了交回原因
fn merge_next<'a, 'i>(p: Node<'a, 'i>) -> std::result::Result<Node<'a, 'i>, &'static str> {
    if child(p, "pPr").and_then(|pp| child(pp, "sectPr")).is_some() {
        return Err("段末有分节符");
    }
    let next = p.next_siblings().skip(1).find(|s| {
        s.is_element()
            && !(s.tag_name().namespace() == Some(NS_W)
                && vr::MARKERS.contains(&s.tag_name().name()))
    });
    match next {
        Some(n) if is(&n, "p") => Ok(n),
        Some(n) if is(&n, "tbl") => Err("后面是表格"),
        Some(_) => Err("后面不是普通的段落"),
        None if p.parent().is_some_and(|c| is(&c, "tc")) => Err("是格子里的最后一段"),
        None => Err("是这一部分的最后一段"),
    }
}

/// 删掉的东西里的域：`fldChar` 按先后要成对
fn fields_paired(nodes: &[Node]) -> bool {
    let mut depth: i64 = 0;
    for n in nodes {
        for d in n.descendants().filter(|d| is(d, "fldChar")) {
            match d.attribute((NS_W, "fldCharType")) {
                Some("begin") => depth += 1,
                Some("end") => {
                    depth -= 1;
                    if depth < 0 {
                        return false;
                    }
                }
                _ => {}
            }
        }
    }
    depth == 0
}

/// 一条能做的修订：要拿掉的内容、要并的段、要删的行
struct Planned<'a, 'i> {
    index: usize,
    act: Action,
    nodes: Vec<(Node<'a, 'i>, Role)>,
    ranges: Vec<Node<'a, 'i>>,
    removed: Vec<Node<'a, 'i>>,
    merges: Vec<Node<'a, 'i>>,
    rows: Vec<Node<'a, 'i>>,
}

/// 「修订 3、5」；认不出归属的写成「认不出归属的修订标记」
fn rev_list(list: &BTreeSet<usize>) -> String {
    let parts: Vec<String> = list
        .iter()
        .filter(|n| **n > 0)
        .map(usize::to_string)
        .collect();
    let mut out = if parts.is_empty() {
        String::new()
    } else {
        format!("修订 {}", parts.join("、"))
    };
    if list.contains(&0) {
        if !out.is_empty() {
            out.push('、');
        }
        out.push_str("认不出归属的修订标记");
    }
    out
}

fn revise_part(
    src: &str,
    list: &[(&Raw, Action)],
    owner: &HashMap<usize, usize>,
    mapped: bool,
    cancel: &Cancel,
) -> Result<PartOut> {
    let tree = outline::parse(src)?;
    let at: HashMap<usize, Node> = tree
        .descendants()
        .filter(|n| n.is_element())
        .map(|n| (n.range().start, n))
        .collect();
    let revs: HashSet<NodeId> = vr::rev_elements(&tree).iter().map(|n| n.id()).collect();
    // 做不了的（编号 → 原因）：先看每条自己，再看做了以后会不会带走别的没做的修订，有就拒绝这一条再从头看
    let mut late: BTreeMap<usize, String> = BTreeMap::new();
    let (mut out, planned) = loop {
        let (out, planned) = plan(&at, list, &late)?;
        let more = side_effects(&tree, &revs, owner, &planned);
        if more.is_empty() {
            break (out, planned);
        }
        late.extend(more);
    };
    let mut em = Em {
        src,
        act: HashMap::new(),
        merge: HashSet::new(),
        drop_rows: HashSet::new(),
        drop_tables: HashSet::new(),
        dirty: HashSet::new(),
    };
    let mut gone_comments: BTreeSet<String> = BTreeSet::new();
    let mut lost_notes = false;
    for p in &planned {
        for (n, _) in &p.nodes {
            em.act.insert(n.id(), p.act);
            em.mark_dirty(*n);
        }
        for n in &p.ranges {
            em.act.insert(n.id(), p.act);
            em.mark_dirty(*n);
        }
        for q in &p.merges {
            em.merge.insert(q.id());
            em.mark_dirty(*q);
            out.gone.push((q.range().start, true));
        }
        for tr in &p.rows {
            em.drop_rows.insert(tr.id());
            em.mark_dirty(*tr);
            out.gone.extend(
                tr.descendants()
                    .filter(|d| is(d, "p"))
                    .map(|d| (d.range().start, false)),
            );
        }
        for n in &p.removed {
            for d in n.descendants() {
                if is(&d, "commentRangeStart") || is(&d, "commentReference") {
                    gone_comments.insert(d.attribute((NS_W, "id")).unwrap_or("").to_string());
                }
                if is(&d, "footnoteReference") || is(&d, "endnoteReference") {
                    lost_notes = true;
                }
            }
        }
        out.done.push(p.index);
    }
    // 行删光了的表格
    for tbl in tree.descendants().filter(|n| is(n, "tbl")) {
        if dropped_table(tbl, &em.drop_rows) {
            em.drop_tables.insert(tbl.id());
            em.mark_dirty(tbl);
        }
    }
    if !gone_comments.is_empty() {
        out.warnings.push(format!(
            "删掉的字里夹着批注的起止或引用（批注 id {}）：起止和引用留在原处，批注本身留着；批的字删光了的，要不要删批注请用户定。",
            gone_comments.iter().cloned().collect::<Vec<_>>().join("、")
        ));
    }
    if lost_notes {
        out.warnings.push(
            "删掉的字里有脚注或尾注的引用：引用没了，脚注、尾注的字还留在文件里（Word 打开时不显示）。".into(),
        );
    }
    if out.done.is_empty() {
        out.xml = src.to_string();
        return Ok(out);
    }
    if mapped {
        let removed: HashSet<_> = planned
            .iter()
            .flat_map(|p| &p.removed)
            .map(Node::id)
            .collect();
        let mut merged = HashMap::new();
        for p in tree.descendants().filter(|d| is(d, "p")) {
            cancel.check()?;
            if p.ancestors().any(|a| {
                removed.contains(&a.id())
                    || em.drop_rows.contains(&a.id())
                    || em.drop_tables.contains(&a.id())
            }) {
                continue;
            }
            let slot = merged.remove(&p.id()).unwrap_or(out.origins.len());
            if slot == out.origins.len() {
                out.origins.push(Vec::new());
            }
            out.origins[slot].push(p.range().start);
            if em.merge.contains(&p.id()) {
                let next = merge_next(p).map_err(|why| Error::Internal(why.into()))?;
                merged.insert(next.id(), slot);
            }
        }
    }
    let root = tree.root_element();
    let mut xml = String::with_capacity(src.len());
    xml.push_str(&src[..root.range().start]);
    em.emit(root, false, &mut xml);
    xml.push_str(&src[root.range().end..]);
    out.xml = xml;
    Ok(out)
}

/// 这张表格的行都要删
fn dropped_table(tbl: Node, rows: &HashSet<NodeId>) -> bool {
    let trs: Vec<Node> = tbl.children().filter(|c| is(c, "tr")).collect();
    !trs.is_empty() && trs.iter().all(|t| rows.contains(&t.id()))
}

/// 每条先看自己能不能做（`late` 里的照那里的原因不做）
fn plan<'a, 'i>(
    at: &HashMap<usize, Node<'a, 'i>>,
    list: &[(&Raw, Action)],
    late: &BTreeMap<usize, String>,
) -> Result<(PartOut, Vec<Planned<'a, 'i>>)> {
    let mut out = PartOut {
        xml: String::new(),
        done: Vec::new(),
        refused: Vec::new(),
        gone: Vec::new(),
        origins: Vec::new(),
        warnings: Vec::new(),
    };
    let mut planned = Vec::new();
    for (r, act) in list {
        let act = *act;
        let refuse = |why: String| (r.index, "not_editable", why);
        if let Some(w) = late.get(&r.index) {
            out.refused.push(refuse(w.clone()));
            continue;
        }
        if r.textbox {
            out.refused.push(refuse(
                "在文本框里：文本框有给旧版 Word 的副本，两份要一起改，请在 Word 里接受或拒绝"
                    .into(),
            ));
            continue;
        }
        let nodes: Vec<(Node, Role)> = r
            .pieces
            .iter()
            .filter_map(|p| at.get(&p.at).map(|n| (*n, p.role.clone())))
            .collect();
        if nodes.len() != r.pieces.len() {
            return Err(Error::Internal("修订元素对不上".into()));
        }
        // 先看能不能做
        let mut why: Option<String> = None;
        let mut removed: Vec<Node> = Vec::new();
        let mut merges: Vec<Node> = Vec::new();
        let mut rows: Vec<Node> = Vec::new();
        for (n, role) in &nodes {
            match role {
                Role::Cell => why = Some("格子的插入、删除、合并请在 Word 里接受或拒绝".into()),
                Role::Odd(_) => why = Some("公式里的修订请在 Word 里接受或拒绝".into()),
                Role::Run(f) if removes(*f, act) => removed.push(*n),
                Role::Mark(f) if removes(*f, act) => {
                    let p = n.ancestors().find(|a| is(a, "p")).unwrap_or(*n);
                    match merge_next(p) {
                        Ok(_) => merges.push(p),
                        Err(e) => why = Some(format!("这一段和下一段并不了：{e}")),
                    }
                }
                Role::Row(f) if removes(*f, act) => {
                    let tr = n.ancestors().find(|a| is(a, "tr")).unwrap_or(*n);
                    let nested = tr.ancestors().filter(|a| is(a, "tbl")).count() > 1;
                    let comments = tr.descendants().any(|d| {
                        is(&d, "commentRangeStart")
                            || is(&d, "commentRangeEnd")
                            || is(&d, "commentReference")
                    });
                    if nested {
                        why = Some("是表格里的表格的行，请在 Word 里处理".into());
                    } else if comments {
                        why = Some("这一行里有批注，删行会带走批注，请在 Word 里处理".into());
                    } else {
                        rows.push(tr);
                    }
                }
                Role::Change("numberingChange") if act == Action::Reject => {
                    why = Some("编号的改动只存了旧编号的样子，拒绝不准，请在 Word 里处理".into())
                }
                Role::Change("tcPrChange")
                    if act == Action::Reject
                        && n.parent().is_some_and(|tc| {
                            tc.children().any(|c| {
                                is(&c, "cellIns") || is(&c, "cellDel") || is(&c, "cellMerge")
                            })
                        }) =>
                {
                    why = Some("格子还有插入、删除、合并的修订，请在 Word 里处理".into());
                }
                _ => {}
            }
        }
        let mut gone_nodes = removed.clone();
        gone_nodes.extend(rows.iter().copied());
        if why.is_none() && !fields_paired(&gone_nodes) {
            why = Some("删掉的部分只有半个域（域的开头和结尾没在一起），请在 Word 里处理".into());
        }
        if why.is_none()
            && removed.iter().any(|n| {
                n.descendants().filter(|d| is(d, "r")).any(|run| {
                    run.children().any(|c| is(&c, "commentReference"))
                        && run.children().any(|c| is(&c, "t") || is(&c, "delText"))
                })
            })
        {
            why = Some("批注引用和要删的字在同一个 run 里，请在 Word 里处理".into());
        }
        if let Some(w) = why {
            out.refused.push(refuse(w));
            continue;
        }
        planned.push(Planned {
            index: r.index,
            act,
            ranges: r.ranges.iter().filter_map(|b| at.get(b).copied()).collect(),
            nodes,
            removed,
            merges,
            rows,
        });
    }
    Ok((out, planned))
}

/// 做了以后会不会带走别的没做的修订（编号 → 原因）：拿掉的内容、删的行、并段去掉的段落属性、拒绝格式修订换掉的
/// 属性里夹着的修订元素，要这次一起做；删掉整张表格时，表格上的格式修订要一起做，前一段段落标记上的修订要先处理
/// （不然它并段的对象就从「不能并」变成表后的段）
fn side_effects(
    tree: &roxmltree::Document,
    revs: &HashSet<NodeId>,
    owner: &HashMap<usize, usize>,
    planned: &[Planned],
) -> BTreeMap<usize, String> {
    let alive: HashSet<usize> = planned.iter().map(|p| p.index).collect();
    let own = |d: Node| owner.get(&d.range().start).copied().unwrap_or(0);
    let acted = |d: Node| revs.contains(&d.id()) && alive.contains(&own(d));
    // `root` 里面（不含 `root`）拿掉的修订元素，不是 `me` 也不是这次做的：归哪几条
    let others = |root: Node, me: usize, hoist: bool| -> BTreeSet<usize> {
        root.descendants()
            .skip(1)
            .filter(|d| revs.contains(&d.id()))
            .filter(|d| !hoist || !vr::survives(*d, root, &acted))
            .map(own)
            .filter(|o| *o != me && !alive.contains(o))
            .collect()
    };
    // 有上下合并格子的行：整张表格这次一起删的不会剩下半块，只删几行的不做
    let gone_rows: HashSet<NodeId> = planned
        .iter()
        .flat_map(|p| p.rows.iter().map(Node::id))
        .collect();
    let mut more: BTreeMap<usize, String> = BTreeMap::new();
    for p in planned {
        let mut why: Vec<String> = Vec::new();
        if p.rows.iter().any(|tr| {
            tr.descendants().any(|d| is(&d, "vMerge"))
                && !tr.parent().is_some_and(|t| dropped_table(t, &gone_rows))
        }) {
            why.push("这一行有上下合并的格子，请在 Word 里处理".into());
        }
        let mut hit: BTreeSet<usize> = BTreeSet::new();
        for n in &p.removed {
            hit.extend(others(*n, p.index, true));
        }
        if !hit.is_empty() {
            why.push(format!(
                "要拿掉的字里还有{}，会跟着一起没了，请一起接受或拒绝",
                rev_list(&hit)
            ));
        }
        let mut hit: BTreeSet<usize> = BTreeSet::new();
        for tr in &p.rows {
            hit.extend(others(*tr, p.index, true));
        }
        if !hit.is_empty() {
            why.push(format!(
                "这一行里还有{}，删了这一行它也没了，请一起处理",
                rev_list(&hit)
            ));
        }
        let mut hit: BTreeSet<usize> = BTreeSet::new();
        for q in &p.merges {
            if let Some(ppr) = child(*q, "pPr") {
                hit.extend(others(ppr, p.index, false));
            }
        }
        if !hit.is_empty() {
            why.push(format!(
                "这一段的段落标记上还有{}，并段会把它们一起去掉，请一起处理",
                rev_list(&hit)
            ));
        }
        let mut hit: BTreeSet<usize> = BTreeSet::new();
        if p.act == Action::Reject {
            for (n, role) in &p.nodes {
                let Role::Change(_) = role else { continue };
                let Some(holder) = n.parent() else { continue };
                let keep = keeps(holder.tag_name().name());
                for c in holder
                    .children()
                    .filter(|c| c.is_element() && *c != *n && !keep.iter().any(|k| is(c, k)))
                {
                    hit.extend(
                        c.descendants()
                            .filter(|d| revs.contains(&d.id()))
                            .map(own)
                            .filter(|o| *o != p.index && !alive.contains(o)),
                    );
                }
            }
        }
        if !hit.is_empty() {
            why.push(format!(
                "换回旧属性会去掉同一层属性里的{}，请一起处理",
                rev_list(&hit)
            ));
        }
        if !why.is_empty() {
            more.insert(p.index, why.join("；"));
        }
    }
    // 整张表格要删
    let rows: HashSet<NodeId> = planned
        .iter()
        .flat_map(|p| p.rows.iter().map(|t| t.id()))
        .collect();
    for tbl in tree.descendants().filter(|n| is(n, "tbl")) {
        if !dropped_table(tbl, &rows) {
            continue;
        }
        let mut why: Vec<String> = Vec::new();
        // 表格上的格式修订（行里的上面已经查过）
        let props: BTreeSet<usize> = tbl
            .descendants()
            .filter(|d| revs.contains(&d.id()))
            .filter(|d| !d.ancestors().any(|a| is(&a, "tr")))
            .map(own)
            .filter(|o| !alive.contains(o))
            .collect();
        if !props.is_empty() {
            why.push(format!(
                "行删光了要连表格一起删，表格上还有{}，删了表格它也没了，请一起处理",
                rev_list(&props)
            ));
        }
        // 前一段的段落标记
        let prev = tbl.prev_siblings().skip(1).find(|s| {
            s.is_element()
                && !(s.tag_name().namespace() == Some(NS_W)
                    && vr::MARKERS.contains(&s.tag_name().name()))
        });
        let marks: BTreeSet<usize> = prev
            .filter(|s| is(s, "p"))
            .and_then(|p| child(p, "pPr"))
            .and_then(|pp| child(pp, "rPr"))
            .map(|rpr| {
                rpr.children()
                    .filter(|m| revs.contains(&m.id()))
                    .filter(|m| {
                        matches!(m.tag_name().name(), "ins" | "del" | "moveFrom" | "moveTo")
                    })
                    .map(own)
                    .filter(|o| !alive.contains(o))
                    .collect()
            })
            .unwrap_or_default();
        if !marks.is_empty() {
            let l = rev_list(&marks);
            why.push(format!(
                "行删光了要连表格一起删，删了表格，前一段段落标记上的{l}就会和表后的段并成一段，请先处理{l}"
            ));
        }
        if why.is_empty() {
            continue;
        }
        let why = why.join("；");
        for p in planned {
            if p.rows.iter().any(|tr| tbl.children().any(|c| c == *tr)) {
                more.entry(p.index).or_insert_with(|| why.clone());
            }
        }
    }
    more
}

/// 拒绝格式修订时，外面这层属性里照留的（不跟着旧属性换掉）：前面的、后面的
fn keeps(holder: &str) -> &'static [&'static str] {
    match holder {
        "rPr" => &["ins", "del", "moveFrom", "moveTo"],
        "sectPr" => &["headerReference", "footerReference"],
        "pPr" => &["rPr", "sectPr"],
        "trPr" => &["ins", "del"],
        _ => &[],
    }
}

// ---------- 写 ----------

/// 照决定重写：要动的元素和它们的祖先重写，别的照原文的字节
struct Em<'s> {
    src: &'s str,
    /// 修订元素（包着字的、段落标记、行标记、格式修订、移动范围）→ 决定
    act: HashMap<NodeId, Action>,
    /// 段落标记没了、要和下一段并的段
    merge: HashSet<NodeId>,
    drop_rows: HashSet<NodeId>,
    drop_tables: HashSet<NodeId>,
    /// 要重写的元素（要动的东西和它们的祖先）
    dirty: HashSet<NodeId>,
}

const PROP_CHANGES: &[(&str, &str)] = &[
    ("rPr", "rPrChange"),
    ("pPr", "pPrChange"),
    ("sectPr", "sectPrChange"),
    ("tblPr", "tblPrChange"),
    ("tcPr", "tcPrChange"),
    ("trPr", "trPrChange"),
    ("tblGrid", "tblGridChange"),
];

fn run_level(n: Node) -> bool {
    matches!(n.tag_name().name(), "ins" | "del" | "moveFrom" | "moveTo")
        && n.parent()
            .is_none_or(|p| !matches!(p.tag_name().name(), "rPr" | "trPr"))
}

/// 元素在原文里的限定名（`w:delText`）
fn qname<'s>(src: &'s str, n: Node) -> &'s str {
    let s = &src[n.range().start + 1..];
    let end = s
        .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
        .unwrap_or(s.len());
    &s[..end]
}

impl Em<'_> {
    fn mark_dirty(&mut self, n: Node) {
        for a in n.ancestors() {
            if !self.dirty.insert(a.id()) {
                break;
            }
        }
    }

    fn raw(&self, n: Node, out: &mut String) {
        out.push_str(&self.src[n.range()]);
    }

    /// 开始标签、结束标签（自闭合的拆成一对）
    fn tags(&self, n: Node) -> (String, String) {
        let r = n.range();
        match (n.first_child(), n.last_child()) {
            (Some(f), Some(l)) => (
                self.src[r.start..f.range().start].to_string(),
                self.src[l.range().end..r.end].to_string(),
            ),
            _ => {
                // 空的也可能写成一对（`<w:p></w:p>`），只取开始标签
                let raw = &self.src[r.start..patch::start_tag_end(self.src, n)];
                let open = match raw.strip_suffix("/>") {
                    Some(x) => format!("{}>", x.trim_end()),
                    None => raw.to_string(),
                };
                (open, format!("</{}>", qname(self.src, n)))
            }
        }
    }

    /// 子节点照样（中间的空白原样）
    fn inner(&self, n: Node, restore: bool, out: &mut String) {
        let kids: Vec<Node> = n.children().collect();
        let mut i = 0;
        let mut prev = match kids.first() {
            Some(k) => k.range().start,
            None => return,
        };
        while i < kids.len() {
            let c = kids[i];
            out.push_str(&self.src[prev..c.range().start]);
            if is(&c, "p") && self.merge.contains(&c.id()) {
                // 并段：一串段落标记没了的段，和最后接上的那一段
                let mut chain = vec![c];
                let mut mids: Vec<Vec<Node>> = Vec::new();
                let mut j = i + 1;
                loop {
                    let mut mid = Vec::new();
                    while j < kids.len() && !is(&kids[j], "p") {
                        mid.push(kids[j]);
                        j += 1;
                    }
                    mids.push(mid);
                    let Some(next) = kids.get(j) else { break };
                    chain.push(*next);
                    j += 1;
                    if !self.merge.contains(&next.id()) {
                        break;
                    }
                }
                self.merged(&chain, &mids, restore, out);
                prev = kids[j - 1].range().end;
                i = j;
                continue;
            }
            self.emit(c, restore, out);
            prev = c.range().end;
            i += 1;
        }
    }

    fn merged(&self, chain: &[Node], mids: &[Vec<Node>], restore: bool, out: &mut String) {
        let last = *chain.last().expect("至少一段");
        let (open, close) = self.tags(last);
        out.push_str(&open);
        if let Some(ppr) = child(last, "pPr") {
            self.emit(ppr, restore, out);
        }
        for (k, p) in chain.iter().enumerate() {
            for c in p.children().filter(|c| !is(c, "pPr")) {
                if c.is_element() {
                    self.emit(c, restore, out);
                }
            }
            for m in mids.get(k).into_iter().flatten() {
                if m.is_element() {
                    self.emit(*m, restore, out);
                }
            }
        }
        out.push_str(&close);
    }

    /// 拿掉的东西里要留着的：书签、批注起止、权限、别的移动和 customXml 的范围标记、带批注引用的 run
    fn hoist(&self, n: Node, out: &mut String) {
        let acted = |d: Node| self.act.contains_key(&d.id());
        let mut skip: Option<Node> = None;
        for d in n.descendants().filter(|d| d.is_element()) {
            if let Some(s) = skip
                && d.ancestors().any(|a| a == s)
            {
                continue;
            }
            if vr::hoisted(d, &acted) {
                self.raw(d, out);
                skip = Some(d);
            }
        }
    }

    fn emit(&self, n: Node, restore: bool, out: &mut String) {
        if !n.is_element() {
            self.raw(n, out);
            return;
        }
        let w = n.tag_name().namespace() == Some(NS_W);
        let name = n.tag_name().name();
        if w && (self.drop_tables.contains(&n.id()) || self.drop_rows.contains(&n.id())) {
            self.hoist(n, out);
            return;
        }
        if w && let Some(act) = self.act.get(&n.id()) {
            if run_level(n) {
                let f = matches!(name, "del" | "moveFrom");
                if f == (*act == Action::Accept) {
                    self.hoist(n, out);
                } else {
                    self.inner(n, restore || f, out);
                }
                return;
            }
            // 段落标记、行标记、移动范围、接受的格式修订：拿掉；拒绝的格式修订在外面那层换回旧属性
            return;
        }
        // 没动的删除：里面的字照旧是删掉的
        let restore = restore && !(w && run_level(n) && matches!(name, "del" | "moveFrom"));
        if w && restore && matches!(name, "delText" | "delInstrText") {
            let q = qname(self.src, n);
            let (prefix, to) = match q.rsplit_once(':') {
                Some((p, _)) => (
                    format!("{p}:"),
                    if name == "delText" { "t" } else { "instrText" },
                ),
                None => (
                    String::new(),
                    if name == "delText" { "t" } else { "instrText" },
                ),
            };
            let raw = &self.src[n.range()];
            let fixed = raw
                .replacen(&format!("<{q}"), &format!("<{prefix}{to}"), 1)
                .replacen(&format!("</{q}>"), &format!("</{prefix}{to}>"), 1);
            out.push_str(&fixed);
            return;
        }
        if w && let Some((_, ch)) = PROP_CHANGES.iter().find(|(h, _)| *h == name)
            && let Some(change) = child(n, ch)
            && self.act.get(&change.id()) == Some(&Action::Reject)
        {
            self.rebuild(n, change, restore, out);
            return;
        }
        let renames = restore
            && n.descendants()
                .any(|d| is(&d, "delText") || is(&d, "delInstrText"));
        if (!self.dirty.contains(&n.id()) && !renames) || n.first_child().is_none() {
            self.raw(n, out);
            return;
        }
        let (open, close) = self.tags(n);
        if w && run_level(n) && n.children().any(|c| c.is_element()) {
            // 没动的外层修订：里面的都拿掉了、空了，整个去掉（不留空的 w:ins / w:del）
            let mut body = String::new();
            self.inner(n, restore, &mut body);
            if !body.contains('<') {
                return;
            }
            out.push_str(&open);
            out.push_str(&body);
            out.push_str(&close);
            return;
        }
        out.push_str(&open);
        self.inner(n, restore, out);
        out.push_str(&close);
    }

    /// 拒绝格式修订：外面这层属性换成修订里存的旧属性（段落属性里的 rPr、sectPr，行属性里的插入删除标记，
    /// 节属性里的页眉页脚引用照留）
    fn rebuild(&self, holder: Node, change: Node, restore: bool, out: &mut String) {
        let (open, close) = self.tags(holder);
        out.push_str(&open);
        let name = holder.tag_name().name();
        let keep_first: &[&str] = match name {
            "rPr" | "sectPr" => keeps(name),
            _ => &[],
        };
        for c in holder.children().filter(|c| c.is_element()) {
            if keep_first.iter().any(|k| is(&c, k)) {
                self.emit(c, restore, out);
            }
        }
        if let Some(old) = change.children().find(|c| c.is_element())
            && let (Some(f), Some(l)) = (old.first_child(), old.last_child())
        {
            out.push_str(&self.src[f.range().start..l.range().end]);
        }
        let keep_last: &[&str] = match name {
            "pPr" | "trPr" => keeps(name),
            _ => &[],
        };
        for c in holder.children().filter(|c| c.is_element()) {
            if keep_last.iter().any(|k| is(&c, k)) {
                self.emit(c, restore, out);
            }
        }
        out.push_str(&close);
    }
}

// ---------- 核对 ----------

/// 写出的新文件独立核对（另一条路）：`done` 是做了的几条（编号 → 接受还是拒绝），编号照旧文件的。
/// 过了交回 Ok，不过交回哪里不对
pub fn verify_revised(
    old: &Document,
    new: &[u8],
    done: &[(usize, Action)],
) -> std::result::Result<(), String> {
    let scan = revisions::scan(old.package(), old.main_part()).map_err(|e| e.to_string())?;
    let done: BTreeMap<usize, Action> = done.iter().copied().collect();
    let all = done.len() == scan.len();
    verify_with(old, &scan, &done, new, all).map(|_| ())
}

/// 修订元素的「身份」：元素名、`w:id`、作者、日期（另一条路：roxmltree 直接读，不经 `revisions::scan` 的分组）。
/// `skip` 按 `verify::revisions::rev_elements` 的下标挑掉不算的
fn identities(
    xml: &str,
    skip: &dyn Fn(usize) -> bool,
) -> std::result::Result<BTreeMap<String, usize>, String> {
    let tree = crate::verify::parse(xml).map_err(|e| e.to_string())?;
    let mut out: BTreeMap<String, usize> = BTreeMap::new();
    for (k, n) in vr::rev_elements(&tree).iter().enumerate() {
        if skip(k) {
            continue;
        }
        let a = |name: &str| n.attribute((NS_W, name)).unwrap_or("");
        *out.entry(format!(
            "{}|{}|{}|{}",
            n.tag_name().name(),
            a("id"),
            a("author"),
            a("date")
        ))
        .or_default() += 1;
    }
    Ok(out)
}

/// 这种修订能由哪些元素组成（核对 `scan` 说的种类和元素对得上）
fn names_for(kind: revisions::RevKind) -> &'static [&'static str] {
    use revisions::RevKind as K;
    match kind {
        K::Insert => &["ins"],
        K::Delete => &["del"],
        K::MoveFrom => &["moveFrom"],
        K::MoveTo => &["moveTo"],
        K::Paragraph | K::Row => &["ins", "del"],
        K::Cell => &["cellIns", "cellDel", "cellMerge"],
        K::Format => &[
            "rPrChange",
            "pPrChange",
            "sectPrChange",
            "tblPrChange",
            "tcPrChange",
            "trPrChange",
            "tblGridChange",
            "numberingChange",
        ],
    }
}

/// 写出的新文件独立核对；过了交回新文件还剩几条修订（`scan` 数的，和另一条路数的元素对过）
fn verify_with(
    old: &Document,
    scan: &Scan,
    done: &BTreeMap<usize, Action>,
    bytes: &[u8],
    all_done: bool,
) -> std::result::Result<usize, String> {
    let new = Document::open(bytes).map_err(|e| format!("新文件打不开：{e}"))?;
    patch::read_all(&new).map_err(|e| format!("新文件读不了：{e}"))?;
    let (op, np) = (old.package(), new.package());
    // 部件：做了修订的以外逐字节一样，不多不少
    let mut touched: BTreeMap<&str, Vec<(usize, Action)>> = BTreeMap::new();
    for (n, act) in done {
        let r = scan
            .revs
            .get(n - 1)
            .ok_or_else(|| format!("没有修订 {n}"))?;
        let list = touched.entry(r.part.as_str()).or_default();
        list.extend(r.pieces.iter().map(|p| (p.at, *act)));
        list.extend(r.ranges.iter().map(|b| (*b, *act)));
    }
    for e in &op.entries {
        match np.get(&e.name) {
            None => return Err(format!("部件 {} 不见了", e.name)),
            Some(b) if !touched.contains_key(e.name.as_str()) && b != e.data.as_slice() => {
                return Err(format!("部件 {} 不该变", e.name));
            }
            _ => {}
        }
    }
    if np.entries.len() != op.entries.len() {
        return Err("部件多了".into());
    }
    for (part, list) in &touched {
        let a = op.get_str(part).map_err(|e| e.to_string())?;
        let b = np.get_str(part).map_err(|e| e.to_string())?;
        // 字节位置 → 修订元素的下标
        let tree = crate::verify::parse(&a).map_err(|e| e.to_string())?;
        let keys: HashMap<usize, usize> = vr::rev_elements(&tree)
            .iter()
            .enumerate()
            .map(|(k, n)| (n.range().start, k))
            .collect();
        let mut acted: HashMap<usize, Action> = HashMap::new();
        for (at, act) in list {
            let k = keys
                .get(at)
                .ok_or_else(|| format!("{part}：修订元素对不上"))?;
            acted.insert(*k, *act);
        }
        for (rest, label) in [(Action::Accept, "全部接受"), (Action::Reject, "全部拒绝")] {
            let want = vr::view(&a, &|k| {
                acted.get(&k).copied().unwrap_or(rest) == Action::Accept
            })?;
            let got = vr::view(&b, &|_| rest == Action::Accept)?;
            if want.paras.len() != got.paras.len() {
                return Err(format!(
                    "{part}：{label}的看法应该 {} 段，新文件 {} 段",
                    want.paras.len(),
                    got.paras.len()
                ));
            }
            if let Some(i) = (0..want.paras.len()).find(|i| want.paras[*i] != got.paras[*i]) {
                return Err(format!(
                    "{part}：{label}的看法第 {} 段应该是「{}」，新文件是「{}」",
                    i + 1,
                    outline::snippet(&want.paras[i], 40),
                    outline::snippet(&got.paras[i], 40)
                ));
            }
            if want != got {
                return Err(format!(
                    "{part}：{label}的看法里域、公式、图片或脚注引用的个数不对"
                ));
            }
        }
        vr::kept(&a, &b, &|k| acted.contains_key(&k)).map_err(|e| format!("{part}：{e}"))?;
        let dec = |k: usize| acted.get(&k).map(|x| *x == Action::Accept);
        // 修订元素的个数：原来的 − 做了的（移动两头和范围标记都算）− 里面拿空了的外层；多了少了都是有修订悄悄没了
        let (want, got) = (vr::expected_count(&a, &dec)?, vr::count(&b)?);
        if want != got {
            return Err(format!(
                "{part}：新文件应该还有 {want} 个修订元素，实际 {got} 个（有没做的修订跟着没了，或者做了的没去掉）"
            ));
        }
        // 每个还在的修订元素（另一条路按名字、w:id、作者、日期认）都是原来就有、这次没动的；做了的一个不剩
        let (before, after) = (
            identities(&a, &|k| acted.contains_key(&k))?,
            identities(&b, &|_| false)?,
        );
        if let Some((id, n)) = after
            .iter()
            .find(|(id, n)| before.get(*id).copied().unwrap_or(0) < **n)
        {
            let what = id.split('|').take(2).collect::<Vec<_>>().join(" w:id=");
            return Err(format!(
                "{part}：新文件里的修订元素 {what} 有 {n} 个，原来没动的只有 {} 个（做了的没去掉，或者多出来的）",
                before.get(id).copied().unwrap_or(0)
            ));
        }
        // 删掉的字（delText、delInstrText）只能在删除、移走里面
        if vr::stray(&b)? > vr::stray(&a)? {
            return Err(format!("{part}：有删掉的字不在删除修订里了（Word 不显示）"));
        }
        // 属性：接受的格式修订去掉了、拒绝的换回了旧属性，别的属性原样
        let (hold_a, hold_b) = (vr::holders(&a, Some(&dec))?, vr::holders(&b, None)?);
        for (sig, n) in &hold_a {
            if hold_b.get(sig).copied().unwrap_or(0) < *n {
                return Err(format!("{part}：处理格式修订以后的属性（{}）不对", sig.1));
            }
        }
        // 编号指的元素：同一条里作者一样、种类一样
        let elems = vr::rev_elements(&tree);
        for n in done.keys() {
            let r = &scan.revs[n - 1];
            if r.part != *part {
                continue;
            }
            let nodes: Vec<roxmltree::Node> = r
                .pieces
                .iter()
                .filter_map(|p| keys.get(&p.at).map(|k| elems[*k]))
                .collect();
            let authors: BTreeSet<&str> = nodes
                .iter()
                .map(|x| x.attribute((NS_W, "author")).unwrap_or(""))
                .collect();
            let names: BTreeSet<&str> = nodes.iter().map(|x| x.tag_name().name()).collect();
            if authors.len() > 1 || names.len() > 1 {
                return Err(format!(
                    "{part}：修订 {n} 包含的元素对不上（作者或种类不一样）"
                ));
            }
            // scan 说的作者、种类和元素上写的一样
            if nodes.len() != r.pieces.len()
                || authors.iter().any(|x| *x != r.author)
                || names.iter().any(|x| !names_for(r.kind).contains(x))
            {
                return Err(format!(
                    "{part}：修订 {n} 列的作者、种类和文件里的元素对不上"
                ));
            }
        }
        let (sa, sb) = (
            crate::verify::story_of(&a).map_err(|e| e.to_string())?,
            crate::verify::story_of(&b).map_err(|e| e.to_string())?,
        );
        for key in ["书签", "commentReference"] {
            if sa.ids.get(key) != sb.ids.get(key) {
                return Err(format!("{part}：{key}变了"));
            }
        }
        if sa.counts.get("批注范围") != sb.counts.get("批注范围") {
            return Err(format!("{part}：批注的起止变了"));
        }
        if all_done && vr::count(&b)? != 0 {
            return Err(format!("{part}：全部做完了，可还剩修订"));
        }
    }
    // 还剩几条：scan 在新文件上数；另一条路读出的每个修订元素（移动的范围标记以外）都要在 scan 的某一条里，
    // 条数不比原来的减去做了的多，有元素就不是 0 条
    let rest = revisions::scan(np, new.main_part()).map_err(|e| e.to_string())?;
    for part in revisions::story_order(np, new.main_part()) {
        let Ok(x) = np.get_str(&part) else {
            continue;
        };
        let tree = crate::verify::parse(&x).map_err(|e| e.to_string())?;
        for n in vr::rev_elements(&tree)
            .into_iter()
            .filter(|n| !n.tag_name().name().contains("Range"))
        {
            if !rest.by_piece.contains_key(&(part.clone(), n.range().start)) {
                return Err(format!(
                    "{part}：新文件里有 {} 修订元素没算进任何一条修订",
                    n.tag_name().name()
                ));
            }
        }
    }
    if rest.len() > scan.len() - done.len() {
        return Err(format!(
            "新文件还剩 {} 条修订，比原来的 {} 条减去做了的 {} 条还多",
            rest.len(),
            scan.len(),
            done.len()
        ));
    }
    Ok(rest.len())
}

/// 正文「全部接受」或「全部拒绝」以后每段的字（独立的看法，测试、核对用）
pub fn body_view(doc: &Document, accept: bool) -> Result<Vec<String>> {
    let xml = doc.package().get_str(doc.main_part())?;
    vr::view(&xml, &|_| accept)
        .map(|v| v.paras)
        .map_err(Error::VerifyFailed)
}
