//! 新式图表（瀑布、漏斗、旭日、树状、直方、排列、箱线）：`ppt_chart` 新建，读回来的样子和数据。
#![cfg(feature = "samples")]

use engine_core::Cancel;
use engine_ppt::{
    Document, Limits, Open,
    edit::{ChartEdits, Edited, Refused, chart},
    model::{Chart, Element, Kind},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{Cursor, Read},
};

fn run(bytes: &[u8], edits: Value) -> Result<Edited, Refused> {
    let spec: ChartEdits = serde_json::from_value(json!({"edits": edits})).unwrap();
    chart(bytes, &spec, Limits::default(), &Cancel::new())
}

fn graph(d: &Document, page: usize) -> (&Element, &Chart) {
    d.deck().pages[page - 1]
        .walk()
        .find_map(|e| match &e.kind {
            Kind::Chart(c) => Some((e, c)),
            _ => None,
        })
        .unwrap()
}

fn unpack(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut z = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    (0..z.len())
        .map(|i| {
            let mut f = z.by_index(i).unwrap();
            let mut b = vec![];
            f.read_to_end(&mut b).unwrap();
            (f.name().unwrap().into_owned(), b)
        })
        .collect()
}

fn data(kind: &str) -> Value {
    match kind {
        "waterfall" | "funnel" => json!([
            ["项目", "金额"],
            ["期初", "100"],
            ["销售", "40"],
            ["期末", "140"]
        ]),
        "sunburst" | "treemap" => json!([
            ["大类", "小类", "权重"],
            ["水果", "苹果", "30"],
            ["", "梨", "20"],
            ["蔬菜", "白菜", "25"]
        ]),
        "box_whisker" => json!([
            ["组", "甲", "乙"],
            ["一", "3", "5"],
            ["一", "4", "6"],
            ["二", "8", "2"],
            ["二", "9", "1"]
        ]),
        _ => json!([["分数"], ["3"], ["8"], ["12"], ["7"], ["21"], ["9"]]),
    }
}

fn add(kind: &str) -> Value {
    json!({"action": "add", "page": 4, "box": [10, 20, 70, 65],
        "chart": {"type": kind, "data": data(kind), "title": "图 & 表"}})
}

#[test]
fn every_kind_is_created_and_reads_back() {
    let bytes = engine_ppt::samples::report();
    for (kind, layout) in [
        ("waterfall", "cx:waterfall"),
        ("funnel", "cx:funnel"),
        ("sunburst", "cx:sunburst"),
        ("treemap", "cx:treemap"),
        ("histogram", "cx:clusteredColumn"),
        ("pareto", "cx:clusteredColumn"),
        ("box_whisker", "cx:boxWhisker"),
    ] {
        let made = run(&bytes, json!([add(kind)])).unwrap_or_else(|e| panic!("{kind}: {e:?}"));
        let d = Document::open(made.bytes.clone(), &Open::default()).unwrap();
        let (e, c) = graph(&d, 4);
        assert_eq!(e.name, "图表 1");
        assert_eq!(c.types[0], layout);
        assert_eq!(c.title.as_deref(), Some("图 & 表"));
        assert!(c.data_warning.is_none(), "{kind}: {:?}", c.data_warning);
        let parts = unpack(&made.bytes);
        for p in [
            "ppt/charts/chartEx1.xml",
            "ppt/charts/style1.xml",
            "ppt/charts/colors1.xml",
        ] {
            assert!(parts.contains_key(p), "{kind} {p}");
        }
        let xml = std::str::from_utf8(&parts["ppt/charts/chartEx1.xml"]).unwrap();
        assert!(xml.contains("cx:externalData"));
        // 写了字号的字都写了颜色，不然 PowerPoint 画成红的。
        for item in [
            xml,
            std::str::from_utf8(&parts["ppt/charts/style1.xml"]).unwrap(),
        ] {
            let tree = roxmltree::Document::parse(item).unwrap();
            for r in tree.descendants().filter(|r| r.has_attribute("sz")) {
                assert!(
                    r.children().any(|f| f.tag_name().name() == "solidFill"),
                    "{kind} {}",
                    r.tag_name().name()
                );
            }
        }
        let block = matches!(kind, "sunburst" | "treemap" | "funnel");
        assert_eq!(xml.contains("FFFFFF"), block, "{kind}");
        engine_excel::verify::chart_part(xml, Some(&parts[c.workbook.as_ref().unwrap()])).unwrap();
        let problems = engine_ppt::verify::package(&made.bytes).unwrap();
        assert!(problems.is_empty(), "{kind}: {problems:?}");
        assert_eq!(made.bytes, run(&bytes, json!([add(kind)])).unwrap().bytes);
        assert_eq!(
            unpack(&bytes)["ppt/slides/slide5.xml"],
            parts["ppt/slides/slide5.xml"]
        );
    }
}

