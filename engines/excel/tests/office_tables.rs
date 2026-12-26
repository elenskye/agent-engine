//! 表格对象和透视表的真 Excel 验收（`docs/decisions.md`「表格对象和透视表」）。要装着 Excel，标 `#[ignore]`，串行跑，跑之前问站主：
//! `cargo test -p engine-excel --features samples --test office_tables -- --ignored --test-threads=1`
//!
//! 只交 `excel_create` 新建的表（和 Excel 存过的 `samples/fixed/`）：代码拼的样本 Excel 要修复，修复框会弹在
//! 用户的屏幕上。跑的时候看着屏幕：每一步 Excel 打开都不该弹修复框；弹了就是这一步的写法 Excel 不认，
//! 记进 `docs/design.md` §8.6。中间文件放 `samples/out/office-tables/`。

#![cfg(all(target_os = "macos", feature = "samples"))]

use engine_core::Cancel;
use engine_core::call::{AttachmentContent, LocalHost, Output, ToolError};
use serde_json::{Value, json};

const DIR: &str = "samples/out/office-tables";

fn call(name: &str, args: Value) -> Result<Output, ToolError> {
    std::fs::create_dir_all(DIR).unwrap();
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    engine_excel::tools::call(name, &args, &host.ctx(&cancel))
}

fn excel() -> bool {
    let ok = engine_core::office::installed(engine_core::office::App::Excel);
    if !ok {
        eprintln!("没装 Excel，跳过");
    }
    ok
}

/// 调一个改文件的工具，整批要通过；交回的 .xlsx 存成 `DIR/<to>`，交回路径和结果。
fn step(name: &str, args: Value, to: &str) -> (String, Output) {
    let out = call(name, args.clone()).unwrap_or_else(|e| panic!("{name} {args}: {e:?}"));
    assert_eq!(
        out.data["rejected"].as_array().map_or(0, Vec::len),
        0,
        "{name}: {}",
        out.text
    );
    let bytes = out
        .attachments
        .iter()
        .find(|a| a.filename.ends_with(".xlsx"))
        .and_then(|a| match &a.content {
            AttachmentContent::Bytes(b) => Some(b.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{name} 没交文件：{}", out.text));
    let path = format!("{DIR}/{to}");
    std::fs::write(&path, bytes).unwrap();
    (path, out)
}

/// 借 Excel 打开、重算一遍：打得开（没弹修复框、没报错），交回结果的字。
fn opens(file: &str) -> String {
    let out = call("excel_calc", json!({ "file": file }))
        .unwrap_or_else(|e| panic!("Excel 打不开 {file}：{e:?}"));
    out.text
}

/// 流水账：日期、地区、产品、数量、金额 6 行（地区合计 华东 300、华北 450、华南 600，共 1350）；
/// 订单：单号、客户、金额；备用：空地方和一小块数据。
fn ledger() -> String {
    let (path, _) = step(
        "excel_create",
        json!({
            "name": "账",
            "sheets": [
                { "name": "流水", "rows": [
                    ["日期", "地区", "产品", "数量", "金额"],
                    ["2025-11-03", "华东", "苹果", "2", "100"],
                    ["2025-12-10", "华北", "梨", "3", "150"],
                    ["2026-01-05", "华东", "梨", "4", "200"],
                    ["2026-02-14", "华南", "苹果", "5", "250"],
                    ["2026-03-20", "华北", "苹果", "6", "300"],
                    ["2026-04-28", "华南", "梨", "7", "350"]
                ] },
                { "name": "订单", "rows": [
                    ["单号", "客户", "金额"],
                    ["D1", "甲", "30"],
                    ["D2", "乙", "45"],
                    ["D3", "甲", "25"]
                ] },
                { "name": "备用", "rows": [["甲", "乙"], ["1", "2"]] },
                { "name": "引用", "rows": [["流水合计", "=SUM(流水!E2:E7)"], ["订单合计", "=SUM(订单!C2:C4)"]] }
            ]
        }),
        "ledger.xlsx",
    );
    path
}

/// 读回里有一行（去掉空格子后）正好是 `want`。
fn has_row(back: &Value, want: &[&str]) -> bool {
    back["rows"].as_array().is_some_and(|rows| {
        rows.iter().any(|r| {
            let cells: Vec<&str> = r
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|s| !s.is_empty())
                .collect();
            cells == want
        })
    })
}

fn pivot<'a>(out: &'a Output, name: &str) -> &'a Value {
    out.data["recalc"]["pivots"]
        .as_array()
        .and_then(|l| l.iter().find(|p| p["name"] == name))
        .unwrap_or_else(|| panic!("没读回透视表「{name}」：{}", out.text))
}

