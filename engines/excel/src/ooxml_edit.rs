//! OOXML 保真编辑。由 Pomelo Excel 工具箱移植，读取模型在 xlsx.rs。
use crate::addr::{MAX_COL, MAX_ROW, col_name, parse_cell as parse_addr};
use crate::edit::{Edit, EditResult, NewSheet};
use crate::formula::{End, Ref, no_prefix, rewrite, translate, word_char};
use crate::value::{civil_from_days, days_from_civil};
use crate::xlsx::attr;
use crate::{Cancel, Error};

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use std::collections::HashMap;
use std::io::{Read, Write};

const WORKBOOK: &str = "xl/workbook.xml";
const WORKBOOK_RELS: &str = "xl/_rels/workbook.xml.rels";
const STYLES: &str = "xl/styles.xml";
const STRINGS: &str = "xl/sharedStrings.xml";
const CONTENT_TYPES: &str = "[Content_Types].xml";
const CALC_CHAIN: &str = "xl/calcChain.xml";
/// 普通日期和两位小数百分比的 numFmtId。
const FMT_DATE: u32 = 14;
const FMT_PERCENT: u32 = 10;
/// 新函数要加 Excel 识别的前缀。
const NEWER: &[&str] = &[
    "TEXTJOIN", "CONCAT", "IFS", "SWITCH", "MAXIFS", "MINIFS", "XLOOKUP", "XMATCH", "LET",
];
/// 溢出到多个格子的函数需要额外元数据。
const SPILLING: &[&str] = &[
    "FILTER",
    "SORT",
    "SORTBY",
    "UNIQUE",
    "SEQUENCE",
    "RANDARRAY",
    "LAMBDA",
];

pub(crate) fn edit(
    bytes: &[u8],
    request: &Edit,
    cancel: Option<&Cancel>,
) -> crate::Result<EditResult> {
    if let Some(cancel) = cancel {
        cancel.check()?;
    }
    let workbook = Workbook::open(bytes, cancel).map_err(|_| Error::Damaged {
        part: "工作簿编辑结构",
    });
    if let Some(cancel) = cancel {
        cancel.check()?;
    }
    let workbook = workbook?;
    let mut report = EditResult::default();
    for delete in &request.delete_rows {
        if delete.rows.is_empty() {
            report.rejected.push("没有指定要删除的工作表行".into());
        }
    }
    let mut ops = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut insertions = std::collections::HashSet::new();
    let plans = request
        .changes
        .iter()
        .map(|change| workbook.plan_cell(&change.sheet, &change.cell, &change.value))
        .chain(
            request
                .add_rows
                .iter()
                .map(|add| workbook.plan_add(&add.sheet, add.after, &add.rows)),
        )
        .chain(request.delete_rows.iter().flat_map(|delete| {
            delete
                .rows
                .iter()
                .map(|&row| workbook.plan_delete(&delete.sheet, row))
        }));
    for planned in plans {
        if let Some(cancel) = cancel {
            cancel.check()?;
        }
        let Planned {
            label,
            before,
            after,
            op,
        } = match planned {
            Ok(planned) => planned,
            Err(reason) => {
                report.rejected.push(reason);
                continue;
            }
        };
        if !seen.insert(label.clone()) {
            report.rejected.push(format!("{label} 重复操作"));
            continue;
        }
        if let Op::AddRows { sheet, after, .. } = &op {
            if !insertions.insert((sheet.clone(), *after)) {
                report
                    .rejected
                    .push(format!("{label} 与另一处插入使用同一位置"));
                continue;
            }
            for formula in workbook.ranges_ending_at(sheet, *after) {
                report
                    .warnings
                    .push(format!("表「{sheet}」{formula} 的范围会扩进新行"));
            }
        }
        report.preview.push(format!("{label}：{before} → {after}"));
        ops.push(op);
    }
    let deleted_rows: std::collections::HashSet<_> = ops
        .iter()
        .filter_map(|op| match op {
            Op::DeleteRow { sheet, row } => Some((sheet.as_str(), *row)),
            _ => None,
        })
        .collect();
    for op in &ops {
        if let Op::Cell { sheet, cell, .. } = op
            && let Some((_, row)) = parse_addr(cell)
            && deleted_rows.contains(&(sheet.as_str(), row))
        {
            report
                .rejected
                .push(format!("表「{sheet}」{cell} 所在行也在删除清单中"));
        }
    }
    if !report.rejected.is_empty() || ops.is_empty() {
        return Ok(report);
    }
    let output = apply_edits(bytes, workbook, &ops, cancel, request.check_only);
    if let Some(cancel) = cancel {
        cancel.check()?;
    }
    match output {
        Ok(bytes) => report.bytes = bytes,
        Err(reason) => report.rejected.push(reason),
    }
    Ok(report)
}

pub(crate) fn create(sheets: &[NewSheet], cancel: Option<&Cancel>) -> crate::Result<EditResult> {
    if let Some(cancel) = cancel {
        cancel.check()?;
    }
    let sheets = clean_sheets(sheets.to_vec());
    let output = new_xlsx(&sheets, cancel);
    if let Some(cancel) = cancel {
        cancel.check()?;
    }
    match output {
        Ok(bytes) => {
            crate::verify::created(&bytes, &sheets, cancel)?;
            Ok(EditResult {
                preview: vec![preview(&sheets)],
                rejected: Vec::new(),
                warnings: Vec::new(),
                bytes: Some(bytes),
            })
        }
        Err(reason) => Ok(EditResult {
            preview: Vec::new(),
            rejected: vec![reason],
            warnings: Vec::new(),
            bytes: None,
        }),
    }
}

fn check_cancel(cancel: Option<&Cancel>) -> Result<(), String> {
    if cancel.is_some_and(Cancel::is_cancelled) {
        return Err("操作已取消".into());
    }
    Ok(())
}

fn bad() -> String {
    "读不了这个 Excel 文件，可能已损坏或加了密码".into()
}

fn part(data: &[u8], name: &str) -> Result<Option<String>, String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|_| bad())?;
    let mut f = match zip.by_name(name) {
        Ok(file) => file,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(_) => return Err(bad()),
    };
    let mut xml = String::new();
    if f.size() > 500 * 1024 * 1024 {
        return Err("Excel 文件的 XML 部件过大".into());
    }
    f.read_to_string(&mut xml).map_err(|_| bad())?;
    Ok(Some(xml))
}

fn esc_attr(s: &str) -> String {
    esc(s).replace('"', "&quot;")
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn unesc(s: &str) -> String {
    quick_xml::escape::unescape(s).map_or_else(|_| s.to_string(), |c| c.to_string())
}

/// 取共享或行内字符串的 `<t>`，略过注音。
fn t_text(xml: &str) -> String {
    let mut r = Reader::from_str(xml);
    let mut out = String::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if e.local_name().as_ref() == "t" => {
                let end = e.to_end().into_owned();
                if let Ok(span) = r.read_to_end(end.name()) {
                    out.push_str(&unesc(&xml[span.start as usize..span.end as usize]));
                }
            }
            Ok(Event::Start(e)) if e.local_name().as_ref() == "rPh" => {
                let end = e.to_end().into_owned();
                let _ = r.read_to_end(end.name());
            }
            Ok(Event::Eof) | Err(_) => return out,
            _ => {}
        }
    }
}

fn raw_attrs(e: &BytesStart, skip: &[&str]) -> String {
    let mut out = String::new();
    for a in e.attributes().flatten() {
        let key = a.key.as_ref().to_string();
        if !skip.contains(&key.as_str()) {
            out.push_str(&format!(" {key}=\"{}\"", a.value.replace('"', "&quot;")));
        }
    }
    out
}

// 地址和公式引用

fn parse_range(s: &str) -> Option<(u32, u32, u32, u32)> {
    let (a, b) = s.split_once(':').unwrap_or((s, s));
    let (c1, r1) = parse_addr(a)?;
    let (c2, r2) = parse_addr(b)?;
    Some((c1.min(c2), r1.min(r2), c1.max(c2), r1.max(r2)))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Move {
    Insert { after: u32, count: u32 },
    Delete { row: u32 },
}

impl Move {
    pub(super) fn one(self, row: u32) -> Option<u32> {
        match self {
            Move::Insert { after, count } => Some(if row > after { row + count } else { row }),
            Move::Delete { row: gone } => match row.cmp(&gone) {
                std::cmp::Ordering::Less => Some(row),
                std::cmp::Ordering::Equal => None,
                std::cmp::Ordering::Greater => Some(row - 1),
            },
        }
    }
    /// 平移范围的两端。范围全删时返回空。
    fn span(self, a: u32, b: u32) -> Option<(u32, u32)> {
        match self {
            Move::Insert { .. } => Some((self.one(a)?, self.one(b)?)),
            Move::Delete { row } => {
                if a == row && b == row {
                    return None;
                }
                let a = if a == row { row } else { self.one(a)? };
                let b = if b == row { row - 1 } else { self.one(b)? };
                Some((a, b))
            }
        }
    }
}

/// 平移公式对 `sheet` 行号的引用。`here` 是公式所在表。
pub(super) fn moved_formula(
    formula: &str,
    here: &str,
    sheet: &str,
    m: Move,
) -> Result<String, String> {
    let mut outside = false;
    rewrite(formula, &mut |named, r| {
        if !named.unwrap_or(here).eq_ignore_ascii_case(sheet) {
            return Ok(r.text());
        }
        let high = match r {
            Ref::One(end) => end.row,
            Ref::Two(a, b) => a.row.max(b.row),
            Ref::Rows(a, b) => a.0.max(b.0),
            Ref::Cols(..) => 0,
        };
        if m.one(high).is_some_and(|row| row > MAX_ROW) {
            outside = true;
            return Err(());
        }
        Ok(match r {
            Ref::One(e) => match m.one(e.row) {
                Some(row) => Ref::One(End { row, ..e }).text(),
                None => "#REF!".into(),
            },
            Ref::Two(a, b) => match m.span(a.row.min(b.row), a.row.max(b.row)) {
                Some((x, y)) => {
                    let (x, y) = if a.row <= b.row { (x, y) } else { (y, x) };
                    Ref::Two(End { row: x, ..a }, End { row: y, ..b }).text()
                }
                None => "#REF!".into(),
            },
            Ref::Rows(a, b) => match m.span(a.0.min(b.0), a.0.max(b.0)) {
                Some((x, y)) => {
                    let (x, y) = if a.0 <= b.0 { (x, y) } else { (y, x) };
                    Ref::Rows((x, a.1), (y, b.1)).text()
                }
                None => "#REF!".into(),
            },
            Ref::Cols(..) => r.text(),
        })
    })
    .map_err(|()| {
        if outside {
            "新增行会把引用移出 Excel 的行数上限".into()
        } else {
            "里有跨几张表的引用".into()
        }
    })
}

/// 找出在范围最后插行时应纳入新行的合计类公式。
pub(super) fn grows(formula: &str, here: &str, row: u32, after: u32) -> bool {
    let mut hit = false;
    let _ = rewrite(formula, &mut |named, r| {
        if let Ref::Two(a, b) = r {
            let (lo, hi) = (a.row.min(b.row), a.row.max(b.row));
            hit |= named.is_none_or(|n| n.eq_ignore_ascii_case(here))
                && hi == after
                && lo < after
                && (row > after || row < lo);
        }
        Ok(r.text())
    });
    hit
}

/// 把合计类公式的范围扩进新增行。
pub(super) fn grown_formula(formula: &str, here: &str, row: u32, after: u32, count: u32) -> String {
    rewrite(formula, &mut |named, r| {
        Ok(match r {
            Ref::Two(a, b)
                if named.is_none_or(|n| n.eq_ignore_ascii_case(here))
                    && a.row.max(b.row) == after
                    && a.row.min(b.row) < after
                    && (row > after || row < a.row.min(b.row)) =>
            {
                if a.row > b.row {
                    Ref::Two(
                        End {
                            row: after + count,
                            ..a
                        },
                        b,
                    )
                } else {
                    Ref::Two(
                        a,
                        End {
                            row: after + count,
                            ..b
                        },
                    )
                }
                .text()
            }
            r => r.text(),
        })
    })
    .unwrap_or_else(|_| formula.to_string())
}

/// 检查公式是否直接引用自己。
fn names_itself(formula: &str, here: &str, col: u32, row: u32) -> bool {
    let mut hit = false;
    let _ = rewrite(formula, &mut |named, r| {
        if named.is_none_or(|n| n.eq_ignore_ascii_case(here)) {
            hit |= match r {
                Ref::One(e) => (e.col, e.row) == (col, row),
                Ref::Two(a, b) => {
                    col >= a.col.min(b.col)
                        && col <= a.col.max(b.col)
                        && row >= a.row.min(b.row)
                        && row <= a.row.max(b.row)
                }
                Ref::Rows(a, b) => row >= a.0.min(b.0) && row <= a.0.max(b.0),
                Ref::Cols(a, b) => col >= a.0.min(b.0) && col <= a.0.max(b.0),
            };
        }
        Ok(r.text())
    });
    hit
}

fn check_range_bounds(sqref: &str, movement: Move) -> Result<(), String> {
    for piece in sqref.split_whitespace() {
        let (_, start, _, end) = parse_range(piece).ok_or_else(bad)?;
        if movement
            .span(start, end)
            .is_some_and(|(_, row)| row > MAX_ROW)
        {
            return Err("新增行会把引用移出 Excel 的行数上限".into());
        }
    }
    Ok(())
}

/// 平移以空白分隔的一组范围。任一范围全删时返回空。
fn moved_sqref(sqref: &str, m: Move) -> Option<String> {
    let mut out = vec![];
    for piece in sqref.split_whitespace() {
        let (a, b) = piece
            .split_once(':')
            .map_or((piece, None), |(a, b)| (a, Some(b)));
        let (ca, ra) = parse_addr(a)?;
        match b {
            None => out.push(format!("{}{}", col_name(ca), m.one(ra)?)),
            Some(b) => {
                let (cb, rb) = parse_addr(b)?;
                let (x, y) = m.span(ra, rb)?;
                out.push(format!("{}{x}:{}{y}", col_name(ca), col_name(cb)));
            }
        }
    }
    Some(out.join(" "))
}

// 保留原始 XML 的编辑模型

#[derive(Debug, Clone, PartialEq)]
enum FKind {
    Normal,
    Shared,
    Array,
    Table,
}

#[derive(Debug, Clone)]
struct Formula {
    kind: FKind,
    /// 公式文字。共享公式的子格省略它。
    text: String,
    si: Option<u32>,
    reference: Option<String>,
    /// 其它属性保留原样。
    attrs: String,
}

#[derive(Debug, Clone)]
struct Cell {
    col: u32,
    s: Option<u32>,
    t: Option<String>,
    other: String,
    f: Option<Formula>,
    /// 原始的 `<v>` 与 `<is>`。
    v: Option<String>,
    is_raw: Option<String>,
    rest: String,
    /// 未改动时保留整格 XML。
    raw: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct Row {
    r: u32,
    /// 除行号和 spans 外的原始属性。
    attrs: String,
    cells: Vec<Cell>,
}

#[derive(Debug, Clone)]
struct Sheet {
    name: String,
    part: String,
    protected: bool,
    /// 原工作表元素的命名空间前缀。
    pfx: String,
    head: String,
    rows: Vec<Row>,
    tail: String,
    merged: Vec<(u32, u32, u32, u32)>,
    /// 禁止增删行的原因。
    fixed: Vec<&'static str>,
    /// 列样式的起止列和编号。
    cols: Vec<(u32, u32, u32)>,
    changed: bool,
}

#[derive(Debug, Clone, Default)]
struct Styles {
    /// 每个格子样式的 numFmtId 和原 XML。
    xfs: Vec<(u32, String)>,
    custom: HashMap<u32, String>,
    /// 原有样式数量。
    read: usize,
}

fn is_date_code(code: &str) -> bool {
    let mut plain = String::new();
    let mut chars = code.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                for x in chars.by_ref() {
                    if x == '"' {
                        break;
                    }
                }
            }
            '[' => {
                for x in chars.by_ref() {
                    if x == ']' {
                        break;
                    }
                }
            }
            '\\' => {
                chars.next();
            }
            c => plain.push(c.to_ascii_lowercase()),
        }
    }
    plain != "general" && plain.contains(['y', 'm', 'd', 'h', 's'])
}

