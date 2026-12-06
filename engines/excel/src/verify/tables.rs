//! 增删行列后表格对象的独立核对：自己解开新旧两份的表格对象部件（不用 `crate::tables`，也不调用写入器），
//! 照请求自己算每个表格对象的范围、筛选和排序的范围该变成什么，再和新文件比；没动的表上的表格对象逐字节一样。
//! 新行落在表格里时，没给值的计算列该填的公式也在这里自己算（`Tables::filled`），交给 `compare` 一起比格子。

use super::{At, Contents, Plan, Rows, Workbook, normalized, piece, word_char, worksheet};
use crate::error::{Error, Result};
use crate::xlsx::{Limited, is_too_large};
use calamine::{Data, Reader as _};
use quick_xml::Reader;
use quick_xml::events::Event;
use std::collections::HashMap;
use std::io::{Cursor, Read};

/// 一个表格对象部件里要比的东西。
#[derive(Debug, Clone, PartialEq)]
struct Part {
    path: String,
    xml: String,
    name: String,
    /// (首列, 首行, 末列, 末行)。
    area: (u32, u32, u32, u32),
    header: u32,
    totals: u32,
    columns: Vec<String>,
    /// 每列在汇总行有没有汇总函数（`totalsRowFunction` 不是 `none`）。
    totals_fn: Vec<bool>,
    /// (第几列（从 0 起）, 公式, 是不是数组公式)。
    formulas: Vec<(usize, String, bool)>,
    /// 筛选、排序这些里面的范围：(元素名, 范围)，照部件里的先后。
    inner: Vec<(String, (u32, u32, u32, u32))>,
}

/// 一份工作簿里的表格对象：(小写的表名, 部件)，和读部件时每个部件的大小上限。
pub(super) struct Tables(Vec<(String, Part)>, u64);

/// 读一个部件：部件名照 OPC 不分大小写，解开后超过 `max` 报 `TooLarge`；没有这个部件、读坏了交 `None`。
fn read_zip(
    zip: &mut zip::ZipArchive<Cursor<&[u8]>>,
    name: &str,
    max: u64,
) -> Result<Option<String>> {
    let Some(actual) = zip
        .file_names()
        .filter_map(|n| n.ok())
        .find(|n| n.eq_ignore_ascii_case(name))
        .map(|n| n.into_owned())
    else {
        return Ok(None);
    };
    let Ok(f) = zip.by_name(&actual) else {
        return Ok(None);
    };
    let mut out = vec![];
    match (Limited {
        inner: f,
        left: max,
    })
    .read_to_end(&mut out)
    {
        Ok(_) => Ok(String::from_utf8(out).ok()),
        Err(e) if is_too_large(&e) => Err(Error::TooLarge {
            limit_mb: max / (1024 * 1024),
        }),
        Err(_) => Ok(None),
    }
}

