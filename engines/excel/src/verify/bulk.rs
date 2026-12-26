//! 查找替换、填充、排序、超链接显示的字：自己从请求和 calamine 读到的原值算出每格该是什么，样式（`s`）
//! 自己读表 XML 比。规则另写一份，不借写入器：
//! - 查找替换：values 只换文字格和数字格（数字按读到的写法，日期按日期的写法），换完的数字格还像数（数、
//!   百分比、日期）就是数，不然是文字；formulas 只换公式（去掉 `_xlfn.` 再找），换完没有结果。
//! - 填充：第一行（right 时第一列）抄满整块，公式的相对引用按挪的距离改（挪出表外的写成 `#REF!`），没有结果；
//!   来源是空格子的，目标也空。样式照来源。
//! - 排序：数 < 文字 < 逻辑值 < 错误值，空格子总在最后；文字的先后见 `text_key`；稳定。
//!   整行（范围里的几列）连值、公式、样式一起挪，公式按挪的行数改相对引用，结果照留。
//!
//! 这几项和改格子点到的格子互不相交（写入器拒绝相交的），都按改之前读到的原值算。

use super::pkg::Zip;
use super::{Contents, End, Piece, end_text, piece, plain_number, word_char};
use crate::addr::{Area, MAX_COL, MAX_ROW, parse_cell};
use crate::edit::{Direction, Edit, ReplaceIn};
use crate::error::{Error, Result};
use crate::value::{OFFSET_1904, number_text, parse_date};
use crate::xml::attr;
use calamine::Data;
use quick_xml::Reader;
use quick_xml::events::Event;
use std::cmp::Ordering;
use std::collections::HashMap;

/// 一张表的格子样式：(行, 列) → `s`（文件里有 `<c>` 的格子，没写 `s` 是 0）。
pub(super) type Styles = HashMap<(u32, u32), u32>;

/// 一格样式应该是什么：(改之前的行, 列, 样式；`None` 是这格没了)。
pub(super) type StyleWant = Vec<(u32, u32, Option<u32>)>;

/// 读表 XML 里每个 `<c>` 的样式。没写 `r` 的照上一格往后数。
pub(super) fn styles(xml: &str) -> Result<Styles> {
    let mut out = Styles::new();
    let mut r = Reader::from_str(xml);
    let (mut row, mut col) = (0u32, 0u32);
    loop {
        match r.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) => match e.local_name().as_ref() {
                "row" => {
                    row = attr(&e, "r")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(row + 1);
                    col = 0;
                }
                "c" => {
                    let (c, rr) = match attr(&e, "r").and_then(|v| parse_cell(&v)) {
                        Some(at) => at,
                        None => (col + 1, row),
                    };
                    col = c;
                    let s = attr(&e, "s").and_then(|v| v.parse().ok()).unwrap_or(0);
                    out.insert((rr, c), s);
                }
                _ => {}
            },
            Ok(Event::Eof) => return Ok(out),
            Err(_) => return Err(Error::VerifyFailed),
            _ => {}
        }
    }
}

/// 新旧两份包里每张表的 XML（填充、排序要比样式时才打开）。
pub(super) struct Xml<'a> {
    old: Zip<'a>,
    new: Zip<'a>,
    /// 小写的表名 → (旧部件, 新部件)。
    parts: HashMap<String, (String, String)>,
}

impl<'a> Xml<'a> {
    pub(super) fn open(before: &'a [u8], after: &'a [u8], max: u64) -> Result<Xml<'a>> {
        let (old, new) = (Zip::open(before, max)?, Zip::open(after, max)?);
        let part = |z: &Zip<'_>| -> Result<HashMap<String, String>> {
            Ok(z.sheets()?
                .into_iter()
                .filter_map(|(n, r)| Some((n.to_lowercase(), r?.target)))
                .collect())
        };
        let (a, mut b) = (part(&old)?, part(&new)?);
        let parts = a
            .into_iter()
            .filter_map(|(n, p)| {
                let q = b.remove(&n)?;
                Some((n, (p, q)))
            })
            .collect();
        Ok(Xml { old, new, parts })
    }

    pub(super) fn styles(&self, sheet: &str, new: bool) -> Result<Styles> {
        let (a, b) = self
            .parts
            .get(&sheet.to_lowercase())
            .ok_or(Error::VerifyFailed)?;
        let (z, p) = if new { (&self.new, b) } else { (&self.old, a) };
        styles(&z.text(p)?.ok_or(Error::VerifyFailed)?)
    }
}

