//! 逐段前后对照（`docs/decisions.md`「写工具共用的规矩」）：改文件的工具交回新文件前，把改前、改后两份用「读」
//! 整份读出来（正文、表格、脚注尾注、页眉页脚、批注），按容器对齐段落，列出每个变了的段。
//!
//! - 对齐：同一容器里按「看法」（样式名 + 带格式标记的字 + 段里的批注、脚注、修订、图片 + 公式的 LaTeX）做 LCS；
//!   看法一样的段算没变。批注按 `w:id`、修订按内容（谁、何时、哪一种、哪几个字）比，编号挪了不算变。
//!   LCS 没对上的一截里，两边段数一样就按位置配成「改了」，不一样就按字的相似度配，剩下的是「加了」「删了」。
//! - [`diff`]：两份文件比（改之前的 `Document`、新文件的字节）；[`diff_docs`]、[`diff_readings`] 给已经打开、读过的。
//! - [`deliver`]：写文件的工具共用的收尾：结果里加 `items`、文字末尾加「逐段对照」一节；`check_only` 时不带附件。

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use engine_core::Cancel;
use engine_core::call::{Attachment, AttachmentContent, Output, ToolError};
use serde::Serialize;
use serde_json::{Value, json};

use crate::read::{Container, Para, Parts, ReadOptions, Reading, View};
use crate::{Document, Result};

/// `data.items` 最多几条（多了写 `items_more`）
pub const MAX_ITEMS: usize = 200;
/// 每条的 `before`、`after` 最多几个字
pub const MAX_CHARS: usize = 400;
/// 文字里列几条
pub const TEXT_ITEMS: usize = 20;
/// 文字里每条截几个字
pub const TEXT_CHARS: usize = 120;

/// 这一段怎么变的
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Changed,
    Added,
    Deleted,
}

/// 变了的一段
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Item {
    /// 属于请求里哪一项：那一项的 op（没有 op 的工具是固定的词，如 `word_edit` 的 `edit`）
    pub op: String,
    /// 那一项在请求数组里的下标（从 0 起；整次一项的工具是 0）
    pub index: usize,
    /// 跟着变的（引擎重算的题注编号、交叉引用这类），不是那一项点名改的：不能单独勾，跟着 `op` + `index` 那一项走
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub follow: bool,
    /// 这条是几项一起改出来的（同一段同一处，分不开）：这几项（含 `op` + `index` 那项），去勾要一起去；
    /// 只有一项时不写
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shared: Vec<Share>,
    pub kind: Kind,
    /// 新文件里的段号（和 `word_read` 一样：正文用全文编号，脚注、页眉页脚、批注里从 1 编）；删掉的写旧段号
    pub para: usize,
    /// 旧文件里的段号（加的段没有）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_para: Option<usize>,
    /// 所在容器，照 `word_read` 的写法（`{"in": "table", "table": 1, "row": 2, "col": 1}`）；正文不写
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container: Option<Container>,
    /// 给人看的位置（「第 37 段」「表格 2 第 3 行第 1 格（第 52 段）」「脚注 4」）；删掉的是旧文件里的
    pub label: String,
    /// 改前（带格式标记，最多 [`MAX_CHARS`] 字，截断标「…」）；加的段没有
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    /// 改后；删的段没有
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    /// 说明：「样式 正文 → 标题 2」「加了批注 3」「格式变了，字一样」「第 4、5 段并成了一段」
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// 在改之前的文档里的位置（对给请求里的哪一项用）
    #[serde(skip)]
    pub(crate) spot: crate::origin::Spot,
}

/// 请求里的一项（[`Item::shared`] 的每个）
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Share {
    pub op: String,
    pub index: usize,
}

/// 前后对照的结果：全部变了的段（不截条数；`before`、`after` 已截到 [`MAX_CHARS`] 字）
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Preview {
    pub items: Vec<Item>,
    /// 新建（没有改之前的文件）
    #[serde(skip)]
    pub created: bool,
}

/// 读对照用的：整份、带格式标记、全部部件
pub fn read_all(doc: &Document) -> Result<Reading> {
    doc.read(&ReadOptions {
        view: View::Marked,
        parts: Parts::ALL,
        ..ReadOptions::ALL
    })
}

/// 改之前的文档（新建是 `None`）和新文件的字节比
pub fn diff(old: Option<&Document>, new_bytes: &[u8]) -> Result<Preview> {
    let new = Document::open(new_bytes)?;
    diff_docs(old, &new)
}

/// 两份打开了的文档比
pub fn diff_docs(old: Option<&Document>, new: &Document) -> Result<Preview> {
    let old = old.map(read_all).transpose()?;
    let new = read_all(new)?;
    Ok(diff_readings(old.as_ref(), &new))
}

/// 两份读好的比（都要用 [`read_all`] 那样整份、带格式标记读）
pub fn diff_readings(old: Option<&Reading>, new: &Reading) -> Preview {
    let new_units = units(new);
    let old_units = old.map(units).unwrap_or_default();
    // 按容器分组：正文、脚注尾注、页眉页脚、批注（按批注编号），同一类里按新文件的先后，旧文件独有的接在后面
    type Group<'u, 'r> = (Vec<&'u Unit<'r>>, Vec<&'u Unit<'r>>);
    let mut groups: HashMap<&str, Group> = HashMap::new();
    let mut order: Vec<(u8, usize, &str)> = Vec::new();
    for (side, list) in [(1, &new_units), (0, &old_units)] {
        for u in list.iter() {
            let g = groups.entry(u.group.as_str()).or_insert_with(|| {
                let rank = match u.p.container {
                    Container::Body | Container::Table { .. } | Container::TextBox => 0,
                    Container::Footnote { .. } | Container::Endnote { .. } => 1,
                    Container::Header { .. } | Container::Footer { .. } => 2,
                    Container::Comment { .. } => 3,
                };
                let at = match u.p.container {
                    Container::Comment { .. } => {
                        numbered(&u.p.label, "批注 ").unwrap_or(usize::MAX)
                    }
                    _ => order.len(),
                };
                order.push((rank, at, u.group.as_str()));
                (Vec::new(), Vec::new())
            });
            if side == 1 { &mut g.1 } else { &mut g.0 }.push(u);
        }
    }
    order.sort();
    let mut items = Vec::new();
    // 新文件的正文段号 → 改之前的（加的段是它前面那一段），给脚注、批注这类找它们在正文的哪一段
    let mut body_map: HashMap<usize, usize> = HashMap::new();
    for (_, _, g) in &order {
        let (o, n) = &groups[g];
        let start = items.len();
        group_items(o, n, &mut items, &mut body_map);
        if *g != "body" {
            for it in &mut items[start..] {
                if let Some(at) = it.spot.body.take() {
                    let at = if it.old_para.is_some() {
                        at
                    } else {
                        body_map.get(&at).copied().unwrap_or(at)
                    };
                    it.spot.body = Some(at);
                    it.spot.range = it.spot.added.then_some((at, at));
                }
            }
        }
    }
    Preview {
        items,
        created: old.is_none(),
    }
}

impl Preview {
    /// 一共几段变了
    pub fn total(&self) -> usize {
        self.items.len()
    }

