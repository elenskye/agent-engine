//! `excel_chart`：新建、改、删图表，列出（`excel_outline` 里的图），增删行列时图跟着移，和写出后的独立核对。
#![cfg(feature = "samples")]

use engine_excel::chart::{ChartInfo, ChartRequest, chart, list};
use engine_excel::edit::{AddCols, AddRows, DeleteCols, DeleteRows, Edit, EditResult, edit};
use engine_excel::{Book, Error, Open, Value, samples, verify};
use serde_json::json;
use std::io::Read;

fn open() -> Open<'static> {
    Open::new("表.xlsx")
}

fn part(bytes: &[u8], name: &str) -> Option<String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut f = zip.by_name(name).ok()?;
    let mut s = String::new();
    f.read_to_string(&mut s).unwrap();
    Some(s)
}

fn names(bytes: &[u8]) -> Vec<String> {
    let zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    zip.file_names()
        .filter_map(|n| n.ok().map(|n| n.into_owned()))
        .collect()
}

/// 换掉包里的一个部件（别的照抄）。
fn with_part(bytes: &[u8], name: &str, text: &str) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let mut b = vec![];
        f.read_to_end(&mut b).unwrap();
        let n = f.name().unwrap().to_string();
        if n == name {
            b = text.as_bytes().to_vec();
        }
        parts.push((n, b));
    }
    let refs: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    samples::zipped(&refs)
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

/// 每个系列的 (名字引用, 分类, 值)。
fn refs(c: &ChartInfo) -> Vec<(String, String, String)> {
    c.series
        .iter()
        .map(|s| {
            (
                s.name_ref.clone().unwrap_or_default(),
                s.categories.clone().unwrap_or_default(),
                s.values.clone().unwrap_or_default(),
            )
        })
        .collect()
}

fn cells(bytes: &[u8]) -> Vec<(String, Vec<Vec<Option<Value>>>)> {
    let book = Book::open(bytes, &open()).unwrap();
    book.sheets
        .iter()
        .map(|info| {
            let s = book.sheet(&info.name).unwrap();
            let rows = (1..=s.last_row())
                .map(|r| {
                    (1..=s.last_col())
                        .map(|c| s.cell(c, r).map(|x| x.value.clone()))
                        .collect()
                })
                .collect();
            (info.name.clone(), rows)
        })
        .collect()
}

#[test]
fn lists_every_chart_with_refs_as_stored() {
    let source = samples::charts_xlsx();
    let all = charts(&source, "");
    assert_eq!(all.len(), 3);
    let (a, b, c) = (&all[0], &all[1], &all[2]);
    assert_eq!(
        (a.sheet.as_str(), a.chart, a.kind.as_str()),
        ("销售", 1, "column")
    );
    assert_eq!(a.title.as_deref(), Some("月度收支"));
    assert_eq!(a.at.as_deref(), Some("E2:L16"));
    assert_eq!(
        refs(a),
        [
            (
                "'销售'!$B$1".into(),
                "'销售'!$A$2:$A$13".into(),
                "'销售'!$B$2:$B$13".into()
            ),
            (
                "'销售'!$C$1".into(),
                "'销售'!$A$2:$A$13".into(),
                "'销售'!$C$2:$C$13".into()
            ),
        ]
    );
    assert_eq!(
        (b.chart, b.kind.as_str(), b.title.as_deref()),
        (2, "line", None)
    );
    assert_eq!(
        (c.sheet.as_str(), c.chart, c.kind.as_str()),
        ("汇总", 1, "pie")
    );
    assert!(all.iter().all(|c| c.editable && !c.chartsheet));
    assert_eq!(charts(&source, "汇总").len(), 1);
    let text = Book::open(&source, &open())
        .unwrap()
        .outline()
        .unwrap()
        .text();
    assert!(text.contains("；图 2 张\n  1. 柱形图"), "{text}");
    assert!(
        text.contains("2. 折线图（没有标题），在 E18:L32："),
        "{text}"
    );

    let sheet = samples::chartsheet_xlsx();
    let only = charts(&sheet, "");
    assert_eq!(only.len(), 1);
    assert!(only[0].chartsheet && only[0].at.is_none());
    assert_eq!(only[0].title.as_deref(), Some("十月开销"));
    assert!(matches!(
        list(&source, &open(), "没有"),
        Err(Error::NoSheet { .. })
    ));
}

