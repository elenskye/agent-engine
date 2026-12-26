//! 透视表（`docs/decisions.md`「表格对象和透视表」）：`excel_table` 新建（三种数据源、行列值筛选、日期分组、显示名和格式、
//! 新表和已有表）、删（清格子、去部件、没人用的缓存），各条拒绝，独立核对能发现写错的。
#![cfg(feature = "samples")]

mod common;
use common::zip::{names, part, swapped, without_parts};
use engine_excel::edit::EditResult;
use engine_excel::table::{TableRequest, table};
use engine_excel::{Book, Open, samples, verify};
use serde_json::{Value, json};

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

fn refused(bytes: &[u8], v: Value) -> String {
    let out = run(bytes, v);
    assert!(out.bytes.is_none());
    out.rejected.join("\n")
}

fn book(bytes: &[u8]) -> Book {
    Book::open(bytes, &Open::new("表.xlsx")).unwrap()
}

/// 新建的透视表部件（原文件里没有的）。
fn new_part(before: &[u8], after: &[u8], prefix: &str) -> String {
    let old = names(before);
    names(after)
        .into_iter()
        .find(|n| n.starts_with(prefix) && !n.contains("_rels") && !old.contains(n))
        .unwrap_or_else(|| panic!("没有新的 {prefix}"))
}

#[test]
fn a_range_source_on_a_new_sheet() {
    let source = samples::budget_xlsx();
    let (out, result) = written(
        &source,
        json!({"add_pivots": [{"source": "'预算 表'!A2:C5", "rows": ["项目"], "values": [{"field": "金额"}]}]}),
    );
    assert!(
        result.preview.iter().any(|l| l.contains(
            "新建透视表「数据透视表1」：放在新表「数据透视表1」A3（数据源 表「预算 表」A2:C5；行 项目；值 求和项:金额）"
        )),
        "{:?}",
        result.preview
    );
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w.contains("要 Excel 打开时刷新才有数")),
        "{:?}",
        result.warnings
    );
    let b = book(&out);
    let names: Vec<String> = b.names();
    let at = names.iter().position(|n| n == "数据透视表1").unwrap();
    assert_eq!(
        names[at - 1],
        "预算 表",
        "新表放在数据源那张表后面：{names:?}"
    );
    let pivots = b.pivots();
    let p = pivots.iter().find(|p| p.name == "数据透视表1").unwrap();
    assert_eq!(p.sheet, "数据透视表1");
    assert_eq!(p.area.to_string(), "A3");
    assert!(p.refresh_on_open);
    assert_eq!(p.rows, ["项目"]);
    assert_eq!(p.values, ["求和项:金额"]);
    let cache = part(
        &out,
        &new_part(&source, &out, "xl/pivotCache/pivotCacheDefinition"),
    )
    .unwrap();
    assert!(cache.contains("refreshOnLoad=\"1\""), "{cache}");
    assert!(
        cache.contains("<worksheetSource ref=\"A2:C5\" sheet=\"预算 表\"/>"),
        "{cache}"
    );
    let pt = part(&out, &new_part(&source, &out, "xl/pivotTables/pivotTable")).unwrap();
    assert!(
        pt.contains("<location ref=\"A3\" firstHeaderRow=\"1\" firstDataRow=\"1\""),
        "{pt}"
    );
    assert!(!pt.contains("x=\"-2\""), "{pt}");
    let wb = part(&out, "xl/workbook.xml").unwrap();
    assert!(
        wb.contains("<pivotCaches><pivotCache cacheId=\"1\""),
        "{wb}"
    );
}

/// 新表也进 docProps/app.xml 的表名清单（和加表一样）
#[test]
fn a_new_sheet_goes_into_app_xml() {
    let source = samples::sheets_xlsx();
    let old_app = part(&source, "docProps/app.xml").unwrap();
    assert!(!old_app.contains("数据透视表1"), "{old_app}");
    let (out, _) = written(
        &source,
        json!({"add_pivots": [{"source": "'预算 表'!A1:B3", "rows": ["项目"], "values": [{"field": "金额"}]}]}),
    );
    let app = part(&out, "docProps/app.xml").unwrap();
    assert!(
        app.contains("<vt:lpstr>预算 表</vt:lpstr><vt:lpstr>数据透视表1</vt:lpstr>"),
        "{app}"
    );
}

#[test]
fn rows_columns_two_values_a_filter_and_date_groups() {
    let source = samples::ledger_xlsx();
    let ask = json!({"add_pivots": [{
        "source": "流水!A1:E13", "name": "月度", "rows": ["日期"], "columns": ["地区"],
        "values": [{"field": "金额", "name": "金额合计", "number_format": "#,##0.0"}, {"field": "数量", "function": "count"}],
        "filters": [{"field": "产品", "value": "苹果"}],
        "group": [{"field": "日期", "by": ["years", "quarters", "months"]}]
    }]});
    let (out, result) = written(&source, ask.clone());
    let text = result.preview.join("\n");
    assert!(text.contains("行 年 › 季度 › 日期（按月）"), "{text}");
    assert!(text.contains("筛选 产品 = 苹果"), "{text}");
    let cache = part(
        &out,
        &new_part(&source, &out, "xl/pivotCache/pivotCacheDefinition"),
    )
    .unwrap();
    // 加出来的字段排在最后，从细到粗：季度、年；par 串起来
    let q = cache.find("name=\"季度\"").unwrap();
    let y = cache.find("name=\"年\"").unwrap();
    assert!(cache.find("name=\"金额\"").unwrap() < q && q < y, "{cache}");
    assert!(
        cache.contains("<fieldGroup par=\"5\" base=\"0\"><rangePr groupBy=\"months\""),
        "{cache}"
    );
    assert!(
        cache.contains("<fieldGroup par=\"6\" base=\"0\"><rangePr groupBy=\"quarters\""),
        "{cache}"
    );
    assert!(cache.contains("<groupItems count=\"14\">"), "{cache}");
    assert!(cache.contains("<s v=\"苹果\"/>"), "{cache}");
    let pt = part(&out, &new_part(&source, &out, "xl/pivotTables/pivotTable")).unwrap();
    assert!(
        pt.contains(
            "<rowFields count=\"3\"><field x=\"6\"/><field x=\"5\"/><field x=\"0\"/></rowFields>"
        ),
        "{pt}"
    );
    assert!(
        pt.contains("<colFields count=\"2\"><field x=\"1\"/><field x=\"-2\"/></colFields>"),
        "{pt}"
    );
    assert!(
        pt.contains("<pageField fld=\"2\" item=\"0\" hier=\"-1\"/>"),
        "{pt}"
    );
    assert!(pt.contains("rowPageCount=\"1\" colPageCount=\"1\""), "{pt}");
    assert!(pt.contains("<location ref=\"A3\""), "{pt}");
    assert!(pt.contains("subtotal=\"count\""), "{pt}");
    // 自定义格式登记进样式表
    let styles = part(&out, "xl/styles.xml").unwrap();
    assert!(styles.contains("formatCode=\"#,##0.0\""), "{styles}");
    // 概况照新句式
    let b = book(&out);
    let p = b.pivots().into_iter().find(|p| p.name == "月度").unwrap();
    assert_eq!(p.rows, ["年", "季度", "日期"]);
    assert_eq!(p.columns, ["地区"]);
    assert_eq!(p.filters, ["产品"]);
    assert_eq!(p.values, ["金额合计", "计数项:数量"]);
}

