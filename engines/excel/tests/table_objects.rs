//! `excel_table` 的表格对象（`docs/decisions.md`「表格对象和透视表」）：建（有表头、没表头、带汇总行）、改（范围、改名、样式、
//! 开关汇总行）、删（结构化引用变普通引用、透视表的数据源跟着），读回的样子，独立核对能发现写错的。透视表的建、删
//! 在 `tests/pivots.rs`。
#![cfg(feature = "samples")]

mod common;
use common::zip::{part, swapped};
use engine_excel::edit::EditResult;
use engine_excel::table::{TableRequest, table};
use engine_excel::{Book, Error, Open, samples, verify};
use serde_json::{Value, json};
use std::io::Read as _;

fn request(v: Value) -> TableRequest {
    serde_json::from_value(v).unwrap()
}

fn run(bytes: &[u8], v: Value) -> EditResult {
    table(bytes, &Open::new("表.xlsx"), &request(v)).unwrap()
}

fn written(bytes: &[u8], v: Value) -> (Vec<u8>, EditResult) {
    let mut out = run(bytes, v);
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    (out.bytes.take().unwrap(), out)
}

fn book(bytes: &[u8]) -> Book {
    Book::open(bytes, &Open::new("表.xlsx")).unwrap()
}

fn formula(bytes: &[u8], sheet: &str, col: u32, row: u32) -> Option<String> {
    book(bytes)
        .sheet(sheet)
        .unwrap()
        .cell(col, row)
        .and_then(|c| c.formula.clone())
}

#[test]
fn new_tables_are_wired_like_excel() {
    let source = samples::budget_xlsx();
    let (out, result) = written(
        &source,
        json!({"add_tables": [{"sheet": "预算 表", "range": "A2:E5"}]}),
    );
    assert!(
        result
            .preview
            .iter()
            .any(|l| l.starts_with("新建表格对象「表1」：「预算 表」A2:E5")),
        "{:?}",
        result.preview
    );
    let tables = book(&out).tables();
    let t = tables.iter().find(|t| t.name == "表1").unwrap();
    assert_eq!(t.area.to_string(), "A2:E5");
    assert!(t.header_row && !t.totals_row);
    assert_eq!(t.style.as_deref(), Some("TableStyleMedium2"));
    let types = part(&out, "[Content_Types].xml").unwrap();
    assert!(types.contains("spreadsheetml.table+xml"));
    let xml = part(&out, "xl/tables/table1.xml").unwrap();
    assert!(xml.contains("<autoFilter ref=\"A2:E5\"/>"), "{xml}");
    // 没有表头行：列名「列N」，不写筛选，格子不动
    let (out, _) = written(
        &source,
        json!({"add_tables": [{"sheet": "预算 表", "range": "A3:E5", "header": false, "name": "无表头"}]}),
    );
    let t = book(&out)
        .tables()
        .into_iter()
        .find(|t| t.name == "无表头")
        .unwrap();
    assert!(!t.header_row);
    assert_eq!(t.columns[0], "列1");
    let xml = part(&out, "xl/tables/table1.xml").unwrap();
    assert!(
        xml.contains("headerRowCount=\"0\"") && !xml.contains("autoFilter"),
        "{xml}"
    );
}

#[test]
fn totals_rows_follow_excel_defaults() {
    let source = samples::ledger_xlsx();
    let (out, _) = written(
        &source,
        json!({"add_tables": [{"sheet": "流水", "range": "A1:E13", "name": "流水表", "totals_row": true}]}),
    );
    let t = book(&out)
        .tables()
        .into_iter()
        .find(|t| t.name == "流水表")
        .unwrap();
    assert_eq!(t.area.to_string(), "A1:E14");
    assert!(t.totals_row);
    // 第一列写「汇总」，最后一列全是数：求和
    let sheet = book(&out);
    let a14 = sheet
        .sheet("流水")
        .unwrap()
        .cell(1, 14)
        .map(|c| c.value.display());
    assert_eq!(a14.as_deref(), Some("汇总"));
    assert_eq!(
        formula(&out, "流水", 5, 14).as_deref(),
        Some("SUBTOTAL(109,流水表[金额])")
    );
    // 汇总行要放的那一行有内容：拒绝
    let why = run(
        &samples::budget_xlsx(),
        json!({"add_tables": [{"sheet": "预算 表", "range": "A2:E5", "totals_row": true}]}),
    )
    .rejected
    .join("\n");
    assert!(why.contains("A6:E6 里有内容"), "{why}");
}

