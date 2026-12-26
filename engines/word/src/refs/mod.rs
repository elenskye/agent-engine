//! 题注、书签、交叉引用、超链接（`word_ref`，`docs/decisions.md`「脚注和域」）。
//!
//! - **题注**：给已有的表格（「表格 N」）、图片（「图片 N」）补一段题注（`caption::build`，照文档已有的写法；`SEQ` 域的
//!   插完重算后面的号），删一段题注。
//! - **书签**：包住段里几个字（不写包整段），删书签（只去掉标记，字不动）。
//! - **交叉引用**：指向题注（照 Word：在「标签+编号」或整段外包隐藏书签 `_Ref…`，已有就用它）、书签、脚注尾注，插 `REF`、
//!   `NOTEREF`、`PAGEREF` 域；结果先写好现在的，写完 `fields::after_edit` 重算全文，读回来是对的号。页码写「?」。
//!   同一批前面 add_caption 加的题注也能引用：书签包在要插的题注 XML 里（`Cx::wrap_new_captions`，想好全部各处以后补）。
//! - **超链接**：把段里几个字变成链接（网址、邮箱或文档里的书签），字套「超链接」字符样式（没有就补）；改目标、改字、
//!   去掉链接（字留着或连字删）。
//! - **核对**：`patch::verify_change`（说好的段以外每段一字不差、部件逐字节一样、书签域超链接的个数正好），重算以后再走
//!   `check.rs`（另一条读法 `walk.rs`）：去掉域以后每段一字不差，书签成对、不重，新引用指着在的书签、结果等于书签里的字
//!   或自己数的号，超链接的关系在、是外部的、目标对。
//!
//! 列出（`word_outline` 的「题注」「书签」「交叉引用」「超链接」四节）在 `list.rs`。

mod check;
mod list;
mod plan;
mod spread;
pub(crate) mod walk;

use std::collections::{BTreeMap, BTreeSet};

use engine_core::Cancel;
use serde::{Deserialize, Serialize};

use crate::document::Document;
use crate::edit::In;
use crate::patch::{self, Batch, Expect, Refused, Shift};
use crate::place::Place;
use crate::read::{Container, HeaderKind};
use crate::{Error, Result, outline};

pub(crate) use list::outline_sections;

/// 一次最多几处
pub const MAX_OPS: usize = 100;
/// 题注题目、链接的字最长几个字
pub const MAX_TEXT: usize = 500;

pub(crate) const REL_LINK: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink";

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OpKind {
    #[serde(rename = "add_caption")]
    Caption,
    DeleteCaption,
    #[serde(rename = "add_bookmark")]
    Bookmark,
    DeleteBookmark,
    #[serde(rename = "add_cross_ref")]
    CrossRef,
    #[serde(rename = "add_link")]
    Link,
    EditLink,
    DeleteLink,
}

impl OpKind {
    pub fn name(self) -> &'static str {
        match self {
            OpKind::Caption => "add_caption",
            OpKind::DeleteCaption => "delete_caption",
            OpKind::Bookmark => "add_bookmark",
            OpKind::DeleteBookmark => "delete_bookmark",
            OpKind::CrossRef => "add_cross_ref",
            OpKind::Link => "add_link",
            OpKind::EditLink => "edit_link",
            OpKind::DeleteLink => "delete_link",
        }
    }
}

/// 交叉引用显示什么
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Show {
    /// 「图 3」：题注的标签和编号；书签是里面的字；脚注是显示的号
    #[default]
    LabelNumber,
    /// 「3」：题注的编号；书签是所在段的自动编号；脚注是显示的号
    Number,
    /// 整段题注的字；书签是里面的字
    Text,
    /// 「上方」「下方」
    AboveBelow,
    /// 页码（`PAGEREF`，要排版才知道，先写「?」）
    Page,
}

impl Show {
    fn name(self) -> &'static str {
        match self {
            Show::LabelNumber => "标签和编号",
            Show::Number => "编号",
            Show::Text => "整段字",
            Show::AboveBelow => "上方下方",
            Show::Page => "页码",
        }
    }
}

