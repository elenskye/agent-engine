//! 设格式里的表上对象（`excel_format` 的 merge、unmerge、conditional、validation、filter）：
//! 合并和拆开、条件格式的编号和优先级（含扩展里的）、差异格式复用、数据验证新盖旧、
//! 筛选按存的值、去掉筛选只放出筛掉的行、`_xlnm._FilterDatabase`、元素顺序、拒绝的情形。
#![cfg(feature = "samples")]

use engine_excel::format::{FormatRequest, format};
use engine_excel::{Book, Open, samples};
use serde_json::json;
use std::io::{Cursor, Read};

fn open() -> Open<'static> {
    Open::new("t.xlsx")
}

fn req(v: serde_json::Value) -> FormatRequest {
    serde_json::from_value(v).unwrap()
}

fn run(data: &[u8], v: serde_json::Value) -> (Vec<u8>, Vec<String>, Vec<String>) {
    let out = format(data, &open(), &req(v)).unwrap();
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    (out.bytes.unwrap(), out.preview, out.warnings)
}

fn rejected(data: &[u8], v: serde_json::Value) -> String {
    let out = format(data, &open(), &req(v)).unwrap();
    assert!(out.bytes.is_none());
    assert!(!out.rejected.is_empty());
    out.rejected.join("\n")
}

fn part(data: &[u8], name: &str) -> String {
    let mut zip = zip::ZipArchive::new(Cursor::new(data)).unwrap();
    let mut s = String::new();
    zip.by_name(name).unwrap().read_to_string(&mut s).unwrap();
    s
}

fn hidden_rows(data: &[u8], sheet: &str) -> Vec<u32> {
    let s = Book::open(data, &open()).unwrap().sheet(sheet).unwrap();
    (1..=s.last_row().max(12))
        .filter(|&r| s.row(r).is_some_and(|x| x.hidden))
        .collect()
}

/// 元素在 XML 里出现的位置（没有就 None）。
fn at(xml: &str, tag: &str) -> Option<usize> {
    xml.find(&format!("<{tag}"))
}

const NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

fn s(at: &str, t: &str) -> String {
    format!("<c r=\"{at}\" t=\"inlineStr\"><is><t>{t}</t></is></c>")
}

fn n(at: &str, v: &str) -> String {
    format!("<c r=\"{at}\"><v>{v}</v></c>")
}

