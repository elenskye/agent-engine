//! 保留原始 XML 的工作表模型（行、格、公式）和它的解析：没改的格子留原 XML。
use super::*;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum FKind {
    Normal,
    Shared,
    Array,
    Table,
}

#[derive(Debug, Clone)]
pub(super) struct Formula {
    pub(super) kind: FKind,
    /// 公式文字。共享公式的子格省略它。
    pub(super) text: String,
    pub(super) si: Option<u32>,
    pub(super) reference: Option<String>,
    /// 其它属性保留原样。
    pub(super) attrs: String,
}

#[derive(Debug, Clone)]
pub(super) struct Cell {
    pub(super) col: u32,
    pub(super) s: Option<u32>,
    pub(super) t: Option<String>,
    pub(super) other: String,
    pub(super) f: Option<Formula>,
    /// 原始的 `<v>` 与 `<is>`。
    pub(super) v: Option<String>,
    pub(super) is_raw: Option<String>,
    pub(super) rest: String,
    /// 未改动时保留整格 XML。
    pub(super) raw: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Row {
    pub(super) r: u32,
    /// 除行号和 spans 外的原始属性。
    pub(super) attrs: String,
    pub(super) cells: Vec<Cell>,
}

#[derive(Debug, Clone)]
pub(super) struct Sheet {
    pub(super) name: String,
    pub(super) part: String,
    pub(super) protected: bool,
    /// 原工作表元素的命名空间前缀。
    pub(super) pfx: String,
    pub(super) head: String,
    pub(super) rows: Vec<Row>,
    pub(super) tail: String,
    pub(super) merged: Vec<(u32, u32, u32, u32)>,
    /// 禁止增删行的原因。
    pub(super) fixed: Vec<&'static str>,
    /// 列样式的起止列和编号。
    pub(super) cols: Vec<(u32, u32, u32)>,
    /// `extLst` 里的公式（新版的条件格式、数据验证），增删别的表时看它们点没点到。
    pub(super) ext_formulas: Vec<String>,
    /// 表上 `legacyDrawing` 的关系编号（备注的 VML，也可能是表单控件的）。
    pub(super) legacy: Option<String>,
    /// 备注的部件和它们所在的格子（`legacy.rs`）。
    pub(super) notes: Vec<(u32, u32)>,
    pub(super) note_parts: NoteParts,
    pub(super) changed: bool,
    /// 大表只改几格时没解析的行（`cut.rs`）；整张都在 `rows` 里的是 `None`。
    pub(super) cut: Option<Cut>,
}

pub(super) fn parse_sheet(
    name: String,
    part_name: String,
    xml: &str,
    rels: Option<&str>,
    cancel: Option<&Cancel>,
) -> Result<Sheet, String> {
    let mut r = Reader::from_str(xml);
    let mut rows: Vec<Row> = vec![];
    let mut cols = vec![];
    let (head_end, pfx, self_closed) = loop {
        match r.read_event() {
            Ok(Event::Start(e)) if e.local_name().as_ref() == "sheetData" => {
                break (
                    r.buffer_position() as usize,
                    e.name().as_ref().trim_end_matches("sheetData").to_string(),
                    false,
                );
            }
            Ok(Event::Empty(e)) if e.local_name().as_ref() == "sheetData" => {
                break (
                    r.buffer_position() as usize,
                    e.name().as_ref().trim_end_matches("sheetData").to_string(),
                    true,
                );
            }
            Ok(Event::Empty(e)) if e.local_name().as_ref() == "col" => {
                let num = |k: &str| attr(&e, k).and_then(|v| v.parse::<u32>().ok());
                if let (Some(a), Some(b), Some(s)) = (num("min"), num("max"), num("style")) {
                    cols.push((a, b, s));
                }
            }
            Ok(Event::Eof) => return Err(bad()),
            Err(_) => return Err(bad()),
            _ => {}
        }
    };
    let mut tail_start = head_end;
    if !self_closed {
        loop {
            let at = r.buffer_position() as usize;
            match r.read_event().map_err(|_| bad())? {
                Event::Start(e) if e.local_name().as_ref() == "row" => {
                    check_cancel(cancel)?;
                    let row = row_of(&e, rows.last().map_or(0, |x: &Row| x.r))?;
                    rows.push(row);
                    let n = rows.len() - 1;
                    read_cells(&mut r, xml, &mut rows[n])?;
                }
                Event::Empty(e) if e.local_name().as_ref() == "row" => {
                    check_cancel(cancel)?;
                    let row = row_of(&e, rows.last().map_or(0, |x: &Row| x.r))?;
                    rows.push(row);
                }
                Event::End(e) if e.local_name().as_ref() == "sheetData" => {
                    tail_start = at;
                    break;
                }
                Event::Eof => return Err(bad()),
                _ => {}
            }
        }
    }
    let close = format!("</{pfx}sheetData>");
    let (head, tail) = if self_closed {
        let before = xml[..head_end].trim_end_matches("/>").trim_end();
        (format!("{before}>"), format!("{close}{}", &xml[head_end..]))
    } else {
        (xml[..head_end].to_string(), xml[tail_start..].to_string())
    };
    let mut merged = vec![];
    let mut protected = false;
    let mut fixed = vec![];
    let mut t = tail_reader(&tail);
    let mut closed = false;
    let (mut in_ext, mut ext_formulas) = (false, vec![]);
    let mut legacy = None;
    loop {
        match t.read_event() {
            Ok(Event::Start(e)) if in_ext && e.local_name().as_ref() == "f" => {
                let end = e.to_end().into_owned();
                let span = t.read_to_end(end.name()).map_err(|_| bad())?;
                ext_formulas.push(unescape_raw(&tail[span.start as usize..span.end as usize]));
            }
            Ok(Event::End(e)) if e.local_name().as_ref() == "extLst" => in_ext = false,
            Ok(Event::Empty(e) | Event::Start(e)) => match e.local_name().as_ref() {
                "mergeCell" => merged.extend(
                    attr(&e, "ref")
                        .and_then(|v| Area::parse(&v))
                        .map(|a| a.bounds()),
                ),
                "sheetProtection" => {
                    protected = matches!(attr(&e, "sheet").as_deref(), Some("1" | "true"))
                }
                // 旧式备注跟着增删行列走（`legacy.rs`）；VML 里有表单控件时在那里挡。
                "legacyDrawing" => legacy = attr(&e, "id"),
                // 表格对象跟着增删行列走（`tables.rs`），不挡。
                "extLst" => {
                    in_ext = true;
                    fixed.push("扩展的条件格式")
                }
                _ => {}
            },
            Ok(Event::End(end)) if end.local_name().as_ref() == "worksheet" => closed = true,
            Ok(Event::Eof) => break,
            Err(_) => return Err(bad()),
            _ => {}
        }
    }
    if !closed {
        return Err(bad());
    }
    if rels.is_some_and(|x| x.contains("relationships/threadedComment")) {
        fixed.push("新式批注");
    }
    Ok(Sheet {
        name,
        part: part_name,
        protected,
        pfx,
        head,
        rows,
        tail,
        merged,
        fixed,
        cols,
        ext_formulas,
        legacy,
        notes: vec![],
        note_parts: NoteParts::default(),
        changed: false,
        cut: None,
    })
}

pub(super) fn row_of(e: &BytesStart, last: u32) -> Result<Row, String> {
    let r = match attr(e, "r") {
        Some(r) => r.parse::<u32>().map_err(|_| bad())?,
        None => last + 1,
    };
    if r <= last || r > MAX_ROW {
        return Err(bad());
    }
    Ok(Row {
        r,
        attrs: raw_attrs(e, &["r", "spans"]),
        cells: vec![],
    })
}

pub(super) fn read_cells(r: &mut Reader<&[u8]>, xml: &str, row: &mut Row) -> Result<(), String> {
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event().map_err(|_| bad())? {
            Event::Start(e) if e.local_name().as_ref() == "c" => {
                let mut c = cell_of(&e, row)?;
                read_children(r, xml, &mut c)?;
                c.raw = Some(xml[at..r.buffer_position() as usize].to_string());
                row.cells.push(c);
            }
            Event::Empty(e) if e.local_name().as_ref() == "c" => {
                let mut c = cell_of(&e, row)?;
                c.raw = Some(xml[at..r.buffer_position() as usize].to_string());
                row.cells.push(c);
            }
            Event::End(e) if e.local_name().as_ref() == "row" => return Ok(()),
            Event::Eof => return Err(bad()),
            _ => {}
        }
    }
}

