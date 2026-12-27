//! 批注（设计稿 §12.3）：`word_comment` 的实现。加批注、回复、标已解决 / 重新打开、删。列出批注归
//! `word_read`（批注一节带回复和已解决）。
//!
//! - **部件**：`comments.xml`（批注的字）、`commentsExtended.xml`（`w15:commentEx`：`paraId`、`paraIdParent` 回复、
//!   `done` 已解决）、`commentsIds.xml`（`w16cid:durableId`）、`commentsExtensible.xml`（`w16cex:dateUtc`）、
//!   `people.xml`（作者）。几个部件靠批注最后一段的 `w14:paraId` 连上。`comments.xml`、`commentsExtended.xml`
//!   缺了就新建；后三个文档里本来有才跟着加删（没有不建，Word 不要求）。已有的部件按原字节只加、删自己那几行。
//! - **老式批注**（只有 `comments.xml`）：回复、标解决时给原批注最后一段补 `w14:paraId`（根上没声明 `w14` 就声明），
//!   补它在 `commentsExtended.xml` 里的一行。
//! - **正文里**：`commentRangeStart`、`commentRangeEnd` 包住批的那几个字（落在 run 中间用 `patch::put_at` 切开），
//!   后面跟一个带 `commentReference` 的 run。回复的起点紧跟原批注的起点，终点和引用 run 紧跟原批注的引用 run。
//! - **位置都按改之前的文档算**：段落用「编号 + 开头几个字」，批注用「批注 N」（`word_read` 的编号）加可选的 `was`。
//!   工具调用整批生效；同一条批注上打架的（删了又回复、标两次）报 `bad_range`。
//! - **核对**（另一条路）：`patch::verify_change`（正文每段的字一字不差、没碰的部件逐字节一样、元素个数正好是
//!   说好的增减）；再用 roxmltree 把几个批注部件和正文里的起止独立读成一张表（作者、日期、字、批的字、在第几段、
//!   回复谁、已解决），和说好的比；几个部件之间的 `paraId` / `durableId` 对得上、没有孤儿（原来就有的问题不算）；
//!   「读」读回的已解决、回复关系和这张表一样。不过报 `verify_failed`，不交文件。

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;

use engine_core::Cancel;
use roxmltree::Node;
use serde::{Deserialize, Serialize};

use crate::document::Document;
use crate::dom::{is_ns as is_el, qname};
use crate::edit::In;
use crate::focus;
use crate::outline;
use crate::package::Package;
use crate::patch::{self, Analyzed, Batch, Expect, Ids, Refused, Rels, Side, find_nth};
use crate::place::Place;
use crate::read::{Container, Para, Reading};
use crate::verify;
use crate::xml::escape_attr;
use crate::{Error, NS_W, Result};

const NS_W14: &str = "http://schemas.microsoft.com/office/word/2010/wordml";
const NS_W15: &str = "http://schemas.microsoft.com/office/word/2012/wordml";
const NS_CID: &str = "http://schemas.microsoft.com/office/word/2016/wordml/cid";
const NS_CEX: &str = "http://schemas.microsoft.com/office/word/2018/wordml/cex";
use crate::dom::NS_MC;

/// 一处改动最多几处、批注的字最长几个字、作者最长几个字
pub const MAX_OPS: usize = 200;
pub const MAX_TEXT: usize = 5000;
pub const MAX_AUTHOR: usize = 60;

/// 几个批注部件：（关系类型的最后一段，默认部件名，内容类型，关系类型）
pub(crate) const KINDS: [(&str, &str, &str, &str); 5] = [
    (
        "comments",
        "word/comments.xml",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml",
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments",
    ),
    (
        "commentsExtended",
        "word/commentsExtended.xml",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.commentsExtended+xml",
        "http://schemas.microsoft.com/office/2011/relationships/commentsExtended",
    ),
    (
        "commentsIds",
        "word/commentsIds.xml",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.commentsIds+xml",
        "http://schemas.microsoft.com/office/2016/09/relationships/commentsIds",
    ),
    (
        "commentsExtensible",
        "word/commentsExtensible.xml",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.commentsExtensible+xml",
        "http://schemas.microsoft.com/office/2018/08/relationships/commentsExtensible",
    ),
    (
        "people",
        "word/people.xml",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.people+xml",
        "http://schemas.microsoft.com/office/2011/relationships/people",
    ),
];
const COMMENTS: usize = 0;
const EXTENDED: usize = 1;
const IDS: usize = 2;
const EXTENSIBLE: usize = 3;
const PEOPLE: usize = 4;

// ---------- 参数 ----------

/// 改动的种类
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OpKind {
    Add,
    Reply,
    Resolve,
    Delete,
}

impl OpKind {
    pub fn name(self) -> &'static str {
        match self {
            OpKind::Add => "add",
            OpKind::Reply => "reply",
            OpKind::Resolve => "resolve",
            OpKind::Delete => "delete",
        }
    }
}

/// 一处改动（`word_comment` 的 `ops` 每项）；哪种要哪些字段见 [`check`]
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommentOp {
    pub op: OpKind,
    /// 仍解析旧请求的位置，明确拒绝，避免批到同号正文段。
    #[serde(default, rename = "in")]
    pub place: In,
    #[serde(default)]
    pub note: Option<usize>,
    #[serde(default)]
    pub id: Option<i64>,
    /// add：段落编号
    #[serde(default)]
    pub para: Option<usize>,
    #[serde(default)]
    pub starts_with: Option<String>,
    /// add：批这一段里的哪几个字（原样）；不给批整段
    #[serde(default)]
    pub quote: Option<String>,
    /// add：`quote` 在段里第几处（从 1 起）
    #[serde(default)]
    pub occurrence: Option<usize>,
    /// add、reply：批注的字，`\n` 分段
    #[serde(default)]
    pub text: Option<String>,
    /// reply、resolve、delete：「批注 N」的 N
    #[serde(default)]
    pub comment: Option<usize>,
    /// reply、resolve、delete：那条批注开头的几个字
    #[serde(default)]
    pub was: Option<String>,
    /// resolve：true 标已解决（默认），false 重新打开
    #[serde(default)]
    pub done: Option<bool>,
}

impl CommentOp {
    fn new(op: OpKind) -> CommentOp {
        CommentOp {
            op,
            place: In::Body,
            note: None,
            id: None,
            para: None,
            starts_with: None,
            quote: None,
            occurrence: None,
            text: None,
            comment: None,
            was: None,
            done: None,
        }
    }

    /// 在第 `para` 段的 `quote`（None：整段）上加一条批注
    pub fn add(para: usize, starts_with: &str, quote: Option<&str>, text: &str) -> CommentOp {
        CommentOp {
            para: Some(para),
            starts_with: Some(starts_with.into()),
            quote: quote.map(String::from),
            text: Some(text.into()),
            ..CommentOp::new(OpKind::Add)
        }
    }

    /// 回复「批注 N」
    pub fn reply(comment: usize, text: &str) -> CommentOp {
        CommentOp {
            comment: Some(comment),
            text: Some(text.into()),
            ..CommentOp::new(OpKind::Reply)
        }
    }

    /// 「批注 N」标已解决（`done: false` 重新打开）
    pub fn resolve(comment: usize, done: bool) -> CommentOp {
        CommentOp {
            comment: Some(comment),
            done: Some(done),
            ..CommentOp::new(OpKind::Resolve)
        }
    }

    /// 删「批注 N」（原批注连它的回复）
    pub fn delete(comment: usize) -> CommentOp {
        CommentOp {
            comment: Some(comment),
            ..CommentOp::new(OpKind::Delete)
        }
    }

    /// 带上 `was`
    pub fn was(mut self, was: &str) -> CommentOp {
        self.was = Some(was.into());
        self
    }

    /// 带上第几处
    pub fn nth(mut self, occurrence: usize) -> CommentOp {
        self.occurrence = Some(occurrence);
        self
    }
}

/// 新批注、回复的作者和日期（`2026-12-08T03:04:05Z`）
#[derive(Clone, Debug)]
pub struct Stamp {
    pub author: String,
    pub date: String,
}

impl Stamp {
    /// 现在的 UTC 时间
    pub fn now(author: &str) -> Stamp {
        Stamp {
            author: author.to_string(),
            date: crate::edit::utc_now(),
        }
    }
}

/// 参数对不对：不行交回一句原因（工具报 `bad_args`）
pub fn check(ops: &[CommentOp], author: &str) -> std::result::Result<(), String> {
    if ops.is_empty() {
        return Err("ops 是空的，至少给一处改动（列批注用 word_read）".into());
    }
    if ops.len() > MAX_OPS {
        return Err(format!("ops 最多 {MAX_OPS} 处，分几次改"));
    }
    let a = author.trim();
    if a.is_empty() {
        return Err("author 是空的".into());
    }
    if a.chars().count() > MAX_AUTHOR {
        return Err(format!("author 最长 {MAX_AUTHOR} 个字"));
    }
    // 控制字符（含制表符、换行：写进属性会被读成空格）和 XML 写不进去的字
    if let Some(c) = a
        .chars()
        .find(|c| c.is_control())
        .or_else(|| crate::xml::bad_char(a))
    {
        return Err(format!("author 里有写不进文件的字（U+{:04X}）", c as u32));
    }
    for (k, o) in ops.iter().enumerate() {
        let miss = |what: &str| Err(format!("第 {} 处（{}）{what}", k + 1, o.op.name()));
        for (field, v) in [
            ("text", &o.text),
            ("quote", &o.quote),
            ("starts_with", &o.starts_with),
            ("was", &o.was),
        ] {
            if let Some(c) = v.as_deref().and_then(crate::xml::bad_char) {
                return miss(&format!(
                    "的 {field} 里有写不进文件的控制字符（U+{:04X}）",
                    c as u32
                ));
            }
        }
        let text_ok = |o: &CommentOp| -> std::result::Result<(), String> {
            match o.text.as_deref() {
                None => Err("没写 text（批注的字）".into()),
                Some(t) if t.trim().is_empty() => Err("的 text 是空的".into()),
                Some(t) if t.chars().count() > MAX_TEXT => {
                    Err(format!("的 text 太长：最长 {MAX_TEXT} 个字"))
                }
                _ => Ok(()),
            }
        };
        match o.op {
            OpKind::Add => {
                if o.para.is_none() {
                    return miss("没写 para（段落编号，照 word_read）");
                }
                if o.starts_with.is_none() {
                    return miss(
                        "没写 starts_with（这一段开头的几个字，照 word_read 抄；没字的段写空字符串）",
                    );
                }
                if o.quote.as_deref().is_some_and(str::is_empty) {
                    return miss("的 quote 是空的：批整段就不写 quote");
                }
                if o.occurrence == Some(0) {
                    return miss("的 occurrence 从 1 起");
                }
                if let Err(why) = text_ok(o) {
                    return miss(&why);
                }
            }
            OpKind::Reply | OpKind::Resolve | OpKind::Delete => {
                if o.comment.is_none() {
                    return miss("没写 comment（word_read 列的「批注 N」的 N）");
                }
                if o.op == OpKind::Reply
                    && let Err(why) = text_ok(o)
                {
                    return miss(&why);
                }
            }
        }
    }
    Ok(())
}

