//! `word_compare` 写出前的核对（另一条路：只用 roxmltree 读，不调写入的代码）。
//!
//! - **两种看法**（[`view`]）：正文部件「修订全部接受 / 全部拒绝」以后每段的字。插入（`w:ins`）接受了才看得见，
//!   删除（`w:del`）拒绝了才看得见；段落标记看不见的段并进同一个容器里紧跟的下一段（中间只有书签这类标记、
//!   这一段没有分节符）；行标记决定整行在不在。字照「读」的纯文字取（`w:t`、删除里的 `w:delText`、制表符、换行）。
//!   看法和 `word_revise`、清稿的核对是同一套（`verify::revisions::view_with`）。
//! - **对上**：结果「全部接受」每段的字 = 新稿每段的字（全文，连文本框、内容控件里的）；「全部拒绝」= 旧稿每段的字，
//!   只除掉说好没写成修订的几处（网格不合的旧行、整表，删不成修订的段：按旧稿段的序号给；写不成插入段落标记的
//!   几处会多出空段：给个数）；文本框、块级内容控件里的段两边都不比（引擎没碰）。
//! - **在哪个域里**（[`moved`]）：目录、参考文献表和别的跨段的域（套着的、挨着的各算各的），每个的结果盖住每段的哪几个字，
//!   全部接受和新稿、全部拒绝和旧稿都要一样；全部拒绝有不一样的，只认说好写进提醒的那几段。
//! - **别的**：正文以外的部件逐字节一样、不多不少；修订元素只有插入、删除、字符和段落格式变更，个数是写了的，作者、时间是给的，
//!   `w:id` 互不重、也不和新稿里任何一个 `w:id` 重；`w:del` 里没有 `w:t`，删除以外没有 `w:delText`。

use std::collections::{BTreeSet, HashMap, HashSet};

use roxmltree::{Document as Tree, Node};

use crate::document::Document;
use crate::dom::{in_fallback, is};
use crate::package::Package;
use crate::verify::revisions as vr;
use crate::{NS_W, outline};

/// 写的那一方说好的
pub(crate) struct Claim<'a> {
    pub paired_props: &'a HashMap<i64, usize>,
    pub track: bool,
    pub skipped_rows: &'a BTreeSet<usize>,
    pub omitted: &'a BTreeSet<String>,
    /// 旧稿里没写成修订的段（序号见 [`ordinals`]）
    pub(crate) dropped: &'a BTreeSet<usize>,
    /// 全部拒绝以后在哪个跨段的域里会变的旧段（序号同上）
    pub(crate) moved: &'a BTreeSet<usize>,
    /// 全部拒绝时会多出来的空段
    pub(crate) extra_empty: usize,
    /// 写了几个修订元素
    pub(crate) marks: usize,
    pub(crate) author: &'a str,
    pub(crate) date: &'a str,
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

/// 一个正文部件全部接受（`accept`）或全部拒绝以后每段的字；`zones` 为假时不列文本框、块级内容控件里的段。
/// 看法本身是 `verify::revisions::view_with`（这里比的部件只有插入、删除，没有移动）
pub(crate) fn view(xml: &str, accept: bool, zones: bool) -> Result<vr::View, String> {
    let skip = |n: Node| !zones && is(&n, "p") && zoned(n);
    vr::view_with(xml, &|_| accept, &skip)
}

/// 第几段、第几个字
type Pos = (usize, usize);

/// 一份的跨段的域、目录、参考文献表：每段的字，每个域是什么、结果从（第几段，第几个字）到哪，按开头的先后
struct Covered {
    texts: Vec<String>,
    fields: Vec<(String, Pos, Pos)>,
}

impl Covered {
    /// 第 `p` 段的第 `k` 个字（空段是段落标记）在哪几个域里
    fn at(&self, p: usize, k: usize) -> Vec<usize> {
        let empty = self.texts[p].is_empty();
        (0..self.fields.len())
            .filter(|f| {
                let (_, from, to) = &self.fields[*f];
                *from <= (p, k) && if empty { p < to.0 } else { (p, k) < *to }
            })
            .collect()
    }

