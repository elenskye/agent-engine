//! 润色写回（设计稿 §5）：给几段新的文字，只改不同的字，别的原样。
//!
//! 照 Pomelo `edit_docx` 的做法，在 Pomelo 的测试用例上逐字节一样：
//!
//! - 新旧文字按字求差（前后相同的部分去掉，中间按最长公共子序列），差异映射到 run 上：没改的字留在原来的 run
//!   里；插入的字跟旁边的字同一个格式；粗、斜、下划线变了的地方才拆 run，别的属性照抄。
//! - 新文字的写法和「读」的一样（`# ` 标题、`- ` / `1. ` 列表、`**粗**`、`*斜*`、`<u>下划线</u>`）。标题级别、
//!   列表从文档自己的样式和附近的列表段取；空行在这一段后面加段（照抄段落属性，不带分节符）；空文字删段。
//! - 段内的制表符、换行（它们不在 run 的字里）变了的那一处不改。
//!
//! 和 Pomelo 不同的（`docs/decisions.md`「润色写回」）：
//!
//! - 编号是「读」的段落编号（表格格子里的段也编），每处改动带 `starts_with`，开头对不上就不改（`para_mismatch`）。
//! - 一批改动里不行的那几处不改、列出原因，别的照改（站主 2026-11-30 定）；全都不行才不交文件（由调用方定）。
//!   一段里的一处改到引文、制表符或换行，只这一处不改，这一段别的改动照做。
//! - 表格格子、脚注尾注、页眉页脚里的段只改字和粗斜下划线：不加段、不删段、不改标题列表，空文字是把字删光
//!   （站主 2026-11-30 定）。
//! - 引文、交叉引用这类段内的域，Pith 的引文内容控件，里面的字按原字节不动，碰到就不改那一处。
//! - 改标题、列表时段落自己的分节符留着（Pomelo 会把它丢掉）。
//!
//! 写法：用 roxmltree（和「读」同一个解析器）找每个字在部件原文里的字节位置，按位置替换，没改的字节原样；
//! 写出前用「读」把新文件读回来，逐段比对，再用 `verify::story_of` 比域代码、修订、公式、书签、结构数量。
//! 核对不过不交文件（`verify_failed`）。
//!
//! 写成 Word 的修订（`apply_with` 带 `track`）：求差照上面，写法在 `edit_track.rs`，核对在 `verify/track.rs`
//! （「全部接受」「全部拒绝」两种看法）。不带 `track` 时和以前逐字节一样。
//!
//! 带行内公式的段：公式是段里不能动、不占字的一处（`place_formulas`、`retext_with`），删、改、挪公式的
//! 那一处不改，别的照改；核对时另读回每段公式的个数、LaTeX、位置（`check_math`）。

use std::collections::{BTreeMap, HashMap, HashSet};

use engine_core::Cancel;
use roxmltree::{Document as Tree, Node};
use serde::{Deserialize, Serialize};

use crate::document::Document;
use crate::outline;
use crate::patch::{
    Analyzed, Flags, PPR_ORDER, Patch, Rels, Run, Slot, child, esc, is, props, runs_for, splice,
    starts_ok, wval,
};
use crate::read::{Container, HeaderKind, ListKind, Para, Reading};
use crate::verify;
use crate::verify::track::{self as verify_track, PartWant, Scope, Want};
use crate::{Error, NS_R, NS_W, Result};

#[path = "edit_track.rs"]
mod track;

/// 改哪里
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum In {
    /// 正文（含表格格子；段落编号是全文的）
    #[default]
    Body,
    Footnote,
    Endnote,
    Header,
    Footer,
}

/// 一处改动：哪一段（段落编号 + 开头几个字）改成什么。
///
/// - 正文：`para` 是「读」的段落编号（表格里的也编）。
/// - 脚注、尾注：`note` 是第几条（和读出的「脚注 N」一样），或者 `id`（「读」的 `container` 里的 `w:id`），
///   `para` 是这一条里的第几段（从 1 起）。
/// - 页眉、页脚：`section` 是第几节（读出的「第 1–2 节页眉」里任一节都行，默认 1），`kind` 是 `default`（默认）、
///   `first`（首页）、`even`（偶数页），`para` 是这个页眉页脚里的第几段。
/// - `text`：新的文字，写法和「读」的一样；空的是删段（格子、脚注、页眉里是把字删光）；空行是在后面加段。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    #[serde(rename = "in", default)]
    pub place: In,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<HeaderKind>,
    pub para: usize,
    /// 这一段开头的几个字（照「读」给的，带不带格式标记都行）；空的不核对
    #[serde(default)]
    pub starts_with: String,
    pub text: String,
}

impl Edit {
    /// 正文第 `para` 段改成 `text`
    pub fn body(para: usize, starts_with: impl Into<String>, text: impl Into<String>) -> Edit {
        Edit {
            place: In::Body,
            note: None,
            id: None,
            section: None,
            kind: None,
            para,
            starts_with: starts_with.into(),
            text: text.into(),
        }
    }

    /// 「读」给的一段改成 `text`：位置照它的 `container` 和 `para`，开头照它的前 8 个字（App 接线用）。
    /// 批注里的段不能改，交回的改动会被拒绝。
    pub fn for_para(p: &Para, text: impl Into<String>) -> Edit {
        let mut e = Edit::body(p.para, p.text.chars().take(8).collect::<String>(), text);
        match p.container {
            Container::Body | Container::Table { .. } | Container::TextBox => {}
            Container::Footnote { id } | Container::Endnote { id } => {
                e.place = if matches!(p.container, Container::Footnote { .. }) {
                    In::Footnote
                } else {
                    In::Endnote
                };
                e.id = Some(id);
            }
            Container::Header { section, kind } | Container::Footer { section, kind } => {
                e.place = if matches!(p.container, Container::Header { .. }) {
                    In::Header
                } else {
                    In::Footer
                };
                e.section = Some(section);
                e.kind = Some(kind);
            }
            Container::Comment { .. } => e.para = 0,
        }
        e
    }
}

/// 改了的一段
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Changed {
    /// 第几处改动（`edits` 里的下标，从 0 起）
    pub edit: usize,
    /// 给人看的位置，和「读」一样
    pub label: String,
    #[serde(rename = "in")]
    pub place: In,
    pub para: usize,
    /// 在后面加了几段
    pub added: usize,
    /// 整段删了
    pub deleted: bool,
    /// 有几处没改（原因在 `rejected` 里）
    pub partial: bool,
}

/// 没改的一处
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Rejected {
    /// 第几处改动（`edits` 里的下标，从 0 起）
    pub edit: usize,
    pub label: String,
    #[serde(rename = "in")]
    pub place: In,
    pub para: usize,
    /// `para_mismatch`、`not_editable`、`bad_range`
    pub kind: &'static str,
    pub why: String,
}

/// 改的结果
#[derive(Clone, Debug, Serialize)]
pub struct Edited {
    /// 新文件；一处都没改时是原来的包原样写出
    #[serde(skip)]
    pub bytes: Vec<u8>,
    pub changed: Vec<Changed>,
    pub rejected: Vec<Rejected>,
    /// 改了的部件
    pub parts: Vec<String>,
    /// 写成了 Word 的修订
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub tracked: bool,
    /// 写成修订时写了几处
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revisions: Option<Revisions>,
    /// 给模型的提醒：文档开着修订却直接改了、写成修订以后这几段下次改不了
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// 写成修订时写了几处
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Revisions {
    /// 插入的字（`w:ins`）
    pub inserted: usize,
    /// 删除的字（`w:del`）
    pub deleted: usize,
    /// 格式（粗斜下划线 `w:rPrChange`、标题列表 `w:pPrChange`）
    pub format: usize,
    /// 加的段（段落标记标插入）
    pub paras_added: usize,
    /// 删的段（段落标记标删除，接受以后才消失）
    pub paras_deleted: usize,
}

impl Revisions {
    fn add(&mut self, o: Revisions) {
        self.inserted += o.inserted;
        self.deleted += o.deleted;
        self.format += o.format;
        self.paras_added += o.paras_added;
        self.paras_deleted += o.paras_deleted;
    }
}

/// 怎么改
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// 写成 Word 的修订（作者、时间）；None 是直接改（和以前一样）
    pub track: Option<Track>,
}

/// 修订的作者和时间
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Track {
    /// 作者：最长 60 字，不能有 XML 不允许的控制字符
    pub author: String,
    /// 时间：`2026-12-08T03:04:05Z` 这样的 UTC 时间（工具包传现在的，见 `utc_now`）
    pub date: String,
}

/// 修订作者最长几个字
pub const AUTHOR_MAX: usize = 60;

impl Track {
    /// 时间是现在的 UTC 时间
    pub fn now(author: impl Into<String>) -> Track {
        Track {
            author: author.into(),
            date: utc_now(),
        }
    }

    /// 作者、时间合不合规矩（`apply_with` 先查；工具包在读文件前也查）
    pub fn validate(&self) -> Result<()> {
        let n = self.author.chars().count();
        if self.author.trim().is_empty() || n > AUTHOR_MAX {
            return Err(Error::BadArgs(format!(
                "修订的作者要写 1–{AUTHOR_MAX} 个字，现在是 {n} 个"
            )));
        }
        // 制表符、换行在属性里会被解析器规整成空格，读回来的作者就对不上了
        if !self
            .author
            .chars()
            .all(|c| crate::xml::xml_char(c) && !matches!(c, '\t' | '\n' | '\r'))
        {
            return Err(Error::BadArgs(
                "修订的作者里有制表符、换行或控制字符，去掉再试".into(),
            ));
        }
        if !date_ok(&self.date) {
            return Err(Error::BadArgs(
                "修订的时间要写成 2026-12-08T03:04:05Z 这样".into(),
            ));
        }
        Ok(())
    }
}

/// `2026-12-08T03:04:05Z` 这样的 UTC 时间：形状对，月、日（按年份算闰年）、时、分、秒都在范围里
fn date_ok(s: &str) -> bool {
    let shape = s.len() == 20
        && s.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            10 => b == b'T',
            13 | 16 => b == b':',
            19 => b == b'Z',
            _ => b.is_ascii_digit(),
        });
    if !shape {
        return false;
    }
    let num = |a: usize, b: usize| s[a..b].parse::<u32>().unwrap_or(u32::MAX);
    let (y, m, d) = (num(0, 4), num(5, 7), num(8, 10));
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&d) && num(11, 13) < 24 && num(14, 16) < 60 && num(17, 19) < 60
}

/// 现在的 UTC 时间，写成 `2026-12-08T03:04:05Z`
pub fn utc_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    utc_of(secs)
}

