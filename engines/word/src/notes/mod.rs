//! 脚注、尾注的加、改、删（`word_note`，1.2.0 第 12 期，`decisions/0023`）。
//!
//! - **编号**：「脚注 N」和 `word_read` 一样，按正文里引用第一次出现的先后数（自定义标记的也占号）；显示出来的号
//!   （`shown`）照 Word：跳过自定义标记的，按 `footnotePr` 的 `numFmt`、`numStart`、`numRestart` 写（`number.rs`）。
//! - **加**：在正文或表格格子的段里某几个字前后（落在 run 中间用 `patch::put_at` 切开）放引用 run（「脚注引用」
//!   字符样式 + `w:footnoteReference`）；脚注本身照文档里第一条脚注的段落和字的格式写，第一段开头 `w:footnoteRef`
//!   和一个空格。没有脚注部件就新建（带 id -1、0 的分隔线），补关系、内容类型、`settings.xml` 的 `footnotePr`；
//!   样式没有就照 Word 默认的补进 `styles.xml`。
//! - **改**：整条换字，段落和字的格式照原来的第一段；**删**：去掉正文里的引用 run 和脚注本身。
//! - **核对**：`patch::verify_change`（正文每段的字一字不差、没说好的部件逐字节一样、元素个数正好），再走
//!   `check.rs`（另一条路，roxmltree 直接读新文件）。
//! - **收尾**（`finish`）：NOTEREF 的显示结果按新的脚注号重算，留给 `fields::refresh` 接（见那里的说明）。

mod check;
mod number;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use engine_core::Cancel;
use roxmltree::{Document as Tree, Node};
use serde::{Deserialize, Serialize};

use crate::document::Document;
use crate::outline;
use crate::package::Package;
use crate::patch::{self, Analyzed, Batch, Expect, Piece, Refused, Side};
use crate::read::{Container, Reading};
use crate::verify;
use crate::xml::escape_attr;
use crate::{Error, NS_W, Result};

pub use number::{Numbers, Shown, numbers};

/// 一次最多几处
pub const MAX_OPS: usize = 100;
/// 脚注的字最长几个字
pub const MAX_TEXT: usize = 5000;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OpKind {
    Add,
    Edit,
    Delete,
}

impl OpKind {
    pub fn name(self) -> &'static str {
        match self {
            OpKind::Add => "add",
            OpKind::Edit => "edit",
            OpKind::Delete => "delete",
        }
    }
}

/// 脚注还是尾注
#[derive(
    Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize,
)]
#[serde(rename_all = "snake_case")]
pub enum NoteKind {
    #[default]
    Footnote,
    Endnote,
}

impl NoteKind {
    pub const BOTH: [NoteKind; 2] = [NoteKind::Footnote, NoteKind::Endnote];

    /// 元素名：`footnote`、`endnote`
    pub fn tag(self) -> &'static str {
        match self {
            NoteKind::Footnote => "footnote",
            NoteKind::Endnote => "endnote",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            NoteKind::Footnote => "脚注",
            NoteKind::Endnote => "尾注",
        }
    }

    /// 正文里的引用：`footnoteReference`
    pub(crate) fn reference(self) -> &'static str {
        match self {
            NoteKind::Footnote => "footnoteReference",
            NoteKind::Endnote => "endnoteReference",
        }
    }

    /// 脚注里第一段开头的标记：`footnoteRef`
    pub(crate) fn mark(self) -> &'static str {
        match self {
            NoteKind::Footnote => "footnoteRef",
            NoteKind::Endnote => "endnoteRef",
        }
    }

    /// 部件的根元素、关系类型的最后一段：`footnotes`
    pub(crate) fn plural(self) -> &'static str {
        match self {
            NoteKind::Footnote => "footnotes",
            NoteKind::Endnote => "endnotes",
        }
    }

    /// `settings.xml`、`sectPr` 里的编号设置：`footnotePr`
    pub(crate) fn pr(self) -> &'static str {
        match self {
            NoteKind::Footnote => "footnotePr",
            NoteKind::Endnote => "endnotePr",
        }
    }

    fn content_type(self) -> String {
        format!(
            "application/vnd.openxmlformats-officedocument.wordprocessingml.{}+xml",
            self.plural()
        )
    }

    fn rel_type(self) -> String {
        format!(
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/{}",
            self.plural()
        )
    }

    /// `verify::story_of` 数的种类：（引用，脚注本身）
    pub(crate) fn counted(self) -> (&'static str, &'static str) {
        match self {
            NoteKind::Footnote => ("脚注引用", "脚注"),
            NoteKind::Endnote => ("尾注引用", "尾注"),
        }
    }
}

/// `word_note` 的一处改动
#[derive(Clone, Debug, Default, Deserialize)]
pub struct NoteOp {
    pub op: Option<OpKind>,
    /// 脚注（默认）还是尾注
    #[serde(default)]
    pub kind: Option<NoteKind>,
    /// add：加在第几段（`word_read` 的段落编号）
    #[serde(default)]
    pub para: Option<usize>,
    #[serde(default)]
    pub starts_with: Option<String>,
    /// add：加在段里这几个字后面（原样的字）
    #[serde(default)]
    pub after: Option<String>,
    /// add：加在段里这几个字前面
    #[serde(default)]
    pub before: Option<String>,
    /// add：`after`、`before` 的第几处（默认 1）
    #[serde(default)]
    pub occurrence: Option<usize>,
    /// add、edit：脚注的字，`\n` 分段
    #[serde(default)]
    pub text: Option<String>,
    /// edit、delete：`word_read` 的「脚注 N」的 N
    #[serde(default)]
    pub note: Option<usize>,
    /// edit、delete：脚注现在开头的几个字（可不写）
    #[serde(default)]
    pub was: Option<String>,
}

/// 照做了的一处
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NoteDone {
    /// 第几处改动（`ops` 里的下标，从 0 起）
    pub op: usize,
    pub what: &'static str,
    /// `footnote`、`endnote`
    pub kind: &'static str,
    /// add、edit：新文件里是「脚注几」；delete：改之前的「脚注几」
    pub note: usize,
    /// 显示出来的号（「2」「②」「iii」；自定义标记的是标记本身）；每页重新编号的算不出，是 None
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shown: Option<String>,
    pub label: String,
}

/// 改完一共几条
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Totals {
    pub footnotes: usize,
    pub endnotes: usize,
}

/// `word_note` 的结果
#[derive(Clone, Debug, Serialize)]
pub struct NoteApplied {
    /// 新文件；一处都没做时是空的
    #[serde(skip)]
    pub bytes: Vec<u8>,
    pub changed: Vec<NoteDone>,
    pub rejected: Vec<Refused>,
    pub warnings: Vec<String>,
    /// 改了、加了的部件
    pub parts: Vec<String>,
    pub totals: Totals,
}

fn bad_char(s: &str) -> bool {
    s.chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t' || c == '\u{FFFE}' || c == '\u{FFFF}')
}

/// 参数自查（`bad_args`）：每处该写的写了、字不空不超长、没有 XML 写不进的字
pub fn check(ops: &[NoteOp]) -> std::result::Result<(), String> {
    if ops.is_empty() {
        return Err("ops 是空的：至少要一处改动".into());
    }
    if ops.len() > MAX_OPS {
        return Err(format!("一次最多改 {MAX_OPS} 处，这次 {} 处", ops.len()));
    }
    for (k, o) in ops.iter().enumerate() {
        let at = format!("第 {} 处", k + 1);
        let Some(kind) = o.op else {
            return Err(format!("{at}没写 op（add、edit、delete）"));
        };
        let need = |v: bool, what: &str| {
            if v {
                Ok(())
            } else {
                Err(format!("{at}（{}）要写 {what}", kind.name()))
            }
        };
        match kind {
            OpKind::Add => {
                need(o.para.is_some_and(|p| p > 0), "para")?;
                need(o.starts_with.is_some(), "starts_with")?;
                if o.after.is_some() && o.before.is_some() {
                    return Err(format!("{at}的 after 和 before 只写一个"));
                }
                if o.after.as_deref().is_some_and(str::is_empty)
                    || o.before.as_deref().is_some_and(str::is_empty)
                {
                    return Err(format!("{at}的 after、before 是空的：放在段末就都不写"));
                }
                if o.occurrence == Some(0) {
                    return Err(format!("{at}的 occurrence 从 1 起"));
                }
            }
            OpKind::Edit | OpKind::Delete => need(o.note.is_some_and(|n| n > 0), "note")?,
        }
        if kind != OpKind::Delete {
            let text = o.text.as_deref().unwrap_or("");
            need(!text.trim().is_empty(), "text（脚注的字，不能空）")?;
            if text.chars().count() > MAX_TEXT {
                return Err(format!("{at}的 text 太长（最多 {MAX_TEXT} 字）"));
            }
            if bad_char(text) {
                return Err(format!("{at}的 text 里有控制字符，写不进 Word"));
            }
        }
        if kind != OpKind::Add && (o.para.is_some() || o.after.is_some() || o.before.is_some()) {
            return Err(format!(
                "{at}（{}）用 note 指脚注，不用 para、after、before",
                kind.name()
            ));
        }
        for v in [&o.after, &o.before, &o.was, &o.starts_with]
            .into_iter()
            .flatten()
        {
            if bad_char(v) {
                return Err(format!("{at}的参数里有控制字符"));
            }
        }
    }
    Ok(())
}

