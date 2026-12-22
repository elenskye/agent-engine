//! `excel_chart`：面积图、散点图、组合图（次坐标轴），图例、轴标题、数据标签、颜色、数字格式，
//! 隐藏的系列跟着换类型，组合里的图删，按行分系列的图加行的提醒，和核对查得出写坏的图（`docs/decisions.md`「图表」）。
#![cfg(feature = "samples")]

mod common;
use common::zip::{part, with_part};
use engine_excel::chart::{ChartInfo, ChartRequest, chart, list};
use engine_excel::edit::{AddCols, AddRows, Edit, EditResult, edit};
use engine_excel::{Open, samples, verify};
use serde_json::json;

fn open() -> Open<'static> {
    Open::new("表.xlsx")
}

fn req(v: serde_json::Value) -> ChartRequest {
    serde_json::from_value(v).unwrap()
}

fn ok(source: &[u8], r: &ChartRequest) -> (Vec<u8>, EditResult) {
    let mut result = chart(source, &open(), r).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    (result.bytes.take().unwrap(), result)
}

fn rejected(source: &[u8], r: &ChartRequest) -> String {
    let result = chart(source, &open(), r).unwrap();
    assert!(result.bytes.is_none());
    assert!(!result.rejected.is_empty());
    result.rejected.join("\n")
}

fn charts(bytes: &[u8], sheet: &str) -> Vec<ChartInfo> {
    list(bytes, &open(), sheet).unwrap()
}

/// 新建在「月度」上的第一张图（gallery 已有 3 张，新的是第 4 张，部件 chart5）。
fn added(bytes: &[u8]) -> (ChartInfo, String) {
    let info = charts(bytes, "月度").pop().unwrap();
    (info, part(bytes, "xl/charts/chart5.xml").unwrap())
}

fn gallery() -> Vec<u8> {
    samples::gallery_xlsx()
}

#[test]
fn gallery_lists_combo_group_and_scatter() {
    let source = gallery();
    let all = charts(&source, "月度");
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].kinds, ["column", "line"]);
    assert_eq!(all[0].hidden_series, 1);
    assert_eq!(all[0].series.len(), 2);
    assert!(all[0].series[1].secondary);
    assert_eq!(all[0].series[1].kind.as_deref(), Some("line"));
    assert!(all[1].grouped && all[2].grouped);
    assert_eq!(all[2].kind, "area");
    let s = &charts(&source, "散点")[0];
    assert_eq!(s.kind, "scatter");
    assert!(s.editable);
    assert_eq!(s.series[0].categories.as_deref(), Some("'散点'!$A$2:$A$11"));
    assert!(
        s.line(None).contains("x 值 '散点'!$A$2:$A$11"),
        "{}",
        s.line(None)
    );
}

#[test]
fn area_and_scatter_are_built_with_their_own_elements() {
    let source = gallery();
    let (out, result) = ok(
        &source,
        &req(
            json!({ "add": [{ "sheet": "月度", "type": "area", "data": "A1:C13", "title": "面积" }] }),
        ),
    );
    assert!(
        result.preview.join("\n").contains("面积图"),
        "{:?}",
        result.preview
    );
    let (info, xml) = added(&out);
    assert_eq!(info.kind, "area");
    assert!(xml.contains("<c:areaChart>") && xml.contains("<c:crossBetween val=\"midCat\"/>"));

    let (out, _) = ok(
        &source,
        &req(json!({ "add": [{ "sheet": "散点", "type": "scatter", "data": "A1:B11" }] })),
    );
    let info = charts(&out, "散点").pop().unwrap();
    assert_eq!(info.kind, "scatter");
    assert_eq!(info.series[0].values.as_deref(), Some("散点!$B$2:$B$11"));
    let xml = part(&out, "xl/charts/chart5.xml").unwrap();
    assert!(
        xml.contains("<c:xVal>") && xml.contains("<c:yVal>"),
        "{xml}"
    );
    assert_eq!(xml.matches("<c:valAx>").count(), 2);
    assert!(!xml.contains("<c:catAx>"));

    // 文字的 x 值拒绝，叫它用折线图
    let why = rejected(
        &source,
        &req(json!({ "add": [{ "sheet": "月度", "type": "scatter", "data": "A1:B13" }] })),
    );
    assert!(
        why.contains("散点图的 x 值要全是数") && why.contains("用折线图"),
        "{why}"
    );
    // 散点图和别的类型不能互换
    let why = rejected(
        &source,
        &req(json!({ "edit": [{ "sheet": "散点", "chart": 1, "type": "line" }] })),
    );
    assert!(why.contains("散点图只能和散点图互换类型"), "{why}");
}

