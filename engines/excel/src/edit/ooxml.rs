//! OOXML 保真编辑：改格子、增删行列（`edit`）和新建工作簿（`create`）。由 Pomelo Excel 工具箱移植，
//! 读取模型在 xlsx.rs。各部分：`refs` 引用的移动（行、列两个方向），`model` 工作表模型和解析，`styles` 样式，
//! `values` 值的认法和公式写法，`plan` 规划和拒绝，`notes` 不拒只提醒的（新冒出的 `#REF!`、没扩进新行列的），`rows` 表内写入，`tail` 尾部、名称、重算，
//! `write` 写出，`create` 新建，`util` 小工具。

mod charts;
mod create;
mod fresh;
mod model;
mod notes;
mod plan;
mod refs;
mod rows;
mod styles;
mod tables;
mod tail;
#[cfg(test)]
mod tests;
mod util;
mod values;
mod write;

use charts::*;
use create::*;
use model::*;
use notes::*;
use plan::*;
use refs::*;
use rows::*;
use styles::*;
use tables::*;
use tail::*;
use util::*;
use values::*;
use write::*;

use crate::addr::{
    Area, MAX_COL, MAX_ROW, cell_name, col_name, col_number, parse_cell as parse_addr,
};
pub(crate) use fresh::{NewCells, recalc};

use crate::edit::{Edit, EditResult, NewSheet};
use crate::formula::{End, Ref, no_prefix, rewrite, translate, word_char};
use crate::pkg::{Package, Repack, dir_of, rels_of, repack};
use crate::value::OFFSET_1904;
use crate::xlsx::t_text;
use crate::xml::{attr, esc, esc_attr, ooxml_escape, unescape_raw};
use crate::{Cancel, Error, Limits, Open};

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Write;

// 新建工作簿（`create`）的部件名；改已有的文件按关系找（`Paths`）。
const WORKBOOK: &str = "xl/workbook.xml";
const WORKBOOK_RELS: &str = "xl/_rels/workbook.xml.rels";
const STYLES: &str = "xl/styles.xml";
#[cfg(test)]
const STRINGS: &str = "xl/sharedStrings.xml";
use crate::pkg::CONTENT_TYPES;
#[cfg(test)]
const CALC_CHAIN: &str = "xl/calcChain.xml";

/// 内部的失败：拒绝原因（给模型看的一句话），或引擎错误（取消、太大、坏了）。
#[derive(Debug)]
enum Fail {
    Reject(String),
    Engine(Error),
}

impl From<String> for Fail {
    fn from(reason: String) -> Fail {
        Fail::Reject(reason)
    }
}

impl From<&str> for Fail {
    fn from(reason: &str) -> Fail {
        Fail::Reject(reason.into())
    }
}

impl From<Error> for Fail {
    fn from(e: Error) -> Fail {
        Fail::Engine(e)
    }
}