#[test]
#[ignore = "要本机装着 Excel"]
fn table_objects_open_clean_and_keep_values() {
    if !excel() {
        return;
    }
    let file = ledger();
    assert!(opens(&file).contains("1350"));
    // 建：有表头带汇总行、没表头、换样式
    let (file, _) = step(
        "excel_table",
        json!({
            "file": file,
            "ops": [
                { "action": "add_table", "sheet": "流水", "range": "A1:E7", "name": "流水表", "totals_row": true },
                {
                    "action": "add_table",
                    "sheet": "订单",
                    "range": "A1:C4",
                    "name": "订单表",
                    "style": "TableStyleLight9"
                },
                { "action": "add_table", "sheet": "备用", "range": "A1:B2", "header": false }
            ]
        }),
        "t1.xlsx",
    );
    let text = opens(&file);
    assert!(text.contains("1350") && text.contains("100"), "{text}");
    // 改：改名、换样式、关汇总行、改范围
    let (file, _) = step(
        "excel_table",
        json!({
            "file": file,
            "ops": [
                {
                    "action": "edit_table",
                    "id": "流水表",
                    "name": "流水明细",
                    "style": "TableStyleMedium9",
                    "totals_row": false
                },
                {
                    "action": "edit_table",
                    "id": "订单表",
                    "range": "A1:C4",
                    "totals": [{ "column": "金额", "function": "sum" }]
                }
            ]
        }),
        "t2.xlsx",
    );
    assert!(opens(&file).contains("1350"));
    // excel_edit：表格中间加列、删没人用的列、改列名
    let (file, _) = step(
        "excel_edit",
        json!({ "file": file, "ops": [{ "action": "add_cols", "sheet": "流水", "after_col": "C", "data": [["备注", "a", "b"]] }] }),
        "t3.xlsx",
    );
    assert!(opens(&file).contains("1350"));
    let (file, _) = step(
        "excel_edit",
        json!({
            "file": file,
            "ops": [
                { "action": "set_cell", "sheet": "订单", "cell": "B1", "value": "客户名" },
                { "action": "delete_cols", "sheet": "流水", "columns": ["D"] }
            ]
        }),
        "t4.xlsx",
    );
    assert!(opens(&file).contains("1350"));
    // 删：结构化引用变普通引用，值不变
    let (file, _) = step(
        "excel_table",
        json!({ "file": file, "ops": [{ "action": "delete_table", "id": "流水明细" }, { "action": "delete_table", "id": "订单表" }] }),
        "t5.xlsx",
    );
    let text = opens(&file);
    assert!(text.contains("1350") && text.contains("100"), "{text}");
}

#[test]
#[ignore = "要本机装着 Excel"]
fn pivots_from_three_sources_refresh() {
    if !excel() {
        return;
    }
    let file = ledger();
    let (file, _) = step(
        "excel_sheet",
        json!({ "file": file, "names": [{ "name": "流水区", "refers_to": "=流水!$A$1:$E$7" }] }),
        "p0.xlsx",
    );
    let (file, _) = step(
        "excel_table",
        json!({ "file": file, "ops": [{ "action": "add_table", "sheet": "订单", "range": "A1:C4", "name": "订单表" }] }),
        "p1.xlsx",
    );
    // 表加范围放新表；表格对象放新表；名称放已有的表（备用 H3），两个值字段带格式、筛选、日期分组
    let (file, out) = step(
        "excel_table",
        json!({ "file": file, "recalc": true, "add_pivots": [
            { "source": "流水!A1:E7", "name": "按地区", "rows": ["地区"], "values": [{ "field": "金额" }] },
            { "source": "订单表", "name": "按客户", "rows": ["客户"], "values": [{ "field": "金额", "name": "订单金额" }] },
            { "source": "流水区", "name": "月度", "sheet": "备用", "cell": "H3",
              "rows": ["日期"], "columns": ["地区"],
              "values": [
                { "field": "金额", "name": "金额合计", "number_format": "#,##0.00" },
                { "field": "数量", "function": "count" }
              ],
              "filters": [{ "field": "产品", "value": "苹果" }],
              "group": [{ "field": "日期", "by": ["years", "months"] }] },
            { "source": "流水!A1:E7", "name": "按季度", "rows": ["日期"], "values": [{ "field": "金额" }],
              "group": [{ "field": "日期", "by": ["years", "quarters"] }] }
        ] }),
        "p2.xlsx",
    );
    for name in ["按地区", "按客户", "月度", "按季度"] {
        assert_eq!(pivot(&out, name)["refreshed"], true, "{name}：{}", out.text);
    }
    // 测试自己从数据源算的合计
    let p = pivot(&out, "按地区");
    for want in [
        ["华东", "300"],
        ["华北", "450"],
        ["华南", "600"],
        ["总计", "1350"],
    ] {
        assert!(has_row(p, &want), "{want:?}：{p}");
    }
    let p = pivot(&out, "按客户");
    assert!(
        has_row(p, &["甲", "55"]) && has_row(p, &["总计", "100"]),
        "{p}"
    );
    // 只看苹果：100 + 250 + 300 = 650（读回是值，不套数字格式）
    let p = pivot(&out, "月度");
    let total = p["rows"]
        .as_array()
        .and_then(|rows| rows.iter().find(|r| r[0] == "总计"))
        .unwrap_or_else(|| panic!("筛选：{p}"));
    assert!(total.to_string().contains("\"650\""), "筛选：{p}");
    let p = pivot(&out, "按季度");
    assert!(has_row(p, &["总计", "1350"]), "{p}");
    // 交回的文件 Excel 打得开
    opens(&file);
}

