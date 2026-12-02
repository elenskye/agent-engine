//! Excel (.xlsx) for the Excel 工具箱 (v0.8), no library beyond zip / quick-xml (calamine only reads):
//! - `Book::open` / `read_view`: sheets as rows of addressed cells for the model: text, numbers, dates
//!   (a date-formatted serial as 2026-10-01), percents (a %-formatted number as 12.5%), formulas (=A1*2 with
//!   their last result; a shared formula's child shown as its own). What can't change is said up front:
//!   a protected sheet, merged cells (only the top-left), array formulas.
//! - `Book::plan`: one proposed change checked (the card shows its before and after): a cell's new value,
//!   rows added after a row, a row deleted. Numbering is always the file's as read.
//! - `apply`: the ticked changes written. Only the sheets concerned are rebuilt (unchanged cells keep their
//!   source XML; everything else in the file is copied as it is). Values: `=…` a formula (checked: quotes and
//!   brackets balance; newer functions get the `_xlfn.` Excel wants, dynamic arrays are refused), `'…` text as
//!   written, numbers / percents / dates by what they look like, keeping the cell's own style (a date or percent
//!   in a plain cell gets a copy of its style with that format); a cell of numeric-looking text (a code, 001)
//!   stays text. Text goes in as an inline string: sharedStrings.xml stays as it is.
//! - Adding and deleting rows moves what's below: row numbers, formulas in every sheet (A1 references with $,
//!   ranges, whole rows, Sheet!refs; a deleted cell becomes #REF!, a range shrinks), shared formulas (expanded
//!   first), array ranges, merged cells, conditional formats, data validations, hyperlinks, filters, defined
//!   names. A sheet with what can't be moved safely (a chart or picture, a table object, comments, a pivot table,
//!   extension lists) can't add or delete rows, nor can a formula that spans sheets (Sheet1:Sheet3!A1) move.
//!   A new row copies the look of the row above it (its height and each cell's style).
//! - Any write drops calcChain.xml (Excel rebuilds it) and asks for a full recalculation on load: a formula's
//!   stored result is stale until Excel opens the file.
//! - `new_xlsx`: a new workbook from rows of values (the first row bold, columns as wide as their text).
#![allow(clippy::all, dead_code, unused)]
// 旧代码原样复制（只在测试里当对照，不进库），见 tests/baseline.rs 开头。

use super::word::{attr, esc as esc_attr};
use crate::modules::common::{civil_from_days, days_from_civil};
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};

const MAX_ROW: u32 = 1_048_576;
const MAX_COL: u32 = 16_384;
const WORKBOOK: &str = "xl/workbook.xml";
const WORKBOOK_RELS: &str = "xl/_rels/workbook.xml.rels";
const STYLES: &str = "xl/styles.xml";
const STRINGS: &str = "xl/sharedStrings.xml";
const CONTENT_TYPES: &str = "[Content_Types].xml";
const CALC_CHAIN: &str = "xl/calcChain.xml";
/// numFmtId of a plain date and of 0.00%.
const FMT_DATE: u32 = 14;
const FMT_PERCENT: u32 = 10;
/// Excel's name for functions newer than the file format (else they show #NAME?).
const NEWER: &[&str] = &["TEXTJOIN", "CONCAT", "IFS", "SWITCH", "MAXIFS", "MINIFS", "XLOOKUP", "XMATCH", "LET"];
/// These spill over several cells, which takes metadata a plain formula doesn't have.
const SPILLING: &[&str] = &["FILTER", "SORT", "SORTBY", "UNIQUE", "SEQUENCE", "RANDARRAY", "LAMBDA"];

fn bad() -> String {
    "读不了这个 Excel 文件，可能已损坏或加了密码".into()
}

fn part(data: &[u8], name: &str) -> Result<Option<String>, String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|_| bad())?;
    let Ok(f) = zip.by_name(name) else { return Ok(None) };
    let mut xml = String::new();
    f.take(500 * 1024 * 1024).read_to_string(&mut xml).map_err(|_| bad())?;
    Ok(Some(xml))
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn unesc(s: &str) -> String {
    quick_xml::escape::unescape(s).map_or_else(|_| s.to_string(), |c| c.to_string())
}

/// `<t>` text inside some XML (a shared string, an inline one), phonetic hints left out.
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
            out.push_str(&format!(" {key}=\"{}\"", a.value));
        }
    }
    out
}

// ---------- addresses ----------

pub fn col_name(mut col: u32) -> String {
    let mut out = vec![];
    while col > 0 {
        out.push((b'A' + ((col - 1) % 26) as u8) as char);
        col = (col - 1) / 26;
    }
    out.iter().rev().collect()
}

