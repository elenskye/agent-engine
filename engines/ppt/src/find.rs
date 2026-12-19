//! 以元素、表格行、图表标签、备注、批注为单元查找。
use crate::{
    Document, Error, Result,
    model::*,
    read::{
        Part,
        render::{cell_address, field, flat},
    },
};
use engine_core::find::{Finder, Found, Query, Source};
use serde::Serialize;

pub use crate::read::Scope;

#[derive(Debug, Clone, Serialize)]
pub struct Place {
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
        Some(e) => format!("第 {page} 页 [{}] {} {suffix}", e.id, flat(&e.name)),
        None => format!("第 {page} 页 {suffix}"),
    };
    Place {
        page,
        part,
        id: element.map(|e| e.id.clone()),
        name: element.map(|e| e.name.clone()),
        slot: element
            .and_then(|e| e.slot.as_ref())
            .map(crate::read::SlotInfo::from),
        para: None,
        cell: None,
        chart: None,
        node: None,
        comment: None,
        source_kind: None,
        label,
    }
}

fn scan_link(finder: &mut Finder<Place>, link: &Link, mut location: Place) {
    let text = match link {
        Link::Url(s) | Link::Show(s) | Link::Jump(s) => s,
        _ => return,
    };
    location.source_kind = Some("link");
    location.label.push_str(" 链接");
    finder.scan(text, Source::Text, |_| location.clone());
}

fn body_links(finder: &mut Finder<Place>, body: &TextBody, location: &Place) {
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
        let mut finder = Finder::new(query);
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
                                &format!("{kind} {}", flat(author)),
                            );
                            p.comment = Some(id.clone());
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
                if let Some(&page) = pages.first() {
                    finder.scan(name, Source::Text, |_| {
                        let mut p = place(page, Part::Body, None, label);
                        p.source_kind = Some(kind);
                        p
                    });
                }
            }
        }
        Ok(finder.finish())
    }
}
