//! .xls、.xlsb、.ods：经 calamine 读（只读，设计稿 §6）。整份读进内存（旧格式，calamine 也只能整张读）。
//!
//! calamine 给值、日期（按格式认出的）、合并格（只有 .xls）、表的种类和隐藏；.ods 另给公式（XML 里原样的文字，换成
//! Excel 的写法）。不给百分比格式、隐藏的行列、保护，这些读出来照普通的写（百分比写成 0.125）；.xls、.xlsb 的公式
//! calamine 会解错，不给（`docs/decisions.md`「读」）。

use crate::addr::Area;
use crate::book::{Row, Sheet, SheetInfo, SheetKind, Visibility};
use crate::cancel::Cancel;
use crate::error::{Error, Result};
use crate::formula::no_prefix;
use crate::value::{Cell, OFFSET_1904, Value, iso_serial};
use calamine::{Data, ExcelDateTime, ExcelDateTimeType, Reader, SheetType, SheetVisible, Sheets};
use std::collections::BTreeMap;
use std::io::Cursor;

/// 读好的每张表（`Sheet` 里带着名字、种类、隐藏、合并）。
pub(crate) fn read(bytes: &[u8], cancel: Option<&Cancel>) -> Result<Vec<Sheet>> {
    let mut wb = calamine::open_workbook_auto_from_rs(Cursor::new(bytes)).map_err(|e| match e {
        calamine::Error::Xls(calamine::XlsError::Password) => Error::Locked,
        _ => Error::Damaged {
            part: "表格文件"
        },
    })?;
    let meta: Vec<(String, SheetType, SheetVisible)> = wb
        .sheets_metadata()
        .iter()
        .map(|s| (s.name.clone(), s.typ, s.visible))
        .collect();
    let mut out = vec![];
    for (name, typ, visible) in meta {
        if let Some(c) = cancel {
            c.check()?;
        }
        let kind = match typ {
            SheetType::ChartSheet => SheetKind::Chart,
            SheetType::MacroSheet => SheetKind::Macro,
            SheetType::DialogSheet => SheetKind::Dialog,
            SheetType::WorkSheet | SheetType::Vba => SheetKind::Worksheet,
        };
        if typ == SheetType::Vba {
            continue;
        }
        let visibility = match visible {
            SheetVisible::Visible => Visibility::Visible,
            SheetVisible::Hidden => Visibility::Hidden,
            SheetVisible::VeryHidden => Visibility::VeryHidden,
        };
        let mut sheet = Sheet {
            name: name.clone(),
            kind,
            visibility,
            protected: false,
            rows: vec![],
            merged: vec![],
            arrays: vec![],
            hidden_cols: vec![],
            fixed: vec![],
        };
        if kind == SheetKind::Chart {
            out.push(sheet);
            continue;
        }
        let range = match wb.worksheet_range(&name) {
            Ok(r) => r,
            // 图表页、对话框表 calamine 可能读不了：当没有格子
            Err(_) if kind != SheetKind::Worksheet => {
                out.push(sheet);
                continue;
            }
            Err(_) => return Err(Error::Damaged { part: "工作表" }),
        };
        let mut cells: BTreeMap<(u32, u32), Cell> = BTreeMap::new();
        if let Some((r0, c0)) = range.start() {
            for (r, c, d) in range.used_cells() {
                let (row, col) = (r0 + r as u32 + 1, c0 + c as u32 + 1);
                let value = value_of(d);
                if !value.is_empty() {
                    cells.insert(
                        (row, col),
                        Cell {
                            col,
                            value,
                            formula: None,
                            stale: false,
                        },
                    );
                }
            }
        }
        // 公式只取 .ods 的（XML 里原样的文字）；calamine 解 .xls、.xlsb 的公式会解错（`B6>100` 解成 `B6>=100`，
        // 跨表的引用解成别的格子），不如不给
        let ods = matches!(wb, Sheets::Ods(_));
        if ods
            && let Ok(fr) = wb.worksheet_formula(&name)
            && let Some((r0, c0)) = fr.start()
        {
            for (r, c, f) in fr.used_cells() {
                let text = no_prefix(&ods_formula(f.trim()));
                if text.trim().is_empty() {
                    continue;
                }
                let (row, col) = (r0 + r as u32 + 1, c0 + c as u32 + 1);
                cells
                    .entry((row, col))
                    .or_insert(Cell {
                        col,
                        value: Value::Empty,
                        formula: None,
                        stale: false,
                    })
                    .formula = Some(text);
                if let Some(c) = cells.get_mut(&(row, col)) {
                    match &c.value {
                        // calamine 没给结果的：照「待 Excel 重算」写，不说「结果为空」
                        Value::Empty => c.stale = true,
                        // .ods 的错误结果 calamine 给成文字
                        Value::Text(t) if is_error_literal(t) => c.value = Value::Error(t.clone()),
                        _ => {}
                    }
                }
            }
        }
        let mut rows: Vec<Row> = vec![];
        for ((row, _), cell) in cells {
            match rows.last_mut() {
                Some(last) if last.row == row => last.cells.push(cell),
                _ => rows.push(Row {
                    row,
                    hidden: false,
                    cells: vec![cell],
                }),
            }
        }
        sheet.rows = rows;
        if let Sheets::Xls(x) = &wb
            && let Ok(merged) = x.merge_cells_by_sheet_name(&name)
        {
            sheet.merged = merged
                .iter()
                .map(|d| Area {
                    first_col: d.start.1 + 1,
                    first_row: d.start.0 + 1,
                    last_col: d.end.1 + 1,
                    last_row: d.end.0 + 1,
                })
                .collect();
        }
        out.push(sheet);
    }
    if out.is_empty() {
        return Err(Error::Damaged { part: "工作簿" });
    }
    Ok(out)
}

