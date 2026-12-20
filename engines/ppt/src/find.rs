//! 以元素、表格行、图表标签、备注、批注为单元查找。
use crate::{
    Document, Error, Result,
    model::*,
    read::{
        Part,
        render::{cell_address, field},
    },
};
use engine_core::find::{Finder, Found, Match, Query, Source};
use serde::Serialize;
use std::ops::Range;

pub use crate::read::Scope;

#[derive(Debug, Clone, Serialize)]
pub struct Place {
    /// 0 表示没有物理页的节或自定义放映，序列化时省略页码。
    #[serde(skip_serializing_if = "no_page")]
    pub page: usize,
    pub part: Part,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<ElementId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slot: Option<crate::read::SlotInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub para: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cell: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chart: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_kind: Option<&'static str>,
    pub label: String,
}

fn no_page(page: &usize) -> bool {
    *page == 0
}

const RESULT_BYTES: usize = 8 * 1024 * 1024;

// 每个单元先按原文字节数为命中留出空间，再累计实际结果。
struct BoundedFinder<'a> {
    query: &'a Query,
    found: Found<Place>,
    phrase: bool,
    used: usize,
    full: bool,
    budget_full: bool,
    overflow: bool,
    count: Option<Finder<Place>>,
}
impl<'a> BoundedFinder<'a> {
    fn new(query: &'a Query) -> Self {
        Self {
            query,
            found: Found {
                hits: vec![],
                total: 0,
                truncated: false,
            },
            phrase: false,
            used: 0,
            full: false,
            budget_full: false,
            overflow: false,
            count: (query.max_hits == 0).then(|| Finder::new(query)),
        }
    }
    fn scan(&mut self, text: &str, source: Source, mut locate: impl FnMut(Range<usize>) -> Place) {
        if let Some(count) = &mut self.count {
            count.scan(text, source, locate);
            return;
        }
        if self.overflow {
            return;
        }
        // 所有位置字段的长度都有上限，8 KiB 覆盖位置的字符串和固定字段。
        let per_hit = text.len().saturating_add(8192);
        let capacity = RESULT_BYTES / per_hit;
        let requested = self.query.max_hits.min(100);
        let limit = if self.full && self.phrase {
            1
        } else {
            requested
        };
        let query = Query {
            max_hits: capacity.min(limit),
            context: self.query.context.min(200),
            ..self.query.clone()
        };
        let mut locate = |r| {
            let mut place = locate(r);
            place.label = clip(&place.label, 384);
            place
        };
        let mut finder = Finder::new(&query);
        finder.scan(text, source, &mut locate);
        let mut result = finder.finish();
        // 整句命中区间互不重叠，所有命中原文的总字节数不超过单元原文。
        // 长单元先确认命中方式，再用这条更紧的上界，避免少列短命中。
        if query.max_hits < limit
            && result.total > result.hits.len()
            && result.hits.first().is_some_and(|h| h.how == Match::Phrase)
            && text
                .len()
                .saturating_add(limit * (8192 + query.context * 8))
                <= RESULT_BYTES
        {
            drop(result);
            let mut finder = Finder::new(&Query {
                max_hits: limit,
                ..query
            });
            finder.scan(text, source, locate);
            result = finder.finish();
        }
        if result.total == 0 {
            return;
        }
        if capacity == 0 {
            self.overflow = true;
            return;
        }
        let phrase = result.hits[0].how == Match::Phrase;
        if self.phrase && !phrase {
            return;
        }
        if phrase && !self.phrase {
            self.found.hits.clear();
            self.found.total = 0;
            self.used = 0;
            self.full = false;
            self.budget_full = false;
            self.phrase = true;
        }
        self.found.total += result.total;
        for hit in result.hits {
            let size = hit.before.len() + hit.matched.len() + hit.after.len() + 8192;
            if self.full || self.found.hits.len() == requested {
                self.full = true;
                break;
            }
            if size > RESULT_BYTES - self.used {
                self.full = true;
                self.budget_full = true;
                break;
            }
            self.used += size;
            self.found.hits.push(hit);
        }
        if self.found.total > self.found.hits.len() {
            // 单元的预分配上限也可能先于请求的命中数用完。
            if !self.full && self.found.hits.len() < requested {
                self.budget_full = true;
            }
            self.full = true;
        }
    }
    fn finish(mut self) -> Result<Found<Place>> {
        if let Some(count) = self.count {
            return Ok(count.finish());
        }
        if self.overflow || self.budget_full {
            return Err(Error::TooLarge);
        }
        self.found.truncated = self.found.total > self.found.hits.len();
        Ok(self.found)
    }
}

