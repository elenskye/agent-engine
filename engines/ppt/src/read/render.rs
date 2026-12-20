use super::{Block, Part, Scope};
use crate::{Error, Result, model::*};
use std::fmt::Write;

pub(crate) fn centimeters(emu: f64) -> String {
    format!("{:.1}", emu / 360_000.0)
}

pub(super) fn heading(deck: &Deck) -> String {
    let ratio = deck.size.width as f64 / deck.size.height.max(1) as f64;
    let aspect = if (ratio - 16.0 / 9.0).abs() < 0.01 {
        "16:9".into()
    } else if (ratio - 4.0 / 3.0).abs() < 0.01 {
        "4:3".into()
    } else {
        format!("{ratio:.2}:1")
    };
    format!(
        "〔PowerPoint 演示文稿 · {} 页 · {aspect} · 母版 {} 套{}〕",
        deck.pages.len(),
        deck.masters.len(),
        if deck.strict { " · Strict" } else { "" }
    )
}

pub(super) fn layout(deck: &Deck, page: &Page) -> String {
    let Some(layout) = deck.page_layout(page) else {
        return "版式不明".into();
    };
    if layout.name.is_empty() {
        return layout.reference.clone();
    }
    let duplicate = deck
        .masters
        .iter()
        .flat_map(|m| &m.layouts)
        .filter(|l| l.name == layout.name)
        .take(2)
        .count()
        > 1;
    if duplicate {
        format!("{} {}", flat(&layout.name), layout.reference)
    } else {
        flat(&layout.name)
    }
}

pub(super) fn overview(deck: &Deck, page: &Page) -> String {
    let title = page
        .title()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            let first = page
                .walk()
                .filter_map(|e| e.text.as_ref())
                .map(TextBody::plain)
                .find(|s| !s.trim().is_empty())
                .unwrap_or_default();
            if first.is_empty() {
                "（没有标题）".into()
            } else {
                format!(
                    "（没有标题：{}…）",
                    first.chars().take(24).collect::<String>()
                )
            }
        });
    let mut text = format!(
        "{}. {}〔{}〕",
        page.number,
        flat(&title),
        layout(deck, page)
    );
    for (count, label) in [
        (
            page.walk()
                .filter(|e| matches!(e.kind, Kind::Table(_)))
                .count(),
            "表格",
        ),
        (
            page.walk()
                .filter(|e| matches!(e.kind, Kind::Picture(_)))
                .count(),
            "图片",
        ),
        (
            page.walk()
                .filter(|e| matches!(e.kind, Kind::Chart(_)))
                .count(),
            "图表",
        ),
        (page.comments.len(), "批注"),
    ] {
        if count > 0 {
            let _ = write!(text, " · {label} {count}");
        }
    }
    for (yes, label) in [
        (page.hidden, "隐藏"),
        (page.notes.is_some(), "备注"),
        (page.animated, "动画"),
        (page.transition, "切换"),
    ] {
        if yes {
            let _ = write!(text, " · {label}");
        }
    }
    if page.walk().any(|e| {
        let jump = |l: &Link| matches!(l, Link::Page(_) | Link::Jump(_) | Link::Show(_));
        let body_jump = |body: &TextBody| body.paras.iter().flat_map(|p| &p.spans).any(|s| s.link.as_ref().is_some_and(jump));
        e.link.as_ref().is_some_and(jump) || e.text.as_ref().is_some_and(body_jump)
            || matches!(&e.kind, Kind::Table(t) if t.rows.iter().flat_map(|r| &r.cells).any(|c| body_jump(&c.text)))
    }) {
        text.push_str(" · 页间跳转");
    }
    text.push('\n');
    text
}

pub(super) fn summary(deck: &Deck, overview: bool) -> Vec<Block<'_>> {
    let mut blocks = Vec::new();
    if overview {
        for (name, pages, kind) in deck
            .sections
            .iter()
            .map(|s| (&s.name, &s.pages, "节"))
            .chain(deck.shows.iter().map(|s| (&s.name, &s.pages, "自定义放映")))
        {
            blocks.push(block(
                format!("{kind}：{}（第 {} 页）\n", flat(name), ranges(pages)),
                None,
            ));
        }
        let animated: Vec<_> = deck
            .pages
            .iter()
            .filter(|p| p.animated)
            .map(|p| p.number)
            .collect();
        if !animated.is_empty() {
            blocks.push(block(format!("有动画的页：{}\n", ranges(&animated)), None));
        }
    }
    for warning in &deck.warnings {
        let mut entry = block(format!("警告：{warning}\n"), None);
        entry.warning = Some(warning);
        blocks.push(entry);
    }
    blocks
}