/// 一张表「表」的工作簿：`body` 是 sheetData 里的行，`tail` 接在 sheetData 后面；`names` 是工作簿的 definedNames 里面。
fn book(rows: &[String], tail: &str, names: &str) -> Vec<u8> {
    let sheet = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><worksheet xmlns=\"{NS}\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheetViews><sheetView workbookViewId=\"0\"/></sheetViews><sheetFormatPr defaultRowHeight=\"15\"/><sheetData>{}</sheetData>{tail}<pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/></worksheet>",
        rows.concat()
    );
    let names = if names.is_empty() {
        String::new()
    } else {
        format!("<definedNames>{names}</definedNames>")
    };
    let workbook = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><workbook xmlns=\"{NS}\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets><sheet name=\"表\" sheetId=\"1\" r:id=\"rId1\"/></sheets>{names}</workbook>"
    );
    samples::zipped(&[
        ("[Content_Types].xml", br#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#),
        ("_rels/.rels", br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#),
        ("xl/workbook.xml", workbook.as_bytes()),
        ("xl/_rels/workbook.xml.rels", br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#),
        ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
    ])
}

fn row(r: u32, attrs: &str, cells: &[String]) -> String {
    format!("<row r=\"{r}\"{attrs}>{}</row>", cells.concat())
}

#[test]
fn unmerge_then_merge_in_one_batch_and_what_merging_refuses() {
    let data = book(
        &[
            row(1, "", &[s("A1", "标题")]),
            row(2, "", &[s("A2", "甲"), n("B2", "1")]),
            row(
                3,
                "",
                &[s("A3", "乙"), "<c r=\"B3\"><f>B2+1</f></c>".into()],
            ),
        ],
        "<mergeCells count=\"1\"><mergeCell ref=\"A1:B1\"/></mergeCells>",
        "",
    );
    // 先拆后合：同一批里换成更宽的合并格
    let (out, preview, _) = run(
        &data,
        json!({"unmerge": [{"range": "A1:B1"}], "merge": [{"range": "A1:C1"}]}),
    );
    assert_eq!(preview.len(), 2, "{preview:?}");
    let o = Book::open(&out, &open()).unwrap().outline().unwrap();
    assert_eq!(
        o.sheets[0]
            .merged
            .iter()
            .map(|a| a.to_string())
            .collect::<Vec<_>>(),
        ["A1:C1"]
    );
    let xml = part(&out, "xl/worksheets/sheet1.xml");
    assert!(
        xml.contains("<mergeCells count=\"1\"><mergeCell ref=\"A1:C1\"/></mergeCells>"),
        "{xml}"
    );
    // 值一格不动
    assert_eq!(
        Book::open(&out, &open())
            .unwrap()
            .sheet("表")
            .unwrap()
            .cell(1, 1)
            .unwrap()
            .display(),
        "标题"
    );

    // 和已有的合并格重叠
    assert!(rejected(&data, json!({"merge": [{"range": "B1:C1"}]})).contains("重叠"));
    // 拆开时范围只包住合并格的一部分
    assert!(rejected(&data, json!({"unmerge": [{"range": "A1"}]})).contains("只有一部分"));
    // 一格、整列
    assert!(rejected(&data, json!({"merge": [{"range": "D5:D5"}]})).contains("至少要两格"));
    assert!(rejected(&data, json!({"merge": [{"range": "D"}]})).contains("有界范围"));
    // 公式格没有存的值也算不空
    assert!(rejected(&data, json!({"merge": [{"range": "B2:B3"}]})).contains("B3 不空"));
    // 一处被拒绝，整批不交文件（合法的那处也不算）
    let out = format(
        &data,
        &open(),
        &req(json!({"merge": [{"range": "D1:E1"}, {"range": "A2:B2"}]})),
    )
    .unwrap();
    assert!(out.bytes.is_none());
    assert_eq!(out.rejected.len(), 1, "{:?}", out.rejected);
    // 拆一块没有合并格的只提醒
    let (_, _, warnings) = run(
        &data,
        json!({"unmerge": [{"range": "D1:E9"}], "merge": [{"range": "D1:E1"}]}),
    );
    assert!(
        warnings.iter().any(|w| w.contains("没有合并格")),
        "{warnings:?}"
    );
}

#[test]
fn new_rules_come_first_and_shift_priorities_including_the_extension() {
    let data = samples::objects_xlsx();
    let (out, preview, _) = run(
        &data,
        json!({"conditional": [{"sheet": "扩展", "range": "A2:A4", "type": "cell", "operator": ">", "value": "2", "bold": true}]}),
    );
    assert!(preview[0].contains("新加条件格式"), "{preview:?}");
    let xml = part(&out, "xl/worksheets/sheet3.xml");
    // 新的在最前，优先级 1；原来的主体规则 2 → 3，扩展里的 1 → 2
    let first = xml.find("<conditionalFormatting").unwrap();
    assert!(
        xml[first..].starts_with("<conditionalFormatting sqref=\"A2:A4\"><cfRule type=\"cellIs\""),
        "{xml}"
    );
    assert!(
        xml.contains("priority=\"1\" operator=\"greaterThan\"")
            || xml[first..].contains("priority=\"1\"")
    );
    assert!(
        xml.contains("operator=\"lessThan\"") && xml.contains("priority=\"3\""),
        "{xml}"
    );
    assert!(
        xml.contains("<x14:cfRule type=\"dataBar\" priority=\"2\""),
        "{xml}"
    );
    // 编号：主体的照文件先后，扩展的排在最后、只能看
    let o = Book::open(&out, &open())
        .unwrap()
        .outline_sheet("扩展")
        .unwrap();
    let c = o.sheets[0].conditional.clone().unwrap();
    assert_eq!(c.len(), 3);
    assert_eq!(
        (c[0].rule, c[0].priority, c[0].readonly),
        (1, Some(1), false)
    );
    assert_eq!(
        (c[1].rule, c[1].priority, c[1].readonly),
        (2, Some(3), false)
    );
    assert_eq!(
        (c[2].rule, c[2].priority, c[2].readonly),
        (3, Some(2), true)
    );
    // 加粗是新的差异格式，接在后面
    let st = part(&out, "xl/styles.xml");
    assert!(st.contains("<dxfs count=\"3\">"), "{st}");

    // 扩展里的改、删都拒绝
    assert!(
        rejected(
            &data,
            json!({"conditional": [{"sheet": "扩展", "rule": 2, "fill": "#FFFFFF"}]})
        )
        .contains("只能看")
    );
    // 编号超出
    assert!(
        rejected(
            &data,
            json!({"conditional": [{"sheet": "名单", "rule": 9, "delete": true}]})
        )
        .contains("有 3 条")
    );
}

#[test]
fn an_identical_difference_format_is_reused() {
    let data = samples::objects_xlsx();
    // 只有底色 C6EFCE 的差异格式已经是 0 号
    let (out, _, _) = run(
        &data,
        json!({"conditional": [{"sheet": "名单", "range": "B2:B9", "type": "text", "text": "技术", "fill": "#C6EFCE"}]}),
    );
    let st = part(&out, "xl/styles.xml");
    assert!(st.contains("<dxfs count=\"2\">"), "{st}");
    let xml = part(&out, "xl/worksheets/sheet1.xml");
    assert!(
        xml.contains("text=\"技术\" dxfId=\"0\" priority=\"1\""),
        "{xml}"
    );
    assert!(
        xml.contains("SEARCH(&quot;技术&quot;,B2)") || xml.contains("SEARCH(\"技术\",B2)"),
        "{xml}"
    );
}

#[test]
fn editing_and_deleting_rules_keep_the_numbering_of_the_rest() {
    let data = samples::objects_xlsx();
    // 改第 2 条的字（公式跟着换），删第 1 条
    let (out, _, _) = run(
        &data,
        json!({"conditional": [
            {"sheet": "名单", "rule": 2, "text": "是"},
            {"sheet": "名单", "rule": 1, "delete": true}
        ]}),
    );
    let o = Book::open(&out, &open())
        .unwrap()
        .outline_sheet("名单")
        .unwrap();
    let c = o.sheets[0].conditional.clone().unwrap();
    assert_eq!(c.len(), 2);
    assert_eq!(c[0].range, "D2:D9");
    assert!(c[0].text.contains("是"), "{:?}", c[0]);
    let xml = part(&out, "xl/worksheets/sheet1.xml");
    assert!(xml.contains("text=\"是\""), "{xml}");
    assert!(!xml.contains("operator=\"greaterThan\""), "{xml}");
    // 同一条一批里改两次
    assert!(
        rejected(
            &data,
            json!({"conditional": [{"sheet": "名单", "rule": 1, "bold": true}, {"sheet": "名单", "rule": 1, "delete": true}]})
        )
        .contains("改了两次")
    );
}

#[test]
fn a_new_validation_splits_the_old_one_and_delete_cuts_a_hole() {
    let data = samples::objects_xlsx();
    let (out, _, warnings) = run(
        &data,
        json!({"validation": [
            {"sheet": "名单", "range": "C4:C5", "type": "decimal", "operator": ">", "value": "0"},
            {"sheet": "名单", "range": "D5", "delete": true}
        ]}),
    );
    assert!(warnings.iter().any(|w| w.contains("盖掉")), "{warnings:?}");
    let xml = part(&out, "xl/worksheets/sheet1.xml");
    assert!(xml.contains("sqref=\"C2:C3 C6:C9\""), "{xml}");
    assert!(xml.contains("sqref=\"D2:D4 D6:D9\""), "{xml}");
    assert!(xml.contains("sqref=\"C4:C5\""), "{xml}");
    assert!(xml.contains("<dataValidations count=\"3\">"), "{xml}");
    let o = Book::open(&out, &open())
        .unwrap()
        .outline_sheet("名单")
        .unwrap();
    assert_eq!(o.sheets[0].validations.as_ref().unwrap().len(), 3);

    // 盖满就整条去掉；全去掉就没有 dataValidations
    let (out, _, _) = run(
        &data,
        json!({"validation": [{"sheet": "名单", "range": "C2:D9", "delete": true}]}),
    );
    assert!(!part(&out, "xl/worksheets/sheet1.xml").contains("dataValidation"));

    // 选项太长、有逗号
    let long: Vec<String> = (0..60).map(|i| format!("选项{i}")).collect();
    assert!(
        rejected(&data, json!({"validation": [{"sheet": "名单", "range": "D2:D9", "type": "list", "list": long}]}))
            .contains("255")
    );
    assert!(
        rejected(&data, json!({"validation": [{"sheet": "名单", "range": "D2:D9", "type": "list", "list": ["甲,乙"]}]}))
            .contains("逗号")
    );
}

#[test]
fn filtering_formula_cells_uses_their_stored_values() {
    let data = book(
        &[
            row(1, "", &[s("A1", "名"), s("B1", "两倍")]),
            row(
                2,
                "",
                &[s("A2", "甲"), "<c r=\"B2\"><f>3*2</f><v>6</v></c>".into()],
            ),
            row(
                3,
                "",
                &[s("A3", "乙"), "<c r=\"B3\"><f>10*2</f><v>20</v></c>".into()],
            ),
            row(
                4,
                "",
                &[s("A4", "丙"), "<c r=\"B4\"><f>5*2</f><v>10</v></c>".into()],
            ),
            row(
                5,
                "",
                &[s("A5", "丁"), "<c r=\"B5\"><f>9*2</f><v>18</v></c>".into()],
            ),
        ],
        "",
        "",
    );
    let (out, preview, _) = run(
        &data,
        json!({"filter": [{"range": "A1:B5", "where": [{"column": "两倍", "op": ">", "value": "15"}]}]}),
    );
    assert!(preview[0].contains("筛出 2 行，藏了 2 行"), "{preview:?}");
    assert_eq!(hidden_rows(&out, "表"), [2, 4]);
    let xml = part(&out, "xl/worksheets/sheet1.xml");
    assert!(xml.contains("<sheetPr filterMode=\"1\"/>"), "{xml}");
    assert!(xml.contains("<autoFilter ref=\"A1:B5\"><filterColumn colId=\"1\"><customFilters><customFilter operator=\"greaterThan\" val=\"15\"/></customFilters></filterColumn></autoFilter>"), "{xml}");
    // 名称加上了
    let wb = part(&out, "xl/workbook.xml");
    assert!(wb.contains("<definedName name=\"_xlnm._FilterDatabase\" localSheetId=\"0\" hidden=\"1\">表!$A$1:$B$5</definedName>")
        || wb.contains("hidden=\"1\">'表'!$A$1:$B$5</definedName>"), "{wb}");
    // 元素顺序：sheetPr 在最前，autoFilter 在 sheetData 后、pageMargins 前
    assert!(at(&xml, "sheetPr") < at(&xml, "sheetViews"));
    assert!(at(&xml, "sheetData") < at(&xml, "autoFilter"));
    assert!(at(&xml, "autoFilter") < at(&xml, "pageMargins"));
}

#[test]
fn removing_a_filter_only_shows_rows_the_filter_hid() {
    // 筛选范围 A1:B4：第 3 行是筛掉的；第 6 行在范围外，是手动藏的
    let data = book(
        &[
            row(1, "", &[s("A1", "名"), s("B1", "数")]),
            row(2, "", &[s("A2", "甲"), n("B2", "5")]),
            row(3, " hidden=\"1\"", &[s("A3", "乙"), n("B3", "1")]),
            row(4, "", &[s("A4", "丙"), n("B4", "7")]),
            row(6, " hidden=\"1\"", &[s("A6", "备注")]),
        ],
        "<autoFilter ref=\"A1:B4\"><filterColumn colId=\"1\"><customFilters><customFilter operator=\"greaterThan\" val=\"2\"/></customFilters></filterColumn></autoFilter>",
        "<definedName name=\"_xlnm._FilterDatabase\" localSheetId=\"0\" hidden=\"1\">表!$A$1:$B$4</definedName>",
    );
    let (out, preview, _) = run(&data, json!({"filter": [{"range": ""}]}));
    assert!(
        preview[0].contains("原来筛掉的 1 行显示出来了"),
        "{preview:?}"
    );
    assert_eq!(hidden_rows(&out, "表"), [6]);
    assert!(!part(&out, "xl/worksheets/sheet1.xml").contains("autoFilter"));
    assert!(!part(&out, "xl/workbook.xml").contains("_FilterDatabase"));

    // 新条件换掉旧的：旧条件筛掉的第 3 行按新条件重算
    let (out, preview, _) = run(
        &data,
        json!({"filter": [{"range": "A1:B4", "where": [{"column": "名", "op": "=", "values": ["甲", "乙"]}]}]}),
    );
    assert!(preview[0].contains("筛出 2 行，藏了 1 行"), "{preview:?}");
    assert_eq!(hidden_rows(&out, "表"), [4, 6]);
    let xml = part(&out, "xl/worksheets/sheet1.xml");
    assert!(
        xml.contains("<filters><filter val=\"甲\"/><filter val=\"乙\"/></filters>"),
        "{xml}"
    );

    // 只放箭头：没有条件，筛掉的放出来，filterMode 不写
    let (out, preview, _) = run(&data, json!({"filter": [{"range": "A1:B4"}]}));
    assert!(
        preview[0].contains("原来筛掉的 1 行显示出来了"),
        "{preview:?}"
    );
    let xml = part(&out, "xl/worksheets/sheet1.xml");
    assert!(xml.contains("<autoFilter ref=\"A1:B4\"/>"), "{xml}");
    assert!(!xml.contains("filterMode"), "{xml}");

    // 一张表写两处筛选
    assert!(
        rejected(
            &data,
            json!({"filter": [{"range": "A1:B4"}, {"range": "A1:B3"}]})
        )
        .contains("写了两次")
    );
}

#[test]
fn all_objects_at_once_land_in_schema_order() {
    let data = book(
        &[
            row(1, "", &[s("A1", "名"), s("B1", "数"), s("C1", "备")]),
            row(2, "", &[s("A2", "甲"), n("B2", "5")]),
            row(3, "", &[s("A3", "乙"), n("B3", "1")]),
        ],
        "",
        "",
    );
    let (out, _, _) = run(
        &data,
        json!({
            "validation": [{"range": "B2:B3", "type": "whole", "operator": "between", "value": "0", "value2": "9"}],
            "conditional": [{"range": "B2:B3", "type": "color_scale", "colors": ["#F8696B", "#63BE7B"]}],
            "merge": [{"range": "C2:C3"}],
            "filter": [{"range": "A1:C3", "where": [{"column": "数", "op": ">", "value": "2"}]}]
        }),
    );
    let xml = part(&out, "xl/worksheets/sheet1.xml");
    let order = [
        "sheetPr",
        "sheetData",
        "autoFilter",
        "mergeCells",
        "conditionalFormatting",
        "dataValidations",
        "pageMargins",
    ];
    let pos: Vec<usize> = order
        .iter()
        .map(|t| at(&xml, t).unwrap_or_else(|| panic!("{t}: {xml}")))
        .collect();
    assert!(pos.windows(2).all(|w| w[0] < w[1]), "{xml}");
    assert_eq!(hidden_rows(&out, "表"), [3]);
}

#[test]
fn whole_column_ranges_in_the_file_are_kept() {
    // 文件里写成 `D:D` 的条件格式和数据验证：改别的、旁边加一条，都不能把范围丢掉。
    let tail = "<conditionalFormatting sqref=\"D:D\"><cfRule type=\"cellIs\" priority=\"1\" operator=\"greaterThan\"><formula>90</formula></cfRule></conditionalFormatting><dataValidations count=\"1\"><dataValidation type=\"whole\" allowBlank=\"1\" sqref=\"D:D\"><formula1>0</formula1><formula2>100</formula2></dataValidation></dataValidations>";
    let data = book(
        &[row(1, "", &[s("D1", "分")]), row(2, "", &[n("D2", "95")])],
        tail,
        "",
    );
    let (out, _, _) = run(
        &data,
        json!({
            "conditional": [{"rule": 1, "bold": true}],
            "validation": [{"range": "E2:E3", "type": "whole", "operator": ">", "value": "0"}]
        }),
    );
    let o = Book::open(&out, &open())
        .unwrap()
        .outline_sheet("表")
        .unwrap();
    let c = o.sheets[0].conditional.clone().unwrap();
    assert_eq!(c[0].range, "D:D", "{c:?}");
    let v = o.sheets[0].validations.clone().unwrap();
    assert_eq!(v.len(), 2, "{v:?}");
    let xml = part(&out, "xl/worksheets/sheet1.xml");
    assert!(xml.contains("sqref=\"D:D\""), "{xml}");
    assert!(xml.contains("<dataValidations count=\"2\">"), "{xml}");

    // 新验证盖掉 D 列的一段：旧的剩上下两块。
    let (out, _, _) = run(
        &data,
        json!({"validation": [{"range": "D2:D3", "type": "decimal", "operator": ">", "value": "0"}]}),
    );
    let xml = part(&out, "xl/worksheets/sheet1.xml");
    assert!(xml.contains("sqref=\"D1 D4:D1048576\""), "{xml}");

    // 文件里认不出的范围：说清楚，不悄悄丢。
    let odd = book(
        &[row(1, "", &[s("D1", "分")])],
        &tail.replace(
            "<conditionalFormatting sqref=\"D:D\">",
            "<conditionalFormatting sqref=\"D:D 表!Q\">",
        ),
        "",
    );
    assert!(rejected(&odd, json!({"conditional": [{"rule": 1, "bold": true}]})).contains("认不出"));
}

/// 包里一个部件换掉一段字（只换第一处，必须有）。
fn swapped(data: &[u8], name: &str, from: &str, to: &str) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(Cursor::new(data)).unwrap();
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let mut b = vec![];
        f.read_to_end(&mut b).unwrap();
        let n = f.name().unwrap().to_string();
        if n == name {
            let xml = String::from_utf8(b).unwrap();
            assert!(xml.contains(from), "{name} 里没有 {from}");
            b = xml.replacen(from, to, 1).into_bytes();
        }
        parts.push((n, b));
    }
    let refs: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    samples::zipped(&refs)
}

