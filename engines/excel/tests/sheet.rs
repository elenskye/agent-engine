//! `excel_sheet`：工作表的增删、改名、挪动、隐藏、复制，和写出后的独立核对。
#![cfg(feature = "samples")]

use engine_excel::sheets::{AddSheet, CopySheet, MoveSheet, RenameSheet, SheetEdit, edit};
use engine_excel::{Book, Cancel, Error, Open, Value, Visibility, samples, verify};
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

fn names(bytes: &[u8]) -> Vec<(String, Visibility)> {
    Book::open(bytes, &open())
        .unwrap()
        .sheets
        .iter()
        .map(|s| (s.name.clone(), s.visibility))
        .collect()
}

fn ok(source: &[u8], req: &SheetEdit) -> (Vec<u8>, engine_excel::edit::EditResult) {
    let mut result = edit(source, &open(), req).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    (result.bytes.take().unwrap(), result)
}

fn rejected(source: &[u8], req: &SheetEdit) -> String {
    let result = edit(source, &open(), req).unwrap();
    assert!(result.bytes.is_none());
    assert!(!result.rejected.is_empty());
    result.rejected.join("\n")
}

fn rename(sheet: &str, to: &str) -> RenameSheet {
    RenameSheet {
        sheet: sheet.into(),
        to: to.into(),
    }
}

#[test]
fn rename_follows_into_formulas_names_rules_links_charts_and_pivots() {
    let source = samples::sheets_xlsx();
    let req = SheetEdit {
        rename: vec![rename("预算 表", "2026 预算"), rename("参数", "Params")],
        ..SheetEdit::default()
    };
    let (out, result) = ok(&source, &req);
    assert!(
        result
            .preview
            .iter()
            .any(|l| l.contains("表「预算 表」改名为「2026 预算」")),
        "{:?}",
        result.preview
    );
    assert!(result.warnings.iter().any(|w| w.contains("INDIRECT")));
    let summary = part(&out, "xl/worksheets/sheet2.xml").unwrap();
    assert!(summary.contains("<f>'2026 预算'!B4</f>"), "{summary}");
    assert!(summary.contains("<f>SUM('2026 预算'!B2:B3)*Params!A1</f>"));
    // 字符串里的表名不动
    assert!(summary.contains("&quot;见 '预算 表'!B4&quot;"));
    assert!(summary.contains("INDIRECT(&quot;'预算 表'!B2&quot;)"));
    let budget = part(&out, "xl/worksheets/sheet1.xml").unwrap();
    assert!(budget.contains("<formula1>Params!$A$1:$A$3</formula1>"));
    assert!(budget.contains("<formula>B2&gt;汇总!$B$1</formula>"));
    let chart = part(&out, "xl/charts/chart1.xml").unwrap();
    assert!(chart.contains("<c:f>'2026 预算'!$B$2:$B$3</c:f>"));
    let cache = part(&out, "xl/pivotCache/pivotCacheDefinition1.xml").unwrap();
    assert!(cache.contains("sheet=\"2026 预算\""));
    let wb = part(&out, "xl/workbook.xml").unwrap();
    assert!(wb.contains("<sheet name=\"2026 预算\" sheetId=\"1\" r:id=\"rId1\"/>"));
    assert!(wb.contains(">'2026 预算'!$A$1:$B$4</definedName>"));
    assert!(wb.contains("localSheetId=\"1\">Params!$A$1</definedName>"));
    assert!(wb.contains("fullCalcOnLoad=\"1\""));
    let app = part(&out, "docProps/app.xml").unwrap();
    assert!(app.contains(
        "<vt:lpstr>2026 预算</vt:lpstr><vt:lpstr>汇总</vt:lpstr><vt:lpstr>Params</vt:lpstr>"
    ));
    assert!(app.contains("<vt:lpstr>'2026 预算'!Print_Area</vt:lpstr>"));
    // 没动的部件原样，calcChain 去掉
    assert_eq!(
        part(&out, "xl/worksheets/sheet3.xml"),
        part(&source, "xl/worksheets/sheet3.xml")
    );
    assert!(part(&out, "xl/calcChain.xml").is_none());
    assert!(
        !part(&out, "[Content_Types].xml")
            .unwrap()
            .contains("calcChain")
    );
    // 原表名的超链接位置也跟着改（另一张表上的「汇总」没改名，原样）
    assert!(budget.contains("location=\"'汇总'!A1\""));
}

