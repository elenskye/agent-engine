//! 工具层补的参数写法：改的工具顶层的 `sheet`（各项没写的用它）、`excel_find` 的 `sheet`、
//! `excel_format` 行列范围的 `3-5`、`B-D`，出错建议照这个工具自己的清单。
//! 样本写进临时目录，不和 `tests/tools.rs` 抢 `samples/out/`。
#![cfg(feature = "samples")]

mod common;
use common::zip::part_text as part;
use std::path::PathBuf;

use engine_core::Cancel;
use engine_core::call::{AttachmentContent, LocalHost, Output, ToolError};
use engine_excel::{Open, samples};
use serde_json::{Value, json};

/// 这个测试自己的临时目录（`engine-` 开头，`engine-clean` 过一天清）。
fn dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("engine-excel-tool-args-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn file(name: &str, bytes: &[u8]) -> String {
    let p = dir().join(name);
    std::fs::write(&p, bytes).unwrap();
    p.to_string_lossy().into_owned()
}

fn call(name: &str, args: Value) -> Result<Output, ToolError> {
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    engine_excel::tools::toolkit_for(engine_excel::tools::Settings {
        office: engine_excel::Office::Fake,
        ..Default::default()
    })
    .call(name, &args, &host.ctx(&cancel))
}

/// 成功、交了新文件：新文件的字节。
fn written(name: &str, args: Value) -> Vec<u8> {
    let out = call(name, args).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(out.data["rejected"], json!([]), "{}", out.text);
    match out.attachments.into_iter().next().map(|a| a.content) {
        Some(AttachmentContent::Bytes(b)) => b,
        other => panic!("没有新文件：{other:?}"),
    }
}

#[test]
fn edit_items_without_sheet_take_the_top_level_one() {
    let budget = file("budget.xlsx", &samples::budget_xlsx());
    // 两张表：不写 sheet 会被拒（要写表名）
    let out = call(
        "excel_edit",
        json!({ "file": budget, "ops": [{ "action": "set_cell", "cell": "B3", "value": "3200" }] }),
    )
    .unwrap();
    assert_ne!(out.data["rejected"], json!([]), "{}", out.text);

    // 顶层写了：每一项没写的用它，项里写了的照项里的
    let new = written(
        "excel_edit",
        json!({
            "file": budget,
            "sheet": "预算 表",
            "ops": [
                { "action": "set_cell", "cell": "B3", "value": "3200" },
                { "action": "set_cell", "sheet": "引用", "cell": "C1", "value": "8" }
            ]
        }),
    );
    let one = part(&new, "xl/worksheets/sheet1.xml");
    let two = part(&new, "xl/worksheets/sheet2.xml");
    assert!(one.contains("<c r=\"B3\"><v>3200</v></c>"), "{one}");
    assert!(two.contains("<c r=\"C1\"><v>8</v></c>"), "{two}");
}

#[test]
fn replace_is_every_sheet_only_when_neither_level_names_one() {
    let budget = file("budget-replace.xlsx", &samples::budget_xlsx());
    let replace =
        json!([{ "action": "replace", "find": "*2", "with": "*3", "within": "formulas" }]);
    // 都没写：两张表都换
    let all = written("excel_edit", json!({ "file": budget, "ops": replace }));
    assert!(part(&all, "xl/worksheets/sheet1.xml").contains("B3*3"));
    assert!(part(&all, "xl/worksheets/sheet2.xml").contains("B6*3"));
    // 顶层写了：只换那张
    let only = written(
        "excel_edit",
        json!({ "file": budget, "sheet": "引用", "ops": replace }),
    );
    let one = part(&only, "xl/worksheets/sheet1.xml");
    assert!(one.contains("B3*2") && !one.contains("B3*3"), "{one}");
    assert!(part(&only, "xl/worksheets/sheet2.xml").contains("B6*3"));
    // 项里写了的盖过顶层的
    let item = written(
        "excel_edit",
        json!({ "file": budget, "sheet": "引用", "ops": [{ "action": "replace", "sheet": "预算 表", "find": "*2", "with": "*3", "within": "formulas" }] }),
    );
    assert!(part(&item, "xl/worksheets/sheet1.xml").contains("B3*3"));
    assert!(part(&item, "xl/worksheets/sheet2.xml").contains("B6*2"));
}

