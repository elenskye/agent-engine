//! 两份 .docx 对比（`docs/decisions.md`「对比和清稿」）：`word_compare` 的实现。以新稿为底，默认只比字，交回一份带修订的
//! 文档和一份改动清单。
//!
//! - **比什么**：正文和表格格子里的段（段落编号照「读」）。脚注、尾注、页眉页脚、文本框、块级内容控件里的字不同只列在
//!   清单里（`unmarked`），不写修订。格式不同默认只记清单，track_formats 打开时写直接格式修订（`format`）。
//! - **对齐**：一个容器（正文、格子）里的段和表格按记号串（段的字 + 段里的域、公式、图、脚注引用）用 Myers 对齐；
//!   没对上的一块里，按字的重合度（≥ [`SIMILAR`]）配成「改了的段」，其余整段加、整段删。表格两边配上了就逐行比：
//!   行按每格的字对齐，没对上的几行格数一样的按先后配；新稿多的行标成插入行（`w:trPr/w:ins`），旧稿多的行在网格相容时抄回标删除。
//! - **段内**（[`Cx::partial`]）：按记号求差（汉字、假名一个字一个记号；字母数字连成的词一个；空白、标点各一个；
//!   域、内容控件、公式、图、脚注引用各算一个不透明的记号）。新稿多的字包进 `w:ins`（落在 run 中间就把 run 切开，
//!   两半照抄 rPr），旧稿多的字写成 `w:del` + `w:delText`（rPr 照它在旧稿里的 run，引用了新稿没有的样式、别的命名空间的
//!   去掉）。差别碰到不透明的记号、套着的结构时这一段整段换写：旧稿的字整段标删除放在段首，新稿的 run 全包进 `w:ins`。
//! - **整段加**：run 包进 `w:ins`，段落标记标插入（拒绝以后并进下一段）；后面不是段落（表格前、格子末尾）时改标前一段的
//!   段落标记，前一段也不行就只包 run，清单里写明全部拒绝会剩一个空段。**整段删**：从旧稿抄字（只抄 `w:t`、制表符、
//!   换行，rPr 照上），段落标记标删除（接受以后并进下一段）；后面不是段落时改标前一段的段落标记删除、最后一个抄来的
//!   段带着前一段的段落属性；都不行的不抄、清单里写明。
//! - **跨段的域**（目录、参考文献表）：两份都有的配成对，按域的开头结尾把两边切成几截各自对齐（[`spans`]；开头、结尾两边都有字的段切成两半），域的结构
//!   （`fldChar`、`instrText`）留在修订外面（[`Cx::bare`]）、只包字；挨着开头、结尾的删除放在域里面，要时把那一段在
//!   那里切开（[`Split`]），全部拒绝以后每段还在原来那一边。没配上、开头和结尾落在不同修订里的域，单独去掉哪一条都只剩
//!   半个域：写完先扫一遍，把结构也留在外面再写一遍。整个域都在一条修订里的照旧整块包。域还是新稿的，进 `warnings`；
//!   拒绝以后换了边、换到别的域里的字（域是新加的、没了的）也进 `warnings`。
//! - **做得了**：写完用 `revise::apply` 全部接受、全部拒绝各试一遍，做不了的修订和原因进 `warnings`。
//! - **已有修订**：新稿有修订的拒绝（`not_editable`）；旧稿有的先在内存里全部接受（`revise::apply`）再比，进 `warnings`。
//! - **核对**（`check`，另一条路）：结果全部接受 = 新稿，全部拒绝 = 旧稿（除掉清单里说好没写成修订的），正文以外的部件
//!   逐字节一样，修订元素的个数、作者、时间、`w:id` 对。不过报 `verify_failed`，不交文件。

mod check;
pub(crate) mod diff;
mod spans;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::OnceLock;

use engine_core::Cancel;
use regex::Regex;
use roxmltree::Node;
use serde::Serialize;

use crate::document::Document;
use crate::dom::{in_fallback, is_ns};
use crate::edit::Track;
use crate::outline;
use crate::patch::{self, Analyzed, Ids, NO_RUN, PPR_ORDER, Patch, RPR_ORDER, Slot, esc, props};
use crate::read::{Container, Para, Reading};
use crate::revise::{self, Action, ReviseOps};
use crate::revisions;
use crate::{Error, NS_M, NS_W, Result};
use diff::{MAX_D, Op, diff as lcs, replace_all};
use spans::{Edge, Stretch, Zone};

use crate::dom::NS_MC;

/// 没对上的段字的重合度到这个数就配成「改了的段」
pub const SIMILAR: f64 = 0.5;

/// 一块没对上的段配对时最多算几格（旧段数 × 新段数），再多就不配、整段加删
pub(crate) const PAIR_CELLS: usize = 40_000;

/// 清单里每处的前后最多留几个字
const KEEP: usize = 1000;

/// 修订作者、时间
#[derive(Clone, Debug)]
pub struct Options {
    /// 同时标记直接格式的改动
    pub track_formats: bool,
    /// 1–60 字，规矩照 `edit::Track::validate`
    pub author: String,
    /// `2026-12-08T03:04:05Z` 这样的 UTC 时间
    pub date: String,
}

impl Options {
    /// 时间是现在的 UTC 时间
    pub fn now(author: impl Into<String>) -> Options {
        let t = Track::now(author);
        Options {
            track_formats: false,
            author: t.author,
            date: t.date,
        }
    }

    pub fn validate(&self) -> Result<()> {
        Track {
            author: self.author.clone(),
            date: self.date.clone(),
        }
        .validate()
    }
}

/// 改动清单里一处的种类
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// 改了字的段（写成段内的插入、删除）
    Changed,
    /// 新稿整段加的
    Added,
    /// 旧稿整段删的（抄进来标成删除）
    Deleted,
    /// 字一样、格式不同
    Format,
    /// 不同、但没写成修订（脚注、页眉页脚、文本框、内容控件、旧稿没了的表格行……）
    Unmarked,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Changed => "改",
            Kind::Added => "加",
            Kind::Deleted => "删",
            Kind::Format => "格式",
            Kind::Unmarked => "没写成修订",
        }
    }
}

/// 改动清单的一处。`para` 是新稿的段落编号（照「读」）；删掉的段写它插在新稿第几段前
#[derive(Clone, Debug, Serialize)]
pub struct Item {
    pub kind: Kind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub para: Option<usize>,
    /// 旧稿的段落编号（旧稿有修订时按全部接受以后的）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_para: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container: Option<Container>,
    /// 给人看的位置
    pub label: String,
    /// 旧稿的字（加的段是空的），最多 1000 字
    pub before: String,
    /// 新稿的字（删的段是空的）
    pub after: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Counts {
    pub changed: usize,
    pub added: usize,
    pub deleted: usize,
    pub format: usize,
    pub unmarked: usize,
}

/// 对比的结果
#[derive(Clone, Debug, Serialize)]
pub struct Compared {
    /// 带修订的新文件；没写修订时是空的
    #[serde(skip)]
    pub bytes: Vec<u8>,
    pub items: Vec<Item>,
    pub counts: Counts,
    /// 写成了几条修订（照 `word_read` 修订一节的数法）
    pub revisions: usize,
    pub format_revisions: usize,
    pub warnings: Vec<String>,
    /// 正文和表格的字一样，未写成修订的差异也算。
    pub same: bool,
    /// 核对要的（`verify` 用）
    #[serde(skip)]
    said: Said,
}

/// 写的时候说好的：旧稿（全部接受以后）的正文、没写成修订的旧段、会多出的空段、修订元素的个数、作者、时间
#[derive(Clone, Debug, Default)]
struct Said {
    paired_props: HashMap<i64, usize>,
    track: bool,
    skipped_rows: BTreeSet<usize>,
    omitted: BTreeSet<String>,
    old_xml: String,
    dropped: BTreeSet<usize>,
    /// 全部拒绝以后在不在域里和旧稿不一样的旧段（核对的序号），写进了 `warnings`
    moved: BTreeSet<usize>,
    extra_empty: usize,
    marks: usize,
    author: String,
    date: String,
}

impl Said {
    fn claim(&self) -> check::Claim<'_> {
        check::Claim {
            paired_props: &self.paired_props,
            track: self.track,
            skipped_rows: &self.skipped_rows,
            omitted: &self.omitted,
            dropped: &self.dropped,
            moved: &self.moved,
            extra_empty: self.extra_empty,
            marks: self.marks,
            author: &self.author,
            date: &self.date,
        }
    }
}

/// 拿 `run` 交回的结果核对一份文件（`bytes`，平常就是 `out.bytes`；测试拿改坏的去试）：全部接受 = 新稿，
/// 全部拒绝 = 旧稿（除掉清单里没写成修订的），别的部件原样，修订元素对。不过交回哪里不对
pub fn verify(new: &Document, out: &Compared, bytes: &[u8]) -> std::result::Result<(), String> {
    check::check(&out.said.old_xml, new, bytes, &out.said.claim())
}

/// 对比：`old` 改之前、`new` 改之后
pub fn run(old: &Document, new: &Document, opts: &Options) -> Result<Compared> {
    run_with(old, new, opts, &Cancel::new())
}

/// 同 [`run`]，逐段查取消
pub fn run_with(
    old: &Document,
    new: &Document,
    opts: &Options,
    cancel: &Cancel,
) -> Result<Compared> {
    compare(old, new, opts, cancel, true)
}

/// 续取清单复用对齐和标记判断，跳过最后拼接、写出与核对修订文件。
pub(crate) fn list_with(
    old: &Document,
    new: &Document,
    opts: &Options,
    cancel: &Cancel,
) -> Result<Compared> {
    compare(old, new, opts, cancel, false)
}