#[test]
fn table_and_name_sources() {
    let source = samples::ledger_xlsx();
    let (out, result) = written(
        &source,
        json!({"add_pivots": [
            {"source": "订单", "rows": ["客户"], "values": [{"field": "金额", "function": "average"}]},
            {"source": "流水区", "rows": ["产品"], "values": [{"field": "金额", "function": "max"}], "filters": [{"field": "地区"}]}
        ]}),
    );
    let text = result.preview.join("\n");
    assert!(text.contains("数据源 「订单」（表格对象）"), "{text}");
    assert!(
        text.contains("数据源 「流水区」（定义的名称 = 流水!$A$1:$E$13）"),
        "{text}"
    );
    // 两张新透视表各在一张新表，名字接着已有的往下取
    let b = book(&out);
    let ps = b.pivots();
    let one = ps.iter().find(|p| p.values == ["平均值项:金额"]).unwrap();
    let two = ps.iter().find(|p| p.values == ["最大值项:金额"]).unwrap();
    assert_ne!(one.sheet, two.sheet);
    assert_eq!(two.filters, ["地区"]);
    // 筛选「全部」：主体往下让一行
    assert_eq!(two.area.to_string(), "A3");
    let caches: Vec<String> = names(&out)
        .into_iter()
        .filter(|n| n.starts_with("xl/pivotCache/pivotCacheDefinition") && !n.contains("_rels"))
        .collect();
    assert_eq!(caches.len(), 4, "每张新透视表一份新缓存：{caches:?}");
}

#[test]
fn on_an_existing_sheet() {
    let source = samples::ledger_xlsx();
    let (out, result) = written(
        &source,
        json!({"add_pivots": [{"source": "流水!A1:E13", "sheet": "流水", "cell": "H2", "rows": ["地区"], "values": [{"field": "金额"}], "filters": [{"field": "产品", "value": "梨"}]}]}),
    );
    let text = result.preview.join("\n");
    assert!(
        text.contains("放在「流水」H2（筛选在上面，主体从 H4 起）"),
        "{text}"
    );
    let b = book(&out);
    let p = b
        .pivots()
        .into_iter()
        .find(|p| p.name == "数据透视表1")
        .unwrap();
    assert_eq!(
        (p.sheet.as_str(), p.area.to_string()),
        ("流水", "H4".into())
    );
    // 一张表上只放一张等刷新的
    let why = refused(
        &out,
        json!({"add_pivots": [{"source": "流水!A1:E13", "sheet": "流水", "cell": "M1", "rows": ["地区"]}]}),
    );
    assert!(
        why.contains("等 Excel 打开时刷新的透视表「数据透视表1」"),
        "{why}"
    );
}

#[test]
fn refusals() {
    let source = samples::ledger_xlsx();
    let cases = [
        (
            json!({"source": "流水!A1:E13", "sheet": "流水", "cell": "A10", "rows": ["地区"]}),
            "从 A10 往右、往下有内容",
        ),
        (
            json!({"source": "流水!A:E", "rows": ["地区"]}),
            "不认整列、整行",
        ),
        (
            json!({"source": "流水区", "values": [{"field": "价格"}]}),
            "没有字段「价格」",
        ),
        (
            json!({"source": "流水区", "rows": ["产品"], "filters": [{"field": "地区", "value": "西北"}]}),
            "「地区」列里没有「西北」",
        ),
        (
            json!({"source": "订单", "rows": ["客户"], "values": [{"field": "金额", "name": "金额"}]}),
            "和字段「金额」同名",
        ),
        (
            json!({"source": "流水!A1:E13", "rows": ["地区"], "columns": ["地区"]}),
            "只能放一处",
        ),
        (
            json!({"source": "流水!A1:E13", "rows": ["地区"], "group": [{"field": "地区", "by": ["months"]}]}),
            "不是日期，分不了组",
        ),
        (
            json!({"source": "流水!A1:E13", "rows": ["产品"], "group": [{"field": "日期", "by": ["months"]}]}),
            "要放在行或列上",
        ),
        (json!({"source": "流水!A1:E13"}), "至少给一样"),
        (
            json!({"source": "流水!A1:E13", "rows": ["地区"], "sheet": "流水"}),
            "sheet 和 cell 要一起写",
        ),
        (
            json!({"source": "没有这个", "rows": ["地区"]}),
            "没有叫「没有这个」",
        ),
        (
            json!({"source": "流水!A1:E13", "rows": ["地区"], "values": [{"field": "金额", "function": "median"}]}),
            "只认 sum",
        ),
        (
            json!({"source": "流水!A1:E1", "rows": ["地区"]}),
            "只有一行",
        ),
    ];
    for (ask, want) in cases {
        let why = refused(&source, json!({"add_pivots": [ask]}));
        assert!(why.contains(want), "{ask}：{why}");
    }
}