#[test]
fn combos_put_series_on_their_own_axes() {
    let source = gallery();
    // 柱 + 次坐标轴上的折线
    let (out, result) = ok(
        &source,
        &req(json!({ "add": [{
            "sheet": "月度", "type": "column", "data": "A1:D13",
            "series": [{ "index": 3, "type": "line", "secondary": true }],
        }] })),
    );
    assert!(
        result.preview.join("\n").contains("组合图"),
        "{:?}",
        result.preview
    );
    let (info, xml) = added(&out);
    assert_eq!(info.kinds, ["column", "line"]);
    assert!(info.series[2].secondary && !info.series[0].secondary);
    assert_eq!(xml.matches("<c:valAx>").count(), 2);
    assert_eq!(xml.matches("<c:catAx>").count(), 2);
    assert!(xml.contains("<c:crosses val=\"max\"/>") && xml.contains("<c:delete val=\"1\"/>"));
    assert!(xml.find("<c:barChart>").unwrap() < xml.find("<c:lineChart>").unwrap());

    // 面积 + 折线：面积排在前面，crossBetween 照面积
    let (out, _) = ok(
        &source,
        &req(json!({ "add": [{
            "sheet": "月度", "type": "line", "data": "A1:C13",
            "series": [{ "index": 1, "type": "area" }],
        }] })),
    );
    let (info, xml) = added(&out);
    assert_eq!(info.kinds, ["area", "line"]);
    assert!(xml.find("<c:areaChart>").unwrap() < xml.find("<c:lineChart>").unwrap());
    assert_eq!(xml.matches("<c:valAx>").count(), 1);

    // 两个条形，一个走次坐标轴：次数值轴在上面
    let (out, _) = ok(
        &source,
        &req(json!({ "add": [{
            "sheet": "月度", "type": "bar", "data": "A1:C13",
            "series": [{ "index": 2, "secondary": true }],
        }] })),
    );
    let (_, xml) = added(&out);
    assert_eq!(xml.matches("<c:barDir val=\"bar\"/>").count(), 2);
    assert!(xml.contains("<c:axPos val=\"t\"/>"), "{xml}");
}

#[test]
fn combo_refusals_name_the_rule() {
    let source = gallery();
    let add = |extra: serde_json::Value| {
        let mut a = json!({ "sheet": "月度", "type": "column", "data": "A1:C13" });
        a.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        rejected(&source, &req(json!({ "add": [a] })))
    };
    let cases = [
        (
            json!({ "type": "bar", "series": [{ "index": 2, "type": "line" }] }),
            "条形图只能和条形图组合",
        ),
        (
            json!({ "series": [{ "index": 1, "secondary": true }, { "index": 2, "secondary": true }] }),
            "至少一个系列要留在主坐标轴",
        ),
        (
            json!({ "type": "pie", "series": [{ "index": 1, "type": "line" }] }),
            "饼图、散点图不能放进组合",
        ),
        (
            json!({ "series": [{ "index": 2, "type": "pie" }] }),
            "饼图、散点图不能放进组合",
        ),
        (
            json!({ "type": "pie", "series": [{ "index": 1, "color": "#FF0000" }] }),
            "饼图每块颜色不同",
        ),
        (
            json!({ "series": [{ "index": 1, "color": "红色" }] }),
            "颜色写 #RRGGBB",
        ),
        (json!({ "series": [{ "index": 9 }] }), "9"),
        (
            json!({ "type": "line", "data_labels": { "position": "inside_end" } }),
            "折线图的数据标签位置只能是",
        ),
        (
            json!({ "type": "area", "data_labels": { "position": "center" } }),
            "面积图的数据标签不能设位置",
        ),
        (
            json!({ "data_labels": { "show": ["percent"] } }),
            "只有饼图能显示百分比",
        ),
        (
            json!({ "type": "pie", "axes": { "value": { "title": "金额" } } }),
            "饼图没有坐标轴",
        ),
        (
            json!({ "axes": { "secondary": { "title": "比率" } } }),
            "没有走次坐标轴的系列",
        ),
    ];
    for (extra, want) in cases {
        let why = add(extra.clone());
        assert!(why.contains(want), "{extra}：{why}");
    }
}

