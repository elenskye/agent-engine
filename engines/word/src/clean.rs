//! 清稿（`docs/decisions.md`「对比和清稿」）：`word_clean` 的实现。交稿前把修订、批注、隐藏文字、作者和元数据
//! 清掉，交回新文件和「去掉了什么」的清单。只交回新文件的字节。
//!
//! - **修订**：`revise::apply_with` 全部接受（默认）或全部拒绝，做不了的照实列出、留在文件里；`keep` 不动。
//! - **批注**：故事部件（正文、脚注尾注、页眉页脚）里的 `commentRangeStart` / `End` 和引用 run 去掉；
//!   `comments.xml`、`commentsExtended.xml`、`commentsIds.xml`、`commentsExtensible.xml` 整个删（连关系、内容类型、
//!   它们自己的 .rels 和只有它们用的图片）；`people.xml` 在文件里不再有任何 `w:author` 时一起删。
//! - **隐藏文字**：run 上 `w:vanish`（没写看 `rStyle` 指的字符样式链，再没写看所在段的段落样式链）的整个 run 去掉；
//!   段落样式带隐藏、整段删不了的段落标记留着并提醒。段落标记的 `vanish`
//!   只去掉这个属性（不并段）；整段都是隐藏字的段删掉（格子、部件的最后一段、带分节符、夹在两张表格之间的留成空段）。
//!   不碰：`specVanish`、域里的（代码和结果）、公式里的、文本框里的、修订里的、带图 / 脚注引用这类东西的 run——
//!   有字的照实数出来、提醒。
//! - **属性**：`core.xml` 的作者、最后修改者清空，最后打印时间删掉，修订次数改成 1；`app.xml` 的公司、经理、超链接基础
//!   删掉，模板只留文件名；`custom.xml` 整个删；`settings.xml` 的 `attachedTemplate` 去掉。`title: true` 另清标题、
//!   主题、关键词、备注。`personal: true` 给 `settings.xml` 加 `removePersonalInformation`、`removeDateAndTime`。
//! - **只改该改的**：按 roxmltree 的字节位置只去掉、改写要动的元素，别的字节原样；没碰的部件逐字节一样。
//! - **核对**（`verify::clean`，另一条路）：修订那一步 `revise` 自己核对过；后一步用 `verify::revisions` 的看法比
//!   每段去掉隐藏文字以后的字，另查批注、隐藏文字、属性都清干净了。不过报 `verify_failed`、不交文件。

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use engine_core::Cancel;
use roxmltree::{Node, NodeId};
use serde::{Deserialize, Serialize};

use crate::document::Document;
use crate::dom::{child, is, yes};
use crate::outline;
use crate::package::{Package, relationships};
use crate::patch::{self, Patch, Rels, Shift};
use crate::revise::{self, Action, RevRefused, ReviseOps};
use crate::revisions;
use crate::verify::clean::{self as verify_clean, Expect, StoryExpect};
use crate::verify::revisions as vr;
use crate::{Error, NS_M, NS_W, Result};

pub(crate) const NS_DC: &str = "http://purl.org/dc/elements/1.1/";
pub(crate) const NS_CP: &str =
    "http://schemas.openxmlformats.org/package/2006/metadata/core-properties";
pub(crate) const NS_EP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/extended-properties";
const NS_W15: &str = "http://schemas.microsoft.com/office/word/2012/wordml";

/// 包关系里属性部件的类型（最后一段）
pub(crate) const REL_CORE: &str = "core-properties";
pub(crate) const REL_APP: &str = "extended-properties";
pub(crate) const REL_CUSTOM: &str = "custom-properties";

/// 修订怎么处理
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Revisions {
    /// 全部接受
    #[default]
    Accept,
    /// 全部拒绝
    Reject,
    /// 不动
    Keep,
}

impl Revisions {
    pub fn label(self) -> &'static str {
        match self {
            Revisions::Accept => "接受",
            Revisions::Reject => "拒绝",
            Revisions::Keep => "不动",
        }
    }
}

/// `word_clean` 的参数（各项默认都做，`title` 默认不做）
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Options {
    pub revisions: Revisions,
    pub comments: bool,
    pub hidden: bool,
    pub properties: bool,
    /// 另清标题、主题、关键词、备注
    pub title: bool,
    /// `settings.xml` 加「存盘时去掉个人信息、日期和时间」
    pub personal: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            revisions: Revisions::Accept,
            comments: true,
            hidden: true,
            properties: true,
            title: false,
            personal: true,
        }
    }
}

/// 参数对不对：不对交回一句原因（工具报 `bad_args`）
pub fn check(o: &Options) -> std::result::Result<(), String> {
    if o.revisions == Revisions::Keep && !o.comments && !o.hidden && !o.properties && !o.title {
        return Err(
            "revisions 是 keep，comments、hidden、properties、title 又都关了：什么都不清（personal 只跟着别的一起写）"
                .into(),
        );
    }
    Ok(())
}

/// 修订做了几条
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RevisionsDone {
    pub action: Revisions,
    /// 做了几条（「修订 N」的条数，移动的两头算两条）
    pub done: usize,
    /// 新文件里还剩几条
    pub left: usize,
}

/// 删了几条批注
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CommentsDone {
    /// 一共几条（含回复）
    pub count: usize,
    /// 其中回复几条
    pub replies: usize,
}

/// 去掉的一处隐藏文字
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct HiddenDone {
    /// 正文第几段（改之前的编号）；脚注、页眉页脚里的没有
    #[serde(skip_serializing_if = "Option::is_none")]
    pub para: Option<usize>,
    /// 所在部件
    pub part: String,
    /// 「字」（段里的几段隐藏字）、「整段」（段删掉了）、「段落标记」（只去掉段落标记的隐藏）
    pub what: &'static str,
    /// 去掉的字（这一段里几处连起来）
    pub text: String,
}