fn caught(source: &[u8], bad: &[u8], v: serde_json::Value) {
    assert_eq!(
        engine_excel::verify::compare_format(source, bad, &req(v), &open()),
        Err(engine_excel::Error::VerifyFailed)
    );
}

#[test]
fn equal_numbers_and_dates_filter_by_value() {
    let rows = [
        row(1, "", &[s("A1", "名"), s("B1", "分"), s("C1", "日")]),
        row(2, "", &[s("A2", "甲"), n("B2", "80"), n("C2", "44834")]),
        row(3, "", &[s("A3", "乙"), n("B3", "95"), n("C3", "44835")]),
        row(4, "", &[s("A4", "丙"), n("B4", "80"), n("C4", "44836")]),
    ];
    let data = book(&rows, "", "");
    let v = json!({"filter": [{"range": "A1:C4", "where": [{"column": "分", "op": "=", "values": ["80", "95"]}]}]});
    let (out, _, _) = run(&data, v.clone());
    let xml = part(&out, "xl/worksheets/sheet1.xml");
    assert!(xml.contains("<filterColumn colId=\"1\"><customFilters><customFilter val=\"80\"/><customFilter val=\"95\"/></customFilters></filterColumn>"), "{xml}");
    // 写成勾值的拦得住。
    caught(
        &data,
        &swapped(
            &out,
            "xl/worksheets/sheet1.xml",
            "<customFilters><customFilter val=\"80\"/><customFilter val=\"95\"/></customFilters>",
            "<filters><filter val=\"80\"/><filter val=\"95\"/></filters>",
        ),
        v,
    );
    assert!(rejected(&data, json!({"filter": [{"range": "A1:C4", "where": [{"column": "分", "op": "=", "values": ["80", "95", "70"]}]}]})).contains("最多两个"));

    // 1904 日期系统：2026-10-01 的序号是 44834（1900 系统是 46296）。
    let data = swapped(
        &book(&rows, "", ""),
        "xl/workbook.xml",
        "<sheets>",
        "<workbookPr date1904=\"1\"/><sheets>",
    );
    let v = json!({"filter": [{"range": "A1:C4", "where": [{"column": "日", "op": "=", "value": "2026-10-01"}]}]});
    let (out, _, _) = run(&data, v.clone());
    let xml = part(&out, "xl/worksheets/sheet1.xml");
    assert!(xml.contains("<customFilter val=\"44834\"/>"), "{xml}");
    caught(
        &data,
        &swapped(
            &out,
            "xl/worksheets/sheet1.xml",
            "val=\"44834\"",
            "val=\"46296\"",
        ),
        v,
    );
}

