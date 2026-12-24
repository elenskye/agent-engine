//! 读 .xlsx：每种格子、表的样子、出错、上限、取消；和 Pomelo 的旧读法逐字段对；
//! 每份样本每一格和 calamine 读出来的一样。
#![cfg(feature = "samples")]

use engine_excel::samples;
use engine_excel::verify::against_calamine;
use engine_excel::{
    Area, Book, Cancel, Error, Fixed, Limits, Open, Sheet, SheetKind, Value, Visibility,
};
use std::path::Path;

mod common;
use common::{EXPECTED, section};

fn open(bytes: &[u8]) -> Book {
    Book::open(bytes, &Open::new("样本.xlsx")).unwrap()
}

fn value(s: &Sheet, at: &str) -> Value {
    let (c, r) = engine_excel::addr::parse_cell(at).unwrap();
    s.cell(c, r).map_or(Value::Empty, |c| c.value.clone())
}

fn text(s: &Sheet, at: &str) -> String {
    let (c, r) = engine_excel::addr::parse_cell(at).unwrap();
    s.cell(c, r).map_or(String::new(), |c| c.text())
}

#[test]
fn every_kind_of_cell() {
    let book = open(&samples::kinds_xlsx());
    let s = &book.sheet("").unwrap();
    assert_eq!(value(s, "B3"), Value::Text("水电".into())); // 富文本拼起来
    assert_eq!(value(s, "B4"), Value::Text("東京".into())); // 注音不算
    assert_eq!(value(s, "B9"), Value::Number(1.234_567_890_123_456_7e19));
    assert_eq!(
        value(s, "B11"),
        Value::Date {
            serial: 46296.0,
            time_only: false
        }
    );
    assert_eq!(
        value(s, "B13"),
        Value::Date {
            serial: 0.25,
            time_only: true
        }
    );
    assert_eq!(value(s, "B16"), Value::Number(1234.5)); // 引号里的 d、y、s 不算日期
    assert_eq!(value(s, "B17"), Value::Percent(0.5));
    assert_eq!(value(s, "B20"), Value::Bool(true));
    assert_eq!(value(s, "B21"), Value::Error("#DIV/0!".into()));
    assert_eq!(value(s, "B28"), Value::Text("007".into()));
    assert_eq!(value(s, "B29"), Value::Text("110101199003071234".into()));
    assert_eq!(value(s, "B31"), Value::Text("第一行\n第二行".into()));
    // 公式：共享公式的子格有自己的写法；没存结果的、整份要重算的标出来
    let c7 = s.cell(3, 7).unwrap();
    assert_eq!((c7.formula.as_deref(), c7.stale), (Some("B7*2"), false));
    assert_eq!(text(s, "B23"), "=SUM(B6:B7)（结果待 Excel 重算）");
    assert_eq!(text(s, "B24"), "=CONCAT(\"a\",\"b\")（结果 ab）");
    assert_eq!(text(s, "B37"), "=1/0（结果 #DIV/0!）");
    assert_eq!(s.arrays, vec![Area::parse("B26:B27").unwrap()]);
    // 只有样式的空格子不算
    assert!(s.cell(2, 36).is_none());
    // 1900 年当闰年，照 Excel 显示
    assert_eq!(
        [
            text(s, "B32"),
            text(s, "B33"),
            text(s, "B34"),
            text(s, "B35")
        ],
        ["1900-01-01", "1900-02-28", "1900-02-29", "1900-03-01"]
    );
    assert_eq!(s.row(31).unwrap().line(), "31：A=带换行 | B=第一行 第二行");
}

