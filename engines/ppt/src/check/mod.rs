//! 体检：装不下、出界、重叠、空占位符、缺字体、对比度。都是估的，只看语义模型（`docs/design.md` §8）。
mod contrast;
pub(crate) mod fonts;
pub(crate) mod measure;
mod scene;
mod table;

use crate::{
    Deck, Result,
    model::{AutoFit, Element, Fill, Kind, Page, SlotKind, SpanKind, Table, TextBody, Theme},
};
use contrast::Verdict;
use engine_core::Cancel;
use measure::Scale;
use scene::{Item, Rect};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub page: usize,
    /// 元素的编号（`6/4`）。说整页的、说还有几条没列的是空的。
    pub id: String,
    pub name: String,
    pub kind: FindingKind,
    /// 一句中文：多少、依据、怎么办。
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingKind {
    Overflow,
    OutOfPage,
    Overlap,
    EmptyPlaceholder,
    FontMissing,
    LowContrast,
    CannotTell,
}

const PER_PAGE: usize = 40;
const PER_DECK: usize = 400;
/// 超过框高、框宽这么多才算装不下。
const TOLERANCE: f64 = 1.08;
/// PowerPoint 缩字时高出这么一点也当放得下（照它写出来的比例试的）。
const FITS: f64 = 1.03;
/// 出页面不到页宽的这么多不算。
const EDGE: f64 = 0.005;
/// 盖住小的那个的这么多才算重叠。
const COVERED: f64 = 0.15;

/// 查这几页（从 1 起）；`None` 是全部。
pub fn check(deck: &Deck, pages: Option<&[usize]>, cancel: &Cancel) -> Result<Vec<Finding>> {
    let wanted = pages.map(|p| p.iter().copied().collect::<BTreeSet<_>>());
    // 同一个版式的底只算一次。
    let mut drawn = BTreeMap::new();
    let mut whole = Whole::default();
    let mut lists = vec![];
    for page in &deck.pages {
        cancel.check()?;
        if wanted.as_ref().is_some_and(|w| !w.contains(&page.number)) {
            continue;
        }
        let at = page.layout;
        let master = deck.masters.get(at.master);
        let artwork = drawn
            .entry((at.master, at.layout, page.show_master_shapes))
            .or_insert_with(|| {
                let layout = deck.layout(at).filter(|_| page.show_master_shapes);
                let master = master.filter(|_| {
                    page.show_master_shapes && layout.is_none_or(|l| l.show_master_shapes)
                });
                Rc::new([
                    layout
                        .map(|l| scene::artwork(&l.elements))
                        .unwrap_or_default(),
                    master
                        .map(|m| scene::artwork(&m.elements))
                        .unwrap_or_default(),
                ])
            });
        let paper = Paper {
            width: deck.size.width as f64 / measure::POINT,
            height: deck.size.height as f64 / measure::POINT,
            theme: master.map(|m| &m.theme),
            artwork: artwork.clone(),
        };
        let mut list = List::new(page.number);
        one_page(page, &paper, &mut list, &mut whole, cancel)?;
        lists.push(list);
    }
    whole.report(&mut lists);

    let total: usize = lists.iter().map(|l| l.total).sum();
    let mut out: Vec<_> = lists.into_iter().flat_map(List::finish).collect();
    if out.len() > PER_DECK {
        out.truncate(PER_DECK);
        // 各页自己的「没列」也在里面，说总数才对得上。
        let listed = out[..PER_DECK - 1]
            .iter()
            .filter(|f| !f.id.is_empty())
            .count();
        let last = &mut out[PER_DECK - 1];
        last.id.clear();
        last.name.clear();
        last.detail = format!(
            "全稿还有约 {} 条没列：先改上面的，再查一遍，或只查几页。",
            total.saturating_sub(listed)
        );
    }
    Ok(out)
}

