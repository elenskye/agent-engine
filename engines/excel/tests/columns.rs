//! 增删列走公开入口：.xlsx 的合计扩进新列、读回；CSV 没改的字节原样；拒绝的整批不交文件。
use engine_excel::{
    Book, Open, Value,
    edit::{AddCols, Change, DeleteCols, Edit, NewSheet, create, edit},
};

fn months() -> Vec<u8> {
    let rows = [
        vec!["项目", "一月", "二月", "合计"],
        vec!["房租", "3000", "3100", "=SUM(B2:C2)"],
        vec!["水电", "100", "120", "=SUM(B3:C3)"],
        vec!["合计", "=SUM(B2:B3)", "=SUM(C2:C3)", "=SUM(D2:D3)"],
    ];
    create(
        &[NewSheet {
            name: "开销".into(),
            rows: rows
                .iter()
                .map(|r| r.iter().map(|s| s.to_string()).collect())
                .collect(),
        }],
        None,
    )
    .unwrap()
    .bytes
    .unwrap()
}

fn add(after: &str, values: &[&str]) -> AddCols {
    AddCols {
        sheet: "开销".into(),
        after: after.into(),
        cols: vec![values.iter().map(|v| v.to_string()).collect()],
        from_row: 1,
    }
}

#[test]
fn a_month_column_joins_the_totals() {
    let open = Open::new("开销.xlsx");
    let request = Edit {
        add_cols: vec![add("C", &["三月", "3200", "130", "=SUM(D2:D3)"])],
        ..Edit::default()
    };
    let result = edit(&months(), &open, &request).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    assert_eq!(
        result.warnings,
        [
            "表「开销」D2（=SUM(B2:C2)） 的范围会扩进新列",
            "表「开销」D3（=SUM(B3:C3)） 的范围会扩进新列",
        ]
    );
    let out = result.bytes.unwrap();
    let sheet = Book::open(&out, &open).unwrap().sheet("开销").unwrap();
    let formula = |col, row| sheet.cell(col, row).unwrap().formula.clone();
    assert_eq!(sheet.cell(4, 1).unwrap().value, Value::Text("三月".into()));
    assert_eq!(sheet.cell(5, 1).unwrap().value, Value::Text("合计".into()));
    assert_eq!(formula(5, 2).as_deref(), Some("SUM(B2:D2)"));
    assert_eq!(formula(4, 4).as_deref(), Some("SUM(D2:D3)"));
    assert_eq!(formula(5, 4).as_deref(), Some("SUM(E2:E3)"));
}

#[test]
fn deleting_columns_and_changing_cells_use_the_letters_as_read() {
    let open = Open::new("开销.xlsx");
    let request = Edit {
        changes: vec![Change {
            sheet: "开销".into(),
            cell: "C2".into(),
            value: "3300".into(),
        }],
        add_cols: vec![add("", &["序号", "1", "2"])],
        delete_cols: vec![DeleteCols {
            sheet: "开销".into(),
            cols: vec!["B".into()],
        }],
        ..Edit::default()
    };
    let out = edit(&months(), &open, &request).unwrap().bytes.unwrap();
    let sheet = Book::open(&out, &open).unwrap().sheet("开销").unwrap();
    assert_eq!(sheet.cell(1, 1).unwrap().value, Value::Text("序号".into()));
    assert_eq!(sheet.cell(2, 1).unwrap().value, Value::Text("项目".into()));
    assert_eq!(sheet.cell(3, 2).unwrap().value, Value::Number(3300.0));
    assert_eq!(
        sheet.cell(4, 2).unwrap().formula.as_deref(),
        Some("SUM(C2:C2)")
    );
    assert_eq!(
        sheet.cell(3, 4).unwrap().formula.as_deref(),
        Some("SUM(C2:C3)")
    );
}

#[test]
fn a_gbk_csv_gets_a_column_and_keeps_its_other_bytes() {
    let gbk = encoding_rs::GBK;
    let input = gbk
        .encode("城市,人口,备注\r\n北京,2189,\"首都, 直辖市\"\r\n上海,2487,\r\n")
        .0;
    let mut open = Open::new("城市.csv");
    open.encoding = Some("gbk");
    let request = Edit {
        add_cols: vec![AddCols {
            sheet: String::new(),
            after: "A".into(),
            cols: vec![vec!["省份".into(), "北京".into(), "上海".into()]],
            from_row: 1,
        }],
        delete_cols: vec![DeleteCols {
            sheet: String::new(),
            cols: vec!["B".into()],
        }],
        ..Edit::default()
    };
    let out = edit(&input, &open, &request).unwrap().bytes.unwrap();
    assert_eq!(
        out,
        gbk.encode("城市,省份,备注\r\n北京,北京,\"首都, 直辖市\"\r\n上海,上海,\r\n")
            .0
            .as_ref()
    );
}

#[test]
fn a_refused_column_keeps_the_whole_batch_back() {
    let open = Open::new("开销.xlsx");
    let request = Edit {
        changes: vec![Change {
            sheet: "开销".into(),
            cell: "B2".into(),
            value: "1".into(),
        }],
        delete_cols: vec![DeleteCols {
            sheet: "开销".into(),
            cols: vec!["B".into(), "不是列".into()],
        }],
        ..Edit::default()
    };
    let result = edit(&months(), &open, &request).unwrap();
    assert!(result.bytes.is_none());
    assert_eq!(
        result.rejected,
        [
            "表「开销」：「不是列」不是列字母（写 D 这样的）",
            "表「开销」B2 所在列也在删除清单中",
        ]
    );
}
