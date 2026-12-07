//! 写进文件的字 XML 都存得下（1.2.0 第 3 期审核）：请求里的控制字符、太长的字和公式在 `rejected` 里拒绝并说清
//! 位置；属性里的换行写成字符引用；样式表的 `count` 按元素改；读到写坏的颜色不崩。核对也查得出新写的部件里
//! 的非法字符、属性重复和写错的 `count`。
#![cfg(feature = "samples")]

use engine_excel::edit::{Edit, edit};
use engine_excel::format::{FormatRequest, format};
use engine_excel::{Book, Error, Open, samples, verify};
use serde_json::json;
use std::io::{Cursor, Read};

fn open() -> Open<'static> {
    Open::new("t.xlsx")
}

const NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

/// 一张表「表」：A1「名字」、A2「张三」、B1「分数」、B2 80；`styles` 给了就带样式表。
fn book(styles: Option<&str>) -> Vec<u8> {
    let sheet = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><worksheet xmlns=\"{NS}\"><sheetData><row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>名字</t></is></c><c r=\"B1\" t=\"inlineStr\"><is><t>分数</t></is></c></row><row r=\"2\"><c r=\"A2\" t=\"inlineStr\"><is><t>张三</t></is></c><c r=\"B2\"><v>80</v></c></row><row r=\"3\"><c r=\"A3\" t=\"inlineStr\"><is><t>李四</t></is></c><c r=\"B3\"><v>95</v></c></row></sheetData><pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/></worksheet>"
    );
    let workbook = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><workbook xmlns=\"{NS}\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets><sheet name=\"表\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>"
    );
    let (style_rel, style_type) = if styles.is_some() {
        (
            "<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>",
            "<Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>",
        )
    } else {
        ("", "")
    };
    let types = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>{style_type}</Types>"
    );
    let rels = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/>{style_rel}</Relationships>"
    );
    let mut parts: Vec<(&str, &[u8])> = vec![
        ("[Content_Types].xml", types.as_bytes()),
        ("_rels/.rels", br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#),
        ("xl/workbook.xml", workbook.as_bytes()),
        ("xl/_rels/workbook.xml.rels", rels.as_bytes()),
        ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
    ];
    if let Some(s) = styles {
        parts.push(("xl/styles.xml", s.as_bytes()));
    }
    samples::zipped(&parts)
}

fn styles(dxfs: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><styleSheet xmlns=\"{NS}\"><fonts count=\"1\"><font><sz val=\"11\"/></font></fonts><fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills><borders count=\"1\"><border/></borders><cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs><cellXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/></cellXfs>{dxfs}</styleSheet>"
    )
}

fn part(data: &[u8], name: &str) -> String {
    let mut zip = zip::ZipArchive::new(Cursor::new(data)).unwrap();
    let mut s = String::new();
    zip.by_name(name).unwrap().read_to_string(&mut s).unwrap();
    s
}

/// 把一个部件里的一段字换掉（只换第一处）。
fn tampered(bytes: &[u8], name: &str, from: &str, to: &str) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let mut b = vec![];
        f.read_to_end(&mut b).unwrap();
        let n = f.name().unwrap().to_string();
        if n == name {
            let xml = String::from_utf8(b).unwrap();
            assert!(xml.contains(from), "{name} 里没有 {from}");
            b = xml.replacen(from, to, 1).into_bytes();
        }
        parts.push((n, b));
    }
    let refs: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    samples::zipped(&refs)
}

fn edit_req(v: serde_json::Value) -> Edit {
    serde_json::from_value(v).unwrap()
}

fn format_req(v: serde_json::Value) -> FormatRequest {
    serde_json::from_value(v).unwrap()
}

fn edit_rejected(data: &[u8], v: serde_json::Value) -> String {
    let out = edit(data, &open(), &edit_req(v)).unwrap();
    assert!(out.bytes.is_none(), "应当拒绝：{:?}", out.preview);
    out.rejected.join("\n")
}

fn format_rejected(data: &[u8], v: serde_json::Value) -> String {
    let out = format(data, &open(), &format_req(v)).unwrap();
    assert!(out.bytes.is_none(), "应当拒绝：{:?}", out.preview);
    out.rejected.join("\n")
}

