//! 增删行列后表格对象的独立核对：自己解开新旧两份的表格对象部件（不用 `crate::tables`，也不调用写入器），
//! 照请求自己算每个表格对象的范围、筛选和排序的范围该变成什么，再和新文件比；没动的表上的表格对象逐字节一样。
//! 新行落在表格里时，没给值的计算列该填的公式也在这里自己算（`Tables::filled`），交给 `compare` 一起比格子。

use super::pkg::Zip;
use super::{At, Contents, Plan, Rows, Workbook, normalized, piece, word_char, worksheet};
use crate::error::{Error, Result};
use calamine::{Data, Reader as _};
use quick_xml::Reader;
use quick_xml::events::Event;
use std::collections::{HashMap, HashSet};

/// 一个表格对象部件里要比的东西。
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Part {
    pub(super) path: String,
    pub(super) xml: String,
    pub(super) name: String,
    /// (首列, 首行, 末列, 末行)。
    pub(super) area: (u32, u32, u32, u32),
    pub(super) header: u32,
    pub(super) totals: u32,
    pub(super) columns: Vec<String>,
    /// 每列在汇总行有没有汇总函数（`totalsRowFunction` 不是 `none`）。
    pub(super) totals_fn: Vec<bool>,
    /// (第几列（从 0 起）, 公式, 是不是数组公式)。
    pub(super) formulas: Vec<(usize, String, bool)>,
    /// 筛选、排序这些里面的范围：(元素名, 范围)，照部件里的先后。
    pub(super) inner: Vec<(String, (u32, u32, u32, u32))>,
    /// 表格 `id`、`name` 属性（`name` 字段是公式里用的 `displayName`）、样式名。
    pub(super) id: u32,
    pub(super) attr_name: String,
    pub(super) style: Option<String>,
    /// 每列的 `id`、汇总行的标签和函数（`totalsRowLabel`、`totalsRowFunction`）。
    pub(super) col_ids: Vec<u32>,
    pub(super) totals_label: Vec<Option<String>>,
    pub(super) totals_func: Vec<Option<String>>,
    /// `tableType`（没写是 `worksheet`）、筛选条件的列（`filterColumn colId`，照先后）。
    pub(super) kind: String,
    pub(super) filter_ids: Vec<u32>,
}

/// 一份工作簿里的表格对象：(小写的表名, 部件)，和读部件时每个部件的大小上限。
pub(super) struct Tables(pub(super) Vec<(String, Part)>, pub(super) u64);

/// OOXML 字符串里的 `_xHHHH_` 换回字（`_x005F_` 是字面的下划线）：列名里的换行这样存。
pub(super) fn decoded(s: &str) -> String {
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
    crate::xml::attr(e, key)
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

fn parse(path: String, xml: String) -> Option<Part> {
    let mut r = Reader::from_str(&xml);
    let mut part: Option<Part> = None;
    let (mut columns, mut formulas, mut inner) = (vec![], vec![], vec![]);
    let mut totals_fn = vec![];
    let (mut col_ids, mut labels, mut funcs, mut style) = (vec![], vec![], vec![], None);
    let mut filter_ids = vec![];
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
                            // 公式里用 displayName，没有时用 name 属性
                            name: value(&e, "displayName").or_else(|| value(&e, "name"))?,
                            area: area(&value(&e, "ref")?)?,
                            header: count("headerRowCount", 1)?,
                            totals: count("totalsRowCount", 0)?,
                            columns: vec![],
                            totals_fn: vec![],
                            formulas: vec![],
                            inner: vec![],
                            id: value(&e, "id").and_then(|v| v.parse().ok()).unwrap_or(0),
                            attr_name: value(&e, "name").unwrap_or_default(),
                            style: None,
                            col_ids: vec![],
                            totals_label: vec![],
                            totals_func: vec![],
                            kind: value(&e, "tableType").unwrap_or_else(|| "worksheet".into()),
                            filter_ids: vec![],
                        });
                    }
                    "tableColumn" => {
                        columns.push(value(&e, "name").unwrap_or_default());
                        totals_fn.push(
                            value(&e, "totalsRowFunction").is_some_and(|f| f.trim() != "none"),
                        );
                        col_ids.push(value(&e, "id").and_then(|v| v.parse().ok()).unwrap_or(0));
                        labels.push(value(&e, "totalsRowLabel"));
                        funcs.push(value(&e, "totalsRowFunction").filter(|f| f != "none"));
                    }
                    "filterColumn" => {
                        filter_ids.push(value(&e, "colId")?.parse().ok()?);
                    }
                    "tableStyleInfo" => {
                        style = value(&e, "name").filter(|n| !n.is_empty());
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
    part.style = style;
    part.col_ids = col_ids;
    part.totals_label = labels;
    part.totals_func = funcs;
    part.filter_ids = filter_ids;
    Some(part)
}

