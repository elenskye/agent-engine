//! Excel 2003 的 XML 表格（SpreadsheetML，`<Workbook xmlns="urn:schemas-microsoft-com:office:spreadsheet">`）。
//!
//! 国内不少网站下载的「.xls」其实是它。只读（站主 2026-11-28 定，`docs/decisions.md`「读」）：值、`ss:Type` 认的
//! 日期 / 数字 / 文字 / 布尔 / 错误、样式里的百分比和日期格式、R1C1 写的公式（换成 `A1` 写法）、合并、隐藏的行列和表、
//! 保护。整份读进内存（这种文件不会很大）。

use crate::addr::{Area, col_name};
use crate::book::{Row, Sheet, SheetKind, Visibility};
use crate::cancel::Cancel;
use crate::error::{Error, Result};
use crate::value::{Cell, NumKind, OFFSET_1904, Value, code_kind, iso_serial};
use crate::xml::attr;
use quick_xml::Reader;
use quick_xml::events::Event;
use std::collections::HashMap;

const PART: &str = "Excel 2003 XML 表格";

/// 读好的每张表。
pub(crate) fn read(bytes: &[u8], cancel: Option<&Cancel>) -> Result<(Vec<Sheet>, bool)> {
    // XML 开头声明的编码（gb2312 这类）由 engine-core 认
    let text = engine_core::encoding::decode(bytes, None)
        .map_err(|_| Error::Damaged { part: PART })?
        .text;
    let bad = |_| Error::Damaged { part: PART };
    let mut r = Reader::from_str(&text);
    let mut styles: HashMap<String, NumKind> = HashMap::new();
    let mut style_id: Option<String> = None;
    let mut date1904 = false;
    let mut sheets: Vec<Sheet> = vec![];
    // 当前的表、行、格子
    let mut row_no = 0u32;
    let mut col_no = 0u32;
    let mut row_hidden = false;
    let mut cells: Vec<Cell> = vec![];
    let mut col_index = 0u32;
    // 正在读的格子：(列, 样式, 公式)
    let mut cell: Option<(u32, Option<String>, Option<String>)> = None;
    let mut cell_value = Value::Empty;
    let mut in_options = false;
    let mut option: Option<String> = None;
    loop {
        match r.read_event().map_err(bad)? {
            Event::Start(e) => {
                let name = e.local_name();
                match name.as_ref() {
                    "Style" => style_id = attr(&e, "ID"),
                    "Worksheet" => {
                        if let Some(c) = cancel {
                            c.check()?;
                        }
                        sheets.push(new_sheet(&e));
                        row_no = 0;
                        col_index = 0;
                    }
                    "Row" => {
                        (row_no, row_hidden) = row_of(&e, row_no);
                        col_no = 0;
                        cells.clear();
                    }
                    "Cell" => {
                        let (col, style, formula) = cell_of(&e, col_no, row_no);
                        merge(&e, col, row_no, sheets.last_mut());
                        col_no = col + span(&e, "MergeAcross");
                        cell = Some((col, style, formula));
                        cell_value = Value::Empty;
                    }
                    "Data" if cell.is_some() => {
                        let ty = attr(&e, "Type").unwrap_or_default();
                        let end = e.to_end().into_owned();
                        let raw = r.read_text(end.name()).map_err(bad)?;
                        let style = cell.as_ref().and_then(|c| c.1.as_deref());
                        let kind = style
                            .and_then(|s| styles.get(s))
                            .copied()
                            .unwrap_or(NumKind::Plain);
                        cell_value = data(&ty, &inner_text(&raw), kind, date1904);
                    }
                    "Table" => {}
                    "WorksheetOptions" => in_options = true,
                    n if in_options => option = Some(n.to_string()),
                    _ => {}
                }
            }
            Event::Empty(e) => {
                let name = e.local_name();
                match name.as_ref() {
                    "NumberFormat" => {
                        if let (Some(id), Some(f)) = (&style_id, attr(&e, "Format")) {
                            styles.insert(id.clone(), format_kind(&f));
                        }
                    }
                    "Date1904" => date1904 = true,
                    "Worksheet" => sheets.push(new_sheet(&e)),
                    "Column" => {
                        let idx = attr(&e, "Index")
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(col_index + 1);
                        let last = idx + span(&e, "Span");
                        if matches!(attr(&e, "Hidden").as_deref(), Some("1" | "true"))
                            && let Some(s) = sheets.last_mut()
                        {
                            s.hidden_cols.push((idx, last));
                        }
                        col_index = last;
                    }
                    "Row" => {
                        row_no = row_of(&e, row_no).0;
                    }
                    "Cell" => {
                        let (col, _, formula) = cell_of(&e, col_no, row_no);
                        merge(&e, col, row_no, sheets.last_mut());
                        col_no = col + span(&e, "MergeAcross");
                        if let Some(f) = formula {
                            cells.push(Cell {
                                col,
                                value: Value::Empty,
                                formula: Some(f),
                                stale: true,
                            });
                        }
                    }
                    n if in_options => set_option(sheets.last_mut(), n, ""),
                    _ => {}
                }
            }
            Event::Text(t) if option.is_some() => {
                let v = t.trim().to_string();
                set_option(sheets.last_mut(), option.as_deref().unwrap_or(""), &v);
            }
            Event::End(e) => {
                let name = e.local_name();
                match name.as_ref() {
                    "Style" => style_id = None,
                    "Cell" => {
                        if let Some((col, _, formula)) = cell.take() {
                            let c = Cell {
                                col,
                                stale: formula.is_some() && cell_value.is_empty(),
                                value: std::mem::replace(&mut cell_value, Value::Empty),
                                formula,
                            };
                            if !c.is_blank() {
                                cells.push(c);
                            }
                        }
                    }
                    "Row" => {
                        if !cells.is_empty()
                            && let Some(s) = sheets.last_mut()
                        {
                            let mut cs = std::mem::take(&mut cells);
                            cs.sort_by_key(|c| c.col);
                            cs.dedup_by_key(|c| c.col);
                            s.rows.push(Row {
                                row: row_no,
                                hidden: row_hidden,
                                cells: cs,
                            });
                        }
                        row_hidden = false;
                    }
                    "WorksheetOptions" => in_options = false,
                    n if option.as_deref() == Some(n) => option = None,
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if sheets.is_empty() {
        return Err(Error::Damaged { part: PART });
    }
    Ok((sheets, date1904))
}

fn new_sheet(e: &quick_xml::events::BytesStart) -> Sheet {
    Sheet {
        name: attr(e, "Name").unwrap_or_else(|| "Sheet1".into()),
        kind: SheetKind::Worksheet,
        visibility: Visibility::Visible,
        protected: matches!(attr(e, "Protected").as_deref(), Some("1" | "true")),
        rows: vec![],
        merged: vec![],
        arrays: vec![],
        hidden_cols: vec![],
        fixed: vec![],
    }
}

/// `WorksheetOptions` 里的：`<Visible>SheetHidden</Visible>`、`<ProtectContents>True</ProtectContents>`。
fn set_option(sheet: Option<&mut Sheet>, name: &str, value: &str) {
    let Some(s) = sheet else { return };
    match (name, value) {
        ("Visible", "SheetHidden") => s.visibility = Visibility::Hidden,
        ("Visible", "SheetVeryHidden") => s.visibility = Visibility::VeryHidden,
        ("ProtectContents", "" | "True" | "1") => s.protected = true,
        _ => {}
    }
}

fn span(e: &quick_xml::events::BytesStart, key: &str) -> u32 {
    attr(e, key).and_then(|v| v.parse().ok()).unwrap_or(0)
}

fn row_of(e: &quick_xml::events::BytesStart, last: u32) -> (u32, bool) {
    (
        attr(e, "Index")
            .and_then(|v| v.parse().ok())
            .unwrap_or(last + 1),
        matches!(attr(e, "Hidden").as_deref(), Some("1" | "true")),
    )
}

/// (列, 样式, 公式的 A1 写法)。
fn cell_of(
    e: &quick_xml::events::BytesStart,
    last: u32,
    row: u32,
) -> (u32, Option<String>, Option<String>) {
    let col = attr(e, "Index")
        .and_then(|v| v.parse().ok())
        .unwrap_or(last + 1);
    (
        col,
        attr(e, "StyleID"),
        attr(e, "Formula").map(|f| a1(f.trim_start_matches('='), col, row)),
    )
}

/// `ss:MergeAcross`、`ss:MergeDown` → 合并的范围。
fn merge(e: &quick_xml::events::BytesStart, col: u32, row: u32, sheet: Option<&mut Sheet>) {
    let (across, down) = (span(e, "MergeAcross"), span(e, "MergeDown"));
    if (across > 0 || down > 0)
        && let Some(s) = sheet
    {
        s.merged.push(Area {
            first_col: col,
            first_row: row,
            last_col: col + across,
            last_row: row + down,
        });
    }
}

/// `<Data>` 里的字：去掉 HTML 的富文本标签，反转义，`\r\n` 统一成 `\n`。
fn inner_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for c in raw.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    let out = out.replace("\r\n", "\n").replace('\r', "\n");
    quick_xml::escape::unescape(&out).map_or(out.clone(), |c| c.into_owned())
}

/// `ss:Type` + 样式 → 值。
fn data(ty: &str, text: &str, kind: NumKind, date1904: bool) -> Value {
    match ty {
        "String" if text.is_empty() => Value::Empty,
        "String" => Value::Text(text.to_string()),
        "Boolean" => Value::Bool(matches!(text.trim(), "1" | "true" | "TRUE")),
        "Error" => Value::Error(text.trim().to_string()),
        "DateTime" => match iso_serial(text) {
            Some(serial) => Value::Date {
                serial,
                time_only: matches!(kind, NumKind::Date { time_only: true }) || serial < 1.0,
            },
            None => Value::Text(text.to_string()),
        },
        "Number" => match text.trim().parse::<f64>() {
            Ok(x) => match kind {
                NumKind::Percent => Value::Percent(x),
                NumKind::Date { time_only } => Value::Date {
                    serial: if date1904 { x + OFFSET_1904 } else { x },
                    time_only,
                },
                NumKind::Plain => Value::Number(x),
            },
            Err(_) => Value::Text(text.to_string()),
        },
        _ if text.is_empty() => Value::Empty,
        _ => Value::Text(text.to_string()),
    }
}

/// `NumberFormat ss:Format` → 类别：有名字的格式（Short Date、Percent…）和自定义的格式码。
fn format_kind(f: &str) -> NumKind {
    match f {
        "General" | "General Number" | "Fixed" | "Standard" | "Currency" | "Euro Currency"
        | "Scientific" | "Yes/No" | "True/False" | "On/Off" | "@" => NumKind::Plain,
        "Percent" => NumKind::Percent,
        "General Date" | "Short Date" | "Medium Date" | "Long Date" => {
            NumKind::Date { time_only: false }
        }
        "Long Time" | "Medium Time" | "Short Time" => NumKind::Date { time_only: true },
        code => code_kind(code),
    }
}

// ---------- R1C1 → A1 ----------

#[derive(Debug, Clone, Copy, PartialEq)]
enum Part {
    /// 绝对（`R2`）或相对（`R[-1]`、`R`）。
    Abs(u32),
    Rel(i64),
}

impl Part {
    fn at(self, here: u32) -> u32 {
        match self {
            Part::Abs(n) => n,
            Part::Rel(d) => (here as i64 + d).max(1) as u32,
        }
    }

    fn abs(self) -> &'static str {
        if matches!(self, Part::Abs(_)) {
            "$"
        } else {
            ""
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Ref {
    Cell(Part, Part),
    Row(Part),
    Col(Part),
}

fn word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | '$')
}

/// 从 `i` 起读 `R…`、`C…`、`R…C…`：交回 (读到哪, 引用)。后面紧跟字母、数字、`(` 的不算（`ROUND(`、`COUNT`）。
fn parse_ref(s: &[char], i: usize) -> Option<(usize, Ref)> {
    let part = |j: usize| -> (usize, Part) {
        if s.get(j) == Some(&'[') {
            let mut k = j + 1;
            let mut num = String::new();
            while k < s.len() && s[k] != ']' {
                num.push(s[k]);
                k += 1;
            }
            match num.parse::<i64>() {
                Ok(d) if s.get(k) == Some(&']') => (k + 1, Part::Rel(d)),
                _ => (j, Part::Rel(0)),
            }
        } else {
            let mut k = j;
            while k < s.len() && s[k].is_ascii_digit() {
                k += 1;
            }
            match s[j..k].iter().collect::<String>().parse::<u32>() {
                Ok(n) if n > 0 => (k, Part::Abs(n)),
                _ => (j, Part::Rel(0)),
            }
        }
    };
    let mut j = i;
    let mut row = None;
    let mut col = None;
    if s.get(j) == Some(&'R') {
        let (k, p) = part(j + 1);
        row = Some(p);
        j = k;
    }
    if s.get(j) == Some(&'C') {
        let (k, p) = part(j + 1);
        col = Some(p);
        j = k;
    }
    if s.get(j).is_some_and(|c| word(*c) || *c == '(' || *c == '[') {
        return None;
    }
    match (row, col) {
        (Some(r), Some(c)) => Some((j, Ref::Cell(r, c))),
        (Some(r), None) => Some((j, Ref::Row(r))),
        (None, Some(c)) => Some((j, Ref::Col(c))),
        (None, None) => None,
    }
}

/// R1C1 的公式 → A1 的写法（格子在 `col` 列、`row` 行）。
pub(crate) fn a1(f: &str, col: u32, row: u32) -> String {
    let s: Vec<char> = f.chars().collect();
    let mut out = String::with_capacity(f.len());
    let mut i = 0;
    let mut quoted = false;
    let here_row = row;
    while i < s.len() {
        let c = s[i];
        if c == '"' {
            quoted = !quoted;
            out.push(c);
            i += 1;
            continue;
        }
        if quoted || !(c == 'R' || c == 'C') || (i > 0 && word(s[i - 1])) {
            out.push(c);
            i += 1;
            continue;
        }
        let Some((j, r)) = parse_ref(&s, i) else {
            out.push(c);
            i += 1;
            continue;
        };
        // 整行、整列的范围：R1:R3 → $1:$3，C[1]:C[2] → B:C
        if let (Ref::Row(_) | Ref::Col(_), Some(':')) = (r, s.get(j))
            && let Some((k, r2)) = parse_ref(&s, j + 1)
        {
            match (r, r2) {
                (Ref::Row(a), Ref::Row(b)) => {
                    out.push_str(&format!(
                        "{}{}:{}{}",
                        a.abs(),
                        row_text(a, here_row),
                        b.abs(),
                        row_text(b, here_row)
                    ));
                    i = k;
                    continue;
                }
                (Ref::Col(a), Ref::Col(b)) => {
                    out.push_str(&format!(
                        "{}{}:{}{}",
                        a.abs(),
                        col_name(a.at(col)),
                        b.abs(),
                        col_name(b.at(col))
                    ));
                    i = k;
                    continue;
                }
                _ => {}
            }
        }
        match r {
            Ref::Cell(rp, cp) => out.push_str(&format!(
                "{}{}{}{}",
                cp.abs(),
                col_name(cp.at(col)),
                rp.abs(),
                row_text(rp, here_row)
            )),
            Ref::Row(rp) => {
                let t = format!("{}{}", rp.abs(), row_text(rp, here_row));
                out.push_str(&format!("{t}:{t}"));
            }
            Ref::Col(cp) => {
                let t = format!("{}{}", cp.abs(), col_name(cp.at(col)));
                out.push_str(&format!("{t}:{t}"));
            }
        }
        i = j;
    }
    out
}

fn row_text(p: Part, here: u32) -> String {
    p.at(here).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn r1c1_to_a1() {
        let at = |f: &str| a1(f, 3, 7);
        assert_eq!(at("R[-1]C*2"), "C6*2");
        assert_eq!(at("SUM(R[-3]C:R[-1]C)"), "SUM(C4:C6)");
        assert_eq!(at("R2C1+RC[-1]"), "$A$2+B7");
        assert_eq!(at("ROUND(RC[-2],2)&\"RC\""), "ROUND(A7,2)&\"RC\"");
        assert_eq!(at("'Bob''s 表'!R2C2"), "'Bob''s 表'!$B$2");
        assert_eq!(at("SUM(R1:R3)+SUM(C[1]:C[2])"), "SUM($1:$3)+SUM(D:E)");
        assert_eq!(at("COUNT(C)"), "COUNT(C:C)");
        assert_eq!(at("CHAR(65)"), "CHAR(65)");
    }

    #[test]
    fn dates_and_formats() {
        assert_eq!(format_kind("Percent"), NumKind::Percent);
        assert_eq!(
            format_kind("Short Date"),
            NumKind::Date { time_only: false }
        );
        assert_eq!(format_kind("0.0%"), NumKind::Percent);
        assert_eq!(format_kind("Fixed"), NumKind::Plain);
        assert_eq!(
            inner_text("<B>富</B>文本&amp;&#10;下一行"),
            "富文本&\n下一行"
        );
    }
}
