//! 用 word_read 的位置还原正文和各故事，另取每个字的格式和对象位置。

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use engine_core::Cancel;
use roxmltree::Node;

use super::format::{Cascade, Definition, Format, Grid, Lists, Paragraph, Value, Values, length};
use super::{Comment, CommentAnchor, CommentPoint, Revision, RevisionView};
use crate::compare::{self, Thing};
use crate::dom::{NS_MC, child, is, on, wval};
use crate::package::Package;
use crate::package::relationships;
use crate::read::{self, Container, HeaderKind, Para};
use crate::revise::Origins;
use crate::{Document, Error, NS_M, NS_R, NS_W, Result, outline, patch};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub(super) enum Story {
    Main,
    /// 全部脚注一组、全部尾注一组，按正文里引用的先后排（XML 的 id 会被 Word 重编，不用）
    Footnotes,
    Endnotes,
    Header(usize, u8),
    Footer(usize, u8),
}

impl Story {
    fn of(container: &Container) -> Self {
        let kind = |k| match k {
            HeaderKind::Default => 0,
            HeaderKind::First => 1,
            HeaderKind::Even => 2,
        };
        match *container {
            Container::Footnote { .. } => Self::Footnotes,
            Container::Endnote { .. } => Self::Endnotes,
            Container::Header { section, kind: k } => Self::Header(section, kind(k)),
            Container::Footer { section, kind: k } => Self::Footer(section, kind(k)),
            _ => Self::Main,
        }
    }
}

#[derive(Clone)]
pub(super) struct Place {
    pub number: usize,
    pub label: String,
    pub container: Container,
    pub revisions: Vec<usize>,
    /// 全部接受修订后这段还留下字或对象（并段时取第一个留下字的原段的编号）
    kept: bool,
    pub visible: Arc<str>,
}

impl From<&Para> for Place {
    fn from(p: &Para) -> Self {
        Self {
            number: p.para,
            label: p.label.clone(),
            container: p.container.clone(),
            revisions: p.revisions.clone(),
            kept: true,
            visible: Arc::from(""),
        }
    }
}