#[test]
fn moving_text_rules_reanchors_their_formulas() {
    let tail = "<conditionalFormatting sqref=\"A2:A9\"><cfRule type=\"beginsWith\" priority=\"1\" operator=\"beginsWith\" text=\"甲\"><formula>LEFT(A2,LEN(\"甲\"))=\"甲\"</formula></cfRule></conditionalFormatting><conditionalFormatting sqref=\"A2:A9\"><cfRule type=\"endsWith\" priority=\"2\" operator=\"endsWith\" text=\"乙\"><formula>RIGHT(A2,LEN(\"乙\"))=\"乙\"</formula></cfRule></conditionalFormatting><conditionalFormatting sqref=\"A2:A9\"><cfRule type=\"notContainsText\" priority=\"3\" operator=\"notContains\" text=\"丙\"><formula>ISERROR(SEARCH(\"丙\",A2))</formula></cfRule></conditionalFormatting>";
    let data = book(&[row(1, "", &[s("A1", "名")])], tail, "");
    let v = json!({"conditional": [
        {"rule": 1, "range": "B3:B9"},
        {"rule": 2, "range": "B3:B9"},
        {"rule": 3, "range": "B3:B9"}
    ]});
    let (out, _, _) = run(&data, v.clone());
    let xml = part(&out, "xl/worksheets/sheet1.xml");
    for f in [
        "LEFT(B3,LEN(&quot;甲&quot;))=&quot;甲&quot;",
        "RIGHT(B3,LEN(&quot;乙&quot;))=&quot;乙&quot;",
        "ISERROR(SEARCH(&quot;丙&quot;,B3))",
    ] {
        let raw = f.replace("&quot;", "\"");
        assert!(xml.contains(f) || xml.contains(&raw), "{f}：{xml}");
    }
    // 公式还锚在旧格子的拦得住。
    caught(
        &data,
        &swapped(&out, "xl/worksheets/sheet1.xml", "LEFT(B3,", "LEFT(A2,"),
        v,
    );
}