fn compare(
    old: &Document,
    new: &Document,
    opts: &Options,
    cancel: &Cancel,
    write_file: bool,
) -> Result<Compared> {
    opts.validate()?;
    let had = revisions::scan(new.package(), new.main_part())?.len();
    if had > 0 {
        return Err(Error::NotEditable(format!(
            "新稿里已经有 {had} 条修订：先用 word_revise 全部接受或全部拒绝，再对比"
        )));
    }
    let mut warnings = Vec::new();
    let accepted = match revise::apply(
        old,
        &ReviseOps {
            all: Some(Action::Accept),
            ..ReviseOps::default()
        },
    ) {
        Ok(r) => {
            warnings.push(format!(
                "旧稿里有 {} 条修订，按全部接受以后的字比（旧稿的段号也按接受以后算）",
                r.changed.len() + r.rejected.len()
            ));
            if !r.rejected.is_empty() {
                warnings.push(format!(
                    "旧稿里有 {} 条修订没法在引擎里接受，那几处按插入的算、删除的不算",
                    r.rejected.len()
                ));
            }
            Some(Document::open(&r.bytes)?)
        }
        Err(Error::NoRevisions) => None,
        Err(e) => {
            warnings.push(format!(
                "旧稿里的修订没法全部接受（{e}），按插入的算、删除的不算来比"
            ));
            None
        }
    };
    let old = accepted.as_ref().unwrap_or(old);
    let split = split_pieces(old, new)?;
    let new = split.as_ref().unwrap_or(new);
    cancel.check()?;

    let opkg = old.package();
    let npkg = new.package();
    let (omain, nmain) = (old.main_part().to_string(), new.main_part().to_string());
    let osrc = opkg.get_str(&omain)?;
    let nsrc = npkg.get_str(&nmain)?;
    let otree = outline::parse(&osrc).map_err(|e| e.in_part(&omain))?;
    let ntree = outline::parse(&nsrc).map_err(|e| e.in_part(&nmain))?;
    let oread = patch::read_all(old)?;
    let nread = patch::read_all(new)?;
    let w = ntree
        .root_element()
        .lookup_prefix(NS_W)
        .unwrap_or("w")
        .to_string();
    let ow = otree.root_element().lookup_prefix(NS_W).unwrap_or("w");
    let numbers = |tree: &roxmltree::Document| -> HashMap<usize, usize> {
        patch::body_paras(tree)
            .iter()
            .enumerate()
            .map(|(i, p)| (p.range().start, i + 1))
            .collect()
    };
    let mut nstarts: Vec<usize> = patch::body_paras(&ntree)
        .iter()
        .map(|p| p.range().start)
        .collect();
    nstarts.sort_unstable();
    let (ob, nb) = (body_of(&otree)?, body_of(&ntree)?);
    let (ono, nno, oord) = (numbers(&otree), numbers(&ntree), check::ordinals(&otree));
    if opts.track_formats
        && ["styles", "theme"].iter().any(|kind| {
            let part = |doc: &Document| {
                patch::Rels::of(doc, doc.main_part())
                    .by_type(kind)
                    .unwrap_or(if *kind == "styles" {
                        "word/styles.xml"
                    } else {
                        "word/theme/theme1.xml"
                    })
                    .to_string()
            };
            opkg.get(&part(old)) != npkg.get(&part(new))
        })
    {
        warnings
            .push("两稿的样式定义或主题不同，只比较直接格式和样式引用，显示效果按新稿。".into());
    }
    let styles = style_ids(new);
    let numpart = patch::Rels::of(new, new.main_part())
        .by_type("numbering")
        .unwrap_or("word/numbering.xml")
        .to_string();
    let nums: HashSet<String> = npkg
        .get_str(&numpart)
        .ok()
        .and_then(|x| {
            outline::parse(&x).ok().map(|tree| {
                tree.descendants()
                    .filter(|n| patch::is(n, "num"))
                    .filter_map(|n| n.attribute((NS_W, "numId")).map(str::to_owned))
                    .collect()
            })
        })
        .unwrap_or_default();

    let pieces = field_pieces(&ntree);
    let mut bare: HashSet<usize> = HashSet::new();
    // 多半一遍就好；有域被拆进不同修订的，把它的结构留在外面再写（每遍 `bare` 只多不少，到头就停）
    let (mut cx, pkg, same) = loop {
        cancel.check()?;
        let mut cx = Cx {
            paired_props: HashMap::new(),
            track: opts.track_formats,
            skipped_rows: BTreeSet::new(),
            respanned: 0,
            formats: 0,
            notices: BTreeSet::new(),
            omitted: BTreeSet::new(),
            same_prefix: ow == w,
            w: w.clone(),
            osrc: &osrc,
            nsrc: &nsrc,
            ono: ono.clone(),
            nno: nno.clone(),
            nstarts: nstarts.clone(),
            oord: oord.clone(),
            nread: &nread,
            styles: styles.clone(),
            nums: nums.clone(),
            ids: Ids::of(npkg),
            author: esc(&opts.author),
            date: esc(&opts.date),
            marks: 0,
            patches: Vec::new(),
            seq: 10,
            edits: BTreeMap::new(),
            last_pair: None,
            marked: HashSet::new(),
            items: Vec::new(),
            dropped: BTreeSet::new(),
            extra_empty: Vec::new(),
            bare: bare.clone(),
            edge: Edge::default(),
            paired: Vec::new(),
            kept_out: HashSet::new(),
            cancel,
        };
        cx.container(ob, nb)?;
        // 正文及表格未能标成修订的差异也要算，页眉页脚等另列。
        let same = cx.items.iter().all(|(_, _, it)| it.kind == Kind::Format);
        cx.stories(&oread, &nread);
        if cx.marks == 0 || !write_file {
            break (cx, None, same);
        }
        cx.finish();
        let out_xml = patch::splice(&nsrc, std::mem::take(&mut cx.patches));
        let mut pkg = npkg.clone();
        pkg.set(&nmain, out_xml.clone().into_bytes());
        if pieces.is_empty() {
            break (cx, Some(pkg), same);
        }
        let scan = revisions::scan(&pkg, &nmain)?;
        let split = split_fields(&out_xml, &scan, &nmain)?;
        let before = bare.len();
        bare.extend(split.iter().filter_map(|k| pieces.get(*k)));
        if bare.len() == before {
            break (cx, Some(pkg), same);
        }
    };

    warnings.extend(std::mem::take(&mut cx.notices));
    let mut items = std::mem::take(&mut cx.items);
    items.sort_by_key(|x| (x.0, x.1));
    let items: Vec<Item> = items.into_iter().map(|x| x.2).collect();
    let mut counts = Counts::default();
    for it in &items {
        match it.kind {
            Kind::Changed => counts.changed += 1,
            Kind::Added => counts.added += 1,
            Kind::Deleted => counts.deleted += 1,
            Kind::Format => counts.format += 1,
            Kind::Unmarked => counts.unmarked += 1,
        }
    }
    let mut said = Said {
        paired_props: cx.paired_props,
        track: opts.track_formats,
        skipped_rows: cx.skipped_rows,
        omitted: cx.omitted,
        old_xml: String::new(),
        dropped: std::mem::take(&mut cx.dropped),
        moved: BTreeSet::new(),
        extra_empty: cx.extra_empty.len(),
        marks: cx.marks,
        author: opts.author.clone(),
        date: opts.date.clone(),
    };
    if !cx.extra_empty.is_empty() {
        warnings.push(format!(
            "全部拒绝后会保留 {} 处空段：{}。原因见改动清单。",
            cx.extra_empty.len(),
            cx.extra_empty.join("、")
        ));
    }
    if cx.respanned > 0 {
        warnings.push(format!(
            "表格里有 {} 行合并的列数两稿不同：写不成修订，照新稿。",
            cx.respanned
        ));
    }
    let Some(pkg) = pkg else {
        return Ok(Compared {
            bytes: Vec::new(),
            items,
            counts,
            format_revisions: cx.formats,
            revisions: 0,
            warnings,
            same,
            said,
        });
    };
    // 配上的域有结构留在加的字中间的，也说一声
    for f in &cx.paired {
        if f.iter().any(|x| cx.kept_out.contains(x)) {
            bare.extend(f);
        }
    }
    warnings.extend(bare_note(&ntree, &nno, &bare));
    let bytes = pkg.write()?;
    cancel.check()?;
    let moved =
        check::moved(&osrc, &pkg.get_str(&nmain)?, &said.claim()).map_err(Error::VerifyFailed)?;
    warnings.extend(moved_note(&moved, &cx.oord, &ono));
    said.moved = moved.into_iter().map(|x| x.para).collect();
    check::check(&osrc, new, &bytes, &said.claim()).map_err(Error::VerifyFailed)?;
    let out = Document::open(&bytes)?;
    let revisions = revisions::scan(out.package(), out.main_part())?.len();
    said.old_xml = osrc.clone();
    warnings.extend(undecidable(&out, cancel)?);
    Ok(Compared {
        bytes,
        items,
        counts,
        format_revisions: cx.formats,
        revisions,
        warnings,
        same,
        said,
    })
}

/// 新稿里两份都有的那种跨段的域，结构和字写在同一个 run 里的先切开（字、域都不变）；没有的交 None
fn split_pieces(old: &Document, new: &Document) -> Result<Option<Document>> {
    let part = new.main_part();
    let src = new.package().get_str(part)?;
    let osrc = old.package().get_str(old.main_part())?;
    if !src.contains("fldChar") || !osrc.contains("fldChar") {
        return Ok(None);
    }
    let (tree, otree) = (outline::parse(&src)?, outline::parse(&osrc)?);
    let holders = |n: &Node| patch::is(n, "body") || patch::is(n, "tc");
    let known = otree
        .descendants()
        .filter(holders)
        .any(|c| !spans::find(&block_nodes(c)).is_empty());
    if !known {
        return Ok(None);
    }
    let patches: Vec<Patch> = tree
        .descendants()
        .filter(holders)
        .flat_map(|c| {
            let blocks = block_nodes(c);
            spans::split_runs(&src, &blocks, &spans::find(&blocks))
        })
        .collect();
    if patches.is_empty() {
        return Ok(None);
    }
    let mut pkg = new.package().clone();
    pkg.set(part, patch::splice(&src, patches).into_bytes());
    Ok(Some(Document::open(&pkg.write()?)?))
}

/// 全部拒绝以后在哪个域里和旧稿不一样的段：旧稿第几段（只有几个字的写出来）、会落在哪边
fn moved_note(
    moved: &[check::Moved],
    oord: &HashMap<usize, usize>,
    ono: &HashMap<usize, usize>,
) -> Vec<String> {
    use check::Side;
    let no: HashMap<usize, usize> = oord
        .iter()
        .filter_map(|(at, k)| Some((*k, *ono.get(at)?)))
        .collect();
    [
        (
            Side::Out,
            "原来在目录、参考文献表这类跨段的域里，会落在域外，更新域时不会跟着变",
        ),
        (
            Side::In,
            "原来不在域里，会落在目录、参考文献表这类跨段的域里，更新域时会被换掉",
        ),
        (
            Side::Other,
            "会换到另一个跨段的域里（或少套、多套一层），更新域时跟着变的不是原来那个",
        ),
    ]
    .into_iter()
    .filter_map(|(side, what)| {
        let mut list: Vec<String> = moved
            .iter()
            .filter(|x| x.side == side)
            .filter_map(|x| {
                let n = no.get(&x.para)?;
                Some(match &x.text {
                    Some(t) => format!("第 {n} 段的「{}」", outline::snippet(t, 12)),
                    None => format!("第 {n} 段"),
                })
            })
            .collect();
        let n = list.len();
        list.truncate(5);
        (n > 0).then(|| {
            format!(
                "全部拒绝以后，旧稿{}{}{what}",
                list.join("、"),
                if n > 5 {
                    format!("等 {n} 段")
                } else {
                    String::new()
                }
            )
        })
    })
    .collect()
}

/// 域的结构：`fldChar`、`instrText`，按文档顺序的开头（字节）
fn field_pieces(tree: &roxmltree::Document) -> Vec<usize> {
    tree.descendants()
        .filter(|n| patch::is(n, "fldChar") || patch::is(n, "instrText"))
        .map(|n| n.range().start)
        .collect()
}

/// 结果里开头、域代码、分隔、结尾没落在同一条修订里的域（半截的域只要有一处在修订里也算）：
/// 交回它们的结构在 [`field_pieces`] 里的下标（抄来的删除只有字，两边的先后一样）
fn split_fields(xml: &str, scan: &revisions::Scan, part: &str) -> Result<Vec<usize>> {
    let tree = outline::parse(xml)?;
    let owner = |n: Node| -> Option<usize> {
        let at = |x: Node| {
            scan.by_piece
                .get(&(part.to_string(), x.range().start))
                .copied()
        };
        n.ancestors().find_map(|a| {
            if patch::is(&a, "ins") {
                return at(a);
            }
            let pr = patch::is(&a, "tr").then(|| patch::child(a, "trPr"))??;
            at(patch::child(pr, "ins")?)
        })
    };
    let mut out = Vec::new();
    let mut close = |list: Vec<(usize, Option<usize>)>, whole: bool| {
        let one = list.windows(2).all(|x| x[0].1 == x[1].1);
        if !one || (!whole && list.iter().any(|x| x.1.is_some())) {
            out.extend(list.into_iter().map(|x| x.0));
        }
    };
    let mut open: Vec<Vec<(usize, Option<usize>)>> = Vec::new();
    let nodes = tree
        .descendants()
        .filter(|n| patch::is(n, "fldChar") || patch::is(n, "instrText"));
    for (k, n) in nodes.enumerate() {
        let one = (k, owner(n));
        match n.attribute((NS_W, "fldCharType")) {
            Some("begin") => open.push(vec![one]),
            Some("end") => match open.pop() {
                Some(mut list) => {
                    list.push(one);
                    close(list, true);
                }
                None => close(vec![one], false),
            },
            _ => match open.last_mut() {
                Some(list) => list.push(one),
                None => close(vec![one], false),
            },
        }
    }
    for list in open {
        close(list, false);
    }
    Ok(out)
}

/// 结构留在修订外面的域：在第几段、是什么
fn bare_note(
    tree: &roxmltree::Document,
    nno: &HashMap<usize, usize>,
    bare: &HashSet<usize>,
) -> Option<String> {
    if bare.is_empty() {
        return None;
    }
    let mut names: Vec<String> = Vec::new();
    for n in tree
        .descendants()
        .filter(|n| patch::is(n, "instrText") && bare.contains(&n.range().start))
    {
        let para = n
            .ancestors()
            .find(|a| patch::is(a, "p"))
            .and_then(|p| nno.get(&p.range().start));
        let name = format!(
            "第 {} 段起的{}",
            para.map_or("?".into(), usize::to_string),
            patch::field_label(n.text().unwrap_or(""))
        );
        if names.last() != Some(&name) {
            names.push(name);
        }
    }
    let more = names.len().saturating_sub(5);
    names.truncate(5);
    let list = match (names.is_empty(), more) {
        (true, _) => "有的域".to_string(),
        (_, 0) => names.join("、"),
        (_, n) => format!("{}等 {} 个域", names.join("、"), n + 5),
    };
    Some(format!(
        "{list}一部分改了、一部分没改：只有字标成修订，域的开头和结尾没标。全部拒绝以后字回到旧稿，域还是新稿的"
    ))
}

/// 全部接受、全部拒绝各试一遍，做不了的修订（最多列 5 条）
fn undecidable(out: &Document, cancel: &Cancel) -> Result<Vec<String>> {
    let mut notes = Vec::new();
    for (action, name) in [(Action::Accept, "接受"), (Action::Reject, "拒绝")] {
        let ops = ReviseOps {
            all: Some(action),
            ..ReviseOps::default()
        };
        let why: Vec<String> = match revise::apply_with(out, &ops, false, cancel) {
            Ok(r) => r
                .rejected
                .iter()
                .map(|x| format!("修订 {}：{}", x.revision, x.why))
                .collect(),
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Err(e) => vec![e.to_string()],
        };
        if !why.is_empty() {
            notes.push(format!(
                "用 word_revise 全部{name}时有 {} 条做不了，要在 Word 里处理：{}{}",
                why.len(),
                why.iter().take(5).cloned().collect::<Vec<_>>().join("；"),
                if why.len() > 5 { "……" } else { "" }
            ));
        }
    }
    Ok(notes)
}

fn body_of<'a, 'i>(t: &'a roxmltree::Document<'i>) -> Result<Node<'a, 'i>> {
    t.descendants()
        .find(|n| patch::is(n, "body"))
        .ok_or_else(|| Error::Missing("w:body".into()))
}

// ---------- 一段拆成记号 ----------

/// 不透明的一样东西（不在纯文字里）
#[derive(Clone, Debug)]
pub(crate) struct Thing {
    pub start: usize,
    pub key: String,
    pub what: &'static str,
}