#[test]
fn adds_charts_next_to_the_data_with_caches_and_new_parts() {
    let source = samples::chartsheet_xlsx();
    let (out, result) = ok(
        &source,
        &req(json!({ "add": [
            { "sheet": "数据", "type": "column", "data": "A1:B5", "title": "十月 <开销>" },
            { "sheet": "数据", "type": "pie", "data": "A1:B5", "at": "D20", "size": { "cols": 5, "rows": 10 } },
        ] })),
    );
    assert!(
        result.preview[0].contains("放在 E1:L15"),
        "{:?}",
        result.preview
    );
    let listed = charts(&out, "数据");
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].title.as_deref(), Some("十月 <开销>"));
    assert_eq!(listed[1].at.as_deref(), Some("D20:H29"));
    assert_eq!(
        refs(&listed[0]),
        [(
            // 汉字表名照 Excel 不加引号（`0017`「表名的引号」）
            "数据!$B$1".into(),
            "数据!$A$2:$A$5".into(),
            "数据!$B$2:$B$5".into()
        )]
    );
    // 数据表原来没有 drawing：新建一份，表里加 <drawing>，登记类型。
    let sheet = part(&out, "xl/worksheets/sheet1.xml").unwrap();
    assert!(
        sheet.contains("<drawing ") && sheet.contains("</sheetData><drawing "),
        "{sheet}"
    );
    let types = part(&out, "[Content_Types].xml").unwrap();
    let new: Vec<String> = names(&out)
        .into_iter()
        .filter(|n| !names(&source).contains(n))
        .collect();
    assert_eq!(new.len(), 5, "{new:?}");
    for n in &new {
        if !n.contains("_rels") {
            assert!(types.contains(&format!("/{n}")), "{n}");
        }
    }
    let chart = new
        .iter()
        .find(|n| n.starts_with("xl/charts/") && !n.contains("_rels"))
        .unwrap();
    let xml = part(&out, chart).unwrap();
    assert!(
        xml.contains("<c:numCache>") && xml.contains("120.5"),
        "{xml}"
    );
    assert!(xml.contains("十月 &lt;开销&gt;"));
    // 格子一格没动。
    assert_eq!(cells(&source), cells(&out));
}

#[test]
fn adding_to_an_existing_drawing_appends_and_keeps_ids_apart() {
    let source = samples::charts_xlsx();
    let (out, _) = ok(
        &source,
        &req(json!({ "add": [{ "sheet": "销售", "type": "line", "data": "A1:C13" }] })),
    );
    let before = part(&source, "xl/drawings/drawing1.xml").unwrap();
    let after = part(&out, "xl/drawings/drawing1.xml").unwrap();
    // 原来的锚点一字不动，新的接在后面。
    let head = &before[..before.rfind("</xdr:wsDr>").unwrap()];
    assert!(after.starts_with(head));
    let ids: Vec<&str> = after
        .match_indices("cNvPr id=\"")
        .map(|(i, _)| after[i + 10..].split('"').next().unwrap())
        .collect();
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(ids.len(), unique.len(), "{ids:?}");
    // 别的部件按原字节复制。
    for n in [
        "xl/charts/chart1.xml",
        "xl/charts/chart3.xml",
        "xl/worksheets/sheet2.xml",
    ] {
        assert_eq!(part(&source, n), part(&out, n), "{n}");
    }
    let new = charts(&out, "销售");
    assert_eq!(new.len(), 3);
    assert_eq!(new[2].series.len(), 2);
    assert_eq!(new[2].at.as_deref(), Some("F34:M48"));
}

#[test]
fn edits_and_deletes_use_numbers_from_before_the_change() {
    let source = samples::charts_xlsx();
    let (out, result) = ok(
        &source,
        &req(json!({
            "edit": [
                { "sheet": "销售", "chart": 2, "title": "支出走势", "type": "column" },
                { "sheet": "汇总", "chart": 1, "data": "'销售'!A1:C13", "type": "pie" },
            ],
            "delete": [{ "sheet": "销售", "chart": 1 }],
        })),
    );
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w.contains("饼图只画第一个系列"))
    );
    let sales = charts(&out, "销售");
    assert_eq!(sales.len(), 1);
    assert_eq!(
        (sales[0].kind.as_str(), sales[0].title.as_deref()),
        ("column", Some("支出走势"))
    );
    // 删掉的图：锚点、部件、关系、类型都去掉；形状和别的图还在。
    assert!(part(&out, "xl/charts/chart1.xml").is_none());
    assert!(
        !part(&out, "[Content_Types].xml")
            .unwrap()
            .contains("chart1.xml")
    );
    assert!(
        !part(&out, "xl/drawings/_rels/drawing1.xml.rels")
            .unwrap()
            .contains("chart1.xml")
    );
    assert!(
        part(&out, "xl/drawings/drawing1.xml")
            .unwrap()
            .contains("<xdr:sp")
    );
    let pie = &charts(&out, "汇总")[0];
    assert_eq!(pie.series.len(), 1);
    assert_eq!(pie.title.as_deref(), Some("收入构成"));
    // 去掉标题。
    let (out, _) = ok(
        &source,
        &req(json!({ "edit": [{ "sheet": "销售", "chart": 1, "title": "" }] })),
    );
    assert_eq!(charts(&out, "销售")[0].title, None);
    assert_eq!(cells(&source), cells(&out));
}

#[test]
fn chartsheets_take_title_and_data_but_not_delete() {
    let source = samples::chartsheet_xlsx();
    let (out, _) = ok(
        &source,
        &req(
            json!({ "edit": [{ "sheet": "图表1", "chart": 1, "title": "开销", "data": "'数据'!A1:B4" }] }),
        ),
    );
    let c = &charts(&out, "图表1")[0];
    assert_eq!(c.title.as_deref(), Some("开销"));
    assert_eq!(c.series[0].values.as_deref(), Some("数据!$B$2:$B$4"));
    let why = rejected(
        &source,
        &req(json!({ "delete": [{ "sheet": "图表1", "chart": 1 }] })),
    );
    assert!(why.contains("excel_sheet"), "{why}");
}

