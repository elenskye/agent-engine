//! 给别的引擎用的图表接口（`chart::part`）：新建、只改样子、换数据、读，和独立核对 `verify::chart_part`。不开 Excel。
#![cfg(feature = "samples")]

mod common;
use common::zip::{names, part, part_text, swapped};
use engine_excel::chart::part::{
    Data, Info, Look, Part, SeriesInfo, Stop, Style, create, edit, read, set_data,
};
use engine_excel::edit::Edit;
use engine_excel::table::{TableRequest, table};
use engine_excel::{Book, Cancel, Error, Open, Value, verify};
use serde_json::json;

type Rows<'a> = &'a [&'a [&'a str]];

const TWO: Rows = &[
    &["地区", "收入", "成本"],
    &["华北", "12.5", "8"],
    &["华东", "20", "11.25"],
    &["华南", "-3", ""],
];
const ONE: Rows = &[&["", "占比"], &["甲", "40"], &["乙", "35"], &["丙", "25"]];
const DOTS: Rows = &[&["x", "y"], &["1", "2"], &["2.5", "4"], &["4", "3"]];

fn strings(rows: Rows) -> Vec<Vec<String>> {
    rows.iter()
        .map(|r| r.iter().map(|c| c.to_string()).collect())
        .collect()
}

fn data(kind: &str, rows: Rows) -> Data {
    Data::parse(&strings(rows), kind).unwrap()
}

fn look(v: serde_json::Value) -> Look {
    serde_json::from_value(v).unwrap()
}

/// 每一份写出来的都过一遍：核对、读得出来、能改的说能改。
fn sound(p: Part) -> Part {
    verify::chart_part(&p.xml, p.workbook.as_deref()).unwrap();
    assert!(read(&p.xml).unwrap().editable);
    p
}

fn made(kind: &str, rows: Rows, v: serde_json::Value) -> Part {
    sound(create(kind, &data(kind, rows), &look(v), &Style::default(), None).unwrap())
}

fn edited(xml: &str, kind: Option<&str>, v: serde_json::Value) -> (String, Vec<String>) {
    let (xml, notes) = edit(xml, kind, &look(v)).unwrap();
    let p = sound(Part {
        xml,
        workbook: None,
        notes,
    });
    (p.xml, p.notes)
}

/// 换数据：按图现在的图型认 `rows`。
fn renewed(xml: &str, workbook: Option<&[u8]>, rows: Rows) -> Part {
    let kind = read(xml).unwrap().kind;
    sound(set_data(xml, workbook, &data(&kind, rows), None).unwrap())
}

fn refused(r: Result<Part, Stop>) -> String {
    match r {
        Err(Stop::Refused(all)) => all.join("\n"),
        other => panic!("该拒绝的没拒绝：{other:?}"),
    }
}

fn not_edited(xml: &str, kind: Option<&str>, v: serde_json::Value) -> String {
    match edit(xml, kind, &look(v)) {
        Err(Stop::Refused(all)) => all.join("\n"),
        other => panic!("该拒绝的没拒绝：{other:?}"),
    }
}

fn not_renewed(xml: &str, workbook: Option<&[u8]>, rows: Rows) -> String {
    let kind = read(xml).unwrap().kind;
    refused(set_data(xml, workbook, &data(&kind, rows), None))
}

fn series<'a>(info: &'a Info, name: &str) -> &'a SeriesInfo {
    info.series.iter().find(|s| s.name == name).unwrap()
}