#[test]
fn how_sheets_look() {
    let book = open(&samples::structure_xlsx());
    let data = &book.sheet("数据").unwrap();
    assert_eq!(
        (data.last_row(), data.last_col(), data.rows_with_content()),
        (9, 4, 8)
    );
    assert_eq!(data.header_row(), Some(3)); // 合并的标题、空行跳过
    assert_eq!(
        data.header(3)
            .iter()
            .map(|(_, t)| t.as_str())
            .collect::<Vec<_>>(),
        ["项目", "金额", "日期", "备注"]
    );
    assert_eq!(data.row(4).unwrap().label().as_deref(), Some("房租"));
    assert!(data.row(6).unwrap().hidden && data.col_hidden(4) && !data.col_hidden(3));
    assert_eq!(data.merged_into(3, 8), Some(Area::parse("C7:C8").unwrap()));
    assert_eq!(data.merged_into(3, 7), None); // 左上角那格自己
    assert_eq!(text(data, "C9"), "='Bob''s 表'!B2（结果 7）");
    assert_eq!(
        data.row(6).unwrap().line(),
        "6（隐藏的行）：A=隐藏的一行 | B=1"
    );
    let vis: Vec<Visibility> = book.sheets.iter().map(|s| s.visibility).collect();
    assert_eq!(
        &vis[..3],
        [
            Visibility::Visible,
            Visibility::Hidden,
            Visibility::VeryHidden
        ]
    );
    assert!(book.sheet("锁定").unwrap().protected);
    assert_eq!(book.sheet("只有数字").unwrap().header_row(), None);
    assert_eq!(book.sheet("单列").unwrap().header_row(), Some(1));
    // 表名：先精确、再不分大小写；好几张表时不能不写
    assert_eq!(book.sheet("bob's 表").unwrap().name, "Bob's 表");
    let e = book.sheet("没有").unwrap_err();
    assert_eq!(e.kind(), "no_sheet");
    assert!(
        e.to_string().contains("数据、隐藏的表、很隐藏、锁定"),
        "{e}"
    );
    assert_eq!(book.sheet("").unwrap_err().kind(), "no_sheet");
    let outline = book.outline().unwrap();
    assert_eq!(outline.sheets[0].header_row, Some(3));
    assert!(outline.text().contains("- 「数据」8 行，到第 9 行、D 列；表头第 3 行：A 项目 · B 金额 · C 日期 · D 备注；合并的格子 A1:D1、C7:C8（只改左上角那格）；隐藏的行 1 行；隐藏的列 D"), "{}", outline.text());
    assert!(
        serde_json::to_string(&outline)
            .unwrap()
            .contains("\"header_row\":3")
    );
}

#[test]
fn what_keeps_rows_fixed() {
    let book = open(&samples::markers_xlsx());
    let fixed: Vec<Vec<Fixed>> = (0..book.sheets.len())
        .map(|i| book.sheet_at(i).unwrap().fixed)
        .collect();
    assert_eq!(
        fixed,
        [
            // 有图的表：图表和图片跟着增删行列移，不算
            vec![],
            // 备注跟着增删行列走，不算；新式批注才挡（见 tests/objects.rs）
            vec![],
            // 表格对象不挡增删行，列在概况的表格对象里。
            vec![],
            // 透视表跟着增删行列挪，只有连着切片器、日程表、数据透视图的才挡
            vec![],
            vec![Fixed::Extension],
            vec![]
        ]
    );
    let chart = book.sheet("图表页").unwrap();
    assert_eq!((chart.kind, chart.rows.len()), (SheetKind::Chart, 0));
    assert!(
        book.outline()
            .unwrap()
            .text()
            .contains("- 「图表页」图表页，没有格子")
    );
}

#[test]
fn dates_from_1904_and_a_full_recalc() {
    let book = open(&samples::date1904_xlsx());
    assert!(book.date1904);
    let s = &book.sheet("").unwrap();
    assert_eq!(
        (text(s, "B2"), text(s, "B3"), text(s, "B4")),
        (
            "2026-10-02".into(),
            "2026-10-02 12:00".into(),
            "1904-01-01".into()
        )
    );
    let book = open(&samples::recalc_xlsx());
    assert!(
        book.recalc
            && book
                .outline()
                .unwrap()
                .text()
                .contains("公式的结果都待 Excel 重算")
    );
    assert_eq!(
        text(&book.sheet("预算").unwrap(), "B4"),
        "=SUM(B2:B3)（结果待 Excel 重算）"
    );
}

#[test]
fn what_other_programs_write() {
    // x: 前缀、没有 r 的行和格子、绝对路径的关系、不在默认位置的共享字符串、t="d"、<v> 前后的空白
    let book = open(&samples::odd_xlsx());
    let s = book.sheet("别的程序").unwrap();
    let lines: Vec<String> = s.rows.iter().map(|r| r.line()).collect();
    assert_eq!(
        lines,
        [
            "1：A=名字 | B=数量",
            "2：A=苹果 | B=42",
            "5：B=2026-10-01 12:00 | C=跟在 B5 后面"
        ]
    );
}