#[test]
fn bad_requests_are_rejected_with_a_reason() {
    let source = samples::charts_xlsx();
    for (r, says) in [
        (
            json!({ "edit": [{ "sheet": "销售", "chart": 9, "title": "x" }] }),
            "第 9 张",
        ),
        (
            json!({ "add": [{ "sheet": "销售", "type": "radar", "data": "A1:B3" }] }),
            "radar",
        ),
        (
            json!({ "add": [{ "sheet": "销售", "type": "line", "data": "Z90:Z99" }] }),
            "数",
        ),
        (
            json!({ "add": [{ "sheet": "没有", "type": "line", "data": "A1:B3" }] }),
            "没有",
        ),
    ] {
        let why = rejected(&source, &req(r.clone()));
        assert!(why.contains(says), "{r} → {why}");
    }
    // 预览也核对，不交文件。
    let result = chart(
        &source,
        &open(),
        &req(json!({ "check_only": true, "delete": [{ "sheet": "汇总", "chart": 1 }] })),
    )
    .unwrap();
    assert!(result.bytes.is_none() && result.rejected.is_empty());
    assert!(matches!(
        chart(&source, &open(), &ChartRequest::default()),
        Err(Error::InvalidEdit(_))
    ));
    // 改不了的格式。
    let tsv = samples::all()
        .into_iter()
        .find(|s| s.path.ends_with("tab.tsv"))
        .unwrap();
    let r = chart(
        &tsv.bytes,
        &Open::new("tab.tsv"),
        &req(json!({ "add": [{ "type": "line", "data": "A1:B3" }] })),
    )
    .unwrap();
    assert!(r.bytes.is_none() && !r.rejected.is_empty());
}

#[test]
fn verify_catches_a_writer_that_lies() {
    let source = samples::charts_xlsx();
    let r = req(json!({ "edit": [{ "sheet": "销售", "chart": 1, "title": "收支" }] }));
    let (out, _) = ok(&source, &r);
    assert!(verify::charts(&source, &out, &r, &open()).is_ok());
    let xml = part(&out, "xl/charts/chart1.xml").unwrap();
    for bad in [
        xml.replace("收支", "别的"),
        xml.replace("$B$2:$B$13", "$B$2:$B$12"),
        xml.replace("c:barChart", "c:lineChart"),
    ] {
        let tampered = with_part(&out, "xl/charts/chart1.xml", &bad);
        assert!(
            verify::charts(&source, &tampered, &r, &open()).is_err(),
            "没查出来"
        );
    }
    // 动了格子也查得出。
    let sheet = part(&out, "xl/worksheets/sheet1.xml").unwrap();
    let tampered = with_part(
        &out,
        "xl/worksheets/sheet1.xml",
        &sheet.replacen("<v>", "<v>9", 1),
    );
    assert!(verify::charts(&source, &tampered, &r, &open()).is_err());
}

fn add_rows(sheet: &str, after: u32) -> Edit {
    Edit {
        add_rows: vec![AddRows {
            sheet: sheet.into(),
            after,
            rows: vec![vec!["新".into(), "1".into(), "2".into()]],
        }],
        ..Edit::default()
    }
}

#[test]
fn inserting_rows_moves_chart_refs_and_anchors() {
    let source = samples::charts_xlsx();
    let mut result = edit(&source, &open(), &add_rows("销售", 6)).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    let out = result.bytes.take().unwrap();
    let sales = charts(&out, "销售");
    assert_eq!(
        sales[0].series[0].values.as_deref(),
        Some("'销售'!$B$2:$B$14")
    );
    assert_eq!(sales[0].series[0].name_ref.as_deref(), Some("'销售'!$B$1"));
    // 起点在插入处上面的图不动，下面的往下挪；oneCell 的图整个挪、大小不变。
    assert_eq!(sales[0].at.as_deref(), Some("E2:L17"));
    assert_eq!(sales[1].at.as_deref(), Some("E19:L33"));
    // 别的表上点到这张表的图也跟着改。
    let pie = &charts(&out, "汇总")[0];
    assert_eq!(
        pie.series[0].categories.as_deref(),
        Some("'销售'!$A$2:$A$14")
    );
    assert_eq!(pie.at.as_deref(), Some("D1:J14"));
    // 汇总表自己的 drawing 没动，原样复制。
    assert_eq!(
        part(&source, "xl/drawings/drawing2.xml"),
        part(&out, "xl/drawings/drawing2.xml")
    );
}

#[test]
fn deleting_and_column_ops_move_charts_or_refuse() {
    let source = samples::charts_xlsx();
    // 删数据中间两行：范围缩短。
    let mut result = edit(
        &source,
        &open(),
        &Edit {
            delete_rows: vec![DeleteRows {
                sheet: "销售".into(),
                rows: vec![3, 4],
            }],
            ..Edit::default()
        },
    )
    .unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    let out = result.bytes.take().unwrap();
    assert_eq!(
        charts(&out, "销售")[0].series[1].values.as_deref(),
        Some("'销售'!$C$2:$C$11")
    );
    // 删到整段数据：拒绝。
    let result = edit(
        &source,
        &open(),
        &Edit {
            delete_rows: vec![DeleteRows {
                sheet: "销售".into(),
                rows: (2..=13).collect(),
            }],
            ..Edit::default()
        },
    )
    .unwrap();
    assert!(result.bytes.is_none());
    assert!(
        result.rejected.join("").contains("整段数据"),
        "{:?}",
        result.rejected
    );
    // 在 D 列前加一列：图表的列引用不变（数据在 A:C），图往右挪一列。
    let mut result = edit(
        &source,
        &open(),
        &Edit {
            add_cols: vec![AddCols {
                sheet: "销售".into(),
                after: "C".into(),
                cols: vec![vec!["x".into()]],
                from_row: 1,
            }],
            ..Edit::default()
        },
    )
    .unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    let out = result.bytes.take().unwrap();
    let sales = charts(&out, "销售");
    assert_eq!(sales[0].at.as_deref(), Some("F2:M16"));
    assert_eq!(
        sales[0].series[1].values.as_deref(),
        Some("'销售'!$C$2:$C$13")
    );
    // 删 B 列：收入那一列整段没了，拒绝。
    let result = edit(
        &source,
        &open(),
        &Edit {
            delete_cols: vec![DeleteCols {
                sheet: "销售".into(),
                cols: vec!["B".into()],
            }],
            ..Edit::default()
        },
    )
    .unwrap();
    assert!(result.bytes.is_none());
    assert!(!result.rejected.is_empty());
}