/// 请求里的表名对不对得上这张表：空的表名只在 `every` 时算（查找替换不写表名是每张表）。
fn mine(asked: &str, key: &str, sheets: &[calamine::Sheet], every: bool) -> Result<bool> {
    if asked.trim().is_empty() && every {
        return Ok(true);
    }
    Ok(super::resolve(sheets, asked)? == key)
}

/// 自己的查找替换：不分大小写时按字比，`whole` 时整格等于才换。没找到交 `None`。
fn swap(hay: &str, find: &str, with: &str, case: bool, whole: bool) -> Option<String> {
    let fold = |s: &str| -> Vec<String> {
        s.chars()
            .map(|c| {
                if case {
                    c.to_string()
                } else {
                    c.to_lowercase().collect()
                }
            })
            .collect()
    };
    let (h, f) = (fold(hay), fold(find));
    if f.is_empty() {
        return None;
    }
    if whole {
        return (h == f).then(|| with.to_string());
    }
    let chars: Vec<char> = hay.chars().collect();
    let (mut out, mut i, mut hit) = (String::new(), 0, false);
    while i < chars.len() {
        if h.len() >= i + f.len() && h[i..i + f.len()] == f[..] {
            out.push_str(with);
            i += f.len();
            hit = true;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    hit.then_some(out)
}

/// 数字格换完的字该是什么：还像数（数、百分比、日期）就是数，空的没了，别的都是原样的文字。
fn number_after(new: &str, date1904: bool) -> Option<Data> {
    let v = new.trim_end();
    if v.trim().is_empty() {
        return None;
    }
    if let Some(x) = v.strip_suffix('%').and_then(plain_number) {
        return Some(Data::Float(x / 100.0));
    }
    if let Some(x) = plain_number(v) {
        return Some(Data::Float(x));
    }
    let serial = parse_date(v)
        .map(|x| if date1904 { x - OFFSET_1904 } else { x })
        .filter(|x| *x >= 0.0);
    Some(serial.map_or_else(|| Data::String(new.to_string()), Data::Float))
}

/// 一格的公式去掉 Excel 给新函数加的前缀。
fn bare(formula: &str) -> String {
    formula.replace("_xlfn._xlws.", "").replace("_xlfn.", "")
}

/// 公式复制到挪了 (`dc`, `dr`) 的格子：相对引用跟着挪，绝对的不动，挪出表外的整个引用写成 `#REF!`。
/// 跳过字符串；外部工作簿（`[1]表!A1`）的引用不动。
pub(super) fn shifted(formula: &str, dc: i64, dr: i64, names: &[String]) -> String {
    let chars: Vec<char> = formula.chars().collect();
    let mut out = String::with_capacity(formula.len() + 8);
    let mut external = false;
    let mut i = 0;
    let word_at = |i: usize| {
        let n = chars[i..].iter().take_while(|c| word_char(**c)).count();
        (n > 0).then(|| (chars[i..i + n].iter().collect::<String>(), n))
    };
    let col = |n: u32, abs: bool| {
        let to = if abs { n as i64 } else { n as i64 + dc };
        (1..=MAX_COL as i64).contains(&to).then_some(to as u32)
    };
    let row = |n: u32, abs: bool| {
        let to = if abs { n as i64 } else { n as i64 + dr };
        (1..=MAX_ROW as i64).contains(&to).then_some(to as u32)
    };
    let end = |e: End| -> Option<String> {
        Some(end_text(e, col(e.col, e.col_abs)?, row(e.row, e.row_abs)?))
    };
    let d = |abs: bool| if abs { "$" } else { "" };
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
                let mut j = i + 1;
                while j < chars.len() {
                    if chars[j] == '\'' {
                        if chars.get(j + 1) == Some(&'\'') {
                            j += 2;
                            continue;
                        }
                        break;
                    }
                    j += 1;
                }
                let name: String = chars[i + 1..j.min(chars.len())].iter().collect();
                out.extend(&chars[i..(j + 1).min(chars.len())]);
                i = j + 1;
                if chars.get(i) == Some(&'!') {
                    out.push('!');
                    i += 1;
                    external = name.starts_with('[');
                }
            }
            '[' => {
                let mut depth = 0;
                while i < chars.len() {
                    depth += (chars[i] == '[') as i32 - (chars[i] == ']') as i32;
                    out.push(chars[i]);
                    i += 1;
                    if depth == 0 {
                        break;
                    }
                }
                external = true;
            }
            c if word_char(c) => {
                let (word, n) = word_at(i).unwrap_or_default();
                let next = chars.get(i + n).copied();
                if next == Some('!') {
                    out.push_str(&word);
                    out.push('!');
                    i += n + 1;
                    continue;
                }
                let first = (next != Some('(')).then(|| piece(&word, names)).flatten();
                let second = (next == Some(':'))
                    .then(|| word_at(i + n + 1))
                    .flatten()
                    .filter(|(_, m)| chars.get(i + n + 1 + m) != Some(&'('))
                    .and_then(|(w, m)| piece(&w, names).map(|p| (p, m)));
                let skip = std::mem::take(&mut external);
                let text = match (first, second) {
                    _ if skip => None,
                    (Some(Piece::Cell(a)), Some((Piece::Cell(b), m))) => Some((
                        end(a)
                            .zip(end(b))
                            .map_or("#REF!".into(), |(x, y)| format!("{x}:{y}")),
                        n + 1 + m,
                    )),
                    (Some(Piece::Row(a, aa)), Some((Piece::Row(b, ba), m))) => Some((
                        row(a, aa).zip(row(b, ba)).map_or("#REF!".into(), |(x, y)| {
                            format!("{}{x}:{}{y}", d(aa), d(ba))
                        }),
                        n + 1 + m,
                    )),
                    (Some(Piece::Col(a, aa)), Some((Piece::Col(b, ba), m))) => Some((
                        col(a, aa).zip(col(b, ba)).map_or("#REF!".into(), |(x, y)| {
                            format!(
                                "{}{}:{}{}",
                                d(aa),
                                crate::addr::col_name(x),
                                d(ba),
                                crate::addr::col_name(y)
                            )
                        }),
                        n + 1 + m,
                    )),
                    (Some(Piece::Cell(a)), _) => {
                        Some((end(a).unwrap_or_else(|| "#REF!".into()), n))
                    }
                    _ => None,
                };
                match text {
                    Some((t, used)) => {
                        out.push_str(&t);
                        i += used;
                    }
                    None => {
                        out.push_str(&word);
                        i += n;
                    }
                }
            }
            _ => {
                out.push(c);
                i += 1;
                external = false;
            }
        }
    }
    out
}

