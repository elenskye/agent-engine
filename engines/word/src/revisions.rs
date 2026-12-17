//! 修订：认出来、编号、列出（设计稿 §12.8）。`word_read` 的「修订」一节、段说明里的「修订 N」、
//! `word_find` 的标注和 `word_revise` 都用这里的编号。
//!
//! - **认哪些**：正文、脚注尾注、页眉页脚里的插入 `w:ins`、删除 `w:del`、移动 `w:moveFrom` / `w:moveTo`（范围标记
//!   `moveFromRangeStart` 这类按 `w:name` 把两头配成一对）、段落标记的插入删除（`w:pPr/w:rPr` 里的）、格式修订
//!   （`*PrChange`、`tblGridChange`、`numberingChange`）、表格行的插入删除（`w:trPr` 里的）、格子的 `cellIns`、
//!   `cellDel`、`cellMerge`。兼容副本（`mc:Fallback`）里的不算；文本框里的列出来、改不了。
//! - **编号**：按部件（正文，然后脚注、尾注、页眉页脚，和「读」列的顺序一样）再按文档顺序从 1 编。
//! - **几块算一条**：同一个人、同一种、紧挨着的（同一段里中间没有别的字，或者一段末尾接段落标记的同种修订再接下一段
//!   的开头）算一条；一删一插紧挨着算两条。移动按范围的名字，一头一条。行被插入、删除时，行里同一个人的同种修订算进
//!   这一行。格式修订只有字的格式（`w:r` 上的 `rPrChange`）按紧挨着合并，别的一处一条。

use std::collections::{BTreeMap, HashMap};

use roxmltree::{Node, NodeId};
use serde::Serialize;

use crate::dom::{NS_MC, child, is, is_ns, on};
use crate::outline::{self, StyleDef};
use crate::package::{Package, relationships};
use crate::read::Container;
use crate::verify::revisions::{self as vr, in_fallback, rev_elements};
use crate::{NS_M, NS_R, NS_W, Result};

/// 修订的种类
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RevKind {
    Insert,
    Delete,
    /// 移动：移走的那一头
    MoveFrom,
    /// 移动：移到的那一头
    MoveTo,
    Format,
    /// 段落标记的插入、删除（分段、并段）
    Paragraph,
    /// 表格行的插入、删除
    Row,
    /// 格子的插入、删除、合并
    Cell,
}

impl RevKind {
    /// 给人看的种类
    pub fn label(self) -> &'static str {
        match self {
            RevKind::Insert => "插入",
            RevKind::Delete => "删除",
            RevKind::MoveFrom | RevKind::MoveTo => "移动",
            RevKind::Format => "格式",
            RevKind::Paragraph => "段落标记",
            RevKind::Row => "表格行",
            RevKind::Cell => "格子",
        }
    }
}

/// 一条修订（`word_read` 的「修订」一节）
#[derive(Clone, Debug, Serialize)]
pub struct Revision {
    /// 「修订 N」的 N，全文从 1 编
    pub index: usize,
    pub kind: RevKind,
    pub author: String,
    /// `w:date` 原样（没写是 None）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    /// 所在段的编号（和「读」一样：正文用全文编号，脚注、页眉页脚里从 1 编）；几段的写第一段
    pub para: usize,
    pub container: Container,
    /// 给人看的位置（「第 52 段」「脚注 1」）
    pub label: String,
    /// 插入或删掉的字（格式修订是改了格式的字）
    pub text: String,
    /// 插入、删除的位置前后各几个字。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<[String; 2]>,
    /// 说明：格式改了什么、移动的另一头在哪、行是插入还是删除……
    pub detail: String,
}

impl Revision {
    /// 一行：「修订 7 · 张三 · 2026-12-01 · 删除 —— 第 52 段「被删的字」」
    pub fn line(&self) -> String {
        let mut out = format!("修订 {} · {}", self.index, author_label(&self.author));
        if let Some(d) = &self.date {
            out.push_str(" · ");
            out.push_str(&d.chars().take(10).collect::<String>());
        }
        out.push_str(" · ");
        out.push_str(self.kind.label());
        if !self.detail.is_empty() {
            out.push('（');
            out.push_str(&self.detail);
            out.push('）');
        }
        out.push_str(" —— ");
        out.push_str(&self.label);
        out.push_str(&display_text(&self.text, self.context.as_ref()));
        out
    }
}

/// 各处的修订清单共用一套上下文和空白写法。
pub(crate) fn display_text(text: &str, context: Option<&[String; 2]>) -> String {
    if text.is_empty() {
        return String::new();
    }
    let visible = |text: &str| {
        text.replace(' ', "␣")
            .replace('\t', "⇥")
            .replace(['\r', '\n'], "↵")
            .replace('\u{a0}', "⍽")
            .replace('\u{3000}', "□")
    };
    let text = visible(&clip(text, 60));
    match context {
        Some([before, after]) => format!(
            "「{text}」（{}【{text}】{}）",
            visible(before),
            visible(after)
        ),
        None => format!("「{text}」"),
    }
}