/// 连着的页收成范围，顺序照原样（放映可以倒着、重复）。
fn ranges(pages: &[usize]) -> String {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for &page in pages {
        match out.last_mut() {
            Some((_, end)) if *end + 1 == page => *end = page,
            _ => out.push((page, page)),
        }
    }
    out.iter()
        .map(|(a, b)| {
            if a == b {
                a.to_string()
            } else {
                format!("{a}-{b}")
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// 名字、标题、替代文字压成一行：一行只说一件事，文件里的换行不能冒充新的一行。
pub(crate) fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn block(text: String, element: Option<&Element>) -> Block<'_> {
    Block {
        text,
        element,
        repeat: None,
        frame: false,
        warning: None,
        raw: None,
    }
}

pub(super) fn kind(kind: &Kind) -> &'static str {
    match kind {
        Kind::TextBox => "text_box",
        Kind::Shape { .. } => "shape",
        Kind::Connector { .. } => "connector",
        Kind::Picture(_) => "picture",
        Kind::Table(_) => "table",
        Kind::Chart(_) => "chart",
        Kind::Group(_) => "group",
        Kind::SmartArt(_) => "smart_art",
        Kind::Embedded(_) => "embedded",
        Kind::Audio => "audio",
        Kind::Video => "video",
        Kind::Ink => "ink",
        Kind::Model3d => "model3d",
        Kind::Unknown => "unknown",
    }
}

fn label(kind: &Kind) -> String {
    match kind {
        Kind::TextBox => "文本框".into(),
        Kind::Shape { geometry } => match geometry.value.as_str() {
            "rect" => "矩形".into(),
            "ellipse" => "椭圆".into(),
            other => format!("形状 {other}"),
        },
        Kind::Connector { .. } => "连接线".into(),
        Kind::Picture(_) => "图片".into(),
        Kind::Table(t) => format!("表格 {}×{}", t.rows.len(), t.columns.len()),
        Kind::Chart(c) => format!(
            "图表：{}",
            c.types
                .iter()
                .map(|t| match t.as_str() {
                    "column" => "柱形",
                    "bar" => "条形",
                    "line" => "折线",
                    "pie" => "饼图",
                    "scatter" => "散点",
                    "area" => "面积",
                    "doughnut" => "圆环",
                    "radar" => "雷达",
                    "bubble" => "气泡",
                    "surface" => "曲面",
                    "stock" => "股价",
                    "ofPie" => "复合饼图",
                    "cx:waterfall" => "瀑布",
                    "cx:funnel" => "漏斗",
                    "cx:treemap" => "树状",
                    "cx:sunburst" => "旭日",
                    "cx:boxWhisker" => "箱形",
                    "cx:clusteredColumn" => "直方",
                    "cx:paretoLine" => "排列线",
                    "cx:regionMap" => "地图",
                    x => x,
                })
                .collect::<Vec<_>>()
                .join("、")
        ),
        Kind::Group(_) => "组合".into(),
        Kind::SmartArt(_) => "SmartArt".into(),
        Kind::Embedded(name) => format!("嵌入对象 {}", name.as_deref().unwrap_or("")),
        Kind::Audio => "音频".into(),
        Kind::Video => "视频".into(),
        Kind::Ink => "墨迹".into(),
        Kind::Model3d => "三维模型".into(),
        Kind::Unknown => "未知对象".into(),
    }
}

fn slot_label(kind: SlotKind) -> &'static str {
    match kind {
        SlotKind::Title | SlotKind::CenterTitle => "标题",
        SlotKind::Subtitle => "副标题",
        SlotKind::Body | SlotKind::Object => "正文",
        SlotKind::Chart => "图表",
        SlotKind::Table => "表格",
        SlotKind::Picture => "图片",
        SlotKind::ClipArt => "剪贴画",
        SlotKind::Diagram => "图示",
        SlotKind::Media => "媒体",
        SlotKind::Date => "日期",
        SlotKind::Footer => "页脚",
        SlotKind::Number => "页码",
        SlotKind::Header => "页眉",
        SlotKind::SlideImage => "幻灯片图像",
    }
}

pub(super) fn percent(size: Size, element: &Element) -> Option<[f64; 4]> {
    let frame = element.frame.as_ref()?.value;
    let x = |n: i64| (1000.0 * n as f64 / size.width.max(1) as f64).round() / 10.0;
    let y = |n: i64| (1000.0 * n as f64 / size.height.max(1) as f64).round() / 10.0;
    Some([x(frame.x), y(frame.y), x(frame.width), y(frame.height)])
}

pub(crate) fn link(link: &Link) -> String {
    match link {
        Link::Url(url) => format!("（→ {}）", flat(url)),
        Link::Page(page) => format!("（→ 第 {page} 页）"),
        Link::Jump(jump) | Link::Show(jump) => format!("（→ {}）", flat(jump)),
        Link::Dead => "（链接不可用）".into(),
    }
}

pub(crate) fn field(kind: &str) -> &'static str {
    match kind {
        "slidenum" => "‹页码›",
        k if k.starts_with("datetime") => "‹日期›",
        _ => "‹自动填›",
    }
}