/// 一页的结果，只留前几条，记着一共几条。
struct List {
    page: usize,
    found: Vec<Finding>,
    total: usize,
}
impl List {
    fn new(page: usize) -> Self {
        Self {
            page,
            found: vec![],
            total: 0,
        }
    }
    fn push(&mut self, element: Option<&Element>, kind: FindingKind, detail: String) {
        let (id, name) =
            element.map_or_else(Default::default, |e| (e.id.to_string(), e.name.clone()));
        self.add(id, name, kind, detail);
    }
    fn add(&mut self, id: String, name: String, kind: FindingKind, detail: String) {
        self.total += 1;
        if self.found.len() < PER_PAGE {
            self.found.push(Finding {
                page: self.page,
                id,
                name,
                kind,
                detail,
            });
        }
    }
    fn finish(mut self) -> Vec<Finding> {
        if self.total > PER_PAGE {
            let last = &mut self.found[PER_PAGE - 1];
            last.id.clear();
            last.name.clear();
            last.detail = format!(
                "这一页还有 {} 条没列：先改上面的，再查一遍。",
                self.total - PER_PAGE + 1
            );
        }
        self.found
    }
}

/// 一页底下的东西：多大，版式和母版上画着什么（从上到下两层）。
struct Paper<'a> {
    width: f64,
    height: f64,
    theme: Option<&'a Theme>,
    artwork: Rc<[Vec<Item<'a>>; 2]>,
}

fn one_page<'a>(
    page: &'a Page,
    paper: &Paper<'a>,
    list: &mut List,
    whole: &mut Whole<'a>,
    cancel: &Cancel,
) -> Result<()> {
    let (items, more) = scene::flatten(&page.elements);
    let mut on_picture = vec![];
    let mut on_backdrop = None;
    for element in &page.elements {
        if let (Kind::Group(_), Some(frame), false) =
            (&element.kind, &element.frame, element.hidden)
            && let Some(detail) = paper.beyond(&scene::outer(&frame.value))
        {
            list.push(Some(element), FindingKind::OutOfPage, detail);
        }
    }
    for (i, item) in items.iter().enumerate() {
        cancel.check()?;
        let e = item.element;
        if item.text.is_some() && item.text_frame().1 {
            list.push(
                Some(e),
                FindingKind::CannotTell,
                "这个形状的写字区按矩形估算，实际能放多少字请看页图。".into(),
            );
        }
        if let Some(detail) = overflow(item, paper) {
            list.push(Some(e), FindingKind::Overflow, detail);
        }
        if std::ptr::eq(e, &page.elements[item.outermost])
            && let Some(detail) = out_of_page(item, paper)
        {
            list.push(Some(e), FindingKind::OutOfPage, detail);
        }
        if let Some(detail) = empty_slot(e) {
            list.push(Some(e), FindingKind::EmptyPlaceholder, detail);
        }
        match contrast::judge(&items, i, paper, page) {
            Some(Verdict::Low(detail)) => list.push(Some(e), FindingKind::LowContrast, detail),
            Some(Verdict::OnPicture) => on_picture.push(e),
            Some(Verdict::OnBackdrop) => on_backdrop = on_backdrop.or(Some(e)),
            None => {}
        }
        whole.fonts(page.number, e);
    }
    if let Some(element) = on_backdrop {
        whole.backdrops.push((page.number, element));
    }
    overlaps(&items, paper.width * paper.height, list, cancel)?;
    if let Some(first) = on_picture.first() {
        let others = match on_picture.len() {
            1 => String::new(),
            n => format!("（这一页共 {n} 个元素这样）"),
        };
        let detail =
            format!("字压在图片上{others}，对比度判断不了：看一眼页图，看不清就垫一块纯色。");
        list.push(Some(first), FindingKind::CannotTell, detail);
    }
    if more {
        let detail = format!("这一页的元素太多，只查了最底下的 {} 个。", scene::LIMIT);
        list.push(None, FindingKind::CannotTell, detail);
    }
    Ok(())
}

impl Paper<'_> {
    /// 出了页面的写出来：哪一边、多少。
    fn beyond(&self, r: &Rect) -> Option<String> {
        if self.width <= 0.0 || self.height <= 0.0 {
            return None;
        }
        if r.right <= 0.0 || r.bottom <= 0.0 || r.left >= self.width || r.top >= self.height {
            return Some("整个在页面外面，放映时看不见：要用就挪进来，不要就删掉。".into());
        }
        let sides = [
            ("左边", -r.left, self.width, "宽"),
            ("上边", -r.top, self.height, "高"),
            ("右边", r.right - self.width, self.width, "宽"),
            ("下边", r.bottom - self.height, self.height, "高"),
        ];
        let out: Vec<_> = sides
            .into_iter()
            .filter(|(_, by, ..)| *by > EDGE * self.width)
            .map(|(side, by, whole, name)| format!("{side}超出页{name}的 {}", percent(by / whole)))
            .collect();
        (!out.is_empty()).then(|| format!("出了页面：{}。挪进来或改小。", out.join("，")))
    }
}

