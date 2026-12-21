//! 真借本机 Excel 的验收（`excel_calc`、`excel_pages`、读找改建的 `recalc`）。要装着 Excel，标 `#[ignore]`，串行跑：
//! `cargo test -p engine-excel --features samples --test office -- --ignored --test-threads=1`
//!
//! 只交给 Excel 它自己存过的样本（`samples/fixed/`）和引擎新建的表：代码拼的样本有几份 Excel 要修复才打得开，
//! 修复框会弹在用户的屏幕上（2026-12-07 验收时踩过）。假 Excel 走的同一条路在 `tests/tools.rs`（清单的例子）。

#![cfg(all(target_os = "macos", feature = "samples"))]

use engine_core::Cancel;
use engine_core::call::{AttachmentContent, LocalHost, Output, ToolError};
use engine_excel::edit::{NewSheet, create};
use serde_json::{Value, json};
use std::io::Write;
use std::sync::Once;

const DIR: &str = "samples/out/office";

fn sheet(name: &str, rows: &[&[&str]]) -> NewSheet {
    NewSheet {
        name: name.into(),
        rows: rows
            .iter()
            .map(|r| r.iter().map(|s| s.to_string()).collect())
            .collect(),
    }
}

/// 引擎新建的几份（Excel 打得开，公式没存结果）。
fn files() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        std::fs::create_dir_all(DIR).unwrap();
        let book = create(
            &[
                sheet(
                    "预算",
                    &[
                        &["项目", "金额"],
                        &["房租", "3000"],
                        &["水电", "120.5"],
                        &["网费", "0"],
                        &["合计", "=SUM(B2:B4)"],
                        &["比", "=B2/B4"],
                    ],
                ),
                sheet("引用", &[&["两倍", "=预算!B5*2"]]),
            ],
            None,
        )
        .unwrap()
        .bytes
        .unwrap();
        std::fs::write(format!("{DIR}/book.xlsx"), &book).unwrap();
        std::fs::write(format!("{DIR}/book.xlsm"), with_macros(&book)).unwrap();
    });
}

/// 给新建的表挂上一个假的宏部件：交给 Excel 前会去掉，Excel 看不到它。
fn with_macros(xlsx: &[u8]) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(xlsx)).unwrap();
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let name = f.name().unwrap().to_string();
        let mut text = String::new();
        std::io::Read::read_to_string(&mut f, &mut text).unwrap();
        let text = match name.as_str() {
            "[Content_Types].xml" => text
                .replace(
                    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml",
                    "application/vnd.ms-excel.sheet.macroEnabled.main+xml",
                )
                .replace(
                    "</Types>",
                    "<Override PartName=\"/xl/vbaProject.bin\" ContentType=\"application/vnd.ms-office.vbaProject\"/></Types>",
                ),
            "xl/_rels/workbook.xml.rels" => text.replace(
                "</Relationships>",
                "<Relationship Id=\"rIdVba\" Type=\"http://schemas.microsoft.com/office/2006/relationships/vbaProject\" Target=\"vbaProject.bin\"/></Relationships>",
            ),
            _ => text,
        };
        w.start_file(name, opts).unwrap();
        w.write_all(text.as_bytes()).unwrap();
    }
    w.start_file("xl/vbaProject.bin", opts).unwrap();
    w.write_all(b"fake").unwrap();
    w.finish().unwrap().into_inner()
}

fn call(name: &str, args: Value) -> Result<Output, ToolError> {
    files();
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    engine_excel::tools::call(name, &args, &host.ctx(&cancel))
}

fn excel() -> bool {
    let ok = engine_core::office::installed(engine_core::office::App::Excel);
    if !ok {
        eprintln!("没装 Excel，跳过");
    }
    ok
}

#[test]
#[ignore = "要本机装着 Excel"]
fn calc_lists_values_errors_and_what_changed() {
    if !excel() {
        return;
    }
    let out = call("excel_calc", json!({ "file": format!("{DIR}/book.xlsx") })).unwrap();
    assert_eq!(out.data["formulas"], 3, "{}", out.text);
    assert_eq!(out.data["errors"], 1, "{}", out.text);
    assert!(
        out.text
            .contains("「预算」B5 =SUM(B2:B4) → 3120.5（文件里没存）"),
        "{}",
        out.text
    );
    assert!(
        out.text.contains("「预算」B6 =B2/B4 → #DIV/0!"),
        "{}",
        out.text
    );
    assert!(
        out.text.contains("「引用」B1 =预算!B5*2 → 6241"),
        "{}",
        out.text
    );
    // Excel 存过的：值都对得上
    let out = call("excel_calc", json!({ "file": "samples/fixed/kinds.xlsx" })).unwrap();
    assert!(out.data["formulas"].as_u64().unwrap() > 0, "{}", out.text);
    assert!(out.text.contains("「格子」C6 =B6*2 → 6000"), "{}", out.text);
}

