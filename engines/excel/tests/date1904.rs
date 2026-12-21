//! 1904 年起算的工作簿（`docs/design.md` §8.9）：同一份流水各存一份 1900、1904 起算的，
//! 比日期、写日期的工具跑同一个请求，结果（读到的、筛出的、排序、写进去读回的、透视缓存）两份一样；
//! 写进文件的序号照各自的起算（1904 的少 1462）。
#![cfg(feature = "samples")]

mod common;
use common::zip::part_text as part;
use engine_core::Cancel;
use engine_core::call::{AttachmentContent, LocalHost, Output};
use serde_json::{Value, json};
use std::path::PathBuf;

const SHIFT: f64 = 1462.0;

/// 两份文件：(1900 的, 1904 的)，同名放在两个文件夹里，结果里的文件名也一样。每次调用一个新文件夹
/// （几个测试并行，共用一份会边写边读）。
fn files() -> (PathBuf, PathBuf) {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("engine-excel-1904-{}-{n}", std::process::id()));
    let a = root.join("a").join("账.xlsx");
    let b = root.join("b").join("账.xlsx");
    for (p, bytes) in [
        (&a, engine_excel::samples::ledger_xlsx()),
        (&b, engine_excel::samples::date1904_ledger_xlsx()),
    ] {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }
    (a, b)
}

fn call(name: &str, file: &std::path::Path, mut args: Value) -> Output {
    args["file"] = json!(file.to_str().unwrap());
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    let toolkit = engine_excel::tools::toolkit_for(engine_excel::tools::Settings {
        office: engine_excel::Office::Fake,
        ..Default::default()
    });
    toolkit
        .call(name, &args, &host.ctx(&cancel))
        .unwrap_or_else(|e| panic!("{name} {args}: {e:?}"))
}

/// 两份跑同一个请求，文字和结构化结果一样；交回 (1900 的, 1904 的)。
fn both(name: &str, args: Value) -> (Output, Output) {
    let (a, b) = files();
    let (x, y) = (call(name, &a, args.clone()), call(name, &b, args));
    assert_eq!(x.text, y.text, "{name} 的文字两份不一样");
    assert_eq!(x.data, y.data, "{name} 的结果两份不一样");
    (x, y)
}

fn bytes(out: &Output) -> Vec<u8> {
    match out.attachments.first().map(|a| &a.content) {
        Some(AttachmentContent::Bytes(b)) => b.clone(),
        _ => panic!("应交回附件"),
    }
}