/// 题注放在上面还是下面
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Position {
    Above,
    Below,
}

/// 题注：说法（「图 3」「表 2-1」）或所在段号
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum CaptionRef {
    Para(usize),
    Name(String),
}

/// 脚注：「脚注 2」「尾注 1」或号（脚注）
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum NoteRef {
    No(usize),
    Name(String),
}

/// 交叉引用指向哪（四选一）；`caption` 可以带 `in`、`note`、`id`、`section`、`kind` 说清在哪个容器（这时 `note` 是第几条
/// 脚注、尾注）
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    #[serde(default)]
    pub caption: Option<CaptionRef>,
    #[serde(default)]
    pub math: Option<usize>,
    #[serde(default)]
    pub bookmark: Option<String>,
    #[serde(default)]
    pub note: Option<NoteRef>,
    #[serde(default, rename = "in")]
    pub place: In,
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub section: Option<usize>,
    #[serde(default)]
    pub kind: Option<HeaderKind>,
}

impl Target {
    fn place(&self) -> Place {
        Place {
            place: self.place,
            note: match &self.note {
                Some(NoteRef::No(n)) => Some(*n),
                Some(NoteRef::Name(s)) => s.trim().parse().ok(),
                None => None,
            },
            id: self.id,
            section: self.section,
            kind: self.kind,
        }
    }

    /// 写了在哪个容器
    fn placed(&self) -> bool {
        self.place != In::Body || self.id.is_some() || self.section.is_some() || self.kind.is_some()
    }
}

/// 引用、链接指着别的容器里的书签
#[derive(Clone, Debug)]
pub(crate) struct Away {
    pub(crate) name: String,
    pub(crate) shown: Shown,
    /// 给人看的：指向什么
    pub(crate) target: String,
}

/// 引用先写上的字
#[derive(Clone, Debug)]
pub(crate) enum Shown {
    /// 书签里的字
    Text(String),
    /// 所在段的自动编号
    Number(String),
    /// 脚注、尾注的号
    Note(String),
}

/// `word_ref` 的一处改动
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RefOp {
    pub op: Option<OpKind>,
    /// 写 `para` 的几种：在哪个容器（`word_edit` 的那几个）；文本框里的段照所在容器的编号
    #[serde(default, rename = "in")]
    pub place: In,
    #[serde(default)]
    pub note: Option<usize>,
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub section: Option<usize>,
    #[serde(default)]
    pub kind: Option<HeaderKind>,
    /// caption：「表格 N」的 N
    #[serde(default)]
    pub table: Option<usize>,
    /// caption：「图片 N」的 N
    #[serde(default)]
    pub image: Option<usize>,
    /// caption：题目（编号后面的字）
    #[serde(default)]
    pub title: Option<String>,
    /// caption：标签（表、图、Table、Figure）；不写照文档
    #[serde(default)]
    pub label: Option<String>,
    /// caption：上方还是下方（表默认上方、图默认下方）
    #[serde(default)]
    pub position: Option<Position>,
    /// add_caption：题注的段落样式
    #[serde(default)]
    pub caption_style: Option<String>,
    /// 第几段（`word_read` 的段落编号）
    #[serde(default)]
    pub para: Option<usize>,
    #[serde(default)]
    pub starts_with: Option<String>,
    /// add_bookmark、add_link：段里原样的几个字
    #[serde(default)]
    pub quote: Option<String>,
    /// edit_link：链接换成的字
    #[serde(default)]
    pub text: Option<String>,
    /// `quote`、`after`、`before` 的第几处（默认 1）
    #[serde(default)]
    pub occurrence: Option<usize>,
    /// cross_ref：插在段里这几个字后面
    #[serde(default)]
    pub after: Option<String>,
    /// cross_ref：插在段里这几个字前面
    #[serde(default)]
    pub before: Option<String>,
    /// cross_ref：指向哪
    #[serde(default)]
    pub to: Option<Target>,
    /// cross_ref：显示什么
    #[serde(default)]
    pub show: Option<Show>,
    /// cross_ref：点了跳过去（`\h`，默认 true）
    #[serde(default)]
    pub hyperlink: Option<bool>,
    /// link、edit_link：网址（http、https、mailto）
    #[serde(default)]
    pub url: Option<String>,
    /// add_bookmark、delete_bookmark：书签名；add_link、edit_link：链到文档里的这个书签
    #[serde(default)]
    pub bookmark: Option<String>,
    /// link、edit_link：鼠标停上去的提示
    #[serde(default)]
    pub tooltip: Option<String>,
    /// edit_link、delete_link：「超链接 N」的 N
    #[serde(default)]
    pub link: Option<usize>,
    /// delete_link：字留着（默认 true）
    #[serde(default)]
    pub keep_text: Option<bool>,
    /// 指着别的容器里的书签（[`spread`] 找好的）
    #[serde(skip)]
    pub(crate) away: Option<Away>,
    /// add_caption：别的容器里的引用要的书签（显示什么、名字）
    #[serde(skip)]
    pub(crate) wraps: Vec<(Show, String)>,
    /// cross_ref：只在目标那边包书签
    #[serde(skip)]
    pub(crate) mark_only: bool,
}