#[derive(Clone, Debug)]
enum Obj {
    Text,
    /// 域、内容控件（`Analyzed::regions` 的下标）：里面的字算一个记号
    Region(usize),
    /// 公式、图、脚注引用、符号
    Thing(&'static str),
}

/// 一个记号：段内第 `lo`..`hi` 个字（不透明的东西 `lo == hi`）
#[derive(Clone, Debug)]
struct Tok {
    key: String,
    lo: usize,
    hi: usize,
    obj: Obj,
}

impl Tok {
    fn text(&self) -> bool {
        matches!(self.obj, Obj::Text)
    }
}

struct PInfo {
    a: Analyzed,
    /// 只算这一段里的哪一截（域的开头、结尾两边都有字的段切成两半）：第几个字到第几个，哪个字节到哪个
    chars: (usize, usize),
    bytes: (usize, usize),
    toks: Vec<Tok>,
    key: String,
    plain: String,
}

/// 汉字、假名、谚文这类一个字一个记号的
fn wide(c: char) -> bool {
    matches!(c as u32,
        0x1100..=0x11FF | 0x2E80..=0x2FDF | 0x3040..=0x30FF | 0x3100..=0x31FF | 0x3400..=0x4DBF
        | 0x4E00..=0x9FFF | 0xA960..=0xA97F | 0xAC00..=0xD7FF | 0xF900..=0xFAFF
        | 0xFF66..=0xFF9F | 0x20000..=0x3FFFF)
}

/// 连成词的字（拉丁字母、数字……）
pub(crate) fn word_char(c: char) -> bool {
    c.is_alphanumeric() && !wide(c)
}

/// 段里不在纯文字里的东西：公式、图、对象、脚注尾注引用、符号、兼容结构
fn things(p: Node) -> Vec<Thing> {
    things_with(p, false)
}

pub(crate) fn things_with(p: Node, deleted: bool) -> Vec<Thing> {
    fn walk(n: Node, deleted: bool, out: &mut Vec<Thing>) {
        for c in n.children().filter(|c| c.is_element()) {
            let ns = c.tag_name().namespace();
            let name = c.tag_name().name();
            let found: Option<(&'static str, String)> =
                if ns == Some(NS_M) && matches!(name, "oMath" | "oMathPara") {
                    let latex: Vec<String> = if name == "oMath" {
                        vec![crate::math::latex_of(c).0]
                    } else {
                        c.descendants()
                            .filter(|d| is_ns(d, NS_M, "oMath"))
                            .map(|d| crate::math::latex_of(d).0)
                            .collect()
                    };
                    Some(("公式", format!("\u{2}式{}", latex.join("\u{3}"))))
                } else if ns == Some(NS_MC) && name == "AlternateContent" {
                    Some(("图", "\u{2}图".into()))
                } else if ns == Some(NS_W) {
                    match name {
                        "drawing" | "pict" | "object" => Some(("图", "\u{2}图".into())),
                        "footnoteReference" => Some(("脚注引用", "\u{2}注".into())),
                        "endnoteReference" => Some(("尾注引用", "\u{2}尾".into())),
                        "sym" => Some((
                            "符号",
                            format!(
                                "\u{2}符{}{}",
                                c.attribute((NS_W, "font")).unwrap_or(""),
                                c.attribute((NS_W, "char")).unwrap_or("")
                            ),
                        )),
                        "pPr" | "rPr" | "p" | "txbxContent" => continue,
                        "del" | "moveFrom" if !deleted => continue,
                        _ => None,
                    }
                } else {
                    None
                };
            match found {
                Some((what, key)) => out.push(Thing {
                    start: c.range().start,
                    key,
                    what,
                }),
                None => walk(c, deleted, out),
            }
        }
    }
    let mut out = Vec::new();
    walk(p, deleted, &mut out);
    out
}

const WHOLE: (usize, usize) = (0, usize::MAX);

/// `skip`：配上了的跨段的域的结构，不算记号；`bytes`：只算这一截（全段是 [`WHOLE`]）
fn pinfo(src: &str, p: Node, skip: &HashSet<usize>, bytes: (usize, usize)) -> PInfo {
    let a = Analyzed::without(src, p, skip);
    let within = |at: usize| bytes.0 <= at && at < bytes.1;
    let len = a.plain.len();
    let lo = (0..len).find(|k| a.start_of(*k) >= bytes.0).unwrap_or(len);
    let n = (lo..len).find(|k| a.start_of(*k) >= bytes.1).unwrap_or(len);
    let mut ts: Vec<(usize, Thing)> = things(p)
        .into_iter()
        .filter(|t| {
            within(t.start)
                && !a
                    .regions
                    .iter()
                    .any(|r| t.start >= r.start && t.start < r.end)
        })
        .map(|t| ((0..n).filter(|k| a.start_of(*k) < t.start).count(), t))
        .collect();
    ts.sort_by_key(|(k, t)| (*k, t.start));
    let at_thing: HashSet<usize> = ts.iter().map(|x| x.0).collect();
    let mut toks = Vec::new();
    let mut ti = 0;
    let mut k = lo;
    loop {
        while ti < ts.len() && ts[ti].0 <= k {
            let t = &ts[ti].1;
            toks.push(Tok {
                key: t.key.clone(),
                lo: k,
                hi: k,
                obj: Obj::Thing(t.what),
            });
            ti += 1;
        }
        if k >= n {
            break;
        }
        if let Some(g) = a.guard[k] {
            let mut e = k + 1;
            while e < n && a.guard[e] == Some(g) {
                e += 1;
            }
            let r = &a.regions[g];
            toks.push(Tok {
                key: format!("\u{1}{}:{}", r.kind, r.shown),
                lo: k,
                hi: e,
                obj: Obj::Region(g),
            });
            k = e;
            continue;
        }
        let mut e = k + 1;
        if word_char(a.plain[k]) {
            while e < n && a.guard[e].is_none() && word_char(a.plain[e]) && !at_thing.contains(&e) {
                e += 1;
            }
        }
        toks.push(Tok {
            key: a.plain[k..e].iter().collect(),
            lo: k,
            hi: e,
            obj: Obj::Text,
        });
        k = e;
    }
    let key = toks
        .iter()
        .map(|t| t.key.as_str())
        .collect::<Vec<_>>()
        .join("\u{4}");
    PInfo {
        plain: a.plain[lo..n].iter().collect(),
        a,
        chars: (lo, n),
        bytes,
        toks,
        key,
    }
}

/// 一块里的字（表格行、内容控件比的时候用）
fn all_text(n: Node) -> String {
    let mut s = String::new();
    for d in n.descendants() {
        if in_fallback(d) || d.ancestors().any(|a| patch::is(&a, "del")) {
            continue;
        }
        if patch::is(&d, "t") {
            s.push_str(d.text().unwrap_or(""));
        } else if patch::is(&d, "tab") {
            s.push('\t');
        } else if patch::is(&d, "p") {
            s.push('\n');
        }
    }
    s
}

/// 字的重合度：两边共有的字（按个数）× 2 ÷ 两边的字数
fn similarity(a: &str, b: &str) -> f64 {
    let (la, lb) = (a.chars().count(), b.chars().count());
    if la + lb == 0 {
        return 1.0;
    }
    let mut bag: HashMap<char, usize> = HashMap::new();
    for c in a.chars() {
        *bag.entry(c).or_default() += 1;
    }
    let mut common = 0;
    for c in b.chars() {
        if let Some(n) = bag.get_mut(&c)
            && *n > 0
        {
            *n -= 1;
            common += 1;
        }
    }
    (2 * common) as f64 / (la + lb) as f64
}

fn cut(s: &str) -> String {
    if s.chars().count() <= KEEP {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(KEEP).collect::<String>())
    }
}

/// 新稿 styles.xml 里有的样式 id
fn style_ids(doc: &Document) -> HashSet<String> {
    let pkg = doc.package();
    let rels = patch::Rels::of(doc, doc.main_part());
    let name = rels.by_type("styles").unwrap_or("word/styles.xml");
    let Ok(xml) = pkg.get_str(name) else {
        return HashSet::new();
    };
    let Ok(tree) = outline::parse(&xml) else {
        return HashSet::new();
    };
    tree.descendants()
        .filter(|n| patch::is(n, "style"))
        .filter_map(|n| n.attribute((NS_W, "styleId")).map(str::to_string))
        .collect()
}

/// 属性原文里 `w:val` 的值
fn val_of(raw: &str) -> Option<&str> {
    let i = raw.find(":val=")?;
    let rest = &raw[i + 5..];
    let q = rest.chars().next()?;
    let rest = &rest[1..];
    rest.find(q).map(|e| &rest[..e])
}

/// 原文里只用了 `w`（和 `xml`）这个前缀
fn prefixes_ok(raw: &str, w: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(?:<|</|\s)([A-Za-z_][\w.\-]*):").expect("正则"));
    re.captures_iter(raw)
        .all(|c| matches!(&c[1], p if p == w || p == "xml"))
}

fn has_sect(p: Node) -> bool {
    patch::child(p, "pPr").is_some_and(|pr| patch::child(pr, "sectPr").is_some())
}

/// 段和段之间可以夹着的标记
fn marker(n: &Node) -> bool {
    n.tag_name().namespace() == Some(NS_W)
        && matches!(
            n.tag_name().name(),
            "bookmarkStart"
                | "bookmarkEnd"
                | "commentRangeStart"
                | "commentRangeEnd"
                | "permStart"
                | "permEnd"
                | "proofErr"
        )
}

/// 段落标记没了时能并进去的下一段（同一个容器里紧跟着，这一段没有分节符）
fn next_p<'a, 'i>(p: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    if has_sect(p) {
        return None;
    }
    let next = p
        .next_siblings()
        .skip(1)
        .filter(|s| s.is_element())
        .find(|s| !marker(s))?;
    patch::is(&next, "p").then_some(next)
}

/// 紧挨着的前一段（能并进这一段：没有分节符）
fn prev_p<'a, 'i>(p: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    let prev = p
        .prev_siblings()
        .skip(1)
        .filter(|s| s.is_element())
        .find(|s| !marker(s))?;
    (patch::is(&prev, "p") && !has_sect(prev)).then_some(prev)
}

// ---------- 一个容器里的块 ----------

enum Block<'a, 'i> {
    P(Node<'a, 'i>, Box<PInfo>),
    T(Node<'a, 'i>),
    /// 块级内容控件、customXml：不比里面，字不同只列出
    O(Node<'a, 'i>, String),
}

impl<'a, 'i> Block<'a, 'i> {
    fn node(&self) -> Node<'a, 'i> {
        match self {
            Block::P(n, _) | Block::T(n) | Block::O(n, _) => *n,
        }
    }

    fn key(&self) -> String {
        match self {
            Block::P(_, i) => format!("P{}", i.key),
            Block::T(_) => "T".into(),
            Block::O(_, t) => format!("O{t}"),
        }
    }

    fn para(&self) -> Option<&PInfo> {
        match self {
            Block::P(_, i) => Some(i),
            _ => None,
        }
    }
}

/// 一个容器里要对齐的块：段、表格、里面有段的别的东西
fn block_nodes<'a, 'i>(c: Node<'a, 'i>) -> Vec<Node<'a, 'i>> {
    c.children()
        .filter(|n| patch::is(n, "tbl") || n.descendants().any(|d| patch::is(&d, "p")))
        .collect()
}

/// 一截里的块；头尾两段可能只算一半
fn blocks<'a, 'i>(
    src: &str,
    nodes: &[Node<'a, 'i>],
    part: &Stretch,
    skip: &HashSet<usize>,
) -> Vec<Block<'a, 'i>> {
    let list = &nodes[part.blocks.clone()];
    list.iter()
        .enumerate()
        .map(|(k, n)| {
            if patch::is(n, "p") {
                let from = part.from.filter(|_| k == 0).unwrap_or(WHOLE.0);
                let to = part.to.filter(|_| k + 1 == list.len()).unwrap_or(WHOLE.1);
                Block::P(*n, Box::new(pinfo(src, *n, skip, (from, to))))
            } else if patch::is(n, "tbl") {
                Block::T(*n)
            } else {
                Block::O(*n, all_text(*n))
            }
        })
        .collect()
}

fn rows<'a, 'i>(t: Node<'a, 'i>) -> Vec<Node<'a, 'i>> {
    t.children().filter(|c| patch::is(c, "tr")).collect()
}

fn cells<'a, 'i>(tr: Node<'a, 'i>) -> Vec<Node<'a, 'i>> {
    tr.children().filter(|c| patch::is(c, "tc")).collect()
}

/// 一行各格跨几列
fn spans(tr: Node) -> Vec<usize> {
    cells(tr)
        .iter()
        .map(|c| {
            patch::child(*c, "tcPr")
                .and_then(|pr| patch::child(pr, "gridSpan"))
                .and_then(|n| n.attribute((NS_W, "val")))
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(1)
        })
        .collect()
}

fn row_key(tr: Node) -> String {
    let cs = cells(tr);
    format!(
        "{}\u{5}{}",
        cs.iter()
            .map(|c| all_text(*c))
            .collect::<Vec<_>>()
            .join("\u{4}"),
        cs.len()
    )
}

// ---------- 写 ----------

type Property = (String, String);

/// 一段要改的段落属性和段首
struct ParaEdit {
    range: (usize, usize),
    open: (usize, usize),
    ppr: Option<(usize, usize)>,
    kids: Vec<Property>,
    mark_kids: Vec<Property>,