#[test]
fn control_characters_are_refused_where_they_come_in() {
    let data = book(None);
    let bad = "a\u{1}b";
    // excel_edit：查找替换换成的字、公式、超链接的字和提示、备注的作者。
    let why = edit_rejected(&data, json!({"replace": [{"find": "张三", "with": bad}]}));
    assert!(why.contains("A2") && why.contains("U+0001"), "{why}");
    let long = format!("={}", "1+".repeat(4200));
    let with_formula = edit(
        &data,
        &open(),
        &edit_req(json!({"changes": [{"cell": "C2", "value": "=B2+1"}]})),
    )
    .unwrap()
    .bytes
    .unwrap();
    let why = edit_rejected(
        &with_formula,
        json!({"replace": [{"find": "B2", "with": &long[1..], "within": "formulas"}]}),
    );
    assert!(why.contains("C2") && why.contains("8192"), "{why}");
    let why = edit_rejected(
        &with_formula,
        json!({"replace": [{"find": "+1", "with": "+\"\u{2}\"", "within": "formulas"}]}),
    );
    assert!(why.contains("C2") && why.contains("U+0002"), "{why}");
    let why = edit_rejected(
        &data,
        json!({"links": [{"cell": "A2", "url": "https://example.invalid", "text": bad}]}),
    );
    assert!(why.contains("A2") && why.contains("text"), "{why}");
    let why = edit_rejected(
        &data,
        json!({"links": [{"cell": "A2", "url": "https://example.invalid", "tip": bad}]}),
    );
    assert!(why.contains("tip"), "{why}");
    let why = edit_rejected(
        &data,
        json!({"notes": [{"cell": "A2", "text": "好", "author": bad}]}),
    );
    assert!(why.contains("A2") && why.contains("作者"), "{why}");

    // excel_format：条件格式的字和值、数据验证的提示和选项、筛选的值。
    let why = format_rejected(
        &data,
        json!({"conditional": [{"range": "A2:A3", "type": "text", "text": bad, "fill": "#FFC7CE"}]}),
    );
    assert!(why.contains("A2:A3") && why.contains("U+0001"), "{why}");
    let why = format_rejected(
        &data,
        json!({"conditional": [{"range": "A2:A3", "type": "cell", "operator": "=", "value": bad, "fill": "#FFC7CE"}]}),
    );
    assert!(why.contains("A2:A3"), "{why}");
    let why = format_rejected(
        &data,
        json!({"validation": [{"range": "B2:B3", "type": "whole", "value": "0", "value2": "100", "prompt": bad}]}),
    );
    assert!(why.contains("B2:B3") && why.contains("prompt"), "{why}");
    let why = format_rejected(
        &data,
        json!({"validation": [{"range": "B2:B3", "type": "whole", "value": "0", "value2": "100", "error": bad}]}),
    );
    assert!(why.contains("error"), "{why}");
    let why = format_rejected(
        &data,
        json!({"validation": [{"range": "A2:A3", "type": "list", "list": ["是", bad]}]}),
    );
    assert!(why.contains("选项"), "{why}");
    let why = format_rejected(
        &data,
        json!({"filter": [{"range": "A1:B3", "where": [{"column": "名字", "op": "=", "value": bad}]}]}),
    );
    assert!(why.contains("A1:B3") && why.contains("U+0001"), "{why}");
}

#[test]
fn line_breaks_in_attributes_survive() {
    let data = book(None);
    let req = json!({"validation": [{"range": "B2:B3", "type": "whole", "value": "0", "value2": "100", "prompt": "第一行\n第二行", "error": "a\tb"}]});
    let out = format(&data, &open(), &format_req(req.clone())).unwrap();
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    let bytes = out.bytes.unwrap();
    let sheet = part(&bytes, "xl/worksheets/sheet1.xml");
    assert!(
        sheet.contains("prompt=\"第一行&#10;第二行\"") && sheet.contains("error=\"a&#9;b\""),
        "{sheet}"
    );
    // 原样写的换行会被 XML 读成空格：核对拦得住。
    let raw = tampered(&bytes, "xl/worksheets/sheet1.xml", "&#10;", "\n");
    assert_eq!(
        verify::compare_format(&book(None), &raw, &format_req(req), &open()),
        Err(Error::VerifyFailed)
    );
}

#[test]
fn counts_with_single_quotes_are_rewritten_not_doubled() {
    let data = book(Some(&styles(
        "<dxfs count='1'><dxf><font><b/></font></dxf></dxfs>",
    )));
    let req = json!({"conditional": [{"range": "B2:B3", "type": "cell", "operator": ">", "value": "90", "fill": "#C6EFCE"}]});
    let out = format(&data, &open(), &format_req(req.clone())).unwrap();
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    let bytes = out.bytes.unwrap();
    let styles_xml = part(&bytes, "xl/styles.xml");
    assert_eq!(styles_xml.matches("count").count(), 6, "{styles_xml}");
    assert!(styles_xml.contains("<dxfs count=\"2\">"), "{styles_xml}");
    // 核对：count 和条数对不上、属性重复都拦得住。
    for bad in [
        tampered(
            &bytes,
            "xl/styles.xml",
            "<dxfs count=\"2\">",
            "<dxfs count=\"3\">",
        ),
        tampered(
            &bytes,
            "xl/styles.xml",
            "<dxfs count=\"2\">",
            "<dxfs count=\"2\" count=\"2\">",
        ),
        tampered(&bytes, "xl/worksheets/sheet1.xml", "90", "9\u{1}0"),
    ] {
        assert_eq!(
            verify::compare_format(&data, &bad, &format_req(req.clone()), &open()),
            Err(Error::VerifyFailed)
        );
    }
}

#[test]
fn an_odd_color_does_not_crash_opening() {
    // 8 个字节、以两字节的字开头的 rgb：按字节切会 panic，打开每张表都会读到它。
    let data = book(Some(&styles(
        "<dxfs count=\"1\"><dxf><fill><patternFill><bgColor rgb=\"é123456\"/></patternFill></fill></dxf></dxfs>",
    )));
    let book = Book::open(&data, &open()).unwrap();
    assert!(book.outline().unwrap().text().contains("「表」"));
    assert!(book.outline_sheet("表").is_ok());
}