#[test]
fn edits_rename_restyle_and_switch_totals() {
    let source = samples::ledger_xlsx();
    let (out, result) = written(
        &source,
        json!({"edit_tables": [{"table": "订单", "to": "订单表", "style": "TableStyleLight9"}]}),
    );
    assert!(
        result
            .preview
            .iter()
            .any(|l| l.contains("「汇总」B1 =COUNTA(订单[客户]) → =COUNTA(订单表[客户])")),
        "{:?}",
        result.preview
    );
    assert_eq!(
        formula(&out, "汇总", 2, 1).as_deref(),
        Some("COUNTA(订单表[客户])")
    );
    assert_eq!(
        formula(&out, "订单", 5, 2).as_deref(),
        Some("订单表[[#This Row],[单价]]*订单表[[#This Row],[数量]]")
    );
    let wb = part(&out, "xl/workbook.xml").unwrap();
    assert!(wb.contains(">订单表[金额]</definedName>"), "{wb}");
    let t = book(&out)
        .tables()
        .into_iter()
        .find(|t| t.name == "订单表")
        .unwrap();
    assert_eq!(t.style.as_deref(), Some("TableStyleLight9"));

    // 关汇总行：范围缩回、那一行清空；再开：照默认写
    let tables = samples::tables_xlsx();
    let (off, _) = written(
        &tables,
        json!({"edit_tables": [{"table": "明细", "totals_row": false}]}),
    );
    let t = book(&off)
        .tables()
        .into_iter()
        .find(|t| t.name == "明细")
        .unwrap();
    assert_eq!((t.area.to_string(), t.totals_row), ("A1:D4".into(), false));
    assert!(formula(&off, "明细", 4, 5).is_none());
    let (on, _) = written(
        &tables,
        json!({"edit_tables": [{"table": "清单表", "totals_row": true}]}),
    );
    let t = book(&on)
        .tables()
        .into_iter()
        .find(|t| t.name == "清单表")
        .unwrap();
    assert_eq!(t.area.to_string(), "A1:B5");
    // 有汇总行的表格改行数拒绝
    let why = run(
        &tables,
        json!({"edit_tables": [{"table": "明细", "range": "A1:D7"}]}),
    )
    .rejected
    .join("\n");
    assert!(why.contains("有汇总行"), "{why}");
}

#[test]
fn deleted_tables_become_plain_ranges() {
    let source = samples::tables_xlsx();
    let (out, result) = written(&source, json!({"delete_tables": ["明细"]}));
    assert!(
        result
            .preview
            .iter()
            .any(|l| l.contains("「汇总」B1 =SUM(明细[小计]) → =SUM(明细!$D$2:$D$4)")),
        "{:?}",
        result.preview
    );
    assert!(book(&out).tables().iter().all(|t| t.name != "明细"));
    // 计算列的格子：本行引用写成同一行的格子
    assert_eq!(formula(&out, "明细", 4, 2).as_deref(), Some("B2*C2"));
    assert!(part(&out, "xl/tables/table1.xml").is_none());
    // 透视表的数据源改成表名加范围
    let (out, _) = written(&samples::pivot_xlsx(), json!({"delete_tables": ["销售"]}));
    let cache = part(&out, "xl/pivotCache/pivotCacheDefinition1.xml").unwrap();
    assert!(
        cache.contains("ref=\"A1:C4\"") && cache.contains("sheet=\"数据\""),
        "{cache}"
    );
}