#[test]
fn deleting_clears_the_cells_and_drops_unused_caches() {
    let source = samples::pivot_xlsx();
    let (out, result) = written(
        &source,
        json!({"delete_pivots": [{"pivot": "数据透视表1"}]}),
    );
    assert!(
        result
            .preview
            .iter()
            .any(|l| l == "删了透视表「数据透视表1」，清掉了「透视」A3:B6"),
        "{:?}",
        result.preview
    );
    let all = names(&out);
    assert!(
        !all.iter().any(|n| n.starts_with("xl/pivotTables/")),
        "{all:?}"
    );
    assert!(
        !all.iter().any(|n| n.starts_with("xl/pivotCache/")),
        "{all:?}"
    );
    let wb = part(&out, "xl/workbook.xml").unwrap();
    assert!(!wb.contains("pivotCache"), "{wb}");
    let types = part(&out, "[Content_Types].xml").unwrap();
    assert!(!types.contains("pivot"), "{types}");
    let s = book(&out).sheet("透视").unwrap();
    assert!(
        (3..=6).all(|r| (1..=2).all(|c| s.cell(c, r).is_none())),
        "{:?}",
        s.rows
    );
    // 两张共用一份缓存：删一张，缓存留着
    let ledger = samples::ledger_xlsx();
    let (out, _) = written(&ledger, json!({"delete_pivots": [{"pivot": "按地区"}]}));
    let ps = book(&out).pivots();
    assert_eq!(ps.len(), 1);
    assert!(
        names(&out)
            .iter()
            .any(|n| n == "xl/pivotCache/pivotCacheDefinition2.xml")
    );
    // 找不到、同名要写 sheet
    let why = refused(&ledger, json!({"delete_pivots": [{"pivot": "没有"}]}));
    assert!(why.contains("有「按地区」（「透视」）"), "{why}");
}

#[test]
fn delete_then_add_in_one_batch() {
    let source = samples::pivot_xlsx();
    let (out, _) = written(
        &source,
        json!({"delete_pivots": [{"pivot": "数据透视表1"}],
               "add_pivots": [{"source": "销售", "sheet": "透视", "cell": "A3", "rows": ["地区"], "values": [{"field": "金额"}]}]}),
    );
    let ps = book(&out).pivots();
    assert_eq!(ps.len(), 1);
    assert_eq!(ps[0].name, "数据透视表2");
    assert!(ps[0].refresh_on_open);
}

#[test]
fn the_check_catches_wrong_pivots() {
    let source = samples::ledger_xlsx();
    let open = Open::new("表.xlsx");
    let ask_json = json!({"add_pivots": [{"source": "流水!A1:E13", "name": "月度", "rows": ["日期"],
        "values": [{"field": "金额"}, {"field": "数量", "function": "count"}],
        "filters": [{"field": "产品", "value": "苹果"}],
        "group": [{"field": "日期", "by": ["years", "months"]}]}]});
    let ask = request(ask_json.clone());
    let (good, _) = written(&source, ask_json);
    verify::table(&source, &good, &ask, &open).unwrap();
    let pt = new_part(&source, &good, "xl/pivotTables/pivotTable");
    let cache = new_part(&source, &good, "xl/pivotCache/pivotCacheDefinition");
    for (path, from, to) in [
        (pt.as_str(), "<field x=\"-2\"/>", ""),
        (pt.as_str(), "item=\"0\"", "item=\"1\""),
        (pt.as_str(), "subtotal=\"count\" ", ""),
        (pt.as_str(), "<location ref=\"A3\"", "<location ref=\"A4\""),
        (cache.as_str(), "refreshOnLoad=\"1\"", "refreshOnLoad=\"0\""),
        (cache.as_str(), "groupBy=\"months\"", "groupBy=\"quarters\""),
        (cache.as_str(), "ref=\"A1:E13\"", "ref=\"A1:E12\""),
        ("xl/workbook.xml", "cacheId=\"3\"", "cacheId=\"1\""),
        // 审核第 12 条补上的：项指着没有的共享项、分组的底的共享项、数据从哪行哪列起、筛选几列、记录的内容类型
        (pt.as_str(), "<item x=\"0\"/>", "<item x=\"99\"/>"),
        (pt.as_str(), "firstDataRow=\"2\"", "firstDataRow=\"1\""),
        (pt.as_str(), "firstDataCol=\"1\"", "firstDataCol=\"0\""),
        (pt.as_str(), "colPageCount=\"1\"", "colPageCount=\"2\""),
        (cache.as_str(), "containsDate=\"1\"", "containsDate=\"0\""),
        (
            cache.as_str(),
            "minDate=\"2025-11-03",
            "minDate=\"2025-11-04",
        ),
        (
            "[Content_Types].xml",
            "pivotCacheRecords3.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.pivotCacheRecords+xml\"",
            "pivotCacheRecords3.xml\" ContentType=\"application/xml\"",
        ),
    ] {
        let bad = swapped(&good, path, from, to);
        assert!(
            verify::table(&source, &bad, &ask, &open).is_err(),
            "{path}：{from} → {to} 没被查出来"
        );
    }
}

/// 审核第 1 条：序号 0、60 的日期和只有时间的值写不进缓存：分组、选值都挡。
#[test]
fn dates_the_cache_cannot_hold_are_refused() {
    for v in ["60", "0", "0.5"] {
        let source = swapped(
            &samples::ledger_xlsx(),
            "xl/worksheets/sheet1.xml",
            "<v>45964</v>",
            &format!("<v>{v}</v>"),
        );
        let why = refused(
            &source,
            json!({"add_pivots": [{"source": "流水!A1:E13", "rows": ["日期"], "group": [{"field": "日期", "by": ["months"]}]}]}),
        );
        assert!(why.contains("A2 不是日期，分不了组"), "{v}：{why}");
        let why = refused(
            &source,
            json!({"add_pivots": [{"source": "流水!A1:E13", "rows": ["地区"], "filters": [{"field": "日期", "value": "2025-11-18"}]}]}),
        );
        assert!(why.contains("写不进缓存，不能选值"), "{v}：{why}");
    }
}