pub(crate) fn edit(bytes: &[u8], request: &Edit, open: &Open<'_>) -> crate::Result<EditResult> {
    let cancel = open.cancel;
    if let Some(cancel) = cancel {
        cancel.check()?;
    }
    let workbook = Workbook::read(bytes, open.limits.max_part, cancel);
    if let Some(cancel) = cancel {
        cancel.check()?;
    }
    let workbook = workbook?;
    let mut report = EditResult::default();
    for delete in &request.delete_rows {
        if delete.rows.is_empty() {
            report.rejected.push(workbook.located(
                &delete.sheet,
                "",
                "没有指定要删除的工作表行".into(),
            ));
        }
    }
    for delete in &request.delete_cols {
        if delete.cols.is_empty() {
            report.rejected.push(workbook.located(
                &delete.sheet,
                "",
                "没有指定要删除的工作表列".into(),
            ));
        }
    }
    let mut ops = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut insertions = std::collections::HashSet::new();
    // 加行列时才读：图表的系列、定义的名称，看哪些停在加的位置、不会扩进新行列。
    let wants_grow = !request.add_rows.is_empty() || !request.add_cols.is_empty();
    let charts = if wants_grow && !workbook.chart_formulas.is_empty() {
        crate::chart::list(bytes, open, "").unwrap_or_default()
    } else {
        vec![]
    };
    let workbook_xml = if wants_grow {
        read_part(bytes, &workbook.paths.workbook, open.limits.max_part)?
    } else {
        None
    };
    // 每处改动带着拒绝时写在原因前面的位置：(表名, 这一处)。
    let plans = request
        .changes
        .iter()
        .map(|change| {
            let cell = change.cell.trim().to_ascii_uppercase();
            let what = if parse_addr(&cell).is_some() {
                cell
            } else {
                String::new()
            };
            (
                (change.sheet.clone(), what),
                workbook.plan_cell(&change.sheet, &change.cell, &change.value),
            )
        })
        .chain(request.add_rows.iter().map(|add| {
            let what = if add.after == 0 {
                "第 1 行前加的行".to_string()
            } else {
                format!("第 {} 行后加的行", add.after)
            };
            (
                (add.sheet.clone(), what),
                workbook.plan_add(&add.sheet, add.after, &add.rows),
            )
        }))
        .chain(request.delete_rows.iter().flat_map(|delete| {
            delete.rows.iter().map(|&row| {
                (
                    (delete.sheet.clone(), format!("第 {row} 行")),
                    workbook.plan_delete(&delete.sheet, row),
                )
            })
        }))
        .chain(request.add_cols.iter().map(|add| {
            let after = add.after.trim().to_ascii_uppercase();
            let what = if after.is_empty() {
                "A 列前加的列".to_string()
            } else if col_number(&after).is_some() {
                format!("{after} 列后加的列")
            } else {
                String::new()
            };
            (
                (add.sheet.clone(), what),
                workbook.plan_add_cols(&add.sheet, &add.after, add.from_row, &add.cols),
            )
        }))
        .chain(request.delete_cols.iter().flat_map(|delete| {
            delete.cols.iter().map(|col| {
                let letters = col.trim().to_ascii_uppercase();
                let what = if col_number(&letters).is_some() {
                    format!("第 {letters} 列")
                } else {
                    String::new()
                };
                (
                    (delete.sheet.clone(), what),
                    workbook.plan_delete_col(&delete.sheet, col),
                )
            })
        }));
    for ((sheet, what), planned) in plans {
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
                report
                    .rejected
                    .push(workbook.located(&sheet, &what, reason));
                continue;
            }
        };
        if !seen.insert(label.clone()) {
            report.rejected.push(format!("{label} 重复操作"));
            continue;
        }
        let inserted = match &op {
            Op::AddRows { sheet, after, .. } => Some((Axis::Row, sheet, *after)),
            Op::AddCols { sheet, after, .. } => Some((Axis::Col, sheet, *after)),
            _ => None,
        };
        if let Some((axis, sheet, after)) = inserted {
            if !insertions.insert((axis, sheet.clone(), after)) {
                report
                    .rejected
                    .push(format!("{label} 与另一处插入使用同一位置"));
                continue;
            }
            for formula in workbook.ranges_ending_at(axis, sheet, after) {
                report
                    .warnings
                    .push(format!("{formula} 的范围会扩进新{}", axis.unit()));
            }
            report.warnings.extend(not_grown(
                &workbook,
                &charts,
                workbook_xml.as_deref(),
                (axis, sheet, after),
            ));
        }
        report.preview.push(format!("{label}：{before} → {after}"));
        if let Op::AddRows { sheet, after, rows } = &op {
            report
                .warnings
                .extend(workbook.table_warnings(sheet, *after, rows));
        }
        ops.push(op);
    }
    let deleted_rows: std::collections::HashSet<_> = ops
        .iter()
        .filter_map(|op| match op {
            Op::DeleteRow { sheet, row } => Some((sheet.as_str(), *row)),
            _ => None,
        })
        .collect();
    let deleted_cols: std::collections::HashSet<_> = ops
        .iter()
        .filter_map(|op| match op {
            Op::DeleteCol { sheet, col } => Some((sheet.as_str(), *col)),
            _ => None,
        })
        .collect();
    for op in &ops {
        if let Op::Cell { sheet, cell, .. } = op
            && let Some((col, row)) = parse_addr(cell)
        {
            if deleted_rows.contains(&(sheet.as_str(), row)) {
                report
                    .rejected
                    .push(format!("表「{sheet}」{cell} 所在行也在删除清单中"));
            } else if deleted_cols.contains(&(sheet.as_str(), col)) {
                report
                    .rejected
                    .push(format!("表「{sheet}」{cell} 所在列也在删除清单中"));
            }
        }
    }
    // 同一张表一批里只能朝一个方向增删：行列一起动时，新行新列里的公式、合计扩进哪里说不清。
    let mut both: Vec<&str> = vec![];
    for op in &ops {
        let sheet = match op {
            Op::AddRows { sheet, .. } | Op::DeleteRow { sheet, .. } => sheet,
            _ => continue,
        };
        let crosses = ops.iter().any(|o| {
            matches!(o, Op::AddCols { sheet: s, .. } | Op::DeleteCol { sheet: s, .. } if s == sheet)
        });
        if crosses && !both.contains(&sheet.as_str()) {
            both.push(sheet);
            report.rejected.push(format!(
                "表「{sheet}」一批里不能同时增删行和增删列，请分两批提交"
            ));
        }
    }
    if !report.rejected.is_empty() || ops.is_empty() {
        return Ok(report);
    }
    report.warnings.extend(dropped_warnings(&workbook, &ops));
    report.warnings.extend(ref_warnings(&workbook, &ops));
    let output = apply_edits(bytes, workbook, &ops, open.limits.max_part, cancel);
    if let Some(cancel) = cancel {
        cancel.check()?;
    }
    match output {
        Ok(bytes) => report.bytes = Some(bytes),
        Err(Fail::Reject(reason)) => report.rejected.push(reason),
        Err(Fail::Engine(e)) => return Err(e),
    }
    Ok(report)
}

pub(crate) fn create(
    sheets: &[NewSheet],
    limits: &Limits,
    cancel: Option<&Cancel>,
) -> crate::Result<EditResult> {
    if let Some(cancel) = cancel {
        cancel.check()?;
    }
    let sheets = clean_sheets(sheets.to_vec());
    let output = new_xlsx(&sheets, limits, cancel);
    if let Some(cancel) = cancel {
        cancel.check()?;
    }
    match output {
        Ok(bytes) => {
            crate::verify::created(&bytes, &sheets, cancel)?;
            Ok(EditResult {
                preview: preview(&sheets),
                rejected: Vec::new(),
                warnings: Vec::new(),
                bytes: Some(bytes),
            })
        }
        Err(Fail::Reject(reason)) => Ok(EditResult {
            preview: Vec::new(),
            rejected: vec![reason],
            warnings: Vec::new(),
            bytes: None,
        }),
        Err(Fail::Engine(e)) => Err(e),
    }
}