/// 名字里带 `like` 的部件，按名字排好连起来。
fn parts_like(out: &Output, like: &str) -> String {
    let b = bytes(out);
    let zip = zip::ZipArchive::new(std::io::Cursor::new(&b[..])).unwrap();
    let mut names: Vec<String> = zip
        .file_names()
        .filter_map(|n| n.ok().map(|n| n.into_owned()))
        .filter(|n| n.contains(like) && n.ends_with(".xml"))
        .collect();
    names.sort();
    names
        .iter()
        .map(|n| part(&b, n))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 两份交回的文件各读一遍（整张「流水」），读到的一样。
fn read_back(x: &Output, y: &Output) -> String {
    // 两个测试同时跑、同一个进程号：各用各的文件夹，不然会读到对方写的。
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let root = std::env::temp_dir().join(format!(
        "engine-excel-1904-out-{}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let (a, b) = (
        root.join("a").join("账.xlsx"),
        root.join("b").join("账.xlsx"),
    );
    for (p, out) in [(&a, x), (&b, y)] {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes(out)).unwrap();
    }
    let args = json!({ "sheet": "流水" });
    let (ra, rb) = (
        call("excel_read", &a, args.clone()),
        call("excel_read", &b, args),
    );
    assert_eq!(ra.text, rb.text);
    ra.text
}

/// 某个属性里的数（如 `<customFilter operator="greaterThanOrEqual" val="46023"/>` 的 val）。
fn numbers_in(xml: &str, open: &str, close: &str) -> Vec<f64> {
    let mut out = vec![];
    let mut rest = xml;
    while let Some(i) = rest.find(open) {
        rest = &rest[i + open.len()..];
        let end = rest.find(close).unwrap();
        if let Ok(x) = rest[..end].trim().parse::<f64>() {
            out.push(x);
        }
        rest = &rest[end..];
    }
    out
}

fn shifted(a: &[f64], b: &[f64]) {
    assert!(!a.is_empty(), "没找到要比的序号");
    assert_eq!(a.len(), b.len());
    for (x, y) in a.iter().zip(b) {
        assert_eq!(*x - SHIFT, *y, "1904 的序号应少 1462");
    }
}

#[test]
fn reading_and_finding_dates_agree() {
    let (x, _) = both("excel_read", json!({ "sheet": "流水" }));
    assert!(x.text.contains("2025-11-03"), "{}", x.text);
    for (op, value) in [
        (">=", "2026-01-01"),
        ("=", "2026-02-14"),
        ("<", "2025-12-20"),
    ] {
        let (x, _) = both(
            "excel_read",
            json!({ "sheet": "流水", "where": [{ "column": "日期", "op": op, "value": value }] }),
        );
        assert!(!x.text.is_empty());
    }
    both("excel_find", json!({ "query": "2026-02-14" }));
    both("excel_outline", json!({}));
}

#[test]
fn filters_validations_and_rules_store_the_files_own_serials() {
    let (x, y) = both(
        "excel_format",
        json!({
            "validation": [{ "sheet": "流水", "range": "A2:A40", "type": "date", "operator": ">=", "value": "2025-01-01" }],
            "conditional": [
                {
                    "sheet": "流水",
                    "range": "A2:A13",
                    "type": "cell",
                    "operator": "<",
                    "value": "2026-01-01",
                    "bold": true
                }
            ],
            "ops": [
                {
                    "action": "filter",
                    "sheet": "流水",
                    "range": "A1:E13",
                    "where": [{ "column": "日期", "op": ">=", "value": "2026-01-01" }]
                }
            ]
        }),
    );
    let back = read_back(&x, &y);
    assert!(back.contains("隐藏"), "{back}");
    let (a, b) = (
        part(&bytes(&x), "xl/worksheets/sheet1.xml"),
        part(&bytes(&y), "xl/worksheets/sheet1.xml"),
    );
    shifted(
        &numbers_in(&a, "val=\"", "\""),
        &numbers_in(&b, "val=\"", "\""),
    );
    shifted(
        &numbers_in(&a, "<formula1>", "</formula1>"),
        &numbers_in(&b, "<formula1>", "</formula1>"),
    );
    // 条件格式按格子的值比时，日期样子的值也写成各自起算的序号。
    shifted(
        &numbers_in(&a, "<formula>", "</formula>"),
        &numbers_in(&b, "<formula>", "</formula>"),
    );
    assert!(a.contains("<formula>46023</formula>"), "{a}");
}

#[test]
fn sorting_and_writing_dates_agree() {
    let (x, y) = both(
        "excel_edit",
        json!({ "ops": [{ "action": "sort", "sheet": "流水", "range": "A1:E13", "by": [{ "column": "日期", "descending": true }] }] }),
    );
    let back = read_back(&x, &y);
    let first = back.lines().find(|l| l.starts_with("2：")).unwrap();
    assert!(first.contains("2026-04-28"), "{back}");

    let (x, y) = both(
        "excel_edit",
        json!({
            "ops": [
                { "action": "set_cell", "sheet": "流水", "cell": "A2", "value": "2026-06-01" },
                {
                    "action": "add_rows",
                    "sheet": "流水",
                    "after_row": 13,
                    "data": [["2026-05-02", "华南", "梨", "4", "100"]]
                }
            ]
        }),
    );
    let back = read_back(&x, &y);
    assert!(
        back.contains("2026-06-01") && back.contains("2026-05-02"),
        "{back}"
    );
    let (a, b) = (
        part(&bytes(&x), "xl/worksheets/sheet1.xml"),
        part(&bytes(&y), "xl/worksheets/sheet1.xml"),
    );
    let serials = |xml: &str| {
        ["A2", "A14"]
            .iter()
            .map(|c| {
                let at = xml.find(&format!("r=\"{c}\"")).unwrap();
                numbers_in(&xml[at..], "<v>", "</v>")[0]
            })
            .collect::<Vec<_>>()
    };
    shifted(&serials(&a), &serials(&b));
}

#[test]
fn pivots_on_dates_agree() {
    let (x, y) = both(
        "excel_table",
        json!({ "add_pivots": [{
            "source": "流水!A1:E13", "name": "月度", "rows": ["日期"], "columns": ["地区"],
            "values": [{ "field": "金额" }],
            "group": [{ "field": "日期", "by": ["years", "months"] }]
        }] }),
    );
    let (a, b) = (
        parts_like(&x, "pivotCacheDefinition"),
        parts_like(&y, "pivotCacheDefinition"),
    );
    assert!(a.contains("minDate=\"2025-11-03T00:00:00\""), "{a}");
    assert_eq!(
        a, b,
        "透视缓存两份应一样（缓存里的日期写成年月日，和起算无关）"
    );
    assert_eq!(
        parts_like(&x, "pivotCacheRecords"),
        parts_like(&y, "pivotCacheRecords")
    );

    both(
        "excel_table",
        json!({ "add_pivots": [{
            "source": "流水区", "rows": ["产品"], "values": [{ "field": "金额" }],
            "filters": [{ "field": "日期", "value": "2026-02-14" }]
        }] }),
    );
}
