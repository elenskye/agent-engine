//! 一张表上的格式：格子换样式号、建带样式的空格子、行和列的样式、列宽、行高、冻结窗格。
//! 只重写动过的行和格子的开始标签（格子里的值、公式照原字节），`<cols>`、`<sheetViews>` 整段重写。
use super::styles::StyleSheet;
use super::{Fail, Overlay, check};
use crate::Cancel;
use crate::addr::{Area, MAX_COL, cell_name, col_name, parse_cell};
use crate::format::MAX_CELLS;
use crate::xml::attr;
use crate::xml::tree::{Kid, Node, raw_attrs};
use quick_xml::Reader;
use quick_xml::events::Event;
use std::collections::BTreeMap;

fn bad() -> Fail {
    Fail::Reject("里有读不懂的 XML，不能设格式".into())
}

struct CellRec {
    col: u32,
    /// 原来的位置：(开始, 开始标签的结尾, 结束)；新建的没有。
    span: Option<(usize, usize, usize)>,
    self_closing: bool,
    has_r: bool,
    /// 除 r、s 外的属性。
    attrs: Vec<(String, String)>,
    s: u32,
    changed: bool,
}

#[derive(Default)]
struct RowRec {
    span: Option<(usize, usize)>,
    /// 行里的内容（开始标签之后、结束标签之前）。
    inner: Option<(usize, usize)>,
    has_r: bool,
    /// 除 r、spans 外的属性。
    attrs: Vec<(String, String)>,
    cells: Option<Vec<CellRec>>,
    changed: bool,
    grew: bool,
}

