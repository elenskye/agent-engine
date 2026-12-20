//! 把站主改过的报告和排版时留下的副本比较，原文件原样保留。见设计稿 §12.17。
//!
//! - 指纹取接受修订前的字、对象、有效格式、页面设置、批注和修订，忽略 run 的切法和 Word 的保存标记。
//! - 比较用接受修订后的临时文档。revise 记下每个保留段的原部件字节位置，并段取第一个接受后还留下字的
//!   来源段的编号（都没留下字取第一段），修订编号取各来源段的并集。位置和标签都从 word_read 取，
//!   不用文字相似度映射编号。内存里接受失败时退回不接受、直接比。
//! - 块和段内求差沿用 compare；段内按字词列改动，格式按两版对得上的字比。
//!   样式链上已列出相同的有效值差异、直接属性也没变时，归入样式改动。

mod fingerprint;
mod format;
mod page;
mod snapshot;
mod text;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use engine_core::Cancel;
use serde::{Deserialize, Serialize};

use crate::read::{CommentDetails, Container};
use crate::revisions::{self, RevKind};
use crate::{Document, Error, Result};

pub use format::{Change, Raw};
pub use page::PageChange;
#[cfg(feature = "samples")]
pub use snapshot::fail_accept;

use format::{Definition, Format, Values, changes, equal};
use snapshot::{Block, Snapshot, Story};

type TableEdits = HashMap<(usize, usize), Vec<Change>>;

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub limit: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self { limit: 300 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Section {
    Text,
    Format,
    Uniform,
    Styles,
    Page,
    Comments,
    Revisions,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cursor {
    pub section: Section,
    pub offset: usize,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "cursor_files"
    )]
    pub files: Option<u64>,
}

