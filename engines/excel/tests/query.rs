//! 读与查：`read` 的两种视图、行号、列、条件、分页；流式读和整张读一样；`grid`、`text`；
//! 和 Pomelo `read_rows`、`read_table`、`table_query`，Pith `sheet_text` 的旧输出逐字段对（差别归类写在 DIFF.md）。
#![cfg(feature = "samples")]

mod common;

use common::{EXPECTED, all_samples, saved, section};
use engine_excel::{Book, Cond, Op, Open, Read, SheetKind, View, samples};
use std::collections::BTreeMap;

fn open(bytes: &[u8]) -> Book {
    Book::open(bytes, &Open::new("样本.xlsx")).unwrap()
}

fn cond(column: Option<&str>, op: Op, value: &str) -> Cond {
    Cond {
        column: column.map(String::from),
        op,
        value: value.into(),
    }
}

fn data(filter: Vec<Cond>) -> Read {
    Read {
        sheet: "数据".into(),
        filter,
        ..Read::default()
    }
}

/// 结果里列出的行号。
fn row_numbers(book: &Book, q: &Read) -> Vec<u32> {
    book.read(q).unwrap().rows.iter().map(|r| r.row).collect()
}

#[test]
fn cells_view_with_addresses_and_notes() {
    let book = open(&samples::structure_xlsx());
    let r = book.read(&data(vec![])).unwrap();
    assert_eq!(
        r.text,
        "表「数据」：整张表，列出第 1–9 行里有内容的 8 行。
表头第 3 行：A 项目 · B 金额 · C 日期 · D 备注
合并的格子 A1:D1、C7:C8（只改左上角那格）
隐藏的列 D
1：A=二〇二六年开销
3：A=项目 | B=金额 | C=日期 | D=备注
4：A=房租 | B=3000 | C=2026-10-01 | D=押一付三
5：A=水电 | B=120.5 | C=2026-10-05
6（隐藏的行）：A=隐藏的一行 | B=1
7：A=网费 | B=80 | C=2026-10-06 | D=两个月一起交
8：A=电话 | B=50
9：A=合计 | B==SUBTOTAL(9,B4:B8)（结果 3250.5） | C=='Bob''s 表'!B2（结果 7）"
    );
    assert_eq!(
        (r.header_row, r.matched, r.next.as_deref(), r.last_row),
        (Some(3), Some(8), None, Some(9))
    );
    // 不能改的地方先说
    let locked = book
        .read(&Read {
            sheet: "锁定".into(),
            ..Read::default()
        })
        .unwrap();
    assert!(
        locked.text.starts_with("表「锁定」（设了保护，不能改）："),
        "{}",
        locked.text
    );
    let hidden = book
        .read(&Read {
            sheet: "很隐藏".into(),
            ..Read::default()
        })
        .unwrap();
    assert!(
        hidden
            .text
            .starts_with("表「很隐藏」（很隐藏的表，只能在 VBA 里取消隐藏）：")
    );
    let markers = open(&samples::markers_xlsx());
    let chart = markers
        .read(&Read {
            sheet: "图表页".into(),
            ..Read::default()
        })
        .unwrap();
    assert_eq!(chart.text, "表「图表页」：图表页，没有格子。");
    let pic = markers
        .read(&Read {
            sheet: "有图".into(),
            ..Read::default()
        })
        .unwrap();
    // 图表和图片跟着增删行列移，不再算「只能改格子」。
    assert!(!pic.text.contains("图表或图片"), "{}", pic.text);
    // 整份要重算的、数组公式
    let recalc = open(&samples::recalc_xlsx())
        .read(&Read::default())
        .unwrap();
    assert!(
        recalc
            .text
            .contains("整份要 Excel 打开时重算，公式的结果都待 Excel 重算。")
    );
    let kinds = open(&samples::kinds_xlsx())
        .read(&Read {
            rows: Some("26-27".into()),
            ..Read::default()
        })
        .unwrap();
    assert!(
        kinds.text.contains("数组公式 B26:B27（不能改）"),
        "{}",
        kinds.text
    );
}

