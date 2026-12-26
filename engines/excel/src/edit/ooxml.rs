//! OOXML 保真编辑：改格子、增删行列（`edit`）和新建工作簿（`create`）。由 Pomelo Excel 工具箱移植，
//! 读取模型在 xlsx.rs。各部分：`refs` 引用的移动（行、列两个方向），`model` 工作表模型和解析，`legacy` 备注跟着增删行列，`styles` 样式，
//! `values` 值的认法和公式写法，`plan` 规划和拒绝，`notes` 不拒只提醒的（新冒出的 `#REF!`、没扩进新行列的），`rows` 表内写入，`tail` 尾部、名称、重算，
//! `write` 写出，`create` 新建，`block` 图表内嵌工作簿的那一块，`util` 小工具。

mod batch;
mod block;
mod cells;
mod charts;
mod columns;
mod create;
mod cut;
mod fresh;
mod legacy;
mod links;
mod model;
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
mod warnings;
mod write;

use charts::*;
use columns::*;
use create::*;
use cut::*;
use legacy::*;
use links::*;
use model::*;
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
use warnings::*;
use write::*;

use crate::addr::{
    Area, MAX_COL, MAX_ROW, cell_name, col_name, col_number, parse_cell as parse_addr,
};
pub(crate) use batch::{MAX_REPLACED, replaced_text};
pub(crate) use block::{Block, BlockCell, write_block};
pub(crate) use fresh::{NewCells, recalc};
pub(crate) use values::formula_for_file;

use crate::edit::{Edit, EditResult, Fail, Item, Kind, NewSheet, Report};
use crate::formula::{
    End, Ref, SpanEdit, fills_as_is, no_prefix, rewrite_spans, translate, word_char,
};
use crate::pkg::{CONTENT_TYPES, Package, Repack, dir_of, rels_of, repack};
use crate::value::OFFSET_1904;
use crate::xlsx::t_text;
use crate::xml::{attr, attr_span, esc, esc_attr, ooxml_escape, unescape_raw, value_span};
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
    let step = crate::steps::step("写：读整份模型");
    let only = crate::edit::only_cells(request).then_some(request);
    let workbook = Workbook::read(bytes, open.limits.max_part, only, cancel);
    drop(step);
    if let Some(cancel) = cancel {
        cancel.check()?;
    }
    let workbook = workbook?;
    let names = workbook.names.clone();
    let sheets: Vec<String> = workbook.sheets.iter().map(|s| s.name.clone()).collect();
    crate::formula::with_names(&names, || {
        crate::formula::with_sheets(&sheets, || edit_book(bytes, workbook, request, open))
    })
}

/// 表名：认得出的写文件里的名字，认不出照写的。
fn sheet_of(book: &Workbook, sheet: &str) -> String {
    book.sheet_index(sheet)
        .map(|i| book.sheets[i].name.clone())
        .unwrap_or_else(|_| sheet.trim().to_string())
}

/// 预览里增删行列的一行：`标签：前 → 后`；前或后是空的不写箭头。
fn line(label: &str, before: &str, after: &str) -> String {
    match (before.is_empty(), after.is_empty()) {
        (false, false) => format!("{label}：{before} → {after}"),
        (true, false) => format!("{label}：{after}"),
        (false, true) => format!("{label}：{before}"),
        (true, true) => label.to_string(),
    }
}

/// 规划一项：增删行列、查找替换这些。
type Plan<'w, T> = Box<dyn Fn() -> Result<T, String> + 'w>;

/// 点到的一块是请求里哪一项的：(组, 第几项)。
type Origin = (&'static str, usize);

/// 查找替换、填充、排序……一项：(组, 第几项, 表, 位置是什么, 写的位置, 拒绝时写在原因前的位置, 规划)。
type Batched<'w> = (
    &'static str,
    usize,
    &'w str,
    Kind,
    &'w str,
    String,
    Plan<'w, batch::Item>,
);

/// 增删行列一项：(组, 第几项, 位置是什么, 表, 写的位置, 拒绝时写在原因前的位置, 规划)。
type Lined<'w> = (
    &'static str,
    usize,
    Kind,
    &'w str,
    String,
    String,
    Plan<'w, Planned>,
);