/// 排序用的值。
#[derive(Debug, Clone, PartialEq)]
enum Key {
    Num(f64),
    Text(TextKey),
    Bool(bool),
    Error,
    Blank,
}

/// 文字的排序键：先比去掉重音、全角、繁体、连字符和撇号以后的字，再比原来的写法（没有这些时是空的）。
type TextKey = (Vec<(u8, u32)>, String);

/// 一个字排第几：ASCII 照 `SORT_ORDER`，别的照 GBK 的两个字节，GBK 没有的排在最后（按码位）。
fn weight(c: char) -> (u8, u32) {
    if let Some(at) = crate::value::SORT_ORDER.chars().position(|o| o == c) {
        return (1, at as u32);
    }
    if c.is_ascii() {
        return (0, c as u32);
    }
    let one = c.to_string();
    let (bytes, _, bad) = encoding_rs::GBK.encode(&one);
    if bad {
        (3, c as u32)
    } else {
        (2, bytes.iter().fold(0, |n, b| n * 256 + u32::from(*b)))
    }
}

fn text_key(s: &str) -> TextKey {
    let lower: String = s.chars().flat_map(char::to_lowercase).collect();
    let mut first = vec![];
    let mut same = true;
    for c in lower.chars() {
        if c == '-' || c == '\'' {
            same = false;
            continue;
        }
        let whole = weight(c);
        // GB2312 一级字（B0A1–D7FE）和 ASCII 不用归一化
        if c.is_ascii()
            || (whole.0 == 2 && (0xB0A1..=0xD7FE).contains(&whole.1) && whole.1 % 256 >= 0xA1)
        {
            first.push(whole);
            continue;
        }
        let mut base = engine_core::find::normalize(&c.to_string()).text;
        if base.is_empty() && c.is_whitespace() {
            base.push(' ');
        }
        if base == "-" || base == "'" {
            first.push(whole);
        } else {
            first.extend(base.chars().map(weight));
        }
        same &= base == c.to_string();
    }
    (first, if same { String::new() } else { lower })
}