// ---------- 小工具 ----------

pub(crate) fn is_w(n: &Node, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name && n.tag_name().namespace() == Some(NS_W)
}

fn wattr<'a>(n: Node<'a, '_>, name: &str) -> Option<&'a str> {
    n.attribute((NS_W, name))
}

fn on(v: Option<&str>) -> bool {
    matches!(v, Some("1" | "true" | "on"))
}

/// 元素的限定名（带前缀）
fn qname(src: &str, n: Node) -> String {
    src[n.range().start + 1..]
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != '/' && *c != '>')
        .collect()
}

/// 部件里 WordprocessingML 的前缀
fn w_prefix<'a>(root: Node<'a, '_>) -> &'a str {
    root.lookup_prefix(NS_W)
        .filter(|p| !p.is_empty())
        .unwrap_or("w")
}

const REVISIONS: &[&str] = &[
    "ins",
    "del",
    "moveFrom",
    "moveTo",
    "pPrChange",
    "rPrChange",
    "tblPrChange",
    "trPrChange",
    "tcPrChange",
    "sectPrChange",
    "numberingChange",
];

/// 里面有没有修订（格式的修订也算）
pub(crate) fn revised(n: Node) -> bool {
    n.descendants()
        .any(|d| REVISIONS.iter().any(|r| is_w(&d, r)))
}

/// 一条脚注里的字：每段一行（`footnoteRef` 不算字；删除修订里的不算），和「读」取字一样
pub(crate) fn note_paras(note: Node) -> Vec<String> {
    note.descendants()
        .filter(|p| is_w(p, "p"))
        .map(|p| {
            let mut s = String::new();
            for d in p.descendants().filter(|d| d.is_element()) {
                if d.ancestors()
                    .skip(1)
                    .take_while(|a| a.id() != p.id())
                    .any(|a| is_w(&a, "del") || is_w(&a, "moveFrom") || is_w(&a, "txbxContent"))
                {
                    continue;
                }
                match (d.tag_name().namespace() == Some(NS_W), d.tag_name().name()) {
                    (true, "t") => s.push_str(d.text().unwrap_or("")),
                    (true, "tab") => s.push('\t'),
                    (true, "br" | "cr") => s.push('\n'),
                    (true, "noBreakHyphen") => s.push('-'),
                    _ => {}
                }
            }
            s
        })
        .collect()
}

/// 正文里的一处引用
#[derive(Clone, Copy)]
pub(crate) struct RefSpot<'a, 'i> {
    pub(crate) node: Node<'a, 'i>,
    pub(crate) id: &'a str,
    /// 自定义标记（`w:customMarkFollows`）：不占自动编号，标记是同一个 run 里后面的字
    pub(crate) custom: bool,
    /// 在删除修订里（`w:del`、`w:moveFrom`）：Word 不给它编号
    pub(crate) gone: bool,
    /// 在任何修订里
    pub(crate) in_rev: bool,
    /// 在文本框里
    pub(crate) in_box: bool,
}

impl RefSpot<'_, '_> {
    /// 自定义标记的字（同一个 run 里引用后面的 `w:t`）
    pub(crate) fn mark_text(&self) -> String {
        self.node
            .next_siblings()
            .filter(|s| is_w(s, "t"))
            .map(|s| s.text().unwrap_or(""))
            .collect()
    }
}

/// 正文里某一种的引用，按文档顺序（和「读」数「脚注 N」走的是同一棵 `w:body`）
pub(crate) fn ref_spots<'a, 'i>(tree: &'a Tree<'i>, kind: NoteKind) -> Vec<RefSpot<'a, 'i>> {
    let Some(body) = tree.descendants().find(|n| is_w(n, "body")) else {
        return Vec::new();
    };
    body.descendants()
        .filter(|n| is_w(n, kind.reference()))
        .map(|node| {
            let anc = |names: &[&str]| node.ancestors().any(|a| names.iter().any(|x| is_w(&a, x)));
            RefSpot {
                node,
                id: wattr(node, "id").unwrap_or(""),
                custom: on(wattr(node, "customMarkFollows")),
                gone: anc(&["del", "moveFrom"]),
                in_rev: anc(&["ins", "del", "moveFrom", "moveTo"]),
                in_box: anc(&["txbxContent"]),
            }
        })
        .collect()
}

/// 「脚注 N」的编号：按引用第一次出现的先后，每个 id 一次
pub(crate) fn order(spots: &[RefSpot]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    spots
        .iter()
        .filter(|s| seen.insert(s.id))
        .map(|s| s.id.to_string())
        .collect()
}

/// 部件里的脚注（`w:type` 是 normal 或不写的）：id → 元素
pub(crate) fn notes_in<'a, 'i>(tree: &'a Tree<'i>, kind: NoteKind) -> Vec<Node<'a, 'i>> {
    tree.root_element()
        .children()
        .filter(|n| is_w(n, kind.tag()) && wattr(*n, "type").is_none_or(|t| t == "normal"))
        .collect()
}

/// 在 `hay` 里第 `nth` 次出现 `needle` 的位置（字）；没有交出现了几次
fn find_nth(hay: &[char], needle: &str, nth: usize) -> std::result::Result<usize, usize> {
    let n: Vec<char> = needle.chars().collect();
    let mut seen = 0;
    if n.is_empty() || n.len() > hay.len() {
        return Err(0);
    }
    for i in 0..=hay.len() - n.len() {
        if hay[i..i + n.len()] == n[..] {
            seen += 1;
            if seen == nth {
                return Ok(i);
            }
        }
    }
    Err(seen)
}

/// 开头对得上：前后空白不算；自定义标记的脚注，去掉标记再比也行
fn was_ok(text: &str, mark: Option<&str>, was: &str) -> bool {
    let was = was.trim();
    let text = text.trim_start();
    text.starts_with(was)
        || mark
            .and_then(|m| text.strip_prefix(m))
            .is_some_and(|t| t.trim_start().starts_with(was))
}

// ---------- 部件、样式、模板 ----------

/// 一种脚注的部件（可能还没有）
struct NotesPart {
    name: String,
    src: Option<String>,
}

impl NotesPart {
    fn load(doc: &Document, rels: &patch::Rels, kind: NoteKind) -> NotesPart {
        let pkg = doc.package();
        let name = match rels.by_type(kind.plural()) {
            Some(n) => n.to_string(),
            None => {
                let want = format!("word/{}.xml", kind.plural());
                if pkg.get(&want).is_none() {
                    want
                } else {
                    patch::free_name(pkg, &format!("word/{}", kind.plural()), "xml")
                }
            }
        };
        let src = rels
            .by_type(kind.plural())
            .and_then(|n| pkg.get_str(n).ok());
        NotesPart { name, src }
    }
}

/// 样式的四种角色（`styles.xml` 里认 styleId 和名字，中英文都认）
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Role {
    Text(NoteKind),
    Ref(NoteKind),
}

impl Role {
    fn names(self) -> &'static [&'static str] {
        match self {
            Role::Text(NoteKind::Footnote) => &["footnote text", "脚注文本", "footnotetext"],
            Role::Ref(NoteKind::Footnote) => {
                &["footnote reference", "脚注引用", "footnotereference"]
            }
            Role::Text(NoteKind::Endnote) => &["endnote text", "尾注文本", "endnotetext"],
            Role::Ref(NoteKind::Endnote) => &["endnote reference", "尾注引用", "endnotereference"],
        }
    }

    fn id(self) -> &'static str {
        match self {
            Role::Text(NoteKind::Footnote) => "FootnoteText",
            Role::Ref(NoteKind::Footnote) => "FootnoteReference",
            Role::Text(NoteKind::Endnote) => "EndnoteText",
            Role::Ref(NoteKind::Endnote) => "EndnoteReference",
        }
    }

    fn style_type(self) -> &'static str {
        match self {
            Role::Text(_) => "paragraph",
            Role::Ref(_) => "character",
        }
    }
}

/// 文档里的样式：找到的、要新补的
struct Styles {
    part: Option<String>,
    found: BTreeMap<Role, String>,
    /// 新补的（角色 → 新 styleId）
    fresh: BTreeMap<Role, String>,
    /// 默认段落样式、默认字符样式的 styleId（新补的 basedOn）
    normal: Option<String>,
    default_char: Option<String>,
    used: BTreeSet<String>,
    /// 要用到的角色（只补用到的）
    needed: BTreeSet<Role>,
}

