//! 交给真 Excel（`docs/decisions.md`「借本机 Excel」）：复制带对象的表、同一张表一批里加行又删列。
//! 引擎写出的文件原样交给 Excel 打开、另存（`office::saved_as_is`）；要修复就卡在修复框上、到时限报错。
//! 打得开再读 Excel 存回的那份：复制出来的图指着新表、表格对象改了名、备注在、图片在、合计算对。
//! 一共开 Excel 3 次。要装着 Excel，标 `#[ignore]`，跑之前问站主，串行：
//! `cargo test -p engine-excel --features samples --test office_wrap -- --ignored --test-threads=1`
//!
//! 只从 Excel 存过的 `samples/fixed/gallery.xlsx` 和引擎新建的表起步（规矩见 `tests/office.rs` 开头）。

#![cfg(all(target_os = "macos", feature = "samples"))]

use engine_core::Cancel;
use engine_core::call::{AttachmentContent, LocalHost};
use engine_excel::edit::{NewSheet, create};
use engine_excel::sheets::{CopySheet, SheetEdit, edit};
use engine_excel::{Book, Open, Value as Cell};
use serde_json::{Value, json};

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

/// 改的工具（不借 Excel）：整批要过，附件存成 `DIR/<file>`，交回路径。
fn step(name: &str, args: Value, file: &str) -> String {
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    let mut out = engine_excel::tools::call(name, &args, &host.ctx(&cancel))
        .unwrap_or_else(|e| panic!("{name}: {e:?}"));
    assert_eq!(out.data["rejected"], json!([]), "{name}: {}", out.text);
    let att = out
        .attachments
        .pop()
        .unwrap_or_else(|| panic!("{name} 没交文件：{}", out.text));
    let AttachmentContent::Bytes(bytes) = att.content else {
        panic!("{name}：附件不是字节")
    };
    let path = format!("{DIR}/{file}");
    std::fs::write(&path, bytes).unwrap();
    path
}

fn copy(sheet: &str, name: &str) -> SheetEdit {
    SheetEdit {
        copy: vec![CopySheet {
            sheet: sheet.into(),
            name: name.into(),
            after: None,
        }],
        ..SheetEdit::default()
    }
}

/// 交给 Excel 打开、另存，读回存过的那份。
fn through_excel(bytes: &[u8], what: &str) -> Book {
    let saved = engine_excel::office::saved_as_is(bytes, "xlsx")
        .unwrap_or_else(|e| panic!("{what}：Excel 打不开（看屏幕上有没有修复框）：{e}"));
    std::fs::write(format!("{DIR}/wrap-{what}-excel.xlsx"), &saved).unwrap();
    Book::open(&saved, &Open::new("x.xlsx")).unwrap()
}

fn number(book: &Book, sheet: &str, col: u32, row: u32) -> f64 {
    match book.sheet(sheet).unwrap().cell(col, row).map(|c| &c.value) {
        Some(Cell::Number(x)) => *x,
        other => panic!("「{sheet}」({col},{row}) 不是数：{other:?}"),
    }
}

/// 一张表上的图：每个系列的 (名字, 分类, 值) 引用连起来。
fn chart_refs(book: &Book, sheet: &str) -> Vec<String> {
    let o = book.outline_sheet(sheet).unwrap();
    o.charts
        .iter()
        .filter(|c| c.sheet == sheet)
        .map(|c| {
            c.series
                .iter()
                .map(|s| format!("{:?} {:?} {:?}", s.name_ref, s.categories, s.values))
                .collect::<Vec<_>>()
                .join(" | ")
        })
        .collect()
}

fn images(book: &Book, sheet: &str) -> usize {
    let o = book.outline_sheet(sheet).unwrap();
    o.images.iter().filter(|i| i.sheet == sheet).count()
}

#[test]
#[ignore]
fn copied_gallery_sheet_opens_in_excel() {
    std::fs::create_dir_all(DIR).unwrap();
    let src = std::fs::read("samples/fixed/gallery.xlsx").unwrap();
    let out = edit(&src, &Open::new("gallery.xlsx"), &copy("月度", "月度 副本")).unwrap();
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    let ours = out.bytes.unwrap();
    std::fs::write(format!("{DIR}/wrap-gallery.xlsx"), &ours).unwrap();

    let book = through_excel(&ours, "gallery");
    let (old, new) = (chart_refs(&book, "月度"), chart_refs(&book, "月度 副本"));
    assert_eq!(old.len(), 3, "{old:?}");
    assert_eq!(new.len(), old.len(), "{new:?}");
    for refs in &new {
        assert!(refs.contains("月度 副本'!"), "{refs}");
        assert!(!refs.contains("\"月度!"), "{refs}");
    }
    assert!(images(&book, "月度") > 0);
    assert_eq!(images(&book, "月度 副本"), images(&book, "月度"));
}