/// 清掉的一项属性
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PropDone {
    /// 元素名（`dc:creator`、`Company`、`custom.xml`、`attachedTemplate`……）
    pub key: String,
    /// 中文名（作者、公司……）
    pub name: &'static str,
    /// 原来的值（作者名这类个人信息，只给调用方看）
    pub was: String,
}

/// 去掉了什么
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Removed {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revisions: Option<RevisionsDone>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comments: Option<CommentsDone>,
    pub hidden: Vec<HiddenDone>,
    pub properties: Vec<PropDone>,
    /// 给 settings.xml 加了「存盘时去掉个人信息」
    pub personal: bool,
}

/// `word_clean` 的结果
#[derive(Clone, Debug, Serialize)]
pub struct Cleaned {
    /// 新文件；本来就干净（`clean`）时是空的
    #[serde(skip)]
    pub bytes: Vec<u8>,
    /// 什么都没去掉：不交文件
    pub clean: bool,
    pub removed: Removed,
    /// 做不了的修订（留在文件里）
    pub rejected: Vec<RevRefused>,
    /// 段落编号的变化（按改之前的编号）
    pub shifts: Vec<Shift>,
    pub warnings: Vec<String>,
    /// 改了、删了的部件
    pub parts: Vec<String>,
}

pub fn run(doc: &Document, o: &Options) -> Result<Cleaned> {
    run_inner(doc, o, &Cancel::new(), None)
}

/// 同 [`run`]，逐部件查 `cancel`（工具包用）：取消了报 `Cancelled`，不交文件
pub fn run_cancellable(doc: &Document, o: &Options, cancel: &Cancel) -> Result<Cleaned> {
    run_inner(doc, o, cancel, None)
}

/// 测试用：写出前先照 `tamper` 改坏新包，看核对查不查得出
#[doc(hidden)]
pub fn run_tampered(doc: &Document, o: &Options, tamper: &dyn Fn(&mut Package)) -> Result<Cleaned> {
    run_inner(doc, o, &Cancel::new(), Some(tamper))
}