pub(crate) fn author_label(a: &str) -> &str {
    if a.trim().is_empty() {
        "（没写作者）"
    } else {
        a
    }
}

/// 截到 `max` 个字，多了加「…」
pub(crate) fn clip(s: &str, max: usize) -> String {
    let mut out: String = s.chars().take(max).collect();
    if s.chars().count() > max {
        out.push('…');
    }
    out
}

/// 改前、改后各留一小段给人看：两边都不超过 `max` 个字就原样；长的只留不一样的那一截，
/// 前后各带几个一样的字，截掉的地方写「…」（只从头截的话，改在段尾就看不出改了什么）
pub(crate) fn clip_change(before: &str, after: &str, max: usize) -> (String, String) {
    const CONTEXT: usize = 12;
    let b: Vec<char> = before.chars().collect();
    let a: Vec<char> = after.chars().collect();
    let head = b.iter().zip(&a).take_while(|(x, y)| x == y).count();
    if (b.len() <= max && a.len() <= max) || (head == b.len() && head == a.len()) {
        return (clip(before, max), clip(after, max));
    }
    let tail = b[head..]
        .iter()
        .rev()
        .zip(a[head..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let start = head.saturating_sub(CONTEXT);
    let cut = |s: &[char]| {
        let end = (s.len() - tail + CONTEXT).min(s.len()).min(start + max);
        let mut out = String::new();
        if start > 0 {
            out.push('…');
        }
        out.extend(&s[start..end]);
        if end < s.len() {
            out.push('…');
        }
        out
    };
    (cut(&b), cut(&a))
}

/// 修订元素的家族：插入、删除、移走、移到
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Fam {
    Ins,
    Del,
    MoveFrom,
    MoveTo,
}

impl Fam {
    fn of(name: &str) -> Option<Fam> {
        Some(match name {
            "ins" => Fam::Ins,
            "del" => Fam::Del,
            "moveFrom" => Fam::MoveFrom,
            "moveTo" => Fam::MoveTo,
            _ => return None,
        })
    }

    /// 接受以后这块东西不在了（删除、移走）
    pub(crate) fn removes(self) -> bool {
        matches!(self, Fam::Del | Fam::MoveFrom)
    }
}

/// 一块修订元素在哪、管什么
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    /// 包着字的（`w:ins` 这类，run 外面那层）
    Run(Fam),
    /// 段落标记（`w:pPr/w:rPr` 里）
    Mark(Fam),
    /// 表格行（`w:trPr` 里）
    Row(Fam),
    /// 格式修订：元素名
    Change(&'static str),
    /// 格子的插入、删除、合并
    Cell,
    /// 别处的插入删除标记（公式 run 的属性里这类），只列不改
    Odd(Fam),
}

#[derive(Clone, Debug)]
pub(crate) struct Piece {
    /// 在部件的修订元素里是第几个（`verify::revisions::rev_elements` 的下标）
    pub(crate) key: usize,
    /// 元素在部件原文里的开头（字节）
    pub(crate) at: usize,
    pub(crate) role: Role,
}

/// 编了号、还没配上位置的一条
#[derive(Clone, Debug)]
pub(crate) struct Raw {
    pub(crate) index: usize,
    pub(crate) kind: RevKind,
    pub(crate) author: String,
    pub(crate) date: Option<String>,
    pub(crate) part: String,
    /// 所在段（第一段）在部件原文里的开头（字节）
    pub(crate) para_at: Option<usize>,
    pub(crate) text: String,
    pub(crate) context: Option<[String; 2]>,
    pub(crate) detail: String,
    pub(crate) pieces: Vec<Piece>,
    /// 移动的另一头（编号）
    pub(crate) partner: Option<usize>,
    /// 移动的范围标记（开头的字节位置）：接受、拒绝都一起去掉
    pub(crate) ranges: Vec<usize>,
    /// 在文本框里
    pub(crate) textbox: bool,
    /// 碰到的段（在部件原文里的开头；行的是行里每一段）
    pub(crate) paras: Vec<usize>,
}

/// 全文的修订
#[derive(Clone, Debug, Default)]
pub struct Scan {
    pub(crate) revs: Vec<Raw>,
    /// 修订碰到的段：（部件，段在原文里的开头）→ 编号
    pub(crate) by_para: HashMap<(String, usize), Vec<usize>>,
    /// 修订元素：（部件，元素在原文里的开头）→ 编号
    pub(crate) by_piece: HashMap<(String, usize), usize>,
}

impl Scan {
    /// 一共几条
    pub fn len(&self) -> usize {
        self.revs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.revs.is_empty()
    }
}

/// 修订列的部件，按「读」列的顺序：正文、脚注、尾注、页眉页脚（按分节，一个部件一次）
pub(crate) fn story_order(pkg: &Package, main: &str) -> Vec<String> {
    let rels: Vec<(String, String, String)> = relationships(pkg, &crate::patch::rels_path(main))
        .into_iter()
        .filter(|r| r.3 != "External")
        .map(|(id, ty, target, _)| {
            (
                id,
                ty.rsplit('/').next().unwrap_or("").to_string(),
                crate::patch::resolve_target(main, &target),
            )
        })
        .collect();
    let mut out = vec![main.to_string()];
    for ty in ["footnotes", "endnotes"] {
        if let Some(r) = rels.iter().find(|r| r.1 == ty)
            && pkg.get(&r.2).is_some()
        {
            out.push(r.2.clone());
        }
    }
    let Ok(xml) = pkg.get_str(main) else {
        return out;
    };
    let Ok(tree) = outline::parse(&xml) else {
        return out;
    };
    let Some(body) = tree.descendants().find(|n| is(n, "body")) else {
        return out;
    };
    let mut sects: Vec<Node> = body
        .children()
        .filter(|c| is(c, "p"))
        .filter_map(|p| child(p, "pPr").and_then(|pp| child(pp, "sectPr")))
        .collect();
    sects.extend(child(body, "sectPr"));
    for s in sects {
        for r in s
            .children()
            .filter(|c| is(c, "headerReference") || is(c, "footerReference"))
        {
            let Some(target) = r
                .attribute((NS_R, "id"))
                .and_then(|id| rels.iter().find(|x| x.0 == id))
                .map(|x| x.2.clone())
            else {
                continue;
            };
            if !out.contains(&target) && pkg.get(&target).is_some() {
                out.push(target);
            }
        }
    }
    out
}

/// 全文的修订：编号、种类、作者、字。`main` 是正文部件
pub fn scan(pkg: &Package, main: &str) -> Result<Scan> {
    let (styles, default) = outline::read_styles(pkg)?;
    let names = Names {
        styles: &styles,
        default: default.as_deref(),
    };
    let mut out = Scan::default();
    for part in story_order(pkg, main) {
        let Ok(xml) = pkg.get_str(&part) else {
            continue;
        };
        if !maybe_revisions(&xml) {
            continue;
        }
        let base = out.revs.len();
        let mut raws = scan_part(&part, &xml, &names).map_err(|e| e.in_part(&part))?;
        for r in &mut raws {
            r.index += base;
            r.partner = r.partner.map(|p| p + base);
        }
        out.revs.extend(raws);
    }
    // 碰到的段、元素 → 编号
    for r in &out.revs {
        for p in &r.pieces {
            out.by_piece.insert((r.part.clone(), p.at), r.index);
        }
        for at in &r.paras {
            let list = out.by_para.entry((r.part.clone(), *at)).or_default();
            if !list.contains(&r.index) {
                list.push(r.index);
            }
        }
    }
    Ok(out)
}

/// 一眼看得出没有修订元素的部件不解析：`ins`、`del` 后面跟空白（空格、制表符、换行）、`/` 或 `>`，
/// 或者有 `Change`、`move`、`cellIns` 这类字样（带不带前缀都认；多认了只是多解析一次）
pub(crate) fn maybe_revisions(xml: &str) -> bool {
    ["Change", "move", "cellIns", "cellDel", "cellMerge"]
        .iter()
        .any(|k| xml.contains(k))
        || ["ins", "del"].iter().any(|k| {
            xml.match_indices(k).any(|(i, _)| {
                xml[i + k.len()..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_whitespace() || c == '/' || c == '>')
            })
        })
}

struct Names<'a> {
    styles: &'a BTreeMap<String, StyleDef>,
    default: Option<&'a str>,
}

impl Names<'_> {
    fn style(&self, id: Option<&str>) -> String {
        match id.or(self.default) {
            Some(id) => self
                .styles
                .get(id)
                .map_or_else(|| id.to_string(), |s| s.name.clone()),
            None => "Normal".into(),
        }
    }
}