impl RowRec {
    fn get(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    fn set(&mut self, key: &str, value: String) {
        match self.attrs.iter_mut().find(|(k, _)| k == key) {
            Some((_, v)) => *v = value,
            None => self.attrs.push((key.into(), value)),
        }
        self.changed = true;
    }

    fn unset(&mut self, key: &str) {
        let before = self.attrs.len();
        self.attrs.retain(|(k, _)| k != key);
        if self.attrs.len() != before {
            self.changed = true;
        }
    }

    fn hidden(&self) -> bool {
        matches!(self.get("hidden"), Some("1" | "true"))
    }

    /// 行样式（`customFormat` 打开时才算）。
    fn style(&self) -> Option<u32> {
        matches!(self.get("customFormat"), Some("1" | "true"))
            .then(|| self.get("s").and_then(|v| v.parse().ok()).unwrap_or(0))
    }
}

#[derive(Clone)]
struct ColRec {
    min: u32,
    max: u32,
    /// 除 min、max 外的属性。
    attrs: Vec<(String, String)>,
    /// 没动过时原来的 XML 位置。
    raw: Option<(usize, usize)>,
}

impl ColRec {
    fn get(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    fn set(&mut self, key: &str, value: String) {
        match self.attrs.iter_mut().find(|(k, _)| k == key) {
            Some((_, v)) => *v = value,
            None => self.attrs.push((key.into(), value)),
        }
        self.raw = None;
    }
}

pub(super) struct SheetDoc {
    xml: String,
    pfx: String,
    rows: BTreeMap<u32, RowRec>,
    /// `<sheetData>` 整个元素的位置。
    data: (usize, usize),
    cols: Vec<ColRec>,
    cols_span: Option<(usize, usize)>,
    cols_changed: bool,
    /// 没有 `<cols>` 时插在这里（`<sheetData>` 前面）。
    cols_at: usize,
    views_span: Option<(usize, usize)>,
    views: Option<Node>,
    /// 没有 `<sheetViews>` 时插在这里。
    views_at: usize,
    dimension: Option<(usize, usize)>,
    default_width: f64,
    /// 新建的格子占到的范围。
    grown: Option<Area>,
    rows_added: bool,
    pub(super) merged: Vec<Area>,
    pub(super) protected: bool,
}

impl SheetDoc {
    pub(super) fn parse(xml: String) -> Result<SheetDoc, Fail> {
        let mut doc = SheetDoc {
            xml: String::new(),
            pfx: String::new(),
            rows: BTreeMap::new(),
            data: (0, 0),
            cols: vec![],
            cols_span: None,
            cols_changed: false,
            cols_at: 0,
            views_span: None,
            views: None,
            views_at: 0,
            dimension: None,
            default_width: 9.140625,
            grown: None,
            rows_added: false,
            merged: vec![],
            protected: false,
        };
        let mut r = Reader::from_str(&xml);
        let mut depth = 0usize;
        let mut format_pr: Option<usize> = None;
        // 表头部分（<sheetData> 之前）
        loop {
            let at = r.buffer_position() as usize;
            let ev = r.read_event().map_err(|_| bad())?;
            let empty = matches!(ev, Event::Empty(_));
            match ev {
                Event::Start(e) if depth == 0 => {
                    let full = e.name().as_ref().to_string();
                    doc.pfx = full[..full.len() - e.local_name().as_ref().len()].to_string();
                    depth = 1;
                }
                Event::Start(e) | Event::Empty(e) if depth == 1 => {
                    let name = e.local_name().as_ref().to_string();
                    let mut end = r.buffer_position() as usize;
                    let mut inner = (end, end);
                    if !empty && name != "sheetData" {
                        let close = e.to_end().into_owned();
                        let span = r.read_to_end(close.name()).map_err(|_| bad())?;
                        inner = (span.start as usize, span.end as usize);
                        end = r.buffer_position() as usize;
                    }
                    match name.as_str() {
                        "dimension" => doc.dimension = Some((at, end)),
                        "sheetViews" => {
                            doc.views_span = Some((at, end));
                            doc.views = Some(Node::parse(&xml[at..end]).ok_or_else(bad)?);
                        }
                        "sheetFormatPr" => {
                            format_pr = Some(at);
                            doc.default_width =
                                match attr(&e, "defaultColWidth").and_then(|v| v.parse().ok()) {
                                    Some(w) => w,
                                    None => default_width(
                                        attr(&e, "baseColWidth")
                                            .and_then(|v| v.parse::<u32>().ok())
                                            .unwrap_or(8),
                                    ),
                                };
                        }
                        "cols" => {
                            doc.cols_span = Some((at, end));
                            doc.cols = cols_of(&xml, inner)?;
                        }
                        "sheetData" => {
                            doc.cols_at = at;
                            doc.views_at = format_pr.or(doc.cols_span.map(|c| c.0)).unwrap_or(at);
                            if empty {
                                doc.data = (at, end);
                            } else {
                                doc.rows = rows_of(&mut r)?;
                                doc.data = (at, r.buffer_position() as usize);
                            }
                            break;
                        }
                        _ => {}
                    }
                }
                Event::Eof => return Err(bad()),
                _ => {}
            }
        }
        // 表尾：合并格、保护
        loop {
            match r.read_event().map_err(|_| bad())? {
                Event::Start(e) | Event::Empty(e) => match e.local_name().as_ref() {
                    "mergeCell" => doc
                        .merged
                        .extend(attr(&e, "ref").and_then(|v| Area::parse(&v))),
                    "sheetProtection" => {
                        doc.protected = matches!(attr(&e, "sheet").as_deref(), Some("1" | "true"))
                    }
                    _ => {}
                },
                Event::Eof => break,
                _ => {}
            }
        }
        doc.xml = xml;
        Ok(doc)
    }

    /// 这一行（没有就建一行）。
    fn row(&mut self, r: u32) -> &mut RowRec {
        let added = &mut self.rows_added;
        self.rows.entry(r).or_insert_with(|| {
            *added = true;
            RowRec {
                has_r: true,
                cells: Some(vec![]),
                changed: true,
                ..RowRec::default()
            }
        })
    }

    fn col_style(&self, col: u32) -> u32 {
        self.cols
            .iter()
            .find(|c| c.min <= col && col <= c.max)
            .and_then(|c| c.get("style"))
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
    }