#[test]
fn styles_are_written_where_excel_expects_them() {
    let source = gallery();
    let (out, result) = ok(
        &source,
        &req(json!({ "add": [{
            "sheet": "月度", "type": "column", "data": "A1:C13", "title": "收支",
            "legend": "bottom",
            "axes": {
                "category": { "title": "月份" },
                "value": { "title": "金额", "number_format": "#,##0" },
            },
            "data_labels": { "show": ["value"], "position": "outside_end", "number_format": "0.0" },
            "series": [{ "index": 1, "color": "#ff0000", "data_labels": { "show": ["value", "category"], "position": "center" } }],
        }] })),
    );
    assert!(
        result.preview.join("\n").contains("图例在下面"),
        "{:?}",
        result.preview
    );
    let (_, xml) = added(&out);
    assert!(xml.contains("<c:legendPos val=\"b\"/>"));
    assert!(xml.contains("<a:srgbClr val=\"FF0000\"/>"), "颜色写成大写");
    assert!(
        xml.contains("<c:dLblPos val=\"ctr\"/>") && xml.contains("<c:dLblPos val=\"outEnd\"/>")
    );
    assert!(xml.contains("formatCode=\"#,##0\" sourceLinked=\"0\""));
    assert!(xml.contains("formatCode=\"0.0\" sourceLinked=\"0\""));
    assert!(xml.contains("<a:t>金额</a:t>") && xml.contains("rot=\"-5400000\""));
    // 系列里 dLbls 在 spPr 后、cat 前
    let ser = &xml[xml.find("<c:ser>").unwrap()..xml.find("</c:ser>").unwrap()];
    assert!(ser.find("<c:spPr>").unwrap() < ser.find("<c:dLbls>").unwrap());
    assert!(ser.find("<c:dLbls>").unwrap() < ser.find("<c:cat>").unwrap());

    // 改：图例关掉、数值轴标题去掉、数字格式改回跟着格子、标签关掉
    let (out2, _) = ok(
        &out,
        &req(json!({ "edit": [{
            "sheet": "月度", "chart": 4, "legend": "none",
            "axes": { "value": { "title": "", "number_format": "" } },
            "data_labels": { "show": [] },
        }] })),
    );
    let xml = part(&out2, "xl/charts/chart5.xml").unwrap();
    assert!(!xml.contains("<c:legend>"));
    assert!(!xml.contains("<a:t>金额</a:t>") && xml.contains("<a:t>月份</a:t>"));
    assert!(!xml.contains("#,##0"));
    assert!(!xml.contains("<c:dLblPos"));
    assert!(
        xml.contains("<a:srgbClr val=\"FF0000\"/>"),
        "没提的颜色留着"
    );
}

/// 组合图里整图标签和单系列标签：先定每个系列最后用哪份，再照图型查。
#[test]
fn own_labels_win_before_the_kind_is_checked() {
    let source = gallery();
    let combo = |labels: serde_json::Value, second: serde_json::Value| {
        let mut series = json!({ "index": 2, "type": "line" });
        if !second.is_null() {
            series["data_labels"] = second;
        }
        req(json!({ "add": [{
            "sheet": "月度", "type": "column", "data": "A1:C13",
            "data_labels": labels, "series": [series],
        }] }))
    };
    let refused = |r: &ChartRequest| rejected(&source, r);
    // 柱形图照整图的，折线照自己的
    let whole = json!({ "position": "outside_end" });
    let (out, result) = ok(
        &source,
        &combo(whole.clone(), json!({ "position": "above" })),
    );
    let (_, xml) = added(&out);
    assert_eq!(xml.matches("<c:dLblPos val=\"outEnd\"/>").count(), 1);
    assert_eq!(xml.matches("<c:dLblPos val=\"t\"/>").count(), 1);
    assert!(
        result.preview[0].contains("数据标签：值，外"),
        "{:?}",
        result.preview
    );
    // 折线自己关掉也算覆盖
    ok(&source, &combo(whole.clone(), json!({ "show": [] })));
    // 改已有的组合图一样
    let (plain, _) = ok(&source, &combo(json!(null), json!(null)));
    let (_, _) = ok(
        &plain,
        &req(json!({ "edit": [{
            "sheet": "月度", "chart": 4, "data_labels": whole,
            "series": [{ "index": 2, "data_labels": { "position": "above" } }],
        }] })),
    );
    // 真用着整图那份的系列不合适，照旧拒绝、点名
    let why = refused(&combo(json!({ "position": "outside_end" }), json!(null)));
    assert!(
        why.contains("系列 2") && why.contains("outside_end"),
        "{why}"
    );
    let why = refused(&combo(
        json!({ "position": "above" }),
        json!({ "position": "above" }),
    ));
    assert!(why.contains("系列 1"), "{why}");
    // 整图那份谁也没用着，写错的词照样说
    let both = |whole: serde_json::Value| {
        req(json!({ "add": [{
            "sheet": "月度", "type": "column", "data": "A1:C13", "data_labels": whole,
            "series": [
                { "index": 1, "data_labels": { "position": "center" } },
                { "index": 2, "type": "line", "data_labels": { "position": "above" } },
            ],
        }] }))
    };
    ok(&source, &both(json!({ "position": "best_fit" })));
    assert!(refused(&both(json!({ "position": "middle" }))).contains("middle"));
    assert!(refused(&both(json!({ "show": ["total"] }))).contains("total"));
}

