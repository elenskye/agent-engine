//! 借 Excel 重算后的报告（设计稿 §10）：每个公式格算好的值、出错的、和文件里存的不一样的。
//! `excel_calc` 比的是同一份文件重算前后；改完再算（`excel_edit` 的 `recalc`）把原文件的格子按这批增删行列
//! 挪到新位置再比；新建的（`excel_create`）没有「之前」。

use crate::addr::{cell_name, col_number};
use crate::book::pick_sheet;
use crate::edit::Edit;
use crate::office::{self, Office};
use crate::{Book, Cell, Error, Open, Result, Value};
use serde::Serialize;
use std::collections::HashMap;

/// 重算的报告。三个数是全部的（给了表就只数那张表），`cells` 是列出来的。
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Calc {
    pub formulas: usize,
    pub errors: usize,
    pub changed: usize,
    pub cells: Vec<CalcCell>,
    pub truncated: bool,
}

/// 一个公式格。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CalcCell {
    pub sheet: String,
    pub cell: String,
    pub formula: String,
    pub value: Value,
    /// 文件里存的值；没存、或和算好的一样时没有。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<Value>,
    /// 算好的和文件里存的不一样，或文件里没存。
    pub changed: bool,
    pub error: bool,
}

/// `excel_calc` 的问法。
#[derive(Debug, Clone)]
pub struct CalcAsk {
    pub sheet: Option<String>,
    pub only_errors: bool,
    pub limit: usize,
    pub max_chars: usize,
}

impl Default for CalcAsk {
    fn default() -> Self {
        Self {
            sheet: None,
            only_errors: false,
            limit: 100,
            max_chars: 20000,
        }
    }
}

/// 改完再算、新建再算时最多列几格。
pub const AFTER_EDIT_LIMIT: usize = 50;

/// 借 Excel 把一份文件全量重算，和文件里存的比。
pub fn calc(bytes: &[u8], open: &Open<'_>, office: Office, ask: &CalcAsk) -> Result<Calc> {
    crate::office::check_format(bytes, open, false)?;
    let before = Book::open(bytes, open)?;
    let only = match ask
        .sheet
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(name) => Some(before.sheets[before.index(name)?].name.clone()),
        None => None,
    };
    let after = recalculated(bytes, open, office, &[])?;
    let cells = collect(
        &after,
        only.as_deref(),
        open,
        &mut |sheet, col, row| Some((sheet.to_string(), col, row)),
        Some(&before),
    )?;
    Ok(report(cells, ask.only_errors, ask.limit, ask.max_chars))
}

/// 改完再算：`old` 是原文件，`new` 是这批改动写出的新文件（还没重算）。只列值变了的和出错的。
pub fn after_edit(
    old: &[u8],
    new: &[u8],
    edit: &Edit,
    open: &Open<'_>,
    office: Office,
) -> Result<Calc> {
    after_edit_book(old, new, edit, open, office).map(|(c, _, _)| c)
}

/// 同 [`after_edit`]，另交回 Excel 算好的那份和这一批新建、改过的透视缓存（只有它们让 Excel 刷新，
/// `table::pivots_after` 读刷新后的透视表）。
pub(crate) fn after_edit_book(
    old: &[u8],
    new: &[u8],
    edit: &Edit,
    open: &Open<'_>,
    office: Office,
) -> Result<(Calc, Book, Vec<String>)> {
    let before = Book::open(old, open)?;
    let moves = Moves::of(edit, &before);
    let fresh = office::fresh_caches(old, new, open);
    let after = recalculated(new, open, office, &fresh)?;
    let cells = collect(
        &after,
        None,
        open,
        &mut |sheet, col, row| {
            moves
                .old(sheet, col, row)
                .map(|(c, r)| (sheet.to_string(), c, r))
        },
        Some(&before),
    )?;
    let mut cells: Vec<_> = cells.into_iter().filter(|c| c.changed || c.error).collect();
    let touched = moves.touched();
    // 改到的表排前面（稳定排序，表内照原来的先后）
    cells.sort_by_key(|c| !touched.iter().any(|t| t.eq_ignore_ascii_case(&c.sheet)));
    let mut calc = report(cells, false, AFTER_EDIT_LIMIT, usize::MAX);
    calc.formulas = count_formulas(&after, open)?;
    Ok((calc, after, fresh))
}

/// 新建再算：`new` 是新建的工作簿。列每个公式格。
pub fn after_create(new: &[u8], open: &Open<'_>, office: Office) -> Result<Calc> {
    let after = recalculated(new, open, office, &[])?;
    let cells = collect(&after, None, open, &mut |_, _, _| None, None)?;
    Ok(report(cells, false, AFTER_EDIT_LIMIT, usize::MAX))
}