/// 把「销售」上的柱形图和折线图放进一个组合（一个锚点里的 `xdr:grpSp`），形状另放。
fn grouped_xlsx() -> Vec<u8> {
    const C: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
    const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let frame = |id: u32, rid: &str| {
        format!(
            "<xdr:graphicFrame macro=\"\"><xdr:nvGraphicFramePr><xdr:cNvPr id=\"{id}\" name=\"图表 {id}\"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr><xdr:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/></xdr:xfrm><a:graphic><a:graphicData uri=\"{C}\"><c:chart xmlns:c=\"{C}\" xmlns:r=\"{R}\" r:id=\"{rid}\"/></a:graphicData></a:graphic></xdr:graphicFrame>"
        )
    };
    let pos = |tag: &str, c: u32, r: u32| {
        format!(
            "<xdr:{tag}><xdr:col>{c}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{r}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:{tag}>"
        )
    };
    let drawing = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<xdr:wsDr xmlns:xdr=\"http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><xdr:twoCellAnchor>{}{}<xdr:grpSp><xdr:nvGrpSpPr><xdr:cNvPr id=\"5\" name=\"组合 5\"/><xdr:cNvGrpSpPr/></xdr:nvGrpSpPr><xdr:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"100\" cy=\"100\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"100\" cy=\"100\"/></a:xfrm></xdr:grpSpPr>{}{}</xdr:grpSp><xdr:clientData/></xdr:twoCellAnchor><xdr:twoCellAnchor>{}{}<xdr:sp macro=\"\" textlink=\"\"><xdr:nvSpPr><xdr:cNvPr id=\"4\" name=\"说明\"/><xdr:cNvSpPr/></xdr:nvSpPr><xdr:spPr><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></xdr:spPr></xdr:sp><xdr:clientData/></xdr:twoCellAnchor></xdr:wsDr>",
        pos("from", 4, 1),
        pos("to", 12, 32),
        frame(2, "rId1"),
        frame(3, "rId2"),
        pos("from", 13, 1),
        pos("to", 15, 4)
    );
    with_part(
        &samples::charts_xlsx(),
        "xl/drawings/drawing1.xml",
        &drawing,
    )
}

#[test]
fn charts_in_a_group_are_each_listed_edited_and_deleted() {
    let source = grouped_xlsx();
    let sales = charts(&source, "销售");
    assert_eq!(sales.len(), 2, "{sales:?}");
    assert!(sales.iter().all(|c| c.grouped));
    assert_eq!(
        (sales[0].kind.as_str(), sales[1].kind.as_str()),
        ("column", "line")
    );
    assert!(sales.iter().all(|c| c.line(None).contains("（在组合里）")));
    // 改标题、数据只动 chart 部件。
    let r = req(json!({ "edit": [
        { "sheet": "销售", "chart": 2, "title": "支出" },
        { "sheet": "销售", "chart": 1, "data": "A1:B13" },
    ] }));
    let (out, _) = ok(&source, &r);
    assert_eq!(charts(&out, "销售")[1].title.as_deref(), Some("支出"));
    assert_eq!(charts(&out, "销售")[0].series.len(), 1);
    assert_eq!(
        part(&out, "xl/drawings/drawing1.xml"),
        part(&source, "xl/drawings/drawing1.xml")
    );
    // 删组合里的一张：组合留着（只剩一个成员也留着），grpSpPr 一字不改，图的部件和关系去掉。
    let r = req(json!({ "delete": [{ "sheet": "销售", "chart": 2 }] }));
    let (out, result) = ok(&source, &r);
    assert!(
        result.preview[0].contains("在组合里"),
        "{:?}",
        result.preview
    );
    let d = part(&out, "xl/drawings/drawing1.xml").unwrap();
    assert!(d.contains("<xdr:grpSp>") && d.contains("组合 5"), "{d}");
    assert!(d.contains("<a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"100\" cy=\"100\"/>"));
    assert_eq!(d.matches("<xdr:graphicFrame").count(), 1);
    let left = charts(&out, "销售");
    assert_eq!(left.len(), 1);
    assert!(left[0].grouped && left[0].kind == "column");
    assert!(
        !part(&out, "xl/drawings/_rels/drawing1.xml.rels")
            .unwrap()
            .contains("rId2")
    );
    // 两张都删：整个组合（锚点）去掉，形状留着。
    let r = req(json!({ "delete": [
        { "sheet": "销售", "chart": 1 },
        { "sheet": "销售", "chart": 2 },
    ] }));
    let (out, _) = ok(&source, &r);
    let d = part(&out, "xl/drawings/drawing1.xml").unwrap();
    assert!(!d.contains("grpSp") && d.contains("说明"), "{d}");
    assert_eq!(d.matches("twoCellAnchor>").count(), 2);
    // 核对认得出删错的：拿删了一张的结果去对「两张都删」。
    let one = ok(
        &source,
        &req(json!({ "delete": [{ "sheet": "销售", "chart": 2 }] })),
    )
    .0;
    assert!(verify::charts(&source, &one, &r, &open()).is_err());
    // 组合跟着增删行挪。
    let mut result = edit(&source, &open(), &add_rows("销售", 6)).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    let out = result.bytes.take().unwrap();
    assert_eq!(charts(&out, "销售")[1].at.as_deref(), Some("E2:L33"));
}

