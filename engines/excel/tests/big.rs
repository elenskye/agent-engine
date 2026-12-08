//! 大表的计时（`docs/decisions/0017`「大表量下来」）：`local/excel/xlsx/big/` 里每份 .xlsx，在最大的那张表上
//! 走一遍各个改文件的工具（写 + 核对，核对要过），release 下查时间：设一整列、改几格 ≤ 4 秒，别的 ≤ 6 秒。
//! 连着外部数据（查询表）的表不能加行、不能改表格对象，这两种在去掉查询表的副本上做。
//!
//! ```sh
//! ENGINE_EXCEL_REAL=local cargo test --release --features samples --test big -- --ignored --nocapture
//! ```
//!
//! 机器上同时跑别的时会慢；debug 下只打时间、不查上限。
#![cfg(feature = "samples")]

use engine_excel::edit::EditResult;
use engine_excel::{Book, Open, Read, samples};
use serde_json::json;
use std::io::Read as _;
use std::path::PathBuf;
use std::time::Instant;

fn files() -> Vec<PathBuf> {
    let root = PathBuf::from(std::env::var("ENGINE_EXCEL_REAL").expect("ENGINE_EXCEL_REAL=<目录>"));
    let dir = root.join("excel/xlsx/big");
    let dir = if dir.is_dir() {
        dir
    } else {
        root.join("xlsx/big")
    };
    let mut out: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|_| panic!("没有 {}", dir.display()))
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("xlsx"))
        })
        .collect();
    out.sort();
    out
}

/// 去掉一个属性（`name="…"`）的每一处。
fn without_attr(xml: &str, name: &str) -> String {
    let key = format!(" {name}=\"");
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(at) = rest.find(&key) {
        out.push_str(&rest[..at]);
        let after = &rest[at + key.len()..];
        rest = after.find('"').map_or("", |e| &after[e + 1..]);
    }
    out.push_str(rest);
    out
}

/// 去掉查询表的副本：表格对象变成普通的。
fn plain(bytes: &[u8]) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let name = f.name().unwrap().to_string();
        if name.starts_with("xl/queryTables/") || name.starts_with("xl/tables/_rels/") {
            continue;
        }
        let mut b = vec![];
        f.read_to_end(&mut b).unwrap();
        if name.starts_with("xl/tables/table") || name == "[Content_Types].xml" {
            let mut text = String::from_utf8(b).unwrap();
            for a in ["tableType", "connectionId", "queryTableFieldId"] {
                text = without_attr(&text, a);
            }
            while let Some(at) = text.find("<Override PartName=\"/xl/queryTables/") {
                let end = text[at..].find("/>").unwrap() + at + 2;
                text.replace_range(at..end, "");
            }
            b = text.into_bytes();
        }
        parts.push((name, b));
    }
    let refs: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    samples::zipped(&refs)
}

/// 格子最多的表、它最后一行、表头。
fn biggest(book: &Book) -> (String, u32, Vec<String>) {
    let o = book.outline().unwrap();
    let s = o
        .sheets
        .iter()
        .max_by_key(|s| u64::from(s.last_row) * u64::from(s.last_col))
        .unwrap();
    let head = book
        .read(&Read {
            sheet: s.name.clone(),
            rows: Some("1".into()),
            ..Read::default()
        })
        .unwrap();
    let names = head.rows[0]
        .cells
        .iter()
        .map(|c| c.value.display())
        .collect();
    (s.name.clone(), s.last_row, names)
}

/// 第 2 行是数的第一列的列名（透视表的值）。
fn number_column(book: &Book, sheet: &str, names: &[String]) -> String {
    let second = book
        .read(&Read {
            sheet: sheet.into(),
            rows: Some("2".into()),
            ..Read::default()
        })
        .unwrap();
    let at = second.rows[0]
        .cells
        .iter()
        .position(|c| matches!(c.value, engine_excel::Value::Number(_)))
        .expect("第 2 行没有数");
    names[at].clone()
}