    /// 段落标记的修订（`<w:ins …/>`、`<w:del …/>`）
    mark: Option<String>,
    /// 放在段落属性后面的（整段换写时旧稿的字）
    front: String,
    self_closing: bool,
    /// 在段的中间切开、夹进抄来的删除（域的开头后面、结尾前面）
    splits: Vec<Split>,
}

/// 把一段切成两段，抄来的删除夹在中间：前半截的段落标记标删除，接受以后并回一段
struct Split {
    at: usize,
    /// 在域的开头后面切（抄来的第一段接着开头写）；不是就在域的结尾前面切（最后一段接着写结尾）
    head: bool,
    /// 前半截的段落属性
    ppr: String,
    /// 后半截的开头标签前面、段落属性后面
    before: String,
    after: String,
}

/// 删掉的字挂在哪
enum At {
    Before(usize),
    After(usize),
    Byte(usize),
    Front,
}

/// 重写一个 run 时的一截
enum Pc {
    T(String),
    Raw(String),
}

enum G {
    Keep(Option<usize>, Vec<Pc>),
    Ins(Vec<Pc>),
    Del(String),
}

fn push_pc(groups: &mut Vec<G>, ins: bool, fmt: Option<usize>, pc: Pc) {
    let same = match groups.last() {
        Some(G::Keep(f, _)) => !ins && *f == fmt,
        Some(G::Ins(_)) => ins,
        _ => false,
    };
    if !same {
        groups.push(if ins {
            G::Ins(Vec::new())
        } else {
            G::Keep(fmt, Vec::new())
        });
    }
    let list = match groups.last_mut() {
        Some(G::Keep(_, l)) | Some(G::Ins(l)) => l,
        _ => return,
    };
    match (list.last_mut(), pc) {
        (Some(Pc::T(s)), Pc::T(t)) => s.push_str(&t),
        (_, pc) => list.push(pc),
    }
}

struct Cx<'s> {
    paired_props: HashMap<i64, usize>,
    track: bool,
    skipped_rows: BTreeSet<usize>,
    /// 两稿都有、跨列不一样的行数
    respanned: usize,
    formats: usize,
    notices: BTreeSet<String>,
    omitted: BTreeSet<String>,
    w: String,
    /// 两稿 WordprocessingML 的前缀相同
    same_prefix: bool,
    osrc: &'s str,
    nsrc: &'s str,
    /// 段的开头（字节）→ 段落编号
    ono: HashMap<usize, usize>,
    nno: HashMap<usize, usize>,
    /// 新稿正文每段的开头（排好的）
    nstarts: Vec<usize>,
    /// 旧稿的段 → 核对时的序号
    oord: HashMap<usize, usize>,
    nread: &'s Reading,
    styles: HashSet<String>,
    nums: HashSet<String>,
    ids: Ids,
    author: String,
    date: String,
    /// 写了几个修订元素
    marks: usize,
    patches: Vec<Patch>,
    seq: usize,
    edits: BTreeMap<usize, ParaEdit>,
    // 新段、旧段的字节起点。末尾加段时可能借前一个段落标记。
    last_pair: Option<(usize, usize, Vec<Property>)>,
    /// 段落标记标过修订的段
    marked: HashSet<usize>,
    /// （位置，先后，一处）
    items: Vec<(usize, usize, Item)>,
    /// 旧稿里没写成修订的段（核对的序号）
    dropped: BTreeSet<usize>,
    extra_empty: Vec<String>,
    /// 留在 `w:ins` 外面的域结构（`fldChar`、`instrText` 在新稿里的开头）
    bare: HashSet<usize>,
    /// 正在对齐的这一截的两头
    edge: Edge,
    /// 两份配上了的跨段的域：每个的结构
    paired: Vec<Vec<usize>>,
    /// `bare` 里真的留在加的字外面的，和域代码跟旧稿不一样的域的结构
    kept_out: HashSet<usize>,
    cancel: &'s Cancel,
}

impl<'s> Cx<'s> {
    fn attrs(&mut self) -> String {
        self.revision_attrs().1
    }
    fn revision_attrs(&mut self) -> (i64, String) {
        let id = self.ids.revision();
        self.marks += 1;
        let w = &self.w;
        (
            id,
            format!(
                r#"{w}:id="{id}" {w}:author="{}" {w}:date="{}""#,
                self.author, self.date
            ),
        )
    }

    fn patch(&mut self, range: (usize, usize), text: String) {
        self.seq += 1;
        self.patches.push(Patch {
            range,
            text,
            seq: self.seq,
        });
    }

    fn item(&mut self, pos: usize, it: Item) {
        self.seq += 1;
        self.items.push((pos, self.seq, it));
    }

    /// 新稿第几段、在哪、标签
    fn place(&self, p: Node) -> (Option<usize>, Option<Container>, String) {
        let no = self.nno.get(&p.range().start).copied();
        match no.and_then(|n| self.nread.paras.get(n - 1)) {
            Some(pp) => (Some(pp.para), Some(pp.container.clone()), pp.label.clone()),
            None => (
                no,
                None,
                no.map(|n| format!("第 {n} 段")).unwrap_or_default(),
            ),
        }
    }

    fn old_no(&self, p: Node) -> Option<usize> {
        self.ono.get(&p.range().start).copied()
    }

    /// 插在这个位置的段在新稿第几段前
    fn before_no(&self, pos: usize) -> usize {
        self.nstarts.partition_point(|s| *s < pos) + 1
    }

    /// 容器（正文、格子）在哪
    fn where_of(&self, c: Node) -> Option<Container> {
        if patch::is(&c, "body") {
            return Some(Container::Body);
        }
        let p = c
            .descendants()
            .find(|d| patch::is(d, "p") && d.ancestors().find(|a| patch::is(a, "tc")) == Some(c))?;
        self.place(p).1
    }

    fn pedit(&mut self, p: Node, a: &Analyzed) -> &mut ParaEdit {
        let src = self.nsrc;
        self.edits.entry(a.range.0).or_insert_with(|| {
            let tag = &src[a.open.0..a.open.1];
            ParaEdit {
                range: a.range,
                open: a.open,
                ppr: a.ppr,
                kids: a.ppr_kids.clone(),
                mark_kids: a.mark.clone(),

                mark: None,
                front: String::new(),
                self_closing: a.open.1 == a.range.1
                    && tag.ends_with("/>")
                    && p.first_child().is_none(),
                splits: Vec::new(),
            }
        })
    }

    /// 段落标记标插入（`ins`）或删除；已经标过的交 false
    fn mark(&mut self, p: Node, ins: bool) -> bool {
        let at = p.range().start;
        if !self.marked.insert(at) {
            return false;
        }
        let a = Analyzed::of(self.nsrc, p);
        let attrs = self.attrs();
        let x = format!("<{}:{} {attrs}/>", self.w, if ins { "ins" } else { "del" });
        self.pedit(p, &a).mark = Some(x);
        true
    }

    /// 旧稿 run 的格式能不能搬进新稿：去掉修订记号、新稿没有的字符样式、别的命名空间
    fn rpr_of(&self, kids: &[(String, String)]) -> String {
        if !self.same_prefix {
            return String::new();
        }
        let keep: Vec<(String, String)> = kids
            .iter()
            .filter(|(n, raw)| {
                !matches!(
                    n.as_str(),
                    "rPrChange" | "ins" | "del" | "moveFrom" | "moveTo" | "oMath"
                ) && prefixes_ok(raw, &self.w)
                    && (n != "rStyle" || val_of(raw).is_some_and(|v| self.styles.contains(v)))
            })
            .cloned()
            .collect();
        props(&self.w, "rPr", keep, RPR_ORDER)
    }

    /// 旧稿段落属性里搬得过来的几样
    fn ppr_of(&self, kids: &[(String, String)]) -> Vec<(String, String)> {
        if !self.same_prefix {
            return Vec::new();
        }
        kids.iter()
            .filter(|(n, raw)| {
                matches!(
                    n.as_str(),
                    "pStyle"
                        | "keepNext"
                        | "keepLines"
                        | "spacing"
                        | "ind"
                        | "jc"
                        | "outlineLvl"
                        | "contextualSpacing"
                ) && prefixes_ok(raw, &self.w)
                    && (n != "pStyle" || val_of(raw).is_some_and(|v| self.styles.contains(v)))
            })
            .cloned()
            .collect()
    }

    /// 按旧稿 run 合并，不能给每个字复制整份属性。
    fn del_xml(
        &mut self,
        a: &Analyzed,
        indices: impl Iterator<Item = usize>,
        fallback: &str,
    ) -> String {
        let mut indices = indices.peekable();
        if indices.peek().is_none() {
            return String::new();
        }
        let w = self.w.clone();
        let mut out = format!("<{w}:del {}>", self.attrs());
        while let Some(&k) = indices.peek() {
            let ri = a.run_of(k);
            let run = a.runs.get(ri);
            #[cfg(all(test, feature = "samples"))]
            RUN_COPIES.with(|n| n.set(n.get() + 1));
            let rpr = run.map_or_else(
                || fallback.to_string(),
                |r| {
                    if self.track {
                        let attrs = self.old_properties(&r.rpr);
                        if attrs.is_empty() {
                            String::new()
                        } else {
                            format!("<{0}:rPr>{attrs}</{0}:rPr>", self.w)
                        }
                    } else {
                        self.rpr_of(&r.rpr)
                    }
                },
            );
            out.push_str(&format!("<{w}:r>{rpr}"));
            let mut t = String::new();
            let flush = |out: &mut String, t: &mut String| {
                if !t.is_empty() {
                    out.push_str(&format!(
                        r#"<{w}:delText xml:space="preserve">{}</{w}:delText>"#,
                        esc(t)
                    ));
                    t.clear();
                }
            };
            while let Some(j) = indices.next_if(|j| a.run_of(*j) == ri) {
                let c = &a.plain[j];
                match c {
                    '\t' => {
                        flush(&mut out, &mut t);
                        out.push_str(&format!("<{w}:tab/>"));
                    }
                    '\n' => {
                        flush(&mut out, &mut t);
                        out.push_str(&format!("<{w}:br/>"));
                    }
                    c => t.push(*c),
                }
            }
            flush(&mut out, &mut t);
            out.push_str(&format!("</{w}:r>"));
        }
        out.push_str(&format!("</{w}:del>"));
        out
    }

    /// 旧稿的一段抄成整段删除；`kids` 给了就用它当段落属性；`mark` 段落标记标删除
    fn copy_para(
        &mut self,
        info: &PInfo,
        kids: Option<Vec<(String, String)>>,
        mark: bool,
    ) -> String {
        let (ppr, del) = self.copy_parts(info, kids, mark);
        let w = &self.w;
        format!("<{w}:p>{ppr}{del}</{w}:p>")
    }

    /// 同 [`Cx::copy_para`]，段落属性和字分开交
    fn copy_parts(
        &mut self,
        info: &PInfo,
        kids: Option<Vec<(String, String)>>,
        mark: bool,
    ) -> (String, String) {
        let a = &info.a;
        let w = self.w.clone();
        if self.track
            && a.ppr_kids.iter().any(|(name, raw)| {
                name == "pStyle" && !val_of(raw).is_some_and(|v| self.styles.contains(v))
            })
        {
            self.notices
                .insert("旧稿的 pStyle 在新稿里无法引用，已去掉".into());
        }
        let mut kids = kids.unwrap_or_else(|| {
            if !self.track {
                return self.ppr_of(&a.ppr_kids);
            }
            a.ppr_kids
                .iter()
                .filter(|(n, _)| !matches!(n.as_str(), "sectPr" | "rPr" | "pPrChange"))
                .filter(|k| !self.old_properties(std::slice::from_ref(k)).is_empty())
                .cloned()
                .collect()
        });
        if mark {
            kids.retain(|(n, _)| n != "rPr");
            kids.push((
                "rPr".into(),
                format!("<{w}:rPr><{w}:del {}/></{w}:rPr>", self.attrs()),
            ));
        }
        let ppr = props(&w, "pPr", kids, PPR_ORDER);
        (ppr, self.del_xml(a, info.chars.0..info.chars.1, ""))
    }

    /// 几段删除放在 `p` 里域的开头后面（`at`）：第一段接着开头写，`p` 剩下的另起一段
    fn split_head(&mut self, p: Node, at: usize, dels: &[(Node, &PInfo)]) {
        let w = self.w.clone();
        let mut ppr = String::new();
        let mut before = String::new();
        for (k, (_, info)) in dels.iter().enumerate() {
            if k == 0 {
                let (pr, del) = self.copy_parts(info, None, true);
                ppr = pr;
                before = format!("{del}</{w}:p>");
            } else {
                before.push_str(&self.copy_para(info, None, true));
            }
        }
        let a = Analyzed::of(self.nsrc, p);
        self.pedit(p, &a).splits.push(Split {
            at,
            head: true,
            ppr,
            before,
            after: String::new(),
        });
    }

    /// 几段删除放在 `p` 里域的结尾前面（`at`）：`p` 前面的字自成一段，最后一段接着写结尾
    fn split_tail(&mut self, p: Node, at: usize, dels: &[(Node, &PInfo)]) {
        let w = self.w.clone();
        let a = Analyzed::of(self.nsrc, p);
        let mut kids = a.ppr_kids.clone();
        kids.retain(|(n, _)| !matches!(n.as_str(), "rPr" | "sectPr" | "pPrChange"));
        let mark: String = a.mark.iter().map(|k| k.1.as_str()).collect();
        kids.push((
            "rPr".into(),
            format!("<{w}:rPr><{w}:del {}/>{mark}</{w}:rPr>", self.attrs()),
        ));
        let mut before = format!("</{w}:p>");
        let mut after = String::new();
        for (k, (_, info)) in dels.iter().enumerate() {
            if k + 1 == dels.len() {
                after = self.copy_parts(info, None, false).1;
            } else {
                before.push_str(&self.copy_para(info, None, true));
            }
        }
        self.pedit(p, &a).splits.push(Split {
            at,
            head: false,
            ppr: props(&w, "pPr", kids, PPR_ORDER),
            before,
            after,
        });
    }