/// 借 Excel 重算出的 .xlsx 读成一份表格。`fresh` 见 `office::recalc`。
pub(crate) fn recalculated(
    bytes: &[u8],
    open: &Open<'_>,
    office: Office,
    fresh: &[String],
) -> Result<Book> {
    let out = office::recalc(office, bytes, open, fresh)?;
    let name = recalculated_name(open.name);
    let reopen = Open {
        name: &name,
        encoding: None,
        limits: open.limits,
        cancel: open.cancel,
    };
    Book::open(&out, &reopen)
}

/// Excel 另存的一律是 .xlsx。
fn recalculated_name(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => format!("{stem}.xlsx"),
        _ => format!("{name}.xlsx"),
    }
}

/// 之前那份里的位置：表名、列、行。
type At = (String, u32, u32);

/// 每张（或只这一张）表的公式格，带着「之前」的值（`before` 那份里按 `at` 找到的格子）。
fn collect(
    after: &Book,
    only: Option<&str>,
    open: &Open<'_>,
    at: &mut dyn FnMut(&str, u32, u32) -> Option<At>,
    before: Option<&Book>,
) -> Result<Vec<CalcCell>> {
    // 重算后的表名对不上原来的（.ods 的长表名这类）记成 `None`：当作文件里没存
    let mut old_sheets: HashMap<String, Option<crate::Sheet>> = HashMap::new();
    let mut out = vec![];
    for (i, info) in after.sheets.iter().enumerate() {
        if only.is_some_and(|o| !o.eq_ignore_ascii_case(&info.name)) {
            continue;
        }
        let sheet = after.sheet_at(i)?;
        for row in &sheet.rows {
            if let Some(c) = open.cancel {
                c.check()?;
            }
            for cell in &row.cells {
                let Some(formula) = &cell.formula else {
                    continue;
                };
                let old = match (before, at(&info.name, cell.col, row.row)) {
                    (Some(book), Some((name, c, r))) => {
                        if !old_sheets.contains_key(&name) {
                            let s = match book.sheet(&name) {
                                Ok(s) => Some(s),
                                Err(Error::NoSheet { .. }) => None,
                                Err(e) => return Err(e),
                            };
                            old_sheets.insert(name.clone(), s);
                        }
                        old_sheets[&name]
                            .as_ref()
                            .and_then(|s| s.cell(c, r).cloned())
                    }
                    _ => None,
                };
                out.push(entry(
                    &info.name,
                    row.row,
                    cell,
                    formula,
                    old,
                    before.is_none(),
                ));
            }
        }
    }
    Ok(out)
}

fn entry(
    sheet: &str,
    row: u32,
    cell: &Cell,
    formula: &str,
    old: Option<Cell>,
    fresh: bool,
) -> CalcCell {
    let stored = old
        .filter(|o| o.formula.is_some())
        .map(|o| o.value)
        .filter(|v| !v.is_empty());
    let same = stored
        .as_ref()
        .is_some_and(|v| v.display() == cell.value.display());
    CalcCell {
        sheet: sheet.to_string(),
        cell: cell_name(cell.col, row),
        formula: formula.to_string(),
        value: cell.value.clone(),
        before: if same { None } else { stored },
        changed: fresh || !same,
        error: matches!(cell.value, Value::Error(_)),
    }
}

fn count_formulas(book: &Book, open: &Open<'_>) -> Result<usize> {
    let mut n = 0;
    for i in 0..book.sheets.len() {
        if let Some(c) = open.cancel {
            c.check()?;
        }
        n += book
            .sheet_at(i)?
            .rows
            .iter()
            .flat_map(|r| &r.cells)
            .filter(|c| c.formula.is_some())
            .count();
    }
    Ok(n)
}

/// 数一数，排好（出错的、值变了的、其余），截到 `limit` 格。
fn report(mut cells: Vec<CalcCell>, only_errors: bool, limit: usize, max_chars: usize) -> Calc {
    let formulas = cells.len();
    let errors = cells.iter().filter(|c| c.error).count();
    let changed = cells.iter().filter(|c| c.changed).count();
    if only_errors {
        cells.retain(|c| c.error);
    }
    cells.sort_by_key(|c| match (c.error, c.changed) {
        (true, _) => 0,
        (false, true) => 1,
        _ => 2,
    });
    let total = cells.len();
    let mut kept = vec![];
    let mut chars = 0;
    for c in cells.into_iter().take(limit) {
        chars += line(&c).chars().count() + 1;
        if chars > max_chars && !kept.is_empty() {
            break;
        }
        kept.push(c);
    }
    Calc {
        formulas,
        errors,
        changed,
        truncated: kept.len() < total,
        cells: kept,
    }
}