#[test]
fn deleting_a_used_sheet_names_the_places() {
    let source = samples::sheets_xlsx();
    let why = rejected(
        &source,
        &SheetEdit {
            delete: vec!["预算 表".into()],
            ..SheetEdit::default()
        },
    );
    for place in [
        "表「预算 表」被别处用到，删不了",
        "表「汇总」B1 的公式",
        "图表页「图1」上的图表",
        "数据透视表的数据源",
        "定义的名称「合计格」",
    ] {
        assert!(why.contains(place), "{place}\n{why}");
    }
    // 局部的打印区域跟着表走，不算「用到」
    assert!(!why.contains("Print_Area"), "{why}");
    let why = rejected(
        &source,
        &SheetEdit {
            delete: vec!["参数".into()],
            ..SheetEdit::default()
        },
    );
    assert!(why.contains("表「预算 表」的条件格式或数据验证"), "{why}");
    assert!(why.contains("定义的名称「税率」"), "{why}");
    let why = rejected(
        &source,
        &SheetEdit {
            delete: vec!["透视".into()],
            ..SheetEdit::default()
        },
    );
    assert!(why.contains("表「透视」上有数据透视表，删不了"), "{why}");
}

#[test]
fn deleting_sheets_drops_their_own_parts() {
    // 先去掉「预算 表」上指向「汇总」的条件格式和超链接，「汇总」才删得了
    let base = samples::sheets_xlsx();
    let budget = part(&base, "xl/worksheets/sheet1.xml")
        .unwrap()
        .replace("B2&gt;汇总!$B$1", "B2&gt;$B$1")
        .replace("location=\"'汇总'!A1\"", "location=\"A1\"");
    let source = with_part(&base, "xl/worksheets/sheet1.xml", &budget);
    // 删图表页：它的 drawing、chart 一起走；删「汇总」：它的局部名称一起走
    let (out, _) = ok(
        &source,
        &SheetEdit {
            delete: vec!["图1".into(), "汇总".into()],
            ..SheetEdit::default()
        },
    );
    for gone in [
        "xl/chartsheets/sheet1.xml",
        "xl/chartsheets/_rels/sheet1.xml.rels",
        "xl/drawings/drawing1.xml",
        "xl/charts/chart1.xml",
        "xl/worksheets/sheet2.xml",
    ] {
        assert!(part(&out, gone).is_none(), "{gone}");
        assert!(
            !part(&out, "[Content_Types].xml")
                .unwrap()
                .contains(&format!("/{gone}\""))
        );
    }
    // 透视缓存还被「透视」上的透视表用着
    assert!(part(&out, "xl/pivotCache/pivotCacheDefinition1.xml").is_some());
    let wb = part(&out, "xl/workbook.xml").unwrap();
    assert!(!wb.contains("税率"), "{wb}");
    assert!(
        !part(&out, "xl/_rels/workbook.xml.rels")
            .unwrap()
            .contains("chartsheets")
    );
    assert_eq!(
        names(&out),
        [
            ("预算 表".into(), Visibility::Visible),
            ("参数".into(), Visibility::Hidden),
            ("透视".into(), Visibility::Visible)
        ]
    );
    let app = part(&out, "docProps/app.xml").unwrap();
    assert!(
        app.contains("<vt:i4>3</vt:i4>") && !app.contains("图1") && !app.contains("汇总"),
        "{app}"
    );
}