    /// 读出这一行的格子（用到才读）。
    fn cells(xml: &str, row: &mut RowRec) -> Result<(), Fail> {
        if row.cells.is_some() {
            return Ok(());
        }
        let mut out: Vec<CellRec> = vec![];
        if let Some((start, end)) = row.inner {
            let inner = &xml[start..end];
            let mut r = Reader::from_str(inner);
            loop {
                let at = r.buffer_position() as usize;
                let ev = r.read_event().map_err(|_| bad())?;
                let (e, self_closing) = match &ev {
                    Event::Start(e) if e.local_name().as_ref() == "c" => (e.clone(), false),
                    Event::Empty(e) if e.local_name().as_ref() == "c" => (e.clone(), true),
                    Event::Eof => break,
                    _ => continue,
                };
                let tag_end = r.buffer_position() as usize;
                if !self_closing {
                    let close = e.to_end().into_owned();
                    r.read_to_end(close.name()).map_err(|_| bad())?;
                }
                let end = r.buffer_position() as usize;
                let last = out.last().map_or(0, |c| c.col);
                // 整列设格式时每格都走这里：属性只扫一遍（`r`、`s` 和 `attr` 一样按本地名取第一个，别的和
                // `raw_attrs` 一样按全名留下）。
                let (mut at_r, mut at_s) = (None, None);
                let mut attrs = vec![];
                for a in e.attributes().with_checks(false).flatten() {
                    let full = a.key.as_ref();
                    let slot = match a.key.local_name().as_ref() {
                        "r" => &mut at_r,
                        "s" => &mut at_s,
                        _ => &mut None,
                    };
                    if slot.is_none() {
                        *slot = Some(crate::xml::attr_value(&a.value));
                    }
                    if full != "r" && full != "s" {
                        attrs.push((full.to_string(), a.value.replace('"', "&quot;")));
                    }
                }
                let (col, has_r) = match at_r.flatten() {
                    Some(a) => (parse_cell(&a).ok_or_else(bad)?.0, true),
                    None => (last + 1, false),
                };
                if col <= last || col > MAX_COL {
                    return Err(bad());
                }
                out.push(CellRec {
                    col,
                    span: Some((start + at, start + tag_end, start + end)),
                    self_closing,
                    has_r,
                    attrs,
                    s: at_s.flatten().and_then(|v| v.parse().ok()).unwrap_or(0),
                    changed: false,
                });
            }
        }
        row.cells = Some(out);
        Ok(())
    }

    fn grow(&mut self, col: u32, row: u32) {
        let g = self.grown.get_or_insert(Area {
            first_col: col,
            first_row: row,
            last_col: col,
            last_row: row,
        });
        g.first_col = g.first_col.min(col);
        g.last_col = g.last_col.max(col);
        g.first_row = g.first_row.min(row);
        g.last_row = g.last_row.max(row);
    }

    /// 有界范围：已有的格子叠加样式，没有的建空格子（样式从行、列、默认的样式叠加）。
    pub(super) fn style_area(
        &mut self,
        st: &mut StyleSheet,
        op: usize,
        o: &Overlay,
        a: Area,
        cancel: Option<&Cancel>,
    ) -> Result<(), Fail> {
        for r in a.first_row..=a.last_row {
            check(cancel)?;
            let col_styles: Vec<u32> = (a.first_col..=a.last_col)
                .map(|c| self.col_style(c))
                .collect();
            let xml = std::mem::take(&mut self.xml);
            let row = self.row(r);
            let parsed = Self::cells(&xml, row);
            self.xml = xml;
            parsed?;
            let row = self.rows.get_mut(&r).expect("刚建");
            let row_style = row.style();
            let cells = row.cells.as_mut().expect("已读");
            let mut grew = vec![];
            for (k, c) in (a.first_col..=a.last_col).enumerate() {
                let sides = o.sides(Some(&a), c, r);
                match cells.binary_search_by_key(&c, |x| x.col) {
                    Ok(i) => {
                        let s = st.restyle(cells[i].s, op, o, sides);
                        if s != cells[i].s {
                            cells[i].s = s;
                            cells[i].changed = true;
                            row.changed = true;
                        }
                    }
                    Err(i) => {
                        let base = row_style.unwrap_or(col_styles[k]);
                        cells.insert(i, new_cell(c, st.restyle(base, op, o, sides)));
                        row.changed = true;
                        row.grew = true;
                        grew.push(c);
                    }
                }
            }
            for c in grew {
                self.grow(c, r);
            }
        }
        Ok(())
    }