impl Styles {
    fn load(doc: &Document, rels: &patch::Rels) -> Result<Styles> {
        let part = rels.by_type("styles").map(str::to_string);
        let mut s = Styles {
            part: None,
            found: BTreeMap::new(),
            fresh: BTreeMap::new(),
            normal: None,
            default_char: None,
            used: BTreeSet::new(),
            needed: BTreeSet::new(),
        };
        let Some(part) = part else { return Ok(s) };
        let Ok(xml) = doc.package().get_str(&part) else {
            return Ok(s);
        };
        let tree = verify::parse(&xml).map_err(|e| e.in_part(&part))?;
        let styles: Vec<Node> = tree
            .root_element()
            .children()
            .filter(|n| is_w(n, "style"))
            .collect();
        for st in &styles {
            let id = wattr(*st, "styleId").unwrap_or("");
            s.used.insert(id.to_ascii_lowercase());
            let ty = wattr(*st, "type").unwrap_or("paragraph");
            let name = st
                .children()
                .find(|c| is_w(c, "name"))
                .and_then(|n| wattr(n, "val"))
                .unwrap_or("")
                .to_lowercase();
            let default = on(wattr(*st, "default"));
            if default && ty == "paragraph" {
                s.normal = Some(id.to_string());
            }
            if default && ty == "character" {
                s.default_char = Some(id.to_string());
            }
            for kind in NoteKind::BOTH {
                for role in [Role::Text(kind), Role::Ref(kind)] {
                    if ty != role.style_type() || s.found.contains_key(&role) {
                        continue;
                    }
                    let squashed: String = name.chars().filter(|c| !c.is_whitespace()).collect();
                    if role.names().iter().any(|n| *n == name || *n == squashed)
                        || id.eq_ignore_ascii_case(role.id())
                    {
                        s.found.insert(role, id.to_string());
                    }
                }
            }
        }
        s.part = Some(part);
        Ok(s)
    }

    /// 这个角色的 styleId：文档里有用文档的；没有、有样式部件就新补（记下要补）；没有样式部件是 None
    fn id(&mut self, role: Role) -> Option<String> {
        if let Some(id) = self.found.get(&role) {
            return Some(id.clone());
        }
        self.part.as_ref()?;
        self.needed.insert(role);
        if let Some(id) = self.fresh.get(&role) {
            return Some(id.clone());
        }
        let base = role.id();
        let id = std::iter::once(base.to_string())
            .chain((1..).map(|n| format!("{base}{n}")))
            .find(|c| !self.used.contains(&c.to_ascii_lowercase()))
            .unwrap_or_default();
        self.used.insert(id.to_ascii_lowercase());
        self.fresh.insert(role, id.clone());
        Some(id)
    }