#[test]
fn deleting_with_extra_fields_is_refused() {
    let data = samples::objects_xlsx();
    let why = rejected(
        &data,
        json!({"validation": [{"sheet": "名单", "range": "D2:D9", "delete": true, "prompt": "选一个"}]}),
    );
    assert!(
        why.contains("只写 range 和 delete") && why.contains("prompt"),
        "{why}"
    );
    for extra in ["operator", "value2", "error", "allow_blank", "strict"] {
        let mut item = json!({"sheet": "名单", "range": "D2:D9", "delete": true});
        item[extra] = if matches!(extra, "allow_blank" | "strict") {
            json!(false)
        } else {
            json!("x")
        };
        assert!(
            rejected(&data, json!({"validation": [item]})).contains(extra),
            "{extra}"
        );
    }
    let why = rejected(
        &data,
        json!({"conditional": [{"sheet": "名单", "rule": 1, "delete": true, "stop": true}]}),
    );
    assert!(why.contains("只写 rule 和 delete"), "{why}");
}

#[test]
fn changing_scale_colors_keeps_the_points() {
    let tail = "<conditionalFormatting sqref=\"B2:B9\"><cfRule type=\"colorScale\" priority=\"1\"><colorScale><cfvo type=\"num\" val=\"0\"/><cfvo type=\"num\" val=\"100\"/><color theme=\"4\" tint=\"0.5\"/><color rgb=\"FF63BE7B\"/></colorScale></cfRule></conditionalFormatting>";
    let data = book(&[row(1, "", &[s("B1", "分")])], tail, "");
    let v = json!({"conditional": [{"rule": 1, "colors": ["#FFFFFF", "#FF0000"]}]});
    let (out, _, _) = run(&data, v.clone());
    let xml = part(&out, "xl/worksheets/sheet1.xml");
    assert!(xml.contains("<cfvo type=\"num\" val=\"0\"/><cfvo type=\"num\" val=\"100\"/><color rgb=\"FFFFFFFF\"/><color rgb=\"FFFF0000\"/>"), "{xml}");
    caught(
        &data,
        &swapped(
            &out,
            "xl/worksheets/sheet1.xml",
            "val=\"100\"",
            "val=\"90\"",
        ),
        v,
    );
    // 个数变了：换成最小、50%、最大。
    let (out, _, _) = run(
        &data,
        json!({"conditional": [{"rule": 1, "colors": ["#FFFFFF", "#FFEB84", "#FF0000"]}]}),
    );
    let xml = part(&out, "xl/worksheets/sheet1.xml");
    assert!(
        xml.contains(
            "<cfvo type=\"min\"/><cfvo type=\"percentile\" val=\"50\"/><cfvo type=\"max\"/>"
        ),
        "{xml}"
    );
}