#[test]
#[ignore = "要本机装着 Excel"]
fn pivots_follow_edits_and_go_away_cleanly() {
    if !excel() {
        return;
    }
    let file = ledger();
    let (file, _) = step(
        "excel_table",
        json!({ "file": file, "add_pivots": [
            { "source": "流水!A1:E7", "name": "按地区", "sheet": "备用", "cell": "D3", "rows": ["地区"], "values": [{ "field": "金额" }] }
        ] }),
        "f1.xlsx",
    );
    // 数据源末尾加行：数据源扩进去，刷新出新的合计
    let (file, out) = step(
        "excel_edit",
        json!({ "file": file, "recalc": true, "ops": [{ "action": "add_rows", "sheet": "流水", "after_row": 7, "data": [["2026-05-02", "华东", "梨", "1", "100"]] }] }),
        "f2.xlsx",
    );
    assert!(
        out.text.contains("透视表「按地区」的数据源扩进了第 8 行"),
        "{}",
        out.text
    );
    let p = pivot(&out, "按地区");
    assert!(
        has_row(p, &["华东", "400"]) && has_row(p, &["总计", "1450"]),
        "{p}"
    );
    // 透视表上面加行：位置跟着挪，打开不报重叠
    let (file, out) = step(
        "excel_edit",
        json!({ "file": file, "ops": [{ "action": "add_rows", "sheet": "备用", "after_row": 2, "data": [["说明"]] }] }),
        "f3.xlsx",
    );
    assert!(out.text.contains("透视表「按地区」"), "{}", out.text);
    opens(&file);
    // 左边加列
    let (file, _) = step(
        "excel_edit",
        json!({ "file": file, "ops": [{ "action": "add_cols", "sheet": "备用", "after_col": "", "data": [["左"]] }] }),
        "f4.xlsx",
    );
    opens(&file);
    // 删数据源里没用着的列（数量）
    let (file, out) = step(
        "excel_edit",
        json!({ "file": file, "recalc": true, "ops": [{ "action": "delete_cols", "sheet": "流水", "columns": ["D"] }] }),
        "f5.xlsx",
    );
    assert!(
        has_row(pivot(&out, "按地区"), &["总计", "1450"]),
        "{}",
        out.text
    );
    // 数据源中间加列（旧缓存的字段还是旧的）、整块往下挪：设刷新，合计照旧
    let (file, out) = step(
        "excel_edit",
        json!({ "file": file, "recalc": true, "ops": [{ "action": "add_cols", "sheet": "流水", "after_col": "B", "data": [["备注", "a", "b", "c", "d", "e", "f", "g"]] }] }),
        "f5b.xlsx",
    );
    assert!(
        has_row(pivot(&out, "按地区"), &["总计", "1450"]),
        "{}",
        out.text
    );
    let (file, out) = step(
        "excel_edit",
        json!({ "file": file, "recalc": true, "ops": [{ "action": "add_rows", "sheet": "流水", "after_row": 0, "data": [["流水账"]] }] }),
        "f5c.xlsx",
    );
    assert!(
        has_row(pivot(&out, "按地区"), &["总计", "1450"]),
        "{}",
        out.text
    );
    // 删透视表：打开不修复
    let (file, _) = step(
        "excel_table",
        json!({ "file": file, "ops": [{ "action": "delete_pivot", "id": "按地区" }] }),
        "f6.xlsx",
    );
    opens(&file);
}