#[test]
fn every_type_is_made_with_matching_references_cache_and_workbook() {
    for kind in ["column", "bar", "line", "area"] {
        let p = made(kind, TWO, json!({}));
        let info = read(&p.xml).unwrap();
        assert_eq!(info.kind, kind);
        assert_eq!(info.legend, "bottom");
        assert_eq!(info.title, None);
        assert!(!info.auto_title);
        assert_eq!(info.series.len(), 2);
        let s = series(&info, "成本");
        assert_eq!(s.name_ref.as_deref(), Some("Sheet1!$C$1"));
        assert_eq!(s.categories_ref.as_deref(), Some("Sheet1!$A$2:$A$4"));
        assert_eq!(s.values_ref.as_deref(), Some("Sheet1!$C$2:$C$4"));
        assert_eq!(s.categories, ["华北", "华东", "华南"]);
        assert_eq!(s.values, [Some(8.0), Some(11.25), None]);
        assert_eq!(s.color.as_deref(), Some("accent2"));
        assert!(s.labels.show.is_empty());
        // 颜色、字体都跟主题走
        assert!(!p.xml.contains("srgbClr"));
        assert!(p.xml.contains(r#"<a:latin typeface="+mn-lt"/>"#));
        assert!(p.xml.contains(r#"sz="1200""#));
    }
    let p = made("pie", ONE, json!({}));
    let info = read(&p.xml).unwrap();
    assert_eq!(
        (info.kind.as_str(), info.legend.as_str()),
        ("pie", "bottom")
    );
    assert!(info.axes.is_empty());
    assert!(info.series[0].labels.show.is_empty());
    let p = made("scatter", DOTS, json!({}));
    let info = read(&p.xml).unwrap();
    assert_eq!(info.legend, "none");
    assert_eq!(info.series[0].categories, ["1", "2.5", "4"]);
    assert!(p.xml.contains("<c:xVal><c:numRef>"));
}

/// 工作簿里一格的值。
fn cell(bytes: &[u8], sheet: &str, at: (u32, u32)) -> Value {
    Book::open(bytes, &Open::new("图.xlsx"))
        .unwrap()
        .sheet(sheet)
        .unwrap()
        .cell(at.0, at.1)
        .map_or(Value::Empty, |c| c.value.clone())
}

fn text(t: &str) -> Value {
    Value::Text(t.into())
}

#[test]
fn categories_that_look_like_numbers_stay_text() {
    let p = made(
        "column",
        &[
            &["年份", "2026"],
            &["2024", "1"],
            &["2026-10-01", "2.5e3"],
            &["=A1", "-0"],
            &["'引号", "4"],
            &["", "5"],
            &["01", "6"],
        ],
        json!({}),
    );
    let book = p.workbook.unwrap();
    assert_eq!(
        Book::open(&book, &Open::new("图.xlsx"))
            .unwrap()
            .sheets
            .len(),
        1
    );
    assert_eq!(cell(&book, "Sheet1", (1, 1)), text("年份"));
    assert_eq!(cell(&book, "Sheet1", (2, 1)), text("2026"));
    for (row, want) in [
        (2, "2024"),
        (3, "2026-10-01"),
        (4, "=A1"),
        (5, "'引号"),
        (7, "01"),
    ] {
        assert_eq!(cell(&book, "Sheet1", (1, row)), text(want));
    }
    assert_eq!(cell(&book, "Sheet1", (1, 6)), Value::Empty);
    assert_eq!(cell(&book, "Sheet1", (2, 3)), Value::Number(2500.0));
    assert!(p.xml.contains("<c:v>2026-10-01</c:v>"));
    // 散点图的 x 是数
    let dots = made("scatter", DOTS, json!({})).workbook.unwrap();
    assert_eq!(cell(&dots, "Sheet1", (1, 3)), Value::Number(2.5));
}

#[test]
fn data_problems_are_listed_together() {
    let bad = |kind: &str, rows: Rows| Data::parse(&strings(rows), kind).unwrap_err();
    let all = bad(
        "column",
        &[
            &["", "a", ""],
            &["x", "约 4.2", "1,234"],
            &["y", "50%"],
            &["z", "1", "3元"],
        ],
    );
    let all = all.join("\n");
    for want in [
        "第 1 行第 3 格是空的",
        "第 2 行第 2 格『约 4.2』不是数字",
        "第 2 行第 3 格『1,234』不是数字",
        "第 3 行有 2 格",
        "第 4 行第 3 格『3元』不是数字",
    ] {
        assert!(all.contains(want), "{want}\n{all}");
    }
    assert!(bad("pie", TWO).join("").contains("饼图只能有一个系列"));
    assert!(
        bad("scatter", TWO)
            .join("")
            .contains("第 2 行第 1 格『华北』不是数字")
    );
    assert!(
        bad("column", &[&["", "a"]])
            .join("")
            .contains("至少要两行两列")
    );
    assert!(
        bad("column", &[&["", "a"], &["x", ""]])
            .join("")
            .contains("一个数都没有")
    );
    assert!(bad("radar", ONE).join("").contains("type 只能是"));
    for n in ["nan", "inf", "1e999", "１２", "0x10", "1 2", "+", "."] {
        assert!(
            !bad("column", &[&["", "a"], &["x", n]]).is_empty(),
            "{n} 不该收"
        );
    }
    let tall: Vec<Vec<String>> = (0..501).map(|i| vec![i.to_string(), "1".into()]).collect();
    assert!(Data::parse(&tall, "line").unwrap_err()[0].contains("最多 500 行"));
    assert!(Data::parse(&tall[..500], "line").is_ok());
    let wide: Vec<Vec<String>> = vec![(0..65).map(|i| format!("{i}")).collect(); 2];
    assert!(Data::parse(&wide, "line").unwrap_err()[0].contains("最多 64 列"));
}

/// 最大的一份：499 个点、63 个系列，颜色各不相同。
#[test]
fn the_largest_data_fits() {
    let rows: Vec<Vec<String>> = (0..500)
        .map(|r| {
            (0..64)
                .map(|c| {
                    if r == 0 {
                        format!("列{c}")
                    } else {
                        format!("{}", r * c)
                    }
                })
                .collect()
        })
        .collect();
    let data = Data::parse(&rows, "column").unwrap();
    let p = sound(create("column", &data, &Look::default(), &Style::default(), None).unwrap());
    let info = read(&p.xml).unwrap();
    assert_eq!((info.series.len(), info.series[62].values.len()), (63, 499));
    assert!(info.complete);
    let p = sound(set_data(&p.xml, p.workbook.as_deref(), &data, None).unwrap());
    assert!(p.notes.is_empty(), "{:?}", p.notes);
}

#[test]
fn a_combination_with_everything_set() {
    let p = made(
        "column",
        TWO,
        json!({
            "title": "收入 & 成本",
            "legend": "right",
            "axes": [
                {"axis": "category", "title": "地区"},
                {"axis": "value", "title": "万元", "number_format": "#,##0"},
                {"axis": "secondary", "title": "次", "number_format": "0.0"}
            ],
            "series": [
                {"name": "成本", "type": "line", "secondary": true, "color": "#ff0000"},
                {"name": "收入", "color": "text1"}
            ],
            "labels": [{"show": ["value"]}, {"series": "成本", "position": "above", "number_format": "0"}]
        }),
    );
    let info = read(&p.xml).unwrap();
    assert_eq!(info.kind, "combo");
    assert_eq!(info.kinds, ["column", "line"]);
    assert_eq!(info.title.as_deref(), Some("收入 & 成本"));
    let cost = series(&info, "成本");
    assert_eq!((cost.kind.as_str(), cost.secondary), ("line", true));
    assert_eq!(cost.color.as_deref(), Some("#FF0000"));
    assert_eq!(cost.labels.position.as_deref(), Some("above"));
    assert_eq!(cost.labels.number_format.as_deref(), Some("0"));
    let income = series(&info, "收入");
    assert_eq!(income.color.as_deref(), Some("text1"));
    assert_eq!(income.labels.show, ["value"]);
    assert_eq!(income.labels.position, None);
    let axis = |n: &str| info.axes.iter().find(|a| a.axis == n).unwrap();
    assert_eq!(axis("category").title.as_deref(), Some("地区"));
    assert_eq!(axis("value").number_format.as_deref(), Some("#,##0"));
    assert_eq!(axis("secondary").title.as_deref(), Some("次"));
    assert!(p.xml.contains(r#"<c:crosses val="max"/>"#));
    // 标题大两磅、不粗
    assert!(p.xml.contains(r#"sz="1400" b="0""#));
}

#[test]
fn what_cannot_be_made_is_refused() {
    let no = |kind: &str, rows: Rows, v: serde_json::Value| {
        refused(create(
            kind,
            &data(kind, rows),
            &look(v),
            &Style::default(),
            None,
        ))
    };
    let two = |v| no("column", TWO, v);
    assert!(
        no(
            "pie",
            ONE,
            json!({"axes": [{"axis": "value", "title": "x"}]})
        )
        .contains("饼图没有坐标轴")
    );
    assert!(
        no(
            "pie",
            ONE,
            json!({"series": [{"name": "占比", "color": "accent3"}]})
        )
        .contains("饼图每块一种颜色")
    );
    assert!(
        two(json!({"axes": [{"axis": "secondary", "title": "x"}]})).contains("没有系列走次坐标轴")
    );
    assert!(
        two(json!({"axes": [{"axis": "value"}, {"axis": "value", "title": "x"}]}))
            .contains("value 写了两条")
    );
    assert!(
        two(json!({"labels": [{"show": ["value"]}, {"show": []}]}))
            .contains("整张图的标签写了两条")
    );
    assert!(
        two(
            json!({"labels": [{"series": "收入", "show": ["value"]}, {"series": "#1", "show": []}]})
        )
        .contains("写了两条")
    );
    assert!(two(json!({"labels": [{"show": ["percent"]}]})).contains("系列「收入」"));
    assert!(
        two(json!({"series": [{"name": "利润", "color": "accent1"}]}))
            .contains("有：「收入」、「成本」")
    );
    assert!(two(json!({"series": [{"name": "收入", "color": "accent7"}]})).contains("accent7"));
    assert!(two(json!({"series": [{"name": "收入", "type": "pie"}]})).contains("type 只能是"));
    assert!(two(json!({"legend": "middle"})).contains("middle"));
    // 毛病一次列全
    let all = two(
        json!({"legend": "x", "series": [{"name": "无", "color": "accent1"}], "axes": [{"axis": "y"}]}),
    );
    assert_eq!(all.lines().count(), 3, "{all}");
    assert!(serde_json::from_value::<Look>(json!({"colour": "x"})).is_err());

    let cancel = Cancel::new();
    cancel.cancel();
    assert_eq!(
        create(
            "column",
            &data("column", TWO),
            &Look::default(),
            &Style::default(),
            Some(&cancel)
        ),
        Err(Stop::Engine(Error::Cancelled))
    );
}

#[test]
fn edit_changes_only_what_is_written() {
    let p = made(
        "column",
        TWO,
        json!({"title": "原题", "labels": [{"show": ["value", "category"], "number_format": "0.0"}]}),
    );
    // 什么都没写：一个字节不动
    assert_eq!(edited(&p.xml, None, json!({})).0, p.xml);
    let (x, _) = edited(&p.xml, None, json!({"labels": [{"number_format": "0%"}]}));
    let info = read(&x).unwrap();
    for s in &info.series {
        assert_eq!(s.labels.show, ["value", "category"]);
        assert_eq!(s.labels.number_format.as_deref(), Some("0%"));
    }
    let (x, _) = edited(&x, None, json!({"labels": [{"number_format": ""}]}));
    assert_eq!(read(&x).unwrap().series[0].labels.number_format, None);
    let (x, _) = edited(
        &x,
        None,
        json!({"labels": [{"series": "收入", "show": []}]}),
    );
    let info = read(&x).unwrap();
    assert!(info.series[0].labels.show.is_empty());
    assert_eq!(info.series[1].labels.show, ["value", "category"]);

    let (x, _) = edited(&p.xml, None, json!({"title": "", "legend": "none"}));
    let info = read(&x).unwrap();
    assert_eq!((info.title, info.legend.as_str()), (None, "none"));
    let (x, _) = edited(
        &p.xml,
        None,
        json!({"axes": [{"axis": "value", "number_format": "0.0"}]}),
    );
    let (back, _) = edited(
        &x,
        None,
        json!({"axes": [{"axis": "value", "number_format": ""}]}),
    );
    assert_eq!(
        read(&x).unwrap().axes[1].number_format.as_deref(),
        Some("0.0")
    );
    assert_eq!(read(&back).unwrap().axes[1].number_format, None);

    // 颜色：主题色、RGB、恢复默认
    let (x, _) = edited(
        &p.xml,
        None,
        json!({"series": [{"name": "收入", "color": "#00aa11"}]}),
    );
    assert_eq!(
        series(&read(&x).unwrap(), "收入").color.as_deref(),
        Some("#00AA11")
    );
    let (x, _) = edited(&x, None, json!({"series": [{"name": "收入", "color": ""}]}));
    assert_eq!(series(&read(&x).unwrap(), "收入").color, None);
}

#[test]
fn edit_retypes_within_the_rules() {
    let p = made(
        "column",
        TWO,
        json!({"series": [{"name": "收入", "color": "#112233"}]}),
    );
    for kind in ["bar", "line", "area", "column"] {
        let (x, _) = edited(&p.xml, Some(kind), json!({}));
        let info = read(&x).unwrap();
        assert_eq!(info.kind, kind);
        // 换了图型，系列自己的颜色还在
        assert_eq!(
            series(&info, "收入").color.as_deref(),
            Some("#112233"),
            "{kind}"
        );
        let (back, _) = edited(&x, Some("column"), json!({}));
        assert_eq!(
            series(&read(&back).unwrap(), "收入").color.as_deref(),
            Some("#112233")
        );
    }
    assert!(not_edited(&p.xml, Some("pie"), json!({})).contains("饼图只能有一个系列"));
    assert!(not_edited(&p.xml, Some("scatter"), json!({})).contains("replace"));
    let dots = made("scatter", DOTS, json!({}));
    assert!(not_edited(&dots.xml, Some("line"), json!({})).contains("散点图不能换成别的"));

    let one = made("column", ONE, json!({}));
    let (pie, _) = edited(
        &one.xml,
        Some("pie"),
        json!({"legend": "bottom", "labels": [{"show": ["percent"]}]}),
    );
    let info = read(&pie).unwrap();
    assert_eq!(info.series[0].labels.show, ["percent"]);
    assert_eq!(pie.matches("<c:dPt>").count(), 3);
    for kind in ["column", "bar", "line", "area"] {
        let (x, _) = edited(&pie, Some(kind), json!({"labels": [{"show": []}]}));
        assert_eq!(read(&x).unwrap().kind, kind);
        assert!(!x.contains("<c:dPt>"), "{kind}");
    }

    let combo = edited(
        &p.xml,
        None,
        json!({"series": [{"name": "成本", "type": "line", "secondary": true}], "axes": [{"axis": "secondary", "title": "次"}]}),
    )
    .0;
    assert_eq!(read(&combo).unwrap().kind, "combo");
    assert!(not_edited(&combo, Some("pie"), json!({})).contains("组合图不能直接换成饼图"));
    let (x, _) = edited(
        &combo,
        None,
        json!({"series": [{"name": "成本", "type": "column", "secondary": false}]}),
    );
    let info = read(&x).unwrap();
    assert_eq!((info.kind.as_str(), info.axes.len()), ("column", 2));
}

#[test]
fn retyped_lines_use_explicit_markers_and_existing_markers_stay() {
    let marker = r#"<c:marker><c:symbol val="none"/></c:marker>"#;
    for from in ["column", "bar", "area", "pie"] {
        let p = made(from, ONE, json!({}));
        let (x, _) = edited(&p.xml, Some("line"), json!({}));
        assert_eq!(x.matches(marker).count(), 1, "{from}");
    }
    let p = made(
        "column",
        TWO,
        json!({"series":[{"name":"成本","type":"line","secondary":true}]}),
    );
    let custom = "<c:marker> <c:symbol val='diamond'/> <c:size val='8'/> </c:marker>";
    assert!(p.xml.contains(marker));
    let xml = p.xml.replace(marker, custom);
    let (x, _) = edited(
        &xml,
        None,
        json!({"series":[{"name":"收入","type":"line"},{"name":"成本","secondary":false}]}),
    );
    assert!(x.contains(custom));
    assert_eq!(x.matches(marker).count(), 1);
    let gallery = engine_excel::samples::gallery_xlsx();
    let xml = part(&gallery, "xl/charts/chart1.xml")
        .unwrap()
        .replace(marker, custom);
    let (x, _) = edited(&xml, Some("line"), json!({}));
    assert_eq!(x.matches(marker).count(), 2);
    assert!(x.contains(custom));
    let hidden = x
        .split("<c15:ser")
        .nth(1)
        .unwrap()
        .split("</c15:ser>")
        .next()
        .unwrap();
    assert!(hidden.contains(marker));
    let dots = made("scatter", DOTS, json!({}));
    let start = dots.xml.find("<c:marker>").unwrap();
    let end = start + dots.xml[start..].find("</c:marker>").unwrap() + "</c:marker>".len();
    let original = &dots.xml[start..end];
    let (x, _) = edited(&dots.xml, Some("scatter"), json!({"legend":"bottom"}));
    assert!(x.contains(original));
}

#[test]
fn label_positions_are_checked_against_the_final_type() {
    let p = made(
        "column",
        TWO,
        json!({"labels": [{"show": ["value"], "position": "outside_end"}]}),
    );
    // 柱形图的「外侧」折线图没有：写了要报，原来带着的换图型时去掉
    assert!(
        not_edited(
            &p.xml,
            Some("line"),
            json!({"labels": [{"position": "outside_end"}]})
        )
        .contains("系列「收入」")
    );
    let (x, _) = edited(&p.xml, Some("line"), json!({}));
    let info = read(&x).unwrap();
    assert_eq!(info.series[0].labels.show, ["value"]);
    assert_eq!(info.series[0].labels.position, None);
    // 堆积的柱子不能放外侧
    let stacked = p
        .xml
        .replace(
            r#"<c:grouping val="clustered"/>"#,
            r#"<c:grouping val="stacked"/>"#,
        )
        .replace(r#"<c:overlap val="-5"/>"#, r#"<c:overlap val="100"/>"#)
        .replace(r#"<c:dLblPos val="outEnd"/>"#, r#"<c:dLblPos val="ctr"/>"#);
    assert_eq!(
        read(&stacked).unwrap().series[0].grouping.as_deref(),
        Some("stacked")
    );
    assert!(
        !not_edited(
            &stacked,
            None,
            json!({"labels": [{"position": "outside_end"}]})
        )
        .is_empty()
    );
    edited(
        &stacked,
        None,
        json!({"labels": [{"position": "inside_end"}]}),
    );
}

/// 标签写在绘图元素上的（PowerPoint 常这样存）：换图型、只改格式都还在。
#[test]
fn labels_written_on_the_whole_plot_survive() {
    let p = made("column", TWO, json!({}));
    let group = r#"<c:dLbls><c:numFmt formatCode="0.0" sourceLinked="0"/><c:dLblPos val="outEnd"/><c:showLegendKey val="0"/><c:showVal val="1"/><c:showCatName val="0"/><c:showSerName val="0"/><c:showPercent val="0"/><c:showBubbleSize val="0"/></c:dLbls><c:gapWidth"#;
    let xml = p.xml.replace("<c:gapWidth", group);
    let (x, notes) = edited(&xml, Some("line"), json!({}));
    for s in read(&x).unwrap().series {
        assert_eq!(s.labels.show, ["value"]);
        assert_eq!(s.labels.number_format.as_deref(), Some("0.0"));
        assert_eq!(s.labels.position, None);
    }
    assert!(notes.iter().all(|n| !n.contains("没有带过去")), "{notes:?}");
    let (x, _) = edited(
        &xml,
        None,
        json!({"labels": [{"series": "收入", "number_format": "0"}]}),
    );
    let info = read(&x).unwrap();
    assert_eq!(info.series[0].labels.show, ["value"]);
    assert_eq!(
        info.series[0].labels.position.as_deref(),
        Some("outside_end")
    );
    assert_eq!(info.series[1].labels.number_format.as_deref(), Some("0.0"));
}

#[test]
fn series_with_the_same_name_are_picked_by_number() {
    let p = made("column", &[&["", "甲", "甲"], &["x", "1", "2"]], json!({}));
    let why = not_edited(
        &p.xml,
        None,
        json!({"series": [{"name": "甲", "color": "accent5"}]}),
    );
    assert!(why.contains("#1 或 #2"), "{why}");
    let (x, _) = edited(
        &p.xml,
        None,
        json!({"series": [{"name": "#2", "color": "accent5"}]}),
    );
    let info = read(&x).unwrap();
    assert_eq!(info.series[0].color.as_deref(), Some("accent1"));
    assert_eq!(info.series[1].color.as_deref(), Some("accent5"));
}

#[test]
fn same_shape_data_keeps_everything_else() {
    let p = made(
        "column",
        TWO,
        json!({"title": "题", "labels": [{"show": ["value"]}]}),
    );
    let new = renewed(
        &p.xml,
        p.workbook.as_deref(),
        &[
            &["地区", "收入", "成本"],
            &["华北", "1", "2"],
            &["华东", "3", "4"],
            &["华南", "5", "6"],
        ],
    );
    assert!(new.notes.is_empty(), "{:?}", new.notes);
    let (a, b) = (read(&p.xml).unwrap(), read(&new.xml).unwrap());
    assert_eq!((a.title, a.legend, a.axes), (b.title, b.legend, b.axes));
    for (x, y) in a.series.iter().zip(&b.series) {
        assert_eq!(
            (&x.color, &x.labels, &x.values_ref),
            (&y.color, &y.labels, &y.values_ref)
        );
    }
    assert_eq!(b.series[1].values, [Some(2.0), Some(4.0), Some(6.0)]);
    let book = new.workbook.unwrap();
    assert_eq!(cell(&book, "Sheet1", (3, 4)), Value::Number(6.0));
    // 换成一样的数据，图一个字节不变
    let same = renewed(&p.xml, p.workbook.as_deref(), TWO);
    assert_eq!(same.xml, p.xml);
}

#[test]
fn series_follow_their_names() {
    let look = json!({"series": [
        {"name": "收入", "color": "#111111"},
        {"name": "成本", "color": "#222222", "type": "line", "secondary": true}
    ]});
    let p = made("column", TWO, look);
    // 换了先后、多一个：按名字沿用，新的走主坐标轴、主题色
    let new = renewed(
        &p.xml,
        p.workbook.as_deref(),
        &[
            &["地区", "成本", "利润", "收入"],
            &["华北", "1", "2", "3"],
            &["西北", "4", "5", "6"],
        ],
    );
    let info = read(&new.xml).unwrap();
    let get = |n: &str| {
        let s = series(&info, n);
        (s.kind.clone(), s.secondary, s.color.clone().unwrap())
    };
    assert_eq!(get("收入"), ("column".into(), false, "#111111".into()));
    assert_eq!(get("成本"), ("line".into(), true, "#222222".into()));
    let added = get("利润");
    assert_eq!((added.0.as_str(), added.1), ("column", false));
    assert!(added.2.starts_with("accent"));
    assert_eq!(
        series(&info, "收入").values_ref.as_deref(),
        Some("Sheet1!$D$2:$D$3")
    );
    assert!(
        new.notes.iter().any(|n| n.contains("新加的系列「利润」")),
        "{:?}",
        new.notes
    );
    // 少了的行、工作簿里清空
    assert_eq!(
        cell(new.workbook.as_deref().unwrap(), "Sheet1", (1, 4)),
        Value::Empty
    );

    // 两边各剩一个：当改名
    let new = renewed(
        &p.xml,
        p.workbook.as_deref(),
        &[&["地区", "营收", "成本"], &["华北", "1", "2"]],
    );
    assert_eq!(
        series(&read(&new.xml).unwrap(), "营收").color.as_deref(),
        Some("#111111")
    );
    assert!(new.notes.iter().any(|n| n.contains("当作改名成「营收」")));

    // 两个都对不上：说不准谁是谁，都当新的，说清哪些没沿用
    let new = renewed(
        &p.xml,
        p.workbook.as_deref(),
        &[&["地区", "甲", "乙"], &["华北", "1", "2"]],
    );
    let info = read(&new.xml).unwrap();
    assert!(
        info.series
            .iter()
            .all(|s| s.kind == "column" && !s.secondary)
    );
    assert!(
        info.series
            .iter()
            .all(|s| s.color.as_deref().unwrap().starts_with("accent"))
    );
    assert_eq!(info.axes.len(), 2);
    let notes = new.notes.join("\n");
    assert!(
        notes.contains("「收入」「成本」") && notes.contains("对不上"),
        "{notes}"
    );
    assert!(notes.contains("次坐标轴一起去掉了"), "{notes}");
}

#[test]
fn the_secondary_axis_goes_with_its_last_series() {
    let p = made(
        "column",
        TWO,
        json!({"series": [{"name": "成本", "type": "line", "secondary": true}]}),
    );
    let new = renewed(
        &p.xml,
        p.workbook.as_deref(),
        &[&["", "收入"], &["华北", "1"]],
    );
    let info = read(&new.xml).unwrap();
    assert_eq!((info.kind.as_str(), info.axes.len()), ("column", 2));
    // 只剩一个系列、原来没有标题：不让 PowerPoint 自己编一个
    assert!(!info.auto_title);
    assert_eq!(
        cell(new.workbook.as_deref().unwrap(), "Sheet1", (3, 1)),
        Value::Empty
    );
    let why = not_renewed(
        &p.xml,
        p.workbook.as_deref(),
        &[&["", "成本"], &["华北", "1"]],
    );
    assert!(why.contains("次坐标轴") && why.contains("replace"), "{why}");
}

#[test]
fn single_points_follow_their_category_names() {
    let p = made("pie", ONE, json!({}));
    // 乙这块标成红的
    let red = |x: &str| {
        let at = x.find(r#"<c:dPt><c:idx val="1"/>"#).unwrap();
        let (a, b) = x.split_at(at);
        format!(
            "{a}{}",
            b.replacen(
                r#"<a:schemeClr val="accent2"/>"#,
                r#"<a:srgbClr val="FF0000"/>"#,
                1
            )
        )
    };
    let xml = red(&p.xml);
    let new = renewed(
        &xml,
        p.workbook.as_deref(),
        &[
            &["", "占比"],
            &["丁", "10"],
            &["乙", "50"],
            &["甲", "20"],
            &["戊", "20"],
        ],
    );
    let point = |x: &str, i: u32| -> String {
        let from = x.find(&format!(r#"<c:dPt><c:idx val="{i}"/>"#)).unwrap();
        x[from..from + x[from..].find("</c:dPt>").unwrap()].to_string()
    };
    assert!(point(&new.xml, 1).contains("FF0000"));
    assert!(point(&new.xml, 2).contains("accent1"));
    // 新的块给没用过的主题色
    let (a, b) = (point(&new.xml, 0), point(&new.xml, 3));
    for used in ["accent1\"", "FF0000"] {
        assert!(!a.contains(used) && !b.contains(used));
    }
    assert_ne!(a.replace("\"0\"", ""), b.replace("\"3\"", ""));
    assert_eq!(new.xml.matches("<c:dPt>").count(), 4);

    // 柱形图单独标红的一根：分类没了就去掉，说一声
    let p = made(
        "column",
        TWO,
        json!({"labels": [{"series": "收入", "show": ["value"]}]}),
    );
    let one = r#"<c:invertIfNegative val="0"/><c:dPt><c:idx val="1"/><c:invertIfNegative val="0"/><c:bubble3D val="0"/><c:spPr><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></c:spPr></c:dPt>"#;
    let xml = p.xml.replacen(r#"<c:invertIfNegative val="0"/>"#, one, 1);
    let kept = renewed(
        &xml,
        p.workbook.as_deref(),
        &[
            &["", "收入", "成本"],
            &["华东", "1", "2"],
            &["华北", "3", "4"],
        ],
    );
    assert!(kept.xml.contains(r#"<c:dPt><c:idx val="0"/>"#));
    assert!(kept.notes.is_empty(), "{:?}", kept.notes);
    let gone = renewed(
        &xml,
        p.workbook.as_deref(),
        &[&["", "收入", "成本"], &["华北", "3", "4"]],
    );
    assert!(!gone.xml.contains("<c:dPt>"));
    assert!(
        gone.notes.iter().any(|n| n.contains("分类「华东」没有了")),
        "{:?}",
        gone.notes
    );
}

#[test]
fn a_chart_without_a_workbook_gets_one() {
    let p = made("line", TWO, json!({"title": "题"}));
    let xml = p
        .xml
        .replace("Sheet1!", "'旧 表'!")
        .replace("<c:f>'旧 表'!$B$1</c:f>", "<c:f>'旧 表'!$Q$9</c:f>");
    let new = renewed(&xml, None, TWO);
    let info = read(&new.xml).unwrap();
    assert_eq!(info.series[0].name_ref.as_deref(), Some("Sheet1!$B$1"));
    assert!(new.workbook.is_some());
    // 写死的值也一样
    let lit = xml
        .replace("<c:numRef>", "<c:numLit>")
        .replace("</c:numRef>", "</c:numLit>");
    let lit = {
        // numLit 里没有 c:f、没有 numCache 那一层
        let mut x = lit;
        for r in ["'旧 表'!$B$2:$B$4", "'旧 表'!$C$2:$C$4"] {
            x = x.replace(&format!("<c:f>{r}</c:f>"), "");
        }
        x.replace("<c:numCache>", "").replace("</c:numCache>", "")
    };
    let new = renewed(&lit, None, TWO);
    assert_eq!(
        read(&new.xml).unwrap().series[1].values_ref.as_deref(),
        Some("Sheet1!$C$2:$C$4")
    );
    // 有引用却没给工作簿、图里连着一份：不编
    let linked = xml.replace(
        "</c:chartSpace>",
        r#"<c:externalData r:id="rId1"/></c:chartSpace>"#,
    );
    assert!(not_renewed(&linked, None, TWO).contains("连着工作簿"));
}

// ---------- 内嵌工作簿 ----------

fn changed(bytes: &[u8], v: serde_json::Value) -> Vec<u8> {
    let request: Edit = serde_json::from_value(v).unwrap();
    let r = engine_excel::edit::edit(bytes, &Open::new("图.xlsx"), &request).unwrap();
    assert!(r.rejected.is_empty(), "{:?}", r.rejected);
    r.bytes.unwrap()
}

const MORE: Rows = &[
    &["地区", "收入", "成本", "利润"],
    &["华北", "1", "2", "3"],
    &["华东", "4", "5", "6"],
    &["华南", "7", "8", "9"],
    &["西北", "10", "11", "12"],
];

#[test]
fn the_rest_of_the_workbook_is_left_alone() {
    let p = made("column", TWO, json!({}));
    let book = changed(
        p.workbook.as_deref().unwrap(),
        json!({"changes": [
            {"sheet": "Sheet1", "cell": "H1", "value": "说明：别动"},
            {"sheet": "Sheet1", "cell": "H2", "value": "=SUM(B2:B4)"},
            {"sheet": "Sheet1", "cell": "A9", "value": "下面的话"}
        ]}),
    );
    let new = renewed(&p.xml, Some(&book), MORE);
    let out = new.workbook.unwrap();
    assert_eq!(cell(&out, "Sheet1", (8, 1)), text("说明：别动"));
    assert_eq!(cell(&out, "Sheet1", (1, 9)), text("下面的话"));
    let b = Book::open(&out, &Open::new("图.xlsx")).unwrap();
    assert_eq!(
        b.sheet("Sheet1")
            .unwrap()
            .cell(8, 2)
            .unwrap()
            .formula
            .as_deref(),
        Some("=SUM(B2:B4)").map(|f| f.trim_start_matches('='))
    );
    assert!(part_text(&out, "xl/workbook.xml").contains("fullCalcOnLoad"));
    // 没碰的部件一字不差
    for n in names(&book) {
        if !n.contains("sheet1.xml") && !n.ends_with("workbook.xml") {
            assert_eq!(part(&book, &n), part(&out, &n), "{n}");
        }
    }
    // 会盖住旁边的：拒绝，说是哪一格
    let near = changed(
        &book,
        json!({"changes": [{"sheet": "Sheet1", "cell": "D3", "value": "x"}]}),
    );
    let why = not_renewed(&p.xml, Some(&near), MORE);
    assert!(
        why.contains("会盖住 D3") && why.contains("replace"),
        "{why}"
    );
    // 不变大就不碍事
    renewed(&p.xml, Some(&near), TWO);
}

#[test]
fn blocks_that_cannot_be_rewritten_are_refused() {
    let p = made("column", TWO, json!({}));
    let book = p.workbook.as_deref().unwrap();
    let formula = changed(
        book,
        json!({"changes": [{"sheet": "Sheet1", "cell": "B2", "value": "=1+11.5"}]}),
    );
    assert!(not_renewed(&p.xml, Some(&formula), TWO).contains("B2 是公式"));
    let merged = swapped(
        book,
        "xl/worksheets/sheet1.xml",
        "</sheetData>",
        r#"</sheetData><mergeCells count="1"><mergeCell ref="A4:A5"/></mergeCells>"#,
    );
    assert!(not_renewed(&p.xml, Some(&merged), TWO).contains("合并格"));
    let locked = swapped(
        book,
        "xl/worksheets/sheet1.xml",
        "</sheetData>",
        r#"</sheetData><sheetProtection sheet="1"/>"#,
    );
    assert!(not_renewed(&p.xml, Some(&locked), TWO).contains("保护"));
    // 工作簿里另一张图表也用这一块
    let shared = engine_excel::chart::chart(
        book,
        &Open::new("图.xlsx"),
        &serde_json::from_value(
            json!({"add": [{"sheet": "Sheet1", "type": "line", "data": "A1:B4", "at": "H2"}]}),
        )
        .unwrap(),
    )
    .unwrap();
    let shared = shared
        .bytes
        .unwrap_or_else(|| panic!("{:?}", shared.rejected));
    assert!(not_renewed(&p.xml, Some(&shared), TWO).contains("另一张图表"));

    // 引用认不出、不连续、跨表、指不到
    for (from, to, want) in [
        ("Sheet1!$C$2:$C$4", "Sheet1!$E$2:$E$4", "不是连成一块"),
        (
            "Sheet1!$C$2:$C$4",
            "(Sheet1!$C$2,Sheet1!$C$3:$C$4)",
            "认不出",
        ),
        ("Sheet1!$C$2:$C$4", "数据!$C$2:$C$4", "几张表"),
        ("Sheet1!$C$2:$C$4", "收入名称", "认不出"),
        ("Sheet1!$C$2:$C$4", "[1]Sheet1!$C$2:$C$4", "别的文件"),
    ] {
        let x = p.xml.replace(from, to);
        assert!(x != p.xml);
        let why = not_renewed(&x, Some(book), TWO);
        assert!(why.contains(want), "{to}：{why}");
    }
    let why = not_renewed(&p.xml.replace("Sheet1!", "没有!"), Some(book), TWO);
    assert!(why.contains("没有图表用的表「没有」"), "{why}");

    // 旧格式、读不懂
    assert!(not_renewed(&p.xml, Some(b"PK\x03\x04junk"), TWO).contains("读不懂"));
    assert!(not_renewed(&p.xml, Some(b""), TWO).contains("replace"));
}

/// PowerPoint 自己建的工作簿，那一块是一个表格对象：跟着变大，列名跟着表头。
#[test]
fn the_table_object_around_the_block_follows() {
    let p = made("column", TWO, json!({}));
    let request: TableRequest =
        serde_json::from_value(json!({"add_tables": [{"sheet": "Sheet1", "range": "A1:C4"}]}))
            .unwrap();
    let book = table(
        p.workbook.as_deref().unwrap(),
        &Open::new("图.xlsx"),
        &request,
    )
    .unwrap()
    .bytes
    .unwrap();
    let new = renewed(&p.xml, Some(&book), MORE);
    let out = new.workbook.unwrap();
    let t = Book::open(&out, &Open::new("图.xlsx"))
        .unwrap()
        .tables()
        .remove(0);
    assert_eq!(t.area.to_string(), "A1:D5");
    let xml = part_text(&out, "xl/tables/table1.xml");
    assert!(xml.contains(r#"<autoFilter ref="A1:D5""#), "{xml}");
    assert!(
        xml.contains(r#"<tableColumns count="4">"#) && xml.contains(r#"name="利润""#),
        "{xml}"
    );
    // 又变小、改名
    let less = renewed(&new.xml, Some(&out), &[&["地区", "营收"], &["华北", "1"]]);
    let xml = part_text(less.workbook.as_deref().unwrap(), "xl/tables/table1.xml");
    assert!(
        xml.contains(r#"ref="A1:B2""#) && xml.contains(r#"name="营收""#),
        "{xml}"
    );
    assert!(!xml.contains("利润"));
    // 表头重名，Excel 会修复：拒绝
    let why = not_renewed(
        &p.xml,
        Some(&book),
        &[&["地区", "甲", "甲"], &["华北", "1", "2"]],
    );
    assert!(why.contains("列名不能重复"), "{why}");
    // 公式按列名用着它
    let used = changed(
        &book,
        json!({"changes": [{"sheet": "Sheet1", "cell": "H1", "value": format!("=SUM({}[收入])", t.name)}]}),
    );
    assert!(not_renewed(&p.xml, Some(&used), MORE).contains("按列名用着"));
    renewed(&p.xml, Some(&used), TWO);
}

/// 横过来排的（系列一行一个）照原来的排法写。
#[test]
fn a_block_with_series_in_rows_stays_that_way() {
    let p = made("column", TWO, json!({}));
    let book = engine_excel::edit::create(
        &[engine_excel::edit::NewSheet {
            name: "Sheet1".into(),
            rows: strings(&[
                &["", "", "", ""],
                &["", "地区", "华北", "华东", "华南"],
                &["", "收入", "12.5", "20", "-3"],
                &["", "成本", "8", "11.25", ""],
            ]),
        }],
        None,
    )
    .unwrap()
    .bytes
    .unwrap();
    let xml = p
        .xml
        .replace("$A$2:$A$4", "$C$2:$E$2")
        .replace("$B$2:$B$4", "$C$3:$E$3")
        .replace("$C$2:$C$4", "$C$4:$E$4")
        .replace("$C$1<", "$B$4<")
        .replace("$B$1<", "$B$3<");
    verify::chart_part(&xml, Some(&book)).unwrap();
    let new = renewed(&xml, Some(&book), MORE);
    let info = read(&new.xml).unwrap();
    assert_eq!(
        info.series[2].values_ref.as_deref(),
        Some("Sheet1!$C$5:$F$5")
    );
    assert_eq!(
        cell(new.workbook.as_deref().unwrap(), "Sheet1", (6, 5)),
        Value::Number(12.0)
    );
}

/// 日期轴：新分类还是日期就接着是日期；写不成日期的换成普通的分类轴。
#[test]
fn date_categories_stay_dates_when_they_can() {
    let p = made("line", &[&["", "量"], &["1", "5"], &["2", "6"]], json!({}));
    // 存成日期的分类（PowerPoint 的股价、走势常见）
    let mut xml = p.xml.clone();
    let from = xml.find("<c:cat>").unwrap();
    let to = xml.find("</c:cat>").unwrap();
    xml.replace_range(
        from..to,
        r#"<c:cat><c:numRef><c:f>Sheet1!$A$2:$A$3</c:f><c:numCache><c:formatCode>yyyy/m/d</c:formatCode><c:ptCount val="2"/><c:pt idx="0"><c:v>46296</c:v></c:pt><c:pt idx="1"><c:v>46297</c:v></c:pt></c:numCache></c:numRef>"#,
    );
    let xml = xml
        .replace("<c:catAx>", "<c:dateAx>")
        .replace("</c:catAx>", "</c:dateAx>")
        .replace(r#"<c:lblAlgn val="ctr"/>"#, "")
        .replace(
            r#"<c:noMultiLvlLbl val="0"/>"#,
            r#"<c:baseTimeUnit val="days"/>"#,
        );
    assert_eq!(
        read(&xml).unwrap().series[0].categories,
        ["2026-10-01", "2026-10-02"]
    );
    let book = engine_excel::edit::create(
        &[engine_excel::edit::NewSheet {
            name: "Sheet1".into(),
            rows: strings(&[&["", "量"], &["2026-10-01", "5"], &["2026-10-02", "6"]]),
        }],
        None,
    )
    .unwrap()
    .bytes
    .unwrap();
    verify::chart_part(&xml, Some(&book)).unwrap();
    let colored = xml.replace("</c:ser>", "<c:dPt><c:idx val=\"0\"/><c:spPr><a:solidFill><a:srgbClr val=\"FF0000\"/></a:solidFill></c:spPr></c:dPt></c:ser>");
    let mixed = renewed(
        &colored,
        Some(&book),
        &[&["", "量"], &["待定", "5"], &["2026-10-01", "6"]],
    );
    assert!(mixed.xml.contains("<c:dPt><c:idx val=\"1\"/>") && mixed.xml.contains("FF0000"));
    for book in [Some(book.as_slice()), None] {
        let new = renewed(
            &xml,
            book,
            &[
                &["", "量"],
                &["2026-10-03", "5"],
                &["2026-10-05", "6"],
                &["2026-10-09", "7"],
            ],
        );
        assert!(new.xml.contains("<c:dateAx>"));
        let info = read(&new.xml).unwrap();
        assert_eq!(
            info.series[0].categories,
            ["2026-10-03", "2026-10-05", "2026-10-09"]
        );
        assert!(matches!(
            cell(new.workbook.as_deref().unwrap(), "Sheet1", (1, 4)),
            Value::Date { .. }
        ));
        let new = renewed(
            &xml,
            book,
            &[&["", "量"], &["一季度", "5"], &["2026-10-05", "6"]],
        );
        assert!(!new.xml.contains("dateAx") && new.xml.contains("<c:catAx>"));
        assert!(
            new.notes.iter().any(|n| n.contains("日期轴")),
            "{:?}",
            new.notes
        );
    }
}

#[test]
fn value_formats_and_fixed_limits() {
    let p = made("column", TWO, json!({}));
    let xml = p.xml.replace(
        "<c:formatCode>General</c:formatCode>",
        "<c:formatCode>0.0%</c:formatCode>",
    );
    // 没有工作簿的补一份：格式也带进格子，一点「编辑数据」不变样
    let new = renewed(&xml, None, TWO);
    assert_eq!(
        read(&new.xml).unwrap().series[0].value_format.as_deref(),
        Some("0.0%")
    );
    assert!(part_text(new.workbook.as_deref().unwrap(), "xl/styles.xml").contains("0.0%"));
    let at = p.xml.find("<c:valAx>").unwrap();
    let (a, b) = p.xml.split_at(at);
    let fixed = format!(
        "{a}{}",
        b.replacen(
            r#"<c:orientation val="minMax"/>"#,
            r#"<c:orientation val="minMax"/><c:max val="20"/><c:min val="-5"/>"#,
            1
        )
    );
    let new = renewed(
        &fixed,
        p.workbook.as_deref(),
        &[&["", "收入", "成本"], &["x", "30", "-9"]],
    );
    let notes = new.notes.join("\n");
    assert!(
        notes.contains("最大值 20，新数据有 30") && notes.contains("最小值 -5，新数据有 -9"),
        "{notes}"
    );
}

/// 标题跟着数据里的格子走：换数据后那格变了，写成死的字。
#[test]
fn linked_titles_become_plain_text() {
    let p = made("column", ONE, json!({"title": "占比"}));
    let from = p.xml.find("<c:tx><c:rich>").unwrap();
    let to = p.xml.find("</c:rich></c:tx>").unwrap() + "</c:rich></c:tx>".len();
    let mut xml = p.xml.clone();
    xml.replace_range(
        from..to,
        r#"<c:tx><c:strRef><c:f>Sheet1!$B$1</c:f><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>占比</c:v></c:pt></c:strCache></c:strRef></c:tx>"#,
    );
    verify::chart_part(&xml, p.workbook.as_deref()).unwrap();
    assert_eq!(
        read(&xml).unwrap().title_ref.as_deref(),
        Some("Sheet1!$B$1")
    );
    let new = renewed(&xml, p.workbook.as_deref(), &[&["", "份额"], &["甲", "1"]]);
    let info = read(&new.xml).unwrap();
    assert_eq!(
        (info.title.as_deref(), info.title_ref),
        (Some("占比"), None)
    );
    assert!(
        new.notes.iter().any(|n| n.contains("写死的字")),
        "{:?}",
        new.notes
    );
}

// ---------- 改不了的、独立核对 ----------

#[test]
fn unsupported_charts_are_read_but_not_changed() {
    let p = made("column", TWO, json!({}));
    let kinds = [
        ("barChart", "bar3DChart", "三维"),
        ("barChart", "radarChart", "雷达"),
        ("barChart", "stockChart", "股价"),
        ("barChart", "surfaceChart", "曲面"),
        ("barChart", "bubbleChart", "气泡"),
    ];
    for (from, to, want) in kinds {
        let x = p.xml.replace(from, to);
        let info = read(&x).unwrap();
        assert!(!info.editable);
        let why = info.why.unwrap();
        assert!(why.contains(want), "{to}：{why}");
        assert!(not_edited(&x, None, json!({"title": "x"})).contains(want));
        assert!(refused(set_data(&x, None, &data("column", TWO), None)).contains(want));
    }
    let pivot = p.xml.replace(
        "<c:chart>",
        r#"<c:pivotSource><c:name>[x]a!b</c:name><c:fmtId val="0"/></c:pivotSource><c:chart>"#,
    );
    assert!(not_edited(&pivot, None, json!({"title": "x"})).contains("数据透视图"));
    let cx = r#"<cx:chartSpace xmlns:cx="http://schemas.microsoft.com/office/drawing/2014/chartex"><cx:chart/></cx:chartSpace>"#;
    assert!(read(cx).unwrap().why.unwrap().contains("新式图表"));
    assert!(not_edited(cx, None, json!({"title": "x"})).contains("新式图表"));
    let strict = p.xml.replace(
        "http://schemas.openxmlformats.org/drawingml/2006/chart",
        "http://purl.oclc.org/ooxml/drawingml/chart",
    );
    assert!(not_edited(&strict, None, json!({"title": "x"})).contains("Strict"));
    assert!(read("<a").is_err() && read("").is_err() && read("<html/>").is_err());
}

#[test]
fn charts_that_would_lose_something_are_refused() {
    let p = made("column", TWO, json!({}));
    let no = |from: &str, to: &str| {
        let x = p.xml.replacen(from, to, 1);
        assert!(x != p.xml);
        not_renewed(&x, p.workbook.as_deref(), TWO)
    };
    assert!(
        no("</c:ser>", r#"<c:extLst><c:ext uri="{x}" xmlns:c15="http://schemas.microsoft.com/office/drawing/2012/chart"><c15:fullRef><c15:sqref>Sheet1!$B$2:$B$9</c15:sqref></c15:fullRef></c:ext></c:extLst></c:ser>"#)
            .contains("筛选掉的分类")
    );
    assert!(
        no("<c:cat>", r#"<c:errBars><c:errBarType val="both"/><c:errValType val="cust"/><c:plus><c:numRef><c:f>Sheet1!$H$2:$H$4</c:f></c:numRef></c:plus></c:errBars><c:cat>"#)
            .contains("误差线")
    );
    let multi = p
        .xml
        .replace("<c:cat><c:strRef>", "<c:cat><c:multiLvlStrRef>")
        .replace("</c:strRef></c:cat>", "</c:multiLvlStrRef></c:cat>")
        .replace(
            "$A$2:$A$4</c:f><c:strCache><c:ptCount val=\"3\"/>",
            "$A$2:$A$4</c:f><c:multiLvlStrCache><c:ptCount val=\"3\"/><c:lvl>",
        )
        .replace(
            "</c:strCache></c:multiLvlStrRef>",
            "</c:lvl></c:multiLvlStrCache></c:multiLvlStrRef>",
        );
    assert!(not_renewed(&multi, p.workbook.as_deref(), TWO).contains("好几级"));
}

#[test]
fn the_check_finds_every_mismatch() {
    let p = made("column", TWO, json!({}));
    let book = p.workbook.as_deref().unwrap();
    let bad = |x: &str, b: Option<&[u8]>| verify::chart_part(x, b).unwrap_err();
    let why = bad(
        &p.xml.replace("<c:v>11.25</c:v>", "<c:v>11.2</c:v>"),
        Some(book),
    );
    assert!(
        why.contains("系列 2「成本」") && why.contains("第 2 个") && why.contains("C3"),
        "{why}"
    );
    assert!(
        bad(
            &p.xml.replace("<c:v>收入</c:v>", "<c:v>营收</c:v>"),
            Some(book)
        )
        .contains("名字")
    );
    assert!(
        bad(
            &p.xml.replace("<c:v>华东</c:v>", "<c:v>华中</c:v>"),
            Some(book)
        )
        .contains("分类")
    );
    assert!(bad(&p.xml.replace("$B$2:$B$4", "$B$2:$B$5"), Some(book)).contains("3 个点"));
    assert!(bad(&p.xml.replace("Sheet1!", "Sheet2!"), Some(book)).contains("没有表「Sheet2」"));
    assert!(bad(&p.xml, Some(b"junk")).contains("读不出来"));
    // 没给工作簿：只查缓存自己
    verify::chart_part(&p.xml, None).unwrap();
    assert!(
        bad(
            &p.xml
                .replacen(r#"<c:ptCount val="3"/>"#, r#"<c:ptCount val="2"/>"#, 1),
            None
        )
        .contains("编号")
    );
    // 缺值补成 0 也算不一样
    let zero = p.xml.replace(
        r#"<c:pt idx="1"><c:v>11.25</c:v></c:pt>"#,
        r#"<c:pt idx="1"><c:v>11.25</c:v></c:pt><c:pt idx="2"><c:v>0</c:v></c:pt>"#,
    );
    assert!(bad(&zero, Some(book)).contains("C4"));
}

/// 有符号和无符号的异常轴号混合写，保留正常旧号并避开它。
#[test]
fn negative_axis_numbers_are_accepted() {
    let p = made(
        "column",
        TWO,
        json!({"series":[{"name":"成本","type":"line","secondary":true}]}),
    );
    let xml = p
        .xml
        .replace("val=\"500000001\"", "val=\"-2068027336\"")
        .replace("val=\"500000002\"", "val=\"2180972856\"")
        .replace("val=\"500000003\"", "val=\"500000001\"")
        .replace("val=\"500000004\"", "val=\"-2113994439\"")
        .replace("crossAx val=\"-2068027336\"", "crossAx val=\"2226939960\"");
    assert!(read(&xml).unwrap().editable);
    assert!(verify::chart_part(&xml, p.workbook.as_deref()).is_err());
    let (out, _) = edited(&xml, None, json!({"title":"x","legend":"bottom"}));
    let renewed = renewed(&xml, p.workbook.as_deref(), MORE);
    assert_eq!(read(&renewed.xml).unwrap().series.len(), 3);
    for (x, book) in [
        (&out, p.workbook.as_deref()),
        (&renewed.xml, renewed.workbook.as_deref()),
    ] {
        for old in ["-2068027336", "2226939960", "2180972856", "-2113994439"] {
            assert!(!x.contains(old), "{x}");
        }
        for id in 500000001..=500000004 {
            assert!(x.contains(&format!("axId val=\"{id}\"")), "{x}");
        }
        for bad in [
            x.replace("500000002", "2226939960"),
            x.replace("500000002", "0"),
            x.replace("500000002", "500000003"),
            x.replacen("crossAx val=\"500000002\"", "crossAx val=\"500000003\"", 1),
        ] {
            assert_ne!(&bad, x);
            assert!(verify::chart_part(&bad, None).is_err());
        }
        assert!(verify::chart_part(x, book).is_ok());
    }
}

#[test]
fn encoded_table_reference_blocks_header_change() {
    let p = made("column", TWO, json!({}));
    let sheets = [
        engine_excel::edit::NewSheet {
            name: "Sheet1".into(),
            rows: strings(TWO),
        },
        engine_excel::edit::NewSheet {
            name: "Other".into(),
            rows: strings(TWO),
        },
    ];
    let book = engine_excel::edit::create(&sheets, None)
        .unwrap()
        .bytes
        .unwrap();
    let req: TableRequest = serde_json::from_value(
        json!({"add_tables":[{"sheet":"Sheet1","range":"A1:C4","name":"Table1"}]}),
    )
    .unwrap();
    let book = table(&book, &Open::new("图.xlsx"), &req)
        .unwrap()
        .bytes
        .unwrap();
    let other = "xl/worksheets/sheet2.xml";
    let formulas = changed(
        &book,
        json!({"changes":[{"sheet":"Other","cell":"H1","value":"=SUM(Table1[收入])"}]}),
    );
    let renamed = &[&["地区", "净额", "成本"][..], &["甲", "1", "2"][..]];
    let named = swapped(
        &book,
        "xl/workbook.xml",
        "</sheets>",
        "</sheets><definedNames><definedName name=\"Amount\">SUM(Table1&#91;收入])</definedName></definedNames>",
    );
    let cf = swapped(
        &book,
        other,
        "</worksheet>",
        r#"<conditionalFormatting sqref="A1"><cfRule type="expression" priority="1"><formula>SUM(Table1&#91;收入])&gt;0</formula></cfRule></conditionalFormatting></worksheet>"#,
    );
    let dv = swapped(
        &book,
        other,
        "</worksheet>",
        r#"<dataValidations count="1"><dataValidation type="custom" sqref="A1"><formula1>SUM(Table1&#91;收入])&gt;0</formula1></dataValidation></dataValidations></worksheet>"#,
    );
    let chart_req: engine_excel::chart::ChartRequest =
        serde_json::from_value(json!({"add":[{"sheet":"Other","type":"column","data":"A1:C4"}]}))
            .unwrap();
    let chart_book = engine_excel::chart::chart(&book, &Open::new("图.xlsx"), &chart_req)
        .unwrap()
        .bytes
        .unwrap();
    let chart_book = swapped(
        &chart_book,
        "xl/charts/chart1.xml",
        "Other!$B$2:$B$4",
        "Table1&#91;收入]",
    );
    for formula in [
        "TABLE1&#91;收入]",
        "TABLE1<!--注释-->[收入]",
        "TABLE1<![CDATA[[收入]]]>",
    ] {
        let changed = swapped(&formulas, other, "TABLE1[收入]", formula);
        let why = not_renewed(&p.xml, Some(&changed), renamed);
        assert!(why.contains("按列名用着"), "{why}");
    }
    for book in [named, cf, dv, chart_book] {
        let why = not_renewed(&p.xml, Some(&book), renamed);
        assert!(why.contains("按列名用着"), "{why}");
    }
    let literal = swapped(
        &formulas,
        other,
        "SUM(TABLE1[收入])",
        "&quot;Table1[收入]&quot;",
    );
    renewed(&p.xml, Some(&literal), renamed);
}

#[test]
fn label_cell_reference_is_checked_and_blocks_data_change() {
    let p = made("pie", ONE, json!({}));
    let label = r#"<c:dLbls><c:dLbl><c:idx val="0"/><c:tx><c:strRef><c:f>Sheet1!$A$2</c:f><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>甲</c:v></c:pt></c:strCache></c:strRef></c:tx></c:dLbl></c:dLbls>"#;
    let xml = p.xml.replacen("<c:cat>", &format!("{label}<c:cat>"), 1);
    assert!(verify::chart_part(&xml, p.workbook.as_deref()).is_ok());
    assert!(
        verify::chart_part(
            &xml.replace("Sheet1!$A$2</c:f>", "Sheet1!$A$3</c:f>"),
            p.workbook.as_deref()
        )
        .is_err()
    );
    assert!(not_renewed(&xml, p.workbook.as_deref(), ONE).contains("标签"));
    let group = xml
        .replace("<c:dLbl><c:idx val=\"0\"/>", "")
        .replace("</c:dLbl>", "");
    assert!(not_renewed(&group, p.workbook.as_deref(), ONE).contains("标签"));
    // 自己写死的标签，或扩展里恰好同名的节点，都可以跟着点搬。
    let literal = xml.replace("<c:tx><c:strRef><c:f>Sheet1!$A$2</c:f><c:strCache><c:ptCount val=\"1\"/><c:pt idx=\"0\"><c:v>甲</c:v></c:pt></c:strCache></c:strRef></c:tx>", "<c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>甲</a:t></a:r></a:p></c:rich></c:tx>");
    renewed(&literal, p.workbook.as_deref(), ONE);
    let extension = p.xml.replace("</c:chartSpace>", r#"<c:extLst><c:ext uri="vendor"><v:dLbl xmlns:v="urn:vendor"><v:tx><v:strRef/></v:tx></v:dLbl></c:ext></c:extLst></c:chartSpace>"#);
    renewed(&extension, p.workbook.as_deref(), ONE);
}

#[test]
fn text_number_categories_keep_distinct_point_colors() {
    let p = made(
        "pie",
        &[&["", "占比"], &["01", "1"], &["1", "2"]],
        json!({}),
    );
    let xml = p.xml.replacen(
        "<a:schemeClr val=\"accent1\"/>",
        "<a:srgbClr val=\"FF0000\"/>",
        1,
    );
    let new = renewed(
        &xml,
        p.workbook.as_deref(),
        &[&["", "占比"], &["1", "2"], &["01", "1"]],
    );
    let (_, point) = new.xml.split_once("<c:dPt><c:idx val=\"1\"/>").unwrap();
    assert!(point.split_once("</c:dPt>").unwrap().0.contains("FF0000"));
}

#[test]
fn vendor_axis_id_is_untouched() {
    let p = made("column", TWO, json!({}));
    let ext = r#"<c:extLst><c:ext uri="vendor"><v:axId xmlns:v="urn:vendor" val="3000000000" keep="yes"><v:payload>供应商数据</v:payload></v:axId></c:ext></c:extLst>"#;
    let xml = p
        .xml
        .replace("</c:chartSpace>", &format!("{ext}</c:chartSpace>"));
    let (out, _) = edited(&xml, None, json!({"title":"Q4"}));
    assert!(out.contains(ext));
}

#[test]
fn title_uses_namespace_in_scope() {
    let p = made("column", TWO, json!({}));
    let xml = p.xml.replace("<c:chart>", "<k:chart xmlns:k=\"http://schemas.openxmlformats.org/drawingml/2006/chart\" xmlns:c=\"urn:vendor\" xmlns:a=\"urn:vendor2\" xmlns:d=\"http://schemas.openxmlformats.org/drawingml/2006/main\">")
        .replace("</c:chart>", "</k:chart>");
    let start = xml.find("<k:chart").unwrap();
    let end = xml.find("</k:chart>").unwrap();
    let xml = format!(
        "{}{}{}",
        &xml[..start],
        xml[start..end]
            .replace("<c:", "<k:")
            .replace("</c:", "</k:")
            .replace("<a:", "<d:")
            .replace("</a:", "</d:"),
        &xml[end..]
    );
    let (out, _) = edited(&xml, None, json!({"title":"Q4"}));
    assert!(out.contains("<k:title>") && out.contains("<d:t>Q4</d:t>"));
    assert!(out.contains("<c:chartSpace "));
}

#[test]
fn scoped_series_edits_preserve_vendor_nodes() {
    let p = made("column", TWO, json!({}));
    let start = p.xml.find("<c:ser>").unwrap();
    let end = start + p.xml[start..].find("</c:ser>").unwrap() + "</c:ser>".len();
    let vendor = r#"<v:spPr xmlns:v="urn:vendor" keep="yes"><v:payload>内容</v:payload></v:spPr>"#;
    let ser = p.xml[start..end].replace("<c:", "<k:").replace("</c:", "</k:").replace("<a:", "<d:").replace("</a:", "</d:")
        .replace("<k:ser>", r#"<k:ser xmlns:k="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:d="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:c="urn:vendor" xmlns:a="urn:vendor2">"#)
        .replace("<k:spPr>", &format!("{vendor}<k:spPr>"));
    let xml = format!("{}{}{}", &p.xml[..start], ser, &p.xml[end..]);
    assert!(xml.contains(vendor));
    let (out, _) = edited(
        &xml,
        None,
        json!({"series":[{"name":"收入","color":"#FF0000"}]}),
    );
    assert!(out.contains(vendor));
    assert_eq!(
        read(&out).unwrap().series[0].color.as_deref(),
        Some("#FF0000")
    );
    let new = renewed(&out, p.workbook.as_deref(), MORE);
    assert!(new.xml.contains(vendor));
    assert_eq!(
        read(&new.xml).unwrap().series[0].color.as_deref(),
        Some("#FF0000")
    );
}

#[test]
fn cache_does_not_hide_error_or_general_number_mismatch() {
    let p = made("column", TWO, json!({}));
    let book = p.workbook.as_deref().unwrap();
    let xml = part_text(book, "xl/worksheets/sheet1.xml");
    let start = xml.find("<c r=\"B2\"").unwrap();
    let end = start + xml[start..].find("</c>").unwrap() + 4;
    let err = common::zip::with_part(
        book,
        "xl/worksheets/sheet1.xml",
        &format!(
            "{}<c r=\"B2\" t=\"e\"><v>#N/A</v></c>{}",
            &xml[..start],
            &xml[end..]
        ),
    );
    assert!(verify::chart_part(&p.xml, Some(&err)).is_err());
    for value in ["#N/A", "0", ""] {
        verify::chart_part(
            &p.xml
                .replace("<c:v>12.5</c:v>", &format!("<c:v>{value}</c:v>")),
            Some(&err),
        )
        .unwrap();
    }
    let num = common::zip::with_part(
        book,
        "xl/worksheets/sheet1.xml",
        &xml.replace(
            "<c r=\"A2\" t=\"inlineStr\"><is><t>华北</t></is></c>",
            "<c r=\"A2\"><v>5</v></c>",
        ),
    );
    assert_ne!(num, book);
    assert!(verify::chart_part(&p.xml, Some(&num)).is_err());
    verify::chart_part(
        &p.xml.replace("<c:v>华北</c:v>", "<c:v>5</c:v>"),
        Some(&num),
    )
    .unwrap();
    // 常规格式显示出来只有十来位。
    for (cell, shown) in [
        ("3.14159265358979", "3.141592654"),
        ("1234567890123", "1.23457E+12"),
    ] {
        let num = common::zip::with_part(
            book,
            "xl/worksheets/sheet1.xml",
            &xml.replace(
                "<c r=\"A2\" t=\"inlineStr\"><is><t>华北</t></is></c>",
                &format!("<c r=\"A2\"><v>{cell}</v></c>"),
            ),
        );
        let drawn = p
            .xml
            .replace("<c:v>华北</c:v>", &format!("<c:v>{shown}</c:v>"));
        verify::chart_part(&drawn, Some(&num)).unwrap();
        let off = p.xml.replace("<c:v>华北</c:v>", "<c:v>3.2</c:v>");
        assert!(verify::chart_part(&off, Some(&num)).is_err());
    }
}

#[test]
fn chart_reference_must_be_one_dimensional_and_bounded() {
    let p = made("column", TWO, json!({}));
    for range in ["$A$2:$B$3", "$A$1:$XFD$1048576", "$A$1:$A$100001"] {
        let xml = p.xml.replace("$A$2:$A$4", range);
        assert!(
            verify::chart_part(&xml, p.workbook.as_deref())
                .unwrap_err()
                .contains("单行")
        );
    }
}

#[test]
fn named_pivot_sources_block_chart_data_change() {
    let p = made("column", TWO, json!({}));
    let req: TableRequest = serde_json::from_value(
        json!({"add_tables":[{"sheet":"Sheet1","range":"A1:C4","name":"Table1"}]}),
    )
    .unwrap();
    let book = table(p.workbook.as_deref().unwrap(), &Open::new("图.xlsx"), &req)
        .unwrap()
        .bytes
        .unwrap();
    let req: TableRequest = serde_json::from_value(
        json!({"add_pivots":[{"source":"Table1","rows":["地区"],"values":[{"field":"收入"}]}]}),
    )
    .unwrap();
    let book = table(&book, &Open::new("图.xlsx"), &req)
        .unwrap()
        .bytes
        .unwrap();
    let name = names(&book)
        .into_iter()
        .find(|n| n.contains("pivotCacheDefinition") && n.ends_with(".xml"))
        .unwrap();
    let text = part_text(&book, &name);
    let start = text.find("<worksheetSource").unwrap();
    let end = start + text[start..].find("/>").unwrap() + 2;
    for source in ["Table1", "SourceName"] {
        let named = if source == "SourceName" {
            swapped(
                &book,
                "xl/workbook.xml",
                "</sheets>",
                "</sheets><definedNames><definedName name=\"SourceName\">Sheet1!$A$1:$C$4</definedName></definedNames>",
            )
        } else {
            book.clone()
        };
        let named = common::zip::with_part(
            &named,
            &name,
            &format!(
                "{}<worksheetSource name=\"{source}\"/>{}",
                &text[..start],
                &text[end..]
            ),
        );
        assert!(not_renewed(&p.xml, Some(&named), TWO).contains("透视表"));
    }
}

#[test]
fn exhausted_table_column_ids_are_refused() {
    let p = made("column", TWO, json!({}));
    let req: TableRequest =
        serde_json::from_value(json!({"add_tables":[{"sheet":"Sheet1","range":"A1:C4"}]})).unwrap();
    let book = table(p.workbook.as_deref().unwrap(), &Open::new("图.xlsx"), &req)
        .unwrap()
        .bytes
        .unwrap();
    let book = swapped(
        &book,
        "xl/tables/table1.xml",
        "tableColumn id=\"3\"",
        "tableColumn id=\"4294967295\"",
    );
    assert!(not_renewed(&p.xml, Some(&book), MORE).contains("编号"));
    let name = Book::open(&book, &Open::new("图.xlsx")).unwrap().tables()[0]
        .name
        .clone();
    let req =
        serde_json::from_value(json!({"edit_tables":[{"table":name,"range":"A1:D4"}]})).unwrap();
    let result = table(&book, &Open::new("图.xlsx"), &req).unwrap();
    assert!(result.rejected.join("\n").contains("编号"));
    let req = serde_json::from_value(
        json!({"add_cols":[{"sheet":"Sheet1","after":"B","from_row":1,"cols":[["净额"]]}]}),
    )
    .unwrap();
    let result = engine_excel::edit::edit(&book, &Open::new("图.xlsx"), &req).unwrap();
    assert!(result.rejected.join("\n").contains("编号"));
}

#[test]
fn formatted_numeric_categories_can_have_office_display_text() {
    let p = made(
        "column",
        &[
            &["", "量"],
            &["2026/10/1", "1"],
            &["5 kg", "2"],
            &["12.5%", "3"],
        ],
        json!({}),
    );
    let b = engine_excel::edit::create(
        &[engine_excel::edit::NewSheet {
            name: "Sheet1".into(),
            rows: strings(&[&["", "量"], &["46296", "1"], &["5", "2"], &["0.125", "3"]]),
        }],
        None,
    )
    .unwrap()
    .bytes
    .unwrap();
    let req = serde_json::from_value(json!({"cells":[
        {"sheet":"Sheet1","range":"A2","number_format":"yyyy/m/d"},
        {"sheet":"Sheet1","range":"A3","number_format":"0\" kg\""},
        {"sheet":"Sheet1","range":"A4","number_format":"0.0%"}
    ]}))
    .unwrap();
    let b = engine_excel::format::format(&b, &Open::new("图.xlsx"), &req)
        .unwrap()
        .bytes
        .unwrap();
    verify::chart_part(&p.xml, Some(&b)).unwrap();
}

#[test]
fn office_saved_gallery_caches_match_the_workbook() {
    let book = include_bytes!("../samples/fixed/gallery.xlsx");
    for n in 1..=4 {
        let xml = part_text(book, &format!("xl/charts/chart{n}.xml"));
        verify::chart_data(&xml, Some(book)).unwrap();
    }
}

#[test]
fn adjusted_color_survives_type_change() {
    let p = made(
        "column",
        TWO,
        json!({"series":[{"name":"收入","color":"#FF0000"}]}),
    );
    let xml = p.xml.replace(
        "<a:srgbClr val=\"FF0000\"/>",
        "<a:srgbClr val=\"FF0000\"><a:alpha val=\"50000\"/><a:lumMod val=\"80000\"/></a:srgbClr>",
    );
    let (out, _) = edited(&xml, Some("line"), json!({}));
    assert!(out.contains("<a:alpha val=\"50000\"/><a:lumMod val=\"80000\"/>"));
    let (back, _) = edited(&out, Some("area"), json!({}));
    assert!(back.contains("<a:alpha val=\"50000\"/><a:lumMod val=\"80000\"/>"));
    let gradient = p.xml.replace(
        "<a:solidFill><a:srgbClr val=\"FF0000\"/></a:solidFill>",
        "<a:gradFill><a:gsLst/></a:gradFill>",
    );
    let (_, notes) = edited(&gradient, Some("line"), json!({}));
    assert!(notes.iter().any(|n| n.contains("系列填充")));
}

#[test]
fn secondary_plot_first_does_not_swap_axes() {
    let p = made(
        "column",
        TWO,
        json!({"series":[{"name":"成本","type":"line","secondary":true}], "axes":[{"axis":"value","title":"主轴"},{"axis":"secondary","title":"次轴"}]}),
    );
    let a = p.xml.find("<c:barChart>").unwrap();
    let b = p.xml.find("</c:lineChart>").unwrap() + "</c:lineChart>".len();
    let mid = p.xml.find("<c:lineChart>").unwrap();
    let xml = format!(
        "{}{}{}{}",
        &p.xml[..a],
        &p.xml[mid..b],
        &p.xml[a..mid],
        &p.xml[b..]
    );
    let info = read(&xml).unwrap();
    assert!(!series(&info, "收入").secondary);
    assert!(series(&info, "成本").secondary);
    assert_eq!(
        info.axes
            .iter()
            .find(|a| a.axis == "value")
            .unwrap()
            .title
            .as_deref(),
        Some("主轴")
    );
    let (out, _) = edited(
        &xml,
        None,
        json!({"axes":[{"axis":"value","title":"改主轴"}]}),
    );
    assert!(out.contains("改主轴") && out.contains("次轴"));
}

#[test]
fn plot_point_labels_follow_categories() {
    let p = made("column", ONE, json!({}));
    let label = "<c:dLbls><c:dLbl><c:idx val=\"0\"/><c:showVal val=\"1\"/></c:dLbl><c:showVal val=\"0\"/></c:dLbls>";
    let xml = p.xml.replace("</c:ser>", &format!("</c:ser>{label}"));
    let out = renewed(
        &xml,
        p.workbook.as_deref(),
        &[&["", "占比"], &["乙", "35"], &["甲", "40"]],
    );
    assert!(out.xml.contains("<c:dLbl><c:idx val=\"1\"/>"));
    assert!(!out.xml.contains("<c:dLbl><c:idx val=\"0\"/>"));
    let added = renewed(
        &xml,
        p.workbook.as_deref(),
        &[
            &["", "占比", "新系列"],
            &["乙", "35", "2"],
            &["甲", "40", "3"],
        ],
    );
    assert_eq!(
        read(&added.xml)
            .unwrap()
            .series
            .iter()
            .map(|s| s.labels.points)
            .collect::<Vec<_>>(),
        [1, 1]
    );
    assert_eq!(added.xml.matches("<c:dLbl><c:idx val=\"1\"/>").count(), 1);
    let removed = renewed(&xml, p.workbook.as_deref(), &[&["", "占比"], &["乙", "35"]]);
    assert!(!removed.xml.contains("<c:dLbl>"));
    assert!(removed.notes.iter().any(|n| n.contains("甲")));
}

#[test]
fn custom_point_label_survives_number_format() {
    let p = made("column", ONE, json!({}));
    let label = "<c:dLbls><c:dLbl><c:idx val=\"0\"/><c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>预算调整</a:t></a:r></a:p></c:rich></c:tx></c:dLbl><c:showVal val=\"0\"/></c:dLbls>";
    let xml = p.xml.replace("</c:ser>", &format!("{label}</c:ser>"));
    let (out, _) = edited(&xml, None, json!({"labels":[{"number_format":"0.0"}]}));
    assert!(out.contains("预算调整") && out.contains("formatCode=\"0.0\""));
}

#[test]
fn longest_text_category_works_in_new_workbook() {
    let long = "字".repeat(32767);
    let p = made("column", &[&["", "系列"], &[&long, "1"]], json!({}));
    assert_eq!(
        read(&p.xml).unwrap().series[0].categories.as_slice(),
        std::slice::from_ref(&long)
    );
    assert_eq!(
        cell(p.workbook.as_deref().unwrap(), "Sheet1", (1, 2)),
        Value::Text(long.clone())
    );
    let changed = renewed(
        &p.xml,
        p.workbook.as_deref(),
        &[&["", "系列"], &[&long, "2"]],
    );
    assert_eq!(
        cell(changed.workbook.as_deref().unwrap(), "Sheet1", (1, 2)),
        Value::Text(long)
    );
}

#[test]
fn missing_scatter_workbook_keeps_1904() {
    let p = made("scatter", DOTS, json!({}));
    let xml = p
        .xml
        .replace(
            "<c:roundedCorners",
            "<c:date1904 val=\"1\"/><c:roundedCorners",
        )
        .replacen(
            "<c:formatCode>General</c:formatCode>",
            "<c:formatCode>yyyy-mm-dd</c:formatCode>",
            1,
        );
    let out = renewed(&xml, None, DOTS);
    assert!(
        part_text(out.workbook.as_deref().unwrap(), "xl/workbook.xml").contains("date1904=\"1\"")
    );
    assert_eq!(
        cell(out.workbook.as_deref().unwrap(), "Sheet1", (1, 2)).display(),
        "1904-01-02"
    );
    assert_eq!(
        read(&out.xml).unwrap().series[0].categories[0],
        "1904-01-02"
    );
}

#[test]
fn title_reference_in_another_chart_blocks_data_change() {
    let p = made("column", TWO, json!({}));
    let book = changed(
        p.workbook.as_deref().unwrap(),
        json!({"changes":[{"sheet":"Sheet1","cell":"D1","value":"分类"},{"sheet":"Sheet1","cell":"E1","value":"量"},{"sheet":"Sheet1","cell":"D2","value":"甲"},{"sheet":"Sheet1","cell":"E2","value":"1"},{"sheet":"Sheet1","cell":"D3","value":"乙"},{"sheet":"Sheet1","cell":"E3","value":"2"}]}),
    );
    let other = engine_excel::chart::chart(
        &book,
        &Open::new("图.xlsx"),
        &serde_json::from_value(
            json!({"add":[{"sheet":"Sheet1","type":"line","data":"D1:E3","at":"H2"}]}),
        )
        .unwrap(),
    )
    .unwrap()
    .bytes
    .unwrap();
    for (from, to) in [
        (
            "<c:chart>",
            "<c:chart><c:title><c:tx><c:strRef><c:f>Sheet1!$B$2</c:f></c:strRef></c:tx></c:title>",
        ),
        (
            "</c:ser>",
            "<c:errBars><c:plus><c:numRef><c:f>Sheet1!$B$2</c:f></c:numRef></c:plus></c:errBars></c:ser>",
        ),
        (
            "</c:ser>",
            "<c:dLbls><c:dLbl><c:idx val=\"0\"/><c:tx><c:strRef><c:f>Sheet1!$B$2</c:f></c:strRef></c:tx></c:dLbl></c:dLbls></c:ser>",
        ),
        (
            "</c:lineChart>",
            "<c:extLst><c:ext uri=\"test\"><c15:filteredLineSeries xmlns:c15=\"http://schemas.microsoft.com/office/drawing/2012/chart\"><c15:ser><c:val><c:numRef><c:f>Sheet1!$B$2</c:f></c:numRef></c:val></c15:ser></c15:filteredLineSeries></c:ext></c:extLst></c:lineChart>",
        ),
        (
            "<c:chart>",
            "<c:chart><c:title><c:tx><c:strRef><c:f>LocalName</c:f></c:strRef></c:tx></c:title>",
        ),
    ] {
        let blocked = swapped(&other, "xl/charts/chart1.xml", from, to);
        assert!(not_renewed(&p.xml, Some(&blocked), TWO).contains("另一张图表"));
    }
    renewed(&p.xml, Some(&other), TWO);
}

#[test]
fn malformed_shared_string_counts_are_rejected() {
    let book = include_bytes!("../samples/fixed/gallery.xlsx");
    let xml = part_text(book, "xl/charts/chart1.xml");
    for attr in ["count", "uniqueCount"] {
        let bad = common::zip::with_part(
            book,
            "xl/sharedStrings.xml",
            &format!(
                r#"<?xml version="1.0"?><sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" {attr}="18446744073709551615"><si><t>甲</t></si></sst>"#
            ),
        );
        assert!(verify::chart_data(&xml, Some(&bad)).is_err());
    }
    let mut oversized = book.to_vec();
    let central = oversized
        .windows(4)
        .position(|b| b == b"PK\x01\x02")
        .unwrap();
    oversized[central + 24..central + 28].copy_from_slice(&(501u32 * 1024 * 1024).to_le_bytes());
    assert!(verify::chart_data(&xml, Some(&oversized)).is_err());
}

#[test]
fn repeated_escaped_categories_are_bounded_before_expansion() {
    let mut rows = vec![(0..64).map(|i| format!("系列{i}")).collect::<Vec<_>>()];
    for _ in 0..8 {
        let mut row = vec!["1".to_string(); 64];
        row[0] = "&".repeat(32767);
        rows.push(row);
    }
    let data = Data::parse(&rows, "column").unwrap();
    assert!(matches!(
        create("column", &data, &Look::default(), &Style::default(), None),
        Err(Stop::Engine(Error::TooLarge { .. }))
    ));
    let p = made("column", TWO, json!({}));
    assert!(matches!(
        set_data(&p.xml, None, &data, None),
        Err(Stop::Engine(Error::TooLarge { .. }))
    ));
}