#[test]
fn table_view() {
    let book = open(&samples::structure_xlsx());
    let r = book
        .read(&Read {
            view: View::Table,
            ..data(vec![])
        })
        .unwrap();
    assert!(
        r.text.ends_with(
            "| 行 | A 项目 | B 金额 | C 日期 | D 备注 |
| --- | --- | --- | --- | --- |
| 1 | 二〇二六年开销 |  |  |  |
| 4 | 房租 | 3000 | 2026-10-01 | 押一付三 |
| 5 | 水电 | 120.5 | 2026-10-05 |  |
| 6（隐藏的行） | 隐藏的一行 | 1 |  |  |
| 7 | 网费 | 80 | 2026-10-06 | 两个月一起交 |
| 8 | 电话 | 50 |  |  |
| 9 | 合计 | 3250.5 | 7 |  |"
        ),
        "{}",
        r.text
    );
    // 表头那行不再列；只取几列
    let r = book
        .read(&Read {
            view: View::Table,
            rows: Some("3-5".into()),
            columns: Some("项目,C".into()),
            ..data(vec![])
        })
        .unwrap();
    assert!(r.text.contains("（只取 A、C）"));
    assert!(r.text.ends_with(
        "| 行 | A 项目 | C 日期 |
| --- | --- | --- |
| 4 | 房租 | 2026-10-01 |
| 5 | 水电 | 2026-10-05 |"
    ));
    // 格子压成一行、| 换成 /、超过 200 字截断；没存结果的公式标出来
    let kinds = open(&samples::kinds_xlsx())
        .read(&Read {
            view: View::Table,
            rows: Some("23-31".into()),
            ..Read::default()
        })
        .unwrap();
    assert!(
        kinds
            .text
            .contains("| 23 | 没存结果的公式 | （待 Excel 重算） |  |"),
        "{}",
        kinds.text
    );
    assert!(kinds.text.contains("| 31 | 带换行 | 第一行 第二行 |  |"));
    let long = kinds.text.lines().find(|l| l.starts_with("| 30 ")).unwrap();
    assert!(long.ends_with("…") || long.ends_with("… |  |"), "{long}");
}

#[test]
fn rows_and_columns() {
    let book = open(&samples::structure_xlsx());
    let q = |rows: &str| Read {
        rows: Some(rows.into()),
        ..data(vec![])
    };
    assert_eq!(row_numbers(&book, &q("4-6")), [4, 5, 6]);
    assert_eq!(row_numbers(&book, &q("7")), [7]);
    assert_eq!(row_numbers(&book, &q("8-")), [8, 9]);
    let past = book.read(&q("100-")).unwrap();
    assert_eq!(
        past.text,
        "表「数据」：第 100 行起没有内容（有内容的到第 9 行）。"
    );
    assert_eq!(book.read(&q("9-3")).unwrap_err().kind(), "bad_address");
    // 列：列名、列字母、范围混着写；只留这几列的格子，一格都没有的行不列
    let r = book
        .read(&Read {
            columns: Some("金额，D".into()),
            ..data(vec![])
        })
        .unwrap();
    assert_eq!(r.columns, [2, 4]);
    assert_eq!(
        r.text
            .lines()
            .filter(|l| l.contains('：') && !l.starts_with('表'))
            .collect::<Vec<_>>()[..2],
        ["3：B=金额 | D=备注", "4：B=3000 | D=押一付三"]
    );
    assert!(!r.rows.iter().any(|x| x.row == 1));
    let e = book
        .read(&Read {
            columns: Some("单价".into()),
            ..data(vec![])
        })
        .unwrap_err();
    assert_eq!(e.kind(), "no_column");
    assert!(
        e.to_string().contains("A 项目、B 金额、C 日期、D 备注"),
        "{e}"
    );
    // 指定表头行
    let r = book
        .read(&Read {
            header_row: Some(4),
            columns: Some("房租".into()),
            ..data(vec![])
        })
        .unwrap();
    assert_eq!((r.header_row, r.columns.as_slice()), (Some(4), &[1][..]));
    // 表名不分大小写；好几张表时不能不写
    assert_eq!(
        book.read(&Read {
            sheet: "bob's 表".into(),
            ..Read::default()
        })
        .unwrap()
        .sheet,
        "Bob's 表"
    );
    assert_eq!(book.read(&Read::default()).unwrap_err().kind(), "no_sheet");
}

