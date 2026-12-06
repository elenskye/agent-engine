//! `excel_chart`：列出、新建、改、删图表，增删行列时图跟着移，和写出后的独立核对。
#![cfg(feature = "samples")]

use engine_excel::chart::{ChartInfo, ChartRequest, chart, list, list_text};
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
    let text = list_text(&all, "");
    assert!(text.contains("表「销售」上有 2 张图"), "{text}");
    assert!(text.contains("折线图（没有标题），在 E18:L32"), "{text}");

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
            "'数据'!$B$1".into(),
            "'数据'!$A$2:$A$5".into(),
            "'数据'!$B$2:$B$5".into()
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
    assert_eq!(c.series[0].values.as_deref(), Some("'数据'!$B$2:$B$4"));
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

/// 借本机 Excel：新建柱形图和饼图、改标题、在数据中间插一行，打开不要修复（要修复时 Excel 会停在对话框上、
/// 脚本超时），重算保存后读回，图和引用都对。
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
                { "sheet": "销售", "chart": 1, "title": "改过的标题" },
                { "sheet": "销售", "chart": 2, "type": "bar" },
                { "sheet": "汇总", "chart": 1, "type": "column", "data": "'销售'!A1:C13" },
            ],
        })),
    );
    let mut result = edit(&out, &open(), &add_rows("销售", 6)).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    let out = result.bytes.take().unwrap();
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
    let text = list_text(&all, "");
    let on = |s: &str| all.iter().filter(|c| c.sheet == s).count();
    assert_eq!((on("销售"), on("汇总")), (3, 2), "{text}");
    let titles: Vec<Option<&str>> = all.iter().map(|c| c.title.as_deref()).collect();
    for t in ["改过的标题", "新柱形图", "新饼图"] {
        assert!(titles.contains(&Some(t)), "{text}");
    }
    let kinds: Vec<&str> = all.iter().map(|c| c.kind.as_str()).collect();
    assert_eq!(
        kinds,
        ["column", "bar", "column", "column", "pie"],
        "{text}"
    );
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
