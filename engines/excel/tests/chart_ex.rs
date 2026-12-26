//! 新式图表（瀑布、漏斗、旭日、树状、直方、排列、箱线）：`excel_chart` 新建、改、换数据、整换、删，读 Excel 自己
//! 写的那种（隐藏名称、没有缓存），和独立核对拦不拦得住写坏的。
#![cfg(feature = "samples")]

mod common;
use common::zip::{names, part_text as part, with_part};
use engine_excel::chart::{ChartInfo, ChartRequest, chart, list};
use engine_excel::edit::{AddRows, DeleteRows, Edit, EditResult, NewSheet, create, edit};
use engine_excel::{Open, verify};
use serde_json::{Value, json};

const KINDS: [&str; 7] = [
    "waterfall",
    "funnel",
    "sunburst",
    "treemap",
    "histogram",
    "pareto",
    "box_whisker",
];

fn open() -> Open<'static> {
    Open::new("表.xlsx")
}

/// 一张「数」：A:B 流水，D:F 两级分类加权重，H 一列原始数，J:L 分组的几列，N:O 按类别的数。
fn book() -> Vec<u8> {
    let cell = |r: usize, c: usize| -> String {
        let flow = [
            ["项目", "金额"],
            ["期初", "100"],
            ["销售", "40"],
            ["退货", "-15"],
            ["费用", "-25"],
            ["期末", "100"],
        ];
        let tree = [
            ["大类", "小类", "权重"],
            ["水果", "苹果", "30"],
            ["", "梨", "20"],
            ["蔬菜", "白菜", "25"],
            ["", "萝卜", "15"],
            ["肉", "", "10"],
        ];
        let groups = [
            ["组", "甲", "乙"],
            ["一", "3", "5"],
            ["一", "4", "6"],
            ["二", "8", "2"],
            ["二", "9", "1"],
            ["二", "30", "4"],
        ];
        match c {
            0..=1 => flow.get(r).map(|x| x[c].to_string()),
            3..=5 => tree.get(r).map(|x| x[c - 3].to_string()),
            7 if r == 0 => Some("分数".into()),
            7 => Some(((r * 37) % 61).to_string()),
            9..=11 => groups.get(r).map(|x| x[c - 9].to_string()),
            _ => None,
        }
        .unwrap_or_default()
    };
    let rows = (0..=20)
        .map(|r| (0..12).map(|c| cell(r, c)).collect())
        .collect();
    create(
        &[NewSheet {
            name: "数 据".into(),
            rows,
        }],
        None,
    )
    .unwrap()
    .bytes
    .unwrap()
}

fn area(kind: &str) -> &'static str {
    match kind {
        "waterfall" | "funnel" => "A1:B6",
        "sunburst" | "treemap" => "D1:F6",
        "histogram" => "H1:H21",
        "pareto" => "H1:H21",
        _ => "J1:L6",
    }
}

fn req(v: Value) -> ChartRequest {
    serde_json::from_value(v).unwrap()
}

fn done(source: &[u8], v: Value) -> (Vec<u8>, EditResult) {
    let mut r = chart(source, &open(), &req(v)).unwrap();
    assert!(r.rejected.is_empty(), "{:?}", r.rejected);
    (r.bytes.take().unwrap(), r)
}

fn refused(source: &[u8], v: Value) -> String {
    let r = chart(source, &open(), &req(v)).unwrap();
    assert!(r.bytes.is_none());
    r.rejected.join("\n")
}

fn add(kind: &str) -> Value {
    json!({"add": [{"sheet": "数 据", "type": kind, "data": area(kind), "title": "图 & 表"}]})
}

fn charts(bytes: &[u8]) -> Vec<ChartInfo> {
    list(bytes, &open(), "").unwrap()
}

const EX: &str = "xl/charts/chartEx1.xml";

#[test]
fn every_kind_is_created_with_its_parts_and_reads_back() {
    let source = book();
    for kind in KINDS {
        let (out, _) = done(&source, add(kind));
        let got = charts(&out);
        assert_eq!(got.len(), 1, "{kind}");
        let c = &got[0];
        assert_eq!(c.kind, kind);
        assert_eq!(c.title.as_deref(), Some("图 & 表"));
        assert!(c.chart_ex && c.editable, "{kind}");
        assert_eq!(c.series.len(), if kind == "box_whisker" { 2 } else { 1 });
        for p in [
            EX,
            "xl/charts/style1.xml",
            "xl/charts/colors1.xml",
            "xl/charts/_rels/chartEx1.xml.rels",
        ] {
            assert!(names(&out).iter().any(|n| n == p), "{kind} {p}");
        }
        let drawing = part(&out, "xl/drawings/drawing1.xml");
        let need = if kind == "funnel" { "cx2" } else { "cx1" };
        assert!(drawing.contains(&format!("Requires=\"{need}\"")), "{kind}");
        assert!(drawing.contains("<mc:Fallback>"));
    }
}

#[test]
fn data_shapes_follow_the_kind() {
    let source = book();
    let (out, _) = done(&source, add("sunburst"));
    let xml = part(&out, EX);
    // 最细一级在前，空格子不写点。
    let first = xml.split("<cx:lvl").nth(1).unwrap();
    assert!(first.contains("苹果") && !first.contains("水果"));
    assert!(xml.contains("type=\"size\""));
    let (out, _) = done(&source, add("histogram"));
    assert!(!part(&out, EX).contains("strDim"));
    // 分类加数的排列图按类别汇总。
    let (out, _) = done(
        &source,
        json!({"add": [{"sheet": "数 据", "type": "pareto", "data": "A1:B4"}]}),
    );
    let why = refused(
        &source,
        json!({"add": [{"sheet": "数 据", "type": "sunburst", "data": "A1:B6"}]}),
    );
    assert!(why.contains("负"), "{why}");
    assert!(part(&out, EX).contains("aggregation"));
    for (kind, data) in [
        ("waterfall", "J1:L6"),
        ("histogram", "A1:B6"),
        ("funnel", "H1:H21"),
    ] {
        refused(
            &source,
            json!({"add": [{"sheet": "数 据", "type": kind, "data": data}]}),
        );
    }
}