    /// 把一块（段或表格行）里的 run 包进 `w:ins`：紧挨着的几个 run 包一层；[`Cx::bare`] 里的域结构留在外面，
    /// 和字在同一个 run 里的把 run 切开
    fn wrap_runs(&mut self, scope: Node, para: bool, bytes: (usize, usize)) {
        let runs: Vec<Node> = scope
            .descendants()
            .filter(|d| {
                patch::is(d, "r")
                    && bytes.0 <= d.range().start
                    && d.range().start < bytes.1
                    && !d
                        .ancestors()
                        .skip(1)
                        .any(|a| patch::is(&a, "r") || is_ns(&a, NS_MC, "AlternateContent"))
                    && (!para || d.ancestors().skip(1).find(|a| patch::is(a, "p")) == Some(scope))
            })
            .collect();
        let mut groups: Vec<(usize, usize)> = Vec::new();
        let mut last: Option<Node> = None;
        for r in runs {
            // （留在外面吗，这一截的开头）
            let mut parts: Vec<(bool, usize)> = Vec::new();
            if !self.bare.is_empty() {
                for c in r
                    .children()
                    .filter(|c| c.is_element() && !patch::is(c, "rPr"))
                {
                    let out = self.bare.contains(&c.range().start);
                    if parts.last().is_none_or(|p| p.0 != out) {
                        parts.push((out, c.range().start));
                    }
                }
            }
            if parts.iter().any(|p| p.0) {
                self.kept_out.extend(
                    r.children()
                        .map(|c| c.range().start)
                        .filter(|x| self.bare.contains(x)),
                );
                self.wrap_parts(r, &parts);
                last = None;
                continue;
            }
            let follows = last.is_some_and(|l| {
                l.next_siblings()
                    .skip(1)
                    .find(|s| s.is_element())
                    .is_some_and(|s| s == r)
            });
            match groups.last_mut() {
                Some(g) if follows => g.1 = r.range().end,
                _ => groups.push((r.range().start, r.range().end)),
            }
            last = Some(r);
        }
        let w = self.w.clone();
        for (s, e) in groups {
            let open = format!("<{w}:ins {}>", self.attrs());
            self.patch((s, s), open);
            self.patch((e, e), format!("</{w}:ins>"));
        }
    }

    /// 一个 run 里有要留在外面的域结构：别的几截各包一层，中间把 run 切开（开头标签和格式照抄）
    fn wrap_parts(&mut self, r: Node, parts: &[(bool, usize)]) {
        let (w, src) = (self.w.clone(), self.nsrc);
        let mut head = src[r.range().start..patch::start_tag_end(src, r)].to_string();
        if let Some(pr) = patch::child(r, "rPr") {
            head.push_str(&src[pr.range()]);
        }
        let close = format!(
            "</{}>",
            head[1..]
                .split([' ', '>', '\n', '\t', '\r'])
                .next()
                .unwrap_or("w:r")
        );
        for (k, (out, at)) in parts.iter().enumerate() {
            let open = if *out {
                String::new()
            } else {
                format!("<{w}:ins {}>", self.attrs())
            };
            if k == 0 {
                self.patch((r.range().start, r.range().start), open);
            } else {
                let end = if *out {
                    format!("{close}</{w}:ins>")
                } else {
                    close.clone()
                };
                self.patch((*at, *at), format!("{end}{open}{head}"));
            }
        }
        if parts.last().is_some_and(|p| !p.0) {
            let end = r.range().end;
            self.patch((end, end), format!("</{w}:ins>"));
        }
    }

    // ---------- 对齐 ----------

    fn container(&mut self, oc: Node, nc: Node) -> Result<()> {
        let (on, nn) = (block_nodes(oc), block_nodes(nc));
        let (of, nf) = (spans::find(&on), spans::find(&nn));
        let (zones, used) = spans::zones(&of, &nf, on.len(), nn.len());
        let (mut oskip, mut nskip) = (HashSet::new(), HashSet::new());
        for (o, n) in used {
            oskip.extend(&o.pieces);
            nskip.extend(&n.pieces);
            self.paired.push(n.pieces.clone());
            // 域代码不一样：拒绝以后还是新稿的，要说
            if !o.code.split_whitespace().eq(n.code.split_whitespace()) {
                self.kept_out.extend(&n.pieces);
            }
        }
        self.bare.extend(&nskip);
        let outer = self.edge;
        for Zone { old, new, edge } in zones {
            self.edge = edge;
            let prev = new.blocks.start.checked_sub(1).map(|k| nn[k]);
            // 这一截到段中间的域结尾为止：后面的段不在这一截里，并不过去
            let next = match edge.tail {
                Some(_) => None,
                None => nn.get(new.blocks.end).copied(),
            };
            let ob = blocks(self.osrc, &on, &old, &oskip);
            let nb = blocks(self.nsrc, &nn, &new, &nskip);
            self.zone(&ob, &nb, prev, next, nc)?;
        }
        self.edge = outer;
        Ok(())
    }

    /// 对齐一截；`prev`、`next` 是新稿里紧挨着这一截前后的块
    fn zone<'a, 'i>(
        &mut self,
        ob: &[Block],
        nb: &[Block<'a, 'i>],
        mut prev: Option<Node<'a, 'i>>,
        next: Option<Node<'a, 'i>>,
        nc: Node,
    ) -> Result<()> {
        let okeys: Vec<String> = ob.iter().map(Block::key).collect();
        let nkeys: Vec<String> = nb.iter().map(Block::key).collect();
        let ops = lcs(&okeys, &nkeys, MAX_D).unwrap_or_else(|| replace_all(ob.len(), nb.len()));
        let (mut gi, mut gj) = (0, 0);
        for op in ops {
            if let Op::Same(i, j) = op {
                self.cancel.check()?;
                self.gap(&ob[gi..i], &nb[gj..j], prev, Some(nb[j].node()), nc)?;
                self.same(&ob[i], &nb[j])?;
                prev = Some(nb[j].node());
                (gi, gj) = (i + 1, j + 1);
            }
        }
        self.gap(&ob[gi..], &nb[gj..], prev, next, nc)
    }

    /// 记号一样的一对
    fn same(&mut self, o: &Block, n: &Block) -> Result<()> {
        match (o, n) {
            (Block::P(_, oi), Block::P(nn, ni)) => self.format(*nn, oi, ni),
            (Block::T(ot), Block::T(nt)) => self.table(*ot, *nt)?,
            _ => {}
        }
        Ok(())
    }

    /// 配上的一对（记号可能不一样）
    fn pair(&mut self, o: &Block, n: &Block) -> Result<()> {
        match (o, n) {
            (Block::P(on, oi), Block::P(nn, ni)) => {
                if oi.key == ni.key {
                    self.format(*nn, oi, ni);
                } else {
                    self.changed(*on, oi, *nn, ni);
                }
            }
            (Block::T(ot), Block::T(nt)) => self.table(*ot, *nt)?,
            (Block::O(on, ot), Block::O(nn, nt)) if ot != nt => {
                let (para, container, label) = self.first_place(*nn);
                self.item(
                    nn.range().start,
                    Item {
                        kind: Kind::Unmarked,
                        para,
                        old_para: on
                            .descendants()
                            .find(|d| patch::is(d, "p"))
                            .and_then(|p| self.old_no(p)),
                        container,
                        label,
                        before: cut(ot.trim()),
                        after: cut(nt.trim()),
                        note: Some("内容控件里的字不同：只列出，没写成修订".into()),
                    },
                );
            }
            _ => {}
        }
        Ok(())
    }

    /// 一块里第一段的位置
    fn first_place(&self, n: Node) -> (Option<usize>, Option<Container>, String) {
        match n.descendants().find(|d| patch::is(d, "p")) {
            Some(p) => self.place(p),
            None => (None, None, String::new()),
        }
    }

    /// 没对上的一块：配对，其余整段加删
    fn gap(
        &mut self,
        ob: &[Block],
        nb: &[Block],
        prev: Option<Node>,
        next: Option<Node>,
        nc: Node,
    ) -> Result<()> {
        if ob.is_empty() && nb.is_empty() {
            return Ok(());
        }
        let pairs = pair_up(ob, nb);
        let (mut i, mut j) = (0, 0);
        let mut prev = prev;
        for (pi, pj) in pairs.iter().copied().chain([(ob.len(), nb.len())]) {
            let seg_next = if pj < nb.len() {
                Some(nb[pj].node())
            } else {
                next
            };
            let dels: Vec<&Block> = ob[i..pi].iter().collect();
            let adds: Vec<&Block> = nb[j..pj].iter().collect();
            self.segment(dels, adds, prev, seg_next, nc)?;
            if pi < ob.len() {
                self.pair(&ob[pi], &nb[pj])?;
                prev = Some(nb[pj].node());
            }
            (i, j) = (pi + 1, pj + 1);
        }
        Ok(())
    }

    /// 段落标记没了时能并进去的下一段（[`next_p`]），不越过这一截的末尾
    fn joins<'a, 'i>(&self, p: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
        next_p(p).filter(|_| self.edge.tail.is_none_or(|t| t.0 != p.range().start))
    }

    /// 两个配对之间：旧稿多的整段删、新稿多的整段加
    fn segment(
        &mut self,
        mut dels: Vec<&Block>,
        mut adds: Vec<&Block>,
        prev: Option<Node>,
        next: Option<Node>,
        nc: Node,
    ) -> Result<()> {
        // 加的段在末尾、后面又不是段落（并不过去）时，和最后一个删的段配成一对
        let mut tail = None;
        if let (Some(di), Some(aj)) = (
            dels.iter().rposition(|b| b.para().is_some()),
            adds.iter().rposition(|b| b.para().is_some()),
        ) && aj + 1 == adds.len()
            && self.joins(adds[aj].node()).is_none()
        {
            tail = Some((dels.remove(di), adds.remove(aj)));
        }
        // 旧稿多的整张表、内容控件：不插回，只列出
        for b in dels.iter().filter(|b| b.para().is_none()) {
            self.drop_block(b, next.or(prev));
        }
        let d_ps: Vec<(Node, &PInfo)> = dels
            .iter()
            .filter_map(|b| b.para().map(|i| (b.node(), i)))
            .collect();
        let first_add = adds.first().map(|b| b.node());
        let follower = first_add.or(tail.map(|t| t.1.node())).or(next);
        let mut copies_first = false;
        if !d_ps.is_empty() {
            let prev_ok = prev.filter(|pv| {
                patch::is(pv, "p") && !has_sect(*pv) && !self.marked.contains(&pv.range().start)
            });
            let at = |e: Option<(usize, usize)>, p: Option<Node>| {
                e.filter(|e| p.is_some_and(|p| p.range().start == e.0))
                    .map(|e| e.1)
            };
            if let Some(f) = follower.filter(|f| patch::is(f, "p")) {
                let pos = f.range().start;
                if let Some(x) = at(self.edge.head, Some(f)) {
                    self.split_head(f, x, &d_ps);
                } else {
                    let mut xml = String::new();
                    for (_, info) in &d_ps {
                        xml.push_str(&self.copy_para(info, None, true));
                    }
                    self.patch((pos, pos), xml);
                }
                copies_first = first_add == Some(f);
                for (on, info) in &d_ps {
                    self.deleted_item(*on, info, pos, nc, None);
                }
            } else if let (Some(pv), Some(x)) = (prev, at(self.edge.tail, prev)) {
                self.split_tail(pv, x, &d_ps);
                for (on, info) in &d_ps {
                    self.deleted_item(*on, info, pv.range().end, nc, None);
                }
            } else if let Some(pv) = prev_ok {
                self.mark(pv, false);
                let pa = Analyzed::of(self.nsrc, pv);
                let kids: Vec<(String, String)> = pa
                    .ppr_kids
                    .iter()
                    .filter(|(n, _)| !matches!(n.as_str(), "rPr" | "sectPr" | "pPrChange"))
                    .cloned()
                    .collect();
                let pos = pv.range().end;
                let mut xml = String::new();
                let last = d_ps.len() - 1;
                for (k, (_, info)) in d_ps.iter().enumerate() {
                    xml.push_str(&if k == last {
                        self.copy_para(info, Some(kids.clone()), false)
                    } else {
                        self.copy_para(info, None, true)
                    });
                }
                self.patch((pos, pos), xml);
                for (on, info) in &d_ps {
                    self.deleted_item(
                        *on,
                        info,
                        pos,
                        nc,
                        Some("后面不是段落：前一段的段落标记一起标了删除".into()),
                    );
                }
            } else {
                for (on, info) in &d_ps {
                    self.drop_para(*on, info, follower.or(prev));
                }
            }
        }
        // 新稿多的
        let mut k = 0;
        while k < adds.len() {
            match adds[k] {
                Block::T(t) => {
                    self.insert_table(*t);
                    k += 1;
                }
                Block::O(n, text) => {
                    let (para, container, label) = self.first_place(*n);
                    self.item(
                        n.range().start,
                        Item {
                            kind: Kind::Unmarked,
                            para,
                            old_para: None,
                            container,
                            label,
                            before: String::new(),
                            after: cut(text.trim()),
                            note: Some("新稿多了一块内容控件：只列出，没写成修订".into()),
                        },
                    );
                    k += 1;
                }
                Block::P(..) => {
                    let e = (k..adds.len())
                        .find(|e| adds[*e].para().is_none())
                        .unwrap_or(adds.len());
                    let run: Vec<(Node, &PInfo)> = adds[k..e]
                        .iter()
                        .filter_map(|b| b.para().map(|i| (b.node(), i)))
                        .collect();
                    self.added(&run, copies_first && k == 0);
                    k = e;
                }
            }
        }
        if let Some((o, n)) = tail {
            self.pair(o, n)?;
        }
        Ok(())
    }