    /// 每个字在哪几个域里（空段一个：段落标记的）
    fn chars(&self, p: usize) -> Vec<Vec<usize>> {
        let n = self.texts[p].chars().count().max(1);
        (0..n).map(|k| self.at(p, k)).collect()
    }
}

fn covered(xml: &str, accept: bool) -> Result<Covered, String> {
    let skip = |n: Node| is(&n, "p") && zoned(n);
    let (view, marks) = vr::view_marks(xml, &|_| accept, &skip)?;
    // 没收尾的域：（开头在哪段，域代码，结果从哪段的第几个字开始）
    type Open = (usize, String, Option<Pos>);
    let mut open: Vec<Open> = Vec::new();
    let mut fields = Vec::new();
    for (p, list) in marks.into_iter().enumerate() {
        for (at, m) in list {
            match (m, open.last_mut()) {
                (vr::Mark::Begin, _) => open.push((p, String::new(), None)),
                (vr::Mark::Code(x), Some(f)) if f.2.is_none() => f.1.push_str(&x),
                (vr::Mark::Separate, Some(f)) => f.2 = Some((p, at)),
                (vr::Mark::End, Some(_)) => {
                    if let Some((b, code, Some(from))) = open.pop()
                        && (b != p || listing(&code))
                    {
                        fields.push(((b, open.len()), code, from, (p, at)));
                    }
                }
                _ => {}
            }
        }
    }
    // 收尾的先后换成开头的先后：外层的在前
    fields.sort_by_key(|f| (f.2, f.0.1));
    Ok(Covered {
        texts: view.paras,
        fields: fields.into_iter().map(|f| (f.1, f.2, f.3)).collect(),
    })
}

/// 目录、参考文献表这类结果整段由域盖住的（只有一条时开头、结尾在同一段）
fn listing(code: &str) -> bool {
    let up = code.trim_start().to_ascii_uppercase();
    up.split_whitespace()
        .next()
        .is_some_and(|x| x == "TOC" || x == "BIBLIOGRAPHY")
        || up.starts_with("ADDIN") && (up.contains("_BIBL") || up.contains("REFLIST"))
}

/// 结果和旧稿的段对上：（旧稿的序号，结果的第几段）；`dropped` 的不算，多出来的空段最多 `extra_empty` 个。
/// 对不上交（旧稿剩下的第几段，结果的第几段）
fn align(
    want: &[(usize, &str)],
    got: &[&str],
    extra_empty: usize,
) -> Result<Vec<(usize, usize)>, (usize, usize)> {
    let mut budget = extra_empty;
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < got.len() || j < want.len() {
        if i < got.len() && j < want.len() && got[i] == want[j].1 {
            out.push((want[j].0, i));
            i += 1;
            j += 1;
        } else if i < got.len() && got[i].is_empty() && budget > 0 {
            budget -= 1;
            i += 1;
        } else {
            return Err((j, i));
        }
    }
    Ok(out)
}

/// 换了哪边
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    /// 原来在域里，落在域外
    Out,
    /// 原来在域外，落进域里
    In,
    /// 都在域里，不是同样的几个
    Other,
}

/// 全部拒绝以后，在哪个跨段的域里和旧稿不一样的字
pub(crate) struct Moved {
    /// 旧稿的段（序号见 [`ordinals`]）
    pub(crate) para: usize,
    pub(crate) side: Side,
    /// 只有几个字换了的是哪几个；整段的不写
    pub(crate) text: Option<String>,
}