#[test]
fn rows_can_hold_the_series() {
    let source = create(
        &[NewSheet {
            name: "横".into(),
            rows: vec![
                vec!["".into(), "甲".into(), "乙".into(), "丙".into()],
                vec!["量".into(), "3".into(), "".into(), "5".into()],
            ],
        }],
        None,
    )
    .unwrap()
    .bytes
    .unwrap();
    let (out, _) = done(
        &source,
        json!({"add": [{"sheet": "横", "type": "funnel", "data": "A1:D2", "series_in": "rows"}]}),
    );
    let xml = part(&out, EX);
    assert_eq!(xml.matches("dir=\"row\"").count(), 2);
    let c = &charts(&out)[0];
    assert_eq!(c.series[0].values.as_deref(), Some("横!$B$2:$D$2"));
}

#[test]
fn looks_are_written_and_changed_one_at_a_time() {
    let source = book();
    let (one, _) = done(
        &source,
        json!({"add": [{"sheet": "数 据", "type": "waterfall", "data": "A1:B6", "subtotals": [1, 5],
            "legend": "bottom", "axes": {"value": {"title": "万元", "number_format": "0.0"}},
            "series": [{"index": 1, "color": "accent3", "data_labels": {"position": "outside_end", "number_format": "0"}}]}]}),
    );
    let xml = part(&one, EX);
    assert!(xml.contains("<cx:subtotals><cx:idx val=\"0\"/><cx:idx val=\"4\"/></cx:subtotals>"));
    let (two, r) = done(
        &one,
        json!({"edit": [{"sheet": "数 据", "chart": 1, "title": "新 标题", "subtotals": [5], "legend": "none"}]}),
    );
    let xml = part(&two, EX);
    assert!(xml.contains("<cx:subtotals><cx:idx val=\"4\"/></cx:subtotals>"));
    assert!(!xml.contains("<cx:legend") && xml.contains("万元") && xml.contains("accent3"));
    assert!(
        r.preview.iter().any(|l| l.contains("小计")),
        "{:?}",
        r.preview
    );
    // 改名：不再跟着格子，要说一声。
    let (three, r) = done(
        &two,
        json!({"edit": [{"sheet": "数 据", "chart": 1, "series": [{"index": 1, "rename": "净额"}]}]}),
    );
    assert_eq!(charts(&three)[0].series[0].name.as_deref(), Some("净额"));
    assert!(charts(&three)[0].series[0].name_ref.is_none());
    assert!(!r.warnings.is_empty());

    let (h, _) = done(
        &source,
        json!({"add": [{"sheet": "数 据", "type": "histogram", "data": "H1:H21",
            "binning": {"size": 10, "closed": "left", "underflow": "5", "overflow": 50}}]}),
    );
    let (h, _) = done(
        &h,
        json!({"edit": [{"sheet": "数 据", "chart": 1, "binning": {"count": 4}}]}),
    );
    let xml = part(&h, EX);
    assert!(
        xml.contains("binCount") && !xml.contains("binSize") && xml.contains("underflow=\"5\"")
    );
    let (b, _) = done(
        &source,
        json!({"add": [{"sheet": "数 据", "type": "box_whisker", "data": "J1:L6",
            "series": [{"name": "乙", "box_whisker": {"mean_line": true, "quartile": "inclusive"}}]}]}),
    );
    assert!(part(&b, EX).contains("quartileMethod=\"inclusive\""));
}

/// 标签压在色块上的几种写明颜色：深块白字，系列写死浅色的深字；后来才加的标签一样。
#[test]
fn labels_on_blocks_say_their_color() {
    let source = book();
    let white = "<a:defRPr><a:solidFill><a:srgbClr val=\"FFFFFF\"/></a:solidFill></a:defRPr>";
    for kind in ["sunburst", "treemap", "funnel"] {
        let (one, _) = done(&source, add(kind));
        assert!(part(&one, EX).contains(white), "{kind}");
        let at = |labels: Value| json!({"edit": [{"sheet": "数 据", "chart": 1, "data_labels": labels}]});
        let (two, _) = done(&one, at(json!({"show": []})));
        assert!(!part(&two, EX).contains("dataLabels"), "{kind}");
        let (three, _) = done(&two, at(json!({"show": ["category"]})));
        assert!(part(&three, EX).contains(white), "{kind}");
    }
    let (light, _) = done(
        &source,
        json!({"add": [{"sheet": "数 据", "type": "funnel", "data": "A1:B6",
            "series": [{"index": 1, "color": "#FFE699"}]}]}),
    );
    let xml = part(&light, EX);
    assert!(xml.contains("404040") && !xml.contains("FFFFFF"));
    // 别的几种跟着样式部件。
    let (w, _) = done(&source, add("waterfall"));
    assert!(!part(&w, EX).contains("solidFill"));
}

#[test]
fn wrong_requests_are_refused_with_a_reason() {
    let source = book();
    let at = |mut v: Value| {
        v["sheet"] = json!("数 据");
        refused(&source, json!({ "add": [v] }))
    };
    for (v, why) in [
        (
            json!({"type": "waterfall", "data": "A1:B6", "subtotals": [6]}),
            "subtotals",
        ),
        (
            json!({"type": "waterfall", "data": "A1:B6", "legend": "top_right"}),
            "右上角",
        ),
        (
            json!({"type": "histogram", "data": "H1:H21", "binning": {"size": 2, "count": 3}}),
            "binning",
        ),
        (
            json!({"type": "sunburst", "data": "D1:F6", "axes": {"value": {"title": "x"}}}),
            "坐标轴",
        ),
        (
            json!({"type": "column", "data": "A1:B6", "subtotals": [1]}),
            "瀑布图",
        ),
        (
            json!({"type": "column", "data": "A1:B6", "binning": {"count": 3}}),
            "直方图",
        ),
        (
            json!({"type": "funnel", "data": "A1:B6", "series": [{"index": 1, "type": "line"}]}),
            "组合",
        ),
        (
            json!({"type": "column", "data": "A1:B6", "series": [{"index": 1, "type": "funnel"}]}),
            "type",
        ),
    ] {
        let got = at(v.clone());
        assert!(got.contains(why), "{v}: {got}");
    }
    let (one, _) = done(&source, add("funnel"));
    let why = refused(
        &one,
        json!({"edit": [{"sheet": "数 据", "chart": 1, "type": "treemap", "data": "D1:F6"}]}),
    );
    assert!(why.contains("replace") || why.contains("不能"), "{why}");
}