fn run_inner(
    doc: &Document,
    o: &Options,
    cancel: &Cancel,
    tamper: Option<&dyn Fn(&mut Package)>,
) -> Result<Cleaned> {
    cancel.check()?;
    check(o).map_err(Error::BadArgs)?;
    let main = doc.main_part().to_string();
    let mut removed = Removed::default();
    let mut warnings: Vec<String> = Vec::new();
    let mut rejected: Vec<RevRefused> = Vec::new();
    let mut shifts: Vec<Shift> = Vec::new();
    let mut parts: BTreeSet<String> = BTreeSet::new();

    // 一、修订：revise 自己核对
    let scan = revisions::scan(doc.package(), &main)?;
    let mut revised: Option<Document> = None;
    if !scan.is_empty() {
        let act = match o.revisions {
            Revisions::Accept => Some(Action::Accept),
            Revisions::Reject => Some(Action::Reject),
            Revisions::Keep => None,
        };
        if let Some(act) = act {
            let ops = ReviseOps {
                all: Some(act),
                ..ReviseOps::default()
            };
            let out = revise::apply_with(doc, &ops, false, cancel)?;
            if !out.rejected.is_empty() {
                warnings.push(format!(
                    "有 {} 条修订引擎做不了，留在文件里（见 rejected）：请用户在 Word 里{}",
                    out.rejected.len(),
                    act.label()
                ));
            }
            removed.revisions = Some(RevisionsDone {
                action: o.revisions,
                done: out.changed.len(),
                left: out.left,
            });
            rejected = out.rejected;
            // 批注接着要全删：「删掉的字里夹着批注」这类提醒不用再说
            warnings.extend(
                out.warnings
                    .into_iter()
                    .filter(|w| !(o.comments && w.contains("批注"))),
            );
            shifts = out.shifts;
            if !out.changed.is_empty() {
                parts.extend(out.parts);
                revised = Some(Document::open(&out.bytes)?);
            }
        } else {
            removed.revisions = Some(RevisionsDone {
                action: Revisions::Keep,
                done: 0,
                left: scan.len(),
            });
        }
    }
    let mid = revised.as_ref().unwrap_or(doc);
    let mpkg = mid.package();
    let mut pkg = mpkg.clone();
    let rels = Rels::of(mid, &main);
    let mut expect = Expect {
        opts: o.clone(),
        ..Expect::default()
    };

    // 二、正文这些故事部件：批注起止、引用和隐藏文字
    let styles = HiddenStyles::of(mpkg, &rels);
    let stories = revisions::story_order(mpkg, &main);
    let mut kept_hidden = 0;
    let mut kept_marks = 0;
    let mut style_marks = 0;
    let mut mid_deleted: Vec<usize> = Vec::new();
    let mut items: Vec<(Option<usize>, HiddenDone)> = Vec::new();
    for part in &stories {
        cancel.check()?;
        let Ok(src) = mpkg.get_str(part) else {
            continue;
        };
        let tree = outline::parse(&src).map_err(|e| e.in_part(part))?;
        let out = story(&tree, *part == main, o, &styles);
        kept_hidden += out.kept_runs;
        kept_marks += out.kept_marks;
        style_marks += out.style_marks;
        for (no, mut item) in out.items {
            item.part = part.clone();
            items.push((no, item));
        }
        if *part == main {
            mid_deleted.extend(out.deleted_numbers.iter().copied());
        }
        expect.stories.insert(
            part.clone(),
            StoryExpect {
                dropped: out.dropped.iter().copied().collect(),
                kept_runs: out.kept_runs,
                kept_marks: out.kept_marks + out.style_marks,
            },
        );
        if !out.patches.is_empty() {
            pkg.set(part, patch::splice(&src, out.patches).into_bytes());
            expect.changed.insert(part.clone());
        }
    }
    // 段落编号：改之前的
    let shifts_rev = shifts.clone();
    for (no, item) in items {
        removed.hidden.push(HiddenDone {
            para: no.map(|m| original_number(m, &shifts_rev)),
            ..item
        });
    }
    for m in &mid_deleted {
        shifts.push(Shift {
            after: original_number(*m, &shifts_rev) - 1,
            by: -1,
        });
    }
    if kept_hidden > 0 {
        warnings.push(format!(
            "还有 {kept_hidden} 处隐藏文字没去掉：在域、公式、文本框、修订里，或者和图片、脚注引用在同一个 run 里。请用户在 Word 里看（开「显示隐藏文字」）"
        ));
    }
    if kept_marks > 0 {
        warnings.push(format!("文本框里有 {kept_marks} 个隐藏的段落标记没动"));
    }
    if style_marks > 0 {
        warnings.push(format!(
            "有 {style_marks} 段的段落样式带隐藏（段里还有看得见的字或是空段），段落标记跟着样式隐藏，没动。请用户在 Word 里看这几段的样式"
        ));
    }

    // 三、批注部件
    if o.comments {
        let (done, gone) = drop_comment_parts(&mut pkg, mpkg, &main, &rels)?;
        if done.count > 0 {
            removed.comments = Some(done);
        }
        expect.removed.extend(gone);
    }

    // 四、属性
    if o.properties || o.title {
        props(
            &mut pkg,
            mpkg,
            &rels,
            o,
            &mut removed.properties,
            &mut expect,
        )?;
    }

    // 五、people.xml：文件里不再有作者就删
    if o.comments {
        let gone = drop_people(&mut pkg, &main, &stories)?;
        expect.removed.extend(gone);
    }
    // 关系和内容类型：删部件、删关系时跟着变的
    for e in &mpkg.entries {
        if (e.name == patch::CONTENT_TYPES || e.name.ends_with(".rels"))
            && pkg.get(&e.name) != Some(e.data.as_slice())
        {
            match pkg.get(&e.name) {
                Some(_) => expect.changed.insert(e.name.clone()),
                None => expect.removed.insert(e.name.clone()),
            };
        }
    }

    let something = removed.revisions.as_ref().is_some_and(|r| r.done > 0)
        || removed.comments.is_some()
        || !removed.hidden.is_empty()
        || !removed.properties.is_empty()
        || !expect.removed.is_empty()
        || !expect.changed.is_empty();
    if !something {
        return Ok(Cleaned {
            bytes: Vec::new(),
            clean: true,
            removed,
            rejected,
            shifts: Vec::new(),
            warnings,
            parts: Vec::new(),
        });
    }

    // 六、存盘时不写个人信息
    if o.personal {
        removed.personal = personal(&mut pkg, &rels, &mut expect)?;
    }

    if let Some(t) = tamper {
        t(&mut pkg);
    }
    cancel.check()?;
    let bytes = pkg.write()?;
    expect.revisions_cleared = o.revisions != Revisions::Keep && rejected.is_empty();
    verify_clean::verify(mid, &bytes, &expect).map_err(Error::VerifyFailed)?;
    parts.extend(expect.changed.iter().cloned());
    parts.extend(expect.removed.iter().cloned());
    shifts.sort_by_key(|s| s.after);
    Ok(Cleaned {
        bytes,
        clean: false,
        removed,
        rejected,
        shifts,
        warnings,
        parts: parts.into_iter().collect(),
    })
}

/// 修订那一步以后的第 `m` 段，改之前是第几段（并段以后取前一段，删掉的行不算）
fn original_number(m: usize, shifts: &[Shift]) -> usize {
    let f = |k: usize| -> i64 {
        k as i64
            + shifts
                .iter()
                .filter(|s| s.after < k)
                .map(|s| s.by)
                .sum::<i64>()
    };
    let limit = m + shifts
        .iter()
        .map(|s| s.by.unsigned_abs() as usize)
        .sum::<usize>();
    (m..=limit).find(|k| f(*k) == m as i64).unwrap_or(m)
}

// ---------- 隐藏文字 ----------

/// 字符样式、段落样式：哪个隐藏（顺着 basedOn 找第一个写了 vanish 的）
pub(crate) struct HiddenStyles {
    own: HashMap<String, (Option<bool>, Option<String>)>,
    /// 默认段落样式（段里没写 pStyle 时用它）
    default_para: Option<String>,
}

impl HiddenStyles {
    fn of(pkg: &Package, rels: &Rels) -> HiddenStyles {
        let name = rels.by_type("styles").unwrap_or("word/styles.xml");
        let mut own = HashMap::new();
        let mut default_para = None;
        if let Ok(src) = pkg.get_str(name)
            && let Ok(tree) = outline::parse(&src)
        {
            for s in tree.descendants().filter(|n| is(n, "style")) {
                let ty = s.attribute((NS_W, "type"));
                if !matches!(ty, Some("character") | Some("paragraph")) {
                    continue;
                }
                let Some(id) = s.attribute((NS_W, "styleId")) else {
                    continue;
                };
                if ty == Some("paragraph")
                    && default_para.is_none()
                    && yes(s.attribute((NS_W, "default")))
                {
                    default_para = Some(id.to_string());
                }
                let vanish = child(s, "rPr")
                    .and_then(|r| child(r, "vanish"))
                    .map(patch::on);
                let based = child(s, "basedOn")
                    .and_then(patch::wval)
                    .map(str::to_string);
                own.insert(id.to_string(), (vanish, based));
            }
        }
        HiddenStyles { own, default_para }
    }