/// 一格写成一行：「「表」格子 =公式 → 值（文件里存的 X）」。
pub fn line(c: &CalcCell) -> String {
    let value = match c.value.display() {
        v if v.is_empty() => "（空）".to_string(),
        v => v,
    };
    let tail = match (&c.before, c.changed) {
        (Some(v), _) => format!("（文件里存的 {}）", v.display()),
        (None, true) => "（文件里没存）".to_string(),
        (None, false) => String::new(),
    };
    format!("「{}」{} ={} → {value}{tail}", c.sheet, c.cell, c.formula)
}

impl Calc {
    /// 开头一行的几个数。
    pub fn summary(&self) -> String {
        format!(
            "公式 {} 格，出错 {} 格，和文件里存的不一样 {} 格",
            self.formulas, self.errors, self.changed
        )
    }

    /// 列出的每格，一格一行。新建的（`fresh`）不写文件里存的。
    pub fn lines(&self, fresh: bool) -> Vec<String> {
        self.cells
            .iter()
            .map(|c| {
                if fresh {
                    format!(
                        "「{}」{} ={} → {}",
                        c.sheet,
                        c.cell,
                        c.formula,
                        c.value.display()
                    )
                } else {
                    line(c)
                }
            })
            .collect()
    }
}

/// 这一批增删行列：每张表原来的行、列挪到哪。位置都按改之前读到的写（`excel_edit` 的约定）。
#[derive(Default)]
struct Moves {
    sheets: HashMap<String, (Axis, Axis)>,
}

#[derive(Default)]
struct Axis {
    /// 排好、去重（`ready` 之后）。
    gone: Vec<u32>,
    /// (在哪之后, 几条)，按位置排好（`ready` 之后）。
    added: Vec<(u32, u32)>,
    /// `added` 的前缀和：`ups[i]` 是前 `i` 处一共加了几条。
    ups: Vec<u32>,
}

impl Axis {
    fn ready(&mut self) {
        self.gone.sort_unstable();
        self.gone.dedup();
        self.added.sort_unstable();
        self.ups = std::iter::once(0)
            .chain(self.added.iter().scan(0u32, |t, (_, n)| {
                *t = t.saturating_add(*n);
                Some(*t)
            }))
            .collect();
    }

    /// 不管删没删：原来的第 `x` 条前面删了几条、加了几条以后排第几。随 `x` 不减。
    fn shifted(&self, x: u32) -> u32 {
        let down = self.gone.partition_point(|&g| g < x) as u32;
        let up = self.ups[self.added.partition_point(|(a, _)| *a < x)];
        (x - down).saturating_add(up)
    }

    /// 原来的第 `x` 行（列）现在在哪；删掉了是 `None`。
    fn new_of(&self, x: u32) -> Option<u32> {
        if self.gone.binary_search(&x).is_ok() {
            return None;
        }
        Some(self.shifted(x))
    }
}

impl Moves {
    fn of(edit: &Edit, book: &Book) -> Moves {
        let names: Vec<String> = book.sheets.iter().map(|s| s.name.clone()).collect();
        let resolve = |s: &str| -> Option<String> {
            let s = s.trim();
            if s.is_empty() {
                return (names.len() == 1).then(|| names[0].clone());
            }
            pick_sheet(names.iter().map(String::as_str), s).map(|i| names[i].clone())
        };
        let mut m = Moves::default();
        let mut add = |s: &str, row: Option<Axis>, col: Option<Axis>| {
            let Some(name) = resolve(s) else { return };
            let e = m.sheets.entry(name).or_default();
            if let Some(a) = row {
                e.0.gone.extend(a.gone);
                e.0.added.extend(a.added);
            }
            if let Some(a) = col {
                e.1.gone.extend(a.gone);
                e.1.added.extend(a.added);
            }
        };
        for c in &edit.changes {
            add(&c.sheet, None, None);
        }
        for a in &edit.add_rows {
            let axis = Axis {
                added: vec![(a.after, a.rows.len() as u32)],
                ..Axis::default()
            };
            add(&a.sheet, Some(axis), None);
        }
        for d in &edit.delete_rows {
            let axis = Axis {
                gone: d.rows.clone(),
                ..Axis::default()
            };
            add(&d.sheet, Some(axis), None);
        }
        for a in &edit.add_cols {
            let after = match a.after.trim() {
                "" => Some(0),
                c => column(c),
            };
            if let Some(after) = after {
                let axis = Axis {
                    added: vec![(after, a.cols.len() as u32)],
                    ..Axis::default()
                };
                add(&a.sheet, None, Some(axis));
            }
        }
        for d in &edit.delete_cols {
            let axis = Axis {
                gone: d.cols.iter().filter_map(|c| column(c)).collect(),
                ..Axis::default()
            };
            add(&d.sheet, None, Some(axis));
        }
        for (rows, cols) in m.sheets.values_mut() {
            rows.ready();
            cols.ready();
        }
        m
    }