#[test]
fn type_changes_carry_the_hidden_series_along() {
    let source = gallery();
    let name = "xl/charts/chart1.xml";
    let xml = part(&source, name).unwrap();
    let none = r#"<c:marker><c:symbol val="none"/></c:marker>"#;
    // 用非规范空白和引号写已有的折线标记，检查原字节也保留。
    let custom = "<c:marker> <c:symbol val='diamond'/> <c:size val='8'/> </c:marker>";
    let source = with_part(&source, name, &xml.replace(none, custom));
    let (out, result) = ok(
        &source,
        &req(json!({ "edit": [{ "sheet": "月度", "chart": 1, "type": "line" }] })),
    );
    assert!(
        result.preview.join("\n").contains("隐藏的 1 个系列一起换"),
        "{:?}",
        result.preview
    );
    // 次坐标轴上的系列照旧在次坐标轴：两个折线元素
    let info = &charts(&out, "月度")[0];
    assert_eq!(info.kinds, ["line"], "{info:?}");
    assert!(info.series[1].secondary);
    assert_eq!(info.hidden_series, 1);
    let xml = part(&out, "xl/charts/chart1.xml").unwrap();
    assert!(xml.contains("c15:filteredLineSeries") && !xml.contains("c15:filteredBarSeries"));
    assert!(xml.contains("'月度'!$B$2:$B$13"), "隐藏系列的引用不变");
    let hidden = xml
        .split("<c15:ser")
        .nth(1)
        .unwrap()
        .split("</c15:ser>")
        .next()
        .unwrap();
    assert!(
        hidden.contains("<a:ln") && hidden.contains("A5A5A5"),
        "{hidden}"
    );
    assert!(hidden.contains(none), "{hidden}");
    assert_eq!(xml.matches(none).count(), 2);
    assert!(xml.contains(custom));
    let request = req(json!({"edit":[{"sheet":"月度","chart":1,"type":"line"}]}));
    for bad in [
        xml.replace(hidden, &hidden.replace(none, "")),
        xml.replace(custom, none),
    ] {
        assert_ne!(bad, xml);
        assert!(verify::charts(&source, &with_part(&out, name, &bad), &request, &open()).is_err());
    }
    let broken = with_part(
        &out,
        "xl/charts/chart1.xml",
        &xml.replace("A5A5A5", "010203"),
    );
    assert!(
        verify::charts(
            &source,
            &broken,
            &req(json!({"edit":[{"sheet":"月度","chart":1,"type":"line"}]})),
            &open()
        )
        .is_err()
    );
    assert!(!xml.contains("<c:invertIfNegative"), "柱形才有的去掉");

    // 换回柱形：隐藏的照旧在、照旧藏着
    let (back, _) = ok(
        &out,
        &req(json!({ "edit": [{ "sheet": "月度", "chart": 1, "type": "column" }] })),
    );
    let info = &charts(&back, "月度")[0];
    assert_eq!(
        (info.kinds.clone(), info.hidden_series),
        (vec!["column".to_string()], 1)
    );
    let xml = part(&back, "xl/charts/chart1.xml").unwrap();
    assert!(xml.contains("c15:filteredBarSeries"));

    // 组合图不能直接换成饼图
    let why = rejected(
        &source,
        &req(json!({ "edit": [{ "sheet": "月度", "chart": 1, "type": "pie" }] })),
    );
    assert!(why.contains("组合图不能直接换成饼图"), "{why}");
}

#[test]
fn moving_the_last_secondary_series_back_drops_the_axes() {
    let source = gallery();
    let (out, _) = ok(
        &source,
        &req(
            json!({ "edit": [{ "sheet": "月度", "chart": 1, "series": [{ "name": "利润率", "secondary": false }] }] }),
        ),
    );
    let info = &charts(&out, "月度")[0];
    assert_eq!(info.kinds, ["column", "line"]);
    assert!(info.series.iter().all(|s| !s.secondary));
    let xml = part(&out, "xl/charts/chart1.xml").unwrap();
    assert_eq!(xml.matches("<c:valAx>").count(), 1);
    assert!(!xml.contains("<c:crosses val=\"max\"/>"));
    assert!(xml.contains("c15:filteredBarSeries"), "隐藏的系列还在");

    // 只有一个系列的图不能整个挪到次坐标轴
    let why = rejected(
        &source,
        &req(
            json!({ "edit": [{ "sheet": "月度", "chart": 3, "series": [{ "index": 1, "secondary": true }] }] }),
        ),
    );
    assert!(why.contains("至少一个系列要留在主坐标轴"), "{why}");
}

#[test]
fn charts_in_the_gallery_group_are_deleted_one_by_one() {
    let source = gallery();
    let (out, result) = ok(
        &source,
        &req(json!({ "delete": [{ "sheet": "月度", "chart": 2 }] })),
    );
    assert!(
        result.preview.join("\n").contains("在组合里"),
        "{:?}",
        result.preview
    );
    let drawing = part(&out, "xl/drawings/drawing1.xml").unwrap();
    assert!(drawing.contains("<xdr:grpSp>") && drawing.contains("name=\"照片\""));
    assert!(
        drawing.contains("<a:chOff x=\"3048000\" y=\"3238500\"/>"),
        "组合的 xfrm 不动"
    );
    assert!(part(&out, "xl/charts/chart2.xml").is_none());
    let left = charts(&out, "月度");
    assert_eq!(left.len(), 2);
    assert!(left[1].grouped && left[1].kind == "area");

    // 再删组合里剩下的那张图：组合只剩图片，还留着
    let (out, _) = ok(
        &out,
        &req(json!({ "delete": [{ "sheet": "月度", "chart": 2 }] })),
    );
    let drawing = part(&out, "xl/drawings/drawing1.xml").unwrap();
    assert!(drawing.contains("<xdr:grpSp>") && drawing.contains("name=\"照片\""));
    let zip = zip::ZipArchive::new(std::io::Cursor::new(&out)).unwrap();
    assert!(
        zip.file_names()
            .any(|n| n.is_ok_and(|n| n == "xl/media/image2.jpeg"))
    );
    assert_eq!(charts(&out, "月度").len(), 1);

    // 一批里删两张，编号都按改之前的
    let (out, _) = ok(
        &source,
        &req(
            json!({ "delete": [{ "sheet": "月度", "chart": 2 }, { "sheet": "月度", "chart": 3 }] }),
        ),
    );
    assert_eq!(charts(&out, "月度").len(), 1);
    let rels = part(&out, "xl/drawings/_rels/drawing1.xml.rels").unwrap();
    assert!(!rels.contains("chart2.xml") && !rels.contains("chart3.xml"));
    assert!(rels.contains("image1.png") && rels.contains("image2.jpeg"));
}

