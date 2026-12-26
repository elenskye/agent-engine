//! 跨几张表的引用（三维引用，`SUM('一 月:三月'!C5)`、`SUM(二:三月!B2)`）：跨度外的表增删行列放行，三维引用
//! 逐字不变、别的引用照常挪；跨度里的表（含两头）增删行列也不跟着挪、只提醒；改表那边（挪表改了跨度）照旧拒绝。
#![cfg(feature = "samples")]

mod common;
use common::zip::part_text as part;
use engine_excel::edit::{AddCols, AddRows, DeleteCols, DeleteRows, Edit, NewSheet, create, edit};
use engine_excel::sheets::{MoveSheet, SheetEdit};
use engine_excel::{Book, Open, verify};
use std::io::Read;

fn open() -> Open<'static> {
    Open::new("表.xlsx")
}

/// 换掉包里的一个部件。
fn repacked(bytes: &[u8], name: &str, text: &str) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let mut b = vec![];
        f.read_to_end(&mut b).unwrap();
        let n = f.name().unwrap().to_string();
        if n == name {
            b = text.as_bytes().to_vec();
        }
        parts.push((n, b));
    }
    let refs: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    engine_excel::samples::zipped(&refs)
}

const OUT: &str = "外";
const SUMMARY: &str = "汇总";

/// 五张表「一 月」「二」「三月」「外」「汇总」，各 6×3 个数；「汇总」A8、B8、C8 和「外」A8 写公式。
fn book() -> Vec<u8> {
    let rows: Vec<Vec<String>> = (1..=6)
        .map(|r| (1..=3).map(|c| (r * 10 + c).to_string()).collect())
        .collect();
    let mut sheets: Vec<NewSheet> = ["一 月", "二", "三月", OUT, SUMMARY]
        .iter()
        .map(|n| NewSheet {
            name: n.to_string(),
            rows: rows.clone(),
        })
        .collect();
    sheets[4].rows.push(vec![
        "=SUM('一 月:三月'!C5)".into(),
        "=SUM(二:三月!B2)+B3".into(),
        "=A5+外!B6".into(),
    ]);
    sheets[3].rows.push(vec!["=SUM(二:三月!A1:A6)+A2".into()]);
    let made = create(&sheets, None).unwrap();
    made.bytes.unwrap()
}

fn formula(bytes: &[u8], sheet: &str, col: u32, row: u32) -> Option<String> {
    Book::open(bytes, &open())
        .unwrap()
        .sheet(sheet)
        .unwrap()
        .cell(col, row)
        .and_then(|c| c.formula.clone())
}

fn ok(source: &[u8], request: &Edit) -> Vec<u8> {
    let mut out = edit(source, &open(), request).unwrap();
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    let bytes = out.bytes.take().unwrap();
    assert_eq!(verify::compare(source, &bytes, request, &open()), Ok(()));
    bytes
}

fn add_row(sheet: &str, after: u32) -> Edit {
    Edit {
        add_rows: vec![AddRows {
            sheet: sheet.into(),
            after,
            rows: vec![vec!["1".into()]],
        }],
        ..Edit::default()
    }
}

#[test]
fn sheets_outside_every_span_take_rows_and_columns() {
    let source = book();
    assert_eq!(
        formula(&source, SUMMARY, 1, 7).as_deref(),
        Some("SUM('一 月:三月'!C5)")
    );
    // 在「汇总」上面加一行：三维引用不动，本表的 B3、A5 跟着挪
    let out = ok(&source, &add_row(SUMMARY, 1));
    assert_eq!(
        formula(&out, SUMMARY, 1, 8).as_deref(),
        Some("SUM('一 月:三月'!C5)")
    );
    assert_eq!(
        formula(&out, SUMMARY, 2, 8).as_deref(),
        Some("SUM(二:三月!B2)+B4")
    );
    assert_eq!(formula(&out, SUMMARY, 3, 8).as_deref(), Some("A6+外!B6"));
    // 三维引用被挪了（写坏）：核对不过
    let sheet = (1..=5)
        .map(|i| format!("xl/worksheets/sheet{i}.xml"))
        .find(|p| part(&out, p).contains("SUM(二:三月!B2)+B4"))
        .unwrap();
    let bad = repacked(
        &out,
        &sheet,
        &part(&out, &sheet).replace("SUM(二:三月!B2)+B4", "SUM(二:三月!B3)+B4"),
    );
    assert_eq!(
        verify::compare(&source, &bad, &add_row(SUMMARY, 1), &open()),
        Err(engine_excel::Error::VerifyFailed)
    );
    // 在「外」左边加一列：「汇总」里点「外」的引用跟着挪，三维引用不动
    let out = ok(
        &source,
        &Edit {
            add_cols: vec![AddCols {
                sheet: OUT.into(),
                after: String::new(),
                from_row: 1,
                cols: vec![vec!["x".into()]],
            }],
            ..Edit::default()
        },
    );
    assert_eq!(formula(&out, SUMMARY, 3, 7).as_deref(), Some("A5+外!C6"));
    assert_eq!(
        formula(&out, OUT, 2, 7).as_deref(),
        Some("SUM(二:三月!A1:A6)+B2")
    );
    // 删「汇总」的列、「外」的行也行
    ok(
        &source,
        &Edit {
            delete_cols: vec![DeleteCols {
                sheet: SUMMARY.into(),
                cols: vec!["D".into()],
            }],
            delete_rows: vec![DeleteRows {
                sheet: OUT.into(),
                rows: vec![3],
            }],
            ..Edit::default()
        },
    );
}

