//! 条件格式、数据验证里别处没建过的几种：条件格式 unique、top、bottom、formula，数据验证 text_length、custom。
//! 一批建齐，查写出的 `cfRule`、`dataValidation`，概况读回的种类；核对照常跑（不过不交文件）。
#![cfg(feature = "samples")]

use engine_excel::format::{FormatRequest, format};
use engine_excel::{Book, Open, samples};
use serde_json::json;
use std::io::{Cursor, Read};

fn open() -> Open<'static> {
    Open::new("t.xlsx")
}

fn sheet_xml(data: &[u8]) -> String {
    let mut zip = zip::ZipArchive::new(Cursor::new(data)).unwrap();
    let mut s = String::new();
    zip.by_name("xl/worksheets/sheet1.xml")
        .unwrap()
        .read_to_string(&mut s)
        .unwrap();
    s
}

/// 每个 `<tag …>` 开头那一段（到 `>`）。
fn tags<'a>(xml: &'a str, tag: &str) -> Vec<&'a str> {
    xml.match_indices(&format!("<{tag} "))
        .map(|(i, _)| {
            let end = xml[i..].find('>').unwrap();
            &xml[i..i + end]
        })
        .collect()
}

#[test]
fn the_other_rule_kinds_are_written_and_read_back() {
    let data = samples::objects_xlsx();
    let request: FormatRequest = serde_json::from_value(json!({
        "conditional": [
            { "sheet": "名单", "range": "A2:A9", "type": "unique", "fill": "#FFEB9C" },
            { "sheet": "名单", "range": "C2:C9", "type": "top", "count": 3, "bold": true },
            { "sheet": "名单", "range": "C2:C9", "type": "bottom", "count": 20, "percent": true, "font_color": "#9C0006" },
            { "sheet": "名单", "range": "A2:D9", "type": "formula", "formula": "=$C2>=80", "fill": "#C6EFCE" }
        ],
        "validation": [
            { "sheet": "名单", "range": "A2:A9", "type": "text_length", "operator": "<=", "value": "8" },
            { "sheet": "名单", "range": "B2:B9", "type": "custom", "formula": "=LEN(B2)>0" }
        ]
    }))
    .unwrap();
    let out = format(&data, &open(), &request).unwrap();
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    let new = out.bytes.unwrap();
    let xml = sheet_xml(&new);

    let rules = tags(&xml, "cfRule");
    let find = |t: &str| {
        rules
            .iter()
            .filter(|r| r.contains(t))
            .copied()
            .collect::<Vec<_>>()
    };
    assert_eq!(find("type=\"uniqueValues\"").len(), 1, "{xml}");
    let tops = find("type=\"top10\"");
    assert_eq!(tops.len(), 2, "{xml}");
    let top = tops.iter().find(|r| !r.contains("bottom=\"1\"")).unwrap();
    assert!(
        top.contains("rank=\"3\"") && !top.contains("percent=\"1\""),
        "{top}"
    );
    let bottom = tops.iter().find(|r| r.contains("bottom=\"1\"")).unwrap();
    assert!(
        bottom.contains("rank=\"20\"") && bottom.contains("percent=\"1\""),
        "{bottom}"
    );
    let expr = find("type=\"expression\"");
    // 原来没有公式规则：新加的就这一条
    assert_eq!(expr.len(), 1, "{xml}");
    assert!(xml.contains("<formula>$C2&gt;=80</formula>"), "{xml}");
    // 新加的四条排在最前，优先级 1–4
    for p in 1..=4 {
        assert_eq!(find(&format!("priority=\"{p}\"")).len(), 1, "{xml}");
    }

    let checks = tags(&xml, "dataValidation");
    let length = checks
        .iter()
        .find(|v| v.contains("type=\"textLength\""))
        .unwrap_or_else(|| panic!("{xml}"));
    assert!(
        length.contains("operator=\"lessThanOrEqual\"") && length.contains("sqref=\"A2:A9\""),
        "{length}"
    );
    let custom = checks
        .iter()
        .find(|v| v.contains("type=\"custom\""))
        .unwrap_or_else(|| panic!("{xml}"));
    assert!(custom.contains("sqref=\"B2:B9\""), "{custom}");
    assert!(xml.contains("<formula1>LEN(B2)&gt;0</formula1>"), "{xml}");

    // 概况读回的种类
    let o = Book::open(&new, &open())
        .unwrap()
        .outline_sheet("名单")
        .unwrap();
    let kinds: Vec<String> = o.sheets[0]
        .conditional
        .as_ref()
        .unwrap()
        .iter()
        .map(|r| r.kind.to_string())
        .collect();
    for k in ["unique", "top", "bottom", "formula"] {
        assert!(kinds.iter().any(|x| x == k), "{k}：{kinds:?}");
    }
    let kinds: Vec<String> = o.sheets[0]
        .validations
        .as_ref()
        .unwrap()
        .iter()
        .map(|v| v.kind.to_string())
        .collect();
    for k in ["text_length", "custom"] {
        assert!(kinds.iter().any(|x| x == k), "{k}：{kinds:?}");
    }
}