#[test]
fn rows_and_columns_at_the_end_grow_and_by_rows_charts_say_no_new_series() {
    let source = gallery();
    // 月度末尾加一行：组合图（含隐藏的系列）、组合里的两张图都扩
    let mut result = edit(
        &source,
        &open(),
        &Edit {
            add_rows: vec![AddRows {
                sheet: "月度".into(),
                after: 13,
                rows: vec![vec!["13月".into(), "1".into(), "2".into(), "0.1".into()]],
            }],
            ..Edit::default()
        },
    )
    .unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    let out = result.bytes.take().unwrap();
    for c in charts(&out, "月度") {
        for s in &c.series {
            assert!(s.values.as_deref().unwrap().ends_with("$14"), "{s:?}");
        }
    }
    let xml = part(&out, "xl/charts/chart1.xml").unwrap();
    assert!(xml.contains("'月度'!$B$2:$B$14"), "隐藏的系列也扩");
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w.starts_with("表「月度」的图 1「收入和利润率」的数据（")),
        "{:?}",
        result.warnings
    );

    // 按行分系列的图：最后一个系列后面加行不会多出系列，另提醒；加列扩进去
    let (by_rows, _) = ok(
        &source,
        &req(
            json!({ "add": [{ "sheet": "月度", "type": "line", "data": "A1:D3", "series_in": "rows" }] }),
        ),
    );
    let result = edit(
        &by_rows,
        &open(),
        &Edit {
            add_rows: vec![AddRows {
                sheet: "月度".into(),
                after: 3,
                rows: vec![vec!["3月".into(), "2".into()]],
            }],
            ..Edit::default()
        },
    )
    .unwrap();
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w.contains("按行分系列，新加的第 4 行没有成为新系列")),
        "{:?}",
        result.warnings
    );
    let mut result = edit(
        &by_rows,
        &open(),
        &Edit {
            add_cols: vec![AddCols {
                sheet: "月度".into(),
                after: "D".into(),
                cols: vec![vec!["x".into(), "1".into(), "2".into()]],
                from_row: 1,
            }],
            ..Edit::default()
        },
    )
    .unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    let out = result.bytes.take().unwrap();
    let info = charts(&out, "月度").pop().unwrap();
    assert_eq!(info.series[0].values.as_deref(), Some("月度!$B$2:$E$2"));
}

#[test]
fn verify_catches_broken_styles_and_axes() {
    let source = gallery();
    let r = req(json!({ "add": [{
        "sheet": "月度", "type": "column", "data": "A1:D13",
        "series": [
            { "index": 1, "data_labels": { "position": "outside_end" } },
            { "index": 3, "type": "line", "secondary": true, "color": "#ED7D31" },
        ],
    }] }));
    let (out, _) = ok(&source, &r);
    assert!(verify::charts(&source, &out, &r, &open()).is_ok());
    let xml = part(&out, "xl/charts/chart5.xml").unwrap();
    let crosses = xml.find("<c:crosses val=\"max\"/>").unwrap();
    let mut no_max = xml.clone();
    no_max.replace_range(
        crosses..crosses + "<c:crosses val=\"max\"/>".len(),
        "<c:crosses val=\"autoZero\"/>",
    );
    let first_cross = xml.find("<c:crossAx").unwrap();
    let end = first_cross + xml[first_cross..].find("/>").unwrap() + 2;
    let mut no_cross = xml.clone();
    no_cross.replace_range(first_cross..end, "");
    for (what, bad) in [
        ("颜色", xml.replace("ED7D31", "123456")),
        (
            "标签位置",
            xml.replacen("<c:dLblPos val=\"outEnd\"/>", "<c:dLblPos val=\"t\"/>", 1),
        ),
        ("次数值轴不在最大处", no_max),
        ("少了 crossAx", no_cross),
        ("系列类型", xml.replace("c:lineChart", "c:areaChart")),
    ] {
        let tampered = with_part(&out, "xl/charts/chart5.xml", &bad);
        assert!(
            verify::charts(&source, &tampered, &r, &open()).is_err(),
            "没查出来：{what}"
        );
    }

    // 换类型后 c15 的前缀没有声明
    let r = req(json!({ "edit": [{ "sheet": "月度", "chart": 1, "type": "line" }] }));
    let (out, _) = ok(&source, &r);
    assert!(verify::charts(&source, &out, &r, &open()).is_ok());
    let xml = part(&out, "xl/charts/chart1.xml").unwrap();
    let bad = xml.replace(
        " xmlns:c15=\"http://schemas.microsoft.com/office/drawing/2012/chart\"",
        "",
    );
    assert_ne!(bad, xml);
    let tampered = with_part(&out, "xl/charts/chart1.xml", &bad);
    assert!(
        verify::charts(&source, &tampered, &r, &open()).is_err(),
        "没查出 c15 没声明"
    );
    // 隐藏的系列被丢掉
    let start = xml.find("<c:extLst>").unwrap();
    let end = xml.find("</c:extLst>").unwrap() + "</c:extLst>".len();
    let mut dropped = xml.clone();
    dropped.replace_range(start..end, "");
    let tampered = with_part(&out, "xl/charts/chart1.xml", &dropped);
    assert!(
        verify::charts(&source, &tampered, &r, &open()).is_err(),
        "没查出隐藏的系列没了"
    );
}

