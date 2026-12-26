//! 改格子、认值、公式写法、新建工作簿、出错的说法。
use super::*;

#[test]
fn cells_change_keeping_everything_else() {
    let data = sample_xlsx();
    let b = Workbook::open(&data, None).unwrap();
    // numbers, a date in a date cell, a percent, text, a formula, emptied, a code that stays text, a new cell
    let ops: Vec<Op> = [
        ("B3", "3200"),
        ("C4", "2026-11-05"),
        ("E3", "20%"),
        ("A5", "宽带 <100M> & 电话"),
        ("B5", "=B4+1"),
        ("B4", ""),
        ("E4", "008"),
        ("G9", "新的"),
    ]
    .iter()
    .map(|(c, v)| b.plan_cell("预算 表", c, v).unwrap().op)
    .collect();
    let out = apply(&data, &ops).unwrap();
    let r = sheet_of(&out, "预算 表");
    assert_eq!(value(&r, 3, 2), Data::Float(3200.0));
    assert_eq!(value(&r, 3, 5), Data::Float(0.2));
    assert_eq!(value(&r, 5, 1), Data::String("宽带 <100M> & 电话".into()));
    assert_eq!(value(&r, 4, 5), Data::String("008".into()));
    assert_eq!(value(&r, 9, 7), Data::String("新的".into()));
    assert_eq!(value(&r, 4, 2), Data::Empty);
    assert_eq!(formula_of_cell(&out, "预算 表", "B5"), "B4+1");
    let again = Workbook::open(&out, None).unwrap();
    let (_, text, _) = again.read_rows("预算 表", 1, 100).unwrap();
    assert!(text.contains("C=2026-11-05"), "{text}"); // read back as a date: the format stayed
    assert!(text.contains("A=合计"), "{text}");
    // untouched: the other sheet's bytes, the strings; a full recalc asked, the calc chain gone
    assert_eq!(
        part(&out, "xl/worksheets/sheet2.xml").unwrap(),
        part(&data, "xl/worksheets/sheet2.xml").unwrap()
    );
    assert_eq!(part(&out, STRINGS).unwrap(), part(&data, STRINGS).unwrap());
    assert!(
        part(&out, WORKBOOK)
            .unwrap()
            .unwrap()
            .contains(r#"<calcPr calcId="191029" fullCalcOnLoad="1"/>"#)
    );
    assert!(part(&out, CALC_CHAIN).unwrap().is_none());
    assert!(
        !part(&out, CONTENT_TYPES)
            .unwrap()
            .unwrap()
            .contains("calcChain")
            && !part(&out, WORKBOOK_RELS)
                .unwrap()
                .unwrap()
                .contains("calcChain")
    );
    // the dimension follows; a row kept its look
    let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap().unwrap();
    assert!(
        xml.contains(r#"<dimension ref="A1:G9"/>"#)
            && xml.contains(
                r#"<row r="1" ht="20" customHeight="1"><c r="A1" s="1" t="s"><v>0</v></c>"#
            ),
        "{xml}"
    );
}

#[test]
fn a_shared_master_going_keeps_its_children() {
    let data = sample_xlsx();
    let b = Workbook::open(&data, None).unwrap();
    let op = b.plan_cell("预算 表", "D3", "1").unwrap().op;
    let out = apply(&data, &[op]).unwrap();
    assert_eq!(formula_of_cell(&out, "预算 表", "D4"), "B4*2");
    assert_eq!(formula_of_cell(&out, "预算 表", "D5"), "B5*2");
    assert_eq!(value(&sheet_of(&out, "预算 表"), 3, 4), Data::Float(1.0));
}

#[test]
fn a_plain_cell_gets_a_date_or_percent_format() {
    let data = sample_xlsx();
    let b = Workbook::open(&data, None).unwrap();
    let ops = vec![
        b.plan_cell("预算 表", "F3", "2026-12-25").unwrap().op,
        b.plan_cell("预算 表", "F4", "50%").unwrap().op,
        b.plan_cell("预算 表", "C3", "'2026-01-01").unwrap().op,
    ];
    let out = apply(&data, &ops).unwrap();
    let again = Workbook::open(&out, None).unwrap();
    let (_, text, _) = again.read_rows("预算 表", 1, 100).unwrap();
    assert!(
        text.contains("F=2026-12-25") && text.contains("F=50%") && text.contains("C=2026-01-01"),
        "{text}"
    );
    let styles = part(&out, STYLES).unwrap().unwrap();
    assert!(styles.contains(r#"<cellXfs count="6">"#), "{styles}");
    assert_eq!(
        value(&sheet_of(&out, "预算 表"), 3, 3),
        Data::String("2026-01-01".into())
    );
}

#[test]
fn what_cant_change_is_refused() {
    let b = Workbook::open(&sample_xlsx(), None).unwrap();
    assert!(
        b.plan_cell("预算 表", "B1", "x")
            .unwrap_err()
            .contains("改左上角的 A1")
    );
    assert!(
        b.plan_cell("预算 表", "什么", "x")
            .unwrap_err()
            .contains("不是格子")
    );
    assert!(
        b.plan_cell("预算 表", "B3", "=SUM(A1")
            .unwrap_err()
            .contains("括号")
    );
    assert!(
        b.plan_cell("预算 表", "B3", "=A1+")
            .unwrap_err()
            .contains("没写完")
    );
    assert!(
        b.plan_cell("预算 表", "B3", "=FILTER(A1:A3,B1:B3>0)")
            .unwrap_err()
            .contains("FILTER")
    );
    // a formula on its own cell (the 合计 taken past itself)
    assert!(
        b.plan_cell("预算 表", "B6", "=SUM(B3:B6)")
            .unwrap_err()
            .contains("循环引用")
    );
    assert!(
        b.plan_cell("预算 表", "B6", "=SUM(B3:B5)+'预算 表'!B6")
            .unwrap_err()
            .contains("循环引用")
    );
    assert!(b.plan_cell("预算 表", "B6", "=SUM(B3:B5)+引用!B6").is_ok());
    assert!(b.plan_delete("预算 表", 1).unwrap_err().contains("合并"));
    assert!(b.plan_delete("预算 表", 99).is_ok()); // 空行也能删
    assert!(
        b.plan_delete("预算 表", 0)
            .unwrap_err()
            .contains("没有第 0 行")
    );
}

#[test]
fn newer_functions_get_excels_name() {
    let data = sample_xlsx();
    let b = Workbook::open(&data, None).unwrap();
    let out = apply(
        &data,
        &[
            b.plan_cell("预算 表", "F3", "=xlookup(A3,A3:A5,B3:B5)")
                .unwrap()
                .op,
            b.plan_cell("预算 表", "F4", r#"=IF(A3="XLOOKUP(",1,2)"#)
                .unwrap()
                .op,
        ],
    )
    .unwrap();
    let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap().unwrap();
    assert!(
        xml.contains("<f>_xlfn.XLOOKUP(A3,A3:A5,B3:B5)</f>")
            && xml.contains(r#"IF(A3="XLOOKUP(",1,2)"#),
        "{xml}"
    );
    let (_, text, _) = Workbook::open(&out, None)
        .unwrap()
        .read_rows("预算 表", 3, 3)
        .unwrap();
    assert!(text.contains("F==XLOOKUP(A3,A3:A5,B3:B5)"), "{text}");
}

#[test]
fn dates_both_ways() {
    assert_eq!(serial_text(46296.0, false), "2026-10-01");
    assert_eq!(serial_text(46296.5, false), "2026-10-01 12:00");
    assert_eq!(serial_text(44835.0, true), "2026-10-02");
    assert_eq!(serial_text(0.25, false), "06:00");
    assert_eq!(parse_date("2026-10-01", false), Some(46296.0));
    assert_eq!(parse_date("2026/10/1 12:00", false), Some(46296.5));
    assert_eq!(parse_date("2026-02-30", false), None);
    assert_eq!(parse_date("26-1-1", false), None);
}

#[test]
fn a_new_workbook() {
    let sheets = clean_sheets(vec![
        NewSheet {
            name: "预算/十月".into(),
            rows: vec![
                vec![
                    "项目".into(),
                    "金额".into(),
                    "日期".into(),
                    "比例".into(),
                    "两倍".into(),
                ],
                vec![
                    "房租".into(),
                    "3000".into(),
                    "2026-10-01".into(),
                    "12.5%".into(),
                    "=B2*2".into(),
                ],
                vec!["编号".into(), "'007".into()],
            ],
        },
        NewSheet {
            name: "预算 十月".into(),
            rows: vec![vec!["x".into()]],
        },
    ]);
    assert_eq!(sheets[0].name, "预算 十月");
    assert_eq!(sheets[1].name, "预算 十月 2");
    let data = new_xlsx(&sheets, None).unwrap();
    let r = sheet_of(&data, "预算 十月");
    assert_eq!(value(&r, 1, 1), Data::String("项目".into()));
    assert_eq!(value(&r, 2, 2), Data::Float(3000.0));
    assert_eq!(value(&r, 2, 4), Data::Float(0.125));
    assert_eq!(value(&r, 3, 2), Data::String("007".into()));
    assert_eq!(formula_of_cell(&data, "预算 十月", "E2"), "B2*2");
    let b = Workbook::open(&data, None).unwrap();
    let (_, text, _) = b.read_rows("预算 十月", 1, 9).unwrap();
    assert!(
        text.contains("C=2026-10-01") && text.contains("D=12.5%"),
        "{text}"
    );
    // what it made can be changed like any other
    let out = apply(
        &data,
        &[
            b.plan_add("预算 十月", 2, &[vec!["水费".into(), "60".into()]])
                .unwrap()
                .op,
        ],
    )
    .unwrap();
    assert_eq!(
        value(&sheet_of(&out, "预算 十月"), 3, 1),
        Data::String("水费".into())
    );
    let shown = report(&sheets, &sheets).into_result();
    assert!(shown.preview[1].contains("| 房租 | 3000 | 2026-10-01 | 12.5% | =B2*2 |"));
    assert!(new_xlsx(&[], None).is_err());
}

#[test]
fn a_part_is_limited_by_what_it_unpacks_to() {
    let data = book_of(&[("S", &numbered(300))], &[], "");
    let data = lie_about_size(data, "xl/worksheets/sheet1.xml", 1500);
    let mut open = crate::Open::new("x.xlsx");
    open.limits.max_part = 2000;
    // ZIP 头说得比真的小：zip 包自己就按声明的大小停下，算坏了，不会一直解压下去
    let result = crate::edit::edit(&data, &open, &one_change("A1", "9"));
    assert!(matches!(result, Err(Error::Damaged { .. })), "{result:?}");
    // 调用方的上限比部件小：报太大，不说坏了
    let honest = book_of(&[("S", &numbered(300))], &[], "");
    let result = Workbook::read(&honest, 2000, None, None);
    assert!(
        matches!(result, Err(Error::TooLarge { .. })),
        "{:?}",
        result.err()
    );
}

#[test]
fn lowercase_references_are_written_in_capitals() {
    let data = book_of(&[("S", &numbered(5))], &[], "");
    let b = Workbook::open(&data, None).unwrap();
    let out = apply(
        &data,
        &[
            b.plan_cell("S", "B1", "=sum(a2:a4)").unwrap().op,
            b.plan_add("S", 1, &[vec!["9".into()]]).unwrap().op,
        ],
    )
    .unwrap();
    assert_eq!(formula_of_cell(&out, "S", "B1"), "SUM(A3:A5)");
    assert!(
        b.plan_cell("S", "A1", "=a1+1")
            .unwrap_err()
            .contains("循环引用")
    );
    assert_eq!(
        formula_for_file(r#"if(a1="abc",'my sheet'!a1,Tbl[[#this row],[col]],_xlfn.ifna(b2,0))"#)
            .unwrap(),
        r#"IF(A1="abc",'my sheet'!A1,TBL[[#this row],[col]],_xlfn.IFNA(B2,0))"#
    );
}

#[test]
fn dates_excel_cannot_show_stay_text() {
    let t = |v: &str, d1904| typed(v, None, false, false, d1904).unwrap();
    assert_eq!(t("1900-01-01", false), Typed::Text("1900-01-01".into()));
    assert_eq!(t("1899-12-31", false), Typed::Text("1899-12-31".into()));
    assert_eq!(t("1900-03-01", false), Typed::Date(61.0));
    assert_eq!(t("1904-01-02", true), Typed::Date(1.0));
    assert_eq!(t("1903-12-31", true), Typed::Text("1903-12-31".into()));
}

#[test]
fn text_that_looks_like_an_ooxml_escape_survives() {
    let text = "_x0041_ 和 _x005f_";
    let data = book_of(&[("S", &numbered(2))], &[], "");
    let out = crate::edit::edit(&data, &crate::Open::new("x.xlsx"), &one_change("A1", text))
        .unwrap()
        .bytes
        .unwrap();
    assert_eq!(value(&sheet_of(&out, "S"), 1, 1), Data::String(text.into()));
    let made = create(
        &[NewSheet {
            name: "S".into(),
            rows: vec![vec!["h".into()], vec![text.into()]],
        }],
        None,
    )
    .unwrap()
    .bytes
    .unwrap();
    assert_eq!(
        value(&sheet_of(&made, "S"), 2, 1),
        Data::String(text.into())
    );
}

#[test]
fn functions_newer_than_the_file_format() {
    assert_eq!(
        formula_for_file("IFNA(A1,0)+STDEV.S(A1:A2)+CEILING.MATH(1)+DAYS(A1,A2)").unwrap(),
        "_xlfn.IFNA(A1,0)+_xlfn.STDEV.S(A1:A2)+_xlfn.CEILING.MATH(1)+_xlfn.DAYS(A1,A2)"
    );
    assert!(formula_for_file("TEXTSPLIT(A1,\",\")").is_err());
    assert!(formula_for_file("VSTACK(A1:A2,B1:B2)").is_err());
    assert!(formula_for_file("LET(x,1,x+1)").is_err());
}

#[test]
fn a_new_header_keeps_dates_and_percents() {
    let made = create(
        &[NewSheet {
            name: "S".into(),
            rows: vec![
                vec!["2026-10-01".into(), "12.5%".into(), "名".into()],
                vec!["a".into(), "b".into(), "c".into()],
            ],
        }],
        None,
    )
    .unwrap()
    .bytes
    .unwrap();
    let (_, text, _) = Workbook::open(&made, None)
        .unwrap()
        .read_rows("S", 1, 1)
        .unwrap();
    assert!(
        text.contains("A=2026-10-01") && text.contains("B=12.5%"),
        "{text}"
    );
}

#[test]
fn a_preview_runs_every_check() {
    let mut open = crate::Open::new("预算.xlsx");
    open.limits.max_file = BASELINE_INPUT.len() as u64;
    let request = Edit {
        add_rows: vec![crate::edit::AddRows {
            sheet: "预算 表".into(),
            after: 5,
            rows: vec![vec!["很长很长的一行字".repeat(20); 8]; 50],
        }],
        check_only: true,
        ..Edit::default()
    };
    let result = crate::edit::edit(BASELINE_INPUT, &open, &request);
    assert!(matches!(result, Err(Error::TooLarge { .. })), "{result:?}");
}

#[test]
fn plain_messages() {
    let spanning = r#"<sheetData><row r="1"><c r="A1"><f>SUM(a:b!A1)</f></c></row></sheetData>"#;
    let odd = r#"<sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData><conditionalFormatting sqref="A:A"><cfRule type="expression" priority="1"><formula>A1&gt;0</formula></cfRule></conditionalFormatting>"#;
    let data = book_of(&[("跨", spanning), ("怪", odd)], &[], "");
    let b = Workbook::open(&data, None).unwrap();
    let why = b.plan_add("跨", 1, &[vec!["x".into()]]).unwrap_err();
    assert!(why.contains("A1：公式里有跨几张表的引用"), "{why}");
    let request = Edit {
        add_rows: vec![crate::edit::AddRows {
            sheet: "怪".into(),
            after: 1,
            rows: vec![vec!["x".into()]],
        }],
        ..Edit::default()
    };
    let result = crate::edit::edit(&data, &crate::Open::new("x.xlsx"), &request).unwrap();
    assert!(
        !result.rejected.is_empty() && !result.rejected[0].contains("密码"),
        "{:?}",
        result.rejected
    );
}