/// 结果里的域各是旧稿的哪一个（只在同一种里认）：一样多时按先后，不然挑盖住的字重得最多的
fn same_fields(old: &Covered, got: &Covered, pairs: &[(usize, usize)]) -> Vec<Option<usize>> {
    let name = |c: &str| {
        c.split_whitespace()
            .next()
            .unwrap_or("")
            .to_ascii_uppercase()
    };
    let names = |c: &Covered| -> Vec<String> { c.fields.iter().map(|f| name(&f.0)).collect() };
    let (on, gn) = (names(old), names(got));
    if on == gn {
        return (0..gn.len()).map(Some).collect();
    }
    let mut shared: HashMap<(usize, usize), usize> = HashMap::new();
    for (i, j) in pairs {
        for (a, b) in old.chars(*i).iter().zip(got.chars(*j)) {
            for g in b {
                for o in a {
                    *shared.entry((g, *o)).or_default() += 1;
                }
            }
        }
    }
    let mut used = HashSet::new();
    (0..gn.len())
        .map(|g| {
            let best = (0..on.len())
                .rev()
                .filter(|o| on[*o] == gn[g] && !used.contains(o))
                .filter_map(|o| Some((shared.get(&(g, o))?, o)))
                .max_by_key(|x| x.0)?
                .1;
            used.insert(best);
            Some(best)
        })
        .collect()
}

/// 全部拒绝以后，在哪个跨段的域里和旧稿不一样的段。字对不上的不在这里报
pub(crate) fn moved(old_xml: &str, out_xml: &str, claim: &Claim) -> Result<Vec<Moved>, String> {
    let old = covered(old_xml, true)?;
    let got = covered(out_xml, false)?;
    if old.fields.is_empty() && got.fields.is_empty() {
        return Ok(Vec::new());
    }
    let want: Vec<(usize, &str)> = old
        .texts
        .iter()
        .enumerate()
        .filter(|(i, _)| !claim.dropped.contains(i))
        .map(|(i, x)| (i, x.as_str()))
        .collect();
    let texts: Vec<&str> = got.texts.iter().map(String::as_str).collect();
    let mut pairs = align(&want, &texts, claim.extra_empty).unwrap_or_default();
    // 有多出来的空段时，空段对的是哪一个说不准
    pairs.retain(|(i, _)| claim.extra_empty == 0 || !old.texts[*i].is_empty());
    let ids = same_fields(&old, &got, &pairs);
    let mut out = Vec::new();
    for (i, j) in pairs {
        let sides: Vec<Option<Side>> = old
            .chars(i)
            .into_iter()
            .zip(got.chars(j))
            .map(|(a, b)| match (a.is_empty(), b.is_empty()) {
                (true, true) => None,
                (false, true) => Some(Side::Out),
                (true, false) => Some(Side::In),
                _ => {
                    let mut b: Vec<Option<usize>> = b.iter().map(|g| ids[*g]).collect();
                    b.sort_unstable();
                    (!a.into_iter().map(Some).eq(b)).then_some(Side::Other)
                }
            })
            .collect();
        for side in [Side::Out, Side::In, Side::Other] {
            let hit = |s: &Option<Side>| *s == Some(side);
            if sides.iter().any(hit) {
                out.push(Moved {
                    para: i,
                    side,
                    text: (!sides.iter().all(hit)).then(|| {
                        let chars = old.texts[i].chars().zip(&sides);
                        chars.filter(|x| hit(x.1)).map(|x| x.0).collect()
                    }),
                });
            }
        }
    }
    Ok(out)
}

fn first_diff(a: &[String], b: &[String]) -> String {
    let i = (0..a.len().min(b.len()))
        .find(|i| a[*i] != b[*i])
        .unwrap_or(a.len().min(b.len()));
    diff_at(a, i, b, i)
}