#[test]
fn csv_is_refused() {
    let csv = samples::all()
        .into_iter()
        .find(|s| s.path.ends_with(".tsv"))
        .unwrap();
    let out = table(
        &csv.bytes,
        &Open::new("tab.tsv"),
        &request(json!({"add_tables": [{"range": "A1:B3"}]})),
    )
    .unwrap();
    assert!(out.bytes.is_none() && out.rejected.join("").contains("CSV、TSV"));
}

#[test]
fn the_check_catches_wrong_tables() {
    let source = samples::tables_xlsx();
    let open = Open::new("表.xlsx");
    let ask = request(json!({"edit_tables": [{"table": "清单表", "to": "清单2"}]}));
    let (good, _) = written(
        &source,
        json!({"edit_tables": [{"table": "清单表", "to": "清单2"}]}),
    );
    verify::table(&source, &good, &ask, &open).unwrap();
    let path = "xl/tables/table2.xml";
    let xml = part(&good, path).unwrap();
    // 名字和 displayName 对不上、范围不对：核对不过
    for (from, to) in [
        ("displayName=\"清单2\"", "displayName=\"清单表\""),
        ("ref=\"A1:B4\"", "ref=\"A1:B3\""),
    ] {
        assert!(xml.contains(from), "{xml}");
        let bad = swapped(&good, path, from, to);
        assert_eq!(
            verify::table(&source, &bad, &ask, &open).unwrap_err(),
            Error::VerifyFailed
        );
    }
    // 删表格时公式没改成普通引用：核对不过
    let ask = request(json!({"delete_tables": ["明细"]}));
    let (good, _) = written(&source, json!({"delete_tables": ["明细"]}));
    verify::table(&source, &good, &ask, &open).unwrap();
    let at = (1..=4)
        .map(|i| format!("xl/worksheets/sheet{i}.xml"))
        .find(|p| part(&good, p).is_some_and(|x| x.contains("明细!$D$2:$D$4")))
        .unwrap();
    let bad = swapped(&good, &at, "明细!$D$2:$D$4", "明细!$D$2:$D$5");
    assert_eq!(
        verify::table(&source, &bad, &ask, &open).unwrap_err(),
        Error::VerifyFailed
    );
}

fn check_fails(before: &[u8], after: &[u8], v: Value) {
    assert_eq!(
        verify::table(before, after, &request(v), &Open::new("表.xlsx")).unwrap_err(),
        Error::VerifyFailed
    );
}

#[test]
fn a_batch_sees_its_own_new_ranges() {
    let source = samples::ledger_xlsx();
    // 同一批先扩范围、开汇总行，再在扩出去的地方建表格：拒绝
    for v in [
        json!({"edit_tables": [{"table": "订单", "range": "A1:F8"}], "add_tables": [{"sheet": "订单", "range": "A7:B9"}]}),
        json!({"edit_tables": [{"table": "订单", "totals_row": true}], "add_tables": [{"sheet": "订单", "range": "A5:B7"}]}),
    ] {
        let out = run(&source, v);
        assert!(
            out.bytes.is_none() && out.rejected.join("").contains("表格对象「订单」"),
            "{:?}",
            out.rejected
        );
    }
    // 核对：同一张表上两张表格重叠的，核对不过
    let ok = json!({"edit_tables": [{"table": "订单", "range": "A1:F8"}],
        "add_tables": [{"sheet": "订单", "range": "H7:I9", "header": false, "name": "新表"}]});
    let (good, _) = written(&source, ok.clone());
    verify::table(&source, &good, &request(ok), &Open::new("表.xlsx")).unwrap();
    let path = "xl/tables/table2.xml";
    let bad = swapped(&good, path, "ref=\"H7:I9\"", "ref=\"A7:B9\"");
    check_fails(
        &source,
        &bad,
        json!({"edit_tables": [{"table": "订单", "range": "A1:F8"}],
            "add_tables": [{"sheet": "订单", "range": "A7:B9", "header": false, "name": "新表"}]}),
    );
}