pub(crate) fn paragraph(para: &Para, line_break: &str) -> String {
    let mut text = String::new();
    for span in &para.spans {
        match &span.what {
            SpanKind::Break => text.push_str(line_break),
            SpanKind::Field(kind) => text.push_str(field(kind)),
            _ => text.push_str(
                &span
                    .text
                    .replace("\r\n", line_break)
                    .replace(['\r', '\n'], line_break),
            ),
        }
        if let Some(l) = &span.link {
            text.push_str(&link(l));
        }
    }
    text
}

pub(crate) fn body(text: &TextBody) -> String {
    paragraphs(text, "\n")
}

fn paragraphs(text: &TextBody, line_break: &str) -> String {
    let mut paras: Vec<_> = text
        .paras
        .iter()
        .map(|p| paragraph(p, line_break))
        .collect();
    while paras.last().is_some_and(String::is_empty) {
        paras.pop();
    }
    paras
        .into_iter()
        .zip(&text.paras)
        .map(|(s, p)| {
            format!(
                "{}{}",
                "  ".repeat(p.level.min(8) as usize),
                if s.is_empty() {
                    "（空段）".into()
                } else {
                    s
                }
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn cell_address(row: usize, col: usize) -> String {
    let mut n = col + 1;
    let mut letters = Vec::new();
    while n > 0 {
        n -= 1;
        letters.push((b'A' + (n % 26) as u8) as char);
        n /= 26;
    }
    format!("{}{row}", letters.iter().rev().collect::<String>())
}

fn markdown_row<'a>(values: impl IntoIterator<Item = &'a str>) -> String {
    let mut line = String::from("|");
    for value in values {
        let _ = write!(
            line,
            " {} |",
            value.replace('|', "\\|").replace('\n', "<br>")
        );
    }
    line.push('\n');
    line
}

// 每个区间记录显示字节与原文字节。相同的连续文字合并成一个区间，
// 表格符号、缩进和链接等只占显示字节；替换符号在显示完整后才交回原文。
#[derive(Debug, Clone, Default)]
pub(super) struct RawText {
    text: String,
    ranges: Vec<(usize, usize, bool)>,
    pub(super) over_limit: bool,
}
impl RawText {
    fn at(&self, offset: usize) -> usize {
        let i = self.ranges.partition_point(|&(end, _, _)| end <= offset);
        let (start, raw) = i.checked_sub(1).map_or((0, 0), |i| {
            let (end, raw, _) = self.ranges[i];
            (end, raw)
        });
        if self.ranges.get(i).is_some_and(|r| r.2) {
            raw + offset - start
        } else {
            raw
        }
    }
    pub(super) fn piece(&self, start: usize, end: usize) -> &str {
        &self.text[if start == 0 { 0 } else { self.at(start) }..self.at(end)]
    }
}
#[derive(Default, Clone)]
struct Mapped {
    text: String,
    raw: RawText,
}
const MAX_RAW_RANGES: usize = 1_000_000;
impl Mapped {
    fn push(&mut self, display: &str, raw: &str) {
        if self.raw.over_limit || display.is_empty() && raw.is_empty() {
            return;
        }
        let same = display == raw && !display.is_empty();
        if same && self.raw.ranges.last().is_some_and(|r| r.2) {
            self.raw.ranges.pop();
        } else if self.raw.ranges.len() == MAX_RAW_RANGES {
            self.raw.over_limit = true;
            return;
        }
        self.text.push_str(display);
        self.raw.text.push_str(raw);
        self.raw
            .ranges
            .push((self.text.len(), self.raw.text.len(), same));
    }
    fn literal(&mut self, text: &str) {
        self.push(text, "");
    }
    fn append(&mut self, other: &Self) {
        if self.raw.over_limit
            || other.raw.over_limit
            || self.raw.ranges.len() + other.raw.ranges.len() > MAX_RAW_RANGES
        {
            self.raw.over_limit = true;
            return;
        }
        let (d, r) = (self.text.len(), self.raw.text.len());
        self.text.push_str(&other.text);
        self.raw.text.push_str(&other.raw.text);
        self.raw.ranges.extend(
            other
                .raw
                .ranges
                .iter()
                .map(|&(de, re, same)| (d + de, r + re, same)),
        );
    }
    // 把显示中的一段按原来的区间复制；跨转义符号的原文仍只交回一次。
    fn copy(&self, out: &mut Self, start: usize, end: usize) {
        if start == end {
            return;
        }
        let first = if start == 0 {
            0
        } else {
            self.raw.ranges.partition_point(|r| r.0 <= start)
        };
        for (i, &(stop, raw_stop, same)) in self.raw.ranges.iter().enumerate().skip(first) {
            let (at, raw_at) = i.checked_sub(1).map_or((0, 0), |j| {
                let (d, r, _) = self.raw.ranges[j];
                (d, r)
            });
            if at > end || out.raw.over_limit {
                break;
            }
            if at == stop {
                // 没有展示出来的原文（例如末尾的空段）恰好属于这个边界。
                if stop <= end {
                    out.push("", &self.raw.text[raw_at..raw_stop]);
                }
                continue;
            }
            let (from, to) = (at.max(start), stop.min(end));
            if from >= to {
                break;
            }
            let raw = if same {
                &self.raw.text[raw_at + from - at..raw_at + to - at]
            } else if to == stop {
                &self.raw.text[raw_at..raw_stop]
            } else {
                ""
            };
            out.push(&self.text[from..to], raw);
        }
    }
    fn rewrite(&self, changes: impl IntoIterator<Item = (usize, usize, String)>) -> Self {
        if self.raw.over_limit {
            return self.clone();
        }
        let mut out = Self::default();
        let mut at = 0;
        for (start, end, replacement) in changes {
            self.copy(&mut out, at, start);
            out.push(
                &replacement,
                if start == end {
                    ""
                } else {
                    self.raw.piece(start, end)
                },
            );
            if out.raw.over_limit {
                return out;
            }
            at = end;
        }
        self.copy(&mut out, at, self.text.len());
        if self.text.is_empty() {
            out.push("", &self.raw.text);
        }
        out
    }
    fn replace(self, from: &str, to: &str) -> Self {
        if from == to || !self.text.contains(from) {
            return self;
        }
        self.rewrite(
            self.text
                .match_indices(from)
                .map(|(at, s)| (at, at + s.len(), to.to_owned())),
        )
    }
    fn escaped(&self) -> Self {
        let mut at = 0;
        let changes = self.text.split('\n').filter_map(|line| {
            let start = at;
            at += line.len() + 1;
            disguised(line).then(|| (start, start, "\\".into()))
        });
        self.rewrite(changes)
    }
}

fn raw_block<'a>(mapped: Mapped, element: &'a Element) -> Block<'a> {
    let mapped = if mapped.text.contains("</file-text") {
        mapped.rewrite(
            mapped
                .text
                .match_indices("</file-text")
                .map(|(at, _)| (at + 1, at + 1, "\\".into())),
        )
    } else {
        mapped
    };
    let mut b = block(mapped.text, Some(element));
    b.raw = Some(mapped.raw);
    b
}

fn mapped_body(body: &TextBody, line_break: &str) -> Mapped {
    let mut out = Mapped::default();
    // 与 paragraphs 的显示相同，原文保留被省略的末尾空段。
    let last = body
        .paras
        .iter()
        .rposition(|p| !paragraph(p, line_break).is_empty());
    for (i, p) in body.paras.iter().enumerate() {
        if last.is_none_or(|last| i > last) {
            if i > 0 {
                out.push("", "\n");
            }
            continue;
        }
        if i > 0 {
            out.push("\n", "\n");
        }
        out.literal(&"  ".repeat(p.level.min(8) as usize));
        let start = out.text.len();
        for span in &p.spans {
            match &span.what {
                SpanKind::Break => out.push(line_break, "\u{b}"),
                SpanKind::Field(kind) => out.push(field(kind), &span.text),
                _ if !span.text.contains(['\r', '\n']) => out.push(&span.text, &span.text),
                _ => {
                    let mut value = Mapped::default();
                    value.push(&span.text, &span.text);
                    let value = value.replace("\r\n", line_break).replace("\r", line_break);
                    // 换行符本身是原文；line_break 为换行时无须再替换。
                    let value = if line_break == "\n" {
                        value
                    } else {
                        value.replace("\n", line_break)
                    };
                    out.append(&value);
                }
            }
            if let Some(l) = &span.link {
                out.literal(&link(l));
            }
        }
        if out.text.len() == start {
            out.literal("（空段）");
        }
    }
    out
}

fn mapped_flat(text: &str) -> Mapped {
    let mut out = Mapped::default();
    let mut at = 0;
    for word in text.split_whitespace() {
        let start = at + text[at..].find(word).expect("原文中的词");
        out.push(if at == 0 { "" } else { " " }, &text[at..start]);
        out.push(word, word);
        at = start + word.len();
    }
    out.push("", &text[at..]);
    out
}

fn mapped_row(values: impl IntoIterator<Item = Mapped>) -> Mapped {
    let mut out = Mapped::default();
    out.literal("|");
    let mut values = values.into_iter().peekable();
    while let Some(value) = values.next() {
        out.literal(" ");
        out.append(&value.replace("|", "\\|").replace("\n", "<br>"));
        out.push(" |", if values.peek().is_some() { "\t" } else { "" });
    }
    out.push("\n", "\n");
    out
}

fn table_row(row: &Row) -> String {
    let cells: Vec<_> = row
        .cells
        .iter()
        .map(|c| paragraphs(&c.text, "<br>"))
        .collect();
    markdown_row(cells.iter().map(String::as_str))
}

fn table_header(table: &Table) -> String {
    table.rows.first().map_or_else(String::new, |row| {
        table_row(row) + &markdown_row(std::iter::repeat_n("---", row.cells.len()))
    })
}

fn table_block<'a>(element: &'a Element, table: &Table, row: usize) -> Block<'a> {
    if let Some(r) = table.rows.get(row) {
        let mut mapped = mapped_row(r.cells.iter().map(|c| mapped_body(&c.text, "<br>")));
        if row == 0 {
            mapped.literal(&markdown_row(std::iter::repeat_n("---", r.cells.len())));
        }
        let mut b = raw_block(mapped, element);
        if row > 0 {
            // 表头只在真正续取到这行时生成。
            b.repeat = Some(row + 1);
        }
        return b;
    }
    let mut merged = Vec::new();
    for (i, row) in table.rows.iter().enumerate() {
        for (j, c) in row.cells.iter().enumerate() {
            if !c.covered && (c.row_span > 1 || c.col_span > 1) {
                merged.push(format!(
                    "{}:{}",
                    cell_address(i + 1, j),
                    cell_address(
                        i.saturating_add(c.row_span as usize),
                        j.saturating_add(c.col_span as usize).saturating_sub(1)
                    )
                ));
            }
        }
    }
    block(
        if merged.is_empty() {
            String::new()
        } else {
            format!("合并：{}\n", merged.join("、"))
        },
        Some(element),
    )
}