#[test]
fn deleting_the_last_thing_on_a_sheet_drops_its_drawing() {
    let source = samples::charts_xlsx();
    let r = req(json!({ "delete": [{ "sheet": "汇总", "chart": 1 }] }));
    let (out, _) = ok(&source, &r);
    for gone in [
        "xl/drawings/drawing2.xml",
        "xl/drawings/_rels/drawing2.xml.rels",
        "xl/charts/chart3.xml",
    ] {
        assert!(part(&out, gone).is_none(), "{gone}");
    }
    let sheet = part(&out, "xl/worksheets/sheet2.xml").unwrap();
    assert!(!sheet.contains("<drawing"), "{sheet}");
    let rels = part(&out, "xl/worksheets/_rels/sheet2.xml.rels").unwrap();
    assert!(!rels.contains("drawing"), "{rels}");
    let types = part(&out, "[Content_Types].xml").unwrap();
    assert!(
        !types.contains("drawing2.xml") && !types.contains("chart3.xml"),
        "{types}"
    );
    assert!(charts(&out, "汇总").is_empty());
    assert_eq!(cells(&source), cells(&out));
    // 核对：留着 <drawing> 不行。
    let bad = with_part(
        &out,
        "xl/worksheets/sheet2.xml",
        &sheet.replace("</worksheet>", "<drawing r:id=\"rId1\"/></worksheet>"),
    );
    assert!(verify::charts(&source, &bad, &r, &open()).is_err());
}

#[test]
fn verify_checks_the_package_is_whole() {
    let source = samples::charts_xlsx();
    let r = req(json!({ "add": [{ "sheet": "销售", "type": "line", "data": "A1:C13" }] }));
    let (out, _) = ok(&source, &r);
    verify::charts(&source, &out, &r, &open()).unwrap();
    let types = part(&out, "[Content_Types].xml").unwrap();
    let drawing = part(&out, "xl/drawings/drawing1.xml").unwrap();
    let rels = part(&out, "xl/drawings/_rels/drawing1.xml.rels").unwrap();
    let chart4 = part(&out, "xl/charts/chart4.xml").unwrap();
    // 原样重新打包的核对得过。
    assert!(
        verify::charts(
            &source,
            &with_part(&out, "xl/drawings/drawing1.xml", &drawing),
            &r,
            &open()
        )
        .is_ok()
    );
    for (name, old, bad) in [
        // 新图没登记内容类型。
        (
            "[Content_Types].xml",
            &types,
            types.replace(
                "<Override PartName=\"/xl/charts/chart4.xml\"",
                "<Default Extension=\"x4\"",
            ),
        ),
        // drawing 里 cNvPr id 重复。
        (
            "xl/drawings/drawing1.xml",
            &drawing,
            drawing.replace("cNvPr id=\"5\"", "cNvPr id=\"2\""),
        ),
        // 关系指着不存在的部件。
        (
            "xl/drawings/_rels/drawing1.xml.rels",
            &rels,
            rels.replace(
                "</Relationships>",
                "<Relationship Id=\"rId9\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"../media/none.png\"/></Relationships>",
            ),
        ),
    ] {
        assert_ne!(&bad, old, "{name}");
        let bad = with_part(&out, name, &bad);
        assert!(verify::charts(&source, &bad, &r, &open()).is_err(), "{name}");
    }
    // 多出一个没人指着的 chart 部件。
    let mut parts: Vec<(String, Vec<u8>)> = names(&out)
        .into_iter()
        .map(|n| {
            let b = part(&out, &n).unwrap().into_bytes();
            (n, b)
        })
        .collect();
    parts.push(("xl/charts/chart9.xml".into(), chart4.into_bytes()));
    let refs: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    assert!(verify::charts(&source, &samples::zipped(&refs), &r, &open()).is_err());

    // 新 drawing 在表 XML 里的位置：tableParts 前面。
    let tables = samples::tables_xlsx();
    let r = req(json!({ "add": [{ "sheet": "清单", "type": "column", "data": "A1:B4" }] }));
    let (out, _) = ok(&tables, &r);
    let sheet = part(&out, "xl/worksheets/sheet2.xml").unwrap();
    let (d, t) = (
        sheet.find("<drawing").unwrap(),
        sheet.find("<tableParts").unwrap(),
    );
    assert!(d < t, "{sheet}");
    let start = d;
    let end = start + sheet[start..].find("/>").unwrap() + 2;
    let el = sheet[start..end].to_string();
    let moved = sheet
        .replace(&el, "")
        .replace("</worksheet>", &format!("{el}</worksheet>"));
    let bad = with_part(&out, "xl/worksheets/sheet2.xml", &moved);
    assert!(verify::charts(&tables, &bad, &r, &open()).is_err());
}

