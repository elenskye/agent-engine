//! 读入的独立核对：用另一个读法（calamine）把同一份文件再读一遍，逐格比值和公式。

use super::close;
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

/// 1900-03-01 之前的 ISO 日期（`parse_date` 不认）自己数：1 月 1 日是第 1 天，前一天是 0，2 月有 29 天。
fn early(s: &str) -> Option<f64> {
    let (date, time) = s.trim().split_once('T').unwrap_or((s.trim(), ""));
    let date: Vec<u32> = date.split('-').flat_map(str::parse).collect();
    let day = match date[..] {
        [1899, 12, 31] => 0,
        [1900, 1, d @ 1..=31] => d,
        [1900, 2, d @ 1..=29] => 31 + d,
        _ => return None,
    };
    let clock = time.split(['Z', '+']).next()?;
    let parts = clock.split(':').flat_map(str::parse::<f64>);
    let time: f64 = parts
        .zip([24.0, 1440.0, 86_400.0])
        .map(|(x, n)| x / n)
        .sum();
    Some(f64::from(day) + time)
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
        Data::DateTimeIso(s) => match (ours, parse_date(s).or_else(|| early(s))) {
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