#[test]
fn format_takes_the_top_level_sheet_and_dashed_spans() {
    let budget = file("budget-format.xlsx", &samples::budget_xlsx());
    let new = written(
        "excel_format",
        json!({
            "file": budget,
            "sheet": "预算 表",
            "ops": [
                { "action": "set_column_width", "range": "C–D", "width": 17 },
                { "action": "set_row_height", "range": "2-3", "height": 21 }
            ]
        }),
    );
    let layout = engine_excel::format::layout(&new, &Open::new("t.xlsx"), "预算 表").unwrap();
    assert!(
        layout.heights.contains(&(2, 21.0)) && layout.heights.contains(&(3, 21.0)),
        "{layout:?}"
    );
    assert!(
        layout
            .widths
            .iter()
            .any(|&(a, b, w)| a <= 3 && b >= 4 && w == 17.0),
        "{layout:?}"
    );
    // 一头是字母、一头是数字的还是拒绝，原因照旧
    let out = call(
        "excel_format",
        json!({ "file": budget, "sheet": "预算 表", "ops": [{ "action": "set_row_height", "range": "B-3", "height": 21 }] }),
    )
    .unwrap();
    assert!(out.text.contains("不是行号的写法"), "{}", out.text);
}

#[test]
fn chart_image_and_table_items_take_the_top_level_sheet() {
    let charts = file("charts.xlsx", &samples::charts_xlsx());
    let out = call(
        "excel_chart",
        json!({ "file": charts, "sheet": "汇总", "check_only": true, "edits": [{ "action": "edit", "id": 1, "chart": { "title": "新标题" } }] }),
    )
    .unwrap();
    assert_eq!(out.data["rejected"], json!([]), "{}", out.text);
    assert!(out.text.contains("汇总"), "{}", out.text);

    let gallery = file("gallery.xlsx", &samples::gallery_xlsx());
    let out = call(
        "excel_image",
        json!({ "file": gallery, "sheet": "月度", "check_only": true, "ops": [{ "action": "delete", "image": 2 }] }),
    )
    .unwrap();
    assert_eq!(out.data["rejected"], json!([]), "{}", out.text);

    // excel_table：add_tables 跟着顶层的；add_pivots 的 sheet 是放到哪，不跟着
    let ledger = file("ledger.xlsx", &samples::ledger_xlsx());
    let out = call(
        "excel_table",
        json!({
            "file": ledger,
            "sheet": "汇总",
            "add_pivots": [{ "source": "流水!A1:E13", "rows": ["地区"], "values": [{ "field": "数量" }] }],
            "check_only": true,
            "ops": [{ "action": "add_table", "range": "A1:B3", "header": false }]
        }),
    )
    .unwrap();
    assert_eq!(out.data["rejected"], json!([]), "{}", out.text);
    assert!(out.text.contains("「汇总」"), "{}", out.text);
}

#[test]
fn find_sheet_is_one_sheet_of_sheets() {
    let budget = file("budget-find.xlsx", &samples::budget_xlsx());
    let one = call(
        "excel_find",
        json!({ "file": budget, "query": "房租", "sheet": "引用" }),
    )
    .unwrap();
    assert_eq!(one.data["total"], json!(0), "{}", one.text);
    let one = call(
        "excel_find",
        json!({ "file": budget, "query": "房租", "sheet": "预算 表" }),
    )
    .unwrap();
    assert_eq!(one.data["total"], json!(1), "{}", one.text);
    let both = call(
        "excel_find",
        json!({ "file": budget, "query": "房租", "sheet": "预算 表", "sheets": ["引用"] }),
    )
    .unwrap_err();
    assert_eq!(both.kind, "bad_args");
    assert!(both.message.contains("sheet 和 sheets"), "{both:?}");
    // 表名写错：建议照 excel_find 自己的清单，说得出 sheets
    let none = call(
        "excel_find",
        json!({ "file": budget, "query": "房租", "sheet": "没有" }),
    )
    .unwrap_err();
    assert_eq!(none.kind, "no_sheet");
    assert!(none.hint.contains("sheets"), "{none:?}");
}