fn col_number(letters: &str) -> Option<u32> {
    if letters.is_empty() || letters.len() > 3 {
        return None;
    }
    let mut n = 0u32;
    for c in letters.chars() {
        if !c.is_ascii_uppercase() {
            return None;
        }
        n = n * 26 + (c as u32 - 'A' as u32 + 1);
    }
    (n <= MAX_COL).then_some(n)
}

/// "B12" → (2, 12).
pub fn parse_addr(s: &str) -> Option<(u32, u32)> {
    let s = s.trim().to_uppercase().replace('$', "");
    let split = s.find(|c: char| c.is_ascii_digit())?;
    let (col, row) = s.split_at(split);
    let (c, r) = (col_number(col)?, row.parse::<u32>().ok()?);
    (1..=MAX_ROW).contains(&r).then_some((c, r))
}

fn parse_range(s: &str) -> Option<(u32, u32, u32, u32)> {
    let (a, b) = s.split_once(':').unwrap_or((s, s));
    let (c1, r1) = parse_addr(a)?;
    let (c2, r2) = parse_addr(b)?;
    Some((c1.min(c2), r1.min(r2), c1.max(c2), r1.max(r2)))
}

// ---------- rewriting references ----------

#[derive(Debug, Clone, Copy, PartialEq)]
struct End {
    col: u32,
    col_abs: bool,
    row: u32,
    row_abs: bool,
}