/// 带 Excel 2010 扩展的数据条：主规则 + 扩展里同 id 的 x14 规则；扩展里另有一个迷你图的 ext。
fn paired_bar() -> Vec<u8> {
    let x14 = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";
    let xm = "http://schemas.microsoft.com/office/excel/2006/main";
    let tail = format!(
        "<conditionalFormatting sqref=\"B2:B9\"><cfRule type=\"dataBar\" priority=\"1\"><dataBar><cfvo type=\"min\"/><cfvo type=\"max\"/><color rgb=\"FF638EC6\"/></dataBar><extLst><ext uri=\"{{B025F937-C7B1-47D3-B67F-A62EFF666E3E}}\" xmlns:x14=\"{x14}\"><x14:id>{{00000000-0000-0000-0000-000000000001}}</x14:id></ext></extLst></cfRule></conditionalFormatting><conditionalFormatting sqref=\"C2:C9\"><cfRule type=\"cellIs\" priority=\"2\" operator=\"greaterThan\"><formula>5</formula></cfRule></conditionalFormatting>"
    );
    let ext = format!(
        "<extLst><ext uri=\"{{78C0D931-6437-407d-A8EE-F0AAD7539E65}}\" xmlns:x14=\"{x14}\"><x14:conditionalFormattings><x14:conditionalFormatting xmlns:xm=\"{xm}\"><x14:cfRule type=\"dataBar\" id=\"{{00000000-0000-0000-0000-000000000001}}\"><x14:dataBar minLength=\"0\" maxLength=\"100\" gradient=\"0\"><x14:cfvo type=\"autoMin\"/><x14:cfvo type=\"autoMax\"/><x14:negativeFillColor rgb=\"FFFF0000\"/><x14:axisColor rgb=\"FF000000\"/></x14:dataBar></x14:cfRule><xm:sqref>B2:B9</xm:sqref></x14:conditionalFormatting></x14:conditionalFormattings></ext><ext uri=\"{{05C60535-1F16-4fd2-B633-F4F36F0B64E0}}\" xmlns:x14=\"{x14}\"><x14:sparklineGroups xmlns:xm=\"{xm}\"><x14:sparklineGroup displayEmptyCellsAs=\"gap\"><x14:sparklines><x14:sparkline><xm:f>表!B2:B9</xm:f><xm:sqref>E2</xm:sqref></x14:sparkline></x14:sparklines></x14:sparklineGroup></x14:sparklineGroups></ext></extLst>"
    );
    let rows = [row(1, "", &[s("B1", "分"), s("C1", "次")])];
    swapped(
        &book(&rows, &tail, ""),
        "xl/worksheets/sheet1.xml",
        "</worksheet>",
        &format!("{ext}</worksheet>"),
    )
}

