//! `pdf_ocr` 的 `tables`：engine-pdf 自己的测试不带 engine-image 的 `documents`（Swift 垫片要最后的程序带 rpath），
//! 真认表格放在这里测。
#![cfg(target_os = "macos")]

use std::fmt::Write;
use std::path::{Path, PathBuf};

use engine_core::Cancel;
use engine_core::call::{LocalHost, Output};
use engine_pdf::samples::raw_pdf;
use serde_json::{Value, json};

const WIDTHS: [f64; 4] = [150.0, 100.0, 110.0, 110.0];
const ROW: f64 = 28.0;

/// 有线的表，左上角在 (72, top)，第一行可以带一格跨两列。
fn table(out: &mut String, top: f64, rows: &[[&str; 4]]) {
    for (r, row) in rows.iter().enumerate() {
        let (mut x, y) = (72.0, top - ROW * (r + 1) as f64);
        for (c, text) in row.iter().enumerate() {
            if *text != "〃" {
                let next = row.get(c + 1) == Some(&"〃");
                let width = WIDTHS[c] + if next { WIDTHS[c + 1] } else { 0.0 };
                // 合并的表头居中，和真的表一样。
                let left = if next {
                    x + width / 2.0 - 26.0
                } else {
                    x + 8.0
                };
                let _ = write!(
                    out,
                    "{x} {y} {width} {ROW} re S BT /F1 13 Tf {} {} Td ({text}) Tj ET ",
                    left,
                    y + 9.0
                );
            }
            x += WIDTHS[c];
        }
    }
}

fn say(out: &mut String, y: f64, text: &str) {
    let _ = write!(out, "BT /F1 12 Tf 72 {y} Td ({text}) Tj ET ");
}

const FIRST: [[&str; 4]; 5] = [
    ["Station", "Rainfall", "〃", "Rank"],
    ["Name", "2024", "2025", "Now"],
    ["Northfield", "812.5", "790.4", "3"],
    ["Eastwick", "0", "655.0", "12"],
    ["Harbour", "903.1", "", "1"],
];
const SECOND: [[&str; 4]; 3] = [
    ["Lakeside", "744.2", "731.9", "7"],
    ["Milltown", "688.0", "702.3", "9"],
    ["Overton", "598.6", "610.7", "15"],
];

fn run(name: &str, pdf: &[u8], args: Value) -> Output {
    let dir: PathBuf = Path::new(env!("CARGO_TARGET_TMPDIR")).into();
    let path = dir.join(name);
    std::fs::write(&path, pdf).unwrap();
    let mut args = args;
    args["file"] = json!(path);
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    engine_pdf::tools::call("pdf_ocr", &args, &host.ctx(&cancel)).unwrap()
}

fn grid(table: &Value) -> Vec<Vec<String>> {
    let size = |key: &str| table[key].as_u64().unwrap() as usize;
    let mut out = vec![vec!["〃".to_owned(); size("cols")]; size("rows")];
    for cell in table["cells"].as_array().unwrap() {
        let at = |key: &str| cell[key].as_u64().unwrap() as usize - 1;
        out[at("row")][at("col")] = cell["text"].as_str().unwrap().to_owned();
    }
    out
}

fn near(cell: &Value, x: f64, y: f64) -> bool {
    let b = |key: &str| cell["bounds"][key].as_f64().unwrap();
    let (cx, cy) = (b("x") + b("width") / 2.0, b("y") + b("height") / 2.0);
    (cx - x).abs() < 8.0 && (cy - y).abs() < 8.0
}

#[test]
fn a_table_running_over_two_pages() {
    if !engine_image::vision::tables::available() {
        return;
    }
    let (mut one, mut two) = (String::new(), String::new());
    for (i, line) in [
        "Annual rainfall by station",
        "The figures below come from invented stations.",
        "They serve only to test how tables are read.",
        "Each value is given in millimetres.",
    ]
    .iter()
    .enumerate()
    {
        say(&mut one, 720.0 - 20.0 * i as f64, line);
    }
    table(&mut one, 240.0, &FIRST);
    say(&mut one, 60.0, "Page one");
    table(&mut two, 720.0, &SECOND);
    say(&mut two, 560.0, "Source: made up for this test.");
    let page = "/MediaBox [0 0 612 792]";
    let pdf = raw_pdf("", &[(page, &one), (page, &two)]);

    let out = run("tables.pdf", &pdf, json!({"pages": [1, 2], "tables": true}));
    let pages = out.data["pages"].as_array().unwrap();
    let first = &pages[0]["tables"];
    let second = &pages[1]["tables"];
    assert_eq!(first.as_array().unwrap().len(), 1, "{}", out.text);
    assert_eq!(second.as_array().unwrap().len(), 1, "{}", out.text);
    assert_eq!(grid(&first[0]), FIRST, "{}", out.text);
    assert_eq!(grid(&second[0]), SECOND, "{}", out.text);
    assert!(first[0].get("continues").is_none());
    assert_eq!(second[0]["continues"], true, "{}", out.text);
    assert!(out.text.contains("像是接着上一页最后那张"));
    // 表里的字只在表里，表外的字一句不少，先后不变。
    assert_eq!(out.text.matches("Northfield").count(), 1, "{}", out.text);
    let at = |text: &str| out.text.find(text).unwrap_or_else(|| panic!("{text}"));
    assert!(at("millimetres") < at("| Northfield |") && at("| Harbour |") < at("Page one"));
    let lines = pages[0]["lines"].as_array().unwrap();
    assert!(lines.iter().any(|l| l["text"] == "Northfield"));
    // 框是 PDF 坐标。
    let cells = first[0]["cells"].as_array().unwrap();
    let cell = cells.iter().find(|c| c["text"] == "903.1").unwrap();
    assert!(near(cell, 272.0, 240.0 - 4.5 * ROW), "{cell}");

    // 不挨着的两页不说接着；不要表格时没有这些。
    let out = run(
        "tables-back.pdf",
        &pdf,
        json!({"pages": [2, 1], "tables": true}),
    );
    assert!(!out.text.contains("像是接着"), "{}", out.text);
    let out = run("tables-off.pdf", &pdf, json!({"pages": [1]}));
    assert!(out.data["pages"][0].get("tables").is_none());
    assert!(!out.text.contains("| --- |"));
}

/// 旋转 90 度的页：行列照看到的方向，框照 PDF 原来的坐标。
#[test]
fn bounds_on_a_rotated_page() {
    if !engine_image::vision::tables::available() {
        return;
    }
    let mut body = String::from("0 1 -1 0 612 0 cm ");
    table(&mut body, 400.0, &FIRST);
    let page = "/MediaBox [0 0 612 792] /Rotate 90";
    let pdf = raw_pdf("", &[(page, &body)]);
    let out = run(
        "tables-turned.pdf",
        &pdf,
        json!({"pages": [1], "tables": true}),
    );
    let table = &out.data["pages"][0]["tables"][0];
    assert_eq!(grid(table), FIRST, "{}", out.text);
    let cells = table["cells"].as_array().unwrap();
    let cell = cells.iter().find(|c| c["text"] == "903.1").unwrap();
    // (x, y) 画在 (612 - y, x)。
    assert!(near(cell, 612.0 - (400.0 - 4.5 * ROW), 272.0), "{cell}");
}
