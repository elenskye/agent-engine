//! OOXML 保真编辑：改格子、增删行列（`edit`）和新建工作簿（`create`）。由 Pomelo Excel 工具箱移植，
//! 读取模型在 xlsx.rs。各部分：`refs` 引用的移动（行、列两个方向），`model` 工作表模型和解析，`legacy` 备注跟着增删行列，`styles` 样式，
//! `values` 值的认法和公式写法，`plan` 规划和拒绝，`notes` 不拒只提醒的（新冒出的 `#REF!`、没扩进新行列的），`rows` 表内写入，`tail` 尾部、名称、重算，
//! `write` 写出，`create` 新建，`util` 小工具。

mod batch;
mod cells;
mod charts;
mod columns;
mod create;
mod fresh;
mod legacy;
mod links;
mod model;
mod notes;
mod parts;
mod pivots;
mod plan;
mod refs;
mod remarks;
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
use columns::*;
use create::*;
use legacy::*;
use links::*;
use model::*;
use notes::*;
use parts::Parts;
use pivots::*;
use plan::*;
use refs::*;
use remarks::*;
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
pub(crate) use batch::{MAX_REPLACED, replaced_text};
pub(crate) use fresh::{NewCells, recalc};
pub(crate) use values::formula_for_file;

use crate::edit::{Edit, EditResult, Fail, NewSheet};
use crate::formula::{End, Ref, no_prefix, rewrite, translate, word_char};
use crate::pkg::{CONTENT_TYPES, Package, Repack, dir_of, rels_of, repack};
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
#[cfg(test)]
const CALC_CHAIN: &str = "xl/calcChain.xml";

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
    let names = workbook.names.clone();
    crate::formula::with_names(&names, || edit_book(bytes, workbook, request, open))
}