/// calamine 的值 → 本引擎的。日期一律换成 1900 年起算的序号。
fn value_of(d: &Data) -> Value {
    match d {
        Data::Empty => Value::Empty,
        Data::String(s) if s.is_empty() => Value::Empty,
        Data::String(s) => Value::Text(s.replace("\r\n", "\n")),
        Data::Int(i) => Value::Number(*i as f64),
        Data::Float(f) => Value::Number(*f),
        Data::Bool(b) => Value::Bool(*b),
        Data::Error(e) => Value::Error(e.to_string()),
        Data::DateTime(dt) => {
            let x = dt.as_f64();
            let is_1904 = *dt
                == ExcelDateTime::new(
                    x,
                    if dt.is_duration() {
                        ExcelDateTimeType::TimeDelta
                    } else {
                        ExcelDateTimeType::DateTime
                    },
                    true,
                );
            Value::Date {
                serial: if is_1904 { x + OFFSET_1904 } else { x },
                time_only: dt.is_duration() || (x < 1.0 && x > 0.0),
            }
        }
        Data::DateTimeIso(s) => match iso_serial(s) {
            Some(serial) => Value::Date {
                serial,
                time_only: false,
            },
            None => match iso_time(s) {
                Some(t) => Value::Date {
                    serial: t,
                    time_only: true,
                },
                None => Value::Text(s.clone()),
            },
        },
        Data::DurationIso(s) => match duration(s) {
            Some(t) => Value::Date {
                serial: t,
                time_only: true,
            },
            None => Value::Text(s.clone()),
        },
    }
}

/// Excel 的错误值。
fn is_error_literal(t: &str) -> bool {
    matches!(
        t,
        "#DIV/0!"
            | "#N/A"
            | "#NAME?"
            | "#NULL!"
            | "#NUM!"
            | "#REF!"
            | "#VALUE!"
            | "#SPILL!"
            | "#CALC!"
            | "#GETTING_DATA"
    )
}