    fn touched(&self) -> Vec<String> {
        self.sheets.keys().cloned().collect()
    }

    /// 新文件里 `sheet` 的 (列, 行) 原来在哪；新加的行列里的是 `None`。
    fn old(&self, sheet: &str, col: u32, row: u32) -> Option<(u32, u32)> {
        let Some((rows, cols)) = self
            .sheets
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(sheet))
            .map(|(_, a)| a)
        else {
            return Some((col, row));
        };
        Some((back(cols, col)?, back(rows, row)?))
    }
}

/// 列字母（大小写都认，和写入器一样）→ 第几列。
fn column(c: &str) -> Option<u32> {
    col_number(&c.trim().to_ascii_uppercase())
}

/// `new_of` 反过来：新位置原来是第几（新加的是 `None`）。`shifted` 随原位置不减，二分找第一个排到
/// `new` 的，再跳过删掉的（删掉的和它后面那条排在同一处）。
fn back(axis: &Axis, new: u32) -> Option<u32> {
    if axis.gone.is_empty() && axis.added.is_empty() {
        return Some(new);
    }
    let (mut lo, mut hi) = (1u32, new.saturating_add(axis.gone.len() as u32));
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if axis.shifted(mid) < new {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    let mut x = lo;
    // 跳过连着删掉的一段
    while let Ok(i) = axis.gone.binary_search(&x) {
        let run = axis.gone[i..]
            .iter()
            .enumerate()
            .take_while(|(k, g)| **g == x + *k as u32)
            .count() as u32;
        x += run;
    }
    (axis.new_of(x) == Some(new)).then_some(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_move_with_adds_and_deletes() {
        let mut a = Axis {
            gone: vec![2],
            added: vec![(3, 1)],
            ..Axis::default()
        };
        a.ready();
        assert_eq!(a.new_of(1), Some(1));
        assert_eq!(a.new_of(2), None);
        assert_eq!(a.new_of(3), Some(2));
        assert_eq!(a.new_of(4), Some(4));
        assert_eq!(back(&a, 2), Some(3));
        assert_eq!(back(&a, 3), None, "新加的一行");
        assert_eq!(back(&a, 4), Some(4));
    }

    /// 二分的 `back` 和逐个试的一样，连着删、加在删掉的旁边、删加同一处都对。
    #[test]
    fn back_matches_trying_each() {
        type Case<'a> = (&'a [u32], &'a [(u32, u32)]);
        let cases: &[Case] = &[
            (&[2, 3, 4, 9], &[(1, 2), (4, 3), (20, 1)]),
            (&[5, 5, 1], &[(0, 1), (5, 2)]),
            (&[], &[(0, 4)]),
            (&[1, 2, 3, 4, 5, 6], &[]),
            (&[10], &[(9, 1), (10, 1)]),
        ];
        for (gone, added) in cases {
            let mut a = Axis {
                gone: gone.to_vec(),
                added: added.to_vec(),
                ..Axis::default()
            };
            a.ready();
            for new in 1..40 {
                let slow = (1..80).find(|&x| a.new_of(x) == Some(new));
                assert_eq!(back(&a, new), slow, "{gone:?} {added:?} 新的第 {new}");
            }
        }
    }

    #[test]
    fn column_letters_in_either_case() {
        assert_eq!(column(" b "), Some(2));
        assert_eq!(column("AA"), Some(27));
    }

    #[test]
    fn lines_say_what_the_file_had() {
        let mut c = CalcCell {
            sheet: "预算".into(),
            cell: "B4".into(),
            formula: "SUM(B2:B3)".into(),
            value: Value::Number(3320.5),
            before: Some(Value::Number(3120.5)),
            changed: true,
            error: false,
        };
        assert_eq!(
            line(&c),
            "「预算」B4 =SUM(B2:B3) → 3320.5（文件里存的 3120.5）"
        );
        c.before = None;
        assert_eq!(line(&c), "「预算」B4 =SUM(B2:B3) → 3320.5（文件里没存）");
        c.changed = false;
        assert_eq!(line(&c), "「预算」B4 =SUM(B2:B3) → 3320.5");
    }
}
