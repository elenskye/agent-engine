//! 超链接位置（`hyperlink@location`）里的结构化引用：改表格对象名、删表格对象（`excel_table`）、改列名
//! （`excel_edit` 改表头格子）时跟着改；删被它用到的列拒绝；写坏（没跟着改）的输出核对不过。
#![cfg(feature = "samples")]

use engine_excel::edit::{Change, DeleteCols, Edit, edit};
use engine_excel::table::{TableRequest, table};
use engine_excel::{Error, Open, samples, verify};
use serde_json::json;
use std::io::Read as _;

const SUMMARY: &str = "xl/worksheets/sheet3.xml";

fn open() -> Open<'static> {
    Open::new("表.xlsx")
}

fn part(bytes: &[u8], name: &str) -> String {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut out = String::new();
    zip.by_name(name).unwrap().read_to_string(&mut out).unwrap();
    out
}

/// 换掉 `name` 部件里的一段（别的照抄）。
fn swapped(bytes: &[u8], name: &str, from: &str, to: &str) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let mut b = vec![];
        f.read_to_end(&mut b).unwrap();
        let n = f.name().unwrap().to_string();
        if n == name {
            let t = String::from_utf8(b).unwrap();
            assert!(t.contains(from), "{name} 里没有 {from}");
            b = t.replacen(from, to, 1).into_bytes();
        }
        parts.push((n, b));
    }
    let refs: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    samples::zipped(&refs)
}

/// 流水样本，「汇总」H2 上一个超链接，位置是 `订单[金额]`。
fn linked() -> Vec<u8> {
    let source = samples::ledger_xlsx();
    assert!(part(&source, SUMMARY).contains("<sheetData>"));
    swapped(
        &source,
        SUMMARY,
        "</sheetData>",
        "</sheetData><hyperlinks><hyperlink ref=\"H2\" location=\"订单[金额]\" display=\"看金额\"/></hyperlinks>",
    )
}

fn table_req(v: serde_json::Value) -> TableRequest {
    serde_json::from_value(v).unwrap()
}

#[test]
fn table_renames_and_deletes_carry_the_link() {
    let source = linked();
    // 改表格对象名
    let ask = table_req(json!({"edit_tables": [{"table": "订单", "to": "订单表"}]}));
    let mut out = table(&source, &open(), &ask).unwrap();
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    assert!(
        out.preview
            .iter()
            .any(|l| l.contains("「汇总」的超链接 =订单[金额] → =订单表[金额]")),
        "{:?}",
        out.preview
    );
    let good = out.bytes.take().unwrap();
    assert!(part(&good, SUMMARY).contains("location=\"订单表[金额]\""));
    let bad = swapped(
        &good,
        SUMMARY,
        "location=\"订单表[金额]\"",
        "location=\"订单[金额]\"",
    );
    assert_eq!(
        verify::table(&source, &bad, &ask, &open()).unwrap_err(),
        Error::VerifyFailed
    );
    // 删表格对象：位置写成普通的范围
    let ask = table_req(json!({"delete_tables": ["订单"]}));
    let mut out = table(&source, &open(), &ask).unwrap();
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    let good = out.bytes.take().unwrap();
    let xml = part(&good, SUMMARY);
    assert!(!xml.contains("订单[金额]"), "{xml}");
    assert!(xml.contains("location=\"订单!$E$2:$E$4\""), "{xml}");
    let bad = swapped(
        &good,
        SUMMARY,
        "location=\"订单!$E$2:$E$4\"",
        "location=\"订单[金额]\"",
    );
    assert_eq!(
        verify::table(&source, &bad, &ask, &open()).unwrap_err(),
        Error::VerifyFailed
    );
}

#[test]
fn column_renames_carry_the_link_and_used_columns_stay() {
    let source = linked();
    let ask = Edit {
        changes: vec![Change {
            sheet: "订单".into(),
            cell: "E1".into(),
            value: "总额".into(),
        }],
        ..Edit::default()
    };
    let mut out = edit(&source, &open(), &ask).unwrap();
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    let good = out.bytes.take().unwrap();
    assert!(part(&good, SUMMARY).contains("location=\"订单[总额]\""));
    verify::compare(&source, &good, &ask, &open()).unwrap();
    let bad = swapped(
        &good,
        SUMMARY,
        "location=\"订单[总额]\"",
        "location=\"订单[金额]\"",
    );
    assert_eq!(
        verify::compare(&source, &bad, &ask, &open()).unwrap_err(),
        Error::VerifyFailed
    );
    // 被超链接用着的列删不了（「金额」还是计算列，换一个只被超链接用的列试）
    let only_link = swapped(
        &source,
        SUMMARY,
        "location=\"订单[金额]\"",
        "location=\"订单[备注]\"",
    );
    let why = edit(
        &only_link,
        &open(),
        &Edit {
            delete_cols: vec![DeleteCols {
                sheet: "订单".into(),
                cols: vec!["F".into()],
            }],
            ..Edit::default()
        },
    )
    .unwrap()
    .rejected
    .join("\n");
    assert!(why.contains("「汇总」的超链接"), "{why}");
}