impl End {
    fn text(&self) -> String {
        format!("{}{}{}{}", if self.col_abs { "$" } else { "" }, col_name(self.col), if self.row_abs { "$" } else { "" }, self.row)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Ref {
    One(End),
    Two(End, End),
    Rows((u32, bool), (u32, bool)),
    Cols((u32, bool), (u32, bool)),
}

impl Ref {
    fn text(&self) -> String {
        let d = |abs: bool| if abs { "$" } else { "" };
        match self {
            Ref::One(e) => e.text(),
            Ref::Two(a, b) => format!("{}:{}", a.text(), b.text()),
            Ref::Rows(a, b) => format!("{}{}:{}{}", d(a.1), a.0, d(b.1), b.0),
            Ref::Cols(a, b) => format!("{}{}:{}{}", d(a.1), col_name(a.0), d(b.1), col_name(b.0)),
        }
    }
}

/// `$A$1`, `A1` at the start of `chars[at..]`: the end and its length.
fn cell_at(chars: &[char], at: usize) -> Option<(End, usize)> {
    let mut i = at;
    let col_abs = chars.get(i) == Some(&'$');
    i += col_abs as usize;
    let c0 = i;
    while chars.get(i).is_some_and(char::is_ascii_uppercase) {
        i += 1;
    }
    let col = col_number(&chars[c0..i].iter().collect::<String>())?;
    let row_abs = chars.get(i) == Some(&'$');
    i += row_abs as usize;
    let r0 = i;
    while chars.get(i).is_some_and(char::is_ascii_digit) {
        i += 1;
    }
    let row: u32 = chars[r0..i].iter().collect::<String>().parse().ok()?;
    if row == 0 || row > MAX_ROW {
        return None;
    }
    Some((End { col, col_abs, row, row_abs }, i - at))
}

fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '.' || c == '\\' || !c.is_ascii() && !c.is_whitespace()
}

/// A reference at `at`: a cell, a range, whole rows (`3:5`) or columns (`A:C`).
fn ref_at(chars: &[char], at: usize) -> Option<(Ref, usize)> {
    let ends = |i: usize| !chars.get(i).is_some_and(|c| word_char(*c) || *c == '(' || *c == '!');
    if let Some((a, n)) = cell_at(chars, at) {
        if chars.get(at + n) == Some(&':') {
            if let Some((b, m)) = cell_at(chars, at + n + 1) {
                if ends(at + n + 1 + m) {
                    return Some((Ref::Two(a, b), n + 1 + m));
                }
            }
        }
        return ends(at + n).then_some((Ref::One(a), n));
    }
    let part = |mut i: usize, digits: bool| -> Option<((u32, bool), usize)> {
        let start = i;
        let abs = chars.get(i) == Some(&'$');
        i += abs as usize;
        let s = i;
        while chars.get(i).is_some_and(|c| if digits { c.is_ascii_digit() } else { c.is_ascii_uppercase() }) {
            i += 1;
        }
        let text: String = chars[s..i].iter().collect();
        let n = if digits { text.parse::<u32>().ok().filter(|r| *r >= 1 && *r <= MAX_ROW)? } else { col_number(&text)? };
        Some(((n, abs), i - start))
    };
    for digits in [true, false] {
        if let Some((a, n)) = part(at, digits) {
            if chars.get(at + n) == Some(&':') {
                if let Some((b, m)) = part(at + n + 1, digits) {
                    if ends(at + n + 1 + m) {
                        return Some((if digits { Ref::Rows(a, b) } else { Ref::Cols(a, b) }, n + 1 + m));
                    }
                }
            }
        }
    }
    None
}

/// Rewrites every reference of `formula` by `f` (the sheet it names, if any; None = this sheet; a reference
/// into another workbook isn't passed). Strings, names, functions and structured references stay.
fn rewrite(formula: &str, f: &mut dyn FnMut(Option<&str>, Ref) -> Result<String, String>) -> Result<String, String> {
    let chars: Vec<char> = formula.chars().collect();
    let mut out = String::with_capacity(formula.len());
    let mut i = 0;
    let mut sheet: Option<String> = None;
    let mut external = false;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '"' => {
                out.push(c);
                i += 1;
                while i < chars.len() {
                    out.push(chars[i]);
                    i += 1;
                    if chars[i - 1] == '"' {
                        if chars.get(i) == Some(&'"') {
                            out.push('"');
                            i += 1;
                        } else {
                            break;
                        }
                    }
                }
            }
            '\'' => {
                // a quoted sheet name, then !
                let mut name = String::new();
                let mut j = i + 1;
                while j < chars.len() {
                    if chars[j] == '\'' {
                        if chars.get(j + 1) == Some(&'\'') {
                            name.push('\'');
                            j += 2;
                            continue;
                        }
                        break;
                    }
                    name.push(chars[j]);
                    j += 1;
                }
                let text: String = chars[i..=j.min(chars.len() - 1)].iter().collect();
                out.push_str(&text);
                i = j + 1;
                if chars.get(i) == Some(&'!') {
                    out.push('!');
                    i += 1;
                    if name.contains(':') {
                        return Err("有跨几张表的公式".into());
                    }
                    external = name.starts_with('[');
                    sheet = Some(name);
                }
            }
            '[' => {
                let mut depth = 0;
                while i < chars.len() {
                    out.push(chars[i]);
                    depth += (chars[i] == '[') as i32 - (chars[i] == ']') as i32;
                    i += 1;
                    if depth == 0 {
                        break;
                    }
                }
                external = true;
            }
            _ => {
                if let Some((r, n)) = ref_at(&chars, i) {
                    if external {
                        out.push_str(&r.text());
                    } else {
                        out.push_str(&f(sheet.as_deref(), r)?);
                    }
                    i += n;
                    sheet = None;
                    external = false;
                } else if word_char(c) || c == '$' {
                    let s = i;
                    while i < chars.len() && (word_char(chars[i]) || chars[i] == '$') {
                        i += 1;
                    }
                    let word: String = chars[s..i].iter().collect();
                    out.push_str(&word);
                    if chars.get(i) == Some(&'!') {
                        out.push('!');
                        i += 1;
                        sheet = Some(word);
                    } else if chars.get(i) == Some(&':') && chars[i + 1..].iter().take_while(|c| word_char(**c)).count() > 0 && chars[i + 1..].iter().find(|c| !word_char(**c)) == Some(&'!') {
                        return Err("有跨几张表的公式".into());
                    } else {
                        sheet = None;
                        external = false;
                    }
                } else {
                    out.push(c);
                    i += 1;
                    if c != ':' {
                        sheet = None;
                        external = false;
                    }
                }
            }
        }
    }
    Ok(out)
}

/// A shared formula as its child at `(dcol, drow)` from the master has it.
fn translate(formula: &str, dcol: i64, drow: i64) -> String {
    let col = |n: u32, abs: bool| if abs { n } else { (n as i64 + dcol).clamp(1, MAX_COL as i64) as u32 };
    let row = |n: u32, abs: bool| if abs { n } else { (n as i64 + drow).clamp(1, MAX_ROW as i64) as u32 };
    let end = |e: End| End { col: col(e.col, e.col_abs), row: row(e.row, e.row_abs), ..e };
    rewrite(formula, &mut |_, r| {
        Ok(match r {
            Ref::One(e) => Ref::One(end(e)),
            Ref::Two(a, b) => Ref::Two(end(a), end(b)),
            Ref::Rows(a, b) => Ref::Rows((row(a.0, a.1), a.1), (row(b.0, b.1), b.1)),
            Ref::Cols(a, b) => Ref::Cols((col(a.0, a.1), a.1), (col(b.0, b.1), b.1)),
        }
        .text())
    })
    .unwrap_or_else(|_| formula.to_string())
}

