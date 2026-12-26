//! 修过的已知问题交给真 Excel（`docs/decisions.md`「借本机 Excel」）：
//! - 带修改权限密码、建议只读的表：`excel_calc`、`excel_pages` 不卡在 Excel 的密码框、只读框上；
//! - 模拟运算表：在输入格上面加一行、左边加一列以后，Excel 重算出的值照新的输入格算；
//! - 带拍摄方向的照片：转正后插进去，Excel 里三张都是正的（页图存下来人看，`samples/out/office-known/photo-page.png`）。
//! - 跨几张表的引用（`一:三!C5`）：只在其中一张表上增删行列时 Excel 改不改它，引擎照不照着做。
//! - 排序：文字的先后（标点、数字、连字符、重音、全角、汉字）和 Excel 一样不一样。
//!
//! 样本都是 Excel 自己存的或引擎新建的：前两条先借槽位让 Excel 另存出带 `fileSharing` 的、建出模拟运算表的那份。
//! 一共开 Excel 9 次。要装着 Excel，标 `#[ignore]`，跑之前问站主，串行：
//! `cargo test -p engine-excel --features samples --test office_known -- --ignored --test-threads=1`

#![cfg(all(target_os = "macos", feature = "samples"))]

mod common;
use common::zip::part_text;
use engine_core::call::{AttachmentContent, LocalHost, Output};
use engine_core::{Cancel, office};
use engine_excel::edit::{NewSheet, create};
use engine_excel::{Book, Open, Value as Cell, samples};
use serde_json::{Value, json};
use std::time::Duration;

const DIR: &str = "samples/out/office-known";
/// 测试用的修改权限密码（和 `samples/README.md` 里 `locked.xlsx` 的打开密码同一个）。
const PASSWORD: &str = "engine-excel-test";

/// 另存一份带修改权限密码、建议只读的（`fileSharing`）。
const RESERVED: &str = r#"on run argv
set bookName to item 1 of argv
set outPath to item 2 of argv
set outName to item 3 of argv
set pw to item 4 of argv
tell application "Microsoft Excel"
with timeout of 100 seconds
repeat 200 times
try
if exists workbook bookName then exit repeat
end try
delay 0.2
end repeat
set b to workbook bookName
set how to ""
try
save workbook as b filename outPath file format workbook normal file format write reservation password pw read only recommended true
set how to "both"
end try
if how is "" then
try
save workbook as b filename outPath file format workbook normal file format write reservation password pw
set how to "password"
end try
end if
if how is "" then
set read only recommended of b to true
repeat 30 times
try
save workbook as b filename outPath file format workbook normal file format
set how to "recommended"
exit repeat
end try
delay 1
end repeat
end if
if how is "" then return "unsaved"
close workbook outName saving no
end timeout
end tell
return how
end run"#;

/// 建两个模拟运算表（一维：列输入 B1；二维：行输入 B1、列输入 B2），算一遍，在原处存。
const WHAT_IF: &str = r#"on run argv
set bookName to item 1 of argv
tell application "Microsoft Excel"
with timeout of 100 seconds
repeat 200 times
try
if exists workbook bookName then exit repeat
end try
delay 0.2
end repeat
set b to workbook bookName
set s to worksheet 1 of b
data table (range "D3:E6" of s) column input (range "B1" of s)
data table (range "G3:I5" of s) row input (range "B1" of s) column input (range "B2" of s)
calculate s
save b
close b saving no
end timeout
end tell
return "ok"
end run"#;

fn excel() -> bool {
    let ok = office::installed(office::App::Excel);
    if !ok {
        eprintln!("没装 Excel，跳过");
    }
    ok
}

fn call(name: &str, args: Value) -> Output {
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    engine_excel::tools::call(name, &args, &host.ctx(&cancel))
        .unwrap_or_else(|e| panic!("{name}: {e:?}"))
}

fn bytes_of(out: &mut Output, name: &str) -> Vec<u8> {
    let att = out
        .attachments
        .pop()
        .unwrap_or_else(|| panic!("{name} 没交文件：{}", out.text));
    let AttachmentContent::Bytes(bytes) = att.content else {
        panic!("{name}：附件不是字节")
    };
    bytes
}