/// 一个东西所在的段：外面的段；行、格子、表格上的取里面第一段；正文末尾的分节取最后一段
fn para_of<'a, 'i>(n: Node<'a, 'i>, last: Option<Node<'a, 'i>>) -> Option<Node<'a, 'i>> {
    if let Some(p) = n.ancestors().skip(1).find(|a| is(a, "p")) {
        return Some(p);
    }
    if let Some(box_) = n
        .ancestors()
        .find(|a| is(a, "tr") || is(a, "tc") || is(a, "tbl"))
    {
        return box_.descendants().find(|d| is(d, "p") && !in_fallback(*d));
    }
    last
}

/// 能看见的字（插入、删除的字都算）
fn text_of(n: Node) -> String {
    let mut s = String::new();
    for d in n.descendants().filter(|d| d.is_element()) {
        let ns = d.tag_name().namespace();
        match d.tag_name().name() {
            "t" | "delText" if ns == Some(NS_W) || ns == Some(NS_M) => {
                s.push_str(d.text().unwrap_or(""))
            }
            "tab" if ns == Some(NS_W) => s.push('\t'),
            "br" | "cr" if ns == Some(NS_W) => s.push('\n'),
            _ => {}
        }
    }
    s
}

/// 全部接受（`accepted`）或全部拒绝以后看得见的字：删掉的、移走的字只在拒绝时算，插入的、移来的只在接受时算
/// （认修订照 `verify::revisions` 的 `wraps`、`shown`）。取的是 `n` 底下的全部字（公式里的、文本框里的也算，不分段；
/// 兼容副本里的那一份不算），列修订时给一行、一格看的；按段的看法是 `verify::revisions::view`
fn text_as(n: Node, accepted: bool) -> String {
    let hidden = |a: Node| vr::wraps(a) && !vr::shown(a, accepted);
    let mut s = String::new();
    for d in n.descendants().filter(|d| d.is_element()) {
        let mut shown = true;
        for a in d.ancestors() {
            if hidden(a) || is_ns(&a, NS_MC, "Fallback") {
                shown = false;
                break;
            }
            if a == n {
                break;
            }
        }
        if !shown {
            continue;
        }
        let ns = d.tag_name().namespace();
        match d.tag_name().name() {
            "t" | "delText" if ns == Some(NS_W) || ns == Some(NS_M) => {
                s.push_str(d.text().unwrap_or(""))
            }
            "tab" if ns == Some(NS_W) => s.push('\t'),
            "br" | "cr" if ns == Some(NS_W) => s.push('\n'),
            _ => {}
        }
    }
    s
}