    fn deleted_item(&mut self, on: Node, info: &PInfo, pos: usize, nc: Node, note: Option<String>) {
        let para = self.before_no(pos);
        let container = self.where_of(nc);
        let label = match &container {
            Some(Container::Table { table, row, col }) => {
                format!("表格 {table} 第 {row} 行第 {col} 格，第 {para} 段前")
            }
            _ => format!("第 {para} 段前"),
        };
        let note = note.or_else(|| {
            info.toks.iter().find_map(|t| match t.obj {
                Obj::Thing(what) => Some(format!("旧稿这段的{what}没抄过来，只抄了字")),
                _ => None,
            })
        });
        self.item(
            pos,
            Item {
                kind: Kind::Deleted,
                para: Some(para),
                old_para: self.old_no(on),
                container,
                label,
                before: cut(&info.plain),
                after: String::new(),
                note,
            },
        );
    }

    /// 旧稿的段删了、又写不成删除修订：不抄，只列出
    fn drop_para(&mut self, on: Node, info: &PInfo, near: Option<Node>) {
        if let Some(o) = self.oord.get(&on.range().start) {
            self.dropped.insert(*o);
        }

        let old = self.old_no(on);
        let pos = near.map_or(usize::MAX - 1, |p| p.range().start);
        self.item(
            pos,
            Item {
                kind: Kind::Unmarked,
                para: None,
                old_para: old,
                container: None,
                label: old.map(|n| format!("旧稿第 {n} 段")).unwrap_or_default(),
                before: cut(&info.plain),
                after: String::new(),
                note: Some(
                    "这一段新稿里没了，可它前后都不是段落（表格、格子的边上），写不成删除修订，没抄进文件"
                        .into(),
                ),
            },
        );
    }

    /// 旧稿多的表格、内容控件
    fn drop_block(&mut self, b: &Block, near: Option<Node>) {
        let n = b.node();
        let first = n.descendants().find(|d| patch::is(d, "p"));
        let old = first.and_then(|p| self.old_no(p));
        let (note, label) = match b {
            Block::T(_) => {
                self.skipped_rows.extend(
                    n.descendants()
                        .filter(|r| patch::is(r, "tr"))
                        .map(|r| r.range().start),
                );
                for p in n.descendants().filter(|d| patch::is(d, "p")) {
                    if let Some(o) = self.oord.get(&p.range().start) {
                        self.dropped.insert(*o);
                    }
                }
                (
                    "旧稿的这张表格新稿里没了：没写成修订（Word 里删表格请用户自己标）",
                    old.map(|o| format!("旧稿第 {o} 段起的表格"))
                        .unwrap_or_default(),
                )
            }
            _ => (
                "旧稿的这块内容控件新稿里没了：只列出，没写成修订",
                old.map(|o| format!("旧稿第 {o} 段起的内容控件"))
                    .unwrap_or_default(),
            ),
        };
        let pos = near.map_or(usize::MAX - 1, |p| p.range().start);
        self.item(
            pos,
            Item {
                kind: Kind::Unmarked,
                para: None,
                old_para: old,
                container: None,
                label,
                before: cut(all_text(n).trim()),
                after: String::new(),
                note: Some(note.into()),
            },
        );
    }

    /// 新稿整段加的几段（紧挨着的）
    fn added(&mut self, run: &[(Node, &PInfo)], after_copies: bool) {
        let Some(&(first, _)) = run.first() else {
            return;
        };
        let last = run[run.len() - 1].0;
        let last_has_follower = self.joins(last).is_some();
        // 域的结尾在最后这一段：前一段的段落标记总能借，这一段的分节符拒绝以后归前一段
        let ends_field = self.edge.tail.is_some_and(|t| t.0 == last.range().start);
        let borrow_previous = !last_has_follower
            && !after_copies
            && !run
                .iter()
                .any(|(p, _)| has_sect(*p) && !(ends_field && *p == last))
            && prev_p(first).is_some_and(|p| self.mark(p, true));
        if self.track
            && borrow_previous
            && let Some(prev) = prev_p(first)
        {
            // 拒绝插入时合并段落，保留最后一个标记上的属性。
            let (old, ordinal) = if let Some((_, old_pos, attrs)) = self
                .last_pair
                .take()
                .filter(|(pos, _, _)| *pos == prev.range().start)
            {
                (attrs, self.oord.get(&old_pos).copied())
            } else {
                let old = self.edits[&prev.range().start]
                    .kids
                    .iter()
                    .filter(|(k, _)| !matches!(k.as_str(), "rPr" | "sectPr" | "pPrChange"))
                    .cloned()
                    .collect();
                (old, None)
            };
            let change = self.format_change("pPr", &old, ordinal);
            self.pedit(last, &run.last().unwrap().1.a)
                .kids
                .push(("pPrChange".into(), change));
        }
        for (k, (p, info)) in run.iter().enumerate() {
            let has_follower = k + 1 < run.len() || last_has_follower;
            let (para, container, label) = self.place(*p);
            let mut n = if has_sect(*p) && !(borrow_previous && *p == last) {
                self.extra_empty.push(label.clone());
                Some("保留分节符，全部拒绝后这里会剩一个空段".to_string())
            } else if has_follower {
                self.mark(*p, true);
                None
            } else if borrow_previous {
                Some("后面不是段落：前一段的段落标记一起标了插入".to_string())
            } else {
                self.extra_empty.push(label.clone());
                Some("后面没有能并的段落，全部拒绝后这里会剩一个空段".to_string())
            };
            self.wrap_runs(*p, true, info.bytes);
            if info
                .toks
                .iter()
                .any(|t| matches!(t.obj, Obj::Thing("公式")))
            {
                n = Some(format!(
                    "{}段里的公式没法标成修订，照新稿留着",
                    n.map(|x| format!("{x}；")).unwrap_or_default()
                ));
            }
            self.item(
                p.range().start,
                Item {
                    kind: Kind::Added,
                    para,
                    old_para: None,
                    container,
                    label,
                    before: String::new(),
                    after: cut(&info.plain),
                    note: n,
                },
            );
        }
    }

    /// 新稿整张加的表格：每行标插入
    fn insert_table(&mut self, t: Node) {
        for tr in rows(t) {
            self.insert_row(tr, Some("整张表格是新加的"));
        }
    }

    /// 新稿多的一行：`w:trPr/w:ins`，格子里的 run 包进 `w:ins`
    fn insert_row(&mut self, tr: Node, note: Option<&str>) {
        let w = self.w.clone();
        let mark = format!("<{w}:ins {}/>", self.attrs());
        match patch::child(tr, "trPr") {
            Some(pr) => {
                let raw = &self.nsrc[pr.range()];
                if raw.ends_with("/>") {
                    self.patch(
                        (pr.range().start, pr.range().end),
                        format!("<{w}:trPr>{mark}</{w}:trPr>"),
                    );
                } else {
                    let close = pr.range().start + raw.rfind("</").unwrap_or(raw.len());
                    self.patch((close, close), mark);
                }
            }
            None => {
                let pos = match patch::child(tr, "tblPrEx") {
                    Some(x) => x.range().end,
                    None => patch::start_tag_end(self.nsrc, tr),
                };
                self.patch((pos, pos), format!("<{w}:trPr>{mark}</{w}:trPr>"));
            }
        }
        self.wrap_runs(tr, false, WHOLE);
        let paras: Vec<Node> = tr
            .descendants()
            .filter(|d| {
                patch::is(d, "p")
                    && !in_fallback(*d)
                    && !d.ancestors().any(|a| patch::is(&a, "txbxContent"))
            })
            .collect();
        for p in paras {
            let (para, container, label) = self.place(p);
            let text = pinfo(self.nsrc, p, &HashSet::new(), WHOLE).plain;
            self.item(
                p.range().start,
                Item {
                    kind: Kind::Added,
                    para,
                    old_para: None,
                    container,
                    label,
                    before: String::new(),
                    after: cut(&text),
                    note: Some(note.unwrap_or("新加的一行").to_string()),
                },
            );
        }
    }

    // ---------- 表格 ----------