fn key(cell: Option<&(Data, Option<String>)>) -> Key {
    match cell {
        None => Key::Blank,
        Some((v, f)) => match v {
            Data::Float(x) => Key::Num(*x),
            Data::Int(x) => Key::Num(*x as f64),
            Data::DateTime(d) => Key::Num(d.as_f64()),
            Data::String(s) => Key::Text(text_key(s)),
            Data::Bool(b) => Key::Bool(*b),
            Data::Error(_) => Key::Error,
            // 公式存的结果是空的字。
            Data::Empty if f.is_some() => Key::Text(text_key("")),
            _ => Key::Blank,
        },
    }
}

fn order(a: &Key, b: &Key, descending: bool) -> Ordering {
    let rank = |k: &Key| match k {
        Key::Num(_) => 0,
        Key::Text(_) => 1,
        Key::Bool(_) => 2,
        Key::Error => 3,
        Key::Blank => 4,
    };
    if *a == Key::Blank || *b == Key::Blank {
        return rank(a).cmp(&rank(b));
    }
    let o = rank(a).cmp(&rank(b)).then_with(|| match (a, b) {
        (Key::Num(x), Key::Num(y)) => x.total_cmp(y),
        (Key::Text(x), Key::Text(y)) => x.cmp(y),
        (Key::Bool(x), Key::Bool(y)) => x.cmp(y),
        _ => Ordering::Equal,
    });
    if descending { o.reverse() } else { o }
}