#[test]
fn rows_and_columns_right_below_or_beside_a_chart_do_not_stretch_it() {
    let source = samples::charts_xlsx();
    // 柱形图盖住 E2:L16（to 在第 16 行、L 列的边上，偏移 0）。紧贴下边、右边加的不进图。
    let mut result = edit(&source, &open(), &add_rows("销售", 16)).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    let out = result.bytes.take().unwrap();
    let sales = charts(&out, "销售");
    assert_eq!(sales[0].at.as_deref(), Some("E2:L16"));
    // 折线图（oneCell，起点在第 18 行）整个往下挪一行。
    assert_eq!(sales[1].at.as_deref(), Some("E19:L33"));
    let mut result = edit(
        &source,
        &open(),
        &Edit {
            add_cols: vec![AddCols {
                sheet: "销售".into(),
                after: "L".into(),
                cols: vec![vec!["x".into()]],
                from_row: 1,
            }],
            ..Edit::default()
        },
    )
    .unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    let out = result.bytes.take().unwrap();
    assert_eq!(charts(&out, "销售")[0].at.as_deref(), Some("E2:L16"));
    // 紧贴上边加的：整个往下挪；图里面加的：变长。
    let mut result = edit(&source, &open(), &add_rows("销售", 1)).unwrap();
    let out = result.bytes.take().unwrap();
    assert_eq!(charts(&out, "销售")[0].at.as_deref(), Some("E3:L17"));
    let mut result = edit(&source, &open(), &add_rows("销售", 15)).unwrap();
    let out = result.bytes.take().unwrap();
    assert_eq!(charts(&out, "销售")[0].at.as_deref(), Some("E2:L17"));
    // 删最后盖住的那一行：图短一行。
    let mut result = edit(
        &source,
        &open(),
        &Edit {
            delete_rows: vec![DeleteRows {
                sheet: "销售".into(),
                rows: vec![16],
            }],
            ..Edit::default()
        },
    )
    .unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    let out = result.bytes.take().unwrap();
    assert_eq!(charts(&out, "销售")[0].at.as_deref(), Some("E2:L15"));
}

#[test]
fn new_charts_stay_inside_the_sheet() {
    let source = samples::charts_xlsx();
    for at in ["XFA1", "XFD1", "A1048562"] {
        let why = rejected(
            &source,
            &req(
                json!({ "add": [{ "sheet": "销售", "type": "line", "data": "A1:C13", "at": at }] }),
            ),
        );
        assert!(why.contains("超出 Excel 的最后一列"), "{at}: {why}");
    }
    let (out, _) = ok(
        &source,
        &req(json!({ "add": [
            { "sheet": "销售", "type": "line", "data": "A1:C13", "at": "XFC1", "size": { "cols": 1, "rows": 2 } },
            { "sheet": "销售", "type": "line", "data": "A1:C13", "at": "A1048561" },
        ] })),
    );
    let sales = charts(&out, "销售");
    assert_eq!(sales[2].at.as_deref(), Some("XFC1:XFC2"));
    assert_eq!(sales[3].at.as_deref(), Some("A1048561:H1048575"));
}

#[test]
fn title_edits_keep_its_format_and_new_series_skip_hidden_numbers() {
    let source = samples::charts_xlsx();
    let xml = part(&source, "xl/charts/chart1.xml").unwrap();
    let styled = xml
        .replace(
            "<a:rPr lang=\"zh-CN\"/>",
            "<a:rPr lang=\"zh-CN\" sz=\"1800\" b=\"1\"/>",
        )
        .replace(
            "</c:tx><c:overlay val=\"0\"/></c:title>",
            "</c:tx><c:layout><c:manualLayout><c:x val=\"0.3\"/></c:manualLayout></c:layout><c:overlay val=\"0\"/><c:spPr><a:solidFill><a:srgbClr val=\"FFFF00\"/></a:solidFill></c:spPr></c:title>",
        )
        .replace(
            "<c:gapWidth val=\"150\"/>",
            "<c:gapWidth val=\"150\"/><c:extLst><c:ext uri=\"{02D57815-91ED-43cb-92C2-25804820EDAC}\"><c15:filteredBarSeries xmlns:c15=\"http://schemas.microsoft.com/office/drawing/2012/chart\"><c15:ser><c:idx val=\"2\"/><c:order val=\"2\"/><c:val><c:numRef><c:f>'销售'!$C$2:$C$13</c:f></c:numRef></c:val></c15:ser></c15:filteredBarSeries></c:ext></c:extLst>",
        );
    assert_ne!(styled, xml);
    let source = with_part(&source, "xl/charts/chart1.xml", &styled);
    let (out, _) = ok(
        &source,
        &req(
            json!({ "edit": [{ "sheet": "销售", "chart": 1, "title": "收支", "data": "A1:C4", "series_in": "rows" }] }),
        ),
    );
    let new = part(&out, "xl/charts/chart1.xml").unwrap();
    for kept in [
        "sz=\"1800\" b=\"1\"",
        "<c:manualLayout><c:x val=\"0.3\"/>",
        "<a:srgbClr val=\"FFFF00\"/>",
        "<a:t>收支</a:t>",
    ] {
        assert!(new.contains(kept), "{kept}: {new}");
    }
    assert!(!new.contains("月度收支"));
    // 三个系列：前两个留原来的编号，新的一个跳过藏起来的系列用的 2。
    assert_eq!(charts(&out, "销售")[0].series.len(), 3);
    assert_eq!(new.matches("<c:idx val=\"2\"/>").count(), 1, "{new}");
    assert!(
        new.contains("<c:idx val=\"3\"/><c:order val=\"3\"/>"),
        "{new}"
    );
}