#[test]
fn signed_axis_ids_work_for_every_edit() {
    let source = gallery();
    let (source, _) = ok(
        &source,
        &req(json!({"add":[{
            "sheet":"月度","type":"column","data":"A1:C13",
            "series":[{"index":2,"type":"line","secondary":true}]
        }]})),
    );
    let name = "xl/charts/chart5.xml";
    let xml = part(&source, name).unwrap();
    // 主轴写负数和大号，次分类轴占用起始号；同一根轴的 crossAx 用另一种写法。
    let signed = xml
        .replace("val=\"500000001\"", "val=\"-2068027336\"")
        .replace("val=\"500000002\"", "val=\"2180972856\"")
        .replace("val=\"500000003\"", "val=\"500000001\"")
        .replace("val=\"500000004\"", "val=\"-2113994439\"")
        .replace("crossAx val=\"-2068027336\"", "crossAx val=\"2226939960\"");
    assert_ne!(signed, xml);
    let source = with_part(&source, name, &signed);
    assert!(charts(&source, "月度").last().unwrap().editable);
    for change in [
        json!({"title":"标题"}),
        json!({"legend":"bottom"}),
        json!({"data":"A1:D11"}),
        json!({"series":[{"index":2,"secondary":false}]}),
        json!({"type":"area"}),
        json!({"axes":{"category":{"title":"分类"},"value":{"number_format":"0.0"},"secondary":{"title":"次轴"}}}),
        json!({"series":[{"index":2,"color":"#123456","data_labels":{"show":["value"],"position":"above"}}]}),
    ] {
        let mut change = change;
        change["sheet"] = json!("月度");
        change["chart"] = json!(4);
        let request = req(json!({"edit":[change]}));
        let (out, _) = ok(&source, &request);
        let result = part(&out, name).unwrap();
        for old in ["-2068027336", "2226939960", "2180972856", "-2113994439"] {
            assert!(!result.contains(old), "{change}");
        }
        assert!(
            result.contains("axId val=\"500000002\"") && result.contains("axId val=\"500000003\"")
        );
        for bad in [
            result.replace("500000002", "2226939960"),
            result.replace("500000002", "-2068027336"),
            result.replace("500000002", "0"),
            result.replace("500000002", "500000003"),
            result.replacen("crossAx val=\"500000002\"", "crossAx val=\"500000003\"", 1),
        ] {
            assert_ne!(bad, result);
            let bad = with_part(&out, name, &bad);
            assert!(
                verify::charts(&source, &bad, &request, &open()).is_err(),
                "{change}"
            );
        }
        if change.get("title").is_some() {
            assert!(
                result.contains("axId val=\"500000001\"")
                    && result.contains("axId val=\"500000004\"")
            );
            // 把两条轴整体换号、引用仍配对，正常旧号也不允许换掉。
            let bad = result.replace("500000001", "500000099");
            assert!(
                verify::charts(&source, &with_part(&out, name, &bad), &request, &open()).is_err()
            );
        }
    }
}

#[test]
fn newly_allocated_secondary_axes_avoid_renamed_axes() {
    let (source, _) = ok(
        &gallery(),
        &req(json!({"add":[{"sheet":"月度","type":"column","data":"A1:C13"}]})),
    );
    let name = "xl/charts/chart5.xml";
    let xml = part(&source, name)
        .unwrap()
        .replace("500000002", "2226939960");
    let source = with_part(&source, name, &xml);
    let (out, _) = ok(
        &source,
        &req(json!({"edit":[{"sheet":"月度","chart":4,
        "series":[{"index":2,"secondary":true}]}]})),
    );
    let xml = part(&out, name).unwrap();
    for id in 500000001..=500000004 {
        assert!(xml.contains(&format!("axId val=\"{id}\"")), "{xml}");
    }
    assert!(!xml.contains("2226939960"));
}