    /// 样式链上第一个写了 vanish 的；都没写是 None
    fn lookup(&self, id: &str) -> Option<bool> {
        let mut at = id;
        for _ in 0..20 {
            let (v, based) = self.own.get(at)?;
            if let Some(v) = v {
                return Some(*v);
            }
            at = based.as_deref()?;
        }
        None
    }

    /// 段落样式（没写 pStyle 用默认段落样式）带不带隐藏
    fn para_hidden(&self, p: Node) -> Option<bool> {
        let style = child(p, "pPr")
            .and_then(|pp| child(pp, "pStyle"))
            .and_then(patch::wval)
            .map(str::to_string)
            .or_else(|| self.default_para.clone())?;
        self.lookup(&style)
    }

    /// 这个 run 显示不显示：直接写的 vanish 优先；没写时字符样式和所在段的段落样式按异或算（Word 的开关属性：两个都开 = 显示）；带 specVanish 的不算
    fn run_hidden(&self, r: Node) -> bool {
        let mut char_style = None;
        if let Some(rpr) = child(r, "rPr") {
            if child(rpr, "specVanish").is_some_and(patch::on) {
                return false;
            }
            if let Some(v) = child(rpr, "vanish") {
                return patch::on(v);
            }
            char_style = child(rpr, "rStyle")
                .and_then(patch::wval)
                .and_then(|s| self.lookup(s));
        }
        let para = r
            .ancestors()
            .skip(1)
            .find(|a| is(a, "p"))
            .and_then(|p| self.para_hidden(p));
        char_style.unwrap_or(false) ^ para.unwrap_or(false)
    }

    /// 段落标记只因段落样式隐藏（段落标记上没直接写 vanish、specVanish）
    fn mark_hidden_by_style(&self, p: Node) -> bool {
        let rpr = child(p, "pPr").and_then(|pp| child(pp, "rPr"));
        if rpr.is_some_and(|r| {
            child(r, "vanish").is_some() || child(r, "specVanish").is_some_and(patch::on)
        }) {
            return false;
        }
        self.para_hidden(p).unwrap_or(false)
    }
}

/// 隐藏的 run 里能整个去掉的东西（字、制表符、换行这类）
const TEXTLIKE: &[&str] = &[
    "t",
    "tab",
    "br",
    "cr",
    "noBreakHyphen",
    "softHyphen",
    "sym",
    "ptab",
    "lastRenderedPageBreak",
    "dayShort",
    "monthShort",
    "yearShort",
    "dayLong",
    "monthLong",
    "yearLong",
];

/// 包着 run 的修订
const WRAPS: &[&str] = &["ins", "del", "moveFrom", "moveTo"];

/// 整段删掉以后可以挨着的容器
const BLOCK_HOLDERS: &[&str] = &["body", "tc", "hdr", "ftr", "footnote", "endnote"];

fn run_text(r: Node) -> String {
    r.children()
        .filter(|c| is(c, "t"))
        .map(|c| c.text().unwrap_or(""))
        .collect()
}

#[derive(Default)]
struct StoryOut {
    patches: Vec<Patch>,
    /// （修订那一步以后的正文段落编号，这一处）
    items: Vec<(Option<usize>, HiddenDone)>,
    /// 删掉的段（原文开头）
    dropped: Vec<usize>,
    /// 删掉的段的正文编号（修订那一步以后的）
    deleted_numbers: Vec<usize>,
    /// 有字、没去掉的隐藏 run
    kept_runs: usize,
    /// 没去掉的隐藏段落标记（文本框里的）
    kept_marks: usize,
    /// 段落样式带隐藏、整段没删的段（段落标记留着）
    style_marks: usize,
}