#[test]
fn looks_are_written() {
    let bytes = engine_ppt::samples::report();
    let made = run(
        &bytes,
        json!([{"action": "add", "page": 4, "box": [10, 20, 70, 65], "chart": {
            "type": "waterfall", "data": data("waterfall"), "subtotals": [3], "legend": "none",
            "axes": [{"axis": "value", "title": "万元", "number_format": "0.0"}],
            "series": [{"name": "金额", "color": "accent2"}],
            "labels": [{"show": ["value"], "position": "outside_end", "number_format": "0"}]}}]),
    )
    .unwrap();
    let d = Document::open(made.bytes.clone(), &Open::default()).unwrap();
    let (_, c) = graph(&d, 4);
    assert_eq!(c.legend.as_deref(), Some("none"));
    assert_eq!(c.series[0].color.as_deref(), Some("accent2"));
    assert!(c.axes.iter().any(|a| a.title.as_deref() == Some("万元")));
    let parts = unpack(&made.bytes);
    let xml = std::str::from_utf8(&parts["ppt/charts/chartEx1.xml"]).unwrap();
    assert!(xml.contains("<cx:idx val=\"2\"/>"));
}

#[test]
fn wrong_shapes_are_refused() {
    let bytes = engine_ppt::samples::report();
    for (chart, why) in [
        (
            json!({"type": "waterfall", "data": [["a", "b"], ["x", "1"]], "subtotals": [2]}),
            "subtotals",
        ),
        (
            json!({"type": "sunburst", "data": [["a", "b"], ["x", "-1"]]}),
            "负",
        ),
        (
            json!({"type": "column", "data": [["", "b"], ["x", "1"]], "binning": {"count": 2}}),
            "直方图",
        ),
    ] {
        let e = run(
            &bytes,
            json!([{"action": "add", "page": 4, "box": [10, 20, 70, 65], "chart": chart}]),
        )
        .err()
        .unwrap();
        assert!(format!("{e:?}").contains(why), "{e:?}");
    }
}

/// 写七种图各一份，另有一份几种都带样子的，给真机验收：
/// `ENGINE_CHARTEX_OUT=<文件夹> cargo test -p engine-ppt --features samples --test chart_ex -- --ignored`
#[test]
#[ignore = "写真机验收用的文件"]
fn write_files_for_office() {
    let dir = std::path::PathBuf::from(std::env::var("ENGINE_CHARTEX_OUT").unwrap());
    std::fs::create_dir_all(&dir).unwrap();
    let bytes = engine_ppt::samples::report();
    for kind in [
        "waterfall",
        "funnel",
        "sunburst",
        "treemap",
        "histogram",
        "pareto",
        "box_whisker",
    ] {
        let made = run(&bytes, json!([add(kind)])).unwrap();
        std::fs::write(dir.join(format!("{kind}.pptx")), made.bytes).unwrap();
    }
    let at = |spot: [i32; 4], chart: Value| json!({"action": "add", "page": 4, "box": spot, "chart": chart});
    let made = run(
        &bytes,
        json!([
            at([2, 20, 46, 38], json!({"type": "waterfall", "data": data("waterfall"), "title": "小计", "subtotals": [3],
                "axes": [{"axis": "value", "title": "万元", "number_format": "0.0"}],
                "series": [{"name": "金额", "color": "accent3"}],
                "labels": [{"show": ["value"], "position": "outside_end", "number_format": "0"}]})),
            at([52, 20, 46, 38], json!({"type": "histogram", "data": data("histogram"), "title": "宽 5",
                "binning": {"size": 5, "closed": "left", "underflow": "4", "overflow": "20"}})),
            at([2, 60, 46, 38], json!({"type": "pareto", "data": data("waterfall"), "title": "按类别",
                "axes": [{"axis": "secondary", "title": "累计"}]})),
            at([52, 60, 46, 38], json!({"type": "box_whisker", "data": data("box_whisker"), "legend": "bottom",
                "series": [{"name": "甲", "box_whisker": {"mean_line": true, "quartile": "inclusive"}}]}))
        ]),
    )
    .unwrap();
    std::fs::write(dir.join("styled.pptx"), made.bytes).unwrap();
}