    fn table(&mut self, ot: Node, nt: Node) -> Result<()> {
        let (or, nr) = (rows(ot), rows(nt));
        let okeys: Vec<String> = or.iter().map(|r| row_key(*r)).collect();
        let nkeys: Vec<String> = nr.iter().map(|r| row_key(*r)).collect();
        let ops = lcs(&okeys, &nkeys, MAX_D).unwrap_or_else(|| replace_all(or.len(), nr.len()));
        let table_no =
            nt.descendants()
                .find(|d| patch::is(d, "p"))
                .and_then(|p| match self.place(p).1 {
                    Some(Container::Table { table, .. }) => Some(table),
                    _ => None,
                });
        let (mut gi, mut gj) = (0, 0);
        let flush = |cx: &mut Cx<'s>, a: usize, b: usize, c: usize, d: usize| -> Result<()> {
            // 没对上的几行：格数一样的按先后配
            let (mut i, mut j) = (a, c);
            while i < b || j < d {
                if i < b && j < d && cells(or[i]).len() == cells(nr[j]).len() {
                    cx.row_pair(or[i], nr[j])?;
                    i += 1;
                    j += 1;
                } else if i < b && (j >= d || b - i > d - j) {
                    cx.drop_row(or[i], i + 1, table_no, &nr, j);
                    i += 1;
                } else {
                    cx.insert_row(nr[j], None);
                    j += 1;
                }
            }
            Ok(())
        };
        for op in ops {
            if let Op::Same(i, j) = op {
                flush(self, gi, i, gj, j)?;
                self.row_pair(or[i], nr[j])?;
                (gi, gj) = (i + 1, j + 1);
            }
        }
        flush(self, gi, or.len(), gj, nr.len())
    }

    fn row_pair(&mut self, o: Node, n: Node) -> Result<()> {
        self.respanned += usize::from(spans(o) != spans(n));
        for (oc, nc) in cells(o).into_iter().zip(cells(n)) {
            self.container(oc, nc)?;
        }
        Ok(())
    }

    fn drop_row(
        &mut self,
        tr: Node,
        row: usize,
        table: Option<usize>,
        new_rows: &[Node],
        j: usize,
    ) {
        let near = new_rows.get(j).or(new_rows.last()).copied();
        let pos = new_rows
            .get(j)
            .map(|n| n.range().start)
            .or_else(|| new_rows.last().map(|n| n.range().end))
            .unwrap_or(usize::MAX - 1);
        let merging = |r: Node| {
            r.descendants()
                .any(|n| patch::is(&n, "vMerge") && n.attribute((NS_W, "val")) != Some("restart"))
        };
        let grid = |r: Node| {
            r.parent()
                .and_then(|t| patch::child(t, "tblGrid"))
                .map(|g| g.children().filter(|n| patch::is(n, "gridCol")).count())
                .unwrap_or(0)
        };
        let reason = if near.is_none_or(|r| {
            spans(r) != spans(tr)
                || grid(r) != grid(tr)
                || (grid(r) > 0 && grid(r) != spans(tr).iter().sum::<usize>())
        }) || tr.descendants().any(|n| {
            patch::is(&n, "gridBefore") || patch::is(&n, "gridAfter") || patch::is(&n, "hMerge")
        }) {
            Some("格数、跨列或网格不合")
        } else if tr.descendants().any(|n| patch::is(&n, "vMerge"))
            || new_rows.get(j).is_some_and(|r| merging(*r))
        {
            Some("涉及纵向合并")
        } else if tr
            .descendants()
            .any(|n| patch::is(&n, "tbl") || patch::is(&n, "sdt") || patch::is(&n, "customXml"))
        {
            Some("格里有嵌套表或内容控件")
        } else {
            None
        };
        let w = self.w.clone();
        let note = if let Some(why) = reason {
            format!("旧稿第 {row} 行没写成修订：{why}")
        } else {
            let mut xml = format!("<{w}:tr><{w}:trPr><{w}:del {}/></{w}:trPr>", self.attrs());
            for c in cells(tr) {
                xml.push_str(&format!("<{w}:tc>"));
                if let Some(g) = patch::child(c, "tcPr").and_then(|pr| patch::child(pr, "gridSpan"))
                {
                    let v = g.attribute((NS_W, "val")).unwrap_or("1");
                    xml.push_str(&format!(
                        r#"<{w}:tcPr><{w}:gridSpan {w}:val="{}"/></{w}:tcPr>"#,
                        esc(v)
                    ));
                }
                let paras = c
                    .children()
                    .filter(|n| patch::is(n, "p"))
                    .collect::<Vec<_>>();
                for (i, p) in paras.iter().copied().enumerate() {
                    let info = pinfo(self.osrc, p, &HashSet::new(), WHOLE);
                    xml.push_str(&self.copy_para(&info, None, i + 1 < paras.len()));
                }
                xml.push_str(&format!("</{w}:tc>"));
            }
            xml.push_str(&format!("</{w}:tr>"));
            self.patch((pos, pos), xml);
            format!("旧稿第 {row} 行标成删除行，只抄文字和可用格式，图、域结构、公式不抄")
        };
        if reason.is_some() {
            self.skipped_rows.insert(tr.range().start);
            for p in tr.descendants().filter(|d| patch::is(d, "p")) {
                if let Some(o) = self.oord.get(&p.range().start) {
                    self.dropped.insert(*o);
                }
            }
        }
        let old = tr
            .descendants()
            .find(|d| patch::is(d, "p"))
            .and_then(|p| self.old_no(p));

        let label = match table {
            Some(t) => format!("表格 {t} 旧稿第 {row} 行"),
            None => format!("旧稿表格第 {row} 行"),
        };
        self.item(
            pos,
            Item {
                kind: if reason.is_some() {
                    Kind::Unmarked
                } else {
                    Kind::Deleted
                },
                para: None,
                old_para: old,
                container: None,
                label,
                before: cut(all_text(tr).trim()),
                after: String::new(),
                note: Some(note),
            },
        );
    }

    // ---------- 一段 ----------

    fn format_change(
        &mut self,
        tag: &str,
        old: &[(String, String)],
        para: Option<usize>,
    ) -> String {
        let kids = self.old_properties(old);
        self.formats += 1;
        let (id, attrs) = self.revision_attrs();
        if let Some(i) = para {
            self.paired_props.insert(id, i);
        }
        let w = &self.w;
        format!("<{w}:{tag}Change {attrs}><{w}:{tag}>{kids}</{w}:{tag}></{w}:{tag}Change>")
    }

    fn old_properties(&mut self, old: &[(String, String)]) -> String {
        let mut kids = String::new();
        for (name, xml) in old {
            if !self.same_prefix
                || !prefixes_ok(xml, &self.w)
                || (matches!(name.as_str(), "pStyle" | "rStyle")
                    && !val_of(xml).is_some_and(|v| self.styles.contains(v)))
                || (name == "numPr" && !self.num_ok(xml))
            {
                self.omitted.insert(xml.clone());
                self.notices
                    .insert(format!("旧稿的 {name} 在新稿里无法引用，已从旧格式去掉"));
                continue;
            }
            kids.push_str(xml);
        }
        kids
    }

    fn num_ok(&self, raw: &str) -> bool {
        let xml = format!(r#"<root xmlns:{}="{}">{raw}</root>"#, self.w, NS_W);
        outline::parse(&xml).is_ok_and(|d| {
            d.descendants().filter(|n| patch::is(n, "numId")).all(|n| {
                n.attribute((NS_W, "val"))
                    .is_some_and(|v| v == "0" || self.nums.contains(v))
            })
        })
    }

    /// 字一样的段：格式不同记一句
    fn format(&mut self, nn: Node, oi: &PInfo, ni: &PInfo) {
        let start = self.formats;
        if self.track
            && let Err(why) = self.partial(nn, oi, ni)
        {
            self.notices.insert(format!("格式没写成修订：{why}"));
        }
        let mut diffs = format_diff(oi, ni);
        if self.formats > start && diffs.is_empty() {
            diffs.push("直接格式");
        }

        if diffs.is_empty() {
            return;
        }
        let (para, container, label) = self.place(nn);
        self.item(
            nn.range().start,
            Item {
                kind: Kind::Format,
                para,
                old_para: None,
                container,
                label,
                before: cut(&oi.plain),
                after: cut(&ni.plain),
                note: Some(format!(
                    "格式不同（{}），{}",
                    diffs.join("、"),
                    if self.formats > start {
                        "已写成修订"
                    } else {
                        "没写成修订"
                    }
                )),
            },
        );
    }

    fn changed(&mut self, on: Node, oi: &PInfo, nn: Node, ni: &PInfo) {
        let initial = self.formats;
        let mut note = match self.partial(nn, oi, ni) {
            Ok(()) => None,
            Err(why) => {
                self.whole(nn, oi, ni);
                let mut s = format!("整段换写：{why}");
                if ni.toks.iter().any(|t| matches!(t.obj, Obj::Thing("公式"))) {
                    s.push_str("；段里的公式没法标成修订，照新稿留着");
                }
                Some(s)
            }
        };
        if self.formats > initial {
            let text = note.get_or_insert_with(String::new);
            if !text.is_empty() {
                text.push('；');
            }
            text.push_str(&format!("另写了 {} 处格式修订", self.formats - initial));
        }
        let (para, container, label) = self.place(nn);
        self.item(
            nn.range().start,
            Item {
                kind: Kind::Changed,
                para,
                old_para: self.old_no(on),
                container,
                label,
                before: cut(&oi.plain),
                after: cut(&ni.plain),
                note,
            },
        );
    }

    /// 旧稿的字放在段首；这一截从域的开头后面开始的，放在开头后面
    fn front(&mut self, nn: Node, a: &Analyzed, x: String) {
        match self.edge.head {
            Some((p, at)) if p == nn.range().start => self.patch((at, at), x),
            _ => self.pedit(nn, a).front.push_str(&x),
        }
    }

    fn paragraph_format(&mut self, nn: Node, oi: &PInfo, ni: &PInfo) {
        let a = &ni.a;
        if self.track
            && ni.chars.1 == a.plain.len()
            && !self
                .edits
                .get(&a.range.0)
                .is_some_and(|e| e.kids.iter().any(|k| k.0 == "pPrChange"))
        {
            let direct = |x: &Analyzed| {
                x.ppr_kids
                    .iter()
                    .filter(|(k, _)| !matches!(k.as_str(), "rPr" | "sectPr" | "pPrChange"))
                    .cloned()
                    .collect::<Vec<_>>()
            };
            let old = direct(&oi.a);
            if old != direct(a) {
                let change = self.format_change("pPr", &old, self.oord.get(&oi.a.range.0).copied());
                self.pedit(nn, a).kids.push(("pPrChange".into(), change));
            }
            self.last_pair = Some((a.range.0, oi.a.range.0, old));
        }
    }

    fn whole(&mut self, nn: Node, oi: &PInfo, ni: &PInfo) {
        self.paragraph_format(nn, oi, ni);
        let x = self.del_xml(&oi.a, oi.chars.0..oi.chars.1, "");
        self.front(nn, &ni.a, x);
        self.wrap_runs(nn, true, ni.bytes);
    }

    /// 段内求差写成插入、删除；做不了交原因（什么都没写）
    fn partial(&mut self, nn: Node, oi: &PInfo, ni: &PInfo) -> std::result::Result<(), String> {
        let a = &ni.a;
        let src = self.nsrc;
        let okeys: Vec<&str> = oi.toks.iter().map(|t| t.key.as_str()).collect();
        let nkeys: Vec<&str> = ni.toks.iter().map(|t| t.key.as_str()).collect();
        let ops = lcs(&okeys, &nkeys, MAX_D).ok_or("两段差得太多")?;
        let n = a.plain.len();
        let mut ins = vec![false; n];
        let mut dels: Vec<(usize, Vec<usize>)> = Vec::new();
        let mut j = 0;
        let what = |t: &Tok| match t.obj {
            Obj::Region(g) => format!("差别碰到了{}", a.regions.get(g).map_or("域", |r| r.kind)),
            Obj::Thing(w) => format!("差别碰到了{w}"),
            Obj::Text => String::new(),
        };
        let mut previous = vec![None; n];
        for op in ops {
            match op {
                Op::Same(x, y) => {
                    j = y + 1;
                    if self.track {
                        let (o, t) = (&oi.toks[x], &ni.toks[y]);
                        if o.hi - o.lo == t.hi - t.lo {
                            for (k, h) in (t.lo..t.hi).zip(o.lo..o.hi) {
                                let ri = oi.a.run_of(h);
                                if let (Some(old), Some(new)) =
                                    (oi.a.runs.get(ri), a.runs.get(a.run_of(k)))
                                    && old.rpr != new.rpr
                                {
                                    previous[k] = Some(ri);
                                }
                            }
                        }
                    }
                }
                Op::Del(i) => {
                    let t = &oi.toks[i];
                    if !t.text() {
                        let why = match t.obj {
                            Obj::Region(g) => format!(
                                "差别碰到了{}",
                                oi.a.regions.get(g).map_or("域", |r| r.kind)
                            ),
                            Obj::Thing(w) => format!("差别碰到了{w}"),
                            Obj::Text => String::new(),
                        };
                        return Err(why);
                    }
                    match dels.last_mut() {
                        Some((at, list)) if *at == j => list.push(i),
                        _ => dels.push((j, vec![i])),
                    }
                }
                Op::Ins(y) => {
                    let t = &ni.toks[y];
                    if !t.text() {
                        return Err(what(t));
                    }
                    ins[t.lo..t.hi].fill(true);
                    j = y + 1;
                }
            }
        }
        let toks = &ni.toks;
        let mut anchored: Vec<(At, Vec<usize>)> = Vec::new();
        for (j, list) in dels {
            let at = if j < toks.len() && toks[j].text() {
                At::Before(toks[j].lo)
            } else if j > 0 && toks[j - 1].text() {
                At::After(toks[j - 1].hi - 1)
            } else if let Some(Obj::Region(g)) = toks.get(j).map(|t| &t.obj) {
                At::Byte(a.regions[*g].start)
            } else if let Some(Obj::Region(g)) =
                j.checked_sub(1).and_then(|p| toks.get(p)).map(|t| &t.obj)
            {
                // 这一段里没收尾的域：`end` 只到它的开头
                let t = &toks[j - 1];
                if t.hi > t.lo && a.start_of(t.hi - 1) >= a.regions[*g].end {
                    return Err("删掉的字挨着跨段的域".into());
                }
                At::Byte(a.regions[*g].end)
            } else if toks.is_empty() {
                At::Front
            } else {
                return Err("删掉的字挨着公式、图这类东西".into());
            };
            anchored.push((at, list));
        }
        // 要动的字都在能切开的 run 里
        let usable = |k: usize| {
            let r = a.run_of(k);
            r != NO_RUN
                && a.direct[k]
                && a.guard[k].is_none()
                && !src[a.runs[r].range.0..a.runs[r].body].contains("xmlns")
        };
        let mut touched: BTreeSet<usize> = BTreeSet::new();
        for k in (0..n).filter(|k| ins[*k]) {
            if !usable(k) {
                return Err("改的字在注音这类套着的结构里".into());
            }
            touched.insert(a.run_of(k));
        }
        for (at, _) in &anchored {
            if let At::Before(k) | At::After(k) = at {
                if !usable(*k) {
                    return Err("改的字在注音这类套着的结构里".into());
                }
                touched.insert(a.run_of(*k));
            }
        }
        // 只改格式时在原容器里拆 run，保留域、超链接和原来的字序。
        for (k, prev) in previous.iter().enumerate() {
            if prev.is_some() {
                let ri = a.run_of(k);
                if ri == NO_RUN {
                    return Err("找不到文字格式所在的 run".into());
                }
                touched.insert(ri);
            }
        }
        let mut rnodes: HashMap<usize, Node> = HashMap::new();
        for ri in &touched {
            let start = a.runs[*ri].range.0;
            let node = nn
                .descendants()
                .find(|d| patch::is(d, "r") && d.range().start == start)
                .ok_or("这一段的结构认不出")?;
            rnodes.insert(*ri, node);
        }

        self.paragraph_format(nn, oi, ni);
        // 都行：写
        let fallback = |k: Option<usize>| -> String { k.map_or("", |k| a.rpr_at(k)).to_string() };
        let mut before: HashMap<usize, String> = HashMap::new();
        let mut after: HashMap<usize, String> = HashMap::new();
        for (at, list) in anchored {
            let near = match at {
                At::Before(k) | At::After(k) => Some(k),
                _ => None,
            };
            let fb = if self.track {
                String::new()
            } else {
                fallback(near)
            };
            let indices = list.into_iter().flat_map(|i| {
                let t = &oi.toks[i];
                t.lo..t.hi
            });
            let x = self.del_xml(&oi.a, indices, &fb);
            match at {
                At::Before(k) => before.entry(k).or_default().push_str(&x),
                At::After(k) => after.entry(k).or_default().push_str(&x),
                At::Byte(pos) => self.patch((pos, pos), x),
                At::Front => self.front(nn, a, x),
            }
        }
        let first_k: HashMap<usize, usize> = (0..n)
            .filter_map(|k| match a.slots[k] {
                Slot::Text(i, 0) => Some((i, k)),
                _ => None,
            })
            .collect();
        let w = self.w.clone();
        for ri in touched {
            let run = &a.runs[ri];
            let rnode = rnodes[&ri];
            let mut groups: Vec<G> = Vec::new();
            let mut emit = |groups: &mut Vec<G>, k: usize, pc: Pc| {
                if let Some(x) = before.remove(&k) {
                    groups.push(G::Del(x));
                }
                push_pc(groups, ins[k], previous[k], pc);
                if let Some(x) = after.remove(&k) {
                    groups.push(G::Del(x));
                }
            };
            for c in rnode.children().filter(|c| c.is_element()) {
                if patch::is(&c, "rPr") {
                    continue;
                }
                let start = c.range().start;
                if let Some(i) = a.nodes.iter().position(|x| x.run == ri && x.tag.0 == start)
                    && let Some(&k0) = first_k.get(&i)
                {
                    for (off, ch) in a.nodes[i].text.chars().enumerate() {
                        emit(&mut groups, k0 + off, Pc::T(ch.to_string()));
                    }
                } else if let Some(k) =
                    (0..n).find(|k| matches!(a.slots[*k], Slot::Fixed { at, .. } if at.0 == start))
                {
                    emit(&mut groups, k, Pc::Raw(src[c.range()].to_string()));
                } else {
                    push_pc(
                        &mut groups,
                        false,
                        None,
                        Pc::Raw(src[c.range()].to_string()),
                    );
                }
            }
            let mut xml = String::new();
            let head = &src[run.range.0..patch::start_tag_end(src, rnode)];
            // 域内的 run 可能就地声明了命名空间，拆出的每段仍要能解析。
            let mut open = Some(head);
            let repeat_head = head.contains("xmlns");
            let body = |pcs: Vec<Pc>| -> String {
                pcs.into_iter()
                    .map(|pc| match pc {
                        Pc::T(t) => format!(r#"<{w}:t xml:space="preserve">{}</{w}:t>"#, esc(&t)),
                        Pc::Raw(x) => x,
                    })
                    .collect()
            };
            for g in groups {
                match g {
                    G::Keep(fmt, pcs) => {
                        let o = open
                            .take()
                            .or(repeat_head.then_some(head))
                            .map_or_else(|| format!("<{w}:r>"), str::to_string);
                        let rpr = if let Some(i) = fmt {
                            let change = self.format_change("rPr", &oi.a.runs[i].rpr, None);
                            let mut kids = run.rpr.clone();
                            kids.push(("rPrChange".into(), change));
                            props(&w, "rPr", kids, RPR_ORDER)
                        } else {
                            run.rpr_src.clone()
                        };
                        xml.push_str(&format!("{o}{rpr}{}</{w}:r>", body(pcs)));
                    }
                    G::Ins(pcs) => {
                        let attrs = self.attrs();
                        xml.push_str(&format!(
                            "<{w}:ins {attrs}><{w}:r>{}{}</{w}:r></{w}:ins>",
                            run.rpr_src,
                            body(pcs)
                        ));
                    }
                    G::Del(x) => xml.push_str(&x),
                }
            }
            self.patch(run.range, xml);
        }
        Ok(())
    }

    // ---------- 正文以外 ----------

    /// 脚注尾注、页眉页脚、文本框：字不同只列出
    fn stories(&mut self, or: &Reading, nr: &Reading) {
        const NOTE: &str = "脚注、尾注、页眉页脚、文本框里的差别只列出，没写成修订";
        let group = |paras: &[Para]| -> Vec<(String, Container, String)> {
            let mut out: Vec<(String, Container, String)> = Vec::new();
            for p in paras.iter().filter(|p| !p.copy) {
                match out.last_mut() {
                    Some(g) if g.1 == p.container => {
                        g.2.push('\n');
                        g.2.push_str(&p.plain);
                    }
                    _ => out.push((p.label.clone(), p.container.clone(), p.plain.clone())),
                }
            }
            out
        };
        let boxes = |r: &Reading| -> Vec<(String, Container, String)> {
            r.paras
                .iter()
                .filter(|p| !p.copy && p.container == Container::TextBox)
                .map(|p| (p.label.clone(), p.container.clone(), p.plain.clone()))
                .collect()
        };
        let mut found: Vec<Item> = Vec::new();
        for (olist, nlist) in [(group(&or.notes), group(&nr.notes)), (boxes(or), boxes(nr))] {
            for k in 0..olist.len().max(nlist.len()) {
                let (o, n) = (olist.get(k), nlist.get(k));
                if o.map(|x| &x.2) == n.map(|x| &x.2) {
                    continue;
                }
                let (label, container) = match (n, o) {
                    (Some(n), _) => (n.0.clone(), Some(n.1.clone())),
                    (None, Some(o)) => (format!("旧稿的{}", o.0), None),
                    _ => continue,
                };
                found.push(Item {
                    kind: Kind::Unmarked,
                    para: None,
                    old_para: None,
                    container,
                    label,
                    before: cut(o.map_or("", |x| x.2.as_str())),
                    after: cut(n.map_or("", |x| x.2.as_str())),
                    note: Some(NOTE.into()),
                });
            }
        }
        // 页眉页脚按标签对
        let (oh, nh) = (group(&or.headers), group(&nr.headers));
        let mut labels: Vec<&String> = nh.iter().map(|x| &x.0).collect();
        for x in &oh {
            if !labels.contains(&&x.0) {
                labels.push(&x.0);
            }
        }
        for l in labels {
            let o = oh.iter().find(|x| &x.0 == l);
            let n = nh.iter().find(|x| &x.0 == l);
            if o.map(|x| &x.2) == n.map(|x| &x.2) {
                continue;
            }
            found.push(Item {
                kind: Kind::Unmarked,
                para: None,
                old_para: None,
                container: n.or(o).map(|x| x.1.clone()),
                label: l.clone(),
                before: cut(o.map_or("", |x| x.2.as_str())),
                after: cut(n.map_or("", |x| x.2.as_str())),
                note: Some(NOTE.into()),
            });
        }
        for it in found {
            self.item(usize::MAX, it);
        }
    }

    /// 段落属性、段首的改动写成替换
    fn finish(&mut self) {
        let edits = std::mem::take(&mut self.edits);
        let w = self.w.clone();
        for (_, e) in edits {
            let ppr = e.mark.as_ref().map(|m| {
                let mut kids = e.kids.clone();
                kids.retain(|(n, _)| n != "rPr");
                let mark: String = e.mark_kids.iter().map(|k| k.1.as_str()).collect();
                kids.push(("rPr".into(), format!("<{w}:rPr>{m}{mark}</{w}:rPr>")));
                props(&w, "pPr", kids, PPR_ORDER)
            });
            let ppr = ppr.or_else(|| {
                e.kids
                    .iter()
                    .any(|k| k.0 == "pPrChange")
                    .then(|| props(&w, "pPr", e.kids.clone(), PPR_ORDER))
            });
            if !e.splits.is_empty() {
                self.cut_para(e, ppr);
                continue;
            }
            if e.self_closing {
                let tag = &self.nsrc[e.open.0..e.open.1];
                let head = tag[..tag.len() - 2].trim_end();
                self.patches.push(Patch {
                    range: e.range,
                    text: format!("{head}>{}{}</{w}:p>", ppr.unwrap_or_default(), e.front),
                    seq: 0,
                });
                continue;
            }
            if let Some(ppr) = ppr {
                let range = e.ppr.unwrap_or((e.open.1, e.open.1));
                self.patches.push(Patch {
                    range,
                    text: ppr,
                    seq: 0,
                });
            }
            if !e.front.is_empty() {
                let at = e.ppr.map_or(e.open.1, |r| r.1);
                self.patches.push(Patch {
                    range: (at, at),
                    text: e.front,
                    seq: 1,
                });
            }
        }
    }
}

impl Cx<'_> {
    /// 写切开的段：原来的开头标签和段落属性归最后一截
    fn cut_para(&mut self, e: ParaEdit, ppr: Option<String>) {
        let w = &self.w;
        let mut splits = e.splits;
        splits.sort_by_key(|s| (s.at, !s.head));
        let ppr_end = e.ppr.map_or(e.open.1, |r| r.1);
        let main = ppr.unwrap_or_else(|| self.nsrc[e.open.1..ppr_end].to_string());
        let starts: Vec<String> = (0..=splits.len())
            .map(|k| {
                let (open, ppr) = match splits.get(k) {
                    Some(s) => (format!("<{w}:p>"), &s.ppr),
                    None => (self.nsrc[e.open.0..e.open.1].to_string(), &main),
                };
                format!("{open}{ppr}{}", if k == 0 { &e.front } else { "" })
            })
            .collect();
        self.patches.push(Patch {
            range: (e.open.0, ppr_end),
            text: starts[0].clone(),
            seq: 0,
        });
        for (s, start) in splits.iter().zip(&starts[1..]) {
            self.patches.push(Patch {
                range: (s.at, s.at),
                text: format!("{}{start}{}", s.before, s.after),
                // 开头后面的切口排在同一处别的改动前面，结尾前面的排在后面
                seq: if s.head { 2 } else { usize::MAX },
            });
        }
    }
}