fn story(tree: &roxmltree::Document, main: bool, o: &Options, st: &HiddenStyles) -> StoryOut {
    let mut out = StoryOut::default();
    let numbers: HashMap<NodeId, usize> = if main {
        patch::body_paras(tree)
            .iter()
            .enumerate()
            .map(|(i, p)| (p.id(), i + 1))
            .collect()
    } else {
        HashMap::new()
    };
    let mut patches: Vec<(usize, usize, String)> = Vec::new();
    let mut gone: HashSet<NodeId> = HashSet::new();

    // 批注起止、引用（兼容副本里的也去掉）
    if o.comments {
        for n in tree.descendants() {
            if is(&n, "commentRangeStart") || is(&n, "commentRangeEnd") {
                patches.push((n.range().start, n.range().end, String::new()));
                gone.insert(n.id());
            } else if is(&n, "commentReference") {
                let r = n.parent().filter(|p| is(p, "r"));
                let whole = r.filter(|r| {
                    r.children()
                        .filter(|c| c.is_element())
                        .all(|c| is(&c, "rPr") || is(&c, "commentReference"))
                });
                match whole {
                    Some(r) => {
                        if gone.insert(r.id()) {
                            patches.push((r.range().start, r.range().end, String::new()));
                        }
                    }
                    None => {
                        patches.push((n.range().start, n.range().end, String::new()));
                        gone.insert(n.id());
                    }
                }
            }
        }
    }

    // 隐藏的 run
    // 段（原文开头）→（段，去掉的字，段落标记隐藏）
    let mut hidden_in: BTreeMap<usize, (NodeId, String, bool)> = BTreeMap::new();
    // 段落样式带隐藏的段（段落标记跟着隐藏）
    let mut style_marks: Vec<NodeId> = Vec::new();
    if o.hidden {
        let mut depth: i64 = 0;
        for r in tree.descendants().filter(|n| is(n, "r")) {
            let mut in_field = depth > 0;
            for c in r.children() {
                if is(&c, "fldChar") {
                    in_field = true;
                    match c.attribute((NS_W, "fldCharType")) {
                        Some("begin") => depth += 1,
                        Some("end") => depth = (depth - 1).max(0),
                        _ => {}
                    }
                } else if is(&c, "instrText") || is(&c, "delInstrText") {
                    in_field = true;
                }
            }
            if vr::in_fallback(r) || gone.contains(&r.id()) || !st.run_hidden(r) {
                continue;
            }
            let text = run_text(r);
            let blocked = in_field
                || r.ancestors().skip(1).any(|a| {
                    a.tag_name().namespace() == Some(NS_M)
                        || is(&a, "fldSimple")
                        || is(&a, "txbxContent")
                        || WRAPS.iter().any(|w| is(&a, w))
                })
                || !r.children().filter(|c| c.is_element()).all(|c| {
                    is(&c, "rPr")
                        || (c.tag_name().namespace() == Some(NS_W)
                            && TEXTLIKE.contains(&c.tag_name().name()))
                });
            if blocked {
                if !text.is_empty() {
                    out.kept_runs += 1;
                }
                continue;
            }
            patches.push((r.range().start, r.range().end, String::new()));
            gone.insert(r.id());
            if let Some(p) = r.ancestors().find(|a| is(a, "p")) {
                let e = hidden_in
                    .entry(p.range().start)
                    .or_insert((p.id(), String::new(), false));
                e.1.push_str(&text);
            }
        }
        // 段落标记的隐藏：只去掉 vanish
        for p in tree.descendants().filter(|n| is(n, "p")) {
            if vr::in_fallback(p) {
                continue;
            }
            if st.mark_hidden_by_style(p) {
                // 段落样式带隐藏：段里的字（没另写不隐藏的）上面已经去掉；整段删不了的段落标记留着、提醒
                style_marks.push(p.id());
                continue;
            }
            let Some(rpr) = child(p, "pPr").and_then(|pp| child(pp, "rPr")) else {
                continue;
            };
            let Some(v) = child(rpr, "vanish") else {
                continue;
            };
            if !patch::on(v) || child(rpr, "specVanish").is_some_and(patch::on) {
                continue;
            }
            if p.ancestors().any(|a| is(&a, "txbxContent")) {
                out.kept_marks += 1;
                continue;
            }
            patches.push((v.range().start, v.range().end, String::new()));
            hidden_in
                .entry(p.range().start)
                .or_insert((p.id(), String::new(), false))
                .2 = true;
        }
    }

    // 整段都是隐藏字的段：删掉
    let mut whole: Vec<Node> = Vec::new();
    for (pid, text, _) in hidden_in.values() {
        let p = tree.get_node(*pid).expect("段落在树里");
        if !text.is_empty() && deletable(p, &gone) {
            whole.push(p);
        }
    }
    for p in &whole {
        let (a, b) = (p.range().start, p.range().end);
        patches.retain(|x| !(x.0 >= a && x.1 <= b));
        patches.push((a, b, String::new()));
        out.dropped.push(a);
        if let Some(no) = numbers.get(&p.id()) {
            out.deleted_numbers.push(*no);
        }
    }
    let whole_ids: HashSet<NodeId> = whole.iter().map(|p| p.id()).collect();
    out.style_marks = style_marks
        .iter()
        .filter(|id| !whole_ids.contains(id))
        .count();
    for (pid, text, mark) in hidden_in.values() {
        let no = numbers.get(pid).copied();
        let dropped = whole_ids.contains(pid);
        if !text.is_empty() {
            out.items.push((
                no,
                HiddenDone {
                    para: None,
                    part: String::new(),
                    what: if dropped { "整段" } else { "字" },
                    text: text.clone(),
                },
            ));
        }
        if *mark && !dropped {
            out.items.push((
                no,
                HiddenDone {
                    para: None,
                    part: String::new(),
                    what: "段落标记",
                    text: String::new(),
                },
            ));
        }
    }
    out.patches = patches
        .into_iter()
        .enumerate()
        .map(|(seq, (a, b, text))| Patch {
            range: (a, b),
            text,
            seq,
        })
        .collect();
    out
}

/// 这一段去掉隐藏字、批注标记以后什么都不剩、删得掉：在正文、格子、脚注、页眉页脚里，后面还有别的块，
/// 不带分节符和段落标记上的修订，删了不会让两张表格挨上
fn deletable(p: Node, gone: &HashSet<NodeId>) -> bool {
    if !p.parent().is_some_and(|c| {
        c.tag_name().namespace() == Some(NS_W) && BLOCK_HOLDERS.contains(&c.tag_name().name())
    }) {
        return false;
    }
    if let Some(ppr) = child(p, "pPr")
        && (child(ppr, "sectPr").is_some()
            || ppr.descendants().any(|d| {
                d.tag_name().namespace() == Some(NS_W)
                    && vr::REV_NAMES.contains(&d.tag_name().name())
            }))
    {
        return false;
    }
    let empty_run = |c: &Node| {
        is(c, "r")
            && c.children()
                .filter(|x| x.is_element())
                .all(|x| is(&x, "rPr"))
    };
    let all_gone = p
        .children()
        .filter(|c| c.is_element())
        .all(|c| is(&c, "pPr") || gone.contains(&c.id()) || is(&c, "proofErr") || empty_run(&c));
    if !all_gone {
        return false;
    }
    let block = |n: &Node| {
        n.is_element()
            && !(n.tag_name().namespace() == Some(NS_W)
                && (vr::MARKERS.contains(&n.tag_name().name()) || is(n, "sectPr")))
    };
    let next = p.next_siblings().skip(1).find(block);
    let prev = p.prev_siblings().skip(1).find(block);
    match next {
        None => false,
        Some(n) => !(is(&n, "tbl") && prev.is_some_and(|x| is(&x, "tbl"))),
    }
}