pub(crate) fn clip(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.into(),
    }
}

fn plain(para: &Para) -> String {
    let mut out = String::new();
    for span in &para.spans {
        match span.what {
            SpanKind::Field(ref kind) => out.push_str(field(kind)),
            SpanKind::Break => out.push('\n'),
            _ => out.push_str(&span.text),
        }
    }
    out
}

fn paragraphs(body: &TextBody) -> (String, Vec<usize>) {
    let mut text = String::new();
    let mut starts = Vec::new();
    for para in &body.paras {
        if !starts.is_empty() {
            text.push('\n');
        }
        starts.push(text.len());
        text.push_str(&plain(para));
    }
    (text, starts)
}

fn place(page: usize, part: Part, element: Option<&Element>, suffix: &str) -> Place {
    let label = match element {
        Some(e) => format!(
            "第 {page} 页 [{}] {} {suffix}",
            e.id,
            crate::read::render::flat(&clip(&e.name, 256))
        ),
        None => format!("第 {page} 页 {suffix}"),
    };
    Place {
        page,
        part,
        id: element.map(|e| e.id.clone()),
        name: element.map(|e| clip(&e.name, 256)),
        slot: element
            .and_then(|e| e.slot.as_ref())
            .map(|slot| crate::read::SlotInfo {
                kind: slot.kind,
                idx: slot.idx,
                name: slot.layout_name.as_ref().map(|n| clip(n, 256)),
            }),
        para: None,
        cell: None,
        chart: None,
        node: None,
        comment: None,
        source_kind: None,
        label: clip(&label, 384),
    }
}

fn scan_link(finder: &mut BoundedFinder<'_>, link: &Link, mut location: Place) {
    let text = match link {
        Link::Url(s) | Link::Show(s) | Link::Jump(s) => s,
        _ => return,
    };
    location.source_kind = Some("link");
    location.label.push_str(" 链接");
    finder.scan(text, Source::Text, |_| location.clone());
}

fn body_links(finder: &mut BoundedFinder<'_>, body: &TextBody, location: &Place) {
    for (i, para) in body.paras.iter().enumerate() {
        for span in &para.spans {
            if let Some(link) = &span.link {
                let mut p = location.clone();
                p.para = Some(i + 1);
                p.label.push_str(&format!(" 第 {} 段", i + 1));
                scan_link(finder, link, p);
            }
        }
    }
}

