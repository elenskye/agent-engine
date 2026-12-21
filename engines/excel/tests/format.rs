//! 设格式（`excel_format`）：数字格式读回照新格式显示、字体底色边框对齐、列宽行高冻结、合并格、整列整行、
//! 拒绝的情形；最后一个是借本机 Excel 的验收（`#[ignore]`）。
#![cfg(feature = "samples")]

mod common;
use common::zip::part_text as part;
use engine_excel::edit::{NewSheet, create};
use engine_excel::format::{
    CellFormat, CellLook, ColumnWidth, FormatRequest, Freeze, RowHeight, format, layout, look,
};
use engine_excel::{Book, Error, Open, samples};

fn open() -> Open<'static> {
    Open::new("t.xlsx")
}

fn run(data: &[u8], request: &FormatRequest) -> Vec<u8> {
    let out = format(data, &open(), request).unwrap();
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    out.bytes.unwrap()
}

fn rejected(data: &[u8], request: &FormatRequest) -> Vec<String> {
    let out = format(data, &open(), request).unwrap();
    assert!(out.bytes.is_none());
    out.rejected
}

fn cells(sheet: &str, range: &str, f: impl FnOnce(&mut CellFormat)) -> CellFormat {
    let mut c = CellFormat {
        sheet: sheet.into(),
        range: range.into(),
        ..CellFormat::default()
    };
    f(&mut c);
    c
}

fn of(cells: Vec<CellFormat>) -> FormatRequest {
    FormatRequest {
        cells,
        ..FormatRequest::default()
    }
}

fn shown(data: &[u8], sheet: &str, col: u32, row: u32) -> String {
    let book = Book::open(data, &open()).unwrap();
    book.sheet(sheet).unwrap().cell(col, row).unwrap().display()
}

fn new_book(rows: &[&[&str]]) -> Vec<u8> {
    create(
        &[NewSheet {
            name: "表".into(),
            rows: rows
                .iter()
                .map(|r| r.iter().map(|s| s.to_string()).collect())
                .collect(),
        }],
        None,
    )
    .unwrap()
    .bytes
    .unwrap()
}

