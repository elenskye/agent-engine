//! CSV 和旧格式（v0.2 Phase 4）：CSV 的编码和分隔符，Pith `csv_rows`、Pomelo `parse_csv` 的测试照样过；
//! .xls、.xlsb、.ods 读出的值和它们的 .xlsx 原件一样（有意的差别列在下面）；Excel 2003 的 XML；冒充 .xls 的网页；
//! Numbers（要本机装着 Numbers，手动跑）。
#![cfg(feature = "samples")]

use engine_excel::{
    Book, Cond, DetectedBy, Error, Format, Op, Open, Read, Sheet, Value, View, Visibility, samples,
};
use std::path::Path;

fn open(bytes: &[u8], name: &str) -> Book {
    Book::open(bytes, &Open::new(name)).unwrap()
}

fn grid(book: &Book) -> Vec<Vec<String>> {
    book.grid_at(0)
        .unwrap()
        .rows
        .into_iter()
        .map(|r| r.cells)
        .collect()
}

fn csv(path: &str) -> Vec<u8> {
    samples::csv_samples()
        .into_iter()
        .find(|(p, _)| *p == path)
        .unwrap()
        .1
}

// ---------- CSV ----------

#[test]
fn every_encoding_of_the_same_csv_reads_the_same() {
    let simple = [
        ["二〇二四年示例市统计", "", "", ""],
        ["城市", "季度", "说明", "金额"],
        ["示例市", "2024Q4", "带逗号, 和\"引号\"", "48200"],
        ["样本市", "2024Q4", "两行\n内容", "61500"],
    ];
    for (path, name, by) in [
        ("csv/utf8.csv", "UTF-8", DetectedBy::Valid),
        ("csv/utf8-bom-crlf.csv", "UTF-8", DetectedBy::Bom),
        ("csv/utf16be.csv", "UTF-16BE", DetectedBy::Bom),
        ("csv/utf16le-nobom.csv", "UTF-16LE", DetectedBy::Pattern),
        ("csv/gbk.csv", "GBK", DetectedBy::Guess),
    ] {
        let book = open(&csv(path), path);
        assert_eq!(book.format, Format::Csv);
        let info = book.csv.as_ref().unwrap();
        assert_eq!(
            (
                info.encoding.name.as_str(),
                info.encoding.by,
                info.delimiter
            ),
            (name, by, ','),
            "{path}"
        );
        assert_eq!(grid(&book), simple, "{path}");
        let o = book.outline().unwrap();
        assert_eq!(o.sheets[0].header_row, Some(2), "{path}");
    }
    // 繁体的 Big5 不当成 GB18030
    let big5 = open(&csv("csv/big5.csv"), "big5.csv");
    assert_eq!(big5.csv.as_ref().unwrap().encoding.label(), "Big5（猜的）");
    assert_eq!(
        grid(&big5)[2],
        ["臺北市", "2024Q4", "帶逗號, 和\"引號\"", "48200"]
    );
    // 制表符（UTF-16 LE 有 BOM）、分号（小数逗号）、.tsv、只用 \r 换行、引号的各种写法
    let tab = open(&csv("csv/utf16le-tab.csv"), "a.csv");
    assert_eq!(tab.csv.as_ref().unwrap().delimiter, '\t');
    assert_eq!(grid(&tab)[2][2], "带制表符\t 和\"引号\"");
    let semi = open(&csv("csv/semicolon.csv"), "a.csv");
    assert_eq!(grid(&semi)[1], ["Berlin", "2024Q4", "1,5", "12,5%"]);
    assert_eq!(grid(&semi)[2][2], "2;5");
    let tsv = open(&csv("csv/tab.tsv"), "tab.tsv");
    assert_eq!(grid(&tsv)[1], ["苹果", "3", "红的\t大的"]);
    let cr = open(&csv("csv/cr.csv"), "cr.csv");
    assert_eq!(grid(&cr), [["名字", "数量"], ["苹果", "3"], ["香蕉", "5"]]);
    let quotes = open(&csv("csv/quotes.csv"), "q.csv");
    assert_eq!(
        grid(&quotes),
        [
            ["a", "b", "c", "d"],
            ["", "x\"", " 前后空格 ", ""],
            ["多\n行\n格子", "2", "", ""],
            ["1", "\"开头的引号", "3", "4"]
        ]
    );
    // 引号里的换行不另算一行
    assert_eq!(
        quotes
            .read(&Read::default())
            .unwrap()
            .rows
            .iter()
            .map(|r| r.row)
            .collect::<Vec<_>>(),
        [1, 2, 3, 4]
    );
}

