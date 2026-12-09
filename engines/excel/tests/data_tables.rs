//! 模拟运算表（`<f t="dataTable" ref=… r1=… r2=…>`）：增删行列时范围和输入格 `r1`、`r2` 照同一套去向挪；
//! 删到输入格的拒绝；输入格没跟着挪（写坏）的输出核对不过。
#![cfg(feature = "samples")]

use engine_excel::edit::{AddCols, AddRows, DeleteCols, DeleteRows, Edit, edit};
use engine_excel::{Error, Open, samples, verify};
use std::io::Read;

const NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const SHEET: &str = "xl/worksheets/sheet1.xml";

fn open() -> Open<'static> {
    Open::new("表.xlsx")
}

fn part(data: &[u8], name: &str) -> String {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).unwrap();
    let mut s = String::new();
    zip.by_name(name).unwrap().read_to_string(&mut s).unwrap();
    s
}

fn n(at: &str, v: &str) -> String {
    format!("<c r=\"{at}\"><v>{v}</v></c>")
}

fn f(at: &str, formula: &str, v: &str) -> String {
    format!("<c r=\"{at}\"><f>{formula}</f><v>{v}</v></c>")
}

/// 一张表「表」：B1、B2 是输入格，E2 = B1*B2；E4:E6 是一维的模拟运算表（输入格 B1），
/// H4:I5 是二维的（行输入 B1、列输入 B2）。
fn book() -> Vec<u8> {
    let rows = [
        format!("<row r=\"1\">{}</row>", n("B1", "2")),
        format!(
            "<row r=\"2\">{}{}</row>",
            n("B2", "3"),
            f("E2", "B1*B2", "6")
        ),
        format!(
            "<row r=\"3\">{}{}{}</row>",
            f("E3", "E2", "6"),
            n("H3", "1"),
            n("I3", "2")
        ),
        format!(
            "<row r=\"4\">{}<c r=\"E4\"><f t=\"dataTable\" ref=\"E4:E6\" dt2D=\"0\" dtr=\"0\" r1=\"B1\"/><v>3</v></c>{}<c r=\"H4\"><f t=\"dataTable\" ref=\"H4:I5\" dt2D=\"1\" dtr=\"1\" r1=\"B1\" r2=\"B2\"/><v>1</v></c><c r=\"I4\"><v>2</v></c></row>",
            n("D4", "1"),
            n("G4", "1")
        ),
        format!(
            "<row r=\"5\">{}{}{}{}</row>",
            n("D5", "2"),
            n("E5", "6"),
            n("H5", "2"),
            n("I5", "4")
        ),
        format!("<row r=\"6\">{}{}</row>", n("D6", "3"), n("E6", "9")),
        format!("<row r=\"8\">{}</row>", n("A8", "8")),
    ];
    let sheet = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><worksheet xmlns=\"{NS}\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheetData>{}</sheetData><pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/></worksheet>",
        rows.concat()
    );
    let workbook = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><workbook xmlns=\"{NS}\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets><sheet name=\"表\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>"
    );
    samples::zipped(&[
        ("[Content_Types].xml", br#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#),
        ("_rels/.rels", br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#),
        ("xl/workbook.xml", workbook.as_bytes()),
        ("xl/_rels/workbook.xml.rels", br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#),
        (SHEET, sheet.as_bytes()),
    ])
}

/// 换掉表部件里的一段（必须有）。
fn swapped(data: &[u8], from: &str, to: &str) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).unwrap();
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).unwrap();
        let mut b = vec![];
        file.read_to_end(&mut b).unwrap();
        let name = file.name().unwrap().to_string();
        if name == SHEET {
            let xml = String::from_utf8(b).unwrap();
            assert!(xml.contains(from), "没有 {from}：{xml}");
            b = xml.replacen(from, to, 1).into_bytes();
        }
        parts.push((name, b));
    }
    let refs: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    samples::zipped(&refs)
}

fn ok(source: &[u8], request: &Edit) -> Vec<u8> {
    let mut out = edit(source, &open(), request).unwrap();
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    out.bytes.take().unwrap()
}

fn refused(source: &[u8], request: &Edit) -> String {
    let out = edit(source, &open(), request).unwrap();
    assert!(out.bytes.is_none());
    out.rejected.join("\n")
}

fn add_row(after: u32) -> Edit {
    Edit {
        add_rows: vec![AddRows {
            sheet: "表".into(),
            after,
            rows: vec![vec!["1".into()]],
        }],
        ..Edit::default()
    }
}

#[test]
fn inputs_move_with_rows_and_columns() {
    let source = book();
    // 最上面加一行：范围和输入格都往下一行
    let out = ok(&source, &add_row(0));
    let xml = part(&out, SHEET);
    assert!(
        xml.contains("ref=\"E5:E7\"") && xml.contains("r1=\"B2\""),
        "{xml}"
    );
    assert!(
        xml.contains("ref=\"H5:I6\"") && xml.contains("r2=\"B3\""),
        "{xml}"
    );
    assert!(!xml.contains("r1=\"B1\""), "{xml}");
    // 输入格没跟着挪：核对不过
    let bad = swapped(&out, "r1=\"B2\"", "r1=\"B1\"");
    assert_eq!(
        verify::compare(&source, &bad, &add_row(0), &open()),
        Err(Error::VerifyFailed)
    );
    // A 列前加一列：输入格往右一列
    let ask = Edit {
        add_cols: vec![AddCols {
            sheet: "表".into(),
            after: String::new(),
            from_row: 1,
            cols: vec![vec!["x".into()]],
        }],
        ..Edit::default()
    };
    let out = ok(&source, &ask);
    let xml = part(&out, SHEET);
    assert!(
        xml.contains("ref=\"F4:F6\"") && xml.contains("r1=\"C1\"") && xml.contains("r2=\"C2\""),
        "{xml}"
    );
    let bad = swapped(&out, "r2=\"C2\"", "r2=\"B2\"");
    assert_eq!(
        verify::compare(&source, &bad, &ask, &open()),
        Err(Error::VerifyFailed)
    );
    // 删下面的行、右边的列：输入格不动
    let out = ok(
        &source,
        &Edit {
            delete_rows: vec![DeleteRows {
                sheet: "表".into(),
                rows: vec![8],
            }],
            delete_cols: vec![DeleteCols {
                sheet: "表".into(),
                cols: vec!["J".into()],
            }],
            ..Edit::default()
        },
    );
    assert!(part(&out, SHEET).contains("r1=\"B1\" r2=\"B2\""));
}

#[test]
fn deleting_an_input_cell_is_refused() {
    let source = book();
    let why = refused(
        &source,
        &Edit {
            delete_rows: vec![DeleteRows {
                sheet: "表".into(),
                rows: vec![1],
            }],
            ..Edit::default()
        },
    );
    assert!(
        why.contains("模拟运算表") && why.contains("输入格 B1"),
        "{why}"
    );
    let why = refused(
        &source,
        &Edit {
            delete_cols: vec![DeleteCols {
                sheet: "表".into(),
                cols: vec!["B".into()],
            }],
            ..Edit::default()
        },
    );
    assert!(
        why.contains("模拟运算表") && why.contains("输入格"),
        "{why}"
    );
}