/// 段里会挡住「紧挨着」的东西（字、图、公式）
fn is_char(d: Node) -> bool {
    let ns = d.tag_name().namespace();
    (ns == Some(NS_W)
        && matches!(
            d.tag_name().name(),
            "t" | "delText"
                | "tab"
                | "br"
                | "cr"
                | "noBreakHyphen"
                | "sym"
                | "drawing"
                | "pict"
                | "object"
        ))
        || (ns == Some(NS_M) && d.tag_name().name() == "oMath")
}

const RPR_WORDS: &[(&str, &str)] = &[
    ("b", "加粗"),
    ("i", "斜体"),
    ("u", "下划线"),
    ("strike", "删除线"),
    ("dstrike", "双删除线"),
    ("caps", "全大写"),
    ("smallCaps", "小型大写"),
    ("vanish", "隐藏"),
    ("sz", "字号"),
    ("rFonts", "字体"),
    ("color", "颜色"),
    ("highlight", "突出显示"),
    ("shd", "底纹"),
    ("vertAlign", "上下标"),
    ("rStyle", "字符样式"),
    ("spacing", "字距"),
];

/// 字的格式改了什么：「加粗」「去掉斜体」「字号」……认不出就是空的
fn rpr_detail(src: &str, now: Node, was: Option<Node>) -> String {
    let get = |n: Option<Node>, name: &str| -> Option<(bool, String)> {
        n?.children()
            .find(|c| is(c, name))
            .map(|c| (on(c), src[c.range()].to_string()))
    };
    let mut out: Vec<String> = Vec::new();
    for (name, word) in RPR_WORDS {
        let (a, b) = (get(was, name), get(Some(now), name));
        if a.as_ref().map(|x| &x.1) == b.as_ref().map(|x| &x.1) {
            continue;
        }
        let toggle = matches!(
            *name,
            "b" | "i" | "u" | "strike" | "dstrike" | "caps" | "smallCaps" | "vanish"
        );
        if toggle {
            let (x, y) = (a.is_some_and(|v| v.0), b.is_some_and(|v| v.0));
            if x == y {
                continue;
            }
            out.push(if y {
                (*word).to_string()
            } else {
                format!("去掉{word}")
            });
        } else {
            out.push((*word).to_string());
        }
    }
    out.join("、")
}

/// 排序用的位置（字节、第一块元素的下标）、写好的一条、移动的（一头，范围名）
type Listed = ((usize, usize), Raw, Option<(bool, String)>);

fn p_style<'a>(n: Option<Node<'a, '_>>) -> Option<&'a str> {
    n.and_then(|x| child(x, "pStyle"))
        .and_then(|s| s.attribute((NS_W, "val")))
}