#[test]
fn a_sheet_range_is_not_a_table_name() {
    // 表格「订单」和表「订单」同名：三维引用 订单:汇总!C2 的第一个表名不跟着改
    let source = swapped(
        &samples::ledger_xlsx(),
        "xl/worksheets/sheet3.xml",
        "SUM(流水!E2:E13)",
        "SUM(订单:汇总!C2)",
    );
    for v in [
        json!({"edit_tables": [{"table": "订单", "to": "订单表"}]}),
        json!({"delete_tables": ["订单"]}),
    ] {
        let (out, _) = written(&source, v.clone());
        assert_eq!(
            formula(&out, "汇总", 2, 3).as_deref(),
            Some("SUM(订单:汇总!C2)")
        );
        verify::table(&source, &out, &request(v.clone()), &Open::new("表.xlsx")).unwrap();
        // 改掉了的核对不过
        let bad = swapped(
            &out,
            "xl/worksheets/sheet3.xml",
            "订单:汇总!C2",
            "订单表:汇总!C2",
        );
        check_fails(&source, &bad, v);
    }
}

#[test]
fn growing_and_renaming_in_one_edit_checks() {
    let source = samples::ledger_xlsx();
    let v = json!({"edit_tables": [{"table": "订单", "range": "A1:F6", "to": "订单表"}]});
    let (out, _) = written(&source, v.clone());
    let want = "订单表[[#This Row],[单价]]*订单表[[#This Row],[数量]]";
    assert_eq!(formula(&out, "订单", 5, 6).as_deref(), Some(want));
    verify::table(&source, &out, &request(v), &Open::new("表.xlsx")).unwrap();
}

#[test]
fn table_names_ignore_case_beyond_ascii() {
    let source = samples::ledger_xlsx();
    let out = run(
        &source,
        json!({"edit_tables": [{"table": "订单", "to": "été"}],
            "add_tables": [{"sheet": "流水", "range": "A1:E13", "name": "ÉTÉ"}]}),
    );
    assert!(
        out.bytes.is_none() && out.rejected.join("").contains("不分大小写"),
        "{:?}",
        out.rejected
    );
    // 找表格也不分大小写
    let (out, _) = written(
        &source,
        json!({"edit_tables": [{"table": "订单", "to": "été"}]}),
    );
    let (out, _) = written(
        &out,
        json!({"edit_tables": [{"table": "ÉTÉ", "style": ""}]}),
    );
    assert!(
        book(&out)
            .tables()
            .iter()
            .any(|t| t.name == "été" && t.style.is_none())
    );
}