/// Rows inserted or one deleted.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Move {
    Insert { after: u32, count: u32 },
    Delete { row: u32 },
}

impl Move {
    fn one(self, row: u32) -> Option<u32> {
        match self {
            Move::Insert { after, count } => Some(if row > after { row + count } else { row }),
            Move::Delete { row: gone } => match row.cmp(&gone) {
                std::cmp::Ordering::Less => Some(row),
                std::cmp::Ordering::Equal => None,
                std::cmp::Ordering::Greater => Some(row - 1),
            },
        }
    }
    /// A range's rows; None when all of them went.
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

/// A formula with `sheet`'s rows moved (`here`: the sheet the formula is on).
fn moved_formula(formula: &str, here: &str, sheet: &str, m: Move) -> Result<String, String> {
    rewrite(formula, &mut |named, r| {
        if named.unwrap_or(here) != sheet {
            return Ok(r.text());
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
}

/// Rows added right after the last row of a range, by a formula outside the range's rows (a 合计 under its
/// items, or above them): the range takes the new rows in. Excel leaves it short; the toolbox adds rows to a
/// list, so it grows. `row`: the formula's row; `after`, `count`: the rows added (numbers before the move).
fn grows(formula: &str, here: &str, row: u32, after: u32) -> bool {
    let mut hit = false;
    let _ = rewrite(formula, &mut |named, r| {
        if let Ref::Two(a, b) = r {
            let (lo, hi) = (a.row.min(b.row), a.row.max(b.row));
            hit |= named.is_none_or(|n| n == here) && hi == after && lo < after && (row > after || row < lo);
        }
        Ok(r.text())
    });
    hit
}

/// `grows`' ranges taken to the last added row, in a formula already moved (they still end at `after`).
fn grown_formula(formula: &str, here: &str, row: u32, after: u32, count: u32) -> String {
    rewrite(formula, &mut |named, r| {
        Ok(match r {
            Ref::Two(a, b) if named.is_none_or(|n| n == here) && a.row.max(b.row) == after && a.row.min(b.row) < after && (row > after || row < a.row.min(b.row)) => {
                if a.row > b.row { Ref::Two(End { row: after + count, ..a }, b) } else { Ref::Two(a, End { row: after + count, ..b }) }.text()
            }
            r => r.text(),
        })
    })
    .unwrap_or_else(|_| formula.to_string())
}

/// Whether a formula at (col, row) of `here` names that cell itself (a loop Excel can't work out).
fn names_itself(formula: &str, here: &str, col: u32, row: u32) -> bool {
    let mut hit = false;
    let _ = rewrite(formula, &mut |named, r| {
        if named.is_none_or(|n| n == here) {
            hit |= match r {
                Ref::One(e) => (e.col, e.row) == (col, row),
                Ref::Two(a, b) => col >= a.col.min(b.col) && col <= a.col.max(b.col) && row >= a.row.min(b.row) && row <= a.row.max(b.row),
                Ref::Rows(a, b) => row >= a.0.min(b.0) && row <= a.0.max(b.0),
                Ref::Cols(a, b) => col >= a.0.min(b.0) && col <= a.0.max(b.0),
            };
        }
        Ok(r.text())
    });
    hit
}

/// A space-separated list of ranges moved; None when any of it went.
fn moved_sqref(sqref: &str, m: Move) -> Option<String> {
    let mut out = vec![];
    for piece in sqref.split_whitespace() {
        let (a, b) = piece.split_once(':').map_or((piece, None), |(a, b)| (a, Some(b)));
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

// ---------- the file as read ----------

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
    /// Its text (a shared child has none).
    text: String,
    si: Option<u32>,
    reference: Option<String>,
    /// Other attributes, as they were.
    attrs: String,
}

#[derive(Debug, Clone)]
struct Cell {
    col: u32,
    s: Option<u32>,
    t: Option<String>,
    other: String,
    f: Option<Formula>,
    /// `<v>` and `<is>` as they were.
    v: Option<String>,
    is_raw: Option<String>,
    rest: String,
    /// Its XML as read; None once changed.
    raw: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct Row {
    r: u32,
    /// Its attributes without r and spans.
    attrs: String,
    cells: Vec<Cell>,
}

#[derive(Debug, Clone)]
struct Sheet {
    name: String,
    part: String,
    hidden: bool,
    protected: bool,
    /// Prefix of its elements (`x:` or none).
    pfx: String,
    head: String,
    rows: Vec<Row>,
    tail: String,
    merged: Vec<(u32, u32, u32, u32)>,
    /// Why rows can't be added or deleted (empty: they can).
    fixed: Vec<&'static str>,
    /// (first col, last col, style) of `<cols>`.
    cols: Vec<(u32, u32, u32)>,
    changed: bool,
}

#[derive(Debug, Clone, Default)]
struct Styles {
    /// Each cell format: its numFmtId and XML.
    xfs: Vec<(u32, String)>,
    custom: HashMap<u32, String>,
    /// How many were in the file.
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
    fn parse(xml: &str) -> Styles {
        let mut out = Styles::default();
        let mut r = Reader::from_str(xml);
        let mut in_xfs = false;
        loop {
            let at = r.buffer_position() as usize;
            match r.read_event() {
                Ok(Event::Start(e)) if e.local_name().as_ref() == "cellXfs" => in_xfs = true,
                Ok(Event::End(e)) if e.local_name().as_ref() == "cellXfs" => in_xfs = false,
                Ok(Event::Empty(e)) if e.local_name().as_ref() == "numFmt" => {
                    if let (Some(id), Some(code)) = (attr(&e, "numFmtId").and_then(|v| v.parse().ok()), attr(&e, "formatCode")) {
                        out.custom.insert(id, code);
                    }
                }
                Ok(Event::Empty(e)) if in_xfs && e.local_name().as_ref() == "xf" => {
                    let id = attr(&e, "numFmtId").and_then(|v| v.parse().ok()).unwrap_or(0);
                    out.xfs.push((id, xml[at..r.buffer_position() as usize].to_string()));
                }
                Ok(Event::Start(e)) if in_xfs && e.local_name().as_ref() == "xf" => {
                    let id = attr(&e, "numFmtId").and_then(|v| v.parse().ok()).unwrap_or(0);
                    let end = e.to_end().into_owned();
                    let _ = r.read_to_end(end.name());
                    out.xfs.push((id, xml[at..r.buffer_position() as usize].to_string()));
                }
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
        out.read = out.xfs.len();
        out
    }
    fn fmt(&self, s: Option<u32>) -> u32 {
        self.xfs.get(s.unwrap_or(0) as usize).map_or(0, |x| x.0)
    }
    fn is_date(&self, s: Option<u32>) -> bool {
        let id = self.fmt(s);
        matches!(id, 14..=22 | 27..=36 | 45..=47 | 50..=58) || self.custom.get(&id).is_some_and(|c| is_date_code(c))
    }
    fn is_percent(&self, s: Option<u32>) -> bool {
        let id = self.fmt(s);
        matches!(id, 9 | 10) || self.custom.get(&id).is_some_and(|c| c.contains('%'))
    }
    /// A copy of format `base` with number format `fmt` (the same one again if already made).
    fn with_fmt(&mut self, base: Option<u32>, fmt: u32) -> Option<u32> {
        let xml = self.xfs.get(base.unwrap_or(0) as usize)?.1.clone();
        let mut r = Reader::from_str(xml.as_str());
        let Ok(Event::Start(e) | Event::Empty(e)) = r.read_event() else { return None };
        let start_end = r.buffer_position() as usize;
        let attrs = raw_attrs(&e, &["numFmtId", "applyNumberFormat"]);
        let closes = xml[..start_end].ends_with("/>");
        let tag = e.name().as_ref().to_string();
        let new = format!("<{tag} numFmtId=\"{fmt}\" applyNumberFormat=\"1\"{attrs}{}{}", if closes { "/>" } else { ">" }, &xml[start_end..]);
        if let Some(i) = self.xfs.iter().position(|x| x.1 == new) {
            return Some(i as u32);
        }
        self.xfs.push((fmt, new));
        Some(self.xfs.len() as u32 - 1)
    }
}

/// Days from 1970-01-01 to Excel's serial 0 (1899-12-30, which counts its leap day that never was).
const EPOCH_1900: i64 = -25_569;
const EPOCH_1904: i64 = -24_107;

fn serial_text(x: f64, date1904: bool) -> String {
    let day = x.floor() as i64;
    let secs = ((x - x.floor()) * 86_400.0).round() as i64;
    let (hh, mm, ss) = (secs / 3600, secs % 3600 / 60, secs % 60);
    let time = if ss != 0 { format!("{hh:02}:{mm:02}:{ss:02}") } else { format!("{hh:02}:{mm:02}") };
    if day == 0 {
        return time;
    }
    let (y, m, d) = civil_from_days(day + if date1904 { EPOCH_1904 } else { EPOCH_1900 });
    if secs == 0 { format!("{y}-{m:02}-{d:02}") } else { format!("{y}-{m:02}-{d:02} {time}") }
}

/// 2026-10-01 / 2026/10/1, with a time or not → Excel's serial.
fn parse_date(s: &str, date1904: bool) -> Option<f64> {
    let s = s.trim();
    let (date, time) = s.split_once(' ').map_or((s, None), |(a, b)| (a, Some(b)));
    let parts: Vec<&str> = date.split(['-', '/']).collect();
    if parts.len() != 3 || parts[0].len() != 4 {
        return None;
    }
    let (y, m, d) = (parts[0].parse::<i64>().ok()?, parts[1].parse::<u32>().ok()?, parts[2].parse::<u32>().ok()?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || civil_from_days(days_from_civil(y, m, d)) != (y, m, d) {
        return None;
    }
    let mut x = (days_from_civil(y, m, d) - if date1904 { EPOCH_1904 } else { EPOCH_1900 }) as f64;
    if let Some(t) = time {
        let bits: Vec<u32> = t.trim().split(':').map(|p| p.parse().ok()).collect::<Option<_>>()?;
        if !(2..=3).contains(&bits.len()) || bits[0] > 23 || bits[1] > 59 || bits.get(2).is_some_and(|s| *s > 59) {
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
    if s.is_empty() || leading_zero || digits.chars().filter(char::is_ascii_digit).count() > 15 || !digits.chars().all(|c| c.is_ascii_digit() || c == '.') || digits.is_empty() {
        return None;
    }
    s.parse::<f64>().ok().filter(|x| x.is_finite())
}

fn no_prefix(formula: &str) -> String {
    formula.replace("_xlfn._xlws.", "").replace("_xlfn.", "")
}

/// A formula as it goes into the file: checked, newer functions named as Excel wants them.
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
    if text.trim().is_empty() || text.trim_end().ends_with(['+', '-', '*', '/', '^', '&', '=', '<', '>', ',']) {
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

fn parse_sheet(name: String, part_name: String, hidden: bool, xml: &str, rels: Option<&str>) -> Result<Sheet, String> {
    let mut r = Reader::from_str(xml);
    let mut rows: Vec<Row> = vec![];
    let mut cols = vec![];
    let (head_end, pfx, self_closed) = loop {
        match r.read_event() {
            Ok(Event::Start(e)) if e.local_name().as_ref() == "sheetData" => break (r.buffer_position() as usize, e.name().as_ref().trim_end_matches("sheetData").to_string(), false),
            Ok(Event::Empty(e)) if e.local_name().as_ref() == "sheetData" => break (r.buffer_position() as usize, e.name().as_ref().trim_end_matches("sheetData").to_string(), true),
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
                    let row = row_of(&e, rows.last().map_or(0, |x: &Row| x.r))?;
                    rows.push(row);
                    let n = rows.len() - 1;
                    read_cells(&mut r, xml, &mut rows[n])?;
                }
                Event::Empty(e) if e.local_name().as_ref() == "row" => {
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
    loop {
        match t.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) => match e.local_name().as_ref() {
                "mergeCell" => merged.extend(attr(&e, "ref").and_then(|v| parse_range(&v))),
                "sheetProtection" => protected = matches!(attr(&e, "sheet").as_deref(), Some("1" | "true")),
                "drawing" => fixed.push("图表或图片"),
                "legacyDrawing" => fixed.push("批注"),
                "tableParts" => fixed.push("表格对象"),
                "extLst" => fixed.push("扩展的条件格式"),
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    if rels.is_some_and(|x| x.contains("relationships/pivotTable")) {
        fixed.push("数据透视表");
    }
    if rels.is_some_and(|x| x.contains("relationships/comments")) && !fixed.contains(&"批注") {
        fixed.push("批注");
    }
    Ok(Sheet { name, part: part_name, hidden, protected, pfx, head, rows, tail, merged, fixed, cols, changed: false })
}

fn row_of(e: &BytesStart, last: u32) -> Result<Row, String> {
    let r = attr(e, "r").and_then(|v| v.parse().ok()).unwrap_or(last + 1);
    Ok(Row { r, attrs: raw_attrs(e, &["r", "spans"]), cells: vec![] })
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
    let col = attr(e, "r").and_then(|v| parse_addr(&v)).map(|(c, _)| c).unwrap_or_else(|| row.cells.last().map_or(1, |c| c.col + 1));
    Ok(Cell { col, s: attr(e, "s").and_then(|v| v.parse().ok()), t: attr(e, "t"), other: raw_attrs(e, &["r", "s", "t"]), f: None, v: None, is_raw: None, rest: String::new(), raw: None })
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
                    "f" => c.f = f.map(|mut x| {
                        x.text = unesc(inner);
                        x
                    }),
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
    Formula { kind, text: String::new(), si: attr(e, "si").and_then(|v| v.parse().ok()), reference: attr(e, "ref"), attrs: raw_attrs(e, &["t", "si", "ref"]) }
}

// ---------- a proposal ----------

/// One change, in the file's numbering as read (kept with the card).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum Op {
    Cell { sheet: String, cell: String, value: String },
    AddRows { sheet: String, after: u32, rows: Vec<Vec<String>> },
    DeleteRow { sheet: String, row: u32 },
}

/// A checked change as the card shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Planned {
    /// Same key: the same place (a newer change replaces it); also the card's order.
    pub key: i64,
    pub label: String,
    pub before: String,
    pub after: String,
    pub op: Op,
}

#[derive(Debug, Clone)]
pub struct Book {
    sheets: Vec<Sheet>,
    strings: Vec<String>,
    styles: Styles,
    has_styles: bool,
    date1904: bool,
}

impl Book {
    pub fn open(data: &[u8]) -> Result<Book, String> {
        let workbook = part(data, WORKBOOK)?.ok_or_else(bad)?;
        let rels = part(data, WORKBOOK_RELS)?.ok_or_else(bad)?;
        let mut targets: HashMap<String, String> = HashMap::new();
        let mut r = Reader::from_str(rels.as_str());
        loop {
            match r.read_event() {
                Ok(Event::Empty(e) | Event::Start(e)) if e.local_name().as_ref() == "Relationship" => {
                    if let (Some(id), Some(target)) = (attr(&e, "Id"), attr(&e, "Target")) {
                        targets.insert(id, target.strip_prefix('/').map_or_else(|| format!("xl/{target}"), String::from));
                    }
                }
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
        let (mut refs, mut date1904) = (vec![], false);
        let mut r = Reader::from_str(workbook.as_str());
        loop {
            match r.read_event() {
                Ok(Event::Empty(e) | Event::Start(e)) => match e.local_name().as_ref() {
                    "workbookPr" => date1904 = matches!(attr(&e, "date1904").as_deref(), Some("1" | "true")),
                    "sheet" => {
                        // r:id: `attr` goes by the local name
                        if let (Some(name), Some(target)) = (attr(&e, "name"), attr(&e, "id").and_then(|id| targets.get(&id).cloned())) {
                            refs.push((name, target, attr(&e, "state").is_some_and(|s| s != "visible")));
                        }
                    }
                    _ => {}
                },
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
        if refs.is_empty() {
            return Err(bad());
        }
        let mut sheets = vec![];
        for (name, target, hidden) in refs {
            let Some(xml) = part(data, &target)? else { continue }; // a chart sheet and the like
            let (dir, file) = target.rsplit_once('/').unwrap_or(("", &target));
            let rels = part(data, &format!("{dir}/_rels/{file}.rels"))?;
            sheets.push(parse_sheet(name, target.clone(), hidden, &xml, rels.as_deref())?);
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
                        Ok(Event::Empty(e)) if e.local_name().as_ref() == "si" => out.push(String::new()),
                        Ok(Event::Eof) | Err(_) => break,
                        _ => {}
                    }
                }
                out
            }
            None => vec![],
        };
        let styles_xml = part(data, STYLES)?;
        let styles = styles_xml.as_deref().map(Styles::parse).unwrap_or_default();
        Ok(Book { sheets, strings, styles, has_styles: styles_xml.is_some(), date1904 })
    }

    fn sheet_index(&self, want: &str) -> Result<usize, String> {
        let want = want.trim();
        if want.is_empty() {
            return if self.sheets.len() == 1 { Ok(0) } else { Err(format!("sheet 写表名（有：{}）", self.sheet_names())) };
        }
        self.sheets.iter().position(|s| s.name == want).or_else(|| self.sheets.iter().position(|s| s.name.to_lowercase() == want.to_lowercase())).ok_or_else(|| format!("没有叫「{want}」的表（有：{}）", self.sheet_names()))
    }

    pub fn sheet_count(&self) -> usize {
        self.sheets.len()
    }

    pub fn first_sheet(&self) -> &str {
        self.sheets.first().map_or("", |s| s.name.as_str())
    }

    fn sheet_names(&self) -> String {
        self.sheets.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join("、")
    }

    /// A shared formula's text at this cell.
    fn formula_text(&self, s: &Sheet, row: u32, c: &Cell) -> Option<String> {
        let f = c.f.as_ref()?;
        if f.kind == FKind::Shared && f.text.is_empty() {
            let si = f.si?;
            for r in &s.rows {
                for m in &r.cells {
                    if let Some(mf) = &m.f {
                        if mf.kind == FKind::Shared && mf.si == Some(si) && !mf.text.is_empty() {
                            return Some(translate(&mf.text, c.col as i64 - m.col as i64, row as i64 - r.r as i64));
                        }
                    }
                }
            }
            return None;
        }
        Some(f.text.clone())
    }

    /// The stored value as the model and the card read it.
    fn value_text(&self, c: &Cell) -> String {
        let v = c.v.as_deref().unwrap_or("");
        match c.t.as_deref() {
            Some("s") => v.trim().parse::<usize>().ok().and_then(|i| self.strings.get(i)).cloned().unwrap_or_default(),
            Some("inlineStr") => c.is_raw.as_deref().map(t_text).unwrap_or_default(),
            Some("str") | Some("e") => unesc(v),
            Some("b") => if v.trim() == "1" { "TRUE".into() } else { "FALSE".into() },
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
                if v.is_empty() { format!("={f}") } else { format!("={f}（结果 {v}）") }
            }
            None => self.value_text(c),
        }
    }

    fn row_text(&self, s: &Sheet, row: &Row) -> Vec<(u32, String)> {
        row.cells.iter().map(|c| (c.col, self.cell_text(s, row.r, c))).filter(|(_, t)| !t.is_empty()).collect()
    }

    /// The sheets in one line each.
    pub fn outline(&self) -> String {
        self.sheets
            .iter()
            .map(|s| {
                let rows = s.rows.iter().filter(|r| !self.row_text(s, r).is_empty()).count();
                let last = s.rows.iter().flat_map(|r| r.cells.iter().map(|c| c.col)).max().unwrap_or(1);
                let mut notes = vec![];
                if s.hidden {
                    notes.push("隐藏的表".to_string());
                }
                if s.protected {
                    notes.push("设了保护，不能改".to_string());
                }
                if !s.fixed.is_empty() {
                    notes.push(format!("有{}，不能加行删行", s.fixed.join("、")));
                }
                format!("- 「{}」{rows} 行，到第 {} 行、{} 列{}", s.name, s.rows.last().map_or(0, |r| r.r), col_name(last), if notes.is_empty() { String::new() } else { format!("（{}）", notes.join("，")) })
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Rows `from`–`to` of a sheet as lines (those with `keyword` only, when given), while they fit `room`:
    /// the text and the last row given (None: all of them fit).
    pub fn read_rows(&self, sheet: &str, from: u32, to: u32, keyword: &str, room: i64) -> Result<(String, String, Option<u32>), String> {
        let s = &self.sheets[self.sheet_index(sheet)?];
        let word = keyword.trim().to_lowercase();
        let mut lines = vec![];
        let mut used = 0;
        let mut stopped = None;
        for r in s.rows.iter().filter(|r| r.r >= from && r.r <= to) {
            let cells = self.row_text(s, r);
            if cells.is_empty() || (!word.is_empty() && !cells.iter().any(|(_, t)| t.to_lowercase().contains(&word))) {
                continue;
            }
            let hidden = r.attrs.contains("hidden=\"1\"");
            let line = format!("{}{}：{}", r.r, if hidden { "（隐藏的行）" } else { "" }, cells.iter().map(|(c, t)| format!("{}={}", col_name(*c), t.replace('\n', " "))).collect::<Vec<_>>().join(" | "));
            let cost = super::context::estimate(&line) + 1;
            if used + cost > room && !lines.is_empty() {
                stopped = Some(r.r);
                break;
            }
            used += cost;
            lines.push(line);
        }
        Ok((s.name.clone(), lines.join("\n"), stopped))
    }

    /// What's merged in a sheet, for the model.
    pub fn merged_text(&self, sheet: &str) -> Result<String, String> {
        let s = &self.sheets[self.sheet_index(sheet)?];
        Ok(s.merged.iter().map(|(a, b, c, d)| format!("{}{b}:{}{d}", col_name(*a), col_name(*c))).collect::<Vec<_>>().join("、"))
    }
}

// 读的部分也用到它（原文件第 1613 行起，写回那一节）
fn tail_reader(tail: &str) -> Reader<&[u8]> {
    let mut r = Reader::from_str(tail);
    r.config_mut().allow_unmatched_ends = true;
    r
}