/// 审核第 9 条：只在一张表里有效的名称作数据源，缓存写上 `sheet`；核对查得出漏写。
#[test]
fn local_names_carry_their_sheet() {
    let source = swapped(
        &samples::ledger_xlsx(),
        "xl/workbook.xml",
        "<definedName name=\"流水区\">",
        "<definedName name=\"本表区\" localSheetId=\"0\">流水!$A$1:$E$13</definedName><definedName name=\"流水区\">",
    );
    let ask_json = json!({"add_pivots": [{"source": "本表区", "rows": ["地区"], "values": [{"field": "金额"}]}]});
    let (out, _) = written(&source, ask_json.clone());
    let cache = new_part(&source, &out, "xl/pivotCache/pivotCacheDefinition");
    let xml = part(&out, &cache).unwrap();
    assert!(
        xml.contains("<worksheetSource name=\"本表区\" sheet=\"流水\"/>"),
        "{xml}"
    );
    let bad = swapped(&out, &cache, " sheet=\"流水\"", "");
    let open = Open::new("表.xlsx");
    assert!(verify::table(&source, &bad, &request(ask_json), &open).is_err());
}

/// 审核第 10 条：excel_table 改了作数据源的表格对象的范围，缓存打开时刷新；核对查得出没刷新。
#[test]
fn a_resized_table_source_refreshes_its_pivots() {
    let source = samples::pivot_xlsx();
    let ask_json = json!({"edit_tables": [{"table": "销售", "range": "A1:C5"}]});
    let (out, result) = written(&source, ask_json.clone());
    let cache = "xl/pivotCache/pivotCacheDefinition1.xml";
    assert!(part(&out, cache).unwrap().contains("refreshOnLoad=\"1\""));
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w == "透视表「数据透视表1」的数据源「销售」变了，Excel 打开时刷新"),
        "{:?}",
        result.warnings
    );
    let bad = swapped(&out, cache, " refreshOnLoad=\"1\"", "");
    let open = Open::new("表.xlsx");
    assert!(verify::table(&source, &bad, &request(ask_json), &open).is_err());
    // 只改样式：数据区没变，不刷新
    let (out, _) = written(
        &source,
        json!({"edit_tables": [{"table": "销售", "style": "TableStyleLight1"}]}),
    );
    assert!(!part(&out, cache).unwrap().contains("refreshOnLoad"));
}

/// 审核第 11 条：字段名重名不分大小写时照 Unicode（Ä 和 ä 算同名），和核对一样。
#[test]
fn field_names_compare_with_unicode_case() {
    let source = swapped(
        &swapped(
            &samples::ledger_xlsx(),
            "xl/sharedStrings.xml",
            ">地区</t>",
            ">Äpfel</t>",
        ),
        "xl/sharedStrings.xml",
        ">产品</t>",
        ">äpfel</t>",
    );
    let why = refused(
        &source,
        json!({"add_pivots": [{"source": "流水!A1:E13", "rows": ["日期"]}]}),
    );
    assert!(why.contains("数据源第一行有两个「äpfel」"), "{why}");
}

/// 审核第 12 条：删透视表时跟着它的条件格式（`pivot="1"`）一并去掉；核对查得出留着的。
#[test]
fn deleting_drops_the_pivot_formats() {
    let cf = "<conditionalFormatting pivot=\"1\" sqref=\"B4:B5\"><cfRule type=\"dataBar\" priority=\"1\"><dataBar><cfvo type=\"min\"/><cfvo type=\"max\"/><color rgb=\"FF638EC6\"/></dataBar></cfRule></conditionalFormatting>";
    let other = "<conditionalFormatting sqref=\"D1\"><cfRule type=\"cellIs\" priority=\"2\" operator=\"greaterThan\"><formula>0</formula></cfRule></conditionalFormatting>";
    let source = swapped(
        &samples::pivot_xlsx(),
        "xl/worksheets/sheet2.xml",
        "<pageMargins",
        &format!("{cf}{other}<pageMargins"),
    );
    let ask_json = json!({"delete_pivots": [{"pivot": "数据透视表1"}]});
    let (out, _) = written(&source, ask_json.clone());
    let sheet = part(&out, "xl/worksheets/sheet2.xml").unwrap();
    assert!(!sheet.contains("pivot=\"1\""), "{sheet}");
    assert!(sheet.contains(other), "{sheet}");
    let bad = swapped(
        &out,
        "xl/worksheets/sheet2.xml",
        "<pageMargins",
        &format!("{cf}<pageMargins"),
    );
    let open = Open::new("表.xlsx");
    assert!(verify::table(&source, &bad, &request(ask_json), &open).is_err());
}

/// 扩展里跟着透视表的条件格式（`x14:conditionalFormatting pivot="1"`，范围在 `xm:sqref`）也去掉：别的规则、别的扩展
/// 照旧，去空的 `ext`、`extLst` 不留；核对查得出留着的。
#[test]
fn deleting_drops_the_extended_pivot_formats() {
    const SHEET: &str = "xl/worksheets/sheet2.xml";
    let rule = |pivot: &str, at: &str, id: u32| {
        format!(
            "<x14:conditionalFormatting xmlns:xm=\"http://schemas.microsoft.com/office/excel/2006/main\"{pivot}><x14:cfRule type=\"iconSet\" priority=\"{id}\" id=\"{{00000000-0000-0000-0000-00000000000{id}}}\"><x14:iconSet iconSet=\"3Triangles\"><x14:cfvo type=\"percent\"><xm:f>0</xm:f></x14:cfvo><x14:cfvo type=\"percent\"><xm:f>33</xm:f></x14:cfvo><x14:cfvo type=\"percent\"><xm:f>67</xm:f></x14:cfvo></x14:iconSet></x14:cfRule><xm:sqref>{at}</xm:sqref></x14:conditionalFormatting>"
        )
    };
    let ext = |rules: &str| {
        format!(
            "<ext xmlns:x14=\"http://schemas.microsoft.com/office/spreadsheetml/2009/9/main\" uri=\"{{78C0D931-6437-407d-A8EE-F0AAD7539E65}}\"><x14:conditionalFormattings>{rules}</x14:conditionalFormattings></ext>"
        )
    };
    let ours = rule(" pivot=\"1\"", "B4:B5", 5);
    let mine = rule("", "D1", 6);
    let far = rule(" pivot=\"1\"", "Z90:Z91", 7);
    let other = "<ext uri=\"{00000000-1111-2222-3333-444444444444}\"><x/></ext>";
    let base = samples::pivot_xlsx();
    let with = |list: &str| swapped(&base, SHEET, "</worksheet>", &format!("{list}</worksheet>"));
    let ask = json!({"delete_pivots": [{"pivot": "数据透视表1"}]});
    let open = Open::new("表.xlsx");
    for (before, left) in [
        (format!("<extLst>{}</extLst>", ext(&ours)), String::new()),
        (
            format!("<extLst>{}{other}</extLst>", ext(&ours)),
            format!("<extLst>{other}</extLst>"),
        ),
        (
            format!("<extLst>{}</extLst>", ext(&format!("{ours}{mine}{far}"))),
            format!("<extLst>{}</extLst>", ext(&format!("{mine}{far}"))),
        ),
    ] {
        let source = with(&before);
        let (out, _) = written(&source, ask.clone());
        let sheet = part(&out, SHEET).unwrap();
        assert!(sheet.ends_with(&format!("{left}</worksheet>")), "{sheet}");
        assert_eq!(sheet.contains("<extLst>"), !left.is_empty());
        // 写入器要是留着，核对不过
        let bad = swapped(
            &out,
            SHEET,
            &format!("{left}</worksheet>"),
            &format!("{before}</worksheet>"),
        );
        assert!(verify::table(&source, &bad, &request(ask.clone()), &open).is_err());
    }
}