fn out_of_page(item: &Item<'_>, paper: &Paper<'_>) -> Option<String> {
    let written = scene::outer(&item.element.frame.as_ref()?.value);
    if let Some(detail) = paper.beyond(&written) {
        return Some(detail);
    }
    // 表格长出去的算在装不下里。
    if matches!(item.element.kind, Kind::Table(_)) {
        return None;
    }
    let grown = paper.beyond(&item.outer())?;
    Some(format!(
        "框会跟着字长高，长到后来{grown}也可以删字或分成两页。"
    ))
}

/// 装不下：按没缩过的字号排。
fn overflow(item: &Item<'_>, paper: &Paper<'_>) -> Option<String> {
    if matches!(item.element.kind, Kind::Chart(_)) {
        return None;
    }
    if let Kind::Table(table) = &item.element.kind {
        return table_overflow(table, item, paper);
    }
    let body = item.element.text.as_ref()?;
    let (frame, _) = item.text_frame();
    let frame = &frame;
    if item.frame.width() <= 0.0 || item.frame.height() <= 0.0 {
        return None;
    }
    // 写字区按形状尺寸的比例算：调整值压成零的那一维，框随字长高也还是零，所以排在 Grow 之前。
    if frame.width() < 1.0 || frame.height() < 1.0 {
        let tiny_box = item.frame.width() < 1.0 || item.frame.height() < 1.0;
        // 框本身太小而会随字长高的，PowerPoint 打开会自己撑开，不报。
        if tiny_box && body.autofit.value == AutoFit::Grow {
            return None;
        }
        return (!body.plain().trim().is_empty()).then(|| {
            if tiny_box {
                "字装不下：框不到 1 磅宽或高，请把框拉大。".into()
            } else {
                "字装不下：形状的调整值把写字区压得不到 1 磅宽或高，请改调整值或换形状。".into()
            }
        });
    }
    if body.autofit.value == AutoFit::Grow {
        return None;
    }
    let flow = item.flow.as_ref()?;
    if !body.wrap.value && flow.width > frame.width() * TOLERANCE {
        return Some(format!(
            "字不折行，比框宽出约 {}：删字、改小字号，或把框拉宽。",
            percent(flow.width / frame.width() - 1.0)
        ));
    }
    let inner = scene::inner(frame, body);
    let shrinks_itself = matches!(body.autofit.value, AutoFit::Shrink { .. });
    // 缩字的时候 PowerPoint 连末尾的空行一起算；不缩的只看有字的。
    let drawn = |flow: &measure::Flow| {
        let height = if shrinks_itself {
            flow.height
        } else {
            flow.ink
        };
        height - flow.lead
    };
    let tall = |flow: &measure::Flow| drawn(flow) + frame.height() - inner.height();
    let over = tall(flow) / frame.height();
    // 只是挤掉了内边距、字还在框里的看不出来。
    if over <= TOLERANCE || !shrinks_itself && drawn(flow) <= frame.height() {
        return None;
    }
    let shrink = if shrinks_itself {
        let fits = |scale: &Scale| {
            measure::flow(body, inner.width(), *scale)
                .is_some_and(|f| tall(&f) <= frame.height() * FITS)
        };
        match shrinks().find(fits) {
            // 只收一点行距就放得下，看不出来。
            Some(scale) if scale.font == 1.0 => return None,
            Some(scale) => format!("，PowerPoint 会把字缩到约 {}", percent(scale.font)),
            None => "，PowerPoint 缩到最小也放不下".into(),
        }
    } else {
        String::new()
    };
    let over = more("框", over);
    let lines = flow.lines.len();
    if lines == 1 {
        return Some(format!(
            "只有一行，字还是{over}{shrink}：改小字号，或把框拉高。"
        ));
    }
    let each = flow.height / lines as f64;
    let room = (inner.height() / each).floor().max(0.0);
    Some(format!(
        "字{over}（约 {lines} 行，大概放得下 {room} 行）{shrink}：删字、拆成两页，或把框拉高。"
    ))
}

