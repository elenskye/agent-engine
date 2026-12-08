//! `excel_edit` 在表格对象里增删列、改列名（1.2.0 第 4 期 B 块，0015）：加的列进 `tableColumns`（列名照规矩、
//! 重名加数字、空的「列N」）、紧挨着最后一列右边加的扩进表格、删没人用的列、删被用着的列拒绝、改表头格子 = 改列名
//! （结构化引用跟着改，特殊字符照 Excel 的写法），独立核对能发现列名没跟上的。
#![cfg(feature = "samples")]

use engine_excel::edit::{AddCols, Change, DeleteCols, Edit, EditResult, edit};
use engine_excel::{Book, Error, Open, samples, verify};
use std::io::Read as _;

fn run(bytes: &[u8], request: &Edit) -> EditResult {
    edit(bytes, &Open::new("表.xlsx"), request).unwrap()
}

fn written(bytes: &[u8], request: &Edit) -> (Vec<u8>, EditResult) {
    let mut out = run(bytes, request);
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    (out.bytes.take().unwrap(), out)
}

fn book(bytes: &[u8]) -> Book {
    Book::open(bytes, &Open::new("表.xlsx")).unwrap()
}

fn part(bytes: &[u8], name: &str) -> String {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut out = String::new();
    zip.by_name(name).unwrap().read_to_string(&mut out).unwrap();
    out
}

fn columns(bytes: &[u8], table: &str) -> (String, Vec<String>) {
    let t = book(bytes)
        .tables()
        .into_iter()
        .find(|t| t.name == table)
        .unwrap();
    (t.area.to_string(), t.columns)
}

fn text(bytes: &[u8], sheet: &str, col: u32, row: u32) -> Option<String> {
    book(bytes)
        .sheet(sheet)
        .unwrap()
        .cell(col, row)
        .map(|c| c.value.display())
}

fn formula(bytes: &[u8], sheet: &str, col: u32, row: u32) -> Option<String> {
    book(bytes)
        .sheet(sheet)
        .unwrap()
        .cell(col, row)
        .and_then(|c| c.formula.clone())
}

fn add_cols(after: &str, from_row: u32, cols: &[&[&str]]) -> Edit {
    Edit {
        add_cols: vec![AddCols {
            sheet: "订单".into(),
            after: after.into(),
            from_row,
            cols: cols
                .iter()
                .map(|c| c.iter().map(|v| v.to_string()).collect())
                .collect(),
        }],
        ..Edit::default()
    }
}

fn delete_cols(cols: &[&str]) -> Edit {
    Edit {
        delete_cols: vec![DeleteCols {
            sheet: "订单".into(),
            cols: cols.iter().map(|c| c.to_string()).collect(),
        }],
        ..Edit::default()
    }
}

fn change(cell: &str, value: &str) -> Edit {
    Edit {
        changes: vec![Change {
            sheet: "订单".into(),
            cell: cell.into(),
            value: value.into(),
        }],
        ..Edit::default()
    }
}

#[test]
fn columns_added_inside_join_the_table() {
    let source = samples::ledger_xlsx();
    let (out, result) = written(&source, &add_cols("D", 1, &[&["折扣", "1", "0.9", "1"]]));
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w == "表格对象「订单」加了一列「折扣」"),
        "{:?}",
        result.warnings
    );
    let (area, names) = columns(&out, "订单");
    assert_eq!(area, "A1:G4");
    assert_eq!(
        names,
        ["单号", "客户", "单价", "数量", "折扣", "金额", "备注"]
    );
    // 计算列挪到 F，公式照旧
    assert_eq!(
        formula(&out, "订单", 6, 2).as_deref(),
        Some("订单[[#This Row],[单价]]*订单[[#This Row],[数量]]")
    );
    // 重名加数字，表头格子写成列名；没给表头的起「列N」
    let (out, _) = written(&source, &add_cols("B", 1, &[&["单价"]]));
    assert_eq!(columns(&out, "订单").1[2], "单价2");
    assert_eq!(text(&out, "订单", 3, 1).as_deref(), Some("单价2"));
    let (out, _) = written(&source, &add_cols("A", 2, &[&["x"], &["y"]]));
    assert_eq!(&columns(&out, "订单").1[1..3], ["列1", "列2"]);
    assert_eq!(text(&out, "订单", 2, 1).as_deref(), Some("列1"));
    assert_eq!(text(&out, "订单", 3, 2).as_deref(), Some("y"));
    // 数写成字当列名
    let (out, _) = written(&source, &add_cols("C", 1, &[&["2026"]]));
    assert_eq!(columns(&out, "订单").1[3], "2026");
    assert_eq!(text(&out, "订单", 4, 1).as_deref(), Some("2026"));
}