    /// 整列：列的样式、这几列里已有的格子，以及设了行样式的行在这几列的空位（不然行样式盖住列样式）。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn style_cols(
        &mut self,
        st: &mut StyleSheet,
        op: usize,
        o: &Overlay,
        a: u32,
        b: u32,
        created: &mut u64,
        cancel: Option<&Cancel>,
    ) -> Result<(), Fail> {
        let sides = o.sides(None, 0, 0);
        for i in self.split_cols(a, b) {
            let old = self.cols[i]
                .get("style")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let s = st.restyle(old, op, o, sides);
            self.cols[i].set("style", s.to_string());
        }
        self.cols_changed = true;
        let numbers: Vec<u32> = self.rows.keys().copied().collect();
        for r in numbers {
            check(cancel)?;
            let xml = std::mem::take(&mut self.xml);
            let row = self.rows.get_mut(&r).expect("有这一行");
            let parsed = Self::cells(&xml, row);
            self.xml = xml;
            parsed?;
            let row_style = row.style();
            let cells = row.cells.as_mut().expect("已读");
            for cell in cells.iter_mut().filter(|x| (a..=b).contains(&x.col)) {
                let s = st.restyle(cell.s, op, o, sides);
                if s != cell.s {
                    cell.s = s;
                    cell.changed = true;
                    row.changed = true;
                }
            }
            if let Some(base) = row_style {
                let s = st.restyle(base, op, o, sides);
                let mut grew = vec![];
                for c in a..=b {
                    if let Err(i) = cells.binary_search_by_key(&c, |x| x.col) {
                        *created += 1;
                        if *created > MAX_CELLS {
                            return Err(Fail::Reject(format!(
                                "设了行样式的行太多，整列 {}:{} 要建超过 {MAX_CELLS} 格；请缩小范围",
                                col_name(a),
                                col_name(b)
                            )));
                        }
                        cells.insert(i, new_cell(c, s));
                        row.changed = true;
                        row.grew = true;
                        grew.push(c);
                    }
                }
                for c in grew {
                    self.grow(c, r);
                }
            }
        }
        Ok(())
    }

    /// 整行：行样式（叠加在原来的行样式上，没有就叠加在默认样式上）和这一行里已有的格子。原来没有行样式的行，
    /// 在设了列样式的列上建格子（以列样式为底叠加）：不然行样式盖住列样式，先整列后整行就不是按先后叠加了（照 Excel）。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn style_rows(
        &mut self,
        st: &mut StyleSheet,
        op: usize,
        o: &Overlay,
        a: u32,
        b: u32,
        created: &mut u64,
        cancel: Option<&Cancel>,
    ) -> Result<(), Fail> {
        let sides = o.sides(None, 0, 0);
        let styled: Vec<(u32, u32, u32)> = self
            .cols
            .iter()
            .filter_map(|c| {
                let s = c.get("style").and_then(|v| v.parse().ok()).unwrap_or(0);
                (s != 0).then_some((c.min, c.max, s))
            })
            .collect();
        for r in a..=b {
            check(cancel)?;
            let xml = std::mem::take(&mut self.xml);
            let row = self.row(r);
            let parsed = Self::cells(&xml, row);
            self.xml = xml;
            parsed?;
            let row = self.rows.get_mut(&r).expect("刚建");
            let had_style = row.style().is_some();
            let s = st.restyle(row.style().unwrap_or(0), op, o, sides);
            row.set("s", s.to_string());
            row.set("customFormat", "1".into());
            let cells = row.cells.as_mut().expect("已读");
            for cell in cells.iter_mut() {
                let s = st.restyle(cell.s, op, o, sides);
                if s != cell.s {
                    cell.s = s;
                    cell.changed = true;
                }
            }
            if had_style {
                continue;
            }
            let mut grew = vec![];
            for &(min, max, col_style) in &styled {
                let s = st.restyle(col_style, op, o, sides);
                for c in min..=max {
                    if let Err(i) = cells.binary_search_by_key(&c, |x| x.col) {
                        *created += 1;
                        if *created > MAX_CELLS {
                            return Err(Fail::Reject(format!(
                                "设了列样式的列太多，整行 {a}:{b} 要建超过 {MAX_CELLS} 格；请缩小范围"
                            )));
                        }
                        cells.insert(i, new_cell(c, s));
                        grew.push(c);
                    }
                }
            }
            if !grew.is_empty() {
                row.grew = true;
            }
            for c in grew {
                self.grow(c, r);
            }
        }
        Ok(())
    }

