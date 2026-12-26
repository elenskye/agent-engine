//! `image_ocr` 的 `tables`、`barcodes`：生成样本真跑一遍。
#![cfg(all(target_os = "macos", feature = "samples"))]

use std::sync::Once;

use engine_core::Cancel;
use engine_core::call::{LocalHost, Output};
use engine_image::samples::{BARS, PLAIN, RULED};
use engine_image::vision::tables;
use serde_json::{Value, json};

fn call(file: &str, args: Value) -> Output {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        engine_image::samples::write_all(std::path::Path::new("samples/out")).unwrap();
    });
    let mut args = args;
    args["file"] = json!(format!("samples/out/{file}"));
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    engine_image::tools::call("image_ocr", &args, &host.ctx(&cancel)).unwrap()
}

/// 还原成一格一格的字，合并的格子除了左上都是「〃」。
fn grid(table: &Value) -> Vec<Vec<String>> {
    let size = |key: &str| table[key].as_u64().unwrap() as usize;
    let mut out = vec![vec!["缺".to_owned(); size("cols")]; size("rows")];
    for cell in table["cells"].as_array().unwrap() {
        let at = |key: &str| cell[key].as_u64().unwrap() as usize - 1;
        let span = |key: &str| cell[key].as_u64().unwrap_or(1) as usize;
        for row in 0..span("row_span") {
            for col in 0..span("col_span") {
                out[at("row") + row][at("col") + col] = if row + col == 0 {
                    cell["text"].as_str().unwrap().to_owned()
                } else {
                    "〃".into()
                };
            }
        }
    }
    out
}

/// 框的中心。
fn center(b: &Value) -> (i64, i64) {
    let v = |key: &str| b[key].as_i64().unwrap();
    (v("x") + v("w") / 2, v("y") + v("h") / 2)
}

fn near(a: (i64, i64), b: (i64, i64), by: i64) -> bool {
    (a.0 - b.0).abs() <= by && (a.1 - b.1).abs() <= by
}

#[test]
fn ruled_table_with_merged_cells_in_every_pose() {
    // 「上海 2024」那一格（18.2）的中心在图上哪里。
    for (file, at) in [
        ("ocr-table.png", (380, 350)),
        ("ocr-table-mirrored.png", (960 - 380, 350)),
        ("ocr-table-sideways.png", (680 - 350, 380)),
        ("ocr-table-tilted.png", (415, 404)),
        ("ocr-table.heic", (380, 350)),
        ("ocr-frames.gif", (380, 350)),
        ("ocr-table-photo.png", (597, 584)),
    ] {
        let out = call(file, json!({"tables": true}));
        if !tables::available() {
            assert_eq!(out.data["tables_unavailable"], true);
            assert!(out.text.contains("macOS 26") && out.text.contains("18.2"));
            continue;
        }
        let found = out.data["tables"].as_array().unwrap();
        assert_eq!(found.len(), 1, "{file} {}", out.text);
        assert_eq!(grid(&found[0]), RULED, "{file} {}", out.text);
        assert_eq!(found[0]["missed"], json!([]), "{file}");
        let cells = found[0]["cells"].as_array().unwrap();
        let cell = cells.iter().find(|c| c["text"] == "18.2").unwrap();
        assert!(near(center(&cell["box"]), at, 25), "{file} {}", cell["box"]);
        // 表里的行不在文字里重复，`lines` 里照旧都有；表外的照旧单列。
        assert_eq!(out.text.matches("18.2").count(), 1, "{file} {}", out.text);
        assert!(out.text.contains("| 上海 | 18.2 |  | -1.6% |"), "{file}");
        assert!(out.text.contains("虚构"), "{file} {}", out.text);
        let lines = out.data["lines"].as_array().unwrap();
        assert!(lines.iter().any(|l| l["text"] == "18.2"), "{file}");
    }
}

#[test]
fn tables_without_vertical_lines() {
    if !tables::available() {
        return;
    }
    for file in ["ocr-table-plain.png", "ocr-table-rules.png"] {
        let out = call(file, json!({"tables": true}));
        let found = out.data["tables"].as_array().unwrap();
        assert_eq!(found.len(), 1, "{file} {}", out.text);
        assert_eq!(grid(&found[0]), PLAIN, "{file} {}", out.text);
    }
}

#[test]
fn nothing_changes_without_the_parameters() {
    let plain = call("ocr-table.png", json!({}));
    let off = call("ocr-table.png", json!({"tables": false, "barcodes": false}));
    assert_eq!((&plain.text, &plain.data), (&off.text, &off.data));
    for key in ["tables", "tables_unavailable", "barcodes"] {
        assert!(plain.data.get(key).is_none());
    }
    // 另要的两样只加字段，行一字不变。
    let both = call("ocr-table.png", json!({"tables": true, "barcodes": true}));
    assert_eq!(both.data["lines"], plain.data["lines"]);
    assert_eq!(both.data["barcodes"], json!([]));
    assert!(both.text.starts_with("没有认出条码、二维码。\n"));
    let none = call("ocr-text.png", json!({"tables": true}));
    if tables::available() {
        assert_eq!(none.data["tables"], json!([]));
        assert!(
            none.text.starts_with("没有认出表格。\n[1] HELLO"),
            "{}",
            none.text
        );
    }
}