/// 跨度里的表（两头和中间）增删行列：三维引用照 Excel 不跟着一张表挪（`formula::SpanEdit::Stays`），会错位的提醒；
/// 核对不许它被挪。
#[test]
fn sheets_inside_a_span_leave_the_reference_and_warn() {
    let source = book();
    for sheet in ["一 月", "二", "三月"] {
        let request = add_row(sheet, 2);
        let mut out = edit(&source, &open(), &request).unwrap();
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        let warned = out.warnings.join("\n");
        assert!(
            warned.contains("表「汇总」A7（一 月:三月!C5）")
                && warned.contains(&format!("包含增删行列的表「{sheet}」")),
            "{warned}"
        );
        // `二:三月!B2` 在插入位置上面，不受影响；A1:A6 会错位（不包含「一 月」）
        assert!(!warned.contains("B7"), "{warned}");
        assert_eq!(warned.contains("外"), sheet != "一 月", "{warned}");
        let bytes = out.bytes.take().unwrap();
        assert_eq!(
            formula(&bytes, SUMMARY, 1, 7).as_deref(),
            Some("SUM('一 月:三月'!C5)")
        );
        assert_eq!(
            formula(&bytes, OUT, 1, 7).as_deref(),
            Some("SUM(二:三月!A1:A6)+A2")
        );
        let bad = repacked_sheet(&bytes, "'一 月:三月'!C5", "'一 月:三月'!C6");
        assert_eq!(
            verify::compare(&source, &bad, &request, &open()),
            Err(engine_excel::Error::VerifyFailed)
        );
        let bad = repacked_sheet(&bytes, "二:三月!A1:A6", "二:三月!A1:A7");
        assert_eq!(
            verify::compare(&source, &bad, &request, &open()),
            Err(engine_excel::Error::VerifyFailed)
        );
    }
    // 删列、同一批里几张表都动
    let request = Edit {
        delete_cols: vec![DeleteCols {
            sheet: "三月".into(),
            cols: vec!["A".into()],
        }],
        delete_rows: vec![DeleteRows {
            sheet: "一 月".into(),
            rows: vec![1],
        }],
        ..Edit::default()
    };
    let out = ok(&source, &request);
    assert_eq!(
        formula(&out, SUMMARY, 2, 7).as_deref(),
        Some("SUM(二:三月!B2)+B3")
    );
}

/// 换掉写着 `from` 的那张表里的字。
fn repacked_sheet(bytes: &[u8], from: &str, to: &str) -> Vec<u8> {
    let sheet = (1..=5)
        .map(|i| format!("xl/worksheets/sheet{i}.xml"))
        .find(|p| part(bytes, p).contains(from))
        .unwrap();
    repacked(bytes, &sheet, &part(bytes, &sheet).replace(from, to))
}

#[test]
fn sheet_moves_that_change_a_span_stay_refused() {
    let source = book();
    // 把「外」挪进「一 月」和「三月」之间：跨度包含的表变了，照旧拒绝
    let req = SheetEdit {
        moves: vec![MoveSheet {
            sheet: OUT.into(),
            to: 2,
        }],
        ..SheetEdit::default()
    };
    let out = engine_excel::sheets::edit(&source, &open(), &req).unwrap();
    assert!(out.bytes.is_none(), "{:?}", out.preview);
    assert!(
        out.rejected.join("\n").contains("跨几张表"),
        "{:?}",
        out.rejected
    );
}