fn edit_book(
    bytes: &[u8],
    mut workbook: Workbook,
    request: &Edit,
    open: &Open<'_>,
) -> crate::Result<EditResult> {
    let cancel = open.cancel;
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
    let cells = request.changes.iter().map(|change| {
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
    });
    let lines = request
        .add_rows
        .iter()
        .map(|add| {
            let what = if add.after == 0 {
                "第 1 行前加的行".to_string()
            } else {
                format!("第 {} 行后加的行", add.after)
            };
            (
                (add.sheet.clone(), what),
                workbook.plan_add(&add.sheet, add.after, &add.rows),
            )
        })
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
    // 先改格子，再查找替换、填充、排序、备注、超链接（都按改之前的位置，点到同一格的拒绝），最后增删行列。
    // 点到的格子：单格按 (表序号, 列, 行) 记，填充、排序的整块记成一块。
    let mut singles: HashMap<(usize, u32, u32), &'static str> = HashMap::new();
    let mut blocks: Vec<(usize, batch::Rect, &'static str)> = vec![];
    let mut take =
        |kind: &'static str, cells: &[(usize, batch::Rect)], report: &mut EditResult| -> bool {
            let inside = |(c1, r1, c2, r2): batch::Rect, col: u32, row: u32| {
                (c1..=c2).contains(&col) && (r1..=r2).contains(&row)
            };
            let mut clash = None;
            for &(i, rect) in cells {
                let (c1, r1, c2, r2) = rect;
                let hit = blocks
                    .iter()
                    .find(|(j, (e, f, g, h), _)| {
                        *j == i && c1 <= *g && *e <= c2 && r1 <= *h && *f <= r2
                    })
                    .map(|(_, (e, f, _, _), k)| ((*e).max(c1), (*f).max(r1), *k))
                    .or_else(|| {
                        if (c1, r1) == (c2, r2) {
                            singles.get(&(i, c1, r1)).map(|k| (c1, r1, *k))
                        } else {
                            singles
                                .iter()
                                .filter(|((j, col, row), _)| *j == i && inside(rect, *col, *row))
                                .map(|((_, col, row), k)| (*col, *row, *k))
                                .min_by_key(|(col, row, _)| (*row, *col))
                        }
                    });
                if let Some((col, row, other)) = hit {
                    clash = Some((i, col, row, other));
                    break;
                }
            }
            if let Some((i, col, row, other)) = clash {
                let both = if other == kind {
                    format!("两处 {kind}")
                } else {
                    format!("{other} 和 {kind}")
                };
                report.rejected.push(format!(
                    "表「{}」{}：{both} 点到同一格，一批里一格只能改一次，请分两批提交",
                    workbook.sheets[i].name,
                    cell_name(col, row)
                ));
                return false;
            }
            for &(i, rect) in cells {
                let (c1, r1, c2, r2) = rect;
                if (c1, r1) == (c2, r2) {
                    singles.insert((i, c1, r1), kind);
                } else {
                    blocks.push((i, rect, kind));
                }
            }
            true
        };
    for ((sheet, what), planned) in cells {
        if let Some(cancel) = cancel {
            cancel.check()?;
        }
        match planned {
            Ok(Planned {
                label,
                before,
                after,
                op,
            }) => {
                if !seen.insert(label.clone()) {
                    report.rejected.push(format!("{label} 重复操作"));
                    continue;
                }
                if let Op::Cell { cell, .. } = &op
                    && let (Ok(i), Some((col, row))) =
                        (workbook.sheet_index(&sheet), parse_addr(cell))
                    && !take("changes", &[(i, (col, row, col, row))], &mut report)
                {
                    continue;
                }
                report.preview.push(format!("{label}：{before} → {after}"));
                ops.push(op);
            }
            Err(reason) => report
                .rejected
                .push(workbook.located(&sheet, &what, reason)),
        }
    }
    let upper = |s: &str| s.trim().to_ascii_uppercase();
    // 查找替换、填充、排序一批一共最多动 `MAX_BATCH_CELLS` 格：超了就不再规划后面的（免得算到一半内存不够）。
    type Plan<'w> = Box<dyn Fn() -> Result<batch::Item, String> + 'w>;
    let wb = &workbook;
    let mut items: Vec<(&'static str, String, String, Plan<'_>)> = vec![];
    for r in &request.replace {
        items.push((
            "replace",
            r.sheet.clone(),
            String::new(),
            Box::new(move || wb.plan_replace(r)),
        ));
    }
    for f in &request.fill {
        items.push((
            "fill",
            f.sheet.clone(),
            upper(&f.range),
            Box::new(move || wb.plan_fill(f)),
        ));
    }
    for x in &request.sort {
        items.push((
            "sort",
            x.sheet.clone(),
            upper(&x.range),
            Box::new(move || wb.plan_sort(x)),
        ));
    }
    for n in &request.notes {
        items.push((
            "notes",
            n.sheet.clone(),
            upper(&n.cell),
            Box::new(move || wb.plan_note(n)),
        ));
    }
    for l in &request.links {
        items.push((
            "links",
            l.sheet.clone(),
            upper(&l.cell),
            Box::new(move || wb.plan_link(l)),
        ));
    }
    let mut moved = 0u64;
    let mut over = false;
    for (kind, sheet, what, plan) in items {
        if let Some(cancel) = cancel {
            cancel.check()?;
        }
        let bulk = matches!(kind, "replace" | "fill" | "sort");
        if bulk && over {
            continue;
        }
        match plan() {
            Ok(item) => {
                if bulk {
                    moved += item.size;
                    if moved > batch::MAX_BATCH_CELLS {
                        over = true;
                        report.rejected.push(format!(
                            "这一批的查找替换、填充、排序一共要动超过 {} 格：分几批提交",
                            batch::MAX_BATCH_CELLS
                        ));
                        continue;
                    }
                }
                if !take(kind, &item.cells, &mut report) {
                    continue;
                }
                report.preview.extend(item.preview);
                report.warnings.extend(item.warnings);
                ops.extend(item.ops);
            }
            Err(reason) => report
                .rejected
                .push(workbook.located(&sheet, &what, reason)),
        }
    }
    let mut footprint: Vec<(usize, batch::Rect)> = singles
        .keys()
        .map(|&(i, c, r)| (i, (c, r, c, r)))
        .chain(blocks.iter().map(|(i, rect, _)| (*i, *rect)))
        .collect();
    for ((sheet, what), planned) in lines {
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
                    .push(format!("{formula}的范围扩进了新{}", axis.unit()));
            }
            report.warnings.extend(growth_warnings(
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
    footprint.sort_unstable_by_key(|&(i, (c1, r1, _, _))| (i, r1, c1));
    for (i, (c1, r1, c2, r2)) in footprint {
        if report.rejected.len() >= 20 {
            break;
        }
        let sheet = workbook.sheets[i].name.as_str();
        let row = deleted_rows
            .iter()
            .filter(|(s, r)| *s == sheet && (r1..=r2).contains(r))
            .map(|(_, r)| *r)
            .min();
        let col = deleted_cols
            .iter()
            .filter(|(s, c)| *s == sheet && (c1..=c2).contains(c))
            .map(|(_, c)| *c)
            .min();
        if let Some(row) = row {
            report.rejected.push(format!(
                "表「{sheet}」{} 所在行也在删除清单中",
                cell_name(c1, row)
            ));
        } else if let Some(col) = col {
            report.rejected.push(format!(
                "表「{sheet}」{} 所在列也在删除清单中",
                cell_name(col, r1)
            ));
        }
    }
    // 排序的表一批里不能再增删行列（排好的行号和增删的行号对不上）。
    for op in &ops {
        if let Op::Sort { sheet, .. } = op
            && ops.iter().any(|o| {
                matches!(o, Op::AddRows { sheet: s, .. } | Op::DeleteRow { sheet: s, .. }
                    | Op::AddCols { sheet: s, .. } | Op::DeleteCol { sheet: s, .. } if s == sheet)
            })
        {
            report.rejected.push(format!(
                "表「{sheet}」一批里不能既排序又增删行列，请分两批提交"
            ));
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
    // 表格对象里的列：定列名、查删列、算改名（0015）
    let renames = match table_columns(&mut workbook, &mut ops, bytes, open) {
        Ok((renames, warnings)) => {
            report.warnings.extend(warnings);
            renames
        }
        Err(why) => {
            report.rejected.extend(why);
            return Ok(report);
        }
    };
    report.warnings.extend(dropped_warnings(&workbook, &ops));
    report.warnings.extend(ref_warnings(&workbook, &ops));
    report.warnings.extend(note_warnings(&workbook, &ops));
    let output = apply_edits(bytes, workbook, &ops, open.limits.max_part, cancel).and_then(
        |(out, warnings)| {
            report.warnings.extend(warnings);
            if renames.is_empty() {
                return Ok(out);
            }
            let (out, lines, warnings) =
                follow_renames(&out, &renames, open.limits.max_part, cancel)?;
            report.preview.extend(lines);
            report.warnings.extend(warnings);
            Ok(out)
        },
    );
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

// ---------- 给表格对象的写入器（`crate::table`）用 ----------

/// 直接写进一格的东西。
pub(crate) enum Put {
    Text(String),
    /// 公式（不带 `=`），不存结果。
    Formula(String),
    /// 只有假 Excel（`office/fake.rs`）写。
    #[cfg_attr(not(feature = "samples"), allow(dead_code))]
    Number(f64),
    Empty,
    /// 去掉从这一格到 (列, 行) 那一块的格子（值和样式）。
    Clear(u32, u32),
}

/// 在几张表上直接写几格：(表名, 列, 行, 写什么)。不查表格对象、不挪别的，样式留着。交回改过的表部件（部件 → XML）。
pub(crate) fn put_cells(
    data: &[u8],
    max_part: u64,
    cancel: Option<&Cancel>,
    cells: Vec<(String, u32, u32, Put)>,
) -> crate::Result<HashMap<String, String>> {
    if cells.is_empty() {
        return Ok(HashMap::new());
    }
    let mut book = Workbook::read(data, max_part, cancel)?;
    let has_styles = book.has_styles;
    for (sheet, col, row, put) in cells {
        let i = book
            .sheet_index(&sheet)
            .map_err(|_| Error::Damaged { part: "工作表" })?;
        let value = match put {
            Put::Text(t) => Typed::Text(t),
            Put::Formula(f) => Typed::Formula(f),
            Put::Number(x) => Typed::Num(x),
            Put::Empty => Typed::Empty,
            Put::Clear(c2, r2) => {
                book.sheets[i].clear((col, row, c2, r2));
                continue;
            }
        };
        let styles = &mut book.styles;
        book.sheets[i].put(styles, has_styles, (col, row), value);
    }
    Ok(book
        .sheets
        .iter()
        .filter(|s| s.changed)
        .map(|s| (s.part.clone(), s.xml()))
        .collect())
}

/// 工作簿要求 Excel 打开时全量重算。
pub(crate) fn recalc_on_open(workbook: &str) -> String {
    with_recalc(workbook)
}

/// 工作簿关系、内容类型里去掉计算链；没有交 `None`。
pub(crate) fn drop_calc_chain(xml: &str) -> crate::Result<Option<String>> {
    without_calc_chain(xml).map_err(|_| Error::Damaged { part: "工作簿" })
}