    /// 写进工具结果的 `data`：`items`（前 [`MAX_ITEMS`] 条），多了加 `items_more`
    pub fn put(&self, data: &mut Value) {
        let shown: Vec<&Item> = self.items.iter().take(MAX_ITEMS).collect();
        data["items"] = json!(shown);
        if self.items.len() > MAX_ITEMS {
            data["items_more"] = json!(self.items.len() - MAX_ITEMS);
        }
    }

    /// 文字末尾的「逐段对照」一节（开头带空行）
    pub fn section(&self) -> String {
        let mut out = String::from("\n\n");
        if self.items.is_empty() {
            out.push_str("逐段对照：读回来各段的字、样式名、粗斜体下划线、批注、修订、公式都没变（样式的定义、页面、字体字号行距这类格式不在对照里）。");
            return out;
        }
        let total = self.items.len();
        if self.created {
            let _ = write!(out, "逐段对照（新文件 {total} 段");
        } else {
            let _ = write!(out, "逐段对照（{total} 段有变化");
        }
        if total > TEXT_ITEMS {
            let _ = write!(out, "，这里列前 {TEXT_ITEMS} 段");
        }
        out.push_str("）：");
        for it in self.items.iter().take(TEXT_ITEMS) {
            out.push_str("\n- ");
            out.push_str(&it.line(self.created));
        }
        if total > TEXT_ITEMS {
            let more = total - TEXT_ITEMS;
            if total > MAX_ITEMS {
                let _ = write!(
                    out,
                    "\n……还有 {more} 段没列（data.items 里有前 {MAX_ITEMS} 段）。"
                );
            } else {
                let _ = write!(out, "\n……还有 {more} 段没列（全在 data.items 里）。");
            }
        }
        out
    }
}

impl Item {
    /// 文字里的一行：「第 12 段：「旧」→「新」（注）」
    pub fn line(&self, created: bool) -> String {
        let q = |s: &Option<String>| quote(s.as_deref().unwrap_or(""));
        let mut out = match self.kind {
            Kind::Changed => {
                let moved = match (self.container.is_none(), self.old_para) {
                    (true, Some(o)) if o != self.para => format!("（原第 {o} 段）"),
                    _ => String::new(),
                };
                if self.before == self.after {
                    format!("{}{moved}：{}", self.label, q(&self.after))
                } else {
                    format!(
                        "{}{moved}：{} → {}",
                        self.label,
                        q(&self.before),
                        q(&self.after)
                    )
                }
            }
            Kind::Added if created => format!("{}：{}", self.label, q(&self.after)),
            Kind::Added => format!("{}（新加）：{}", self.label, q(&self.after)),
            Kind::Deleted => format!("原{}（删了）：{}", self.label, q(&self.before)),
        };
        if !self.note.is_empty() {
            let _ = write!(out, "（{}）", self.note);
        }
        out
    }
}

fn quote(s: &str) -> String {
    if s.is_empty() {
        return "（空段）".into();
    }
    format!("「{}」", clip(&s.replace(['\n', '\t'], " "), TEXT_CHARS))
}

/// 截到 `max` 个字，截了标「…」
pub(crate) fn clip(s: &str, max: usize) -> String {
    let mut out: String = s.chars().take(max).collect();
    if s.chars().nth(max).is_some() {
        out.push('…');
    }
    out
}

// ---------- 每段的看法 ----------

/// 一段：在哪组、看法、说明要用的东西
struct Unit<'a> {
    p: &'a Para,
    group: String,
    /// 看法：一样就算没变
    look: String,
    /// 段里的批注：(`w:id`, 显示的编号)
    comments: Vec<(i64, usize)>,
    footnotes: usize,
    endnotes: usize,
    /// 碰到这一段的修订：(内容, 编号)
    revisions: Vec<(String, usize)>,
    /// 段里别的东西（图片、文本框……）
    other: Vec<String>,
    /// 批注：回的是哪一条（`w:id`）
    reply_to: Option<i64>,
}

pub(crate) fn group_of(c: &Container) -> String {
    match c {
        Container::Body | Container::Table { .. } | Container::TextBox => "body".into(),
        Container::Footnote { id } => format!("footnote {id}"),
        Container::Endnote { id } => format!("endnote {id}"),
        Container::Header { section, kind } => format!("header {section} {kind:?}"),
        Container::Footer { section, kind } => format!("footer {section} {kind:?}"),
        Container::Comment { id } => format!("comment {id}"),
    }
}

/// 正文里的容器算进看法：表格格子只记「格」（不按第几个表格、第几行第几格：加删表格、行、列以后，
/// 后面没动的格子照样对得上，不算改了）
fn place_of(c: &Container) -> String {
    match c {
        Container::Table { .. } => "格".into(),
        Container::TextBox => "文本框".into(),
        _ => String::new(),
    }
}

/// 「批注 3」「脚注 2」这类后面的编号
fn numbered(h: &str, head: &str) -> Option<usize> {
    h.strip_prefix(head)?.trim().parse().ok()
}

fn units(r: &Reading) -> Vec<Unit<'_>> {
    // 批注的显示编号 → `w:id`（批注一节第一段的「批注 k」）
    let mut comment_id: HashMap<usize, i64> = HashMap::new();
    for p in &r.comments {
        if let (Container::Comment { id }, Some(k)) = (&p.container, numbered(&p.label, "批注 "))
        {
            comment_id.insert(k, *id);
        }
    }
    let revision: HashMap<usize, String> = r
        .revisions
        .iter()
        .map(|v| {
            (
                v.index,
                format!(
                    "{:?}|{}|{}|{}",
                    v.kind,
                    v.author,
                    v.date.as_deref().unwrap_or(""),
                    v.text
                ),
            )
        })
        .collect();
    r.paras
        .iter()
        .chain(&r.notes)
        .chain(&r.headers)
        .chain(&r.comments)
        .filter(|p| !p.copy)
        .map(|p| unit(p, &comment_id, &revision))
        .collect()
}

fn unit<'a>(
    p: &'a Para,
    comment_id: &HashMap<usize, i64>,
    revision: &HashMap<usize, String>,
) -> Unit<'a> {
    let (mut comments, mut footnotes, mut endnotes, mut other) = (Vec::new(), 0, 0, Vec::new());
    for h in &p.has {
        if let Some(k) = numbered(h, "批注 ") {
            comments.push((comment_id.get(&k).copied().unwrap_or(-(k as i64)), k));
        } else if numbered(h, "脚注 ").is_some() {
            footnotes += 1;
        } else if numbered(h, "尾注 ").is_some() {
            endnotes += 1;
        } else if h.starts_with("修订") || (h == "公式" && !p.math.is_empty()) {
            // 修订按下面的内容比；公式按 LaTeX 比
        } else {
            other.push(h.clone());
        }
    }
    let revisions: Vec<(String, usize)> = p
        .revisions
        .iter()
        .map(|n| (revision.get(n).cloned().unwrap_or_default(), *n))
        .collect();
    let reply_to = p
        .reply_to
        .map(|k| comment_id.get(&k).copied().unwrap_or(-(k as i64)));
    let mut look = String::new();
    let mut add = |s: &str| {
        look.push_str(s);
        look.push('\u{1}');
    };
    add(&place_of(&p.container));
    add(&p.style);
    add(&p.text);
    for (id, _) in &comments {
        add(&format!("批注#{id}"));
    }
    add(&format!("脚注{footnotes} 尾注{endnotes}"));
    for (sig, _) in &revisions {
        add(sig);
    }
    for o in &other {
        add(o);
    }
    for m in &p.math {
        add(m);
    }
    if matches!(p.container, Container::Comment { .. }) {
        add(&format!("{} {:?}", p.resolved, reply_to));
    }
    Unit {
        p,
        group: group_of(&p.container),
        look,
        comments,
        footnotes,
        endnotes,
        revisions,
        other,
        reply_to,
    }
}

