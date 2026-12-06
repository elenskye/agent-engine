//! 写入器的单元测试：直接看写出来的 XML（核对另有 `verify::format`，集成测试在 `tests/format.rs`）。
use crate::Open;
use crate::edit::{NewSheet, create};
use crate::format::{CellFormat, ColumnWidth, FormatRequest, Freeze, RowHeight, format};
use std::io::{Cursor, Read};

fn book(rows: &[&[&str]]) -> Vec<u8> {
    create(
        &[NewSheet {
            name: "表".into(),
            rows: rows
                .iter()
                .map(|r| r.iter().map(|s| s.to_string()).collect())
                .collect(),
        }],
        None,
    )
    .unwrap()
    .bytes
    .unwrap()
}

fn part(data: &[u8], name: &str) -> String {
    let mut zip = zip::ZipArchive::new(Cursor::new(data)).unwrap();
    let mut s = String::new();
    zip.by_name(name).unwrap().read_to_string(&mut s).unwrap();
    s
}

fn run(data: &[u8], request: &FormatRequest) -> Vec<u8> {
    let out = format(data, &Open::new("t.xlsx"), request).unwrap();
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    out.bytes.unwrap()
}

fn cells(range: &str, f: impl FnOnce(&mut CellFormat)) -> CellFormat {
    let mut c = CellFormat {
        range: range.into(),
        ..CellFormat::default()
    };
    f(&mut c);
    c
}

#[test]
fn only_the_style_numbers_change_and_values_stay_byte_for_byte() {
    let data = book(&[&["项目", "金额"], &["甲", "0.25"], &["乙", "=B2*2"]]);
    let before = part(&data, "xl/worksheets/sheet1.xml");
    let out = run(
        &data,
        &FormatRequest {
            cells: vec![cells("B2:B3", |c| c.number_format = Some("0.0%".into()))],
            ..FormatRequest::default()
        },
    );
    let after = part(&out, "xl/worksheets/sheet1.xml");
    // 公式和值的字节照旧
    assert!(after.contains("<f>B2*2</f>"), "{after}");
    // 新建的工作簿有 4 种样式，新的是 4 号；只有这两格的开始标签变了
    assert_eq!(
        after,
        before
            .replace("<c r=\"B2\">", "<c r=\"B2\" s=\"4\">")
            .replace("<c r=\"B3\">", "<c r=\"B3\" s=\"4\">")
    );
    // 别的部件按原字节
    assert_eq!(
        part(&out, "xl/workbook.xml"),
        part(&data, "xl/workbook.xml")
    );
}

#[test]
fn bounded_ranges_build_missing_cells_and_rows() {
    let data = book(&[&["a"]]);
    let out = run(
        &data,
        &FormatRequest {
            cells: vec![cells("B2:C3", |c| c.fill = Some("#FFFF00".into()))],
            ..FormatRequest::default()
        },
    );
    let xml = part(&out, "xl/worksheets/sheet1.xml");
    for at in ["B2", "C2", "B3", "C3"] {
        assert!(
            xml.contains(&format!("<c r=\"{at}\" s=\"")),
            "{at} 不在 {xml}"
        );
    }
    assert!(xml.contains("<row r=\"3\">"), "{xml}");
}

#[test]
fn columns_split_and_freeze_writes_the_pane() {
    let data = book(&[&["项目", "金额", "日期"], &["甲", "1", "2026-01-01"]]);
    let out = run(
        &data,
        &FormatRequest {
            columns: vec![ColumnWidth {
                sheet: String::new(),
                cols: "B".into(),
                width: 30.0,
            }],
            rows: vec![RowHeight {
                sheet: String::new(),
                rows: "1".into(),
                height: 28.5,
            }],
            freeze: vec![Freeze {
                sheet: String::new(),
                cell: "B2".into(),
            }],
            ..FormatRequest::default()
        },
    );
    let xml = part(&out, "xl/worksheets/sheet1.xml");
    assert!(
        xml.contains(r#"<col min="2" max="2" width="30" customWidth="1"/>"#),
        "{xml}"
    );
    assert!(xml.contains(r#"<col min="1" max="1""#) && xml.contains(r#"<col min="3" max="3""#));
    assert!(
        xml.contains(r#"<pane xSplit="1" ySplit="1" topLeftCell="B2" activePane="bottomRight" state="frozen"/>"#),
        "{xml}"
    );
    assert!(xml.contains(r#"ht="28.5" customHeight="1""#), "{xml}");
}