#[test]
fn what_cant_be_read() {
    let err = |bytes: &[u8], name: &str| Book::open(bytes, &Open::new(name)).unwrap_err();
    assert_eq!(
        err(&samples::not_a_sheet(), "a.docx"),
        Error::NotSpreadsheet
    );
    assert_eq!(err(b"just text", "a.xlsx"), Error::NotSpreadsheet);
    assert_eq!(
        err(&samples::damaged_xlsx(), "a.xlsx"),
        Error::Damaged { part: "压缩包" }
    );
    assert_eq!(
        err(&samples::no_workbook_xlsx(), "a.xlsx"),
        Error::Damaged { part: "工作簿" }
    );
    // 加了密码的 .xlsx 是一个带 EncryptedPackage 的 OLE 文件
    let mut ole = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    ole.extend("EncryptedPackage".encode_utf16().flat_map(u16::to_le_bytes));
    assert_eq!(err(&ole, "a.xlsx"), Error::Locked);
    assert_eq!(
        err(b"\x89PNG\r\n\x1a\n\0\0\0\0\0\0\0\0\0\0", "a.csv"),
        Error::NotSpreadsheet
    ); // 二进制冒充 CSV
    // 中文的一句话，不带路径
    assert_eq!(
        Error::Locked.to_string(),
        "这份表格加了打开密码，请先去掉密码"
    );
    let empty = open(&samples::empty_xlsx());
    assert!(
        empty.sheet("").unwrap().rows.is_empty()
            && empty.outline().unwrap().text().contains("「Sheet1」空的")
    );
}

#[test]
fn limits_and_cancel() {
    let data = samples::big_xlsx(3000, 5);
    let small = Limits {
        max_file: 1024,
        ..Limits::default()
    };
    assert_eq!(
        Book::open(
            &data,
            &Open {
                limits: small,
                ..Open::new("a.xlsx")
            }
        )
        .unwrap_err(),
        Error::TooLarge { limit_mb: 0 }
    );
    // 每个部件解压后的上限（防压缩炸弹）：表的部件要读格子时才解压
    let part = Limits {
        max_part: 64 * 1024,
        ..Limits::default()
    };
    let book = Book::open(
        &data,
        &Open {
            limits: part,
            ..Open::new("a.xlsx")
        },
    )
    .unwrap();
    assert_eq!(book.sheet("").unwrap_err().kind(), "too_large");
    assert_eq!(book.outline().unwrap_err().kind(), "too_large");
    // 打开以后取消：之后的读、查都停
    let cancel = Cancel::new();
    let book = Book::open(
        &data,
        &Open {
            cancel: Some(&cancel),
            ..Open::new("a.xlsx")
        },
    )
    .unwrap();
    cancel.cancel();
    assert_eq!(
        book.read(&engine_excel::Read::default()).unwrap_err(),
        Error::Cancelled
    );
    assert_eq!(book.text().unwrap_err(), Error::Cancelled);
    assert_eq!(
        Book::open(
            &data,
            &Open {
                cancel: Some(&cancel),
                ..Open::new("a.xlsx")
            }
        )
        .unwrap_err(),
        Error::Cancelled
    );
    let book = Book::open(&data, &Open::new("a.xlsx")).unwrap();
    let s = book.sheet("").unwrap();
    assert_eq!((s.last_row(), s.last_col()), (3000, 5));
}