#[test]
fn new_data_keeps_subtotals_on_their_categories() {
    let source = book();
    let (one, _) = done(
        &source,
        json!({"add": [{"sheet": "数 据", "type": "waterfall", "data": "A1:B6", "subtotals": [5]}]}),
    );
    // 少一行开头的：小计还在「期末」上。
    let moved = edit(
        &one,
        &open(),
        &Edit {
            delete_rows: vec![DeleteRows {
                sheet: "数 据".into(),
                rows: vec![3],
            }],
            ..Edit::default()
        },
    )
    .unwrap();
    let moved = moved
        .bytes
        .unwrap_or_else(|| panic!("{:?}", moved.rejected));
    assert_eq!(
        charts(&moved)[0].series[0].values.as_deref(),
        Some("'数 据'!$B$2:$B$5")
    );
    let (two, _) = done(
        &one,
        json!({"edit": [{"sheet": "数 据", "chart": 1, "data": "A1:B6", "title": "同"}]}),
    );
    assert!(part(&two, EX).contains("<cx:idx val=\"4\"/>"));
    // 小计那一类没了，又没给新的：不能悄悄丢。
    let why = refused(
        &one,
        json!({"edit": [{"sheet": "数 据", "chart": 1, "data": "A1:B4"}]}),
    );
    assert!(why.contains("小计"), "{why}");
    let (three, _) = done(
        &one,
        json!({"edit": [{"sheet": "数 据", "chart": 1, "data": "A1:B4", "subtotals": []}]}),
    );
    assert!(!part(&three, EX).contains("<cx:idx"));
}

#[test]
fn inserted_rows_move_the_references() {
    let (one, _) = done(&book(), add("sunburst"));
    let r = edit(
        &one,
        &open(),
        &Edit {
            add_rows: vec![AddRows {
                sheet: "数 据".into(),
                after: 3,
                rows: vec![vec!["新".into()]],
            }],
            ..Edit::default()
        },
    )
    .unwrap();
    let out = r.bytes.unwrap_or_else(|| panic!("{:?}", r.rejected));
    let c = &charts(&out)[0];
    assert_eq!(c.series[0].categories.as_deref(), Some("'数 据'!$D$2:$E$7"));
    assert_eq!(c.series[0].values.as_deref(), Some("'数 据'!$F$2:$F$7"));
}

#[test]
fn deleting_removes_the_whole_fallback_pair_and_every_part() {
    let source = book();
    let (one, _) = done(
        &source,
        json!({"add": [
            {"sheet": "数 据", "type": "treemap", "data": "D1:F6"},
            {"sheet": "数 据", "type": "column", "data": "A1:B6"}]}),
    );
    let (two, _) = done(&one, json!({"delete": [{"sheet": "数 据", "chart": 1}]}));
    assert_eq!(charts(&two).len(), 1);
    let left = names(&two);
    assert!(
        !left
            .iter()
            .any(|n| n.contains("chartEx") || n.contains("style1") || n.contains("colors1"))
    );
    assert!(!part(&two, "xl/drawings/drawing1.xml").contains("AlternateContent"));
}

/// 把包里一个部件里的字换掉。
fn swap(bytes: &[u8], name: &str, from: &str, to: &str) -> Vec<u8> {
    let xml = part(bytes, name);
    assert!(xml.contains(from), "{name} 里没有 {from}");
    with_part(bytes, name, &xml.replace(from, to))
}

#[test]
fn verifier_catches_broken_output() {
    let source = book();
    let check = |kind: &str, broken: &dyn Fn(&[u8]) -> Vec<u8>| {
        let request = req(add(kind));
        let (out, _) = done(&source, add(kind));
        assert!(
            verify::charts(&source, &out, &request, &open()).is_ok(),
            "{kind}"
        );
        verify::charts(&source, &broken(&out), &request, &open()).is_err()
    };
    let swaps: &[(&str, &str, &str, &str)] = &[
        ("pareto", EX, "ownerIdx=\"0\"", "ownerIdx=\"1\""),
        (
            "pareto",
            EX,
            "<cx:axisId val=\"2\"/>",
            "<cx:axisId val=\"9\"/>",
        ),
        ("pareto", EX, "<cx:axis id=\"2\"", "<cx:axis id=\"1\""),
        (
            "waterfall",
            EX,
            "<cx:dataId val=\"0\"/>",
            "<cx:dataId val=\"3\"/>",
        ),
        ("waterfall", EX, "$B$2:$B$6", "$B$2:$B$5"),
        (
            "waterfall",
            EX,
            "<cx:pt idx=\"1\">40<",
            "<cx:pt idx=\"1\">41<",
        ),
        (
            "waterfall",
            EX,
            "<cx:subtotals/>",
            "<cx:subtotals><cx:idx val=\"9\"/></cx:subtotals>",
        ),
        ("sunburst", EX, "type=\"size\"", "type=\"val\""),
        ("sunburst", EX, "苹果", "香蕉"),
        (
            "funnel",
            "xl/drawings/drawing1.xml",
            "Requires=\"cx2\"",
            "Requires=\"cx1\"",
        ),
        (
            "waterfall",
            "xl/drawings/drawing1.xml",
            "2015/9/8/chartex",
            "2015/10/21/chartex",
        ),
        ("waterfall", EX, "<cx:v>金额</cx:v>", "<cx:v>错误</cx:v>"),
        ("waterfall", EX, "<cx:f>'数 据'!$B$1</cx:f>", ""),
        (
            "histogram",
            EX,
            "<cx:binning intervalClosed=\"r\"/>",
            "<cx:binning intervalClosed=\"x\"/>",
        ),
        (
            "histogram",
            EX,
            "layoutId=\"clusteredColumn\"",
            "layoutId=\"funnel\"",
        ),
        ("box_whisker", EX, "\"exclusive\"", "\"other\""),
        ("funnel", EX, "<a:srgbClr val=\"FFFFFF\"/>", ""),
        ("sunburst", EX, "<a:endParaRPr", "<a:x"),
        ("treemap", EX, "\"overlapping\"", "\"banner\""),
        (
            "box_whisker",
            EX,
            "<cx:data id=\"1\">",
            "<cx:data id=\"0\">",
        ),
        (
            "funnel",
            "[Content_Types].xml",
            "chartcolorstyle+xml",
            "xml",
        ),
        (
            "funnel",
            "xl/charts/_rels/chartEx1.xml.rels",
            "relationships/chartStyle\"",
            "relationships/other\"",
        ),
        (
            "funnel",
            "xl/drawings/drawing1.xml",
            "<xdr:colOff>0</xdr:colOff>",
            "<xdr:colOff>9</xdr:colOff>",
        ),
    ];
    for (kind, name, from, to) in swaps {
        assert!(check(kind, &|b| swap(b, name, from, to)), "{kind}: {from}");
    }
}