/// 一张表的工作簿：表的 XML 原样（可带前缀、没有 r 的行和格子、拆分窗格），样式表可以不给。
fn raw_book(sheet: &str, styles: Option<&str>) -> Vec<u8> {
    let types = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>{}</Types>"#,
        if styles.is_some() {
            r#"<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>"#
        } else {
            ""
        }
    );
    let rels = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>{}</Relationships>"#,
        if styles.is_some() {
            r#"<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>"#
        } else {
            ""
        }
    );
    let mut parts: Vec<(&str, &[u8])> = vec![
        ("[Content_Types].xml", types.as_bytes()),
        ("_rels/.rels", br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#),
        ("xl/workbook.xml", r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="表" sheetId="1" r:id="rId1"/></sheets></workbook>"#.as_bytes()),
        ("xl/_rels/workbook.xml.rels", rels.as_bytes()),
        ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
    ];
    if let Some(s) = styles {
        parts.push(("xl/styles.xml", s.as_bytes()));
    }
    samples::zipped(&parts)
}

#[test]
fn a_percent_column_reads_back_as_percent_and_the_rest_stays() {
    let data = new_book(&[
        &["项目", "比例", "金额"],
        &["甲", "0.125", "3000"],
        &["乙", "0.5", "=C2*2"],
    ]);
    let before = look(&data, &open(), "表", "C2").unwrap();
    let out = run(
        &data,
        &of(vec![
            cells("", "B", |c| {
                c.number_format = Some("0.0%".into());
                c.bold = Some(true);
            }),
            cells("", "C2", |c| c.number_format = Some("yyyy-mm-dd".into())),
        ]),
    );
    assert_eq!(shown(&out, "表", 2, 2), "12.5%");
    assert_eq!(shown(&out, "表", 2, 3), "50%");
    assert_eq!(shown(&out, "表", 3, 2), "1908-03-18");
    let b2 = look(&out, &open(), "表", "B2").unwrap();
    assert_eq!((b2.number_format.as_str(), b2.bold), ("0.0%", true));
    // 表头那格原来加粗，叠加以后还是加粗、多了百分比
    assert_eq!(
        look(&out, &open(), "表", "B1").unwrap().number_format,
        "0.0%"
    );
    // 没点名的格子、公式照旧
    assert_eq!(look(&out, &open(), "表", "C3").unwrap(), before);
    let book = Book::open(&out, &open()).unwrap();
    assert_eq!(
        book.sheet("表")
            .unwrap()
            .cell(3, 3)
            .unwrap()
            .formula
            .as_deref(),
        Some("C2*2")
    );
    // 整列的格式写在 <cols> 的 style 上，空着的 B10 也是百分比
    assert_eq!(
        look(&out, &open(), "表", "B10").unwrap().number_format,
        "0.0%"
    );
}

#[test]
fn fonts_fills_borders_alignment_and_their_removal() {
    let data = new_book(&[&["a", "b", "c"], &["1", "2", "3"], &["4", "5", "6"]]);
    let out = run(
        &data,
        &of(vec![
            cells("", "A2:C3", |c| {
                c.italic = Some(true);
                c.underline = Some(true);
                c.font_size = Some(14.0);
                c.font_color = Some("#c00000".into());
                c.fill = Some("#FFF2CC".into());
                c.align = Some("center".into());
                c.valign = Some("top".into());
                c.wrap = Some(true);
                c.border = Some("outline".into());
            }),
            // 第二处叠在第一处上面
            cells("", "B3", |c| c.bold = Some(true)),
        ]),
    );
    let at = |a: &str| look(&out, &open(), "表", a).unwrap();
    let a2 = at("A2");
    assert_eq!(
        a2,
        CellLook {
            number_format: "General".into(),
            italic: true,
            underline: true,
            font_size: Some(14.0),
            font_color: Some("#C00000".into()),
            fill: Some("#FFF2CC".into()),
            align: Some("center".into()),
            valign: Some("top".into()),
            wrap: true,
            border: [Some("thin".into()), None, Some("thin".into()), None],
            ..CellLook::default()
        }
    );
    assert_eq!(
        at("C3").border,
        [None, Some("thin".into()), None, Some("thin".into())]
    );
    assert_eq!(at("B2").border, [None, None, Some("thin".into()), None]);
    let b3 = at("B3");
    assert!(b3.bold && b3.italic && b3.fill.is_some());
    assert_eq!(at("A1"), look(&data, &open(), "表", "A1").unwrap());
    // 去掉：底色、边框、换行、颜色
    let back = run(
        &out,
        &of(vec![cells("", "A2:C3", |c| {
            c.fill = Some(String::new());
            c.border = Some("none".into());
            c.wrap = Some(false);
            c.font_color = Some(String::new());
            c.italic = Some(false);
            c.underline = Some(false);
            c.bold = Some(false);
        })]),
    );
    let a2 = look(&back, &open(), "表", "B3").unwrap();
    assert_eq!(
        (
            a2.fill,
            a2.border,
            a2.wrap,
            a2.font_color,
            a2.italic,
            a2.bold
        ),
        (None, [None, None, None, None], false, None, false, false)
    );
    assert_eq!(a2.align.as_deref(), Some("center"));
}

#[test]
fn widths_heights_and_freezing() {
    let data = samples::structure_xlsx();
    let before = layout(&data, &open(), "数据").unwrap();
    let out = run(
        &data,
        &FormatRequest {
            columns: vec![ColumnWidth {
                sheet: "数据".into(),
                cols: "B:C".into(),
                width: 18.5,
            }],
            rows: vec![RowHeight {
                sheet: "数据".into(),
                rows: "3:4".into(),
                height: 30.0,
            }],
            freeze: vec![Freeze {
                sheet: "数据".into(),
                cell: "B4".into(),
            }],
            ..FormatRequest::default()
        },
    );
    let after = layout(&out, &open(), "数据").unwrap();
    assert_eq!(before.frozen, None);
    assert_eq!(after.frozen.as_deref(), Some("B4"));
    assert!(after.widths.contains(&(2, 3, 18.5)) || after.widths.contains(&(2, 2, 18.5)));
    // 原来的 A 列和隐藏的 D 列照旧
    assert!(after.widths.contains(&(1, 1, 14.0)) && after.widths.contains(&(4, 4, 0.0)));
    assert!(after.heights.contains(&(3, 30.0)) && after.heights.contains(&(4, 30.0)));
    let xml = part(&out, "xl/worksheets/sheet1.xml");
    assert!(xml.contains(r#"<col min="4" max="4" width="0" hidden="1" customWidth="1"/>"#));
    // 取消冻结
    let back = run(
        &out,
        &FormatRequest {
            freeze: vec![Freeze {
                sheet: "数据".into(),
                cell: String::new(),
            }],
            ..FormatRequest::default()
        },
    );
    assert_eq!(layout(&back, &open(), "数据").unwrap().frozen, None);
    assert!(!part(&back, "xl/worksheets/sheet1.xml").contains("<pane"));
}

#[test]
fn a_split_pane_becomes_frozen_with_a_warning() {
    let sheet = r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetViews><sheetView workbookViewId="0" topLeftCell="C5"><pane xSplit="2000" ySplit="1500" topLeftCell="C5" activePane="bottomRight"/><selection pane="topRight"/><selection pane="bottomRight" activeCell="D7" sqref="D7"/></sheetView></sheetViews><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData></worksheet>"#;
    let data = raw_book(sheet, None);
    let result = format(
        &data,
        &open(),
        &FormatRequest {
            freeze: vec![Freeze {
                sheet: String::new(),
                cell: "A2".into(),
            }],
            ..FormatRequest::default()
        },
    )
    .unwrap();
    assert!(
        result.warnings[0].contains("拆分窗格"),
        "{:?}",
        result.warnings
    );
    let out = result.bytes.unwrap();
    assert_eq!(
        layout(&out, &open(), "").unwrap().frozen.as_deref(),
        Some("A2")
    );
    let xml = part(&out, "xl/worksheets/sheet1.xml");
    assert!(xml.contains(r#"<pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/><selection pane="bottomLeft" activeCell="A2" sqref="A2"/>"#), "{xml}");
}

#[test]
fn a_workbook_without_styles_gets_one() {
    let data = samples::platform_xlsx();
    let out = run(
        &data,
        &of(vec![cells("", "A2:D2", |c| {
            c.bold = Some(true);
            c.border = Some("bottom".into());
        })]),
    );
    assert!(part(&out, "xl/_rels/workbook.xml.rels").contains("/styles"));
    assert!(part(&out, "[Content_Types].xml").contains("/xl/styles.xml"));
    assert!(look(&out, &open(), "", "C2").unwrap().bold);
    assert!(!look(&out, &open(), "", "C3").unwrap().bold);
    assert_eq!(shown(&out, "岗位与薪资", 3, 3), "48200");
}

#[test]
fn prefixed_xml_and_cells_without_addresses() {
    let sheet = r#"<x:worksheet xmlns:x="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><x:sheetData><x:row><x:c><x:v>1</x:v></x:c><x:c><x:v>2</x:v></x:c></x:row><x:row><x:c><x:v>3</x:v></x:c></x:row></x:sheetData></x:worksheet>"#;
    let styles = r#"<x:styleSheet xmlns:x="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><x:fonts count="1"><x:font><x:sz val="11"/></x:font></x:fonts><x:fills count="1"><x:fill><x:patternFill patternType="none"/></x:fill></x:fills><x:borders count="1"><x:border/></x:borders><x:cellXfs count="1"><x:xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></x:cellXfs></x:styleSheet>"#;
    let data = raw_book(sheet, Some(styles));
    let out = run(
        &data,
        &of(vec![cells("", "C1:C3", |c| c.bold = Some(true))]),
    );
    let xml = part(&out, "xl/worksheets/sheet1.xml");
    assert!(
        xml.contains(r#"<c r="A1"><v>1</v></c><c r="B1"><v>2</v></c><c r="C1" s="1"/>"#),
        "{xml}"
    );
    assert!(
        xml.contains(r#"<row r="3"><c r="C3" s="1"/></row>"#),
        "{xml}"
    );
    assert!(part(&out, "xl/styles.xml").contains("<font><b/><sz val=\"11\"/></font>"));
    // 改写过的部件换成默认命名空间（`docs/decisions.md`「复制表和别的程序写的文件」）
    assert!(
        !xml.contains("<x:") && xml.starts_with("<worksheet xmlns="),
        "{xml}"
    );
    assert_eq!(shown(&out, "表", 1, 2), "3");
}

/// 样本 `xlsx/odd.xlsx`（元素都带 `x:`，共享字符串不在默认位置）：加行、改格子、改表名都能做，改过的部件不再带前缀。
#[test]
fn the_prefixed_sample_takes_rows_cells_and_a_new_name() {
    use engine_excel::edit::{AddRows, Change, Edit, edit};
    use engine_excel::sheets::{RenameSheet, SheetEdit};
    let data = samples::odd_xlsx();
    let request = Edit {
        changes: vec![Change {
            sheet: String::new(),
            cell: "B2".into(),
            value: "43".into(),
        }],
        add_rows: vec![AddRows {
            sheet: String::new(),
            after: 2,
            rows: vec![vec!["梨".into(), "7".into()]],
        }],
        ..Edit::default()
    };
    let out = edit(&data, &open(), &request).unwrap();
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    let out = out.bytes.unwrap();
    assert_eq!(shown(&out, "别的程序", 2, 2), "43");
    assert_eq!(shown(&out, "别的程序", 1, 3), "梨");
    assert_eq!(shown(&out, "别的程序", 3, 6), "跟在 B5 后面");
    assert!(!part(&out, "xl/worksheets/data.xml").contains("<x:"));

    let renamed = engine_excel::sheets::edit(
        &data,
        &open(),
        &SheetEdit {
            rename: vec![RenameSheet {
                sheet: "别的程序".into(),
                to: "数据".into(),
            }],
            ..SheetEdit::default()
        },
    )
    .unwrap();
    assert!(renamed.rejected.is_empty(), "{:?}", renamed.rejected);
    let out = renamed.bytes.unwrap();
    assert!(part(&out, "xl/workbook.xml").contains("<sheet name=\"数据\""));
    assert_eq!(shown(&out, "数据", 2, 2), "42");
}

#[test]
fn whole_rows_and_columns_with_row_styles() {
    // 第 2 行有行样式：整列 B 加底色时，B2 要建出来，不然行样式盖住列样式
    let sheet = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1"><v>1</v></c></row><row r="2" s="1" customFormat="1"><c r="A2"><v>2</v></c></row></sheetData></worksheet>"#;
    let styles = r#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="1"><font><sz val="11"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellXfs count="2"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/><xf numFmtId="0" fontId="0" fillId="0" borderId="0"><alignment horizontal="right"/></xf></cellXfs></styleSheet>"#;
    let data = raw_book(sheet, Some(styles));
    let out = run(
        &data,
        &of(vec![
            cells("", "B", |c| c.fill = Some("#00B050".into())),
            cells("", "4", |c| c.italic = Some(true)),
        ]),
    );
    let at = |a: &str| look(&out, &open(), "", a).unwrap();
    let b2 = at("B2");
    assert_eq!(
        (b2.fill.as_deref(), b2.align.as_deref()),
        (Some("#00B050"), Some("right"))
    );
    assert_eq!(at("B9").fill.as_deref(), Some("#00B050"));
    assert!(at("Z4").italic && !at("Z5").italic);
    assert!(part(&out, "xl/worksheets/sheet1.xml").contains(r#"<row r="4" s="#));
    // 先整列后整行：B4 两样都要有（建出格子，不然行样式盖住列样式）
    let b4 = at("B4");
    assert_eq!((b4.fill.as_deref(), b4.italic), (Some("#00B050"), true));
    assert!(part(&out, "xl/worksheets/sheet1.xml").contains(r#"<c r="B4" s="#));
    // 反过来先整行后整列：B4 也是两样都有
    let out = run(
        &data,
        &of(vec![
            cells("", "4", |c| c.italic = Some(true)),
            cells("", "B", |c| c.fill = Some("#00B050".into())),
        ]),
    );
    let b4 = look(&out, &open(), "", "B4").unwrap();
    assert_eq!((b4.fill.as_deref(), b4.italic), (Some("#00B050"), true));
}

#[test]
fn new_column_ranges_take_the_default_width_from_base_width() {
    // 没写 defaultColWidth：按 baseColWidth=10 推出默认宽 11.42578125（80 像素），补出来的列段用它
    let sheet = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetFormatPr baseColWidth="10" defaultRowHeight="16"/><cols><col min="1" max="1" width="20" customWidth="1"/></cols><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData></worksheet>"#;
    let data = raw_book(sheet, None);
    let out = run(&data, &of(vec![cells("", "A:C", |c| c.bold = Some(true))]));
    let xml = part(&out, "xl/worksheets/sheet1.xml");
    assert!(
        xml.contains(r#"<col min="2" max="3" width="11.42578125" style="#),
        "{xml}"
    );
    // 都不写时是 Excel 平常的 9.140625
    let sheet = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData></worksheet>"#;
    let out = run(
        &raw_book(sheet, None),
        &of(vec![cells("", "B", |c| c.bold = Some(true))]),
    );
    assert!(
        part(&out, "xl/worksheets/sheet1.xml")
            .contains(r#"<col min="2" max="2" width="9.140625" style="#)
    );
}

#[test]
fn merged_cells_grow_the_range() {
    let data = samples::structure_xlsx();
    let result = format(
        &data,
        &open(),
        &of(vec![cells("数据", "B1", |c| {
            c.border = Some("outline".into())
        })]),
    )
    .unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    assert!(
        result.warnings[0].contains("扩成 A1:D1"),
        "{:?}",
        result.warnings
    );
    assert!(result.preview[0].contains("A1:D1"));
    let out = result.bytes.unwrap();
    assert_eq!(
        look(&out, &open(), "数据", "D1").unwrap().border[1].as_deref(),
        Some("thin")
    );
}

#[test]
fn what_is_refused() {
    let data = samples::structure_xlsx();
    let why = rejected(
        &data,
        &of(vec![cells("锁定", "A1", |c| c.bold = Some(true))]),
    );
    assert!(why[0].contains("设了保护"), "{why:?}");
    let why = rejected(
        &data,
        &of(vec![
            cells("数据", "B:C", |c| c.border = Some("outline".into())),
            cells("数据", "A1:Z5000", |c| c.bold = Some(true)),
            cells("数据", "B2", |c| c.fill = Some("红色".into())),
            cells("数据", "B2", |c| c.number_format = Some("\"元".into())),
            cells("数据", "B2", |_| {}),
            cells("没有", "B2", |c| c.bold = Some(true)),
            cells("数据", "B2:B", |c| c.bold = Some(true)),
        ]),
    );
    assert_eq!(why.len(), 6, "{why:?}");
    assert!(why[0].contains("外框只能用在有界范围"));
    assert!(why[1].contains("底色") || why[1].contains("fill"));
    assert!(why[2].contains("引号"));
    assert!(why[3].contains("没有给要改的样子"));
    assert!(why[4].contains("没有叫「没有」的表"));
    assert!(why[5].contains("不是范围的写法"));
    let why = rejected(
        &data,
        &of(vec![cells("数据", "A1:Z5000", |c| c.bold = Some(true))]),
    );
    assert!(why[0].contains("超过 100000 格"), "{why:?}");
    // 整份做不了的是错误
    let csv = samples::csv_samples().remove(0).1;
    assert_eq!(
        format(
            &csv,
            &Open::new("a.csv"),
            &of(vec![cells("", "A1", |c| c.bold = Some(true))])
        )
        .err(),
        Some(Error::CsvNoFormat)
    );
    assert!(matches!(
        format(&data, &open(), &FormatRequest::default()),
        Err(Error::InvalidEdit(_))
    ));
    // 预览也生成、也核对，只是不交文件
    let preview = format(
        &data,
        &open(),
        &FormatRequest {
            check_only: true,
            ..of(vec![cells("数据", "B2", |c| c.bold = Some(true))])
        },
    )
    .unwrap();
    assert!(preview.rejected.is_empty() && preview.bytes.is_none());
    assert_eq!(preview.preview, ["表「数据」B2：加粗"]);
}

#[test]
fn the_tool_describes_each_change() {
    use engine_core::Cancel;
    use engine_core::call::LocalHost;
    let dir = std::env::temp_dir().join(format!("engine-excel-format-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("budget.xlsx");
    std::fs::write(&file, samples::budget_xlsx()).unwrap();
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    let out = engine_excel::tools::call(
        "excel_format",
        &serde_json::json!({
            "file": file.to_string_lossy(),
            "ops": [
                {
                    "action": "format_cells",
                    "sheet": "预算 表",
                    "range": "E3:E5",
                    "number_format": "0.0%",
                    "bold": true
                },
                { "action": "set_column_width", "sheet": "预算 表", "range": "A", "width": 20 },
                { "action": "freeze", "sheet": "预算 表", "range": "A3" }
            ]
        }),
        &host.ctx(&cancel),
    )
    .unwrap();
    assert!(
        out.text.contains("表「预算 表」E3:E5：数字格式 0.0%、加粗"),
        "{}",
        out.text
    );
    assert!(out.text.contains("表「预算 表」A 列：列宽 20"));
    assert!(out.text.contains("表「预算 表」：冻结第 1–2 行（A3）"));
    assert_eq!(out.attachments.len(), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

/// 借本机 Excel：打开引擎设过格式的文件（不弹修复）、另存，再读回：数字格式、加粗、列宽、冻结都还在。
#[test]
#[ignore = "借本机 Microsoft Excel 打开设过格式的合成样本并另存临时副本"]
fn excel_opens_formatted_files() {
    use std::{fs, process::Command};
    let source = new_book(&[
        &["项目", "比例", "日期"],
        &["甲", "0.125", "46000"],
        &["乙", "0.5", "46001"],
    ]);
    let request = FormatRequest {
        cells: vec![
            cells("", "B", |c| c.number_format = Some("0.0%".into())),
            cells("", "C2:C3", |c| {
                c.number_format = Some("yyyy-mm-dd".into());
                c.fill = Some("#FFF2CC".into());
                c.border = Some("all".into());
            }),
            cells("", "1", |c| {
                c.bold = Some(true);
                c.align = Some("center".into());
            }),
        ],
        columns: vec![ColumnWidth {
            sheet: String::new(),
            cols: "C".into(),
            width: 16.0,
        }],
        rows: vec![RowHeight {
            sheet: String::new(),
            rows: "1".into(),
            height: 24.0,
        }],
        freeze: vec![Freeze {
            sheet: String::new(),
            cell: "B2".into(),
        }],
        ..FormatRequest::default()
    };
    let formatted = run(&source, &request);
    let no_styles = run(
        &samples::platform_xlsx(),
        &of(vec![cells("", "A2:D2", |c| c.bold = Some(true))]),
    );
    let dir = std::env::temp_dir().join(format!("engine-excel-format-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    for (name, bytes) in [("formatted", formatted), ("nostyles", no_styles)] {
        let input = dir.join(format!("{name}-{}.xlsx", std::process::id()));
        fs::write(&input, bytes).unwrap();
        assert!(
            Command::new("/usr/bin/open")
                .args(["-g", "-b", "com.microsoft.Excel"])
                .arg(&input)
                .status()
                .unwrap()
                .success()
        );
        // 弹了「修复」的话工作簿打不开（或名字变了），下面就等不到它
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
            "Excel 没有打开、另存：{}",
            String::from_utf8_lossy(&run.stderr)
        );
        let saved = fs::read(&input).unwrap();
        if name == "formatted" {
            assert_eq!(shown(&saved, "表", 2, 2), "12.5%");
            assert_eq!(shown(&saved, "表", 3, 2), "2025-12-09");
            let b1 = look(&saved, &open(), "表", "B1").unwrap();
            assert!(b1.bold, "{b1:?}");
            let c2 = look(&saved, &open(), "表", "C2").unwrap();
            // Excel 存回时把 `-` 写成转义的 `\-`，显示一样
            assert_eq!(c2.number_format.replace('\\', ""), "yyyy-mm-dd");
            assert_eq!(c2.fill.as_deref(), Some("#FFF2CC"));
            assert_eq!(c2.border[3].as_deref(), Some("thin"));
            let l = layout(&saved, &open(), "表").unwrap();
            assert_eq!(l.frozen.as_deref(), Some("B2"));
            assert!(
                l.widths
                    .iter()
                    .any(|w| w.0 <= 3 && 3 <= w.1 && (w.2 - 16.0).abs() < 1.0),
                "{:?}",
                l.widths
            );
        } else {
            assert!(look(&saved, &open(), "", "B2").unwrap().bold);
        }
    }
    fs::remove_dir_all(dir).unwrap();
}