// ---------- 改已有的 ----------

/// 「台账」：流水做的透视表，自己一张表（行 地区，列 产品，值 金额 求和和计数「笔数」，筛选 日期）。
fn made() -> Vec<u8> {
    let (out, _) = written(
        &samples::ledger_xlsx(),
        json!({"add_pivots": [{"source": "流水!A1:E13", "name": "台账", "rows": ["地区"], "columns": ["产品"],
            "values": [{"field": "金额"}, {"field": "金额", "function": "count", "name": "笔数"}],
            "filters": [{"field": "日期"}], "new_sheet": "台账"}]}),
    );
    out
}

fn info(bytes: &[u8], name: &str) -> engine_excel::PivotInfo {
    book(bytes)
        .pivots()
        .into_iter()
        .find(|p| p.name == name)
        .unwrap()
}

/// 透视表「name」的定义、缓存的全文。
fn parts_of(bytes: &[u8], name: &str) -> (String, String) {
    let pt = names(bytes)
        .into_iter()
        .filter(|n| n.starts_with("xl/pivotTables/pivotTable"))
        .find(|n| {
            part(bytes, n)
                .unwrap()
                .contains(&format!(" name=\"{name}\""))
        })
        .unwrap();
    let rels = part(
        bytes,
        &pt.replace("pivotTables/", "pivotTables/_rels/")
            .replace(".xml", ".xml.rels"),
    )
    .unwrap();
    let cache = rels
        .split("pivotCache/")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .to_string();
    (
        part(bytes, &pt).unwrap(),
        part(bytes, &format!("xl/pivotCache/{cache}")).unwrap(),
    )
}

fn edit(pivot: &str, v: Value) -> Value {
    let mut e = v;
    e["pivot"] = json!(pivot);
    json!({ "edit_pivots": [e] })
}

const PT: &str = "xl/pivotTables/pivotTable1.xml";
const CACHE: &str = "xl/pivotCache/pivotCacheDefinition1.xml";