struct ChartRows<'a> {
    chart: &'a Chart,
    common_x: Option<&'a [Option<String>]>,
    separate_x: Vec<bool>,
    header: String,
    mapped_header: Mapped,
    rows: usize,
}

impl<'a> ChartRows<'a> {
    fn new(chart: &'a Chart) -> Result<Self> {
        let common_x = chart
            .series
            .iter()
            .find(|s| !s.x.is_empty())
            .map(|s| s.x.as_slice());
        let separate_x: Vec<_> = chart
            .series
            .iter()
            .map(|s| common_x.is_some_and(|x| !s.x.is_empty() && s.x != x))
            .collect();
        let mut headers = vec![if common_x.is_some() {
            "x".to_string()
        } else {
            "分类".to_string()
        }];
        let mut mapped_header = Mapped::default();
        mapped_header.literal(&format!("| {} |", headers[0]));
        for (i, (s, separate)) in chart.series.iter().zip(&separate_x).enumerate() {
            if *separate {
                headers.push(format!("{} x", flat(&s.name)));
                mapped_header.literal(&format!(" {} |", flat(&s.name).replace('|', "\\|") + " x"));
            }
            if s.categories.is_some() {
                headers.push(format!("{} 分类", flat(&s.name)));
                mapped_header.literal(&format!(
                    " {} |",
                    flat(&s.name).replace('|', "\\|") + " 分类"
                ));
            }
            headers.push(format!(
                "{}{}",
                flat(&s.name),
                if s.secondary { "（次轴）" } else { "" }
            ));
            mapped_header.literal(" ");
            let mut name = mapped_flat(&s.name);
            name = name.replace("|", "\\|");
            mapped_header.append(&name);
            if s.secondary {
                mapped_header.literal("（次轴）");
            }
            mapped_header.push(" |", if i + 1 < chart.series.len() { "\t" } else { "" });
        }
        let rows = if chart.series.is_empty() {
            0
        } else {
            chart
                .series
                .iter()
                .map(|s| {
                    s.values
                        .len()
                        .max(s.x.len())
                        .max(s.categories.as_ref().map_or(0, Vec::len))
                })
                .max()
                .unwrap_or(0)
                .max(chart.categories.len())
        };
        if rows.saturating_mul(headers.len()) > 2_000_000 {
            return Err(Error::TooLarge);
        }
        let header = markdown_row(headers.iter().map(String::as_str))
            + &markdown_row(std::iter::repeat_n("---", headers.len()));
        mapped_header.push("\n", "\n");
        mapped_header.literal(&markdown_row(std::iter::repeat_n("---", headers.len())));
        Ok(Self {
            chart,
            common_x,
            separate_x,
            header,
            mapped_header,
            rows,
        })
    }
    fn block(&self, element: &'a Element, row: usize) -> Block<'a> {
        let chart = self.chart;
        match row {
            0 => chart.title.as_ref().map_or_else(
                || block(String::new(), Some(element)),
                |title| {
                    let mut mapped = Mapped::default();
                    mapped.literal("图表标题：");
                    mapped.append(&mapped_flat(title));
                    mapped.push("\n", "\n");
                    raw_block(mapped, element)
                },
            ),
            1 => {
                let mut detail = String::new();
                if chart.external || chart.types.iter().any(|t| t.starts_with("cx:")) {
                    detail.push_str("数据是文件里存的缓存，这种图表改不了。\n");
                }
                if let Some(legend) = &chart.legend {
                    let pos = match legend.as_str() {
                        "left" => "左侧",
                        "right" => "右侧",
                        "top" => "上方",
                        "bottom" => "下方",
                        "top_right" => "右上角",
                        _ => "无",
                    };
                    let _ = write!(detail, "图例：{pos}");
                    for axis in &chart.axes {
                        let label = match axis.axis.as_str() {
                            "category" => {
                                if chart.types.iter().any(|t| t == "scatter") {
                                    "横轴"
                                } else {
                                    "分类轴"
                                }
                            }
                            "secondary" => "次坐标轴",
                            _ => "数值轴",
                        };
                        let _ = write!(detail, "；{label}");
                        if let Some(title) = &axis.title {
                            let _ = write!(detail, "「{}」", flat(title));
                        }
                        if let Some(format) = &axis.number_format {
                            let _ = write!(detail, "（格式 {}）", flat(format));
                        }
                    }
                    detail.push('\n');
                }
                if let Some(warning) = &chart.data_warning {
                    let _ = writeln!(detail, "{}", flat(warning));
                }
                block(detail, Some(element))
            }
            2 => {
                if chart.series.is_empty() {
                    block(String::new(), Some(element))
                } else {
                    raw_block(self.mapped_header.clone(), element)
                }
            }
            i if i == self.rows + 3 => block(
                if chart.complete {
                    String::new()
                } else {
                    "图表的缓存没读全（太大、在别的文件里或部件读不了）。\n".into()
                },
                Some(element),
            ),
            i => {
                let i = i - 3;
                let value =
                    |v: &'a [Option<String>]| v.get(i).and_then(Option::as_deref).unwrap_or("");
                let mut cells = vec![if let Some(x) = self.common_x {
                    value(x)
                } else {
                    chart.categories.get(i).map_or("", String::as_str)
                }];
                for (s, separate) in chart.series.iter().zip(&self.separate_x) {
                    if *separate {
                        cells.push(value(&s.x));
                    }
                    if let Some(categories) = &s.categories {
                        cells.push(categories.get(i).map_or("", String::as_str));
                    }
                    cells.push(value(&s.values));
                }
                let mapped = mapped_row(cells.iter().map(|s| {
                    let mut value = Mapped::default();
                    value.push(s, s);
                    value
                }));
                let mut b = raw_block(mapped, element);
                b.repeat = Some(i + 1);
                b
            }
        }
    }
}

pub(super) fn repeat_header(element: &Element) -> Result<String> {
    let header = match &element.kind {
        Kind::Table(t) => table_header(t),
        Kind::Chart(c) => ChartRows::new(c)?.header,
        _ => String::new(),
    };
    Ok(header.chars().take(1000).collect())
}

/// 这一行会被当成引擎自己的行，前面要加 `\`。
fn disguised(line: &str) -> bool {
    let trimmed = line.trim_start();
    [
        "#",
        "[",
        "|",
        "\\",
        "备注：",
        "批注：",
        "合并：",
        "图表标题：",
        "图例：",
        "图表缓存与工作簿核对有问题：",
    ]
    .iter()
    .any(|prefix| trimmed.starts_with(prefix))
}

/// 照读出来的样子抄回来的一行，去掉读的时候加的 `\`。
pub(crate) fn unescape_line(line: &str) -> &str {
    line.strip_prefix('\\')
        .filter(|rest| disguised(rest))
        .unwrap_or(line)
}

fn escaped_lines(text: &str) -> String {
    text.split('\n')
        .map(|line| {
            if disguised(line) {
                format!("\\{line}")
            } else {
                line.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn element_head<'a>(deck: &Deck, element: &'a Element, body: &str, single: bool) -> Block<'a> {
    let indent = "  ".repeat(element.id.0.len().saturating_sub(1).min(32));
    let mut description = flat(&label(&element.kind));
    if matches!(&element.kind, Kind::Chart(c) if c.three_d) {
        description.push_str("（3D）");
    }
    if let Some(slot) = &element.slot {
        let _ = write!(description, "，{} #{}", slot_label(slot.kind), slot.idx);
        // 和元素同名就不再写一遍。
        if let Some(name) = slot.layout_name.as_ref().filter(|n| **n != element.name) {
            let _ = write!(description, "，{}", flat(name));
        }
    } else if let Some([x, y, w, h]) = percent(deck.size, element) {
        let _ = write!(description, "，位置 {x},{y} {w}×{h}%");
    }
    if element.hidden {
        description.push_str("，隐藏");
    }
    let own = flat(&element.name);
    let safe_body = escaped_lines(body);
    let (name, tail) = if single && own != body {
        (safe_body.as_str(), format!("，名称 {own}"))
    } else {
        (own.as_str(), String::new())
    };
    let mut line = format!("{indent}[{}] {name}（{description}{tail}）", element.id);
    if let Some(l) = &element.link {
        line.push_str(&link(l));
    }
    if let Some(alt) = &element.alt {
        let _ = write!(line, " 替代文字：{}", flat(alt));
    }
    line.push('\n');
    let mut head = block(line, Some(element));
    head.frame = !single;
    if single && let Some(body) = &element.text {
        let mut mapped = Mapped::default();
        let prefix = format!("{indent}[{}] ", element.id);
        mapped.literal(&prefix);
        let content = mapped_body(body, "\n");
        mapped.append(&if own == content.text {
            content
        } else {
            content.escaped()
        });
        mapped.literal(&head.text[prefix.len() + name.len()..]);
        head = raw_block(mapped, element);
    }
    head
}

pub(super) enum Item<'a> {
    Heading,
    Element(&'a Element),
    Footer(&'a Element, bool),
    Notes(&'a Notes),
    CommentHeading,
    Comment(&'a Comment),
    Reply(&'a Reply),
}

pub(super) fn items<'a>(page: &'a Page, scope: &Scope) -> Vec<Item<'a>> {
    let mut items = vec![Item::Heading];
    if scope.parts.contains(&Part::Body) {
        let mut footers = Vec::new();
        for element in page.walk() {
            if element.slot.as_ref().is_some_and(|s| {
                matches!(s.kind, SlotKind::Date | SlotKind::Number | SlotKind::Footer)
            }) {
                footers.push(element);
            } else {
                items.push(Item::Element(element));
            }
        }
        for (i, e) in footers.iter().enumerate() {
            items.push(Item::Footer(e, i + 1 == footers.len()));
        }
    }
    if scope.parts.contains(&Part::Notes)
        && let Some(notes) = &page.notes
    {
        items.push(Item::Notes(notes));
    }
    if scope.parts.contains(&Part::Comments) && !page.comments.is_empty() {
        items.push(Item::CommentHeading);
        for c in &page.comments {
            items.push(Item::Comment(c));
            items.extend(c.replies.iter().map(Item::Reply));
        }
    }
    items
}

pub(super) fn blocks<'a>(
    deck: &Deck,
    page: &'a Page,
    item: Item<'a>,
    start: usize,
) -> Result<Box<dyn Iterator<Item = (usize, Block<'a>)> + 'a>> {
    if let Item::Element(element) = item {
        let mut first = Vec::new();
        if start < 2 {
            let body = element.text.as_ref().map(body).unwrap_or_default();
            let single = element.slot.is_none()
                && element.id.0.len() > 1
                && !body.is_empty()
                && !body.contains('\n');
            if start == 0 {
                first.push((0, element_head(deck, element, &body, single)));
            }
            let mut mapped = Mapped::default();
            if !single && !body.is_empty() {
                if let Some(text) = &element.text {
                    let body = mapped_body(text, "\n");
                    let indent = "  ".repeat(element.id.0.len().saturating_sub(1).min(32));
                    let mut at = 0;
                    let changes = body.text.lines().map(|line| {
                        let start = at;
                        at += line.len() + 1;
                        (start, start, indent.clone())
                    });
                    mapped = body.rewrite(changes).escaped();
                    // lines() 不保留末尾换行，接着加一个换行。
                    if !mapped.text.ends_with('\n') {
                        mapped.literal("\n");
                    }
                }
            } else if body.is_empty()
                && element.slot.is_some()
                && matches!(element.kind, Kind::TextBox | Kind::Shape { .. })
            {
                let raw = element
                    .text
                    .as_ref()
                    .map(TextBody::plain)
                    .unwrap_or_default();
                mapped.push("（空）\n", &raw);
            }
            first.push((1, raw_block(mapped, element)));
        }
        let start = start.max(2) - 2;
        let tail: Box<dyn Iterator<Item = (usize, Block<'a>)>> = match &element.kind {
            Kind::Table(t) => {
                Box::new((start..=t.rows.len()).map(move |i| (i + 2, table_block(element, t, i))))
            }
            Kind::Chart(c) => {
                let rows = ChartRows::new(c)?;
                let count = if c.series.is_empty() { 0 } else { rows.rows };
                Box::new((start..count + 4).map(move |i| (i + 2, rows.block(element, i))))
            }
            Kind::SmartArt(nodes) => {
                Box::new(nodes.iter().enumerate().skip(start).map(move |(i, node)| {
                    (i + 2, {
                        let mut mapped = Mapped::default();
                        mapped.push(node, node);
                        let mut mapped = mapped.escaped();
                        mapped.push("\n", "\n");
                        raw_block(mapped, element)
                    })
                }))
            }
            Kind::Picture(p) if p.external && start == 0 => Box::new(std::iter::once((
                2,
                block("外链图片，无法附上。\n".into(), Some(element)),
            ))),
            _ => Box::new(std::iter::empty()),
        };
        return Ok(Box::new(first.into_iter().chain(tail)));
    }
    if start != 0 {
        return Ok(Box::new(std::iter::empty()));
    }
    let entry = match item {
        Item::Heading => {
            let mut b = block(
                format!(
                    "## 第 {} 页 {}〔{}〕{}\n",
                    page.number,
                    flat(&page.title().unwrap_or_default()),
                    layout(deck, page),
                    if page.hidden { " 隐藏" } else { "" }
                ),
                None,
            );
            b.frame = true;
            b
        }
        Item::Footer(element, last) => {
            let slot = element.slot.as_ref().expect("页脚占位符");
            let text = element
                .text
                .as_ref()
                .map(body)
                .unwrap_or_default()
                .replace('\n', " ⏎ ");
            let mut label = format!("{} #{}", slot_label(slot.kind), slot.idx);
            if let Some(name) = &slot.layout_name {
                let _ = write!(label, "，{}", flat(name));
            }
            if element.hidden {
                label.push_str("，隐藏");
            }
            let jump = element.link.as_ref().map(link).unwrap_or_default();
            let mut mapped = Mapped::default();
            mapped.literal(&format!(
                "[{}] {}（{label}）{jump}：",
                element.id,
                flat(&element.name)
            ));
            if let Some(body) = &element.text {
                if text.is_empty() {
                    mapped.push("（空）", &body.plain());
                } else {
                    mapped.append(&mapped_body(body, "\n").replace("\n", " ⏎ "));
                }
            } else {
                mapped.literal("（空）");
            }
            mapped.literal(if last { "\n" } else { " · " });
            raw_block(mapped, element)
        }
        Item::Notes(notes) => block(
            format!("备注：{}\n", escaped_lines(&body(&notes.text))),
            None,
        ),
        Item::CommentHeading => block("批注：\n".into(), None),
        Item::Comment(c) => {
            let anchor = match &c.anchor {
                Anchor::Element(id) => format!("，[{id}]"),
                Anchor::Text {
                    id,
                    cell,
                    quote,
                    len,
                    ..
                } => {
                    let cell = cell.as_ref().map_or(String::new(), |c| format!(" {c}"));
                    if *len == 0 {
                        format!("，[{id}]{cell}")
                    } else {
                        format!("，[{id}]{cell}「{}」", flat(quote))
                    }
                }
                Anchor::Point { x, y } => format!("，坐标 {x},{y}"),
                Anchor::Lost(id) => format!("，[{id}] 里的字（已改过，对不上原来那几个字）"),
                Anchor::Gone => "，元素已不在".into(),
                Anchor::Page => String::new(),
            };
            block(
                format!(
                    "- {} {}{anchor}：{}{}\n",
                    flat(&c.author),
                    flat(c.time.as_deref().unwrap_or("")).replace('T', " "),
                    escaped_lines(&c.text),
                    if c.resolved == Some(true) {
                        "（已解决）"
                    } else {
                        ""
                    }
                ),
                None,
            )
        }
        Item::Reply(r) => block(
            format!(
                "  - {} {}：{}\n",
                flat(&r.author),
                flat(r.time.as_deref().unwrap_or("")).replace('T', " "),
                escaped_lines(&r.text)
            ),
            None,
        ),
        Item::Element(_) => unreachable!(),
    };
    Ok(Box::new(std::iter::once((0, entry))))
}

#[cfg(test)]
mod f2_tests {
    use super::*;
    #[test]
    fn f2_mapping_preserves_hidden_and_escaped_characters() {
        let mut mapped = Mapped::default();
        mapped.literal("| ");
        mapped.push("甲😀", "甲😀");
        mapped.push("|", "|");
        mapped.push("BC", "BC");
        mapped.push("", "\n\n");
        let mapped = mapped.replace("|", "\\|");
        assert_eq!(mapped.text, "\\| 甲😀\\|BC");
        let split = "\\| 甲😀\\".len();
        assert_eq!(mapped.raw.piece(0, split), "甲😀");
        assert_eq!(mapped.raw.piece(split, split + 1), "|");
        assert_eq!(mapped.raw.piece(split + 1, mapped.text.len()), "BC\n\n");
        let flat = mapped_flat("  ABCDEF  ").replace("D", "DD");
        assert_eq!(flat.raw.piece(0, 3), "  ABC");
        assert_eq!(flat.raw.piece(3, 4), "");
        assert_eq!(flat.raw.piece(4, flat.text.len()), "DEF  ");
    }
}
