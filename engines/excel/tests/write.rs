//! 验证公开写入入口、独立核对能发现错误，以及 Excel 真正打开后的公式结果。
use engine_excel::{
    Cancel, Error, Limits, Open,
    edit::{Change, DeleteRows, Edit, NewSheet, create, create_limited, edit},
    verify,
};

#[test]
fn independent_check_detects_lost_or_unrequested_cells() {
    let sheets = [NewSheet {
        name: "预算".into(),
        rows: vec![
            vec!["项目".into(), "金额".into()],
            vec!["A".into(), "3".into()],
        ],
    }];
    let source = create(&sheets, None).unwrap().bytes.unwrap();
    let open = Open::new("budget.xlsx");
    let mut request = Edit {
        changes: vec![Change {
            sheet: String::new(),
            cell: "B2".into(),
            value: "7".into(),
        }],
        ..Edit::default()
    };
    assert_eq!(
        verify::compare(&source, &source, &request, &open),
        Err(Error::VerifyFailed)
    );
    let changed = edit(&source, &open, &request).unwrap().bytes.unwrap();
    request.changes[0].value = "8".into();
    assert_eq!(
        verify::compare(&source, &changed, &request, &open),
        Err(Error::VerifyFailed)
    );
    request.changes[0].cell = "B3".into();
    assert_eq!(
        verify::compare(&source, &changed, &request, &open),
        Err(Error::VerifyFailed)
    );
    request.delete_rows.push(DeleteRows {
        sheet: String::new(),
        rows: Vec::new(),
    });
    let invalid = edit(&source, &open, &request).unwrap();
    assert!(!invalid.rejected.is_empty() && invalid.bytes.is_none());
    let cancel = Cancel::new();
    cancel.cancel();
    assert!(matches!(
        create(&sheets, Some(&cancel)),
        Err(Error::Cancelled)
    ));
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "借本机 Microsoft Excel 打开合成样本、重算并保存临时副本"]
fn excel_opens_and_recalculates() {
    use engine_excel::{Book, Value, edit::AddRows};
    use std::{fs, process::Command};

    let rows = [
        ["项目", "金额"],
        ["甲", "3"],
        ["乙", "4"],
        ["合计", "=SUM(B2:B3)"],
    ];
    let source = create(
        &[NewSheet {
            name: "预算".into(),
            rows: rows
                .iter()
                .map(|r| r.iter().map(|s| s.to_string()).collect())
                .collect(),
        }],
        None,
    )
    .unwrap()
    .bytes
    .unwrap();
    let open = Open::new("budget.xlsx");
    let changes = Edit {
        changes: vec![Change {
            sheet: "预算".into(),
            cell: "B2".into(),
            value: "6".into(),
        }],
        add_rows: vec![AddRows {
            sheet: "预算".into(),
            after: 3,
            rows: vec![vec!["丙".into(), "5".into()]],
        }],
        ..Edit::default()
    };
    let changed = edit(&source, &open, &changes).unwrap().bytes.unwrap();
    let (functions, request) = functions_book();
    let functions = edit(&functions, &open, &request).unwrap().bytes.unwrap();

    let dir = std::env::temp_dir().join(format!("engine-excel-recalc-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    for (name, bytes, total_row, expected) in [
        ("new", source, 4, 7.0),
        ("edited", changed, 5, 15.0),
        ("functions", functions, 4, 7.0),
    ] {
        let input = dir.join(format!("{name}-{}.xlsx", std::process::id()));
        fs::write(&input, bytes).unwrap();
        // 用系统的打开文件事件把这份临时副本交给 Excel，按唯一文件名定位工作簿。
        assert!(
            Command::new("/usr/bin/open")
                .args(["-g", "-b", "com.microsoft.Excel"])
                .arg(&input)
                .status()
                .unwrap()
                .success()
        );
        let script = r#"on run argv
set testName to item 1 of argv
tell application "Microsoft Excel"
    with timeout of 45 seconds
        repeat 100 times
            if exists workbook testName then exit repeat
            delay 0.2
        end repeat
        set testBook to workbook testName
        try
            calculate (worksheet 1 of testBook)
            save testBook
        on error msg number num
            close testBook saving no
            error msg number num
        end try
        close testBook saving no
    end timeout
end tell
end run"#;
        let run = Command::new("/usr/bin/osascript")
            .arg("-e")
            .arg(script)
            .arg(input.file_name().unwrap())
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "Excel 未完成打开、重算和保存：{}",
            String::from_utf8_lossy(&run.stderr)
        );
        let bytes = fs::read(&input).unwrap();
        let sheet = Book::open(&bytes, &open).unwrap().sheet("预算").unwrap();
        let cell = sheet.cell(2, total_row).unwrap();
        assert_eq!(cell.value, Value::Number(expected));
        assert_eq!(cell.formula, Some(format!("SUM(B2:B{})", total_row - 1)));
        if name == "functions" {
            // 新函数没写成 #NAME?：IFNA+XLOOKUP、STDEV.S、DAYS、CEILING.MATH，删行后都还对
            let at = |col: u32, row: u32| sheet.cell(col, row).unwrap().value.clone();
            assert_eq!(at(3, 2), Value::Number(4.0));
            assert!(
                matches!(at(3, 3), Value::Number(x) if (x - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-6)
            );
            assert_eq!(at(3, 4), Value::Number(9.0));
            assert_eq!(at(4, 4), Value::Number(3.0));
        }
    }
    fs::remove_dir_all(dir).unwrap();
}

/// Excel 2010 以后的函数，加一处删行：(新建的工作簿, 删掉第 4 行的请求)。
fn functions_book() -> (Vec<u8>, Edit) {
    let rows = [
        vec!["项目", "金额", "检查", ""],
        vec!["甲", "3", r#"=IFNA(XLOOKUP("乙",A2:A4,B2:B4),0)"#, ""],
        vec!["乙", "4", "=STDEV.S(B2:B3)", ""],
        vec!["删", "100", "", ""],
        vec![
            "合计",
            "=SUM(B2:B4)",
            r#"=DAYS("2026-01-10","2026-01-01")"#,
            "=CEILING.MATH(2.1)",
        ],
    ];
    let source = create(
        &[NewSheet {
            name: "预算".into(),
            rows: rows
                .iter()
                .map(|r| r.iter().map(|s| s.to_string()).collect())
                .collect(),
        }],
        None,
    )
    .unwrap()
    .bytes
    .unwrap();
    let request = Edit {
        delete_rows: vec![DeleteRows {
            sheet: "预算".into(),
            rows: vec![4],
        }],
        ..Edit::default()
    };
    (source, request)
}

#[test]
fn newer_functions_are_written_for_excel() {
    let (source, request) = functions_book();
    let open = Open::new("budget.xlsx");
    let edited = edit(&source, &open, &request).unwrap();
    assert!(edited.rejected.is_empty(), "{:?}", edited.rejected);
    let bytes = edited.bytes.unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut xml = String::new();
    std::io::Read::read_to_string(
        &mut zip.by_name("xl/worksheets/sheet1.xml").unwrap(),
        &mut xml,
    )
    .unwrap();
    for f in [
        r#"<f>_xlfn.IFNA(_xlfn.XLOOKUP("乙",A2:A3,B2:B3),0)</f>"#,
        "<f>_xlfn.STDEV.S(B2:B3)</f>",
        "<f>SUM(B2:B3)</f>",
        "<f>_xlfn.CEILING.MATH(2.1)</f>",
    ] {
        assert!(xml.contains(f), "{f}\n{xml}");
    }
}

#[test]
fn a_new_workbook_has_size_limits() {
    let sheets = [NewSheet {
        name: "大".into(),
        rows: vec![vec!["一行字".repeat(30); 10]; 400],
    }];
    let tight = Limits {
        max_file: 4 * 1024,
        ..Limits::default()
    };
    assert!(matches!(
        create_limited(&sheets, &tight, None),
        Err(Error::TooLarge { .. })
    ));
    let tight = Limits {
        max_part: 16 * 1024,
        ..Limits::default()
    };
    assert!(matches!(
        create_limited(&sheets, &tight, None),
        Err(Error::TooLarge { .. })
    ));
    assert!(create_limited(&sheets, &Limits::default(), None).is_ok());
}

/// 增删列的 Excel 验收：加一个月（每行合计扩进新列，新列写合计）、删一列（合计缩回），
/// Excel 打开不弹修复（弹了脚本就等不到工作簿）、重算、另存，读回的结果对。
#[cfg(target_os = "macos")]
#[test]
#[ignore = "借本机 Microsoft Excel 打开合成样本、重算并保存临时副本"]
fn excel_recalculates_after_column_edits() {
    use engine_excel::{
        Book, Value,
        edit::{AddCols, DeleteCols},
    };
    use std::fs;

    let rows = [
        vec!["项目", "一月", "二月", "合计"],
        vec!["房租", "3", "4", "=SUM(B2:C2)"],
        vec!["水电", "1", "2", "=SUM(B3:C3)"],
        vec!["合计", "=SUM(B2:B3)", "=SUM(C2:C3)", "=SUM(D2:D3)"],
    ];
    let source = create(
        &[NewSheet {
            name: "预算".into(),
            rows: rows
                .iter()
                .map(|r| r.iter().map(|s| s.to_string()).collect())
                .collect(),
        }],
        None,
    )
    .unwrap()
    .bytes
    .unwrap();
    let open = Open::new("budget.xlsx");
    let added = edit(
        &source,
        &open,
        &Edit {
            add_cols: vec![AddCols {
                sheet: "预算".into(),
                after: "C".into(),
                cols: vec![["三月", "5", "6", "=SUM(D2:D3)"].map(String::from).to_vec()],
                from_row: 1,
            }],
            ..Edit::default()
        },
    )
    .unwrap()
    .bytes
    .unwrap();
    let deleted = edit(
        &source,
        &open,
        &Edit {
            delete_cols: vec![DeleteCols {
                sheet: "预算".into(),
                cols: vec!["B".into()],
            }],
            ..Edit::default()
        },
    )
    .unwrap()
    .bytes
    .unwrap();

    let dir = std::env::temp_dir().join(format!("engine-excel-cols-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    // 每格：(列, 行, 公式, 重算后的值)
    type Expected = Vec<(u32, u32, &'static str, f64)>;
    let cases: [(&str, Vec<u8>, Expected); 2] = [
        (
            "added",
            added,
            vec![
                (5, 2, "SUM(B2:D2)", 12.0),
                (5, 3, "SUM(B3:D3)", 9.0),
                (4, 4, "SUM(D2:D3)", 11.0),
                (5, 4, "SUM(E2:E3)", 21.0),
            ],
        ),
        (
            "deleted",
            deleted,
            vec![
                (3, 2, "SUM(B2:B2)", 4.0),
                (2, 4, "SUM(B2:B3)", 6.0),
                (3, 4, "SUM(C2:C3)", 6.0),
            ],
        ),
    ];
    for (name, bytes, expected) in cases {
        let path = dir.join(format!("{name}-{}.xlsx", std::process::id()));
        fs::write(&path, bytes).unwrap();
        recalc_in_excel(&path);
        let bytes = fs::read(&path).unwrap();
        let sheet = Book::open(&bytes, &open).unwrap().sheet("预算").unwrap();
        for (col, row, formula, value) in expected {
            let cell = sheet.cell(col, row).unwrap();
            assert_eq!(cell.formula.as_deref(), Some(formula), "{name} {col},{row}");
            assert_eq!(cell.value, Value::Number(value), "{name} {col},{row}");
        }
    }
    fs::remove_dir_all(dir).unwrap();
}

/// 删列删掉了条件格式的左上角、整条数据验证、一个超链接，冻结线左边少了一列：Excel 打开不要修复，存回以后
/// 条件格式的公式、冻结线、剩下的超链接位置照引擎写的。
#[cfg(all(target_os = "macos", feature = "samples"))]
#[test]
#[ignore = "借本机 Microsoft Excel 打开合成样本、重算并保存临时副本"]
fn excel_opens_files_after_rules_follow_deleted_columns() {
    use engine_excel::edit::DeleteCols;
    use engine_excel::{Book, Value, samples};
    use std::fs;
    use std::io::Read;

    let rows: Vec<Vec<String>> = (1..=4)
        .map(|r| (0..4).map(|c| (r * 10 + c).to_string()).collect())
        .collect();
    let source = create(
        &[NewSheet {
            name: "表".into(),
            rows,
        }],
        None,
    )
    .unwrap()
    .bytes
    .unwrap();
    let part = |bytes: &[u8], name: &str| {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut s = String::new();
        zip.by_name(name).unwrap().read_to_string(&mut s).unwrap();
        s
    };
    let sheet = part(&source, "xl/worksheets/sheet1.xml");
    let views = r#"<sheetViews><sheetView workbookViewId="0"><pane xSplit="2" ySplit="1" topLeftCell="C2" activePane="bottomRight" state="frozen"/><selection pane="topRight" activeCell="C1" sqref="C1"/><selection pane="bottomLeft" activeCell="A2" sqref="A2"/><selection pane="bottomRight" activeCell="D3" sqref="D3"/></sheetView></sheetViews>"#;
    let rules = r#"<conditionalFormatting sqref="B2:C4"><cfRule type="expression" dxfId="0" priority="1"><formula>B2&gt;20</formula></cfRule></conditionalFormatting><dataValidations count="2"><dataValidation type="whole" operator="greaterThan" sqref="B2:B4"><formula1>0</formula1></dataValidation><dataValidation type="whole" operator="greaterThan" sqref="D2:D4"><formula1>0</formula1></dataValidation></dataValidations><hyperlinks><hyperlink ref="B1" location="'表'!A1" display="x"/><hyperlink ref="D1" location="'表'!C4" display="y"/></hyperlinks>"#;
    let at = sheet
        .find("<cols>")
        .or_else(|| sheet.find("<sheetData"))
        .unwrap();
    let mut sheet = format!("{}{views}{}", &sheet[..at], &sheet[at..]);
    let end = sheet.find("</sheetData>").unwrap() + "</sheetData>".len();
    sheet.insert_str(end, rules);
    // 条件格式要一条 dxf（排在 cellStyles 后面）
    let styles = part(&source, "xl/styles.xml");
    let styles = match styles.find("<dxfs") {
        Some(_) => styles,
        None => styles.replace(
            "</cellStyles>",
            r#"</cellStyles><dxfs count="1"><dxf><font><b/></font></dxf></dxfs>"#,
        ),
    };
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&source)).unwrap();
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let name = f.name().unwrap().to_string();
        let mut b = vec![];
        f.read_to_end(&mut b).unwrap();
        match name.as_str() {
            "xl/worksheets/sheet1.xml" => b = sheet.clone().into_bytes(),
            "xl/styles.xml" => b = styles.clone().into_bytes(),
            _ => {}
        }
        parts.push((name, b));
    }
    let refs: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    let source = samples::zipped(&refs);

    let open = Open::new("rules.xlsx");
    let result = edit(
        &source,
        &open,
        &Edit {
            delete_cols: vec![DeleteCols {
                sheet: "表".into(),
                cols: vec!["B".into()],
            }],
            ..Edit::default()
        },
    )
    .unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    assert_eq!(result.warnings.len(), 2, "{:?}", result.warnings);
    let dir = std::env::temp_dir().join(format!("engine-excel-rules-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join(format!("rules-{}.xlsx", std::process::id()));
    fs::write(&path, result.bytes.unwrap()).unwrap();
    recalc_in_excel(&path);
    let saved = fs::read(&path).unwrap();
    let book = Book::open(&saved, &open).unwrap();
    assert_eq!(
        book.sheet("表").unwrap().cell(2, 2).unwrap().value,
        Value::Number(22.0)
    );
    let xml = part(&saved, "xl/worksheets/sheet1.xml");
    for want in [
        r#"xSplit="1""#,
        r#"<conditionalFormatting sqref="B2:B4">"#,
        "<formula>B2&gt;20</formula>",
        r#"sqref="C2:C4""#,
        "C4",
    ] {
        assert!(xml.contains(want), "{want}\n{xml}");
    }
    assert!(!xml.contains(r#"sqref="B2:B4"><formula1>"#), "{xml}");
    fs::remove_dir_all(dir).unwrap();
}

/// 用系统的打开文件事件把临时副本交给 Excel，按文件名找到工作簿，重算、保存、关掉。
#[cfg(target_os = "macos")]
fn recalc_in_excel(path: &std::path::Path) {
    use std::process::Command;
    assert!(
        Command::new("/usr/bin/open")
            .args(["-g", "-b", "com.microsoft.Excel"])
            .arg(path)
            .status()
            .unwrap()
            .success()
    );
    let script = r#"on run argv
set testName to item 1 of argv
tell application "Microsoft Excel"
    with timeout of 45 seconds
        repeat 100 times
            if exists workbook testName then exit repeat
            delay 0.2
        end repeat
        set testBook to workbook testName
        try
            calculate (worksheet 1 of testBook)
            save testBook
        on error msg number num
            close testBook saving no
            error msg number num
        end try
        close testBook saving no
    end timeout
end tell
end run"#;
    let run = Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(script)
        .arg(path.file_name().unwrap())
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "Excel 未完成打开、重算和保存：{}",
        String::from_utf8_lossy(&run.stderr)
    );
}

/// `excel_sheet` 改名、挪动、复制、新建以后，Excel 打开不要修复，跨表公式、定义的名称都还算得对。
/// 新表里的公式没有缓存的结果，读回来有值就是 Excel 重算过。
#[cfg(all(target_os = "macos", feature = "samples"))]
#[test]
#[ignore = "借本机 Microsoft Excel 打开合成样本、重算并保存临时副本"]
fn excel_opens_sheet_changes() {
    use engine_excel::sheets::{AddSheet, CopySheet, MoveSheet, RenameSheet, SheetEdit};
    use engine_excel::{Book, Value, samples};
    use std::{fs, process::Command};

    let open = Open::new("sheets.xlsx");
    let req = SheetEdit {
        rename: vec![
            RenameSheet {
                sheet: "预算 表".into(),
                to: "收支's 表".into(),
            },
            RenameSheet {
                sheet: "参数".into(),
                to: "Params".into(),
            },
        ],
        moves: vec![MoveSheet {
            sheet: "汇总".into(),
            to: 1,
        }],
        copy: vec![CopySheet {
            sheet: "汇总".into(),
            name: "汇总 副本".into(),
            after: None,
        }],
        add: vec![AddSheet {
            name: "新表".into(),
            after: None,
            rows: vec![vec!["='预算 表'!B4*2".into(), "=合计格+参数!A1".into()]],
        }],
        ..SheetEdit::default()
    };
    let out = engine_excel::sheets::edit(&samples::sheets_plain_xlsx(), &open, &req)
        .unwrap()
        .bytes
        .unwrap();

    let dir = std::env::temp_dir().join(format!("engine-excel-sheets-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let input = dir.join(format!("sheets-{}.xlsx", std::process::id()));
    fs::write(&input, out).unwrap();
    assert!(
        Command::new("/usr/bin/open")
            .args(["-g", "-b", "com.microsoft.Excel"])
            .arg(&input)
            .status()
            .unwrap()
            .success()
    );
    let script = r#"on run argv
set testName to item 1 of argv
tell application "Microsoft Excel"
    with timeout of 45 seconds
        repeat 100 times
            if exists workbook testName then exit repeat
            delay 0.2
        end repeat
        set testBook to workbook testName
        try
            repeat with i from 1 to (count of worksheets of testBook)
                calculate (worksheet i of testBook)
            end repeat
            save testBook
        on error msg number num
            close testBook saving no
            error msg number num
        end try
        close testBook saving no
    end timeout
end tell
end run"#;
    let run = Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(script)
        .arg(input.file_name().unwrap())
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "Excel 未完成打开、重算和保存：{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let bytes = fs::read(&input).unwrap();
    let book = Book::open(&bytes, &open).unwrap();
    let names: Vec<&str> = book.sheets.iter().map(|s| s.name.as_str()).collect();
    // 副本先放在原表后面（第 3 个），再把「汇总」挪到第 1 个，别的保持先后
    assert_eq!(names, ["汇总", "收支's 表", "汇总 副本", "Params", "新表"]);
    let at = |sheet: &str, col: u32, row: u32| {
        book.sheet(sheet).unwrap().cell(col, row).unwrap().clone()
    };
    for s in ["汇总", "汇总 副本"] {
        let b1 = at(s, 2, 1);
        assert_eq!(b1.value, Value::Number(6240.0), "{s}");
        assert_eq!(b1.formula.as_deref(), Some("'收支''s 表'!B4+合计格"), "{s}");
    }
    assert_eq!(at("收支's 表", 2, 4).value, Value::Number(3120.0));
    assert_eq!(at("新表", 1, 1).value, Value::Number(6240.0));
    assert_eq!(at("新表", 2, 1).value, Value::Number(3121.0));
    fs::remove_dir_all(dir).unwrap();
}

/// 有表格对象的表在中间加行、删行：Excel 打开不弹修复，读回的表格范围对，计算列填进新行、汇总行重算对。
#[cfg(all(target_os = "macos", feature = "samples"))]
#[test]
#[ignore = "借本机 Microsoft Excel 打开合成样本、重算并保存临时副本"]
fn excel_opens_table_row_edits() {
    use engine_excel::edit::AddRows;
    use engine_excel::{Book, Value, samples};
    use std::fs;

    let open = Open::new("tables.xlsx");
    let source = samples::tables_xlsx();
    let added = edit(
        &source,
        &open,
        &Edit {
            add_rows: vec![AddRows {
                sheet: "明细".into(),
                after: 3,
                rows: vec![["李", "5", "2"].map(String::from).to_vec()],
            }],
            ..Edit::default()
        },
    )
    .unwrap()
    .bytes
    .unwrap();
    let deleted = edit(
        &source,
        &open,
        &Edit {
            delete_rows: vec![DeleteRows {
                sheet: "明细".into(),
                rows: vec![2],
            }],
            ..Edit::default()
        },
    )
    .unwrap()
    .bytes
    .unwrap();

    let dir = std::env::temp_dir().join(format!("engine-excel-tables-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    // (名字, 字节, 表格的末行, 要核对的格子：(列, 行, 重算后的值))
    type Case = (&'static str, Vec<u8>, u32, Vec<(u32, u32, f64)>);
    let cases: [Case; 2] = [
        (
            "added",
            added,
            6,
            vec![(4, 4, 10.0), (4, 6, 36.0), (7, 1, 36.0)],
        ),
        (
            "deleted",
            deleted,
            4,
            vec![(4, 2, 10.0), (4, 4, 14.0), (7, 1, 14.0)],
        ),
    ];
    for (name, bytes, last_row, expected) in cases {
        let path = dir.join(format!("{name}-{}.xlsx", std::process::id()));
        fs::write(&path, bytes).unwrap();
        recalc_in_excel(&path);
        let bytes = fs::read(&path).unwrap();
        let book = Book::open(&bytes, &open).unwrap();
        let table = book
            .tables()
            .into_iter()
            .find(|t| t.name == "明细")
            .unwrap();
        assert_eq!(
            (table.area.first_row, table.area.last_row, table.totals_row),
            (1, last_row, true),
            "{name}"
        );
        let sheet = book.sheet("明细").unwrap();
        for (col, row, value) in expected {
            let cell = sheet.cell(col, row).unwrap();
            assert_eq!(cell.value, Value::Number(value), "{name} {col},{row}");
        }
    }
    fs::remove_dir_all(dir).unwrap();
}

/// 工作簿不在 `xl/` 下（根关系指过去，工作簿的关系写绝对路径）也照样能改：按关系找工作簿、它的关系和样式。
#[test]
fn a_workbook_outside_xl_can_be_edited() {
    use engine_excel::{Book, Value, edit::AddRows};
    use std::io::{Read, Write};
    let sheets = [NewSheet {
        name: "预算".into(),
        rows: vec![
            vec!["项目".into(), "金额".into()],
            vec!["房租".into(), "3000".into()],
            vec!["合计".into(), "=SUM(B2:B2)".into()],
        ],
    }];
    let plain = create(&sheets, None).unwrap().bytes.unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(plain)).unwrap();
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let mut text = String::new();
        f.read_to_string(&mut text).unwrap();
        let (name, text) = match f.name().unwrap().as_ref() {
            "xl/workbook.xml" => ("Book/Main.xml".to_string(), text),
            "xl/_rels/workbook.xml.rels" => (
                "Book/_rels/Main.xml.rels".to_string(),
                text.replace("Target=\"", "Target=\"/xl/"),
            ),
            n => (
                n.to_string(),
                text.replace("\"/xl/workbook.xml\"", "\"/Book/Main.xml\"")
                    .replace("\"xl/workbook.xml\"", "\"/Book/Main.xml\""),
            ),
        };
        w.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        w.write_all(text.as_bytes()).unwrap();
    }
    let source = w.finish().unwrap().into_inner();
    let open = Open::new("moved.xlsx");
    let request = Edit {
        changes: vec![Change {
            sheet: String::new(),
            cell: "B2".into(),
            value: "3100".into(),
        }],
        add_rows: vec![AddRows {
            sheet: String::new(),
            after: 2,
            rows: vec![vec!["水电".into(), "120".into()]],
        }],
        ..Edit::default()
    };
    let edited = edit(&source, &open, &request).unwrap();
    assert!(edited.rejected.is_empty(), "{:?}", edited.rejected);
    let bytes = edited.bytes.unwrap();
    let names: Vec<String> = zip::ZipArchive::new(std::io::Cursor::new(bytes.clone()))
        .unwrap()
        .file_names()
        .map(|n| n.unwrap().into_owned())
        .collect();
    assert!(names.contains(&"Book/Main.xml".to_string()), "{names:?}");
    assert!(!names.iter().any(|n| n == "xl/workbook.xml"), "{names:?}");
    let book = Book::open(&bytes, &open).unwrap();
    let sheet = book.sheet("").unwrap();
    let at = |col: u32, row: u32| {
        sheet
            .rows
            .iter()
            .find(|r| r.row == row)
            .and_then(|r| r.cell(col))
            .map(|c| (c.value.clone(), c.formula.clone()))
    };
    assert_eq!(at(1, 1).unwrap().0, Value::Text("项目".into()));
    assert_eq!(at(2, 2).unwrap().0, Value::Number(3100.0));
    assert_eq!(at(1, 3).unwrap().0, Value::Text("水电".into()));
    assert_eq!(at(2, 4).unwrap().1.as_deref(), Some("SUM(B2:B2)"));
}
