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