impl Tables {
    /// 解开一份工作簿里的表格对象（工作簿 → 每张表 → 它关系里的 table）。
    pub(super) fn read(bytes: &[u8], max: u64) -> Result<Tables> {
        let fail = || Error::VerifyFailed;
        let zip = Zip::open(bytes, max)?;
        let mut out = vec![];
        for (name, sheet) in zip.sheets()? {
            let Some(sheet) = sheet else {
                continue;
            };
            for rel in zip.rels(&sheet.target)? {
                if rel.kind == "table" {
                    let xml = zip.text(&rel.target)?.ok_or_else(fail)?;
                    out.push((
                        name.to_lowercase(),
                        parse(rel.target, xml).ok_or_else(fail)?,
                    ));
                }
            }
        }
        Ok(Tables(out, max))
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

    /// 这一批表格对象里的列怎么变（照请求自己算，`docs/design.md` §8.6「列名的规矩」）：改表头格子 = 改列名，表格里面（含
    /// 紧挨着最后一列右边）加的列定下列名，删的列去掉。`request` 里写进表头的值换成写下去的列名（`'` 开头的字），
    /// 后面算格子照它算。
    pub(super) fn columns(
        &self,
        request: &mut crate::edit::Edit,
        sheets: &[calamine::Sheet],
    ) -> Result<Cols> {
        let mut cols = Cols::default();
        for (sheet, t) in &self.0 {
            let list = t
                .columns
                .iter()
                .enumerate()
                .map(|(k, n)| ColWant {
                    from: Some(t.area.0 + k as u32),
                    name: decoded(n),
                })
                .collect();
            cols.wants.insert(t.path.clone(), list);
            cols.areas.push((sheet.clone(), t.name.clone(), t.area));
        }
        for change in &mut request.changes {
            let sheet = super::resolve(sheets, &change.sheet)?;
            let (col, row) = crate::addr::parse_cell(&change.cell).ok_or(Error::VerifyFailed)?;
            let Some((_, t)) = self.0.iter().find(|(s, t)| {
                *s == sheet
                    && t.header > 0
                    && t.area.1 == row
                    && (t.area.0..=t.area.2).contains(&col)
            }) else {
                continue;
            };
            let list = cols.wants.get_mut(&t.path).ok_or(Error::VerifyFailed)?;
            let k = list
                .iter()
                .position(|c| c.from == Some(col))
                .ok_or(Error::VerifyFailed)?;
            let others: Vec<String> = list
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != k)
                .map(|(_, c)| c.name.clone())
                .collect();
            let name = fresh_names(&[header_text(&change.value)], &others).remove(0);
            change.value = format!("'{name}");
            if name != list[k].name {
                cols.renames
                    .push((t.name.clone(), list[k].name.clone(), name.clone()));
                list[k].name = name;
            }
        }
        for add in &mut request.add_cols {
            let sheet = super::resolve(sheets, &add.sheet)?;
            let after = super::column(&add.after).ok_or(Error::VerifyFailed)?;
            for (_, t) in self
                .0
                .iter()
                .filter(|(s, t)| *s == sheet && t.kind == "worksheet")
            {
                if !(t.area.0 <= after && after <= t.area.2) {
                    continue;
                }
                let header = (t.header > 0).then_some(t.area.1);
                let given: Vec<Option<String>> = add
                    .cols
                    .iter()
                    .map(|c| match header {
                        Some(r) if r >= add.from_row => c
                            .get((r - add.from_row) as usize)
                            .and_then(|v| header_text(v)),
                        _ => None,
                    })
                    .collect();
                let list = cols.wants.get_mut(&t.path).ok_or(Error::VerifyFailed)?;
                let taken: Vec<String> = list.iter().map(|c| c.name.clone()).collect();
                let names = fresh_names(&given, &taken);
                if let Some(r) = header {
                    if add.from_row > r {
                        let pad = (add.from_row - r) as usize;
                        for c in &mut add.cols {
                            let mut v = vec![String::new(); pad];
                            v.append(c);
                            *c = v;
                        }
                        add.from_row = r;
                    }
                    let at = (r - add.from_row) as usize;
                    for (c, n) in add.cols.iter_mut().zip(&names) {
                        if c.len() <= at {
                            c.resize(at + 1, String::new());
                        }
                        c[at] = format!("'{n}");
                    }
                }
                let at = list
                    .iter()
                    .position(|c| c.from == Some(after))
                    .ok_or(Error::VerifyFailed)?
                    + 1;
                let fresh = names.into_iter().map(|name| ColWant { from: None, name });
                list.splice(at..at, fresh);
            }
        }
        for delete in &request.delete_cols {
            let sheet = super::resolve(sheets, &delete.sheet)?;
            for letters in &delete.cols {
                let col = super::column(letters).ok_or(Error::VerifyFailed)?;
                for (_, t) in self.0.iter().filter(|(s, _)| *s == sheet) {
                    if let Some(list) = cols.wants.get_mut(&t.path) {
                        list.retain(|c| c.from != Some(col));
                    }
                }
            }
        }
        Ok(cols)
    }