impl Styles {
    fn parse(xml: &str) -> Result<Styles, String> {
        let mut out = Styles::default();
        let mut r = Reader::from_str(xml);
        let mut in_xfs = false;
        loop {
            let at = r.buffer_position() as usize;
            match r.read_event() {
                Ok(Event::Start(e)) if e.local_name().as_ref() == "cellXfs" => in_xfs = true,
                Ok(Event::End(e)) if e.local_name().as_ref() == "cellXfs" => in_xfs = false,
                Ok(Event::Empty(e)) if e.local_name().as_ref() == "numFmt" => {
                    if let (Some(id), Some(code)) = (
                        attr(&e, "numFmtId").and_then(|v| v.parse().ok()),
                        attr(&e, "formatCode"),
                    ) {
                        out.custom.insert(id, code);
                    }
                }
                Ok(Event::Empty(e)) if in_xfs && e.local_name().as_ref() == "xf" => {
                    let id = attr(&e, "numFmtId")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0);
                    out.xfs
                        .push((id, xml[at..r.buffer_position() as usize].to_string()));
                }
                Ok(Event::Start(e)) if in_xfs && e.local_name().as_ref() == "xf" => {
                    let id = attr(&e, "numFmtId")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0);
                    let end = e.to_end().into_owned();
                    r.read_to_end(end.name()).map_err(|_| bad())?;
                    out.xfs
                        .push((id, xml[at..r.buffer_position() as usize].to_string()));
                }
                Ok(Event::Eof) => break,
                Err(_) => return Err(bad()),
                _ => {}
            }
        }
        out.read = out.xfs.len();
        Ok(out)
    }
    fn fmt(&self, s: Option<u32>) -> u32 {
        self.xfs.get(s.unwrap_or(0) as usize).map_or(0, |x| x.0)
    }
    fn is_date(&self, s: Option<u32>) -> bool {
        let id = self.fmt(s);
        matches!(id, 14..=22 | 27..=36 | 45..=47 | 50..=58)
            || self.custom.get(&id).is_some_and(|c| is_date_code(c))
    }
    fn is_percent(&self, s: Option<u32>) -> bool {
        let id = self.fmt(s);
        matches!(id, 9 | 10) || self.custom.get(&id).is_some_and(|c| c.contains('%'))
    }
    /// 复制基础样式并替换数字格式，已有相同样式时直接复用。
    fn with_fmt(&mut self, base: Option<u32>, fmt: u32) -> Option<u32> {
        let xml = self.xfs.get(base.unwrap_or(0) as usize)?.1.clone();
        let mut r = Reader::from_str(xml.as_str());
        let Ok(Event::Start(e) | Event::Empty(e)) = r.read_event() else {
            return None;
        };
        let start_end = r.buffer_position() as usize;
        let attrs = raw_attrs(&e, &["numFmtId", "applyNumberFormat"]);
        let closes = xml[..start_end].ends_with("/>");
        let tag = e.name().as_ref().to_string();
        let new = format!(
            "<{tag} numFmtId=\"{fmt}\" applyNumberFormat=\"1\"{attrs}{}{}",
            if closes { "/>" } else { ">" },
            &xml[start_end..]
        );
        if let Some(i) = self.xfs.iter().position(|x| x.1 == new) {
            return Some(i as u32);
        }
        self.xfs.push((fmt, new));
        Some(self.xfs.len() as u32 - 1)
    }
}

/// 1970-01-01 到 Excel 日期原点的天数。包含 Excel 的 1900 闰年兼容行为。
const EPOCH_1900: i64 = -25_569;
const EPOCH_1904: i64 = -24_107;

fn serial_text(x: f64, date1904: bool) -> String {
    let day = x.floor() as i64;
    let secs = ((x - x.floor()) * 86_400.0).round() as i64;
    let (hh, mm, ss) = (secs / 3600, secs % 3600 / 60, secs % 60);
    let time = if ss != 0 {
        format!("{hh:02}:{mm:02}:{ss:02}")
    } else {
        format!("{hh:02}:{mm:02}")
    };
    if day == 0 {
        return time;
    }
    let (y, m, d) = civil_from_days(day + if date1904 { EPOCH_1904 } else { EPOCH_1900 });
    if secs == 0 {
        format!("{y}-{m:02}-{d:02}")
    } else {
        format!("{y}-{m:02}-{d:02} {time}")
    }
}

/// 将日期及可选时间换成 Excel 序号。
fn parse_date(s: &str, date1904: bool) -> Option<f64> {
    let s = s.trim();
    let (date, time) = s.split_once(' ').map_or((s, None), |(a, b)| (a, Some(b)));
    let parts: Vec<&str> = date.split(['-', '/']).collect();
    if parts.len() != 3 || parts[0].len() != 4 {
        return None;
    }
    let (y, m, d) = (
        parts[0].parse::<i64>().ok()?,
        parts[1].parse::<u32>().ok()?,
        parts[2].parse::<u32>().ok()?,
    );
    if !(1..=12).contains(&m)
        || !(1..=31).contains(&d)
        || civil_from_days(days_from_civil(y, m, d)) != (y, m, d)
    {
        return None;
    }
    let mut x = (days_from_civil(y, m, d) - if date1904 { EPOCH_1904 } else { EPOCH_1900 }) as f64;
    if let Some(t) = time {
        let bits: Vec<u32> = t
            .trim()
            .split(':')
            .map(|p| p.parse().ok())
            .collect::<Option<_>>()?;
        if !(2..=3).contains(&bits.len())
            || bits[0] > 23
            || bits[1] > 59
            || bits.get(2).is_some_and(|s| *s > 59)
        {
            return None;
        }
        x += (bits[0] * 3600 + bits[1] * 60 + bits.get(2).copied().unwrap_or(0)) as f64 / 86_400.0;
    }
    Some(x)
}

fn number_text(raw: &str) -> String {
    match raw.parse::<f64>() {
        Ok(x) if raw.len() > 16 => {
            let r = (x * 1e10).round() / 1e10;
            r.to_string()
        }
        _ => raw.to_string(),
    }
}

fn plain_number(s: &str) -> Option<f64> {
    let digits = s.trim_start_matches(['-', '+']);
    let leading_zero = digits.len() > 1 && digits.starts_with('0') && !digits.starts_with("0.");
    if s.is_empty()
        || leading_zero
        || digits.chars().filter(char::is_ascii_digit).count() > 15
        || !digits.chars().all(|c| c.is_ascii_digit() || c == '.')
        || digits.is_empty()
    {
        return None;
    }
    s.parse::<f64>().ok().filter(|x| x.is_finite())
}

