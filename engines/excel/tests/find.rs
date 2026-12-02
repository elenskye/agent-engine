//! find（v0.2 Phase 5，设计稿 §4、`docs/decisions/0005`）：整句在一格里、按词在同一行里；简繁、全角、按显示的
//! 日期和百分比、公式里、隐藏的表行列；范围、表头、CSV 的写法；旧格式；数处数、截断、取消。
#![cfg(feature = "samples")]

use engine_excel::{
    Book, Cancel, Error, ExcelLoc, FindScope, Found, Hidden, Match, Open, Part, Query, Within,
    samples,
};

fn open(bytes: &[u8], name: &str) -> Book {
    Book::open(bytes, &Open::new(name)).unwrap()
}

fn find(book: &Book, q: &str, scope: FindScope) -> Found<ExcelLoc> {
    book.find(&Query::new(q), &scope).unwrap()
}

fn labels(f: &Found<ExcelLoc>) -> Vec<&str> {
    f.hits.iter().map(|h| h.location.label.as_str()).collect()
}

fn within(w: Within) -> FindScope {
    FindScope {
        within: w,
        ..FindScope::default()
    }
}

#[test]
fn a_phrase_stays_in_one_cell_with_header_and_row_label() {
    let book = open(&samples::structure_xlsx(), "s.xlsx");
    let f = find(&book, "押一付三", FindScope::default());
    assert_eq!(f.total, 1);
    let h = &f.hits[0];
    assert_eq!(h.how, Match::Phrase);
    assert_eq!(
        (
            h.location.sheet.as_str(),
            h.location.cell.as_str(),
            h.location.row,
            h.location.col
        ),
        ("数据", "D4", 4, 4)
    );
    assert_eq!(h.location.header.as_deref(), Some("备注"));
    assert_eq!(h.location.row_label.as_deref(), Some("房租"));
    // D 列是隐藏的
    assert_eq!(h.location.hidden, Some(Hidden::Column));
    assert_eq!(h.location.label, "表「数据」D4（备注 · 房租，隐藏的列）");
    // 前后文是同一行里的格子
    assert_eq!(h.before, "房租 | 3000 | 2026-10-01 | ");
    assert_eq!((h.matched.as_str(), h.after.as_str()), ("押一付三", ""));
    // 整句不跨格：「房租3000」不在任何一格里，也不是两个词
    assert_eq!(find(&book, "房租3000", FindScope::default()).total, 0);
}

#[test]
fn words_are_found_within_one_row() {
    let book = open(&samples::structure_xlsx(), "s.xlsx");
    let f = find(&book, "房租 3000", FindScope::default());
    assert_eq!(f.total, 2);
    assert!(f.hits.iter().all(|h| h.how == Match::Words));
    assert_eq!(
        labels(&f),
        ["表「数据」A4（项目）", "表「数据」B4（金额 · 房租）"]
    );
    // 两个词在不同的行里：不算
    assert_eq!(find(&book, "房租 120.5", FindScope::default()).total, 0);
    // 整句有命中时不按词
    let f = find(&book, "网费", FindScope::default());
    assert_eq!((f.total, f.hits[0].how), (1, Match::Phrase));
}

#[test]
fn normalized_like_every_engine() {
    let book = open(&samples::structure_xlsx(), "s.xlsx");
    // 简繁
    assert_eq!(
        labels(&find(&book, "網費", FindScope::default())),
        ["表「数据」A7（项目）"]
    );
    // 全角数字
    let f = find(&book, "３０００", FindScope::default());
    assert_eq!((f.total, f.hits[0].location.cell.as_str()), (1, "B4"));
    // 按显示的日期找
    let f = find(&book, "2026-10-05", FindScope::default());
    assert_eq!(f.hits[0].location.label, "表「数据」C5（日期 · 水电）");
    // 百分比按显示的找
    let budget = open(&samples::budget_xlsx(), "b.xlsx");
    let f = find(&budget, "12.5%", FindScope::default());
    assert_eq!(f.hits[0].location.label, "表「预算 表」E3（比例 · 房租）");
    // 交回的是原样的文字
    let big5 = samples::csv_samples()
        .into_iter()
        .find(|(n, _)| *n == "csv/big5.csv")
        .unwrap()
        .1;
    let csv = open(&big5, "big5.csv");
    let f = find(&csv, "台北市", FindScope::default());
    assert_eq!(f.hits[0].matched, "臺北市");
    assert_eq!(f.hits[0].location.label, "第 3 行 A 列（城市）");
}

#[test]
fn values_formulas_or_both() {
    let book = open(&samples::budget_xlsx(), "b.xlsx");
    // 公式格按结果找
    let f = find(&book, "3200.5", FindScope::default());
    assert_eq!(
        (
            f.total,
            f.hits[0].location.cell.as_str(),
            f.hits[0].location.within
        ),
        (1, "B6", Part::Value)
    );
    assert_eq!(find(&book, "SUM", FindScope::default()).total, 0);
    // 公式的文字（共享公式的子格用平移后的写法）
    let f = find(&book, "B3", within(Within::Formulas));
    assert_eq!(
        labels(&f),
        [
            "表「预算 表」D3（两倍 · 房租，在公式里）",
            "表「预算 表」B6（金额 · 合计，在公式里）"
        ]
    );
    assert_eq!(f.hits[0].matched, "B3");
    assert_eq!(f.hits[0].before, "=");
    let f = find(&book, "B4", within(Within::Formulas));
    assert_eq!(labels(&f)[0], "表「预算 表」D4（两倍 · 水电，在公式里）");
    // 带等号也能找；别的表引用这张表
    let f = find(&book, "'预算 表'!B6", within(Within::Formulas));
    assert_eq!(f.hits[0].location.label, "表「引用」A1（在公式里）");
    // 两样都找：值和公式各算各的
    let f = find(&book, "6000", within(Within::Both));
    assert_eq!(f.total, 1);
    let f = find(&book, "2", within(Within::Both));
    assert!(f.hits.iter().any(|h| h.location.within == Part::Formula));
    assert!(f.hits.iter().any(|h| h.location.within == Part::Value));
}

