//! 透视表（1.2.0 第 4 期 C 块，0015）：`excel_table` 新建（三种数据源、行列值筛选、日期分组、显示名和格式、
//! 新表和已有表）、删（清格子、去部件、没人用的缓存），各条拒绝，独立核对能发现写错的。
#![cfg(feature = "samples")]

use engine_excel::edit::EditResult;
use engine_excel::table::{TableRequest, table};
use engine_excel::{Book, Open, samples, verify};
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

fn refused(bytes: &[u8], v: Value) -> String {
    let out = run(bytes, v);
    assert!(out.bytes.is_none());
    out.rejected.join("\n")
}

fn book(bytes: &[u8]) -> Book {
    Book::open(bytes, &Open::new("表.xlsx")).unwrap()
}

fn part(bytes: &[u8], name: &str) -> Option<String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut out = String::new();
    zip.by_name(name).ok()?.read_to_string(&mut out).unwrap();
    Some(out)
}

fn names(bytes: &[u8]) -> Vec<String> {
    let zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    zip.file_names()
        .filter_map(|n| n.ok().map(|n| n.into_owned()))
        .collect()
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
            assert!(t.contains(from), "{name} 里没有 {from}：{t}");
            text = t.replacen(from, to, 1).into_bytes();
        }
        w.start_file(file, zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut w, &text).unwrap();
    }
    w.finish().unwrap().into_inner()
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
