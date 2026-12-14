//! 把站主改过的报告和排版时留下的副本比较，原文件原样保留。见设计稿 §12.17。
//!
//! - 指纹取接受修订前的字、对象、有效格式、页面设置、批注和修订，忽略 run 的切法和 Word 的保存标记。
//! - 比较用接受修订后的临时文档。revise 记下每个保留段的原部件字节位置，并段取第一个接受后还留下字的
//!   来源段的编号（都没留下字取第一段），修订编号取各来源段的并集。位置和标签都从 word_read 取，
//!   不用文字相似度映射编号。内存里接受失败时退回不接受、直接比。
//! - 块和段内求差沿用 compare；段内按字词列改动，格式按两版对得上的字比。
//!   原样式链的继承值变了而直接属性相同的，归入样式改动。

mod fingerprint;
mod format;
mod page;
mod snapshot;
mod text;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use engine_core::Cancel;
use serde::Serialize;

use crate::read::{CommentDetails, Container};
use crate::revisions::{self, RevKind};
use crate::{Document, Error, Result};

pub use format::{Change, Raw};
pub use page::PageChange;
#[cfg(feature = "samples")]
pub use snapshot::fail_accept;

use format::{Definition, Format, Values, changes, equal};
use snapshot::{Block, Snapshot, Story};

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub limit: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self { limit: 300 }
    }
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
        }
    }
}

/// 内容指纹给排版前后判断用。文件字节的 SHA-256 由持有原字节的调用方算。
pub fn fingerprint(doc: &Document) -> Result<Fingerprint> {
    let cancel = Cancel::new();
    fingerprint::of(&Snapshot::load(doc, None, &cancel)?, &cancel)
}