/// PowerPoint 自动缩字一步步试的比例。
fn shrinks() -> impl Iterator<Item = Scale> {
    let first = [(1.0, 0.1), (0.925, 0.1)];
    let rest = (0..10).map(|i| (0.925 - 0.075 * f64::from(i), 0.2));
    first
        .into_iter()
        .chain(rest)
        .map(|(font, line_cut)| Scale { font, line_cut })
}

fn table_overflow(table: &Table, item: &Item<'_>, paper: &Paper<'_>) -> Option<String> {
    let rows = table::rows(table);
    let total = |of: fn(&table::Row) -> f64| rows.iter().map(of).sum::<f64>();
    let frame = scene::plain(&item.element.frame.as_ref()?.value);
    let written = frame.height().max(total(|r| r.written));
    let needed = total(|r| r.needed);
    if written <= 0.0 {
        return None;
    }
    let edge = paper.height + EDGE * paper.width;
    let out = frame.top + needed > edge && frame.top + written <= edge;
    if needed <= written * TOLERANCE && !out {
        return None;
    }
    let (nth, row) = rows
        .iter()
        .enumerate()
        .reduce(|a, b| if b.1.extra() > a.1.extra() { b } else { a })?;
    let end = if out {
        format!(
            "，会长到页面外面，超出页高的 {}",
            percent((frame.top + needed - paper.height) / paper.height)
        )
    } else {
        String::new()
    };
    let times = if row.written > 0.0 {
        format!("，是写的行高的 {:.1} 倍", row.needed / row.written)
    } else {
        String::new()
    };
    Some(format!(
        "表格装不下字，{}{end}。撑得最多的是第 {} 行{times}：删字、改小字号，或把行分到下一页。",
        more("写的行高", needed / written),
        nth + 1,
    ))
}

fn empty_slot(e: &Element) -> Option<String> {
    let slot = e.slot.as_ref()?;
    let filled = match &e.kind {
        Kind::Shape { .. } | Kind::TextBox => e.text.as_ref().is_some_and(scene::has_text),
        _ => true,
    };
    if filled {
        return None;
    }
    let what = match slot.kind {
        SlotKind::Date
        | SlotKind::Footer
        | SlotKind::Number
        | SlotKind::Header
        | SlotKind::SlideImage => return None,
        SlotKind::Chart => "用 ppt_chart 放一张图表",
        SlotKind::Picture | SlotKind::ClipArt => "放一张图片",
        SlotKind::Table => "放一张表格",
        _ => "填上内容",
    };
    Some(format!(
        "占位符还空着，放映时什么都没有：{what}，用不着就删掉。"
    ))
}