// ---------- 批注部件 ----------

/// 删批注部件（和它们的 .rels、只有它们用的部件），交回条数和删掉的部件
fn drop_comment_parts(
    pkg: &mut Package,
    mpkg: &Package,
    main: &str,
    rels: &Rels,
) -> Result<(CommentsDone, BTreeSet<String>)> {
    let mut done = CommentsDone {
        count: 0,
        replies: 0,
    };
    let mut gone: BTreeSet<String> = BTreeSet::new();
    let kinds = &crate::comments::KINDS[..4];
    // 条数：comments.xml 里的批注；回复：commentsExtended 里带 paraIdParent 的
    let comments = rels.by_type(kinds[0].0).unwrap_or(kinds[0].1).to_string();
    if let Ok(src) = mpkg.get_str(&comments)
        && let Ok(t) = outline::parse(&src)
    {
        done.count = t.descendants().filter(|n| is(n, "comment")).count();
    }
    let extended = rels.by_type(kinds[1].0).unwrap_or(kinds[1].1).to_string();
    if let Ok(src) = mpkg.get_str(&extended)
        && let Ok(t) = outline::parse(&src)
    {
        done.replies = t
            .descendants()
            .filter(|n| {
                n.is_element()
                    && n.tag_name().name() == "commentEx"
                    && n.tag_name().namespace() == Some(NS_W15)
                    && n.attribute((NS_W15, "paraIdParent")).is_some()
            })
            .count();
    }
    let mut targets: BTreeSet<String> = BTreeSet::new();
    for (ty, default, _, _) in kinds {
        let mut names: Vec<String> = Vec::new();
        for (id, kind, part) in &rels.list {
            if kind == ty {
                patch::remove_rel(pkg, main, id)?;
                names.push(part.clone());
            }
        }
        if mpkg.get(default).is_some() {
            names.push(default.to_string());
        }
        for name in names {
            if pkg.get(&name).is_none() {
                continue;
            }
            let rp = patch::rels_path(&name);
            for (_, _, target, mode) in relationships(pkg, &rp) {
                if mode != "External" {
                    targets.insert(patch::resolve_target(&name, &target));
                }
            }
            if pkg.remove(&rp) {
                gone.insert(rp);
            }
            if patch::remove_part(pkg, &name)? {
                gone.insert(name);
            }
        }
    }
    gone.extend(drop_orphans(pkg, targets)?);
    Ok((done, gone))
}

/// `candidates` 里不再有任何关系指着的部件删掉
fn drop_orphans(pkg: &mut Package, candidates: BTreeSet<String>) -> Result<Vec<String>> {
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let mut targeted: HashSet<String> = HashSet::new();
    let rels: Vec<String> = pkg
        .names()
        .into_iter()
        .filter(|n| n.ends_with(".rels"))
        .map(str::to_string)
        .collect();
    for path in rels {
        let source = match path.rsplit_once("_rels/") {
            Some((dir, name)) => format!("{dir}{}", name.strip_suffix(".rels").unwrap_or(name)),
            None => continue,
        };
        for (_, _, target, mode) in relationships(pkg, &path) {
            if mode != "External" {
                targeted.insert(patch::resolve_target(&source, &target));
            }
        }
    }
    let mut out = Vec::new();
    for c in candidates {
        if !targeted.contains(&c) && patch::remove_part(pkg, &c)? {
            out.push(c);
        }
    }
    Ok(out)
}

/// `people.xml`：故事部件里不再有 `w:author`（修订都处理完了）就删
fn drop_people(pkg: &mut Package, main: &str, stories: &[String]) -> Result<Vec<String>> {
    let ty = crate::comments::KINDS[4].0;
    let default = crate::comments::KINDS[4].1;
    let list: Vec<(String, String)> = relationships(pkg, &patch::rels_path(main))
        .into_iter()
        .filter(|r| r.3 != "External" && r.1.rsplit('/').next() == Some(ty))
        .map(|r| (r.0, patch::resolve_target(main, &r.2)))
        .collect();
    let has_default = pkg.get(default).is_some();
    if list.is_empty() && !has_default {
        return Ok(Vec::new());
    }
    for s in stories {
        let Ok(src) = pkg.get_str(s) else {
            continue;
        };
        if !src.contains("author") {
            continue;
        }
        let t = outline::parse(&src).map_err(|e| e.in_part(s))?;
        if t.descendants()
            .any(|n| n.attribute((NS_W, "author")).is_some())
        {
            return Ok(Vec::new());
        }
    }
    let mut gone = Vec::new();
    let mut names: Vec<String> = Vec::new();
    for (id, part) in list {
        patch::remove_rel(pkg, main, &id)?;
        names.push(part);
    }
    if has_default {
        names.push(default.to_string());
    }
    for n in names {
        if patch::remove_part(pkg, &n)? {
            gone.push(n);
        }
    }
    Ok(gone)
}

// ---------- 属性 ----------

/// 元素里的字的字节范围（自闭合的没有）
fn inner(src: &str, n: Node) -> Option<(usize, usize)> {
    let r = n.range();
    if src[r.clone()].ends_with("/>") {
        return None;
    }
    let a = patch::start_tag_end(src, n);
    let b = src[..r.end].rfind("</").unwrap_or(r.end);
    Some((a, b))
}