pub(super) fn cell_of(e: &BytesStart, row: &Row) -> Result<Cell, String> {
    // 大表每格都走这里：属性只扫一遍（和 `attr` 一样按本地名取第一个，和 `raw_attrs` 一样按全名留下别的）。
    let (mut r, mut s, mut t) = (None, None, None);
    let mut other = String::new();
    for a in e.attributes().flatten() {
        let full = a.key.as_ref();
        let slot = match a.key.local_name().as_ref() {
            "r" => &mut r,
            "s" => &mut s,
            "t" => &mut t,
            _ => &mut None,
        };
        if slot.is_none() {
            *slot = Some(crate::xml::attr_value(&a.value));
        }
        if !matches!(full, "r" | "s" | "t") {
            other.push(' ');
            other.push_str(full);
            other.push_str("=\"");
            other.push_str(&a.value.replace('"', "&quot;"));
            other.push('"');
        }
    }
    // 认不出的转义和 `attr` 一样当没写。
    let (r, s, t) = (r.flatten(), s.flatten(), t.flatten());
    let last = row.cells.last().map_or(0, |c| c.col);
    let col = match r {
        Some(address) => {
            let (col, number) = parse_addr(&address).ok_or_else(bad)?;
            if number != row.r {
                return Err(bad());
            }
            col
        }
        None => last + 1,
    };
    if col <= last || col > MAX_COL {
        return Err(bad());
    }
    Ok(Cell {
        col,
        s: s.and_then(|v| v.parse().ok()),
        t,
        other,
        f: None,
        v: None,
        is_raw: None,
        rest: String::new(),
        raw: None,
    })
}