/// `t="d"` 的 ISO 日期：1900-03-01 之前的也是日期，独立核对也认。
#[test]
fn early_iso_dates_are_dates() {
    let days = [
        ("1899-12-31T06:00:00.000", 0.25),
        ("1900-01-01", 1.0),
        ("1900-02-28T12:00:00Z", 59.5),
        ("1900-02-29T00:00:00", 60.0),
        ("1900-03-01T06:00:00+08:00", 61.25),
        ("2026-10-01", 46296.0),
    ];
    let rows: String = (1..)
        .zip(&days)
        .map(|(r, (iso, _))| format!(r#"<row r="{r}"><c r="A{r}" t="d"><v>{iso}</v></c></row>"#))
        .collect();
    let xml = format!(
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{rows}</sheetData></worksheet>"#
    );
    let data = common::zip::with_part(&samples::platform_xlsx(), "xl/worksheets/sheet1.xml", &xml);
    let book = open(&data);
    let s = book.sheet("").unwrap();
    for (r, &(iso, serial)) in (1..).zip(&days) {
        let time_only = false;
        let want = Value::Date { serial, time_only };
        assert_eq!(value(&s, &format!("A{r}")), want, "{iso}");
    }
    assert_eq!(text(&s, "A1"), "06:00");
    assert_eq!(text(&s, "A2"), "1900-01-01");
    assert_eq!(text(&s, "A4"), "1900-02-29");
    let problems = against_calamine(&data, &book).unwrap();
    assert!(problems.is_empty(), "{problems:?}");
}

#[test]
fn every_cell_matches_calamine() {
    for s in samples::all()
        .into_iter()
        .filter(|s| s.path.starts_with("xlsx/"))
    {
        let book = Book::open(&s.bytes, &Open::new(s.path)).unwrap();
        let problems = against_calamine(&s.bytes, &book).unwrap();
        if s.path == "xlsx/odd.xlsx" {
            // calamine 只在默认位置找共享字符串，这份它读不了；本引擎按关系找
            assert_eq!(problems.len(), 1, "{problems:?}");
            assert!(
                problems[0].theirs.contains("shared strings"),
                "{problems:?}"
            );
            continue;
        }
        assert!(
            problems.is_empty(),
            "{}：{}",
            s.path,
            problems
                .iter()
                .map(|p| p.to_string())
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
    // 借 Excel 转的固定样本里 Excel 存的 .xlsx（有的话）
    let fixed = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/fixed");
    for e in std::fs::read_dir(fixed).into_iter().flatten().flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "xlsx")
            && !p
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("locked")
        {
            let bytes = std::fs::read(&p).unwrap();
            let book = Book::open(&bytes, &Open::new("a.xlsx")).unwrap();
            let problems = against_calamine(&bytes, &book).unwrap();
            assert!(problems.is_empty(), "{}：{problems:?}", p.display());
        }
    }
}

// ---------- 和 Pomelo 的旧读法逐字段对（对照在 tests/fixtures/baseline/，差别写在那里的 DIFF.md） ----------

/// Pomelo `outline` 的一行：(表名, 有内容的行数, 到第几行, 到哪一列, 说明)。
fn pomelo_outline_line(line: &str) -> (String, usize, u32, String, String) {
    let rest = line.strip_prefix("- 「").unwrap();
    let (name, rest) = rest.split_once('」').unwrap();
    let (rows, rest) = rest.split_once(" 行，到第 ").unwrap();
    let (last, rest) = rest.split_once(" 行、").unwrap();
    let (col, notes) = rest.split_once(" 列").unwrap();
    (
        name.into(),
        rows.parse().unwrap(),
        last.parse().unwrap(),
        col.into(),
        notes.trim_matches(['（', '）']).into(),
    )
}

#[test]
fn same_as_pomelo_field_by_field() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/baseline");
    let mut diffs: Vec<(String, String, u32, String, String)> = vec![];
    for s in samples::all()
        .into_iter()
        .filter(|s| s.path.starts_with("xlsx/"))
    {
        let saved = std::fs::read_to_string(dir.join(format!("{}.txt", s.path.replace('/', "__"))))
            .unwrap();
        let book = Book::open(&s.bytes, &Open::new(s.path)).unwrap();
        let Some(outline) = section(&saved, "pomelo excel.rs · outline") else {
            // Pomelo 打不开的（有图表页的那份）
            assert!(
                matches!(s.path, "xlsx/markers.xlsx" | "xlsx/chartsheet.xlsx"),
                "Pomelo 打不开 {}",
                s.path
            );
            assert!(
                section(&saved, "pomelo excel.rs · Book::open")
                    .unwrap()
                    .starts_with("错误")
            );
            continue;
        };
        // outline：表名、有内容的行数、到第几行、到哪一列、隐藏、保护、不能增删行的原因
        let ours = book.outline().unwrap();
        let theirs: Vec<_> = outline.lines().map(pomelo_outline_line).collect();
        let worksheets: Vec<_> = ours
            .sheets
            .iter()
            .filter(|x| x.kind == SheetKind::Worksheet)
            .collect();
        assert_eq!(worksheets.len(), theirs.len(), "{}", s.path);
        for (o, (name, rows, last, col, notes)) in worksheets.iter().zip(&theirs) {
            let col_ours = if o.last_col == 0 {
                "A".to_string()
            } else {
                engine_excel::addr::col_name(o.last_col)
            };
            let mut notes_ours = vec![];
            if o.visibility != Visibility::Visible {
                notes_ours.push("隐藏的表".to_string());
            }
            if o.protected {
                notes_ours.push("设了保护，不能改".into());
            }
            if !o.fixed.is_empty() {
                let pomelo = |f: &Fixed| {
                    if *f == Fixed::Extension {
                        "扩展的条件格式"
                    } else {
                        f.label()
                    }
                };
                notes_ours.push(format!(
                    "有{}，不能加行删行",
                    o.fixed.iter().map(pomelo).collect::<Vec<_>>().join("、")
                ));
            }
            let ours = format!(
                "{} {} 行，到第 {} 行、{} 列（{}）",
                o.name,
                o.rows,
                o.last_row,
                col_ours,
                notes_ours.join("，")
            );
            let theirs = format!("{name} {rows} 行，到第 {last} 行、{col} 列（{notes}）");
            if ours != theirs {
                diffs.push((s.path.into(), o.name.clone(), 0, theirs, ours));
            }
        }
        // 带地址的读法：一行一行比
        for (i, info) in book.sheets.iter().enumerate() {
            if info.kind != SheetKind::Worksheet {
                continue;
            }
            let sheet = book.sheet_at(i).unwrap();
            let theirs: Vec<&str> = section(
                &saved,
                &format!("pomelo excel.rs · read_rows「{}」", sheet.name),
            )
            .unwrap_or("")
            .lines()
            .filter(|l| !l.is_empty())
            .collect();
            let ours: Vec<String> = sheet.rows.iter().map(|r| r.line()).collect();
            let row_of = |l: &str| {
                l.split_once('：')
                    .and_then(|(n, _)| n.trim_end_matches("（隐藏的行）").parse::<u32>().ok())
                    .unwrap_or(0)
            };
            let mut rows: Vec<u32> = theirs
                .iter()
                .map(|l| row_of(l))
                .chain(ours.iter().map(|l| row_of(l)))
                .collect();
            rows.sort();
            rows.dedup();
            for r in rows {
                let t = theirs.iter().find(|l| row_of(l) == r).map_or("", |l| *l);
                let o = ours
                    .iter()
                    .find(|l| row_of(l) == r)
                    .map_or("", String::as_str);
                if t != o {
                    diffs.push((s.path.into(), sheet.name.clone(), r, t.into(), o.into()));
                }
            }
        }
    }
    let expected: Vec<(String, String, u32, String, String)> = EXPECTED
        .iter()
        .map(|(a, b, c, d, e)| {
            (
                a.to_string(),
                b.to_string(),
                *c,
                d.to_string(),
                e.to_string(),
            )
        })
        .collect();
    assert_eq!(diffs, expected);
}

#[test]
fn outline_lists_at_most_twenty_areas() {
    // 真实文件里有 5 万个合并格的空表（57893-many-merges.xlsx）：概况只列前 20 处（按位置排），写一共几处
    let merged: Vec<Area> = (1..=25)
        .rev()
        .map(|r| Area {
            first_col: 1,
            first_row: r,
            last_col: 2,
            last_row: r,
        })
        .collect();
    let first: Vec<String> = (1..=20).map(|r| format!("A{r}:B{r}")).collect();
    let mut o = engine_excel::SheetOutline {
        name: "表".into(),
        kind: SheetKind::Worksheet,
        visibility: Visibility::Visible,
        protected: false,
        rows: 0,
        last_row: 0,
        last_col: 0,
        hidden_rows: 0,
        hidden_cols: vec![],
        merged,
        arrays: vec![],
        header_row: None,
        header: vec![],
        fixed: vec![],
        tables: vec![],
        pivots: vec![],
        pivot_sources: vec![],
        counts: None,
        filter: None,
        conditional: None,
        validations: None,
        notes: None,
        links: None,
    };
    assert_eq!(
        o.text(),
        format!("- 「表」空的；合并的格子 {} 等 25 处", first.join("、"))
    );
    o.merged.truncate(3);
    o.merged.reverse();
    assert_eq!(
        o.text(),
        "- 「表」空的；合并的格子 A23:B23、A24:B24、A25:B25"
    );
}