#[test]
fn editing_moves_fields_and_keeps_the_rest() {
    // 产品的一项设了手动格式、地区的一项藏着，样式是用户挑的
    let source = swapped(
        &samples::pivot_xlsx(),
        PT,
        "</dataFields>",
        "</dataFields><formats count=\"2\"><format dxfId=\"0\"><pivotArea field=\"0\" type=\"button\" dataOnly=\"0\" labelOnly=\"1\" outline=\"0\" axis=\"axisRow\" fieldPosition=\"0\"/></format><format dxfId=\"0\"><pivotArea collapsedLevelsAreSubtotals=\"1\"><references count=\"1\"><reference field=\"0\" count=\"1\"><x v=\"1\"/></reference></references></pivotArea></format></formats><pivotTableStyleInfo name=\"PivotStyleDark3\" showRowHeaders=\"1\"/><extLst><ext uri=\"{x}\"><y:z xmlns:y=\"urn:y\" a=\"1\"/></ext></extLst>",
    );
    let ask = edit(
        "数据透视表1",
        json!({"to": "按产品", "rows": ["地区", "产品"], "values": [{"field": "金额", "function": "count"}, {"field": "金额", "percent_of": "total", "name": "占比"}], "grand_totals": "bottom", "sort": [{"field": "地区", "by": "占比", "descending": true}]}),
    );
    let (out, result) = written(&source, ask.clone());
    let p = info(&out, "按产品");
    assert_eq!((p.rows.join(","), p.columns.len()), ("地区,产品".into(), 0));
    assert_eq!(p.values, ["计数项:金额", "占比"]);
    assert_eq!(p.value_fields[1].percent_of.as_deref(), Some("total"));
    assert_eq!(p.grand_totals, Some("bottom"));
    assert_eq!(p.sort[0].by.as_deref(), Some("占比"));
    assert!(p.refresh_on_open);
    assert_eq!(p.area.to_string(), "A3");
    let pt = part(&out, PT).unwrap();
    for kept in [
        "name=\"PivotStyleDark3\"",
        "<y:z xmlns:y=\"urn:y\" a=\"1\"/>",
        "rowHeaderCaption=\"行标签\"",
        "<formats count=\"2\">",
    ] {
        assert!(pt.contains(kept), "{kept}: {pt}");
    }
    assert!(!pt.contains("rowItems") && !pt.contains("colItems"), "{pt}");
    assert!(
        pt.contains("<colFields count=\"1\"><field x=\"-2\"/></colFields>"),
        "{pt}"
    );
    // 上次刷新的格子清掉了，别的部件一个字节不动
    let b = book(&out);
    assert!(
        b.sheet("透视")
            .unwrap()
            .rows
            .iter()
            .all(|r| r.cells.iter().all(|c| c.is_blank()))
    );
    for n in [
        "xl/worksheets/sheet1.xml",
        "xl/worksheets/sheet3.xml",
        "xl/styles.xml",
    ] {
        assert_eq!(part(&source, n), part(&out, n), "{n}");
    }
    let records = part(&out, "xl/pivotCache/pivotCacheRecords1.xml").unwrap();
    assert!(records.contains("count=\"0\"/>"), "{records}");
    let line = &result.preview[0];
    assert!(
        line.contains("行 地区 → 地区 › 产品")
            && line.contains("总计 行列都有 → 只有最下面的总计行"),
        "{line}"
    );
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w.contains("要 Excel 打开时刷新才有数"))
    );

    // 去掉的字段：设在它上面的格式跟着去掉
    let (out, result) = written(
        &source,
        edit("数据透视表1", json!({"rows": ["产品"], "columns": []})),
    );
    let pt = part(&out, PT).unwrap();
    assert!(!pt.contains("<formats"), "{pt}");
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w.contains("有 2 处手动格式")),
        "{:?}",
        result.warnings
    );

    // 核对查得出写坏的
    let open = Open::new("表.xlsx");
    let good = written(&source, ask.clone()).0;
    verify::table(&source, &good, &request(ask.clone()), &open).unwrap();
    for (name, from, to) in [
        (PT, "PivotStyleDark3", "PivotStyleDark4"),
        (
            PT,
            "showDataAs=\"percentOfTotal\"",
            "showDataAs=\"percentOfRow\"",
        ),
        (PT, "<formats count=\"2\">", "<formats count=\"3\">"),
        (PT, "colGrandTotals=\"0\"", "rowGrandTotals=\"0\""),
        (PT, "sortType=\"descending\"", "sortType=\"ascending\""),
        (
            PT,
            "<field x=\"0\"/><field x=\"1\"/>",
            "<field x=\"1\"/><field x=\"0\"/>",
        ),
        (PT, "ref=\"A3\"", "ref=\"A4\""),
        (PT, "<item x=\"1\"/>", "<item x=\"0\"/>"),
        (PT, "rowHeaderCaption=\"行标签\"", "rowHeaderCaption=\"行\""),
        (PT, "a=\"1\"", "a=\"2\""),
        (CACHE, "refreshOnLoad=\"1\"", "refreshOnLoad=\"0\""),
        (CACHE, "name=\"销售\"", "name=\"别的\""),
        (CACHE, "<s v=\"华北\"/>", "<s v=\"华南\"/>"),
        (
            "xl/pivotCache/pivotCacheRecords1.xml",
            "count=\"0\"",
            "count=\"3\"",
        ),
    ] {
        let bad = swapped(&good, name, from, to);
        assert!(
            verify::table(&source, &bad, &request(ask.clone()), &open).is_err(),
            "{from} → {to}"
        );
    }
}

#[test]
fn editing_only_the_name_or_the_number_format() {
    let source = samples::pivot_xlsx();
    let (out, result) = written(&source, edit("数据透视表1", json!({"to": "地区汇总"})));
    assert_eq!(result.preview, ["透视表「数据透视表1」改名为「地区汇总」"]);
    let changed: Vec<String> = names(&source)
        .into_iter()
        .filter(|n| part(&source, n) != part(&out, n))
        .collect();
    assert_eq!(changed, [PT]);
    // 只写 field：沿用原来的值字段；两张并排的也能改（形状不变）
    let (out, _) = written(
        &samples::ledger_xlsx(),
        edit(
            "按地区",
            json!({"values": [{"field": "金额", "number_format": "#,##0.00"}]}),
        ),
    );
    let (pt, _) = parts_of(&out, "按地区");
    assert!(
        pt.contains("name=\"求和项:金额\"") && pt.contains("numFmtId=\"4\""),
        "{pt}"
    );
    let why = refused(
        &samples::ledger_xlsx(),
        edit("按地区", json!({"rows": ["产品"]})),
    );
    assert!(why.contains("往右、往下还有别的内容"), "{why}");
}

#[test]
fn editing_the_filters_moves_the_body() {
    let source = made();
    // 已有一个筛选（日期），改成两个：上面没地方，主体往下推
    let (out, _) = written(
        &source,
        edit(
            "台账",
            json!({"columns": [], "filters": [{"field": "日期"}, {"field": "产品", "value": "苹果"}]}),
        ),
    );
    let p = info(&out, "台账");
    assert_eq!(p.filters, ["日期", "产品"]);
    let (pt, cache) = parts_of(&out, "台账");
    assert!(pt.contains("rowPageCount=\"2\""), "{pt}");
    assert!(pt.contains("item=\""), "{pt}");
    assert!(cache.contains("<s v=\"苹果\"/>"), "{cache}");
    // 改回全部；原来选的不写 value 就留着
    let (kept, _) = written(&out, edit("台账", json!({"filters": [{"field": "产品"}]})));
    assert!(parts_of(&kept, "台账").0.contains("item=\""));
    let (all, _) = written(
        &out,
        edit("台账", json!({"filters": [{"field": "产品", "value": ""}]})),
    );
    assert!(!parts_of(&all, "台账").0.contains(" item=\""));
    // 筛选全去掉
    let (none, _) = written(&out, edit("台账", json!({"filters": []})));
    assert!(info(&none, "台账").filters.is_empty());
}

#[test]
fn editing_the_source_maps_fields_by_name() {
    // 换成「订单」：金额、数量还在（位置变了），地区没有了
    let source = made();
    let why = refused(&source, edit("台账", json!({"source": "订单"})));
    assert!(why.contains("字段「地区」不在数据源里了"), "{why}");
    let (out, _) = written(
        &source,
        edit(
            "台账",
            json!({"source": "订单", "rows": ["客户"], "columns": [], "filters": []}),
        ),
    );
    let p = info(&out, "台账");
    assert_eq!(p.source.name.as_deref(), Some("订单"));
    assert_eq!(p.rows, ["客户"]);
    assert_eq!(p.value_fields[0].field, "金额");
    let (pt, cache) = parts_of(&out, "台账");
    assert!(
        pt.contains("<pivotFields count=\"6\">") && cache.contains("<cacheFields count=\"6\">")
    );
}