#[test]
fn the_check_reads_formulas_calamine_cannot() {
    // 条件格式、数据验证（扩展里的 xm:f）、汇总行公式点着表格「订单」
    let cf = "</sheetData><conditionalFormatting sqref=\"B1\"><cfRule type=\"expression\" priority=\"1\"><formula>COUNTA(订单[客户])&gt;0</formula></cfRule></conditionalFormatting><extLst><ext uri=\"{CCE6A557-97BC-4b89-ADB6-D9C93CAAB3DF}\" xmlns:x14=\"http://schemas.microsoft.com/office/spreadsheetml/2009/9/main\"><x14:dataValidations count=\"1\" xmlns:xm=\"http://schemas.microsoft.com/office/excel/2006/main\"><x14:dataValidation type=\"list\"><x14:formula1><xm:f>订单[单号]</xm:f></x14:formula1><xm:sqref>A5</xm:sqref></x14:dataValidation></x14:dataValidations></ext></extLst>";
    let source = swapped(
        &samples::ledger_xlsx(),
        "xl/worksheets/sheet3.xml",
        "</sheetData>",
        cf,
    );
    let source = swapped(
        &source,
        "xl/tables/table1.xml",
        "<tableColumn id=\"6\" name=\"备注\"/>",
        "<tableColumn id=\"6\" name=\"备注\" totalsRowFunction=\"custom\"><totalsRowFormula>COUNTA(订单[备注])</totalsRowFormula></tableColumn>",
    );
    let v = json!({"edit_tables": [{"table": "订单", "to": "订单表"}]});
    let (good, _) = written(&source, v.clone());
    verify::table(&source, &good, &request(v.clone()), &Open::new("表.xlsx")).unwrap();
    for (path, from, to) in [
        (
            "xl/worksheets/sheet3.xml",
            "COUNTA(订单表[客户])",
            "COUNTA(订单[客户])",
        ),
        (
            "xl/worksheets/sheet3.xml",
            "<xm:f>订单表[单号]",
            "<xm:f>订单[单号]",
        ),
        (
            "xl/tables/table1.xml",
            "COUNTA(订单表[备注])",
            "COUNTA(订单[备注])",
        ),
    ] {
        let bad = swapped(&good, path, from, to);
        check_fails(&source, &bad, v.clone());
    }
    // 删表格以后整份里不能再有点它的引用
    let v = json!({"delete_tables": ["订单"]});
    let (good, _) = written(&source, v.clone());
    verify::table(&source, &good, &request(v.clone()), &Open::new("表.xlsx")).unwrap();
    let x = part(&good, "xl/worksheets/sheet3.xml").unwrap();
    let plain = x
        .split("<formula>")
        .nth(1)
        .and_then(|s| s.split("&gt;").next())
        .unwrap()
        .to_string();
    let bad = swapped(
        &good,
        "xl/worksheets/sheet3.xml",
        &plain,
        "COUNTA(订单[客户])",
    );
    check_fails(&source, &bad, v.clone());
    // 没人指着的部件里留着点它的公式，也查得出
    let bad = added(
        &good,
        "xl/charts/chart9.xml",
        "<c:chartSpace xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\"><c:f>订单[客户]</c:f></c:chartSpace>",
    );
    check_fails(&source, &bad, v);
}

#[test]
fn formulas_use_the_display_name() {
    // 部件的 name 属性和 displayName 不一样：公式里用的是 displayName
    let source = swapped(
        &samples::ledger_xlsx(),
        "xl/tables/table1.xml",
        "name=\"订单\"",
        "name=\"Table1\"",
    );
    let v = json!({"edit_tables": [{"table": "订单", "to": "订单表"}]});
    let (out, _) = written(&source, v.clone());
    assert_eq!(
        formula(&out, "汇总", 2, 1).as_deref(),
        Some("COUNTA(订单表[客户])")
    );
    let xml = part(&out, "xl/tables/table1.xml").unwrap();
    assert!(
        xml.contains("name=\"订单表\" displayName=\"订单表\""),
        "{xml}"
    );
    verify::table(&source, &out, &request(v), &Open::new("表.xlsx")).unwrap();
    let v = json!({"delete_tables": ["订单"]});
    let (out, _) = written(&source, v.clone());
    assert_eq!(
        formula(&out, "汇总", 2, 1).as_deref(),
        Some("COUNTA(订单!$B$2:$B$4)")
    );
    verify::table(&source, &out, &request(v), &Open::new("表.xlsx")).unwrap();
}

/// 包里多放一个部件（别的照抄）。
fn added(bytes: &[u8], name: &str, xml: &str) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let file = f.name().unwrap().to_string();
        let mut text = vec![];
        f.read_to_end(&mut text).unwrap();
        w.start_file(file, zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut w, &text).unwrap();
    }
    w.start_file(name, zip::write::SimpleFileOptions::default())
        .unwrap();
    std::io::Write::write_all(&mut w, xml.as_bytes()).unwrap();
    w.finish().unwrap().into_inner()
}