#[test]
fn csv_names_values_and_queries() {
    let book = open(&csv("csv/gbk.csv"), "local/下载/2024 统计.csv");
    assert_eq!(book.sheets[0].name, "2024 统计");
    // 只有一张表：不写表名也行
    let r = book.read(&Read::default()).unwrap();
    assert_eq!(r.sheet, "2024 统计");
    // 值都是文字，比大小按看起来的样子
    assert!(matches!(&r.rows[2].cells[3].value, Value::Text(t) if t == "48200"));
    let big = book
        .read(&Read {
            filter: vec![Cond {
                column: Some("金额".into()),
                op: Op::Gt,
                value: "50000".into(),
            }],
            view: View::Table,
            ..Read::default()
        })
        .unwrap();
    assert_eq!(big.rows.iter().map(|r| r.row).collect::<Vec<_>>(), [4]);
    assert!(
        big.text
            .contains("| 4 | 样本市 | 2024Q4 | 两行 内容 | 61500 |"),
        "{}",
        big.text
    );
    // outline 写编码和分隔符
    let o = book.outline().unwrap();
    assert!(
        o.text()
            .starts_with("CSV（GBK（猜的），逗号分隔），值都是文字。"),
        "{}",
        o.text()
    );
    // 指定编码；编码名写错
    let forced = Book::open(
        &csv("csv/gbk.csv"),
        &Open {
            encoding: Some("gb18030"),
            ..Open::new("a.csv")
        },
    )
    .unwrap();
    assert_eq!(forced.csv.as_ref().unwrap().encoding.by, DetectedBy::Given);
    assert_eq!(grid(&forced), grid(&book));
    let bad = Book::open(
        b"a,b",
        &Open {
            encoding: Some("klingon"),
            ..Open::new("a.csv")
        },
    )
    .unwrap_err();
    assert_eq!(
        (bad.kind(), bad),
        ("bad_args", Error::BadEncodingName("klingon".into()))
    );
    // 二进制冒充 CSV；删到零行的 CSV 仍可读
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend([0u8; 64]);
    assert_eq!(
        Book::open(&png, &Open::new("a.csv")).unwrap_err(),
        Error::NotSpreadsheet
    );
    let empty = Book::open(b"", &Open::new("a.csv")).unwrap();
    assert!(empty.sheet("").unwrap().rows.is_empty());
}