#[test]
fn hints_come_from_the_tool_that_was_called() {
    let csv = file("tab.tsv", b"a\tb\n1\t2\n");
    let e = call(
        "excel_format",
        json!({ "file": csv, "ops": [{ "action": "format_cells", "range": "A1", "bold": true }] }),
    )
    .unwrap_err();
    assert_eq!(e.kind, "csv_no_format");
    let xls = file("report.xls", &samples::web_table_xls());
    let e = call(
        "excel_chart",
        json!({ "file": xls, "edits": [{ "action": "delete", "id": 1 }] }),
    )
    .unwrap_err();
    assert_eq!(e.kind, "web_page", "{e:?}");
    // excel_chart 自己清单里的建议，不是排在前面的 excel_outline 的（那条叫模型去用 web_extract）
    assert!(!e.hint.contains("web_extract"), "{e:?}");
    let e = call("excel_outline", json!({ "file": xls })).unwrap_err();
    assert!(e.hint.contains("web_extract"), "{e:?}");
}

#[test]
fn flattened_fields_are_checked_before_conversion() {
    let cases = [
        (
            "excel_edit",
            json!({"ops":[{"action":"set_link","cell":"A1"}]}),
            "set_link",
            "url",
        ),
        (
            "excel_edit",
            json!({"ops":[{"action":"set_cell","cell":"A1","value":"x","author":"a"}]}),
            "set_cell",
            "author",
        ),
        (
            "excel_format",
            json!({"ops":[{"action":"freeze"}]}),
            "freeze",
            "range",
        ),
        (
            "excel_format",
            json!({"validation":[{"range":"A1","type":"list","list":["a"],"source":"=A2"}]}),
            "validation",
            "source",
        ),
        (
            "excel_table",
            json!({"add_pivots":[{"source":"A1:B5","rows":["a"],"sheet":"表"}]}),
            "add_pivot",
            "cell",
        ),
        (
            "excel_image",
            json!({"ops":[{"action":"delete","image":1,"path":"x.png"}]}),
            "delete",
            "path",
        ),
        (
            "excel_chart",
            json!({"edits":[{"action":"set_data","id":1,"chart":{"data":"A1:B2","title":"x"}}]}),
            "set_data",
            "title",
        ),
    ];
    for (tool, mut args, action, field) in cases {
        args["file"] = json!("不必打开.xlsx");
        let err = call(tool, args).unwrap_err();
        assert_eq!(err.kind, "bad_args");
        assert!(
            err.message.contains("[0]")
                && err.message.contains(action)
                && err.message.contains(field),
            "{err:?}"
        );
    }
    let err = call(
        "excel_edit",
        json!({"file":"x.xlsx","changes":[{"cell":"A1","value":"x"}]}),
    )
    .unwrap_err();
    assert_eq!(err.kind, "bad_args");
    assert!(err.hint.contains("ops"), "{err:?}");
    let err = call(
        "excel_edit",
        json!({"file":"x.xlsx","ops":vec![json!({"action":"replace","find":"a","with":"b"});101]}),
    )
    .unwrap_err();
    assert_eq!(err.kind, "bad_args");
    assert!(err.message.contains("ops[100]"), "{err:?}");
}

#[test]
fn partial_conditional_rule_keeps_its_count() {
    let budget = file("count-before.xlsx", &samples::budget_xlsx());
    let new = written(
        "excel_format",
        json!({"file":budget,"sheet":"预算 表","conditional":[{"range":"B3:B7","type":"top","count":3,"bold":true}]}),
    );
    let budget = file("count-after.xlsx", &new);
    let new = written(
        "excel_format",
        json!({"file":budget,"sheet":"预算 表","conditional":[{"rule":1,"bold":false}]}),
    );
    assert!(part(&new, "xl/worksheets/sheet1.xml").contains("rank=\"3\""));
}