// ---------- 对齐 ----------

/// 对齐的一步
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Same(usize, usize),
    Old(usize),
    New(usize),
    /// 表格两行之间：没对上的不跨行配
    Cut,
}

/// LCS 用整张表的上限（格子数）；再大先用窗口贪心对齐
const LCS_CELLS: usize = 4_000_000;
/// 一截没对上的按相似度配对的上限（格子数）；再大按位置配
const PAIR_CELLS: usize = 40_000;
/// 贪心对齐往前看几段
const WINDOW: usize = 64;

fn align(old: &[u64], new: &[u64]) -> Vec<Step> {
    let (n, m) = (old.len(), new.len());
    let mut pre = 0;
    while pre < n && pre < m && old[pre] == new[pre] {
        pre += 1;
    }
    let mut suf = 0;
    while suf < n - pre && suf < m - pre && old[n - 1 - suf] == new[m - 1 - suf] {
        suf += 1;
    }
    let mut steps: Vec<Step> = (0..pre).map(|i| Step::Same(i, i)).collect();
    let (o, w) = (&old[pre..n - suf], &new[pre..m - suf]);
    let mid = if o.len().saturating_mul(w.len()) <= LCS_CELLS {
        lcs(o, w)
    } else {
        greedy(o, w)
    };
    steps.extend(mid.into_iter().map(|s| match s {
        Step::Same(i, j) => Step::Same(i + pre, j + pre),
        Step::Old(i) => Step::Old(i + pre),
        Step::New(j) => Step::New(j + pre),
        Step::Cut => Step::Cut,
    }));
    steps.extend((0..suf).map(|k| Step::Same(n - suf + k, m - suf + k)));
    steps
}