/// Pith `research/content.rs` 和 Pomelo `youzi/office.rs` 里 CSV 的测试，照样过（格子用 `grid` 比，Pith 取正文用
/// `text`；行号、表头这些写法不同的不比）。
#[test]
fn pith_and_pomelo_csv_tests() {
    // Pith csv_handles_quotes_and_delimiters
    let rows = |text: &str| grid(&open(text.as_bytes(), "t.csv"));
    assert_eq!(
        rows("年份,\"说明, 带逗号\",\"带\"\"引号\"\"\"\r\n2024,\"两行\n内容\",1.25\n"),
        [
            ["年份", "说明, 带逗号", "带\"引号\""],
            ["2024", "两行\n内容", "1.25"]
        ]
    );
    assert_eq!(rows("a;b;c\n1;2;3"), [["a", "b", "c"], ["1", "2", "3"]]);
    assert_eq!(rows("a\tb\n1\t2\n"), [["a", "b"], ["1", "2"]]);
    let text = open("年份,失业率（%）,\n2024,12.3,\n,,\n".as_bytes(), "t.csv")
        .text()
        .unwrap();
    assert_eq!(text, "年份\t失业率（%）\n2024\t12.3\n");
    // Pith encodings（CSV 能遇到的那几条：UTF-8、没声明的 GBK、BOM）
    assert_eq!(rows("示例市"), [["示例市"]]);
    let gbk = encoding_rs::GBK.encode("示例市统计局").0.into_owned();
    assert_eq!(grid(&open(&gbk, "t.csv")), [["示例市统计局"]]);
    assert_eq!(rows("\u{feff}abc"), [["abc"]]);
    // Pomelo csv_quotes_tabs_and_trims：最后一行全空的不算（Pomelo trimmed 以后数据行是 2）
    let book = open(
        "名称,备注\r\n\"苹果, 红\",\"说 \"\"好\"\"\"\n香蕉,\n,\n".as_bytes(),
        "t.csv",
    );
    assert_eq!(
        grid(&book),
        [
            vec!["名称", "备注"],
            vec!["苹果, 红", "说 \"好\""],
            vec!["香蕉", ""]
        ]
    );
    assert_eq!(book.outline().unwrap().sheets[0].rows - 1, 2);
    assert_eq!(rows("a\tb\n1\t2")[1], ["1", "2"]);
}

// ---------- .xls、.xlsb、.ods ----------

/// 和 .xlsx 原件不一样、而且是有意的（格式或 calamine 给不了的，见 DIFF.md）：(文件, 格子, 为什么)。
const OLD_EXPECTED: &[(&str, &str, &str)] = &[
    ("kinds.xlsb", "B37", "calamine 不给 .xlsb 公式的错误结果"),
    ("kinds.ods", "B4", "calamine 把 .ods 的注音拼在字后面"),
    (
        "date1904.ods",
        "B4",
        "Excel 把 1904 年起算的序号 0 存成 .ods 的普通数",
    ),
];

/// 一张表里每格的值（位置 → 值）。百分比按数比（旧格式读不到百分比格式），日期按序号比。
fn values(s: &Sheet) -> Vec<((u32, u32), Value)> {
    s.rows
        .iter()
        .flat_map(|r| {
            r.cells.iter().map(move |c| {
                let v = match &c.value {
                    Value::Percent(x) => Value::Number(*x),
                    Value::Date { serial, .. } => Value::Date {
                        serial: (serial * 86_400.0).round() / 86_400.0,
                        time_only: false,
                    },
                    v => v.clone(),
                };
                ((r.row, c.col), v)
            })
        })
        .collect()
}

#[test]
fn old_formats_read_the_same_values_as_their_xlsx() {
    let fixed = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/fixed");
    let mut diffs = vec![];
    let mut compared = 0;
    for name in ["platform", "kinds", "structure", "date1904", "empty"] {
        let xlsx = open(
            &std::fs::read(fixed.join(format!("{name}.xlsx"))).unwrap(),
            "a.xlsx",
        );
        for ext in ["xls", "xlsb", "ods"] {
            let file = format!("{name}.{ext}");
            let book = open(&std::fs::read(fixed.join(&file)).unwrap(), &file);
            assert_eq!(book.format.label(), format!(".{ext}"));
            assert_eq!(book.sheets.len(), xlsx.sheets.len(), "{file}");
            for i in 0..xlsx.sheets.len() {
                let (a, b) = (xlsx.sheet_at(i).unwrap(), book.sheet_at(i).unwrap());
                // 隐藏的表认得出（.ods 没有「很隐藏」）
                assert_eq!(
                    a.visibility == Visibility::Visible,
                    b.visibility == Visibility::Visible,
                    "{file}「{}」",
                    a.name
                );
                let (va, vb) = (values(&a), values(&b));
                let mut at: Vec<(u32, u32)> = va.iter().chain(&vb).map(|x| x.0).collect();
                at.sort();
                at.dedup();
                for k in at {
                    let x = va.iter().find(|v| v.0 == k).map(|v| &v.1);
                    let y = vb.iter().find(|v| v.0 == k).map(|v| &v.1);
                    compared += 1;
                    if x != y {
                        diffs.push((file.clone(), engine_excel::addr::cell_name(k.1, k.0)));
                    }
                }
            }
        }
    }
    let expected: Vec<(String, String)> = OLD_EXPECTED
        .iter()
        .map(|(f, c, _)| (f.to_string(), c.to_string()))
        .collect();
    assert_eq!(diffs, expected);
    assert!(compared > 400, "{compared}");
}