#[test]
fn chart_tool_merges_data_and_style_and_matches_names() {
    let created = engine_excel::edit::create(
        &[engine_excel::edit::NewSheet {
            name: "Data".into(),
            rows: [
                ["x", "A", "B", "x", "B", "A"],
                ["q", "1", "2", "q", "3", "4"],
                ["r", "2", "3", "r", "4", "5"],
            ]
            .iter()
            .map(|row| row.iter().map(|v| v.to_string()).collect())
            .collect(),
        }],
        None,
    )
    .unwrap()
    .bytes
    .unwrap();
    let book = file("chart-match-base.xlsx", &created);
    let added = written(
        "excel_chart",
        json!({"file":book,"edits":[{"action":"add","chart":{
            "type":"column","data":"A1:C3","series":[{"name":"A","color":"#112233"},{"name":"B","color":"accent2","type":"line","secondary":true}]
        }}]}),
    );
    let book = file("chart-match-added.xlsx", &added);
    // 新数据列的名字 B、A，指定 #1 改 B 的标签；同图两项用不同的表名大小写。
    let args = json!({"file":book,"edits":[
        {"action":"edit","sheet":"data","id":1,"chart":{"labels":[{"show":["category"]},{"series":"#1","position":"above"}]}},
        {"action":"set_data","sheet":"Data","id":1,"chart":{"data":"D1:F3"}}
    ]});
    let output = call("excel_chart", args).unwrap();
    assert_eq!(output.data["rejected"], json!([]), "{}", output.text);
    assert_eq!(output.data["items"][0]["shared"], json!([["set_data", 1]]));
    let new = match &output.attachments[0].content {
        AttachmentContent::Bytes(b) => b,
        _ => panic!(),
    };
    let charts = engine_excel::chart::list(new, &Open::new("x.xlsx"), "Data").unwrap();
    assert_eq!(charts[0].series[0].name.as_deref(), Some("B"));
    assert!(charts[0].series[0].secondary);
    assert_eq!(charts[0].series[1].name.as_deref(), Some("A"));
    let xml = part(new, "xl/charts/chart1.xml");
    assert!(
        xml.contains("schemeClr val=\"accent2\"") && xml.contains("112233"),
        "{xml}"
    );

    let info = engine_excel::chart::part::read(&xml).unwrap();
    assert_eq!(info.series[0].labels.show, ["value"]);
    assert_eq!(info.series[1].labels.show, ["category"]);
    let book = file("chart-match-new.xlsx", new);
    let duplicate = call("excel_chart", json!({"file":book,"edits":[{"action":"edit","id":1,"chart":{"labels":[{"series":"B","show":[]},{"series":"#1","show":["value"]}]}}]})).unwrap();
    assert!(!duplicate.data["rejected"].as_array().unwrap().is_empty());
    let reset = written(
        "excel_chart",
        json!({"file":book,"edits":[{"action":"edit","id":1,"chart":{"series":[{"name":"#1","color":""}]}}]}),
    );
    assert!(!part(&reset, "xl/charts/chart1.xml").contains("schemeClr val=\"accent2\""));
    let before = part(&reset, "xl/drawings/drawing1.xml");
    let book = file("chart-match-reset.xlsx", &reset);
    let replaced = written(
        "excel_chart",
        json!({"file":book,"edits":[{"action":"replace","id":1,"chart":{"type":"pie","data":"A1:B3"}}]}),
    );
    assert_eq!(part(&replaced, "xl/drawings/drawing1.xml"), before);
    assert_eq!(
        engine_excel::chart::list(&replaced, &Open::new("x.xlsx"), "").unwrap()[0].kind,
        "pie"
    );
}