#[test]
fn hidden_sheets_and_rows_are_searched_and_marked() {
    let book = open(&samples::structure_xlsx(), "s.xlsx");
    let f = find(&book, "藏起来的", FindScope::default());
    assert_eq!(f.hits[0].location.hidden, Some(Hidden::Sheet));
    assert_eq!(
        f.hits[0].location.label,
        "表「隐藏的表」A2（名字，隐藏的表）"
    );
    let f = find(&book, "更深的", FindScope::default());
    assert_eq!(f.hits[0].location.label, "表「很隐藏」A1（表头，隐藏的表）");
    let f = find(&book, "隐藏的一行", FindScope::default());
    assert_eq!(f.hits[0].location.hidden, Some(Hidden::Row));
    assert_eq!(f.hits[0].location.label, "表「数据」A6（项目，隐藏的行）");
    // 表头行本身：不写表头和行名
    let f = find(&book, "金额", FindScope::default());
    assert_eq!(f.hits[0].location.label, "表「数据」B3（表头）");
    assert_eq!(
        (&f.hits[0].location.header, &f.hits[0].location.row_label),
        (&None, &None)
    );
}

#[test]
fn scope_sheets_range_and_header_row() {
    let book = open(&samples::structure_xlsx(), "s.xlsx");
    let only = |sheets: &[&str]| FindScope {
        sheets: sheets.iter().map(|s| s.to_string()).collect(),
        ..FindScope::default()
    };
    // 表名不分大小写；没有的表报 no_sheet
    assert_eq!(find(&book, "名", only(&["单列"])).total, 1);
    assert_eq!(find(&book, "名", FindScope::default()).total, 2);
    let e = book.find(&Query::new("名"), &only(&["没有"])).unwrap_err();
    assert_eq!(e.kind(), "no_sheet");
    // 区域
    let area = |r: &str| FindScope {
        range: Some(r.into()),
        ..FindScope::default()
    };
    assert_eq!(find(&book, "房租", area("B1:D9")).total, 0);
    assert_eq!(find(&book, "房租", area("a4")).total, 1);
    let f = find(&book, "2026", area("C5:C9"));
    assert_eq!(
        f.hits.iter().map(|h| h.location.row).collect::<Vec<_>>(),
        [5, 7]
    );
    assert!(matches!(
        book.find(&Query::new("x"), &area("C5:")).unwrap_err(),
        Error::BadAddress { .. }
    ));
    // 指定表头行
    let f = find(
        &book,
        "3000",
        FindScope {
            header_row: Some(4),
            sheets: vec!["数据".into()],
            ..FindScope::default()
        },
    );
    assert_eq!(f.hits[0].location.label, "表「数据」B4（表头）");
    let f = find(
        &book,
        "120.5",
        FindScope {
            header_row: Some(4),
            sheets: vec!["数据".into()],
            ..FindScope::default()
        },
    );
    assert_eq!(f.hits[0].location.label, "表「数据」B5（3000 · 水电）");
}

#[test]
fn one_sheet_drops_the_sheet_name() {
    let book = open(&samples::platform_xlsx(), "p.xlsx");
    let f = find(&book, "样本市", FindScope::default());
    assert_eq!(f.hits[0].location.label, "A4（城市）");
    let f = find(&book, "9140", FindScope::default());
    assert_eq!(
        f.hits[0].location.label,
        "D4（平均招聘月薪（元） · 样本市）"
    );
}

#[test]
fn old_formats_find_like_xlsx() {
    for ext in ["xlsx", "xls", "xlsb", "ods"] {
        let path = format!("samples/fixed/structure.{ext}");
        let bytes = std::fs::read(&path).unwrap();
        let book = open(&bytes, &path);
        let f = find(&book, "網費", FindScope::default());
        assert_eq!(f.total, 1, "{path}");
        assert!(
            f.hits[0].location.label.starts_with("表「数据」A7（项目"),
            "{path}"
        );
        let f = find(&book, "藏起来的", FindScope::default());
        assert_eq!(f.hits[0].location.hidden, Some(Hidden::Sheet), "{path}");
    }
    let book = open(&samples::xml2003_xls(), "report.xls");
    assert!(find(&book, "合计", FindScope::default()).total > 0);
}

#[test]
fn counts_truncates_and_cancels() {
    let book = open(&samples::big_xlsx(2_000, 4), "big.xlsx");
    let mut q = Query::new("1");
    q.max_hits = 5;
    let f = book.find(&q, &FindScope::default()).unwrap();
    assert_eq!(f.hits.len(), 5);
    assert!(f.truncated && f.total > 5);
    // 0 只计数
    q.max_hits = 0;
    let n = book.find(&q, &FindScope::default()).unwrap();
    assert_eq!((n.hits.len(), n.total), (0, f.total));
    // 空查询没有命中
    assert_eq!(find(&book, "  ", FindScope::default()).total, 0);
    // 取消
    let cancel = Cancel::new();
    let bytes = samples::big_xlsx(2_000, 4);
    let book = Book::open(
        &bytes,
        &Open {
            cancel: Some(&cancel),
            ..Open::new("big.xlsx")
        },
    )
    .unwrap();
    cancel.cancel();
    assert_eq!(
        book.find(&Query::new("1"), &FindScope::default())
            .unwrap_err(),
        Error::Cancelled
    );
}