#[test]
fn conditions() {
    let book = open(&samples::structure_xlsx());
    let rows = |filter| row_numbers(&book, &data(filter));
    // 数按数比，表头和文字不算
    assert_eq!(rows(vec![cond(Some("金额"), Op::Gt, "60")]), [4, 5, 7, 9]);
    assert_eq!(rows(vec![cond(Some("B"), Op::Le, "50")]), [6, 8]);
    assert_eq!(rows(vec![cond(Some("金额"), Op::Eq, "120.50")]), [5]);
    // 日期按日子比
    assert_eq!(rows(vec![cond(Some("日期"), Op::Ge, "2026-10-05")]), [5, 7]);
    assert_eq!(rows(vec![cond(Some("日期"), Op::Eq, "2026/10/1")]), [4]);
    // 文字：不分大小写；contains 不写列就是任何一格
    assert_eq!(rows(vec![cond(None, Op::Contains, "网")]), [7]);
    assert_eq!(rows(vec![cond(Some("项目"), Op::Eq, "房租")]), [4]);
    assert_eq!(rows(vec![cond(None, Op::Eq, "押一付三")]), [4]);
    // 文字比的是归一化后的（engine-core）：简繁、全角半角、前后空白，列名也是
    assert_eq!(rows(vec![cond(None, Op::Contains, "網費")]), [7]);
    assert_eq!(rows(vec![cond(Some("項目"), Op::Eq, " 房租 ")]), [4]);
    assert_eq!(
        rows(vec![cond(Some("项目"), Op::Ne, "電話")]),
        [1, 3, 4, 5, 6, 7, 9]
    );
    // 空的、不是空的；几个条件都要满足
    assert_eq!(
        rows(vec![cond(Some("备注"), Op::Empty, "")]),
        [1, 5, 6, 8, 9]
    );
    assert_eq!(
        rows(vec![
            cond(Some("备注"), Op::NotEmpty, ""),
            cond(Some("金额"), Op::Lt, "1000"),
        ]),
        [7]
    );
    assert_eq!(
        rows(vec![
            cond(Some("项目"), Op::Ne, "房租"),
            cond(Some("C"), Op::NotEmpty, "")
        ]),
        [3, 5, 7, 9]
    );
    // 公式按结果比
    assert_eq!(rows(vec![cond(Some("金额"), Op::Gt, "3000")]), [9]);
    // 百分比：写 % 的按存的比，不写 % 的按显示的数比
    let kinds = open(&samples::kinds_xlsx());
    let pct = |v: &str| {
        row_numbers(
            &kinds,
            &Read {
                filter: vec![cond(Some("值"), Op::Eq, v)],
                ..Read::default()
            },
        )
    };
    assert_eq!(pct("12.5%"), [18]);
    assert_eq!(pct("12.5"), [18]);
    assert_eq!(pct("3.75%"), [19]);
    // 写错的
    let err = |filter| book.read(&data(filter)).unwrap_err();
    assert_eq!(err(vec![cond(None, Op::Gt, "1")]).kind(), "bad_condition");
    assert_eq!(
        err(vec![cond(Some("金额"), Op::Gt, " ")]).kind(),
        "bad_condition"
    );
    assert_eq!(
        err(vec![cond(Some("单价"), Op::Gt, "1")]).kind(),
        "no_column"
    );
    let r = book
        .read(&data(vec![cond(Some("金额"), Op::Gt, "60")]))
        .unwrap();
    assert!(
        r.text
            .starts_with("表「数据」：整张表里符合（B 金额 > 60）的有 4 行，列出 4 行。")
    );
    let none = book
        .read(&data(vec![cond(Some("金额"), Op::Gt, "1e9")]))
        .unwrap();
    assert_eq!(
        none.text,
        "表「数据」：整张表里没有符合（B 金额 > 1e9）的行。"
    );
    // 条件能从 JSON 读（工具参数）
    let q: Read = serde_json::from_str(
        r#"{"sheet":"数据","where":[{"column":"金额","op":">=","value":"80"},{"op":"contains","value":"费"}],"view":"table"}"#,
    )
    .unwrap();
    assert_eq!(row_numbers(&book, &q), [7]);
}