pub(super) fn read_children(r: &mut Reader<&[u8]>, xml: &str, c: &mut Cell) -> Result<(), String> {
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event().map_err(|_| bad())? {
            Event::Start(e) => {
                let end = e.to_end().into_owned();
                let name = match e.local_name().as_ref() {
                    "f" => "f",
                    "v" => "v",
                    "is" => "is",
                    _ => "",
                };
                let f = (name == "f").then(|| formula_of(&e));
                let span = r.read_to_end(end.name()).map_err(|_| bad())?;
                let inner = &xml[span.start as usize..span.end as usize];
                match name {
                    "f" => {
                        c.f = f.map(|mut x| {
                            x.text = unescape_raw(inner);
                            x
                        })
                    }
                    "v" => c.v = Some(inner.to_string()),
                    "is" => c.is_raw = Some(inner.to_string()),
                    _ => c.rest.push_str(&xml[at..r.buffer_position() as usize]),
                }
            }
            Event::Empty(e) => match e.local_name().as_ref() {
                "f" => c.f = Some(formula_of(&e)),
                "v" => c.v = Some(String::new()),
                _ => c.rest.push_str(&xml[at..r.buffer_position() as usize]),
            },
            Event::End(e) if e.local_name().as_ref() == "c" => return Ok(()),
            Event::Eof => return Err(bad()),
            _ => {}
        }
    }
}

impl Formula {
    /// 模拟运算表（`t="dataTable"`）的输入格：(`r1`/`r2`, 列, 行)。Excel 记成同一张表上的格子；输入格被删过
    /// （`del1`/`del2`）的不算。
    pub(super) fn inputs(&self) -> Vec<(&'static str, u32, u32)> {
        if self.kind != FKind::Table {
            return vec![];
        }
        [("r1", "del1"), ("r2", "del2")]
            .into_iter()
            .filter(|(_, del)| !matches!(attr_in(&self.attrs, del), Some("1" | "true")))
            .filter_map(|(key, _)| {
                let at = attr_in(&self.attrs, key)?.replace('$', "");
                let (c, r) = parse_addr(&at)?;
                Some((key, c, r))
            })
            .collect()
    }

    /// 换掉输入格 `key`（`r1`/`r2`）的地址。
    pub(super) fn set_input(&mut self, key: &str, col: u32, row: u32) {
        let mut attrs = without_keys(&self.attrs, &[key]);
        attrs.push_str(&format!(" {key}=\"{}\"", cell_name(col, row)));
        self.attrs = attrs;
    }
}

/// `raw_attrs` 写出的属性串（` a="1" b="2"`）里属性 `key` 的值。
fn attr_in<'a>(attrs: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!(" {key}=\"");
    let at = attrs.find(&pat)? + pat.len();
    let end = attrs[at..].find('"')?;
    Some(&attrs[at..at + end])
}

pub(super) fn formula_of(e: &BytesStart) -> Formula {
    let kind = match attr(e, "t").as_deref() {
        Some("shared") => FKind::Shared,
        Some("array") => FKind::Array,
        Some("dataTable") => FKind::Table,
        _ => FKind::Normal,
    };
    Formula {
        kind,
        text: String::new(),
        si: attr(e, "si").and_then(|v| v.parse().ok()),
        reference: attr(e, "ref"),
        attrs: raw_attrs(e, &["t", "si", "ref"]),
    }
}