/// 借本机 Excel：新建柱形图和饼图、改标题、去掉标题、柱 ↔ 折线换类型、在数据中间插一行，再删掉一张表上的
/// 全部图（整个 drawing 去掉），打开不要修复（要修复时 Excel 会停在对话框上、脚本超时），重算保存后读回，图和
/// 引用都对。
#[cfg(target_os = "macos")]
#[test]
#[ignore = "借本机 Microsoft Excel 打开合成样本、重算并保存临时副本"]
fn excel_opens_charts_without_repair() {
    use std::process::Command;
    let source = samples::charts_xlsx();
    let (out, _) = ok(
        &source,
        &req(json!({
            "add": [
                { "sheet": "销售", "type": "column", "data": "A1:C13", "title": "新柱形图" },
                { "sheet": "汇总", "type": "pie", "data": "'销售'!A1:B13", "title": "新饼图" },
            ],
            "edit": [
                { "sheet": "销售", "chart": 1, "title": "改过的标题", "type": "line" },
                { "sheet": "销售", "chart": 2, "title": "", "type": "column" },
                { "sheet": "汇总", "chart": 1, "type": "column", "data": "'销售'!A1:C13" },
            ],
        })),
    );
    let mut result = edit(&out, &open(), &add_rows("销售", 6)).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    let out = result.bytes.take().unwrap();
    // 汇总上的两张图都删掉：drawing、它的关系、表上的 <drawing> 一起去掉。
    let (out, _) = ok(
        &out,
        &req(json!({ "delete": [
            { "sheet": "汇总", "chart": 1 },
            { "sheet": "汇总", "chart": 2 },
        ] })),
    );
    assert!(
        !part(&out, "xl/worksheets/sheet2.xml")
            .unwrap()
            .contains("<drawing")
    );
    let dir = std::env::temp_dir().join(format!("engine-excel-chart-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join(format!("charts-{}.xlsx", std::process::id()));
    std::fs::write(&input, &out).unwrap();
    assert!(
        Command::new("/usr/bin/open")
            .args(["-g", "-b", "com.microsoft.Excel"])
            .arg(&input)
            .status()
            .unwrap()
            .success()
    );
    let script = r#"on run argv
set testName to item 1 of argv
tell application "Microsoft Excel"
    with timeout of 45 seconds
        repeat 100 times
            if exists workbook testName then exit repeat
            delay 0.2
        end repeat
        set testBook to workbook testName
        try
            repeat with i from 1 to (count of worksheets of testBook)
                calculate (worksheet i of testBook)
            end repeat
            save testBook
        on error msg number num
            close testBook saving no
            error msg number num
        end try
        close testBook saving no
    end timeout
end tell
end run"#;
    let run = Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(script)
        .arg(input.file_name().unwrap())
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "Excel 未完成打开、重算和保存：{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let back = std::fs::read(&input).unwrap();
    assert_ne!(back, out, "Excel 没有另存");
    let all = charts(&back, "");
    let text = format!("{all:?}");
    let on = |s: &str| all.iter().filter(|c| c.sheet == s).count();
    assert_eq!((on("销售"), on("汇总")), (3, 0), "{text}");
    let titles: Vec<Option<&str>> = all.iter().map(|c| c.title.as_deref()).collect();
    assert_eq!(
        titles,
        [Some("改过的标题"), None, Some("新柱形图")],
        "{text}"
    );
    let kinds: Vec<&str> = all.iter().map(|c| c.kind.as_str()).collect();
    assert_eq!(kinds, ["line", "column", "column"], "{text}");
    for c in &all {
        for s in &c.series {
            let v = s.values.as_deref().unwrap_or_default();
            assert!(v.ends_with("$14"), "{text}");
        }
    }
    // 插的那行（第 7 行）在，合计挪到第 16 行、Excel 重算过。
    let book = Book::open(&back, &open()).unwrap();
    let sales = book.sheet("销售").unwrap();
    assert_eq!(sales.cell(1, 7).unwrap().value, Value::Text("新".into()));
    assert_eq!(
        sales.cell(2, 16).unwrap().formula.as_deref(),
        Some("SUM(B2:B14)")
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn rows_after_the_last_month_grow_into_the_charts() {
    let source = samples::charts_xlsx();
    let result = edit(&source, &open(), &add_rows("销售", 13)).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    let about: Vec<&String> = result
        .warnings
        .iter()
        .filter(|w| w.contains("的数据（") && w.ends_with("扩进了新行"))
        .collect();
    assert_eq!(about.len(), 3, "{:?}", result.warnings);
    assert!(
        about[0].starts_with("表「销售」的图 1「月度收支」的数据（"),
        "{}",
        about[0]
    );
    assert!(about[2].starts_with("表「汇总」的图 1"), "{}", about[2]);
    // 同一个引用只说一次
    assert_eq!(
        about[0].matches("'销售'!$A$2:$A$13").count(),
        1,
        "{}",
        about[0]
    );
    // 分类、值都扩进了第 14 行，系列名不动；别的表上的图（汇总）也扩
    let out = result.bytes.unwrap();
    let sales = charts(&out, "销售");
    assert_eq!(
        refs(&sales[0])[0],
        (
            "'销售'!$B$1".to_string(),
            "'销售'!$A$2:$A$14".to_string(),
            "'销售'!$B$2:$B$14".to_string()
        )
    );
    assert_eq!(
        charts(&out, "汇总")[0].series[0].values.as_deref(),
        Some("'销售'!$B$2:$B$14")
    );
    // 加在中间的不算「末尾」，只是挪（第 5 行后）
    let result = edit(&source, &open(), &add_rows("销售", 5)).unwrap();
    assert!(
        !result
            .warnings
            .iter()
            .any(|w| w.contains("扩进了新行") && w.contains("的图"))
    );
    // 隔一行加的不扩
    let result = edit(&source, &open(), &add_rows("销售", 14)).unwrap();
    let out = result.bytes.unwrap();
    assert_eq!(
        charts(&out, "销售")[0].series[0].values.as_deref(),
        Some("'销售'!$B$2:$B$13")
    );
}

#[test]
fn chart_refusals_say_what_to_write() {
    let source = samples::charts_xlsx();
    // 顶层的 sheet 不起作用（清单里没有）
    let why = rejected(
        &source,
        &req(json!({ "sheet": "销售", "delete": [{ "chart": 1 }] })),
    );
    assert!(
        why.starts_with("sheet 要写在每一项里（顶层的 sheet 不起作用）"),
        "{why}"
    );
    let why = rejected(
        &source,
        &req(json!({ "sheet": "销售", "edit": [{ "chart": 1, "title": "x" }] })),
    );
    assert!(why.starts_with("sheet 要写在每一项里"), "{why}");
    // 只给 series_in
    let why = rejected(
        &source,
        &req(json!({ "edit": [{ "sheet": "销售", "chart": 1, "series_in": "rows" }] })),
    );
    assert!(why.contains("series_in 要和 data 一起给"), "{why}");
    // 换成饼图只提醒一次
    let result = chart(
        &source,
        &open(),
        &req(
            json!({ "check_only": true, "edit": [{ "sheet": "销售", "chart": 1, "type": "pie" }] }),
        ),
    )
    .unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    let pie: Vec<&String> = result
        .warnings
        .iter()
        .filter(|w| w.contains("饼图只画第一个系列"))
        .collect();
    assert_eq!(pie.len(), 1, "{:?}", result.warnings);
}

#[test]
fn outline_lists_charts_and_trims_them_when_there_are_many() {
    let source = samples::charts_xlsx();
    let book = Book::open(&source, &open()).unwrap();
    let o = book.outline().unwrap();
    assert_eq!(o.charts, charts(&source, ""));
    let text = o.text();
    assert!(
        text.contains("1. 柱形图「月度收支」，在 E2:L16：分类 '销售'!$A$2:$A$13；系列「收入」'销售'!$B$2:$B$13、「支出」'销售'!$C$2:$C$13"),
        "{text}"
    );
    assert!(text.contains("「汇总」"), "{text}");
    // 只看一张表：概况和图都只有它的。
    let one = book.outline_sheet("汇总").unwrap();
    assert_eq!(one.sheets.len(), 1);
    assert!(one.text().starts_with(".xlsx，2 张表。"), "{}", one.text());
    assert!(one.charts.iter().all(|c| c.sheet == "汇总") && one.charts.len() == 1);
    assert!(
        one.text().contains("；图 1 张\n  1. 饼图"),
        "{}",
        one.text()
    );
    assert!(matches!(
        book.outline_sheet("没有"),
        Err(Error::NoSheet { .. })
    ));

    // 35 张图、每张 4 个系列：整份只写 30 张、3 个系列；只看一张表全写。
    let many: Vec<_> = (0..35)
        .map(|i| json!({ "sheet": "销售", "type": "line", "data": "A1:C5", "series_in": "rows", "title": format!("图{i}") }))
        .collect();
    let (out, _) = ok(&source, &req(json!({ "add": many })));
    let book = Book::open(&out, &open()).unwrap();
    let o = book.outline().unwrap();
    assert_eq!(o.charts.len(), 38);
    let text = o.text();
    let lines = text
        .lines()
        .filter(|l| l.starts_with("  ") && l.contains(". "))
        .count();
    assert_eq!(lines, 30, "{text}");
    assert!(text.contains("等 4 个系列"), "{text}");
    assert!(text.contains("；图 37 张"), "{text}");
    assert!(text.contains("  还有 7 张没列出"), "{text}");
    assert!(
        text.contains("「汇总」") && text.contains("；图 1 张"),
        "{text}"
    );
    assert!(
        text.ends_with("图多，只列了前 30 张：写 sheet 看某张表上的全部图。"),
        "{text}"
    );
    let full = book.outline_sheet("销售").unwrap().text();
    let lines = full
        .lines()
        .filter(|l| l.starts_with("  ") && l.contains(". "))
        .count();
    assert_eq!(lines, 37, "{full}");
    assert!(
        !full.contains("等 4 个系列") && !full.contains("图多"),
        "{full}"
    );
}

#[test]
fn outline_still_works_when_a_chart_part_is_broken() {
    let source = samples::charts_xlsx();
    let broken = with_part(&source, "xl/charts/chart1.xml", "<c:chartSpace");
    let o = Book::open(&broken, &open()).unwrap().outline().unwrap();
    assert!(o.charts.is_empty());
    assert!(o.text().contains("图表读不出（部件坏了）"), "{}", o.text());
}
