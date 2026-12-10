//! 量大表的时间和内存（`docs/decisions.md`「读」「大表」）：
//!
//! ```sh
//! cargo run --release --features samples --example excel_samples -- --big   # 先写出 samples/out/xlsx/big.xlsx
//! /usr/bin/time -l target/release/examples/measure samples/out/xlsx/big.xlsx head
//! ```
//!
//! 第二个参数是做什么。读：`open`（只打开）、`head`（读前 200 行）、`tail`（读最后 200 行）、`where`（按条件查
//! 整张表）、`outline`、`grid`（整张表的文字）、`sheet`（整张读进来）。内存看 `/usr/bin/time -l` 的峰值，一种做法跑一次。
//!
//! 改（`docs/decisions.md`「大表」的目标）：`format-col`（设一整列的数字格式）、`edit-cells`（改 3 格）、`add-row`、`chart`、`table`、
//! `pivot`、`image`、`rename`、`all`（前面八种依次）。第三个参数是表名，不写取最大的那张。每种记总时间（写 + 核对）、
//! 单独再跑一遍核对的时间，和写入器里各步（`ENGINE_EXCEL_STEPS=1` 时打在标准错误上）。

use engine_excel::{Book, Cond, Op, Open, Read};
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = args.first().expect("measure <文件> <做什么> [表名]");
    let what = args.get(1).map_or("head", String::as_str);
    let bytes = std::fs::read(path).unwrap();
    let t = Instant::now();
    let book = Book::open(&bytes, &Open::new(path)).unwrap();
    let opened = t.elapsed();
    let edits = [
        "format-col",
        "edit-cells",
        "add-row",
        "chart",
        "table",
        "pivot",
        "image",
        "rename",
    ];
    if what == "all" || edits.contains(&what) {
        let sheet = args.get(2).cloned().unwrap_or_else(|| biggest(&book));
        let list: Vec<&str> = if what == "all" {
            edits.to_vec()
        } else {
            vec![what]
        };
        for w in list {
            edit(path, &bytes, &book, &sheet, w);
        }
        return;
    }
    let first = book.sheets[0].name.clone();
    let t = Instant::now();
    let note = match what {
        "open" => String::new(),
        "head" => {
            let r = book
                .read(&Read {
                    sheet: first,
                    ..Read::default()
                })
                .unwrap();
            format!("{} 行，{} 字", r.rows.len(), r.text.chars().count())
        }
        "tail" => {
            let last = book.outline().unwrap().sheets[0].last_row;
            let t = Instant::now();
            let r = book
                .read(&Read {
                    sheet: first,
                    rows: Some(format!("{}-", last.saturating_sub(199).max(1))),
                    ..Read::default()
                })
                .unwrap();
            format!("{} 行（不算先读 outline：{:?}）", r.rows.len(), t.elapsed())
        }
        "where" => {
            let r = book
                .read(&Read {
                    sheet: first,
                    filter: vec![Cond {
                        column: Some("A".into()),
                        op: Op::Contains,
                        value: "9999".into(),
                    }],
                    ..Read::default()
                })
                .unwrap();
            format!("符合 {:?} 行，列出 {} 行", r.matched, r.rows.len())
        }
        "outline" => {
            let o = book.outline().unwrap();
            format!("{} 张表，第一张 {} 行", o.sheets.len(), o.sheets[0].rows)
        }
        "grid" => {
            let g = book.grid(&first).unwrap();
            format!("{} 行", g.rows.len())
        }
        "sheet" => {
            let s = book.sheet(&first).unwrap();
            format!("{} 行", s.rows.len())
        }
        other => panic!("不认识 {other}"),
    };
    println!(
        "{path}（{} 字节）：打开 {opened:?}，{what} {:?} {note}",
        bytes.len(),
        t.elapsed()
    );
}

/// 格子最多的表。
fn biggest(book: &Book) -> String {
    let o = book.outline().unwrap();
    o.sheets
        .iter()
        .max_by_key(|s| u64::from(s.last_row) * u64::from(s.last_col))
        .map(|s| s.name.clone())
        .unwrap()
}