/// OpenFormula → Excel：去掉 `of:=`；`[.B6]` → `B6`，`[.B6:.B7]` → `B6:B7`，`['表 1'.B2]` → `'表 1'!B2`，
/// `[$表.A1:.B2]` → `表!A1:B2`；引号外的 `;` → `,`；`COM.MICROSOFT.` 前缀去掉。
fn ods_formula(f: &str) -> String {
    let f = f.strip_prefix("of:").unwrap_or(f);
    let f = f.strip_prefix('=').unwrap_or(f);
    let mut out = String::with_capacity(f.len());
    let mut chars = f.chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                out.push(c);
            }
            _ if quoted => out.push(c),
            ';' => out.push(','),
            '[' => {
                let mut inner = String::new();
                let mut q = false;
                for x in chars.by_ref() {
                    if x == '\'' {
                        q = !q;
                    }
                    if x == ']' && !q {
                        break;
                    }
                    inner.push(x);
                }
                out.push_str(&ods_ref(&inner));
            }
            _ => out.push(c),
        }
    }
    out.replace("COM.MICROSOFT.", "")
}

/// 方括号里的一个引用：`.B6`、`.B6:.B7`、`'表'.B2`、`$表.A1:表.B2`。
fn ods_ref(inner: &str) -> String {
    let split = |part: &str| -> (String, String) {
        // 表名和格子之间最后一个引号外的 `.`
        let mut q = false;
        let mut dot = None;
        for (i, c) in part.char_indices() {
            if c == '\'' {
                q = !q;
            } else if c == '.' && !q {
                dot = Some(i);
            }
        }
        match dot {
            Some(i) => (
                part[..i].trim_start_matches('$').to_string(),
                part[i + 1..].to_string(),
            ),
            None => (String::new(), part.to_string()),
        }
    };
    let (a, b) = match inner.split_once(':') {
        Some((a, b)) => (a, Some(b)),
        None => (inner, None),
    };
    let (sheet, cell) = split(a);
    let mut out = if sheet.is_empty() {
        cell
    } else {
        format!("{sheet}!{cell}")
    };
    if let Some(b) = b {
        let (_, cell2) = split(b);
        out.push(':');
        out.push_str(&cell2);
    }
    out
}

/// `06:00:00` → 一天里的几分之几。
fn iso_time(s: &str) -> Option<f64> {
    let bits: Vec<f64> = s
        .trim()
        .split(':')
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    if !(2..=3).contains(&bits.len()) {
        return None;
    }
    Some((bits[0] * 3600.0 + bits[1] * 60.0 + bits.get(2).copied().unwrap_or(0.0)) / 86_400.0)
}

/// ODS 的时长 `PT06H00M00S` → 天数（几分之几天）。
fn duration(s: &str) -> Option<f64> {
    let t = s.trim().strip_prefix("PT")?;
    let (mut secs, mut num) = (0.0, String::new());
    for c in t.chars() {
        match c {
            '0'..='9' | '.' | ',' => num.push(if c == ',' { '.' } else { c }),
            'H' | 'M' | 'S' => {
                let x: f64 = num.parse().ok()?;
                secs += x * match c {
                    'H' => 3600.0,
                    'M' => 60.0,
                    _ => 1.0,
                };
                num.clear();
            }
            _ => return None,
        }
    }
    Some(secs / 86_400.0)
}

/// 表的名字、种类、隐藏。
pub(crate) fn infos(sheets: &[Sheet]) -> Vec<SheetInfo> {
    sheets
        .iter()
        .map(|s| SheetInfo {
            name: s.name.clone(),
            kind: s.kind,
            visibility: s.visibility,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ods_formulas() {
        let ods = |f| ods_formula(f);
        assert_eq!(ods("of:=SUBTOTAL(9;[.B4:.B8])"), "SUBTOTAL(9,B4:B8)");
        assert_eq!(ods("of:=['Bob''s_表'.B2]"), "'Bob''s_表'!B2");
        assert_eq!(
            ods("of:=COM.MICROSOFT.CONCAT(\"a;b\";\"c\")"),
            "CONCAT(\"a;b\",\"c\")"
        );
        assert_eq!(
            ods("of:=SUM([$Sheet2.A1:.B2])+[.$C$3]"),
            "SUM(Sheet2!A1:B2)+$C$3"
        );
    }

    #[test]
    fn ods_times() {
        assert_eq!(duration("PT06H00M00S"), Some(0.25));
        assert_eq!(duration("PT1H30M"), Some(1.5 / 24.0));
        assert_eq!(duration("P1D"), None);
        assert_eq!(iso_time("12:00:00"), Some(0.5));
    }
}