#[derive(Clone)]
pub(super) struct Block {
    pub place: Place,
    pub sources: Vec<(usize, Place)>,
    pub style_id: String,
    pub style: String,
    pub text: String,
    pub format: Format,
    pub empty_format: Option<Arc<Format>>,
    pub glyphs: Arc<[Glyph]>,
    pub objects: Vec<Object>,
    /// 脚注、尾注按正文引用先后的序号（从 1 起）；别的容器是 0
    pub note: usize,
    /// 超链接的目标（地址或书签），按先后
    pub links: Vec<([usize; 2], String)>,
    pub breaks: Vec<(usize, &'static str)>,
    /// 域代码（空白归一），按先后
    pub fields: Vec<String>,
    /// 有效的编号实例和级别
    pub list: Option<(String, String)>,
    /// 在表格里时所在的表和格。表、格的属性按表、按格对上再比，不挂在某一段上。
    pub cell: Option<Cell>,
}

#[derive(Clone)]
pub(super) struct Cell {
    /// 表、格在这份快照里的序号（只用来认同一张表、同一格）
    pub table: usize,
    pub cell: usize,
    /// `tblGrid` 的列宽。Word 另存会差 1 twip，带容差比，不进指纹；列数进指纹。
    pub columns: Arc<[Value]>,
    pub span: String,
    pub merge: String,
    pub look: Value,
    pub format: Format,
}

impl Block {
    pub fn zone(&self) -> u8 {
        match self.place.container {
            Container::Table { .. } => 1,
            Container::TextBox => 2,
            _ => 0,
        }
    }
}

#[derive(Clone)]
pub(super) struct Glyph {
    pub ch: char,
    pub mark: u8,
    pub source_char: Option<usize>,
    pub format: Arc<Format>,
    offset: usize,
    break_kind: Option<&'static str>,
}

#[derive(Clone)]
pub(super) struct Object {
    pub at: usize,
    pub key: String,
    pub what: &'static str,
    /// 图片引用的部件字节的 SHA-256（外链的是地址）
    pub image: Option<String>,
    /// 显示的宽高（EMU）和四边裁切（十万分之一）。Word 另存会取整，带容差比，不进指纹。
    pub geometry: Option<([Option<i64>; 2], [i64; 4])>,
}

#[derive(serde::Serialize)]
pub(super) struct RevisionContent(String, Option<String>, crate::revisions::RevKind, String);

pub(super) struct Snapshot {
    pub stories: BTreeMap<Story, Vec<Block>>,
    pub definitions: Vec<Definition>,
    pub pages: Vec<Values>,
    pub comments: Vec<Comment>,
    pub revisions: Vec<Revision>,
    pub revision_content: Vec<RevisionContent>,
    places: HashMap<String, HashMap<usize, Place>>,
}

impl Snapshot {
    pub fn load(
        doc: &Document,
        accepted_from: Option<(&Self, &Origins)>,
        cancel: &Cancel,
    ) -> Result<Self> {
        cancel.check()?;
        let pkg = doc.view();
        let rels = relationships(doc.package(), &patch::rels_path(doc.main_part()));
        let target = |kind: &str| {
            rels.iter()
                .find(|(_, ty, _, mode)| ty.rsplit('/').next() == Some(kind) && mode != "External")
                .map(|(_, _, target, _)| patch::resolve_target(doc.main_part(), target))
        };
        let xml = |kind: &str, default: &str| -> Result<Option<String>> {
            let part = target(kind);
            let name = part.as_deref().unwrap_or(default);
            pkg.get(name).map(|_| pkg.get_str(name)).transpose()
        };
        let style_xml = xml("styles", "word/styles.xml")?;
        let theme_xml = xml("theme", "word/theme/theme1.xml")?;
        let settings_xml = xml("settings", "word/settings.xml")?;
        let numbering_xml = xml("numbering", "word/numbering.xml")?;
        let styles = style_xml.as_deref().map(outline::parse).transpose()?;
        let theme = theme_xml.as_deref().map(outline::parse).transpose()?;
        let settings = settings_xml.as_deref().map(outline::parse).transpose()?;
        let numbering = numbering_xml.as_deref().map(outline::parse).transpose()?;
        let cascade = Cascade::new(styles.as_ref(), theme.as_ref(), numbering.as_ref());

        let (revisions, details) = read::readback_details(&pkg, cancel)?;
        let mut out = Self {
            stories: BTreeMap::new(),
            definitions: Vec::new(),
            pages: Vec::new(),
            comments: Vec::new(),
            revisions: revisions.into_iter().map(Revision::from).collect(),
            revision_content: Vec::new(),
            places: HashMap::new(),
        };
        let body = pkg.get_str("word/document.xml")?;
        let main = outline::parse(&body)?;
        let odd_even = settings.as_ref().is_some_and(|s| {
            s.descendants()
                .any(|n| is(&n, "evenAndOddHeaders") && on(n))
        });
        let sections = super::page::sections(&main);
        let section_count = sections.len().max(1);
        for i in 0..section_count {
            cancel.check()?;
            out.pages.push(super::page::settings(
                sections.get(i).copied(),
                (i == 0).then_some(odd_even),
            ));
        }

        let mut headers = HashMap::<String, Vec<Block>>::new();
        let mut cell_ids = HashMap::<(String, usize), usize>::new();
        let mut anchors = HashMap::<i64, CommentAnchor>::new();
        let mut points = HashMap::<i64, CommentPoint>::new();
        let mut quotes = HashMap::new();
        for (part, locs) in details.places {
            cancel.check()?;
            let mut grids = HashMap::new();
            let real = match part.as_str() {
                "word/document.xml" => doc.main_part().to_string(),
                "word/footnotes.xml" => target("footnotes").unwrap_or_else(|| part.clone()),
                "word/endnotes.xml" => target("endnotes").unwrap_or_else(|| part.clone()),
                _ => part.clone(),
            };
            let src;
            let parsed;
            let tree = if let Some(header) = details.header_parts.get(&part) {
                header
            } else {
                src = pkg.get_str(&part)?;
                parsed = outline::parse(&src).map_err(|e| e.in_part(&part))?;
                &parsed
            };
            let rels = relationships(&pkg, &patch::rels_path(&part));
            let target_of = |id: &str| {
                rels.iter()
                    .find(|(rid, ..)| rid == id)
                    .map(|(_, _, target, mode)| {
                        if mode == "External" {
                            Err(target.clone())
                        } else {
                            Ok(patch::resolve_target(&part, target))
                        }
                    })
            };
            let paragraphs: Vec<_> = tree.descendants().filter(|n| is(n, "p")).collect();
            let by_offset: HashMap<_, _> = paragraphs
                .iter()
                .enumerate()
                .map(|(i, n)| (n.range().start, i))
                .collect();
            // 写在段落之间的批注范围标记（Word 另存时会把段首的起点挪到段落外面）：算在后一段的开头
            let loose: Vec<(usize, bool, i64)> = tree
                .descendants()
                .filter(|d| {
                    matches!(d.tag_name().name(), "commentRangeStart" | "commentRangeEnd")
                        && d.tag_name().namespace() == Some(NS_W)
                        && !d.ancestors().skip(1).any(|p| is(&p, "p"))
                })
                .filter_map(|d| {
                    let id = d.attribute((NS_W, "id"))?.parse::<i64>().ok()?;
                    Some((
                        d.range().start,
                        d.tag_name().name() == "commentRangeStart",
                        id,
                    ))
                })
                .collect();
            let old_places = accepted_from.and_then(|(old, _)| old.places.get(&part));
            let mapped = accepted_from.and_then(|(_, origins)| origins.get(&real));
            if mapped.is_some_and(|m| m.len() != paragraphs.len()) {
                return Err(Error::Internal("接受修订前后的段落对不上".into()));
            }
            let places = out.places.entry(part.clone()).or_default();
            let mut blocks = BTreeMap::<Story, Vec<Block>>::new();
            for (offset, p) in locs {
                cancel.check()?;
                let index = by_offset[&offset];
                let story = Story::of(&p.container);
                let note = match p.container {
                    Container::Footnote { id } => details.notes.get(&(true, id)).copied(),
                    Container::Endnote { id } => details.notes.get(&(false, id)).copied(),
                    _ => None,
                }
                .unwrap_or(0);
                if note == 0 && matches!(story, Story::Footnotes | Story::Endnotes) {
                    continue;
                }
                let node = paragraphs[index];
                let mut place = Place::from(&p);
                let mut origins = Vec::new();
                if let Some(old_places) = old_places {
                    let starts =
                        mapped.map_or(std::slice::from_ref(&offset), |m| m[index].as_slice());
                    origins = starts
                        .iter()
                        .filter_map(|old| old_places.get(old))
                        .collect();
                    if let Some(chosen) = origins.iter().find(|o| o.kept).or(origins.first()) {
                        place = (*chosen).clone();
                        place
                            .revisions
                            .extend(origins.iter().flat_map(|p| p.revisions.iter().copied()));
                        place.revisions.sort_unstable();
                        place.revisions.dedup();
                    }
                } else if !p.copy {
                    place.kept = kept(node);
                }
                if p.copy {
                    places.insert(offset, place);
                    continue;
                }
                let mut position = None;
                if let Some(cell) = node.ancestors().find(|n| is(n, "tc"))
                    && let Some(table) = cell.ancestors().find(|n| is(n, "tbl"))
                {
                    let grid = match grids.entry(table.id()) {
                        std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                        std::collections::hash_map::Entry::Vacant(e) => {
                            e.insert(Grid::new(table, cancel)?)
                        }
                    };
                    position = grid.position(cell);
                }
                let para = cascade.paragraph(node, position);
                let cell = para.cell.as_ref().and_then(|(look, format)| {
                    cell_of(node, &part, &mut cell_ids, look.clone(), format.clone())
                });
                let before_accept = accepted_from.is_none();
                let mut glyphs = Vec::new();
                let format = cascade.run(&para, None);
                glyphs_of(
                    node,
                    &cascade,
                    &para,
                    &format,
                    0,
                    before_accept,
                    &mut glyphs,
                );
                let mut visible = String::new();
                let mut chars = 0;
                for g in &mut glyphs {
                    if g.mark & 0b1010 == 0 {
                        g.source_char = Some(chars);
                        visible.push(g.ch);
                        chars += 1;
                    }
                }
                let mut sources = Vec::new();
                if !origins.is_empty() {
                    let mut expected = String::new();
                    let mut end = 0;
                    for origin in &origins {
                        end += origin.visible.chars().count();
                        expected.push_str(&origin.visible);
                        sources.push((end, (*origin).clone()));
                    }
                    if expected != visible {
                        return Err(Error::Internal("接受修订前后的字符位置对不上".into()));
                    }
                }
                if !before_accept && origins.is_empty() && old_places.is_some() {
                    return Err(Error::Internal("接受修订前后的段落位置对不上".into()));
                }
                if before_accept {
                    let after = index
                        .checked_sub(1)
                        .map_or(0, |i| paragraphs[i].range().start);
                    let from = loose.partition_point(|m| m.0 < after);
                    let to = loose.partition_point(|m| m.0 < node.range().start);
                    for &(_, start, id) in &loose[from..to] {
                        let point = CommentPoint {
                            container: point_container(&place.container, note)?,
                            para: place.number,
                            char_index: 0,
                        };
                        if start {
                            anchors.entry(id).or_insert(CommentAnchor {
                                start: point,
                                end: None,
                            });
                        } else if let Some(a) = anchors.get_mut(&id) {
                            a.end = Some(point);
                        }
                    }
                    for d in node.descendants().filter(|d| {
                        matches!(
                            d.tag_name().name(),
                            "commentRangeStart" | "commentRangeEnd" | "commentReference"
                        ) && d.tag_name().namespace() == Some(NS_W)
                            && d.ancestors().skip(1).find(|p| is(p, "p")) == Some(node)
                    }) {
                        let Some(id) = d
                            .attribute((NS_W, "id"))
                            .and_then(|s| s.parse::<i64>().ok())
                        else {
                            continue;
                        };
                        let at = glyphs.partition_point(|g| g.offset < d.range().start);
                        let char_index = glyphs[..at]
                            .iter()
                            .rev()
                            .find_map(|g| g.source_char)
                            .map_or(0, |n| n + 1);
                        let point = CommentPoint {
                            container: point_container(&place.container, note)?,
                            para: place.number,
                            char_index,
                        };
                        match d.tag_name().name() {
                            "commentRangeStart" => {
                                anchors.entry(id).or_insert(CommentAnchor {
                                    start: point,
                                    end: None,
                                });
                            }
                            "commentRangeEnd" => {
                                if let Some(a) = anchors.get_mut(&id) {
                                    if a.start.container == point.container
                                        && a.start.para == point.para
                                    {
                                        let quote: String = visible
                                            .chars()
                                            .skip(a.start.char_index)
                                            .take(
                                                point.char_index.saturating_sub(a.start.char_index),
                                            )
                                            .collect();
                                        quotes.insert(id, quote);
                                    }
                                    a.end = Some(point);
                                }
                            }
                            _ => {
                                points.entry(id).or_insert(point);
                            }
                        }
                    }
                }
                place.visible = visible.into();
                places.insert(offset, place.clone());
                let things = compare::things_with(node, before_accept);
                let objects = things
                    .into_iter()
                    .map(|Thing { start, key, what }| {
                        let picture = (what == "图")
                            .then(|| {
                                node.descendants()
                                    .find(|d| d.is_element() && d.range().start == start)
                            })
                            .flatten();
                        Object {
                            at: glyphs.partition_point(|g| g.offset < start),
                            image: picture.map(|p| image_digest(p, &pkg, &target_of)),
                            geometry: picture.and_then(image_geometry),
                            key,
                            what,
                        }
                    })
                    .collect();
                let (links, fields) = links_and_fields(node, &glyphs, &target_of);
                let breaks = glyphs
                    .iter()
                    .enumerate()
                    .filter_map(|(i, g)| Some((i, g.break_kind?)))
                    .collect();
                let empty_format = glyphs.is_empty().then(|| cascade.mark(&para));
                let style = para.format.values["style"].shown.clone();
                blocks.entry(story).or_default().push(Block {
                    place,
                    sources,
                    style_id: para.style_id,
                    style,
                    text: p.plain,
                    format: para.format,
                    empty_format,
                    glyphs: glyphs.into(),
                    objects,
                    note,
                    links,
                    breaks,
                    fields,
                    list: para.list.clone(),
                    cell,
                });
            }
            for (story, paragraphs) in blocks {
                if matches!(story, Story::Header(..) | Story::Footer(..)) {
                    headers.entry(real.clone()).or_default().extend(paragraphs);
                } else {
                    out.stories.entry(story).or_default().extend(paragraphs);
                }
            }
        }
        let mut effective = BTreeMap::new();
        for (index, section) in sections.iter().enumerate() {
            cancel.check()?;
            for reference in section
                .children()
                .filter(|n| is(n, "headerReference") || is(n, "footerReference"))
            {
                let footer = is(&reference, "footerReference");
                let kind = match reference.attribute((NS_W, "type")) {
                    Some("first") => 1,
                    Some("even") => 2,
                    _ => 0,
                };
                if let Some((_, _, dest, _)) = reference.attribute((NS_R, "id")).and_then(|id| {
                    rels.iter()
                        .find(|(rid, _, _, mode)| rid == id && mode != "External")
                }) {
                    effective.insert((footer, kind), patch::resolve_target(doc.main_part(), dest));
                }
            }
            let section = index + 1;
            for (&(footer, kind), part) in &effective {
                let Some(blocks) = headers.get(part) else {
                    continue;
                };
                // 只有一个空段、用的是默认的页眉（页脚）样式、没有直接格式：和没写页眉一样。
                // Word 把没写的页眉当成这样一段来排（真 Word 验过），另存时有时会把它补写出来
                if blank_story(blocks, footer) {
                    continue;
                }
                let kind_label = ["", "首页", "偶数页"][kind as usize];
                let tag = [HeaderKind::Default, HeaderKind::First, HeaderKind::Even][kind as usize];
                let (story, container, what) = if footer {
                    (
                        Story::Footer(section, kind),
                        Container::Footer { section, kind: tag },
                        "页脚",
                    )
                } else {
                    (
                        Story::Header(section, kind),
                        Container::Header { section, kind: tag },
                        "页眉",
                    )
                };
                let list = out.stories.entry(story).or_default();
                for original in blocks {
                    cancel.check()?;
                    let mut block = original.clone();
                    for place in std::iter::once(&mut block.place)
                        .chain(block.sources.iter_mut().map(|(_, p)| p))
                    {
                        place.container = container.clone();
                        place.label = format!("第 {section} 节{kind_label}{what}");
                        if blocks.len() > 1 {
                            place.label.push_str(&format!(" 第 {} 段", place.number));
                        }
                    }
                    list.push(block);
                }
            }
        }
        for story in [Story::Footnotes, Story::Endnotes] {
            if let Some(blocks) = out.stories.get_mut(&story) {
                blocks.sort_by_key(|b| b.note);
            }
        }
        // 「重新开始于 1」「继续编号」改的是哪一段另起编号，numId 的值另存会重编
        let mut started = HashSet::new();
        for b in out.stories.values_mut().flatten() {
            cancel.check()?;
            if let Some((num, level)) = &b.list
                && cascade.lists.restarts(num, level)
                && started.insert((num.clone(), level.clone()))
                && let Some(v) = b.format.values.get_mut("list")
            {
                Lists::mark_restart(v);
            }
        }
        let mut referenced_revisions = std::collections::HashSet::new();
        for r in details.scan.revs {
            cancel.check()?;
            if matches!(r.part.as_str(), "word/footnotes.xml" | "word/endnotes.xml")
                && !out
                    .places
                    .get(&r.part)
                    .is_some_and(|places| r.paras.iter().any(|at| places.contains_key(at)))
            {
                continue;
            }
            referenced_revisions.insert(r.index);
            out.revision_content
                .push(RevisionContent(r.author, r.date, r.kind, r.text));
        }
        out.revisions
            .retain(|r| referenced_revisions.contains(&r.revision));
        out.comments = details
            .comments
            .into_iter()
            .map(|c| {
                let anchor = anchors.remove(&c.id).or_else(|| {
                    points.remove(&c.id).map(|p| CommentAnchor {
                        start: p.clone(),
                        end: Some(p),
                    })
                });
                let quote = quotes.remove(&c.id);
                let mut comment = Comment::from(c);
                if comment.quote.is_empty()
                    && let Some(quote) = quote
                {
                    comment.quote = quote;
                }
                if let Some(a) = &anchor {
                    comment.para = Some(a.start.para);
                }
                comment.anchor = anchor;
                comment
            })
            .collect();
        let mut used = BTreeMap::<String, BTreeSet<_>>::new();
        for b in out.stories.values().flatten() {
            cancel.check()?;
            if let Some(cell) = &b.cell
                && let Some(variant) = cell.format.table_variant
            {
                for id in &cell.format.chain {
                    used.entry(id.clone()).or_default().insert(variant);
                }
            }
        }
        out.definitions = cascade.definitions(&used, cancel)?;
        Ok(out)
    }