#[test]
#[ignore]
fn copied_sheet_with_table_note_and_chart_opens_in_excel() {
    std::fs::create_dir_all(DIR).unwrap();
    let start = create(
        &[sheet(
            "销售",
            &[
                &["品名", "单价", "数量", "金额", "", "合计"],
                &["苹果", "3", "4", "=B2*C2"],
                &["梨", "5", "2", "=B3*C3"],
                &["桃", "4", "5", "=B4*C4"],
            ],
        )],
        None,
    )
    .unwrap()
    .bytes
    .unwrap();
    let p0 = format!("{DIR}/wrap-objects-0.xlsx");
    std::fs::write(&p0, start).unwrap();
    // 先建表格对象，再写用到它的合计（F2）
    let p1 = step(
        "excel_table",
        json!({ "file": p0, "ops": [{ "action": "add_table", "sheet": "销售", "range": "A1:D4", "name": "明细" }] }),
        "wrap-objects-1.xlsx",
    );
    let p2 = step(
        "excel_edit",
        json!({
            "file": p1,
            "ops": [
                { "action": "set_cell", "sheet": "销售", "cell": "F2", "value": "=SUM(明细[金额])" },
                { "action": "set_note", "sheet": "销售", "cell": "A2", "text": "当季" }
            ]
        }),
        "wrap-objects-2.xlsx",
    );
    let p3 = step(
        "excel_chart",
        json!({ "file": p2, "edits": [{ "action": "add", "sheet": "销售", "chart": { "type": "column", "data": "A1:D4", "title": "金额" } }] }),
        "wrap-objects-3.xlsx",
    );
    let p4 = step(
        "excel_sheet",
        json!({ "file": p3, "copy": [{ "sheet": "销售", "name": "销售 副本" }] }),
        "wrap-objects-4.xlsx",
    );

    let book = through_excel(&std::fs::read(&p4).unwrap(), "objects");
    let tables: Vec<(String, String)> = book
        .tables()
        .iter()
        .map(|t| (t.sheet.clone(), t.display_name.clone()))
        .collect();
    assert!(
        tables.contains(&("销售 副本".into(), "明细2".into())),
        "{tables:?}"
    );
    let f = book
        .sheet("销售 副本")
        .unwrap()
        .cell(6, 2)
        .and_then(|c| c.formula.clone())
        .unwrap();
    assert!(f.contains("明细2[金额]"), "{f}");
    assert_eq!(number(&book, "销售 副本", 6, 2), 42.0);
    let notes = |s: &str| {
        serde_json::to_value(book.outline_sheet(s).unwrap()).unwrap()["sheets"][0]["counts"]
            ["notes"]
            .clone()
    };
    assert_eq!(notes("销售 副本"), json!(1));
    let refs = chart_refs(&book, "销售 副本");
    assert_eq!(refs.len(), 1, "{refs:?}");
    assert!(refs[0].contains("销售 副本'!"), "{}", refs[0]);
}

#[test]
#[ignore]
fn rows_and_columns_in_one_batch_open_in_excel() {
    std::fs::create_dir_all(DIR).unwrap();
    let start = create(
        &[sheet(
            "两向",
            &[
                &["项目", "备注", "金额"],
                &["a", "x", "10"],
                &["b", "y", "20"],
                &["合计", "", "=SUM(C2:C3)"],
            ],
        )],
        None,
    )
    .unwrap()
    .bytes
    .unwrap();
    let p0 = format!("{DIR}/wrap-both-0.xlsx");
    std::fs::write(&p0, start).unwrap();
    let p1 = step(
        "excel_edit",
        json!({
            "file": p0,
            "ops": [
                { "action": "set_cell", "sheet": "两向", "cell": "A2", "value": "甲" },
                { "action": "add_rows", "sheet": "两向", "after_row": 3, "data": [["c", "", "30"]] },
                { "action": "delete_cols", "sheet": "两向", "columns": ["B"] }
            ]
        }),
        "wrap-both-1.xlsx",
    );
    let book = through_excel(&std::fs::read(&p1).unwrap(), "both");
    assert_eq!(number(&book, "两向", 2, 5), 60.0);
    let s = book.sheet("两向").unwrap();
    assert_eq!(
        s.cell(2, 5).and_then(|c| c.formula.clone()).as_deref(),
        Some("SUM(B2:B4)")
    );
    assert_eq!(
        s.cell(1, 2).map(|c| c.value.clone()),
        Some(Cell::Text("甲".into()))
    );
}