    /// 把 `<cols>` 在 a、b 两头切开，空的地方补上；交回落在 a..=b 里的几段。
    fn split_cols(&mut self, a: u32, b: u32) -> Vec<usize> {
        let mut out: Vec<ColRec> = vec![];
        for c in std::mem::take(&mut self.cols) {
            if c.max < a || c.min > b {
                out.push(c);
                continue;
            }
            let mut piece = |min: u32, max: u32| {
                let mut p = c.clone();
                if (min, max) != (c.min, c.max) {
                    p.raw = None;
                }
                p.min = min;
                p.max = max;
                out.push(p);
            };
            if c.min < a {
                piece(c.min, a - 1);
            }
            piece(c.min.max(a), c.max.min(b));
            if c.max > b {
                piece(b + 1, c.max);
            }
        }
        // 补空：a..=b 里没被盖到的列
        let mut gaps = vec![];
        let mut next = a;
        let mut covered: Vec<(u32, u32)> = out
            .iter()
            .filter(|c| c.min >= a && c.max <= b)
            .map(|c| (c.min, c.max))
            .collect();
        covered.sort_unstable();
        for (min, max) in covered {
            if min > next {
                gaps.push((next, min - 1));
            }
            next = next.max(max + 1);
        }
        if next <= b {
            gaps.push((next, b));
        }
        for (min, max) in gaps {
            out.push(ColRec {
                min,
                max,
                attrs: vec![("width".into(), number(self.default_width))],
                raw: None,
            });
        }
        out.sort_by_key(|c| c.min);
        self.cols = out;
        self.cols
            .iter()
            .enumerate()
            .filter(|(_, c)| c.min >= a && c.max <= b)
            .map(|(i, _)| i)
            .collect()
    }

    pub(super) fn set_width(&mut self, a: u32, b: u32, width: f64) {
        for i in self.split_cols(a, b) {
            self.cols[i].set("width", number(width));
            self.cols[i].set("customWidth", "1".into());
        }
        self.cols_changed = true;
    }

    pub(super) fn set_height(&mut self, a: u32, b: u32, height: f64) {
        for r in a..=b {
            let row = self.row(r);
            row.set("ht", number(height));
            row.set("customHeight", "1".into());
        }
    }

    /// 根元素的前缀（新写的元素用同一个）。
    pub(super) fn prefix(&self) -> &str {
        &self.pfx
    }

    /// 隐藏的行（`hidden="1"`）。
    pub(super) fn hidden_rows(&self) -> std::collections::BTreeSet<u32> {
        self.rows
            .iter()
            .filter(|(_, r)| r.hidden())
            .map(|(&n, _)| n)
            .collect()
    }

    /// 藏起或显示一行（筛选用）：藏起时没有这一行就建一行空的；显示时去掉 `hidden`。
    pub(super) fn set_hidden(&mut self, r: u32, hidden: bool) {
        if hidden {
            let row = self.row(r);
            if !row.hidden() {
                row.unset("hidden");
                row.set("hidden", "1".into());
            }
        } else if let Some(row) = self.rows.get_mut(&r)
            && row.hidden()
        {
            row.unset("hidden");
        }
    }

    /// 冻结在 `pos` 的左上，`None` 取消。原来有拆分窗格时交回 true。
    pub(super) fn freeze(&mut self, pos: Option<(u32, u32)>) -> bool {
        let p = self.pfx.clone();
        let mut views = match self.views.take() {
            Some(v) => v,
            None if pos.is_none() => return false,
            None => Node::parse(&format!(
                r#"<{p}sheetViews><{p}sheetView workbookViewId="0"/></{p}sheetViews>"#
            ))
            .expect("自己写的 XML"),
        };
        let mut split = false;
        for kid in views.kids.iter_mut() {
            let Kid::El(view) = kid else { continue };
            if view.local() != "sheetView" {
                continue;
            }
            if let Some(pane) = view.kid("pane") {
                split |= !matches!(pane.get("state"), Some("frozen" | "frozenSplit"));
            }
            view.kids.retain(|k| match k {
                Kid::El(n) => {
                    n.local() != "pane"
                        && !(n.local() == "selection"
                            && (pos.is_some() || n.get("pane").is_some_and(|v| v != "topLeft")))
                }
                Kid::Raw(_) => true,
            });
            let Some((c, r)) = pos else { continue };
            view.unset("topLeftCell");
            let (x, y) = (c - 1, r - 1);
            let active = match (x > 0, y > 0) {
                (true, true) => "bottomRight",
                (false, true) => "bottomLeft",
                _ => "topRight",
            };
            let mut pane = view.child("pane");
            if x > 0 {
                pane.set("xSplit", &x.to_string());
            }
            if y > 0 {
                pane.set("ySplit", &y.to_string());
            }
            pane.set("topLeftCell", &cell_name(c, r));
            pane.set("activePane", active);
            pane.set("state", "frozen");
            let mut front = vec![Kid::El(pane)];
            let mut selection = |name: &str, at: String| {
                let mut s = view.child("selection");
                s.set("pane", name);
                s.set("activeCell", &at);
                s.set("sqref", &at);
                front.push(Kid::El(s));
            };
            if x > 0 && y > 0 {
                selection("topRight", cell_name(c, 1));
                selection("bottomLeft", cell_name(1, r));
            }
            selection(active, cell_name(c, r));
            front.append(&mut view.kids);
            view.kids = front;
        }
        self.views = Some(views);
        split
    }