#[test]
fn paging_by_limit_and_chars() {
    let book = open(&samples::big_xlsx(3000, 5));
    let whole = book.sheet("").unwrap();
    // 按 limit 一段一段接着读，接起来就是整张表
    let mut got = vec![];
    let mut rows = None;
    let mut calls = 0;
    loop {
        let r = book
            .read(&Read {
                rows: rows.clone(),
                ..Read::default()
            })
            .unwrap();
        calls += 1;
        assert!(r.rows.len() <= 200 && r.text.chars().count() <= 20_000);
        got.extend(r.rows);
        match r.next {
            Some(n) => {
                assert!(r.text.ends_with(&format!("……还有，接着读：rows=\"{n}\"")));
                rows = Some(n);
            }
            None => break,
        }
    }
    assert_eq!(got, whole.rows);
    assert!(calls >= 15, "{calls}");
    // max_chars：截在行边上
    let r = book
        .read(&Read {
            rows: Some("1-100".into()),
            max_chars: Some(2000),
            ..Read::default()
        })
        .unwrap();
    assert!(r.text.chars().count() <= 2000);
    let last = r.rows.last().unwrap().row;
    assert_eq!(r.next, Some(format!("{}-100", last + 1)));
    assert_eq!(r.matched, None);
    // 按条件查：数到范围的尽头
    let r = book
        .read(&Read {
            filter: vec![cond(Some("列1"), Op::Contains, "00行")],
            limit: Some(5),
            ..Read::default()
        })
        .unwrap();
    assert_eq!(r.matched, Some(30));
    assert_eq!(
        r.rows.iter().map(|x| x.row).collect::<Vec<_>>(),
        [100, 200, 300, 400, 500]
    );
    assert_eq!(r.next.as_deref(), Some("600-"));
    assert!(
        r.text
            .ends_with("……还有 25 行没列出，接着读：rows=\"600-\"")
    );
    // limit、max_chars 超过上限的按上限
    let r = book
        .read(&Read {
            limit: Some(50_000),
            max_chars: Some(10_000_000),
            ..Read::default()
        })
        .unwrap();
    assert!(r.rows.len() <= 1000 && r.text.chars().count() <= 100_000);
    // 一行就超过 max_chars：照样给这一行，文字截断
    let wide = open(&samples::big_xlsx(3, 3000));
    let r = wide
        .read(&Read {
            rows: Some("2".into()),
            max_chars: Some(500),
            ..Read::default()
        })
        .unwrap();
    assert_eq!(r.rows.len(), 1);
    assert!(
        r.text
            .ends_with("…（这一行太长，后面的截掉了；用 columns 只取几列再读）")
    );
}

#[test]
fn shared_formulas_when_starting_below_the_master() {
    // C6 是共享公式的主格，C7 是子格：从第 7 行起读，也要有主格平移出来的写法
    let book = open(&samples::kinds_xlsx());
    let r = book
        .read(&Read {
            rows: Some("7".into()),
            ..Read::default()
        })
        .unwrap();
    assert_eq!(
        r.rows[0].line(),
        "7：A=小数 | B=120.5 | C==B7*2（结果 241）"
    );
    let budget = open(&samples::budget_xlsx());
    for info in &budget.sheets {
        let whole = budget.sheet(&info.name).unwrap();
        for row in &whole.rows {
            let one = budget
                .read(&Read {
                    sheet: info.name.clone(),
                    rows: Some(row.row.to_string()),
                    ..Read::default()
                })
                .unwrap();
            assert_eq!(
                one.rows,
                std::slice::from_ref(row),
                "「{}」第 {} 行",
                info.name,
                row.row
            );
        }
    }
}