fn scan_part(part: &str, xml: &str, names: &Names) -> Result<Vec<Raw>> {
    let tree = outline::parse(xml)?;
    let elems = rev_elements(&tree);
    let paras: Vec<Node> = tree
        .descendants()
        .filter(|n| is(n, "p") && !in_fallback(*n))
        .collect();
    let last = tree
        .descendants()
        .find(|n| is(n, "body"))
        .and_then(|b| b.descendants().rfind(|d| is(d, "p")));

    // 每块元素：角色；移动范围
    let mut pieces: Vec<(Node, Piece)> = Vec::new();
    let mut open: [Vec<(String, String)>; 2] = [Vec::new(), Vec::new()];
    // 移动的范围：（一头，名字）→ 范围标记的开头
    let mut range_marks: HashMap<(bool, String), Vec<usize>> = HashMap::new();
    let mut range_of: HashMap<usize, (bool, String)> = HashMap::new();
    for (k, n) in elems.iter().enumerate() {
        let name = n.tag_name().name();
        let id = n.attribute((NS_W, "id")).unwrap_or("").to_string();
        let side = |s: &str| s.starts_with("moveFrom");
        match name {
            "moveFromRangeStart" | "moveToRangeStart" => {
                let from = side(name);
                let nm = n.attribute((NS_W, "name")).unwrap_or("").to_string();
                range_marks
                    .entry((from, nm.clone()))
                    .or_default()
                    .push(n.range().start);
                open[usize::from(from)].push((id, nm));
                continue;
            }
            "moveFromRangeEnd" | "moveToRangeEnd" => {
                let from = side(name);
                let list = &mut open[usize::from(from)];
                if let Some(i) = list.iter().position(|x| x.0 == id) {
                    let (_, nm) = list.remove(i);
                    range_marks
                        .entry((from, nm))
                        .or_default()
                        .push(n.range().start);
                }
                continue;
            }
            _ => {}
        }
        let parent = n.parent().map(|p| p.tag_name().name()).unwrap_or("");
        let role = if let Some(fam) = Fam::of(name) {
            match parent {
                "rPr"
                    if n.parent()
                        .and_then(|p| p.parent())
                        .is_some_and(|g| is(&g, "pPr")) =>
                {
                    Role::Mark(fam)
                }
                "rPr" => Role::Odd(fam),
                "trPr" => Role::Row(fam),
                _ => Role::Run(fam),
            }
        } else if matches!(name, "cellIns" | "cellDel" | "cellMerge") {
            Role::Cell
        } else {
            Role::Change(
                crate::verify::revisions::REV_NAMES
                    .iter()
                    .find(|x| **x == name)
                    .copied()
                    .unwrap_or("rPrChange"),
            )
        };
        if let Role::Run(f) | Role::Mark(f) = role
            && matches!(f, Fam::MoveFrom | Fam::MoveTo)
        {
            let from = f == Fam::MoveFrom;
            if let Some((_, nm)) = open[usize::from(from)].last() {
                range_of.insert(pieces.len(), (from, nm.clone()));
            }
        }
        pieces.push((
            *n,
            Piece {
                key: k,
                at: n.range().start,
                role,
            },
        ));
    }
    if pieces.is_empty() {
        return Ok(Vec::new());
    }
    let author = |i: usize| {
        pieces[i]
            .0
            .attribute((NS_W, "author"))
            .unwrap_or("")
            .to_string()
    };
    let by_node: HashMap<NodeId, usize> = pieces
        .iter()
        .enumerate()
        .map(|(i, (n, _))| (n.id(), i))
        .collect();

    // 分组
    let mut group: Vec<Option<usize>> = vec![None; pieces.len()];
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let new_group = |groups: &mut Vec<Vec<usize>>, i: usize, group: &mut Vec<Option<usize>>| {
        groups.push(vec![i]);
        group[i] = Some(groups.len() - 1);
        groups.len() - 1
    };
    // 行：一行一条；行里同一个人的同种修订算进来
    let mut rows: HashMap<NodeId, (usize, Fam, String)> = HashMap::new();
    for (i, (node, piece)) in pieces.iter().enumerate() {
        if let Role::Row(f) = piece.role
            && let Some(tr) = node.ancestors().find(|a| is(a, "tr"))
        {
            let g = new_group(&mut groups, i, &mut group);
            rows.insert(tr.id(), (g, f, author(i)));
        }
    }
    for i in 0..pieces.len() {
        let (Role::Run(f) | Role::Mark(f)) = pieces[i].1.role else {
            continue;
        };
        if let Some(tr) = pieces[i].0.ancestors().find(|a| is(a, "tr"))
            && let Some((g, rf, ra)) = rows.get(&tr.id())
            && *rf == f
            && *ra == author(i)
        {
            groups[*g].push(i);
            group[i] = Some(*g);
        }
    }
    // 有范围的移动：按名字
    let mut moves: HashMap<(bool, String), usize> = HashMap::new();
    for (i, key) in &range_of {
        if group[*i].is_some() {
            continue;
        }
        match moves.get(key) {
            Some(g) => {
                groups[*g].push(*i);
                group[*i] = Some(*g);
            }
            None => {
                let g = new_group(&mut groups, *i, &mut group);
                moves.insert(key.clone(), g);
            }
        }
    }
    // 字的插入删除、字的格式：按紧挨着
    let fam_of = |i: usize| match pieces[i].1.role {
        Role::Run(f) | Role::Mark(f) => Some(f),
        _ => None,
    };
    let run_format = |i: usize| {
        pieces[i].1.role == Role::Change("rPrChange")
            && pieces[i]
                .0
                .parent()
                .and_then(|p| p.parent())
                .is_some_and(|r| is(&r, "r"))
    };
    let mut cur: Option<usize> = None;
    let join = |i: usize,
                cur: &mut Option<usize>,
                groups: &mut Vec<Vec<usize>>,
                group: &mut Vec<Option<usize>>| {
        if group[i].is_some() {
            *cur = None;
            return;
        }
        let ok = cur.is_some_and(|g| {
            let first = groups[g][0];
            fam_of(first) == fam_of(i) && author(first) == author(i)
        });
        match (ok, *cur) {
            (true, Some(g)) => {
                groups[g].push(i);
                group[i] = Some(g);
            }
            _ => *cur = Some(new_group(groups, i, group)),
        }
    };
    for p in &paras {
        let mut fcur: Option<usize> = None;
        for d in p.descendants().skip(1) {
            if !d.is_element()
                || in_fallback(d)
                || d.ancestors().skip(1).find(|a| is(a, "p")) != Some(*p)
                || d.ancestors()
                    .any(|a| is(&a, "pPr") && a.parent() == Some(*p))
            {
                continue;
            }
            if let Some(&i) = by_node.get(&d.id()) {
                if matches!(pieces[i].1.role, Role::Run(_)) {
                    join(i, &mut cur, &mut groups, &mut group);
                } else if run_format(i) {
                    let ok = fcur.is_some_and(|g| author(groups[g][0]) == author(i));
                    match (ok, fcur) {
                        (true, Some(g)) => {
                            groups[g].push(i);
                            group[i] = Some(g);
                        }
                        _ => fcur = Some(new_group(&mut groups, i, &mut group)),
                    }
                }
                continue;
            }
            if is_char(d) {
                // 字归谁：最里面包着它的插入删除、它所在 run 的格式修订
                let owner = d
                    .ancestors()
                    .skip(1)
                    .take_while(|a| a != p)
                    .filter_map(|a| by_node.get(&a.id()).copied())
                    .find(|&i| matches!(pieces[i].1.role, Role::Run(_)));
                let og = owner.and_then(|o| group[o]);
                if og.is_none() || og != cur {
                    cur = None;
                }
                let fowner = d
                    .ancestors()
                    .find(|a| is(a, "r"))
                    .and_then(|r| child(r, "rPr"))
                    .and_then(|rpr| child(rpr, "rPrChange"))
                    .and_then(|c| by_node.get(&c.id()).copied());
                let fg = fowner.and_then(|o| group[o]);
                if fg.is_none() || fg != fcur {
                    fcur = None;
                }
            }
        }
        // 段落标记：接着上一块；没有就断开
        let marks: Vec<usize> = child(*p, "pPr")
            .and_then(|pp| child(pp, "rPr"))
            .map(|r| {
                r.children()
                    .filter_map(|c| by_node.get(&c.id()).copied())
                    .filter(|&i| matches!(pieces[i].1.role, Role::Mark(_)))
                    .collect()
            })
            .unwrap_or_default();
        if marks.is_empty() {
            cur = None;
        }
        for i in marks {
            join(i, &mut cur, &mut groups, &mut group);
        }
    }
    // 别的：一处一条
    for i in 0..pieces.len() {
        if group[i].is_none() {
            new_group(&mut groups, i, &mut group);
        }
    }

    // 每组写成一条
    let mut list: Vec<Listed> = Vec::new();
    for g in groups.iter().filter(|g| !g.is_empty()) {
        let mut idx = g.clone();
        idx.sort_by_key(|&i| pieces[i].1.key);
        let first = idx[0];
        let (n0, p0) = &pieces[first];
        let row = idx.iter().find_map(|&i| match pieces[i].1.role {
            Role::Row(f) => Some((i, f)),
            _ => None,
        });
        let fam = fam_of(first).or(match p0.role {
            Role::Odd(f) => Some(f),
            _ => None,
        });
        let has_run = idx
            .iter()
            .any(|&i| matches!(pieces[i].1.role, Role::Run(_)));
        let has_mark = idx
            .iter()
            .any(|&i| matches!(pieces[i].1.role, Role::Mark(_)));
        let run_text = || -> String {
            idx.iter()
                .filter(|&&i| matches!(pieces[i].1.role, Role::Run(_)))
                .map(|&i| text_of(pieces[i].0))
                .collect()
        };
        let (kind, text, detail) = if let Some((i, f)) = row {
            let tr = pieces[i].0.ancestors().find(|a| is(a, "tr")).unwrap_or(*n0);
            (
                RevKind::Row,
                // 插入的行写接受以后的字，删除的行写原来的字（拒绝以后的），不把删掉的和插入的拼在一起
                text_as(tr, !f.removes()),
                if f.removes() {
                    "删除的行"
                } else {
                    "插入的行"
                }
                .to_string(),
            )
        } else {
            match (&p0.role, fam) {
                (Role::Cell, _) => (
                    RevKind::Cell,
                    String::new(),
                    match n0.tag_name().name() {
                        "cellIns" => "插入的格子",
                        "cellDel" => "删除的格子",
                        _ => "合并的格子",
                    }
                    .to_string(),
                ),
                (Role::Change(name), _) => {
                    let holder = n0.parent();
                    let inner = n0.children().find(|c| c.is_element());
                    match *name {
                        "rPrChange" => {
                            let mark = holder
                                .and_then(|h| h.parent())
                                .is_some_and(|g| is(&g, "pPr"));
                            let d = holder
                                .map(|h| rpr_detail(xml, h, inner))
                                .unwrap_or_default();
                            let text = if mark {
                                String::new()
                            } else {
                                idx.iter()
                                    .filter_map(|&i| pieces[i].0.ancestors().find(|a| is(a, "r")))
                                    .map(|r| text_of(r))
                                    .collect()
                            };
                            let d = match (mark, d.is_empty()) {
                                (true, true) => "段落标记的格式".to_string(),
                                (true, false) => format!("段落标记：{d}"),
                                (false, _) => d,
                            };
                            (RevKind::Format, text, d)
                        }
                        "pPrChange" => {
                            let (was, now) = (p_style(inner), p_style(holder));
                            let d = if was != now {
                                format!("样式 {} → {}", names.style(was), names.style(now))
                            } else {
                                "段落格式".to_string()
                            };
                            let p = para_of(*n0, last);
                            (
                                RevKind::Format,
                                p.map(|p| {
                                    p.children()
                                        .filter(|c| !is(c, "pPr"))
                                        .map(|c| text_as(c, true))
                                        .collect()
                                })
                                .unwrap_or_default(),
                                d,
                            )
                        }
                        other => (
                            RevKind::Format,
                            String::new(),
                            match other {
                                "sectPrChange" => "节的格式（纸张、页边距这类）",
                                "tblPrChange" => "表格格式",
                                "tcPrChange" => "格子格式",
                                "trPrChange" => "行格式",
                                "tblGridChange" => "表格列宽",
                                "numberingChange" => "编号",
                                _ => "格式",
                            }
                            .to_string(),
                        ),
                    }
                }
                (Role::Odd(_), Some(f)) => (
                    if f.removes() {
                        RevKind::Delete
                    } else {
                        RevKind::Insert
                    },
                    text_of(n0.parent().and_then(|p| p.parent()).unwrap_or(*n0)),
                    "公式里的修订".to_string(),
                ),
                (_, Some(Fam::MoveFrom)) => (RevKind::MoveFrom, run_text(), String::new()),
                (_, Some(Fam::MoveTo)) => (RevKind::MoveTo, run_text(), String::new()),
                (_, Some(f)) if has_run => (
                    if f.removes() {
                        RevKind::Delete
                    } else {
                        RevKind::Insert
                    },
                    run_text(),
                    if has_mark {
                        if f.removes() {
                            "含并段"
                        } else {
                            "含分段"
                        }
                        .to_string()
                    } else {
                        String::new()
                    },
                ),
                (_, Some(f)) => (
                    RevKind::Paragraph,
                    String::new(),
                    if f.removes() {
                        "和下一段并成一段"
                    } else {
                        "从这里分成两段"
                    }
                    .to_string(),
                ),
                (_, None) => (RevKind::Format, String::new(), "格式".to_string()),
            }
        };
        let textbox = idx
            .iter()
            .any(|&i| pieces[i].0.ancestors().any(|a| is(&a, "txbxContent")));
        let move_key = idx.iter().find_map(|i| range_of.get(i).cloned());
        let ranges = move_key
            .as_ref()
            .and_then(|k| range_marks.get(k))
            .cloned()
            .unwrap_or_default();
        // 排序：按跟字有关的第一块（段落标记在 `pPr` 里、排在段首，不算）；只有段落标记的按段末
        let order = idx
            .iter()
            .find(|&&i| !matches!(pieces[i].1.role, Role::Mark(_)))
            .map(|&i| pieces[i].1.at)
            .or_else(|| {
                pieces[first]
                    .0
                    .ancestors()
                    .find(|a| is(a, "p"))
                    .map(|p| p.range().end)
            })
            .unwrap_or(p0.at);
        let context =
            if matches!(kind, RevKind::Insert | RevKind::Delete) && has_run && !text.is_empty() {
                let mut runs = idx
                    .iter()
                    .filter(|&&i| matches!(pieces[i].1.role, Role::Run(_)));
                let head = pieces[*runs.next().unwrap()].0;
                let tail = runs.next_back().map_or(head, |&i| pieces[i].0);
                para_of(head, None).and_then(|p| {
                    if para_of(tail, None) != Some(p) {
                        return None;
                    }
                    let mut before = String::new();
                    let mut after = String::new();
                    for d in p
                        .descendants()
                        .filter(|n| n.is_element() && n.tag_name().namespace() == Some(NS_W))
                    {
                        let mut ancestors = d.ancestors().skip(1);
                        if !ancestors.by_ref().take_while(|n| *n != p).all(|n| {
                            !is(&n, "p")
                                && !is_ns(&n, NS_MC, "Fallback")
                                && (!vr::wraps(n) || vr::shown(n, kind == RevKind::Insert))
                        }) {
                            continue;
                        }
                        let target = if d.range().end <= head.range().start {
                            &mut before
                        } else if d.range().start >= tail.range().end {
                            &mut after
                        } else {
                            continue;
                        };
                        match d.tag_name().name() {
                            "t" | "delText" => target.push_str(d.text().unwrap_or("")),
                            "tab" => target.push('\t'),
                            "br" | "cr" => target.push('\n'),
                            "noBreakHyphen" => target.push('-'),
                            _ => {}
                        }
                    }
                    let before: String = before
                        .chars()
                        .rev()
                        .take(8)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect();
                    let after: String = after.chars().take(8).collect();
                    (!before.is_empty() || !after.is_empty()).then_some([before, after])
                })
            } else {
                None
            };
        list.push((
            (order, p0.key),
            Raw {
                index: 0,
                kind,
                author: author(first),
                date: n0.attribute((NS_W, "date")).map(String::from),
                part: part.to_string(),
                para_at: para_of(*n0, last).map(|p| p.range().start),
                text,
                context,
                detail,
                pieces: idx.iter().map(|&i| pieces[i].1.clone()).collect(),
                partner: None,
                ranges,
                textbox,
                paras: Vec::new(),
            },
            move_key,
        ));
    }
    list.sort_by_key(|x| x.0);
    for (i, x) in list.iter_mut().enumerate() {
        x.1.index = i + 1;
    }
    // 移动的两头
    let keys: Vec<Option<(bool, String)>> = list.iter().map(|x| x.2.clone()).collect();
    for (i, x) in list.iter_mut().enumerate() {
        if let Some((from, name)) = &x.2 {
            x.1.partner = keys
                .iter()
                .position(|k| k.as_ref() == Some(&(!from, name.clone())))
                .filter(|j| *j != i)
                .map(|j| j + 1);
        }
    }
    let mut out: Vec<Raw> = list.into_iter().map(|x| x.1).collect();
    // 碰到的段（行：行里每一段）
    let mut touched: Vec<Vec<usize>> = vec![Vec::new(); out.len()];
    for (k, r) in out.iter().enumerate() {
        for pc in &r.pieces {
            let Some((n, _)) = pieces.iter().find(|(_, p)| p.key == pc.key) else {
                continue;
            };
            if matches!(pc.role, Role::Row(_)) {
                if let Some(tr) = n.ancestors().find(|a| is(a, "tr")) {
                    touched[k].extend(
                        tr.descendants()
                            .filter(|d| is(d, "p") && !in_fallback(*d))
                            .map(|d| d.range().start),
                    );
                }
            } else if let Some(p) = para_of(*n, last) {
                touched[k].push(p.range().start);
            }
        }
    }
    for (r, mut t) in out.iter_mut().zip(touched) {
        r.ranges.sort();
        r.ranges.dedup();
        t.dedup();
        r.paras = t;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::clip_change;

    #[test]
    fn short_changes_stay_whole() {
        let (b, a) = clip_change("今天天气很好。", "今天天气不错。", 65);
        assert_eq!(
            (b.as_str(), a.as_str()),
            ("今天天气很好。", "今天天气不错。")
        );
    }

    #[test]
    fn long_paragraph_shows_the_changed_part() {
        let head = "甲".repeat(100);
        let (b, a) = clip_change(
            &format!("{head}见下一章。"),
            &format!("{head}见下一章。新加的一句话。"),
            65,
        );
        // 改在段尾：两边都从改动前十来个字起，看得出加了什么
        assert!(b.starts_with('…') && b.ends_with("见下一章。"), "{b}");
        assert!(a.ends_with("见下一章。新加的一句话。"), "{a}");
        assert!(a.chars().count() <= 67, "{a}");
        // 改在中间：前后各带一点没改的字
        let tail = "乙".repeat(100);
        let (b, a) = clip_change(
            &format!("{head}一九八零{tail}"),
            &format!("{head}一九七零{tail}"),
            65,
        );
        assert!(
            b.contains("一九八零") && a.contains("一九七零"),
            "{b} / {a}"
        );
        assert!(
            b.starts_with('…') && b.ends_with('…') && b.chars().count() < 40,
            "{b}"
        );
        // 改得很长：照上限截
        let (_, a) = clip_change(&head, &format!("{}{}", "丙".repeat(200), head), 65);
        assert_eq!(a.chars().count(), 66, "{a}");
    }

    #[test]
    fn same_text_is_clipped_from_the_start() {
        let s = "丁".repeat(80);
        let (b, a) = clip_change(&s, &s, 65);
        assert_eq!(b, a);
        assert!(b.starts_with('丁') && b.ends_with('…'));
    }
}