/// 照 Excel 自己写的样子：引用是隐藏名称，没有缓存、没有系列名、没有分类。
fn native() -> Vec<u8> {
    let (out, _) = done(&book(), add("waterfall"));
    let xml = part(&out, EX);
    let data = xml.find("<cx:chartData>").unwrap()..xml.find("</cx:chartData>").unwrap();
    let mut new = xml.clone();
    new.replace_range(
        data,
        "<cx:chartData><cx:data id=\"0\"><cx:strDim type=\"cat\"><cx:f>_xlchart.v1.0</cx:f></cx:strDim><cx:numDim type=\"val\"><cx:f>_xlchart.v1.2</cx:f></cx:numDim></cx:data>",
    );
    let new = new.replace(
        "<cx:subtotals/>",
        "<cx:subtotals><cx:idx val=\"4\"/></cx:subtotals>",
    );
    let out = with_part(&out, EX, &new);
    let wb = part(&out, "xl/workbook.xml");
    let wb = wb.replacen(
        "</sheets>",
        "</sheets><definedNames><definedName name=\"_xlchart.v1.0\" hidden=\"1\">'数 据'!$A$2:$A$6</definedName><definedName name=\"_xlchart.v1.2\" hidden=\"1\">'数 据'!$B$2:$B$6</definedName></definedNames>",
        1,
    );
    with_part(&out, "xl/workbook.xml", &wb)
}

#[test]
fn hidden_names_written_by_excel_are_followed() {
    let source = native();
    let c = &charts(&source)[0];
    assert!(c.editable);
    assert_eq!(c.series[0].categories.as_deref(), Some("'数 据'!$A$2:$A$6"));
    assert_eq!(c.series[0].values.as_deref(), Some("'数 据'!$B$2:$B$6"));
    // 只改样子：名称原样留着。
    let (one, _) = done(
        &source,
        json!({"edit": [{"sheet": "数 据", "chart": 1, "title": "改过", "subtotals": [1]}]}),
    );
    assert!(part(&one, EX).contains("_xlchart.v1.2"));
    // 换数据：原来每个点叫什么照格子读，小计跟着「期末」。
    let (two, _) = done(
        &source,
        json!({"edit": [{"sheet": "数 据", "chart": 1, "data": "A1:B6"}]}),
    );
    let xml = part(&two, EX);
    assert!(
        xml.contains("<cx:idx val=\"4\"/>") && !part(&two, "xl/workbook.xml").contains("_xlchart")
    );
}

