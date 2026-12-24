//! 概况里图片的两处边界（和图表的同样两条对着）：图片多时整份只写前 30 张、只看一张表全写；
//! 图片部件坏了概况照样出、说「图片读不出」。
#![cfg(feature = "samples")]

use engine_excel::image::{ImageRequest, image};
use engine_excel::{Book, Open, samples};
use serde_json::json;
use std::collections::HashMap;
use std::io::Read;

fn open() -> Open<'static> {
    Open::new("表.xlsx")
}

/// budget.xlsx 的「预算 表」上插 `n` 张 logo。
fn with_logos(n: usize) -> Vec<u8> {
    let add: Vec<_> = (0..n)
        .map(|i| json!({ "sheet": "预算 表", "path": "logo.png", "at": format!("H{}", i * 3 + 1) }))
        .collect();
    let mut r: ImageRequest = serde_json::from_value(json!({ "add": add })).unwrap();
    r.files = HashMap::from([("logo.png".to_string(), Ok(samples::logo_png()))]);
    let mut out = image(&samples::budget_xlsx(), &open(), &r).unwrap();
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    out.bytes.take().unwrap()
}

/// 把包里的一个部件换成 `text`。
fn with_part(bytes: &[u8], name: &str, text: &str) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    let mut found = false;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let mut b = vec![];
        f.read_to_end(&mut b).unwrap();
        let n = f.name().unwrap().to_string();
        if n == name {
            b = text.as_bytes().to_vec();
            found = true;
        }
        parts.push((n, b));
    }
    assert!(found, "包里没有 {name}");
    let refs: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    samples::zipped(&refs)
}

#[test]
fn outline_lists_the_first_30_images_and_one_sheet_lists_all() {
    let data = with_logos(35);
    let book = Book::open(&data, &open()).unwrap();
    let o = book.outline().unwrap();
    assert_eq!(o.images.len(), 35);
    let text = o.text();
    let lines = text.lines().filter(|l| l.starts_with("  图片 ")).count();
    assert_eq!(lines, 30, "{text}");
    assert!(text.contains("；图片 35 张"), "{text}");
    assert!(text.contains("  还有 5 张图片没列出"), "{text}");
    assert!(
        text.ends_with("图片多，只列了前 30 张：写 sheet 看某张表上的全部图片。"),
        "{text}"
    );
    let one = book.outline_sheet("预算 表").unwrap();
    assert_eq!(one.images.len(), 35);
    let text = one.text();
    assert_eq!(
        text.lines().filter(|l| l.starts_with("  图片 ")).count(),
        35,
        "{text}"
    );
    assert!(
        !text.contains("没列出") && !text.contains("图片多"),
        "{text}"
    );
}

#[test]
fn outline_still_works_when_an_image_part_is_broken() {
    let data = with_logos(1);
    let broken = with_part(&data, "xl/drawings/drawing1.xml", "<xdr:wsDr");
    let o = Book::open(&broken, &open()).unwrap().outline().unwrap();
    assert!(o.images.is_empty());
    let text = o.text();
    assert!(text.contains("图片读不出（部件坏了）"), "{text}");
    // 表本身照常列
    assert!(text.contains("「预算 表」"), "{text}");
}

/// 图表、图片选表和编号的拒绝原因是同一份规矩，叫法各是各的。
#[test]
fn picking_a_sheet_or_number_says_what_there_is() {
    let chart = |bytes: &[u8], r: serde_json::Value| {
        let r = serde_json::from_value(r).unwrap();
        engine_excel::chart::chart(bytes, &open(), &r)
            .unwrap()
            .rejected[0]
            .clone()
    };
    let pic = |bytes: &[u8], r: serde_json::Value| {
        let mut r: ImageRequest = serde_json::from_value(r).unwrap();
        r.files = HashMap::from([("logo.png".to_string(), Ok(samples::logo_png()))]);
        image(bytes, &open(), &r).unwrap().rejected[0].clone()
    };
    let del = |what: &str, sheet: &str, n: u32| json!({ "delete": [{ "sheet": sheet, what: n }] });
    let (none, some) = (samples::budget_xlsx(), samples::gallery_xlsx());
    let page = samples::chartsheet_xlsx();
    for (got, want) in [
        (chart(&none, del("chart", "", 1)), "这份表格里没有图表"),
        (
            chart(&none, del("chart", "引用", 1)),
            "表「引用」上没有图表",
        ),
        (
            chart(&some, del("chart", "", 1)),
            "sheet 写图所在的表（有图的：月度、散点）",
        ),
        (
            chart(&some, del("chart", "散点", 9)),
            "表「散点」上只有 1 张图，没有第 9 张（先用 excel_outline 列出编号）",
        ),
        (
            chart(&some, del("chart", "没有", 1)),
            "没有叫「没有」的表（有：月度、散点）",
        ),
        (pic(&none, del("image", "", 1)), "这份表格里没有图片"),
        (pic(&some, del("image", "散点", 1)), "表「散点」上没有图片"),
        (
            pic(&some, del("image", "", 0)),
            "表「月度」只有 3 张图片，没有第 0 张（先用 excel_outline 列出编号）",
        ),
        (
            chart(
                &some,
                json!({ "add": [{ "type": "bar", "data": "A1:B3" }] }),
            ),
            "sheet 写表名（有：月度、散点）",
        ),
        (
            pic(
                &some,
                json!({ "add": [{ "path": "logo.png", "at": "A1" }] }),
            ),
            "sheet 写表名（有：月度、散点）",
        ),
        (
            pic(
                &page,
                json!({ "add": [{ "sheet": "图表1", "path": "logo.png", "at": "A1" }] }),
            ),
            "「图表1」是图表页，不能插图片",
        ),
    ] {
        assert!(got.contains(want), "{got}\n{want}");
    }
}