#[test]
#[ignore = "要本机装着 Excel"]
fn calc_takes_old_formats_and_macro_books() {
    if !excel() {
        return;
    }
    for file in [
        "samples/fixed/kinds.xls".to_string(),
        "samples/fixed/kinds.xlsb".into(),
        "samples/fixed/kinds.ods".into(),
        format!("{DIR}/book.xlsm"),
    ] {
        let out =
            call("excel_calc", json!({ "file": file })).unwrap_or_else(|e| panic!("{file}: {e:?}"));
        assert!(
            out.data["formulas"].as_u64().unwrap() > 0,
            "{file}: {}",
            out.text
        );
    }
}

#[test]
#[ignore = "要本机装着 Excel"]
fn read_find_edit_and_create_recalc() {
    if !excel() {
        return;
    }
    let file = format!("{DIR}/book.xlsx");
    let out = call(
        "excel_read",
        json!({ "file": file, "sheet": "预算", "recalc": true }),
    )
    .unwrap();
    assert!(out.text.contains("（结果 3120.5）"), "{}", out.text);
    assert_eq!(out.data["recalc"], json!({ "status": "done" }));

    let out = call(
        "excel_find",
        json!({ "file": file, "query": "#DIV/0!", "recalc": true }),
    )
    .unwrap();
    assert_eq!(out.data["total"], 1, "{}", out.text);

    let out = call(
        "excel_edit",
        json!({
            "file": file,
            "recalc": true,
            "ops": [
                { "action": "set_cell", "sheet": "预算", "cell": "B4", "value": "80" },
                { "action": "add_rows", "sheet": "预算", "after_row": 4, "data": [["杂费", "19.5"]] }
            ]
        }),
    )
    .unwrap();
    // 合计扩进了新行：3000 + 120.5 + 80 + 19.5；比不再除以 0；别的表上引用它的也报
    assert!(
        out.text
            .contains("「预算」B6 =SUM(B2:B5) → 3220（文件里没存）"),
        "{}",
        out.text
    );
    assert!(
        out.text.contains("「预算」B7 =B2/B4 → 37.5"),
        "{}",
        out.text
    );
    assert!(
        out.text.contains("「引用」B1 =预算!B6*2 → 6440"),
        "{}",
        out.text
    );
    assert!(!out.attachments.is_empty());

    let out = call(
        "excel_create",
        json!({ "name": "小账", "sheets": [{ "name": "支出", "rows": [["项目", "金额"], ["房租", "3000"], ["均摊", "=AVERAGE(B2:B2)"]] }], "recalc": true }),
    )
    .unwrap();
    assert!(
        out.text.contains("「支出」B3 =AVERAGE(B2:B2) → 3000"),
        "{}",
        out.text
    );
}

#[test]
#[ignore = "要本机装着 Excel"]
fn pages_draw_each_sheet() {
    if !excel() {
        return;
    }
    let out = call("excel_pages", json!({ "file": format!("{DIR}/book.xlsx") })).unwrap();
    assert_eq!(
        out.data["sheets"],
        json!([{ "sheet": "预算", "pages": 1 }, { "sheet": "引用", "pages": 1 }]),
        "{}",
        out.text
    );
    let first = &out.attachments[0];
    assert_eq!(first.filename, "预算-1.jpg");
    let AttachmentContent::Bytes(b) = &first.content else {
        panic!()
    };
    assert!(b.starts_with(&[0xFF, 0xD8]), "是 JPEG");

    // 隐藏的表不排；写了 sheet 隐藏的也排
    let out = call(
        "excel_pages",
        json!({ "file": "samples/fixed/structure.xlsx", "format": "png", "limit": 20 }),
    )
    .unwrap();
    let names: Vec<&str> = out.data["sheets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["sheet"].as_str().unwrap())
        .collect();
    assert!(!names.contains(&"隐藏的表"), "{names:?}");
    let out = call(
        "excel_pages",
        json!({ "file": "samples/fixed/structure.xlsx", "sheet": "隐藏的表" }),
    )
    .unwrap();
    assert_eq!(out.data["sheets"][0]["pages"], 1, "{}", out.text);
}
