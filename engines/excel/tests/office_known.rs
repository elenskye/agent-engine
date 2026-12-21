//! 修过的三条已知问题交给真 Excel（`docs/decisions.md`「借本机 Excel」）：
//! - 带修改权限密码、建议只读的表：`excel_calc`、`excel_pages` 不卡在 Excel 的密码框、只读框上；
//! - 模拟运算表：在输入格上面加一行、左边加一列以后，Excel 重算出的值照新的输入格算；
//! - 带拍摄方向的照片：插进去以后 Excel 里是什么样子（页图存下来人看，`samples/out/office-known/photo-page.png`）。
//!
//! 样本都是 Excel 自己存的或引擎新建的：前两条先借槽位让 Excel 另存出带 `fileSharing` 的、建出模拟运算表的那份。
//! 一共开 Excel 7 次。要装着 Excel，标 `#[ignore]`，跑之前问站主，串行：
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
    assert_eq!(warnings.matches("带拍摄方向").count(), 2, "{warnings}");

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
    eprintln!("页图：{DIR}/photo-page.png（三张图各是什么样子，人看）");
}