/// 没对上的一块里配对：按先后、总分最高（段的字重合度 ≥ SIMILAR；表格配表格、内容控件配内容控件）
fn pair_up(ob: &[Block], nb: &[Block]) -> Vec<(usize, usize)> {
    pair_by(ob.len(), nb.len(), |i, j| match (&ob[i], &nb[j]) {
        (Block::P(_, a), Block::P(_, b)) => paragraph_score(&a.plain, &b.plain),
        (Block::T(_), Block::T(_)) | (Block::O(..), Block::O(..)) => Some(1.0),
        _ => None,
    })
}

pub(crate) fn paragraph_score(a: &str, b: &str) -> Option<f64> {
    let score = similarity(a, b);
    (score >= SIMILAR).then_some(score)
}

pub(crate) fn pair_by(
    n: usize,
    m: usize,
    score: impl Fn(usize, usize) -> Option<f64>,
) -> Vec<(usize, usize)> {
    pair_by_checked(n, m, score, &Cancel::new()).unwrap_or_default()
}

/// 同 [`pair_by`]，每行查一次取消（读回用）
pub(crate) fn pair_by_checked(
    n: usize,
    m: usize,
    score: impl Fn(usize, usize) -> Option<f64>,
    cancel: &Cancel,
) -> Result<Vec<(usize, usize)>> {
    if n == 0 || m == 0 || n * m > PAIR_CELLS {
        return Ok(Vec::new());
    }
    let mut dp = vec![vec![0f64; m + 1]; n + 1];
    let mut sc: Vec<Vec<Option<f64>>> = vec![vec![None; m]; n];
    for i in (0..n).rev() {
        cancel.check()?;
        for j in (0..m).rev() {
            sc[i][j] = score(i, j);
            let mut best = dp[i + 1][j].max(dp[i][j + 1]);
            if let Some(s) = sc[i][j] {
                best = best.max(s + dp[i + 1][j + 1]);
            }
            dp[i][j] = best;
        }
    }
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if let Some(s) = sc[i][j]
            && (dp[i][j] - (s + dp[i + 1][j + 1])).abs() < 1e-9
        {
            out.push((i, j));
            i += 1;
            j += 1;
        } else if (dp[i][j] - dp[i + 1][j]).abs() < 1e-9 {
            i += 1;
        } else {
            j += 1;
        }
    }
    Ok(out)
}

/// 字一样的两段格式哪里不同
fn format_diff(oi: &PInfo, ni: &PInfo) -> Vec<&'static str> {
    let (o, n) = (&oi.a, &ni.a);
    // 切成两半的段：段的格式算在带段落标记的后一半上
    let last = ni.chars.1 == n.plain.len();
    let mut out: BTreeSet<(usize, &'static str)> = BTreeSet::new();
    if last && o.pstyle != n.pstyle {
        out.insert((0, "段落样式"));
    }
    let jc = |a: &Analyzed| {
        a.ppr_kids
            .iter()
            .find(|k| k.0 == "jc")
            .and_then(|k| val_of(&k.1).map(str::to_string))
    };
    if last && jc(o) != jc(n) {
        out.insert((1, "对齐"));
    }
    let (olen, nlen) = (oi.chars.1 - oi.chars.0, ni.chars.1 - ni.chars.0);
    if olen == nlen {
        const NAMES: &[(&str, &str)] = &[
            ("rStyle", "字符样式"),
            ("rFonts", "字体"),
            ("strike", "删除线"),
            ("color", "颜色"),
            ("sz", "字号"),
            ("highlight", "突出显示"),
            ("vertAlign", "上下标"),
        ];
        let squash = |s: &str| s.split_whitespace().collect::<String>();
        for k in 0..nlen {
            let (ko, kn) = (oi.chars.0 + k, ni.chars.0 + k);
            let (ro, rn) = (o.runs.get(o.run_of(ko)), n.runs.get(n.run_of(kn)));
            let (fo, f_n) = (ro.map(|r| r.flags), rn.map(|r| r.flags));
            let (fo, f_n) = (fo.unwrap_or_default(), f_n.unwrap_or_default());
            if fo.b != f_n.b {
                out.insert((2, "加粗"));
            }
            if fo.i != f_n.i {
                out.insert((3, "斜体"));
            }
            if fo.u != f_n.u {
                out.insert((4, "下划线"));
            }
            for (idx, (name, zh)) in NAMES.iter().enumerate() {
                let get = |r: Option<&patch::Run>| {
                    r.and_then(|r| r.rpr.iter().find(|x| x.0 == *name).map(|x| squash(&x.1)))
                };
                if get(ro) != get(rn) {
                    out.insert((5 + idx, zh));
                }
            }
        }
    }
    out.into_iter().map(|x| x.1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_split_words_and_wide_chars() {
        assert!(wide('字') && wide('か') && !wide('a'));
        assert!(word_char('é') && word_char('7') && !word_char('字') && !word_char(','));
        assert!((similarity("今天天气", "今天天气好") - 8.0 / 9.0).abs() < 1e-9);
        assert_eq!(val_of(r#"<w:sz w:val="24"/>"#), Some("24"));
        assert!(prefixes_ok(
            r#"<w:rFonts w:ascii="x" w:hint="eastAsia"/>"#,
            "w"
        ));
        assert!(!prefixes_ok(r#"<w14:textOutline w14:w="9"/>"#, "w"));
    }
}

#[cfg(all(test, feature = "samples"))]
thread_local! { static RUN_COPIES: std::cell::Cell<usize> = const {std::cell::Cell::new(0)}; }
#[cfg(all(test, feature = "samples"))]
#[test]
fn shared_run() {
    use crate::samples::{compare_doc as doc, compare_table as table};
    let make = |t: String| Document::open(&doc(&(t + "<w:p/>"), &[]).write().unwrap()).unwrap();
    let old = make(
        table(&[&["A"], &[&"字".repeat(500)]]).replace("<w:r>", r#"<w:r><w:rPr><w:b/></w:rPr>"#),
    );
    RUN_COPIES.set(0);
    run(&old, &make(table(&[&["A"]])), &Options::now("test")).unwrap();
    assert_eq!(RUN_COPIES.get(), 1);
}