#[test]
fn shared_formulas_know_the_defined_names() {
    // A2 是主格 `SUM(tax:vat)+A1`，B2 是往右一列的子格；tax、vat 是名称，不是列，不能跟着挪。
    let ns = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    let sheet = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><worksheet xmlns=\"{ns}\"><sheetData><row r=\"1\"><c r=\"A1\"><v>1</v></c><c r=\"B1\"><v>2</v></c></row><row r=\"2\"><c r=\"A2\"><f t=\"shared\" ref=\"A2:B2\" si=\"0\">SUM(tax:vat)+A1</f><v>4</v></c><c r=\"B2\"><f t=\"shared\" si=\"0\"/><v>5</v></c></row></sheetData></worksheet>"
    );
    let workbook = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><workbook xmlns=\"{ns}\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets><sheet name=\"表\" sheetId=\"1\" r:id=\"rId1\"/></sheets><definedNames><definedName name=\"tax\">表!$A$1</definedName><definedName name=\"vat\">表!$B$1</definedName></definedNames></workbook>"
    );
    let bytes = samples::zipped(&[
        ("[Content_Types].xml", br#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#),
        ("_rels/.rels", br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#),
        ("xl/workbook.xml", workbook.as_bytes()),
        ("xl/_rels/workbook.xml.rels", br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#),
        ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
    ]);
    let book = open(&bytes);
    let r = book
        .read(&Read {
            rows: Some("2".into()),
            ..Read::default()
        })
        .unwrap();
    let line = r.rows[0].line();
    assert!(line.contains("B==SUM(tax:vat)+B1"), "{line}");
}

/// 流式读（`read`，从中间起读、只读到某一行）和整张读进来（`sheet`）每张表、每一行一样；outline 的数也对得上。
#[test]
fn streaming_matches_whole_sheet() {
    for (path, bytes) in all_samples() {
        if !path.ends_with(".xlsx") {
            continue;
        }
        let Ok(book) = Book::open(&bytes, &Open::new(&path)) else {
            continue;
        };
        let outline = book.outline().unwrap();
        for (i, info) in book.sheets.iter().enumerate() {
            let whole = book.sheet_at(i).unwrap();
            let o = &outline.sheets[i];
            assert_eq!(
                (o.rows, o.last_row, o.last_col, o.header_row),
                (
                    whole.rows_with_content(),
                    whole.last_row(),
                    whole.last_col(),
                    whole.header_row()
                ),
                "{path}「{}」",
                info.name
            );
            if info.kind == SheetKind::Chart {
                continue;
            }
            let q = |rows: Option<String>| Read {
                sheet: info.name.clone(),
                rows,
                limit: Some(1000),
                max_chars: Some(100_000),
                ..Read::default()
            };
            let all = book.read(&q(None)).unwrap();
            assert_eq!(all.rows, whole.rows, "{path}「{}」", info.name);
            // 从每一行起读到下一行
            for (k, row) in whole.rows.iter().enumerate() {
                let to = whole.rows.get(k + 1).map_or(row.row, |r| r.row);
                let part = book.read(&q(Some(format!("{}-{to}", row.row)))).unwrap();
                assert_eq!(
                    part.rows,
                    whole.rows[k..(k + 2).min(whole.rows.len())],
                    "{path}「{}」{}",
                    info.name,
                    row.row
                );
            }
        }
    }
}

#[test]
fn grid_and_text() {
    let book = open(&samples::structure_xlsx());
    let g = book.grid("数据").unwrap();
    assert_eq!((g.first_col, g.last_col, g.header_row), (1, 4, Some(3)));
    assert_eq!(g.rows[2].cells, ["房租", "3000", "2026-10-01", "押一付三"]);
    assert_eq!(g.rows.last().unwrap().cells, ["合计", "3250.5", "7", ""]);
    assert_eq!(
        g.markdown_header(),
        "| 行 | A 项目 | B 金额 | C 日期 | D 备注 |\n| --- | --- | --- | --- | --- |"
    );
    assert_eq!(g.markdown_row(3), "| 5 | 水电 | 120.5 | 2026-10-05 |  |");
    let text = book.text().unwrap();
    assert!(text.starts_with("数据\n二〇二六年开销\n项目\t金额\t日期\t备注\n房租\t3000\t2026-10-01\t押一付三\n水电\t120.5\t2026-10-05\n"), "{text}");
    assert!(text.ends_with("\n\n单列\n名单\n张三\n李四\n王五\n"));
    // 图表页、空表不写
    let markers = open(&samples::markers_xlsx()).text().unwrap();
    assert!(!markers.contains("图表页"));
    assert_eq!(open(&samples::empty_xlsx()).text().unwrap(), "");
}

// ---------- 和旧代码逐字段对 ----------

/// Pomelo `read_rows` 的每一行和 `read` 的 `cells` 视图一样（差别只有 `EXPECTED` 里那几条）。
#[test]
fn same_as_pomelo_read_rows() {
    let mut diffs = vec![];
    for s in samples::all()
        .into_iter()
        .filter(|s| s.path.starts_with("xlsx/"))
    {
        let saved = saved(s.path);
        let book = open(&s.bytes);
        for info in book
            .sheets
            .iter()
            .filter(|x| x.kind == SheetKind::Worksheet)
        {
            let Some(theirs) = section(
                &saved,
                &format!("pomelo excel.rs · read_rows「{}」", info.name),
            ) else {
                continue;
            };
            let ours = book
                .read(&Read {
                    sheet: info.name.clone(),
                    limit: Some(1000),
                    max_chars: Some(100_000),
                    ..Read::default()
                })
                .unwrap();
            let row_of = |l: &str| {
                l.split_once('：')
                    .and_then(|(n, _)| n.trim_end_matches("（隐藏的行）").parse::<u32>().ok())
                    .unwrap_or(0)
            };
            let theirs: Vec<&str> = theirs.lines().filter(|l| !l.is_empty()).collect();
            let ours: Vec<String> = ours.rows.iter().map(|r| r.line()).collect();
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
                    diffs.push((
                        s.path.to_string(),
                        info.name.clone(),
                        r,
                        t.to_string(),
                        o.to_string(),
                    ));
                }
            }
        }
    }
    let expected: Vec<_> = EXPECTED
        .iter()
        .filter(|e| e.2 != 0)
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

/// 和旧代码不同的格子，每一类都写在 DIFF.md（`tests/fixtures/baseline/DIFF.md`）里。
const KINDS: &[&str] = &[
    common::compare::CSV_ENCODING,
    common::compare::CSV_CR,
    common::compare::CSV_POMELO_SEP,
    common::compare::ODS_DATES,
    "格子里的换行统一成 \\n（Pith 留着 CSV 原样的 \\r\\n）",
    "没存结果的公式写「待 Excel 重算」",
    "日期写成日期（旧代码经 calamine 写序号）",
    "百分比写成 12.5%（旧代码写 0.125）",
    "数字收掉浮点误差、按值写（0.30000000000000004 → 0.3）",
    "布尔写 TRUE、FALSE（旧代码经 calamine 写 true、false）",
    "grid 留格子里原样的换行和空白（旧代码压成一行）",
    "grid 留原样的 |（旧代码换成 /）",
    "grid 不截断长格子（旧代码截到 200 字）",
    "grid、text 从第一列有字的列起（旧代码从 calamine 的范围起，左边多几列空的）",
    "grid、text 从第一列有字的列起（旧代码从 calamine 的范围起，左边多几列空的）",
];

/// Pomelo `read_table`（知识库）↔ `grid`；Pomelo `table_query`（`pomelo_table` 的行）↔ `read` 的 `table` 视图；
/// Pith `sheet_text` ↔ `text`。逐格比，不一样的都要归进上面几类。
#[test]
fn same_as_old_tables() {
    let mut kinds: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut odd: Vec<String> = vec![];
    let mut seen = 0;
    for (path, bytes) in all_samples() {
        let saved = saved(&path);
        let Ok(book) = Book::open(&bytes, &Open::new(&path)) else {
            continue;
        };
        seen += common::compare::compare_with_old(&path, &book, &saved, &mut kinds, &mut odd);
    }
    assert!(seen > 20, "{seen}");
    assert!(odd.is_empty(), "归不了类的差别：\n{}", odd.join("\n"));
    for k in kinds.keys() {
        assert!(KINDS.contains(k), "{k}");
    }
    println!("和旧代码不同的格子：{kinds:#?}");
}