impl Document {
    pub fn find(&self, query: &Query, scope: &Scope) -> Result<Found<Place>> {
        if query.text.trim().is_empty() {
            return Err(Error::BadArgs);
        }
        let mut finder = BoundedFinder::new(query);
        for n in scope.selected(self.deck().pages.len())? {
            scope.check()?;
            let page = &self.deck().pages[n - 1];
            if scope.parts.contains(&Part::Body) {
                for e in page.walk() {
                    scope.check()?;
                    if let Some(alt) = &e.alt {
                        finder.scan(alt, Source::Text, |_| {
                            let mut p = place(n, Part::Body, Some(e), "替代文字");
                            p.source_kind = Some("alt");
                            p
                        });
                    }
                    if let Some(link) = &e.link {
                        scan_link(&mut finder, link, place(n, Part::Body, Some(e), ""));
                    }
                    if let Some(body) = &e.text {
                        body_links(&mut finder, body, &place(n, Part::Body, Some(e), ""));
                        let (text, starts) = paragraphs(body);
                        finder.scan(&text, Source::Text, |r| {
                            let para = starts.partition_point(|&at| at <= r.start);
                            let mut p = place(n, Part::Body, Some(e), &format!("第 {para} 段"));
                            p.para = Some(para);
                            p
                        });
                    }
                    match &e.kind {
                        Kind::Table(table) => {
                            for (i, row) in table.rows.iter().enumerate() {
                                scope.check()?;
                                let mut text = String::new();
                                let mut starts = Vec::new();
                                let mut para_starts = Vec::new();
                                for (col, cell) in row.cells.iter().enumerate() {
                                    if !starts.is_empty() {
                                        text.push(' ');
                                    }
                                    starts.push(text.len());
                                    let (body, paras) = paragraphs(&cell.text);
                                    para_starts.push(paras);
                                    text.push_str(&body);
                                    let address = cell_address(i + 1, col);
                                    let mut location = place(n, Part::Body, Some(e), &address);
                                    location.cell = Some(address);
                                    body_links(&mut finder, &cell.text, &location);
                                }
                                finder.scan(&text, Source::Text, |r| {
                                    let col = starts
                                        .partition_point(|&at| at <= r.start)
                                        .saturating_sub(1);
                                    let last =
                                        starts.partition_point(|&at| at < r.end).saturating_sub(1);
                                    let cell = if last == col {
                                        cell_address(i + 1, col)
                                    } else {
                                        format!(
                                            "{}:{}",
                                            cell_address(i + 1, col),
                                            cell_address(i + 1, last)
                                        )
                                    };
                                    let mut p = place(n, Part::Body, Some(e), &cell);
                                    p.cell = Some(cell);
                                    if col == last && para_starts[col].len() > 1 {
                                        let para = para_starts[col]
                                            .partition_point(|&at| at <= r.start - starts[col]);
                                        p.para = Some(para);
                                        p.label.push_str(&format!(" 第 {para} 段"));
                                    }
                                    p
                                });
                            }
                        }
                        Kind::Chart(chart) => {
                            let labels = chart
                                .title
                                .iter()
                                .map(|s| ("标题".to_string(), s))
                                .chain(chart.axes.iter().enumerate().filter_map(|(i, a)| {
                                    a.title
                                        .as_ref()
                                        .map(|s| (format!("坐标轴 {} 标题", i + 1), s))
                                }))
                                .chain(
                                    chart
                                        .series
                                        .iter()
                                        .enumerate()
                                        .map(|(i, s)| (format!("系列 {}", i + 1), &s.name)),
                                )
                                .chain(
                                    chart
                                        .categories
                                        .iter()
                                        .enumerate()
                                        .map(|(i, s)| (format!("分类 {}", i + 1), s)),
                                );
                            for (label, text) in labels {
                                scope.check()?;
                                finder.scan(text, Source::Text, |_| {
                                    let mut p =
                                        place(n, Part::Body, Some(e), &format!("图表{label}"));
                                    p.chart = Some(label.clone());
                                    p
                                });
                            }
                            for (i, series) in chart.series.iter().enumerate() {
                                if let Some(categories) = &series.categories {
                                    for (j, text) in categories.iter().enumerate() {
                                        scope.check()?;
                                        let label = format!("系列 {} 分类 {}", i + 1, j + 1);
                                        finder.scan(text, Source::Text, |_| {
                                            let mut p = place(
                                                n,
                                                Part::Body,
                                                Some(e),
                                                &format!("图表{label}"),
                                            );
                                            p.chart = Some(label.clone());
                                            p
                                        });
                                    }
                                }
                                for (axis, values) in [("x", &series.x), ("数值", &series.values)]
                                {
                                    for (j, value) in values.iter().enumerate() {
                                        scope.check()?;
                                        let Some(value) = value else {
                                            continue;
                                        };
                                        let label = format!("系列 {} {axis} {}", i + 1, j + 1);
                                        finder.scan(value, Source::Text, |_| {
                                            let mut p = place(
                                                n,
                                                Part::Body,
                                                Some(e),
                                                &format!("图表缓存{label}"),
                                            );
                                            p.chart = Some(label.clone());
                                            p.source_kind = Some("chart_value");
                                            p
                                        });
                                    }
                                }
                            }
                        }
                        Kind::SmartArt(nodes) => {
                            for (i, text) in nodes.iter().enumerate() {
                                scope.check()?;
                                finder.scan(text, Source::Text, |_| {
                                    let mut p =
                                        place(n, Part::Body, Some(e), &format!("节点 {}", i + 1));
                                    p.node = Some(i + 1);
                                    p
                                });
                            }
                        }
                        _ => {}
                    }
                }
            }
            if scope.parts.contains(&Part::Notes)
                && let Some(notes) = &page.notes
            {
                body_links(
                    &mut finder,
                    &notes.text,
                    &place(n, Part::Notes, None, "备注"),
                );
                let (text, starts) = paragraphs(&notes.text);
                finder.scan(&text, Source::Text, |r| {
                    let para = starts.partition_point(|&at| at <= r.start);
                    let mut p = place(n, Part::Notes, None, &format!("备注第 {para} 段"));
                    p.para = Some(para);
                    p
                });
            }
            if scope.parts.contains(&Part::Comments) {
                for comment in &page.comments {
                    scope.check()?;
                    let units =
                        std::iter::once((&comment.id, &comment.author, &comment.text, "批注"))
                            .chain(
                                comment
                                    .replies
                                    .iter()
                                    .map(|r| (&r.id, &r.author, &r.text, "回复")),
                            );
                    for (id, author, text, kind) in units {
                        finder.scan(text, Source::Text, |_| {
                            let anchor_id = match &comment.anchor {
                                Anchor::Element(id)
                                | Anchor::Text { id, .. }
                                | Anchor::Lost(id) => Some(id),
                                _ => None,
                            };
                            let element = anchor_id.and_then(|id| page.find(id));
                            let mut p = place(
                                n,
                                Part::Comments,
                                element,
                                &format!(
                                    "{kind} {}",
                                    crate::read::render::flat(&clip(author, 256))
                                ),
                            );
                            p.comment = Some(clip(id, 256));
                            p
                        });
                    }
                }
            }
        }
        if scope.pages.is_none() && scope.parts.contains(&Part::Body) {
            for (name, pages, kind, label) in self
                .deck()
                .sections
                .iter()
                .map(|s| (&s.name, &s.pages, "section", "节"))
                .chain(
                    self.deck()
                        .shows
                        .iter()
                        .map(|s| (&s.name, &s.pages, "show", "自定义放映")),
                )
            {
                scope.check()?;
                finder.scan(name, Source::Text, |_| {
                    let mut p = place(pages.first().copied().unwrap_or(0), Part::Body, None, label);
                    if pages.is_empty() {
                        let name = crate::read::render::flat(&clip(name, 256));
                        p.label = format!(
                            "{label}「{name}」（这一{}没有页）",
                            if kind == "section" { "节" } else { "放映" }
                        );
                    }
                    p.source_kind = Some(kind);
                    p
                });
            }
        }
        finder.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn f2_find_result_byte_budget() {
        let mut query = Query::new("North America");
        query.max_hits = 100;
        let text = format!("North{}America", " ".repeat(100_000));
        let mut finder = BoundedFinder::new(&query);
        for _ in 0..100 {
            finder.scan(&text, Source::Text, |_| place(1, Part::Body, None, "文字"));
        }
        assert!(matches!(finder.finish(), Err(Error::TooLarge)));
        query.max_hits = 0;
        let mut count = BoundedFinder::new(&query);
        for _ in 0..3 {
            count.scan(&text, Source::Text, |_| place(1, Part::Body, None, "文字"));
        }
        let found = count.finish().unwrap();
        assert_eq!(found.total, 3);
        assert!(found.truncated && found.hits.is_empty());
    }
}