#[test]
fn paired_data_bars_move_and_go_as_one() {
    let data = paired_bar();
    let o = Book::open(&data, &open())
        .unwrap()
        .outline_sheet("表")
        .unwrap();
    let c = o.sheets[0].conditional.clone().unwrap();
    assert_eq!(c.len(), 2, "配对的两半算一条：{c:?}");
    assert!(!c[0].text.contains("只能看"), "{:?}", c[0]);

    // 改范围：两边一起换，迷你图那个 ext 一个字节不动。
    let v = json!({"conditional": [{"rule": 1, "range": "D2:D9"}]});
    let (out, _, _) = run(&data, v.clone());
    let xml = part(&out, "xl/worksheets/sheet1.xml");
    assert!(
        xml.contains("<conditionalFormatting sqref=\"D2:D9\">")
            && xml.contains("<xm:sqref>D2:D9</xm:sqref>"),
        "{xml}"
    );
    assert!(xml.contains("<xm:sqref>E2</xm:sqref>"));
    caught(
        &data,
        &swapped(
            &out,
            "xl/worksheets/sheet1.xml",
            "<xm:sqref>D2:D9</xm:sqref>",
            "<xm:sqref>B2:B9</xm:sqref>",
        ),
        v.clone(),
    );
    caught(
        &data,
        &swapped(
            &out,
            "xl/worksheets/sheet1.xml",
            "displayEmptyCellsAs=\"gap\"",
            "displayEmptyCellsAs=\"zero\"",
        ),
        v,
    );

    // 删：扩展里那半连同它的 ext 一起去掉，别的 ext 留着。
    let v = json!({"conditional": [{"rule": 1, "delete": true}]});
    let (out, _, _) = run(&data, v.clone());
    let xml = part(&out, "xl/worksheets/sheet1.xml");
    assert!(
        !xml.contains("dataBar") && !xml.contains("conditionalFormattings"),
        "{xml}"
    );
    assert!(xml.contains("sparklineGroups"), "{xml}");
    let o = Book::open(&out, &open())
        .unwrap()
        .outline_sheet("表")
        .unwrap();
    assert_eq!(o.sheets[0].conditional.as_ref().unwrap().len(), 1);
    // 扩展里那半没删掉的拦得住。
    let kept = swapped(
        &data,
        "xl/worksheets/sheet1.xml",
        "<conditionalFormatting sqref=\"B2:B9\"><cfRule type=\"dataBar\" priority=\"1\"><dataBar><cfvo type=\"min\"/><cfvo type=\"max\"/><color rgb=\"FF638EC6\"/></dataBar><extLst><ext uri=\"{B025F937-C7B1-47D3-B67F-A62EFF666E3E}\" xmlns:x14=\"http://schemas.microsoft.com/office/spreadsheetml/2009/9/main\"><x14:id>{00000000-0000-0000-0000-000000000001}</x14:id></ext></extLst></cfRule></conditionalFormatting>",
        "",
    );
    caught(&data, &kept, v);

    // 换种类：扩展里那半去掉；新加一条：都往后挪。
    let (out, _, _) = run(
        &data,
        json!({"conditional": [
            {"rule": 1, "type": "color_scale", "colors": ["#FFFFFF", "#FF0000"]},
            {"range": "F2:F9", "type": "duplicate", "fill": "#FFC7CE"}
        ]}),
    );
    let xml = part(&out, "xl/worksheets/sheet1.xml");
    assert!(
        !xml.contains("x14:cfRule") && xml.contains("colorScale"),
        "{xml}"
    );
    // 改颜色：扩展里另有一份样式，拒绝。
    assert!(
        rejected(
            &data,
            json!({"conditional": [{"rule": 1, "color": "#000000"}]})
        )
        .contains("Excel 2010")
    );
}