#[test]
fn copy_duplicates_cells_print_area_and_printer_settings() {
    let source = samples::sheets_xlsx();
    let (out, result) = ok(
        &source,
        &SheetEdit {
            copy: vec![CopySheet {
                sheet: "预算 表".into(),
                name: "预算 副本".into(),
                after: None,
            }],
            ..SheetEdit::default()
        },
    );
    assert!(
        result.preview.iter().any(|l| l.contains("放在第 2 个")),
        "{:?}",
        result.preview
    );
    assert_eq!(names(&out)[1].0, "预算 副本");
    let copy = part(&out, "xl/worksheets/sheet5.xml").unwrap();
    assert!(
        !copy.contains("tabSelected") && !copy.contains("codeName"),
        "{copy}"
    );
    assert!(
        copy.contains("<f>SUM(B2:B3)</f>") && copy.contains("<formula1>参数!$A$1:$A$3</formula1>")
    );
    let rels = part(&out, "xl/worksheets/_rels/sheet5.xml.rels").unwrap();
    assert!(
        rels.contains("Target=\"../printerSettings/printerSettings2.bin\""),
        "{rels}"
    );
    assert!(part(&out, "xl/printerSettings/printerSettings2.bin").is_some());
    let wb = part(&out, "xl/workbook.xml").unwrap();
    assert!(
        wb.contains("localSheetId=\"1\">'预算 副本'!$A$1:$B$4</definedName>"),
        "{wb}"
    );
    // 原来局部在第 2 张（汇总）的名称挪到第 3 张
    assert!(
        wb.contains("localSheetId=\"2\">参数!$A$1</definedName>"),
        "{wb}"
    );
    let book = Book::open(&out, &open()).unwrap();
    let sheet = book.sheet("预算 副本").unwrap();
    assert_eq!(sheet.cell(2, 2).unwrap().value, Value::Number(3000.0));

    for (sheet, why) in [
        ("透视", "有数据透视表，复制不了"),
        ("图1", "不是普通工作表"),
    ] {
        let got = rejected(
            &source,
            &SheetEdit {
                copy: vec![CopySheet {
                    sheet: sheet.into(),
                    name: "副本".into(),
                    after: None,
                }],
                ..SheetEdit::default()
            },
        );
        assert!(got.contains(why), "{got}");
    }
}

#[test]
fn move_also_takes_new_names() {
    let source = samples::sheets_xlsx();
    let req = SheetEdit {
        copy: vec![CopySheet {
            sheet: "汇总".into(),
            name: "汇总 2".into(),
            after: None,
        }],
        add: vec![AddSheet {
            name: "封面".into(),
            after: None,
            rows: vec![],
        }],
        moves: vec![
            MoveSheet {
                sheet: "封面".into(),
                to: 1,
            },
            MoveSheet {
                sheet: "汇总 2".into(),
                to: 7,
            },
        ],
        ..SheetEdit::default()
    };
    let (out, _) = ok(&source, &req);
    let got: Vec<String> = names(&out).into_iter().map(|(n, _)| n).collect();
    assert_eq!(
        got,
        ["封面", "预算 表", "汇总", "参数", "图1", "透视", "汇总 2"]
    );
    // 原来的名字优先：「汇总」指原表
    let (out, _) = ok(
        &source,
        &SheetEdit {
            moves: vec![MoveSheet {
                sheet: "汇总".into(),
                to: 1,
            }],
            ..req.clone()
        },
    );
    assert_eq!(names(&out)[0].0, "汇总");
    let why = rejected(
        &source,
        &SheetEdit {
            moves: vec![
                MoveSheet {
                    sheet: "封面".into(),
                    to: 1,
                },
                MoveSheet {
                    sheet: "汇总".into(),
                    to: 1,
                },
            ],
            ..req
        },
    );
    assert!(why.contains("表「封面」和「汇总」都要挪到第 1 个"), "{why}");
}

#[test]
fn hiding_the_active_sheet_moves_the_selection() {
    let source = samples::sheets_xlsx();
    let (out, result) = ok(
        &source,
        &SheetEdit {
            hide: vec!["预算 表".into()],
            show: vec!["参数".into()],
            moves: vec![MoveSheet {
                sheet: "透视".into(),
                to: 1,
            }],
            ..SheetEdit::default()
        },
    );
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w.contains("打开时显示的表「预算 表」被隐藏")),
        "{:?}",
        result.warnings
    );
    assert_eq!(
        names(&out),
        [
            ("透视".into(), Visibility::Visible),
            ("预算 表".into(), Visibility::Hidden),
            ("汇总".into(), Visibility::Visible),
            ("参数".into(), Visibility::Visible),
            ("图1".into(), Visibility::Visible),
        ]
    );
    let wb = part(&out, "xl/workbook.xml").unwrap();
    // 第一张显示的是「透视」（第 0 个）：activeTab 去掉；局部名称跟着挪
    assert!(wb.contains("<workbookView/>"), "{wb}");
    assert!(
        wb.contains("localSheetId=\"1\">'预算 表'!$A$1:$B$4"),
        "{wb}"
    );
    assert!(
        !part(&out, "xl/worksheets/sheet1.xml")
            .unwrap()
            .contains("tabSelected")
    );
    // 「透视」没有 sheetViews：不硬加，Excel 只看 activeTab
    assert_eq!(
        part(&out, "xl/worksheets/sheet4.xml"),
        part(&source, "xl/worksheets/sheet4.xml")
    );
}