/// 两个东西压在一起。字按实际占的地方算，空着的大框不算。
fn overlaps(items: &[Item<'_>], page_area: f64, list: &mut List, cancel: &Cancel) -> Result<()> {
    #[derive(PartialEq)]
    enum What {
        Text,
        Data,
        Picture,
    }
    let solid: Vec<_> = items
        .iter()
        .filter(|i| !i.slanted())
        .filter_map(|item| {
            let what = match item.element.kind {
                Kind::Table(_) | Kind::Chart(_) | Kind::SmartArt(_) | Kind::Embedded(_) => {
                    What::Data
                }
                Kind::Picture(_) | Kind::Video | Kind::Model3d => What::Picture,
                _ => {
                    item.text?;
                    What::Text
                }
            };
            Some((item, what, item.text.unwrap_or_else(|| item.outer())))
        })
        .collect();
    let mut said = BTreeSet::new();
    for (n, (top, what, text)) in solid.iter().enumerate() {
        cancel.check()?;
        // 盖在上面的：有填充的整个框都挡着，没有的只算字。
        let filled = top.element.fill.as_ref();
        let filled = filled.is_some_and(|f| f.value != Fill::None);
        let cover = if filled { top.outer() } else { *text };
        for (under, below, area) in &solid[..n] {
            // 字写在图片上、铺满一页的东西上是常见的做法，看不看得清归对比度管。
            let background = *below != What::Text && area.area() > 0.9 * page_area;
            if *below == What::Picture || background || top.outermost == under.outermost {
                continue;
            }
            let smaller = cover.area().min(area.area());
            // 各只看对方那个高度上的几行：长短不齐的字，空着的那一侧常放图。
            let cover = if filled { cover } else { top.band(area) };
            let share = cover.cut(&under.band(&cover)).area() / smaller;
            if smaller <= 0.0 || share <= COVERED || !said.insert((top.outermost, under.outermost))
            {
                continue;
            }
            let verb = if *what == What::Picture {
                "图片压着"
            } else {
                "压着"
            };
            let detail = format!(
                "{verb}「{}」（编号 {}）的内容，重叠约占小的那个的 {}：挪开或改小。",
                quote(&under.element.name),
                under.element.id,
                percent(share)
            );
            list.push(Some(top.element), FindingKind::Overlap, detail);
        }
    }
    Ok(())
}

/// 一种缺的字体：第一次出现在哪、一共几处。
struct Missing<'a> {
    name: &'a str,
    instead: String,
    page: usize,
    element: &'a Element,
    places: usize,
}
/// 全稿合起来说一次的：缺的字体、压在模板背景图上的字。
#[derive(Default)]
struct Whole<'a> {
    /// 查过的（名字、是不是中文的位置）→ `missing` 里第几个；认得的是 `None`。
    seen: BTreeMap<(&'a str, bool), Option<usize>>,
    missing: Vec<Missing<'a>>,
    /// 有字压在模板背景图上的页，和那页的第一个元素。
    backdrops: Vec<(usize, &'a Element)>,
}
impl<'a> Whole<'a> {
    fn fonts(&mut self, page: usize, element: &'a Element) {
        let mut used = BTreeSet::new();
        let mut read = |body: &'a TextBody| {
            for span in body.paras.iter().flat_map(|p| &p.spans) {
                if span.what == SpanKind::Math {
                    continue;
                }
                // 没用到的不算：全是中文的字，西文字体缺了也看不出来。
                if span.text.contains(measure::is_wide) {
                    used.insert((span.props.ea.value.name.as_str(), true));
                }
                if span
                    .text
                    .contains(|c: char| c.is_alphanumeric() && !measure::is_wide(c))
                {
                    used.insert((span.props.latin.value.name.as_str(), false));
                }
            }
        };
        if let Kind::Table(table) = &element.kind {
            let cells = table.rows.iter().flat_map(|r| &r.cells);
            cells.for_each(|c| read(&c.text));
        } else if let Some(body) = &element.text {
            read(body);
        }
        for font in used {
            let missing = &mut self.missing;
            let at = *self.seen.entry(font).or_insert_with(|| {
                let (name, east_asian) = font;
                let instead = fonts::replaced(name, east_asian)?;
                missing.push(Missing {
                    name,
                    instead,
                    page,
                    element,
                    places: 0,
                });
                Some(missing.len() - 1)
            });
            if let Some(at) = at {
                self.missing[at].places += 1;
            }
        }
    }

    fn report(self, lists: &mut [List]) {
        let mut push = |page: usize, element, kind, detail| {
            if let Some(list) = lists.iter_mut().find(|l| l.page == page) {
                list.push(Some(element), kind, detail);
            }
        };
        if let Some((page, element)) = self.backdrops.first() {
            let detail = format!(
                "字压在模板的背景图上（一共 {} 页这样），对比度判断不了：挑一页看页图。",
                self.backdrops.len()
            );
            push(*page, *element, FindingKind::CannotTell, detail);
        }
        for m in self.missing {
            let detail = format!(
                "PowerPoint 认不到字体「{}」，会画成{}，一共 {} 处：换一个认得的，或者就当它是{}来排。",
                quote(m.name),
                m.instead,
                m.places,
                m.instead
            );
            push(m.page, m.element, FindingKind::FontMissing, detail);
        }
    }
}

/// 比原来大多少：`ratio` 是大到几倍。
fn more(what: &str, ratio: f64) -> String {
    if ratio < 2.0 {
        format!("比{what}高出约 {}", percent(ratio - 1.0))
    } else {
        format!("要的高度约是{what}的 {ratio:.1} 倍")
    }
}

fn percent(share: f64) -> String {
    format!("{:.0}%", (share * 100.0).max(1.0))
}

/// 引一小截字：压成一行，太长的截断。
fn quote(text: &str) -> String {
    const KEEP: usize = 16;
    let mut out = String::new();
    let mut chars = text.trim().chars();
    for c in chars.by_ref().take(KEEP) {
        out.push(if c.is_whitespace() || c.is_control() {
            ' '
        } else {
            c
        });
    }
    if chars.next().is_some() {
        out.push('…');
    }
    out
}