// ---------- 结果 ----------

/// 照做了的一处
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CommentDone {
    /// 第几处改动（`ops` 里的下标，从 0 起）
    pub op: usize,
    pub what: &'static str,
    /// 做了什么：「在第 52 段「批的字」上加了批注 7」「回复了批注 3」「批注 3 标成已解决」「删了批注 4」
    pub label: String,
    /// 新批注、新回复在新文件里是「批注几」
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<usize>,
    /// 新批注、新回复的 `w:id`
    #[serde(skip)]
    pub(crate) id: Option<i64>,
}

impl CommentDone {
    /// 新批注在新文件里的编号写进去
    fn numbered(&mut self, number: &HashMap<String, usize>) {
        let Some(id) = self.id else { return };
        let got = number.get(&id.to_string()).copied();
        self.comment = got;
        if self.what == "add" {
            self.label = format!(
                "在{}上加了批注 {}",
                self.label,
                got.map_or("?".into(), |g| g.to_string())
            );
        } else if let Some(g) = got {
            let _ = write!(self.label, "，新回复是批注 {g}");
        }
    }
}

/// `w:id` → 「批注 N」的 N（「读」编的）
fn numbers_of(reading: &Reading) -> HashMap<String, usize> {
    let mut out = HashMap::new();
    for c in &reading.comments {
        if let (Container::Comment { id }, Some(k)) = (
            &c.container,
            c.label
                .strip_prefix("批注 ")
                .and_then(|s| s.parse::<usize>().ok()),
        ) {
            out.insert(id.to_string(), k);
        }
    }
    out
}

/// `word_comment` 的结果
#[derive(Clone, Debug, Serialize)]
pub struct CommentApplied {
    /// 新文件；一处都没做时是空的
    #[serde(skip)]
    pub bytes: Vec<u8>,
    pub changed: Vec<CommentDone>,
    pub rejected: Vec<Refused>,
    /// 改了、加了的部件
    pub parts: Vec<String>,
    pub warnings: Vec<String>,
}

// ---------- 改之前的文档 ----------

/// 已有的一条批注
struct Known<'a, 'i> {
    id: String,
    node: Node<'a, 'i>,
    /// 「批注 N」
    number: usize,
    /// 最后一段
    last: Option<Node<'a, 'i>>,
    para_id: Option<String>,
    /// 回的是哪一条（`known` 的下标）
    parent: Option<usize>,
    done: bool,
    /// `commentsExtended.xml` 里它那一行
    ex: Option<Node<'a, 'i>>,
    /// 批注的字（「读」读出的，几段用 `\n` 连）
    text: String,
}

/// 一个部件：名字、原文、前缀
struct PartSrc {
    name: String,
    src: Option<String>,
    /// 正文的关系里有它（没有的是在默认路径上、Word 看不见的部件）
    linked: bool,
}

/// 根元素上某个命名空间的前缀
fn prefix_of<'a>(root: Node<'a, '_>, ns: &str) -> Option<&'a str> {
    root.namespaces()
        .find(|n| n.uri() == ns && n.name().is_some())
        .and_then(|n| n.name())
}

/// 样式：按名字或 id 找段落、字符样式的 id
fn style_id(styles: Option<&str>, kind: &str, names: &[&str], ids: &[&str]) -> Option<String> {
    let xml = styles?;
    let tree = verify::parse(xml).ok()?;
    let mut by_name = None;
    for s in tree.descendants().filter(|n| is_el(n, NS_W, "style")) {
        if s.attribute((NS_W, "type")) != Some(kind) {
            continue;
        }
        let id = s.attribute((NS_W, "styleId")).unwrap_or("");
        if ids.contains(&id) {
            return Some(id.to_string());
        }
        let name = patch::child(s, "name").and_then(patch::wval).unwrap_or("");
        if by_name.is_none() && names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
            by_name = Some(id.to_string());
        }
    }
    by_name
}

/// 显示的一个字对应的：段里第几个字，或第几个行内公式的字（是不是 `$…$` 的头、尾）
#[derive(Clone, Copy)]
enum At {
    Char(usize),
    Math { k: usize, first: bool, last: bool },
}

/// 「读」显示的一段：行内公式写成 `$…$` 放在原处（`plain` 里没有公式）
struct Shown {
    chars: Vec<char>,
    map: Vec<At>,
    /// 几个行内公式
    maths: usize,
}

impl Shown {
    fn of(info: &Para, plain: &[char]) -> Shown {
        let maths: Vec<(usize, Vec<char>)> = info
            .locked
            .iter()
            .filter(|l| l.kind == "公式")
            .filter_map(|l| l.at.map(|at| (at, l.text.chars().collect())))
            .collect();
        let mut s = Shown {
            chars: Vec::new(),
            map: Vec::new(),
            maths: maths.len(),
        };
        let mut k = 0;
        for i in 0..=plain.len() {
            while k < maths.len() && (maths[k].0 <= i || i == plain.len()) {
                let n = maths[k].1.len();
                for (j, c) in maths[k].1.iter().enumerate() {
                    s.chars.push(*c);
                    s.map.push(At::Math {
                        k,
                        first: j == 0,
                        last: j + 1 == n,
                    });
                }
                k += 1;
            }
            if i < plain.len() {
                s.chars.push(plain[i]);
                s.map.push(At::Char(i));
            }
        }
        s
    }

    /// 段里第 `a` 到第 `b` 个字（含）显示出来的样子，中间的公式也写出来
    fn between(&self, a: usize, b: usize) -> String {
        let pos = |i: usize| {
            self.map
                .iter()
                .position(|m| matches!(m, At::Char(x) if *x == i))
        };
        match (pos(a), pos(b)) {
            (Some(x), Some(y)) if x <= y => self.chars[x..=y].iter().collect(),
            _ => String::new(),
        }
    }
}

/// 段落开头对得上之后，还能不能批：不能交原因
fn anchor_ok(info: &Para) -> std::result::Result<(), String> {
    match info.container {
        Container::Body | Container::Table { .. } => {}
        _ => return Err(format!("{}在文本框里，这里不能批", info.label)),
    }
    match info.closed() {
        None | Some("公式" | "修订" | "空段" | "只有图片" | "只有公式对象" | "表格里的表格") => {
            Ok(())
        }
        Some(why) => Err(format!("{}是{why}，不能批", info.label)),
    }
}

/// 改之前的样子：一份文档里要用到的都在这
struct Cx<'a, 'i> {
    main: &'a str,
    src: &'a str,
    w: String,
    reading: &'a Reading,
    ps: Vec<Node<'a, 'i>>,
    /// 几个批注部件（`KINDS` 的顺序）
    parts: &'a [PartSrc],
    known: Vec<Known<'a, 'i>>,
    /// 正文里每条批注的起点、终点、引用
    starts: HashMap<String, Vec<Node<'a, 'i>>>,
    ends: HashMap<String, Vec<Node<'a, 'i>>>,
    refs: HashMap<String, Vec<Node<'a, 'i>>>,
    /// 正文以外（脚注、页眉……）也有起止、引用的批注 id
    elsewhere: HashSet<String>,
    text_style: Option<String>,
    ref_style: Option<String>,
}

impl Cx<'_, '_> {
    fn refuse(&self, op: usize, what: OpKind, kind: &'static str, why: String) -> Refused {
        Refused {
            op,
            what: what.name(),
            kind,
            why,
        }
    }

    /// 「批注 N」→ `known` 的下标
    fn find(&self, n: usize) -> std::result::Result<usize, (&'static str, String)> {
        let hits: Vec<usize> = (0..self.known.len())
            .filter(|i| self.known[*i].number == n)
            .collect();
        match hits.as_slice() {
            [one] => Ok(*one),
            [] => Err((
                "bad_range",
                format!(
                    "没有批注 {n}：一共 {} 条，先用 word_read 看",
                    self.known.len()
                ),
            )),
            _ => Err((
                "bad_range",
                format!(
                    "批注 {n} 的编号对不上唯一的一条（文档里批注的引用不全），请用户在 Word 里改"
                ),
            )),
        }
    }

    /// 顺着 parent 找到线程的原批注
    fn root(&self, i: usize) -> usize {
        let mut at = i;
        let mut seen = vec![at];
        while let Some(p) = self.known[at].parent {
            if seen.contains(&p) {
                return i;
            }
            seen.push(p);
            at = p;
        }
        at
    }

    /// 删 `i` 要一起删的：它自己和回它的（回复的回复也算）
    fn thread_of(&self, i: usize) -> BTreeSet<usize> {
        let mut set = BTreeSet::from([i]);
        loop {
            let more: Vec<usize> = (0..self.known.len())
                .filter(|j| {
                    !set.contains(j) && self.known[*j].parent.is_some_and(|p| set.contains(&p))
                })
                .collect();
            if more.is_empty() {
                return set;
            }
            set.extend(more);
        }
    }

