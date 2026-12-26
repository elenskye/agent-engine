//! 跨几张表的引用（`一:三!C5`）在跨度里的一张表上增删行列时的三种做法（`formula::SpanEdit`）：真机结果出来只改
//! 一个常量，所以没选的两种也要写得对、核对得过。
use crate::edit::{AddCols, AddRows, DeleteCols, DeleteRows, Edit, NewSheet, create, edit};
use crate::formula::{SpanEdit, with_span_edit};
use crate::{Book, Open};

fn source() -> Vec<u8> {
    let rows: Vec<Vec<String>> = (1..=6)
        .map(|r| (1..=3).map(|c| (r * 10 + c).to_string()).collect())
        .collect();
    let mut sheets: Vec<NewSheet> = ["一 月", "二", "三", "汇总"]
        .iter()
        .map(|n| NewSheet {
            name: n.to_string(),
            rows: rows.clone(),
        })
        .collect();
    sheets[3].rows.push(vec![
        "=SUM('一 月:三'!C5)".into(),
        "=SUM('三:一 月'!$B$2:$B$6)+二!C5".into(),
    ]);
    create(&sheets, None).unwrap().bytes.unwrap()
}

fn formulas(bytes: &[u8]) -> [String; 2] {
    let book = Book::open(bytes, &Open::new("表.xlsx")).unwrap();
    let sheet = book.sheet("汇总").unwrap();
    [1, 2].map(|c| sheet.cell(c, 7).unwrap().formula.clone().unwrap())
}

/// 照一种做法改，核对也照它；交回两条公式和提醒。
fn run(how: SpanEdit, request: &Edit) -> ([String; 2], String) {
    with_span_edit(how, || {
        let out = edit(&source(), &Open::new("表.xlsx"), request).unwrap();
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        (formulas(&out.bytes.unwrap()), out.warnings.join("\n"))
    })
}

fn add_row(sheet: &str) -> Edit {
    Edit {
        add_rows: vec![AddRows {
            sheet: sheet.into(),
            after: 2,
            rows: vec![vec!["1".into()]],
        }],
        ..Edit::default()
    }
}

#[test]
fn each_way_moves_what_it_says() {
    let kept = ["SUM('一 月:三'!C5)", "SUM('三:一 月'!$B$2:$B$6)+二!C5"];
    let moved = ["SUM('一 月:三'!C6)", "SUM('三:一 月'!$B$2:$B$7)+二!C5"];
    let own = |f: [&str; 2]| [f[0].to_string(), f[1].replace("二!C5", "二!C6")];
    let own_of = |sheet: &str, f: [&str; 2]| match sheet {
        "二" => own(f),
        _ => f.map(String::from),
    };
    for sheet in ["一 月", "二", "三"] {
        let request = add_row(sheet);
        let (f, warned) = run(SpanEdit::Stays, &request);
        assert_eq!(f, own_of(sheet, kept), "{sheet}");
        assert!(warned.contains("A7") && warned.contains("B7"), "{warned}");
        let (f, warned) = run(SpanEdit::Follows, &request);
        assert_eq!(f, own_of(sheet, moved), "{sheet}");
        assert_eq!(warned, "", "{sheet}");
        let (f, warned) = run(SpanEdit::Ends, &request);
        let want = if sheet == "二" { kept } else { moved };
        assert_eq!(f, own_of(sheet, want), "{sheet}");
        assert_eq!(warned.is_empty(), sheet != "二", "{warned}");
    }
}

#[test]
fn deletes_and_columns_follow_too() {
    let request = Edit {
        delete_rows: vec![DeleteRows {
            sheet: "三".into(),
            rows: vec![5],
        }],
        add_cols: vec![AddCols {
            sheet: "三".into(),
            after: "A".into(),
            from_row: 1,
            cols: vec![vec!["x".into()]],
        }],
        ..Edit::default()
    };
    let (f, _) = run(SpanEdit::Follows, &request);
    assert_eq!(
        f,
        ["SUM('一 月:三'!#REF!)", "SUM('三:一 月'!$C$2:$C$5)+二!C5"]
    );
    let request = Edit {
        delete_cols: vec![DeleteCols {
            sheet: "一 月".into(),
            cols: vec!["A".into()],
        }],
        ..Edit::default()
    };
    let (f, _) = run(SpanEdit::Ends, &request);
    assert_eq!(f, ["SUM('一 月:三'!B5)", "SUM('三:一 月'!$A$2:$A$6)+二!C5"]);
}

#[test]
fn two_sheets_of_one_span_go_in_two_batches() {
    let mut request = add_row("一 月");
    request.add_rows.extend(add_row("三").add_rows);
    with_span_edit(SpanEdit::Follows, || {
        let out = edit(&source(), &Open::new("表.xlsx"), &request).unwrap();
        assert!(
            out.rejected.join("").contains("请分两批提交"),
            "{:?}",
            out.rejected
        );
    });
    // 不跟着挪时没有先后的问题
    let (f, _) = run(SpanEdit::Stays, &request);
    assert_eq!(f[0], "SUM('一 月:三'!C5)");
}