#[test]
#[ignore = "要本机装着 Excel"]
fn a_table_and_a_pivot_on_it_in_one_batch() {
    if !excel() {
        return;
    }
    let (file, _) = step(
        "excel_create",
        json!({ "name": "小表", "sheets": [{ "name": "数据", "rows": [["类", "数"], ["甲", "1"], ["乙", "2"], ["甲", "3"]] }] }),
        "k0.xlsx",
    );
    let (file, out) = step(
        "excel_table",
        json!({ "file": file, "recalc": true, "add_pivots": [
                { "source": "数表", "rows": ["类"], "values": [{ "field": "数" }] },
                { "source": "数表", "name": "两值", "rows": ["类"],
                  "values": [{ "field": "数" }, { "field": "数", "function": "count" }] }
            ], "ops": [{ "action": "add_table", "sheet": "数据", "range": "A1:B4", "name": "数表" }] }),
        "k1.xlsx",
    );
    let p = &out.data["recalc"]["pivots"][0];
    assert!(
        has_row(p, &["甲", "4"]) && has_row(p, &["总计", "6"]),
        "{p}"
    );
    // 两个值、没有列字段：值名排在表头那行
    let p = pivot(&out, "两值");
    assert!(
        has_row(p, &["甲", "4", "2"]) && has_row(p, &["总计", "6", "3"]),
        "{p}"
    );
    opens(&file);
}

/// 已有透视表能改：Excel 刷新过、存过结果以后再改字段、算法、占比、排序、总计、筛选、数据源，打开不弹修复框，
/// 刷新出来的数对（流水：苹果 650、梨 700，合计 1350）。
#[test]
#[ignore = "要本机装着 Excel"]
fn pivots_change_in_place_and_refresh() {
    if !excel() {
        return;
    }
    let file = ledger();
    let (file, _) = step(
        "excel_table",
        json!({ "file": file, "add_pivots": [{
            "source": "流水!A1:E7", "sheet": "备用", "cell": "E5", "name": "按地区",
            "rows": ["地区"], "values": [{ "field": "金额", "name": "合计金额" }]
        }] }),
        "pivot-edit-0.xlsx",
    );
    let change = |file: &str, to: &str, pivot: Value| {
        step(
            "excel_table",
            json!({ "file": file, "recalc": true, "ops": [
                { "action": "edit_pivot", "id": "按地区", "pivot": pivot }] }),
            to,
        )
    };
    // 换行字段、从大到小
    let (file, out) = change(
        &file,
        "pivot-edit-1.xlsx",
        json!({ "rows": ["产品"], "sort": [{ "field": "产品", "by": "合计金额", "descending": true }] }),
    );
    let p = pivot(&out, "按地区");
    assert!(has_row(p, &["梨", "700"]), "{}", out.text);
    assert!(has_row(p, &["苹果", "650"]), "{}", out.text);
    assert!(has_row(p, &["总计", "1350"]), "{}", out.text);
    let at = |name: &str| {
        p["rows"].as_array().unwrap().iter().position(|r| {
            r.as_array()
                .unwrap()
                .iter()
                .any(|c| c.as_str() == Some(name))
        })
    };
    assert!(at("梨") < at("苹果"), "从大到小：{}", out.text);
    // 两个值字段、占总计百分比、加列字段、关总计
    let (file, out) = change(
        &file,
        "pivot-edit-2.xlsx",
        json!({ "rows": ["地区"], "sort": [], "values": [
            { "field": "金额", "name": "合计金额" },
            { "field": "金额", "name": "占比", "percent_of": "total" }], "grand_totals": "bottom" }),
    );
    let p = pivot(&out, "按地区");
    assert!(p["refreshed"] == true, "{}", out.text);
    assert!(
        p["rows"].to_string().contains("22.22"),
        "华东 300 / 1350：{}",
        out.text
    );
    assert!(
        p["rows"].to_string().contains("总计"),
        "只留最下面的总计行：{}",
        out.text
    );
    // 筛选、数据源少两行、改名
    let (file, out) = step(
        "excel_table",
        json!({ "file": file, "recalc": true, "ops": [{ "action": "edit_pivot", "id": "按地区",
            "name": "按地区改", "pivot": { "source": "流水!A1:E5", "filters": [{ "field": "产品", "value": "梨" }],
                "values": [{ "field": "金额", "name": "合计金额" }], "grand_totals": "both" } }] }),
        "pivot-edit-3.xlsx",
    );
    let p = pivot(&out, "按地区改");
    assert!(has_row(p, &["总计", "350"]), "梨 150 + 200：{}", out.text);
    opens(&file);
}