#[test]
fn what_old_formats_give() {
    let fixed = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/fixed");
    let read = |file: &str| open(&std::fs::read(fixed.join(file)).unwrap(), file);
    // .ods 的公式换成 Excel 的写法，错误结果是错误
    let ods = read("kinds.ods").sheet_at(0).unwrap();
    let text = |s: &Sheet, at: &str| {
        let (c, r) = engine_excel::addr::parse_cell(at).unwrap();
        s.cell(c, r).map_or(String::new(), |c| c.text())
    };
    assert_eq!(text(&ods, "C6"), "=B6*2（结果 6000）");
    assert_eq!(text(&ods, "B24"), "=CONCAT(\"a\",\"b\")（结果 ab）");
    assert_eq!(text(&ods, "B37"), "=1/0（结果 #DIV/0!）");
    let s = read("structure.ods").sheet_at(0).unwrap();
    assert_eq!(text(&s, "B9"), "=SUBTOTAL(9,B4:B8)（结果 3251.5）");
    assert_eq!(text(&s, "C9"), "='Bob''s_表'!B2（结果 7）");
    // .xls、.xlsb 只给公式的结果；合并格只有 .xls 有
    let xls = read("structure.xls");
    let s = xls.sheet_at(0).unwrap();
    assert_eq!(text(&s, "C9"), "7");
    assert_eq!(s.merged.len(), 2);
    assert!(xls.outline().unwrap().text().starts_with(
        ".xls，7 张表。只读得到公式的结果，读不到公式本身；只能读，要改请先另存成 .xlsx。"
    ));
    // 1904 年起算的、1900 年的闰年错
    let d = read("date1904.xls").sheet_at(0).unwrap();
    assert_eq!(
        (text(&d, "B2"), text(&d, "B4")),
        ("2026-10-02".into(), "1904-01-01".into())
    );
    let k = read("kinds.xlsb").sheet_at(0).unwrap();
    assert_eq!(
        ["B13", "B32", "B34", "B35"].map(|a| text(&k, a)),
        ["06:00", "1900-01-01", "1900-02-29", "1900-03-01"]
    );
    let k = read("kinds.ods").sheet_at(0).unwrap();
    assert_eq!(
        ["B13", "B32", "B34", "B35"].map(|a| text(&k, a)),
        ["06:00", "1900-01-01", "1900-02-29", "1900-03-01"]
    );
    assert_eq!(read("empty.ods").outline().unwrap().sheets[0].rows, 0);
}

// ---------- Excel 2003 XML、网页 ----------

#[test]
fn excel_2003_xml() {
    let book = open(&samples::xml2003_xls(), "报表.xls");
    assert_eq!(book.format, Format::Xml2003);
    let r = book
        .read(&Read {
            sheet: "开销".into(),
            ..Read::default()
        })
        .unwrap();
    assert_eq!(
        r.text,
        "表「开销」：整张表，列出第 1–10 行里有内容的 9 行。
表头第 3 行：A 项目 · B 金额 · C 日期 · D 占比 · E 备注
合并的格子 A1:D1（只改左上角那格）
隐藏的列 E
1：A=二〇二六年开销
3：A=项目 | B=金额 | C=日期 | D=占比 | E=备注
4：A=房租 | B=3000 | C=2026-10-01 | D==B4/$B$9（结果 92.293493%） | E=押一付三
5：A=水电 | B=120.5 | C=2026-10-05 | D==B5/$B$9（结果 3.707122%）
6（隐藏的行）：A=隐藏的一行 | B=1
7：A=网费 | B=80 | E=两个月 一起交
8：A=交了吗 | B=TRUE | C=06:30 | D==1/0（结果 #DIV/0!）
9：A=合计 | B==SUBTOTAL(9,B4:B7)（结果 3250.5） | C==备用!$B$1*2（结果 14）
10：A=编号 | B=007"
    );
    let o = book.outline().unwrap();
    assert!(
        o.text()
            .contains("- 「备用」1 行，到第 1 行、B 列（隐藏的表，设了保护，不能改）"),
        "{}",
        o.text()
    );
    // 网站导出的：开头声明 gb2312
    let gbk = open(&samples::xml2003_gbk(), "统计.xls");
    assert_eq!(gbk.sheets[0].name, "统计表");
    assert_eq!(grid(&gbk)[1], ["示例市", "48200"]);
}

