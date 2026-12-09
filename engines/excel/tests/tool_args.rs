//! 工具层补的参数写法：改的工具顶层的 `sheet`（各项没写的用它）、`excel_find` 的 `sheet`、
//! `excel_format` 行列范围的 `3-5`、`B-D`，出错建议照这个工具自己的清单。
//! 样本写进临时目录，不和 `tests/tools.rs` 抢 `samples/out/`。
#![cfg(feature = "samples")]

use std::io::Read;
use std::path::PathBuf;

use engine_core::Cancel;
use engine_core::call::{AttachmentContent, LocalHost, Output, ToolError};
use engine_excel::{Open, samples};
use serde_json::{Value, json};

/// 这个测试自己的临时目录（`engine-` 开头，`engine-clean` 过一天清）。
fn dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("engine-excel-tool-args-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn file(name: &str, bytes: &[u8]) -> String {
    let p = dir().join(name);
    std::fs::write(&p, bytes).unwrap();
    p.to_string_lossy().into_owned()
}

fn call(name: &str, args: Value) -> Result<Output, ToolError> {
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    engine_excel::tools::toolkit_for(engine_excel::tools::Settings {
        office: engine_excel::Office::Fake,
        ..Default::default()
    })
    .call(name, &args, &host.ctx(&cancel))
}

/// 成功、交了新文件：新文件的字节。
fn written(name: &str, args: Value) -> Vec<u8> {
    let out = call(name, args).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(out.data["rejected"], json!([]), "{}", out.text);
    match out.attachments.into_iter().next().map(|a| a.content) {
        Some(AttachmentContent::Bytes(b)) => b,
        other => panic!("没有新文件：{other:?}"),
    }
}

fn part(bytes: &[u8], name: &str) -> String {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut s = String::new();
    zip.by_name(name).unwrap().read_to_string(&mut s).unwrap();
    s
}

#[test]
fn edit_items_without_sheet_take_the_top_level_one() {
    let budget = file("budget.xlsx", &samples::budget_xlsx());
    // 两张表：不写 sheet 会被拒（要写表名）
    let out = call(
        "excel_edit",
        json!({ "file": budget, "changes": [{ "cell": "B3", "value": "3200" }] }),
    )
    .unwrap();
    assert_ne!(out.data["rejected"], json!([]), "{}", out.text);

    // 顶层写了：每一项没写的用它，项里写了的照项里的
    let new = written(
        "excel_edit",
        json!({ "file": budget, "sheet": "预算 表",
                "changes": [{ "cell": "B3", "value": "3200" }, { "sheet": "引用", "cell": "C1", "value": "8" }] }),
    );
    let one = part(&new, "xl/worksheets/sheet1.xml");
    let two = part(&new, "xl/worksheets/sheet2.xml");
    assert!(one.contains("<c r=\"B3\"><v>3200</v></c>"), "{one}");
    assert!(two.contains("<c r=\"C1\"><v>8</v></c>"), "{two}");
}

#[test]
fn replace_is_every_sheet_only_when_neither_level_names_one() {
    let budget = file("budget-replace.xlsx", &samples::budget_xlsx());
    let replace = json!([{ "find": "*2", "with": "*3", "within": "formulas" }]);
    // 都没写：两张表都换
    let all = written("excel_edit", json!({ "file": budget, "replace": replace }));
    assert!(part(&all, "xl/worksheets/sheet1.xml").contains("B3*3"));
    assert!(part(&all, "xl/worksheets/sheet2.xml").contains("B6*3"));
    // 顶层写了：只换那张
    let only = written(
        "excel_edit",
        json!({ "file": budget, "sheet": "引用", "replace": replace }),
    );
    let one = part(&only, "xl/worksheets/sheet1.xml");
    assert!(one.contains("B3*2") && !one.contains("B3*3"), "{one}");
    assert!(part(&only, "xl/worksheets/sheet2.xml").contains("B6*3"));
    // 项里写了的盖过顶层的
    let item = written(
        "excel_edit",
        json!({ "file": budget, "sheet": "引用",
                "replace": [{ "sheet": "预算 表", "find": "*2", "with": "*3", "within": "formulas" }] }),
    );
    assert!(part(&item, "xl/worksheets/sheet1.xml").contains("B3*3"));
    assert!(part(&item, "xl/worksheets/sheet2.xml").contains("B6*2"));
}