/// 经工具调一次，交回新文件。
fn tool(source: &[u8], edits: Value) -> Vec<u8> {
    use engine_core::call::{AttachmentContent, LocalHost};
    let dir = std::env::temp_dir().join(format!(
        "engine-excel-chart-ex-{}-{}",
        std::process::id(),
        std::thread::current().name().unwrap()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("表.xlsx");
    std::fs::write(&path, source).unwrap();
    let host = LocalHost { yes: false };
    let cancel = engine_core::Cancel::new();
    let out = engine_excel::tools::call(
        "excel_chart",
        &json!({"file": path, "edits": edits}),
        &host.ctx(&cancel),
    );
    std::fs::remove_dir_all(&dir).unwrap();
    let out = out.unwrap();
    match &out
        .attachments
        .first()
        .unwrap_or_else(|| panic!("{}", out.text))
        .content
    {
        AttachmentContent::Bytes(b) => b.to_vec(),
        _ => panic!("不是字节"),
    }
}

#[test]
fn replace_crosses_between_old_and_new_kinds() {
    let source = book();
    for (from, to, data) in [
        ("column", "waterfall", "A1:B6"),
        ("waterfall", "column", "A1:B6"),
        ("funnel", "treemap", "D1:F6"),
    ] {
        let first = if from == "column" {
            "A1:B6"
        } else {
            area(from)
        };
        let (one, _) = done(
            &source,
            json!({"add": [{"sheet": "数 据", "type": from, "data": first}]}),
        );
        let out = tool(
            &one,
            json!([{"action": "replace", "sheet": "数 据", "id": 1, "chart": {"type": to, "data": data}}]),
        );
        let got = charts(&out);
        assert_eq!((got.len(), got[0].kind.as_str()), (1, to));
        assert_eq!(got[0].at, charts(&one)[0].at);
        let ex = names(&out)
            .iter()
            .filter(|n| n.contains("chartEx") && !n.contains("_rels"))
            .count();
        assert_eq!(ex, usize::from(to != "column"));
    }
}

#[test]
fn a_copied_sheet_brings_its_own_chart_parts() {
    use engine_core::call::LocalHost;
    let one = native();
    let dir =
        std::env::temp_dir().join(format!("engine-excel-chart-ex-copy-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("表.xlsx");
    std::fs::write(&path, &one).unwrap();
    let host = LocalHost { yes: false };
    let cancel = engine_core::Cancel::new();
    let out = engine_excel::tools::call(
        "excel_sheet",
        &json!({"file": path, "copy": [{"sheet": "数 据", "name": "副本"}]}),
        &host.ctx(&cancel),
    );
    std::fs::remove_dir_all(&dir).unwrap();
    let out = out.unwrap();
    let Some(a) = out.attachments.first() else {
        panic!("{}", out.text)
    };
    let engine_core::call::AttachmentContent::Bytes(bytes) = &a.content else {
        panic!("不是字节")
    };
    let got = charts(bytes);
    assert_eq!(got.len(), 2);
    assert!(got.iter().all(|c| c.kind == "waterfall" && c.editable));
    // 每张图都带着自己的样式、配色。
    for n in ["chartEx1", "chartEx2"] {
        let rels = part(bytes, &format!("xl/charts/_rels/{n}.xml.rels"));
        assert!(rels.contains("chartStyle") && rels.contains("chartColorStyle"));
    }
    assert!(got[1].series[0].values.as_deref().unwrap().contains("副本"));
    let request =
        serde_json::from_value(json!({"copy":[{"sheet":"数 据","name":"副本"}]})).unwrap();
    for (file, from, to) in [
        ("xl/workbook.xml", "副本!$B$2", "原表!$B$2"),
        ("xl/charts/chartEx2.xml", "_xlchart.v1.1", "_xlchart.v1.0"),
        ("xl/workbook.xml", "_xlchart.v1.1", "_xlchart.v1.0"),
        ("xl/workbook.xml", "_xlchart.v1.1", "_xlchart.v1.100"),
    ] {
        let broken = swap(bytes, file, from, to);
        assert!(verify::compare_sheets(&one, &broken, &request, &open()).is_err());
    }
    let (deleted, _) = done(bytes, json!({"delete":[{"sheet":"副本","chart":1}]}));
    assert_eq!(
        charts(&deleted)[0].series[0].values,
        charts(&one)[0].series[0].values
    );
    assert!(!part(&deleted, "xl/workbook.xml").contains("副本!"));
}

/// 写七种图各一份，另有一份带样子的、一份换过数据的，给真机验收：
/// `ENGINE_CHARTEX_OUT=<文件夹> cargo test -p engine-excel --features samples --test chart_ex -- --ignored`
#[test]
#[ignore = "写真机验收用的文件"]
fn write_files_for_office() {
    let dir = std::path::PathBuf::from(std::env::var("ENGINE_CHARTEX_OUT").unwrap());
    std::fs::create_dir_all(&dir).unwrap();
    let source = book();
    for kind in KINDS {
        std::fs::write(dir.join(format!("{kind}.xlsx")), done(&source, add(kind)).0).unwrap();
    }
    let (styled, _) = done(
        &source,
        json!({"add": [
            {"sheet": "数 据", "type": "waterfall", "data": "A1:B6", "title": "小计 & 轴", "subtotals": [1, 5],
                "axes": {"value": {"title": "万元", "number_format": "0.0"}, "category": {"title": "项目"}},
                "series": [{"index": 1, "color": "accent3", "data_labels": {"position": "outside_end", "number_format": "0"}}], "legend": "bottom"},
            {"sheet": "数 据", "type": "histogram", "data": "H1:H21", "title": "宽 10，两头溢出",
                "binning": {"size": 10, "closed": "left", "underflow": 5, "overflow": 50}},
            {"sheet": "数 据", "type": "histogram", "data": "H1:H21", "title": "分 4 箱", "binning": {"count": 4}},
            {"sheet": "数 据", "type": "pareto", "data": "A1:B3", "title": "按类别",
                "axes": {"secondary": {"title": "累计"}}},
            {"sheet": "数 据", "type": "box_whisker", "data": "J1:L6", "title": "平均线、含中位数", "legend": "right",
                "series": [{"index": 1, "color": "#C00000", "box_whisker": {"mean_line": true, "inner_points": true, "quartile": "inclusive"}}]},
            {"sheet": "数 据", "type": "sunburst", "data": "D1:F6", "title": "标签带值",
                "data_labels": {"show": ["category", "value"]}},
            {"sheet": "数 据", "type": "column", "data": "A1:B6", "title": "普通图"}]}),
    );
    std::fs::write(dir.join("styled.xlsx"), &styled).unwrap();
    let (edited, _) = done(
        &styled,
        json!({"edit": [
            {"sheet": "数 据", "chart": 1, "data": "A1:B6", "title": "换过数据", "series": [{"index": 1, "rename": "净额"}]},
            {"sheet": "数 据", "chart": 2, "binning": {"auto": true}, "title": "改回自动"}],
            "delete": [{"sheet": "数 据", "chart": 3}]}),
    );
    std::fs::write(dir.join("edited.xlsx"), edited).unwrap();
}

/// Excel 自己存的文件（`ENGINE_CHARTEX_NATIVE` 指一份 .xlsx）：第一张新式图表改样子、标小计、换成同一块数据、删，
/// 每样都要核对得过。只打印做成没有，不打印内容。
#[test]
#[ignore = "要 Excel 存的真实文件"]
fn native_files_survive_every_edit() {
    let source = std::fs::read(std::env::var("ENGINE_CHARTEX_NATIVE").unwrap()).unwrap();
    let c = charts(&source)
        .into_iter()
        .find(|c| c.chart_ex)
        .expect("里面没有新式图表");
    assert!(c.editable, "读不懂");
    let at = |mut v: Value| {
        v["sheet"] = json!(c.sheet);
        v["chart"] = json!(c.chart);
        json!({ "edit": [v] })
    };
    let (one, _) = done(
        &source,
        at(json!({"title": "改过的标题", "legend": "bottom"})),
    );
    assert_eq!(
        charts(&one)[c.chart as usize - 1].title.as_deref(),
        Some("改过的标题")
    );
    if c.kind == "waterfall" {
        done(&source, at(json!({"subtotals": [1]})));
        done(&one, at(json!({"subtotals": []})));
    }
    done(
        &source,
        json!({"delete": [{"sheet": c.sheet, "chart": c.chart}]}),
    );
    println!("改样子、小计、删：都过");
}

#[test]
fn the_tool_names_the_wrong_key_inside_open_objects() {
    use engine_core::call::LocalHost;
    let dir =
        std::env::temp_dir().join(format!("engine-excel-chart-ex-key-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("表.xlsx");
    std::fs::write(&path, book()).unwrap();
    let host = LocalHost { yes: false };
    let cancel = engine_core::Cancel::new();
    for (extra, word) in [
        (json!({"binning": {"width": 5}}), "width"),
        (json!({"binning": {"underflow": "少"}}), "underflow"),
        (
            json!({"series": [{"name": "#1", "box_whisker": {"mean": true}}]}),
            "mean",
        ),
        (json!({"subtotals": [0]}), "从 1 数"),
    ] {
        let mut chart = json!({"type": "histogram", "data": "H1:H21"});
        for (k, v) in extra.as_object().unwrap() {
            chart[k] = v.clone();
        }
        if extra.get("subtotals").is_some() {
            chart["type"] = json!("waterfall");
            chart["data"] = json!("A1:B6");
        }
        let out = engine_excel::tools::call(
            "excel_chart",
            &json!({"file": path, "edits": [{"action": "add", "sheet": "数 据", "chart": chart}]}),
            &host.ctx(&cancel),
        );
        let said = match out {
            Ok(o) => {
                assert!(o.attachments.is_empty(), "{extra}");
                o.text
            }
            Err(e) => format!("{}{}", e.message, e.hint),
        };
        assert!(said.contains(word), "{extra}: {said}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn several_new_style_charts_in_one_batch() {
    let one = |kind: &str| json!({"sheet": "数 据", "type": kind, "data": area(kind)});
    let (out, _) = done(
        &book(),
        json!({"add": [one("waterfall"), one("waterfall"), one("histogram"),
            {"sheet": "数 据", "type": "column", "data": "A1:B6"}, one("funnel")]}),
    );
    let kinds: Vec<String> = charts(&out).into_iter().map(|c| c.kind).collect();
    assert_eq!(
        kinds,
        ["waterfall", "waterfall", "histogram", "column", "funnel"]
    );
    // 再加、改一张、删一张，别的不动。
    let (out, _) = done(
        &out,
        json!({"add": [one("treemap")], "edit": [{"sheet": "数 据", "chart": 2, "title": "第二张"}],
            "delete": [{"sheet": "数 据", "chart": 1}]}),
    );
    let got = charts(&out);
    assert_eq!(got.len(), 5);
    assert_eq!(got[0].title.as_deref(), Some("第二张"));
}

#[test]
fn recolor_existing_labels() {
    let (src, _) = done(&book(), add("treemap"));
    let (new, _) = done(
        &src,
        json!({"edit":[{"sheet":"数 据","chart":1,"series":[{"index":1,"color":"#FFFFCC"}]}]}),
    );
    assert!(part(&new, EX).contains("404040"));
}

#[test]
#[ignore = "用 Excel 另存的文件生成验收稿"]
fn native_round2() {
    use engine_excel::edit::{AddCols, DeleteCols};
    use engine_excel::sheets::{self, SheetEdit};
    let out = std::path::PathBuf::from(std::env::var("ENGINE_CHARTEX_OUT").unwrap());
    for kind in ["waterfall", "funnel", "treemap", "styled"] {
        let src = std::fs::read(
            std::path::Path::new(&std::env::var("ENGINE_CHARTEX_IN").unwrap())
                .join(format!("{kind}.xlsx")),
        )
        .unwrap();
        let all = charts(&src);
        let c = &all[0];
        assert!(c.editable && c.series[0].values.as_deref().unwrap().contains('!'));
        let sheet = &c.sheet;
        let save =
            |op: &str, b: &[u8]| std::fs::write(out.join(format!("{kind}-{op}.xlsx")), b).unwrap();
        let region = if matches!(c.kind.as_str(), "sunburst" | "treemap") {
            "D1:F5"
        } else if c.kind == "funnel" {
            "A1:B5"
        } else {
            "A1:B6"
        };
        let (style, _) = done(
            &src,
            json!({"edit":[{"sheet":sheet,"chart":1,"title":"修改标题"}]}),
        );
        save("edit", &style);
        let (new, _) = done(
            &src,
            json!({"edit":[{"sheet":sheet,"chart":1,"data":region}]}),
        );
        save("data", &new);
        let (del, _) = done(&src, json!({"delete":[{"sheet":sheet,"chart":1}]}));
        save("delete", &del);
        let rep = tool(
            &src,
            json!([{"action":"replace","sheet":sheet,"id":1,"chart":{"type":"column","data":"A1:B6"}}]),
        );
        save("replace", &rep);
        for (op, params) in [
            ("copy", json!({"copy":[{"sheet":sheet,"name":"副本"}]})),
            ("rename", json!({"rename":[{"sheet":sheet,"to":"新表"}]})),
        ] {
            let r = sheets::edit(
                &src,
                &open(),
                &serde_json::from_value::<SheetEdit>(params).unwrap(),
            )
            .unwrap();
            let b = r.bytes.unwrap_or_else(|| panic!("{:?}", r.rejected));
            let got = charts(&b);
            assert_eq!(
                got.len(),
                if op == "copy" {
                    2 * all.len()
                } else {
                    all.len()
                }
            );
            let dest = if op == "copy" { "副本" } else { "新表" };
            for chart in got.iter().filter(|g| g.sheet == dest) {
                assert!(chart.series[0].values.as_deref().unwrap().contains(dest));
            }
            save(op, &b);
        }
        let plus = edit(
            &src,
            &open(),
            &Edit {
                add_rows: vec![AddRows {
                    sheet: sheet.clone(),
                    after: 0,
                    rows: vec![vec!["新增".into()]],
                }],
                add_cols: vec![AddCols {
                    sheet: sheet.clone(),
                    after: String::new(),
                    cols: vec![vec!["新增".into()]],
                    from_row: 1,
                }],
                ..Edit::default()
            },
        )
        .unwrap();
        let b = plus.bytes.unwrap_or_else(|| panic!("{:?}", plus.rejected));
        assert_ne!(charts(&b)[0].series[0].values, c.series[0].values);
        save("insert", &b);
        let minus = edit(
            &b,
            &open(),
            &Edit {
                delete_rows: vec![DeleteRows {
                    sheet: sheet.clone(),
                    rows: vec![1],
                }],
                delete_cols: vec![DeleteCols {
                    sheet: sheet.clone(),
                    cols: vec!["A".into()],
                }],
                ..Edit::default()
            },
        )
        .unwrap();
        let b = minus
            .bytes
            .unwrap_or_else(|| panic!("{:?}", minus.rejected));
        assert_eq!(charts(&b)[0].series[0].values, c.series[0].values);
        save("remove", &b);
    }
}

#[test]
fn shared_name_survives() {
    let source = swap(
        &native(),
        "xl/worksheets/sheet1.xml",
        "</sheetData>",
        "<row r=\"25\"><c r=\"A25\"><f>SUM(_xlchart.v1.0)</f></c></row></sheetData>",
    );
    let gone = json!({"delete":[{"sheet":"数 据","chart":1}]});
    let (out, _) = done(&source, gone.clone());
    let wb = part(&out, "xl/workbook.xml");
    let start = wb.find("<definedName ").unwrap();
    let end = wb.find("</definedName>").unwrap() + "</definedName>".len();
    let bad = with_part(&out, "xl/workbook.xml", &wb.replace(&wb[start..end], ""));
    assert!(verify::charts(&source, &bad, &req(gone.clone()), &open()).is_err());
    assert!(wb.contains("_xlchart.v1.0"));
    let other = swap(
        &native(),
        "xl/workbook.xml",
        "</definedNames>",
        r#"<definedName name="Total">SUM(_XLCHART.V1.2)</definedName></definedNames>"#,
    );
    let (out, _) = done(&other, gone);
    assert!(part(&out, "xl/workbook.xml").contains("_xlchart.v1.2"));
}

#[test]
fn requires_matches_kind() {
    let (one, _) = done(&book(), add("funnel"));
    let out = tool(
        &one,
        json!([{"action":"replace","sheet":"数 据","id":1,"chart":{"type":"waterfall","data":"A1:B6"}}]),
    );
    let drawing = "xl/drawings/drawing1.xml";
    let xml = part(&out, drawing);
    assert!(xml.contains("Requires=\"cx1\""));
    let back = tool(
        &out,
        json!([{"action":"replace","sheet":"数 据","id":1,"chart":{"type":"funnel","data":"A1:B6"}}]),
    );
    assert!(part(&back, drawing).contains("Requires=\"cx2\""));
}

#[test]
fn level_budget() {
    let (one, _) = done(&book(), add("waterfall"));
    let mut xml = part(&one, EX);
    let start = xml.find("<cx:lvl").unwrap();
    let end = xml.find("</cx:strDim>").unwrap();
    xml.replace_range(start..end, &"<cx:lvl ptCount=\"32000\"/>".repeat(7));
    assert!(engine_excel::chart::part::read(&xml).is_err());
}

#[test]
fn folded_boxes() {
    let (one, _) = done(
        &book(),
        json!({"add":[{"sheet":"数 据","type":"box_whisker","data":"J1:L6","series":[{"index":1,"color":"accent3"}]}]}),
    );
    let one = swap(&one, EX, "甲", "EAST");
    let one = swap(&one, EX, "乙", "WEST");
    let one = swap(&one, "xl/worksheets/sheet1.xml", "甲", "west");
    let one = swap(&one, "xl/worksheets/sheet1.xml", "乙", "east");
    let two = tool(
        &one,
        json!([{"action":"set_data","sheet":"数 据","id":1,"chart":{"data":"J1:L6"}}]),
    );
    let xml = part(&two, EX);
    let first = xml.find("<cx:series ").unwrap();
    let second = xml[first..].find("</cx:series>").unwrap() + first;
    assert!(!xml[first..second].contains("accent3") && xml[second..].contains("accent3"));
}

#[test]
fn missing_categories() {
    use engine_excel::chart::part::{Data, set_data};
    let (one, _) = done(
        &book(),
        json!({"add":[{"sheet":"数 据","type":"waterfall","data":"A1:B6","subtotals":[2]}]}),
    );
    let mut xml = part(&one, EX);
    xml.replace_range(
        xml.find("<cx:lvl").unwrap()..xml.find("</cx:strDim>").unwrap(),
        "",
    );
    let data = Data::parse(
        &[
            vec!["类".into(), "值".into()],
            vec!["甲".into(), "1".into()],
            vec!["乙".into(), "2".into()],
        ],
        "waterfall",
    )
    .unwrap();
    assert!(set_data(&xml, None, &data, None).is_err());
}

#[test]
fn native_column() {
    tool(
        &native(),
        json!([{"action":"replace","sheet":"数 据","id":1,"chart":{"type":"column","data":"A1:B6"}}]),
    );
}

#[test]
fn numbered_box() {
    let src = swap(&book(), "xl/worksheets/sheet1.xml", "乙", "#1");
    done(
        &src,
        json!({"add":[{"sheet":"数 据","type":"box_whisker","data":"J1:L6","series":[{"index":1,"rename":"North"}]}]}),
    );
}

#[test]
fn percent_title() {
    let sheet = "xl/worksheets/sheet1.xml";
    let xml = part(&book(), sheet);
    let at = xml.find("<c r=\"B1\"").unwrap();
    let src = swap(
        &book(),
        sheet,
        &xml[at..at + xml[at..].find("</c>").unwrap() + 4],
        r#"<c r="B1" s="0"><v>0.25</v></c>"#,
    );
    let src = swap(&src, "xl/styles.xml", r#"numFmtId="0""#, r#"numFmtId="9""#);
    let (out, _) = done(&src, add("waterfall"));
    assert!(part(&out, EX).contains("25%"));
}

#[test]
fn shared_bytes() {
    let (one, _) = done(&book(), add("waterfall"));
    let xml = part(&one, EX).replace("期初", &"x".repeat(1024 * 1024));
    let series = &xml[xml.find("<cx:series ").unwrap()..xml.find("</cx:series>").unwrap() + 12];
    assert!(engine_excel::chart::part::read(&xml.replace(series, &series.repeat(36))).is_err());
}

#[test]
fn paired_choices() {
    let draw = "xl/drawings/drawing1.xml";
    for (first_kind, second_kind) in [
        ("waterfall", "waterfall"),
        ("column", "waterfall"),
        ("waterfall", "column"),
    ] {
        let (src, _) = done(
            &book(),
            json!({"add":[{"sheet":"数 据","type":first_kind,"data":"A1:B6"},{"sheet":"数 据","type":second_kind,"data":"A1:B6"}]}),
        );
        let mut xml = part(&src, draw);
        let first = xml
            .find(if first_kind == "column" {
                "<xdr:graphicFrame"
            } else {
                "<mc:AlternateContent"
            })
            .unwrap();
        let end = if second_kind == "column" {
            xml.rfind("</xdr:graphicFrame>").unwrap() + 19
        } else {
            xml.rfind("</mc:AlternateContent>").unwrap() + 22
        };
        let second = xml
            .rfind(if second_kind == "column" {
                "<xdr:graphicFrame"
            } else {
                "<mc:AlternateContent"
            })
            .unwrap();
        let frames = format!(
            "<xdr:grpSp><xdr:nvGrpSpPr/><xdr:grpSpPr/>{}{}</xdr:grpSp>",
            &xml[first..xml.find("<xdr:clientData").unwrap()],
            &xml[second..end]
        );
        xml.replace_range(first..end, &frames);
        let src = with_part(&src, draw, &xml);
        let mut edits = json!([{"action":"replace","sheet":"数 据","id":2,"chart":{"type":"treemap","data":"D1:F6"}}]);
        if first_kind == second_kind {
            edits
                .as_array_mut()
                .unwrap()
                .push(json!({"action":"delete","sheet":"数 据","id":1}));
        }
        if second_kind == "column" {
            edits.as_array_mut().unwrap().push(json!({"action":"replace","sheet":"数 据","id":1,"chart":{"type":"funnel","data":"A1:B6"}}));
        }
        tool(&src, edits);
    }
}

#[test]
fn hidden_categories() {
    let (one, _) = done(
        &book(),
        json!({"add":[{"sheet":"数 据","type":"box_whisker","data":"J1:L6"}]}),
    );
    let xml = part(&one, EX);
    let at = xml.rfind("<cx:series ").unwrap();
    let src = with_part(
        &one,
        EX,
        &format!(
            "{}{}",
            &xml[..at],
            xml[at..].replacen("<cx:series ", r#"<cx:series hidden="1" "#, 1)
        ),
    );
    let xml = part(&src, EX);
    let at = xml.rfind("<cx:data ").unwrap();
    let src = with_part(
        &src,
        EX,
        &format!(
            "{}{}",
            &xml[..at],
            xml[at..].replace("$J$", "$D$").replace("$L$", "$F$")
        ),
    );
    let ask = json!({"edit":[{"sheet":"数 据","chart":1,"data":"J1:K6"}]});
    let (out, _) = done(&src, ask.clone());
    let bad = swap(&out, EX, "$D$", "$E$");
    assert!(verify::charts(&src, &bad, &req(ask), &open()).is_err());
}

#[test]
fn shared_hidden_category_name() {
    let (one, _) = done(
        &book(),
        json!({"add":[{"sheet":"数 据","type":"box_whisker","data":"J1:L6"}]}),
    );
    let mut xml = part(&one, EX);
    let at = xml.rfind("<cx:series ").unwrap();
    xml.insert_str(at + 11, " hidden=\"1\"");
    let xml = xml.replace("'数 据'!$J$2:$J$6", "_xlchart.v1.0");
    assert_eq!(xml.matches("_xlchart.v1.0").count(), 2);
    let src = with_part(&one, EX, &xml);
    let src = swap(
        &src,
        "xl/workbook.xml",
        "</sheets>",
        r#"</sheets><definedNames><definedName name="_xlchart.v1.0" hidden="1">'数 据'!$J$2:$J$6</definedName></definedNames>"#,
    );
    let ask = json!({"edit":[{"sheet":"数 据","chart":1,"data":"J1:K6"}]});
    let (out, _) = done(&src, ask.clone());
    let bad = swap(&out, EX, "$L$", "$K$");
    assert!(verify::charts(&src, &bad, &req(ask), &open()).is_err());
}

#[test]
fn unrelated_spaced_sheet() {
    let src = create(
        &[
            NewSheet {
                name: "数 据".into(),
                rows: (0..6)
                    .map(|i| vec![format!("项{i}"), i.to_string()])
                    .collect(),
            },
            NewSheet {
                name: "历史".into(),
                rows: vec![vec!["1".into()]],
            },
        ],
        None,
    )
    .unwrap()
    .bytes
    .unwrap();
    let src = swap(&src, "xl/workbook.xml", "历史", "历史 ");
    let ask = add("waterfall");
    done(&src, ask);
}

#[test]
fn escaped_shared_cache() {
    let (one, _) = done(&book(), add("waterfall"));
    let xml = part(&one, EX).replace("期初", &"&amp;".repeat(220_000));
    let series = &xml[xml.find("<cx:series ").unwrap()
        ..xml.find("</cx:series>").unwrap() + "</cx:series>".len()];
    let many = xml.replace(series, &series.repeat(32));
    assert!(engine_excel::chart::part::read(&many).is_ok());
    let too_big = many.replace("&amp;".repeat(220_000).as_str(), &"名".repeat(350_000));
    assert!(engine_excel::chart::part::read(&too_big).is_err());
}

#[test]
fn chart_display_cells() {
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
        let mut src = book();
        if value == "1904" {
            src = swap(
                &src,
                "xl/workbook.xml",
                "<sheets>",
                r#"<workbookPr date1904="1"/><sheets>"#,
            );
        }
        let sheet = "xl/worksheets/sheet1.xml";
        let mut xml = part(&src, sheet);
        for addr in ["B1", "A2"] {
            let start = xml.find(&format!(r#"<c r="{addr}""#)).unwrap();
            let end = start + xml[start..].find("</c>").unwrap() + 4;
            let body = match value {
                "bool" => r#"t="b"><v>1</v>"#.into(),
                "error" => r#"t="e"><v>#DIV/0!</v>"#.into(),
                "formula" => "><f>40+2</f><v>42</v>".into(),
                "1904" => "><v>44835</v>".into(),
                _ => format!("><v>{value}</v>"),
            };
            xml.replace_range(start..end, &format!(r#"<c r="{addr}" s="0"{body}</c>"#));
        }
        let src = with_part(&src, sheet, &xml);
        let src = swap(
            &src,
            "xl/styles.xml",
            r#"numFmtId="0""#,
            &format!(r#"numFmtId="{fmt}""#),
        );
        let src = if fmt == 167 {
            swap(
                &src,
                "xl/styles.xml",
                "<fonts ",
                r#"<numFmts count="1"><numFmt numFmtId="167" formatCode="000.000"/></numFmts><fonts "#,
            )
        } else {
            src
        };
        let ask = add("waterfall");
        let (out, _) = done(&src, ask.clone());
        let xml = part(&out, EX);
        assert!(
            xml.matches(&format!(">{expected}<")).count() >= 2,
            "{value} {xml}"
        );
        let bad = with_part(
            &out,
            EX,
            &xml.replacen(&format!(">{expected}<"), ">wrong<", 1),
        );
        assert!(verify::charts(&src, &bad, &req(ask), &open()).is_err());
    }
}

/// 旧图的分类引用太大或已经断了：没有单点设置就照样能换数据。
#[test]
fn unreadable_old_categories() {
    let source = native();
    let plain = part(&source, EX).replace(
        "<cx:subtotals><cx:idx val=\"4\"/></cx:subtotals>",
        "<cx:subtotals/>",
    );
    let source = with_part(&source, EX, &plain);
    let wb = part(&source, "xl/workbook.xml");
    for area in ["'数 据'!$A$1:$XFD$1048576", "'数 据'!#REF!"] {
        let wb = wb.replace("'数 据'!$A$2:$A$6", area);
        assert!(wb.contains(area));
        done(
            &with_part(&source, "xl/workbook.xml", &wb),
            json!({"edit": [{"sheet": "数 据", "chart": 1, "data": "A1:B6"}]}),
        );
    }
}