#[test]
fn a_shared_cache_is_split() {
    // 两张透视表共用一份缓存
    let mut source = samples::ledger_xlsx();
    source = swapped(
        &source,
        "xl/pivotTables/_rels/pivotTable2.xml.rels",
        "pivotCacheDefinition2",
        "pivotCacheDefinition1",
    );
    source = swapped(
        &source,
        "xl/pivotTables/pivotTable2.xml",
        "cacheId=\"2\"",
        "cacheId=\"1\"",
    );
    source = swapped(
        &source,
        "xl/workbook.xml",
        "<pivotCache cacheId=\"2\" r:id=\"rId100\"/>",
        "",
    );
    let rels = part(&source, "xl/_rels/workbook.xml.rels").unwrap();
    let at = rels.find("<Relationship Id=\"rId100\"").unwrap();
    let end = at + rels[at..].find("/>").unwrap() + 2;
    source = swapped(&source, "xl/_rels/workbook.xml.rels", &rels[at..end], "");
    let source = without_parts(
        &source,
        &[
            "xl/pivotCache/pivotCacheDefinition2.xml",
            "xl/pivotCache/_rels/pivotCacheDefinition2.xml.rels",
            "xl/pivotCache/pivotCacheRecords2.xml",
        ],
    );
    let ask = edit("按地区", json!({"values": [{"field": "数量"}]}));
    let (out, result) = written(&source, ask);
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w.contains("和「按产品」共用一份数据缓存")),
        "{:?}",
        result.warnings
    );
    for n in [
        "xl/pivotTables/pivotTable2.xml",
        CACHE,
        "xl/pivotCache/pivotCacheRecords1.xml",
    ] {
        assert_eq!(part(&source, n), part(&out, n), "{n}");
    }
    assert!(!info(&out, "按产品").refresh_on_open && info(&out, "按地区").refresh_on_open);
    let ask = json!({"edit_pivots":[{"pivot":"按地区","values":[{"field":"数量"}]},{"pivot":"按产品","source":"流水!A1:E10"}]});
    let (different, _) = written(&source, ask.clone());
    let copy = names(&different)
        .into_iter()
        .find(|n| n.contains("pivotCacheDefinition") && !n.contains("_rels") && n != CACHE)
        .unwrap();
    let xml = part(&different, &copy).unwrap();
    let bad = common::zip::with_part(&different, &copy, &xml.replace("A1:E13", "A1:E10"));
    assert!(verify::table(&source, &bad, &request(ask), &Open::new("表.xlsx")).is_err());
    // 两张一起改：第一张另写，第二张就地
    let (both, _) = written(
        &source,
        json!({"edit_pivots": [
        {"pivot": "按地区", "values": [{"field": "数量"}]},
        {"pivot": "按产品", "values": [{"field": "数量", "function": "max"}]}]}),
    );
    assert_eq!(
        names(&both)
            .iter()
            .filter(|n| n.contains("pivotCacheDefinition") && !n.contains("_rels"))
            .count(),
        2
    );
}

#[test]
fn edits_that_cannot_be_kept_right_are_refused() {
    let source = samples::pivot_xlsx();
    let cases = [
        (json!({"rows": ["没有"]}), "数据源里没有字段「没有」"),
        (json!({"rows": [], "values": []}), "至少留一样"),
        (json!({"filters": [{"field": "地区"}]}), "现在还在 rows 里"),
        (json!({"rows": ["地区"], "columns": ["地区"]}), "只能放一处"),
        (json!({"grand_totals": "左边"}), "只认 both"),
        (json!({"sort": [{"field": "产品"}]}), "要在行或列上"),
        (
            json!({"values": [{"field": "金额", "name": "金额"}]}),
            "和字段「金额」同名",
        ),
        (json!({}), "没说改什么"),
    ];
    for (ask, want) in cases {
        let why = refused(&source, edit("数据透视表1", ask));
        assert!(why.contains(want), "{want}: {why}");
    }
    let olap = swapped(
        &source,
        CACHE,
        "<cacheSource type=\"worksheet\">",
        "<cacheSource type=\"external\" connectionId=\"1\">",
    );
    assert!(refused(&olap, edit("数据透视表1", json!({"rows": ["产品"]}))).contains("来自外部"));
    let items = swapped(
        &source,
        CACHE,
        "</cacheFields>",
        "</cacheFields><calculatedItems count=\"1\"/>",
    );
    assert!(refused(&items, edit("数据透视表1", json!({"rows": ["产品"]}))).contains("有计算项"));
    let twice = json!({"edit_pivots": [{"pivot": "数据透视表1", "to": "甲"}, {"pivot": "数据透视表1", "to": "乙"}]});
    assert!(refused(&source, twice).contains("出现了两次"));
}

#[test]
fn new_pivots_take_totals_sorting_and_percentages() {
    let (out, result) = written(
        &samples::ledger_xlsx(),
        json!({"add_pivots": [{"source": "流水!A1:E13", "name": "占比表", "rows": ["地区"], "columns": ["产品"],
            "values": [{"field": "金额", "percent_of": "row"}], "grand_totals": "right",
            "sort": [{"field": "地区", "by": "金额", "descending": true}, {"field": "产品"}]}]}),
    );
    let p = info(&out, "占比表");
    assert_eq!(p.grand_totals, Some("right"));
    assert_eq!(p.sort.len(), 2);
    assert_eq!(p.value_fields[0].percent_of.as_deref(), Some("row"));
    let (pt, _) = parts_of(&out, "占比表");
    assert!(
        pt.contains("showDataAs=\"percentOfRow\"") && pt.contains("numFmtId=\"10\""),
        "{pt}"
    );
    assert!(
        result.preview[0]
            .contains("总计只有右边的总计列；排序 地区 按 求和项:金额 从大到小、产品 从小到大"),
        "{:?}",
        result.preview
    );
    let open = Open::new("表.xlsx");
    // 请求里没有的总计开关、排序、占比，核对不认
    let asked = json!({"add_pivots": [{"source": "流水!A1:E13", "name": "占比表", "rows": ["地区"], "columns": ["产品"], "values": [{"field": "金额"}]}]});
    assert!(verify::table(&samples::ledger_xlsx(), &out, &request(asked), &open).is_err());
}