pub fn run(
    original: &Document,
    file: &Document,
    opts: &Options,
    cancel: &Cancel,
) -> Result<Readback> {
    cancel.check()?;
    if !(1..=3000).contains(&opts.limit) {
        return Err(Error::BadRange("limit 要在 1 到 3000 之间".into()));
    }
    let original_snapshot = Snapshot::load(original, None, cancel)?;
    let mut file_snapshot = Snapshot::load(file, None, cancel)?;
    let fingerprint = Fingerprints {
        original: fingerprint::of(&original_snapshot, cancel)?.value,
        file: fingerprint::of(&file_snapshot, cancel)?.value,
    };
    let mut out = Readback {
        same_content: fingerprint.original == fingerprint.file,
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
        warnings: Vec::new(),
    };
    if !original_snapshot.revision_content.is_empty() {
        out.warnings.push(format!(
            "原样副本里有 {} 条修订，按全部接受以后的样子比。",
            original_snapshot.revision_content.len()
        ));
    }
    if out.same_content {
        return Ok(out);
    }
    let old_accepted = original_snapshot.accepted(original, cancel, &mut out.warnings)?;
    let new_accepted = file_snapshot.accepted(file, cancel, &mut out.warnings)?;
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
        aligned.push((story, a, b, text::align(a, b, cancel)?));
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
        let (mut i, mut j) = (0, 0);
        for (next_i, next_j) in pairs.iter().copied().chain([(a.len(), b.len())]) {
            for p in &a[i..next_i] {
                cancel.check()?;
                out.counts.deleted += 1;
                let before = b
                    .get(next_j)
                    .map(|p| p.place.number)
                    .unwrap_or_else(|| b.last().map_or(1, |p| p.place.number + 1));
                let item = text::deleted(p, before);
                push(&mut out.text, item, opts.limit, &mut out.truncated);
            }
            for p in &b[j..next_j] {
                cancel.check()?;
                out.counts.added += 1;
                push(
                    &mut out.text,
                    text::added(p),
                    opts.limit,
                    &mut out.truncated,
                );
            }
            if let (Some(a), Some(b)) = (a.get(next_i), b.get(next_j)) {
                cancel.check()?;
                if let Some(change) = text::changed(a, b) {
                    out.counts.changed += 1;
                    push(&mut out.text, change, opts.limit, &mut out.truncated);
                }
                let changes = format_changes(a, b, &styles);
                if !changes.is_empty() {
                    out.counts.format += 1;
                    if *story == Story::Main && a.zone() != 2 && b.zone() != 2 {
                        for c in changes.iter().filter(|c| c.chars.is_none()) {
                            let candidate = uniform
                                .entry((&a.style_id, c.prop, c.key.clone()))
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
                    push(
                        &mut out.format,
                        FormatChange {
                            para: b.place.number,
                            old_para: a.place.number,
                            label: b.place.label.clone(),
                            style: b.style.clone(),
                            text: revisions::clip(&b.text, 40),
                            changes,
                        },
                        opts.limit,
                        &mut out.truncated,
                    );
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

    let mut known = HashMap::new();
    for c in &original_snapshot.comments {
        *known
            .entry((&c.author, &c.text, &c.quote))
            .or_insert(0usize) += 1;
    }
    for c in &mut file_snapshot.comments {
        cancel.check()?;
        if let Some(n) = known
            .get_mut(&(&c.author, &c.text, &c.quote))
            .filter(|n| **n > 0)
        {
            *n -= 1;
            c.new = false;
        }
    }
    out.comments = file_snapshot.comments;
    out.revisions = file_snapshot.revisions;
    for (n, count) in [
        (&mut out.counts.uniform, out.uniform.len()),
        (&mut out.counts.styles, out.styles.len()),
        (&mut out.counts.page, out.page.len()),
        (&mut out.counts.comments, out.comments.len()),
        (&mut out.counts.revisions, out.revisions.len()),
    ] {
        *n = count;
        out.truncated |= count > opts.limit;
    }
    out.uniform.truncate(opts.limit);
    out.styles.truncate(opts.limit);
    out.page.truncate(opts.limit);
    out.comments.truncate(opts.limit);
    out.revisions.truncate(opts.limit);
    Ok(out)
}

fn push<T>(list: &mut Vec<T>, item: T, limit: usize, truncated: &mut bool) {
    if list.len() < limit {
        list.push(item);
    } else {
        *truncated = true;
    }
}

type StyleEdits = HashMap<String, (String, HashSet<&'static str>)>;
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
    let mut take = |map: &mut BTreeMap<&'a str, &'a str>, o: &'a str, n: &'a str| {
        if !map.contains_key(o) && taken.insert(n) {
            map.insert(o, n);
        }
    };
    let key = |d: &Definition| (d.kind.clone(), format::style_key(&d.name));
    for (id, old) in a {
        if let Some(new) = b.get(id)
            && key(old) == key(new)
        {
            take(&mut map, id, new.id.as_str());
        }
    }
    for (id, old) in a {
        if map.contains_key(id) {
            continue;
        }
        let k = key(old);
        if let Some(new) = b
            .values()
            .find(|n| !map.values().any(|v| *v == n.id) && key(n) == k)
        {
            take(&mut map, id, new.id.as_str());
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
            for (g, h) in x.glyphs.iter().zip(&y.glyphs) {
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
        if let (Some(old), Some(new)) = (a.get(o), b.get(n))
            && old.kind == new.kind
            && !map.contains_key(o)
            && !map.values().any(|v| *v == n)
        {
            take(&mut map, old.id.as_str(), new.id.as_str());
        }
    }
    for (id, old) in a {
        if let Some(new) = b.get(id)
            && old.kind == new.kind
            && !map.contains_key(id)
            && !map.values().any(|v| *v == new.id)
        {
            take(&mut map, id, new.id.as_str());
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
        diffs.insert(*n, changes(&a[o].values, &b[n].values));
    }
    let same = |x: &Change, y: &Change| x.prop == y.prop && x.key == y.key;
    // 段、字直接选的样式上看得出的改动，归给链上最上面一个同样改了的样式（子样式跟着父样式变的不重复列）
    let mut visible = HashSet::<(&str, &'static str)>::new();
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
        let Some(list) = diffs.get(d) else { continue };
        for c in list {
            let mut at = d;
            while let Some(up) = b.get(at).and_then(|s| parent(s))
                && let Some(up) = b.get_key_value(up.as_str()).map(|(k, _)| *k)
                && diffs.get(up).is_some_and(|l| l.iter().any(|x| same(x, c)))
            {
                at = up;
            }
            visible.insert((at, c.prop));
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
        let mut props: HashSet<&'static str> = all.iter().map(|c| c.prop).collect();
        if renamed {
            props.insert("name");
        }
        if reparented {
            props.insert("based_on");
        }
        edits.insert(o.to_string(), (n.to_string(), props));
        let mut listed: Vec<Change> = all
            .iter()
            .filter(|c| visible.contains(&(*n, c.prop)))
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

fn attributable(a: &Format, b: &Format, prop: &str, styles: &StyleEdits) -> bool {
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
    a.chain
        .iter()
        .filter_map(|old| styles.get(old))
        .any(|(new, props)| {
            b.chain.contains(new)
                && (props.contains(prop)
                    || props.contains("based_on")
                    || (prop == "style" && props.contains("name")))
        })
}

fn format_changes(a: &Block, b: &Block, styles: &StyleEdits) -> Vec<Change> {
    let compare = |a: &Format, b: &Format| {
        changes(&a.values, &b.values)
            .into_iter()
            .filter(|c| !attributable(a, b, c.prop, styles))
            .collect::<Vec<_>>()
    };
    let mut out = compare(&a.format, &b.format);
    if let (Some(a), Some(b)) = (&a.empty_format, &b.empty_format) {
        out.extend(compare(a, b));
        return out;
    }

    let mut per_prop: BTreeMap<_, Vec<Change>> = BTreeMap::new();
    let mut previous = None;
    let mut diff = Vec::new();
    for (i, j) in text::align_chars(&a.glyphs, &b.glyphs) {
        let (oa, ob) = (&a.glyphs[i].format, &b.glyphs[j].format);
        if previous.is_none_or(|(a, b)| !Arc::ptr_eq(a, oa) || !Arc::ptr_eq(b, ob)) {
            diff = compare(oa, ob);
            previous = Some((oa, ob));
        }
        for c in &diff {
            let list = per_prop.entry(c.prop).or_default();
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
    for mut c in per_prop.into_values().flatten() {
        if let Some([lo, hi]) = c.chars {
            if lo == 0 && hi == b.glyphs.len() {
                c.chars = None;
            } else {
                c.quote = Some(b.glyphs[lo..hi].iter().map(|g| g.ch).collect());
            }
        }
        out.push(c);
    }
    out
}