fn edit_book(
    bytes: &[u8],
    mut workbook: Workbook,
    request: &Edit,
    open: &Open<'_>,
) -> crate::Result<EditResult> {
    let cancel = open.cancel;
    let mut report = Report::default();
    for (k, delete) in request.delete_rows.iter().enumerate() {
        if delete.rows.is_empty() {
            report.reject(
                Item::new(
                    "delete_rows",
                    k,
                    Kind::Rows,
                    &sheet_of(&workbook, &delete.sheet),
                    "",
                ),
                workbook.located(&delete.sheet, "", "没有指定要删除的工作表行".into()),
            );
        }
    }
    for (k, delete) in request.delete_cols.iter().enumerate() {
        if delete.cols.is_empty() {
            report.reject(
                Item::new(
                    "delete_cols",
                    k,
                    Kind::Cols,
                    &sheet_of(&workbook, &delete.sheet),
                    "",
                ),
                workbook.located(&delete.sheet, "", "没有指定要删除的工作表列".into()),
            );
        }
    }
    let mut ops = Vec::new();
    // 和 `ops` 一一对应：每个操作出自请求里的哪一项
    let mut origins: Vec<Origin> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut insertions = std::collections::HashSet::new();
    // 加行列时才读：图表的系列、定义的名称，看哪些停在加的位置、不会扩进新行列。
    let wants_grow = !request.add_rows.is_empty() || !request.add_cols.is_empty();
    let charts = if wants_grow && !workbook.chart_formulas.is_empty() {
        crate::chart::list(bytes, open, "").unwrap_or_default()
    } else {
        vec![]
    };
    let wants_lines =
        wants_grow || !request.delete_rows.is_empty() || !request.delete_cols.is_empty();
    let workbook_xml = if wants_lines {
        read_part(bytes, &workbook.paths.workbook, open.limits.max_part)?
    } else {
        None
    };
    // 先改格子，再查找替换、填充、排序、备注、超链接（都按改之前的位置，点到同一格的拒绝），最后增删行列。
    // 点到的格子：单格按 (表序号, 列, 行) 记，填充、排序的整块记成一块；都带着出自哪一项。
    let mut singles: HashMap<(usize, u32, u32), Origin> = HashMap::new();
    let mut blocks: Vec<(usize, batch::Rect, Origin)> = vec![];
    let mut take = |origin: Origin, cells: &[(usize, batch::Rect)]| -> Result<(), String> {
        let kind = origin.0;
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
                .map(|(_, (e, f, _, _), o)| ((*e).max(c1), (*f).max(r1), o.0))
                .or_else(|| {
                    if (c1, r1) == (c2, r2) {
                        singles.get(&(i, c1, r1)).map(|o| (c1, r1, o.0))
                    } else {
                        singles
                            .iter()
                            .filter(|((j, col, row), _)| *j == i && inside(rect, *col, *row))
                            .map(|((_, col, row), o)| (*col, *row, o.0))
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
            return Err(format!(
                "表「{}」{}：{both} 点到同一格，一批里一格只能改一次，请分两批提交",
                workbook.sheets[i].name,
                cell_name(col, row)
            ));
        }
        for &(i, rect) in cells {
            let (c1, r1, c2, r2) = rect;
            if (c1, r1) == (c2, r2) {
                singles.insert((i, c1, r1), origin);
            } else {
                blocks.push((i, rect, origin));
            }
        }
        Ok(())
    };
    for (k, change) in request.changes.iter().enumerate() {
        if let Some(cancel) = cancel {
            cancel.check()?;
        }
        let cell = change.cell.trim().to_ascii_uppercase();
        let (what, at) = if parse_addr(&cell).is_some() {
            (cell.clone(), cell)
        } else {
            (String::new(), change.cell.clone())
        };
        let item = Item::new(
            "changes",
            k,
            Kind::Cell,
            &sheet_of(&workbook, &change.sheet),
            at,
        )
        .after(change.value.trim_end());
        match workbook.plan_cell(&change.sheet, &change.cell, &change.value) {
            Ok(Planned {
                label,
                before,
                after,
                op,
            }) => {
                let item = item.before(before.as_str()).after(after.as_str());
                if !seen.insert(label.clone()) {
                    report.reject(item, format!("{label} 重复操作"));
                    continue;
                }
                if let Op::Cell { cell, .. } = &op
                    && let (Ok(i), Some((col, row))) =
                        (workbook.sheet_index(&change.sheet), parse_addr(cell))
                    && let Err(why) = take(("changes", k), &[(i, (col, row, col, row))])
                {
                    report.reject(item, why);
                    continue;
                }
                report.done(
                    item,
                    format!(
                        "{label}：{} → {}",
                        batch::shown(&before),
                        batch::shown(&after)
                    ),
                );
                ops.push(op);
                origins.push(("changes", k));
            }
            Err(reason) => report.reject(item, workbook.located(&change.sheet, &what, reason)),
        }
    }
    let upper = |s: &str| s.trim().to_ascii_uppercase();
    // 查找替换、填充、排序一批一共最多动 `MAX_BATCH_CELLS` 格：超了就不再规划后面的（免得算到一半内存不够）。
    let wb = &workbook;
    // (组, 第几项, 表, 位置是什么, 写的位置, 拒绝时写在原因前的位置, 规划)
    let mut items: Vec<Batched<'_>> = vec![];
    for (k, r) in request.replace.iter().enumerate() {
        items.push((
            "replace",
            k,
            &r.sheet,
            Kind::Range,
            &r.range,
            String::new(),
            Box::new(move || wb.plan_replace(r)),
        ));
    }
    for (k, f) in request.fill.iter().enumerate() {
        items.push((
            "fill",
            k,
            &f.sheet,
            Kind::Range,
            &f.range,
            upper(&f.range),
            Box::new(move || wb.plan_fill(f)),
        ));
    }
    for (k, x) in request.sort.iter().enumerate() {
        items.push((
            "sort",
            k,
            &x.sheet,
            Kind::Range,
            &x.range,
            upper(&x.range),
            Box::new(move || wb.plan_sort(x)),
        ));
    }
    for (k, n) in request.notes.iter().enumerate() {
        items.push((
            "notes",
            k,
            &n.sheet,
            Kind::Cell,
            &n.cell,
            upper(&n.cell),
            Box::new(move || wb.plan_note(n)),
        ));
    }
    for (k, l) in request.links.iter().enumerate() {
        items.push((
            "links",
            k,
            &l.sheet,
            Kind::Cell,
            &l.cell,
            upper(&l.cell),
            Box::new(move || wb.plan_link(l)),
        ));
    }
    let mut moved = 0u64;
    let mut over = false;
    for (op, k, sheet, kind, at, what, plan) in items {
        if let Some(cancel) = cancel {
            cancel.check()?;
        }
        let place = || {
            let at = if kind == Kind::Cell {
                upper(at)
            } else {
                at.trim().to_string()
            };
            Item::new(op, k, kind, &sheet_of(wb, sheet), at)
        };
        let bulk = matches!(op, "replace" | "fill" | "sort");
        if bulk && over {
            continue;
        }
        match plan() {
            Ok(item) => {
                if bulk {
                    moved += item.size;
                    if moved > batch::MAX_BATCH_CELLS {
                        over = true;
                        report.reject(
                            place(),
                            format!(
                                "这一批的查找替换、填充、排序一共要动超过 {} 格：分几批提交",
                                batch::MAX_BATCH_CELLS
                            ),
                        );
                        continue;
                    }
                }
                if let Err(why) = take((op, k), &item.cells) {
                    report.reject(place(), why);
                    continue;
                }
                report.append(item.report.tagged(op, k));
                origins.extend(std::iter::repeat_n((op, k), item.ops.len()));
                ops.extend(item.ops);
            }
            Err(reason) => report.reject(place(), workbook.located(sheet, &what, reason)),
        }
    }
    let mut footprint: Vec<(usize, batch::Rect, Origin)> = singles
        .iter()
        .map(|(&(i, c, r), &o)| (i, (c, r, c, r), o))
        .chain(blocks.iter().copied())
        .collect();
    // 增删行列：(组, 第几项, 位置是什么, 表, 写的位置, 拒绝时写在原因前的位置, 规划)
    let mut lines: Vec<Lined<'_>> = vec![];
    for (k, add) in request.add_rows.iter().enumerate() {
        let what = if add.after == 0 {
            "第 1 行前加的行".to_string()
        } else {
            format!("第 {} 行后加的行", add.after)
        };
        lines.push((
            "add_rows",
            k,
            Kind::Rows,
            &add.sheet,
            add.after.to_string(),
            what,
            Box::new(move || wb.plan_add(&add.sheet, add.after, &add.rows)),
        ));
    }
    for (k, delete) in request.delete_rows.iter().enumerate() {
        for &row in &delete.rows {
            lines.push((
                "delete_rows",
                k,
                Kind::Rows,
                &delete.sheet,
                row.to_string(),
                format!("第 {row} 行"),
                Box::new(move || wb.plan_delete(&delete.sheet, row)),
            ));
        }
    }
    for (k, add) in request.add_cols.iter().enumerate() {
        let after = upper(&add.after);
        let what = if after.is_empty() {
            "A 列前加的列".to_string()
        } else if col_number(&after).is_some() {
            format!("{after} 列后加的列")
        } else {
            String::new()
        };
        let at = if what.is_empty() {
            add.after.clone()
        } else {
            after
        };
        lines.push((
            "add_cols",
            k,
            Kind::Cols,
            &add.sheet,
            at,
            what,
            Box::new(move || wb.plan_add_cols(&add.sheet, &add.after, add.from_row, &add.cols)),
        ));
    }
    for (k, delete) in request.delete_cols.iter().enumerate() {
        for col in &delete.cols {
            let letters = upper(col);
            let (what, at) = if col_number(&letters).is_some() {
                (format!("{letters} 列"), letters)
            } else {
                (String::new(), col.clone())
            };
            lines.push((
                "delete_cols",
                k,
                Kind::Cols,
                &delete.sheet,
                at,
                what,
                Box::new(move || wb.plan_delete_col(&delete.sheet, col)),
            ));
        }
    }
    for (op_name, k, kind, sheet, at, what, plan) in lines {
        if let Some(cancel) = cancel {
            cancel.check()?;
        }
        let item = Item::new(op_name, k, kind, &sheet_of(wb, sheet), at);
        let Planned {
            label,
            before,
            after,
            op,
        } = match plan() {
            Ok(planned) => planned,
            Err(reason) => {
                report.reject(item, workbook.located(sheet, &what, reason));
                continue;
            }
        };
        let count = match &op {
            Op::AddRows { rows, .. } => rows.len() as u64,
            Op::AddCols { cols, .. } => cols.len() as u64,
            _ => 1,
        };
        let item = item
            .before(before.as_str())
            .after(after.as_str())
            .many(count);
        if !seen.insert(label.clone()) {
            report.reject(item, format!("{label} 重复操作"));
            continue;
        }
        let inserted = match &op {
            Op::AddRows { sheet, after, .. } => Some((Axis::Row, sheet, *after)),
            Op::AddCols { sheet, after, .. } => Some((Axis::Col, sheet, *after)),
            _ => None,
        };
        if let Some((axis, sheet, after)) = inserted
            && !insertions.insert((axis, sheet.clone(), after))
        {
            report.reject(item, format!("{label} 与另一处插入使用同一位置"));
            continue;
        }
        report.done(item, line(&label, &before, &after));
        if let Some((axis, sheet, after)) = inserted {
            // 合计这类扩进新行列的：跟着改的，紧跟在这一条后面
            for (on, cell, old, new) in workbook.ranges_ending_at(axis, sheet, after, count as u32)
            {
                let text = format!("表「{on}」{cell}（{old}）的范围扩进了新{}", axis.unit());
                report.follow(
                    Item::new(op_name, k, Kind::Cell, &on, cell)
                        .before(old)
                        .after(new),
                    text,
                );
            }
            for w in growth_warnings(
                &workbook,
                &charts,
                workbook_xml.as_deref(),
                (axis, sheet, after),
            ) {
                report.warn(op_name, k, w);
            }
        }
        if let Op::AddRows { sheet, after, rows } = &op {
            for w in workbook.table_warnings(sheet, *after, rows) {
                report.warn(op_name, k, w);
            }
        }
        ops.push(op);
        origins.push((op_name, k));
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
    footprint.sort_unstable_by_key(|&(i, (c1, r1, _, _), _)| (i, r1, c1));
    for (i, (c1, r1, c2, r2), (op_name, k)) in footprint {
        if report.rejected().len() >= 20 {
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
        let at = cell_name(c1, r1);
        if let Some(row) = row {
            report.refuse(
                op_name,
                k,
                Some(&at),
                format!("表「{sheet}」{} 所在行也在删除清单中", cell_name(c1, row)),
            );
        } else if let Some(col) = col {
            report.refuse(
                op_name,
                k,
                Some(&at),
                format!("表「{sheet}」{} 所在列也在删除清单中", cell_name(col, r1)),
            );
        }
    }
    // 排序的表一批里不能再增删行列（排好的行号和增删的行号对不上）。
    for (op, &(op_name, k)) in ops.iter().zip(&origins) {
        if let Op::Sort { sheet, .. } = op
            && ops.iter().any(|o| {
                matches!(o, Op::AddRows { sheet: s, .. } | Op::DeleteRow { sheet: s, .. }
                    | Op::AddCols { sheet: s, .. } | Op::DeleteCol { sheet: s, .. } if s == sheet)
            })
        {
            report.refuse(
                op_name,
                k,
                None,
                format!("表「{sheet}」一批里不能既排序又增删行列，请分两批提交"),
            );
        }
    }
    // 同一张表既加行又删列（加列又删行）：新行的值落在要删的列上的拒绝（`docs/decisions.md`「改与建」）。
    for (op, &(op_name, k)) in ops.iter().zip(&origins) {
        if let Op::AddRows { sheet, after, rows } = op {
            for (j, row) in rows.iter().enumerate() {
                for (c, v) in row.iter().enumerate() {
                    let col = c as u32 + 1;
                    if !v.trim().is_empty() && deleted_cols.contains(&(sheet.as_str(), col)) {
                        let place = if *after == 0 {
                            "第 1 行前加的行".to_string()
                        } else {
                            format!("第 {after} 行后加的行")
                        };
                        let nth = if rows.len() > 1 {
                            format!("第 {} 行的", j + 1)
                        } else {
                            String::new()
                        };
                        report.refuse(
                            op_name,
                            k,
                            None,
                            format!(
                                "表「{sheet}」{place}：{nth}第 {} 个值「{}」落在这一批要删的 {} 列",
                                c + 1,
                                v.trim(),
                                col_name(col)
                            ),
                        );
                    }
                }
            }
        }
    }
    // 加列又删行：新列的值落在要删的行上的同样拒绝。
    for (op, &(op_name, k)) in ops.iter().zip(&origins) {
        if let Op::AddCols {
            sheet,
            after,
            from_row,
            cols,
        } = op
        {
            for (j, col) in cols.iter().enumerate() {
                for (r, v) in col.iter().enumerate() {
                    let row = from_row + r as u32;
                    if !v.trim().is_empty() && deleted_rows.contains(&(sheet.as_str(), row)) {
                        let place = if *after == 0 {
                            "A 列前加的列".to_string()
                        } else {
                            format!("{} 列后加的列", col_name(*after))
                        };
                        let nth = if cols.len() > 1 {
                            format!("第 {} 列的", j + 1)
                        } else {
                            String::new()
                        };
                        report.refuse(
                            op_name,
                            k,
                            None,
                            format!(
                                "表「{sheet}」{place}：{nth}值「{}」落在这一批要删的第 {row} 行",
                                v.trim()
                            ),
                        );
                    }
                }
            }
        }
    }
    if let Some(why) = crossed_spans(&workbook, &ops, workbook_xml.as_deref()) {
        report.reject_all(why);
    }
    if report.is_rejected() || ops.is_empty() {
        return Ok(report.into_result());
    }
    // 表格对象里的列：定列名、查删列、算改名（`docs/design.md` §8.6）
    let renames = match table_columns(&mut workbook, &mut ops, bytes, open) {
        Ok((renames, warnings)) => {
            for (at, w) in warnings {
                match at.map(|n| origins[n]) {
                    Some((op_name, k)) => report.warn(op_name, k, w),
                    None => report.warn_all(w),
                }
            }
            renames
        }
        Err(why) => {
            for (at, line) in why {
                match at.map(|n| origins[n]) {
                    Some((op_name, k)) => report.refuse(op_name, k, None, line),
                    None => report.reject_all(line),
                }
            }
            return Ok(report.into_result());
        }
    };
    for w in dropped_warnings(&workbook, &ops)
        .into_iter()
        .chain(ref_warnings(&workbook, &ops))
        .chain(note_warnings(&workbook, &ops))
        .chain(field_warnings(&workbook, &ops))
        .chain(span_warnings(&workbook, &ops, workbook_xml.as_deref()))
    {
        report.warn_all(w);
    }
    let output = apply_edits(bytes, workbook, &ops, open.limits.max_part, cancel).and_then(
        |(out, warnings)| {
            for w in warnings {
                report.warn_all(w);
            }
            if renames.is_empty() {
                return Ok(out);
            }
            let (out, swept, warnings) =
                follow_renames(&out, &renames, open.limits.max_part, cancel)?;
            // 跟着改列名的公式：挂到改了那个表头格子的那一项
            let followed = swept.found.len();
            for ((n, item), text) in swept.found.into_iter().zip(swept.lines).take(50) {
                let (op_name, k) = origins[renames[n].3];
                let mut item = item;
                item.op = op_name.into();
                item.index = k;
                report.follow(item, text);
            }
            if followed > 50 {
                report.summary(format!("一共改写了 {followed} 处公式"));
            }
            for w in warnings {
                report.warn_all(w);
            }
            Ok(out)
        },
    );
    if let Some(cancel) = cancel {
        cancel.check()?;
    }
    match output {
        Ok(bytes) => report.bytes = Some(bytes),
        Err(Fail::Reject(reason)) => report.reject_all(reason),
        Err(Fail::Engine(e)) => return Err(e),
    }
    Ok(report.into_result())
}

pub(crate) fn create(
    sheets: &[NewSheet],
    limits: &Limits,
    cancel: Option<&Cancel>,
) -> crate::Result<EditResult> {
    if let Some(cancel) = cancel {
        cancel.check()?;
    }
    let given = sheets;
    let sheets = clean_sheets(sheets.to_vec());
    let output = new_xlsx(&sheets, limits, cancel);
    if let Some(cancel) = cancel {
        cancel.check()?;
    }
    match output {
        Ok(bytes) => {
            crate::verify::created(&bytes, &sheets, cancel)?;
            let mut report = report(given, &sheets);
            report.bytes = Some(bytes);
            Ok(report.into_result())
        }
        Err(Fail::Reject(reason)) => {
            // 一张表上的拒绝挂到那张表（原因以「表「名字」」开头），别的是整批的
            let mut report = crate::edit::Report::default();
            match sheets
                .iter()
                .position(|s| reason.starts_with(&format!("表「{}」", s.name)))
            {
                Some(k) => report.reject(
                    crate::edit::Item::new(
                        "sheets",
                        k,
                        crate::edit::Kind::Sheet,
                        "",
                        &sheets[k].name,
                    ),
                    reason,
                ),
                None => report.reject_all(reason),
            }
            Ok(report.into_result())
        }
        Err(Fail::Engine(e)) => Err(e),
    }
}

// ---------- 给表格对象的写入器（`crate::table`）、图表的内嵌工作簿（`crate::chart::part`）用 ----------

/// 直接写进一格的东西。
pub(crate) enum Put {
    Text(String),
    /// 公式（不带 `=`），不存结果。
    Formula(String),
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
    let mut book = Workbook::read(data, max_part, None, cancel)?;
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