#[test]
fn new_sheets_get_values_and_old_names_in_formulas() {
    let source = samples::sheets_xlsx();
    let (out, result) = ok(
        &source,
        &SheetEdit {
            rename: vec![rename("预算 表", "收支")],
            add: vec![AddSheet {
                name: "新表".into(),
                after: Some("汇总".into()),
                rows: vec![
                    vec!["日期".into(), "比例".into(), "引用".into()],
                    vec![
                        "2026-12-06".into(),
                        "12.5%".into(),
                        "='预算 表'!B4*2".into(),
                    ],
                ],
            }],
            ..SheetEdit::default()
        },
    );
    assert!(
        result
            .preview
            .iter()
            .any(|l| l.contains("新建表「新表」（2 行），放在第 3 个"))
    );
    let book = Book::open(&out, &open()).unwrap();
    let sheet = book.sheet("新表").unwrap();
    assert!(matches!(
        sheet.cell(1, 2).unwrap().value,
        Value::Date { .. }
    ));
    assert_eq!(sheet.cell(2, 2).unwrap().value, Value::Percent(0.125));
    assert_eq!(
        sheet.cell(3, 2).unwrap().formula.as_deref(),
        Some("收支!B4*2")
    );
    // 日期、百分比的样式加进了 styles.xml
    assert_ne!(part(&out, "xl/styles.xml"), part(&source, "xl/styles.xml"));
    let why = rejected(
        &source,
        &SheetEdit {
            delete: vec!["汇总".into()],
            add: vec![AddSheet {
                name: "x".into(),
                after: None,
                rows: vec![vec!["=汇总!B1".into(), "=没有!A1".into(), "=SUM(".into()]],
            }],
            ..SheetEdit::default()
        },
    );
    assert!(why.contains("用到要删的表「汇总」"), "{why}");
    assert!(why.contains("没有叫「没有」的表"), "{why}");
    // 新表里的公式用到所在的格子自己：带新表名和格子
    let why = rejected(
        &source,
        &SheetEdit {
            add: vec![AddSheet {
                name: "新".into(),
                after: None,
                rows: vec![vec!["1".into(), "=SUM(A1:B1)".into()]],
            }],
            ..SheetEdit::default()
        },
    );
    assert_eq!(why, "新表「新」B1：公式用到了 B1 自己（循环引用）");
    let (_, result) = ok(
        &source,
        &SheetEdit {
            add: vec![AddSheet {
                name: "新".into(),
                after: None,
                rows: vec![vec!["1".into(), "=A1+新!A1+汇总!B1".into()]],
            }],
            ..SheetEdit::default()
        },
    );
    assert!(result.rejected.is_empty());
}

#[test]
fn three_d_references_block_changes_to_their_span() {
    let book = engine_excel::edit::create(
        &[
            engine_excel::edit::NewSheet {
                name: "一月".into(),
                rows: vec![vec!["1".into()]],
            },
            engine_excel::edit::NewSheet {
                name: "二月".into(),
                rows: vec![vec!["2".into()]],
            },
            engine_excel::edit::NewSheet {
                name: "合计".into(),
                rows: vec![vec!["=SUM(一月:二月!A1)".into()]],
            },
        ],
        None,
    )
    .unwrap()
    .bytes
    .unwrap();
    let why = rejected(
        &book,
        &SheetEdit {
            moves: vec![MoveSheet {
                sheet: "一月".into(),
                to: 3,
            }],
            ..SheetEdit::default()
        },
    );
    assert!(why.contains("跨几张表引用（「一月」到「二月」）"), "{why}");
    let why = rejected(
        &book,
        &SheetEdit {
            add: vec![AddSheet {
                name: "插进来".into(),
                after: Some("一月".into()),
                rows: vec![],
            }],
            ..SheetEdit::default()
        },
    );
    assert!(why.contains("跨几张表引用"), "{why}");
    let (out, _) = ok(
        &book,
        &SheetEdit {
            rename: vec![rename("一月", "1 月")],
            add: vec![AddSheet {
                name: "尾".into(),
                after: None,
                rows: vec![],
            }],
            ..SheetEdit::default()
        },
    );
    assert!(
        part(&out, "xl/worksheets/sheet3.xml")
            .unwrap()
            .contains("SUM('1 月:二月'!A1)")
    );
}