/// 照做了的一处
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RefDone {
    /// 第几处改动（`ops` 里的下标，从 0 起）
    pub op: usize,
    pub what: &'static str,
    pub label: String,
    /// 新文件里的段落编号（加的题注、改的段）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub para: Option<usize>,
    /// 脚注、尾注、页眉页脚里的：`para` 是这个容器里的
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container: Option<Container>,
    /// 用的书签名（bookmark；交叉引用指着的）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 交叉引用现在显示的字；题注的编号
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shown: Option<String>,
    /// 交叉引用的域代码
    #[serde(skip)]
    pub(crate) code: Option<String>,
    /// 只包书签的：引用该显示的字
    #[serde(skip)]
    pub(crate) text: Option<String>,
}

impl RefDone {
    /// 说明后面补上写好、重算以后读回来的字
    fn finish(&mut self) {
        let Some(s) = &self.shown else { return };
        if self.what == OpKind::CrossRef.name() {
            self.label.push_str(&format!("，现在显示「{s}」"));
        } else if self.what == OpKind::Caption.name()
            && let Some(p) = self.para
        {
            self.label
                .push_str(&format!("「{}」（新的第 {p} 段）", outline::snippet(s, 40)));
        }
    }
}

/// `word_ref` 的结果
#[derive(Clone, Debug, Serialize)]
pub struct RefApplied {
    /// 新文件；一处都没做时是空的
    #[serde(skip)]
    pub bytes: Vec<u8>,
    pub changed: Vec<RefDone>,
    pub rejected: Vec<Refused>,
    pub warnings: Vec<String>,
    /// 改了、加了的部件
    pub parts: Vec<String>,
    /// 段落编号的变化（按改之前的编号）
    pub shifts: Vec<Shift>,
    /// 脚注、尾注、页眉页脚里的
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub container_shifts: Vec<crate::focus::ContainerShift>,
    /// 重算改了的域结果（`fields::refresh`）
    pub fields: Vec<crate::fields::Change>,
    /// 一批里的一步：全部做完要重算域
    #[serde(skip)]
    pub(crate) renumber: bool,
}

/// XML 写不进去的字（`xml::bad_char`），或制表、换行、回车
fn bad_char(s: &str) -> bool {
    crate::xml::bad_char(s).is_some() || s.contains(['\t', '\n', '\r'])
}

