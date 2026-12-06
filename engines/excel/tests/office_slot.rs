//! 借本机 Excel 的槽位（engine-core `office`，`core/docs/design.md` §13）真跑一遍：放副本 → 打开 → 重算 → 存 →
//! 读回 → 关掉。要本机装着 Excel，标 `#[ignore]`，串行跑：
//! `cargo test -p engine-excel --test office_slot -- --ignored --test-threads=1`

#![cfg(target_os = "macos")]

use engine_core::{Cancel, office};
use engine_excel::{
    Book, Open, Value,
    edit::{NewSheet, create},
};
use std::time::Duration;

const RECALC: &str = r#"on run argv
set bookName to item 1 of argv
tell application "Microsoft Excel"
    with timeout of 45 seconds
        repeat 100 times
            if exists workbook bookName then exit repeat
            delay 0.2
        end repeat
        set b to workbook bookName
        calculate (worksheet 1 of b)
        save b
        close b saving no
    end timeout
end tell
return "ok"
end run"#;

#[test]
#[ignore = "要本机装着 Excel"]
fn excel_recalculates_a_copy_in_the_slot() {
    if !office::installed(office::App::Excel) {
        eprintln!("没装 Excel，跳过");
        return;
    }
    let rows = [
        ["项目", "金额"],
        ["甲", "3"],
        ["乙", "4"],
        ["合计", "=SUM(B2:B3)"],
    ];
    let bytes = create(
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
    let cancel = Cancel::new();
    let mut slot = office::Slot::take(office::App::Excel, &cancel).unwrap();
    let path = slot.put("xlsx", &bytes).unwrap();
    slot.open(&path).unwrap();
    let name = office::Slot::name(&path);
    assert_eq!(
        slot.script(RECALC, &[name.as_str()], Duration::from_secs(60))
            .unwrap(),
        "ok"
    );
    let saved = slot.read(&path).unwrap();
    drop(slot);
    assert!(!path.exists(), "副本用完就删");
    let sheet = Book::open(&saved, &Open::new("budget.xlsx"))
        .unwrap()
        .sheet("预算")
        .unwrap();
    assert_eq!(sheet.cell(2, 4).unwrap().value, Value::Number(7.0));
}