/// Excel 存的透视表扩展里还有一个本地名一样的 `x14:pivotTableDefinition`（缓存也是）：名字、打开时刷新只看根元素。
/// 真实文件里找出的：原来名字丢了，概况不列、改和删说没有、增删行列也不当它在。
#[test]
fn pivots_saved_by_excel_keep_their_name() {
    let ext = |tag: &str| {
        format!(
            "<extLst><ext uri=\"{{X}}\" xmlns:x14=\"http://schemas.microsoft.com/office/spreadsheetml/2009/9/main\"><x14:{tag} hideValuesRow=\"1\"/></ext></extLst></{tag}>"
        )
    };
    let source = samples::pivot_xlsx();
    let source = swapped(
        &source,
        PT,
        "</pivotTableDefinition>",
        &ext("pivotTableDefinition"),
    );
    let refresh = part(&source, CACHE)
        .unwrap()
        .contains("refreshOnLoad=\"1\"");
    let source = swapped(
        &source,
        CACHE,
        "</pivotCacheDefinition>",
        &ext("pivotCacheDefinition"),
    );
    let p = info(&source, "数据透视表1");
    assert_eq!(p.refresh_on_open, refresh);
    let (out, _) = written(
        &source,
        json!({"edit_pivots": [{"pivot": "数据透视表1", "rows": ["产品"]}]}),
    );
    let p = info(&out, "数据透视表1");
    assert_eq!(p.rows, ["产品"]);
    assert!(p.refresh_on_open);
    // 上面加一行：跟着挪
    let edit = engine_excel::edit::Edit {
        add_rows: vec![engine_excel::edit::AddRows {
            sheet: "透视".into(),
            after: 1,
            rows: vec![vec!["x".into()]],
        }],
        ..Default::default()
    };
    let moved = engine_excel::edit::edit(&source, &Open::new("表.xlsx"), &edit).unwrap();
    assert!(moved.rejected.is_empty(), "{:?}", moved.rejected);
    assert_eq!(
        info(&moved.bytes.unwrap(), "数据透视表1").area.to_string(),
        "A4:B7"
    );
}

#[test]
fn filter_neighbor() {
    let original = made();
    let sheet = "xl/worksheets/sheet5.xml";
    let original = swapped(
        &original,
        "xl/pivotTables/pivotTable3.xml",
        r#"ref="A3""#,
        r#"ref="A3:F8""#,
    );
    let xml = part(&original, sheet).unwrap();
    let source = common::zip::with_part(
        &original,
        sheet,
        &xml.replace(
            "</sheetData>",
            r#"<row r="1"><c r="F1"><f>3+4</f><v>7</v></c></row></sheetData>"#,
        ),
    );
    let ask = edit(
        "台账",
        json!({"values":[{"field":"金额"},{"field":"金额","function":"count","name":"笔数"}]}),
    );
    let (out, _) = written(&source, ask.clone());
    assert!(part(&out, sheet).unwrap().contains("3+4"));
    let bad = swapped(&out, sheet, "3+4", "3+5");
    assert!(verify::table(&source, &bad, &request(ask), &Open::new("表.xlsx")).is_err());
}

#[test]
fn third_measure() {
    let original = made();
    let sheet = "xl/worksheets/sheet5.xml";
    let original = swapped(
        &original,
        "xl/pivotTables/pivotTable3.xml",
        r#"ref="A3""#,
        r#"ref="A3:F8""#,
    );
    let xml = part(&original, sheet).unwrap();
    let source = common::zip::with_part(
        &original,
        sheet,
        &xml.replace(
            "</sheetData>",
            r#"<row r="30"><c r="Z30"><v>7</v></c></row></sheetData>"#,
        ),
    );
    let ask = edit(
        "台账",
        json!({"values":[{"field":"金额"},{"field":"金额","function":"count","name":"笔数"},{"field":"数量"}]}),
    );
    let why = refused(&source, ask.clone());
    assert!(why.contains("Z30"), "{why}");
    let (clean, _) = written(&original, ask.clone());
    let xml = part(&clean, sheet).unwrap();
    let bad = common::zip::with_part(
        &clean,
        sheet,
        &xml.replace(
            "</sheetData>",
            r#"<row r="30"><c r="Z30"><v>7</v></c></row></sheetData>"#,
        ),
    );
    assert!(verify::table(&source, &bad, &request(ask), &Open::new("表.xlsx")).is_err());
}

#[test]
fn partial_filters() {
    let path = "xl/pivotTables/pivotTable3.xml";
    let src = swapped(&made(), path, r#"ref="A3""#, r#"ref="A4""#);
    let src = swapped(
        &src,
        path,
        r#"rowPageCount="1" colPageCount="1""#,
        r#"rowPageCount="2" colPageCount="2""#,
    );
    let src = swapped(
        &src,
        path,
        "</pageFields>",
        r#"<pageField fld="1"/><pageField fld="2"/></pageFields>"#,
    );
    let src = swapped(
        &src,
        path,
        r#"<pageFields count="1""#,
        r#"<pageFields count="3""#,
    );
    let sheet = "xl/worksheets/sheet5.xml";
    let src = swapped(
        &src,
        sheet,
        "</sheetData>",
        r#"<row r="2"><c r="D2"><f>3+4</f><v>7</v></c></row></sheetData>"#,
    );
    let ask = json!({"delete_pivots":[{"pivot":"台账"}]});
    let (out, _) = written(&src, ask.clone());
    assert!(part(&out, sheet).unwrap().contains("3+4"));
    let bad = swapped(&out, sheet, "3+4", "3+5");
    assert!(verify::table(&src, &bad, &request(ask), &Open::new("表.xlsx")).is_err());
}

#[test]
fn oversized_filters() {
    let src = swapped(
        &made(),
        "xl/pivotTables/pivotTable3.xml",
        r#"rowPageCount="1" colPageCount="1""#,
        r#"rowPageCount="2" colPageCount="5000""#,
    );
    refused(&src, json!({"delete_pivots":[{"pivot":"台账"}]}));
}