fn lcs(old: &[u64], new: &[u64]) -> Vec<Step> {
    let (n, m) = (old.len(), new.len());
    let w = m + 1;
    // len[i][j]：old[i..]、new[j..] 的 LCS 长度
    let mut len = vec![0u32; (n + 1) * w];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            len[i * w + j] = if old[i] == new[j] {
                len[(i + 1) * w + j + 1] + 1
            } else {
                len[(i + 1) * w + j].max(len[i * w + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::with_capacity(n + m);
    while i < n && j < m {
        if old[i] == new[j] {
            out.push(Step::Same(i, j));
            i += 1;
            j += 1;
        } else if len[(i + 1) * w + j] >= len[i * w + j + 1] {
            out.push(Step::Old(i));
            i += 1;
        } else {
            out.push(Step::New(j));
            j += 1;
        }
    }
    out.extend((i..n).map(Step::Old));
    out.extend((j..m).map(Step::New));
    out
}

/// 太大的一截：一样的就对上；不一样时往前看 [`WINDOW`] 段找下一个对得上的
fn greedy(old: &[u64], new: &[u64]) -> Vec<Step> {
    let (n, m) = (old.len(), new.len());
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::with_capacity(n + m);
    while i < n && j < m {
        if old[i] == new[j] {
            out.push(Step::Same(i, j));
            i += 1;
            j += 1;
            continue;
        }
        let in_new = (1..WINDOW).find(|k| new.get(j + k) == Some(&old[i]));
        let in_old = (1..WINDOW).find(|k| old.get(i + k) == Some(&new[j]));
        match (in_new, in_old) {
            (Some(a), Some(b)) if a <= b => {
                out.extend((j..j + a).map(Step::New));
                j += a;
            }
            (Some(a), None) => {
                out.extend((j..j + a).map(Step::New));
                j += a;
            }
            (_, Some(b)) => {
                out.extend((i..i + b).map(Step::Old));
                i += b;
            }
            (None, None) => {
                out.push(Step::Old(i));
                out.push(Step::New(j));
                i += 1;
                j += 1;
            }
        }
    }
    out.extend((i..n).map(Step::Old));
    out.extend((j..m).map(Step::New));
    out
}

fn hash(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// 一张表格：格子里的段从第几个到第几个，每行到哪里为止
struct Rows {
    range: (usize, usize),
    /// 每行的 [开头, 结尾)
    rows: Vec<(usize, usize)>,
}

/// 正文里的表格（最外层的；套着的表格、格子里的文本框算在外层那一行里）
fn tables_of(list: &[&Unit]) -> Vec<Rows> {
    let cell = |u: &Unit| match u.p.container {
        Container::Table { table, row, .. } => Some((table, row)),
        _ => None,
    };
    let mut last: HashMap<usize, usize> = HashMap::new();
    for (k, u) in list.iter().enumerate() {
        if let Some((t, _)) = cell(u) {
            last.insert(t, k);
        }
    }
    let mut out = Vec::new();
    let mut k = 0;
    while k < list.len() {
        let Some((t, _)) = cell(list[k]) else {
            k += 1;
            continue;
        };
        let end = last[&t] + 1;
        let mut rows: Vec<(usize, usize)> = Vec::new();
        let mut now = None;
        for (x, u) in list[k..end].iter().enumerate() {
            if let Some((_, r)) = cell(u).filter(|c| c.0 == t)
                && now != Some(r)
            {
                now = Some(r);
                rows.push((k + x, end));
            }
            if let [.., a, b] = rows.as_mut_slice() {
                a.1 = b.0;
            }
        }
        out.push(Rows {
            range: (k, end),
            rows,
        });
        k = end;
    }
    out
}

/// 照行对齐：先整份按段对一遍，看哪两张表格是同一张（一样的格子最多、互相都是）；是同一张的先对行、再对行里的格子，
/// 表格之间的段各自再对。加行又改格时，按段对会把别的行里一样的字对上
fn align_units(old: &[&Unit], new: &[&Unit], oh: &[u64], nh: &[u64]) -> Vec<Step> {
    let flat = align(oh, nh);
    let (ot, nt) = (tables_of(old), tables_of(new));
    if ot.is_empty() || nt.is_empty() || flat.iter().all(|s| matches!(s, Step::Same(..))) {
        return flat;
    }
    let owner = |tables: &[Rows], n: usize| -> Vec<Option<usize>> {
        let mut v = vec![None; n];
        for (k, t) in tables.iter().enumerate() {
            v[t.range.0..t.range.1].fill(Some(k));
        }
        v
    };
    let (oo, no) = (owner(&ot, old.len()), owner(&nt, new.len()));
    let mut votes: HashMap<(usize, usize), usize> = HashMap::new();
    for s in &flat {
        if let Step::Same(i, j) = *s
            && let (Some(a), Some(b)) = (oo[i], no[j])
        {
            *votes.entry((a, b)).or_default() += 1;
        }
    }
    let mut same: Vec<(usize, usize)> = votes
        .iter()
        .filter(|((a, b), n)| {
            votes
                .iter()
                .all(|((x, y), m)| (x, y) == (a, b) || (x != a && y != b) || m < n)
        })
        .map(|(k, _)| *k)
        .collect();
    same.sort_unstable();
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    let plain = |out: &mut Vec<Step>, i: (usize, usize), j: (usize, usize)| {
        out.extend(shifted(align(&oh[i.0..i.1], &nh[j.0..j.1]), i.0, j.0));
    };
    for (a, b) in same {
        let (a, b) = (&ot[a], &nt[b]);
        if a.range.0 < i || b.range.0 < j {
            continue;
        }
        plain(&mut out, (i, a.range.0), (j, b.range.0));
        out.push(Step::Cut);
        align_rows(a, b, old, new, oh, nh, &mut out);
        (i, j) = (a.range.1, b.range.1);
    }
    plain(&mut out, (i, old.len()), (j, new.len()));
    out
}

fn shifted(steps: Vec<Step>, i: usize, j: usize) -> impl Iterator<Item = Step> {
    steps.into_iter().map(move |s| match s {
        Step::Same(a, b) => Step::Same(a + i, b + j),
        Step::Old(a) => Step::Old(a + i),
        Step::New(b) => Step::New(b + j),
        Step::Cut => Step::Cut,
    })
}

/// 同一张表格：行按整行的看法对，没对上的按 [`row_score`] 配，剩下的整行加、整行删；配上的行再对格子
fn align_rows(
    a: &Rows,
    b: &Rows,
    old: &[&Unit],
    new: &[&Unit],
    oh: &[u64],
    nh: &[u64],
    out: &mut Vec<Step>,
) {
    let key = |h: &[u64], r: &(usize, usize)| {
        let row: Vec<String> = h[r.0..r.1].iter().map(u64::to_string).collect();
        hash(&row.join(","))
    };
    let ok: Vec<u64> = a.rows.iter().map(|r| key(oh, r)).collect();
    let nk: Vec<u64> = b.rows.iter().map(|r| key(nh, r)).collect();
    let pair = |x: usize, y: usize, out: &mut Vec<Step>| {
        let (o, n) = (a.rows[x], b.rows[y]);
        if o.1 - o.0 == n.1 - n.0 {
            for (i, j) in (o.0..o.1).zip(n.0..n.1) {
                if oh[i] == nh[j] {
                    out.push(Step::Same(i, j));
                } else {
                    out.extend([Step::Old(i), Step::New(j)]);
                }
            }
        } else {
            out.extend(shifted(align(&oh[o.0..o.1], &nh[n.0..n.1]), o.0, n.0));
        }
        out.push(Step::Cut);
    };
    let whole = |rows: &[usize], olds: bool, out: &mut Vec<Step>| {
        for &x in rows {
            if olds {
                out.extend((a.rows[x].0..a.rows[x].1).map(Step::Old));
            } else {
                out.extend((b.rows[x].0..b.rows[x].1).map(Step::New));
            }
        }
        if !rows.is_empty() {
            out.push(Step::Cut);
        }
    };
    // 没对上的几行：两边行数一样、又没有像的就按先后配（整行重写）
    let loose = |xs: &[usize], ys: &[usize], out: &mut Vec<Step>| {
        if xs.len() == ys.len() {
            for (&x, &y) in xs.iter().zip(ys) {
                pair(x, y, out);
            }
        } else {
            whole(xs, true, out);
            whole(ys, false, out);
        }
    };
    let flush = |xs: &mut Vec<usize>, ys: &mut Vec<usize>, out: &mut Vec<Step>| {
        let score = |i: usize, j: usize| {
            let (o, n) = (a.rows[xs[i]], b.rows[ys[j]]);
            row_score(&old[o.0..o.1], &new[n.0..n.1])
        };
        let (mut i, mut j) = (0, 0);
        for (x, y) in best_pairs(xs.len(), ys.len(), score) {
            loose(&xs[i..x], &ys[j..y], out);
            pair(xs[x], ys[y], out);
            (i, j) = (x + 1, y + 1);
        }
        loose(&xs[i..], &ys[j..], out);
        xs.clear();
        ys.clear();
    };
    let (mut xs, mut ys) = (Vec::new(), Vec::new());
    for s in align(&ok, &nk) {
        match s {
            Step::Same(x, y) => {
                flush(&mut xs, &mut ys, out);
                pair(x, y, out);
            }
            Step::Old(x) => xs.push(x),
            Step::New(y) => ys.push(y),
            Step::Cut => {}
        }
    }
    flush(&mut xs, &mut ys, out);
}

/// 两行有多像（0–1）：第一格多半是这一行的名字，占一半多一点；其余看有几格一样
fn row_score(old: &[&Unit], new: &[&Unit]) -> f64 {
    let (Some((of, or)), Some((nf, nr))) = (old.split_first(), new.split_first()) else {
        return 0.0;
    };
    let first = if of.look == nf.look {
        1.0
    } else {
        similar(&of.p.plain, &nf.p.plain) * 0.9
    };
    if or.is_empty() && nr.is_empty() {
        return first;
    }
    let mut bag: HashMap<&str, usize> = HashMap::new();
    for u in or {
        *bag.entry(&u.look).or_default() += 1;
    }
    let mut common = 0;
    for u in nr {
        if let Some(n) = bag.get_mut(u.look.as_str()).filter(|n| **n > 0) {
            *n -= 1;
            common += 1;
        }
    }
    0.55 * first + 0.45 * (2 * common) as f64 / (or.len() + nr.len()) as f64
}

/// 按分配对：单调、总分最大，太不像的不配；太大的不算（交空的）
fn best_pairs(n: usize, m: usize, score: impl Fn(usize, usize) -> f64) -> Vec<(usize, usize)> {
    const AT_LEAST: f64 = 0.2;
    crate::compare::pair_by(n, m, |i, j| Some(score(i, j)).filter(|s| *s >= AT_LEAST))
}

/// 两段字的相似度（字的二元组的 Dice 系数，0–1）
fn similar(a: &str, b: &str) -> f64 {
    let grams = |s: &str| -> HashMap<(char, char), usize> {
        let cs: Vec<char> = s.chars().filter(|c| !c.is_whitespace()).collect();
        let mut m = HashMap::new();
        if cs.len() == 1 {
            *m.entry((cs[0], '\0')).or_default() += 1;
        }
        for w in cs.windows(2) {
            *m.entry((w[0], w[1])).or_default() += 1;
        }
        m
    };
    let (ga, gb) = (grams(a), grams(b));
    let (na, nb): (usize, usize) = (ga.values().sum(), gb.values().sum());
    if na + nb == 0 {
        return 1.0;
    }
    let common: usize = ga
        .iter()
        .map(|(k, v)| (*v).min(gb.get(k).copied().unwrap_or(0)))
        .sum();
    2.0 * common as f64 / (na + nb) as f64
}

/// 没对上的一截：段数一样按位置配；不一样按相似度配（单调、总分最大，太不像的不配）
fn pair_run(old: &[&Unit], new: &[&Unit]) -> Vec<Step> {
    let (n, m) = (old.len(), new.len());
    if n == m || n == 0 || m == 0 || n * m > PAIR_CELLS {
        let k = n.min(m);
        let mut out: Vec<Step> = (0..k).map(|i| Step::Same(i, i)).collect();
        out.extend((k..n).map(Step::Old));
        out.extend((k..m).map(Step::New));
        return out;
    }
    const AT_LEAST: f64 = 0.2;
    let w = m + 1;
    let sim: Vec<f64> = (0..n * m)
        .map(|x| {
            let (a, b) = (old[x / m].p, new[x % m].p);
            let s = similar(&a.plain, &b.plain);
            if s >= AT_LEAST { s } else { -1.0 }
        })
        .collect();
    // best[i][j]：old[i..]、new[j..] 能配出的最大总分
    let mut best = vec![0f64; (n + 1) * w];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            let s = sim[i * m + j];
            let pair = if s > 0.0 {
                best[(i + 1) * w + j + 1] + s
            } else {
                f64::MIN
            };
            best[i * w + j] = pair.max(best[(i + 1) * w + j]).max(best[i * w + j + 1]);
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < n && j < m {
        let s = sim[i * m + j];
        if s > 0.0 && best[i * w + j] == best[(i + 1) * w + j + 1] + s {
            out.push(Step::Same(i, j));
            i += 1;
            j += 1;
        } else if best[i * w + j] == best[(i + 1) * w + j] {
            out.push(Step::Old(i));
            i += 1;
        } else {
            out.push(Step::New(j));
            j += 1;
        }
    }
    out.extend((i..n).map(Step::Old));
    out.extend((j..m).map(Step::New));
    out
}

/// 一组（同一容器）里的变了的段，按新文件的先后（删掉的放在原来的位置）。正文这一组顺带填 `body_map`
/// （新文件的段号 → 改之前的，加的段是它前面那一段）
fn group_items(
    old: &[&Unit],
    new: &[&Unit],
    items: &mut Vec<Item>,
    body_map: &mut HashMap<usize, usize>,
) {
    let oh: Vec<u64> = old.iter().map(|u| hash(&u.look)).collect();
    let nh: Vec<u64> = new.iter().map(|u| hash(&u.look)).collect();
    let steps = align_units(old, new, &oh, &nh);
    // 每个新段前面最近的旧段（段号）
    let mut prev: Vec<usize> = vec![0; new.len()];
    let mut last = 0;
    for s in &steps {
        match *s {
            Step::Same(i, j) => {
                last = old[i].p.para;
                prev[j] = last;
            }
            Step::Old(i) => last = old[i].p.para,
            Step::New(j) => prev[j] = last,
            Step::Cut => {}
        }
    }
    // 没对上的几截各自配对；顺带记每个新段在改之前的文档里夹在哪（见 `Spot::range`）
    let mut pairs: Vec<Step> = Vec::new();
    let mut gaps = Gaps {
        tight: vec![(0, 0); new.len()],
        wide: vec![(0, 0); new.len()],
    };
    let (mut run_o, mut run_n): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
    // 前面最近一段一样的（或上一行的末尾）、到它后面删掉的最后一段
    let mut near = (0, 0);
    for s in &steps {
        match *s {
            Step::Same(i, _) => {
                flush(
                    old, new, near, &mut run_o, &mut run_n, &mut pairs, &mut gaps,
                );
                near = (old[i].p.para, old[i].p.para);
            }
            Step::Cut => {
                let rewritten = !run_o.is_empty() && !run_n.is_empty();
                let top = flush(
                    old, new, near, &mut run_o, &mut run_n, &mut pairs, &mut gaps,
                );
                near = (if rewritten { top } else { near.0 }, top);
            }
            Step::Old(i) => run_o.push(i),
            Step::New(j) => run_n.push(j),
        }
    }
    flush(
        old, new, near, &mut run_o, &mut run_n, &mut pairs, &mut gaps,
    );
    let body = new
        .first()
        .or(old.first())
        .is_some_and(|u| u.group == "body");
    if body {
        for s in steps.iter().chain(&pairs) {
            match *s {
                Step::Same(i, j) => {
                    body_map.insert(new[j].p.para, old[i].p.para);
                }
                Step::New(j) => {
                    body_map.entry(new[j].p.para).or_insert(prev[j]);
                }
                Step::Old(_) | Step::Cut => {}
            }
        }
    }
    let start = items.len();
    for s in &pairs {
        items.push(match *s {
            Step::Cut => continue,
            Step::Same(i, j) => {
                let mut it = changed(old[i], new[j]);
                it.spot.own_range = Some(gaps.wide[j]);
                if body {
                    it.spot.range = Some(gaps.wide[j]);
                }
                it
            }
            Step::Old(i) => deleted(old[i]),
            Step::New(j) => {
                let mut it = added(new[j]);
                it.spot.own_range = Some(gaps.tight[j]);
                if body {
                    it.spot.body = Some(prev[j]);
                    it.spot.range = Some(gaps.tight[j]);
                }
                it
            }
        });
    }
    merges(&pairs, old, new, &mut items[start..]);
}

/// 新段在改之前的文档里夹在哪两段之间（段号，两头都含；0 是最前面）
struct Gaps {
    /// 加的段：前一个对上（一样或配成「改了」）的段 .. 到下一个对上的段之前删掉的最后一段
    tight: Vec<(usize, usize)>,
    /// 配成「改了」的段：它所在没对上的一截（LCS 前一个一样的段 .. 这一截里删掉的最后一段）
    wide: Vec<(usize, usize)>,
}

/// 没对上的一截配对，记进 `pairs` 和 `gaps`；`near` 是这一截前面一样的那段（没有是 0）和它后面已经删掉的最后一段。
/// 交回这一截里删掉的最后一段
#[allow(clippy::too_many_arguments)]
fn flush(
    old: &[&Unit],
    new: &[&Unit],
    near: (usize, usize),
    run_o: &mut Vec<usize>,
    run_n: &mut Vec<usize>,
    pairs: &mut Vec<Step>,
    gaps: &mut Gaps,
) -> usize {
    let (anchor, reach) = near;
    if run_o.is_empty() && run_n.is_empty() {
        return reach;
    }
    let o: Vec<&Unit> = run_o.iter().map(|&i| old[i]).collect();
    let n: Vec<&Unit> = run_n.iter().map(|&j| new[j]).collect();
    let top = run_o
        .iter()
        .map(|&i| old[i].p.para)
        .max()
        .unwrap_or(reach)
        .max(reach);
    for &j in run_n.iter() {
        gaps.wide[j] = (anchor, top);
    }
    // 加的段：按配好的先后，夹在前后两个配上的段之间（中间删掉的段都算）
    let (mut lo, mut hi, mut waiting) = (anchor, reach, Vec::new());
    let mut close = |lo: usize, hi: usize, waiting: &mut Vec<usize>| {
        for j in waiting.drain(..) {
            gaps.tight[j] = (lo, hi.max(lo));
        }
    };
    for s in pair_run(&o, &n) {
        let s = match s {
            Step::Same(a, b) => Step::Same(run_o[a], run_n[b]),
            Step::Old(a) => Step::Old(run_o[a]),
            Step::New(b) => Step::New(run_n[b]),
            Step::Cut => continue,
        };
        match s {
            Step::Same(i, _) => {
                close(lo, hi, &mut waiting);
                lo = old[i].p.para;
                hi = lo;
            }
            Step::Old(i) => hi = hi.max(old[i].p.para),
            Step::New(j) => waiting.push(j),
            Step::Cut => {}
        }
        pairs.push(s);
    }
    close(lo, hi, &mut waiting);
    run_o.clear();
    run_n.clear();
    top
}

/// 这一段在改之前的文档里的位置：正文是段号，脚注、批注这类是它在正文的哪一段（新段的先写新编号，回头换）
fn spot_of(u: &Unit, old: bool) -> crate::origin::Spot {
    let body = match u.p.container {
        Container::Body | Container::Table { .. } | Container::TextBox => Some(u.p.para),
        _ => u.p.at,
    };
    crate::origin::Spot {
        group: u.group.clone(),
        body: if old || body.is_some() { body } else { None },
        added: !old,
        range: None,
        own: old.then_some(u.p.para),
        own_range: None,
        anchor: u
            .p
            .anchor
            .as_ref()
            .map(|a| (group_of(&a.container), a.para)),
        // 加的批注回的是哪一条
        parent: match (old, u.reply_to) {
            (false, Some(id)) => Some(format!("comment {id}")),
            _ => None,
        },
        text: if old {
            String::new()
        } else {
            u.p.plain.trim().to_string()
        },
        marks: false,
    }
}

/// 两段只差批注、脚注尾注的标记
fn marks_only(o: &Unit, n: &Unit) -> bool {
    !o.group.starts_with("comment ")
        && o.p.style == n.p.style
        && o.p.text == n.p.text
        && o.p.math == n.p.math
        && o.revisions
            .iter()
            .map(|r| &r.0)
            .eq(n.revisions.iter().map(|r| &r.0))
        && o.other == n.other
}

/// 并段：改了的一段，字正好是旧文件里它和挨着的、删掉的几段连起来（接受了段落标记的删除、`word_edit` 并段）
fn merges(pairs: &[Step], old: &[&Unit], new: &[&Unit], items: &mut [Item]) {
    let deleted: HashMap<usize, usize> = pairs
        .iter()
        .enumerate()
        .filter_map(|(k, s)| match s {
            Step::Old(i) => Some((*i, k)),
            _ => None,
        })
        .collect();
    for (k, s) in pairs.iter().enumerate() {
        let Step::Same(i, j) = *s else { continue };
        let mut a = i;
        while a > 0 && deleted.contains_key(&(a - 1)) {
            a -= 1;
        }
        let mut b = i;
        while deleted.contains_key(&(b + 1)) {
            b += 1;
        }
        if a == b {
            continue;
        }
        let want: String = new[j]
            .p
            .plain
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        // 从 a..=b 里找包含 i 的、连起来正好是新段的一截
        let found = (a..=i).find_map(|x| {
            (i..=b)
                .find(|&y| {
                    let got: String = (x..=y)
                        .flat_map(|t| old[t].p.plain.chars())
                        .filter(|c| !c.is_whitespace())
                        .collect();
                    y > x && got == want
                })
                .map(|y| (x, y))
        });
        let Some((x, y)) = found else { continue };
        let nums: Vec<String> = (x..=y).map(|t| old[t].p.para.to_string()).collect();
        let what = if old[x].p.container == Container::Body {
            format!("第 {} 段并成了一段", nums.join("、"))
        } else {
            format!("{} 段并成了一段", nums.len())
        };
        let it = &mut items[k];
        it.note = if it.note.is_empty() {
            what
        } else {
            format!("{what}；{}", it.note)
        };
        for t in (x..=y).filter(|&t| t != i) {
            if let Some(&d) = deleted.get(&t) {
                items[d].note = format!("并进了{}", new[j].p.label);
            }
        }
    }
}

pub(crate) fn container_of(p: &Para) -> Option<Container> {
    (p.container != Container::Body).then(|| p.container.clone())
}

fn changed(o: &Unit, n: &Unit) -> Item {
    Item {
        op: String::new(),
        index: 0,
        follow: false,
        shared: Vec::new(),
        spot: crate::origin::Spot {
            marks: marks_only(o, n),
            ..spot_of(o, true)
        },
        kind: Kind::Changed,
        para: n.p.para,
        old_para: Some(o.p.para),
        container: container_of(n.p),
        label: n.p.label.clone(),
        before: Some(clip(&o.p.text, MAX_CHARS)),
        after: Some(clip(&n.p.text, MAX_CHARS)),
        note: note(o, n),
    }
}

fn added(n: &Unit) -> Item {
    let mut notes = Vec::new();
    if !n.p.math.is_empty() {
        notes.push(format!("公式 {} 个", n.p.math.len()));
    }
    for (_, k) in &n.comments {
        notes.push(format!("带批注 {k}"));
    }
    if !n.revisions.is_empty() {
        notes.push(format!("修订 {}", numbers(n.revisions.iter().map(|r| r.1))));
    }
    Item {
        op: String::new(),
        index: 0,
        follow: false,
        shared: Vec::new(),
        spot: spot_of(n, false),
        kind: Kind::Added,
        para: n.p.para,
        old_para: None,
        container: container_of(n.p),
        label: n.p.label.clone(),
        before: None,
        after: Some(clip(&n.p.text, MAX_CHARS)),
        note: notes.join("；"),
    }
}

fn deleted(o: &Unit) -> Item {
    Item {
        op: String::new(),
        index: 0,
        follow: false,
        shared: Vec::new(),
        spot: spot_of(o, true),
        kind: Kind::Deleted,
        para: o.p.para,
        old_para: Some(o.p.para),
        container: container_of(o.p),
        label: o.p.label.clone(),
        before: Some(clip(&o.p.text, MAX_CHARS)),
        after: None,
        note: String::new(),
    }
}

fn numbers(list: impl Iterator<Item = usize>) -> String {
    list.map(|n| n.to_string()).collect::<Vec<_>>().join("、")
}

/// 多重集合的差：`a` 里有、`b` 里没有（按个数）
fn minus<'x, T: PartialEq, U: Copy>(a: &'x [(T, U)], b: &[(T, U)]) -> Vec<&'x (T, U)> {
    let mut used = vec![false; b.len()];
    a.iter()
        .filter(|x| {
            match b
                .iter()
                .enumerate()
                .position(|(k, y)| !used[k] && y.0 == x.0)
            {
                Some(k) => {
                    used[k] = true;
                    false
                }
                None => true,
            }
        })
        .collect()
}

fn note(o: &Unit, n: &Unit) -> String {
    let (a, b) = (o.p, n.p);
    let mut out: Vec<String> = Vec::new();
    if a.style != b.style {
        out.push(format!("样式 {} → {}", a.style, b.style));
    }
    if a.plain == b.plain && a.text != b.text {
        out.push("格式变了，字一样".into());
    }
    let gone = minus(&o.comments, &n.comments);
    let came = minus(&n.comments, &o.comments);
    if !came.is_empty() {
        out.push(format!("加了批注 {}", numbers(came.iter().map(|c| c.1))));
    }
    if !gone.is_empty() {
        out.push(format!("删了批注 {}", numbers(gone.iter().map(|c| c.1))));
    }
    for (what, x, y) in [
        ("脚注", o.footnotes, n.footnotes),
        ("尾注", o.endnotes, n.endnotes),
    ] {
        if y > x {
            out.push(format!("加了{what} {} 条", y - x));
        } else if x > y {
            out.push(format!("删了{what} {} 条", x - y));
        }
    }
    let gone = minus(&o.revisions, &n.revisions);
    let came = minus(&n.revisions, &o.revisions);
    if !gone.is_empty() {
        out.push(format!(
            "修订 {} 已接受或拒绝",
            numbers(gone.iter().map(|r| r.1))
        ));
    }
    if !came.is_empty() {
        out.push(format!("写成了修订 {}", numbers(came.iter().map(|r| r.1))));
    }
    if a.math != b.math {
        let (x, y) = (a.math.len(), b.math.len());
        out.push(if y > x {
            format!("加了公式 {} 个", y - x)
        } else if x > y {
            format!("删了公式 {} 个", x - y)
        } else {
            "公式变了".into()
        });
    }
    for h in n.other.iter().filter(|h| !o.other.contains(h)) {
        out.push(format!("加了{h}"));
    }
    for h in o.other.iter().filter(|h| !n.other.contains(h)) {
        out.push(format!("去掉了{h}"));
    }
    if a.resolved != b.resolved {
        out.push(
            if b.resolved {
                "标了已解决"
            } else {
                "重新打开"
            }
            .into(),
        );
    }
    if o.reply_to != n.reply_to && n.reply_to.is_some() {
        out.push("改成了回复".into());
    }
    out.join("；")
}

// ---------- 写文件的工具共用的收尾 ----------

/// 交文件那句话在 `check_only` 时换成的说法
const NOT_HANDED: &str = "这次只预览，没交文件";

/// 写文件的工具共用的收尾：比对改之前的文档（新建给 `None`）和新文件，`data` 加 `items`（和 `items_more`；
/// 每条带 `op`、`index`，照 `resolve` 说的请求各项对，见 `origin`），`text` 末尾加「逐段对照」一节；`check_only` 时不带附件、`data` 不写 `bytes`、加 `check_only: true`，
/// `text` 开头换成「只预览「x.docx」，没交文件：」（原来的「改好了「x」：」「写好了「x」：」去掉）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn deliver(
    old: Option<&Document>,
    bytes: Vec<u8>,
    name: String,
    mime: &str,
    check_only: bool,
    text: String,
    mut data: Value,
    resolve: crate::origin::Resolve<'_>,
    cancel: &Cancel,
) -> std::result::Result<Output, ToolError> {
    cancel.check()?;
    let old_r = old
        .map(read_all)
        .transpose()
        .map_err(crate::tools::tool_error)?;
    let new_doc = Document::open(&bytes).map_err(crate::tools::tool_error)?;
    let new_r = read_all(&new_doc).map_err(crate::tools::tool_error)?;
    let mut preview = diff_readings(old_r.as_ref(), &new_r);
    cancel.check()?;
    let origins = resolve(old.zip(old_r.as_ref()));
    let skip = crate::origin::skipped(&data);
    crate::origin::attribute(&mut preview.items, &origins, &skip);
    if let Some(old_r) = old_r.as_ref() {
        crate::origin::unseen(&mut preview.items, &origins, &skip, old_r, &new_r);
    }
    if let Some(moves) = data["moves"].as_array()
        && let Some(old) = old_r.as_ref()
    {
        // diff 的底已排好序，按原段号直接列移动，重复的文字也能各归其主。
        let mut order = Vec::new();
        if let Some(map) = data.get("moves_order").and_then(Value::as_array) {
            order.resize(map.len(), 0);
            for (i, v) in map.iter().enumerate() {
                order[v.as_u64().unwrap() as usize] = i;
            }
        }
        for item in &mut preview.items {
            if item.spot.group == "body"
                && let Some(n) = item.old_para
                && let Some(&orig) = order.get(n)
            {
                item.old_para = Some(orig);
                if item.kind == Kind::Deleted {
                    item.para = orig;
                    item.label = item
                        .label
                        .replace(&format!("第 {n} 段"), &format!("第 {orig} 段"));
                }
            }
        }
        for (index, m) in moves.iter().enumerate() {
            let orig = m["para"].as_u64().unwrap() as usize;
            let end = m["end_para"].as_u64().unwrap() as usize;
            let at = m["new_para"].as_u64().unwrap() as usize;
            let from = data["moves_order"][orig].as_u64().unwrap() as usize;
            let Some(p) = old.paras.get(from - 1) else {
                continue;
            };
            preview.items.push(Item {
                op: "move".into(),
                index,
                follow: false,
                shared: vec![],
                kind: Kind::Changed,
                para: at,
                old_para: Some(orig),
                container: None,
                label: format!("第 {at} 段"),
                before: Some(clip(&p.text, MAX_CHARS)),
                after: new_r.paras.get(at - 1).map(|q| clip(&q.text, MAX_CHARS)),
                note: format!("原第 {orig}–{end} 段移到第 {at} 段"),
                spot: Default::default(),
            });
        }
        if let Some(obj) = data.as_object_mut() {
            obj.remove("moves_order");
        }
    }
    preview.put(&mut data);
    let mut text = text;
    if let (Some(old), Some(old_r)) = (old, old_r.as_ref()) {
        for w in lost_targets(old, old_r, &new_doc, &data) {
            text.push_str(&format!("\n提醒：{w}"));
            match data.get_mut("warnings").and_then(Value::as_array_mut) {
                Some(list) => list.push(json!(w)),
                None => data["warnings"] = json!([w]),
            }
        }
    }
    let mut text = text + &preview.section();
    if let Some(old) = old
        && old.package().is_strict()
        && !new_doc.package().is_strict()
    {
        data["strict_conversion"] = json!(if old.package().via_word {
            "word"
        } else {
            "engine"
        });
        let _ = write!(text, "\n{}", old.package().strict_notice());
    }
    if !check_only {
        data["bytes"] = json!(bytes.len());
        return Ok(Output {
            text,
            data,
            attachments: vec![Attachment {
                filename: name,
                mime_type: mime.into(),
                content: AttachmentContent::Bytes(bytes),
            }],
            ..Output::default()
        });
    }
    if let Some(map) = data.as_object_mut() {
        map.remove("bytes");
    }
    data["check_only"] = json!(true);
    for done in ["改好了", "写好了", "清好了", "对比好了"].map(|v| format!("{v}「{name}」："))
    {
        if let Some(at) = text.find(&done) {
            text.replace_range(at..at + done.len(), "");
            break;
        }
    }
    for handed in [
        format!("排好的「{name}」在附件里，存到哪由用户定"),
        "新文件在附件里，存到哪由用户定".to_string(),
        "文件在附件里，存到哪由用户定".to_string(),
    ] {
        text = text.replace(&handed, NOT_HANDED);
    }
    // 排版报告这类 Markdown 开头的，另起一段
    let gap = if text.starts_with('#') { "\n\n" } else { "" };
    Ok(Output {
        text: format!("只预览「{name}」，没交文件：{gap}{text}"),
        data,
        ..Output::default()
    })
}

/// 全包的书签名（小写）
fn mark_names(doc: &Document) -> HashSet<String> {
    let texts = crate::focus::Texts::of(doc);
    let mut out = HashSet::new();
    for (_, x) in texts.iter() {
        let Ok(tree) = crate::outline::parse(x) else {
            continue;
        };
        out.extend(
            tree.descendants()
                .filter(|n| crate::dom::is(n, "bookmarkStart"))
                .filter_map(|b| b.attribute((crate::NS_W, "name")))
                .map(str::to_lowercase),
        );
    }
    out
}

/// 这次删掉了书签、新文件里还有 `REF`/`PAGEREF`/`NOTEREF` 指着它的（正文、脚注、页眉都看）：每个书签一句提醒。
/// 工具自己已经提醒过的（提醒里有「未定义书签」，或写了这个书签名）不再说
fn lost_targets(old: &Document, old_r: &Reading, new: &Document, data: &Value) -> Vec<String> {
    let said: Vec<&str> = data["warnings"]
        .as_array()
        .map(|l| l.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if said.iter().any(|w| w.contains("未定义书签")) {
        return Vec::new();
    }
    let after = mark_names(new);
    let gone: HashSet<String> = mark_names(old)
        .into_iter()
        .filter(|n| !after.contains(n))
        .collect();
    if gone.is_empty() {
        return Vec::new();
    }
    find_lost(old, old_r, new, &gone, &said).unwrap_or_default()
}

fn find_lost(
    old: &Document,
    old_r: &Reading,
    new: &Document,
    gone: &HashSet<String>,
    said: &[&str],
) -> Result<Vec<String>> {
    use crate::focus::{Stories, Texts};
    let texts = Texts::of(new);
    let now = Stories::of(new, &texts)?;
    let main = new.main_part();
    // 书签名（小写）→ 现在指着它的段：正文是段号，别处是位置
    let mut lost: Vec<(String, Vec<usize>, Vec<String>)> = Vec::new();
    for (part, _, ps) in now.walks()? {
        for (i, p) in ps.iter().enumerate() {
            for code in crate::fields::codes_in(*p) {
                let tokens = crate::fields::tokens(&code);
                let word = tokens.first().map(|t| t.text.to_uppercase());
                if !matches!(word.as_deref(), Some("REF" | "PAGEREF" | "NOTEREF")) {
                    continue;
                }
                let Some(name) = tokens.iter().skip(1).find(|t| !t.switch) else {
                    continue;
                };
                let key = name.text.to_lowercase();
                if !gone.contains(&key)
                    || said
                        .iter()
                        .any(|w| w.contains(&format!("「{}」", name.text)))
                {
                    continue;
                }
                let k = lost.iter().position(|l| l.0 == key).unwrap_or_else(|| {
                    lost.push((key, Vec::new(), Vec::new()));
                    lost.len() - 1
                });
                if part == main {
                    if !lost[k].1.contains(&(i + 1)) {
                        lost[k].1.push(i + 1);
                    }
                } else if let Some(at) = now.at_of(part, *p)
                    && !lost[k].2.contains(&at.label)
                {
                    lost[k].2.push(at.label);
                }
            }
        }
    }
    if lost.is_empty() {
        return Ok(Vec::new());
    }
    let texts = Texts::of(old);
    let was = Stories::with(old, &texts, old_r.clone())?;
    Ok(lost
        .into_iter()
        .map(|(key, body, elsewhere)| {
            let at = was.mark_at(&key);
            let (text, from) = match &at {
                Some((a, plain)) if a.spot.is_main() || a.spot.container.is_none() => {
                    (plain.as_str(), format!("第 {} 段", a.para))
                }
                Some((a, plain)) => (plain.as_str(), a.label.clone()),
                None => ("", "别处".into()),
            };
            let mut list = Vec::new();
            if !body.is_empty() {
                let nums: Vec<String> = body.iter().map(ToString::to_string).collect();
                list.push(format!("第 {} 段", nums.join("、")));
            }
            list.extend(elsewhere);
            format!(
                "{}的交叉引用指着的「{}」（原{from}）已经删了，现在显示「错误!未定义书签。」：用 word_edit 改掉或删掉",
                list.join("、"),
                crate::outline::snippet(text, 20),
            )
        })
        .collect())
}

/// `check_only` 参数
pub(crate) fn check_only(args: &Value) -> bool {
    args["check_only"].as_bool().unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 新文件里书签「_Ref300」没了、第 5 段的 REF 还指着它：说第 5 段、原来那段的字；工具提醒过的不重说
    #[cfg(feature = "samples")]
    #[test]
    fn lost_bookmarks_are_named_once() {
        let mut pkg = crate::samples::build_refs();
        let old = Document::open(&pkg.write().unwrap()).unwrap();
        let x = pkg.get_str("word/document.xml").unwrap();
        let start = r#"<w:bookmarkStart w:id="300" w:name="_Ref300"/>"#;
        assert!(x.contains(start));
        pkg.set(
            "word/document.xml",
            x.replace(start, "")
                .replace(r#"<w:bookmarkEnd w:id="300"/>"#, "")
                .into_bytes(),
        );
        let new = Document::open(&pkg.write().unwrap()).unwrap();
        let old_r = read_all(&old).unwrap();
        let w = lost_targets(&old, &old_r, &new, &json!({}));
        assert_eq!(
            w,
            [
                "第 5 段的交叉引用指着的「图 1 系统结构」（原第 4 段）已经删了，现在显示「错误!未定义书签。」：用 word_edit 改掉或删掉"
            ]
        );
        let said =
            json!({ "warnings": ["REF 指的书签「_Ref300」不在了：用 word_edit 改掉或删掉"] });
        assert!(lost_targets(&old, &old_r, &new, &said).is_empty());
        assert!(lost_targets(&old, &old_r, &old, &json!({})).is_empty());
    }

    #[test]
    fn lcs_and_greedy_agree_on_small_edits() {
        let old = [1, 2, 3, 4, 5];
        let new = [1, 9, 3, 4, 7, 5];
        let a = lcs(&old, &new);
        let b = greedy(&old, &new);
        let same = |s: &[Step]| s.iter().filter(|x| matches!(x, Step::Same(..))).count();
        assert_eq!(same(&a), 4);
        assert_eq!(same(&b), 4);
        assert_eq!(same(&align(&old, &new)), 4);
    }

    #[test]
    fn clip_marks_cut_text() {
        assert_eq!(clip("一二三", 2), "一二…");
        assert_eq!(clip("一二", 2), "一二");
    }

    #[test]
    fn similarity_is_symmetric_and_bounded() {
        assert_eq!(similar("", ""), 1.0);
        assert!(similar("今天天气很好", "今天天气不错") > 0.3);
        assert!(similar("甲乙丙丁", "戊己庚辛") < 0.01);
    }
}