#[test]
fn a_column_right_after_the_last_one_extends_the_table() {
    let source = samples::ledger_xlsx();
    let (out, _) = written(&source, &add_cols("F", 1, &[&["经手人", "王"]]));
    let (area, names) = columns(&out, "订单");
    assert_eq!(area, "A1:G4");
    assert_eq!(names.last().unwrap(), "经手人");
    assert!(part(&out, "xl/tables/table1.xml").contains("<autoFilter ref=\"A1:G4\"/>"));
    // 隔一列加的不进表格
    let (out, _) = written(&source, &add_cols("G", 1, &[&["旁注"]]));
    assert_eq!(columns(&out, "订单").0, "A1:F4");
}

#[test]
fn columns_nobody_uses_can_go() {
    let source = samples::ledger_xlsx();
    let (out, result) = written(&source, &delete_cols(&["F"]));
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w == "表格对象「订单」删了一列「备注」")
    );
    let (area, names) = columns(&out, "订单");
    assert_eq!(area, "A1:E4");
    assert_eq!(names.len(), 5);
    // 被别处的公式、自己的计算列用着的列拒绝，说出在哪
    let why = run(&source, &delete_cols(&["B"])).rejected.join("\n");
    assert!(
        why.contains("列「客户」被公式用着，不能删")
            && why.contains("「汇总」B1 =COUNTA(订单[客户])"),
        "{why}"
    );
    let why = run(&source, &delete_cols(&["C"])).rejected.join("\n");
    assert!(why.contains("计算列「金额」"), "{why}");
    // 删光所有列拒绝
    let why = run(&source, &delete_cols(&["A", "B", "C", "D", "E", "F"]))
        .rejected
        .join("\n");
    assert!(why.contains("删光了表格对象「订单」"), "{why}");
}

#[test]
fn header_cells_rename_columns_and_their_references() {
    let source = samples::ledger_xlsx();
    let (out, result) = written(&source, &change("B1", "顾客"));
    assert!(
        result
            .preview
            .iter()
            .any(|l| l == "「汇总」B1 =COUNTA(订单[客户]) → =COUNTA(订单[顾客])"),
        "{:?}",
        result.preview
    );
    assert_eq!(columns(&out, "订单").1[1], "顾客");
    assert_eq!(
        formula(&out, "汇总", 2, 1).as_deref(),
        Some("COUNTA(订单[顾客])")
    );
    // 有空格的列名照 Excel 的写法加括号；计算列、定义的名称都跟着
    let (out, _) = written(&source, &change("C1", "单 价"));
    let xml = part(&out, "xl/tables/table1.xml");
    assert!(xml.contains("name=\"单 价\""), "{xml}");
    assert!(xml.contains("订单[[#This Row],[单 价]]"), "{xml}");
    assert_eq!(
        formula(&out, "订单", 5, 3).as_deref(),
        Some("订单[[#This Row],[单 价]]*订单[[#This Row],[数量]]")
    );
    let (out, _) = written(&source, &change("E1", "总额"));
    assert!(part(&out, "xl/workbook.xml").contains(">订单[总额]</definedName>"));
    // 和别的列重名：加数字，表头格子跟着写
    let (out, result) = written(&source, &change("B1", "单价"));
    assert_eq!(columns(&out, "订单").1[1], "单价2");
    assert_eq!(text(&out, "订单", 2, 1).as_deref(), Some("单价2"));
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w.contains("写成了「单价2」"))
    );
}

#[test]
fn the_check_catches_columns_that_did_not_follow() {
    let source = samples::ledger_xlsx();
    let open = Open::new("表.xlsx");
    // 改了表头、tableColumn 没跟着改名：核对不过
    let ask = change("B1", "顾客");
    let (good, _) = written(&source, &ask);
    verify::compare(&source, &good, &ask, &open).unwrap();
    let bad = swapped(
        &good,
        "xl/tables/table1.xml",
        "name=\"顾客\"",
        "name=\"客户\"",
    );
    assert_eq!(
        verify::compare(&source, &bad, &ask, &open).unwrap_err(),
        Error::VerifyFailed
    );
    // 公式没跟着改名：核对不过
    let at = (1..=4)
        .map(|i| format!("xl/worksheets/sheet{i}.xml"))
        .find(|p| part(&good, p).contains("COUNTA(订单[顾客])"))
        .unwrap();
    let bad = swapped(&good, &at, "COUNTA(订单[顾客])", "COUNTA(订单[客户])");
    assert_eq!(
        verify::compare(&source, &bad, &ask, &open).unwrap_err(),
        Error::VerifyFailed
    );
    // 加的列没进 tableColumns：核对不过
    let ask = add_cols("D", 1, &[&["折扣"]]);
    let (good, _) = written(&source, &ask);
    verify::compare(&source, &good, &ask, &open).unwrap();
    let xml = part(&good, "xl/tables/table1.xml");
    let from = xml
        .split("<tableColumn ")
        .find(|c| c.contains("name=\"折扣\""))
        .map(|c| format!("<tableColumn {}", &c[..c.find("/>").unwrap() + 2]))
        .unwrap();
    let bad = swapped(&good, "xl/tables/table1.xml", &from, "");
    assert_eq!(
        verify::compare(&source, &bad, &ask, &open).unwrap_err(),
        Error::VerifyFailed
    );
}