    pub(super) fn xml(&mut self) -> String {
        let p = self.pfx.clone();
        let xml = &self.xml;
        // (开始, 结束, 先后, 新内容)
        let mut edits: Vec<(usize, usize, u8, String)> = vec![];
        if let Some(g) = self.grown
            && let Some((start, end)) = self.dimension
            && let Some(old) = Node::parse(&xml[start..end])
        {
            let mut node = old.clone();
            let mut area = old.get("ref").and_then(Area::parse).unwrap_or(g);
            area.first_col = area.first_col.min(g.first_col);
            area.first_row = area.first_row.min(g.first_row);
            area.last_col = area.last_col.max(g.last_col);
            area.last_row = area.last_row.max(g.last_row);
            node.set("ref", &area.to_string());
            edits.push((start, end, 0, node.xml()));
        }
        if let Some(views) = &self.views {
            let text = views.xml();
            match self.views_span {
                Some((s, e)) => {
                    if xml[s..e] != text {
                        edits.push((s, e, 1, text))
                    }
                }
                None => edits.push((self.views_at, self.views_at, 1, text)),
            }
        }
        if self.cols_changed {
            let mut text = format!("<{p}cols>");
            for c in &self.cols {
                match c.raw {
                    Some((s, e)) => text.push_str(&xml[s..e]),
                    None => {
                        text.push_str(&format!("<{p}col min=\"{}\" max=\"{}\"", c.min, c.max));
                        for (k, v) in &c.attrs {
                            text.push_str(&format!(" {k}=\"{v}\""));
                        }
                        text.push_str("/>");
                    }
                }
            }
            text.push_str(&format!("</{p}cols>"));
            match self.cols_span {
                Some((s, e)) => edits.push((s, e, 2, text)),
                None => edits.push((self.cols_at, self.cols_at, 2, text)),
            }
        }
        if self.rows.values().any(|r| r.changed) {
            let mut text = format!("<{p}sheetData>");
            for (&n, row) in &self.rows {
                let rebuild = row.changed || row.span.is_none() || (self.rows_added && !row.has_r);
                if !rebuild {
                    let (s, e) = row.span.expect("原有的行");
                    text.push_str(&xml[s..e]);
                    continue;
                }
                text.push_str(&format!("<{p}row r=\"{n}\""));
                for (k, v) in &row.attrs {
                    text.push_str(&format!(" {k}=\"{v}\""));
                }
                let body = match &row.cells {
                    Some(cells) => {
                        let mut body = String::new();
                        for c in cells {
                            body.push_str(&cell_xml(xml, &p, n, c, row.grew));
                        }
                        body
                    }
                    None => row
                        .inner
                        .map_or(String::new(), |(s, e)| xml[s..e].to_string()),
                };
                if body.is_empty() {
                    text.push_str("/>");
                } else {
                    text.push_str(&format!(">{body}</{p}row>"));
                }
            }
            text.push_str(&format!("</{p}sheetData>"));
            edits.push((self.data.0, self.data.1, 3, text));
        }
        edits.sort_by_key(|e| (e.0, e.2));
        let mut out = String::with_capacity(xml.len() + 4096);
        let mut at = 0;
        for (start, end, _, text) in edits {
            out.push_str(&xml[at..start]);
            out.push_str(&text);
            at = end;
        }
        out.push_str(&xml[at..]);
        out
    }
}

fn new_cell(col: u32, s: u32) -> CellRec {
    CellRec {
        col,
        span: None,
        self_closing: true,
        has_r: true,
        attrs: vec![],
        s,
        changed: true,
    }
}