    /// 新文件里的表格对象和照请求算出来的一样吗；表头格子和列名对得上、汇总行里有汇总函数的格子没动
    /// （`original`、`output` 是 calamine 读的新旧两份）。
    pub(super) fn check(
        &self,
        after: &[u8],
        plan: &Plan<'_>,
        want: &Cols,
        books: (&mut Workbook<'_>, &mut Workbook<'_>),
        read: Read<'_>,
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
            if rows.is_none() && cols.is_none() && want.renames.is_empty() {
                if new.xml != old.xml {
                    return Err(Error::VerifyFailed);
                }
                continue;
            }
            let wants = want.wants.get(&old.path).ok_or(Error::VerifyFailed)?;
            // 紧挨着表格最后一列右边加的列扩进表格（表格、筛选、排序停在最后一列的）。
            let grow = cols
                .filter(|_| old.kind == "worksheet")
                .and_then(|c| c.inserts.iter().find(|(a, _)| *a == old.area.2).copied());
            let col_span = |a: u32, b: u32, whole: bool| -> Option<(u32, u32)> {
                let Some(c) = cols else { return Some((a, b)) };
                let x = c.place(c.alive_from(At::Old(a))?)?;
                let mut y = c.place(c.alive_until(At::Old(b))?)?;
                if let (true, true, Some((after, n))) = (whole, b == old.area.2, grow) {
                    y = y.max(c.place(At::New(after, n - 1))?);
                }
                (x <= y).then_some((x, y))
            };
            let span = |range: (u32, u32, u32, u32), whole: bool| -> Option<(u32, u32, u32, u32)> {
                let (c1, r1, c2, r2) = range;
                let (r1, r2) = match rows {
                    Some(rows) => expected_rows(old, rows, r1, r2)?,
                    None => (r1, r2),
                };
                let (c1, c2) = col_span(c1, c2, whole)?;
                Some((c1, r1, c2, r2))
            };
            // 删掉的列上的排序条件去掉，一条不剩时连 sortState 去掉。
            let gone = |c: u32| cols.is_some_and(|l| l.is_deleted(c));
            let mut inner: Vec<Option<Ranged>> = vec![];
            let mut state: Option<(usize, usize, usize)> = None;
            let close = |inner: &mut Vec<Option<Ranged>>, state: Option<(usize, usize, usize)>| {
                if let Some((at, all, dead)) = state
                    && all > 0
                    && all == dead
                {
                    inner[at] = None;
                }
            };
            for (k, a) in &old.inner {
                match k.as_str() {
                    "sortState" => {
                        close(&mut inner, state);
                        state = Some((inner.len(), 0, 0));
                    }
                    "sortCondition" => {
                        if let Some(s) = &mut state {
                            s.1 += 1;
                            if gone(a.0) {
                                s.2 += 1;
                                continue;
                            }
                        }
                    }
                    _ => {}
                }
                let moved = span(*a, k != "sortCondition").ok_or(Error::VerifyFailed)?;
                inner.push(Some((k.clone(), moved)));
            }
            close(&mut inner, state);
            let inner: Vec<_> = inner.into_iter().flatten().collect();
            let place_of = |orig: u32| wants.iter().position(|c| c.from == Some(orig));
            let filters: Option<Vec<u32>> = old
                .filter_ids
                .iter()
                .map(|id| Some(place_of(old.area.0 + id).map(|p| p as u32)))
                .collect::<Option<Vec<Option<u32>>>>()
                .map(|v| v.into_iter().flatten().collect());
            let renamed = |f: &str| {
                let mut f = f.to_string();
                for (t, o, n) in &want.renames {
                    f = super::structured::renamed_column(&f, t, Some(&old.name), o, n);
                }
                normalized(&f)
            };
            let formulas: Vec<(usize, String, bool)> = old
                .formulas
                .iter()
                .filter_map(|(k, f, arr)| {
                    let at = place_of(old.area.0 + *k as u32)?;
                    Some((at, renamed(f), *arr))
                })
                .collect();
            let got_formulas: Vec<(usize, String, bool)> = new
                .formulas
                .iter()
                .map(|(k, f, arr)| (*k, normalized(f), *arr))
                .collect();
            let totals_fn: Vec<bool> = wants
                .iter()
                .map(|c| {
                    c.from
                        .is_some_and(|o| old.totals_fn[(o - old.area.0) as usize])
                })
                .collect();
            let names: Vec<String> = new.columns.iter().map(|c| decoded(c)).collect();
            let expected: Vec<&String> = wants.iter().map(|c| &c.name).collect();
            let mut ids = new.col_ids.clone();
            ids.sort_unstable();
            ids.dedup();
            let same = Some(new.area) == span(old.area, true)
                && new.inner == inner
                && Some(&new.filter_ids) == filters.as_ref()
                && names.iter().collect::<Vec<_>>() == expected
                && ids.len() == new.col_ids.len()
                && formulas == got_formulas
                && new.totals_fn == totals_fn
                && (new.name.as_str(), new.header, new.totals, &new.style)
                    == (old.name.as_str(), old.header, old.totals, &old.style);
            if !same {
                return Err(Error::VerifyFailed);
            }
        }
        self.cells(&now, plan, want, books, read, cancel)
    }

    /// `sheet`（小写）的第 `row` 行是不是表格对象的表头；不在表格对象里交 `None`。
    pub(super) fn is_header(&self, sheet: &str, row: u32) -> Option<bool> {
        self.0
            .iter()
            .find(|(s, t)| s == sheet && (t.area.1..=t.area.3).contains(&row))
            .map(|(_, t)| t.header > 0 && t.area.1 == row)
    }

    /// 每张表上表格对象的表头行、汇总行（小写的表名 → 行号）：`cells` 要比的格子都在这几行上。
    pub(super) fn edge_rows(&self) -> HashMap<String, HashSet<u32>> {
        let mut out: HashMap<String, HashSet<u32>> = HashMap::new();
        for (sheet, t) in &self.0 {
            let rows = out.entry(sheet.clone()).or_default();
            if t.header > 0 {
                rows.insert(t.area.1);
            }
            if t.totals > 0 {
                rows.insert(t.area.3);
            }
        }
        out
    }

    /// 表头格子的字和列名一样（原文件里一样的、改了名的、新加的列，改完都要一样）；汇总行里有汇总函数的那几格
    /// 的值没变，这张表没增删行列、没改列名时公式也没变。
    fn cells(
        &self,
        now: &Tables,
        plan: &Plan<'_>,
        want: &Cols,
        (original, output): (&mut Workbook<'_>, &mut Workbook<'_>),
        (seen, skip): Read<'_>,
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
            // 新旧一定一样的表（`verify.rs` 的 `skip`）：表头、汇总行都没变，不用读。
            if skip(sheet) {
                continue;
            }
            if let Some(pair) = seen.get(sheet) {
                read.entry(sheet.clone()).or_insert_with(|| pair.clone());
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
            let moved = plan.rows(sheet).is_some()
                || plan.cols(sheet).is_some()
                || !want.renames.is_empty();
            let wants = want.wants.get(&old.path).ok_or(Error::VerifyFailed)?;
            for (j, w) in wants.iter().enumerate() {
                let nc = new.area.0 + j as u32;
                let Some(oc) = w.from else {
                    if new.header > 0 && text(b, (new.area.1, nc)).as_ref() != Some(&w.name) {
                        return Err(Error::VerifyFailed);
                    }
                    continue;
                };
                let k = (oc - old.area.0) as usize;
                let renamed = w.name != decoded(&old.columns[k]);
                if old.header > 0
                    && (renamed || text(a, (old.area.1, oc)) == Some(decoded(&old.columns[k])))
                    && text(b, (new.area.1, nc)).as_ref() != Some(&w.name)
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

/// 表格对象里一列改完的样子：从原来的第几列来（新加的是 `None`），列名。
#[derive(Debug, Clone)]
pub(super) struct ColWant {
    pub(super) from: Option<u32>,
    pub(super) name: String,
}

/// 这一批表格对象的列：改的名、每个表格（部件）改完的列、每个表格原来在哪（认公式在哪个表格里）。
#[derive(Debug, Default)]
pub(super) struct Cols {
    /// (表格名, 旧列名, 新列名)，照先后。
    pub(super) renames: Vec<(String, String, String)>,
    pub(super) wants: HashMap<String, Vec<ColWant>>,
    /// (小写的表名, 表格名, 原来的范围)。
    pub(super) areas: Vec<TableArea>,
}

/// 表格对象里带范围的一个元素：(元素名, 范围)。
type Ranged = (String, (u32, u32, u32, u32));
/// 主核对读过的表头行、汇总行（小写的表名 → (原来的, 新的)），和新旧一定一样、不用读的表。
pub(super) type Read<'a> = (
    &'a HashMap<String, (Contents, Contents)>,
    &'a dyn Fn(&str) -> bool,
);
/// 表格对象在哪：(小写的表名, 表格名, (首列, 首行, 末列, 末行))。
pub(super) type TableArea = (String, String, (u32, u32, u32, u32));

/// 写进表头的一格当列名的字：`'` 开头的去掉 `'`；空的交 `None`（起「列N」）。
fn header_text(value: &str) -> Option<String> {
    let v = value.trim();
    let v = v.strip_prefix('\'').unwrap_or(v);
    (!v.is_empty()).then(|| v.to_string())
}

/// 一批新列名（自己的一份）：给了字的照字，不分大小写和 `taken`、前面定的重名时加 2、3……（也不和这一批别处
/// 给的字撞）；没给的起「列N」。
fn fresh_names(given: &[Option<String>], taken: &[String]) -> Vec<String> {
    let low = |s: &str| s.to_lowercase();
    let mut used: Vec<String> = taken.iter().map(|t| low(t)).collect();
    let wanted: Vec<String> = given.iter().flatten().map(|g| low(g)).collect();
    let mut out = vec![];
    for g in given {
        let free =
            |n: &String, used: &[String]| !used.contains(&low(n)) && !wanted.contains(&low(n));
        let name = match g {
            Some(b) if !used.contains(&low(b)) => b.clone(),
            Some(b) => (2..)
                .map(|k| format!("{b}{k}"))
                .find(|n| free(n, &used))
                .unwrap_or_default(),
            None => (1..)
                .map(|k| format!("列{k}"))
                .find(|n| free(n, &used))
                .unwrap_or_default(),
        };
        used.push(low(&name));
        out.push(name);
    }
    out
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
pub(super) fn has_plain_refs(formula: &str) -> bool {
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
                    && match piece(&word, &[]) {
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
        let zip = Zip::open(&bytes, 100).unwrap();
        assert_eq!(
            zip.text("xl/tables/table1.xml").unwrap(),
            Some("<table/>".into())
        );
        assert!(zip.text("xl/tables/table2.xml").unwrap().is_none());
        assert!(matches!(
            Zip::open(&bytes, 3).unwrap().text("xl/tables/table1.xml"),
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