#[test]
fn chart_matching_handles_duplicate_names_and_number_like_names() {
    let created = engine_excel::edit::create(
        &[engine_excel::edit::NewSheet {
            name: "Data".into(),
            rows: [
                ["x", "dup", "dup", "#1", "", "x", "dup", "#1", "dup", ""],
                ["q", "1", "2", "3", "4", "q", "5", "6", "7", "8"],
                ["r", "2", "3", "4", "5", "r", "6", "7", "8", "9"],
            ]
            .iter()
            .map(|r| r.iter().map(|v| v.to_string()).collect())
            .collect(),
        }],
        None,
    )
    .unwrap()
    .bytes
    .unwrap();
    let book = file("chart-duplicates-base.xlsx", &created);
    let added = written(
        "excel_chart",
        json!({"file":book,"edits":[{"action":"add","chart":{
            "type":"column","data":"A1:E3","series":[
                {"name":"#1","color":"#111111"},{"name":"#2","color":"#222222"},
                {"name":"#3","color":"#333333"},{"name":"#4","color":"#444444"}
            ]
        }}]}),
    );
    let book = file("chart-duplicates-added.xlsx", &added);
    let position = written(
        "excel_chart",
        json!({"file":book,"edits":[{"action":"set_data","id":1,"chart":{"data":"F1:J3","series_match":"position"}}]}),
    );
    let name = written(
        "excel_chart",
        json!({"file":book,"edits":[{"action":"set_data","id":1,"chart":{"data":"F1:J3"}}]}),
    );
    let colors = |bytes: &[u8]| {
        engine_excel::chart::part::read(&part(bytes, "xl/charts/chart1.xml"))
            .unwrap()
            .series
            .into_iter()
            .map(|s| s.color.unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        colors(&position),
        ["#111111", "#222222", "#333333", "#444444"]
    );
    assert_eq!(colors(&name), ["#111111", "#333333", "#222222", "#444444"]);
    let book = file("chart-duplicates-renewed.xlsx", &name);
    let out = call(
        "excel_chart",
        json!({"file":book,"edits":[{"action":"edit","id":1,"chart":{"labels":[
            {"series":"#2","show":["value"]},{"series":"#2","show":[]}
        ]}}]}),
    )
    .unwrap();
    assert!(!out.data["rejected"].as_array().unwrap().is_empty());
}

#[test]
fn chart_matching_keeps_hidden_series_and_replace_keeps_group() {
    let gallery = samples::gallery_xlsx();
    let book = file("chart-hidden-base.xlsx", &gallery);
    let new = written(
        "excel_chart",
        json!({"file":book,"sheet":"月度","edits":[{"action":"set_data","id":1,"chart":{"data":"A1:D13"}}]}),
    );
    let charts = engine_excel::chart::list(&new, &Open::new("x.xlsx"), "月度").unwrap();
    assert_eq!(charts[0].hidden_series, 1);
    assert_eq!(charts[0].series.len(), 3);
    assert!(charts[0].series[2].secondary);
    let book = file("chart-group-base.xlsx", &gallery);
    let replaced = written(
        "excel_chart",
        json!({"file":book,"sheet":"月度","edits":[{"action":"replace","id":2,"chart":{"type":"pie","data":"A1:B13"}}]}),
    );
    assert_eq!(
        part(&gallery, "xl/drawings/drawing1.xml"),
        part(&replaced, "xl/drawings/drawing1.xml")
    );
    let charts = engine_excel::chart::list(&replaced, &Open::new("x.xlsx"), "月度").unwrap();
    assert!(charts[1].grouped && charts[2].grouped);
    assert_eq!(charts[1].kind, "pie");

    let page = samples::chartsheet_xlsx();
    let book = file("chart-page-base.xlsx", &page);
    let replaced = written(
        "excel_chart",
        json!({"file":book,"sheet":"图表1","edits":[{"action":"replace","id":1,"chart":{"type":"line","data":"'数据'!A1:B4"}}]}),
    );
    assert_eq!(
        part(&page, "xl/chartsheets/sheet1.xml"),
        part(&replaced, "xl/chartsheets/sheet1.xml")
    );
    assert_eq!(
        part(&page, "xl/drawings/drawing1.xml"),
        part(&replaced, "xl/drawings/drawing1.xml")
    );
    let chart = &engine_excel::chart::list(&replaced, &Open::new("x.xlsx"), "图表1").unwrap()[0];
    assert!(chart.chartsheet);
    assert_eq!(chart.kind, "line");
}

#[test]
fn chart_rejects_duplicate_axes() {
    let err = call(
        "excel_chart",
        json!({"file":"不必打开.xlsx", "edits":[
            {"action":"edit", "id":1, "chart":{"axes":[
                {"axis":"value", "title":"甲"}, {"axis":"value", "title":"乙"}
            ]}}
        ]}),
    )
    .unwrap_err();
    assert_eq!(err.kind, "bad_args");
    assert!(err.message.contains("重复轴 value"), "{err:?}");
}

#[test]
fn chart_rejects_duplicate_whole_chart_labels() {
    let err = call(
        "excel_chart",
        json!({"file":"不必打开.xlsx", "edits":[
            {"action":"edit", "id":1, "chart":{"labels":[
                {"show":["value"]}, {"show":["category"]}
            ]}}
        ]}),
    )
    .unwrap_err();
    assert_eq!(err.kind, "bad_args");
    assert!(err.message.contains("重复整图标签"), "{err:?}");
}

#[test]
fn chart_add_requires_type() {
    let err = call(
        "excel_chart",
        json!({"file":"不必打开.xlsx", "edits":[
            {"action":"add", "chart":{"data":"A1:B13"}}
        ]}),
    )
    .unwrap_err();
    assert_eq!(err.kind, "bad_args");
    assert!(err.message.contains("缺少 type"), "{err:?}");
}

#[test]
fn chart_cannot_delete_and_edit_the_same_chart() {
    let book = file("chart-delete-edit.xlsx", &samples::charts_xlsx());
    let out = call(
        "excel_chart",
        json!({"file":book, "sheet":"销售", "edits":[
            {"action":"delete", "id":1},
            {"action":"edit", "id":1, "chart":{"title":"新标题"}}
        ]}),
    )
    .unwrap();
    assert!(
        out.data["rejected"][0]
            .as_str()
            .unwrap()
            .contains("既删又改"),
        "{}",
        out.text
    );
    assert!(out.attachments.is_empty());
    assert!(out.data.get("name").is_none());
}

#[test]
fn edit_pivot_takes_only_the_fields_it_knows() {
    let book = file("pivot.xlsx", &samples::pivot_xlsx());
    let ask = |pivot: Value, name: Option<&str>| {
        let mut op = json!({ "action": "edit_pivot", "id": "数据透视表1", "pivot": pivot });
        if let Some(n) = name {
            op["name"] = json!(n);
        }
        if op["pivot"].is_null() {
            op.as_object_mut().unwrap().remove("pivot");
        }
        call("excel_table", json!({ "file": book, "ops": [op] }))
    };
    let out = ask(json!({ "rows": ["产品"] }), None).unwrap();
    assert_eq!(out.data["rejected"], json!([]), "{}", out.text);
    // 只改名：不写 pivot 也行
    let out = ask(Value::Null, Some("新名")).unwrap();
    assert_eq!(out.data["rejected"], json!([]), "{}", out.text);
    assert!(out.text.contains("新名"), "{}", out.text);
    // 不认识的键、类型不对、什么都没写
    for (pivot, name) in [
        (json!({ "row": ["产品"] }), None),
        (json!({ "rows": "产品" }), None),
        (
            json!({ "values": [{ "field": "金额", "function": "total" }] }),
            None,
        ),
        (json!({}), None),
        (Value::Null, None),
    ] {
        let e = ask(pivot.clone(), name);
        assert!(
            matches!(&e, Err(e) if e.kind == "bad_args"),
            "{pivot}：{e:?}"
        );
    }
}
