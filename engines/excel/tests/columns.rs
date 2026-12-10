//! 增删列走公开入口：.xlsx 的合计扩进新列、读回；CSV 没改的字节原样；拒绝的整批不交文件。
use engine_excel::{
    Book, Open, Value,
    edit::{AddCols, AddRows, Change, DeleteCols, DeleteRows, Edit, NewSheet, create, edit},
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
    // 合计扩进新列是跟着这一项改的：进预览，items 里标 follow
    assert!(result.warnings.is_empty(), "{:?}", result.warnings);
    assert_eq!(
        result.preview[1..],
        [
            "表「开销」D2（=SUM(B2:C2)）的范围扩进了新列",
            "表「开销」D3（=SUM(B3:C3)）的范围扩进了新列",
        ]
    );
    let follow: Vec<_> = result.items.iter().filter(|i| i.follow).collect();
    assert_eq!(follow.len(), 2);
    assert_eq!(follow[0].op, "add_cols");
    assert_eq!(follow[0].at, "D2");
    assert_eq!(follow[0].before.as_deref(), Some("=SUM(B2:C2)"));
    assert_eq!(follow[0].after.as_deref(), Some("=SUM(B2:D2)"));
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

fn add_row(after: u32, values: &[&str]) -> AddRows {
    AddRows {
        sheet: "开销".into(),
        after,
        rows: vec![values.iter().map(|v| v.to_string()).collect()],
    }
}

#[test]
fn rows_and_columns_are_added_in_one_batch() {
    // 同一批既加行又加列（`docs/decisions.md`「改与建」）：新行的值照改之前的列排，新列在新行里空着；新行的公式照改之前的列、跟着加的列挪；合计两个方向都扩
    let open = Open::new("开销.xlsx");
    let request = Edit {
        add_rows: vec![add_row(3, &["网费", "50", "60", "=SUM(B4:C4)"])],
        add_cols: vec![add("C", &["三月", "3200", "130"])],
        ..Edit::default()
    };
    let result = edit(&months(), &open, &request).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    let ops: Vec<(&str, bool)> = result
        .items
        .iter()
        .map(|i| (i.op.as_str(), i.follow))
        .collect();
    assert_eq!(ops[0], ("add_rows", false));
    assert!(ops.contains(&("add_cols", false)));
    let out = result.bytes.unwrap();
    let sheet = Book::open(&out, &open).unwrap().sheet("开销").unwrap();
    let formula = |col, row| sheet.cell(col, row).unwrap().formula.clone();
    let value = |col, row| sheet.cell(col, row).map(|c| c.value.clone());
    assert_eq!(value(1, 4), Some(Value::Text("网费".into())));
    assert_eq!(value(3, 4), Some(Value::Number(60.0)));
    // 交叉格空着
    assert!(matches!(value(4, 4), None | Some(Value::Empty)));
    // 新行里的公式照改之前的列（B:C），和别的行的合计一样扩进加在 C 后面的新列
    assert_eq!(formula(5, 4).as_deref(), Some("SUM(B4:D4)"));
    // 原来的合计：行扩进新行，列扩进新列
    assert_eq!(formula(2, 5).as_deref(), Some("SUM(B2:B4)"));
    assert_eq!(formula(5, 2).as_deref(), Some("SUM(B2:D2)"));
    assert_eq!(formula(5, 5).as_deref(), Some("SUM(E2:E4)"));
    // 新列只填原有的行
    assert_eq!(value(4, 2), Some(Value::Number(3200.0)));
    assert_eq!(value(4, 3), Some(Value::Number(130.0)));
}

#[test]
fn a_new_row_value_on_a_deleted_column_is_refused() {
    let open = Open::new("开销.xlsx");
    let request = Edit {
        add_rows: vec![add_row(3, &["网费", "50", "60"])],
        delete_cols: vec![DeleteCols {
            sheet: "开销".into(),
            cols: vec!["B".into()],
        }],
        ..Edit::default()
    };
    let result = edit(&months(), &open, &request).unwrap();
    assert!(result.bytes.is_none(), "{:?}", result.preview);
    assert_eq!(
        result.rejected,
        ["表「开销」第 3 行后加的行：第 2 个值「50」落在这一批要删的 B 列"]
    );
    let refused = &result.items[0];
    assert_eq!((refused.op.as_str(), refused.index), ("add_rows", 0));
    assert_eq!(refused.notes, result.rejected);
    // 那一格空着就照做：新行在删掉 B 列以后跟着左移
    let request = Edit {
        add_rows: vec![add_row(3, &["网费", "", "60"])],
        delete_cols: vec![DeleteCols {
            sheet: "开销".into(),
            cols: vec!["B".into()],
        }],
        ..Edit::default()
    };
    let out = edit(&months(), &open, &request).unwrap().bytes.unwrap();
    let sheet = Book::open(&out, &open).unwrap().sheet("开销").unwrap();
    assert_eq!(sheet.cell(1, 4).unwrap().value, Value::Text("网费".into()));
    assert_eq!(sheet.cell(2, 4).unwrap().value, Value::Number(60.0));
    assert_eq!(
        sheet.cell(2, 5).unwrap().formula.as_deref(),
        Some("SUM(B2:B4)")
    );
}

#[test]
fn deleting_rows_while_adding_a_column() {
    let open = Open::new("开销.xlsx");
    let request = Edit {
        add_cols: vec![AddCols {
            from_row: 2,
            ..add("C", &["3200", "", "=SUM(D2:D3)"])
        }],
        delete_rows: vec![DeleteRows {
            sheet: "开销".into(),
            rows: vec![3],
        }],
        ..Edit::default()
    };
    let result = edit(&months(), &open, &request).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    let out = result.bytes.unwrap();
    let sheet = Book::open(&out, &open).unwrap().sheet("开销").unwrap();
    assert_eq!(sheet.cell(4, 2).unwrap().value, Value::Number(3200.0));
    // 新列的公式照改之前的行，删了第 3 行跟着缩
    assert_eq!(
        sheet.cell(4, 3).unwrap().formula.as_deref(),
        Some("SUM(D2:D2)")
    );
    assert_eq!(sheet.cell(1, 3).unwrap().value, Value::Text("合计".into()));
}

#[test]
fn a_csv_gets_rows_and_columns_in_one_batch() {
    let open = Open::new("城市.csv");
    let input = b"city,pop\nBeijing,2189\nShanghai,2487\n";
    let request = Edit {
        add_rows: vec![AddRows {
            sheet: String::new(),
            after: 2,
            rows: vec![vec!["Tianjin".into(), "1363".into()]],
        }],
        add_cols: vec![AddCols {
            sheet: String::new(),
            after: "A".into(),
            cols: vec![vec!["code".into(), "BJ".into(), "SH".into()]],
            from_row: 1,
        }],
        ..Edit::default()
    };
    let result = edit(input, &open, &request).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    assert_eq!(
        result.bytes.unwrap(),
        b"city,code,pop\nBeijing,BJ,2189\nTianjin,,1363\nShanghai,SH,2487\n"
    );
}