/// 表头那一格的字。
fn header_text(cell: Option<&(Data, Option<String>)>) -> String {
    match cell.map(|c| &c.0) {
        Some(Data::String(s)) => s.clone(),
        Some(Data::Float(x)) => number_text(*x),
        Some(Data::Empty) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

/// 算一张表这几项改完的格子，交回要比的样式。`cells` 已经改过 changes；`was` 是改之前读到的。
pub(super) struct Apply<'a> {
    pub request: &'a Edit,
    pub key: &'a str,
    pub sheets: &'a [calamine::Sheet],
    pub date1904: bool,
    pub names: &'a [String],
    /// 改之前这张表的样式（有填充、排序时才有）。
    pub styles: Option<&'a Styles>,
}

impl Apply<'_> {
    /// 改 `cells`，交回要比的样式。
    pub(super) fn run(&self, was: &Contents, cells: &mut Contents) -> Result<StyleWant> {
        let mut want = StyleWant::new();
        let r = self.request;
        for x in &r.replace {
            if mine(&x.sheet, self.key, self.sheets, true)? {
                self.replace(x, was, cells)?;
            }
        }
        for l in &r.links {
            if !mine(&l.sheet, self.key, self.sheets, false)? {
                continue;
            }
            if let Some(t) = l.text.as_deref().filter(|t| !t.is_empty()) {
                let (col, row) = parse_cell(&l.cell).ok_or(Error::VerifyFailed)?;
                cells.insert((row, col), (Data::String(t.to_string()), None));
            }
        }
        for f in &r.fill {
            if mine(&f.sheet, self.key, self.sheets, false)? {
                self.fill(f, was, cells, &mut want)?;
            }
        }
        for s in &r.sort {
            if mine(&s.sheet, self.key, self.sheets, false)? {
                self.sort(s, was, cells, &mut want)?;
            }
        }
        Ok(want)
    }

    fn style(&self, row: u32, col: u32) -> Option<u32> {
        self.styles.and_then(|s| s.get(&(row, col)).copied())
    }

    fn replace(
        &self,
        x: &crate::edit::Replace,
        was: &Contents,
        cells: &mut Contents,
    ) -> Result<()> {
        let area = match x.range.trim() {
            "" => None,
            range => Some(super::req::area(range).ok_or(Error::VerifyFailed)?),
        };
        let go = |s: &str| swap(s, &x.find, &x.with, x.match_case, x.whole_cell);
        for (&(row, col), (value, formula)) in was {
            if area.is_some_and(|a| !a.contains(col, row)) {
                continue;
            }
            let after = match (x.within, formula) {
                (ReplaceIn::Formulas, Some(f)) => {
                    go(&bare(f)).map(|new| Some((Data::Empty, Some(new.trim().to_string()))))
                }
                (ReplaceIn::Values, None) => match value {
                    Data::String(s) => {
                        go(s).map(|new| (!new.is_empty()).then_some((Data::String(new), None)))
                    }
                    Data::Float(_) | Data::Int(_) | Data::DateTime(_) => {
                        let (x, date) = match value {
                            Data::Float(x) => (*x, false),
                            Data::Int(i) => (*i as f64, false),
                            Data::DateTime(d) => (d.as_f64(), true),
                            _ => unreachable!(),
                        };
                        let text = if date {
                            let serial = if self.date1904 { x + OFFSET_1904 } else { x };
                            super::req::date_text(serial).unwrap_or_else(|| number_text(x))
                        } else {
                            number_text(x)
                        };
                        go(&text).map(|new| number_after(&new, self.date1904).map(|d| (d, None)))
                    }
                    _ => None,
                },
                _ => None,
            };
            match after {
                None => {}
                Some(None) => {
                    cells.remove(&(row, col));
                }
                Some(Some(cell)) => {
                    cells.insert((row, col), cell);
                }
            }
        }
        Ok(())
    }

    fn fill(
        &self,
        f: &crate::edit::Fill,
        was: &Contents,
        cells: &mut Contents,
        want: &mut StyleWant,
    ) -> Result<()> {
        let Some(a) = super::req::bounded(&f.range) else {
            return Err(Error::VerifyFailed);
        };
        let right = f.direction == Direction::Right;
        let (c1, r1, c2, r2) = a.bounds();
        for row in r1..=r2 {
            for col in c1..=c2 {
                let (sc, sr) = if right { (c1, row) } else { (col, r1) };
                if (sc, sr) == (col, row) {
                    continue;
                }
                let copy = was.get(&(sr, sc)).map(|(v, formula)| match formula {
                    Some(text) => (
                        Data::Empty,
                        Some(shifted(
                            text,
                            col as i64 - sc as i64,
                            row as i64 - sr as i64,
                            self.names,
                        )),
                    ),
                    None => (v.clone(), None),
                });
                match copy {
                    Some(c) => cells.insert((row, col), c),
                    None => cells.remove(&(row, col)),
                };
                want.push((row, col, self.style(sr, sc)));
            }
        }
        Ok(())
    }

    fn sort(
        &self,
        s: &crate::edit::Sort,
        was: &Contents,
        cells: &mut Contents,
        want: &mut StyleWant,
    ) -> Result<()> {
        // 只写到列的范围：到这几列里文件有格子的最后一行。
        let last = |c1: u32, c2: u32| {
            self.styles
                .into_iter()
                .flat_map(|m| m.keys())
                .filter(|(_, c)| (c1..=c2).contains(c))
                .map(|(r, _)| *r)
                .max()
                .unwrap_or(0)
        };
        let a: Area = super::req::to_last_row(&s.range, last).ok_or(Error::VerifyFailed)?;
        let (c1, r1, wide, tall) = a.bounds();
        // 收到这几列里文件有格子的最后一行、这几行里有格子的最后一列（后面全空，排不排一样）。
        let r2 = last(c1, wide).clamp(r1, tall);
        let c2 = self
            .styles
            .into_iter()
            .flat_map(|m| m.keys())
            .filter(|(r, c)| (r1..=r2).contains(r) && (c1..=wide).contains(c))
            .map(|(_, c)| *c)
            .max()
            .unwrap_or(c1);
        let first = r1 + s.header as u32;
        let header: Vec<(u32, String)> = if s.header {
            (c1..=c2)
                .map(|c| (c, header_text(was.get(&(r1, c)))))
                .filter(|(_, t)| !t.is_empty())
                .collect()
        } else {
            vec![]
        };
        let mut by = vec![];
        for k in &s.by {
            let col = super::req::column(k.column.trim(), &header).ok_or(Error::VerifyFailed)?;
            if !(c1..=wide).contains(&col) {
                return Err(Error::VerifyFailed);
            }
            by.push((col, k.descending));
        }
        let mut rows: Vec<(u32, Vec<Key>)> = (first..=r2)
            .map(|r| (r, by.iter().map(|(c, _)| key(was.get(&(r, *c)))).collect()))
            .collect();
        rows.sort_by(|(_, x), (_, y)| {
            by.iter()
                .enumerate()
                .map(|(k, (_, desc))| order(&x[k], &y[k], *desc))
                .find(|o| o.is_ne())
                .unwrap_or(Ordering::Equal)
        });
        for r in first..=r2 {
            for c in c1..=c2 {
                cells.remove(&(r, c));
            }
        }
        for (k, (old, _)) in rows.into_iter().enumerate() {
            let new = first + k as u32;
            for c in c1..=c2 {
                if let Some((v, formula)) = was.get(&(old, c)) {
                    let formula = formula
                        .as_ref()
                        .map(|f| shifted(f, 0, new as i64 - old as i64, self.names));
                    cells.insert((new, c), (v.clone(), formula));
                }
                want.push((new, c, self.style(old, c)));
            }
        }
        Ok(())
    }
}