/// OOXML 字符串里的 `_xHHHH_` 换回字（`_x005F_` 是字面的下划线）：列名里的换行这样存。
fn decoded(s: &str) -> String {
    let mut out = String::new();
    let mut units: Vec<u16> = vec![];
    let mut rest = s;
    while !rest.is_empty() {
        let b = rest.as_bytes();
        if b.len() >= 7
            && rest.starts_with("_x")
            && b[6] == b'_'
            && b[2..6].iter().all(u8::is_ascii_hexdigit)
        {
            units.push(u16::from_str_radix(&rest[2..6], 16).unwrap_or(0));
            rest = &rest[7..];
            continue;
        }
        if !units.is_empty() {
            out.push_str(&String::from_utf16_lossy(&units));
            units.clear();
        }
        let c = rest.chars().next().unwrap_or_default();
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out.push_str(&String::from_utf16_lossy(&units));
    out
}

/// 属性值（按本地名找）：读的那一侧的小工具，和写入器无关。
fn value(e: &quick_xml::events::BytesStart, key: &str) -> Option<String> {
    crate::xlsx::attr(e, key)
}

/// `A1:D6` → (1, 1, 4, 6)。
fn area(s: &str) -> Option<(u32, u32, u32, u32)> {
    let (a, b) = s.split_once(':').unwrap_or((s, s));
    let one = |x: &str| {
        let letters: String = x.chars().take_while(char::is_ascii_alphabetic).collect();
        let col = super::column(&letters).filter(|c| *c > 0)?;
        let row: u32 = x[letters.len()..].parse().ok()?;
        Some((col, row))
    };
    let ((c1, r1), (c2, r2)) = (one(a)?, one(b)?);
    Some((c1.min(c2), r1.min(r2), c1.max(c2), r1.max(r2)))
}

/// 关系部件里 (Id, 类型, 目标)，目标相对 `base` 目录解开。
fn relations(xml: &str, base: &str) -> Vec<(String, String, String)> {
    let mut r = Reader::from_str(xml);
    let mut out = vec![];
    loop {
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e))
                if e.local_name().as_ref() == "Relationship"
                    && value(&e, "TargetMode").as_deref() != Some("External") =>
            {
                if let (Some(id), Some(kind), Some(target)) =
                    (value(&e, "Id"), value(&e, "Type"), value(&e, "Target"))
                {
                    let mut parts: Vec<&str> = base.split('/').filter(|p| !p.is_empty()).collect();
                    let target = match target.strip_prefix('/') {
                        Some(abs) => {
                            parts.clear();
                            abs.to_string()
                        }
                        None => target,
                    };
                    for p in target.split('/') {
                        match p {
                            ".." => {
                                parts.pop();
                            }
                            "." | "" => {}
                            p => parts.push(p),
                        }
                    }
                    out.push((id, kind, parts.join("/")));
                }
            }
            Ok(Event::Eof) | Err(_) => return out,
            _ => {}
        }
    }
}

