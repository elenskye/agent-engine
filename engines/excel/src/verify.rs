//! 独立核对：用另一个读法（calamine）把同一份文件再读一遍，逐格比值和公式。
//! 读入用 against_calamine 检查。写出用 compare 重放坐标与值的变化，核对通过才交文件。

use crate::addr::cell_name;
use crate::book::{Book, SheetKind};
use crate::error::{Error, Result};
use crate::formula::no_prefix;
use crate::value::{OFFSET_1904, Value, parse_date};
use calamine::{Data, Reader};
use serde::Serialize;
use std::collections::HashMap;
use std::io::Cursor;

/// 一处对不上。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Problem {
    pub sheet: String,
    pub cell: String,
    /// 本引擎读到的、calamine 读到的（都写成文字）。
    pub ours: String,
    pub theirs: String,
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "「{}」{}：本引擎 {:?}，calamine {:?}",
            self.sheet, self.cell, self.ours, self.theirs
        )
    }
}

/// 逐格比值和公式。calamine 打不开整份文件时报 `Damaged`；某张表它读不了，这张表记一处问题。
pub fn against_calamine(bytes: &[u8], book: &Book) -> Result<Vec<Problem>> {
    let mut wb =
        calamine::open_workbook_auto_from_rs(Cursor::new(bytes)).map_err(|_| Error::Damaged {
            part: "另一个读法",
        })?;
    let mut out = vec![];
    for (idx, info) in book.sheets.iter().enumerate() {
        if info.kind != SheetKind::Worksheet {
            continue;
        }
        let s = book.sheet_at(idx)?;
        let problem = |cell: &str, ours: String, theirs: String| Problem {
            sheet: s.name.clone(),
            cell: cell.into(),
            ours,
            theirs,
        };
        let range = match wb.worksheet_range(&s.name) {
            Ok(r) => r,
            Err(e) => {
                out.push(problem("", "能读".into(), format!("读不了：{e}")));
                continue;
            }
        };
        let mut theirs: HashMap<(u32, u32), Data> = HashMap::new();
        if let Some((r0, c0)) = range.start() {
            for (r, c, d) in range.used_cells() {
                theirs.insert((c0 + c as u32 + 1, r0 + r as u32 + 1), d.clone());
            }
        }
        let mut formulas: HashMap<(u32, u32), String> = HashMap::new();
        if let Ok(fr) = wb.worksheet_formula(&s.name)
            && let Some((r0, c0)) = fr.start()
        {
            for (r, c, f) in fr.used_cells() {
                if !f.is_empty() {
                    formulas.insert((c0 + c as u32 + 1, r0 + r as u32 + 1), no_prefix(f));
                }
            }
        }
        for row in &s.rows {
            for c in &row.cells {
                let at = (c.col, row.row);
                let name = cell_name(c.col, row.row);
                let other = theirs.remove(&at).unwrap_or(Data::Empty);
                if !same(&c.value, &other, book.date1904) {
                    out.push(problem(&name, describe(&c.value), format!("{other:?}")));
                }
                let theirs_f = formulas.remove(&at);
                if c.formula != theirs_f {
                    out.push(problem(
                        &name,
                        format!("公式 {:?}", c.formula),
                        format!("公式 {theirs_f:?}"),
                    ));
                }
            }
        }
        // calamine 有、本引擎没有的
        let mut rest: Vec<((u32, u32), Data)> = theirs
            .into_iter()
            .filter(|(_, d)| {
                !matches!(d, Data::Empty) && !matches!(d, Data::String(s) if s.is_empty())
            })
            .collect();
        rest.sort_by_key(|((c, r), _)| (*r, *c));
        for ((c, r), d) in rest {
            out.push(problem(&cell_name(c, r), "空的".into(), format!("{d:?}")));
        }
        let mut rest: Vec<((u32, u32), String)> = formulas.into_iter().collect();
        rest.sort_by_key(|((c, r), _)| (*r, *c));
        for ((c, r), f) in rest {
            out.push(problem(
                &cell_name(c, r),
                "没有公式".into(),
                format!("公式 {f:?}"),
            ));
        }
    }
    Ok(out)
}

fn describe(v: &Value) -> String {
    format!("{v:?}")
}