/// `want` 的第 `i` 段和 `got` 的第 `j` 段（从 0 起）对不上
fn diff_at(want: &[String], i: usize, got: &[String], j: usize) -> String {
    let at = |v: &[String], k: usize| {
        v.get(k)
            .map(|s| outline::snippet(s, 40))
            .unwrap_or_else(|| "（没有）".into())
    };
    format!(
        "第 {} 段应该是「{}」，结果第 {} 段是「{}」",
        i + 1,
        at(want, i),
        j + 1,
        at(got, j)
    )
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
    let doc = crate::verify::pkg::open(out).map_err(|e| format!("结果打不开：{e}"))?;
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
    if want.paras != got.paras {
        return Err(format!(
            "全部接受以后和新稿不一样（{}）",
            first_diff(&want.paras, &got.paras)
        ));
    }
    if want != got {
        return Err("全部接受以后域、公式、图片、脚注引用的个数和新稿不一样".into());
    }
    let (want, got) = (covered(&new_xml, true)?, covered(&out_xml, true)?);
    if let Some(k) = (0..want.fields.len().max(got.fields.len()))
        .find(|k| want.fields.get(*k) != got.fields.get(*k))
    {
        return Err(format!(
            "全部接受以后第 {} 个跨段的域盖住的字和新稿不一样",
            k + 1
        ));
    }
    // 全部拒绝 = 旧稿（除掉说好的几处）
    let want: Vec<String> = view(old_xml, true, false)?
        .paras
        .into_iter()
        .enumerate()
        .filter(|(i, _)| !claim.dropped.contains(i))
        .map(|(_, s)| s)
        .collect();
    let got = view(&out_xml, false, false)?.paras;
    let texts: Vec<&str> = got.iter().map(String::as_str).collect();
    let pairs: Vec<(usize, &str)> = want.iter().map(String::as_str).enumerate().collect();
    if let Err((j, i)) = align(&pairs, &texts, claim.extra_empty) {
        return Err(format!(
            "全部拒绝以后和旧稿不一样（{}）",
            diff_at(&want, j, &got, i)
        ));
    }
    if let Some(x) = moved(old_xml, &out_xml, claim)?
        .into_iter()
        .find(|x| !claim.moved.contains(&x.para))
    {
        return Err(format!(
            "全部拒绝以后旧稿第 {} 段{}",
            x.para + 1,
            match x.side {
                Side::Out => "应该在域里，结果有字不在",
                Side::In => "有字不该在域里，结果在",
                Side::Other => "换到了另一个域里",
            }
        ));
    }

    let old = outline::parse(old_xml).map_err(|e| e.to_string())?;
    let new = outline::parse(&new_xml).map_err(|e| e.to_string())?;
    let result = outline::parse(&out_xml).map_err(|e| e.to_string())?;
    for (source, accept) in [(&new, true), (&old, false)] {
        let (rows, formats) = projection(source, true, !accept, claim);
        let (actual, seen) = projection(&result, accept, false, claim);
        // 两稿都有的行，跨列照新稿（写不成修订）；接受后全部、拒绝后插回来的旧行才逐格对跨列。
        let same_rows = rows.len() == actual.len()
            && rows.iter().zip(&actual).all(|(want, got)| {
                (want.table, want.parent) == (got.table, got.parent)
                    && want.cells.len() == got.cells.len()
                    && want
                        .cells
                        .iter()
                        .zip(&got.cells)
                        .all(|(a, b)| a.1 == b.1 && (a.0 == b.0 || !accept && !got.restored))
            });
        if !same_rows {
            return Err(format!(
                "{}后表格归属、行列、跨列或每格文字不对（{} 行，应为 {} 行）",
                if accept { "接受" } else { "拒绝" },
                actual.len(),
                rows.len()
            ));
        }
        if claim.track && formats != seen {
            let i = formats
                .iter()
                .zip(&seen)
                .position(|(a, b)| a != b)
                .unwrap_or(formats.len().min(seen.len()));
            return Err(format!(
                "{}后第 {} 个字的直接格式不对",
                if accept { "接受" } else { "拒绝" },
                i + 1
            ));
        }
    }
    // 修订元素
    let tree = result;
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
            "ins" | "del" | "rPrChange" | "pPrChange" => {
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
                if vr::wraps(n) && name == "del" && n.descendants().any(|d| is(&d, "t")) {
                    return Err("删除修订里有没改成 delText 的字".into());
                }
            }
            "delText" if !n.ancestors().any(|a| is(&a, "del")) => {
                return Err("删除修订以外有 delText".into());
            }
            "moveFrom" | "moveTo" | "sectPrChange" | "tblPrChange" | "tcPrChange"
            | "trPrChange" | "tblGridChange" | "numberingChange" | "cellIns" | "cellDel"
            | "cellMerge" => {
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

// 按可见行、格和字读；同一段拆成几个 run 不影响结果。段落标记被并掉时，属性取后一段。
struct GridRow {
    /// 第几张表
    table: usize,
    /// 套在哪一行的第几格里
    parent: Option<(usize, usize)>,
    /// 标着删除、从旧稿插回来的行
    restored: bool,
    /// 各格的跨度和内容
    cells: Vec<(u32, String)>,
}
type Grid = Vec<GridRow>;
type Faces = Vec<(char, std::sync::Arc<str>)>;

fn projection(tree: &Tree, accept: bool, old: bool, claim: &Claim) -> (Grid, Faces) {
    use crate::dom::child;
    let hidden = |n: Node| n.ancestors().any(|a| vr::wraps(a) && !vr::shown(a, accept));
    let excluded = |t: Node| {
        t.children()
            .filter(|p| is(p, "trPr"))
            .flat_map(|p| p.children())
            .any(|d| (is(&d, "ins") || is(&d, "del")) && !vr::shown(d, accept))
    };
    let mut grid: Grid = Vec::new();
    let mut tables = HashMap::new();
    let mut faces = Vec::new();
    let mut ord = 0;

    let sig = |owner: Node, tag: &str| {
        let mut key = Vec::new();
        if let Some(pr) = child(owner, tag) {
            let change = if tag == "rPr" {
                "rPrChange"
            } else {
                "pPrChange"
            };
            let source = child(pr, change)
                .filter(|_| !accept)
                .and_then(|c| child(c, tag))
                .unwrap_or(pr);
            for k in source
                .children()
                .filter(|k| k.is_element() && !is(k, change) && !is(k, "sectPr") && !is(k, "rPr"))
            {
                if old && claim.omitted.contains(&tree.input_text()[k.range()]) {
                    continue;
                }
                let mut part = String::new();
                for n in k.descendants().filter(|n| n.is_element()) {
                    let mut attrs = n
                        .attributes()
                        .map(|v| (v.namespace(), v.name(), v.value()))
                        .collect::<Vec<_>>();
                    attrs.sort_unstable();
                    part.push_str(&format!(
                        "({},{}){attrs:?}",
                        n.tag_name().name(),
                        n.tag_name().namespace().unwrap_or("")
                    ));
                }
                key.push(part);
            }
        }
        key.sort_unstable();
        key.concat()
    };
    let mut cell_index = HashMap::new();
    let mut para_start = None;
    let mut ppr = HashMap::new();
    let paired: HashSet<_> = claim.paired_props.values().copied().collect();
    for node in tree.descendants().filter(|n| is(n, "p") || is(n, "tr")) {
        if in_fallback(node) || zoned(node) {
            continue;
        }
        if is(&node, "tr") {
            if node.ancestors().any(|a| {
                is(&a, "tr")
                    && (excluded(a) || old && claim.skipped_rows.contains(&a.range().start))
            }) {
                continue;
            }
            let table = node.ancestors().find(|a| is(a, "tbl")).map(|t| t.id());
            let next = tables.len();
            let number = *tables.entry(table).or_insert(next);
            let parent = node
                .ancestors()
                .find(|a| is(a, "tc"))
                .and_then(|c| cell_index.get(&c.id()).copied());
            let mut cells = Vec::new();
            for c in node.children().filter(|c| is(c, "tc")) {
                cell_index.insert(c.id(), (grid.len(), cells.len()));
                let span = child(c, "tcPr")
                    .and_then(|pr| child(pr, "gridSpan"))
                    .and_then(|v| v.attribute((NS_W, "val")))
                    .map_or(1, |v| v.parse().unwrap_or(0));
                cells.push((span, String::new()));
            }
            grid.push(GridRow {
                table: number,
                parent,
                restored: child(node, "trPr").is_some_and(|pr| child(pr, "del").is_some()),
                cells,
            });
            continue;
        }
        let i = ord;
        ord += 1;
        if old && claim.dropped.contains(&i)
            || hidden(node)
            || node.ancestors().any(|a| is(&a, "tr") && excluded(a))
        {
            continue;
        }
        if old && paired.contains(&i) {
            ppr.insert(i, sig(node, "pPr"));
        }
        let cell = node
            .ancestors()
            .find(|a| is(a, "tc"))
            .and_then(|c| cell_index.get(&c.id()).copied());
        if claim.track && accept && !old && para_start.is_none() {
            para_start = Some(faces.len());
            faces.push(('\0', std::sync::Arc::from("")));
        }
        for r in node.descendants().filter(|r| {
            is(r, "r")
                && !in_fallback(*r)
                && r.ancestors().find(|a| is(a, "p")) == Some(node)
                && !hidden(*r)
        }) {
            let mut face = None;
            for d in r.children().filter(|c| c.is_element()) {
                let text = match d.tag_name().name() {
                    "t" | "delText" => d.text().unwrap_or(""),
                    "tab" => "\t",
                    "br" | "cr" => "\n",
                    "noBreakHyphen" => "-",
                    _ => continue,
                };
                if let Some((row, col)) = cell {
                    grid[row].cells[col].1.push_str(text);
                }
                if claim.track {
                    let id = face.get_or_insert_with(|| std::sync::Arc::<str>::from(sig(r, "rPr")));
                    faces.extend(text.chars().map(|ch| (ch, id.clone())));
                }
            }
        }
        if let Some(start) = para_start {
            let merge = child(node, "pPr")
                .and_then(|pr| child(pr, "rPr"))
                .is_some_and(|m| {
                    m.children()
                        .any(|x| (is(&x, "ins") || is(&x, "del")) && !vr::shown(x, accept))
                })
                && vr::merge_target(node).is_some();
            if !merge {
                faces[start].1 = sig(node, "pPr").into();
                para_start = None;
            }
        }
    }
    // 行和段落标记都可能被合并。按修订号取回配对的旧段，单独核对段落直接属性。
    if claim.track && (old || !accept) {
        let mut attrs = Vec::new();
        if old {
            for (id, num) in claim.paired_props {
                if let Some(key) = ppr.get(num).cloned() {
                    attrs.push((*id, key));
                }
            }
        } else {
            for pr in tree.descendants().filter(|k| is(k, "pPrChange")) {
                if let Some(id) = pr
                    .attribute((NS_W, "id"))
                    .and_then(|v| v.parse::<i64>().ok())
                    && claim.paired_props.contains_key(&id)
                    && let Some(p) = pr.ancestors().find(|x| is(x, "p"))
                {
                    // 拒绝借出的段落标记后，属性来自合并链的末段。
                    let mut effective = p;
                    while child(effective, "pPr")
                        .and_then(|pr| child(pr, "rPr"))
                        .is_some_and(|r| child(r, "ins").is_some())
                        && let Some(next) = vr::merge_target(effective)
                    {
                        effective = next;
                    }
                    attrs.push((id, sig(effective, "pPr")));
                }
            }
        }
        attrs.sort_unstable_by_key(|k| k.0);
        for (id, key) in attrs {
            faces.push(('\0', format!("{id}:{key}").into()));
        }
    }
    (grid, faces)
}