/// 网址合不合：http、https、mailto，没有空白和控制字符
pub(crate) fn url_ok(url: &str) -> std::result::Result<(), String> {
    let lower = url.trim().to_ascii_lowercase();
    if !(lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:"))
    {
        return Err(format!(
            "链接「{}」只能是 http、https 网址或 mailto 邮箱",
            outline::snippet(url, 40)
        ));
    }
    if url.trim().chars().any(char::is_whitespace) || bad_char(url) {
        return Err("链接里有空白或控制字符".into());
    }
    if url.len() > 2000 {
        return Err("链接太长（最多 2000 个字节）".into());
    }
    Ok(())
}

/// 参数自查（`bad_args`）：每处该写的写了、字不空不超长、书签名合规矩、网址合规矩
pub fn check(ops: &[RefOp]) -> std::result::Result<(), String> {
    if ops.is_empty() {
        return Err("ops 是空的：至少要一处改动".into());
    }
    if ops.len() > MAX_OPS {
        return Err(format!("一次最多改 {MAX_OPS} 处，这次 {} 处", ops.len()));
    }
    for (k, o) in ops.iter().enumerate() {
        let at = format!("第 {} 处", k + 1);
        let Some(kind) = o.op else {
            return Err(format!(
                "{at}没写 op（add_caption、delete_caption、add_bookmark、delete_bookmark、add_cross_ref、add_link、edit_link、delete_link）"
            ));
        };
        let need = |v: bool, what: &str| {
            if v {
                Ok(())
            } else {
                Err(format!("{at}（{}）要写 {what}", kind.name()))
            }
        };
        let para = || need(o.para.is_some_and(|p| p > 0), "para");
        let starts = || need(o.starts_with.is_some(), "starts_with");
        match kind {
            OpKind::Caption => {
                need(
                    o.table.is_some() != o.image.is_some(),
                    "table 或 image（只写一个）",
                )?;
                need(
                    o.table.is_none_or(|t| t > 0) && o.image.is_none_or(|i| i > 0),
                    "从 1 起的 table、image",
                )?;
                let title = o.title.as_deref().unwrap_or("");
                if title.contains(['\n', '\r']) {
                    return Err(format!("{at}的 title 不能分段"));
                }
                if title.chars().count() > MAX_TEXT {
                    return Err(format!("{at}的 title 太长（最多 {MAX_TEXT} 字）"));
                }
            }
            OpKind::DeleteCaption => {
                para()?;
                need(
                    o.starts_with.is_some(),
                    "starts_with（题注现在开头的几个字）",
                )?;
            }
            OpKind::Bookmark => {
                para()?;
                starts()?;
                let name = o.bookmark.as_deref().unwrap_or("");
                need(!name.is_empty(), "bookmark（书签名）")?;
                crate::fields::check_name(name, false).map_err(|why| format!("{at}：{why}"))?;
                if o.quote.as_deref().is_some_and(str::is_empty) {
                    return Err(format!("{at}的 quote 是空的：包整段就不写"));
                }
            }
            OpKind::DeleteBookmark => {
                need(
                    o.bookmark.as_deref().is_some_and(|n| !n.trim().is_empty()),
                    "bookmark（书签名）",
                )?;
            }
            OpKind::CrossRef => {
                para()?;
                starts()?;
                let Some(to) = &o.to else {
                    return Err(format!(
                        "{at}（cross_ref）要写 to：caption（「图 3」或段号）、math、bookmark 或 note 选一个"
                    ));
                };
                if to.placed() && to.caption.is_none() {
                    return Err(format!(
                        "{at}的 to 里 in、id、section、kind 只和 caption 一起写（说题注在哪个容器）"
                    ));
                }
                let n = [
                    to.caption.is_some(),
                    to.math.is_some(),
                    to.bookmark.is_some(),
                    to.note.is_some() && !to.placed(),
                ]
                .iter()
                .filter(|x| **x)
                .count();
                if n != 1 {
                    return Err(format!(
                        "{at}的 to 要在 caption、math、bookmark、note 里正好写一个"
                    ));
                }
                if o.after.is_some() && o.before.is_some() {
                    return Err(format!("{at}的 after 和 before 只写一个"));
                }
                if o.after.as_deref().is_some_and(str::is_empty)
                    || o.before.as_deref().is_some_and(str::is_empty)
                {
                    return Err(format!("{at}的 after、before 是空的：放在段末就都不写"));
                }
                if to.math == Some(0) {
                    return Err(format!("{at}的 to.math 从 1 算起"));
                }
                if to.note.is_some() && !to.placed() && o.show == Some(Show::Text) {
                    return Err(format!(
                        "{at}：脚注只能引用编号（label_number、number）、页码或上方下方"
                    ));
                }
            }
            OpKind::Link => {
                para()?;
                starts()?;
                need(
                    o.quote.as_deref().is_some_and(|t| !t.is_empty()),
                    "quote（段里原样的、要变成链接的字）",
                )?;
                need(
                    o.url.is_some() != o.bookmark.is_some(),
                    "url 或 bookmark（只写一个）",
                )?;
            }
            OpKind::EditLink => {
                need(o.link.is_some_and(|l| l > 0), "link")?;
                need(
                    o.url.is_some()
                        || o.bookmark.is_some()
                        || o.text.is_some()
                        || o.tooltip.is_some(),
                    "url、bookmark、text、tooltip 里至少一个",
                )?;
                if o.url.is_some() && o.bookmark.is_some() {
                    return Err(format!("{at}的 url 和 bookmark 只写一个"));
                }
                if o.text.as_deref().is_some_and(str::is_empty) {
                    return Err(format!(
                        "{at}的 text 是空的：连字删用 delete_link 加 keep_text: false"
                    ));
                }
            }
            OpKind::DeleteLink => need(o.link.is_some_and(|l| l > 0), "link")?,
        }
        if o.occurrence == Some(0) {
            return Err(format!("{at}的 occurrence 从 1 起"));
        }
        if let Some(u) = &o.url {
            url_ok(u).map_err(|why| format!("{at}：{why}"))?;
        }
        if let Some(b) = &o.bookmark
            && b.trim().is_empty()
        {
            return Err(format!("{at}的 bookmark 是空的"));
        }
        // 照原文抄的几样可以有制表符、换行（段里本来就有）；写进去的字只许有制表符
        let copied = [&o.after, &o.before, &o.starts_with, &o.quote];
        let written = [
            &o.title,
            &o.label,
            &o.caption_style,
            &o.tooltip,
            &o.bookmark,
        ];
        let text = [&o.text, &None];
        for (v, allowed) in written
            .into_iter()
            .chain([text[0]])
            .map(|v| (v, &['\t'][..]))
            .chain(
                copied
                    .into_iter()
                    .chain([text[1]])
                    .map(|v| (v, &['\t', '\n'][..])),
            )
            .filter_map(|(v, a)| v.as_ref().map(|v| (v, a)))
        {
            if v.chars()
                .any(|c| !allowed.contains(&c) && bad_char(&c.to_string()))
            {
                return Err(format!("{at}的参数里有控制字符（换行这类），写不进去"));
            }
            if v.chars().count() > MAX_TEXT {
                return Err(format!("{at}的参数太长（最多 {MAX_TEXT} 字）"));
            }
        }
    }
    Ok(())
}

/// 改好、核对好的新文件。`ops` 都按改之前的文档定位；打架的整次 `bad_range`，一处不行别的照做
pub fn apply(doc: &Document, ops: &[RefOp], cancel: &Cancel) -> Result<RefApplied> {
    apply_tampered(doc, ops, cancel, |_| {})
}

/// `tamper` 在写出之前动一下新的包（测试核对用）
#[doc(hidden)]
pub fn apply_tampered(
    doc: &Document,
    ops: &[RefOp],
    cancel: &Cancel,
    tamper: impl Fn(&mut crate::package::Package),
) -> Result<RefApplied> {
    check(ops).map_err(Error::BadArgs)?;
    if let Some(out) = spread::apply(doc, ops, cancel)? {
        return Ok(out);
    }
    apply_here(doc, ops, cancel, tamper)
}

/// 在一份文档的正文里做
fn apply_here(
    doc: &Document,
    ops: &[RefOp],
    cancel: &Cancel,
    tamper: impl Fn(&mut crate::package::Package),
) -> Result<RefApplied> {
    let reading = patch::read_all(doc)?;
    let main = doc.main_part().to_string();
    let src = doc.package().get_str(&main)?;
    let tree = outline::parse(&src).map_err(|e| e.in_part(&main))?;
    let mut cx = plan::Cx::new(doc, &reading, &main, &src, &tree)?;
    cx.adds_caption = ops.iter().any(|o| o.op == Some(OpKind::Caption));
    cx.conflicts(ops)?;

    let mut rejected: Vec<Refused> = Vec::new();
    let mut plans: Vec<plan::Plan> = Vec::new();
    for (k, o) in ops.iter().enumerate() {
        cancel.check()?;
        let what = o.op.unwrap_or(OpKind::DeleteLink);
        match cx.plan(k, o) {
            Ok(p) => plans.push(p),
            Err(plan::Fail::Op(kind, why)) => rejected.push(Refused {
                op: k,
                what: what.name(),
                kind,
                why,
            }),
            Err(plan::Fail::All(e)) => return Err(e),
        }
    }
    cx.wrap_new_captions(&mut plans)?;
    if plans.is_empty() {
        return Ok(RefApplied {
            bytes: Vec::new(),
            changed: Vec::new(),
            rejected,
            warnings: Vec::new(),
            parts: Vec::new(),
            shifts: Vec::new(),
            container_shifts: Vec::new(),
            fields: Vec::new(),
            renumber: false,
        });
    }
    write(&cx, plans, rejected, cancel, tamper)
}

fn write(
    cx: &plan::Cx,
    plans: Vec<plan::Plan>,
    rejected: Vec<Refused>,
    cancel: &Cancel,
    tamper: impl Fn(&mut crate::package::Package),
) -> Result<RefApplied> {
    let doc = cx.doc;
    let pkg = doc.package();
    let main = cx.main;
    let mut batch = Batch::default();
    let mut ex = Expect::default();
    ex.part(main);
    let mut layout = check::Layout::default();
    // 段的新字：（段，(位置, 第几处, 插的字) 或整段换）
    let mut inserts: BTreeMap<usize, Vec<(usize, usize, String)>> = BTreeMap::new();
    let mut shifts = Vec::new();
    for p in &plans {
        batch.extend(main, p.op, p.pieces.clone());
        for (part, range, text) in &p.other {
            batch.push(part, p.op, *range, text.clone());
        }
        for (key, by) in &p.counts {
            ex.count(main, key, *by);
            ex.math |= *key == "公式";
        }
        for key in &p.ids {
            ex.ids.insert(key.to_string());
        }
        ex.fields |= p.fields;
        for (removed, inserted) in &p.tally {
            cx.tally(&mut ex, removed, inserted)?;
        }
        for (para, at, text) in &p.inserts {
            inserts
                .entry(*para)
                .or_default()
                .push((*at, p.op, text.clone()));
        }
        if let Some(para) = p.restyled {
            inserts.entry(para).or_default();
        }
        if let Some((para, text)) = &p.retext {
            ex.text.insert(*para, Some(text.clone()));
        }
        if let Some((at, plain, xml)) = &p.added {
            ex.added.entry(*at).or_default().push(plain.clone());
            layout
                .added
                .entry(*at)
                .or_default()
                .push((p.op, xml.clone()));
        }
        if let Some((para, filler)) = p.deleted {
            if filler {
                ex.text.insert(para, Some(String::new()));
                layout.text.insert(para, String::new());
            } else {
                ex.text.insert(para, None);
                layout.deleted.insert(para);
            }
        }
        if let Some((start, text)) = &p.over {
            layout.over.insert(*start, text.clone());
        }
        shifts.extend(p.shift);
    }
    for (para, list) in &inserts {
        if ex.text.contains_key(para) {
            continue;
        }
        let plain: Vec<char> = cx.reading.paras[para - 1].plain.chars().collect();
        let mut list = list.clone();
        list.sort_by_key(|x| (x.0, x.1));
        let mut out = String::new();
        let mut i = 0;
        for (at, _, text) in &list {
            while i < *at && i < plain.len() {
                out.push(plain[i]);
                i += 1;
            }
            out.push_str(text);
        }
        out.extend(&plain[i.min(plain.len())..]);
        ex.text.insert(*para, Some(out));
    }
    // 补「超链接」样式
    if let Some((part, range, xml)) = cx.style_piece(&plans)? {
        batch.push(&part, usize::MAX, range, xml);
        ex.part(&part);
    }
    if let Some((a, b)) = batch.clash() {
        let name = |i: usize| {
            if i == usize::MAX {
                "补样式".to_string()
            } else {
                format!("第 {} 处", i + 1)
            }
        };
        return Err(Error::BadRange(format!(
            "{}和{}改到了同一处（同一段的同一个位置、同一个书签或超链接）：分两次改",
            name(a),
            name(b)
        )));
    }
    cancel.check()?;
    let mut out = pkg.clone();
    for (part, xml) in batch.write(pkg)? {
        out.set(&part, xml.into_bytes());
    }
    // 关系：新链接加的、改删以后没人用的
    let rels = cx.rels_after(&plans)?;
    for (name, bytes) in &rels {
        if pkg.get(name).is_some() {
            ex.part(name);
        } else {
            ex.new_parts.insert(name.clone());
        }
        out.set(name, bytes.clone());
    }
    tamper(&mut out);
    let bytes = out.write()?;
    patch::verify_change(doc, cx.reading, &bytes, &ex).map_err(Error::VerifyFailed)?;

    // 重算：加删了题注、插了引用、删了被指着的书签
    let mut warnings: Vec<String> = Vec::new();
    for p in &plans {
        for w in &p.warnings {
            if !warnings.contains(w) {
                warnings.push(w.clone());
            }
        }
    }
    let mut parts: Vec<String> = ex
        .parts
        .iter()
        .chain(&ex.new_parts)
        .filter(|n| pkg.get(n) != out.get(n))
        .cloned()
        .collect();
    let renumber = plans.iter().any(|p| p.renumber);
    let (bytes, fields) = if renumber && doc.focus().is_none() {
        cancel.check()?;
        crate::fields::after_edit(bytes, &mut parts, &mut warnings, cancel)?
    } else {
        (bytes, Vec::new())
    };
    parts.sort();
    parts.dedup();

    // 另一条路核对
    let wants: Vec<(usize, check::Want)> = plans.iter().map(|p| (p.op, p.want.clone())).collect();
    let allowed: BTreeSet<String> = parts.iter().cloned().collect();
    let found =
        check::verify(doc, &bytes, &layout, &wants, &allowed).map_err(Error::VerifyFailed)?;

    let mut changed = Vec::new();
    for p in plans {
        let mut one = RefDone {
            op: p.op,
            what: p.what.name(),
            label: p.base,
            para: found.para.get(&p.op).copied(),
            container: None,
            name: p.name,
            shown: found.shown.get(&p.op).cloned(),
            code: match p.want {
                check::Want::CrossRef { code, .. } => Some(code),
                _ => None,
            },
            text: p.text,
        };
        if doc.focus().is_none() {
            one.finish();
        }
        changed.push(one);
    }
    changed.sort_by_key(|c| c.op);
    Ok(RefApplied {
        bytes,
        changed,
        rejected,
        warnings,
        parts,
        shifts,
        container_shifts: Vec::new(),
        fields,
        renumber,
    })
}

/// 书签名比较（Word 不分大小写）
pub(crate) fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ops(v: serde_json::Value) -> Vec<RefOp> {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn args_are_checked() {
        assert!(check(&ops(serde_json::json!([{"op": "add_link", "para": 1, "starts_with": "", "quote": "x", "url": "ftp://a"}]))).is_err());
        assert!(check(&ops(serde_json::json!([{"op": "add_link", "para": 1, "starts_with": "", "quote": "x", "url": "https://a.org/b"}]))).is_ok());
        assert!(
            check(&ops(
                serde_json::json!([{"op": "add_bookmark", "para": 1, "starts_with": "", "bookmark": "1a"}])
            ))
            .is_err()
        );
        assert!(check(&ops(serde_json::json!([{"op": "add_cross_ref", "para": 1, "starts_with": "", "to": {"caption": "图 1", "bookmark": "a"}}]))).is_err());
        assert!(check(&ops(serde_json::json!([{"op": "add_cross_ref", "para": 1, "starts_with": "", "to": {"caption": 3}}]))).is_ok());
        assert!(
            check(&ops(
                serde_json::json!([{"op": "add_caption", "table": 1, "image": 1}])
            ))
            .is_err()
        );
        assert!(check(&ops(serde_json::json!([{"op": "edit_link", "link": 1}]))).is_err());
    }
}
