//! 验证公开写入入口、独立核对能发现错误，以及 Excel 真正打开后的公式结果。
use engine_excel::{
    Cancel, Error, Open,
    edit::{Change, Edit, NewSheet, create, edit},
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
    request.delete_rows.push(engine_excel::edit::DeleteRows {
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

    let dir = std::env::temp_dir().join(format!("engine-excel-recalc-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    for (name, bytes, total_row, expected) in
        [("new", source, 4, 7.0), ("edited", changed, 5, 15.0)]
    {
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
    }
    fs::remove_dir_all(dir).unwrap();
}