#[test]
fn whole_batch_rules() {
    let source = samples::sheets_xlsx();
    // 结构保护
    let locked = part(&source, "xl/workbook.xml").unwrap().replace(
        "<bookViews>",
        "<workbookProtection lockStructure=\"1\"/><bookViews>",
    );
    let protected = with_part(&source, "xl/workbook.xml", &locked);
    let why = rejected(
        &protected,
        &SheetEdit {
            rename: vec![rename("汇总", "总")],
            ..SheetEdit::default()
        },
    );
    assert!(why.contains("结构保护"), "{why}");
    // 预览不交字节，但照样核对
    let preview = edit(
        &source,
        &open(),
        &SheetEdit {
            rename: vec![rename("汇总", "总")],
            check_only: true,
            ..SheetEdit::default()
        },
    )
    .unwrap();
    assert!(preview.rejected.is_empty() && preview.bytes.is_none());
    // 一项都没给
    assert!(matches!(
        edit(&source, &open(), &SheetEdit::default()),
        Err(Error::InvalidEdit(_))
    ));
    // CSV 只有一张表
    let csv = edit(
        b"a,b\n1,2\n",
        &Open::new("a.csv"),
        &SheetEdit {
            delete: vec!["a".into()],
            ..SheetEdit::default()
        },
    )
    .unwrap();
    assert!(csv.rejected[0].contains("只有一张表"));
    // 取消
    let cancel = Cancel::new();
    cancel.cancel();
    let mut o = open();
    o.cancel = Some(&cancel);
    assert!(matches!(
        edit(
            &source,
            &o,
            &SheetEdit {
                rename: vec![rename("汇总", "总")],
                ..SheetEdit::default()
            }
        ),
        Err(Error::Cancelled)
    ));
}

#[test]
fn independent_check_catches_a_wrong_file() {
    let source = samples::sheets_xlsx();
    let req = SheetEdit {
        rename: vec![rename("汇总", "总")],
        copy: vec![CopySheet {
            sheet: "预算 表".into(),
            name: "副本".into(),
            after: None,
        }],
        ..SheetEdit::default()
    };
    let (out, _) = ok(&source, &req);
    assert_eq!(verify::compare_sheets(&source, &out, &req, &open()), Ok(()));
    // 没改的文件、名字不一样的请求、顺序不一样的请求都不过
    assert_eq!(
        verify::compare_sheets(&source, &source, &req, &open()),
        Err(Error::VerifyFailed)
    );
    let mut other = req.clone();
    other.rename[0].to = "合".into();
    assert_eq!(
        verify::compare_sheets(&source, &out, &other, &open()),
        Err(Error::VerifyFailed)
    );
    let mut other = req.clone();
    other.copy[0].after = Some("汇总".into());
    assert_eq!(
        verify::compare_sheets(&source, &out, &other, &open()),
        Err(Error::VerifyFailed)
    );
    // 公式没跟着改名的文件也不过
    let unrenamed = SheetEdit {
        rename: vec![rename("预算 表", "甲")],
        ..SheetEdit::default()
    };
    let (renamed_out, _) = ok(&source, &unrenamed);
    let summary = part(&renamed_out, "xl/worksheets/sheet2.xml")
        .unwrap()
        .replace("<f>甲!B4</f>", "<f>'预算 表'!B4</f>");
    assert_eq!(
        verify::compare_sheets(
            &source,
            &with_part(&renamed_out, "xl/worksheets/sheet2.xml", &summary),
            &unrenamed,
            &open()
        ),
        Err(Error::VerifyFailed)
    );
}

/// 两张表：Main（A1:A2 是参数给的公式）、Data（A1 = 1）。
fn main_and_data(main: &[&str]) -> Vec<u8> {
    use engine_excel::edit::{NewSheet, create};
    let sheets = vec![
        NewSheet {
            name: "Main".into(),
            rows: main.iter().map(|f| vec![f.to_string()]).collect(),
        },
        NewSheet {
            name: "Data".into(),
            rows: vec![vec!["1".into()]],
        },
    ];
    create(&sheets, None).unwrap().bytes.unwrap()
}