#[test]
fn every_allowed_retype_keeps_colors_and_labels() {
    let source = gallery();
    let name = "xl/charts/chart5.xml";
    let kinds = ["column", "bar", "line", "area", "pie"];
    for from in kinds {
        let mut add = json!({"sheet":"月度","type":from,"data":"A1:B13",
            "data_labels":{"show":["value"],"number_format":"0.0"}});
        if from != "pie" {
            add["series"] = json!([{"index":1,"color":"#123456"}]);
        }
        let (one, _) = ok(&source, &req(json!({"add":[add]})));
        let xml = part(&one, name).unwrap();
        // 有些程序把标签写在绘图元素上。
        let start = xml.find("<c:dLbls>").unwrap();
        let end = xml.find("</c:dLbls>").unwrap() + "</c:dLbls>".len();
        let d = xml[start..end].to_string();
        let mut xml = xml;
        xml.replace_range(start..end, "");
        let at = xml.find("</c:ser>").unwrap() + "</c:ser>".len();
        xml.insert_str(at, &d);
        let one = with_part(&one, name, &xml);
        for to in kinds {
            if from == to {
                continue;
            }
            let r = req(json!({"edit":[{"sheet":"月度","chart":4,"type":to}]}));
            let (out, _) = ok(&one, &r);
            let xml = part(&out, name).unwrap();
            let info = engine_excel::chart::part::read(&xml).unwrap();
            assert_eq!(info.kind, to);
            assert_eq!(info.series[0].labels.show, ["value"]);
            assert_eq!(info.series[0].labels.number_format.as_deref(), Some("0.0"));
            if to == "line" {
                let marker = r#"<c:marker><c:symbol val="none"/></c:marker>"#;
                assert_eq!(xml.matches(marker).count(), 1, "{from} -> {to}");
                for broken in [
                    xml.replace(marker, ""),
                    xml.replace(marker, r#"<c:marker><c:symbol val="auto"/></c:marker>"#),
                ] {
                    assert!(
                        verify::charts(&one, &with_part(&out, name, &broken), &r, &open()).is_err()
                    );
                }
            }
            let broken = if to == "pie" {
                assert_eq!(xml.matches("<c:dPt>").count(), 12);
                assert_eq!(info.series[0].color, None);
                assert!(
                    xml.contains("schemeClr val=\"accent1\"")
                        && xml.contains("schemeClr val=\"accent6\"")
                );
                xml.replacen("schemeClr val=\"accent1\"", "schemeClr val=\"accent2\"", 1)
            } else if from != "pie" {
                assert_eq!(
                    info.series[0].color.as_deref(),
                    Some("#123456"),
                    "{from} -> {to}"
                );
                xml.replace("123456", "ABCDEF")
            } else {
                assert_eq!(info.series[0].color, None);
                assert!(!xml.contains("<c:dPt>"));
                xml.replace("showVal val=\"1\"", "showVal val=\"0\"")
            };
            assert_ne!(broken, xml);
            assert!(
                verify::charts(&one, &with_part(&out, name, &broken), &r, &open()).is_err(),
                "{from} -> {to}"
            );
        }
    }
}

#[test]
fn points_and_plot_labels_follow_compatible_series() {
    let source = gallery();
    let name = "xl/charts/chart5.xml";
    let (source, _) = ok(
        &source,
        &req(json!({"add":[{
            "sheet":"月度","data":"A1:C13","type":"column","series":[{"index":1,"color":"#102030"},{"index":2,"color":"#456789"}],
            "data_labels":{"show":["value"]}
        }]})),
    );
    let xml = part(&source, name).unwrap();
    let point = r#"<c:dPt><c:idx val="2"/><c:spPr><a:solidFill><a:srgbClr val="ABCDEF"/></a:solidFill></c:spPr></c:dPt>"#;
    let xml = xml.replacen("<c:dLbls>", &format!("{point}<c:dLbls>"), 1);
    let start = xml.find("<c:dLbls>").unwrap();
    let end = xml.find("</c:dLbls>").unwrap() + "</c:dLbls>".len();
    let labels = xml[start..end].to_string();
    let mut xml = xml;
    xml.replace_range(start..end, "");
    let at = xml.rfind("</c:ser>").unwrap() + "</c:ser>".len();
    xml.insert_str(at, &labels);
    let source = with_part(&source, name, &xml);
    for kind in ["area", "bar", "line", "pie"] {
        let r = req(json!({"edit":[{"sheet":"月度","chart":4,"type":kind}]}));
        let (out, _) = ok(&source, &r);
        let xml = part(&out, name).unwrap();
        assert_eq!(
            xml.contains(point),
            matches!(kind, "area" | "bar"),
            "{kind}"
        );
    }
    let r = req(
        json!({"edit":[{"sheet":"月度","chart":4,"series":[{"index":1,"type":"line","secondary":true}]}]}),
    );
    let (out, _) = ok(&source, &r);
    let xml = part(&out, name).unwrap();
    let info = engine_excel::chart::part::read(&xml).unwrap();
    assert_eq!(info.series[0].color.as_deref(), Some("#102030"));
    assert_eq!(info.series[1].color.as_deref(), Some("#456789"));
    assert!(info.series[0].secondary);
    assert!(info.series.iter().all(|s| s.labels.show == ["value"]));
    assert_eq!(
        xml.matches(r#"<c:marker><c:symbol val="none"/></c:marker>"#)
            .count(),
        1
    );
    assert!(!xml.contains(point));
}

#[test]
fn pie_slices_and_percent_labels_are_converted_back() {
    let source = gallery();
    let name = "xl/charts/chart5.xml";
    let (source, _) = ok(
        &source,
        &req(json!({"add":[{
            "sheet":"月度","data":"A1:B13","type":"column","series":[{"index":1,"color":"#123456"}]
        }]})),
    );
    let (pie, _) = ok(
        &source,
        &req(json!({"edit":[{"sheet":"月度","chart":4,"type":"pie",
        "data_labels":{"show":["percent"],"number_format":"0%","position":"best_fit"}}]})),
    );
    let xml = part(&pie, name).unwrap();
    assert_eq!(xml.matches("<c:dPt>").count(), 12);
    for to in ["column", "bar", "line", "area"] {
        let r = req(json!({"edit":[{"sheet":"月度","chart":4,"type":to}]}));
        let (out, result) = ok(&pie, &r);
        let xml = part(&out, name).unwrap();
        assert!(!xml.contains("<c:dPt>") && !xml.contains("<c:showLeaderLines"));
        let info = engine_excel::chart::part::read(&xml).unwrap();
        assert_eq!(info.series[0].labels.show, ["value"]);
        assert_eq!(info.series[0].labels.number_format, None);
        assert!(result.warnings.iter().any(|w| w.contains("百分比")));
    }
}

#[test]
fn scatter_markers_keep_their_original_bytes() {
    let (source, _) = ok(
        &gallery(),
        &req(json!({"add":[{"sheet":"散点","type":"scatter","data":"A1:B11"}]})),
    );
    let name = "xl/charts/chart5.xml";
    let xml = part(&source, name).unwrap();
    let original = r#"<c:marker><c:symbol val="circle"/><c:size val="5"/></c:marker>"#;
    let custom = "<c:marker> <c:symbol val='diamond'/> <c:size val='8'/> </c:marker>";
    assert!(xml.contains(original));
    let source = with_part(&source, name, &xml.replace(original, custom));
    let r = req(json!({"edit":[{"sheet":"散点","chart":2,"type":"scatter","data":"A1:B9"}]}));
    let (out, _) = ok(&source, &r);
    let xml = part(&out, name).unwrap();
    assert!(xml.contains(custom));
    let broken = with_part(&out, name, &xml.replace(custom, original));
    assert!(verify::charts(&source, &broken, &r, &open()).is_err());
}

#[test]
fn color_adjustments_are_migrated_and_verified_by_excel_chart() {
    let (one, _) = ok(
        &gallery(),
        &req(
            json!({"add":[{"sheet":"月度","type":"column","data":"A1:B13","series":[{"index":1,"color":"#123456"}]}]}),
        ),
    );
    let path = "xl/charts/chart5.xml";
    let xml = part(&one, path).unwrap().replace(
        "<a:srgbClr val=\"123456\"/>",
        "<a:srgbClr val=\"123456\"><a:alpha val=\"50000\"/><a:lumMod val=\"80000\"/></a:srgbClr>",
    );
    let one = with_part(&one, path, &xml);
    let request = req(json!({"edit":[{"sheet":"月度","chart":4,"type":"line"}]}));
    let (out, _) = ok(&one, &request);
    let xml = part(&out, path).unwrap();
    assert!(xml.contains("<a:alpha val=\"50000\"/><a:lumMod val=\"80000\"/>"));
    let broken = with_part(&out, path, &xml.replace("<a:alpha val=\"50000\"/>", ""));
    assert!(verify::charts(&one, &broken, &request, &open()).is_err());
}

#[test]
fn excel_chart_edits_primary_axis_when_secondary_plot_is_first() {
    let (one, _) = ok(
        &gallery(),
        &req(
            json!({"add":[{"sheet":"月度","type":"column","data":"A1:C13","series":[{"index":2,"type":"line","secondary":true}],"axes":{"value":{"title":"主轴"},"secondary":{"title":"次轴"}}}]}),
        ),
    );
    let path = "xl/charts/chart5.xml";
    let xml = part(&one, path).unwrap();
    let a = xml.find("<c:barChart>").unwrap();
    let m = xml.find("<c:lineChart>").unwrap();
    let b = xml.find("</c:lineChart>").unwrap() + "</c:lineChart>".len();
    let xml = format!("{}{}{}{}", &xml[..a], &xml[m..b], &xml[a..m], &xml[b..]);
    let one = with_part(&one, path, &xml);
    let (out, _) = ok(
        &one,
        &req(json!({"edit":[{"sheet":"月度","chart":4,"axes":{"value":{"title":"新主轴"}}}]})),
    );
    let xml = part(&out, path).unwrap();
    let first = xml.find("<c:valAx>").unwrap();
    let end = xml[first..].find("</c:valAx>").unwrap() + first;
    assert!(xml[first..end].contains("新主轴"));
    assert!(xml[end..].contains("次轴"));
}