    /// 接受修订后的临时文档只在读回内部使用。原文的编号、标签和修订编号来自原来的位置。
    pub fn accepted(
        &self,
        doc: &Document,
        cancel: &Cancel,
        warnings: &mut Vec<String>,
    ) -> Result<(Option<Self>, RevisionView)> {
        if self.revision_content.is_empty() {
            return Ok((None, RevisionView::None));
        }
        let mut notes = Vec::new();
        match self.try_accept(doc, cancel, &mut notes) {
            Ok((accepted, view)) => {
                warnings.extend(notes);
                Ok((accepted, view))
            }
            // 接受核对不过、段落对不上：退回按带修订的原样比，不整次报错。
            Err(Error::VerifyFailed(_) | Error::Internal(_)) => {
                const FALLBACK: &str = "修订没能在内存里接受，按带修订的原样比的。";
                if !warnings.iter().any(|w| w == FALLBACK) {
                    warnings.push(FALLBACK.into());
                }
                Ok((None, RevisionView::Original))
            }
            Err(e) => Err(e),
        }
    }

    fn try_accept(
        &self,
        doc: &Document,
        cancel: &Cancel,
        warnings: &mut Vec<String>,
    ) -> Result<(Option<Self>, RevisionView)> {
        #[cfg(feature = "samples")]
        if FAIL_ACCEPT.with(std::cell::Cell::get) {
            return Err(Error::Internal("接受修订前后的段落对不上".into()));
        }
        let (revised, origins) = crate::revise::accept_mapped(doc, cancel)?;
        let view = if revised.rejected.is_empty() {
            RevisionView::Accepted
        } else if revised.bytes.is_empty() {
            RevisionView::Original
        } else {
            RevisionView::Partial
        };
        for refused in revised.rejected {
            warnings.push(format!(
                "修订 {} 未能在内存接受，{}。",
                refused.revision, refused.why
            ));
        }
        warnings.extend(revised.warnings);
        if revised.bytes.is_empty() {
            return Ok((None, view));
        }
        let accepted = Document::open(&revised.bytes)?;
        Ok((
            Some(Self::load(&accepted, Some((self, &origins)), cancel)?),
            view,
        ))
    }
}

#[cfg(feature = "samples")]
thread_local! {
    static FAIL_ACCEPT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// 测试用：让这个线程上的读回在内存里接受修订时失败（看退回不接受、直接比的路）
#[cfg(feature = "samples")]
pub fn fail_accept(on: bool) {
    FAIL_ACCEPT.with(|f| f.set(on));
}

/// 批注锚点里的容器：脚注、尾注写正文引用的先后序号（XML id 另存会重编）
pub(super) fn point_container(container: &Container, note: usize) -> Result<serde_json::Value> {
    Ok(match container {
        Container::Footnote { .. } => serde_json::json!({"in": "footnote", "note": note}),
        Container::Endnote { .. } => serde_json::json!({"in": "endnote", "note": note}),
        other => serde_json::to_value(other).map_err(|e| Error::Internal(e.to_string()))?,
    })
}

impl Cell {
    /// 列数变了，或某列差超过 0.05 厘米（28 twips）。Word 另存会差 1 twip。
    pub fn columns_changed(&self, other: &Self) -> bool {
        let twips = |v: &Value| v.key.parse::<i64>().ok();
        self.columns.len() != other.columns.len()
            || self.columns.iter().zip(other.columns.iter()).any(|(a, b)| {
                match (twips(a), twips(b)) {
                    (Some(x), Some(y)) => (x - y).abs() > 28,
                    _ => a.key != b.key,
                }
            })
    }

    pub fn columns_value(&self) -> Value {
        let join =
            |f: fn(&Value) -> &str, sep| self.columns.iter().map(f).collect::<Vec<_>>().join(sep);
        Value::new(
            join(|v| &v.key, ","),
            join(|v| &v.shown, "、"),
            join(|v| &v.raw, ","),
        )
    }

    pub fn span_value(&self) -> Value {
        let span = &self.span;
        Value::new(span, format!("跨 {span} 列"), format!("gridSpan={span}"))
    }

    pub fn merge_value(&self) -> Value {
        let merge = &self.merge;
        Value::new(
            merge,
            match merge.as_str() {
                "restart" => "纵向合并起点",
                "continue" => "延续纵向合并",
                _ => "纵向未合并",
            },
            format!("vMerge={merge}"),
        )
    }
}

/// 一个关系 id 指向的部件（`Ok`）或外链地址（`Err`）
type Target = std::result::Result<String, String>;

/// 全部接受修订后这段还留不留下字或对象
fn kept(node: Node) -> bool {
    let own = |d: &Node| {
        d.ancestors()
            .take_while(|a| a.id() != node.id())
            .all(|a| !(is(&a, "p") || is(&a, "del") || is(&a, "moveFrom")))
    };
    !compare::things_with(node, false).is_empty()
        || node
            .descendants()
            .any(|d| is(&d, "t") && d.text().is_some_and(|t| !t.is_empty()) && own(&d))
}

fn digest_of(pkg: &Package, target: Target) -> String {
    match target {
        // 只看媒体字节：部件名、关系 id 都可能被 Word 另存时重编
        Ok(part) => pkg.get(&part).map_or_else(
            || "missing".to_string(),
            |bytes| crate::verify::hex(&Sha256::digest(bytes)),
        ),
        Err(url) => format!("link:{url}"),
    }
}

/// 图片对象引用的部件字节摘要：对象里每个关系 id 按先后一条
fn blank_story(blocks: &[Block], footer: bool) -> bool {
    let [b] = blocks else {
        return false;
    };
    b.glyphs.is_empty()
        && b.objects.is_empty()
        && b.links.is_empty()
        && b.fields.is_empty()
        && b.breaks.is_empty()
        && b.list.is_none()
        && super::format::style_key(&b.style) == if footer { "footer" } else { "header" }
        && b.format.direct.keys().all(|k| *k == "style")
        && b.empty_format
            .as_ref()
            .is_none_or(|f| f.direct.keys().all(|k| *k == "style"))
}

fn image_digest(
    object: Node,
    pkg: &Package,
    target_of: &impl Fn(&str) -> Option<Target>,
) -> String {
    // 有 SVG 的图（`asvg:svgBlip`）只算 SVG：外面那层 `a:blip` 的 PNG 是给旧版 Word 看的预览，
    // Word 另存会重画它（实测 SVG 字节不变、PNG 变了）
    let svg_blips: Vec<Node> = object
        .descendants()
        .filter(|d| d.is_element() && d.tag_name().name() == "svgBlip")
        .collect();
    let fallback = |d: &Node| {
        d.tag_name().name() == "blip"
            && svg_blips.iter().any(|svg| svg.ancestors().any(|a| a == *d))
    };
    // 嵌入对象（公式编辑器、Excel 表这些）只算预览图和是哪种对象：那份 OLE 文件 Word 每次另存都重写
    // （实测字节变了、预览图没变），在原来的程序里改过内容的，预览图会跟着变
    let embedded = |d: &Node| d.is_element() && d.tag_name().name() == "OLEObject";
    object
        .descendants()
        .filter(|d| !fallback(d))
        .flat_map(|d| {
            if embedded(&d) {
                vec![format!("ole:{}", d.attribute("ProgID").unwrap_or_default())]
            } else {
                d.attributes()
                    .filter(|a| a.namespace() == Some(NS_R))
                    .map(|a| {
                        target_of(a.value())
                            .map_or_else(|| "missing".to_string(), |t| digest_of(pkg, t))
                    })
                    .collect()
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn image_geometry(object: Node) -> Option<([Option<i64>; 2], [i64; 4])> {
    const WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
    const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
    let frame = object
        .descendants()
        .find(|n| n.has_tag_name((WP, "extent")))
        .or_else(|| {
            object
                .descendants()
                .find(|n| n.has_tag_name((A, "ext")) && n.attribute("cx").is_some())
        });
    const VML: &str = "urn:schemas-microsoft-com:vml";
    let vml = object
        .descendants()
        .find(|n| n.has_tag_name((VML, "imagedata")));
    let style = vml
        .and_then(|n| n.parent())
        .and_then(|n| n.attribute("style"));
    let size = [("cx", "width"), ("cy", "height")].map(|(drawing, vml)| {
        frame
            .and_then(|n| n.attribute(drawing))
            .and_then(|n| n.parse::<f64>().ok())
            .or_else(|| crate::images::vml_len(style?, vml))
            .map(|n| n.round() as i64)
    });
    let crop = object
        .descendants()
        .find(|n| n.has_tag_name((A, "srcRect")));
    let crop = [
        ("l", "cropleft"),
        ("t", "croptop"),
        ("r", "cropright"),
        ("b", "cropbottom"),
    ]
    .map(|(drawing, legacy)| {
        if let Some(s) = crop.and_then(|n| n.attribute(drawing)) {
            return s
                .strip_suffix('%')
                .and_then(|v| v.parse::<f64>().ok())
                .map_or_else(|| s.parse().unwrap_or(0), |v| (v * 1000.0).round() as i64);
        }
        vml.and_then(|n| n.attribute(legacy))
            .and_then(|s| {
                if let Some(value) = s.strip_suffix('f') {
                    return Some((value.parse::<f64>().ok()? * 100000.0 / 65536.0).round() as i64);
                }
                if let Some(value) = s.strip_suffix('%') {
                    return Some((value.parse::<f64>().ok()? * 1000.0).round() as i64);
                }
                Some((s.parse::<f64>().ok()? * 100000.0).round() as i64)
            })
            .unwrap_or(0)
    });
    (size.iter().any(Option::is_some) || crop != [0; 4]).then_some((size, crop))
}

fn cell_of(
    node: Node,
    part: &str,
    ids: &mut HashMap<(String, usize), usize>,
    look: Value,
    format: Format,
) -> Option<Cell> {
    let cell = node.ancestors().find(|n| is(n, "tc"))?;
    let table = cell.ancestors().find(|n| is(n, "tbl"))?;
    let mut id = |n: Node| {
        let next = ids.len();
        *ids.entry((part.to_string(), n.range().start))
            .or_insert(next)
    };
    let columns = child(table, "tblGrid")
        .into_iter()
        .flat_map(|n| n.children())
        .filter(|n| is(n, "gridCol"))
        .map(|n| length(n.attribute((NS_W, "w")).unwrap_or("0"), true))
        .collect();
    let pr = child(cell, "tcPr");
    let span = pr
        .and_then(|n| child(n, "gridSpan"))
        .and_then(wval)
        .unwrap_or("1");
    let merge = pr
        .and_then(|n| child(n, "vMerge"))
        .map_or("none", |n| wval(n).unwrap_or("continue"));
    Some(Cell {
        table: id(table),
        cell: id(cell),
        columns,
        span: span.into(),
        merge: merge.into(),
        look,
        format,
    })
}

/// 超链接的目标和域代码，按先后
fn links_and_fields(
    node: Node,
    glyphs: &[Glyph],
    target_of: &impl Fn(&str) -> Option<Target>,
) -> (Vec<([usize; 2], String)>, Vec<String>) {
    let mut links = Vec::new();
    let mut fields = Vec::new();
    let mut open: Vec<(String, Option<usize>)> = Vec::new();
    let at = |offset| glyphs.partition_point(|g| g.offset < offset);
    let range = |n: Node| [at(n.range().start), at(n.range().end)];
    let normal = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    for d in node
        .descendants()
        .filter(|d| d.is_element() && d.ancestors().skip(1).find(|p| is(p, "p")) == Some(node))
    {
        let name = if crate::math::instruction(d) {
            "instrText"
        } else {
            d.tag_name().name()
        };
        if d.tag_name().namespace() != Some(NS_W) && !crate::math::instruction(d) {
            continue;
        }
        match name {
            "hyperlink" => {
                let target = d.attribute((NS_R, "id")).map(|id| {
                    target_of(id)
                        .map_or_else(|| "missing".to_string(), |t| t.unwrap_or_else(|url| url))
                });
                let anchor = d.attribute((NS_W, "anchor")).unwrap_or("");
                links.push((range(d), format!("{}#{anchor}", target.unwrap_or_default())));
            }
            "fldSimple" => {
                file_field(
                    &mut links,
                    &mut fields,
                    &normal(d.attribute((NS_W, "instr")).unwrap_or("")),
                    range(d),
                );
            }
            "fldChar" => match d.attribute((NS_W, "fldCharType")) {
                Some("begin") => open.push((String::new(), None)),
                Some("separate") => {
                    if let Some((_, start)) = open.last_mut() {
                        *start = Some(at(d.range().end));
                    }
                }
                Some("end") => {
                    if let Some((code, start)) = open.pop() {
                        let end = at(d.range().start);
                        file_field(
                            &mut links,
                            &mut fields,
                            &normal(&code),
                            [start.unwrap_or(end), end],
                        );
                    }
                }
                _ => {}
            },
            "instrText" | "delInstrText" => {
                if let Some((code, None)) = open.last_mut() {
                    code.push_str(d.text().unwrap_or(""));
                }
            }
            _ => {}
        }
    }
    for (code, start) in open {
        file_field(
            &mut links,
            &mut fields,
            &normal(&code),
            [start.unwrap_or(glyphs.len()), glyphs.len()],
        );
    }
    links.sort_by_key(|(range, _)| *range);
    (links, fields)
}

/// `HYPERLINK` 域算成超链接（网址#锚点，和 `w:hyperlink` 同一种写法），别的域记域代码。
/// 实测 Word 另存会把 `HYPERLINK` 域改写成 `w:hyperlink` 元素（`\t` 这类开关丢掉），网址不变。
fn file_field(
    links: &mut Vec<([usize; 2], String)>,
    fields: &mut Vec<String>,
    code: &str,
    range: [usize; 2],
) {
    let mut words = code.split_whitespace();
    if !words
        .next()
        .is_some_and(|w| w.eq_ignore_ascii_case("HYPERLINK"))
    {
        fields.push(code.to_string());
        return;
    }
    // 按引号和空白切出参数：第一个不是开关的是网址，`\l` 后面的是锚点
    let mut args = Vec::new();
    let rest = code.trim_start()["HYPERLINK".len()..].trim();
    let mut chars = rest.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '"' {
            chars.next();
            args.push(chars.by_ref().take_while(|&x| x != '"').collect::<String>());
        } else {
            let mut word = String::new();
            while let Some(&x) = chars.peek() {
                if x.is_whitespace() {
                    break;
                }
                word.push(x);
                chars.next();
            }
            args.push(word);
        }
    }
    let (mut url, mut anchor) = (String::new(), String::new());
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a.eq_ignore_ascii_case("\\l") {
            anchor = args.get(i + 1).cloned().unwrap_or_default();
            i += 2;
        } else if a.starts_with('\\') {
            // 带值的开关（\t、\o、\m 不带值、\n 不带值）：\t \o 跳过它的值
            i += if matches!(a.to_ascii_lowercase().as_str(), "\\t" | "\\o") {
                2
            } else {
                1
            };
        } else {
            if url.is_empty() {
                url = a.clone();
            }
            i += 1;
        }
    }
    links.push((range, format!("{url}#{anchor}")));
}

fn glyphs_of<'a>(
    node: Node<'a, 'a>,
    cascade: &Cascade<'a>,
    para: &Paragraph<'a>,
    format: &Arc<Format>,
    mark: u8,
    include_deleted: bool,
    out: &mut Vec<Glyph>,
) {
    for c in node.children().filter(|n| n.is_element()) {
        let name = c.tag_name().name();
        let ns = c.tag_name().namespace();
        if ns == Some(NS_W) {
            let mut push = |ch| {
                out.push(Glyph {
                    ch,
                    mark,
                    source_char: None,
                    format: format.clone(),
                    offset: c.range().start,
                    break_kind: match name {
                        "cr" => Some("line"),
                        "br" => Some(match c.attribute((NS_W, "type")) {
                            Some("page") => "page",
                            Some("column") => "column",
                            _ => "line",
                        }),
                        _ => None,
                    },
                })
            };
            match name {
                "t" | "delText" if name == "t" || include_deleted => {
                    c.text().unwrap_or("").chars().for_each(&mut push);
                }
                "tab" => push('\t'),
                "br" | "cr" => push('\n'),
                "noBreakHyphen" => push('-'),
                "p" | "pPr" | "rPr" | "drawing" | "pict" | "object" | "txbxContent" => {}
                "r" => glyphs_of(
                    c,
                    cascade,
                    para,
                    &cascade.run(para, Some(c)),
                    mark,
                    include_deleted,
                    out,
                ),
                "del" | "moveFrom" if !include_deleted => {}
                "ins" | "moveTo" | "del" | "moveFrom" => {
                    let revision = match name {
                        "ins" => 1,
                        "del" => 2,
                        "moveTo" => 4,
                        _ => 8,
                    };
                    glyphs_of(
                        c,
                        cascade,
                        para,
                        format,
                        mark | revision,
                        include_deleted,
                        out,
                    );
                }
                _ => glyphs_of(c, cascade, para, format, mark, include_deleted, out),
            }
        } else if ns != Some(NS_M) && !c.has_tag_name((NS_MC, "AlternateContent")) {
            glyphs_of(c, cascade, para, format, mark, include_deleted, out);
        }
    }
}