fn parse(path: String, xml: String) -> Option<Part> {
    let mut r = Reader::from_str(&xml);
    let mut part: Option<Part> = None;
    let (mut columns, mut formulas, mut inner) = (vec![], vec![], vec![]);
    let mut totals_fn = vec![];
    loop {
        match r.read_event().ok()? {
            Event::Start(e) | Event::Empty(e) => {
                let local = e.local_name().as_ref().to_string();
                match local.as_str() {
                    // 只认根上的 table：extLst 里的 x14:table 也叫 table。
                    "table" if part.is_none() => {
                        let count =
                            |k: &str, d: u32| value(&e, k).map_or(Some(d), |v| v.parse().ok());
                        part = Some(Part {
                            path: path.clone(),
                            xml: String::new(),
                            name: value(&e, "name")?,
                            area: area(&value(&e, "ref")?)?,
                            header: count("headerRowCount", 1)?,
                            totals: count("totalsRowCount", 0)?,
                            columns: vec![],
                            totals_fn: vec![],
                            formulas: vec![],
                            inner: vec![],
                        });
                    }
                    "tableColumn" => {
                        columns.push(value(&e, "name").unwrap_or_default());
                        totals_fn.push(
                            value(&e, "totalsRowFunction").is_some_and(|f| f.trim() != "none"),
                        );
                    }
                    "calculatedColumnFormula" => {
                        let array = matches!(value(&e, "array").as_deref(), Some("1" | "true"));
                        let end = e.to_end().into_owned();
                        let text = r.read_text(end.name()).ok()?;
                        let text = quick_xml::escape::unescape(&text).ok()?.into_owned();
                        formulas.push((columns.len().checked_sub(1)?, text, array));
                    }
                    "autoFilter" | "sortState" | "sortCondition" => {
                        if let Some(a) = value(&e, "ref") {
                            inner.push((local.clone(), area(&a)?));
                        }
                    }
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let mut part = part?;
    part.xml = xml;
    part.columns = columns;
    part.totals_fn = totals_fn;
    part.formulas = formulas;
    part.inner = inner;
    Some(part)
}

impl Tables {
    /// 解开一份工作簿里的表格对象（`xl/workbook.xml` → 每张表 → 它关系里的 table）。
    pub(super) fn read(bytes: &[u8], max: u64) -> Result<Tables> {
        let fail = || Error::VerifyFailed;
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| fail())?;
        let workbook = read_zip(&mut zip, "xl/workbook.xml", max)?.ok_or_else(fail)?;
        let rels = relations(
            &read_zip(&mut zip, "xl/_rels/workbook.xml.rels", max)?.unwrap_or_default(),
            "xl",
        );
        let mut out = vec![];
        let mut r = Reader::from_str(&workbook);
        loop {
            match r.read_event() {
                Ok(Event::Empty(e) | Event::Start(e)) if e.local_name().as_ref() == "sheet" => {
                    let (Some(name), Some(id)) = (value(&e, "name"), value(&e, "id")) else {
                        continue;
                    };
                    let Some((_, _, sheet)) = rels.iter().find(|(i, ..)| *i == id) else {
                        continue;
                    };
                    let (dir, file) = sheet.rsplit_once('/').unwrap_or(("", sheet));
                    let own = read_zip(&mut zip, &format!("{dir}/_rels/{file}.rels"), max)?
                        .unwrap_or_default();
                    for (_, kind, path) in relations(&own, dir) {
                        if kind.ends_with("/table") {
                            let xml = read_zip(&mut zip, &path, max)?.ok_or_else(fail)?;
                            out.push((name.to_lowercase(), parse(path, xml).ok_or_else(fail)?));
                        }
                    }
                }
                Ok(Event::Eof) => return Ok(Tables(out, max)),
                Err(_) => return Err(fail()),
                _ => {}
            }
        }
    }

    /// 在 `sheet`（小写）第 `after` 行后加的行：落在表格里面（表头行到最后一行数据下面、汇总行上面）时，
    /// 没给值的计算列（公式里只有结构化引用的）该填上计算列的公式。
    pub(super) fn filled(&self, sheet: &str, after: u32, rows: &[Vec<String>]) -> Vec<Vec<String>> {
        let mut rows = rows.to_vec();
        for (_, t) in self.0.iter().filter(|(s, t)| s == sheet && takes(t, after)) {
            for (k, formula, array) in &t.formulas {
                if *array || has_plain_refs(formula) {
                    continue;
                }
                let at = t.area.0 as usize - 1 + k;
                for row in &mut rows {
                    if row.len() <= at {
                        row.resize(at + 1, String::new());
                    }
                    if row[at].trim().is_empty() {
                        row[at] = format!("={formula}");
                    }
                }
            }
        }
        rows
    }

    /// 新文件里的表格对象和照请求算出来的一样吗；表头格子和列名对得上、汇总行里有汇总函数的格子没动
    /// （`original`、`output` 是 calamine 读的新旧两份）。
    pub(super) fn check(
        &self,
        after: &[u8],
        plan: &Plan<'_>,
        original: &mut Workbook<'_>,
        output: &mut Workbook<'_>,
        cancel: Option<&crate::Cancel>,
    ) -> Result<()> {
        let now = Tables::read(after, self.1)?;
        if now.0.len() != self.0.len() {
            return Err(Error::VerifyFailed);
        }
        for (sheet, old) in &self.0 {
            let Some((_, new)) = now.0.iter().find(|(s, p)| s == sheet && p.path == old.path)
            else {
                return Err(Error::VerifyFailed);
            };
            let (rows, cols) = (plan.rows(sheet), plan.cols(sheet));
            if rows.is_none() && cols.is_none() {
                if new.xml != old.xml {
                    return Err(Error::VerifyFailed);
                }
                continue;
            }
            let want = |range: (u32, u32, u32, u32)| -> Option<(u32, u32, u32, u32)> {
                let (c1, r1, c2, r2) = range;
                let (r1, r2) = match rows {
                    Some(rows) => expected_rows(old, rows, r1, r2)?,
                    None => (r1, r2),
                };
                let (c1, c2) = match cols {
                    Some(cols) => (cols.place(At::Old(c1))?, cols.place(At::Old(c2))?),
                    None => (c1, c2),
                };
                Some((c1, r1, c2, r2))
            };
            let inner: Option<Vec<_>> = old
                .inner
                .iter()
                .map(|(k, a)| want(*a).map(|a| (k.clone(), a)))
                .collect();
            let same = Some(new.area) == want(old.area)
                && Some(&new.inner) == inner.as_ref()
                && (
                    new.name.as_str(),
                    new.header,
                    new.totals,
                    &new.columns,
                    &new.formulas,
                ) == (
                    old.name.as_str(),
                    old.header,
                    old.totals,
                    &old.columns,
                    &old.formulas,
                );
            if !same {
                return Err(Error::VerifyFailed);
            }
        }
        self.cells(&now, plan, original, output, cancel)
    }

    /// 表头格子的字和列名一样（原文件里一样的，改完也要一样）；汇总行里有汇总函数的那几格的值没变，
    /// 这张表没增删行列时公式也没变。
    fn cells(
        &self,
        now: &Tables,
        plan: &Plan<'_>,
        original: &mut Workbook<'_>,
        output: &mut Workbook<'_>,
        cancel: Option<&crate::Cancel>,
    ) -> Result<()> {
        let names: Vec<String> = original.sheet_names().to_vec();
        let mut read: HashMap<String, (Contents, Contents)> = HashMap::new();
        let text = |c: &Contents, at: (u32, u32)| match c.get(&at) {
            Some((Data::String(s), _)) => Some(decoded(s)),
            _ => None,
        };
        for (sheet, old) in &self.0 {
            let Some((_, new)) = now.0.iter().find(|(s, p)| s == sheet && p.path == old.path)
            else {
                return Err(Error::VerifyFailed);
            };
            if old.header == 0 && !old.totals_fn.iter().any(|f| *f) {
                continue;
            }
            if !read.contains_key(sheet) {
                let actual = names
                    .iter()
                    .find(|n| n.to_lowercase() == *sheet)
                    .ok_or(Error::VerifyFailed)?;
                let pair = (
                    worksheet(original, actual, cancel)?,
                    worksheet(output, actual, cancel)?,
                );
                read.insert(sheet.clone(), pair);
            }
            let (a, b) = &read[sheet];
            let moved = plan.rows(sheet).is_some() || plan.cols(sheet).is_some();
            for (k, name) in old.columns.iter().enumerate() {
                let (oc, nc) = (old.area.0 + k as u32, new.area.0 + k as u32);
                if old.header > 0
                    && text(a, (old.area.1, oc)) == Some(decoded(name))
                    && text(b, (new.area.1, nc)) != Some(decoded(&new.columns[k]))
                {
                    return Err(Error::VerifyFailed);
                }
                if old.totals > 0 && old.totals_fn.get(k) == Some(&true) {
                    let (x, y) = (a.get(&(old.area.3, oc)), b.get(&(new.area.3, nc)));
                    let same = match (x, y) {
                        (None, None) => true,
                        (Some((xv, xf)), Some((yv, yf))) => {
                            xv == yv
                                && xf.is_some() == yf.is_some()
                                && (moved
                                    || xf.as_deref().map(normalized)
                                        == yf.as_deref().map(normalized))
                        }
                        _ => false,
                    };
                    if !same {
                        return Err(Error::VerifyFailed);
                    }
                }
            }
        }
        Ok(())
    }
}

/// 在原来第 `after` 行后加的行在表格 `t` 里面吗。
fn takes(t: &Part, after: u32) -> bool {
    let (r1, r2) = (t.area.1, t.area.3);
    r1 <= after && (after < r2 || (t.totals == 0 && after == r2))
}

/// 表格 `t` 里一段（原来的第 `a`–`b` 行）改完以后的首末行：表格里面、插在它上面一行到它最后一行之间的新行
/// 算进来，别的照整批的行去向。
fn expected_rows(t: &Part, rows: &Rows, a: u32, b: u32) -> Option<(u32, u32)> {
    let inside: Vec<(u32, u32)> = rows
        .inserts
        .iter()
        .copied()
        .filter(|(after, _)| takes(t, *after) && a <= after + 1 && *after <= b)
        .collect();
    let first = match inside.iter().find(|(after, _)| after + 1 == a) {
        Some(&(after, _)) => rows.place(At::New(after, 0))?,
        None => rows.place(rows.alive_from(At::Old(a))?)?,
    };
    let mut last = rows.place(rows.alive_until(At::Old(b))?)?;
    for (after, n) in inside {
        last = last.max(rows.place(At::New(after, n - 1))?);
    }
    (first <= last).then_some((first, last))
}

/// 公式里有没有 `A1`、`A1:B2`、`3:5` 这样的普通引用（自己扫：跳过字符串、方括号里的结构化引用、函数名）。
fn has_plain_refs(formula: &str) -> bool {
    let chars: Vec<char> = formula.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '"' => {
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    i += 1;
                }
                i += 1;
            }
            '[' => {
                let mut depth = 0;
                while i < chars.len() {
                    depth += (chars[i] == '[') as i32 - (chars[i] == ']') as i32;
                    i += 1;
                    if depth == 0 {
                        break;
                    }
                }
            }
            c if word_char(c) => {
                let n = chars[i..].iter().take_while(|c| word_char(**c)).count();
                let word: String = chars[i..i + n].iter().collect();
                let next = chars.get(i + n).copied();
                if next != Some('(')
                    && next != Some('[')
                    && match piece(&word) {
                        Some(super::Piece::Cell(_)) => true,
                        Some(_) => next == Some(':'),
                        None => false,
                    }
                {
                    return true;
                }
                i += n;
            }
            _ => i += 1,
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_references_are_told_from_structured_ones() {
        assert!(!has_plain_refs(
            "明细[[#This Row],[单价]]*明细[[#This Row],[数量]]"
        ));
        assert!(!has_plain_refs("Sales[[#This Row],[Q1]]*2"));
        assert!(!has_plain_refs("LOG10(明细[[#This Row],[金额]])"));
        assert!(has_plain_refs("B2*2"));
        assert!(has_plain_refs("SUM(数据!$A$1:A3)"));
    }

    #[test]
    fn parts_are_found_in_any_case_and_capped() {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        w.start_file(
            "Xl/Tables/Table1.XML",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        std::io::Write::write_all(&mut w, b"<table/>").unwrap();
        let bytes = w.finish().unwrap().into_inner();
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes.as_slice())).unwrap();
        assert_eq!(
            read_zip(&mut zip, "xl/tables/table1.xml", 100).unwrap(),
            Some("<table/>".into())
        );
        assert!(
            read_zip(&mut zip, "xl/tables/table2.xml", 100)
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            read_zip(&mut zip, "xl/tables/table1.xml", 3),
            Err(Error::TooLarge { .. })
        ));
        assert_eq!(decoded("a_x000a_b_x005F_"), "a\nb_");
    }

    #[test]
    fn table_rows_follow_the_whole_batch() {
        let t = parse(
            "t".into(),
            r#"<table name="明细" ref="A1:C5" totalsRowCount="1"><autoFilter ref="A1:C4"/><tableColumns><tableColumn name="a"/><tableColumn name="b"/><tableColumn name="c"/></tableColumns></table>"#.into(),
        )
        .unwrap();
        // 表头下面加 1 行、最后一行数据下面加 2 行、删第 3 行。
        let rows = Rows::new(vec![3], vec![(1, 1), (4, 2)], crate::addr::MAX_ROW);
        assert_eq!(expected_rows(&t, &rows, 1, 5), Some((1, 7)));
        assert_eq!(expected_rows(&t, &rows, 1, 4), Some((1, 6)));
        // 汇总行下面加的行不进表格。
        let below = Rows::new(vec![], vec![(5, 3)], crate::addr::MAX_ROW);
        assert_eq!(expected_rows(&t, &below, 1, 5), Some((1, 5)));
    }
}