#[test]
fn format_takes_the_top_level_sheet_and_dashed_spans() {
    let budget = file("budget-format.xlsx", &samples::budget_xlsx());
    let new = written(
        "excel_format",
        json!({ "file": budget, "sheet": "预算 表",
                "rows": [{ "rows": "2-3", "height": 21 }],
                "columns": [{ "cols": "C–D", "width": 17 }] }),
    );
    let layout = engine_excel::format::layout(&new, &Open::new("t.xlsx"), "预算 表").unwrap();
    assert!(
        layout.heights.contains(&(2, 21.0)) && layout.heights.contains(&(3, 21.0)),
        "{layout:?}"
    );
    assert!(
        layout
            .widths
            .iter()
            .any(|&(a, b, w)| a <= 3 && b >= 4 && w == 17.0),
        "{layout:?}"
    );
    // 一头是字母、一头是数字的还是拒绝，原因照旧
    let out = call(
        "excel_format",
        json!({ "file": budget, "sheet": "预算 表", "rows": [{ "rows": "B-3", "height": 21 }] }),
    )
    .unwrap();
    assert!(out.text.contains("不是行号的写法"), "{}", out.text);
}

#[test]
fn chart_image_and_table_items_take_the_top_level_sheet() {
    let charts = file("charts.xlsx", &samples::charts_xlsx());
    let out = call(
        "excel_chart",
        json!({ "file": charts, "sheet": "汇总", "edit": [{ "chart": 1, "title": "新标题" }], "check_only": true }),
    )
    .unwrap();
    assert_eq!(out.data["rejected"], json!([]), "{}", out.text);
    assert!(out.text.contains("汇总"), "{}", out.text);

    let gallery = file("gallery.xlsx", &samples::gallery_xlsx());
    let out = call(
        "excel_image",
        json!({ "file": gallery, "sheet": "月度", "delete": [{ "image": 2 }], "check_only": true }),
    )
    .unwrap();
    assert_eq!(out.data["rejected"], json!([]), "{}", out.text);

    // excel_table：add_tables 跟着顶层的；add_pivots 的 sheet 是放到哪，不跟着
    let ledger = file("ledger.xlsx", &samples::ledger_xlsx());
    let out = call(
        "excel_table",
        json!({ "file": ledger, "sheet": "汇总",
                "add_tables": [{ "range": "A1:B3", "header": false }],
                "add_pivots": [{ "source": "流水!A1:E13", "rows": ["地区"], "values": [{ "field": "数量" }] }],
                "check_only": true }),
    )
    .unwrap();
    assert_eq!(out.data["rejected"], json!([]), "{}", out.text);
    assert!(out.text.contains("「汇总」"), "{}", out.text);
}

#[test]
fn find_sheet_is_one_sheet_of_sheets() {
    let budget = file("budget-find.xlsx", &samples::budget_xlsx());
    let one = call(
        "excel_find",
        json!({ "file": budget, "query": "房租", "sheet": "引用" }),
    )
    .unwrap();
    assert_eq!(one.data["total"], json!(0), "{}", one.text);
    let one = call(
        "excel_find",
        json!({ "file": budget, "query": "房租", "sheet": "预算 表" }),
    )
    .unwrap();
    assert_eq!(one.data["total"], json!(1), "{}", one.text);
    let both = call(
        "excel_find",
        json!({ "file": budget, "query": "房租", "sheet": "预算 表", "sheets": ["引用"] }),
    )
    .unwrap_err();
    assert_eq!(both.kind, "bad_args");
    assert!(both.message.contains("sheet 和 sheets"), "{both:?}");
    // 表名写错：建议照 excel_find 自己的清单，说得出 sheets
    let none = call(
        "excel_find",
        json!({ "file": budget, "query": "房租", "sheet": "没有" }),
    )
    .unwrap_err();
    assert_eq!(none.kind, "no_sheet");
    assert!(none.hint.contains("sheets"), "{none:?}");
}

#[test]
fn hints_come_from_the_tool_that_was_called() {
    let csv = file("tab.tsv", b"a\tb\n1\t2\n");
    let e = call(
        "excel_format",
        json!({ "file": csv, "cells": [{ "range": "A1", "bold": true }] }),
    )
    .unwrap_err();
    assert_eq!(e.kind, "csv_no_format");
    let xls = file("report.xls", &samples::web_table_xls());
    let e = call(
        "excel_chart",
        json!({ "file": xls, "delete": [{ "chart": 1 }] }),
    )
    .unwrap_err();
    assert_eq!(e.kind, "web_page", "{e:?}");
    // excel_chart 自己清单里的建议，不是排在前面的 excel_outline 的（那条叫模型去用 web_extract）
    assert!(!e.hint.contains("web_extract"), "{e:?}");
    let e = call("excel_outline", json!({ "file": xls })).unwrap_err();
    assert!(e.hint.contains("web_extract"), "{e:?}");
}