fn formula_for_file(text: &str) -> Result<String, String> {
    let (mut depth, mut quoted, mut sheet_quoted) = (0i32, false, false);
    for c in text.chars() {
        match c {
            '"' if !sheet_quoted => quoted = !quoted,
            '\'' if !quoted => sheet_quoted = !sheet_quoted,
            '(' if !quoted && !sheet_quoted => depth += 1,
            ')' if !quoted && !sheet_quoted => {
                depth -= 1;
                if depth < 0 {
                    return Err("公式的括号对不上".into());
                }
            }
            _ => {}
        }
    }
    if depth != 0 || quoted || sheet_quoted {
        return Err("公式的括号或引号对不上".into());
    }
    if text.trim().is_empty()
        || text
            .trim_end()
            .ends_with(['+', '-', '*', '/', '^', '&', '=', '<', '>', ','])
    {
        return Err("公式没写完".into());
    }
    let mut out = String::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    let mut in_str = false;
    while i < chars.len() {
        if chars[i] == '"' {
            in_str = !in_str;
        }
        if !in_str && chars[i].is_ascii_alphabetic() && (i == 0 || !word_char(chars[i - 1])) {
            let s = i;
            while i < chars.len() && word_char(chars[i]) {
                i += 1;
            }
            let word: String = chars[s..i].iter().collect();
            if chars.get(i) == Some(&'(') {
                let upper = word.to_uppercase();
                if SPILLING.contains(&upper.as_str()) {
                    return Err(format!("{upper} 这种会占好几格的函数写不了，换成普通公式"));
                }
                if NEWER.contains(&upper.as_str()) {
                    out.push_str("_xlfn.");
                }
            }
            out.push_str(&word);
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    Ok(out)
}

fn parse_sheet(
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
    loop {
        match t.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) => match e.local_name().as_ref() {
                "mergeCell" => merged.extend(attr(&e, "ref").and_then(|v| parse_range(&v))),
                "sheetProtection" => {
                    protected = matches!(attr(&e, "sheet").as_deref(), Some("1" | "true"))
                }
                "drawing" => fixed.push("图表或图片"),
                "legacyDrawing" => fixed.push("批注"),
                "tableParts" => fixed.push("表格对象"),
                "extLst" => fixed.push("扩展的条件格式"),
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
    if rels.is_some_and(|x| x.contains("relationships/pivotTable")) {
        fixed.push("数据透视表");
    }
    if rels.is_some_and(|x| x.contains("relationships/comments")) && !fixed.contains(&"批注") {
        fixed.push("批注");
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
        changed: false,
    })
}

fn row_of(e: &BytesStart, last: u32) -> Result<Row, String> {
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

fn read_cells(r: &mut Reader<&[u8]>, xml: &str, row: &mut Row) -> Result<(), String> {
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

fn cell_of(e: &BytesStart, row: &Row) -> Result<Cell, String> {
    let last = row.cells.last().map_or(0, |c| c.col);
    let col = match attr(e, "r") {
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
        s: attr(e, "s").and_then(|v| v.parse().ok()),
        t: attr(e, "t"),
        other: raw_attrs(e, &["r", "s", "t"]),
        f: None,
        v: None,
        is_raw: None,
        rest: String::new(),
        raw: None,
    })
}

fn read_children(r: &mut Reader<&[u8]>, xml: &str, c: &mut Cell) -> Result<(), String> {
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event().map_err(|_| bad())? {
            Event::Start(e) => {
                let end = e.to_end().into_owned();
                let name = e.local_name().as_ref().to_string();
                let f = (name == "f").then(|| formula_of(&e));
                let span = r.read_to_end(end.name()).map_err(|_| bad())?;
                let inner = &xml[span.start as usize..span.end as usize];
                match name.as_str() {
                    "f" => {
                        c.f = f.map(|mut x| {
                            x.text = unesc(inner);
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

fn formula_of(e: &BytesStart) -> Formula {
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

// 改动预览

/// 用改前的物理位置表示一次操作。
#[derive(Debug, Clone, PartialEq)]
enum Op {
    Cell {
        sheet: String,
        cell: String,
        value: String,
    },
    AddRows {
        sheet: String,
        after: u32,
        rows: Vec<Vec<String>>,
    },
    DeleteRow {
        sheet: String,
        row: u32,
    },
}

/// 预览中的改动和待执行操作。
#[derive(Debug, Clone, PartialEq)]
struct Planned {
    pub label: String,
    pub before: String,
    pub after: String,
    pub op: Op,
}

#[derive(Debug, Clone)]
struct Workbook {
    sheets: Vec<Sheet>,
    strings: Vec<String>,
    styles: Styles,
    has_styles: bool,
    date1904: bool,
}

impl Workbook {
    fn open(data: &[u8], cancel: Option<&Cancel>) -> Result<Workbook, String> {
        let workbook = part(data, WORKBOOK)?.ok_or_else(bad)?;
        let rels = part(data, WORKBOOK_RELS)?.ok_or_else(bad)?;
        let mut targets: HashMap<String, String> = HashMap::new();
        let mut r = Reader::from_str(rels.as_str());
        loop {
            match r.read_event() {
                Ok(Event::Empty(e) | Event::Start(e))
                    if e.local_name().as_ref() == "Relationship" =>
                {
                    if attr(&e, "Type").is_some_and(|kind| kind.ends_with("/worksheet"))
                        && attr(&e, "TargetMode").as_deref() != Some("External")
                        && let (Some(id), Some(target)) = (attr(&e, "Id"), attr(&e, "Target"))
                    {
                        targets.insert(
                            id,
                            target
                                .strip_prefix('/')
                                .map_or_else(|| format!("xl/{target}"), String::from),
                        );
                    }
                }
                Ok(Event::Eof) => break,
                Err(_) => return Err(bad()),
                _ => {}
            }
        }
        let (mut refs, mut date1904) = (vec![], false);
        let mut r = Reader::from_str(workbook.as_str());
        let mut closed = false;
        loop {
            match r.read_event() {
                Ok(Event::Empty(e) | Event::Start(e)) => match e.local_name().as_ref() {
                    "workbookPr" => {
                        date1904 = matches!(attr(&e, "date1904").as_deref(), Some("1" | "true"))
                    }
                    "sheet" => {
                        // attr 按局部名读取 r:id。
                        if let (Some(name), Some(target)) = (
                            attr(&e, "name"),
                            attr(&e, "id").and_then(|id| targets.get(&id).cloned()),
                        ) {
                            refs.push((name, target));
                        }
                    }
                    _ => {}
                },
                Ok(Event::End(end)) if end.local_name().as_ref() == "workbook" => closed = true,
                Ok(Event::Eof) => break,
                Err(_) => return Err(bad()),
                _ => {}
            }
        }
        if !closed || refs.is_empty() {
            return Err(bad());
        }
        let mut sheets = vec![];
        for (name, target) in refs {
            check_cancel(cancel)?;
            let xml = part(data, &target)?.ok_or_else(bad)?;
            let (dir, file) = target.rsplit_once('/').unwrap_or(("", &target));
            let rels = part(data, &format!("{dir}/_rels/{file}.rels"))?;
            sheets.push(parse_sheet(name, target, &xml, rels.as_deref(), cancel)?);
        }
        let strings = match part(data, STRINGS)? {
            Some(xml) => {
                let mut out = vec![];
                let mut r = Reader::from_str(xml.as_str());
                loop {
                    match r.read_event() {
                        Ok(Event::Start(e)) if e.local_name().as_ref() == "si" => {
                            let end = e.to_end().into_owned();
                            let span = r.read_to_end(end.name()).map_err(|_| bad())?;
                            out.push(t_text(&xml[span.start as usize..span.end as usize]));
                        }
                        Ok(Event::Empty(e)) if e.local_name().as_ref() == "si" => {
                            out.push(String::new())
                        }
                        Ok(Event::Eof) => break,
                        Err(_) => return Err(bad()),
                        _ => {}
                    }
                }
                out
            }
            None => vec![],
        };
        let styles_xml = part(data, STYLES)?;
        let styles = styles_xml
            .as_deref()
            .map(Styles::parse)
            .transpose()?
            .unwrap_or_default();
        Ok(Workbook {
            sheets,
            strings,
            styles,
            has_styles: styles_xml.is_some(),
            date1904,
        })
    }

    fn sheet_index(&self, want: &str) -> Result<usize, String> {
        let want = want.trim();
        if want.is_empty() {
            return if self.sheets.len() == 1 {
                Ok(0)
            } else {
                Err(format!("sheet 写表名（有：{}）", self.sheet_names()))
            };
        }
        self.sheets
            .iter()
            .position(|s| s.name == want)
            .or_else(|| {
                self.sheets
                    .iter()
                    .position(|s| s.name.to_lowercase() == want.to_lowercase())
            })
            .ok_or_else(|| format!("没有叫「{want}」的表（有：{}）", self.sheet_names()))
    }

    fn sheet_names(&self) -> String {
        self.sheets
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>()
            .join("、")
    }

    /// 展开该格的共享公式。
    fn formula_text(&self, s: &Sheet, row: u32, c: &Cell) -> Option<String> {
        let f = c.f.as_ref()?;
        if f.kind == FKind::Shared && f.text.is_empty() {
            let si = f.si?;
            for r in &s.rows {
                for m in &r.cells {
                    if let Some(mf) = &m.f
                        && mf.kind == FKind::Shared
                        && mf.si == Some(si)
                        && !mf.text.is_empty()
                    {
                        return Some(translate(
                            &mf.text,
                            c.col as i64 - m.col as i64,
                            row as i64 - r.r as i64,
                        ));
                    }
                }
            }
            return None;
        }
        Some(f.text.clone())
    }

    /// 原有值的展示文字。
    fn value_text(&self, c: &Cell) -> String {
        let v = c.v.as_deref().unwrap_or("");
        match c.t.as_deref() {
            Some("s") => v
                .trim()
                .parse::<usize>()
                .ok()
                .and_then(|i| self.strings.get(i))
                .cloned()
                .unwrap_or_default(),
            Some("inlineStr") => c.is_raw.as_deref().map(t_text).unwrap_or_default(),
            Some("str") | Some("e") => unesc(v),
            Some("b") => {
                if v.trim() == "1" {
                    "TRUE".into()
                } else {
                    "FALSE".into()
                }
            }
            _ if v.is_empty() => String::new(),
            _ => match v.parse::<f64>() {
                Ok(x) if self.styles.is_date(c.s) => serial_text(x, self.date1904),
                Ok(x) if self.styles.is_percent(c.s) => format!("{}%", ((x * 1e8).round() / 1e6)),
                _ => number_text(v),
            },
        }
    }

    fn cell_text(&self, s: &Sheet, row: u32, c: &Cell) -> String {
        match self.formula_text(s, row, c) {
            Some(f) => {
                let v = self.value_text(c);
                let f = no_prefix(&f);
                if v.is_empty() {
                    format!("={f}")
                } else {
                    format!("={f}（结果 {v}）")
                }
            }
            None => self.value_text(c),
        }
    }

    #[cfg(test)]
    fn read_rows(
        &self,
        sheet: &str,
        from: u32,
        to: u32,
    ) -> Result<(String, String, Option<u32>), String> {
        let sheet = &self.sheets[self.sheet_index(sheet)?];
        let text = sheet
            .rows
            .iter()
            .filter(|r| (from..=to).contains(&r.r))
            .map(|r| {
                self.row_text(sheet, r)
                    .into_iter()
                    .map(|(col, text)| format!("{}={text}", col_name(col)))
                    .collect::<Vec<_>>()
                    .join(" | ")
            })
            .collect::<Vec<_>>()
            .join("\n");
        Ok((sheet.name.clone(), text, None))
    }

    fn row_text(&self, sheet: &Sheet, row: &Row) -> Vec<(u32, String)> {
        row.cells
            .iter()
            .map(|cell| (cell.col, self.cell_text(sheet, row.r, cell)))
            .filter(|(_, text)| !text.is_empty())
            .collect()
    }

    pub fn plan_cell(&self, sheet: &str, cell: &str, value: &str) -> Result<Planned, String> {
        let i = self.sheet_index(sheet)?;
        let s = &self.sheets[i];
        if s.protected {
            return Err(format!("表「{}」设了保护，不能改", s.name));
        }
        let (col, row) =
            parse_addr(cell).ok_or_else(|| format!("「{cell}」不是格子的位置（写 B3 这样的）"))?;
        let addr = format!("{}{row}", col_name(col));
        if let Some((a, b, _, _)) = s.merged.iter().find(|(a, b, c, d)| {
            col >= *a && col <= *c && row >= *b && row <= *d && (col, row) != (*a, *b)
        }) {
            return Err(format!(
                "{addr} 合并在别的格子里：改左上角的 {}{b}",
                col_name(*a)
            ));
        }
        let old = s
            .rows
            .iter()
            .find(|r| r.r == row)
            .and_then(|r| r.cells.iter().find(|c| c.col == col));
        if let Some(f) = old.and_then(|c| c.f.as_ref())
            && (f.kind == FKind::Array || f.kind == FKind::Table)
        {
            return Err(format!("{addr} 是数组公式，不能改"));
        }
        // 该格是否落在别的格子的数组公式范围内。
        for r in &s.rows {
            for c in &r.cells {
                if let Some((a, b, e, d)) =
                    c.f.as_ref()
                        .filter(|f| f.kind == FKind::Array || f.kind == FKind::Table)
                        .and_then(|f| f.reference.as_deref())
                        .and_then(parse_range)
                    && col >= a
                    && col <= e
                    && row >= b
                    && row <= d
                {
                    return Err(format!(
                        "{addr} 在数组公式 {}{} 的范围里，不能改",
                        col_name(c.col),
                        r.r
                    ));
                }
            }
        }
        if let Some(f) = value.trim().strip_prefix('=') {
            formula_for_file(f)?;
            if names_itself(f, &s.name, col, row) {
                return Err(format!(
                    "公式用到了 {addr} 自己（循环引用）：行号照现在读到的写；加在合计这类范围最后一行后面的行，写入时范围会自己扩进来，不用改公式"
                ));
            }
        }
        let before = old.map(|c| self.cell_text(s, row, c)).unwrap_or_default();
        let after = value.trim_end().to_string();
        let label = format!("表「{}」{addr}", s.name);
        Ok(Planned {
            label,
            before,
            after: after.clone(),
            op: Op::Cell {
                sheet: s.name.clone(),
                cell: addr,
                value: after,
            },
        })
    }

    fn check_row_ops(&self, i: usize, m: Move) -> Result<(), String> {
        let s = &self.sheets[i];
        if s.protected {
            return Err(format!("表「{}」设了保护，不能改", s.name));
        }
        if !s.fixed.is_empty() {
            return Err(format!(
                "表「{}」有{}，加行删行会错位：只能改格子",
                s.name,
                s.fixed.join("、")
            ));
        }
        // 检查引用该表的公式能否平移。
        for other in &self.sheets {
            for r in &other.rows {
                for c in &r.cells {
                    if let Some(text) =
                        c.f.as_ref()
                            .map(|f| f.text.as_str())
                            .filter(|t| !t.is_empty())
                    {
                        moved_formula(text, &other.name, &s.name, m).map_err(|e| {
                            format!(
                                "表「{}」{}{}{e}，加行删行算不对",
                                other.name,
                                col_name(c.col),
                                r.r
                            )
                        })?;
                    }
                }
            }
        }
        Ok(())
    }

    pub fn plan_add(
        &self,
        sheet: &str,
        after: u32,
        rows: &[Vec<String>],
    ) -> Result<Planned, String> {
        let i = self.sheet_index(sheet)?;
        let s = &self.sheets[i];
        if rows.is_empty() || rows.iter().all(|r| r.iter().all(|v| v.trim().is_empty())) {
            return Err("要加的行是空的".into());
        }
        if rows.len() > MAX_ROW as usize || after > MAX_ROW - rows.len() as u32 {
            return Err("超出了 Excel 的行数".into());
        }
        if rows.iter().any(|row| row.len() > MAX_COL as usize) {
            return Err("超出了 Excel 的列数".into());
        }
        self.check_row_ops(
            i,
            Move::Insert {
                after,
                count: rows.len() as u32,
            },
        )?;
        if let Some((a, b, c, d)) = s
            .merged
            .iter()
            .find(|(_, b, _, d)| after >= *b && after < *d)
        {
            return Err(format!(
                "第 {after} 行在合并的 {}{b}:{}{d} 中间，不能在这里加行",
                col_name(*a),
                col_name(*c)
            ));
        }
        for v in rows.iter().flatten() {
            if let Some(f) = v.trim().strip_prefix('=') {
                formula_for_file(f)?;
            }
        }
        let text = rows
            .iter()
            .map(|r| r.iter().map(|v| v.trim()).collect::<Vec<_>>().join(" | "))
            .collect::<Vec<_>>()
            .join("\n");
        let label = format!("表「{}」第 {after} 行后加 {} 行", s.name, rows.len());
        Ok(Planned {
            label,
            before: String::new(),
            after: text,
            op: Op::AddRows {
                sheet: s.name.clone(),
                after,
                rows: rows.to_vec(),
            },
        })
    }

    /// 列出指定插入位置会扩大的公式范围。
    pub fn ranges_ending_at(&self, sheet: &str, row: u32) -> Vec<String> {
        let Ok(i) = self.sheet_index(sheet) else {
            return vec![];
        };
        let s = &self.sheets[i];
        let mut out = vec![];
        for r in &s.rows {
            for c in &r.cells {
                let Some(f) = self.formula_text(s, r.r, c) else {
                    continue;
                };
                if grows(&f, &s.name, r.r, row) {
                    out.push(format!("{}{}（={}）", col_name(c.col), r.r, no_prefix(&f)));
                }
            }
        }
        out
    }

    pub fn plan_delete(&self, sheet: &str, row: u32) -> Result<Planned, String> {
        let i = self.sheet_index(sheet)?;
        let s = &self.sheets[i];
        let found = s
            .rows
            .iter()
            .find(|r| r.r == row)
            .ok_or_else(|| format!("表「{}」第 {row} 行是空的", s.name))?;
        self.check_row_ops(i, Move::Delete { row })?;
        if let Some((a, b, c, d)) = s.merged.iter().find(|(_, b, _, d)| row >= *b && row <= *d) {
            return Err(format!(
                "第 {row} 行有合并的格子（{}{b}:{}{d}），不能删",
                col_name(*a),
                col_name(*c)
            ));
        }
        if vanishes(&s.tail, Move::Delete { row }) {
            return Err(format!("第 {row} 行有条件格式、数据验证或超链接，不能删"));
        }
        let before = self
            .row_text(s, found)
            .into_iter()
            .map(|(c, t)| format!("{}={t}", col_name(c)))
            .collect::<Vec<_>>()
            .join(" | ");
        Ok(Planned {
            label: format!("表「{}」删第 {row} 行", s.name),
            before,
            after: String::new(),
            op: Op::DeleteRow {
                sheet: s.name.clone(),
                row,
            },
        })
    }
}

// 写入

/// 按 Excel 类型识别的新值。
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Typed {
    Empty,
    Num(f64),
    Text(String),
    Bool(bool),
    Formula(String),
    Date(f64),
    Percent(f64),
}

/// 用原格子类型保留数字形的文字和日期格式。
pub(super) fn typed(
    value: &str,
    old: Option<&str>,
    had_text: bool,
    had_date: bool,
    date1904: bool,
) -> Result<Typed, String> {
    let v = value.trim_end();
    if v.trim().is_empty() {
        return Ok(Typed::Empty);
    }
    if v.encode_utf16().count() > 32_767
        || v.chars().any(|c| {
            (c < ' ' && !matches!(c, '\t' | '\n' | '\r')) || matches!(c, '\u{fffe}' | '\u{ffff}')
        })
    {
        return Err("格子文字太长或含 XML 无法保存的字符".into());
    }
    if let Some(text) = v.strip_prefix('\'') {
        return Ok(Typed::Text(text.to_string()));
    }
    if let Some(f) = v.strip_prefix('=') {
        return Ok(Typed::Formula(formula_for_file(f.trim())?));
    }
    let code_like = had_text
        && old.is_some_and(|o| {
            o.parse::<f64>().is_ok() || o.chars().all(|c| c.is_ascii_digit() || c == '-')
        });
    if v == "TRUE" || v == "FALSE" {
        return Ok(if had_text {
            Typed::Text(v.into())
        } else {
            Typed::Bool(v == "TRUE")
        });
    }
    if let Some(x) = v.strip_suffix('%').and_then(plain_number) {
        return Ok(if code_like {
            Typed::Text(v.into())
        } else {
            Typed::Percent(x / 100.0)
        });
    }
    if let Some(x) = plain_number(v) {
        return Ok(if code_like {
            Typed::Text(v.into())
        } else {
            Typed::Num(x)
        });
    }
    if let Some(x) = parse_date(v, date1904) {
        return Ok(if had_text && !had_date {
            Typed::Text(v.into())
        } else {
            Typed::Date(x)
        });
    }
    Ok(Typed::Text(v.to_string()))
}

fn num_text(x: f64) -> String {
    x.to_string()
}

/// 写入新值并保留样式，必要时补日期或百分比格式。
fn fill(cell: &mut Cell, styles: &mut Styles, has_styles: bool, value: Typed, pfx: &str) {
    cell.raw = None;
    cell.other.clear();
    cell.rest.clear();
    cell.f = None;
    cell.v = None;
    cell.is_raw = None;
    cell.t = None;
    match value {
        Typed::Empty => {}
        Typed::Num(x) => cell.v = Some(num_text(x)),
        Typed::Bool(b) => {
            cell.t = Some("b".into());
            cell.v = Some(if b { "1".into() } else { "0".into() });
        }
        Typed::Text(t) => {
            cell.t = Some("inlineStr".into());
            let space = if t != t.trim() || t.contains('\n') {
                " xml:space=\"preserve\""
            } else {
                ""
            };
            cell.is_raw = Some(format!("<{pfx}t{space}>{}</{pfx}t>", esc(&t)));
        }
        Typed::Formula(f) => {
            cell.f = Some(Formula {
                kind: FKind::Normal,
                text: f,
                si: None,
                reference: None,
                attrs: String::new(),
            })
        }
        Typed::Date(x) => {
            if has_styles && !styles.is_date(cell.s) {
                cell.s = styles.with_fmt(cell.s, FMT_DATE).or(cell.s);
            }
            cell.v = Some(num_text(x));
        }
        Typed::Percent(x) => {
            if has_styles && !styles.is_percent(cell.s) {
                cell.s = styles.with_fmt(cell.s, FMT_PERCENT).or(cell.s);
            }
            cell.v = Some(num_text(x));
        }
    }
}

impl Sheet {
    /// 新格子优先继承行样式，其次继承列样式。
    fn new_cell_style(&self, row: &Row, col: u32) -> Option<u32> {
        if row.attrs.contains("customFormat=\"1\"")
            && let Some(s) = row
                .attrs
                .split(" s=\"")
                .nth(1)
                .and_then(|x| x.split('"').next())
                .and_then(|v| v.parse().ok())
        {
            return Some(s);
        }
        self.cols
            .iter()
            .find(|(a, b, _)| col >= *a && col <= *b)
            .map(|x| x.2)
    }

    fn expand_shared(&mut self, only: Option<u32>) {
        let mut masters: HashMap<u32, (u32, u32, String)> = HashMap::new();
        for r in &self.rows {
            for c in &r.cells {
                if let Some(f) = &c.f
                    && f.kind == FKind::Shared
                    && !f.text.is_empty()
                    && let Some(si) = f.si
                {
                    masters.insert(si, (c.col, r.r, f.text.clone()));
                }
            }
        }
        for r in &mut self.rows {
            let row = r.r;
            for c in &mut r.cells {
                let Some(f) = c.f.as_mut() else { continue };
                if f.kind != FKind::Shared || only.is_some_and(|o| f.si != Some(o)) {
                    continue;
                }
                if let Some((mc, mr, text)) = f.si.and_then(|si| masters.get(&si)) {
                    f.text = translate(text, c.col as i64 - *mc as i64, row as i64 - *mr as i64);
                    f.kind = FKind::Normal;
                    f.si = None;
                    f.reference = None;
                    c.raw = None;
                }
            }
        }
    }

    fn set(
        &mut self,
        styles: &mut Styles,
        has_styles: bool,
        date1904: bool,
        strings: &[String],
        (col, row): (u32, u32),
        value: &str,
    ) -> Result<(), String> {
        // 改掉共享公式主格之前先展开子格。
        let master_si = self
            .rows
            .iter()
            .find(|r| r.r == row)
            .and_then(|r| r.cells.iter().find(|c| c.col == col))
            .and_then(|c| c.f.as_ref())
            .filter(|f| f.kind == FKind::Shared && !f.text.is_empty())
            .and_then(|f| f.si);
        if let Some(si) = master_si {
            self.expand_shared(Some(si));
        }
        let at = match self.rows.binary_search_by_key(&row, |r| r.r) {
            Ok(i) => i,
            Err(i) => {
                self.rows.insert(
                    i,
                    Row {
                        r: row,
                        ..Row::default()
                    },
                );
                i
            }
        };
        let style = self.new_cell_style(&self.rows[at], col);
        let pfx = self.pfx.clone();
        let r = &mut self.rows[at];
        let ci = match r.cells.binary_search_by_key(&col, |c| c.col) {
            Ok(i) => i,
            Err(i) => {
                r.cells.insert(
                    i,
                    Cell {
                        col,
                        s: style,
                        t: None,
                        other: String::new(),
                        f: None,
                        v: None,
                        is_raw: None,
                        rest: String::new(),
                        raw: None,
                    },
                );
                i
            }
        };
        let c = &mut r.cells[ci];
        let was_text = matches!(c.t.as_deref(), Some("s" | "inlineStr" | "str"));
        let old = match c.t.as_deref() {
            Some("s") => {
                c.v.as_deref()
                    .and_then(|v| v.trim().parse::<usize>().ok())
                    .and_then(|i| strings.get(i))
                    .cloned()
            }
            Some("inlineStr") => c.is_raw.as_deref().map(t_text),
            _ => None,
        };
        let v = typed(
            value,
            old.as_deref(),
            was_text,
            styles.is_date(c.s),
            date1904,
        )?;
        fill(c, styles, has_styles, v, &pfx);
        self.changed = true;
        Ok(())
    }

    /// 在指定位置后插行并继承上一行样式。
    fn insert_rows(
        &mut self,
        styles: &mut Styles,
        has_styles: bool,
        date1904: bool,
        after: u32,
        rows: &[Vec<String>],
        cancel: Option<&Cancel>,
    ) -> Result<(), String> {
        let count = rows.len() as u32;
        if self
            .rows
            .last()
            .is_some_and(|row| row.r > after && row.r > MAX_ROW - count)
        {
            return Err("新增行会把现有数据移出 Excel 的行数上限".into());
        }
        let model = self.rows.iter().find(|r| r.r == after).cloned();
        self.move_rows(Move::Insert { after, count }, cancel)?;
        let at = self.rows.partition_point(|r| r.r <= after);
        for (k, values) in rows.iter().enumerate() {
            check_cancel(cancel)?;
            let number = after + k as u32 + 1;
            let mut row = Row {
                r: number,
                attrs: model.as_ref().map(|m| m.attrs.clone()).unwrap_or_default(),
                cells: vec![],
            };
            let width = values.len() as u32;
            for col in 1..=width.max(
                model
                    .as_ref()
                    .and_then(|m| m.cells.last().map(|c| c.col))
                    .unwrap_or(0),
            ) {
                let value = values.get(col as usize - 1).map_or("", |v| v.as_str());
                let s = model
                    .as_ref()
                    .and_then(|m| m.cells.iter().find(|c| c.col == col))
                    .and_then(|c| c.s);
                if s.is_none() && value.trim().is_empty() {
                    continue;
                }
                let mut c = Cell {
                    col,
                    s,
                    t: None,
                    other: String::new(),
                    f: None,
                    v: None,
                    is_raw: None,
                    rest: String::new(),
                    raw: None,
                };
                let v = typed(value, None, false, styles.is_date(s), date1904)?;
                fill(&mut c, styles, has_styles, v, &self.pfx.clone());
                row.cells.push(c);
            }
            self.rows.insert(at + k, row);
        }
        self.changed = true;
        Ok(())
    }

    /// 平移行号以及工作表内与行绑定的范围。
    fn move_rows(&mut self, m: Move, cancel: Option<&Cancel>) -> Result<(), String> {
        self.expand_shared(None);
        if let Move::Delete { row } = m {
            self.rows.retain(|r| r.r != row);
        }
        for r in &mut self.rows {
            check_cancel(cancel)?;
            if let Some(n) = m.one(r.r)
                && n != r.r
            {
                r.r = n;
                for c in &mut r.cells {
                    c.raw = None;
                }
            }
            for c in &mut r.cells {
                if let Some(f) =
                    c.f.as_mut()
                        .filter(|f| f.kind == FKind::Array || f.kind == FKind::Table)
                    && let Some(reference) = &f.reference
                {
                    check_range_bounds(reference, m)?;
                    if let Some(moved) = moved_sqref(reference, m) {
                        f.reference = Some(moved);
                        c.raw = None;
                    }
                }
            }
        }
        if self
            .merged
            .iter()
            .any(|(_, first, _, last)| m.span(*first, *last).is_some_and(|(_, row)| row > MAX_ROW))
        {
            return Err("新增行会把合并范围移出 Excel 的行数上限".into());
        }
        self.merged = self
            .merged
            .iter()
            .filter_map(|(a, b, c, d)| m.span(*b, *d).map(|(x, y)| (*a, x, *c, y)))
            .collect();
        self.tail = moved_tail(&self.tail, &self.name, m)?;
        self.changed = true;
        Ok(())
    }

    fn formulas_moved(
        &mut self,
        sheet: &str,
        m: Move,
        cancel: Option<&Cancel>,
    ) -> Result<(), String> {
        let needs_expanding = self.name == sheet
            || self.rows.iter().any(|r| {
                r.cells.iter().any(|c| {
                    c.f.as_ref()
                        .is_some_and(|f| f.kind == FKind::Shared && f.text.contains(sheet))
                })
            });
        if needs_expanding {
            self.expand_shared(None);
        }
        let here = self.name.clone();
        let insert = match m {
            Move::Insert { after, count } if here == sheet => Some((after, count)),
            _ => None,
        };
        for r in &mut self.rows {
            check_cancel(cancel)?;
            for c in &mut r.cells {
                let Some(f) = c.f.as_mut() else { continue };
                if f.text.is_empty() {
                    continue;
                }
                let mut new = moved_formula(&f.text, &here, sheet, m)?;
                if let Some((after, count)) =
                    insert.filter(|(after, _)| grows(&f.text, &here, r.r, *after))
                {
                    new = grown_formula(&new, &here, r.r, after, count);
                }
                if new != f.text {
                    f.text = new;
                    c.raw = None;
                    self.changed = true;
                }
            }
        }
        Ok(())
    }

    fn xml(&self) -> String {
        let p = &self.pfx;
        let mut out =
            String::with_capacity(self.head.len() + self.tail.len() + self.rows.len() * 64);
        let (mut first, mut last_col, mut last_row, mut first_row) = (MAX_COL, 0, 0, 0);
        let mut body = String::new();
        for r in &self.rows {
            if !r.cells.is_empty() {
                first_row = if first_row == 0 { r.r } else { first_row };
                last_row = r.r;
                first = first.min(r.cells[0].col);
                last_col = last_col.max(r.cells[r.cells.len() - 1].col);
            }
            body.push_str(&format!("<{p}row r=\"{}\"{}", r.r, r.attrs));
            if r.cells.is_empty() {
                body.push_str("/>");
                continue;
            }
            body.push('>');
            for c in &r.cells {
                match &c.raw {
                    Some(raw) => body.push_str(raw),
                    None => body.push_str(&cell_xml(p, r.r, c)),
                }
            }
            body.push_str(&format!("</{p}row>"));
        }
        // 已使用范围。
        let head = if first_row > 0 {
            with_dimension(
                &self.head,
                &format!(
                    "{}{first_row}:{}{last_row}",
                    col_name(first),
                    col_name(last_col)
                ),
            )
        } else {
            self.head.clone()
        };
        out.push_str(&head);
        out.push_str(&body);
        out.push_str(&self.tail);
        out
    }
}

fn cell_xml(p: &str, row: u32, c: &Cell) -> String {
    let mut out = format!("<{p}c r=\"{}{row}\"", col_name(c.col));
    if let Some(s) = c.s {
        out.push_str(&format!(" s=\"{s}\""));
    }
    if let Some(t) = &c.t {
        out.push_str(&format!(" t=\"{t}\""));
    }
    out.push_str(&c.other);
    let mut inner = String::new();
    if let Some(f) = &c.f {
        inner.push_str(&format!("<{p}f"));
        match f.kind {
            FKind::Shared => inner.push_str(" t=\"shared\""),
            FKind::Array => inner.push_str(" t=\"array\""),
            FKind::Table => inner.push_str(" t=\"dataTable\""),
            FKind::Normal => {}
        }
        if let Some(reference) = &f.reference {
            inner.push_str(&format!(" ref=\"{}\"", esc_attr(reference)));
        }
        if let Some(si) = f.si {
            inner.push_str(&format!(" si=\"{si}\""));
        }
        inner.push_str(&f.attrs);
        if f.text.is_empty() {
            inner.push_str("/>");
        } else {
            inner.push_str(&format!(">{}</{p}f>", esc(&f.text)));
        }
    }
    if let Some(v) = &c.v {
        inner.push_str(&format!("<{p}v>{v}</{p}v>"));
    }
    if let Some(is) = &c.is_raw {
        inner.push_str(&format!("<{p}is>{is}</{p}is>"));
    }
    inner.push_str(&c.rest);
    if inner.is_empty() {
        out.push_str("/>");
    } else {
        out.push_str(&format!(">{inner}</{p}c>"));
    }
    out
}

fn with_dimension(head: &str, range: &str) -> String {
    let Some(at) = head.find("dimension ") else {
        return head.to_string();
    };
    let Some(open) = head[at..].find("ref=\"").map(|i| at + i + 5) else {
        return head.to_string();
    };
    let Some(close) = head[open..].find('"').map(|i| open + i) else {
        return head.to_string();
    };
    format!("{}{range}{}", &head[..open], &head[close..])
}

/// 读取 sheetData 尾部，从结束标签开始。
fn tail_reader(tail: &str) -> Reader<&[u8]> {
    let mut r = Reader::from_str(tail);
    r.config_mut().allow_unmatched_ends = true;
    r
}

/// sheetData 后带行引用的元素和属性。
const POINTING: &[(&str, &str)] = &[
    ("mergeCell", "ref"),
    ("conditionalFormatting", "sqref"),
    ("dataValidation", "sqref"),
    ("hyperlink", "ref"),
    ("autoFilter", "ref"),
    ("sortState", "ref"),
    ("sortCondition", "ref"),
];

/// 移动后是否会留下无范围的元素。
fn vanishes(tail: &str, m: Move) -> bool {
    let mut r = tail_reader(tail);
    loop {
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) => {
                if let Some((_, key)) = POINTING.iter().find(|(n, _)| *n == e.local_name().as_ref())
                    && attr(&e, key).is_some_and(|v| moved_sqref(&v, m).is_none())
                {
                    return true;
                }
            }
            Ok(Event::Eof) | Err(_) => return false,
            _ => {}
        }
    }
}

/// 平移尾部元素的引用属性及规则公式。
fn moved_tail(tail: &str, sheet: &str, m: Move) -> Result<String, String> {
    let mut patches: Vec<(usize, usize, String)> = vec![];
    let mut r = tail_reader(tail);
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) => {
                let name = e.local_name().as_ref().to_string();
                if let Some((_, key)) = POINTING.iter().find(|(n, _)| *n == name.as_str())
                    && let Some(old) = attr(&e, key)
                {
                    check_range_bounds(&old, m)?;
                    if let Some(new) = moved_sqref(&old, m) {
                        let end = r.buffer_position() as usize;
                        let raw = &tail[at..end];
                        if let Some((a, b)) = attribute_value(raw, key) {
                            patches.push((at + a, at + b, esc_attr(&new)));
                        }
                    }
                }
                if matches!(name.as_str(), "formula" | "formula1" | "formula2") {
                    // 自闭合元素没有公式文字。
                    if tail[at..r.buffer_position() as usize].ends_with("/>") {
                        continue;
                    }
                    let end = e.to_end().into_owned();
                    let span = r.read_to_end(end.name()).map_err(|_| bad())?;
                    let (a, b) = (span.start as usize, span.end as usize);
                    let new = moved_formula(&unesc(&tail[a..b]), sheet, sheet, m)?;
                    patches.push((a, b, esc(&new)));
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => return Err(bad()),
            _ => {}
        }
    }
    patches.sort_by_key(|p| std::cmp::Reverse(p.0));
    let mut out = tail.to_string();
    for (a, b, t) in patches {
        out.replace_range(a..b, &t);
    }
    Ok(out)
}

/// 平移定义名称对工作表的引用。
fn moved_names(workbook: &str, sheet: &str, m: Move) -> Result<String, String> {
    let mut patches = vec![];
    let mut r = Reader::from_str(workbook);
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if e.local_name().as_ref() == "definedName" => {
                let end = e.to_end().into_owned();
                let span = r.read_to_end(end.name()).map_err(|_| bad())?;
                let (a, b) = (span.start as usize, span.end as usize);
                let new = moved_formula(&unesc(&workbook[a..b]), "", sheet, m)?;
                patches.push((a, b, esc(&new)));
            }
            Ok(Event::Eof) => break,
            Err(_) => return Err(bad()),
            _ => {}
        }
    }
    let mut out = workbook.to_string();
    for (a, b, t) in patches.into_iter().rev() {
        out.replace_range(a..b, &t);
    }
    Ok(out)
}

fn attribute_value(tag: &str, key: &str) -> Option<(usize, usize)> {
    for (index, _) in tag.match_indices(key) {
        if index == 0 || !tag.as_bytes()[index - 1].is_ascii_whitespace() {
            continue;
        }
        let rest = tag[index + key.len()..].trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(quote @ ('"' | '\'')) = rest.chars().next() else {
            continue;
        };
        let start = tag.len() - rest.len() + 1;
        let end = tag[start..].find(quote)? + start;
        return Some((start, end));
    }
    None
}

/// 要求 Excel 打开时全量重算。
fn with_recalc(workbook: &str) -> String {
    let mut r = Reader::from_str(workbook);
    // calcPr 按工作簿格式规定的顺序插入。
    let mut after = None;
    let mut pfx = String::new();
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) if e.local_name().as_ref() == "calcPr" => {
                let end = r.buffer_position() as usize;
                let tag = &workbook[at..end];
                if let Some((a, b)) = attribute_value(tag, "fullCalcOnLoad") {
                    if matches!(&tag[a..b], "1" | "true") {
                        return workbook.to_owned();
                    }
                    let mut result = workbook.to_owned();
                    result.replace_range(at + a..at + b, "1");
                    return result;
                }
                let close = if tag.ends_with("/>") {
                    end - 2
                } else {
                    end - 1
                };
                return format!(
                    "{} fullCalcOnLoad=\"1\"{}",
                    &workbook[..close],
                    &workbook[close..]
                );
            }
            Ok(Event::End(e))
                if matches!(
                    e.local_name().as_ref(),
                    "sheets" | "externalReferences" | "definedNames" | "functionGroups"
                ) =>
            {
                after = Some(r.buffer_position() as usize);
                pfx = e
                    .name()
                    .as_ref()
                    .rsplit_once(':')
                    .map_or(String::new(), |(p, _)| format!("{p}:"));
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    match after {
        Some(at) => format!(
            "{}<{pfx}calcPr fullCalcOnLoad=\"1\"/>{}",
            &workbook[..at],
            &workbook[at..]
        ),
        None => workbook.to_string(),
    }
}

/// 只移除计算链的关系和内容类型。
fn without_calc_chain(xml: &str) -> Result<Option<String>, String> {
    let mut reader = Reader::from_str(xml);
    let mut remove = Vec::new();
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event().map_err(|_| bad())?;
        let e = match &event {
            Event::Start(e) | Event::Empty(e) => e,
            Event::Eof => break,
            _ => continue,
        };
        let is_chain = match e.local_name().as_ref() {
            "Relationship" => attr(e, "Type").is_some_and(|ty| ty.ends_with("/calcChain")),
            "Override" => attr(e, "PartName").as_deref() == Some("/xl/calcChain.xml"),
            _ => false,
        };
        if is_chain {
            if matches!(event, Event::Start(_)) {
                reader.read_to_end(e.name()).map_err(|_| bad())?;
            }
            remove.push(start..reader.buffer_position() as usize);
        }
    }
    if remove.is_empty() {
        return Ok(None);
    }
    let mut output = xml.to_string();
    for span in remove.into_iter().rev() {
        output.replace_range(span, "");
    }
    Ok(Some(output))
}

/// 按选定操作输出工作簿。
#[cfg(test)]
fn apply(data: &[u8], ops: &[Op]) -> Result<Vec<u8>, String> {
    apply_edits(data, Workbook::open(data, None)?, ops, None, false).map(Option::unwrap)
}

fn apply_edits(
    data: &[u8],
    mut book: Workbook,
    ops: &[Op],
    cancel: Option<&Cancel>,
    check_only: bool,
) -> Result<Option<Vec<u8>>, String> {
    let mut workbook = part(data, WORKBOOK)?.ok_or_else(bad)?;
    let (date1904, has_styles) = (book.date1904, book.has_styles);
    let strings = std::mem::take(&mut book.strings);
    // 先按原行号修改格子。
    for op in ops {
        check_cancel(cancel)?;
        if let Op::Cell { sheet, cell, value } = op {
            let i = book.sheet_index(sheet)?;
            let (col, row) = parse_addr(cell).ok_or_else(|| format!("「{cell}」不是格子的位置"))?;
            let styles = &mut book.styles;
            book.sheets[i].set(styles, has_styles, date1904, &strings, (col, row), value)?;
        }
    }
    // 再从下向上增删行，避免上方位置改变。
    let mut moves: Vec<&Op> = ops
        .iter()
        .filter(|o| !matches!(o, Op::Cell { .. }))
        .collect();
    let place = |o: &Op| match o {
        Op::AddRows { after, .. } => (*after, 1),
        Op::DeleteRow { row, .. } => (*row, 0),
        Op::Cell { .. } => (0, 0),
    };
    moves.sort_by_key(|o| std::cmp::Reverse(place(o)));
    for op in moves {
        check_cancel(cancel)?;
        let (sheet, m) = match op {
            Op::AddRows { sheet, after, rows } => (
                sheet,
                Move::Insert {
                    after: *after,
                    count: rows.len() as u32,
                },
            ),
            Op::DeleteRow { sheet, row } => (sheet, Move::Delete { row: *row }),
            Op::Cell { .. } => continue,
        };
        let i = book.sheet_index(sheet)?;
        let name = book.sheets[i].name.clone();
        if !book.sheets[i].fixed.is_empty() {
            return Err(format!(
                "表「{name}」有{}，加行删行会错位",
                book.sheets[i].fixed.join("、")
            ));
        }
        for other in book.sheets.iter_mut() {
            other.formulas_moved(&name, m, cancel)?;
        }
        match op {
            Op::AddRows { after, rows, .. } => {
                let styles = &mut book.styles;
                book.sheets[i].insert_rows(styles, has_styles, date1904, *after, rows, cancel)?;
            }
            _ => book.sheets[i].move_rows(m, cancel)?,
        }
        workbook = moved_names(&workbook, &name, m)?;
    }
    if check_only {
        return Ok(None);
    }
    workbook = with_recalc(&workbook);
    let changed: HashMap<String, String> = book
        .sheets
        .iter()
        .filter(|s| s.changed)
        .map(|s| (s.part.clone(), s.xml()))
        .collect();
    let styles_xml = if book.styles.xfs.len() > book.styles.read {
        part(data, STYLES)?.map(|x| with_new_xfs(&x, &book.styles))
    } else {
        None
    };
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|_| bad())?;
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for i in 0..zip.len() {
        check_cancel(cancel)?;
        let name = zip
            .name_for_index(i)
            .ok_or_else(bad)?
            .map_err(|_| bad())?
            .to_string();
        let new: Option<String> = match name.as_str() {
            CALC_CHAIN => continue,
            WORKBOOK => Some(workbook.clone()),
            WORKBOOK_RELS | CONTENT_TYPES => match part(data, &name)? {
                Some(xml) => without_calc_chain(&xml)?,
                None => None,
            },
            STYLES => styles_xml.clone(),
            n => changed.get(n).cloned(),
        };
        match new {
            Some(text) => {
                w.start_file(name, opts).map_err(|e| e.to_string())?;
                w.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
            }
            None => {
                let f = zip.by_index_raw(i).map_err(|_| bad())?;
                w.raw_copy_file(f).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(Some(w.finish().map_err(|e| e.to_string())?.into_inner()))
}

fn with_new_xfs(xml: &str, styles: &Styles) -> String {
    let added: String = styles.xfs[styles.read..]
        .iter()
        .map(|x| x.1.as_str())
        .collect();
    let Some(close) = xml
        .find("</cellXfs>")
        .or_else(|| xml.find(":cellXfs>").and_then(|i| xml[..i].rfind("</")))
    else {
        return xml.to_string();
    };
    let mut out = format!("{}{added}{}", &xml[..close], &xml[close..]);
    if let Some(at) = out.find("cellXfs ")
        && let Some(c) = out[at..].find("count=\"").map(|i| at + i + 7)
        && let Some(e) = out[c..].find('"').map(|i| c + i)
    {
        out.replace_range(c..e, &styles.xfs.len().to_string());
    }
    out
}

/// 去掉 Excel 禁用的表名字符并处理重名。
pub(super) fn clean_sheets(sheets: Vec<NewSheet>) -> Vec<NewSheet> {
    let mut seen = std::collections::HashSet::new();
    sheets
        .into_iter()
        .enumerate()
        .map(|(i, s)| {
            let clean: String = s
                .name
                .chars()
                .map(|c| {
                    if ":\\/?*[]".contains(c) || c.is_control() {
                        ' '
                    } else {
                        c
                    }
                })
                .collect();
            let clean = clean
                .trim()
                .trim_matches('\'')
                .trim()
                .chars()
                .take(28)
                .collect::<String>();
            let base = if clean.is_empty() {
                format!("Sheet{}", i + 1)
            } else {
                clean
            };
            let mut name = base.clone();
            let mut k = 2;
            while !seen.insert(name.to_lowercase()) {
                let suffix = format!(" {k}");
                let prefix: String = base.chars().take(31 - suffix.len()).collect();
                name = format!("{prefix}{suffix}");
                k += 1;
            }
            NewSheet { name, rows: s.rows }
        })
        .collect()
}

const NEW_STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="2"><font><sz val="12"/><name val="PingFang SC"/></font><font><b/><sz val="12"/><name val="PingFang SC"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="4"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/><xf numFmtId="14" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/><xf numFmtId="10" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/></cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#;

fn text_width(s: &str) -> f64 {
    s.chars()
        .map(|c| if c.is_ascii() { 1.0 } else { 2.0 })
        .sum::<f64>()
        .clamp(6.0, 60.0)
        + 2.0
}

/// 按格子类型生成工作簿，第一行加粗。
fn new_xlsx(sheets: &[NewSheet], cancel: Option<&Cancel>) -> Result<Vec<u8>, String> {
    if sheets.is_empty() || sheets.iter().all(|s| s.rows.is_empty()) {
        return Err("没有内容".into());
    }
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let mut put = |name: &str, text: &str| -> Result<(), String> {
        w.start_file(name, opts).map_err(|e| e.to_string())?;
        w.write_all(text.as_bytes()).map_err(|e| e.to_string())
    };
    let overrides: String = (1..=sheets.len()).map(|i| format!(r#"<Override PartName="/xl/worksheets/sheet{i}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#)).collect();
    put(
        CONTENT_TYPES,
        &format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>{overrides}</Types>"#
        ),
    )?;
    put(
        "_rels/.rels",
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
    )?;
    let list: String = sheets
        .iter()
        .enumerate()
        .map(|(i, s)| {
            format!(
                r#"<sheet name="{}" sheetId="{}" r:id="rId{}"/>"#,
                esc_attr(&s.name),
                i + 1,
                i + 1
            )
        })
        .collect();
    put(
        WORKBOOK,
        &format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>{list}</sheets><calcPr fullCalcOnLoad="1"/></workbook>"#
        ),
    )?;
    let rels: String = (1..=sheets.len()).map(|i| format!(r#"<Relationship Id="rId{i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{i}.xml"/>"#)).collect();
    put(
        WORKBOOK_RELS,
        &format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rels}<Relationship Id="rId{}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#,
            sheets.len() + 1
        ),
    )?;
    put(STYLES, NEW_STYLES)?;
    for (i, s) in sheets.iter().enumerate() {
        let mut body = String::new();
        let mut widths: Vec<f64> = vec![];
        if s.rows.len() > MAX_ROW as usize {
            return Err("超出了 Excel 的行数".into());
        }
        for (ri, row) in s.rows.iter().enumerate() {
            check_cancel(cancel)?;
            if row.len() > MAX_COL as usize {
                return Err("超出了 Excel 的列数".into());
            }
            let n = ri as u32 + 1;
            body.push_str(&format!("<row r=\"{n}\">"));
            for (ci, value) in row.iter().enumerate() {
                let col = ci as u32 + 1;
                if widths.len() <= ci {
                    widths.resize(ci + 1, 6.0);
                }
                widths[ci] = widths[ci].max(text_width(value));
                let v = typed(value, None, false, false, false)?;
                if v == Typed::Empty {
                    continue;
                }
                let s = match (&v, ri) {
                    (_, 0) => Some(1),
                    (Typed::Date(_), _) => Some(2),
                    (Typed::Percent(_), _) => Some(3),
                    _ => None,
                };
                let mut c = Cell {
                    col,
                    s,
                    t: None,
                    other: String::new(),
                    f: None,
                    v: None,
                    is_raw: None,
                    rest: String::new(),
                    raw: None,
                };
                let mut none = Styles::default();
                fill(&mut c, &mut none, false, v, "");
                body.push_str(&cell_xml("", n, &c));
            }
            body.push_str("</row>");
        }
        let cols = if widths.is_empty() {
            String::new()
        } else {
            format!(
                "<cols>{}</cols>",
                widths
                    .iter()
                    .enumerate()
                    .map(|(k, w)| format!(
                        r#"<col min="{0}" max="{0}" width="{1:.1}" customWidth="1"/>"#,
                        k + 1,
                        w
                    ))
                    .collect::<String>()
            )
        };
        put(
            &format!("xl/worksheets/sheet{}.xml", i + 1),
            &format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">{cols}<sheetData>{body}</sheetData></worksheet>"#
            ),
        )?;
    }
    Ok(w.finish().map_err(|e| e.to_string())?.into_inner())
}

/// 用 Markdown 预览每张表的前几行。
fn preview(sheets: &[NewSheet]) -> String {
    const ROWS: usize = 30;
    sheets
        .iter()
        .map(|s| {
            let width = s.rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
            let line = |r: &[String]| {
                format!(
                    "| {} |",
                    (0..width)
                        .map(|i| r
                            .get(i)
                            .map_or("", |v| v.as_str())
                            .replace('|', "\\|")
                            .replace('\n', " "))
                        .collect::<Vec<_>>()
                        .join(" | ")
                )
            };
            let mut out = vec![format!("**{}**", s.name), String::new()];
            if let Some(h) = s.rows.first() {
                out.push(line(h));
                out.push(format!("|{}", " --- |".repeat(width)));
            }
            out.extend(s.rows.iter().skip(1).take(ROWS).map(|r| line(r)));
            if s.rows.len() > ROWS + 1 {
                out.push(String::new());
                out.push(format!("……还有 {} 行", s.rows.len() - ROWS - 1));
            }
            out.join("\n")
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use calamine::{Data, Reader as _};

    fn zipped(parts: &[(&str, &str)]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, text) in parts {
            w.start_file(*name, opts).unwrap();
            w.write_all(text.as_bytes()).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    const BASELINE_INPUT: &[u8] = include_bytes!("../tests/fixtures/edit/edit-input.xlsx");

    fn sample_xlsx() -> Vec<u8> {
        BASELINE_INPUT.to_vec()
    }

    #[test]
    fn pomelo_byte_baseline() {
        let data = BASELINE_INPUT;
        let book = Workbook::open(data, None).unwrap();
        let op_rows = vec![vec![
            "水费".into(),
            "60".into(),
            "2026-10-20".into(),
            "=B5*2".into(),
        ]];
        let ops = [
            book.plan_cell("预算 表", "B3", "3200").unwrap().op,
            book.plan_cell("预算 表", "F3", "2026-12-25").unwrap().op,
            book.plan_cell("预算 表", "A5", "宽带 <100M> & 电话")
                .unwrap()
                .op,
            book.plan_cell("预算 表", "F4", "=XLOOKUP(A3,A3:A5,B3:B5)")
                .unwrap()
                .op,
            book.plan_add("预算 表", 4, &op_rows).unwrap().op,
            book.plan_delete("预算 表", 3).unwrap().op,
        ];
        assert!(
            apply(data, &ops).unwrap() == include_bytes!("../tests/fixtures/edit/edit-output.xlsx")
        );

        let sheets = vec![NewSheet {
            name: "十月开销".into(),
            rows: vec![
                vec![
                    "项目".into(),
                    "金额".into(),
                    "日期".into(),
                    "比例".into(),
                    "两倍".into(),
                ],
                vec![
                    "房租".into(),
                    "3000".into(),
                    "2026-10-01".into(),
                    "12.5%".into(),
                    "=B2*2".into(),
                ],
                vec!["编号".into(), "'007".into()],
            ],
        }];
        let made = create(&sheets, None).unwrap().bytes.unwrap();
        assert!(made == include_bytes!("../tests/fixtures/edit/create-output.xlsx"));
    }

    #[test]
    fn public_edit_matches_pomelo_bytes() {
        use crate::edit::{AddRows, Change, DeleteRows};

        let request = Edit {
            changes: vec![
                Change {
                    sheet: "预算 表".into(),
                    cell: "B3".into(),
                    value: "3200".into(),
                },
                Change {
                    sheet: "预算 表".into(),
                    cell: "F3".into(),
                    value: "2026-12-25".into(),
                },
            ],
            add_rows: vec![AddRows {
                sheet: "预算 表".into(),
                after: 5,
                rows: vec![vec!["物业费".into(), "150".into()]],
            }],
            delete_rows: vec![DeleteRows {
                sheet: "预算 表".into(),
                rows: vec![4],
            }],
            check_only: false,
        };
        let report =
            crate::edit::edit(BASELINE_INPUT, &crate::Open::new("预算.xlsx"), &request).unwrap();
        assert!(report.rejected.is_empty());
        assert!(
            report.bytes.unwrap()
                == include_bytes!("../tests/fixtures/edit/public-edit-output.xlsx")
        );
    }

    #[test]
    fn preview_refusal_and_cancellation_return_no_bytes() {
        use crate::edit::{AddRows, Change, DeleteRows};

        let data = BASELINE_INPUT;
        let mut request = Edit {
            changes: vec![Change {
                sheet: "预算 表".into(),
                cell: "B3".into(),
                value: "3200".into(),
            }],
            add_rows: vec![AddRows {
                sheet: "预算 表".into(),
                after: 5,
                rows: vec![vec!["物业费".into()]],
            }],
            check_only: true,
            ..Edit::default()
        };
        let result = edit(data, &request, None).unwrap();
        assert!(result.bytes.is_none() && result.rejected.is_empty());
        assert!(result.preview[0].contains("3000 → 3200"));
        assert!(result.warnings[0].contains("范围会扩进新行"));

        request.check_only = false;
        request.delete_rows.push(DeleteRows {
            sheet: "预算 表".into(),
            rows: vec![3],
        });
        let result = edit(data, &request, None).unwrap();
        assert!(result.bytes.is_none() && result.rejected[0].contains("删除清单"));

        let cancel = Cancel::new();
        cancel.cancel();
        assert!(matches!(
            edit(data, &request, Some(&cancel)),
            Err(Error::Cancelled)
        ));
        assert!(matches!(create(&[], Some(&cancel)), Err(Error::Cancelled)));
    }

    #[test]
    fn row_overflow_is_refused_even_in_preview() {
        use crate::edit::AddRows;

        let made = new_xlsx(
            &[NewSheet {
                name: "边界".into(),
                rows: vec![vec!["末行文字".into()]],
            }],
            None,
        )
        .unwrap();
        let mut source = zip::ZipArchive::new(std::io::Cursor::new(made)).unwrap();
        let mut target = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for i in 0..source.len() {
            let name = source.name_for_index(i).unwrap().unwrap().into_owned();
            let mut member = source.by_index(i).unwrap();
            if name.ends_with("/sheet1.xml") {
                let mut xml = String::new();
                member.read_to_string(&mut xml).unwrap();
                let xml = xml
                    .replace("r=\"1\"", "r=\"1048576\"")
                    .replace("r=\"A1\"", "r=\"A1048576\"");
                target
                    .start_file(&name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                target.write_all(xml.as_bytes()).unwrap();
            } else {
                target.raw_copy_file(member).unwrap();
            }
        }
        let data = target.finish().unwrap().into_inner();
        let result = edit(
            &data,
            &Edit {
                add_rows: vec![AddRows {
                    sheet: "边界".into(),
                    after: 0,
                    rows: vec![vec!["首行".into()]],
                }],
                check_only: true,
                ..Edit::default()
            },
            None,
        )
        .unwrap();
        assert!(result.bytes.is_none() && result.rejected[0].contains("移出 Excel 的行数上限"));
        assert!(
            moved_formula(
                "SUM(A1048576)",
                "边界",
                "边界",
                Move::Insert { after: 0, count: 1 }
            )
            .unwrap_err()
            .contains("行数上限")
        );
    }

    #[test]
    fn macro_part_is_preserved_in_xlsm() {
        use crate::edit::Change;

        let mut source = zip::ZipArchive::new(std::io::Cursor::new(BASELINE_INPUT)).unwrap();
        let mut target = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for i in 0..source.len() {
            let name = source.name_for_index(i).unwrap().unwrap().into_owned();
            let mut member = source.by_index(i).unwrap();
            if matches!(name.as_str(), CONTENT_TYPES | WORKBOOK_RELS) {
                let mut xml = String::new();
                member.read_to_string(&mut xml).unwrap();
                let xml = if name == CONTENT_TYPES {
                    xml.replace("spreadsheetml.sheet.main+xml", "ms-excel.sheet.macroEnabled.main+xml")
                        .replace("</Types>", "<Override PartName=\"/xl/vbaProject.bin\" ContentType=\"application/vnd.ms-office.vbaProject\"/></Types>")
                } else {
                    xml.replace("</Relationships>", "<Relationship Id=\"rId99\" Type=\"http://schemas.microsoft.com/office/2006/relationships/vbaProject\" Target=\"vbaProject.bin\"/></Relationships>")
                };
                target.start_file(&name, options).unwrap();
                target.write_all(xml.as_bytes()).unwrap();
            } else {
                target.raw_copy_file(member).unwrap();
            }
        }
        let macro_part = [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1, 0xff, 0];
        target.start_file("xl/vbaProject.bin", options).unwrap();
        target.write_all(&macro_part).unwrap();
        let data = target.finish().unwrap().into_inner();
        let open = crate::Open::new("预算.xlsm");
        assert_eq!(
            crate::Book::open(&data, &open).unwrap().format,
            crate::Format::Xlsm
        );
        let result = crate::edit::edit(
            &data,
            &open,
            &Edit {
                changes: vec![Change {
                    sheet: "预算 表".into(),
                    cell: "B3".into(),
                    value: "3200".into(),
                }],
                ..Edit::default()
            },
        )
        .unwrap();
        let output = result.bytes.unwrap();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&output)).unwrap();
        let mut vba = Vec::new();
        archive
            .by_name("xl/vbaProject.bin")
            .unwrap()
            .read_to_end(&mut vba)
            .unwrap();
        assert_eq!(vba, macro_part);
        assert!(
            part(&output, CONTENT_TYPES)
                .unwrap()
                .unwrap()
                .contains("macroEnabled.main+xml")
        );
        assert!(
            part(&output, WORKBOOK_RELS)
                .unwrap()
                .unwrap()
                .contains("vbaProject.bin")
        );
    }

    /// A sheet as calamine (another reader) sees it: values by (row, col), 1-based.
    fn sheet_of(data: &[u8], name: &str) -> calamine::Range<Data> {
        let mut wb =
            calamine::open_workbook_auto_from_rs(std::io::Cursor::new(data.to_vec())).unwrap();
        wb.worksheet_range(name).unwrap()
    }

    fn value(r: &calamine::Range<Data>, row: u32, col: u32) -> Data {
        r.get_value((row - 1, col - 1))
            .cloned()
            .unwrap_or(Data::Empty)
    }

    fn formula_of_cell(data: &[u8], name: &str, addr: &str) -> String {
        let mut wb =
            calamine::open_workbook_auto_from_rs(std::io::Cursor::new(data.to_vec())).unwrap();
        let (c, r) = parse_addr(addr).unwrap();
        wb.worksheet_formula(name)
            .unwrap()
            .get_value((r - 1, c - 1))
            .cloned()
            .unwrap_or_default()
    }

    #[test]
    fn cells_change_keeping_everything_else() {
        let data = sample_xlsx();
        let b = Workbook::open(&data, None).unwrap();
        // numbers, a date in a date cell, a percent, text, a formula, emptied, a code that stays text, a new cell
        let ops: Vec<Op> = [
            ("B3", "3200"),
            ("C4", "2026-11-05"),
            ("E3", "20%"),
            ("A5", "宽带 <100M> & 电话"),
            ("B5", "=B4+1"),
            ("B4", ""),
            ("E4", "008"),
            ("G9", "新的"),
        ]
        .iter()
        .map(|(c, v)| b.plan_cell("预算 表", c, v).unwrap().op)
        .collect();
        let out = apply(&data, &ops).unwrap();
        let r = sheet_of(&out, "预算 表");
        assert_eq!(value(&r, 3, 2), Data::Float(3200.0));
        assert_eq!(value(&r, 3, 5), Data::Float(0.2));
        assert_eq!(value(&r, 5, 1), Data::String("宽带 <100M> & 电话".into()));
        assert_eq!(value(&r, 4, 5), Data::String("008".into()));
        assert_eq!(value(&r, 9, 7), Data::String("新的".into()));
        assert_eq!(value(&r, 4, 2), Data::Empty);
        assert_eq!(formula_of_cell(&out, "预算 表", "B5"), "B4+1");
        let again = Workbook::open(&out, None).unwrap();
        let (_, text, _) = again.read_rows("预算 表", 1, 100).unwrap();
        assert!(text.contains("C=2026-11-05"), "{text}"); // read back as a date: the format stayed
        assert!(text.contains("A=合计"), "{text}");
        // untouched: the other sheet's bytes, the strings; a full recalc asked, the calc chain gone
        assert_eq!(
            part(&out, "xl/worksheets/sheet2.xml").unwrap(),
            part(&data, "xl/worksheets/sheet2.xml").unwrap()
        );
        assert_eq!(part(&out, STRINGS).unwrap(), part(&data, STRINGS).unwrap());
        assert!(
            part(&out, WORKBOOK)
                .unwrap()
                .unwrap()
                .contains(r#"<calcPr calcId="191029" fullCalcOnLoad="1"/>"#)
        );
        assert!(part(&out, CALC_CHAIN).unwrap().is_none());
        assert!(
            !part(&out, CONTENT_TYPES)
                .unwrap()
                .unwrap()
                .contains("calcChain")
                && !part(&out, WORKBOOK_RELS)
                    .unwrap()
                    .unwrap()
                    .contains("calcChain")
        );
        // the dimension follows; a row kept its look
        let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap().unwrap();
        assert!(
            xml.contains(r#"<dimension ref="A1:G9"/>"#)
                && xml.contains(
                    r#"<row r="1" ht="20" customHeight="1"><c r="A1" s="1" t="s"><v>0</v></c>"#
                ),
            "{xml}"
        );
    }

    #[test]
    fn a_shared_master_going_keeps_its_children() {
        let data = sample_xlsx();
        let b = Workbook::open(&data, None).unwrap();
        let op = b.plan_cell("预算 表", "D3", "1").unwrap().op;
        let out = apply(&data, &[op]).unwrap();
        assert_eq!(formula_of_cell(&out, "预算 表", "D4"), "B4*2");
        assert_eq!(formula_of_cell(&out, "预算 表", "D5"), "B5*2");
        assert_eq!(value(&sheet_of(&out, "预算 表"), 3, 4), Data::Float(1.0));
    }

    #[test]
    fn a_plain_cell_gets_a_date_or_percent_format() {
        let data = sample_xlsx();
        let b = Workbook::open(&data, None).unwrap();
        let ops = vec![
            b.plan_cell("预算 表", "F3", "2026-12-25").unwrap().op,
            b.plan_cell("预算 表", "F4", "50%").unwrap().op,
            b.plan_cell("预算 表", "C3", "'2026-01-01").unwrap().op,
        ];
        let out = apply(&data, &ops).unwrap();
        let again = Workbook::open(&out, None).unwrap();
        let (_, text, _) = again.read_rows("预算 表", 1, 100).unwrap();
        assert!(
            text.contains("F=2026-12-25")
                && text.contains("F=50%")
                && text.contains("C=2026-01-01"),
            "{text}"
        );
        let styles = part(&out, STYLES).unwrap().unwrap();
        assert!(styles.contains(r#"<cellXfs count="6">"#), "{styles}");
        assert_eq!(
            value(&sheet_of(&out, "预算 表"), 3, 3),
            Data::String("2026-01-01".into())
        );
    }

    #[test]
    fn what_cant_change_is_refused() {
        let b = Workbook::open(&sample_xlsx(), None).unwrap();
        assert!(
            b.plan_cell("预算 表", "B1", "x")
                .unwrap_err()
                .contains("改左上角的 A1")
        );
        assert!(
            b.plan_cell("预算 表", "什么", "x")
                .unwrap_err()
                .contains("不是格子")
        );
        assert!(
            b.plan_cell("预算 表", "B3", "=SUM(A1")
                .unwrap_err()
                .contains("括号")
        );
        assert!(
            b.plan_cell("预算 表", "B3", "=A1+")
                .unwrap_err()
                .contains("没写完")
        );
        assert!(
            b.plan_cell("预算 表", "B3", "=FILTER(A1:A3,B1:B3>0)")
                .unwrap_err()
                .contains("FILTER")
        );
        // a formula on its own cell (the 合计 taken past itself)
        assert!(
            b.plan_cell("预算 表", "B6", "=SUM(B3:B6)")
                .unwrap_err()
                .contains("循环引用")
        );
        assert!(
            b.plan_cell("预算 表", "B6", "=SUM(B3:B5)+'预算 表'!B6")
                .unwrap_err()
                .contains("循环引用")
        );
        assert!(b.plan_cell("预算 表", "B6", "=SUM(B3:B5)+引用!B6").is_ok());
        assert!(b.plan_delete("预算 表", 1).unwrap_err().contains("合并"));
        assert!(b.plan_delete("预算 表", 99).unwrap_err().contains("空的"));
    }

    #[test]
    fn newer_functions_get_excels_name() {
        let data = sample_xlsx();
        let b = Workbook::open(&data, None).unwrap();
        let out = apply(
            &data,
            &[
                b.plan_cell("预算 表", "F3", "=xlookup(A3,A3:A5,B3:B5)")
                    .unwrap()
                    .op,
                b.plan_cell("预算 表", "F4", r#"=IF(A3="XLOOKUP(",1,2)"#)
                    .unwrap()
                    .op,
            ],
        )
        .unwrap();
        let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap().unwrap();
        assert!(
            xml.contains("<f>_xlfn.xlookup(A3,A3:A5,B3:B5)</f>")
                && xml.contains(r#"IF(A3="XLOOKUP(",1,2)"#),
            "{xml}"
        );
        let (_, text, _) = Workbook::open(&out, None)
            .unwrap()
            .read_rows("预算 表", 3, 3)
            .unwrap();
        assert!(text.contains("F==xlookup(A3,A3:A5,B3:B5)"), "{text}");
    }

    #[test]
    fn adding_rows_moves_whats_below() {
        let data = sample_xlsx();
        let b = Workbook::open(&data, None).unwrap();
        let p = b
            .plan_add(
                "预算 表",
                4,
                &[
                    vec![
                        "水费".into(),
                        "60".into(),
                        "2026-10-20".into(),
                        "=B5*2".into(),
                    ],
                    vec!["电费".into(), "70".into()],
                ],
            )
            .unwrap();
        assert_eq!(
            (p.label.as_str(), p.after.as_str()),
            (
                "表「预算 表」第 4 行后加 2 行",
                "水费 | 60 | 2026-10-20 | =B5*2\n电费 | 70"
            )
        );
        let out = apply(&data, &[p.op]).unwrap();
        let r = sheet_of(&out, "预算 表");
        assert_eq!(value(&r, 5, 1), Data::String("水费".into()));
        assert_eq!(value(&r, 6, 2), Data::Float(70.0));
        assert_eq!(value(&r, 7, 1), Data::String("网费".into()));
        assert_eq!(value(&r, 8, 1), Data::String("合计".into()));
        // the new date got the look of the one above; formulas follow, the total's range grew
        let again = Workbook::open(&out, None).unwrap();
        let (_, text, _) = again.read_rows("预算 表", 5, 5).unwrap();
        assert!(text.contains("C=2026-10-20"), "{text}");
        assert_eq!(formula_of_cell(&out, "预算 表", "B8"), "SUM(B3:B7)");
        assert_eq!(formula_of_cell(&out, "预算 表", "D7"), "B7*2");
        assert_eq!(formula_of_cell(&out, "预算 表", "D4"), "B4*2");
        // other sheets and the defined name too; a reference above stays
        assert_eq!(formula_of_cell(&out, "引用", "A1"), "'预算 表'!B8*2");
        assert_eq!(formula_of_cell(&out, "引用", "B1"), "'预算 表'!B4");
        assert!(
            part(&out, WORKBOOK)
                .unwrap()
                .unwrap()
                .contains("'预算 表'!$B$8")
        );
        // conditional format and its rule
        let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap().unwrap();
        assert!(
            xml.contains(r#"sqref="B3:B7""#) && xml.contains("<formula>B3&gt;100</formula>"),
            "{xml}"
        );
        // added right after the last item: the 合计 below takes it in (Excel would not); another sheet's range stays
        assert_eq!(b.ranges_ending_at("预算 表", 5), ["B6（=SUM(B3:B5)）"]);
        assert!(b.ranges_ending_at("预算 表", 4).is_empty());
        let out = apply(
            &data,
            &[
                b.plan_add("预算 表", 5, &[vec!["物业费".into(), "150".into()]])
                    .unwrap()
                    .op,
            ],
        )
        .unwrap();
        assert_eq!(formula_of_cell(&out, "预算 表", "B7"), "SUM(B3:B6)");
        assert_eq!(formula_of_cell(&out, "预算 表", "D5"), "B5*2");
        assert_eq!(formula_of_cell(&out, "引用", "A1"), "'预算 表'!B7*2");
    }

    #[test]
    fn a_range_grows_only_from_outside_its_rows() {
        assert_eq!(grown_formula("SUM(B3:B5)", "S", 9, 5, 2), "SUM(B3:B7)"); // a total below
        assert_eq!(grown_formula("SUM(B5:B3)", "S", 1, 5, 1), "SUM(B6:B3)"); // above, written backwards
        assert!(!grows("SUM(B3:B5)", "S", 5, 5)); // a running total inside the rows
        assert!(
            !grows("SUM(B3:D3)", "S", 9, 3)
                && !grows("B5*2", "S", 9, 5)
                && !grows("其他!B3:B5", "S", 9, 5)
        );
        assert!(grows("'S'!B3:B5", "S", 9, 5));
    }

    #[test]
    fn deleting_rows_moves_whats_below() {
        let data = sample_xlsx();
        let b = Workbook::open(&data, None).unwrap();
        let p = b.plan_delete("预算 表", 4).unwrap();
        assert!(p.before.starts_with("A=水电 | B=120.5"), "{}", p.before);
        let out = apply(&data, &[p.op]).unwrap();
        let r = sheet_of(&out, "预算 表");
        assert_eq!(value(&r, 4, 1), Data::String("网费".into()));
        assert_eq!(value(&r, 5, 1), Data::String("合计".into()));
        assert_eq!(formula_of_cell(&out, "预算 表", "B5"), "SUM(B3:B4)");
        assert_eq!(formula_of_cell(&out, "预算 表", "D4"), "B4*2");
        // a cell that pointed at the deleted row
        assert_eq!(formula_of_cell(&out, "引用", "B1"), "'预算 表'!#REF!");
        assert_eq!(formula_of_cell(&out, "引用", "A1"), "'预算 表'!B5*2");
        let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap().unwrap();
        assert!(xml.contains(r#"sqref="B3:B4""#), "{xml}");
    }

    #[test]
    fn several_changes_use_the_numbers_as_read() {
        let data = sample_xlsx();
        let b = Workbook::open(&data, None).unwrap();
        let ops = vec![
            b.plan_delete("预算 表", 3).unwrap().op,
            b.plan_add("预算 表", 5, &[vec!["加的".into()]]).unwrap().op,
            b.plan_cell("预算 表", "B5", "90").unwrap().op,
            b.plan_delete("预算 表", 4).unwrap().op,
        ];
        let out = apply(&data, &ops).unwrap();
        let r = sheet_of(&out, "预算 表");
        assert_eq!(value(&r, 3, 1), Data::String("网费".into()));
        assert_eq!(value(&r, 3, 2), Data::Float(90.0));
        assert_eq!(value(&r, 4, 1), Data::String("加的".into()));
        assert_eq!(value(&r, 5, 1), Data::String("合计".into()));
        // 加一行、删一行 around the total: it sums what is left
        let out = apply(
            &data,
            &[
                b.plan_delete("预算 表", 4).unwrap().op,
                b.plan_add("预算 表", 5, &[vec!["物业费".into(), "150".into()]])
                    .unwrap()
                    .op,
            ],
        )
        .unwrap();
        assert_eq!(
            (
                value(&sheet_of(&out, "预算 表"), 5, 1),
                formula_of_cell(&out, "预算 表", "B6")
            ),
            (Data::String("物业费".into()), "SUM(B3:B5)".into())
        );
    }

    #[test]
    fn a_sheet_with_a_chart_keeps_its_rows() {
        let chart = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="r"><sheetData><row r="1"><c r="A1"><v>1</v></c></row><row r="2"><c r="A2"><v>2</v></c></row></sheetData><drawing r:id="rId1"/></worksheet>"#;
        let locked = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData><sheetProtection sheet="1"/></worksheet>"#;
        let spanning = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1"><f>SUM(a:b!A1)</f></c></row></sheetData></worksheet>"#;
        let workbook = r#"<workbook xmlns="m" xmlns:r="r"><sheets><sheet name="图" sheetId="1" r:id="rId1"/><sheet name="锁" sheetId="2" r:id="rId2"/><sheet name="跨" sheetId="3" r:id="rId3"/></sheets></workbook>"#;
        let rels = r#"<Relationships xmlns="p"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="/xl/worksheets/sheet3.xml"/></Relationships>"#;
        let data = zipped(&[
            (WORKBOOK, workbook),
            (WORKBOOK_RELS, rels),
            ("xl/worksheets/sheet1.xml", chart),
            ("xl/worksheets/sheet2.xml", locked),
            ("xl/worksheets/sheet3.xml", spanning),
        ]);
        let b = Workbook::open(&data, None).unwrap();
        assert!(b.plan_cell("图", "A1", "9").is_ok());
        assert!(b.plan_delete("图", 1).unwrap_err().contains("图表或图片"));
        assert!(b.plan_cell("锁", "A1", "9").unwrap_err().contains("保护"));
        assert!(
            b.plan_add("跨", 1, &[vec!["x".into()]])
                .unwrap_err()
                .contains("跨几张表")
        );
        assert!(b.sheets[1].protected && !b.sheets[0].fixed.is_empty());
        // no calcPr yet: one is added after the sheets
        let out = apply(&data, &[b.plan_cell("图", "A1", "9").unwrap().op]).unwrap();
        assert!(
            part(&out, WORKBOOK)
                .unwrap()
                .unwrap()
                .contains(r#"</sheets><calcPr fullCalcOnLoad="1"/>"#)
        );
    }

    #[test]
    fn references_move_the_way_excel_moves_them() {
        let ins = Move::Insert { after: 5, count: 2 };
        let del = Move::Delete { row: 5 };
        let f = |s: &str, m| moved_formula(s, "S", "S", m).unwrap();
        assert_eq!(f("A5+A6+$B$7", ins), "A5+A8+$B$9");
        assert_eq!(f("SUM(A1:A10)", ins), "SUM(A1:A12)");
        assert_eq!(f("A5+A6", del), "#REF!+A5");
        assert_eq!(f("SUM(A5:A9)", del), "SUM(A5:A8)");
        assert_eq!(f("SUM(A1:A5)", del), "SUM(A1:A4)");
        assert_eq!(f("SUM(A5:A5)", del), "SUM(#REF!)");
        assert_eq!(f("SUM(6:9)+SUM(A:A)", ins), "SUM(8:11)+SUM(A:A)");
        assert_eq!(
            f(r#"IF(A9="A9",LOG10(A9),TAXES2024)"#, del),
            r#"IF(A8="A9",LOG10(A8),TAXES2024)"#
        );
        assert_eq!(
            moved_formula("别的!A9+A9", "S", "S", del).unwrap(),
            "别的!A9+A8"
        );
        assert_eq!(
            moved_formula("'S'!A9+A9", "别的", "S", del).unwrap(),
            "'S'!A8+A9"
        );
        assert_eq!(
            moved_formula("[1]S!A9+A9", "S", "S", del).unwrap(),
            "[1]S!A9+A8"
        );
        assert_eq!(
            translate("$A$1+A1+B$2+$C3+SUM(A1:A2)", 1, 2),
            "$A$1+B3+C$2+$C5+SUM(B3:B4)"
        );
        assert_eq!(moved_sqref("A1:B3 D9", del).unwrap(), "A1:B3 D8");
        assert_eq!(moved_sqref("A5", del), None);
    }

    #[test]
    fn dates_both_ways() {
        assert_eq!(serial_text(46296.0, false), "2026-10-01");
        assert_eq!(serial_text(46296.5, false), "2026-10-01 12:00");
        assert_eq!(serial_text(44835.0, true), "2026-10-02");
        assert_eq!(serial_text(0.25, false), "06:00");
        assert_eq!(parse_date("2026-10-01", false), Some(46296.0));
        assert_eq!(parse_date("2026/10/1 12:00", false), Some(46296.5));
        assert_eq!(parse_date("2026-02-30", false), None);
        assert_eq!(parse_date("26-1-1", false), None);
    }

    #[test]
    fn a_new_workbook() {
        let sheets = clean_sheets(vec![
            NewSheet {
                name: "预算/十月".into(),
                rows: vec![
                    vec![
                        "项目".into(),
                        "金额".into(),
                        "日期".into(),
                        "比例".into(),
                        "两倍".into(),
                    ],
                    vec![
                        "房租".into(),
                        "3000".into(),
                        "2026-10-01".into(),
                        "12.5%".into(),
                        "=B2*2".into(),
                    ],
                    vec!["编号".into(), "'007".into()],
                ],
            },
            NewSheet {
                name: "预算 十月".into(),
                rows: vec![vec!["x".into()]],
            },
        ]);
        assert_eq!(sheets[0].name, "预算 十月");
        assert_eq!(sheets[1].name, "预算 十月 2");
        let data = new_xlsx(&sheets, None).unwrap();
        let r = sheet_of(&data, "预算 十月");
        assert_eq!(value(&r, 1, 1), Data::String("项目".into()));
        assert_eq!(value(&r, 2, 2), Data::Float(3000.0));
        assert_eq!(value(&r, 2, 4), Data::Float(0.125));
        assert_eq!(value(&r, 3, 2), Data::String("007".into()));
        assert_eq!(formula_of_cell(&data, "预算 十月", "E2"), "B2*2");
        let b = Workbook::open(&data, None).unwrap();
        let (_, text, _) = b.read_rows("预算 十月", 1, 9).unwrap();
        assert!(
            text.contains("C=2026-10-01") && text.contains("D=12.5%"),
            "{text}"
        );
        // what it made can be changed like any other
        let out = apply(
            &data,
            &[
                b.plan_add("预算 十月", 2, &[vec!["水费".into(), "60".into()]])
                    .unwrap()
                    .op,
            ],
        )
        .unwrap();
        assert_eq!(
            value(&sheet_of(&out, "预算 十月"), 3, 1),
            Data::String("水费".into())
        );
        assert!(preview(&sheets).contains("| 房租 | 3000 | 2026-10-01 | 12.5% | =B2*2 |"));
        assert!(new_xlsx(&[], None).is_err());
    }
}