    fn start_xml(&self, id: i64) -> String {
        let w = &self.w;
        format!(r#"<{w}:commentRangeStart {w}:id="{id}"/>"#)
    }

    fn ref_run(&self, id: i64) -> String {
        let w = &self.w;
        let rpr = self
            .ref_style
            .as_deref()
            .map(|s| {
                format!(
                    r#"<{w}:rPr><{w}:rStyle {w}:val="{}"/></{w}:rPr>"#,
                    escape_attr(s)
                )
            })
            .unwrap_or_default();
        format!(r#"<{w}:r>{rpr}<{w}:commentReference {w}:id="{id}"/></{w}:r>"#)
    }

    fn end_xml(&self, id: i64) -> String {
        let w = &self.w;
        format!(
            r#"<{w}:commentRangeEnd {w}:id="{id}"/>{}"#,
            self.ref_run(id)
        )
    }
}

/// 一处想好了、还没写的
enum Planned {
    Add {
        pi: usize,
        start: Vec<patch::Piece>,
        end: Vec<patch::Piece>,
        quote: String,
        label: String,
        id: i64,
    },
    Reply {
        root: usize,
        asked: usize,
        id: i64,
    },
    Resolve {
        root: usize,
        asked: usize,
        done: bool,
    },
    Delete {
        target: usize,
        set: BTreeSet<usize>,
    },
}

/// 要写进新文件的批注（加的、回复的）
struct NewNote {
    xml: String,
    last_para: String,
    parent_para: Option<String>,
    durable: String,
}

/// 改批注：加、回复、标已解决、删（§12.3）。`stamp` 是新批注的作者和日期
pub fn apply(doc: &Document, ops: &[CommentOp], stamp: &Stamp) -> Result<CommentApplied> {
    apply_cancellable(doc, ops, stamp, &Cancel::new())
}

/// 同 [`apply`]，逐处查 `cancel`。取消了报 `Cancelled`。
pub fn apply_cancellable(
    doc: &Document,
    ops: &[CommentOp],
    stamp: &Stamp,
    cancel: &Cancel,
) -> Result<CommentApplied> {
    apply_batch(doc, ops, stamp, cancel, false)
}

/// `atomic` 为真时，只有每项都能执行才写出文件。
pub(crate) fn apply_batch(
    doc: &Document,
    ops: &[CommentOp],
    stamp: &Stamp,
    cancel: &Cancel,
    atomic: bool,
) -> Result<CommentApplied> {
    cancel.check()?;
    check(ops, &stamp.author).map_err(Error::BadRange)?;
    let texts = focus::Texts::of(doc);
    let st = focus::Stories::of(doc, &texts)?;
    let mut spots = Vec::new();
    let mut lost = Vec::new();
    for (k, o) in ops.iter().enumerate() {
        match spot_of(&st, o)? {
            Ok(s) => spots.push((k, s)),
            Err((kind, why)) => lost.push(Refused {
                op: k,
                what: o.op.name(),
                kind,
                why,
            }),
        }
    }
    if lost.is_empty() && spots.iter().all(|s| s.1.is_main()) {
        return apply_here(doc, ops, stamp, cancel, atomic);
    }
    // 同一条线程上打架的（分到两处就各自看不见）
    let mut whole: HashMap<usize, (usize, OpKind)> = HashMap::new();
    for (k, o) in ops.iter().enumerate() {
        let Some(n) = o.comment else { continue };
        let root = root_of(&st.reading, n);
        if let Some((first, was)) = whole.insert(root, (k, o.op))
            && was != o.op
            && (was == OpKind::Delete || o.op == OpKind::Delete)
        {
            return Err(clash(first, k, root));
        }
    }
    let can: Vec<usize> = spots.iter().map(|s| s.0).collect();
    let mut out = focus::run(
        &st,
        focus::group(spots),
        &[],
        |k| ops[k].op.name(),
        cancel,
        |doc, g, _| {
            let mine: Vec<CommentOp> = g.ops.iter().map(|k| ops[*k].clone()).collect();
            let a = apply_here(doc, &mine, stamp, cancel, false)?;
            Ok(focus::Ran {
                bytes: a.bytes,
                changed: a.changed,
                rejected: a.rejected,
                shifts: Vec::new(),
                warnings: a.warnings,
                renumber: false,
            })
        },
    )?;
    out.rejected.append(&mut lost);
    if atomic && !out.rejected.is_empty() {
        for k in can {
            if !out.rejected.iter().any(|r| r.op == k) {
                out.rejected.push(not_applied(k, ops[k].op));
            }
        }
        out.bytes = Vec::new();
        out.changed.clear();
        out.parts.clear();
        out.warnings.clear();
    }
    out.rejected.sort_by_key(|r| r.op);
    out.changed.sort_by_key(|c| c.op);
    if !out.bytes.is_empty() {
        let number = numbers_of(&patch::read_all(&Document::open(&out.bytes)?)?);
        for c in &mut out.changed {
            c.numbered(&number);
        }
    }
    Ok(CommentApplied {
        bytes: out.bytes,
        changed: out.changed,
        rejected: out.rejected,
        parts: out.parts,
        warnings: out.warnings,
    })
}

fn not_applied(op: usize, what: OpKind) -> Refused {
    Refused {
        op,
        what: what.name(),
        kind: "batch_not_applied",
        why: "此项可以执行，因同批有失败项而未应用".into(),
    }
}

impl focus::Item for CommentDone {
    fn op(&mut self) -> Option<&mut usize> {
        Some(&mut self.op)
    }

    /// 批注的编号全文只有一份，不用换；加的写上在哪
    fn rename(&mut self, names: &focus::Names) {
        if self.what == "add" {
            names.prefix(&mut self.label);
            self.label = self.label.replacen("：第 ", " 第 ", 1);
        }
    }
}

/// 「批注 N」那条线程的原批注
fn root_of(reading: &Reading, n: usize) -> usize {
    let label = |n: usize| format!("批注 {n}");
    let mut at = n;
    for _ in 0..reading.comments.len() {
        match reading.comments.iter().find(|c| c.label == label(at)) {
            Some(c) if c.reply_to.is_some_and(|p| p != at) => at = c.reply_to.unwrap_or(at),
            _ => break,
        }
    }
    at
}

/// 一处在哪个容器里做：加的看段落，回复、删的看线程挂在哪；标已解决只动批注部件，算在正文里
fn spot_of(
    st: &focus::Stories,
    o: &CommentOp,
) -> Result<std::result::Result<focus::Spot, focus::Reject>> {
    let main = |st: &focus::Stories| st.spot(&Place::default(), 0);
    if o.op == OpKind::Add {
        if !o.place.is_body() || o.note.is_some() || o.id.is_some() {
            return Ok(Err((
                "not_editable",
                "Word 不支持脚注、尾注和页眉页脚里的批注，另存会丢。请批在正文的注号或相关段落上"
                    .into(),
            )));
        }
        if let Some(i) = o.para.and_then(|p| p.checked_sub(1))
            && let Some(p) = st.reading.paras.get(i)
            && (p.copy || p.container == Container::TextBox)
        {
            return Ok(Err((
                "not_editable",
                "Word 不支持文本框里的批注，另存会丢。请批在正文中放文本框的那一段或相邻段落上"
                    .into(),
            )));
        }
        return main(st);
    }
    let n = o.comment.unwrap_or(0);
    if o.op == OpKind::Resolve {
        return main(st);
    }
    let root = root_of(&st.reading, n);
    let ids: HashSet<String> = numbers_of(&st.reading)
        .into_iter()
        .filter(|(_, k)| *k == root || root_of(&st.reading, *k) == root)
        .map(|x| x.0)
        .collect();
    let mut at = st.find(|d| {
        (patch::is(d, "commentReference") || patch::is(d, "commentRangeStart"))
            && d.attribute((NS_W, "id")).is_some_and(|x| ids.contains(x))
    });
    at.dedup();
    let Some(first) = at.first().cloned() else {
        return main(st);
    };
    if o.op == OpKind::Reply && at.iter().any(|s| !s.is_main()) {
        return Ok(Err((
            "not_editable",
            format!(
                "批注 {n} 在正文以外，Word 不支持，回复另存会丢。请在正文的注号、文本框所在段或相关段落另加批注"
            ),
        )));
    }
    // 几处都有的、正文部件里要删的（框里的正本、副本一起删）照正文走
    if at.iter().any(|s| *s != first)
        || (first.story == focus::Story::Main && o.op == OpKind::Delete)
    {
        return main(st);
    }
    Ok(Ok(first))
}

/// 在一份文档的正文里做（[`apply_batch`] 分好了容器）
fn apply_here(
    doc: &Document,
    ops: &[CommentOp],
    stamp: &Stamp,
    cancel: &Cancel,
    atomic: bool,
) -> Result<CommentApplied> {
    let author = stamp.author.trim().to_string();
    let reading = patch::read_all(doc)?;
    let main = doc.main_part().to_string();
    let pkg = doc.package();
    let src = pkg.get_str(&main)?;
    let tree = outline::parse(&src).map_err(|e| e.in_part(&main))?;
    let root = tree.root_element();
    let ps = patch::body_paras(&tree);
    if ps.len() < reading.paras.len() {
        return Err(Error::BadDoc("正文的段落数不上，没法定位".into()));
    }

    // 几个批注部件
    let rels = Rels::of(doc, &main);
    let parts: Vec<PartSrc> = KINDS
        .iter()
        .map(|(ty, default, _, _)| {
            let linked = rels.by_type(ty).is_some();
            let name = rels.by_type(ty).unwrap_or(default).to_string();
            let src = pkg.get_str(&name).ok();
            PartSrc { name, src, linked }
        })
        .collect();
    let trees: Vec<Option<roxmltree::Document>> = parts
        .iter()
        .map(|p| {
            p.src
                .as_deref()
                .map(|s| verify::parse(s).map_err(|e| e.in_part(&p.name)))
                .transpose()
        })
        .collect::<Result<_>>()?;

    // 已有的批注
    let mut known: Vec<Known> = Vec::new();
    if let Some(t) = &trees[COMMENTS] {
        // 编号照整份文档的
        let number = numbers_of(
            doc.focus()
                .and_then(|f| f.outer.as_ref())
                .map_or(&reading, |o| &o.reading),
        );
        // 「读」都编了号；万一没有，接着最大的往后编（不和已有的重）
        let mut next = number.values().copied().max().unwrap_or(0);
        for c in t.descendants().filter(|n| is_el(n, NS_W, "comment")) {
            let id = c.attribute((NS_W, "id")).unwrap_or("").to_string();
            let idn: i64 = id.parse().unwrap_or(0);
            let last = c.descendants().rfind(|n| is_el(n, NS_W, "p"));
            let text = reading
                .comments
                .iter()
                .filter(|p| p.container == Container::Comment { id: idn })
                .map(|p| p.plain.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            known.push(Known {
                number: number.get(&idn.to_string()).copied().unwrap_or_else(|| {
                    next += 1;
                    next
                }),
                id,
                node: c,
                para_id: last
                    .and_then(|p| p.attribute((NS_W14, "paraId")))
                    .map(str::to_ascii_uppercase),
                last,
                parent: None,
                done: false,
                ex: None,
                text,
            });
        }
    }
    if let Some(t) = &trees[EXTENDED] {
        let by_para: HashMap<String, usize> = known
            .iter()
            .enumerate()
            .filter_map(|(i, k)| k.para_id.clone().map(|p| (p, i)))
            .collect();
        for ex in t.descendants().filter(|n| is_el(n, NS_W15, "commentEx")) {
            let get = |k: &str| ex.attribute((NS_W15, k)).map(str::to_ascii_uppercase);
            let Some(&i) = get("paraId").and_then(|p| by_para.get(&p)) else {
                continue;
            };
            known[i].ex = Some(ex);
            known[i].done = matches!(ex.attribute((NS_W15, "done")), Some("1" | "true"));
            known[i].parent = get("paraIdParent")
                .and_then(|p| by_para.get(&p).copied())
                .filter(|p| *p != i);
        }
    }

    // 正文里的起止、引用；正文以外的
    let mut starts: HashMap<String, Vec<Node>> = HashMap::new();
    let mut ends: HashMap<String, Vec<Node>> = HashMap::new();
    let mut refs: HashMap<String, Vec<Node>> = HashMap::new();
    for d in root.descendants().filter(|d| d.is_element()) {
        let id = d.attribute((NS_W, "id")).unwrap_or("").to_string();
        let map = if patch::is(&d, "commentRangeStart") {
            &mut starts
        } else if patch::is(&d, "commentRangeEnd") {
            &mut ends
        } else if patch::is(&d, "commentReference") {
            &mut refs
        } else {
            continue;
        };
        map.entry(id).or_default().push(d);
    }
    let comment_parts: HashSet<&str> = parts.iter().map(|p| p.name.as_str()).collect();
    let mut elsewhere: HashSet<String> = HashSet::new();
    for name in pkg.names() {
        if !name.ends_with(".xml")
            || name == main
            || name == focus::OUTER
            || comment_parts.contains(name)
        {
            continue;
        }
        let Ok(x) = pkg.get_str(name) else { continue };
        if !x.contains("commentR") {
            continue;
        }
        if let Ok(t) = verify::parse(&x) {
            for d in t.descendants().filter(|d| {
                d.is_element()
                    && d.tag_name().namespace() == Some(NS_W)
                    && matches!(
                        d.tag_name().name(),
                        "commentRangeStart" | "commentRangeEnd" | "commentReference"
                    )
            }) {
                elsewhere.insert(d.attribute((NS_W, "id")).unwrap_or("").to_string());
            }
        }
    }

    let styles = pkg
        .get_str(rels.by_type("styles").unwrap_or("word/styles.xml"))
        .ok();
    let cx = Cx {
        main: &main,
        src: &src,
        w: root
            .lookup_prefix(NS_W)
            .filter(|p| !p.is_empty())
            .unwrap_or("w")
            .to_string(),
        reading: &reading,
        ps,
        parts: &parts,
        known,
        starts,
        ends,
        refs,
        elsewhere,
        text_style: style_id(
            styles.as_deref(),
            "paragraph",
            &["annotation text"],
            &["CommentText"],
        ),
        ref_style: style_id(
            styles.as_deref(),
            "character",
            &["annotation reference"],
            &["CommentReference"],
        ),
    };

    // 批注上的改动先找到是哪一条，查打架
    let mut targets: BTreeMap<usize, std::result::Result<usize, (&'static str, String)>> =
        BTreeMap::new();
    for (k, o) in ops.iter().enumerate() {
        if o.op != OpKind::Add {
            targets.insert(k, cx.find(o.comment.unwrap_or(0)));
        }
    }
    let mut resolved_roots: BTreeMap<usize, usize> = BTreeMap::new();
    let mut deleted: Vec<(usize, BTreeSet<usize>)> = Vec::new();
    let mut touched: Vec<(usize, usize, usize)> = Vec::new(); // (第几处, 指的那条, 原批注)
    for (k, t) in &targets {
        let Ok(i) = t else { continue };
        match ops[*k].op {
            OpKind::Delete => deleted.push((*k, cx.thread_of(*i))),
            OpKind::Resolve => {
                let r = cx.root(*i);
                if let Some(first) = resolved_roots.insert(r, *k) {
                    return Err(clash(first, *k, cx.known[r].number));
                }
                touched.push((*k, *i, r));
            }
            _ => touched.push((*k, *i, cx.root(*i))),
        }
    }
    for (a, (ka, sa)) in deleted.iter().enumerate() {
        for (kb, sb) in &deleted[a + 1..] {
            if let Some(x) = sa.intersection(sb).next() {
                return Err(clash(*ka, *kb, cx.known[*x].number));
            }
        }
        for (kb, i, r) in &touched {
            if sa.contains(i) || sa.contains(r) {
                return Err(clash(*ka.min(kb), *ka.max(kb), cx.known[*i].number));
            }
        }
    }

    // 逐处想好
    let mut ids = Ids::of(pkg);
    let mut rejected: Vec<Refused> = Vec::new();
    let mut plans: Vec<(usize, Planned)> = Vec::new();
    for (k, o) in ops.iter().enumerate() {
        cancel.check()?;
        let target = targets.get(&k).cloned();
        match plan(&cx, o, target, &mut ids) {
            Ok(p) => plans.push((k, p)),
            Err((kind, why)) => rejected.push(cx.refuse(k, o.op, kind, why)),
        }
    }
    if plans.is_empty() || (atomic && !rejected.is_empty()) {
        rejected.extend(plans.iter().map(|(k, _)| not_applied(*k, ops[*k].op)));
        rejected.sort_by_key(|r| r.op);
        return Ok(CommentApplied {
            bytes: Vec::new(),
            changed: Vec::new(),
            rejected,
            parts: Vec::new(),
            warnings: Vec::new(),
        });
    }

    cancel.check()?;
    write(doc, &cx, ops, plans, rejected, stamp, &author, &mut ids)
}

fn clash(a: usize, b: usize, n: usize) -> Error {
    Error::BadRange(format!(
        "第 {} 处和第 {} 处都在改批注 {n} 那条线程（删了又回复、标两次这类）：同一条批注一次只做一种改动",
        a + 1,
        b + 1
    ))
}

/// 一处改动想好：定位、看能不能做
fn plan(
    cx: &Cx,
    o: &CommentOp,
    target: Option<std::result::Result<usize, (&'static str, String)>>,
    ids: &mut Ids,
) -> std::result::Result<Planned, (&'static str, String)> {
    if o.op == OpKind::Add {
        let para = o.para.unwrap_or(0);
        let info = patch::locate(cx.reading, para, o.starts_with.as_deref().unwrap_or(""))?;
        anchor_ok(info).map_err(|w| ("not_editable", w))?;
        let pi = para - 1;
        let p = cx.ps[pi];
        let a = Analyzed::of(cx.src, p);
        if a.broken {
            return Err((
                "not_editable",
                format!("{}在一个跨段的域里，不能批", info.label),
            ));
        }
        let id = ids.comment();
        let (start_xml, end_xml) = (cx.start_xml(id), cx.end_xml(id));
        // 「读」显示的这一段（行内公式写成 `$…$`）；公式和段里的 `m:oMath` 一一对上才认 quote 里的 `$…$`
        let shown = Shown::of(info, &a.plain);
        let omaths: Vec<Node> = p
            .children()
            .filter(|c| {
                c.tag_name().namespace() == Some(crate::NS_M) && c.tag_name().name() == "oMath"
            })
            .collect();
        let math_ok = shown.maths > 0
            && omaths.len() == shown.maths
            && info.plain.chars().count() == a.plain.len();
        // 没有字的段：真正的空段放在段首；有公式、图片的照整段批，把它们包进去
        let bare = a.plain.is_empty()
            && (!matches!(info.fixed, Some("公式" | "只有图片" | "只有公式对象"))
                || a.open.1 == a.range.1);
        let mut label_quote = String::new();
        let (start, end, quote) = match o.quote.as_deref() {
            Some(q) => {
                let nth = o.occurrence.unwrap_or(1);
                let with_math = math_ok && q.contains('$');
                let hay = if with_math { &shown.chars } else { &a.plain };
                let at = find_nth(hay, q, nth).map_err(|seen| {
                    if seen == 0 && p.descendants().filter(|n| patch::is(n, "del")).any(|del| {
                        let deleted: String = del.descendants()
                            .filter(|n| patch::is(n, "delText"))
                            .filter_map(|n| n.text())
                            .collect();
                        deleted.contains(q)
                    }) {
                        return ("not_editable", format!(
                            "{}的 quote 落在删除修订里，请在 Word 里批注",
                            info.label
                        ));
                    }
                    let tip = if math_ok {
                        "（这一段有行内公式：照 word_read 抄，公式连 $…$ 一起；或者只写公式以外的字）"
                    } else if !info.math.is_empty() {
                        "（这一段有公式，公式不算字：quote 只写公式以外的字）"
                    } else {
                        ""
                    };
                    (
                        "para_mismatch",
                        if seen == 0 {
                            format!(
                                "{}里没有这几个字「{}」{tip}",
                                info.label,
                                outline::snippet(q, 20)
                            )
                        } else {
                            format!(
                                "{}里「{}」只有 {seen} 处，没有第 {nth} 处",
                                info.label,
                                outline::snippet(q, 20)
                            )
                        },
                    )
                })?;
                let len = q.chars().count();
                if with_math {
                    let mid = || {
                        (
                            "not_editable",
                            format!(
                                "{}里「{}」的头或尾落在公式中间：公式要整个包进去（连 $…$ 一起抄）",
                                info.label,
                                outline::snippet(q, 20)
                            ),
                        )
                    };
                    let s = match shown.map[at] {
                        At::Char(i) => a
                            .put_at(cx.src, &cx.w, i, Side::Before, &start_xml)
                            .map_err(|w| ("not_editable", w))?,
                        At::Math { k, first: true, .. } => {
                            let b = omaths[k].range().start;
                            vec![patch::Piece::plain((b, b), start_xml)]
                        }
                        At::Math { .. } => return Err(mid()),
                    };
                    let e = match shown.map[at + len - 1] {
                        At::Char(i) => a
                            .put_at(cx.src, &cx.w, i + 1, Side::After, &end_xml)
                            .map_err(|w| ("not_editable", w))?,
                        At::Math { k, last: true, .. } => {
                            let b = omaths[k].range().end;
                            vec![patch::Piece::plain((b, b), end_xml)]
                        }
                        At::Math { .. } => return Err(mid()),
                    };
                    // 说好的批的字：公式不算（核对时也不算）
                    let plain: String = shown.map[at..at + len]
                        .iter()
                        .filter_map(|m| match m {
                            At::Char(i) => Some(a.plain[*i]),
                            At::Math { .. } => None,
                        })
                        .collect();
                    label_quote = q.to_string();
                    (s, e, plain)
                } else {
                    let s = a
                        .put_at(cx.src, &cx.w, at, Side::Before, &start_xml)
                        .map_err(|w| ("not_editable", w))?;
                    let e = a
                        .put_at(cx.src, &cx.w, at + len, Side::After, &end_xml)
                        .map_err(|w| ("not_editable", w))?;
                    // label 照「读」的样子：中间的行内公式写出来
                    label_quote = Some(shown.between(at, at + len - 1))
                        .filter(|s| math_ok && !s.is_empty())
                        .unwrap_or_else(|| q.to_string());
                    (s, e, q.to_string())
                }
            }
            None if bare => {
                let s = a
                    .put_at(cx.src, &cx.w, 0, Side::Before, &start_xml)
                    .map_err(|w| ("not_editable", w))?;
                let e = a
                    .put_at(cx.src, &cx.w, 0, Side::After, &end_xml)
                    .map_err(|w| ("not_editable", w))?;
                (s, e, String::new())
            }
            None => {
                // 整段：起点在段落属性后面，终点在段末
                let open = a.ppr.map_or(a.open.1, |r| r.1);
                let close = a.range.0
                    + cx.src[a.range.0..a.range.1]
                        .rfind("</")
                        .unwrap_or(a.range.1 - a.range.0);
                (
                    vec![patch::Piece::plain((open, open), start_xml)],
                    vec![patch::Piece::plain((close, close), end_xml)],
                    a.plain.iter().collect(),
                )
            }
        };
        // 切开带格式修订的 run 会复制 rPrChange 和修订 ID。
        let cuts = start.iter().chain(&end).filter(|p| p.wrap.is_some());
        let formatted = p.descendants().filter(|n| {
            patch::is(n, "r")
                && patch::child(*n, "rPr")
                    .and_then(|pr| patch::child(pr, "rPrChange"))
                    .is_some()
        });
        if formatted
            .into_iter()
            .any(|r| cuts.clone().any(|cut| r.range().contains(&cut.range.0)))
        {
            return Err((
                "not_editable",
                format!(
                    "{}的批注边界在带格式修订的文字中间，请先接受或拒绝那条格式修订",
                    info.label
                ),
            ));
        }
        let label = if o.quote.is_some() {
            format!("{}「{}」", info.label, outline::snippet(&label_quote, 20))
        } else if bare && info.fixed == Some("空段") {
            format!("{}（空段）", info.label)
        } else if bare {
            format!("{}（段首，没有字）", info.label)
        } else {
            format!("{}（整段）", info.label)
        };
        return Ok(Planned::Add {
            pi,
            start,
            end,
            quote,
            label,
            id,
        });
    }

    let asked = target.unwrap_or(Err(("bad_range", "没写 comment".into())))?;
    let kn = &cx.known[asked];
    if let Some(was) = o.was.as_deref() {
        let w = was.trim();
        let t = kn.text.trim_start();
        let p = crate::edit::plain_of_marked(w);
        if !w.is_empty() && !t.starts_with(w) && !t.starts_with(p.trim()) {
            return Err((
                "para_mismatch",
                format!(
                    "批注 {} 的开头对不上：现在是「{}」，重新 word_read 再改",
                    kn.number,
                    outline::snippet(&kn.text, 20)
                ),
            ));
        }
    }
    let root = cx.root(asked);
    let rk = &cx.known[root];
    match o.op {
        OpKind::Reply => {
            if cx.elsewhere.contains(&rk.id) || !cx.refs.contains_key(&rk.id) {
                return Err((
                    "not_editable",
                    format!(
                        "批注 {} 不在正文里（在脚注、页眉这类地方，或正文里没有它的引用），回复不了；请在正文相关段落另加批注",
                        rk.number
                    ),
                ));
            }
            Ok(Planned::Reply {
                root,
                asked,
                id: ids.comment(),
            })
        }
        OpKind::Resolve => {
            let done = o.done.unwrap_or(true);
            if rk.done == done {
                return Err((
                    "bad_range",
                    format!(
                        "批注 {} 本来就{}",
                        rk.number,
                        if done { "是已解决" } else { "没有解决" }
                    ),
                ));
            }
            Ok(Planned::Resolve { root, asked, done })
        }
        OpKind::Delete => {
            let set = cx.thread_of(asked);
            if let Some(i) = set
                .iter()
                .find(|i| cx.elsewhere.contains(&cx.known[**i].id))
            {
                return Err((
                    "not_editable",
                    format!(
                        "批注 {} 在脚注、页眉这类地方也有引用，删不干净；请用户在 Word 里删",
                        cx.known[*i].number
                    ),
                ));
            }
            Ok(Planned::Delete { target: asked, set })
        }
        OpKind::Add => unreachable!("上面处理了"),
    }
}

#[allow(clippy::too_many_arguments)]
/// 一条新批注的 XML（`w`、`w14` 是 comments.xml 里的前缀）：交回 XML 和最后一段的 `paraId`
fn note_xml(
    cx: &Cx,
    w: &str,
    w14: &str,
    id: i64,
    stamp: &Stamp,
    author: &str,
    text: &str,
    ids: &mut Ids,
) -> (String, String) {
    let initials: String = author.chars().next().map(String::from).unwrap_or_default();
    let mut out = format!(
        r#"<{w}:comment {w}:id="{id}" {w}:author="{}" {w}:date="{}" {w}:initials="{}">"#,
        escape_attr(author),
        escape_attr(&stamp.date),
        escape_attr(&initials)
    );
    let ppr = cx
        .text_style
        .as_deref()
        .map(|s| {
            format!(
                r#"<{w}:pPr><{w}:pStyle {w}:val="{}"/></{w}:pPr>"#,
                escape_attr(s)
            )
        })
        .unwrap_or_default();
    let rpr = cx
        .ref_style
        .as_deref()
        .map(|s| {
            format!(
                r#"<{w}:rPr><{w}:rStyle {w}:val="{}"/></{w}:rPr>"#,
                escape_attr(s)
            )
        })
        .unwrap_or_default();
    let mut last = String::new();
    for (i, line) in text.replace('\r', "").split('\n').enumerate() {
        last = ids.hex();
        let _ = write!(out, r#"<{w}:p {w14}:paraId="{last}">{ppr}"#);
        if i == 0 {
            let _ = write!(out, "<{w}:r>{rpr}<{w}:annotationRef/></{w}:r>");
        }
        let chars: Vec<char> = line.chars().collect();
        if !chars.is_empty() {
            out.push_str(&patch::new_run(w, "", &chars));
        }
        let _ = write!(out, "</{w}:p>");
    }
    let _ = write!(out, "</{w}:comment>");
    (out, last)
}

/// 去掉 `\r` 的批注字（读回来是这样）
fn norm_text(t: &str) -> String {
    t.replace('\r', "")
}

#[allow(clippy::too_many_arguments)]
fn write(
    doc: &Document,
    cx: &Cx,
    ops: &[CommentOp],
    plans: Vec<(usize, Planned)>,
    mut rejected: Vec<Refused>,
    stamp: &Stamp,
    author: &str,
    ids: &mut Ids,
) -> Result<CommentApplied> {
    let pkg = doc.package();
    let mut batch = Batch::default();
    // 各部件末尾要加的：部件下标 → [(第几处, XML)]
    let mut appends: BTreeMap<usize, Vec<(usize, String)>> = BTreeMap::new();
    let comments_tree = cx.parts[COMMENTS]
        .src
        .as_deref()
        .map(verify::parse)
        .transpose()?;
    let croot = comments_tree.as_ref().map(|t| t.root_element());
    let cw = croot
        .and_then(|r| prefix_of(r, NS_W))
        .unwrap_or("w")
        .to_string();
    // w14：已有的 comments.xml 根上没有就声明
    let (cw14, declare_w14) = match croot {
        None => ("w14".to_string(), false),
        Some(r) => match prefix_of(r, NS_W14) {
            Some(p) => (p.to_string(), false),
            None => {
                let mut p = "w14".to_string();
                while r.lookup_namespace_uri(Some(&p)).is_some() {
                    p.push('x');
                }
                (p, true)
            }
        },
    };
    let pre = |i: usize, ns: &str, default: &str| -> Result<String> {
        match cx.parts[i].src.as_deref() {
            None => Ok(default.to_string()),
            Some(s) => {
                let t = verify::parse(s)?;
                prefix_of(t.root_element(), ns)
                    .map(str::to_string)
                    .ok_or_else(|| {
                        Error::BadDoc(format!("{} 的写法认不出，改不了批注", cx.parts[i].name))
                    })
            }
        }
    };
    let p15 = pre(EXTENDED, NS_W15, "w15")?;
    let pcid = pre(IDS, NS_CID, "w16cid")?;
    let pcex = pre(EXTENSIBLE, NS_CEX, "w16cex")?;
    let ppeople = pre(PEOPLE, NS_W15, "w15")?;

    let mut changed: Vec<CommentDone> = Vec::new();
    let mut new_notes: Vec<(usize, NewNote)> = Vec::new();
    // 原批注要补的：paraId（老式批注的最后一段）、commentsExtended 里的一行（done 的值）
    let mut root_pid: BTreeMap<usize, String> = BTreeMap::new();
    let mut root_ex: BTreeMap<usize, (usize, bool)> = BTreeMap::new();
    let mut deleted: BTreeSet<usize> = BTreeSet::new();
    let mut resolved: BTreeMap<usize, bool> = BTreeMap::new();
    // 说好的：新批注（id → 批在哪、批的字）
    let mut expect_new: BTreeMap<String, Note> = BTreeMap::new();
    let mut main_counts = (0i64, 0i64); // （批注引用，批注范围）

    let mut pid_of = |cx: &Cx, i: usize, k: usize, batch: &mut Batch, ids: &mut Ids| -> String {
        if let Some(p) = &cx.known[i].para_id {
            return p.clone();
        }
        if let Some(p) = root_pid.get(&i) {
            return p.clone();
        }
        let p = ids.hex();
        if let Some(last) = cx.known[i].last {
            let csrc = cx.parts[COMMENTS].src.as_deref().unwrap_or("");
            let at = last.range().start + 1 + qname(csrc, last).len();
            batch.push(
                &cx.parts[COMMENTS].name,
                k,
                (at, at),
                format!(r#" {cw14}:paraId="{p}""#),
            );
        }
        root_pid.insert(i, p.clone());
        p
    };

    for (k, plan) in plans {
        match plan {
            Planned::Add {
                pi,
                start,
                end,
                quote,
                label,
                id,
            } => {
                batch.extend(cx.main, k, start);
                batch.extend(cx.main, k, end);
                main_counts.0 += 1;
                main_counts.1 += 1;
                let text = ops[k].text.clone().unwrap_or_default();
                let (xml, last) = note_xml(cx, &cw, &cw14, id, stamp, author, &text, ids);
                expect_new.insert(
                    id.to_string(),
                    Note {
                        author: author.to_string(),
                        date: stamp.date.clone(),
                        text: norm_text(&text),
                        parent: None,
                        done: false,
                        quote,
                        at: Some(pi + 1),
                        marks: (1, 1, 1),
                    },
                );
                new_notes.push((
                    k,
                    NewNote {
                        xml,
                        last_para: last,
                        parent_para: None,
                        durable: ids.hex(),
                    },
                ));
                changed.push(CommentDone {
                    op: k,
                    what: "add",
                    label,
                    comment: None,
                    id: Some(id),
                });
            }
            Planned::Reply { root, asked, id } => {
                let rk = &cx.known[root];
                let rstart = cx.starts.get(&rk.id).and_then(|v| v.first());
                let rref = cx.refs[&rk.id][0];
                if let Some(s) = rstart {
                    let at = s.range().end;
                    batch.push(cx.main, k, (at, at), cx.start_xml(id));
                    main_counts.1 += 1;
                }
                let after = rref
                    .parent()
                    .filter(|p| patch::is(p, "r"))
                    .map_or(rref.range().end, |r| r.range().end);
                let tail = if rstart.is_some() {
                    cx.end_xml(id)
                } else {
                    cx.ref_run(id)
                };
                batch.push(cx.main, k, (after, after), tail);
                main_counts.0 += 1;
                let parent_pid = pid_of(cx, root, k, &mut batch, ids);
                if rk.ex.is_none() {
                    root_ex.entry(root).or_insert((k, rk.done));
                }
                let text = ops[k].text.clone().unwrap_or_default();
                let (xml, last) = note_xml(cx, &cw, &cw14, id, stamp, author, &text, ids);
                let before = model_of_known(cx, root);
                expect_new.insert(
                    id.to_string(),
                    Note {
                        author: author.to_string(),
                        date: stamp.date.clone(),
                        text: norm_text(&text),
                        parent: Some(rk.id.clone()),
                        done: false,
                        quote: if rstart.is_some() {
                            before.0
                        } else {
                            String::new()
                        },
                        at: before.1,
                        marks: if rstart.is_some() {
                            (1, 1, 1)
                        } else {
                            (0, 0, 1)
                        },
                    },
                );
                new_notes.push((
                    k,
                    NewNote {
                        xml,
                        last_para: last,
                        parent_para: Some(parent_pid),
                        durable: ids.hex(),
                    },
                ));
                let mut label = format!("回复了批注 {}", rk.number);
                if asked != root {
                    let _ = write!(
                        label,
                        "（批注 {} 是它的回复，回到原批注上）",
                        cx.known[asked].number
                    );
                }
                changed.push(CommentDone {
                    op: k,
                    what: "reply",
                    label,
                    comment: None,
                    id: Some(id),
                });
            }
            Planned::Resolve { root, asked, done } => {
                let rk = &cx.known[root];
                resolved.insert(root, done);
                match rk.ex {
                    Some(ex) => {
                        let esrc = cx.parts[EXTENDED].src.as_deref().unwrap_or("");
                        let old = &esrc[ex.range()];
                        batch.push(
                            &cx.parts[EXTENDED].name,
                            k,
                            (ex.range().start, ex.range().end),
                            set_done(old, &p15, done),
                        );
                    }
                    None => {
                        pid_of(cx, root, k, &mut batch, ids);
                        root_ex.insert(root, (k, done));
                    }
                }
                let mut label = format!(
                    "批注 {} {}",
                    rk.number,
                    if done {
                        "标成已解决"
                    } else {
                        "重新打开"
                    }
                );
                if asked != root {
                    let _ = write!(
                        label,
                        "（批注 {} 是它的回复，标在原批注上）",
                        cx.known[asked].number
                    );
                }
                changed.push(CommentDone {
                    op: k,
                    what: "resolve",
                    label,
                    comment: None,
                    id: None,
                });
            }
            Planned::Delete { target, set } => {
                for i in &set {
                    let kn = &cx.known[*i];
                    deleted.insert(*i);
                    let r = kn.node.range();
                    batch.push(&cx.parts[COMMENTS].name, k, (r.start, r.end), String::new());
                    for n in cx.starts.get(&kn.id).into_iter().flatten() {
                        batch.push(cx.main, k, (n.range().start, n.range().end), String::new());
                        main_counts.1 -= 1;
                    }
                    for n in cx.ends.get(&kn.id).into_iter().flatten() {
                        batch.push(cx.main, k, (n.range().start, n.range().end), String::new());
                    }
                    for n in cx.refs.get(&kn.id).into_iter().flatten() {
                        // 只有它一个的 run 整个去掉
                        let run = n.parent().filter(|p| {
                            patch::is(p, "r")
                                && p.children()
                                    .filter(|c| c.is_element())
                                    .all(|c| patch::is(&c, "rPr") || c.range() == n.range())
                        });
                        let r = run.map_or(n.range(), |r| r.range());
                        batch.push(cx.main, k, (r.start, r.end), String::new());
                        main_counts.0 -= 1;
                    }
                    if !cx.starts.contains_key(&kn.id)
                        && !cx.ends.contains_key(&kn.id)
                        && !cx.refs.contains_key(&kn.id)
                    {
                        continue;
                    }
                }
                drop_links(cx, k, &set, &mut batch)?;
                let kn = &cx.known[target];
                let replies = set.len() - 1;
                let label = if replies > 0 {
                    format!("删了批注 {} 和它的 {replies} 条回复", kn.number)
                } else {
                    format!("删了批注 {}", kn.number)
                };
                changed.push(CommentDone {
                    op: k,
                    what: "delete",
                    label,
                    comment: None,
                    id: None,
                });
            }
        }
    }

    // 部件末尾要加的
    for (_, n) in &new_notes {
        appends
            .entry(COMMENTS)
            .or_default()
            .push((0, n.xml.clone()));
    }
    for (_, n) in &new_notes {
        let parent = n
            .parent_para
            .as_deref()
            .map(|p| format!(r#" {p15}:paraIdParent="{p}""#))
            .unwrap_or_default();
        appends.entry(EXTENDED).or_default().push((
            0,
            format!(
                r#"<{p15}:commentEx {p15}:paraId="{}"{parent} {p15}:done="0"/>"#,
                n.last_para
            ),
        ));
    }
    for (i, (k, done)) in &root_ex {
        let pid = cx.known[*i]
            .para_id
            .clone()
            .or_else(|| root_pid.get(i).cloned())
            .unwrap_or_default();
        appends.entry(EXTENDED).or_default().push((
            *k,
            format!(
                r#"<{p15}:commentEx {p15}:paraId="{pid}" {p15}:done="{}"/>"#,
                u8::from(*done)
            ),
        ));
    }
    if cx.parts[IDS].src.is_some() {
        for (k, n) in &new_notes {
            appends.entry(IDS).or_default().push((
                *k,
                format!(
                    r#"<{pcid}:commentId {pcid}:paraId="{}" {pcid}:durableId="{}"/>"#,
                    n.last_para, n.durable
                ),
            ));
        }
    }
    if cx.parts[EXTENSIBLE].src.is_some() {
        for (k, n) in &new_notes {
            appends.entry(EXTENSIBLE).or_default().push((
                *k,
                format!(
                    r#"<{pcex}:commentExtensible {pcex}:durableId="{}" {pcex}:dateUtc="{}"/>"#,
                    n.durable,
                    escape_attr(&stamp.date)
                ),
            ));
        }
    }
    if let (Some(psrc), false) = (cx.parts[PEOPLE].src.as_deref(), new_notes.is_empty()) {
        let t = verify::parse(psrc)?;
        let has = t
            .descendants()
            .filter(|n| is_el(n, NS_W15, "person"))
            .any(|n| n.attribute((NS_W15, "author")) == Some(author));
        if !has {
            let a = escape_attr(author);
            appends.entry(PEOPLE).or_default().push((
                new_notes[0].0,
                format!(
                    r#"<{ppeople}:person {ppeople}:author="{a}"><{ppeople}:presenceInfo {ppeople}:providerId="None" {ppeople}:userId="{a}"/></{ppeople}:person>"#
                ),
            ));
        }
    }

    // 已有的部件：加在根的末尾；根上声明 w14
    let mut new_parts: Vec<(usize, String)> = Vec::new();
    for (i, list) in &appends {
        let part = &cx.parts[*i];
        let inner: String = list.iter().map(|x| x.1.as_str()).collect();
        let first = list.iter().map(|x| x.0).min().unwrap_or(0);
        match part.src.as_deref() {
            Some(src) => {
                let t = verify::parse(src)?;
                let (range, text) = patch::append_piece(src, t.root_element(), &inner);
                batch.push(&part.name, first, range, text);
            }
            None => new_parts.push((*i, inner)),
        }
    }
    if declare_w14
        && (!new_notes.is_empty() || !root_pid.is_empty())
        && let (Some(r), Some(src)) = (croot, cx.parts[COMMENTS].src.as_deref())
    {
        let at = r.range().start + 1 + qname(src, r).len();
        batch.push(
            &cx.parts[COMMENTS].name,
            0,
            (at, at),
            format!(r#" xmlns:{cw14}="{NS_W14}""#),
        );
    }

    if let Some((a, b)) = batch.clash() {
        return Err(Error::BadRange(format!(
            "第 {} 处和第 {} 处改到了同一处，分两次改",
            a + 1,
            b + 1
        )));
    }

    let mut out = pkg.clone();
    for (part, xml) in batch.write(pkg)? {
        out.set(&part, xml.into_bytes());
    }
    // 新部件：内容类型、关系
    const DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n";
    let mut created: Vec<String> = Vec::new();
    for (i, inner) in &new_parts {
        let (_, _, ctype, rel) = KINDS[*i];
        let name = &cx.parts[*i].name;
        let xml = match *i {
            COMMENTS => format!(
                r#"{DECL}<w:comments xmlns:mc="{NS_MC}" xmlns:w="{NS_W}" xmlns:w14="{NS_W14}" mc:Ignorable="w14">{inner}</w:comments>"#
            ),
            EXTENDED => format!(
                r#"{DECL}<w15:commentsEx xmlns:mc="{NS_MC}" xmlns:w15="{NS_W15}" mc:Ignorable="w15">{inner}</w15:commentsEx>"#
            ),
            _ => unreachable!("别的部件没有不新建"),
        };
        patch::add_part(&mut out, name, xml.into_bytes(), ctype)?;
        let target = patch::relative_target(cx.main, name);
        patch::add_rel(&mut out, cx.main, rel, &target, false)?;
        created.push(name.clone());
    }
    // 动了批注部件时，在默认路径上、正文的关系里没有的那几份（Word 看不见）一起补上关系和内容类型
    let touched: BTreeSet<String> = batch.parts().into_iter().collect();
    let any = !created.is_empty() || cx.parts.iter().any(|p| touched.contains(&p.name));
    let mut linked_now = false;
    for (i, part) in cx.parts.iter().enumerate() {
        if !any || part.linked || part.src.is_none() {
            continue;
        }
        let (_, _, ctype, rel) = KINDS[i];
        patch::ensure_override(&mut out, &part.name, ctype)?;
        let target = patch::relative_target(cx.main, &part.name);
        patch::add_rel(&mut out, cx.main, rel, &target, false)?;
        linked_now = true;
    }
    let bytes = out.write()?;

    // ---------- 核对 ----------
    let mut ex = Expect::default();
    let mut parts_changed: BTreeSet<String> = batch.parts().into_iter().collect();
    if !created.is_empty() || linked_now {
        parts_changed.insert(patch::CONTENT_TYPES.to_string());
        parts_changed.insert(patch::rels_path(cx.main));
    }
    for p in &parts_changed {
        if pkg.get(p).is_some() {
            ex.part(p);
        } else {
            ex.new_parts.insert(p.clone());
        }
    }
    for p in &created {
        ex.new_parts.insert(p.clone());
    }
    let cname = cx.parts[COMMENTS].name.clone();
    ex.free_text.insert(cname.clone());
    if main_counts != (0, 0) || ex.parts.contains(cx.main) {
        ex.count(cx.main, "批注引用", main_counts.0);
        ex.count(cx.main, "批注范围", main_counts.1);
        ex.ids.insert("commentReference".into());
    }
    // comments.xml 里的个数：新写的减去删掉的（各自包上根元素用同一个数法数）
    if ex.parts.contains(&cname) || ex.new_parts.contains(&cname) {
        let new_src = out.get_str(&cname)?;
        let nt = verify::parse(&new_src)?;
        let head = {
            let r = nt.root_element();
            let end = patch::start_tag_end(&new_src, r);
            let s = &new_src[r.range().start..end];
            match s.strip_suffix("/>") {
                Some(head) => format!("{}>", head.trim_end()),
                None => s.to_string(),
            }
        };
        let close = format!("</{}>", qname(&new_src, nt.root_element()));
        let added: String = new_notes.iter().map(|(_, n)| n.xml.as_str()).collect();
        let csrc = cx.parts[COMMENTS].src.as_deref().unwrap_or("");
        let gone: String = deleted
            .iter()
            .map(|i| &csrc[cx.known[*i].node.range()])
            .collect();
        let story = |inner: &str| verify::story_of(&format!("{head}{inner}{close}"));
        let (sa, sg) = (story(&added)?, story(&gone)?);
        for key in sa.counts.keys().chain(sg.counts.keys()) {
            let d =
                *sa.counts.get(key).unwrap_or(&0) as i64 - *sg.counts.get(key).unwrap_or(&0) as i64;
            ex.counts.insert((cname.clone(), key.clone()), d);
        }
        for key in sa.ids.keys().chain(sg.ids.keys()) {
            ex.ids.insert(key.clone());
        }
        ex.fields = !sg.field_codes.is_empty();
        ex.math = !sg.math.is_empty();
    }
    patch::verify_change(doc, cx.reading, &bytes, &ex).map_err(Error::VerifyFailed)?;

    // 批注读成表，和说好的比
    let before = model(pkg, cx.main, false)?;
    let new_doc = crate::verify::pkg::open(&bytes)?;
    let after = model(new_doc.package(), cx.main, true)?;
    let mut want = before.notes.clone();
    for i in &deleted {
        want.remove(&cx.known[*i].id);
    }
    for (i, done) in &resolved {
        if let Some(n) = want.get_mut(&cx.known[*i].id) {
            n.done = *done;
        }
    }
    want.extend(expect_new);
    if want != after.notes {
        let diff = want
            .iter()
            .find(|(id, n)| after.notes.get(*id) != Some(n))
            .map(|(id, _)| id.clone())
            .or_else(|| {
                after
                    .notes
                    .keys()
                    .find(|id| !want.contains_key(*id))
                    .cloned()
            })
            .unwrap_or_default();
        return Err(Error::VerifyFailed(format!(
            "批注读回来和说好的不一样（w:id {diff}）"
        )));
    }
    if let Some(p) = after.problems.difference(&before.problems).next() {
        return Err(Error::VerifyFailed(format!("批注部件对不上：{p}")));
    }
    // 「读」读回的：每条都在，已解决、回复关系和表一样；新批注的编号
    let read = patch::read_all(&new_doc)?;
    let number = numbers_of(&read);
    for (id, n) in &after.notes {
        let Some(c) = read.comments.iter().find(|c| {
            c.container
                == Container::Comment {
                    id: id.parse().unwrap_or(-1),
                }
        }) else {
            return Err(Error::VerifyFailed(format!(
                "「读」没读到批注（w:id {id}）"
            )));
        };
        let reply_to = n.parent.as_ref().and_then(|p| number.get(p)).copied();
        if c.resolved != n.done || c.reply_to != reply_to || c.at != n.at.filter(|a| *a > 0) {
            return Err(Error::VerifyFailed(format!(
                "「读」读回的批注和部件里的对不上（w:id {id}）"
            )));
        }
    }
    // 一批里的一步：全部做完才知道编号
    if doc.focus().is_none() {
        for c in &mut changed {
            c.numbered(&number);
        }
    }

    rejected.sort_by_key(|r| r.op);
    changed.sort_by_key(|c| c.op);
    let mut warnings = Vec::new();
    if changed.iter().any(|c| c.what != "resolve") {
        warnings.push(
            "批注编号按正文里出现的先后，加、删、回复以后后面的编号会变：接着改批注之前重新 word_read。".into(),
        );
    }
    let mut parts: Vec<String> = parts_changed.into_iter().collect();
    parts.extend(created);
    parts.sort();
    parts.dedup();
    Ok(CommentApplied {
        bytes,
        changed,
        rejected,
        parts,
        warnings,
    })
}

/// 原批注在表里的批的字和段（回复跟它一样）
fn model_of_known(cx: &Cx, i: usize) -> (String, Option<usize>) {
    let m = quotes(cx.src).unwrap_or_default();
    m.get(&cx.known[i].id).cloned().unwrap_or_default()
}

/// commentEx 的 `done` 改成 `done`（没有就加）
fn set_done(el: &str, p15: &str, done: bool) -> String {
    let v = if done { "1" } else { "0" };
    let re =
        regex::Regex::new(r#"(\s[A-Za-z0-9_.-]+:done\s*=\s*)("[^"]*"|'[^']*')"#).expect("正则");
    if re.is_match(el) {
        re.replace(el, format!(r#"${{1}}"{v}""#)).into_owned()
    } else {
        let at = if el.ends_with("/>") {
            el.len() - 2
        } else {
            el.find('>').unwrap_or(el.len())
        };
        format!(r#"{} {p15}:done="{v}"{}"#, el[..at].trim_end(), &el[at..])
    }
}

/// 删批注时 commentsExtended、commentsIds、commentsExtensible 里它们那几行
fn drop_links(cx: &Cx, k: usize, set: &BTreeSet<usize>, batch: &mut Batch) -> Result<()> {
    let pids: HashSet<String> = set
        .iter()
        .filter_map(|i| cx.known[*i].para_id.clone())
        .collect();
    if pids.is_empty() {
        return Ok(());
    }
    let mut durable: HashSet<String> = HashSet::new();
    for (i, ns, name, key) in [
        (EXTENDED, NS_W15, "commentEx", "paraId"),
        (IDS, NS_CID, "commentId", "paraId"),
    ] {
        let Some(src) = cx.parts[i].src.as_deref() else {
            continue;
        };
        let t = verify::parse(src)?;
        for n in t.descendants().filter(|n| is_el(n, ns, name)) {
            if n.attribute((ns, key))
                .is_some_and(|p| pids.contains(&p.to_ascii_uppercase()))
            {
                if let Some(d) = n.attribute((ns, "durableId")) {
                    durable.insert(d.to_ascii_uppercase());
                }
                batch.push(
                    &cx.parts[i].name,
                    k,
                    (n.range().start, n.range().end),
                    String::new(),
                );
            }
        }
    }
    if let Some(src) = cx.parts[EXTENSIBLE].src.as_deref() {
        let t = verify::parse(src)?;
        for n in t
            .descendants()
            .filter(|n| is_el(n, NS_CEX, "commentExtensible"))
        {
            if n.attribute((NS_CEX, "durableId"))
                .is_some_and(|d| durable.contains(&d.to_ascii_uppercase()))
            {
                batch.push(
                    &cx.parts[EXTENSIBLE].name,
                    k,
                    (n.range().start, n.range().end),
                    String::new(),
                );
            }
        }
    }
    Ok(())
}

// ---------- 独立核对：批注读成一张表 ----------

/// 一条批注在表里的样子
#[derive(Clone, Debug, PartialEq, Eq)]
struct Note {
    author: String,
    date: String,
    /// 批注的字（几段用 `\n` 连）
    text: String,
    /// 回的是哪一条（w:id）
    parent: Option<String>,
    done: bool,
    /// 正文里批的字
    quote: String,
    /// 起点（没有起点看引用）在正文第几段
    at: Option<usize>,
    /// 正文里起点、终点、引用各几个
    marks: (usize, usize, usize),
}

struct Model {
    notes: BTreeMap<String, Note>,
    /// 几个部件之间对不上的地方
    problems: BTreeSet<String>,
}

/// 一段（或几段）里的字：和 `patch::Analyzed` 取一样的字（另写一遍，不调它）
fn push_text(n: Node, out: &mut String) {
    for c in n.children().filter(|c| c.is_element()) {
        if c.tag_name().namespace() == Some(NS_W) {
            match c.tag_name().name() {
                "t" => out.push_str(c.text().unwrap_or("")),
                "tab" => out.push('\t'),
                "br" | "cr" => out.push('\n'),
                "noBreakHyphen" => out.push('-'),
                "del" | "moveFrom" | "pPr" | "rPr" | "drawing" | "pict" | "object"
                | "txbxContent" => {}
                _ => push_text(c, out),
            }
        } else if c.tag_name().name() != "AlternateContent"
            && c.tag_name().namespace() != Some(crate::NS_M)
        {
            push_text(c, out);
        }
    }
}

/// 正文里每条批注批的字和在第几段（起点、引用里先出现的那个所在的段；不在段里看后面紧挨的段，和「读」一样）
fn quotes(src: &str) -> Result<HashMap<String, (String, Option<usize>)>> {
    let tree = verify::parse(src)?;
    let ps = patch::body_paras(&tree);
    let index: HashMap<roxmltree::NodeId, usize> = ps
        .iter()
        .enumerate()
        .map(|(i, p)| (p.id(), i + 1))
        .collect();
    let mut out: HashMap<String, (String, Option<usize>)> = HashMap::new();
    let Some(body) = tree.descendants().find(|n| patch::is(n, "body")) else {
        return Ok(out);
    };
    for d in body
        .descendants()
        .filter(|d| patch::is(d, "commentRangeStart") || patch::is(d, "commentReference"))
    {
        let id = d.attribute((NS_W, "id")).unwrap_or("").to_string();
        let at = d
            .ancestors()
            .find(|a| patch::is(a, "p"))
            .or_else(|| d.next_siblings().find(|s| patch::is(s, "p")))
            .and_then(|p| index.get(&p.id()).copied());
        out.entry(id).or_insert((String::new(), at));
    }
    let mut open: Vec<String> = Vec::new();
    walk_quotes(body, &mut open, &mut out);
    Ok(out)
}

/// 按文档顺序走，起点和终点之间的字记到开着的批注上（取的字和 `push_text` 一样；段末记一个换行）
fn walk_quotes(
    n: Node,
    open: &mut Vec<String>,
    out: &mut HashMap<String, (String, Option<usize>)>,
) {
    for c in n.children().filter(|c| c.is_element()) {
        let name = c.tag_name().name();
        if c.tag_name().namespace() != Some(NS_W) {
            if name != "AlternateContent" && c.tag_name().namespace() != Some(crate::NS_M) {
                walk_quotes(c, open, out);
            }
            continue;
        }
        let id = || c.attribute((NS_W, "id")).unwrap_or("").to_string();
        let piece = match name {
            "commentRangeStart" => {
                open.push(id());
                continue;
            }
            "commentRangeEnd" => {
                let i = id();
                open.retain(|o| *o != i);
                continue;
            }
            "t" => c.text().unwrap_or("").to_string(),
            "tab" => "\t".into(),
            "br" | "cr" => "\n".into(),
            "noBreakHyphen" => "-".into(),
            "del" | "moveFrom" | "pPr" | "rPr" | "drawing" | "pict" | "object" | "txbxContent" => {
                continue;
            }
            _ => {
                walk_quotes(c, open, out);
                if name == "p" {
                    "\n".into()
                } else {
                    continue;
                }
            }
        };
        for o in open.iter() {
            out.entry(o.clone()).or_default().0.push_str(&piece);
        }
    }
}

/// 包里的批注读成表（另一条路：roxmltree 直接读部件，不经「读」和写的代码）。`linked_only`：只认正文关系里有的部件
/// （新文件用：没关系的部件 Word 看不见，当没有）；原文件照旧按默认路径兜底
fn model(pkg: &Package, main: &str, linked_only: bool) -> Result<Model> {
    let mut notes: BTreeMap<String, Note> = BTreeMap::new();
    let mut problems: BTreeSet<String> = BTreeSet::new();
    let get = |ty: &str, default: &str| -> Option<String> {
        let rels = crate::package::relationships(pkg, &patch::rels_path(main));
        let name = rels
            .iter()
            .find(|r| r.1.rsplit('/').next() == Some(ty) && r.3 != "External")
            .map(|r| patch::resolve_target(main, &r.2));
        let name = match name {
            Some(n) => n,
            None if linked_only => return None,
            None => default.to_string(),
        };
        pkg.get_str(&name).ok()
    };
    let texts: Vec<Option<String>> = KINDS.iter().map(|(t, d, _, _)| get(t, d)).collect();
    let src = pkg.get_str(main)?;
    let q = quotes(&src)?;
    // 正文里的起止、引用个数
    let tree = verify::parse(&src)?;
    let mut marks: HashMap<String, (usize, usize, usize)> = HashMap::new();
    for d in tree.descendants().filter(|d| d.is_element()) {
        let id = d.attribute((NS_W, "id")).unwrap_or("").to_string();
        if patch::is(&d, "commentRangeStart") {
            marks.entry(id).or_default().0 += 1;
        } else if patch::is(&d, "commentRangeEnd") {
            marks.entry(id).or_default().1 += 1;
        } else if patch::is(&d, "commentReference") {
            marks.entry(id).or_default().2 += 1;
        }
    }
    let mut by_para: HashMap<String, String> = HashMap::new();
    if let Some(x) = &texts[COMMENTS] {
        let t = verify::parse(x)?;
        for c in t.descendants().filter(|n| is_el(n, NS_W, "comment")) {
            let id = c.attribute((NS_W, "id")).unwrap_or("").to_string();
            let paras: Vec<Node> = c.descendants().filter(|n| is_el(n, NS_W, "p")).collect();
            let text = paras
                .iter()
                .map(|p| {
                    let mut s = String::new();
                    push_text(*p, &mut s);
                    s
                })
                .collect::<Vec<_>>()
                .join("\n");
            if let Some(pid) = paras.last().and_then(|p| p.attribute((NS_W14, "paraId")))
                && let Some(other) = by_para.insert(pid.to_ascii_uppercase(), id.clone())
            {
                problems.insert(format!("批注 {other} 和 {id} 的 paraId 重了"));
            }
            let (quote, at) = q.get(&id).cloned().unwrap_or_default();
            if notes.contains_key(&id) {
                problems.insert(format!("w:id {id} 重了"));
            }
            notes.insert(
                id.clone(),
                Note {
                    author: c.attribute((NS_W, "author")).unwrap_or("").to_string(),
                    date: c.attribute((NS_W, "date")).unwrap_or("").to_string(),
                    text,
                    parent: None,
                    done: false,
                    quote,
                    at,
                    marks: marks.get(&id).copied().unwrap_or_default(),
                },
            );
        }
    }
    for (id, m) in &marks {
        if !notes.contains_key(id) {
            problems.insert(format!("正文里有 w:id {id} 的起止或引用，批注里没有这一条"));
        }
        if m.0 != m.1 || m.0 > 1 || m.2 > 1 {
            problems.insert(format!("w:id {id} 的起点、终点、引用个数对不上"));
        }
    }
    let mut ex_pids: HashSet<String> = HashSet::new();
    if let Some(x) = &texts[EXTENDED] {
        let t = verify::parse(x)?;
        for ex in t.descendants().filter(|n| is_el(n, NS_W15, "commentEx")) {
            let a = |k: &str| ex.attribute((NS_W15, k)).map(str::to_ascii_uppercase);
            let Some(pid) = a("paraId") else { continue };
            if !ex_pids.insert(pid.clone()) {
                problems.insert(format!("commentsExtended 的 {pid} 重了"));
            }
            let Some(id) = by_para.get(&pid) else {
                problems.insert(format!("commentsExtended 的 {pid} 没有对应的批注"));
                continue;
            };
            let parent = match a("paraIdParent") {
                Some(pp) => match by_para.get(&pp) {
                    Some(p) => Some(p.clone()),
                    None => {
                        problems.insert(format!("commentsExtended 的 {pid} 回的 {pp} 没有"));
                        None
                    }
                },
                None => None,
            };
            if let Some(n) = notes.get_mut(id) {
                n.parent = parent.filter(|p| p != id);
                n.done = matches!(ex.attribute((NS_W15, "done")), Some("1" | "true"));
            }
        }
    }
    let mut durable: HashSet<String> = HashSet::new();
    if let Some(x) = &texts[IDS] {
        let t = verify::parse(x)?;
        for n in t.descendants().filter(|n| is_el(n, NS_CID, "commentId")) {
            let pid = n
                .attribute((NS_CID, "paraId"))
                .unwrap_or("")
                .to_ascii_uppercase();
            let d = n
                .attribute((NS_CID, "durableId"))
                .unwrap_or("")
                .to_ascii_uppercase();
            if !by_para.contains_key(&pid) {
                problems.insert(format!("commentsIds 的 {pid} 没有对应的批注"));
            }
            if !durable.insert(d.clone()) {
                problems.insert(format!("commentsIds 的 durableId {d} 重了"));
            }
        }
    }
    if let (Some(x), true) = (&texts[EXTENSIBLE], texts[IDS].is_some()) {
        let t = verify::parse(x)?;
        for n in t
            .descendants()
            .filter(|n| is_el(n, NS_CEX, "commentExtensible"))
        {
            let d = n
                .attribute((NS_CEX, "durableId"))
                .unwrap_or("")
                .to_ascii_uppercase();
            if !durable.contains(&d) {
                problems.insert(format!("commentsExtensible 的 {d} 没有对应的 commentsIds"));
            }
        }
    }
    Ok(Model { notes, problems })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn done_is_set_or_added() {
        assert_eq!(
            set_done(
                r#"<w15:commentEx w15:paraId="01" w15:done="0" />"#,
                "w15",
                true
            ),
            r#"<w15:commentEx w15:paraId="01" w15:done="1" />"#
        );
        assert_eq!(
            set_done(r#"<w15:commentEx w15:paraId="01"/>"#, "w15", false),
            r#"<w15:commentEx w15:paraId="01" w15:done="0"/>"#
        );
    }

    #[cfg(feature = "samples")]
    #[test]
    fn the_model_sees_orphans_and_threads() {
        let pkg = crate::samples::build_comments();
        let m = model(&pkg, "word/document.xml", true).unwrap();
        assert!(m.problems.is_empty(), "{:?}", m.problems);
        assert_eq!(m.notes["1"].parent.as_deref(), Some("0"));
        assert!(m.notes["3"].done);
        assert_eq!(m.notes["0"].quote, "这几个字");
        assert_eq!(m.notes["5"].quote, "第一段\n第二段");
        // commentsExtended 里多一行没有批注的、正文里少一个终点：都查得出
        let mut bad = pkg.clone();
        let x = bad.get_str("word/commentsExtended.xml").unwrap().replace(
            "</w15:commentsEx>",
            r#"<w15:commentEx w15:paraId="0ABCDEF0" w15:done="0"/></w15:commentsEx>"#,
        );
        bad.set("word/commentsExtended.xml", x.into_bytes());
        let d = bad.get_str("word/document.xml").unwrap().replacen(
            r#"<w:commentRangeEnd w:id="4"/>"#,
            "",
            1,
        );
        bad.set("word/document.xml", d.into_bytes());
        let m = model(&bad, "word/document.xml", true).unwrap();
        assert_eq!(m.problems.len(), 2, "{:?}", m.problems);
    }

    #[test]
    fn args_are_checked() {
        let ok = CommentOp::add(1, "", None, "好");
        assert!(check(std::slice::from_ref(&ok), "Agent").is_ok());
        assert!(check(&[], "Agent").is_err());
        assert!(check(std::slice::from_ref(&ok), " ").is_err());
        assert!(check(std::slice::from_ref(&ok), &"长".repeat(61)).is_err());
        assert!(check(&[CommentOp::add(1, "", None, "a\u{1}b")], "Agent").is_err());
        assert!(check(&[CommentOp::add(1, "", None, &"字".repeat(5001))], "Agent").is_err());
        assert!(check(&[CommentOp::add(1, "", Some(""), "x")], "Agent").is_err());
        assert!(check(&[CommentOp::reply(1, " ")], "Agent").is_err());
        assert!(check(&[CommentOp::resolve(1, true)], "Agent").is_ok());
    }
}