/// 一格的 XML：没动的照原字节；动过的只重写开始标签（地址、样式号、别的属性），里面的值和公式照原字节。
fn cell_xml(xml: &str, p: &str, row: u32, c: &CellRec, grew: bool) -> String {
    if let Some((s, _, e)) = c.span
        && !c.changed
        && (c.has_r || !grew)
    {
        return xml[s..e].to_string();
    }
    let mut out = format!("<{p}c r=\"{}\"", cell_name(c.col, row));
    if c.s != 0 {
        out.push_str(&format!(" s=\"{}\"", c.s));
    }
    for (k, v) in &c.attrs {
        out.push_str(&format!(" {k}=\"{v}\""));
    }
    match c.span {
        Some((_, tag_end, end)) if !c.self_closing => {
            out.push('>');
            out.push_str(&xml[tag_end..end]);
        }
        _ => out.push_str("/>"),
    }
    out
}

/// 没写 `defaultColWidth` 时 Excel 的默认列宽（字符数）：`baseColWidth` 个数字宽（按 Calibri 11，一个数字 7 像素），
/// 加两边留白 4 像素和格线 1 像素（ECMA-376 §18.3.1.81），向上取到 8 像素的整倍数（Microsoft KB 214123），
/// 再按 §18.3.1.13 换回字符数、截到 1/256。缺省的 8 得 64 像素、9.140625。
fn default_width(base: u32) -> f64 {
    let px = ((base as f64 * 7.0 + 5.0) / 8.0).ceil() * 8.0;
    (px / 7.0 * 256.0).trunc() / 256.0
}

/// 写进属性的数：整数不带 `.0`。
fn number(x: f64) -> String {
    let s = format!("{x}");
    s.strip_suffix(".0").map_or(s.clone(), String::from)
}

fn cols_of(xml: &str, (start, end): (usize, usize)) -> Result<Vec<ColRec>, Fail> {
    let inner = &xml[start..end];
    let mut r = Reader::from_str(inner);
    let mut out: Vec<ColRec> = vec![];
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event().map_err(|_| bad())? {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "col" => {
                let num = |k: &str| attr(&e, k).and_then(|v| v.parse::<u32>().ok());
                let (Some(min), Some(max)) = (num("min"), num("max")) else {
                    return Err(bad());
                };
                if min == 0 || max < min || max > MAX_COL {
                    return Err(bad());
                }
                out.push(ColRec {
                    min,
                    max,
                    attrs: raw_attrs(&e)
                        .into_iter()
                        .filter(|(k, _)| k != "min" && k != "max")
                        .collect(),
                    raw: Some((start + at, start + r.buffer_position() as usize)),
                });
            }
            Event::Eof => break,
            _ => {}
        }
    }
    out.sort_by_key(|c| c.min);
    if out.windows(2).any(|w| w[1].min <= w[0].max) {
        return Err(Fail::Reject("的列设置有重叠，不能设格式".into()));
    }
    Ok(out)
}

fn rows_of(r: &mut Reader<&[u8]>) -> Result<BTreeMap<u32, RowRec>, Fail> {
    let mut rows = BTreeMap::new();
    let mut last = 0u32;
    loop {
        let at = r.buffer_position() as usize;
        let ev = r.read_event().map_err(|_| bad())?;
        let (e, empty) = match &ev {
            Event::Start(e) if e.local_name().as_ref() == "row" => (e.clone(), false),
            Event::Empty(e) if e.local_name().as_ref() == "row" => (e.clone(), true),
            Event::End(e) if e.local_name().as_ref() == "sheetData" => return Ok(rows),
            Event::Eof => return Err(bad()),
            _ => continue,
        };
        let (n, has_r) = match attr(&e, "r") {
            Some(v) => (v.parse::<u32>().map_err(|_| bad())?, true),
            None => (last + 1, false),
        };
        if n <= last || n > crate::addr::MAX_ROW {
            return Err(bad());
        }
        last = n;
        let inner = if empty {
            None
        } else {
            let close = e.to_end().into_owned();
            let span = r.read_to_end(close.name()).map_err(|_| bad())?;
            Some((span.start as usize, span.end as usize))
        };
        rows.insert(
            n,
            RowRec {
                span: Some((at, r.buffer_position() as usize)),
                inner,
                has_r,
                attrs: raw_attrs(&e)
                    .into_iter()
                    .filter(|(k, _)| k != "r" && k != "spans")
                    .collect(),
                cells: if empty { Some(vec![]) } else { None },
                changed: false,
                grew: false,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn default_widths_from_base_width() {
        assert_eq!(super::default_width(8), 9.140625);
        assert_eq!(super::default_width(10), 11.42578125);
        assert_eq!(super::default_width(1), 2.28515625);
    }
}