    /// 要补进 `styles.xml` 的样式定义（照 Word 默认的写；`w` 是样式部件的前缀）
    fn definitions(&self, w: &str) -> String {
        let mut out = String::new();
        for role in &self.needed {
            let Some(id) = self.fresh.get(role) else {
                continue;
            };
            let name = role.names()[0];
            match role {
                Role::Text(_) => {
                    let based = self
                        .normal
                        .as_deref()
                        .map(|n| format!(r#"<{w}:basedOn {w}:val="{}"/>"#, escape_attr(n)))
                        .unwrap_or_default();
                    let _ = write!(
                        out,
                        r#"<{w}:style {w}:type="paragraph" {w}:styleId="{id}"><{w}:name {w}:val="{name}"/>{based}<{w}:uiPriority {w}:val="99"/><{w}:semiHidden/><{w}:unhideWhenUsed/><{w}:pPr><{w}:snapToGrid {w}:val="0"/><{w}:spacing {w}:after="0" {w}:line="240" {w}:lineRule="auto"/></{w}:pPr><{w}:rPr><{w}:sz {w}:val="18"/><{w}:szCs {w}:val="18"/></{w}:rPr></{w}:style>"#
                    );
                }
                Role::Ref(_) => {
                    let based = self
                        .default_char
                        .as_deref()
                        .map(|n| format!(r#"<{w}:basedOn {w}:val="{}"/>"#, escape_attr(n)))
                        .unwrap_or_default();
                    let _ = write!(
                        out,
                        r#"<{w}:style {w}:type="character" {w}:styleId="{id}"><{w}:name {w}:val="{name}"/>{based}<{w}:uiPriority {w}:val="99"/><{w}:semiHidden/><{w}:unhideWhenUsed/><{w}:rPr><{w}:vertAlign {w}:val="superscript"/></{w}:rPr></{w}:style>"#
                    );
                }
            }
        }
        out
    }
}

/// 新脚注照着写的样子：第一段的段落属性、标记 run（`footnoteRef` 或自定义标记，照原来的 run 属性重写，不带别的字）、
/// 正文字的 run 属性（都是原文，同一个部件里抄）
#[derive(Clone, Debug, Default)]
struct Template {
    ppr: String,
    ref_run: String,
    /// 标记 run 读出来的字（自定义标记的是标记，`footnoteRef` 是空的）
    ref_text: String,
    rpr: String,
}

impl Template {
    /// 一条脚注的第一段（自定义标记的：`mark` 是标记，带这个字的 run 当标记 run）；`w` 是部件的前缀
    fn of(src: &str, w: &str, note: Node, kind: NoteKind, mark: Option<&str>) -> Option<Template> {
        let p = note.children().find(|c| is_w(c, "p"))?;
        let ppr = p
            .children()
            .find(|c| is_w(c, "pPr"))
            .map(|n| src[n.range()].to_string())
            .unwrap_or_default();
        let runs: Vec<Node> = p.children().filter(|c| is_w(c, "r")).collect();
        let text_of = |r: &Node| -> String {
            r.children()
                .filter(|c| is_w(c, "t"))
                .map(|c| c.text().unwrap_or(""))
                .collect()
        };
        let ref_at = runs.iter().position(|r| match mark {
            None => r.children().any(|c| is_w(&c, kind.mark())),
            Some(m) => !m.trim().is_empty() && text_of(r).trim() == m.trim(),
        })?;
        let run_rpr = |r: &Node| {
            r.children()
                .find(|c| is_w(c, "rPr"))
                .map(|n| src[n.range()].to_string())
                .unwrap_or_default()
        };
        let head = run_rpr(&runs[ref_at]);
        let (ref_run, ref_text) = match mark {
            None => (
                format!("<{w}:r>{head}<{w}:{}/></{w}:r>", kind.mark()),
                String::new(),
            ),
            Some(m) => (
                format!(
                    r#"<{w}:r>{head}<{w}:t xml:space="preserve">{}</{w}:t></{w}:r>"#,
                    patch::esc(m)
                ),
                m.to_string(),
            ),
        };
        let after = &runs[ref_at + 1..];
        let rpr = after
            .iter()
            .find(|r| !text_of(r).trim().is_empty())
            .or_else(|| after.iter().find(|r| r.children().any(|c| is_w(&c, "t"))))
            .map(run_rpr)
            .unwrap_or_default();
        Some(Template {
            ppr,
            ref_run,
            ref_text,
            rpr,
        })
    }

    /// 文档里没有现成的脚注：照样式写
    fn plain(
        w: &str,
        kind: NoteKind,
        text_style: Option<&str>,
        ref_style: Option<&str>,
    ) -> Template {
        Template {
            ppr: text_style
                .map(|s| {
                    format!(
                        r#"<{w}:pPr><{w}:pStyle {w}:val="{}"/></{w}:pPr>"#,
                        escape_attr(s)
                    )
                })
                .unwrap_or_default(),
            ref_run: format!(
                "<{w}:r>{}<{w}:{}/></{w}:r>",
                ref_rpr(w, ref_style),
                kind.mark()
            ),
            ref_text: String::new(),
            rpr: String::new(),
        }
    }

    /// 一条脚注的各段（第一段开头是标记加一个空格）；交回 `w:footnote` 里面的 XML 和读回来该是的每段字
    fn body(&self, w: &str, text: &str) -> (String, Vec<String>) {
        let mut xml = String::new();
        let mut want = Vec::new();
        for (k, line) in text.split('\n').enumerate() {
            let mut shown = String::new();
            let mut line = line.to_string();
            let _ = write!(xml, "<{w}:p>{}", self.ppr);
            if k == 0 {
                xml.push_str(&self.ref_run);
                shown.push_str(&self.ref_text);
                if !line.starts_with([' ', '\t', '\u{3000}'])
                    && !self.ref_text.ends_with(char::is_whitespace)
                {
                    line.insert(0, ' ');
                }
            }
            if !line.is_empty() {
                let chars: Vec<char> = line.chars().collect();
                xml.push_str(&patch::new_run(w, &self.rpr, &chars));
            }
            let _ = write!(xml, "</{w}:p>");
            shown.push_str(&line);
            want.push(shown);
        }
        (xml, want)
    }
}

/// 引用 run 的属性：「脚注引用」字符样式；文档没有样式部件就直接写上标
fn ref_rpr(w: &str, style: Option<&str>) -> String {
    match style {
        Some(s) => format!(
            r#"<{w}:rPr><{w}:rStyle {w}:val="{}"/></{w}:rPr>"#,
            escape_attr(s)
        ),
        None => format!(r#"<{w}:rPr><{w}:vertAlign {w}:val="superscript"/></{w}:rPr>"#),
    }
}

// ---------- 想好、写 ----------

type Reject = (&'static str, String);

/// 引用 run 的属性先占的位置（`put_at` 切 run 时不会碰到这几个字）
const RPR_SLOT: &str = "\u{1}RPR\u{1}";

/// 想好了、还没写的一处
struct Planned {
    op: usize,
    what: OpKind,
    kind: NoteKind,
    /// 正文里的替换
    main: Vec<Piece>,
    /// 脚注部件里的替换（部件已有时）
    part: Vec<Piece>,
    /// 新加的一条（部件还没有时整份新建，有时插在部件最后）：id、`w:footnote` 的 XML
    added: Option<(i64, String)>,
    /// 改之前第几段的字要变成什么（删自定义标记的引用）
    para_text: Option<(usize, String)>,
    /// 改的、加的那条：id 和读回来该是的每段字；删的：id
    id: String,
    want: Option<Vec<String>>,
    /// 改之前的「脚注 N」（delete、edit）
    old_no: Option<usize>,
    label: String,
    warnings: Vec<String>,
}

/// 一种脚注的部件，和部件已有时的（原文，解析好的树）
type PartRef<'a> = (&'a NotesPart, Option<(&'a str, &'a Tree<'a>)>);

struct Cx<'a, 'i> {
    doc: &'a Document,
    reading: &'a Reading,
    src: &'a str,
    main: &'a str,
    w: &'a str,
    ps: Vec<Node<'a, 'i>>,
    para_of: BTreeMap<usize, usize>,
    spots: BTreeMap<NoteKind, Vec<RefSpot<'a, 'i>>>,
    orders: BTreeMap<NoteKind, Vec<String>>,
    /// 部件已有时：（部件原文，部件里的脚注 id → 元素）
    parts: BTreeMap<NoteKind, PartRef<'a>>,
    /// 被 NOTEREF 指着的书签名（小写）
    noterefs: BTreeSet<String>,
    /// 正文的书签：名字（小写）、起点、终点（字节）
    bookmarks: Vec<(String, usize, usize)>,
}

impl<'a, 'i> Cx<'a, 'i> {
    fn note_node(&self, kind: NoteKind, id: &str) -> Option<Node<'a, 'a>> {
        let (_, Some((_, tree))) = self.parts.get(&kind)? else {
            return None;
        };
        notes_in(tree, kind)
            .into_iter()
            .find(|n| wattr(*n, "id") == Some(id))
    }

    /// 「脚注 N」→ id、那条脚注；对不上交原因
    fn pick(
        &self,
        kind: NoteKind,
        n: usize,
        was: Option<&str>,
    ) -> std::result::Result<(String, Node<'a, 'a>), Reject> {
        let order = &self.orders[&kind];
        let Some(id) = order.get(n.wrapping_sub(1)) else {
            return Err((
                "bad_range",
                format!(
                    "没有{} {n}：正文里一共引用了 {} 条{}",
                    kind.name(),
                    order.len(),
                    kind.name()
                ),
            ));
        };
        let Some(node) = self.note_node(kind, id) else {
            return Err((
                "bad_range",
                format!(
                    "{} {n} 在正文里有引用，{}部件里却没有这一条",
                    kind.name(),
                    kind.name()
                ),
            ));
        };
        if let Some(w) = was.filter(|w| !w.trim().is_empty()) {
            let text = note_paras(node).join("\n");
            let mark = self.spots[&kind]
                .iter()
                .find(|s| s.id == id && s.custom)
                .map(|s| s.mark_text());
            if !was_ok(&text, mark.as_deref(), w) {
                return Err((
                    "para_mismatch",
                    format!(
                        "{} {n} 的开头对不上：现在是「{}」，重新读一下再改",
                        kind.name(),
                        outline::snippet(text.trim(), 20)
                    ),
                ));
            }
        }
        Ok((id.clone(), node))
    }

    /// 引用落在哪些被 NOTEREF 指着的书签里
    fn noteref_marks(&self, node: Node) -> Vec<String> {
        let r = node.range();
        self.bookmarks
            .iter()
            .filter(|(name, s, e)| *s <= r.start && *e >= r.end && self.noterefs.contains(name))
            .map(|b| b.0.clone())
            .collect()
    }
}

/// 一条脚注里不能整条换字的东西
fn blocker(note: Node) -> Option<&'static str> {
    for d in note.descendants().filter(|d| d.is_element()) {
        let ns = d.tag_name().namespace();
        let name = d.tag_name().name();
        if ns == Some(crate::NS_M) && name == "oMath" {
            return Some("公式");
        }
        if ns != Some(NS_W) {
            continue;
        }
        let what = match name {
            "tbl" => "表格",
            "drawing" | "pict" | "object" => "图片或对象",
            "fldChar" | "fldSimple" | "instrText" => "域（引文、交叉引用这类）",
            "sdt" => "内容控件",
            "commentRangeStart" | "commentReference" => "批注",
            "bookmarkStart" => "书签",
            "hyperlink" => "超链接",
            "footnoteReference" | "endnoteReference" => "另一条脚注的引用",
            _ => continue,
        };
        return Some(what);
    }
    None
}

/// 删除时挡住的：批注（删了批注部件里会剩孤儿）、修订
fn delete_blocker(note: Node) -> Option<&'static str> {
    if revised(note) {
        return Some("修订（先用 word_revise 接受或拒绝）");
    }
    note.descendants()
        .any(|d| is_w(&d, "commentRangeStart") || is_w(&d, "commentReference"))
        .then_some("批注（先用 word_comment 删掉）")
}

fn plan_add(
    cx: &Cx,
    k: usize,
    o: &NoteOp,
    kind: NoteKind,
    id: i64,
    styles: &mut Styles,
    tpl: &mut BTreeMap<NoteKind, Template>,
) -> std::result::Result<Planned, Reject> {
    let para = o.para.unwrap_or(0);
    let info = patch::locate(cx.reading, para, o.starts_with.as_deref().unwrap_or(""))?;
    let na = |why: String| ("not_editable", why);
    match info.container {
        Container::Body | Container::Table { .. } => {}
        Container::TextBox => {
            return Err(na(format!(
                "{}：Word 不让在文本框里加{}",
                info.label,
                kind.name()
            )));
        }
        _ => return Err(na(format!("{}不在正文或表格里", info.label))),
    }
    match info.fixed {
        None | Some("空段" | "只有图片" | "只有公式对象" | "表格里的表格") => {}
        Some("修订") => {
            return Err(na(format!(
                "{}里有修订，请先用 word_revise 接受或拒绝修订",
                info.label
            )));
        }
        Some(why) => {
            return Err(na(format!(
                "{}是{why}，里面不加{}；换一段",
                info.label,
                kind.name()
            )));
        }
    }
    let p = cx.ps[para - 1];
    if let Some(why) = p.ancestors().skip(1).find_map(|a| {
        if is_w(&a, "txbxContent") {
            Some("文本框")
        } else if is_w(&a, "sdtContent") {
            Some("内容控件")
        } else if REVISIONS.iter().any(|r| is_w(&a, r)) {
            Some("修订")
        } else {
            None
        }
    }) {
        return Err(na(format!(
            "{}在{why}里，不能加{}",
            info.label,
            kind.name()
        )));
    }
    if revised(p) {
        return Err(na(format!(
            "{}里有修订，请先用 word_revise 接受或拒绝修订",
            info.label
        )));
    }
    let a = Analyzed::of(cx.src, p);
    let nth = o.occurrence.unwrap_or(1).max(1);
    let spot = |text: &str| {
        find_nth(&a.plain, text, nth).map_err(|seen| {
            (
                "bad_range",
                if seen == 0 {
                    format!(
                        "{}里没有「{text}」：照 word_read 读出的字原样抄（不带 ** 这类格式标记）",
                        info.label
                    )
                } else {
                    format!("{}里「{text}」只有 {seen} 处", info.label)
                },
            )
        })
    };
    // 引用 run 的属性等位置都定好了再填（样式没有要补，只补真用到的）
    let xml = format!(
        r#"<{w}:r>{RPR_SLOT}<{w}:{} {w}:id="{id}"/></{w}:r>"#,
        kind.reference(),
        w = cx.w
    );
    let (pieces, where_) = match (o.after.as_deref(), o.before.as_deref()) {
        (Some(t), _) => {
            let at = spot(t)? + t.chars().count();
            (
                a.put_at(cx.src, cx.w, at, Side::After, &xml).map_err(na)?,
                format!("「{}」后面", outline::snippet(t, 12)),
            )
        }
        (None, Some(t)) => {
            let at = spot(t)?;
            (
                a.put_at(cx.src, cx.w, at, Side::Before, &xml).map_err(na)?,
                format!("「{}」前面", outline::snippet(t, 12)),
            )
        }
        (None, None) => {
            if a.broken {
                return Err(na(format!(
                    "{}在一个跨段的域里，不能在里面放东西",
                    info.label
                )));
            }
            let pieces = match p.last_child() {
                Some(c) => {
                    let pos = c.range().end;
                    vec![Piece::plain((pos, pos), xml.clone())]
                }
                None => a.put_at(cx.src, cx.w, 0, Side::After, &xml).map_err(na)?,
            };
            (pieces, "末尾".to_string())
        }
    };
    let ref_style = styles.id(Role::Ref(kind));
    let rpr = ref_rpr(cx.w, ref_style.as_deref());
    let pieces: Vec<Piece> = pieces
        .into_iter()
        .map(|mut p| {
            p.text = p.text.replace(RPR_SLOT, &rpr);
            p
        })
        .collect();
    // 脚注本身
    let pw = cx.parts[&kind]
        .1
        .map_or("w", |(_, tree)| w_prefix(tree.root_element()));
    let t = match tpl.get(&kind) {
        Some(t) => t.clone(),
        None => {
            let text_style = styles.id(Role::Text(kind));
            let t = Template::plain(pw, kind, text_style.as_deref(), ref_style.as_deref());
            tpl.insert(kind, t.clone());
            t
        }
    };
    let (inner, want) = t.body(pw, o.text.as_deref().unwrap_or(""));
    let note = format!(
        r#"<{pw}:{tag} {pw}:id="{id}">{inner}</{pw}:{tag}>"#,
        tag = kind.tag()
    );
    let label = if where_ == "末尾" {
        format!("{}末尾", info.label)
    } else {
        format!("{}{where_}", info.label)
    };
    Ok(Planned {
        op: k,
        what: OpKind::Add,
        kind,
        main: pieces,
        part: Vec::new(),
        added: Some((id, note)),
        para_text: None,
        id: id.to_string(),
        want: Some(want),
        old_no: None,
        label,
        warnings: Vec::new(),
    })
}

fn plan_edit(
    cx: &Cx,
    k: usize,
    o: &NoteOp,
    kind: NoteKind,
) -> std::result::Result<Planned, Reject> {
    let n = o.note.unwrap_or(0);
    let (id, node) = cx.pick(kind, n, o.was.as_deref())?;
    let na = |why: String| ("not_editable", why);
    let (src, _) = cx.parts[&kind].1.expect("pick 找到了就有部件");
    if revised(node) {
        return Err(na(format!(
            "{} {n} 里有修订，请先用 word_revise 接受或拒绝修订",
            kind.name()
        )));
    }
    if let Some(what) = blocker(node) {
        return Err(na(format!(
            "{} {n} 里有{what}，整条换字会把它丢掉；只改几个字用 word_edit",
            kind.name()
        )));
    }
    let mark = cx.spots[&kind]
        .iter()
        .find(|s| s.id == id && s.custom)
        .map(|s| s.mark_text());
    let pw = w_prefix(node.document().root_element());
    let t = Template::of(src, pw, node, kind, mark.as_deref()).ok_or_else(|| {
        na(format!(
            "{} {n} 的第一段找不到{}标记，写法少见，请用户在 Word 里改",
            kind.name(),
            if mark.is_some() {
                "自定义"
            } else {
                "脚注"
            }
        ))
    })?;
    let (inner, want) = t.body(pw, o.text.as_deref().unwrap_or(""));
    let r = node.range();
    let head_end = patch::start_tag_end(src, node);
    let head = &src[r.start..head_end];
    let xml = if let Some(open) = head.strip_suffix("/>") {
        let q = qname(src, node);
        format!("{}>{inner}</{q}>", open.trim_end())
    } else {
        format!("{head}{inner}</{}>", qname(src, node))
    };
    Ok(Planned {
        op: k,
        what: OpKind::Edit,
        kind,
        main: Vec::new(),
        part: vec![Piece::plain((r.start, r.end), xml)],
        added: None,
        para_text: None,
        id,
        want: Some(want),
        old_no: Some(n),
        label: format!("{} {n}", kind.name()),
        warnings: Vec::new(),
    })
}

fn plan_delete(
    cx: &Cx,
    k: usize,
    o: &NoteOp,
    kind: NoteKind,
) -> std::result::Result<Planned, Reject> {
    let n = o.note.unwrap_or(0);
    let (id, node) = cx.pick(kind, n, o.was.as_deref())?;
    let na = |why: String| ("not_editable", why);
    if let Some(what) = delete_blocker(node) {
        return Err(na(format!("{} {n} 里有{what}", kind.name())));
    }
    let spots: Vec<&RefSpot> = cx.spots[&kind].iter().filter(|s| s.id == id).collect();
    if spots.len() != 1 {
        return Err(na(format!(
            "{} {n} 在正文里引用了 {} 次，请用户在 Word 里删",
            kind.name(),
            spots.len()
        )));
    }
    let s = spots[0];
    if s.in_box {
        return Err(na(format!(
            "{} {n} 的引用在文本框里，请用户在 Word 里删",
            kind.name()
        )));
    }
    if s.in_rev {
        return Err(na(format!(
            "{} {n} 的引用在修订里，请先用 word_revise 接受或拒绝修订",
            kind.name()
        )));
    }
    let Some(p) = s.node.ancestors().find(|a| is_w(a, "p")) else {
        return Err(na(format!("{} {n} 的引用不在段落里", kind.name())));
    };
    let Some(&pi) = cx.para_of.get(&p.range().start) else {
        return Err(na(format!("{} {n} 的引用不在正文的段里", kind.name())));
    };
    if revised(p) {
        return Err(na(format!(
            "{} {n} 的引用所在的第 {} 段有修订，请先用 word_revise 接受或拒绝修订",
            kind.name(),
            pi + 1
        )));
    }
    let run = s.node.parent().filter(|r| is_w(r, "r"));
    let Some(run) = run else {
        return Err(na(format!(
            "{} {n} 的引用写法少见（不在 run 里），请用户在 Word 里删",
            kind.name()
        )));
    };
    // 引用 run 里只有属性、引用（和自定义标记的字）：整个 run 去掉；不然只去掉引用
    let pure = run.children().filter(|c| c.is_element()).all(|c| {
        c.id() == s.node.id()
            || is_w(&c, "rPr")
            || is_w(&c, "lastRenderedPageBreak")
            || (s.custom && is_w(&c, "t") && c.range().start > s.node.range().start)
    });
    let (range, para_text) = if pure {
        let rr = run.range();
        let text = if s.custom {
            let a = Analyzed::of(cx.src, p);
            let keep: String = a
                .slots
                .iter()
                .zip(&a.plain)
                .filter(|(slot, _)| {
                    let r = match slot {
                        patch::Slot::Text(nd, _) => a.nodes[*nd].run,
                        patch::Slot::Fixed { run, .. } => *run,
                    };
                    a.runs.get(r).is_none_or(|x| x.range != (rr.start, rr.end))
                })
                .map(|(_, c)| *c)
                .collect();
            Some((pi + 1, keep))
        } else {
            None
        };
        ((rr.start, rr.end), text)
    } else if s.custom {
        return Err(na(format!(
            "{} {n} 是自定义标记，引用的 run 写法少见，请用户在 Word 里删",
            kind.name()
        )));
    } else {
        let r = s.node.range();
        ((r.start, r.end), None)
    };
    let nr = node.range();
    let mut warnings = Vec::new();
    for b in cx.noteref_marks(s.node) {
        warnings.push(format!(
            "{} {n} 被交叉引用（NOTEREF，书签「{b}」）指着：删了以后那处会显示「错误！未找到引用源」，请用 word_edit 或在 Word 里改掉那处引用",
            kind.name()
        ));
    }
    Ok(Planned {
        op: k,
        what: OpKind::Delete,
        kind,
        main: vec![Piece::plain(range, String::new())],
        part: vec![Piece::plain((nr.start, nr.end), String::new())],
        added: None,
        para_text,
        id,
        want: None,
        old_no: Some(n),
        label: format!("{} {n}", kind.name()),
        warnings,
    })
}

/// 一处替换在部件里让各种元素的个数、id、域、公式变了多少（照 `verify::story_of` 数，片段包上部件的根元素和所在处的
/// 命名空间），记进 `ex`。片段要是完整的元素
fn tally(
    ex: &mut Expect,
    part: &str,
    src: &str,
    tree: &Tree,
    range: (usize, usize),
    new: &str,
) -> Result<()> {
    let root = tree.root_element();
    let open = {
        let end = patch::start_tag_end(src, root);
        src[root.range().start..end]
            .trim_end_matches('>')
            .trim_end_matches('/')
            .to_string()
    };
    let close = format!("</{}>", qname(src, root));
    let deepest = tree
        .descendants()
        .rfind(|n| n.is_element() && n.range().start <= range.0 && range.0 < n.range().end)
        .unwrap_or(root);
    let mut head = open;
    for ns in deepest.namespaces() {
        if ns.name() == Some("xml") || root.namespaces().any(|r| r.name() == ns.name()) {
            continue;
        }
        match ns.name() {
            Some(p) => {
                let _ = write!(head, r#" xmlns:{p}="{}""#, escape_attr(ns.uri()));
            }
            None => {
                let _ = write!(head, r#" xmlns="{}""#, escape_attr(ns.uri()));
            }
        }
    }
    head.push('>');
    let story = |inner: &str| verify::story_of(&format!("{head}{inner}{close}"));
    let (a, b) = (story(new)?, story(&src[range.0..range.1])?);
    let keys: BTreeSet<&String> = a.counts.keys().chain(b.counts.keys()).collect();
    for key in keys {
        let d = *a.counts.get(key).unwrap_or(&0) as i64 - *b.counts.get(key).unwrap_or(&0) as i64;
        if d != 0 {
            ex.count(part, key, d);
        }
    }
    for key in a.ids.keys().chain(b.ids.keys()) {
        ex.ids.insert(key.clone());
    }
    ex.fields |= !a.field_codes.is_empty() || !b.field_codes.is_empty();
    ex.math |= !a.math.is_empty() || !b.math.is_empty();
    Ok(())
}

/// `settings.xml` 的 `footnotePr` 里补上 id -1、0 两条（Word 新建脚注部件时就这样写）；交回（位置，要插的字）
fn settings_piece(src: &str, tree: &Tree, kind: NoteKind) -> Option<((usize, usize), String)> {
    let root = tree.root_element();
    let w = w_prefix(root);
    let refs = |have: &[String]| -> String {
        ["-1", "0"]
            .iter()
            .filter(|id| !have.iter().any(|h| h == *id))
            .map(|id| format!(r#"<{w}:{} {w}:id="{id}"/>"#, kind.tag()))
            .collect()
    };
    if let Some(pr) = root.children().find(|c| is_w(c, kind.pr())) {
        let have: Vec<String> = pr
            .children()
            .filter(|c| is_w(c, kind.tag()))
            .filter_map(|c| wattr(c, "id").map(str::to_string))
            .collect();
        let add = refs(&have);
        if add.is_empty() {
            return None;
        }
        let r = pr.range();
        let s = &src[r.clone()];
        if let Some(open) = s.strip_suffix("/>") {
            let q = qname(src, pr);
            return Some(((r.start, r.end), format!("{}>{add}</{q}>", open.trim_end())));
        }
        let at = r.start + s.rfind("</").unwrap_or(s.len());
        return Some(((at, at), add));
    }
    // 没有：照 CT_Settings 的先后，放在它后面那些元素的前面
    const AFTER: &[&str] = &[
        "endnotePr",
        "compat",
        "docVars",
        "rsids",
        "attachedSchema",
        "themeFontLang",
        "clrSchemeMapping",
        "doNotIncludeSubdocsInStats",
        "doNotAutoCompressPictures",
        "forceUpgrade",
        "captions",
        "readModeInkLockDown",
        "smartTagType",
        "schemaLibrary",
        "shapeDefaults",
        "doNotEmbedSmartTags",
        "decimalSymbol",
        "listSeparator",
    ];
    let skip = if kind == NoteKind::Endnote { 1 } else { 0 };
    let at = root
        .children()
        .filter(|c| c.is_element())
        .find(|c| {
            c.tag_name().namespace() != Some(NS_W) || AFTER[skip..].contains(&c.tag_name().name())
        })
        .map(|c| c.range().start)
        .unwrap_or_else(|| {
            let r = root.range();
            r.start + src[r.clone()].rfind("</").unwrap_or(r.end - r.start)
        });
    Some((
        (at, at),
        format!("<{w}:{pr}>{}</{w}:{pr}>", refs(&[]), pr = kind.pr()),
    ))
}

/// 新建的脚注部件（Word 默认的样子：id -1 分隔线、id 0 接续分隔线）
fn new_part_xml(kind: NoteKind, notes: &str) -> String {
    let (k, tag) = (kind.tag(), kind.plural());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>{}<w:{tag} xmlns:w="{NS_W}" xmlns:r="{}"><w:{k} w:type="separator" w:id="-1"><w:p><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:separator/></w:r></w:p></w:{k}><w:{k} w:type="continuationSeparator" w:id="0"><w:p><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:continuationSeparator/></w:r></w:p></w:{k}>{notes}</w:{tag}>"#,
        "\r\n",
        crate::NS_R
    )
}

/// 改脚注、尾注（`word_note`）：`ops` 都按 `doc`（改之前）定位。一处都没做成时 `bytes` 是空的，原因在 `rejected`；
/// 同一条脚注上两处改动、两处改到同一块字节报 `BadRange`；核对不过报 `VerifyFailed`
pub fn apply(doc: &Document, ops: &[NoteOp], cancel: &Cancel) -> Result<NoteApplied> {
    check(ops).map_err(Error::BadArgs)?;
    let reading = patch::read_all(doc)?;
    let pkg = doc.package();
    let main = doc.main_part().to_string();
    let src = pkg.get_str(&main)?;
    let tree = outline::parse(&src).map_err(|e| e.in_part(&main))?;
    let ps = patch::body_paras(&tree);
    if ps.len() < reading.paras.len() {
        return Err(Error::BadDoc("正文的段落数不上，没法定位".into()));
    }
    let rels = patch::Rels::of(doc, &main);
    let foot = NotesPart::load(doc, &rels, NoteKind::Footnote);
    let end = NotesPart::load(doc, &rels, NoteKind::Endnote);
    let foot_tree = match &foot.src {
        Some(s) => Some(outline::parse(s).map_err(|e| e.in_part(&foot.name))?),
        None => None,
    };
    let end_tree = match &end.src {
        Some(s) => Some(outline::parse(s).map_err(|e| e.in_part(&end.name))?),
        None => None,
    };
    let mut parts = BTreeMap::new();
    parts.insert(
        NoteKind::Footnote,
        (&foot, foot.src.as_deref().zip(foot_tree.as_ref())),
    );
    parts.insert(
        NoteKind::Endnote,
        (&end, end.src.as_deref().zip(end_tree.as_ref())),
    );
    let mut spots = BTreeMap::new();
    let mut orders = BTreeMap::new();
    for kind in NoteKind::BOTH {
        let s = ref_spots(&tree, kind);
        orders.insert(kind, order(&s));
        spots.insert(kind, s);
    }
    // NOTEREF 指的书签、正文的书签
    let mut noterefs = BTreeSet::new();
    let re = regex::Regex::new(r#"(?i)\bNOTEREF\s+"?([^\s"\\]+)"#).expect("正则写对了");
    let mut codes: Vec<String> = Vec::new();
    for part in std::iter::once(main.as_str()).chain(
        [&foot, &end]
            .iter()
            .filter(|p| p.src.is_some())
            .map(|p| p.name.as_str()),
    ) {
        if let Ok(x) = pkg.get_str(part)
            && let Ok(story) = verify::story_of(&x)
        {
            codes.extend(story.field_codes);
        }
    }
    for c in &codes {
        for m in re.captures_iter(c) {
            noterefs.insert(m[1].to_lowercase());
        }
    }
    let mut starts: BTreeMap<&str, (String, usize)> = BTreeMap::new();
    let mut bookmarks = Vec::new();
    for n in tree.descendants() {
        if is_w(&n, "bookmarkStart") {
            starts.insert(
                wattr(n, "id").unwrap_or(""),
                (
                    wattr(n, "name").unwrap_or("").to_lowercase(),
                    n.range().start,
                ),
            );
        } else if is_w(&n, "bookmarkEnd")
            && let Some((name, s)) = starts.remove(wattr(n, "id").unwrap_or(""))
        {
            bookmarks.push((name, s, n.range().end));
        }
    }
    let cx = Cx {
        doc,
        reading: &reading,
        src: &src,
        main: &main,
        w: w_prefix(tree.root_element()),
        para_of: ps
            .iter()
            .enumerate()
            .map(|(i, p)| (p.range().start, i))
            .collect(),
        ps,
        spots,
        orders,
        parts,
        noterefs,
        bookmarks,
    };

    // 同一条脚注一次只做一种改动
    let mut touched: BTreeMap<(NoteKind, usize), usize> = BTreeMap::new();
    for (k, o) in ops.iter().enumerate() {
        if let (Some(n), Some(OpKind::Edit | OpKind::Delete)) = (o.note, o.op) {
            let kind = o.kind.unwrap_or_default();
            if let Some(first) = touched.insert((kind, n), k) {
                return Err(Error::BadRange(format!(
                    "第 {} 处和第 {} 处都在改{} {n}：同一条一次只做一种改动",
                    first + 1,
                    k + 1,
                    kind.name()
                )));
            }
        }
    }

    let mut styles = Styles::load(doc, &rels)?;
    // 新脚注照着写的样子：部件里第一条能当样子的
    let mut tpl: BTreeMap<NoteKind, Template> = BTreeMap::new();
    let mut next_id: BTreeMap<NoteKind, i64> = BTreeMap::new();
    for kind in NoteKind::BOTH {
        let mut max = 0;
        if let (_, Some((psrc, ptree))) = cx.parts[&kind] {
            for n in ptree
                .root_element()
                .children()
                .filter(|n| is_w(n, kind.tag()))
            {
                if let Some(v) = wattr(n, "id").and_then(|v| v.trim().parse::<i64>().ok()) {
                    max = max.max(v);
                }
            }
            let custom: BTreeSet<&str> = cx.spots[&kind]
                .iter()
                .filter(|s| s.custom)
                .map(|s| s.id)
                .collect();
            if let Some(t) = notes_in(ptree, kind)
                .into_iter()
                .filter(|n| !custom.contains(wattr(*n, "id").unwrap_or("")) && !revised(*n))
                .find_map(|n| Template::of(psrc, w_prefix(ptree.root_element()), n, kind, None))
            {
                tpl.insert(kind, t);
            }
        }
        // 正文里的引用 id 也避开（部件里没有的孤儿引用）
        for s in &cx.spots[&kind] {
            if let Ok(v) = s.id.trim().parse::<i64>() {
                max = max.max(v);
            }
        }
        next_id.insert(kind, max.max(0) + 1);
    }

    let mut rejected: Vec<Refused> = Vec::new();
    let mut plans: Vec<Planned> = Vec::new();
    for (k, o) in ops.iter().enumerate() {
        cancel.check()?;
        let what = o.op.unwrap_or(OpKind::Delete);
        let kind = o.kind.unwrap_or_default();
        let r = match what {
            OpKind::Add => {
                let id = next_id[&kind];
                let r = plan_add(&cx, k, o, kind, id, &mut styles, &mut tpl);
                if r.is_ok() {
                    *next_id.get_mut(&kind).expect("两种都有") += 1;
                }
                r
            }
            OpKind::Edit => plan_edit(&cx, k, o, kind),
            OpKind::Delete => plan_delete(&cx, k, o, kind),
        };
        match r {
            Ok(p) => plans.push(p),
            Err((kk, why)) => rejected.push(Refused {
                op: k,
                what: what.name(),
                kind: kk,
                why,
            }),
        }
    }
    if plans.is_empty() {
        return Ok(NoteApplied {
            bytes: Vec::new(),
            changed: Vec::new(),
            rejected,
            warnings: Vec::new(),
            parts: Vec::new(),
            totals: Totals::default(),
        });
    }
    write(&cx, plans, rejected, &styles, cancel)
}

fn write(
    cx: &Cx,
    plans: Vec<Planned>,
    rejected: Vec<Refused>,
    styles: &Styles,
    cancel: &Cancel,
) -> Result<NoteApplied> {
    let pkg = cx.doc.package();
    let mut out = pkg.clone();
    let mut ex = Expect::default();
    let mut batch = Batch::default();
    let mut new_parts: BTreeMap<NoteKind, String> = BTreeMap::new();
    for p in &plans {
        batch.extend(cx.main, p.op, p.main.clone());
        let (np, has) = cx.parts[&p.kind];
        if let Some((psrc, ptree)) = has {
            batch.extend(&np.name, p.op, p.part.clone());
            if let Some((_, xml)) = &p.added {
                let root = ptree.root_element();
                let r = root.range();
                let at = r.start + psrc[r.clone()].rfind("</").unwrap_or(r.end - r.start);
                batch.push(&np.name, p.op, (at, at), xml.clone());
            }
        } else if let Some((_, xml)) = &p.added {
            new_parts.entry(p.kind).or_default().push_str(xml);
        }
    }
    // 样式、设置
    let mut extra: Vec<(String, (usize, usize), String)> = Vec::new();
    if let Some(sp) = styles.part.as_deref()
        && !styles.needed.iter().all(|r| styles.found.contains_key(r))
    {
        let x = pkg.get_str(sp)?;
        let t = verify::parse(&x).map_err(|e| e.in_part(sp))?;
        let root = t.root_element();
        let defs = styles.definitions(w_prefix(root));
        if !defs.is_empty() {
            let r = root.range();
            let at = r.start + x[r.clone()].rfind("</").unwrap_or(r.end - r.start);
            extra.push((sp.to_string(), (at, at), defs));
        }
    }
    let rels = patch::Rels::of(cx.doc, cx.main);
    if !new_parts.is_empty()
        && let Some(sp) = rels.by_type("settings")
        && let Ok(x) = pkg.get_str(sp)
    {
        let t = verify::parse(&x).map_err(|e| e.in_part(sp))?;
        // 两种都要补的，插在同一处时脚注在前
        for kind in new_parts.keys() {
            if let Some((range, text)) = settings_piece(&x, &t, *kind) {
                extra.push((sp.to_string(), range, text));
            }
        }
    }
    for (k, (part, range, text)) in extra.iter().enumerate() {
        batch.push(part, usize::MAX - k, *range, text.clone());
    }
    if let Some((a, b)) = batch.clash() {
        let name = |i: usize| {
            if i >= usize::MAX - extra.len() {
                "补样式、设置".to_string()
            } else {
                format!("第 {} 处", i + 1)
            }
        };
        return Err(Error::BadRange(format!(
            "{}和{}改到了同一处（同一段的同一个位置、同一条脚注）：分两次改",
            name(a),
            name(b)
        )));
    }
    cancel.check()?;
    let sources = batch.parts();
    for (part, xml) in batch.write(&out)? {
        out.set(&part, xml.into_bytes());
    }
    for (kind, notes) in &new_parts {
        let np = cx.parts[kind].0;
        let xml = new_part_xml(*kind, notes);
        patch::add_part(&mut out, &np.name, xml.into_bytes(), &kind.content_type())?;
        patch::add_rel(
            &mut out,
            cx.main,
            &kind.rel_type(),
            &patch::relative_target(cx.main, &np.name),
            false,
        )?;
    }
    let mut warnings = finish(&mut out, cx, &plans)?;
    #[cfg(test)]
    if let Some(f) = TAMPER.with(std::cell::Cell::get) {
        f(&mut out);
    }
    let bytes = out.write()?;

    // ---------- 核对 ----------
    let mut may: BTreeSet<String> = sources.iter().cloned().collect();
    if !new_parts.is_empty() {
        may.insert(patch::rels_path(cx.main));
        may.insert(patch::CONTENT_TYPES.to_string());
    }
    for name in &may {
        if pkg.get(name).is_some() {
            ex.part(name);
        } else if out.get(name).is_some() {
            ex.new_parts.insert(name.clone());
        }
    }
    for kind in new_parts.keys() {
        let name = &cx.parts[kind].0.name;
        ex.new_parts.insert(name.clone());
        ex.free_text.insert(name.clone());
        let story = verify::story_of(&out.get_str(name)?)?;
        for (key, v) in &story.counts {
            ex.count(name, key, *v as i64);
        }
        for key in story.ids.keys() {
            ex.ids.insert(key.clone());
        }
    }
    // 个数：正文的引用（引用 run 切开时片段不完整，自己数），别的部件照片段数
    for p in &plans {
        let (reference, _) = p.kind.counted();
        let by = match p.what {
            OpKind::Add => 1,
            OpKind::Delete => -1,
            OpKind::Edit => 0,
        };
        if by != 0 {
            ex.count(cx.main, reference, by);
            ex.ids.insert(p.kind.reference().to_string());
        }
        if let Some((pi, text)) = &p.para_text {
            ex.text.insert(*pi, Some(text.clone()));
        }
        let (np, has) = cx.parts[&p.kind];
        if let Some((psrc, ptree)) = has {
            ex.free_text.insert(np.name.clone());
            for piece in &p.part {
                tally(&mut ex, &np.name, psrc, ptree, piece.range, &piece.text)?;
            }
            if let Some((_, xml)) = &p.added {
                let r = ptree.root_element().range();
                let at = r.start + psrc[r.clone()].rfind("</").unwrap_or(r.end - r.start);
                tally(&mut ex, &np.name, psrc, ptree, (at, at), xml)?;
            }
        }
    }
    for (part, range, text) in &extra {
        let x = pkg.get_str(part)?;
        let t = verify::parse(&x).map_err(|e| e.in_part(part))?;
        tally(&mut ex, part, &x, &t, *range, text)?;
    }
    patch::verify_change(cx.doc, cx.reading, &bytes, &ex).map_err(Error::VerifyFailed)?;
    let wants: Vec<check::Want> = plans
        .iter()
        .map(|p| check::Want {
            kind: p.kind,
            id: p.id.clone(),
            what: p.what,
            text: p.want.clone(),
        })
        .collect();
    let parts_of: BTreeMap<NoteKind, String> = NoteKind::BOTH
        .iter()
        .map(|k| (*k, cx.parts[k].0.name.clone()))
        .collect();
    let allowed: BTreeSet<String> = ex.parts.iter().chain(&ex.new_parts).cloned().collect();
    check::verify(cx.doc, &bytes, &parts_of, &wants, &allowed).map_err(Error::VerifyFailed)?;

    // ---------- 结果 ----------
    let new = Document::open(&bytes)?;
    let after = numbers(new.package(), new.main_part(), &parts_of)?;
    let before = numbers(pkg, cx.main, &parts_of)?;
    let mut changed = Vec::new();
    for p in &plans {
        let (n, shown) = match p.what {
            OpKind::Delete => (
                p.old_no.unwrap_or(0),
                before.of(p.kind).shown(&p.id).map(str::to_string),
            ),
            _ => (
                after.of(p.kind).no(&p.id).unwrap_or(0),
                after.of(p.kind).shown(&p.id).map(str::to_string),
            ),
        };
        let name = p.kind.name();
        let shown_note = match &shown {
            Some(s) if s != &n.to_string() => format!("（显示「{s}」）"),
            _ => String::new(),
        };
        let label = match p.what {
            OpKind::Add => format!("在{}加了{name} {n}{shown_note}", p.label),
            OpKind::Edit => match p.old_no {
                Some(o) if o != n => format!("{name} {o}（新文件里是{name} {n}）换了字"),
                _ => format!("{name} {n}{shown_note}换了字"),
            },
            OpKind::Delete => format!("删了{name} {n}{shown_note}"),
        };
        changed.push(NoteDone {
            op: p.op,
            what: p.what.name(),
            kind: p.kind.tag(),
            note: n,
            shown,
            label,
        });
        for w in &p.warnings {
            if !warnings.contains(w) {
                warnings.push(w.clone());
            }
        }
    }
    // 插在中间、删了中间的：后面的显示号 Word 自己顺延
    for kind in NoteKind::BOTH {
        let ours: Vec<&Planned> = plans.iter().filter(|p| p.kind == kind).collect();
        let added: BTreeSet<&str> = ours
            .iter()
            .filter(|p| p.what == OpKind::Add)
            .map(|p| p.id.as_str())
            .collect();
        let deleted: BTreeSet<&str> = ours
            .iter()
            .filter(|p| p.what == OpKind::Delete)
            .map(|p| p.id.as_str())
            .collect();
        let auto_after = after.of(kind).auto();
        let first_new = auto_after.iter().position(|id| added.contains(id.as_str()));
        let behind_new = first_new.map_or(0, |i| {
            auto_after[i..]
                .iter()
                .filter(|id| !added.contains(id.as_str()))
                .count()
        });
        let auto_before = before.of(kind).auto();
        let first_gone = auto_before
            .iter()
            .position(|id| deleted.contains(id.as_str()));
        let behind_gone = first_gone.map_or(0, |i| {
            auto_before[i..]
                .iter()
                .filter(|id| !deleted.contains(id.as_str()))
                .count()
        });
        let name = kind.name();
        if behind_new > 0 {
            warnings.push(format!(
                "新{name}插在中间：后面 {behind_new} 条{name}的显示号 Word 会自动往后顺延，不用改"
            ));
        }
        if behind_gone > 0 {
            warnings.push(format!(
                "删了中间的{name}：后面 {behind_gone} 条{name}的显示号 Word 会自动往前补，不用改"
            ));
        }
        if !ours.is_empty() && ours.iter().any(|p| p.what != OpKind::Edit) {
            warnings.push(format!(
                "{name}编号（word_read 的「{name} N」）变了，接着改之前重新读一遍"
            ));
        }
    }
    let mut parts: Vec<String> = may
        .into_iter()
        .filter(|n| pkg.get(n) != out.get(n))
        .chain(new_parts.keys().map(|k| cx.parts[k].0.name.clone()))
        .collect();
    parts.sort();
    parts.dedup();
    let totals = Totals {
        footnotes: after.foot.count,
        endnotes: after.end.count,
    };
    changed.sort_by_key(|c| c.op);
    Ok(NoteApplied {
        bytes,
        changed,
        rejected,
        warnings,
        parts,
        totals,
    })
}

/// 收尾（写出、核对之前）：脚注号变了以后，指着脚注的 NOTEREF 显示的号也该跟着变。
///
/// **接 `fields::refresh` 的地方**：主会话合并后在这里调它，把 `out` 里 NOTEREF（和别的要重算的域）的显示结果按新的
/// 脚注号重算。接上以后要同时改两处：一是去掉下面「请在 Word 里更新域」的提醒；二是 `write` 里的核对——重算会改动
/// NOTEREF 所在段的字，`patch::verify_change` 会把它当成「正文的字变了」，要把那几段记进 `ex.text`（读回重算后的字）、
/// 把 `document.xml` 以外被改到的部件记进 `ex.parts` / `ex.free_text`，`check::verify` 的正文逐段比对也要跳过域结果。
/// 现在只交回提醒：文档里有指着脚注、尾注的 NOTEREF，又加删了脚注（号变了）时提醒在 Word 里更新域。
fn finish(_out: &mut Package, cx: &Cx, plans: &[Planned]) -> Result<Vec<String>> {
    let mut warnings = Vec::new();
    let moved = plans.iter().any(|p| p.what != OpKind::Edit);
    if moved && !cx.noterefs.is_empty() {
        warnings.push(
            "文档里有交叉引用（NOTEREF，「见脚注 N」这类）：脚注号变了，那几处显示的号要在 Word 里全选按 F9 更新域"
                .to_string(),
        );
    }
    Ok(warnings)
}

#[cfg(test)]
thread_local! {
    static TAMPER: std::cell::Cell<Option<fn(&mut Package)>> = const { std::cell::Cell::new(None) };
}

#[cfg(all(test, feature = "samples"))]
mod tests {
    use super::*;
    use crate::samples;

    fn doc(pkg: Package) -> Document {
        Document::open(&pkg.write().unwrap()).unwrap()
    }

    fn ops(v: serde_json::Value) -> Vec<NoteOp> {
        serde_json::from_value(v).unwrap()
    }

    /// 写出的文件被 `f` 改坏：核对要拦下
    fn tampered(pkg: Package, v: serde_json::Value, f: fn(&mut Package)) -> String {
        let d = doc(pkg);
        let o = ops(v);
        assert!(apply(&d, &o, &Cancel::new()).is_ok(), "没改坏时要过");
        TAMPER.with(|t| t.set(Some(f)));
        let r = apply(&d, &o, &Cancel::new());
        TAMPER.with(|t| t.set(None));
        match r {
            Err(Error::VerifyFailed(why)) => why,
            other => panic!("改坏了还过了：{other:?}"),
        }
    }

    fn replace(pkg: &mut Package, part: &str, from: &str, to: &str) {
        let x = pkg.get_str(part).unwrap();
        assert!(x.contains(from), "{part} 里没有「{from}」");
        pkg.set(part, x.replacen(from, to, 1).into_bytes());
    }

    #[test]
    fn verify_catches_a_note_with_wrong_text() {
        let why = tampered(
            samples::build_notes(),
            serde_json::json!([{"op": "add", "para": 5, "starts_with": "第四段", "text": "新加的脚注"}]),
            |p| replace(p, "word/footnotes.xml", "新加的脚注", "新加的脚"),
        );
        assert!(why.contains("脚注"), "{why}");
    }

    #[test]
    fn verify_catches_a_missing_reference() {
        let why = tampered(
            samples::build_notes(),
            serde_json::json!([{"op": "add", "para": 5, "starts_with": "第四段", "text": "新加的脚注"}]),
            |p| {
                replace(
                    p,
                    "word/document.xml",
                    r#"<w:footnoteReference w:id="5"/>"#,
                    "",
                )
            },
        );
        assert!(!why.is_empty());
    }

    #[test]
    fn verify_catches_a_note_left_behind() {
        let why = tampered(
            samples::build_notes(),
            serde_json::json!([{"op": "delete", "note": 1}]),
            |p| {
                let x = p.get_str("word/footnotes.xml").unwrap();
                let tail = r#"<w:footnote w:id="9"><w:p><w:r><w:t>多出来的</w:t></w:r></w:p></w:footnote></w:footnotes>"#;
                p.set(
                    "word/footnotes.xml",
                    x.replace("</w:footnotes>", tail).into_bytes(),
                );
            },
        );
        assert!(!why.is_empty());
    }

    #[test]
    fn verify_catches_body_text_changed() {
        let why = tampered(
            samples::build_notes_none(),
            serde_json::json!([{"op": "add", "para": 2, "starts_with": "这是", "after": "加粗", "text": "脚注"}]),
            |p| replace(p, "word/document.xml", "第二段。", "第二段！"),
        );
        assert!(why.contains("第 3 段") || why.contains("正文"), "{why}");
    }

    #[test]
    fn verify_catches_an_unreferenced_note_edit() {
        let why = tampered(
            samples::build_notes(),
            serde_json::json!([{"op": "edit", "note": 1, "text": "改过的"}]),
            |p| replace(p, "word/footnotes.xml", "表格里的脚注", "表格里的脚注改"),
        );
        assert!(!why.is_empty());
    }
}