/// 改的工具：整批要过，附件存成 `DIR/<file>`，交回路径和结果。
fn step(name: &str, args: Value, file: &str) -> (String, Output) {
    let mut out = call(name, args);
    assert_eq!(out.data["rejected"], json!([]), "{name}: {}", out.text);
    let path = format!("{DIR}/{file}");
    std::fs::write(&path, bytes_of(&mut out, name)).unwrap();
    (path, out)
}

fn new_book(name: &str, rows: &[&[&str]]) -> Vec<u8> {
    std::fs::create_dir_all(DIR).unwrap();
    create(
        &[NewSheet {
            name: name.into(),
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

fn number(bytes: &[u8], sheet: &str, col: u32, row: u32) -> f64 {
    let book = Book::open(bytes, &Open::new("表.xlsx")).unwrap();
    match book
        .sheet(sheet)
        .unwrap()
        .cell(col, row)
        .map(|c| c.value.clone())
    {
        Some(Cell::Number(n)) => n,
        other => panic!("{sheet} 第 {col} 列第 {row} 行不是数：{other:?}"),
    }
}

#[test]
#[ignore = "要本机装着 Excel"]
fn a_reserved_book_is_calculated_and_paged_without_a_prompt() {
    if !excel() {
        return;
    }
    let start = new_book(
        "预算",
        &[
            &["项目", "金额"],
            &["房租", "3000"],
            &["水电", "120"],
            &["合计", "=SUM(B2:B3)"],
        ],
    );
    // Excel 自己另存出带修改权限密码、建议只读的一份
    let cancel = Cancel::new();
    let mut slot = office::Slot::take(office::App::Excel, &cancel).unwrap();
    let path = slot.put("xlsx", &start).unwrap();
    slot.open(&path).unwrap();
    let name = office::Slot::name(&path);
    let out = slot.reserve("xlsx");
    slot.renamed(&out);
    let out_name = office::Slot::name(&out);
    let args = [
        name.as_str(),
        &out.to_string_lossy(),
        out_name.as_str(),
        PASSWORD,
    ];
    let how = slot
        .script(RESERVED, &args, Duration::from_secs(110))
        .unwrap();
    eprintln!("Excel 另存成：{how}");
    assert!(
        ["both", "password", "recommended"].contains(&how.as_str()),
        "{how}"
    );
    let reserved = slot.read(&out).unwrap();
    drop(slot);
    let workbook = part_text(&reserved, "xl/workbook.xml");
    assert!(
        workbook.contains("<fileSharing") && workbook.contains("readOnlyRecommended=\"1\""),
        "{workbook}"
    );
    let file = format!("{DIR}/reserved.xlsx");
    std::fs::write(&file, &reserved).unwrap();

    // 不卡在密码框、只读框上：都在时限里回来，值是算过的
    let out = call("excel_calc", json!({ "file": file }));
    assert_eq!(out.data["formulas"], 1, "{}", out.text);
    assert!(
        out.text.contains("「预算」B4 =SUM(B2:B3) → 3120"),
        "{}",
        out.text
    );
    let out = call("excel_pages", json!({ "file": file }));
    assert_eq!(
        out.data["sheets"],
        json!([{ "sheet": "预算", "pages": 1 }]),
        "{}",
        out.text
    );
    // 原文件没动
    assert_eq!(std::fs::read(&file).unwrap(), reserved);

    // 再加上修改权限密码（Mac 的 Excel 不让脚本设，只能在这份 Excel 存的上面补属性；引擎交给 Excel 前整个去掉）
    let locked = common::zip::swapped(
        &reserved,
        "xl/workbook.xml",
        "<fileSharing ",
        "<fileSharing userName=\"某人\" reservationPassword=\"CAFE\" ",
    );
    let file = format!("{DIR}/reserved-password.xlsx");
    std::fs::write(&file, &locked).unwrap();
    let out = call("excel_calc", json!({ "file": file }));
    assert!(
        out.text.contains("「预算」B4 =SUM(B2:B3) → 3120"),
        "{}",
        out.text
    );
}

#[test]
#[ignore = "要本机装着 Excel"]
fn data_tables_still_use_their_inputs_after_rows_and_columns_move() {
    if !excel() {
        return;
    }
    // B1、B2 是输入格；E3、G3 = B1*10+B2。一维的表 D3:E6（D4:D6 代进 B1），二维的 G3:I5（H3:I3 代进 B1，G4:G5 代进 B2）
    let start = new_book(
        "表",
        &[
            &["甲", "2"],
            &["乙", "3"],
            &["", "", "", "", "=B1*10+B2", "", "=B1*10+B2", "1", "2"],
            &["", "", "", "1", "", "", "1"],
            &["", "", "", "2", "", "", "2"],
            &["", "", "", "3"],
        ],
    );
    let cancel = Cancel::new();
    let mut slot = office::Slot::take(office::App::Excel, &cancel).unwrap();
    let path = slot.put("xlsx", &start).unwrap();
    slot.open(&path).unwrap();
    let name = office::Slot::name(&path);
    assert_eq!(
        slot.script(WHAT_IF, &[name.as_str()], Duration::from_secs(110))
            .unwrap(),
        "ok"
    );
    let made = slot.read(&path).unwrap();
    drop(slot);
    let file = format!("{DIR}/what-if.xlsx");
    std::fs::write(&file, &made).unwrap();
    let xml = part_text(&made, "xl/worksheets/sheet1.xml");
    assert_eq!(xml.matches("t=\"dataTable\"").count(), 2, "{xml}");
    // Excel 自己算的：E4:E6、H4:I5
    let at = |b: &[u8], cells: &[(u32, u32)]| -> Vec<f64> {
        cells.iter().map(|&(c, r)| number(b, "表", c, r)).collect()
    };
    assert_eq!(at(&made, &[(5, 4), (5, 5), (5, 6)]), [13.0, 23.0, 33.0]);
    assert_eq!(
        at(&made, &[(8, 4), (9, 4), (8, 5), (9, 5)]),
        [11.0, 21.0, 12.0, 22.0]
    );

    // 输入格上面加一行、左边加一列；同一批把乙改成 5、二维表的第一个行值改成 7（存着的结果就都旧了）
    let (moved, _) = step(
        "excel_edit",
        json!({
            "file": file,
            "ops": [
                { "action": "set_cell", "cell": "B2", "value": "5" },
                { "action": "set_cell", "cell": "H3", "value": "7" },
                { "action": "add_rows", "after_row": 0, "data": [["新的一行"]] },
                { "action": "add_cols", "after_col": "", "data": [[]] }
            ]
        }),
        "what-if-moved.xlsx",
    );
    let written = std::fs::read(&moved).unwrap();
    let xml = part_text(&written, "xl/worksheets/sheet1.xml");
    assert!(
        xml.contains("ref=\"F5:F7\"") && xml.contains("ref=\"I5:J6\""),
        "{xml}"
    );
    assert_eq!(xml.matches("r1=\"C2\"").count(), 2, "{xml}");
    assert!(xml.contains("r2=\"C3\""), "{xml}");

    // Excel 打开重算、存回：照新的输入格（C2、C3）算。输入格没跟着挪的话，每格都是 C2*10+C3 = 25
    let back = engine_excel::office::saved_as_is(&written, "xlsx").unwrap();
    std::fs::write(format!("{DIR}/what-if-moved-by-excel.xlsx"), &back).unwrap();
    assert_eq!(at(&back, &[(6, 5), (6, 6), (6, 7)]), [15.0, 25.0, 35.0]);
    assert_eq!(
        at(&back, &[(9, 5), (10, 5), (9, 6), (10, 6)]),
        [71.0, 21.0, 72.0, 22.0]
    );
    let xml = part_text(&back, "xl/worksheets/sheet1.xml");
    assert_eq!(xml.matches("t=\"dataTable\"").count(), 2, "{xml}");
}

/// `logo.png`（120×40，左蓝右橙）转成 JPEG；`orientation` 不是 1 时在 SOI 后插一段只写了方向的 EXIF。
fn logo_jpeg(orientation: u16) -> Vec<u8> {
    let png = format!("{DIR}/logo.png");
    let jpeg = format!("{DIR}/logo.jpeg");
    std::fs::write(&png, samples::logo_png()).unwrap();
    let ok = std::process::Command::new("/usr/bin/sips")
        .args(["-s", "format", "jpeg", &png, "--out", &jpeg])
        .output()
        .unwrap();
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    let plain = std::fs::read(&jpeg).unwrap();
    if orientation == 1 {
        return plain;
    }
    let turned = samples::turned_jpeg(orientation, false);
    let len = u16::from_be_bytes([turned[4], turned[5]]) as usize;
    let mut out = plain[..2].to_vec();
    out.extend(&turned[2..4 + len]);
    out.extend(&plain[2..]);
    out
}

#[test]
#[ignore = "要本机装着 Excel"]
fn a_turned_photo_as_excel_shows_it() {
    if !excel() {
        return;
    }
    let start = new_book(
        "图",
        &[
            &["原样"],
            &[""],
            &[""],
            &[""],
            &["方向 6（要顺时针转 90° 才正）"],
            &[""],
            &[""],
            &[""],
            &["方向 3（倒着）"],
        ],
    );
    let file = format!("{DIR}/photo-start.xlsx");
    std::fs::write(&file, &start).unwrap();
    for (name, orientation) in [("plain.jpeg", 1), ("turned6.jpeg", 6), ("turned3.jpeg", 3)] {
        std::fs::write(format!("{DIR}/{name}"), logo_jpeg(orientation)).unwrap();
    }
    let (added, out) = step(
        "excel_image",
        json!({
            "file": file,
            "ops": [
                { "action": "add", "path": format!("{DIR}/plain.jpeg"), "at": "C1" },
                { "action": "add", "path": format!("{DIR}/turned6.jpeg"), "at": "C5" },
                { "action": "add", "path": format!("{DIR}/turned3.jpeg"), "at": "C9" }
            ]
        }),
        "photo-added.xlsx",
    );
    let warnings = out.data["warnings"].to_string();
    assert_eq!(warnings.matches("转正").count(), 2, "{warnings}");

    let mut out = call(
        "excel_pages",
        json!({ "file": added, "format": "png", "max_side": 2000 }),
    );
    assert_eq!(
        out.data["sheets"],
        json!([{ "sheet": "图", "pages": 1 }]),
        "{}",
        out.text
    );
    let page = bytes_of(&mut out, "excel_pages");
    std::fs::write(format!("{DIR}/photo-page.png"), page).unwrap();
    eprintln!("页图：{DIR}/photo-page.png（三张图都该是正的，人看）");
}

/// 跨几张表的引用在 Excel 里怎么改：「汇总」上每次先写好三条，再在跨度里的一张表上插一行、删一行、插一列、删一列，
/// 读回公式。交回一行一次：`表|动作|公式|公式|公式`。最后存回原处。
const SPAN_LINES: &str = r#"on run argv
set bookName to item 1 of argv
set found to ""
tell application "Microsoft Excel"
with timeout of 100 seconds
repeat 200 times
try
if exists workbook bookName then exit repeat
end try
delay 0.2
end repeat
delay 1
set b to workbook bookName
set gatherSheet to worksheet 4 of b
repeat with sheetName in {"一", "二", "三"}
set sheetName to sheetName as text
set s to worksheet sheetName of b
repeat with act in {"row+", "row-", "col+", "col-"}
set act to act as text
set formula of range "A1" of gatherSheet to "=SUM(一:三!C5)"
set formula of range "A2" of gatherSheet to "=SUM(一:三!B2:B6)"
set formula of range "A3" of gatherSheet to "=" & sheetName & "!C5"
if act is "row+" then insert into range (range "3:3" of s) shift shift down
if act is "row-" then delete range (range "3:3" of s) shift shift up
if act is "col+" then insert into range (range "B:B" of s) shift shift to right
if act is "col-" then delete range (range "A:A" of s) shift shift to left
set found to found & sheetName & "|" & act & "|" & (formula of range "A1" of gatherSheet) & "|" & (formula of range "A2" of gatherSheet) & "|" & (formula of range "A3" of gatherSheet) & linefeed
end repeat
end repeat
save b
close b saving no
end timeout
end tell
return found
end run"#;

/// Excel 的做法，照引擎里 `formula::SpanEdit` 的三种取名。`rows` 是 (表, 三维引用跟着挪了吗)；看不出是哪一种的交 `None`。
fn span_rule(rows: &[(&str, bool)]) -> Option<&'static str> {
    let of = |ends: bool| {
        rows.iter()
            .filter(move |(s, _)| (*s != "二") == ends)
            .map(|(_, moved)| *moved)
    };
    match (
        of(true).all(|m| m),
        of(true).any(|m| m),
        of(false).all(|m| m),
        of(false).any(|m| m),
    ) {
        (_, false, _, false) => Some("Stays"),
        (true, _, true, _) => Some("Follows"),
        (true, _, _, false) => Some("Ends"),
        _ => None,
    }
}

#[test]
fn span_rules_are_told_apart() {
    let rows = |a, b, c| [("一", a), ("二", b), ("三", c), ("一", a)];
    assert_eq!(span_rule(&rows(false, false, false)), Some("Stays"));
    assert_eq!(span_rule(&rows(true, true, true)), Some("Follows"));
    assert_eq!(span_rule(&rows(true, false, true)), Some("Ends"));
    assert_eq!(span_rule(&rows(true, false, false)), None);
    assert_eq!(span_rule(&rows(false, true, false)), None);
}

/// 跨几张表的引用（`一:三!C5`），只在其中一张表上增删行列，Excel 改不改它。引擎现在照 `SPAN_EDIT` 做；这里和它
/// 对不上时，失败的话里写着该把 `src/formula.rs` 的 `SPAN_EDIT` 改成哪一种（只改那一行）。
#[test]
#[ignore = "要本机装着 Excel"]
fn spans_when_one_sheet_gains_or_loses_lines() {
    if !excel() {
        return;
    }
    let rows: Vec<Vec<String>> = (1..=6)
        .map(|r| (1..=4).map(|c| (r * 10 + c).to_string()).collect())
        .collect();
    let mut sheets: Vec<NewSheet> = ["一", "二", "三"]
        .iter()
        .map(|n| NewSheet {
            name: n.to_string(),
            rows: rows.clone(),
        })
        .collect();
    sheets.push(NewSheet {
        name: "汇总".into(),
        rows: vec![
            vec!["=SUM(一:三!C5)".into()],
            vec!["=SUM(一:三!B2:B6)".into()],
        ],
    });
    std::fs::create_dir_all(DIR).unwrap();
    let start = create(&sheets, None).unwrap().bytes.unwrap();
    let file = format!("{DIR}/spans.xlsx");
    std::fs::write(&file, &start).unwrap();

    let cancel = Cancel::new();
    let mut slot = office::Slot::take(office::App::Excel, &cancel).unwrap();
    let path = slot.put("xlsx", &start).unwrap();
    slot.open(&path).unwrap();
    let name = office::Slot::name(&path);
    let said = slot
        .script(SPAN_LINES, &[name.as_str()], Duration::from_secs(110))
        .unwrap();
    let saved = slot.read(&path).unwrap();
    drop(slot);
    std::fs::write(format!("{DIR}/spans-by-excel.xlsx"), &saved).unwrap();
    eprintln!("Excel 改出来的：\n{said}");

    // 只点着这一张表的引用跟着挪以后该是什么（A3 那条，也证明脚本真的增删了）
    let moved = |act: &str| match act {
        "row+" => ("C6", "B2:B7"),
        "row-" => ("C4", "B2:B5"),
        "col+" => ("D5", "C2:C6"),
        _ => ("B5", "A2:A6"),
    };
    let lines: Vec<Vec<&str>> = said
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.split('|').collect())
        .collect();
    assert_eq!(lines.len(), 12, "{said}");
    let mut seen = vec![];
    for l in &lines {
        let (cell, area) = moved(l[1]);
        assert!(l[4].ends_with(&format!("!{cell}")), "脚本没增删成：{l:?}");
        for (got, old, new) in [(l[2], "C5", cell), (l[3], "B2:B6", area)] {
            let follows = got.contains(&format!("!{new})"));
            assert!(
                follows || got.contains(&format!("!{old})")),
                "既没留着也没跟着挪，三种都不是：{l:?}"
            );
            seen.push((l[0], follows));
        }
    }
    // 存下来的和界面上读到的一样（最后一次是在「三」上删列）
    let book = Book::open(&saved, &Open::new("表.xlsx")).unwrap();
    let kept = book
        .sheet("汇总")
        .unwrap()
        .cell(1, 1)
        .unwrap()
        .formula
        .clone();
    assert_eq!(
        kept.as_deref(),
        lines[11][2].strip_prefix('='),
        "另存以后变了"
    );
    let rule = span_rule(&seen).unwrap_or_else(|| panic!("看不出是哪一种：\n{said}"));

    // 引擎照同样的增删，写出来的公式要和 Excel 一样
    for l in &lines {
        let op = match l[1] {
            "row+" => {
                json!({ "action": "add_rows", "sheet": l[0], "after_row": 2, "data": [["9"]] })
            }
            "row-" => json!({ "action": "delete_rows", "sheet": l[0], "row_numbers": [3] }),
            "col+" => {
                json!({ "action": "add_cols", "sheet": l[0], "after_col": "A", "data": [["9"]] })
            }
            _ => json!({ "action": "delete_cols", "sheet": l[0], "columns": ["A"] }),
        };
        let (out, _) = step(
            "excel_edit",
            json!({ "file": file, "ops": [op] }),
            "spans-edited.xlsx",
        );
        let book = Book::open(&std::fs::read(&out).unwrap(), &Open::new("表.xlsx")).unwrap();
        let sheet = book.sheet("汇总").unwrap();
        for (r, want) in [(1, l[2]), (2, l[3])] {
            let got = format!("={}", sheet.cell(1, r).unwrap().formula.clone().unwrap());
            assert_eq!(
                got.replace('\'', ""),
                want.replace('\'', ""),
                "Excel 的做法是 {rule}：把 src/formula.rs 的 SPAN_EDIT 改成 SpanEdit::{rule}（{} {}）",
                l[0],
                l[1]
            );
        }
    }
}

/// 每一列各排各的（都没有表头），排完存回原处。参数：文件名、几列、几行。
const SORT_COLUMNS: &str = r#"on run argv
set bookName to item 1 of argv
set wide to (item 2 of argv) as integer
set tall to (item 3 of argv) as integer
tell application "Microsoft Excel"
with timeout of 100 seconds
repeat 200 times
try
if exists workbook bookName then exit repeat
end try
delay 0.2
end repeat
set b to workbook bookName
set s to worksheet 1 of b
repeat with c from 1 to wide
set letter to character c of "ABCDEFGHIJKLMNOPQRSTUVWXYZ"
sort (range (letter & "1:" & letter & tall) of s) key1 (range (letter & "1") of s) order1 sort ascending header header no
end repeat
save b
close b saving no
end timeout
end tell
return "ok"
end run"#;

/// 排序的文字先后：每一组先打乱，交给 Excel 排、引擎排，再比。「一定要一样」的组不一样就失败，话里有 Excel 排出来的
/// 次序：标点或数字不对改 `src/value.rs` 的 `SORT_ORDER`；汉字那几组只打印（引擎没有拼音表）。
#[test]
#[ignore = "要本机装着 Excel"]
fn text_sorts_in_excels_order() {
    if !excel() {
        return;
    }
    // (名字, 一定要一样吗, 字)
    let marks: Vec<String> = " !\"#$%&'()*,-./:;?@[\\]^_`{|}~+<=>"
        .chars()
        .map(|c| format!("x{c}y"))
        .collect();
    let words = |all: &[&str]| all.iter().map(|w| w.to_string()).collect::<Vec<_>>();
    let groups = [
        ("标点之间", true, marks),
        (
            "标点、数字、字母",
            true,
            words(&["xa", "x1", "x!", "x~", "x=", "x", "x9", "xz", "x y"]),
        ),
        (
            "连字符和撇号",
            true,
            words(&[
                "co-op", "coop", "coops", "co", "it's", "its", "itt", "x-1", "x1", "x2",
            ]),
        ),
        (
            "大小写和重音",
            true,
            words(&["Eb", "éa", "ea", "é", "e", "F", "ec", "f1"]),
        ),
        ("全角", true, words(&["ｂ1", "a2", "ａ1", "b2", "c"])),
        (
            "种类",
            true,
            words(&["TRUE", "b", "10", "'10", "", "FALSE", "2", "a"]),
        ),
        (
            "常用汉字",
            false,
            words(&["张", "李", "王", "赵", "阿", "陈", "林", "大", "z", "1"]),
        ),
        (
            "多音字、二级字、繁体",
            false,
            words(&[
                "重庆", "长沙", "鑫", "淼", "車", "车", "陳", "陈", "行", "银",
            ]),
        ),
    ];
    let tall = groups.iter().map(|g| g.2.len()).max().unwrap();
    let rows: Vec<Vec<String>> = (0..tall)
        .map(|r| {
            groups
                .iter()
                .map(|g| {
                    // 隔着取，打乱原来的次序
                    let n = g.2.len();
                    let step = if n % 7 == 0 { 5 } else { 7 };
                    if r < n {
                        g.2[(r * step + 3) % n].clone()
                    } else {
                        String::new()
                    }
                })
                .collect()
        })
        .collect();
    std::fs::create_dir_all(DIR).unwrap();
    let start = create(
        &[NewSheet {
            name: "排".into(),
            rows,
        }],
        None,
    )
    .unwrap()
    .bytes
    .unwrap();
    let file = format!("{DIR}/sort.xlsx");
    std::fs::write(&file, &start).unwrap();
    let ops: Vec<_> = (0..groups.len())
        .map(|c| {
            let col = (b'A' + c as u8) as char;
            json!({ "action": "sort", "range": format!("{col}1:{col}{tall}"), "header": false,
                    "by": [{ "column": col.to_string() }] })
        })
        .collect();
    let (ours, _) = step(
        "excel_edit",
        json!({ "file": file, "ops": ops }),
        "sort-ours.xlsx",
    );

    let cancel = Cancel::new();
    let mut slot = office::Slot::take(office::App::Excel, &cancel).unwrap();
    let path = slot.put("xlsx", &start).unwrap();
    slot.open(&path).unwrap();
    let name = office::Slot::name(&path);
    let (wide, high) = (groups.len().to_string(), tall.to_string());
    slot.script(
        SORT_COLUMNS,
        &[name.as_str(), wide.as_str(), high.as_str()],
        Duration::from_secs(110),
    )
    .unwrap();
    let theirs = slot.read(&path).unwrap();
    drop(slot);

    let column = |bytes: &[u8], c: usize| -> Vec<String> {
        let book = Book::open(bytes, &Open::new("表.xlsx")).unwrap();
        let sheet = book.sheet("排").unwrap();
        (1..=tall as u32)
            .map(|r| {
                sheet
                    .cell(c as u32 + 1, r)
                    .map_or(String::new(), |x| format!("{:?}", x.value))
            })
            .collect()
    };
    let ours = std::fs::read(&ours).unwrap();
    let mut wrong = vec![];
    for (c, (name, must, _)) in groups.iter().enumerate() {
        let (excel, engine) = (column(&theirs, c), column(&ours, c));
        let same = excel == engine;
        eprintln!(
            "{name}：{}\n  Excel {excel:?}\n  引擎  {engine:?}",
            if same { "一样" } else { "不一样" }
        );
        if *must && !same {
            wrong.push(*name);
        }
    }
    assert!(
        wrong.is_empty(),
        "和 Excel 的次序不一样：{wrong:?}（上面打印了 Excel 的次序）"
    );
}