fn text_of(n: Node) -> String {
    n.descendants()
        .filter(|d| d.is_text())
        .map(|d| d.text().unwrap_or(""))
        .collect()
}

/// 一个属性部件里的元素：（命名空间，本地名，中文名，怎么改）
enum Do {
    /// 字清空（元素留着）
    Empty,
    /// 删掉元素
    Drop,
    /// 改成这个值
    Set(&'static str),
    /// 路径只留文件名
    FileName,
}

/// 照 `todo` 改一个属性部件，交回改好的原文（没改交 None）
fn edit_props(
    src: &str,
    part: &str,
    todo: &[(&str, &str, &'static str, Do)],
    found: &mut Vec<PropDone>,
) -> Result<Option<String>> {
    let tree = outline::parse(src).map_err(|e| e.in_part(part))?;
    let root = tree.root_element();
    let mut patches: Vec<Patch> = Vec::new();
    for n in root.children().filter(|c| c.is_element()) {
        let Some((_, _, zh, how)) = todo.iter().find(|(ns, name, _, _)| {
            n.tag_name().namespace() == Some(*ns) && n.tag_name().name() == *name
        }) else {
            continue;
        };
        let was = text_of(n);
        let key = src[n.range().start + 1..]
            .split(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .next()
            .unwrap_or("")
            .to_string();
        let r = n.range();
        let new: Option<(usize, usize, String)> = match how {
            Do::Empty if !was.trim().is_empty() => {
                inner(src, n).map(|(a, b)| (a, b, String::new()))
            }
            Do::Drop if !was.trim().is_empty() => Some((r.start, r.end, String::new())),
            Do::Set(v) if was.trim() != *v => match inner(src, n) {
                Some((a, b)) => Some((a, b, (*v).to_string())),
                None => Some((r.start, r.end, format!("<{key}>{v}</{key}>"))),
            },
            Do::FileName if was.contains(['/', '\\']) => {
                let file = was.rsplit(['/', '\\']).next().unwrap_or("").to_string();
                inner(src, n).map(|(a, b)| (a, b, crate::xml::escape_text(&file)))
            }
            _ => None,
        };
        if let Some((a, b, text)) = new {
            found.push(PropDone {
                key,
                name: zh,
                was: was.trim().to_string(),
            });
            patches.push(Patch {
                range: (a, b),
                text,
                seq: patches.len(),
            });
        }
    }
    if patches.is_empty() {
        return Ok(None);
    }
    Ok(Some(patch::splice(src, patches)))
}

/// 包关系里某一种属性部件
fn prop_part(pkg: &Package, ty: &str) -> Option<(String, String)> {
    relationships(pkg, "_rels/.rels")
        .into_iter()
        .find(|r| r.3 != "External" && r.1.rsplit('/').next() == Some(ty))
        .map(|r| (r.0, patch::resolve_target("", &r.2)))
}

fn props(
    pkg: &mut Package,
    mpkg: &Package,
    rels: &Rels,
    o: &Options,
    found: &mut Vec<PropDone>,
    expect: &mut Expect,
) -> Result<()> {
    // core.xml
    if let Some((_, core)) = prop_part(mpkg, REL_CORE)
        && let Ok(src) = mpkg.get_str(&core)
    {
        let mut todo: Vec<(&str, &str, &'static str, Do)> = Vec::new();
        if o.properties {
            todo.extend([
                (NS_DC, "creator", "作者", Do::Empty),
                (NS_CP, "lastModifiedBy", "最后修改者", Do::Empty),
                (NS_CP, "lastPrinted", "最后打印时间", Do::Drop),
                (NS_CP, "revision", "修订次数", Do::Set("1")),
            ]);
        }
        if o.title {
            todo.extend([
                (NS_DC, "title", "标题", Do::Empty),
                (NS_DC, "subject", "主题", Do::Empty),
                (NS_CP, "keywords", "关键词", Do::Empty),
                (NS_DC, "description", "备注", Do::Empty),
            ]);
        }
        if let Some(new) = edit_props(&src, &core, &todo, found)? {
            pkg.set(&core, new.into_bytes());
            expect.changed.insert(core.clone());
        }
    }
    if !o.properties {
        return Ok(());
    }
    // app.xml
    if let Some((_, app)) = prop_part(mpkg, REL_APP)
        && let Ok(src) = mpkg.get_str(&app)
    {
        let todo = [
            (NS_EP, "Company", "公司", Do::Drop),
            (NS_EP, "Manager", "经理", Do::Drop),
            (NS_EP, "HyperlinkBase", "超链接基础", Do::Drop),
            (NS_EP, "Template", "模板", Do::FileName),
        ];
        if let Some(new) = edit_props(&src, &app, &todo, found)? {
            pkg.set(&app, new.into_bytes());
            expect.changed.insert(app.clone());
        }
    }
    // custom.xml：整个删
    if let Some((id, custom)) = prop_part(mpkg, REL_CUSTOM) {
        let names: Vec<String> = mpkg
            .get_str(&custom)
            .ok()
            .and_then(|s| {
                outline::parse(&s).ok().map(|t| {
                    t.descendants()
                        .filter(|n| n.tag_name().name() == "property")
                        .filter_map(|n| n.attribute("name").map(str::to_string))
                        .collect()
                })
            })
            .unwrap_or_default();
        patch::remove_rel(pkg, "", &id)?;
        expect.changed.insert("_rels/.rels".into());
        if patch::remove_part(pkg, &custom)? {
            expect.changed.insert(patch::CONTENT_TYPES.into());
            expect.removed.insert(custom.clone());
        }
        found.push(PropDone {
            key: "custom.xml".into(),
            name: "自定义属性",
            was: if names.is_empty() {
                String::new()
            } else {
                format!("{} 项：{}", names.len(), names.join("、"))
            },
        });
    }
    // settings.xml 的 attachedTemplate
    if let Some(settings) = rels.by_type("settings")
        && let Ok(src) = mpkg.get_str(settings)
    {
        let tree = outline::parse(&src).map_err(|e| e.in_part(settings))?;
        if let Some(n) = tree
            .root_element()
            .children()
            .find(|c| is(c, "attachedTemplate"))
        {
            let rp = patch::rels_path(settings);
            let id = n.attribute((crate::NS_R, "id")).unwrap_or("").to_string();
            let target = relationships(mpkg, &rp)
                .into_iter()
                .find(|r| r.0 == id)
                .map(|r| r.2)
                .unwrap_or_default();
            let new = format!("{}{}", &src[..n.range().start], &src[n.range().end..]);
            pkg.set(settings, new.into_bytes());
            expect.changed.insert(settings.to_string());
            if !id.is_empty()
                && !new_uses(pkg, settings, &id)
                && patch::remove_rel(pkg, settings, &id)?
            {
                expect.changed.insert(rp);
            }
            found.push(PropDone {
                key: "w:attachedTemplate".into(),
                name: "附加的模板",
                was: target,
            });
        }
    }
    Ok(())
}

/// 部件里还有没有别的地方用这个关系 Id
fn new_uses(pkg: &Package, part: &str, id: &str) -> bool {
    pkg.get_str(part)
        .ok()
        .and_then(|s| patch::rel_ids_used(&s).ok())
        .is_some_and(|ids| ids.contains(id))
}

/// `settings.xml` 加 `removePersonalInformation`、`removeDateAndTime`（照 schema 的先后，放在 zoom 这几个后面）。
/// 加了交 true
fn personal(pkg: &mut Package, rels: &Rels, expect: &mut Expect) -> Result<bool> {
    let Some(settings) = rels.by_type("settings").map(str::to_string) else {
        return Ok(false);
    };
    let Ok(src) = pkg.get_str(&settings) else {
        return Ok(false);
    };
    let tree = outline::parse(&src).map_err(|e| e.in_part(&settings))?;
    let root = tree.root_element();
    if src[root.range()].ends_with("/>") {
        return Ok(false);
    }
    let prefix = src[root.range().start + 1..]
        .split([':', ' ', '>', '/'])
        .next()
        .filter(|p| {
            root.tag_name().namespace() == Some(NS_W)
                && src[root.range().start + 1..].starts_with(&format!("{p}:"))
        })
        .map(|p| format!("{p}:"))
        .unwrap_or_default();
    if prefix.is_empty() {
        return Ok(false);
    }
    let kids: Vec<Node> = root.children().filter(|c| c.is_element()).collect();
    let find = |name: &str| kids.iter().find(|c| is(c, name)).copied();
    let (rpi, rdt) = (find("removePersonalInformation"), find("removeDateAndTime"));
    // 写着、但关着的（`w:val="0"`）打开
    let mut patches: Vec<Patch> = [
        (rpi, "removePersonalInformation"),
        (rdt, "removeDateAndTime"),
    ]
    .into_iter()
    .filter_map(|(n, name)| {
        let r = n.filter(|n| !patch::on(*n))?.range();
        Some(Patch {
            range: (r.start, r.end),
            text: format!("<{prefix}{name}/>"),
            seq: 0,
        })
    })
    .collect();
    if rpi.is_some() && rdt.is_some() && patches.is_empty() {
        return Ok(false);
    }
    let anchor = ["writeProtection", "view", "zoom"]
        .iter()
        .filter_map(|n| find(n))
        .map(|n| n.range().end)
        .max()
        .unwrap_or_else(|| patch::start_tag_end(&src, root));
    let (at, text) = match (rpi, rdt) {
        (None, None) => (
            anchor,
            format!("<{prefix}removePersonalInformation/><{prefix}removeDateAndTime/>"),
        ),
        (None, Some(_)) => (anchor, format!("<{prefix}removePersonalInformation/>")),
        (Some(r), None) => (r.range().end, format!("<{prefix}removeDateAndTime/>")),
        (Some(_), Some(_)) => (anchor, String::new()),
    };
    patches.push(Patch {
        range: (at, at),
        text,
        seq: 1,
    });
    pkg.set(&settings, patch::splice(&src, patches).into_bytes());
    expect.changed.insert(settings.clone());
    expect.personal = true;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_go_back_through_merges_and_deleted_rows() {
        // 第 3 段并进第 4 段，第 7 段（一行）删了
        let s = [Shift { after: 3, by: -1 }, Shift { after: 6, by: -1 }];
        assert_eq!(original_number(2, &s), 2);
        assert_eq!(original_number(3, &s), 3);
        assert_eq!(original_number(4, &s), 5);
        assert_eq!(original_number(5, &s), 6);
        assert_eq!(original_number(6, &s), 8);
        assert_eq!(original_number(4, &[]), 4);
    }

    #[test]
    fn all_off_is_bad_args() {
        let o = Options {
            revisions: Revisions::Keep,
            comments: false,
            hidden: false,
            properties: false,
            title: false,
            personal: true,
        };
        assert!(check(&o).is_err());
        assert!(check(&Options::default()).is_ok());
        assert!(
            check(&Options {
                title: true,
                ..o.clone()
            })
            .is_ok()
        );
    }
}