/// 给表格「订单」的第 `column` 列（列 id）挂一个切片器。
fn with_slicer(bytes: &[u8], column: u32) -> Vec<u8> {
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><slicerCacheDefinition xmlns=\"http://schemas.microsoft.com/office/spreadsheetml/2009/9/main\" xmlns:x15=\"http://schemas.microsoft.com/office/spreadsheetml/2010/11/main\" name=\"切片器_客户\" sourceName=\"客户\"><extLst><x:ext xmlns:x=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" uri=\"{{2F2917AC-EB37-4324-AD4E-5DD8C200BD13}}\"><x15:tableSlicerCache tableId=\"1\" column=\"{column}\"/></x:ext></extLst></slicerCacheDefinition>"
    );
    added(bytes, "xl/slicerCaches/slicerCache1.xml", &xml)
}

#[test]
fn tables_with_slicers_are_left_alone() {
    let source = with_slicer(&samples::ledger_xlsx(), 2);
    let out = run(&source, json!({"delete_tables": ["订单"]}));
    assert!(
        out.bytes.is_none() && out.rejected.join("").contains("切片器"),
        "{:?}",
        out.rejected
    );
    // 范围去掉挂着切片器的列：拒绝；去掉别的列照做
    let source = with_slicer(&samples::ledger_xlsx(), 6);
    let out = run(
        &source,
        json!({"edit_tables": [{"table": "订单", "range": "A1:E4"}]}),
    );
    assert!(
        out.rejected.join("").contains("切片器"),
        "{:?}",
        out.rejected
    );
    let source = with_slicer(&samples::ledger_xlsx(), 2);
    written(
        &source,
        json!({"edit_tables": [{"table": "订单", "range": "A1:E4"}]}),
    );
}

#[test]
fn rows_hidden_by_a_dropped_filter_come_back() {
    // 「备注」列（第 6 列，colId 5）上有筛选条件，藏着第 3 行
    let source = swapped(
        &samples::ledger_xlsx(),
        "xl/tables/table1.xml",
        "<autoFilter ref=\"A1:F4\"/>",
        "<autoFilter ref=\"A1:F4\"><filterColumn colId=\"5\"><filters><filter val=\"加急\"/></filters></filterColumn></autoFilter>",
    );
    let sheet = part(&source, "xl/worksheets/sheet2.xml").unwrap();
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
    let (out, result) = written(
        &source,
        json!({"edit_tables": [{"table": "订单", "range": "A1:E4"}]}),
    );
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w.contains("藏起来的行都显示出来")),
        "{:?}",
        result.warnings
    );
    let xml = part(&out, "xl/worksheets/sheet2.xml").unwrap();
    assert!(!xml.contains("hidden=\"1\""), "{xml}");
    assert!(
        !part(&out, "xl/tables/table1.xml")
            .unwrap()
            .contains("filterColumn")
    );
}

/// 真实文件全量核对找出的：原来没有筛选（表头不显示筛选按钮）的表格对象改名、改样式，核对要它有筛选，
/// 核对不过。
#[test]
fn tables_without_filter_buttons_stay_without() {
    let source = swapped(
        &samples::tables_xlsx(),
        "xl/tables/table1.xml",
        "<autoFilter ref=\"A1:D4\"/>",
        "",
    );
    let (out, _) = written(
        &source,
        json!({"edit_tables": [{"table": "明细", "to": "明细二", "style": "TableStyleLight9"}]}),
    );
    let xml = part(&out, "xl/tables/table1.xml").unwrap();
    assert!(
        xml.contains("name=\"明细二\"") && !xml.contains("autoFilter"),
        "{xml}"
    );
}

/// 真实文件全量核对找出的：工作簿里有图表页时建表格对象、建删透视表，核对去读图表页的格子，核对不过。
#[test]
fn chart_sheets_have_no_cells_to_check() {
    let source = samples::chartsheet_xlsx();
    let b = book(&source);
    let ws = b
        .sheets
        .iter()
        .find(|s| s.kind == engine_excel::SheetKind::Worksheet)
        .unwrap()
        .name
        .clone();
    let (out, _) = written(
        &source,
        json!({"add_tables": [{"sheet": ws, "range": "A1:B4", "name": "开销表"}]}),
    );
    assert!(book(&out).tables().iter().any(|t| t.name == "开销表"));
}