#[test]
fn wrong_keys_inside_open_objects_are_named() {
    use engine_core::call::LocalHost;
    let dir = std::env::temp_dir().join(format!("engine-ppt-chart-ex-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("稿.pptx");
    std::fs::write(&path, engine_ppt::samples::report()).unwrap();
    let host = LocalHost { yes: false };
    let cancel = engine_core::Cancel::new();
    for (chart, word) in [
        (json!({"binning": {"width": 5}}), "能写 size"),
        (json!({"binning": {"count": "4"}}), "要写整数"),
        (
            json!({"series": [{"name": "甲", "box_whisker": {"mean": true}}]}),
            "能写 mean_line",
        ),
    ] {
        let e = engine_ppt::tools::call(
            "ppt_chart",
            &json!({"file": path, "edits": [{"action": "add", "page": 4, "box": [2, 20, 46, 38], "chart": chart}]}),
            &host.ctx(&cancel),
        )
        .unwrap_err();
        assert!(e.message.contains(word), "{}", e.message);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn edit_and_convert_extended() {
    let source = engine_ppt::samples::report();
    for kind in [
        "waterfall",
        "funnel",
        "sunburst",
        "treemap",
        "histogram",
        "pareto",
        "box_whisker",
    ] {
        let mut bytes = run(&source, json!([add(kind)])).unwrap().bytes;
        let mut rows = data(kind);
        let col = rows[1].as_array().unwrap().len() - 1;
        rows[1][col] = json!("67");
        for (action, chart) in [
            ("edit", json!({"title":"修改"})),
            ("set_data", json!({"data":rows})),
            ("replace", json!({"type":"pie","data":data("funnel")})),
            ("replace", json!({"type":kind,"data":data(kind)})),
        ] {
            let doc = Document::open(bytes.clone(), &Open::default()).unwrap();
            let (e, _) = graph(&doc, 4);
            let mut edit = json!({"action":action,"page":4,"id":e.id.to_string(),"expect":e.name,"chart":chart});
            if action == "edit" {
                edit["name"] = json!("修改图表");
                edit["box"] = json!([11, 21, 68, 63]);
            }
            bytes = run(&bytes, json!([edit]))
                .unwrap_or_else(|err| panic!("{kind} {action} {err:?}"))
                .bytes;
            let after = Document::open(bytes.clone(), &Open::default()).unwrap();
            let (now, got) = graph(&after, 4);
            assert_eq!(now.id, e.id);
            if action == "edit" {
                assert_ne!(now.frame, e.frame);
                let parts = unpack(&bytes);
                let slide = std::str::from_utf8(&parts["ppt/slides/slide4.xml"]).unwrap();
                assert_eq!(slide.matches("name=\"修改图表\"").count(), 2);
            } else {
                assert_eq!(now.frame, e.frame);
            }
            assert!(got.data_warning.is_none());
            if action == "set_data" {
                let parts = unpack(&bytes);
                let xml = std::str::from_utf8(&parts[got.part.as_ref().unwrap()]).unwrap();
                assert_eq!(xml.matches(":externalData ").count(), 1);
                engine_excel::verify::chart_part(xml, Some(&parts[got.workbook.as_ref().unwrap()]))
                    .unwrap();
            }
        }
    }
}

#[test]
#[ignore = "用 PowerPoint 另存的文件生成验收稿"]
fn native_round2() {
    let out = std::path::PathBuf::from(std::env::var("ENGINE_CHARTEX_OUT").unwrap());
    for kind in ["funnel", "sunburst", "treemap", "styled"] {
        let bytes = std::fs::read(
            std::path::Path::new(&std::env::var("ENGINE_CHARTEX_IN").unwrap())
                .join(format!("{kind}.pptx")),
        )
        .unwrap();
        let doc = Document::open(bytes.clone(), &Open::default()).unwrap();
        let e = doc.deck().pages[3]
            .walk()
            .find(
                |e| matches!(&e.kind,Kind::Chart(c) if c.types.iter().any(|t|t.starts_with("cx:"))),
            )
            .unwrap();
        let mut rows = data(if kind == "styled" { "waterfall" } else { kind });
        if kind == "styled" {
            rows[1][1] = json!("80");
            rows[3][1] = json!("120");
        } else if kind == "funnel" {
            rows[1][1] = json!("180");
        } else {
            rows[1][2] = json!("80");
        }
        for (action, chart) in [
            (
                "edit",
                json!({"title":"修改标题","series":[{"name":"#1","color":"#FFFFCC"}]}),
            ),
            ("set_data", json!({"data":rows})),
            ("replace", json!({"type":"pie","data":data("funnel")})),
        ] {
            let made=run(&bytes,json!([{"action":action,"page":4,"id":e.id.to_string(),"expect":e.name,"chart":chart}])).unwrap_or_else(|err|panic!("{kind} {action} {err:?}"));
            std::fs::write(out.join(format!("{kind}-{action}.pptx")), &made.bytes).unwrap();
            if action == "replace" {
                let back=run(&made.bytes,json!([{"action":"replace","page":4,"id":e.id.to_string(),"expect":e.name,"chart":{"type":"funnel","data":data("funnel")}}])).unwrap();
                std::fs::write(out.join(format!("{kind}-to-funnel.pptx")), back.bytes).unwrap();
            }
        }
    }
}

#[test]
fn replace_subtotals() {
    let mut a = add("waterfall");
    a["chart"]["subtotals"] = json!([3]);
    let bytes = run(&engine_ppt::samples::report(), json!([a]))
        .unwrap()
        .bytes;
    let doc = Document::open(bytes.clone(), &Open::default()).unwrap();
    let (e, _) = graph(&doc, 4);
    let mut rows = data("waterfall");
    rows[3][0] = json!("合计");
    run(&bytes,json!([
        {"action":"set_data","page":4,"id":e.id.to_string(),"expect":e.name,"chart":{"data":rows}},
        {"action":"edit","page":4,"id":e.id.to_string(),"expect":e.name,"chart":{"subtotals":[3]}}
    ])).unwrap();
}

#[test]
fn uncached_subtotal() {
    let mut a = add("waterfall");
    a["chart"]["subtotals"] = json!([3]);
    let bytes = run(&engine_ppt::samples::report(), json!([a]))
        .unwrap()
        .bytes;
    let mut parts = unpack(&bytes);
    let key = "ppt/charts/chartEx1.xml";
    let mut xml = String::from_utf8(parts[key].clone()).unwrap();
    xml.replace_range(
        xml.find("<cx:lvl").unwrap()..xml.find("</cx:strDim>").unwrap(),
        "",
    );
    parts.insert(key.into(), xml.into_bytes());
    let bytes = pack(parts);
    let doc = Document::open(bytes.clone(), &Open::default()).unwrap();
    let (e, _) = graph(&doc, 4);
    let mut rows = data("waterfall");
    rows.as_array_mut().unwrap().swap(2, 3);
    let out=run(&bytes,json!([{"action":"set_data","page":4,"id":e.id.to_string(),"expect":e.name,"chart":{"data":rows}}])).unwrap();
    assert!(
        String::from_utf8(unpack(&out.bytes)[key].clone())
            .unwrap()
            .contains("<cx:idx val=\"1\"/>")
    );
}

#[test]
fn inherited_point() {
    use std::io::Write;
    for kind in ["treemap", "sunburst"] {
        let mut ask = add(kind);
        ask["chart"]["data"] = json!([
            ["区", "项目", "量"],
            ["北", "甲", "1"],
            ["", "其他", "2"],
            ["南", "乙", "3"],
            ["", "其他", "4"]
        ]);
        let out = run(&engine_ppt::samples::report(), json!([ask])).unwrap();
        let mut parts = unpack(&out.bytes);
        let key = "ppt/charts/chartEx1.xml";
        let xml = String::from_utf8(parts[key].clone()).unwrap();
        let xml=xml.replace("<cx:dataId ",r#"<cx:dataPt idx="1"><cx:spPr><a:solidFill><a:srgbClr val="CC0000"/></a:solidFill></cx:spPr></cx:dataPt><cx:dataId "#);
        parts.insert(key.into(), xml.into_bytes());
        let mut zipped = zip::ZipWriter::new(Cursor::new(vec![]));
        for (name, b) in parts {
            zipped
                .start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zipped.write_all(&b).unwrap();
        }
        let src = zipped.finish().unwrap().into_inner();
        let doc = Document::open(src.clone(), &Open::default()).unwrap();
        let (el, _) = graph(&doc, 4);
        let data = json!([
            ["区", "项目", "量"],
            ["南", "乙", "3"],
            ["", "其他", "4"],
            ["北", "甲", "1"],
            ["", "其他", "2"]
        ]);
        let out=run(&src,json!([{"action":"set_data","page":4,"id":el.id.to_string(),"expect":el.name,"chart":{"data":data}}])).unwrap();
        let xml = String::from_utf8(unpack(&out.bytes)[key].clone()).unwrap();
        assert!(xml.contains(r#"<cx:dataPt idx="3""#));
    }
}

fn pack(parts: BTreeMap<String, Vec<u8>>) -> Vec<u8> {
    use std::io::Write;
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    for (name, b) in parts {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&b).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn embedded_display_cells() {
    let mut a = add("waterfall");
    a["chart"]["subtotals"] = json!([1]);
    let bytes = run(&engine_ppt::samples::report(), json!([a]))
        .unwrap()
        .bytes;
    let mut parts = unpack(&bytes);
    let key = "ppt/charts/chartEx1.xml";
    let mut xml = String::from_utf8(parts[key].clone()).unwrap();
    xml.replace_range(
        xml.find("<cx:lvl").unwrap()..xml.find("</cx:strDim>").unwrap(),
        "",
    );
    parts.insert(key.into(), xml.into_bytes());
    let path = parts.keys().find(|k| k.ends_with(".xlsx")).unwrap().clone();
    let original = unpack(&parts[&path]);
    for (fmt, value, expected) in [
        (9, "0.125", "12.5%"),
        (14, "44835", "2022-10-01"),
        (20, "0.5", "12:00"),
        (14, "1904", "2026-10-02"),
        (0, "bool", "TRUE"),
        (0, "error", "#DIV/0!"),
        (0, "formula", "42"),
        (0, "0.125", "0.125"),
        (167, "1.25", "1.25"),
        (20, "2", "00:00"),
        (14, "-3", "-3"),
    ] {
        let mut src = original.clone();
        if value == "1904" {
            let wb = src.get_mut("xl/workbook.xml").unwrap();
            *wb = String::from_utf8(wb.clone())
                .unwrap()
                .replace("<sheets>", r#"<workbookPr date1904="1"/><sheets>"#)
                .into_bytes();
        }
        let sheet = "xl/worksheets/sheet1.xml";
        let mut xml = String::from_utf8(src[sheet].clone()).unwrap();
        {
            let start = xml.find(r#"<c r="A2""#).unwrap();
            let end = start + xml[start..].find("</c>").unwrap() + 4;
            let body = match value {
                "bool" => r#"t="b"><v>1</v>"#.into(),
                "error" => r#"t="e"><v>#DIV/0!</v>"#.into(),
                "formula" => "><f>40+2</f><v>42</v>".into(),
                "1904" => "><v>44835</v>".into(),
                _ => format!("><v>{value}</v>"),
            };
            xml.replace_range(start..end, &format!(r#"<c r="A2" s="0"{body}</c>"#));
        }

        src.insert(sheet.into(), xml.into_bytes());
        let styles = src.get_mut("xl/styles.xml").unwrap();
        *styles = String::from_utf8(styles.clone())
            .unwrap()
            .replace("<fonts ",r#"<numFmts count="1"><numFmt numFmtId="167" formatCode="000.000"/></numFmts><fonts "#)
            .replace(r#"numFmtId="0""#, &format!(r#"numFmtId="{fmt}""#))
            .into_bytes();
        parts.insert(path.clone(), pack(src));
        let bytes = pack(parts.clone());
        let doc = Document::open(bytes.clone(), &Open::default()).unwrap();
        let (e, _) = graph(&doc, 4);
        let mut rows = data("waterfall");
        rows[1][0] = json!(expected);
        rows.as_array_mut().unwrap().swap(1, 2);
        let result = run(
            &bytes,
            json!([{"action":"set_data","page":4,"id":e.id.to_string(),"expect":e.name,"chart":{"data":rows}}]),
        );
        if value == "formula" {
            assert!(result.unwrap_err().reasons[0].detail.contains("公式"));
            continue;
        }
        let out = result.unwrap();
        assert!(
            String::from_utf8(unpack(&out.bytes)[key].clone())
                .unwrap()
                .contains("<cx:idx val=\"1\"/>"),
            "{value}"
        );
    }
}