#[test]
fn web_pages_named_xls() {
    for (bytes, name) in [
        (samples::web_table_xls(), "报表.xls"),
        (samples::web_mht_xls(), "报表.xls"),
    ] {
        let e = Book::open(&bytes, &Open::new(name)).unwrap_err();
        assert_eq!((e.kind(), e.clone()), ("web_page", Error::WebPage));
        assert!(e.to_string().contains("这其实是网页（HTML）"));
    }
}

// ---------- Numbers ----------

/// 借 Numbers 来回转一次（.xlsx → .numbers → .xlsx）后值和原件不一样的表：(样本, 表, 为什么)。2026-11-28 一张也没有；
/// Numbers 导入时丢掉的很隐藏的表、保护不比（按表名对）。
const NUMBERS_EXPECTED: &[(&str, &str, &str)] = &[];

/// 借本机的 Numbers 导出（手动跑：`ENGINE_EXCEL_NUMBERS=1 cargo test --features samples --test formats -- --ignored numbers`）。
/// 读 `samples/fixed/*.numbers`（`scripts/fixed-samples.sh` 借 Numbers 从样本另存的），值和 .xlsx 原件一样；
/// 再读 `local/old/numbers/` 里的公开样本。
#[test]
#[ignore]
fn numbers_files_through_numbers() {
    if std::env::var_os("ENGINE_EXCEL_NUMBERS").is_none() || !engine_excel::numbers::installed() {
        eprintln!("没设 ENGINE_EXCEL_NUMBERS 或没装 Numbers，跳过");
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for name in ["platform", "structure", "date1904"] {
        let file = root.join(format!("samples/fixed/{name}.numbers"));
        let Ok(bytes) = std::fs::read(&file) else {
            eprintln!("没有 {}，跳过", file.display());
            continue;
        };
        let book = open(&bytes, "a.numbers");
        assert_eq!(book.format, Format::Numbers);
        let xlsx = open(
            &std::fs::read(root.join(format!("samples/fixed/{name}.xlsx"))).unwrap(),
            "a.xlsx",
        );
        println!("{name}.numbers：{}", book.outline().unwrap().text());
        // 按表名对：Numbers 导入 .xlsx 时会丢掉很隐藏的表
        for info in &book.sheets {
            let a = values(&xlsx.sheet(&info.name).unwrap());
            let b = values(&book.sheet(&info.name).unwrap());
            let differ: Vec<String> = a
                .iter()
                .filter(|x| !b.contains(x))
                .map(|x| format!("{:?}", x))
                .chain(
                    b.iter()
                        .filter(|x| !a.contains(x))
                        .map(|x| format!("新 {:?}", x)),
                )
                .collect();
            assert!(
                NUMBERS_EXPECTED
                    .iter()
                    .any(|(f, sh, _)| *f == name && *sh == info.name)
                    || differ.is_empty(),
                "{name}「{}」：{differ:?}",
                info.name
            );
        }
    }
    for e in std::fs::read_dir(root.join("../../local/excel/old/numbers"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let bytes = std::fs::read(e.path()).unwrap();
        let book = open(&bytes, "a.numbers");
        println!("{}：{}", e.path().display(), book.outline().unwrap().text());
    }
}