#[test]
fn tables_and_codes_survive_paging_and_cropping() {
    if !tables::available() {
        return;
    }
    let area = json!({"x": 60, "y": 120, "w": 860, "h": 400});
    let out = call("ocr-table.png", json!({"tables": true, "box": area}));
    let table = &out.data["tables"][0];
    assert_eq!(grid(table), RULED, "{}", out.text);
    assert!(
        near(center(&table["box"]), (480, 320), 12),
        "{}",
        table["box"]
    );

    // 分几次取，每张表、每个码只出现一次，行一行不少。
    let whole = call("ocr-frames.gif", json!({"tables": true, "barcodes": true}));
    assert_eq!(whole.data["barcodes"].as_array().unwrap().len(), 1);
    let (mut tables, mut codes, mut lines) = (0, 0, Vec::new());
    let mut after = Value::Null;
    loop {
        let mut args = json!({"tables": true, "barcodes": true, "max_chars": 500});
        if !after.is_null() {
            args["after"] = after;
        }
        let page = call("ocr-frames.gif", args);
        tables += page.data["tables"].as_array().unwrap().len();
        codes += page.data["barcodes"].as_array().map_or(0, Vec::len);
        lines.extend(page.data["lines"].as_array().unwrap().clone());
        let Some(next) = page.next else { break };
        after = next["after"].clone();
    }
    assert_eq!((tables, codes), (1, 1));
    assert_eq!(json!(lines), whole.data["lines"]);
}

/// 种类、内容、框的中心。
type Code = (String, String, (i64, i64));

fn codes(file: &str) -> (Output, Vec<Code>) {
    let out = call(file, json!({"barcodes": true}));
    let codes = out.data["barcodes"].as_array().unwrap();
    let list = codes
        .iter()
        .map(|c| {
            let text = c["text"].as_str().or(c["hex"].as_str()).unwrap_or("?");
            let kind = c["type"].as_str().unwrap();
            (kind.to_owned(), text.to_owned(), center(&c["box"]))
        })
        .collect();
    (out, list)
}

const SQUARE: [(&str, &str, (i64, i64)); 6] = [
    ("QR", "https://example.com/a?b=1", (168, 168)),
    ("QR", "00 01 02 ff fe 80 81 9f 00 c3", (452, 152)),
    ("QR", "你好，世界", (728, 168)),
    ("Aztec", "AZTEC 42", (995, 175)),
    ("PDF417", "PDF417 test", (274, 396)),
    ("Data Matrix", "123456", (680, 420)),
];

fn has(found: &[Code], want: &(&str, &str, (i64, i64)), by: i64) -> bool {
    found
        .iter()
        .any(|(kind, text, at)| kind == want.0 && text == want.1 && near(*at, want.2, by))
}

#[test]
fn square_codes_upright_mirrored_and_tilted() {
    let (out, found) = codes("ocr-codes.png");
    assert_eq!(found.len(), 6, "{}", out.text);
    for want in &SQUARE {
        assert!(has(&found, want, 12), "{want:?} {}", out.text);
    }
    assert!(out.text.contains("网址没有打开"));
    assert!(
        out.text
            .contains("- QR（上部偏左）　https://example.com/a?b=1\n")
    );
    assert!(out.text.contains("[二进制 10 字节] 00 01 02 ff fe 80"));
    let binary = &out.data["barcodes"].as_array().unwrap()[..];
    let binary = binary.iter().find(|c| c["bytes"] == 10).unwrap();
    assert!(binary.get("text").is_none());

    let (out, found) = codes("ocr-codes-mirrored.png");
    for (kind, text, (x, y)) in SQUARE {
        assert!(
            has(&found, &(kind, text, (1200 - x, y)), 12),
            "{kind} {}",
            out.text
        );
    }
    // 歪着的 Data Matrix 系统认不出，别的都在。
    let (out, found) = codes("ocr-codes-tilted.png");
    let (sin, cos) = 30f64.to_radians().sin_cos();
    for (kind, text, (x, y)) in &SQUARE[..5] {
        let (x, y) = (*x as f64, *y as f64);
        let at = (330.0 + x * cos - y * sin, 40.0 + x * sin + y * cos);
        let at = (at.0 as i64, at.1 as i64);
        assert!(has(&found, &(kind, text, at), 15), "{kind} {}", out.text);
    }
}

#[test]
fn bar_codes_of_every_common_kind() {
    let (out, found) = codes("ocr-codes-bars.png");
    assert_eq!(found.len(), BARS.len(), "{}", out.text);
    for (kind, text, _) in BARS {
        assert!(
            found.iter().any(|c| c.0 == kind && c.1 == text),
            "{kind} {}",
            out.text
        );
    }
}

#[test]
fn small_codes_in_long_and_large_images() {
    let link = "https://example.com/a?b=1";
    let (out, found) = codes("ocr-codes-long.png");
    assert_eq!(found.len(), 2, "{}", out.text);
    assert!(has(&found, &("QR", "你好，世界", (874, 3054)), 5));
    assert!(has(&found, &("QR", link, (854, 8754)), 5));
    let (out, found) = codes("ocr-codes-large.png");
    assert_eq!(found.len(), 2, "{}", out.text);
    assert!(has(&found, &("QR", link, (4637, 3337)), 5));
    assert!(has(&found, &(BARS[0].0, BARS[0].1, (2095, 1530)), 5));
}

#[test]
fn codes_in_heic_and_the_first_frame() {
    let link = "https://example.com/a?b=1";
    // 小图贴在 (700, 0)，码在小图里从 (120, 10) 起，100 见方。
    for file in ["ocr-frames.gif", "ocr-table.heic"] {
        let (out, found) = codes(file);
        assert_eq!(found.len(), 1, "{file} {}", out.text);
        assert!(
            has(&found, &("QR", link, (870, 60)), 5),
            "{file} {}",
            out.text
        );
    }
    let area = json!({"x": 780, "y": 0, "w": 180, "h": 130});
    let out = call("ocr-frames.gif", json!({"barcodes": true, "box": area}));
    let code = &out.data["barcodes"][0];
    assert_eq!(code["text"], link);
    assert!(near(center(&code["box"]), (870, 60), 5), "{code}");
}