/// 真实文件全量核对找出的：删表格对象时核对查整份有没有公式还点着它，连 `customXml/` 里别的程序存的 UTF-16 部件也
/// 当 UTF-8 读，核对不过。
#[test]
fn utf16_custom_xml_is_not_read_for_formulas() {
    let mut utf16 = vec![0xFF, 0xFE];
    for u in "<?xml version=\"1.0\" encoding=\"utf-16\"?><b:Sources xmlns:b=\"x\"/>".encode_utf16()
    {
        utf16.extend(u.to_le_bytes());
    }
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(samples::tables_xlsx())).unwrap();
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let mut b = vec![];
        f.read_to_end(&mut b).unwrap();
        parts.push((f.name().unwrap().to_string(), b));
    }
    parts.push(("customXml/item1.xml".into(), utf16));
    let refs: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    let source = samples::zipped(&refs);
    let (out, _) = written(&source, json!({"delete_tables": ["明细"]}));
    assert!(book(&out).tables().iter().all(|t| t.name != "明细"));
}

/// 表头正下面加的行照第一行数据的样式，不带表头的；核对查得出带着的。猜的表头也照这条，标题行、普通行照旧抄上一行。
#[test]
fn rows_right_under_a_header_look_like_data() {
    const SHEET: &str = "xl/worksheets/sheet1.xml";
    let open = Open::new("表.xlsx");
    let add = |sheet: &str, after: u32, values: &[&str]| -> engine_excel::edit::Edit {
        serde_json::from_value(
            json!({"add_rows": [{"sheet": sheet, "after": after, "rows": [values]}]}),
        )
        .unwrap()
    };
    let go = |bytes: &[u8], e: &engine_excel::edit::Edit| {
        let mut out = engine_excel::edit::edit(bytes, &open, e).unwrap();
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        out.bytes.take().unwrap()
    };
    // 样本第 2 行是表头、第 3 行起 C 列是日期样式；给表头的 A2、B2 居中（样式 1）
    let mut plain = samples::budget_xlsx();
    for at in ["A2", "B2"] {
        plain = swapped(
            &plain,
            SHEET,
            &format!("<c r=\"{at}\" t"),
            &format!("<c r=\"{at}\" s=\"1\" t"),
        );
    }
    let (tabled, _) = written(
        &plain,
        json!({"add_tables": [{"sheet": "预算 表", "range": "A2:E5"}]}),
    );
    for source in [&plain, &tabled] {
        let e = add("预算 表", 2, &["车费", "12", "2026-10-09"]);
        let out = go(source, &e);
        let xml = part(&out, SHEET).unwrap();
        assert!(xml.contains("<c r=\"C3\" s=\"2\""), "{xml}");
        assert!(!xml.contains("<c r=\"A3\" s=\"1\""), "{xml}");
        assert!(!xml.contains("<c r=\"B3\" s=\"1\""), "{xml}");
    }
    // 核对：表头下的新行带着表头样式就不过
    let e = add("预算 表", 2, &["车费", "12", "2026-10-09"]);
    for source in [&plain, &tabled] {
        let out = go(source, &e);
        let bad = swapped(&out, SHEET, "<c r=\"B3\"", "<c r=\"B3\" s=\"1\"");
        assert!(verify::compare(source, &out, &e, &open).is_ok());
        assert!(verify::compare(source, &bad, &e, &open).is_err());
    }
    // 数据行后面加：照抄那一行
    let xml = part(&go(&plain, &add("预算 表", 3, &["车费", "12"])), SHEET).unwrap();
    assert!(!xml.contains("<c r=\"B4\" s=\"1\""), "{xml}");
}