fn close(a: f64, b: f64) -> bool {
    a == b || (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

/// 同一个值：数字、日期、百分比按数比（类型可以不同，日期格式的认法两边可能不一样），文字逐字比。
fn same(ours: &Value, theirs: &Data, date1904: bool) -> bool {
    let our_number = match ours {
        Value::Number(x) | Value::Percent(x) => Some(*x),
        Value::Date { serial, .. } => Some(if date1904 {
            serial - OFFSET_1904
        } else {
            *serial
        }),
        _ => None,
    };
    match theirs {
        Data::Int(i) => our_number.is_some_and(|x| close(x, *i as f64)),
        Data::Float(f) => our_number.is_some_and(|x| close(x, *f)),
        Data::DateTime(d) => our_number.is_some_and(|x| close(x, d.as_f64())),
        Data::DateTimeIso(s) => match (ours, parse_date(s)) {
            (Value::Date { serial, .. }, Some(t)) => close(*serial, t),
            _ => false,
        },
        Data::DurationIso(_) => our_number.is_some(),
        Data::String(s) => match ours {
            Value::Text(t) => t == s,
            Value::Empty => s.is_empty(),
            _ => false,
        },
        Data::Bool(b) => *ours == Value::Bool(*b),
        Data::Error(e) => *ours == Value::Error(e.to_string()),
        Data::Empty => match ours {
            Value::Empty => true,
            Value::Text(t) => t.is_empty(),
            _ => false,
        },
    }
}

/// 从另一个解析器逐格读取，只存有值或公式的格子。最远一格在 XFD 也不展开矩形。
type Contents = HashMap<(u32, u32), (Data, Option<String>)>;
type Workbook<'a> = calamine::Xlsx<Cursor<&'a [u8]>>;

fn worksheet(
    book: &mut Workbook<'_>,
    sheet: &str,
    cancel: Option<&crate::Cancel>,
) -> Result<Contents> {
    let mut cells = Contents::new();
    let mut reader = book
        .worksheet_cells_reader(sheet)
        .map_err(|_| Error::VerifyFailed)?;
    while let Some(c) = reader
        .next_cell_with_formula()
        .map_err(|_| Error::VerifyFailed)?
    {
        if let Some(cancel) = cancel {
            cancel.check()?;
        }
        let value = match Data::from(c.value) {
            Data::Int(i) => Data::Float(i as f64),
            Data::String(s) if s.is_empty() => Data::Empty,
            other => other,
        };
        let formula = c.formula.filter(|s| !s.is_empty());
        if value != Data::Empty || formula.is_some() {
            cells.insert((c.pos.0 + 1, c.pos.1 + 1), (value, formula));
        }
    }
    Ok(cells)
}

fn expect_value(cells: &mut Contents, pos: (u32, u32), value: &str, date1904: bool) -> Result<()> {
    use crate::ooxml_edit::{Typed, typed};
    let old = cells.remove(&pos);
    let old_text = match &old {
        Some((Data::String(s), _)) => Some(s.as_str()),
        _ => None,
    };
    let was_date = matches!(old, Some((Data::DateTime(_), _)));
    let typed = typed(value, old_text, old_text.is_some(), was_date, date1904)
        .map_err(|_| Error::VerifyFailed)?;
    let cell = match typed {
        Typed::Empty => return Ok(()),
        Typed::Text(s) if s.is_empty() => return Ok(()),
        Typed::Text(s) => (Data::String(s), None),
        Typed::Num(n) | Typed::Date(n) | Typed::Percent(n) => (Data::Float(n), None),
        Typed::Bool(b) => (Data::Bool(b), None),
        Typed::Formula(f) => (Data::Empty, Some(f)),
    };
    cells.insert(pos, cell);
    Ok(())
}

fn check_contents(expected: Contents, mut actual: Contents) -> Result<()> {
    if expected.len() != actual.len() {
        return Err(Error::VerifyFailed);
    }
    for (pos, (value, formula)) in expected {
        let Some((got, got_formula)) = actual.remove(&pos) else {
            return Err(Error::VerifyFailed);
        };
        // 日期在文件中存为数字，格式可以从插入位置的上一行继承。
        let same_value = match (&value, &got) {
            (Data::Float(n), Data::DateTime(d)) => close(*n, d.as_f64()),
            _ => value == got,
        };
        if !same_value || formula != got_formula {
            return Err(Error::VerifyFailed);
        }
    }
    Ok(())
}

pub(crate) fn created(
    bytes: &[u8],
    sheets: &[crate::edit::NewSheet],
    cancel: Option<&crate::Cancel>,
) -> Result<()> {
    let mut out = Workbook::new(Cursor::new(bytes)).map_err(|_| Error::VerifyFailed)?;
    if out.sheet_names().iter().ne(sheets.iter().map(|s| &s.name)) {
        return Err(Error::VerifyFailed);
    }
    for sheet in sheets {
        let mut expected = Contents::new();
        for (r, row) in sheet.rows.iter().enumerate() {
            if let Some(cancel) = cancel {
                cancel.check()?;
            }
            for (c, value) in row.iter().enumerate() {
                expect_value(&mut expected, (r as u32 + 1, c as u32 + 1), value, false)?;
            }
        }
        check_contents(expected, worksheet(&mut out, &sheet.name, cancel)?)?;
    }
    Ok(())
}

/// 用 calamine 独立读取新旧工作簿，按原行号重放请求，再逐格核对值、缓存结果和公式。
pub fn compare(
    before: &[u8],
    after: &[u8],
    request: &crate::edit::Edit,
    open: &crate::Open<'_>,
) -> Result<()> {
    use crate::ooxml_edit::{Move, grown_formula, grows, moved_formula};
    let mut original = Workbook::new(Cursor::new(before)).map_err(|_| Error::VerifyFailed)?;
    let mut output = Workbook::new(Cursor::new(after)).map_err(|_| Error::VerifyFailed)?;
    if original.sheets_metadata() != output.sheets_metadata()
        || original.has_1904_epoch() != output.has_1904_epoch()
    {
        return Err(Error::VerifyFailed);
    }
    let sheets = original.sheets_metadata().to_vec();
    let resolve = |name: &str| {
        let wanted = name.trim().to_lowercase();
        sheets
            .iter()
            .find(|s| (wanted.is_empty() && sheets.len() == 1) || s.name.to_lowercase() == wanted)
            .map(|s| s.name.as_str())
            .ok_or(Error::VerifyFailed)
    };
    let mut moves = Vec::new();
    for add in &request.add_rows {
        moves.push((
            resolve(&add.sheet)?,
            add.after,
            Move::Insert {
                after: add.after,
                count: add.rows.len() as u32,
            },
            Some(&add.rows),
        ));
    }
    for delete in &request.delete_rows {
        for &row in &delete.rows {
            moves.push((resolve(&delete.sheet)?, row, Move::Delete { row }, None));
        }
    }
    moves.sort_by_key(|(_, row, _, rows)| std::cmp::Reverse((*row, rows.is_some())));
    for sheet in &sheets {
        if sheet.typ != calamine::SheetType::WorkSheet {
            continue;
        }
        let mut expected = worksheet(&mut original, &sheet.name, open.cancel)?;
        for c in &request.changes {
            if resolve(&c.sheet)? == sheet.name {
                let (col, row) = crate::addr::parse_cell(&c.cell).ok_or(Error::VerifyFailed)?;
                expect_value(
                    &mut expected,
                    (row, col),
                    &c.value,
                    original.has_1904_epoch(),
                )?;
            }
        }
        for &(target, anchor, movement, inserted) in &moves {
            let mut moved = Contents::with_capacity(expected.len());
            for ((row, col), (value, mut formula)) in expected {
                if let Some(cancel) = open.cancel {
                    cancel.check()?;
                }
                let on_target = sheet.name == target;
                let new_row = if on_target {
                    movement.one(row)
                } else {
                    Some(row)
                };
                let Some(new_row) = new_row else { continue };
                if let Some(old) = formula {
                    let mut f = moved_formula(&old, &sheet.name, target, movement)
                        .map_err(|_| Error::VerifyFailed)?;
                    if let Move::Insert { after, count } = movement
                        && on_target
                        && grows(&old, target, row, after)
                    {
                        f = grown_formula(&f, target, row, after, count);
                    }
                    formula = Some(f);
                }
                moved.insert((new_row, col), (value, formula));
            }
            expected = moved;
            if let Some(rows) = inserted
                && target == sheet.name
            {
                for (r, row) in rows.iter().enumerate() {
                    for (c, value) in row.iter().enumerate() {
                        expect_value(
                            &mut expected,
                            (anchor + r as u32 + 1, c as u32 + 1),
                            value,
                            original.has_1904_epoch(),
                        )?;
                    }
                }
            }
        }
        check_contents(expected, worksheet(&mut output, &sheet.name, open.cancel)?)?;
    }
    Ok(())
}