/// 从 1970-01-01 起的秒数 → `2026-12-08T03:04:05Z`（Howard Hinnant 的 civil_from_days）
pub(crate) fn utc_of(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rest = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

/// 照 `edits` 改，交回新文件的字节和报告。编号都按改之前的文档算。直接改，不写成修订（同 `apply_with` 不带 `track`）。
///
/// 不行的那几处不改、写进 `rejected`；一处都没改成时 `changed` 是空的（工具包这时报错、不交文件）。
/// 写出前独立核对，不过就报 `VerifyFailed`。
pub fn apply(doc: &Document, edits: &[Edit]) -> Result<Edited> {
    apply_with(doc, edits, &Options::default())
}

/// 同 `apply`，`opts.track` 给了就写成 Word 的修订（设计稿 §5「写成修订」）：删掉的字包进 `w:del`、
/// 插入的字包进 `w:ins`，格式变了记 `w:rPrChange` / `w:pPrChange`，加段、删段标在段落标记上。写出前用另一条路
/// 核对「全部接受」是要改成的、「全部拒绝」是原文（`verify::track`）。不带 `track` 时和 `apply` 逐字节一样
pub fn apply_with(doc: &Document, edits: &[Edit], opts: &Options) -> Result<Edited> {
    apply_cancellable(doc, edits, opts, &Cancel::new())
}

/// 同 [`apply_with`]，逐处、逐部件查 `cancel`（工具包用）：取消了报 `Cancelled`，不交文件
pub fn apply_cancellable(
    doc: &Document,
    edits: &[Edit],
    opts: &Options,
    cancel: &Cancel,
) -> Result<Edited> {
    cancel.check()?;
    if let Some(t) = &opts.track {
        t.validate()?;
    }
    let reading = crate::patch::read_all(doc)?;
    let pkg = doc.package();
    let main = doc.main_part().to_string();
    let main_src = pkg.get_str(&main)?;
    let main_tree = outline::parse(&main_src).map_err(|e| e.in_part(&main))?;
    let rels = Rels::of(doc, &main);
    let styles = DocStyles::load(doc, &rels)?;
    let w = main_tree
        .root_element()
        .lookup_prefix(NS_W)
        .unwrap_or("w")
        .to_string();
    let mut writer = opts.track.as_ref().map(|t| track::Writer::new(pkg, &w, t));
    let mut revs = Revisions::default();

    // 每处改动落到哪个部件的哪一段
    let mut rejected: Vec<Rejected> = Vec::new();
    let mut targets: Vec<Target> = Vec::new();
    let mut seen: HashSet<(String, Locator)> = HashSet::new();
    for (i, e) in edits.iter().enumerate() {
        cancel.check()?;
        let t = match resolve(e, &reading, &main_tree, &main, &rels) {
            Ok(t) => t,
            Err(r) => {
                rejected.push(Rejected { edit: i, ..r });
                continue;
            }
        };
        let reject = |kind, why: String| Rejected {
            edit: i,
            label: t.info.label.clone(),
            place: e.place,
            para: e.para,
            kind,
            why,
        };
        // 和读出来的一样：不用改（空白段原样写回不算删段，标题开头的空格也不丢；同一个页眉部件「读」列两次也不算重复）
        if e.text == t.info.text {
            continue;
        }
        if !seen.insert((t.part.clone(), t.loc.clone())) {
            rejected.push(reject(
                "not_editable",
                format!("{}给了两处改动，只按第一处改", t.info.label),
            ));
            continue;
        }
        if !starts_ok(&t.info, &e.starts_with) {
            rejected.push(reject(
                "para_mismatch",
                format!(
                    "{}的开头对不上：现在是「{}」，重新读一下再改",
                    t.info.label,
                    outline::snippet(&t.info.text, 20)
                ),
            ));
            continue;
        }
        if t.info.copy {
            rejected.push(reject(
                "not_editable",
                format!(
                    "{}是兼容副本（Word 给旧版本留的同一份内容），改它的正本",
                    t.info.label
                ),
            ));
            continue;
        }
        if let Some(why) = t.info.fixed.filter(|f| *f != "空段") {
            let why = if why == "修订" {
                format!(
                    "{}有没处理的修订，先用 word_revise 接受或拒绝",
                    t.info.label
                )
            } else {
                format!("{}不能改：{why}", t.info.label)
            };
            rejected.push(reject("not_editable", why));
            continue;
        }
        targets.push(Target { edit: i, ..t });
    }

    // 一个部件一个部件地改
    let mut by_part: BTreeMap<String, Vec<Target>> = BTreeMap::new();
    for t in targets {
        by_part.entry(t.part.clone()).or_default().push(t);
    }
    let mut changed: Vec<Changed> = Vec::new();
    let mut new_parts: Vec<(String, String)> = Vec::new();
    // 核对用：每个改了的部件，每一段读回来应该是什么
    let mut expect: Vec<Expect> = Vec::new();
    for (part, list) in by_part {
        cancel.check()?;
        let owned;
        let src: &str = if part == main {
            &main_src
        } else {
            owned = pkg.get_str(&part)?;
            &owned
        };
        let tree = if part == main {
            None
        } else {
            Some(outline::parse(src).map_err(|e| e.in_part(&part))?)
        };
        let tree_ref = tree.as_ref().unwrap_or(&main_tree);
        let mut patches: Vec<Patch> = Vec::new();
        let mut deletions: Vec<Patch> = Vec::new();
        let mut part_expect: HashMap<Locator, Outcome> = HashMap::new();
        for t in &list {
            cancel.check()?;
            let e = &edits[t.edit];
            let Some(p) = t.loc.node(tree_ref) else {
                rejected.push(Rejected {
                    edit: t.edit,
                    label: t.info.label.clone(),
                    place: e.place,
                    para: e.para,
                    kind: "bad_range",
                    why: format!("{}找不到", t.info.label),
                });
                continue;
            };
            let ctx = Ctx {
                src,
                w: &w,
                styles: &styles,
                reading: &reading,
                main_tree: &main_tree,
                main_src: &main_src,
                text_only: t.text_only,
            };
            let planned = match writer.as_mut() {
                Some(wr) => track::plan(&ctx, p, &t.info, &e.text, wr),
                None => plan(&ctx, p, &t.info, &e.text),
            };
            match planned {
                Err(why) => rejected.push(Rejected {
                    edit: t.edit,
                    label: t.info.label.clone(),
                    place: e.place,
                    para: e.para,
                    kind: "not_editable",
                    why,
                }),
                Ok(pl) => {
                    for why in &pl.skipped {
                        rejected.push(Rejected {
                            edit: t.edit,
                            label: t.info.label.clone(),
                            place: e.place,
                            para: e.para,
                            kind: "not_editable",
                            why: format!("{}{why}，这一处没改", t.info.label),
                        });
                    }
                    if pl.patches.is_empty() {
                        continue;
                    }
                    if pl.outcome.deleted {
                        deletions.extend(pl.patches.iter().cloned());
                    }
                    revs.add(pl.revs);
                    patches.extend(pl.patches);
                    changed.push(Changed {
                        edit: t.edit,
                        label: t.info.label.clone(),
                        place: e.place,
                        para: e.para,
                        added: pl.outcome.added.len(),
                        deleted: pl.outcome.deleted,
                        partial: !pl.skipped.is_empty(),
                    });
                    part_expect.insert(t.loc.clone(), pl.outcome);
                }
            }
        }
        if patches.is_empty() {
            continue;
        }
        let new_src = splice(src, patches);
        expect.push(Expect {
            part: part.clone(),
            old: src.to_string(),
            old_without_deleted: splice(src, deletions),
            outcomes: part_expect,
            list,
        });
        new_parts.push((part, new_src));
    }
    changed.sort_by_key(|c| c.edit);
    rejected.sort_by_key(|r| r.edit);

    let mut out = pkg.clone();
    for (name, xml) in &new_parts {
        out.set(name, xml.clone().into_bytes());
    }
    cancel.check()?;
    let bytes = out.write()?;
    if !new_parts.is_empty() {
        match &opts.track {
            None => check(doc, &bytes, &reading, &expect, &new_parts),
            Some(t) => check_tracked(doc, &bytes, &reading, &expect, &revs, t),
        }
        .map_err(Error::VerifyFailed)?;
    }
    let mut warnings = Vec::new();
    match &opts.track {
        None if tracking_on(doc, &rels) => {
            warnings.push("这份文档开着修订，这次是直接改的；要留痕写 track: true".to_string())
        }
        Some(_) if !changed.is_empty() => warnings.push(
            "写成修订的这几段带了修订：在 Word 里接受或拒绝以前，word_edit 改不了它们".to_string(),
        ),
        _ => {}
    }
    let tracked = opts.track.is_some();
    Ok(Edited {
        bytes,
        changed,
        rejected,
        parts: new_parts.into_iter().map(|(n, _)| n).collect(),
        tracked,
        revisions: tracked.then_some(revs),
        warnings,
    })
}

/// 文档自己开着「修订」（`settings.xml` 里的 `w:trackRevisions`）
fn tracking_on(doc: &Document, rels: &Rels) -> bool {
    let part = rels.by_type("settings").unwrap_or("word/settings.xml");
    let Ok(xml) = doc.package().get_str(part) else {
        return false;
    };
    let Ok(tree) = verify::parse(&xml) else {
        return false;
    };
    tree.descendants()
        .filter(|n| is(n, "trackRevisions"))
        .any(|n| crate::patch::on(n))
}

// ---------- 改到哪 ----------

/// 一段在部件里的位置
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Locator {
    /// 正文：第几段（从 0 起，和「读」的编号差 1）
    Body(usize),
    /// 脚注、尾注：`w:id` 和这一条里的第几段（从 0 起）
    Note { endnote: bool, id: String, k: usize },
    /// 页眉页脚部件里的第几段（从 0 起）
    Part(usize),
}

impl Locator {
    fn node<'a, 'i>(&self, tree: &'a Tree<'i>) -> Option<Node<'a, 'i>> {
        match self {
            Locator::Body(i) => {
                let body = tree.descendants().find(|n| is(n, "body"))?;
                body.descendants().filter(|n| is(n, "p")).nth(*i)
            }
            Locator::Note { endnote, id, k } => {
                let tag = if *endnote { "endnote" } else { "footnote" };
                let note = tree
                    .descendants()
                    .find(|n| is(n, tag) && n.attribute((NS_W, "id")) == Some(id.as_str()))?;
                note.descendants().filter(|n| is(n, "p")).nth(*k)
            }
            Locator::Part(k) => tree.descendants().filter(|n| is(n, "p")).nth(*k),
        }
    }
}

struct Target {
    edit: usize,
    part: String,
    loc: Locator,
    info: Para,
    /// 表格格子、脚注、页眉页脚：只改字和粗斜下划线
    text_only: bool,
}

fn bad_range(e: &Edit, label: String, why: String) -> Rejected {
    Rejected {
        edit: 0,
        label,
        place: e.place,
        para: e.para,
        kind: "bad_range",
        why,
    }
}

/// 一处改动 → 部件、段、「读」给的这一段
fn resolve(
    e: &Edit,
    reading: &Reading,
    main_tree: &Tree,
    main: &str,
    rels: &Rels,
) -> std::result::Result<Target, Rejected> {
    match e.place {
        In::Body => {
            let label = format!("第 {} 段", e.para);
            if e.para == 0 || e.para > reading.total {
                return Err(bad_range(
                    e,
                    label,
                    format!("没有第 {} 段：正文一共 {} 段", e.para, reading.total),
                ));
            }
            let info = reading.paras[e.para - 1].clone();
            let text_only = !matches!(info.container, Container::Body);
            Ok(Target {
                edit: 0,
                part: main.to_string(),
                loc: Locator::Body(e.para - 1),
                info,
                text_only,
            })
        }
        In::Footnote | In::Endnote => {
            let endnote = e.place == In::Endnote;
            let name = if endnote { "尾注" } else { "脚注" };
            // 正文里第几次引用的是哪一条（和「读」的编号一样）
            let tag = if endnote {
                "endnoteReference"
            } else {
                "footnoteReference"
            };
            let mut order: Vec<&str> = Vec::new();
            for r in main_tree.descendants().filter(|d| is(d, tag)) {
                let id = r.attribute((NS_W, "id")).unwrap_or("");
                if !order.contains(&id) {
                    order.push(id);
                }
            }
            let (id, label) = match (e.note.filter(|n| *n > 0), e.id) {
                (Some(n), _) => match order.get(n - 1) {
                    Some(id) => (id.to_string(), format!("{name} {n}")),
                    None => {
                        return Err(bad_range(
                            e,
                            format!("{name} {n}"),
                            format!("没有{name} {n}：正文里一共引用了 {} 条", order.len()),
                        ));
                    }
                },
                (None, Some(id)) => {
                    let id = id.to_string();
                    let label = match order.iter().position(|x| *x == id) {
                        Some(k) => format!("{name} {}", k + 1),
                        None => format!("{name}（id {id}）"),
                    };
                    (id, label)
                }
                (None, None) => {
                    return Err(bad_range(
                        e,
                        name.into(),
                        format!("改{name}要写 note：第几条（和读出的「{name} N」一样）"),
                    ));
                }
            };
            let id_num: i64 = id.parse().unwrap_or(0);
            let paras: Vec<&Para> = reading
                .notes
                .iter()
                .filter(|p| match p.container {
                    Container::Footnote { id } => !endnote && id == id_num,
                    Container::Endnote { id } => endnote && id == id_num,
                    _ => false,
                })
                .collect();
            let Some(info) = paras.get(e.para.wrapping_sub(1)) else {
                let why = format!("{label}没有第 {} 段：一共 {} 段", e.para, paras.len());
                return Err(bad_range(e, label, why));
            };
            let part = rels
                .by_type(if endnote { "endnotes" } else { "footnotes" })
                .unwrap_or(if endnote {
                    "word/endnotes.xml"
                } else {
                    "word/footnotes.xml"
                })
                .to_string();
            Ok(Target {
                edit: 0,
                part,
                loc: Locator::Note {
                    endnote,
                    id,
                    k: e.para - 1,
                },
                info: (*info).clone(),
                text_only: true,
            })
        }
        In::Header | In::Footer => {
            let footer = e.place == In::Footer;
            let kind = e.kind.unwrap_or_default();
            let s = e.section.unwrap_or(1);
            let what = match (footer, kind) {
                (false, HeaderKind::Default) => "页眉",
                (false, HeaderKind::First) => "首页页眉",
                (false, HeaderKind::Even) => "偶数页页眉",
                (true, HeaderKind::Default) => "页脚",
                (true, HeaderKind::First) => "首页页脚",
                (true, HeaderKind::Even) => "偶数页页脚",
            };
            let label = format!("第 {s} 节{what}");
            let Some(body) = main_tree.descendants().find(|n| is(n, "body")) else {
                return Err(bad_range(e, label, "正文找不到".into()));
            };
            let mut sects: Vec<Node> = body
                .children()
                .filter(|c| is(c, "p"))
                .filter_map(|p| child(p, "pPr").and_then(|pp| child(pp, "sectPr")))
                .collect();
            sects.extend(child(body, "sectPr"));
            let refname = if footer {
                "footerReference"
            } else {
                "headerReference"
            };
            let part_of = |sect: Node| -> Option<String> {
                sect.children()
                    .filter(|c| is(c, refname))
                    .find(|r| {
                        let k = match r.attribute((NS_W, "type")) {
                            Some("first") => HeaderKind::First,
                            Some("even") => HeaderKind::Even,
                            _ => HeaderKind::Default,
                        };
                        k == kind
                    })
                    .and_then(|r| r.attribute((NS_R, "id")))
                    .and_then(|id| rels.by_id(id))
                    .map(str::to_string)
            };
            let Some(sect) = s.checked_sub(1).and_then(|i| sects.get(i)) else {
                return Err(bad_range(
                    e,
                    label,
                    format!("没有第 {s} 节：一共 {} 节", sects.len()),
                ));
            };
            let Some(part) = part_of(*sect) else {
                return Err(bad_range(
                    e,
                    label,
                    format!("第 {s} 节没有自己的{what}（用的是前面一节的，或者没有）"),
                ));
            };
            // 「读」把一个部件记在用它的第一节下面
            let first = sects
                .iter()
                .position(|x| part_of(*x).as_deref() == Some(part.as_str()))
                .map(|i| i + 1)
                .unwrap_or(s);
            let want = if footer {
                Container::Footer {
                    section: first,
                    kind,
                }
            } else {
                Container::Header {
                    section: first,
                    kind,
                }
            };
            let paras: Vec<&Para> = reading
                .headers
                .iter()
                .filter(|p| p.container == want)
                .collect();
            let Some(info) = paras.get(e.para.wrapping_sub(1)) else {
                return Err(bad_range(
                    e,
                    label,
                    format!(
                        "第 {s} 节{what}没有第 {} 段：一共 {} 段",
                        e.para,
                        paras.len()
                    ),
                ));
            };
            Ok(Target {
                edit: 0,
                part,
                loc: Locator::Part(e.para - 1),
                info: (*info).clone(),
                text_only: true,
            })
        }
    }
}

// ---------- 新文字的写法 ----------

/// 新文字里的一段：标题级别、列表，和每个字的格式
#[derive(Clone, Debug, PartialEq)]
struct NewPara {
    heading: u8,
    list: Option<ListKind>,
    chars: Vec<(char, Flags)>,
}

fn is_numbered(s: &str) -> bool {
    let digits = s.chars().take_while(|c| c.is_ascii_digit()).count();
    digits > 0 && (s[digits..].starts_with(". ") || s[digits..].starts_with(") "))
}

/// 去掉格式标记以后的纯文字（`starts_with` 带标记也能对上）
pub(crate) fn plain_of_marked(s: &str) -> String {
    parse_para(s).chars.iter().map(|c| c.0).collect()
}

/// 一段新文字：`# ` 标题、`- ` / `1. ` 列表、`**粗**`、`*斜*`、`<u>下划线</u>`、`\*`（照 Pomelo）
fn parse_para(s: &str) -> NewPara {
    parse_para_as(s, false)
}

/// 同上；`math`（段里有行内公式）时 `$…$` 里面不按 Markdown 解析，原样留给公式对位（「读」写的 `\*` 也认成 `*`）
fn parse_para_as(s: &str, math: bool) -> NewPara {
    let (mut heading, mut list) = (0u8, None);
    let mut rest = s;
    if let Some(r) = s
        .strip_prefix('\\')
        .filter(|r| r.starts_with('#') || r.starts_with("- ") || is_numbered(r))
    {
        rest = r;
    } else if s.starts_with('#') {
        let n = s.chars().take_while(|c| *c == '#').count();
        if (1..=9).contains(&n) && s[n..].starts_with(' ') {
            heading = n as u8;
            // 只去掉标记后的空格：标题开头的分页符、换行（读出来是「# \n标题」）要留着
            rest = s[n..].trim_start_matches(' ');
        }
    } else if let Some(r) = s.strip_prefix("- ") {
        list = Some(ListKind::Bullet);
        rest = r;
    } else if is_numbered(s) {
        list = Some(ListKind::Number);
        rest = s.split_once(' ').map_or("", |x| x.1);
    }
    let mut chars = Vec::new();
    let mut f = Flags::default();
    let cs: Vec<char> = rest.chars().collect();
    let mut i = 0;
    let mut in_math = false;
    while i < cs.len() {
        let at = |t: &str| cs[i..].iter().take(t.chars().count()).collect::<String>() == t;
        if math && cs[i] == '$' {
            in_math = !in_math;
            chars.push(('$', f));
            i += 1;
        } else if in_math {
            if cs[i] == '\\' && cs.get(i + 1) == Some(&'*') {
                chars.push(('*', f));
                i += 2;
            } else {
                chars.push((cs[i], f));
                i += 1;
            }
        } else if cs[i] == '\\' && cs.get(i + 1) == Some(&'*') {
            chars.push(('*', f));
            i += 2;
        } else if at("**") {
            f.b = !f.b;
            i += 2;
        } else if cs[i] == '*' {
            f.i = !f.i;
            i += 1;
        } else if at("<u>") {
            f.u = true;
            i += 3;
        } else if at("</u>") {
            f.u = false;
            i += 4;
        } else {
            chars.push((cs[i], f));
            i += 1;
        }
    }
    NewPara {
        heading,
        list,
        chars,
    }
}

/// 一段的新文字拆成几段（空行另起一段；原来的字里本来就有空行时不拆）。没有空行时原样一段：
/// 段末本来的换行（`<w:br/>`）不去掉（Pomelo 会去掉，改段末带换行的段就碰到换行）。`math` 见 `parse_para_as`
fn parse_new(old_plain: &[char], new: &str, split: bool, math: bool) -> Vec<NewPara> {
    let has_blank = old_plain.windows(2).any(|w| w == ['\n', '\n']);
    let pieces: Vec<&str> = if has_blank || !split || !new.contains("\n\n") {
        vec![new]
    } else {
        new.split("\n\n")
            .map(|p| p.trim_matches('\n'))
            .filter(|p| !p.trim().is_empty())
            .collect()
    };
    pieces.into_iter().map(|p| parse_para_as(p, math)).collect()
}

// ---------- 求差 ----------

#[derive(Debug, Clone, Copy, PartialEq)]
enum Op {
    Keep(usize),
    Del(usize),
    /// 插在旧的第几个字前面（等于长度是插在最后）
    Ins(usize, char),
}

/// 按字求差：前后相同的部分去掉，中间按最长公共子序列（太大就整段换掉）。照 Pomelo。
fn diff(old: &[char], new: &[char]) -> Vec<Op> {
    let pre = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let suf = old[pre..]
        .iter()
        .rev()
        .zip(new[pre..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let (o, n) = (&old[pre..old.len() - suf], &new[pre..new.len() - suf]);
    let mut ops: Vec<Op> = (0..pre).map(Op::Keep).collect();
    if o.len() * n.len() > 4_000_000 {
        ops.extend((0..o.len()).map(|i| Op::Del(pre + i)));
        ops.extend(n.iter().map(|c| Op::Ins(pre + o.len(), *c)));
    } else {
        let w = n.len() + 1;
        let mut t = vec![0u16; (o.len() + 1) * w];
        for i in (0..o.len()).rev() {
            for j in (0..n.len()).rev() {
                t[i * w + j] = if o[i] == n[j] {
                    t[(i + 1) * w + j + 1] + 1
                } else {
                    t[(i + 1) * w + j].max(t[i * w + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < o.len() || j < n.len() {
            if i < o.len() && j < n.len() && o[i] == n[j] {
                ops.push(Op::Keep(pre + i));
                i += 1;
                j += 1;
            } else if j < n.len() && (i == o.len() || t[i * w + j + 1] >= t[(i + 1) * w + j]) {
                ops.push(Op::Ins(pre + i, n[j]));
                j += 1;
            } else {
                ops.push(Op::Del(pre + i));
                i += 1;
            }
        }
    }
    ops.extend((old.len() - suf..old.len()).map(Op::Keep));
    ops
}

/// 同一处插入的两截借用了原文的空格时，把原空格移到差异的边缘。
/// 只有边缘正好有同样的空格才重排，接受和拒绝看到的字都不变。
fn align_insertions(old: &[char], ops: &mut [Op], editable: impl Fn(usize) -> bool) {
    let is_insert = |op: &Op| matches!(op, Op::Ins(..));
    let mut i = 0;
    while i < ops.len() {
        let left_end = i + ops[i..].iter().take_while(|op| is_insert(op)).count();
        if left_end == i {
            i += 1;
            continue;
        }
        let spaces_end = left_end + ops[left_end..].iter().take_while(|op| {
            matches!(op, Op::Keep(k) if editable(*k) && old[*k].is_whitespace() && !old[*k].is_control())
        }).count();
        let right_end = spaces_end
            + ops[spaces_end..]
                .iter()
                .take_while(|op| is_insert(op))
                .count();
        if left_end == spaces_end || spaces_end == right_end {
            i = left_end;
            continue;
        }
        let start = match ops[left_end] {
            Op::Keep(k) => k,
            _ => unreachable!(),
        };
        let end = start + spaces_end - left_end;
        let spaces = &old[start..end];
        let chars: Vec<_> = ops[i..right_end]
            .iter()
            .map(|op| match *op {
                Op::Ins(_, ch) => ch,
                Op::Keep(k) => old[k],
                Op::Del(_) => unreachable!(),
            })
            .collect();
        if chars.starts_with(spaces) {
            ops[i..i + spaces.len()]
                .iter_mut()
                .zip(start..end)
                .for_each(|(op, k)| *op = Op::Keep(k));
            ops[i + spaces.len()..right_end]
                .iter_mut()
                .zip(&chars[spaces.len()..])
                .for_each(|(op, &ch)| *op = Op::Ins(end, ch));
            i += spaces.len();
            continue;
        } else if chars.ends_with(spaces) {
            let split = right_end - spaces.len();
            ops[i..split]
                .iter_mut()
                .zip(&chars)
                .for_each(|(op, &ch)| *op = Op::Ins(start, ch));
            ops[split..right_end]
                .iter_mut()
                .zip(start..end)
                .for_each(|(op, k)| *op = Op::Keep(k));
        }
        i = right_end;
    }
}

// ---------- 行内公式 ----------

/// 段里的一个行内公式：前面有几个字、LaTeX 的记号、`m:oMath` 的字节范围
#[derive(Clone, Debug)]
pub(crate) struct Formula {
    pub(crate) at: usize,
    pub(crate) toks: Vec<String>,
    pub(crate) range: (usize, usize),
}

/// 公式 i 在求差里的记号（第 15、16 号私用平面，「读」不让这样的段改）；对不上的 `$…$` 是 `FOREIGN`
fn sentinel(i: usize) -> char {
    char::from_u32(0xF0000 + i as u32).unwrap_or(FOREIGN)
}

const FOREIGN: char = '\u{10FFFD}';

fn sentinel_of(c: char) -> Option<usize> {
    let v = c as u32;
    (0xF0000..0x10FFFD)
        .contains(&v)
        .then(|| (v - 0xF0000) as usize)
}

fn is_marker(c: char) -> bool {
    c >= '\u{F0000}'
}

/// 段里的行内公式，按先后（「读」认成能改的段才有：`fixed` 是 None 时段里的公式都是直接在段落下的行内公式）
fn formulas_of(p: Node) -> Vec<Formula> {
    let spots = crate::read::math_spots(p);
    let nodes: Vec<Node> = crate::math::own(p)
        .into_iter()
        .filter_map(|f| match f {
            crate::math::Own::Omml { node, .. } => Some(node),
            crate::math::Own::Ole { .. } => None,
        })
        .collect();
    nodes
        .iter()
        .zip(spots)
        .map(|(n, at)| Formula {
            at,
            toks: crate::math::tokens(&crate::math::latex_of(*n).0),
            range: (n.range().start, n.range().end),
        })
        .collect()
}

fn math_delete_why(label: &str) -> String {
    format!("{label}里有公式，不能整段删（公式用 word_math_edit 删）")
}

/// 段里有公式时，新加的段里不能写 `$…$`（公式不能挪到别的段，新公式用 word_math_edit 插）
fn check_added_math(
    label: &str,
    fs: &[Formula],
    paras: &[NewPara],
) -> std::result::Result<(), String> {
    if !fs.is_empty()
        && paras
            .iter()
            .skip(1)
            .any(|p| !dollar_pairs(&p.chars).is_empty())
    {
        return Err(format!(
            "{label}新加的段里写了公式：公式不能挪到别的段，也不能在这里新写，用 word_math_edit"
        ));
    }
    Ok(())
}

/// 段里有公式时新文字的 `$` 要成对（`$…$` 只用来标公式）：落单的整处不改，不把字面的 `$` 写进去（写进去以后
/// 「读」认这一段不能改）
fn check_dollars(label: &str, fs: &[Formula], new: &str) -> std::result::Result<(), String> {
    if !fs.is_empty() && new.matches('$').count() % 2 == 1 {
        return Err(format!(
            "{label}新文字里的 `$` 落单：这一段有公式，`$…$` 只用来标公式，要照 word_read 的写法原样抄（这一段写不了字面的 `$`）"
        ));
    }
    Ok(())
}

/// 改完以后每个公式在哪、是什么
fn math_outcome(fs: &[Formula], rt: &Retext) -> Vec<(usize, Vec<String>)> {
    fs.iter()
        .zip(&rt.math_at)
        .map(|(f, at)| (*at, f.toks.clone()))
        .collect()
}

/// 新文字里成对的 `$…$`：（开头的 `$` 在第几个字，结尾的 `$` 在第几个字）
fn dollar_pairs(new: &[(char, Flags)]) -> Vec<(usize, usize)> {
    let at: Vec<usize> = new
        .iter()
        .enumerate()
        .filter(|(_, c)| c.0 == '$')
        .map(|(i, _)| i)
        .collect();
    at.as_chunks::<2>()
        .0
        .iter()
        .map(|[a, b]| (*a, *b))
        .collect()
}

/// 新文字里的公式换成记号（交给 `retext_with`）：
///
/// - 写了 `$…$`：按记号（`math::tokens`）和公式对，对上的换成那个公式的记号（同样的几个按先后），对不上的换成
///   `FOREIGN`（那一处不改）。没写到的公式在求差里是删了的，那一处不改。
/// - 一个 `$` 都没写（照 `plain` 抄的）：按公式两边的字对位：两边没改的字在新文字里还挨着，放在它们中间。公式两边
///   各一个空白、新文字里只剩一个（只删了其中一个，旁边没别的改动）：公式留在原处，删掉的那个空白补回去（不算改）。
///   别的（紧挨着的字删了、换了，两边中间插了字，两个公式之间的字变了）拿不准放哪，不放，记进 `unsure`（那一处不改，
///   原因是 `UNSURE_WHY`）。
///
/// 段首、段尾算没改的一边。新文字里本来就有记号那个范围的字的换成 `FOREIGN`
fn place_formulas(old: &[char], fs: &[Formula], new: &[(char, Flags)]) -> Placed {
    let mut unsure = vec![false; fs.len()];
    if fs.is_empty() {
        return Placed {
            chars: new.to_vec(),
            unsure,
        };
    }
    let new: Vec<(char, Flags)> = new
        .iter()
        .map(|c| if is_marker(c.0) { (FOREIGN, c.1) } else { *c })
        .collect();
    let pairs = dollar_pairs(&new);
    if new.iter().any(|c| c.0 == '$') {
        let mut used = vec![false; fs.len()];
        let mut out = Vec::new();
        let mut i = 0;
        for (s, e) in pairs {
            out.extend_from_slice(&new[i..s]);
            let inner: String = new[s + 1..e].iter().map(|c| c.0).collect();
            let toks = crate::math::tokens(&inner);
            let m = (0..fs.len()).find(|k| !used[*k] && fs[*k].toks == toks);
            if let Some(k) = m {
                used[k] = true;
            }
            out.push((m.map_or(FOREIGN, sentinel), Flags::default()));
            i = e + 1;
        }
        out.extend_from_slice(&new[i..]);
        return Placed { chars: out, unsure };
    }
    let plain: Vec<char> = new.iter().map(|c| c.0).collect();
    let ops = diff(old, &plain);
    let mut kept: Vec<Option<usize>> = vec![None; old.len()];
    // 只删了这一个字：求差里前后都是没改的字（或段首、段尾）
    let mut lone_del = vec![false; old.len()];
    let calm = |o: Option<&Op>| o.is_none_or(|o| matches!(o, Op::Keep(_)));
    let mut j = 0;
    for (n, op) in ops.iter().enumerate() {
        match *op {
            Op::Keep(k) => {
                kept[k] = Some(j);
                j += 1;
            }
            Op::Ins(..) => j += 1,
            Op::Del(k) => {
                lone_del[k] =
                    calm(n.checked_sub(1).and_then(|p| ops.get(p))) && calm(ops.get(n + 1));
            }
        }
    }
    // 一组挨着的公式（前面的字数一样）放在一处：（新文字里第几个字前面，补回的空白，公式）
    let mut spots: Vec<(usize, Pad, Vec<usize>)> = Vec::new();
    let mut i = 0;
    while i < fs.len() {
        let k = fs[i].at;
        let mut e = i;
        while e < fs.len() && fs[e].at == k {
            e += 1;
        }
        let left = if k == 0 {
            Some(0)
        } else {
            kept[k - 1].map(|j| j + 1)
        };
        let right = if k >= old.len() {
            Some(plain.len())
        } else {
            kept[k]
        };
        // 公式两边各一个空白，只删了其中 `c` 这一个
        let merged = |c: usize| {
            k > 0
                && k < old.len()
                && old[k - 1].is_whitespace()
                && old[k].is_whitespace()
                && lone_del[c]
        };
        let spot = match (left, right) {
            (Some(l), Some(r)) if l == r => Some((l, Pad::No)),
            (None, Some(r)) if merged(k - 1) => Some((r, Pad::Before(old[k - 1], new[r].1))),
            (Some(l), None) if merged(k) => Some((l, Pad::After(old[k], new[l - 1].1))),
            _ => None,
        };
        match spot {
            Some((pos, pad)) => spots.push((pos, pad, (i..e).collect())),
            None => unsure[i..e].fill(true),
        }
        i = e;
    }
    let emit = |out: &mut Vec<(char, Flags)>, (_, pad, list): &(usize, Pad, Vec<usize>)| {
        if let Pad::Before(c, f) = pad {
            out.push((*c, *f));
        }
        out.extend(list.iter().map(|f| (sentinel(*f), Flags::default())));
        if let Pad::After(c, f) = pad {
            out.push((*c, *f));
        }
    };
    let mut out = Vec::new();
    let mut g = 0;
    for (i, c) in new.iter().enumerate() {
        while g < spots.len() && spots[g].0 == i {
            emit(&mut out, &spots[g]);
            g += 1;
        }
        out.push(*c);
    }
    for s in &spots[g..] {
        emit(&mut out, s);
    }
    Placed { chars: out, unsure }
}

/// 公式的记号放好以后的新文字（交给 `retext_with`）
struct Placed {
    chars: Vec<(char, Flags)>,
    /// 不写 `$…$` 时放不准的公式（求差里当成删了，那一处不改，原因是 `UNSURE_WHY`）
    unsure: Vec<bool>,
}

/// 公式两边的空白合成了一个时补回的那个：在公式前面还是后面，字和格式
#[derive(Clone, Copy)]
enum Pad {
    No,
    Before(char, Flags),
    After(char, Flags),
}

/// 字差落到节点上的结果
struct Retext {
    /// 每个 `w:t` 节点新的字和格式
    nodes: Vec<Vec<(char, Flags)>>,
    /// 放不进已有 `w:t` 的字：在哪个字节位置新写 run（位置，字）
    loose: Vec<(usize, Vec<(char, Flags)>)>,
    /// 没改的几处（原因）
    skipped: Vec<String>,
    /// 改完以后这一段的纯文字
    plain: String,
    /// 改完以后每个字的格式（和 `plain` 一样长；写成修订时核对「全部接受」用）
    flags: Vec<Flags>,
    /// 每个 `w:t` 节点里每个字留下时的格式（None：删了）；写成修订时用
    kept: Vec<Vec<Option<Flags>>>,
    /// 每个 `w:t` 节点里插入的字：（插在第几个字前面，字，格式）；写成修订时用
    inserts: Vec<Vec<(usize, char, Flags)>>,
    /// 每个公式改完以后前面有几个字
    math_at: Vec<usize>,
}

/// 求差里的一步，下标都是原来的字（`a.plain`）的
#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    Keep(usize),
    Del(usize),
    /// 插在原来的第几个字前面；紧挨着公式的记着挨着哪个、在它哪边
    Ins(usize, char, Near),
    /// 公式 i 留着
    KeepF(usize),
    /// 公式 i 没了（这一处不改）
    DelF(usize),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Near {
    No,
    /// 紧跟在公式 i 后面
    After(usize),
    /// 紧挨在公式 i 前面
    Before(usize),
}

const MATH_WHY: &str = "改到了公式（公式不能在这里改，用 word_math_edit）";

/// 写的 `$…$` 和段里哪个公式都对不上
const FOREIGN_WHY: &str =
    "写的 `$…$` 和段里的公式对不上：公式要照 word_read 的写法原样抄（改公式用 word_math_edit）";

/// 不写 `$…$` 时改动挨着公式，拿不准公式放哪
const UNSURE_WHY: &str = "这一段有公式，改动挨着公式：请照 word_read 的写法把 `$…$` 抄在新文字里该在的位置（公式本身用 word_math_edit 改）";

/// 字差映射到节点。改到制表符、换行、不能动的几处的那一处（连着的一串改动）不改，别的照改。
///
/// 段里有行内公式（`fs`）时，公式在新旧两边都是一个不占字的记号（`new` 里已经放好，见 `place_formulas`），
/// 按字求差时当成一个字；改动的那一处删了、挪了、换了公式就不改。`fs` 是空的时和不带公式的一样
fn retext_with(a: &Analyzed, placed: &Placed, fs: &[Formula], track: bool) -> Retext {
    let new = placed.chars.as_slice();
    // 旧的字加上公式的记号
    let mut old: Vec<char> = Vec::new();
    let mut real: Vec<Option<usize>> = Vec::new();
    let mut fi = 0;
    for k in 0..=a.plain.len() {
        while fi < fs.len() && fs[fi].at <= k {
            old.push(sentinel(fi));
            real.push(None);
            fi += 1;
        }
        if k < a.plain.len() {
            old.push(a.plain[k]);
            real.push(Some(k));
        }
    }
    let plain: Vec<char> = new.iter().map(|x| x.0).collect();
    // 增广下标 → 前面有几个原来的字
    let mut before = vec![0usize; old.len() + 1];
    for (i, r) in real.iter().enumerate() {
        before[i + 1] = before[i] + usize::from(r.is_some());
    }
    let mut ops = diff(&old, &plain);
    if track {
        align_insertions(&old, &mut ops, |i| {
            real[i].is_some_and(|k| a.guard[k].is_none() && matches!(a.slots[k], Slot::Text(..)))
        });
    }
    let ops: Vec<Step> = ops
        .into_iter()
        .map(|op| match op {
            Op::Keep(i) => match real[i] {
                Some(k) => Step::Keep(k),
                None => Step::KeepF(sentinel_of(old[i]).unwrap_or(0)),
            },
            Op::Del(i) => match real[i] {
                Some(k) => Step::Del(k),
                None => Step::DelF(sentinel_of(old[i]).unwrap_or(0)),
            },
            Op::Ins(i, c) => {
                let near = match (
                    i.checked_sub(1).filter(|p| real[*p].is_none()),
                    old.get(i).filter(|_| real[i].is_none()),
                ) {
                    (Some(p), _) => Near::After(sentinel_of(old[p]).unwrap_or(0)),
                    (None, Some(s)) => Near::Before(sentinel_of(*s).unwrap_or(0)),
                    (None, None) => Near::No,
                };
                Step::Ins(before[i], c, near)
            }
        })
        .collect();
    let old = &a.plain;
    let old_flags = a.char_flags();
    let kept_step = |s: &Step| matches!(s, Step::Keep(_) | Step::KeepF(_));

    // 一串连着的改动是一处；看每一处能不能改
    let mut bad: Vec<Option<String>> = vec![None; ops.len()];
    let mut skipped: Vec<String> = Vec::new();
    let mut i = 0;
    while i < ops.len() {
        if kept_step(&ops[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < ops.len() && !kept_step(&ops[i]) {
            i += 1;
        }
        let mut why: Option<String> = None;
        for op in &ops[start..i] {
            let w = match *op {
                Step::Del(k) => match (a.slots[k], a.guard[k]) {
                    (_, Some(g)) => Some(guard_why(a, g)),
                    (Slot::Fixed { .. }, None) => {
                        Some("碰到了制表符或换行（它们不在字里，没法保留格式；原样留着，旁边的字照常改）".to_string())
                    }
                    _ => None,
                },
                Step::DelF(f) if placed.unsure.get(f) == Some(&true) => {
                    Some(UNSURE_WHY.to_string())
                }
                Step::DelF(_) => Some(MATH_WHY.to_string()),
                Step::Ins(_, FOREIGN, _) => Some(FOREIGN_WHY.to_string()),
                Step::Ins(_, c, _) if is_marker(c) => Some(MATH_WHY.to_string()),
                Step::Ins(at, c, _) => {
                    if c == '\t' || c == '\n' {
                        Some("加了制表符或换行（没法保留格式；要分段就在 text 里空一行）".to_string())
                    } else {
                        match (
                            at.checked_sub(1).and_then(|k| a.guard[k]),
                            a.guard.get(at).copied().flatten(),
                        ) {
                            (Some(x), Some(y)) if x == y => Some(guard_why(a, x)),
                            _ => None,
                        }
                    }
                }
                Step::Keep(_) | Step::KeepF(_) => None,
            };
            if w.is_some() {
                why = w;
                break;
            }
        }
        if let Some(w) = why {
            if !skipped.contains(&w) {
                skipped.push(w.clone());
            }
            for b in &mut bad[start..i] {
                *b = Some(w.clone());
            }
        }
    }

    let nodes: Vec<Vec<char>> = a.nodes.iter().map(|n| n.text.chars().collect()).collect();
    let mut kept: Vec<Vec<Option<Flags>>> = nodes.iter().map(|n| vec![None; n.len()]).collect();
    let mut inserts: Vec<Vec<(usize, char, Flags)>> = vec![Vec::new(); nodes.len()];
    let mut loose: Vec<(usize, Vec<(char, Flags)>)> = Vec::new();
    let mut result = String::new();
    let mut result_flags: Vec<Flags> = Vec::new();
    let mut math_at: Vec<usize> = vec![0; fs.len()];
    let mut j = 0;
    let text_at = |k: usize| match a.slots.get(k) {
        Some(Slot::Text(n, off)) if a.guard[k].is_none() => Some((*n, *off)),
        _ => None,
    };
    for (op, bad) in ops.iter().zip(&bad) {
        match *op {
            Step::KeepF(f) => {
                math_at[f] = result_flags.len();
                j += 1;
            }
            Step::DelF(f) => math_at[f] = result_flags.len(),
            Step::Keep(k) => {
                let f = if a.guard[k].is_some() {
                    old_flags[k]
                } else {
                    new[j].1
                };
                if let Slot::Text(n, off) = a.slots[k] {
                    kept[n][off] = Some(f);
                }
                result.push(old[k]);
                result_flags.push(f);
                j += 1;
            }
            Step::Del(k) => {
                if bad.is_some() {
                    // 这一处不改：留着原来的字和格式
                    if let Slot::Text(n, off) = a.slots[k] {
                        kept[n][off] = Some(old_flags[k]);
                    }
                    result.push(old[k]);
                    result_flags.push(old_flags[k]);
                }
            }
            Step::Ins(at, c, near) => {
                let f = new[j].1;
                j += 1;
                if bad.is_some() {
                    continue;
                }
                result.push(c);
                result_flags.push(f);
                let prev = at.checked_sub(1).and_then(text_at).map(|(n, k)| (n, k + 1));
                let next = text_at(at);
                // 接在前一个字后面（它的格式）；正好在两个 run 交界、后一个的格式才是要的，就放在后一个前面。
                // 紧挨着公式的：公式后面的放在后一个字前面，公式前面的接在前一个字后面，没有就在公式外面新写 run
                let spot = match near {
                    Near::After(fi) => {
                        match next.filter(|_| !fs[fi + 1..].iter().any(|g| g.at == at)) {
                            Some(nx) => Ok(nx),
                            None => Err(fs[fi].range.1),
                        }
                    }
                    Near::Before(fi) => match prev.filter(|_| at > 0) {
                        Some(p) => Ok(p),
                        None => Err(fs[fi].range.0),
                    },
                    Near::No => match (prev, next) {
                        (Some(p), Some(nx))
                            if p.1 == nodes[p.0].len()
                                && nx.1 == 0
                                && a.node_flags(p.0) != f
                                && a.node_flags(nx.0) == f =>
                        {
                            Ok(nx)
                        }
                        (Some(p), _) => Ok(p),
                        (None, Some(nx)) => Ok(nx),
                        (None, None) => Err(loose_spot(a, at)),
                    },
                };
                match spot {
                    Ok((n, k)) => inserts[n].push((k, c, f)),
                    Err(pos) => {
                        // 前后都不是能改的字：在前一个元素（制表符、引文、公式……）后面，或后一个前面，新写一个 run
                        match loose.last_mut() {
                            Some((p, list)) if *p == pos => list.push((c, f)),
                            _ => loose.push((pos, vec![(c, f)])),
                        }
                    }
                }
            }
        }
    }
    let new_nodes = nodes
        .iter()
        .enumerate()
        .map(|(n, chars)| {
            let mut out = Vec::new();
            for (k, ch) in chars.iter().enumerate() {
                out.extend(inserts[n].iter().filter(|x| x.0 == k).map(|x| (x.1, x.2)));
                if let Some(f) = kept[n][k] {
                    out.push((*ch, f));
                }
            }
            out.extend(
                inserts[n]
                    .iter()
                    .filter(|x| x.0 == chars.len())
                    .map(|x| (x.1, x.2)),
            );
            out
        })
        .collect();
    Retext {
        nodes: new_nodes,
        loose,
        skipped,
        plain: result,
        flags: result_flags,
        kept,
        inserts,
        math_at,
    }
}

fn guard_why(a: &Analyzed, g: usize) -> String {
    let r = &a.regions[g];
    let shown = outline::snippet(&r.shown, 30);
    if shown.is_empty() {
        format!("改到了{}（里面的字不能动）", r.kind)
    } else {
        format!("改到了{}「{shown}」（里面的字要原样留着）", r.kind)
    }
}

/// 第 `at` 个字前面新写 run 的字节位置：前一个字所在的元素后面，没有就后一个字的元素前面，都没有就段落末尾
fn loose_spot(a: &Analyzed, at: usize) -> usize {
    let owner_end = |k: usize| match (a.guard[k], a.slots[k]) {
        (Some(g), _) => a.regions[g].end,
        (None, Slot::Fixed { run, at }) => a.runs.get(run).map_or(at.1, |r| r.range.1),
        (None, Slot::Text(n, _)) => a
            .runs
            .get(a.nodes[n].run)
            .map_or(a.nodes[n].tag.0, |r| r.range.1),
    };
    let owner_start = |k: usize| match (a.guard[k], a.slots[k]) {
        (Some(g), _) => a.regions[g].start,
        (None, Slot::Fixed { run, at }) => a.runs.get(run).map_or(at.0, |r| r.range.0),
        (None, Slot::Text(n, _)) => a
            .runs
            .get(a.nodes[n].run)
            .map_or(a.nodes[n].tag.0, |r| r.range.0),
    };
    if let Some(k) = at.checked_sub(1) {
        owner_end(k)
    } else if at < a.slots.len() {
        owner_start(at)
    } else {
        para_end(a)
    }
}

/// 没有字的段落里新写的字放在哪（照 Pomelo）：段落属性后面，没有就紧跟开始标签（自闭合的 `<w:p/>` 另说，见 `plan`）
fn para_end(a: &Analyzed) -> usize {
    a.ppr.map_or(a.open.1, |r| r.1)
}

// ---------- 文档的样式 ----------

/// 文档自己的样式：标题 N 的样式 ID、「List Paragraph」
struct DocStyles {
    headings: Vec<(u8, String)>,
    list_style: Option<String>,
}

impl DocStyles {
    fn load(doc: &Document, rels: &Rels) -> Result<DocStyles> {
        let mut out = DocStyles {
            headings: Vec::new(),
            list_style: None,
        };
        let part = rels.by_type("styles").unwrap_or("word/styles.xml");
        let Ok(xml) = doc.package().get_str(part) else {
            return Ok(out);
        };
        let tree = outline::parse(&xml).map_err(|e| e.in_part(part))?;
        for st in tree.descendants().filter(|n| is(n, "style")) {
            let (Some(id), Some(name)) = (
                st.attribute((NS_W, "styleId")),
                child(st, "name").and_then(wval),
            ) else {
                continue;
            };
            let name = name.to_lowercase();
            if let Some(n) = name
                .strip_prefix("heading ")
                .and_then(|n| n.parse::<u8>().ok())
            {
                out.headings.push((n, id.to_string()));
            } else if name == "list paragraph" {
                out.list_style = Some(id.to_string());
            }
        }
        Ok(out)
    }

    fn heading_id(&self, level: u8) -> Option<String> {
        self.headings
            .iter()
            .find(|(n, _)| *n == level)
            .map(|(_, id)| id.clone())
    }
}

// ---------- 一段怎么改 ----------

struct Ctx<'a, 'i> {
    src: &'a str,
    w: &'a str,
    styles: &'a DocStyles,
    reading: &'a Reading,
    main_tree: &'a Tree<'i>,
    main_src: &'a str,
    text_only: bool,
}

/// 一段改完以后读回来应该是什么
#[derive(Clone, Debug, Default)]
struct Outcome {
    deleted: bool,
    /// 这一段的纯文字、标题级别、列表
    plain: String,
    heading: Option<u8>,
    list: Option<Option<ListKind>>,
    /// 后面加的几段：（纯文字、标题级别、列表）
    added: Vec<(String, u8, Option<ListKind>)>,
    /// 这一段改完以后每个字和格式（写成修订时核对「全部接受」用）
    chars: Vec<(char, Flags)>,
    /// 后面加的几段每个字和格式
    added_chars: Vec<Vec<(char, Flags)>>,
    /// 这一段的行内公式改完以后：（前面有几个字，LaTeX 的记号）
    math: Vec<(usize, Vec<String>)>,
}

struct Planned {
    patches: Vec<Patch>,
    skipped: Vec<String>,
    outcome: Outcome,
    /// 写成修订时写了几处
    revs: Revisions,
}

/// 一段的段落属性照 `para` 改（标题级别、列表），用文档自己的样式；`numpr` 是要照着的列表编号。
/// `keep_sect`：留着分节符（这一段自己）；后面新加的段不带
fn para_props(
    ctx: &Ctx,
    a: &Analyzed,
    was: (u8, Option<ListKind>),
    para: &NewPara,
    numpr: &dyn Fn(ListKind) -> Option<String>,
    keep_sect: bool,
) -> std::result::Result<String, String> {
    let kids = para_kids(ctx, a, was, para, numpr, keep_sect)?;
    Ok(props(ctx.w, "pPr", kids, PPR_ORDER))
}

/// 同上，交回段落属性的子元素（本地名，原文），写成修订时还要往里加东西
fn para_kids(
    ctx: &Ctx,
    a: &Analyzed,
    was: (u8, Option<ListKind>),
    para: &NewPara,
    numpr: &dyn Fn(ListKind) -> Option<String>,
    keep_sect: bool,
) -> std::result::Result<Vec<(String, String)>, String> {
    let w = ctx.w;
    let mut kids: Vec<(String, String)> = a
        .ppr_kids
        .iter()
        .filter(|(n, _)| keep_sect || n != "sectPr")
        .cloned()
        .collect();
    let set = |kids: &mut Vec<(String, String)>, name: &str, xml: Option<String>| {
        kids.retain(|(n, _)| n != name);
        if let Some(x) = xml {
            kids.push((name.to_string(), x));
        }
    };
    let style_xml = |id: &str| format!(r#"<{w}:pStyle {w}:val="{}"/>"#, esc(id));
    if para.heading != was.0 {
        if para.heading > 0 {
            let id = ctx.styles.heading_id(para.heading).or_else(|| {
                (ctx.styles.headings.is_empty()
                    && a.pstyle
                        .as_deref()
                        .is_some_and(|s| s.to_lowercase().starts_with("heading")))
                .then(|| format!("Heading{}", para.heading))
            });
            let id =
                id.ok_or_else(|| format!("文档里没有「标题 {}」样式，没法改成标题", para.heading))?;
            set(&mut kids, "pStyle", Some(style_xml(&id)));
        } else {
            set(&mut kids, "pStyle", None);
        }
        // 段落自己写的大纲级别（样式是正文、`w:outlineLvl` 直接写在段落里的标题）：改成标题时交给样式（去掉），
        // 改成正文时写成 9（正文），不靠样式往上继承
        if kids.iter().any(|(n, _)| n == "outlineLvl") {
            let body = (para.heading == 0).then(|| format!(r#"<{w}:outlineLvl {w}:val="9"/>"#));
            set(&mut kids, "outlineLvl", body);
        }
    }
    if para.list != was.1 {
        match para.list {
            Some(kind) => {
                let n = numpr(kind).ok_or_else(|| {
                    format!(
                        "文档里没有{}可以照着，没法改成列表",
                        if kind == ListKind::Bullet {
                            "项目符号列表"
                        } else {
                            "编号列表"
                        }
                    )
                })?;
                set(&mut kids, "numPr", Some(n));
                if para.heading == 0
                    && !kids.iter().any(|(n, _)| n == "pStyle")
                    && let Some(ls) = &ctx.styles.list_style
                {
                    set(&mut kids, "pStyle", Some(style_xml(ls)));
                }
            }
            None => {
                set(&mut kids, "numPr", None);
                if ctx.styles.list_style.is_some()
                    && a.pstyle.as_deref() == ctx.styles.list_style.as_deref()
                    && para.heading == 0
                {
                    set(&mut kids, "pStyle", None);
                }
            }
        }
    }
    Ok(kids)
}

/// 一段改成 `new`：要做的替换，和改完以后应该读出什么。整段不行交 `Err(原因)`。
fn plan(ctx: &Ctx, p: Node, info: &Para, new: &str) -> std::result::Result<Planned, String> {
    let w = ctx.w;
    let src = ctx.src;
    let a = Analyzed::of(src, p);
    let label = &info.label;
    if a.broken {
        return Err(format!("{label}在一个跨段的域里，不能改"));
    }
    let plain_old: String = a.plain.iter().collect();
    if plain_old != info.plain {
        // 和「读」认出的字不一样（不该发生）：不动它
        return Err(format!("{label}的结构认不出，没改"));
    }
    let mut out = Planned {
        patches: Vec::new(),
        skipped: Vec::new(),
        outcome: Outcome::default(),
        revs: Revisions::default(),
    };
    let mut seq = 0;
    let mut push = |patches: &mut Vec<Patch>, range: (usize, usize), text: String| {
        seq += 1;
        patches.push(Patch { range, text, seq });
    };

    // 删段（正文）
    if new.trim().is_empty() && !ctx.text_only {
        if let Some(why) = info.keep {
            return Err(format!("{label}有{why}，不能整段删"));
        }
        if let Some(r) = a.regions.first() {
            return Err(format!("{label}里有{}，不能整段删", r.kind));
        }
        if !formulas_of(p).is_empty() {
            return Err(math_delete_why(label));
        }
        push(&mut out.patches, a.range, String::new());
        out.outcome.deleted = true;
        return Ok(out);
    }

    if ctx.text_only && new.trim_matches('\n').contains("\n\n") {
        return Err(format!(
            "{label}不能加段（表格格子、脚注、页眉页脚里只改字）"
        ));
    }
    let fs = formulas_of(p);
    check_dollars(label, &fs, new)?;
    let paras = parse_new(&a.plain, new, !ctx.text_only, !fs.is_empty());
    let paras = if paras.is_empty() {
        vec![NewPara {
            heading: info.heading,
            list: info.list,
            chars: Vec::new(),
        }]
    } else {
        paras
    };
    let mut first = paras[0].clone();
    // 带编号的标题：只写了 `# ` 时列表照旧
    if first.heading > 0 && first.heading == info.heading && first.list.is_none() {
        first.list = info.list;
    }
    if ctx.text_only {
        if (first.heading, first.list) != (info.heading, info.list) {
            return Err(format!(
                "{label}只能改字和加粗、斜体、下划线（表格格子、脚注、页眉页脚里不改标题、列表）"
            ));
        }
        if paras.len() > 1 {
            return Err(format!(
                "{label}不能加段（表格格子、脚注、页眉页脚里只改字）"
            ));
        }
    }

    // 这一段自己的字（行内公式当成不占字的记号）
    check_added_math(label, &fs, &paras)?;
    let rt = retext_with(&a, &place_formulas(&a.plain, &fs, &first.chars), &fs, false);
    out.outcome.math = math_outcome(&fs, &rt);
    out.skipped = rt.skipped.clone();
    let which = label.as_str();
    for (node, chars) in a.nodes.iter().zip(&rt.nodes) {
        let run = a.runs.get(node.run);
        let run_flags = run.map_or(Flags::default(), |r| r.flags);
        if chars.iter().all(|c| c.1 == run_flags) {
            let text: String = chars.iter().map(|c| c.0).collect();
            if text == node.text {
                continue;
            }
            let tag = &src[node.tag.0..node.tag.1];
            if !tag.contains("xml:space")
                && (text.starts_with(char::is_whitespace) || text.ends_with(char::is_whitespace))
            {
                push(
                    &mut out.patches,
                    node.tag,
                    tag.replacen(
                        &format!("<{w}:t"),
                        &format!(r#"<{w}:t xml:space="preserve""#),
                        1,
                    ),
                );
            }
            push(&mut out.patches, node.content, esc(&text));
        } else {
            let Some(run) = run.filter(|r| r.simple) else {
                return Err(format!(
                    "{which}有一处格式改不了（那里不只有文字），只能改文字"
                ));
            };
            push(
                &mut out.patches,
                run.range,
                runs_for(w, &run.rpr, run.flags, chars),
            );
        }
    }
    // 自闭合的 <w:p/>：要加段落属性或字时整个换掉
    let tag = &src[a.open.0..a.open.1];
    let self_closing = a.open.1 == a.range.1 && tag.ends_with("/>");
    let mut whole = (String::new(), String::new());
    // 放不进已有 run 的字：新写 run，格式照最近的一个能改的 run（不照引文这类的），没有就照段落标记
    let free: Vec<&Run> = a
        .nodes
        .iter()
        .filter_map(|n| a.runs.get(n.run))
        .filter(|r| {
            !a.regions
                .iter()
                .any(|g| r.range.0 >= g.start && r.range.1 <= g.end)
        })
        .collect();
    for (pos, chars) in &rt.loose {
        let base = free
            .iter()
            .rev()
            .find(|r| r.range.1 <= *pos)
            .or_else(|| free.iter().find(|r| r.range.0 >= *pos));
        let (rpr, was) = match base {
            Some(r) => (r.rpr.clone(), r.flags),
            None => (a.mark.clone(), a.mark_flags),
        };
        let runs = runs_for(w, &rpr, was, chars);
        if self_closing {
            whole.1.push_str(&runs);
        } else {
            push(&mut out.patches, (*pos, *pos), runs);
        }
    }
    out.outcome.plain = rt.plain.clone();

    // 标题级别、列表
    let numpr = |kind: ListKind| -> Option<String> { near_numpr(ctx, info, kind, &a) };
    let was = (info.heading, info.list);
    if (first.heading, first.list) != was {
        let ppr = para_props(ctx, &a, was, &first, &numpr, true)?;
        match a.ppr {
            _ if self_closing => whole.0 = ppr,
            Some(r) => push(&mut out.patches, r, ppr),
            None => push(&mut out.patches, (a.open.1, a.open.1), ppr),
        }
        out.outcome.heading = Some(first.heading);
        out.outcome.list = Some(first.list);
    }
    if self_closing && !(whole.0.is_empty() && whole.1.is_empty()) {
        push(
            &mut out.patches,
            a.range,
            format!(
                "{}>{}{}</{w}:p>",
                tag[..tag.len() - 2].trim_end(),
                whole.0,
                whole.1
            ),
        );
    }
    // 后面加的段：照抄段落属性（不带分节符），字的格式照第一个 run
    if paras.len() > 1 {
        let base = a.nodes.first().and_then(|n| a.runs.get(n.run));
        let (rpr, flags) =
            base.map_or((Vec::new(), Flags::default()), |r| (r.rpr.clone(), r.flags));
        let mut added = String::new();
        for para in &paras[1..] {
            let ppr = para_props(ctx, &a, was, para, &numpr, false)?;
            added.push_str(&format!(
                "<{w}:p>{ppr}{}</{w}:p>",
                runs_for(w, &rpr, flags, &para.chars)
            ));
            let heading = if para.heading != was.0 {
                para.heading
            } else {
                info.heading
            };
            let list = if para.list != was.1 {
                para.list
            } else {
                info.list
            };
            out.outcome
                .added
                .push((para.chars.iter().map(|c| c.0).collect(), heading, list));
        }
        push(&mut out.patches, (a.range.1, a.range.1), added);
    }
    Ok(out)
}

/// 改成列表时照着的编号：往前找同一种列表的段，再往后找，再看自己（照 Pomelo，只看正文里不在表格里的段）
fn near_numpr(ctx: &Ctx, info: &Para, kind: ListKind, a: &Analyzed) -> Option<String> {
    let body = ctx.main_tree.descendants().find(|n| is(n, "body"))?;
    let ps: Vec<Node> = body.descendants().filter(|n| is(n, "p")).collect();
    let me = info.para;
    let numpr_of = |i: usize| -> Option<String> {
        let p = ps.get(i)?;
        let n = child(*p, "pPr").and_then(|pp| child(pp, "numPr"))?;
        Some(ctx.main_src[n.range()].to_string())
    };
    let ok = |q: &Para| matches!(q.container, Container::Body) && !q.copy && q.list == Some(kind);
    if info.container == Container::Body && me > 0 {
        let before = ctx.reading.paras[..me - 1].iter().rev();
        let after = ctx.reading.paras[me..].iter();
        if let Some(q) = before.chain(after).find(|q| ok(q))
            && let Some(n) = numpr_of(q.para - 1)
        {
            return Some(n);
        }
    }
    (info.list == Some(kind))
        .then(|| {
            a.ppr_kids
                .iter()
                .find(|(n, _)| n == "numPr")
                .map(|(_, x)| x.clone())
        })
        .flatten()
}

// ---------- 核对 ----------

struct Expect {
    part: String,
    old: String,
    /// 只做了删段的原文（和新的比域代码、书签这些）
    old_without_deleted: String,
    outcomes: HashMap<Locator, Outcome>,
    list: Vec<Target>,
}

/// 写出的文件读回来：改了的段是要的字，别的段一字不差，别的部件逐字节一样；改了的部件里域代码、修订、公式、
/// 书签、超链接、图这些一个不少
fn check(
    doc: &Document,
    bytes: &[u8],
    before: &Reading,
    expect: &[Expect],
    new_parts: &[(String, String)],
) -> std::result::Result<(), String> {
    let after_doc = Document::open(bytes).map_err(|e| format!("新文件打不开：{e}"))?;
    let after = crate::patch::read_all(&after_doc).map_err(|e| format!("新文件读不了：{e}"))?;
    // 别的部件逐字节一样
    let old_pkg = doc.package();
    let new_pkg = after_doc.package();
    for e in &old_pkg.entries {
        let changed = new_parts.iter().any(|(n, _)| *n == e.name);
        match new_pkg.get(&e.name) {
            None => return Err(format!("部件 {} 不见了", e.name)),
            Some(b) if !changed && b != e.data.as_slice() => {
                return Err(format!("部件 {} 不该变", e.name));
            }
            _ => {}
        }
    }
    if new_pkg.entries.len() != old_pkg.entries.len() {
        return Err("部件多了".into());
    }

    // 逐段：一组段（正文、某条脚注、某个页眉页脚）改之前的每一段 → 改之后应该读出的
    let group = |r: &Reading, key: &GroupKey| -> Vec<Para> {
        match key {
            GroupKey::Body => r.paras.clone(),
            GroupKey::Note(c) => r
                .notes
                .iter()
                .filter(|p| p.container == *c)
                .cloned()
                .collect(),
            GroupKey::Header(c) => r
                .headers
                .iter()
                .filter(|p| p.container == *c)
                .cloned()
                .collect(),
        }
    };
    for ex in expect {
        let mut keys: Vec<GroupKey> = Vec::new();
        for t in &ex.list {
            let k = match &t.loc {
                Locator::Body(_) => GroupKey::Body,
                Locator::Note { .. } => GroupKey::Note(t.info.container.clone()),
                Locator::Part(_) => GroupKey::Header(t.info.container.clone()),
            };
            if !keys.contains(&k) {
                keys.push(k);
            }
        }
        for key in keys {
            let old = group(before, &key);
            let new = group(&after, &key);
            let mut want: Vec<(String, Option<u8>, Option<Option<ListKind>>)> = Vec::new();
            for (i, p) in old.iter().enumerate() {
                let loc = ex
                    .list
                    .iter()
                    .find(|t| match (&t.loc, &key) {
                        (Locator::Body(k), GroupKey::Body) => *k == i,
                        (Locator::Note { k, .. }, GroupKey::Note(c)) => {
                            *k == i && t.info.container == *c
                        }
                        (Locator::Part(k), GroupKey::Header(c)) => {
                            *k == i && t.info.container == *c
                        }
                        _ => false,
                    })
                    .map(|t| &t.loc);
                match loc.and_then(|l| ex.outcomes.get(l)) {
                    Some(o) if o.deleted => {}
                    Some(o) => {
                        want.push((o.plain.clone(), o.heading, o.list));
                        for (t, h, l) in &o.added {
                            want.push((t.clone(), Some(*h), Some(*l)));
                        }
                    }
                    None => want.push((p.plain.clone(), Some(p.heading), Some(p.list))),
                }
            }
            if want.len() != new.len() {
                return Err(format!(
                    "{}：应该 {} 段，读回来 {} 段",
                    ex.part,
                    want.len(),
                    new.len()
                ));
            }
            for (k, ((text, heading, list), got)) in want.iter().zip(&new).enumerate() {
                if *text != got.plain {
                    return Err(format!(
                        "{} 第 {} 段：应该是「{}」，读回来是「{}」",
                        ex.part,
                        k + 1,
                        outline::snippet(text, 40),
                        outline::snippet(&got.plain, 40)
                    ));
                }
                if heading.is_some_and(|h| h != got.heading) {
                    return Err(format!("{} 第 {} 段：标题级别不对", ex.part, k + 1));
                }
                if list.is_some_and(|l| l != got.list) {
                    return Err(format!("{} 第 {} 段：列表不对", ex.part, k + 1));
                }
            }
        }
        // 域代码、修订、公式、书签、超链接、图……（只做了删段的原文 vs 新的）
        let new_src = new_parts
            .iter()
            .find(|(n, _)| *n == ex.part)
            .map(|(_, s)| s.as_str())
            .unwrap_or(&ex.old);
        check_math(ex, new_src)?;
        let a = verify::story_of(&ex.old_without_deleted).map_err(|e| e.to_string())?;
        let b = verify::story_of(new_src).map_err(|e| e.to_string())?;
        if a.field_codes != b.field_codes {
            return Err(format!("{}：域代码变了", ex.part));
        }
        if a.deleted != b.deleted || a.math != b.math {
            return Err(format!("{}：修订或公式变了", ex.part));
        }
        for (k, v) in &a.ids {
            if k != "列表" && b.ids.get(k) != Some(v) {
                return Err(format!("{}：{k}变了", ex.part));
            }
        }
        let skip = ["段落", "列表编号"];
        for (k, v) in a.counts.iter().filter(|(k, _)| !skip.contains(&k.as_str())) {
            if b.counts.get(k) != Some(v) {
                return Err(format!("{}：{k}的个数变了", ex.part));
            }
        }
        for k in b.counts.keys() {
            if !skip.contains(&k.as_str()) && !a.counts.contains_key(k) {
                return Err(format!("{}：多了{k}", ex.part));
            }
        }
    }
    Ok(())
}

/// 写成修订的核对：另一条路（`verify::track`，只用 roxmltree）看「全部接受」「全部拒绝」两种看法；正文的标题级别、
/// 列表用「读」读回来比（「读」看的是段落现在的属性，就是「全部接受」的）
fn check_tracked(
    doc: &Document,
    bytes: &[u8],
    before: &Reading,
    expect: &[Expect],
    revs: &Revisions,
    track: &Track,
) -> std::result::Result<(), String> {
    let after_doc = Document::open(bytes).map_err(|e| format!("新文件打不开：{e}"))?;
    let after = crate::patch::read_all(&after_doc).map_err(|e| format!("新文件读不了：{e}"))?;
    let mut parts = Vec::new();
    let mut body: Vec<(usize, &Outcome)> = Vec::new();
    for ex in expect {
        let mut wants = Vec::new();
        for t in &ex.list {
            let Some(o) = ex.outcomes.get(&t.loc) else {
                continue;
            };
            let (scope, index) = scope_of(&t.loc);
            if scope == Scope::Body {
                body.push((index, o));
            }
            wants.push(Want {
                scope,
                index,
                deleted: o.deleted,
                chars: o.chars.clone(),
                added: o.added_chars.clone(),
                props: !t.text_only,
                math: o.math.clone(),
            });
        }
        parts.push(PartWant {
            part: ex.part.clone(),
            wants,
        });
    }
    verify_track::check(doc.package(), after_doc.package(), &parts, revs, track)?;
    body.sort_by_key(|x| x.0);
    let mut shift = 0;
    for (i, o) in body {
        let j = i + shift;
        shift += o.added.len();
        if o.deleted {
            continue;
        }
        let old = &before.paras[i];
        let mut want = vec![(o.heading.unwrap_or(old.heading), o.list.unwrap_or(old.list))];
        want.extend(o.added.iter().map(|(_, h, l)| (*h, *l)));
        for (k, (h, l)) in want.into_iter().enumerate() {
            let Some(got) = after.paras.get(j + k) else {
                return Err(format!("正文第 {} 段读不回来", j + k + 1));
            };
            if (got.heading, got.list) != (h, l) {
                return Err(format!(
                    "正文第 {} 段：「全部接受」的标题级别或列表不对",
                    j + k + 1
                ));
            }
        }
    }
    Ok(())
}

/// 行内公式：改了的部件里每一段的公式（个数、LaTeX 的记号、前面有几个字）和说好的一样。另一条路
/// （`verify::track::formulas`）读新旧两份
fn check_math(ex: &Expect, new_src: &str) -> std::result::Result<(), String> {
    if !ex.outcomes.values().any(|o| !o.math.is_empty()) {
        return Ok(());
    }
    let old_tree = verify::parse(&ex.old).map_err(|e| e.to_string())?;
    let new_tree = verify::parse(new_src).map_err(|e| e.to_string())?;
    let mut scopes: Vec<(Scope, Vec<(usize, &Outcome)>)> = Vec::new();
    for t in &ex.list {
        let Some(o) = ex.outcomes.get(&t.loc) else {
            continue;
        };
        let (scope, k) = scope_of(&t.loc);
        match scopes.iter_mut().find(|x| x.0 == scope) {
            Some(x) => x.1.push((k, o)),
            None => scopes.push((scope, vec![(k, o)])),
        }
    }
    for (scope, edited) in scopes {
        let old = verify_track::scope_paras(&old_tree, &scope);
        let new = verify_track::scope_paras(&new_tree, &scope);
        let mut want: Vec<Vec<(usize, Vec<String>)>> = Vec::new();
        for (i, p) in old.iter().enumerate() {
            match edited.iter().find(|x| x.0 == i) {
                Some((_, o)) if o.deleted => {}
                Some((_, o)) => {
                    want.push(o.math.clone());
                    want.extend(o.added.iter().map(|_| Vec::new()));
                }
                None => want.push(verify_track::formulas(*p, true)?),
            }
        }
        if want.len() != new.len() {
            return Err(format!("{}：段数不对", ex.part));
        }
        for (k, (w, p)) in want.iter().zip(&new).enumerate() {
            if *w != verify_track::formulas(*p, true)? {
                return Err(format!("{} 第 {} 段：公式或它的位置变了", ex.part, k + 1));
            }
        }
    }
    Ok(())
}

fn scope_of(loc: &Locator) -> (Scope, usize) {
    match loc {
        Locator::Body(i) => (Scope::Body, *i),
        Locator::Note { endnote, id, k } => (
            Scope::Note {
                endnote: *endnote,
                id: id.clone(),
            },
            *k,
        ),
        Locator::Part(k) => (Scope::Part, *k),
    }
}

#[derive(Clone, Debug, PartialEq)]
enum GroupKey {
    Body,
    Note(Container),
    Header(Container),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_keeps_common_parts() {
        let a: Vec<char> = "我对贵公司的产品经理岗位很感兴趣".chars().collect();
        let b: Vec<char> = "我对贵公司的高级产品负责人岗位非常感兴趣".chars().collect();
        let ops = diff(&a, &b);
        let kept: String = ops
            .iter()
            .filter_map(|o| match o {
                Op::Keep(i) => Some(a[*i]),
                _ => None,
            })
            .collect();
        assert_eq!(kept, "我对贵公司的产品岗位感兴趣");
    }

    #[test]
    fn dates_from_seconds() {
        assert_eq!(utc_of(0), "1970-01-01T00:00:00Z");
        // 闰年的 2 月 29 日、跨年、月末
        assert_eq!(utc_of(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(utc_of(951_868_799), "2000-02-29T23:59:59Z");
        assert_eq!(utc_of(951_868_800), "2000-03-01T00:00:00Z");
        assert_eq!(utc_of(1_709_164_800), "2024-02-29T00:00:00Z");
        assert_eq!(utc_of(1_709_251_199), "2024-02-29T23:59:59Z");
        assert_eq!(utc_of(4_107_542_400), "2100-03-01T00:00:00Z"); // 2100 不是闰年
        assert_eq!(utc_of(1_798_761_599), "2026-12-31T23:59:59Z");
        assert_eq!(utc_of(1_798_761_600), "2027-01-01T00:00:00Z");
        assert_eq!(utc_of(1_801_439_999), "2027-01-31T23:59:59Z");
        assert_eq!(utc_of(1_796_699_045), "2026-12-08T03:04:05Z");
    }

    #[test]
    fn utc_now_is_a_valid_date() {
        let now = utc_now();
        assert!(
            Track {
                author: "A".into(),
                date: now.clone()
            }
            .validate()
            .is_ok(),
            "{now}"
        );
    }

    #[test]
    fn new_text_marks() {
        let p = parse_para("## 标题 **粗**\\*");
        assert_eq!(p.heading, 2);
        assert_eq!(p.chars.iter().map(|c| c.0).collect::<String>(), "标题 粗*");
        assert!(p.chars[3].1.b && !p.chars[4].1.b);
        assert_eq!(parse_para("\\# 不是标题").heading, 0);
        // 标题开头的分页符留着（公开模板里找到的）
        let p = parse_para("# \nAbstract");
        assert_eq!(p.heading, 1);
        assert_eq!(p.chars.first().map(|c| c.0), Some('\n'));
        assert_eq!(parse_para("1. 一").list, Some(ListKind::Number));
        assert_eq!(parse_new(&[], "a\n\n\n\nb", true, false).len(), 2);
        assert_eq!(
            parse_new(&['x', '\n', '\n'], "a\n\nb", true, false).len(),
            1
        );
        // 有公式的段：$…$ 里面原样（不转义的 * 不当斜体，「读」写的 \* 认成 *），外面照常
        let p = parse_para_as("*斜* $a^{*}b^{\\*}$ **粗**", true);
        let s: String = p.chars.iter().map(|c| c.0).collect();
        assert_eq!(s, "斜 $a^{*}b^{*}$ 粗");
        assert!(p.chars[0].1.i && p.chars.last().unwrap().1.b);
    }
}