mod cursor_files {
    use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};

    pub fn serialize<S: Serializer>(files: &Option<u64>, serializer: S) -> Result<S::Ok, S::Error> {
        files.map(|id| format!("{id:016x}")).serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<u64>, D::Error> {
        Option::<String>::deserialize(deserializer)?
            .map(|s| {
                if s.len() != 16 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(D::Error::custom("files 要填 16 位十六进制"));
                }
                u64::from_str_radix(&s, 16).map_err(D::Error::custom)
            })
            .transpose()
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RevisionView {
    #[default]
    None,
    Accepted,
    Partial,
    Original,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Fingerprint {
    pub value: String,
}

#[derive(Debug, Serialize)]
pub struct Fingerprints {
    pub original: String,
    pub file: String,
}

#[derive(Debug, Default, Serialize)]
pub struct Counts {
    pub changed: usize,
    pub added: usize,
    pub deleted: usize,
    pub format: usize,
    pub uniform: usize,
    pub styles: usize,
    pub page: usize,
    pub comments: usize,
    pub revisions: usize,
}

impl Counts {
    pub(crate) fn total(&self, section: Section) -> usize {
        match section {
            Section::Text => self.changed + self.added + self.deleted,
            Section::Format => self.format,
            Section::Uniform => self.uniform,
            Section::Styles => self.styles,
            Section::Page => self.page,
            Section::Comments => self.comments,
            Section::Revisions => self.revisions,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Readback {
    pub same_content: bool,
    pub fingerprint: Fingerprints,
    pub counts: Counts,
    pub text: Vec<TextChange>,
    pub format: Vec<FormatChange>,
    pub uniform: Vec<Uniform>,
    pub styles: Vec<StyleChange>,
    pub page: Vec<PageChange>,
    pub comments: Vec<Comment>,
    pub revisions: Vec<Revision>,
    pub truncated: bool,
    pub next: Vec<Cursor>,
    pub revision_view: RevisionView,
    pub warnings: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Changed,
    Added,
    Deleted,
}

#[derive(Debug, Serialize)]
pub struct Span {
    pub at: usize,
    pub before: String,
    pub after: String,
}

#[derive(Debug, Serialize)]
pub struct TextChange {
    pub kind: Kind,
    pub para: Option<usize>,
    pub old_para: Option<usize>,
    pub container: Container,
    pub label: String,
    pub style: String,
    pub before: String,
    pub after: String,
    pub spans: Vec<Span>,
    pub revisions: Vec<usize>,
    pub note: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct FormatChange {
    pub para: usize,
    pub old_para: usize,
    pub label: String,
    pub style: String,
    pub text: String,
    pub changes: Vec<Change>,
}

#[derive(Debug, Serialize)]
pub struct Uniform {
    pub style: String,
    pub prop: &'static str,
    pub name: &'static str,
    pub before: String,
    pub after: String,
    pub paras: Vec<usize>,
}

#[derive(Debug, Serialize)]
pub struct StyleChange {
    pub style: String,
    pub id: String,
    pub kind: Kind,
    pub changes: Vec<Change>,
    pub used: usize,
}

#[derive(Debug, Serialize)]
pub struct Comment {
    pub comment: usize,
    pub author: String,
    pub date: Option<String>,
    pub para: Option<usize>,
    pub label: String,
    pub quote: String,
    pub text: String,
    pub reply_to: Option<usize>,
    pub resolved: bool,
    pub new: bool,
    pub anchor: Option<CommentAnchor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_anchor: Option<CommentAnchor>,
    pub moved: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CommentAnchor {
    pub start: CommentPoint,
    pub end: Option<CommentPoint>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CommentPoint {
    pub container: serde_json::Value,
    pub para: usize,
    #[serde(rename = "char")]
    pub char_index: usize,
}

impl From<CommentDetails> for Comment {
    fn from(c: CommentDetails) -> Self {
        Self {
            comment: c.number,
            author: c.author,
            date: c.date,
            para: c.para,
            label: format!("批注 {}", c.number),
            quote: c.quote,
            text: c.text,
            reply_to: c.reply_to,
            resolved: c.resolved,
            new: true,
            anchor: None,
            previous_anchor: None,
            moved: false,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Revision {
    pub revision: usize,
    pub author: String,
    pub date: Option<String>,
    pub kind: RevKind,
    pub para: usize,
    pub label: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<[String; 2]>,
}

impl From<revisions::Revision> for Revision {
    fn from(r: revisions::Revision) -> Self {
        Self {
            revision: r.index,
            author: r.author,
            date: r.date,
            kind: r.kind,
            para: r.para,
            label: r.label,
            text: r.text,
            context: r.context,
        }
    }
}

/// 内容指纹给排版前后判断用。文件字节的 SHA-256 由持有原字节的调用方算。
///
/// Word 另存会抖动的连续量不进指纹：拖了图片大小、裁切，拖了表格列宽，指纹不变。要知道这些得调读回
/// （[`run`]，带容差比，`same_content` 是指纹相同且这些量都在容差内）。
pub fn fingerprint(doc: &Document, cancel: &Cancel) -> Result<Fingerprint> {
    fingerprint::of(&Snapshot::load(doc, None, cancel)?, cancel)
}

pub fn run(
    original: &Document,
    file: &Document,
    opts: &Options,
    cancel: &Cancel,
) -> Result<Readback> {
    run_after(original, file, opts, None, cancel)
}

/// 首次调用返回各节的首批；带续取位置时只返回指定的一节。
pub fn run_after(
    original: &Document,
    file: &Document,
    opts: &Options,
    after: Option<Cursor>,
    cancel: &Cancel,
) -> Result<Readback> {
    cancel.check()?;
    if !(1..=3000).contains(&opts.limit) {
        return Err(Error::BadRange("limit 要在 1 到 3000 之间".into()));
    }
    let input = |role, source| match source {
        Error::Damaged { .. } | Error::Missing(_) | Error::Unsupported(_) => Error::ReadbackInput {
            role,
            source: Box::new(source),
        },
        _ => source,
    };
    let original_snapshot =
        Snapshot::load(original, None, cancel).map_err(|e| input("原样副本", e))?;
    let mut file_snapshot = Snapshot::load(file, None, cancel).map_err(|e| input("站主那份", e))?;
    let fingerprint = Fingerprints {
        original: fingerprint::of(&original_snapshot, cancel)?.value,
        file: fingerprint::of(&file_snapshot, cancel)?.value,
    };
    let same_print = fingerprint.original == fingerprint.file;
    let mut out = Readback {
        same_content: same_print,
        fingerprint,
        counts: Counts::default(),
        text: Vec::new(),
        format: Vec::new(),
        uniform: Vec::new(),
        styles: Vec::new(),
        page: Vec::new(),
        comments: Vec::new(),
        revisions: Vec::new(),
        truncated: false,
        next: Vec::new(),
        revision_view: RevisionView::None,
        warnings: Vec::new(),
    };
    let check_offset = |counts: &Counts| {
        if let Some(cursor) = after
            && cursor.offset > counts.total(cursor.section)
        {
            return Err(Error::BadArgs("after.offset 超过该节总条数".into()));
        }
        Ok(())
    };
    // 指纹相同时只差带容差比的连续量（图片尺寸、裁切、表格列宽）：都在容差内就是没改
    if same_print && !tolerated_changes(&original_snapshot, &file_snapshot, cancel)? {
        check_offset(&out.counts)?;
        return Ok(out);
    }
    out.same_content = false;
    let (old_accepted, old_view) = original_snapshot
        .accepted(original, cancel, &mut out.warnings)
        .map_err(|e| input("原样副本", e))?;
    let (new_accepted, new_view) = file_snapshot
        .accepted(file, cancel, &mut out.warnings)
        .map_err(|e| input("站主那份", e))?;
    out.revision_view = new_view;
    let original_revisions = original_snapshot.revision_content.len();
    if original_revisions > 0 {
        let view = match old_view {
            RevisionView::Accepted => "已在内存里全部接受",
            RevisionView::Partial => "只接受了其中一部分",
            _ => "按带修订的原样比",
        };
        out.warnings.push(format!(
            "原样副本里有 {original_revisions} 条修订，{view}。"
        ));
    }
    let old = old_accepted.as_ref().unwrap_or(&original_snapshot);
    let new = new_accepted.as_ref().unwrap_or(&file_snapshot);

    let empty: &[Block] = &[];
    let mut aligned = Vec::new();
    for story in old
        .stories
        .keys()
        .chain(new.stories.keys())
        .collect::<BTreeSet<_>>()
    {
        cancel.check()?;
        let a = old.stories.get(story).map_or(empty, Vec::as_slice);
        let b = new.stories.get(story).map_or(empty, Vec::as_slice);
        aligned.push((story, a, b, text::align(a, b, cancel, &mut out.warnings)?));
    }
    let styles = style_changes(old, new, &aligned, &mut out.styles, cancel)?;
    for i in 0..old.pages.len().max(new.pages.len()) {
        cancel.check()?;
        let empty = Values::new();
        let differences = changes(
            old.pages.get(i).unwrap_or(&empty),
            new.pages.get(i).unwrap_or(&empty),
        );
        if !differences.is_empty() {
            out.page.push(PageChange {
                section: i + 1,
                changes: differences,
            });
        }
    }

    let offset = |section| match after {
        Some(cursor) if cursor.section == section => cursor.offset,
        _ => 0,
    };
    let selected = |section| after.is_none_or(|cursor| cursor.section == section);
    let mut compared = 0;
    let mut total = 0;
    let mut uniform = BTreeMap::new();
    let mut expected = HashMap::new();
    if let Some(body) = old.stories.get(&Story::Main) {
        for p in body.iter().filter(|p| p.zone() != 2) {
            cancel.check()?;
            *expected.entry(p.style_id.as_str()).or_insert(0usize) += 1;
        }
    }
    for (story, a, b, pairs) in &aligned {
        let (story, a, b) = (*story, *a, *b);
        cancel.check()?;
        compared += pairs.len();
        total += a.len().max(b.len());
        let mut tables = table_changes(a, b, pairs, cancel)?;
        let (mut i, mut j) = (0, 0);
        for (next_i, next_j) in pairs.iter().copied().chain([(a.len(), b.len())]) {
            for p in &a[i..next_i] {
                cancel.check()?;
                out.counts.deleted += 1;
                let before = b
                    .get(next_j)
                    .map(|p| p.place.number)
                    .unwrap_or_else(|| b.last().map_or(1, |p| p.place.number + 1));
                let n = out.counts.changed + out.counts.added + out.counts.deleted;
                if selected(Section::Text)
                    && n > offset(Section::Text)
                    && out.text.len() < opts.limit
                {
                    out.text.push(text::deleted(p, before, cancel)?);
                }
            }
            for p in &b[j..next_j] {
                cancel.check()?;
                out.counts.added += 1;
                let n = out.counts.changed + out.counts.added + out.counts.deleted;
                if selected(Section::Text)
                    && n > offset(Section::Text)
                    && out.text.len() < opts.limit
                {
                    out.text.push(text::added(p, cancel)?);
                }
            }
            if let (Some(a), Some(b)) = (a.get(next_i), b.get(next_j)) {
                cancel.check()?;
                if let Some(change) = text::changed(a, b, cancel)? {
                    out.counts.changed += 1;
                    let n = out.counts.changed + out.counts.added + out.counts.deleted;
                    if selected(Section::Text)
                        && n > offset(Section::Text)
                        && out.text.len() < opts.limit
                    {
                        out.text.push(change);
                    }
                }
                let extra = tables.remove(&(next_i, next_j)).unwrap_or_default();
                for item in format_changes(a, b, &styles, extra, cancel)? {
                    out.counts.format += 1;
                    if *story == Story::Main && a.zone() != 2 && b.zone() != 2 {
                        for c in item.changes.iter().filter(|c| {
                            c.chars.is_none()
                                && c.prop != "table_columns"
                                && c.prop != "table_look"
                                && !c.prop.starts_with("cell_")
                        }) {
                            let candidate = uniform
                                .entry((&a.style_id, c.scope_prop, c.key.clone()))
                                .or_insert_with(|| Uniform {
                                    style: a.style.clone(),
                                    prop: c.prop,
                                    name: c.name,
                                    before: c.before.clone(),
                                    after: c.after.clone(),
                                    paras: Vec::new(),
                                });
                            candidate.paras.push(b.place.number);
                        }
                    }
                    if selected(Section::Format)
                        && out.counts.format > offset(Section::Format)
                        && out.format.len() < opts.limit
                    {
                        out.format.push(item);
                    }
                }
            }
            (i, j) = (next_i + 1, next_j + 1);
        }
    }
    if total > 0 && (compared as f64 / total as f64) < 0.3 {
        out.warnings
            .push("两份对上的段落不到三成，多半不是同一份报告的副本。".into());
    }
    for ((style, ..), candidate) in uniform {
        cancel.check()?;
        if candidate.paras.len() >= 2
            && expected.get(style.as_str()) == Some(&candidate.paras.len())
        {
            out.uniform.push(candidate);
        }
    }

    // 原样副本的锚点先换到站主稿的坐标再比：前面加了段、加了字，批注没动就不算挪了。
    let mut anchors = if original_snapshot.comments.is_empty() {
        None
    } else {
        Some(Anchors::new(&aligned, cancel)?)
    };
    let mut known = HashMap::<_, VecDeque<_>>::new();
    for c in &original_snapshot.comments {
        cancel.check()?;
        let mapped = match (&c.anchor, anchors.as_mut()) {
            (Some(a), Some(anchors)) => Some(anchors.map(a, cancel)?.unwrap_or_else(|| a.clone())),
            (anchor, _) => anchor.clone(),
        };
        known
            .entry((c.author.clone(), c.text.clone(), c.quote.clone()))
            .or_default()
            .push_back((&c.anchor, mapped));
    }
    // 同一作者写了几条相同的批注时，先保留锚点仍原样的，再按顺序匹配剩下的。
    for c in &mut file_snapshot.comments {
        cancel.check()?;
        if let Some(anchors) = known.get_mut(&(c.author.clone(), c.text.clone(), c.quote.clone()))
            && let Some(i) = anchors.iter().position(|(_, mapped)| *mapped == c.anchor)
        {
            anchors.remove(i);
            c.new = false;
        }
    }
    for c in file_snapshot.comments.iter_mut().filter(|c| c.new) {
        cancel.check()?;
        if let Some((old, mapped)) = known
            .get_mut(&(c.author.clone(), c.text.clone(), c.quote.clone()))
            .and_then(VecDeque::pop_front)
        {
            c.new = false;
            c.moved = mapped != c.anchor;
            c.previous_anchor.clone_from(old);
        }
    }
    out.comments = file_snapshot.comments;
    out.revisions = file_snapshot.revisions;
    out.counts.uniform = out.uniform.len();
    out.counts.styles = out.styles.len();
    out.counts.page = out.page.len();
    out.counts.comments = out.comments.len();
    out.counts.revisions = out.revisions.len();
    // 文字和格式在生成时已按该页保留，余下各节保持生成顺序后截取。
    macro_rules! page {
        ($section:ident, $field:ident) => {{
            let section = Section::$section;
            if selected(section) {
                let rows = &mut out.$field;
                rows.drain(..offset(section).min(rows.len()));
                rows.truncate(opts.limit);
            } else {
                out.$field.clear();
            }
        }};
    }
    page!(Uniform, uniform);
    page!(Styles, styles);
    page!(Page, page);
    page!(Comments, comments);
    page!(Revisions, revisions);
    for (section, total, shown) in [
        (
            Section::Text,
            out.counts.added + out.counts.deleted + out.counts.changed,
            out.text.len(),
        ),
        (Section::Format, out.counts.format, out.format.len()),
        (Section::Uniform, out.counts.uniform, out.uniform.len()),
        (Section::Styles, out.counts.styles, out.styles.len()),
        (Section::Page, out.counts.page, out.page.len()),
        (Section::Comments, out.counts.comments, out.comments.len()),
        (
            Section::Revisions,
            out.counts.revisions,
            out.revisions.len(),
        ),
    ] {
        if selected(section) && shown < total.saturating_sub(offset(section)) {
            out.next.push(Cursor {
                section,
                offset: offset(section) + shown,
                files: None,
            });
        }
    }
    out.truncated = !out.next.is_empty();
    if same_print
        && out.counts.changed + out.counts.added + out.counts.deleted + out.counts.format == 0
    {
        // 快查看到的超容差改动，按全部接受修订后的样子比又对不上：仍算没改
        out = Readback {
            same_content: true,
            fingerprint: out.fingerprint,
            counts: Counts::default(),
            text: Vec::new(),
            format: Vec::new(),
            uniform: Vec::new(),
            styles: Vec::new(),
            page: Vec::new(),
            comments: Vec::new(),
            revisions: Vec::new(),
            truncated: false,
            next: Vec::new(),
            revision_view: RevisionView::None,
            warnings: Vec::new(),
        };
    }
    check_offset(&out.counts)?;
    Ok(out)
}

/// 指纹相同的两份逐段对照（指纹相同时各故事的段数一样），看有没有超过容差的图片尺寸、裁切、表格列宽。
fn tolerated_changes(old: &Snapshot, new: &Snapshot, cancel: &Cancel) -> Result<bool> {
    for (story, a) in &old.stories {
        cancel.check()?;
        let Some(b) = new.stories.get(story).filter(|b| b.len() == a.len()) else {
            return Ok(true);
        };
        for (x, y) in a.iter().zip(b) {
            cancel.check()?;
            if text::object_note(Some(x), Some(y), cancel)?.is_some() {
                return Ok(true);
            }
        }
        let pairs: Vec<_> = (0..a.len()).map(|i| (i, i)).collect();
        if !table_changes(a, b, &pairs, cancel)?.is_empty() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// 两边的序号按票数一对一配上（票数多的先配，平票按序号）
fn vote(pairs: impl Iterator<Item = (usize, usize)>) -> HashMap<usize, usize> {
    let mut votes = BTreeMap::<(usize, usize), usize>::new();
    for pair in pairs {
        *votes.entry(pair).or_default() += 1;
    }
    let mut votes: Vec<_> = votes.into_iter().collect();
    votes.sort_by(|x, y| y.1.cmp(&x.1).then(x.0.cmp(&y.0)));
    let mut map = HashMap::new();
    let mut taken = HashSet::new();
    for ((x, y), _) in votes {
        if !map.contains_key(&x) && taken.insert(y) {
            map.insert(x, y);
        }
    }
    map
}

/// 表、格按对上的段投票配对，再比表格属性：列宽带容差，列数、合并格照比。
/// 改动挂在这张表（这一格）第一对对上的段上，键是两边的段序号。
fn table_changes(
    a: &[Block],
    b: &[Block],
    pairs: &[(usize, usize)],
    cancel: &Cancel,
) -> Result<TableEdits> {
    let cells = |&(i, j): &(usize, usize)| a[i].cell.as_ref().zip(b[j].cell.as_ref());
    let tables = vote(
        pairs
            .iter()
            .filter_map(cells)
            .map(|(x, y)| (x.table, y.table)),
    );
    let matched = |x: &snapshot::Cell, y: &snapshot::Cell| tables.get(&x.table) == Some(&y.table);
    let cell_pairs = vote(
        pairs
            .iter()
            .filter_map(cells)
            .filter(|(x, y)| matched(x, y))
            .map(|(x, y)| (x.cell, y.cell)),
    );
    let mut out = TableEdits::new();
    let (mut seen_tables, mut seen_cells) = (HashSet::new(), HashSet::new());
    for pair in pairs {
        cancel.check()?;
        let Some((x, y)) = cells(pair) else { continue };
        if matched(x, y) && seen_tables.insert(x.table) {
            if x.columns_changed(y) {
                out.entry(*pair).or_default().push(Change::new(
                    "table_columns",
                    Some(&x.columns_value()),
                    Some(&y.columns_value()),
                ));
            }
            if x.look.key != y.look.key {
                out.entry(*pair).or_default().push(Change::new(
                    "table_look",
                    Some(&x.look),
                    Some(&y.look),
                ));
            }
        }
        if cell_pairs.get(&x.cell) == Some(&y.cell) && seen_cells.insert(x.cell) {
            let cell = changes(&x.format.values, &y.format.values);
            if !cell.is_empty() {
                out.entry(*pair).or_default().extend(cell);
            }
            for (prop, before, after) in [
                ("cell_span", x.span_value(), y.span_value()),
                ("cell_merge", x.merge_value(), y.merge_value()),
            ] {
                if before.key != after.key {
                    out.entry(*pair).or_default().push(Change::new(
                        prop,
                        Some(&before),
                        Some(&after),
                    ));
                }
            }
        }
    }
    Ok(out)
}

/// 把原样副本里的批注锚点换到站主稿的坐标：段走段配对，段内走字配对。
struct Anchors<'a> {
    aligned: &'a Aligned<'a>,
    /// （容器、段号）→（第几个故事、段序号、这段在块里的起始字位）
    places: HashMap<(String, usize), (usize, usize, usize)>,
    pairs: Vec<HashMap<usize, usize>>,
    chars: HashMap<(usize, usize), Vec<(usize, usize)>>,
}

impl<'a> Anchors<'a> {
    fn new(aligned: &'a Aligned<'a>, cancel: &Cancel) -> Result<Self> {
        let mut places = HashMap::new();
        let mut pairs = Vec::new();
        for (k, (_, a, _, matched)) in aligned.iter().enumerate() {
            for (i, block) in a.iter().enumerate() {
                cancel.check()?;
                let mut start = 0;
                let sources: Vec<_> = if block.sources.is_empty() {
                    vec![(0, &block.place)]
                } else {
                    block
                        .sources
                        .iter()
                        .map(|(end, place)| {
                            let at = start;
                            start = *end;
                            (at, place)
                        })
                        .collect()
                };
                for (at, place) in sources {
                    let container = snapshot::point_container(&place.container, block.note)?;
                    places
                        .entry((container.to_string(), place.number))
                        .or_insert((k, i, at));
                }
            }
            pairs.push(matched.iter().copied().collect());
        }
        Ok(Self {
            aligned,
            places,
            pairs,
            chars: HashMap::new(),
        })
    }

    /// 换不过去（段删了、没对上）交 `None`
    fn map(&mut self, anchor: &CommentAnchor, cancel: &Cancel) -> Result<Option<CommentAnchor>> {
        let Some(start) = self.point(&anchor.start, false, cancel)? else {
            return Ok(None);
        };
        let end = match &anchor.end {
            Some(p) => match self.point(p, true, cancel)? {
                Some(p) => Some(p),
                None => return Ok(None),
            },
            None => None,
        };
        Ok(Some(CommentAnchor { start, end }))
    }

    fn point(
        &mut self,
        p: &CommentPoint,
        end: bool,
        cancel: &Cancel,
    ) -> Result<Option<CommentPoint>> {
        let Some(&(k, i, at)) = self.places.get(&(p.container.to_string(), p.para)) else {
            return Ok(None);
        };
        let Some(&j) = self.pairs[k].get(&i) else {
            return Ok(None);
        };
        let (_, a, b, _) = &self.aligned[k];
        let (x, y) = (&a[i], &b[j]);
        let chars = match self.chars.entry((k, i)) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                e.insert(text::align_chars(&x.glyphs, &y.glyphs, cancel)?.collect())
            }
        };
        // 段内的字位（不算删掉的字）→ 字形序号 → 站主稿的字形序号 → 字位
        let visible = at + p.char_index;
        let glyph = x
            .glyphs
            .iter()
            .position(|g| g.source_char.is_some_and(|c| c >= visible))
            .unwrap_or(x.glyphs.len());
        let mapped = if end {
            text::map_end(chars, glyph)
        } else {
            text::map_start(chars, glyph)
        };
        let offset = y.glyphs[..mapped.min(y.glyphs.len())]
            .iter()
            .filter(|g| g.source_char.is_some())
            .count();
        let (place, char_index) = if y.sources.is_empty() {
            (&y.place, offset)
        } else {
            let mut slot = y.sources.partition_point(|(e, _)| *e <= offset);
            let start_of = |s: usize| s.checked_sub(1).map_or(0, |s| y.sources[s].0);
            if slot >= y.sources.len() || (end && slot > 0 && start_of(slot) == offset) {
                slot -= 1;
            }
            (&y.sources[slot].1, offset - start_of(slot))
        };
        Ok(Some(CommentPoint {
            container: snapshot::point_container(&place.container, y.note)?,
            para: place.number,
            char_index,
        }))
    }
}

type StyleEdits = HashMap<String, (String, Vec<Change>)>;
type Aligned<'a> = Vec<(&'a Story, &'a [Block], &'a [Block], Vec<(usize, usize)>)>;

/// 每个样式在几段的样式链上（段和字的都算），以及段、字直接选的样式（没定义的样式算文档默认）
fn usage<'a>(
    doc: &'a Snapshot,
    defined: &BTreeMap<&str, &Definition>,
    cancel: &Cancel,
) -> Result<(HashMap<&'a str, usize>, HashSet<String>)> {
    let mut used = HashMap::<&str, usize>::new();
    let mut direct = HashSet::new();
    let pick = |id: Option<&String>, direct: &mut HashSet<String>| {
        if let Some(id) = id {
            direct.insert(if defined.contains_key(id.as_str()) {
                id.clone()
            } else {
                format::DEFAULTS.to_string()
            });
        }
    };
    for p in doc.stories.values().flatten() {
        cancel.check()?;
        let mut ids: HashSet<_> = p.format.chain.iter().map(String::as_str).collect();
        pick(p.format.selected_style.as_ref(), &mut direct);
        pick(p.format.table_style.as_ref(), &mut direct);
        let mut previous = None;
        for f in p
            .glyphs
            .iter()
            .map(|g| &g.format)
            .chain(p.empty_format.iter())
        {
            if previous.is_none_or(|last| !Arc::ptr_eq(last, f)) {
                ids.extend(f.chain.iter().map(String::as_str));
                pick(f.selected_style.as_ref(), &mut direct);
                previous = Some(f);
            }
        }
        for id in ids {
            *used.entry(id).or_default() += 1;
        }
    }
    Ok((used, direct))
}

/// 两份的样式对上：同 id 同名 → 同名（内置样式中英文名归一）→ 对齐上的段和字用的样式多数票 → 同 id。
fn match_styles<'a>(
    a: &BTreeMap<&'a str, &'a Definition>,
    b: &BTreeMap<&'a str, &'a Definition>,
    aligned: &Aligned,
    cancel: &Cancel,
) -> Result<BTreeMap<&'a str, &'a str>> {
    let mut map = BTreeMap::new();
    let mut taken = HashSet::new();
    let key = |d: &'a Definition| (d.kind.as_str(), format::style_key(&d.name));
    for (id, old) in a {
        cancel.check()?;
        if let Some(new) = b.get(id)
            && key(old) == key(new)
        {
            map.insert(*id, new.id.as_str());
            taken.insert(new.id.as_str());
        }
    }
    let mut names = HashMap::<_, VecDeque<_>>::new();
    for (&id, new) in b {
        cancel.check()?;
        if !taken.contains(id) {
            names.entry(key(new)).or_default().push_back(id);
        }
    }
    for (&id, old) in a {
        cancel.check()?;
        if !map.contains_key(id)
            && let Some(new) = names.get_mut(&key(old)).and_then(VecDeque::pop_front)
        {
            map.insert(id, new);
            taken.insert(new);
        }
    }
    let mut votes = HashMap::<(&str, &str), usize>::new();
    for (_, xs, ys, pairs) in aligned {
        for &(i, j) in pairs {
            cancel.check()?;
            let (x, y) = (&xs[i], &ys[j]);
            *votes.entry((&x.style_id, &y.style_id)).or_default() += 1;
            if x.text != y.text || x.glyphs.len() != y.glyphs.len() {
                continue;
            }
            let mut previous = None;
            for (g, h) in x.glyphs.iter().zip(y.glyphs.iter()) {
                if previous
                    .is_some_and(|(p, q)| Arc::ptr_eq(p, &g.format) && Arc::ptr_eq(q, &h.format))
                {
                    continue;
                }
                previous = Some((&g.format, &h.format));
                if let (Some(s), Some(t)) = (&g.format.selected_style, &h.format.selected_style) {
                    *votes.entry((s, t)).or_default() += 1;
                }
            }
        }
    }
    let mut votes: Vec<_> = votes.into_iter().collect();
    votes.sort_by(|x, y| y.1.cmp(&x.1).then(x.0.cmp(&y.0)));
    for ((o, n), _) in votes {
        cancel.check()?;
        if let (Some(old), Some(new)) = (a.get(o), b.get(n))
            && old.kind == new.kind
            && !map.contains_key(o)
            && taken.insert(n)
        {
            map.insert(old.id.as_str(), new.id.as_str());
        }
    }
    for (id, old) in a {
        cancel.check()?;
        if let Some(new) = b.get(id)
            && old.kind == new.kind
            && !map.contains_key(id)
            && taken.insert(new.id.as_str())
        {
            map.insert(*id, new.id.as_str());
        }
    }
    Ok(map)
}

fn style_changes(
    old: &Snapshot,
    new: &Snapshot,
    aligned: &Aligned,
    out: &mut Vec<StyleChange>,
    cancel: &Cancel,
) -> Result<StyleEdits> {
    let a: BTreeMap<_, _> = old.definitions.iter().map(|s| (s.id.as_str(), s)).collect();
    let b: BTreeMap<_, _> = new.definitions.iter().map(|s| (s.id.as_str(), s)).collect();
    let (used_old, direct_old) = usage(old, &a, cancel)?;
    let (used_new, direct_new) = usage(new, &b, cancel)?;
    let map = match_styles(&a, &b, aligned, cancel)?;
    let parent = |d: &Definition| {
        d.based_on
            .clone()
            .or_else(|| (d.id != format::DEFAULTS).then(|| format::DEFAULTS.to_string()))
    };
    // 每个对上的样式的有效值改动，按站主那份的 id 记
    let mut diffs = HashMap::<&str, Vec<Change>>::new();
    for (o, n) in &map {
        cancel.check()?;
        let (old, new) = (a[o], b[n]);
        let mut variants = old
            .variants
            .iter()
            .filter_map(|(variant, values)| {
                new.variants
                    .get(variant)
                    .map(|after| changes(values, after))
            })
            .peekable();
        let mut list = if variants.peek().is_some() {
            variants.flatten().collect::<Vec<_>>()
        } else {
            changes(&old.values, &new.values)
        };
        list.sort_by(|a, b| a.scope_prop.cmp(b.scope_prop).then(a.key.cmp(&b.key)));
        list.dedup_by(|a, b| a.scope_prop == b.scope_prop && a.key == b.key);
        diffs.insert(*n, list);
    }
    let same = |x: &Change, y: &Change| x.scope_prop == y.scope_prop && x.key == y.key;
    // 段、字直接选的样式上看得出的改动，归给链上最上面一个同样改了的样式（子样式跟着父样式变的不重复列）
    let mut visible = HashSet::new();
    let direct: HashSet<&str> = direct_new
        .iter()
        .map(String::as_str)
        .chain(
            direct_old
                .iter()
                .filter_map(|o| map.get(o.as_str()).copied()),
        )
        .collect();
    for d in direct {
        cancel.check()?;
        let Some(list) = diffs.get(d) else { continue };
        for c in list {
            let mut at = d;
            let mut seen = HashSet::from([d]);
            while let Some(up) = b.get(at).and_then(|s| parent(s))
                && let Some(up) = b.get_key_value(up.as_str()).map(|(k, _)| *k)
                && diffs.get(up).is_some_and(|l| l.iter().any(|x| same(x, c)))
            {
                cancel.check()?;
                if !seen.insert(up) {
                    // 环内归到同一个样式，输出与直接使用的样式顺序无关。
                    at = *seen.iter().min().unwrap_or(&d);
                    break;
                }
                at = up;
            }
            visible.insert((at, c.scope_prop, c.key.clone()));
        }
    }
    let mut edits = StyleEdits::new();
    let mapped_parent = |o: &Definition| {
        parent(o).map(|p| map.get(p.as_str()).map_or(p.clone(), |n| n.to_string()))
    };
    for (o, n) in &map {
        cancel.check()?;
        let (old_def, new_def) = (a[o], b[n]);
        let all = &diffs[n];
        let renamed = format::style_key(&old_def.name) != format::style_key(&new_def.name);
        let reparented = mapped_parent(old_def) != parent(new_def);
        edits.insert(o.to_string(), (n.to_string(), Vec::new()));
        let mut listed: Vec<Change> = all
            .iter()
            .filter(|c| visible.contains(&(*n, c.scope_prop, c.key.clone())))
            .cloned()
            .collect();
        let in_use = used_new.contains_key(n) || used_old.contains_key(o);
        if renamed && in_use {
            listed.push(Change::new(
                "name",
                Some(&format::Value::literal(&old_def.name)),
                Some(&format::Value::literal(&new_def.name)),
            ));
        }
        if listed.is_empty() {
            continue;
        }
        if reparented {
            let shown = |d: &Definition, defs: &BTreeMap<&str, &Definition>| {
                d.based_on.as_deref().and_then(|p| defs.get(p)).map(|p| {
                    format::Value::new(
                        format::style_key(&p.name),
                        p.name.clone(),
                        format!("basedOn={}", p.id),
                    )
                })
            };
            listed.push(Change::new(
                "based_on",
                shown(old_def, &a).as_ref(),
                shown(new_def, &b).as_ref(),
            ));
        }
        listed.sort_by_key(|c| c.prop);
        edits.get_mut(*o).unwrap().1.clone_from(&listed);
        out.push(StyleChange {
            style: new_def.name.clone(),
            id: new_def.id.clone(),
            kind: Kind::Changed,
            changes: listed,
            used: used_new.get(n).copied().unwrap_or(0),
        });
    }
    for old_def in a.values().filter(|d| !map.contains_key(d.id.as_str())) {
        if used_old.contains_key(old_def.id.as_str()) {
            out.push(StyleChange {
                style: old_def.name.clone(),
                id: old_def.id.clone(),
                kind: Kind::Deleted,
                changes: changes(&old_def.declared, &Values::new()),
                used: 0,
            });
        }
    }
    let taken: HashSet<&str> = map.values().copied().collect();
    for new_def in b.values().filter(|d| !taken.contains(d.id.as_str())) {
        if let Some(n) = used_new.get(new_def.id.as_str()) {
            out.push(StyleChange {
                style: new_def.name.clone(),
                id: new_def.id.clone(),
                kind: Kind::Added,
                changes: changes(&Values::new(), &new_def.declared),
                used: *n,
            });
        }
    }
    Ok(edits)
}

fn attributable(a: &Format, b: &Format, change: &Change, styles: &StyleEdits) -> bool {
    let prop = change.scope_prop;
    if !equal(a.direct.get(prop), b.direct.get(prop))
        || equal(a.inherited.get(prop), b.inherited.get(prop))
    {
        return false;
    }
    let renamed = |a: &str, b: &str| styles.get(a).is_some_and(|(new, _)| new == b);
    if a.selected_style != b.selected_style
        && !a
            .selected_style
            .as_ref()
            .zip(b.selected_style.as_ref())
            .is_some_and(|(a, b)| renamed(a, b))
    {
        return false;
    }
    // 段落样式换了，字跟着变的是站主换样式带来的，不是样式定义改的。
    if a.para_style != b.para_style && !renamed(&a.para_style, &b.para_style) {
        return false;
    }
    if a.table_style != b.table_style
        && !a
            .table_style
            .as_ref()
            .zip(b.table_style.as_ref())
            .is_some_and(|(a, b)| renamed(a, b))
    {
        return false;
    }
    a.chain
        .iter()
        .filter_map(|old| styles.get(old))
        .any(|(new, listed)| {
            b.chain.contains(new)
                && listed
                    .iter()
                    .any(|c| c.scope_prop == prop && c.key == change.key)
        })
}

fn format_changes(
    a: &Block,
    b: &Block,
    styles: &StyleEdits,
    tables: Vec<Change>,
    cancel: &Cancel,
) -> Result<Vec<FormatChange>> {
    let compare = |a: &Format, b: &Format| {
        changes(&a.values, &b.values)
            .into_iter()
            .filter(|c| !attributable(a, b, c, styles))
            .collect::<Vec<_>>()
    };
    let b_style = &b.style;
    let item = |a: &snapshot::Place, b: &snapshot::Place, changes| FormatChange {
        para: b.number,
        old_para: a.number,
        label: b.label.clone(),
        style: b_style.clone(),
        text: revisions::clip(&b.visible, 40),
        changes,
    };
    let mut paragraph = compare(&a.format, &b.format);
    paragraph.extend(tables.into_iter().filter(|c| {
        !a.cell
            .as_ref()
            .zip(b.cell.as_ref())
            .is_some_and(|(x, y)| attributable(&x.format, &y.format, c, styles))
    }));
    let mut rows = BTreeMap::new();
    if !paragraph.is_empty() {
        rows.insert(
            (b.place.number, a.place.number),
            item(&a.place, &b.place, paragraph),
        );
    }
    if let (Some(x), Some(y)) = (&a.empty_format, &b.empty_format) {
        let diff = compare(x, y);
        if !diff.is_empty() {
            rows.entry((b.place.number, a.place.number))
                .or_insert_with(|| item(&a.place, &b.place, Vec::new()))
                .changes
                .extend(diff);
        }
        return Ok(rows.into_values().collect());
    }

    let mut per_prop: BTreeMap<_, Vec<Change>> = BTreeMap::new();
    let mut previous = None;
    let mut diff = Vec::new();
    for (i, j) in text::align_chars(&a.glyphs, &b.glyphs, cancel)? {
        cancel.check()?;
        let (x, y) = (&a.glyphs[i], &b.glyphs[j]);
        let (Some(i), Some(j)) = (x.source_char, y.source_char) else {
            continue;
        };
        let (a_slot, _) = source_at(a, i);
        let (b_slot, j) = source_at(b, j);
        let (oa, ob) = (&x.format, &y.format);
        if previous.is_none_or(|(a, b)| !Arc::ptr_eq(a, oa) || !Arc::ptr_eq(b, ob)) {
            diff = compare(oa, ob);
            previous = Some((oa, ob));
        }
        for c in &diff {
            let list = per_prop.entry((b_slot, a_slot, c.scope_prop)).or_default();
            if let Some(last) = list.last_mut()
                && last.key == c.key
                && let Some(range) = &mut last.chars
                && range[1] == j
            {
                range[1] = j + 1;
            } else {
                let mut c = c.clone();
                c.chars = Some([j, j + 1]);
                list.push(c);
            }
        }
    }
    for ((b_slot, a_slot, _), list) in per_prop {
        let x = a.sources.get(a_slot).map_or(&a.place, |(_, p)| p);
        let y = b.sources.get(b_slot).map_or(&b.place, |(_, p)| p);
        let row = rows
            .entry((y.number, x.number))
            .or_insert_with(|| item(x, y, Vec::new()));
        for mut c in list {
            if let Some([lo, hi]) = c.chars {
                if lo == 0
                    && hi == y.visible.chars().count()
                    && b.sources.len() <= 1
                    && a.sources.len() <= 1
                {
                    c.chars = None;
                } else {
                    c.quote = Some(y.visible.chars().skip(lo).take(hi - lo).collect());
                }
            }
            row.changes.push(c);
        }
    }
    Ok(rows.into_values().collect())
}

fn source_at(block: &Block, char_index: usize) -> (usize, usize) {
    let slot = block.sources.partition_point(|(end, _)| *end <= char_index);
    let start = slot.checked_sub(1).map_or(0, |i| block.sources[i].0);
    (slot, char_index - start)
}
