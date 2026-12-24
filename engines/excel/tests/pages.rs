//! 页图里没导出来的表：真的空表是 0 页，有东西的报导出错误，分不清的写明（假 Excel，只导得出格子有值的表）。
#![cfg(all(feature = "samples", target_os = "macos"))]

use engine_excel::pages::{PagesAsk, pages};
use engine_excel::{Office, Open, samples};

mod common;
use common::zip::{part_text, with_part};

const SHEET: &str = "xl/worksheets/sheet1.xml";

/// 排出几页，或错误的话。
fn count(name: &str, bytes: &[u8]) -> Result<u32, String> {
    pages(bytes, &Open::new(name), Office::Fake, &PagesAsk::default())
        .map(|p| p.sheets[0].pages)
        .map_err(|e| e.to_string())
}

fn fixed(name: &str) -> Vec<u8> {
    std::fs::read(format!("samples/fixed/{name}")).unwrap()
}

#[test]
fn sheets_with_nothing_on_them_have_no_pages() {
    assert_eq!(count("a.xlsx", &samples::empty_xlsx()), Ok(0));
    for name in ["empty.xls", "empty.xlsb", "empty.ods"] {
        assert_eq!(count(name, &fixed(name)), Ok(0), "{name}");
    }
}

#[test]
fn failed_exports_are_not_called_empty() {
    // 只有图：格子全去掉
    let gallery = samples::gallery_xlsx();
    let xml = part_text(&gallery, SHEET);
    let (a, b) = (
        xml.find("<sheetData>").unwrap(),
        xml.find("</sheetData>").unwrap(),
    );
    let xml = format!("{}<sheetData>{}", &xml[..a], &xml[b..]);
    assert!(xml.contains("<drawing "), "{xml}");
    let e = count("a.xlsx", &with_part(&gallery, SHEET, &xml)).unwrap_err();
    assert!(e.contains("Excel 没能把"), "{e}");
    // 图那部分超过上限：照实报，不当成分不清的
    let (small, big) = (with_part(&gallery, SHEET, &xml), " ".repeat(300_000));
    let part = "xl/drawings/drawing1.xml";
    let small = with_part(&small, part, &(part_text(&small, part) + &big));
    let mut open = Open::new("a.xlsx");
    open.limits.max_part = 200_000;
    let e = pages(&small, &open, Office::Fake, &PagesAsk::default()).unwrap_err();
    assert_eq!(e.kind(), "too_large", "{e}");
    // 只有没存结果的公式
    let formula = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1"><f>TODAY()</f></c></row></sheetData></worksheet>"#;
    let e = count(
        "a.xlsx",
        &with_part(&samples::platform_xlsx(), SHEET, formula),
    )
    .unwrap_err();
    assert!(e.contains("Excel 没能把"), "{e}");
    // .xls 里有图，分不清在哪张表（这里只补上绘图的记录头）
    let mut xls = fixed("empty.xls");
    xls.extend([0xEB, 0, 8, 0, 0x0F, 0, 0, 0xF0]);
    let run = |at: Option<&str>| {
        let ask = PagesAsk {
            sheet: at.map(|_| "Sheet1".into()),
            pages: at.map(str::to_owned),
            ..PagesAsk::default()
        };
        pages(&xls, &Open::new("a.xls"), Office::Fake, &ask)
    };
    let p = run(None).unwrap();
    assert_eq!((p.sheets[0].pages, p.unsure.len()), (0, 1));
    let e = run(Some("1")).unwrap_err().to_string();
    assert!(e.contains("也可能是空表"), "{e}");
}
