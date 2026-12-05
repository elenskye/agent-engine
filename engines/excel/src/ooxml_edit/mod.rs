//! OOXML 保真编辑：改格子、增删行（`edit`）和新建工作簿（`create`）。由 Pomelo Excel 工具箱移植，
//! 读取模型在 xlsx.rs。各部分：`refs` 引用的移动，`model` 工作表模型和解析，`styles` 样式，
//! `values` 值的认法和公式写法，`plan` 规划和拒绝，`rows` 表内写入，`tail` 尾部、名称、重算，
//! `write` 写出，`create` 新建，`util` 小工具。

mod create;
mod model;
mod plan;
mod refs;
mod rows;
mod styles;
mod tail;
#[cfg(test)]
mod tests;
mod util;
mod values;
mod write;

use create::*;
use model::*;
use plan::*;
use refs::*;
use rows::*;
use styles::*;
use tail::*;
use util::*;
use values::*;
use write::*;

use crate::addr::{Area, MAX_COL, MAX_ROW, col_name, parse_cell as parse_addr};
use crate::edit::{Edit, EditResult, NewSheet};
use crate::formula::{End, Ref, no_prefix, rewrite, translate, word_char};
use crate::value::OFFSET_1904;
use crate::xlsx::{attr, esc, esc_attr, t_text};
use crate::{Cancel, Error, Limits, Open};

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{Read, Write};

const WORKBOOK: &str = "xl/workbook.xml";
const WORKBOOK_RELS: &str = "xl/_rels/workbook.xml.rels";
const STYLES: &str = "xl/styles.xml";
const STRINGS: &str = "xl/sharedStrings.xml";
const CONTENT_TYPES: &str = "[Content_Types].xml";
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
                report.warnings.push(format!("{formula} 的范围会扩进新行"));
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
                preview: vec![preview(&sheets)],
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