#[test]
fn table_names_inside_strings_are_flagged_on_delete_and_rename() {
    let source = main_and_data(&[
        r#"=INDIRECT("Data!A1")"#,
        r##"=HYPERLINK("#Data!A1","去")"##,
    ]);
    let (_, result) = ok(
        &source,
        &SheetEdit {
            delete: vec!["Data".into()],
            ..SheetEdit::default()
        },
    );
    assert!(
        result.warnings.iter().any(|w| w.contains("INDIRECT")),
        "{:?}",
        result.warnings
    );
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w.starts_with("有 2 处字符串里写着表名「Data」") && w.contains("删掉后会失效")),
        "{:?}",
        result.warnings
    );
    let (out, result) = ok(
        &source,
        &SheetEdit {
            rename: vec![rename("Data", "Info")],
            ..SheetEdit::default()
        },
    );
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w.starts_with("有 2 处字符串里写着表名「Data」")
                && w.contains("没跟着改成「Info」")),
        "{:?}",
        result.warnings
    );
    // 字符串照旧
    let main = part(&out, "xl/worksheets/sheet1.xml").unwrap();
    assert!(main.contains(r##"HYPERLINK("#Data!A1","去")"##), "{main}");
}

#[test]
fn formula_thresholds_count_and_places_are_counted_once() {
    let source = main_and_data(&["1"]);
    let mut cells = String::new();
    for r in 1..=5 {
        cells.push_str(&format!(
            r#"<row r="{r}"><c r="A{r}"><f>Data!A1</f></c></row>"#
        ));
    }
    // 条件格式的公式阈值、超链接、扩展的数据验证都点到 Data；扩展的规则排在超链接后面
    let main = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main" xmlns:xm="http://schemas.microsoft.com/office/excel/2006/main"><sheetData>{cells}</sheetData><conditionalFormatting sqref="B1:B5"><cfRule type="colorScale" priority="1"><colorScale><cfvo type="min"/><cfvo type="formula" val="Data!$A$1"/><color rgb="FFFF0000"/><color rgb="FF00FF00"/></colorScale></cfRule></conditionalFormatting><hyperlinks><hyperlink ref="C1" location="Data!A1" display="x"/></hyperlinks><extLst><ext uri="{{CCE6A557-97BC-4b89-ADB6-D9C93CAAB3DF}}"><x14:dataValidations count="1"><x14:dataValidation type="list"><x14:formula1><xm:f>Data!$A$1:$A$3</xm:f></x14:formula1><xm:sqref>D1</xm:sqref></x14:dataValidation></x14:dataValidations></ext></extLst></worksheet>"#
    );
    let source = with_part(&source, "xl/worksheets/sheet1.xml", &main);
    let why = rejected(
        &source,
        &SheetEdit {
            delete: vec!["Data".into()],
            ..SheetEdit::default()
        },
    );
    // 5 格公式 + 条件格式 + 超链接，各算一处
    assert!(why.contains("……共 7 处"), "{why}");
    let (out, _) = ok(
        &source,
        &SheetEdit {
            rename: vec![rename("Data", "Info")],
            ..SheetEdit::default()
        },
    );
    let main = part(&out, "xl/worksheets/sheet1.xml").unwrap();
    assert!(
        main.contains(r#"<cfvo type="formula" val="Info!$A$1"/>"#),
        "{main}"
    );
    assert!(main.contains(r#"location="Info!A1""#), "{main}");
}

#[test]
fn a_greater_than_sign_in_a_name_attribute_keeps_the_tag_whole() {
    let source = main_and_data(&["1"]);
    let wb = part(&source, "xl/workbook.xml").unwrap();
    let names = r#"<definedNames><definedName name="x" comment="1>0" localSheetId="1">Data!$A$1</definedName></definedNames>"#;
    let wb = match wb.find("<definedNames>") {
        Some(a) => {
            let b = wb.find("</definedNames>").unwrap() + "</definedNames>".len();
            format!("{}{names}{}", &wb[..a], &wb[b..])
        }
        None => wb.replace("</sheets>", &format!("</sheets>{names}")),
    };
    let source = with_part(&source, "xl/workbook.xml", &wb);
    let (out, _) = ok(
        &source,
        &SheetEdit {
            moves: vec![MoveSheet {
                sheet: "Data".into(),
                to: 1,
            }],
            ..SheetEdit::default()
        },
    );
    let wb = part(&out, "xl/workbook.xml").unwrap();
    assert!(
        wb.contains(
            r#"<definedName name="x" comment="1>0" localSheetId="0">Data!$A$1</definedName>"#
        ),
        "{wb}"
    );
}