/// 比样式：每格按整批的行列去向挪到新位置，没了的（`None`）和没写 `s` 的都当 0。
pub(super) fn styles_match(
    want: &StyleWant,
    got: &Styles,
    place: impl Fn(u32, u32) -> Option<(u32, u32)>,
) -> Result<()> {
    for &(row, col, s) in want {
        let Some(at) = place(row, col) else { continue };
        if got.get(&at).copied().unwrap_or(0) != s.unwrap_or(0) {
            return Err(Error::VerifyFailed);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_move_relative_references() {
        let names = vec![];
        assert_eq!(shifted("B3*2", 0, 1, &names), "B4*2");
        assert_eq!(shifted("$B$3+B$3+$B3", 1, 1, &names), "$B$3+C$3+$B4");
        assert_eq!(
            shifted("SUM(A1:B2)+'x y'!C3", 0, -1, &names),
            "SUM(#REF!)+'x y'!C2"
        );
        assert_eq!(
            shifted("[1]S!A1+A1+\"A1\"", 0, 1, &names),
            "[1]S!A1+A2+\"A1\""
        );
        assert_eq!(
            shifted("SUM(3:5)+SUM(A:B)", 1, 1, &names),
            "SUM(4:6)+SUM(B:C)"
        );
    }

    #[test]
    fn swaps_and_keys() {
        assert_eq!(
            swap("Abc abc", "ABC", "x", false, false).as_deref(),
            Some("x x")
        );
        assert_eq!(
            swap("Abc abc", "abc", "x", true, false).as_deref(),
            Some("Abc x")
        );
        assert_eq!(swap("abc", "ab", "x", false, true), None);
        let words = [
            "a b", "a!b", "a>b", "a1b", "ab", "coop", "co-op", "e", "é", "ea", "阿", "车", "車",
            "大",
        ];
        assert!(words.windows(2).all(|w| text_key(w[0]) < text_key(w[1])));
        assert_eq!(order(&Key::Blank, &Key::Num(1.0), true), Ordering::Greater);
        assert_eq!(
            order(&Key::Num(1.0), &Key::Text(text_key("")), false),
            Ordering::Less
        );
    }
}