/// 换掉 `name` 部件里的一段（别的照抄）。
fn swapped(bytes: &[u8], name: &str, from: &str, to: &str) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let file = f.name().unwrap().to_string();
        let mut text = vec![];
        f.read_to_end(&mut text).unwrap();
        if file == name {
            let t = String::from_utf8(text).unwrap();
            assert!(t.contains(from), "{name} 里没有 {from}");
            text = t.replacen(from, to, 1).into_bytes();
        }
        w.start_file(file, zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut w, &text).unwrap();
    }
    w.finish().unwrap().into_inner()
}

#[test]
fn the_check_keeps_column_names_verbatim() {
    // 列名只差大小写、空格也算没跟上
    let source = samples::ledger_xlsx();
    let open = Open::new("表.xlsx");
    let ask = change("B1", "Client");
    let (good, _) = written(&source, &ask);
    verify::compare(&source, &good, &ask, &open).unwrap();
    for wrong in ["COUNTA(订单[client])", "COUNTA(订单[Cli ent])"] {
        let bad = swapped(
            &good,
            "xl/worksheets/sheet3.xml",
            "COUNTA(订单[Client])",
            wrong,
        );
        assert_eq!(
            verify::compare(&source, &bad, &ask, &open).unwrap_err(),
            Error::VerifyFailed
        );
    }
}

/// 给表格「订单」（id 1）的第 `column` 列（列 id）挂一个切片器。
fn with_slicer(bytes: &[u8], column: u32) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let name = f.name().unwrap().to_string();
        let mut text = vec![];
        f.read_to_end(&mut text).unwrap();
        w.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut w, &text).unwrap();
    }
    w.start_file(
        "xl/slicerCaches/slicerCache1.xml",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><slicerCacheDefinition xmlns=\"http://schemas.microsoft.com/office/spreadsheetml/2009/9/main\" xmlns:x15=\"http://schemas.microsoft.com/office/spreadsheetml/2010/11/main\" name=\"切片器_客户\" sourceName=\"客户\"><extLst><x:ext xmlns:x=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" uri=\"{{2F2917AC-EB37-4324-AD4E-5DD8C200BD13}}\"><x15:tableSlicerCache tableId=\"1\" column=\"{column}\"/></x:ext></extLst></slicerCacheDefinition>"
    );
    std::io::Write::write_all(&mut w, xml.as_bytes()).unwrap();
    w.finish().unwrap().into_inner()
}

#[test]
fn slicer_columns_are_not_renamed_or_deleted() {
    // 「客户」列（id 2）上有切片器
    let source = with_slicer(&samples::ledger_xlsx(), 2);
    for ask in [change("B1", "顾客"), delete_cols(&["B"])] {
        let out = run(&source, &ask);
        assert!(
            out.bytes.is_none() && out.rejected.join("").contains("切片器"),
            "{:?}",
            out.rejected
        );
    }
    // 别的列照改
    written(&source, &change("A1", "编号"));
}

#[test]
fn deleting_a_filtered_column_shows_its_hidden_rows() {
    // 「备注」列（F，colId 5）上有筛选条件，藏着第 3 行
    let source = swapped(
        &samples::ledger_xlsx(),
        "xl/tables/table1.xml",
        "<autoFilter ref=\"A1:F4\"/>",
        "<autoFilter ref=\"A1:F4\"><filterColumn colId=\"5\"><filters><filter val=\"加急\"/></filters></filterColumn></autoFilter>",
    );
    let sheet = part(&source, "xl/worksheets/sheet2.xml");
    let row3 = sheet
        .split("<row r=\"3\"")
        .nth(1)
        .unwrap()
        .split('>')
        .next()
        .unwrap()
        .to_string();
    let source = swapped(
        &source,
        "xl/worksheets/sheet2.xml",
        &format!("<row r=\"3\"{row3}>"),
        &format!("<row r=\"3\"{row3} hidden=\"1\">"),
    );
    let (out, result) = written(&source, &delete_cols(&["F"]));
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w.contains("藏起来的行都显示出来")),
        "{:?}",
        result.warnings
    );
    assert!(!part(&out, "xl/worksheets/sheet2.xml").contains("hidden=\"1\""));
    assert!(!part(&out, "xl/tables/table1.xml").contains("filterColumn"));
}