/// 一种改动：总时间（写 + 核对），再单独量一遍核对。
fn edit(path: &str, bytes: &[u8], book: &Book, sheet: &str, what: &str) {
    use engine_excel::{chart, edit, format, image, sheets, table, verify};
    let open = Open::new(path);
    let outline = book.outline().unwrap();
    let info = outline.sheets.iter().find(|s| s.name == sheet).unwrap();
    let last = info.last_row;
    let header = book
        .read(&Read {
            sheet: sheet.into(),
            rows: Some("1".into()),
            ..Read::default()
        })
        .unwrap();
    let names: Vec<String> = header.rows[0]
        .cells
        .iter()
        .map(|c| c.value.display())
        .collect();
    let j = |v: serde_json::Value| v;
    let t = Instant::now();
    let (result, verify_time): (engine_excel::edit::EditResult, Duration) = match what {
        "format-col" => {
            let r: format::FormatRequest = serde_json::from_value(j(serde_json::json!({
                "cells": [{"sheet": sheet, "range": "C", "number_format": "#,##0.00"}]
            })))
            .unwrap();
            let out = format::format(bytes, &open, &r).unwrap();
            let v = Instant::now();
            verify::compare_format(bytes, written(&out), &r, &open).unwrap();
            (out, v.elapsed())
        }
        "edit-cells" | "add-row" => {
            let r: edit::Edit = serde_json::from_value(if what == "edit-cells" {
                serde_json::json!({"changes": [
                    {"sheet": sheet, "cell": "B2", "value": "3200"},
                    {"sheet": sheet, "cell": format!("C{}", last / 2), "value": "文字"},
                    {"sheet": sheet, "cell": format!("A{last}"), "value": "=1+2"}
                ]})
            } else {
                serde_json::json!({"add_rows": [{"sheet": sheet, "after": last / 2, "rows": [["1", "2", "3"]]}]})
            })
            .unwrap();
            let out = edit::edit(bytes, &open, &r).unwrap();
            let v = Instant::now();
            verify::compare(bytes, written(&out), &r, &open).unwrap();
            (out, v.elapsed())
        }
        "chart" => {
            let r: chart::ChartRequest = serde_json::from_value(serde_json::json!({
                "add": [{"sheet": sheet, "type": "column", "data": "A1:B20", "title": "量"}]
            }))
            .unwrap();
            let out = chart::chart(bytes, &open, &r).unwrap();
            let v = Instant::now();
            verify::charts(bytes, written(&out), &r, &open).unwrap();
            (out, v.elapsed())
        }
        "table" | "pivot" => {
            let r: table::TableRequest = serde_json::from_value(if what == "table" {
                let t: Vec<_> = book.tables().into_iter().filter(|t| t.sheet == sheet).collect();
                match t.first() {
                    Some(t) => {
                        serde_json::json!({"edit_tables": [{"table": t.name, "to": format!("{}量", t.name)}]})
                    }
                    None => {
                        serde_json::json!({"add_tables": [{"sheet": sheet, "range": format!("A1:C{last}")}]})
                    }
                }
            } else {
                let num = names
                    .iter()
                    .enumerate()
                    .find(|(i, _)| {
                        book.read(&Read {
                            sheet: sheet.into(),
                            rows: Some("2".into()),
                            ..Read::default()
                        })
                        .unwrap()
                        .rows[0]
                            .cells
                            .get(*i)
                            .is_some_and(|c| matches!(c.value, engine_excel::Value::Number(_)))
                    })
                    .map(|(_, n)| n.clone())
                    .unwrap();
                let source = format!(
                    "'{}'!A1:{}{last}",
                    sheet,
                    engine_excel::addr::col_name(names.len() as u32)
                );
                serde_json::json!({"add_pivots": [{"source": source, "rows": [names[0]], "values": [{"field": num}]}]})
            })
            .unwrap();
            let out = table::table(bytes, &open, &r).unwrap();
            let v = Instant::now();
            verify::table(bytes, written(&out), &r, &open).unwrap();
            (out, v.elapsed())
        }
        "image" => {
            let mut r: image::ImageRequest = serde_json::from_value(serde_json::json!({
                "add": [{"sheet": sheet, "path": "logo.png", "at": "Q2"}]
            }))
            .unwrap();
            r.files
                .insert("logo.png".into(), Ok(engine_excel::samples::logo_png()));
            let out = image::image(bytes, &open, &r).unwrap();
            let v = Instant::now();
            verify::images(bytes, written(&out), &r, &open).unwrap();
            (out, v.elapsed())
        }
        "rename" => {
            let r: sheets::SheetEdit = serde_json::from_value(serde_json::json!({
                "rename": [{"sheet": sheet, "to": format!("{sheet}量")}]
            }))
            .unwrap();
            let out = sheets::edit(bytes, &open, &r).unwrap();
            let v = Instant::now();
            verify::compare_sheets(bytes, written(&out), &r, &open).unwrap();
            (out, v.elapsed())
        }
        other => panic!("不认识 {other}"),
    };
    let total = t.elapsed().saturating_sub(verify_time);
    assert!(result.rejected.is_empty(), "{what}: {:?}", result.rejected);
    println!(
        "{what}（{sheet}）：总 {:.2} 秒，其中核对 {:.2} 秒；新文件 {} 字节",
        total.as_secs_f64(),
        verify_time.as_secs_f64(),
        result.bytes.as_ref().map_or(0, Vec::len)
    );
}

/// 新文件的字节；被拒绝时把原因打出来。
fn written(out: &engine_excel::edit::EditResult) -> &[u8] {
    out.bytes
        .as_deref()
        .unwrap_or_else(|| panic!("没出文件：{:?}", out.rejected))
}