#[test]
fn counts_and_drop_down_settings_are_checked() {
    let tail = "<dataValidations count=\"1\"><dataValidation type=\"list\" allowBlank=\"1\" showDropDown=\"1\" imeMode=\"off\" sqref=\"D2:D9\"><formula1>\"是,否\"</formula1></dataValidation></dataValidations>";
    let data = book(&[row(1, "", &[s("D1", "是否")])], tail, "");
    let v =
        json!({"validation": [{"range": "D4:D5", "type": "whole", "operator": ">", "value": "0"}]});
    let (out, _, _) = run(&data, v.clone());
    let xml = part(&out, "xl/worksheets/sheet1.xml");
    assert!(
        xml.contains("showDropDown=\"1\" imeMode=\"off\" sqref=\"D2:D3 D6:D9\""),
        "{xml}"
    );
    assert!(xml.contains("<dataValidations count=\"2\">"), "{xml}");
    for (from, to) in [
        ("showDropDown=\"1\" ", ""),
        ("imeMode=\"off\"", "imeMode=\"on\""),
        (
            "<dataValidations count=\"2\">",
            "<dataValidations count=\"3\">",
        ),
    ] {
        caught(
            &data,
            &swapped(&out, "xl/worksheets/sheet1.xml", from, to),
            v.clone(),
        );
    }
    let v = json!({"merge": [{"range": "A2:B2"}]});
    let (out, _, _) = run(&data, v.clone());
    let xml = part(&out, "xl/worksheets/sheet1.xml");
    assert!(xml.contains("<mergeCells count=\"1\">"), "{xml}");
    caught(
        &data,
        &swapped(
            &out,
            "xl/worksheets/sheet1.xml",
            "<mergeCells count=\"1\">",
            "<mergeCells count=\"2\">",
        ),
        v,
    );
}

#[test]
fn cell_rules_compare_dates_by_serial_and_keep_a_way_to_compare_text() {
    let data = book(
        &[
            row(1, "", &[s("A1", "日期")]),
            row(2, "", &[n("A2", "46023")]),
        ],
        "",
        "",
    );
    // 日期样子的值写成序号（1900 起算，2026-01-01 = 46023）；预览照写日期
    let v = json!({"conditional": [{"range": "A2:A9", "type": "cell", "operator": "<", "value": "2026-01-01", "bold": true}]});
    let (out, preview, _) = run(&data, v.clone());
    assert!(preview[0].contains("< 2026-01-01"), "{preview:?}");
    let xml = part(&out, "xl/worksheets/sheet1.xml");
    assert!(xml.contains("<formula>46023</formula>"), "{xml}");
    // 写坏（仍照字写）的输出核对不过
    caught(
        &data,
        &swapped(
            &out,
            "xl/worksheets/sheet1.xml",
            "<formula>46023</formula>",
            "<formula>\"2026-01-01\"</formula>",
        ),
        v,
    );
    // 改值也一样；between 两头都换
    let (out2, preview2, _) = run(
        &out,
        json!({"conditional": [{"rule": 1, "operator": "between", "value": "2026-01-01", "value2": "2026-01-31"}]}),
    );
    assert!(preview2[0].contains("2026-01-31"), "{preview2:?}");
    let xml2 = part(&out2, "xl/worksheets/sheet1.xml");
    assert!(
        xml2.contains("<formula>46023</formula><formula>46053</formula>"),
        "{xml2}"
    );
    // 想按字比：写 ="…"
    let (out3, _, _) = run(
        &data,
        json!({"conditional": [{"range": "A2:A9", "type": "cell", "operator": "=", "value": "=\"2026-01-01\"", "bold": true}]}),
    );
    let xml3 = part(&out3, "xl/worksheets/sheet1.xml");
    assert!(xml3.contains("<formula>\"2026-01-01\"</formula>"), "{xml3}");
}