fn timed(what: &str, limit: f64, run: impl FnOnce() -> EditResult) {
    let t = Instant::now();
    let result = run();
    let secs = t.elapsed().as_secs_f64();
    assert!(result.rejected.is_empty(), "{what}: {:?}", result.rejected);
    assert!(result.bytes.is_some(), "{what}: 没出文件");
    println!("  {what}：{secs:.2} 秒（上限 {limit} 秒）");
    if !cfg!(debug_assertions) {
        assert!(secs <= limit, "{what} 用了 {secs:.2} 秒，超过 {limit} 秒");
    }
}

#[test]
#[ignore]
fn big_files_stay_within_the_time_limits() {
    use engine_excel::{chart, edit, format, image, sheets, table};
    let open = Open::new("big.xlsx");
    for path in files() {
        println!("{}", path.file_name().unwrap().to_string_lossy());
        let bytes = std::fs::read(&path).unwrap();
        let book = Book::open(&bytes, &open).unwrap();
        let (sheet, last, names) = biggest(&book);
        timed("设一整列的数字格式", 4.0, || {
            let r = serde_json::from_value(json!({
                "cells": [{"sheet": sheet, "range": "C", "number_format": "#,##0.00"}]
            }))
            .unwrap();
            format::format(&bytes, &open, &r).unwrap()
        });
        timed("改 3 格", 4.0, || {
            let r = serde_json::from_value(json!({"changes": [
                {"sheet": sheet, "cell": "B2", "value": "3200"},
                {"sheet": sheet, "cell": format!("C{}", last / 2), "value": "文字"},
                {"sheet": sheet, "cell": format!("A{last}"), "value": "=1+2"}
            ]}))
            .unwrap();
            edit::edit(&bytes, &open, &r).unwrap()
        });
        timed("加一张图", 6.0, || {
            let r = serde_json::from_value(json!({
                "add": [{"sheet": sheet, "type": "column", "data": "A1:B20", "title": "量"}]
            }))
            .unwrap();
            chart::chart(&bytes, &open, &r).unwrap()
        });
        timed("建透视表", 6.0, || {
            let col = engine_excel::addr::col_name(names.len() as u32);
            let r = serde_json::from_value(json!({"add_pivots": [{
                "source": format!("'{sheet}'!A1:{col}{last}"),
                "rows": [names[0]],
                "values": [{"field": number_column(&book, &sheet, &names)}]
            }]}))
            .unwrap();
            table::table(&bytes, &open, &r).unwrap()
        });
        timed("插一张图片", 6.0, || {
            let mut r: image::ImageRequest = serde_json::from_value(json!({
                "add": [{"sheet": sheet, "path": "logo.png", "at": "Q2"}]
            }))
            .unwrap();
            r.files.insert("logo.png".into(), Ok(samples::logo_png()));
            image::image(&bytes, &open, &r).unwrap()
        });
        timed("改表名", 6.0, || {
            let r = serde_json::from_value(json!({
                "rename": [{"sheet": sheet, "to": format!("{sheet}2")}]
            }))
            .unwrap();
            sheets::edit(&bytes, &open, &r).unwrap()
        });
        let plain = plain(&bytes);
        timed("中间加 1 行（去掉查询表的副本）", 6.0, || {
            let r = serde_json::from_value(json!({
                "add_rows": [{"sheet": sheet, "after": last / 2, "rows": [["1", "2", "3"]]}]
            }))
            .unwrap();
            edit::edit(&plain, &open, &r).unwrap()
        });
        let tables: Vec<_> = Book::open(&plain, &open)
            .unwrap()
            .tables()
            .into_iter()
            .filter(|t| t.sheet == sheet)
            .collect();
        if let Some(t) = tables.first() {
            timed(
                "改表格对象名（去掉查询表的副本）",
                6.0,
                || {
                    let r = serde_json::from_value(json!({
                        "edit_tables": [{"table": t.name, "to": format!("{}2", t.name)}]
                    }))
                    .unwrap();
                    table::table(&plain, &open, &r).unwrap()
                },
            );
        }
    }
}
