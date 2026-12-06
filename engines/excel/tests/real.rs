//! 真实副本的批量核对（手动跑，文件只在本机 `local/`，不进 Git）：
//!
//! ```sh
//! ENGINE_EXCEL_REAL=local cargo test --release --features samples --test real -- --ignored --nocapture
//! ```
//!
//! 每份：认格式、读进来、`outline`、每张表和 calamine 逐格对；流式读（开头、中间、最后几行）和整张读一样；
//! `grid`、`text` 和 Pomelo `read_table`、`table_query`，Pith `sheet_text`、`csv_rows` 的旧输出逐格比（差别按
//! DIFF.md 归类）。查和找：每张表抽几格，用它显示的文字回头找（只在这一格里找要落在这一格；整份找要
//! 找得到它；换成全角也找得到），再用 `where` 查回这一行（`contains` 和 `=`）；整份找一个没有的词，记最慢的一份。
//! 报告写进 `local/real-report.txt`。.numbers 要借本机 Numbers 导出，加 `ENGINE_EXCEL_NUMBERS=1` 才读。
#![cfg(feature = "samples")]

mod common;

use engine_excel::verify::against_calamine;
use engine_excel::{Book, Cond, FindScope, Format, Op, Open, Query, Read, SheetKind, Visibility};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn real_files(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                // 旧代码的对照不算
                if p.file_name().is_some_and(|n| n != "baseline") {
                    stack.push(p);
                }
            } else if p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                matches!(
                    e.to_lowercase().as_str(),
                    "xlsx" | "xlsm" | "xls" | "xlsb" | "ods" | "csv" | "tsv" | "numbers"
                )
            }) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

#[test]
#[ignore]
fn real_copies() {
    let root = PathBuf::from(std::env::var("ENGINE_EXCEL_REAL").expect("ENGINE_EXCEL_REAL=<目录>"));
    let mut report = String::new();
    let (mut read, mut refused, mut problems, mut pomelo_lines) = (0, 0, 0, 0);
    let (mut stream_bad, mut kinds, mut odd) = (0, BTreeMap::new(), 0usize);
    let mut fq = FindStats::default();
    for path in real_files(&root) {
        let rel = path
            .strip_prefix(&root)
            .unwrap_or(&path)
            .to_string_lossy()
            .to_string();
        let bytes = std::fs::read(&path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let started = Instant::now();
        // .numbers 要借 Numbers 导出（会开 Numbers），设了 ENGINE_EXCEL_NUMBERS 才读
        if name.ends_with(".numbers") && std::env::var_os("ENGINE_EXCEL_NUMBERS").is_none() {
            refused += 1;
            report.push_str(&format!(
                "\n## {rel}\n没读：.numbers 要设 ENGINE_EXCEL_NUMBERS=1（借本机 Numbers 导出）\n"
            ));
            continue;
        }
        let opened = std::panic::catch_unwind(|| Book::open(&bytes, &Open::new(&name)));
        let ms = started.elapsed().as_millis();
        match opened {
            Err(_) => panic!("{rel}：读的时候崩溃了"),
            Ok(Err(e)) => {
                refused += 1;
                report.push_str(&format!("\n## {rel}\n{}：{e}\n", e.kind()));
            }
            Ok(Ok(book)) => {
                read += 1;
                let sheets: Vec<engine_excel::Sheet> = (0..book.sheets.len())
                    .map(|i| book.sheet_at(i).unwrap())
                    .collect();
                let cells: usize = sheets
                    .iter()
                    .flat_map(|s| &s.rows)
                    .map(|r| r.cells.len())
                    .sum();
                report.push_str(&format!(
                    "\n## {rel}（{} 格，{ms} ms）\n{}\n",
                    cells,
                    book.outline().unwrap().text()
                ));
                // 和 Pomelo 的旧读法逐行比（对照由 tests/baseline.rs 的 old_code_on_real_copies 先写好）
                let saved = root.join("baseline").join(format!("{rel}.txt"));
                if let Ok(saved) = std::fs::read_to_string(&saved) {
                    let mut differ = vec![];
                    for sheet in &sheets {
                        let title = format!("## pomelo excel.rs · read_rows「{}」\n", sheet.name);
                        let Some(at) = saved.find(&title) else {
                            continue;
                        };
                        let body = &saved[at + title.len()..];
                        let body = &body[..body.find("\n## ").unwrap_or(body.len())];
                        let theirs: Vec<&str> = body.lines().filter(|l| !l.is_empty()).collect();
                        let ours: Vec<String> = sheet.rows.iter().map(|r| r.line()).collect();
                        for (i, line) in ours.iter().enumerate() {
                            if theirs.get(i) != Some(&line.as_str()) {
                                differ.push(format!(
                                    "「{}」\n  Pomelo：{}\n  引擎：  {line}",
                                    sheet.name,
                                    theirs.get(i).unwrap_or(&"")
                                ));
                            }
                        }
                        if theirs.len() > ours.len() {
                            differ.push(format!(
                                "「{}」Pomelo 多 {} 行",
                                sheet.name,
                                theirs.len() - ours.len()
                            ));
                        }
                    }
                    if saved.contains("## pomelo excel.rs · Book::open\n错误") {
                        report.push_str("Pomelo 打不开这份\n");
                    }
                    pomelo_lines += differ.len();
                    for d in differ.iter().take(5) {
                        report.push_str(&format!("和 Pomelo 不同：{d}\n"));
                    }
                    if differ.len() > 5 {
                        report
                            .push_str(&format!("……和 Pomelo 不同的还有 {} 行\n", differ.len() - 5));
                    }
                }
                // 流式读：开头、中间、最后几行，和整张读进来的一样；outline 的数对得上
                let outline = book.outline().unwrap();
                for (i, s) in sheets.iter().enumerate() {
                    let o = &outline.sheets[i];
                    if (o.rows, o.last_row, o.header_row)
                        != (s.rows_with_content(), s.last_row(), s.header_row())
                    {
                        stream_bad += 1;
                        report.push_str(&format!("outline 和整张读不一样：「{}」\n", s.name));
                    }
                    if s.kind == SheetKind::Chart || s.rows.is_empty() {
                        continue;
                    }
                    let n = s.rows.len();
                    for k in [0, n / 2, n.saturating_sub(5)] {
                        let want = &s.rows[k..(k + 5).min(n)];
                        let got = book
                            .read(&Read {
                                sheet: s.name.clone(),
                                rows: Some(format!("{}-{}", want[0].row, want.last().unwrap().row)),
                                limit: Some(1000),
                                max_chars: Some(100_000),
                                ..Read::default()
                            })
                            .unwrap();
                        if got.rows != want {
                            stream_bad += 1;
                            report.push_str(&format!(
                                "流式读和整张读不一样：「{}」第 {} 行起\n",
                                s.name, want[0].row
                            ));
                        }
                    }
                }
                // grid、text 和旧代码逐格比
                if let Ok(saved) =
                    std::fs::read_to_string(root.join("baseline").join(format!("{rel}.txt")))
                {
                    let mut wrong = vec![];
                    common::compare::compare_with_old(&rel, &book, &saved, &mut kinds, &mut wrong);
                    odd += wrong.len();
                    for w in wrong.iter().take(5) {
                        report.push_str(&format!("和旧代码不同、归不了类：{w}\n"));
                    }
                    if wrong.len() > 5 {
                        report.push_str(&format!("……归不了类的还有 {} 处\n", wrong.len() - 5));
                    }
                }
                // 查和找
                find_and_query(&rel, &book, &sheets, &mut fq, &mut report);
                // 另一个读法逐格核对只对 .xlsx 有意义（别的格式本来就是 calamine 读的，CSV 它读不了）
                if !matches!(book.format, Format::Xlsx | Format::Xlsm) {
                    if let Some(c) = &book.csv {
                        report.push_str(&format!("CSV：{}\n", c.label()));
                    }
                    continue;
                }
                match against_calamine(&bytes, &book) {
                    Ok(list) => {
                        problems += list.len();
                        for p in list.iter().take(30) {
                            report.push_str(&format!("对不上：{p}\n"));
                        }
                        if list.len() > 30 {
                            report.push_str(&format!("……还有 {} 处\n", list.len() - 30));
                        }
                    }
                    Err(e) => report.push_str(&format!("calamine 打不开：{e}\n")),
                }
            }
        }
    }
    let summary = format!(
        "读了 {read} 份，没读（报错或还不支持）{refused} 份，和 calamine 对不上 {problems} 处，和 Pomelo 的读法不同 {pomelo_lines} 行；\
         流式读和整张读不一样 {stream_bad} 处；grid、text 和旧代码不同、归不了类 {odd} 处，归了类的 {kinds:?}\n{}\n",
        fq.summary()
    );
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/excel/real-report.txt");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    std::fs::write(&out, format!("{summary}{report}")).unwrap();
    println!("{summary}报告：{}", out.display());
}

/// 查和找的统计。
#[derive(Default)]
struct FindStats {
    cells: usize,
    /// 只在这一格里找：没找到，或落到别的格子。
    misplaced: usize,
    /// 整份找：没找到这一格（没截断时）。
    missing: usize,
    /// 换成全角：没找到。
    wide: usize,
    /// 隐藏的表里的命中没标「隐藏的表」。
    unmarked: usize,
    /// where contains / = 没列出这一行。
    contains_bad: usize,
    equal_bad: usize,
    /// 整份找一个没有的词：最慢的一份（毫秒、文件）。
    slowest: (u128, String),
    total_ms: u128,
}

impl FindStats {
    fn summary(&self) -> String {
        format!(
            "找：抽了 {} 格，只在这一格里找落错或没找到 {}，整份找漏掉 {}，换成全角找不到 {}，隐藏的表没标 {}；\
             查：contains 没列出 {}，= 没列出 {}；整份找一个没有的词一共 {} ms，最慢 {} ms（{}）",
            self.cells,
            self.misplaced,
            self.missing,
            self.wide,
            self.unmarked,
            self.contains_bad,
            self.equal_bad,
            self.total_ms,
            self.slowest.0,
            self.slowest.1
        )
    }
}

/// ASCII 换成全角（`３０００`、`ＡＢＣ`）。
fn wide(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '!'..='~' => char::from_u32(c as u32 + 0xFEE0).unwrap_or(c),
            c => c,
        })
        .collect()
}

fn find_and_query(
    rel: &str,
    book: &Book,
    sheets: &[engine_excel::Sheet],
    st: &mut FindStats,
    report: &mut String,
) {
    let mut notes = vec![];
    for s in sheets {
        if s.kind == SheetKind::Chart || s.rows.is_empty() {
            continue;
        }
        // 每张表抽 6 行，每行取一格（列跟着轮换），显示的文字 1–60 字
        let n = s.rows.len();
        for k in 0..6usize {
            let r = &s.rows[(k * n / 6).min(n - 1)];
            let filled: Vec<_> = r
                .cells
                .iter()
                .filter(|c| {
                    let t = c.display();
                    let t = t.trim();
                    !t.is_empty()
                        && t.chars().count() <= 60
                        && !engine_core::find::normalize(t).text.is_empty()
                })
                .collect();
            if filled.is_empty() {
                continue;
            }
            let c = filled[k % filled.len()];
            let shown = c.display();
            let text = shown.trim();
            let cell = engine_excel::addr::cell_name(c.col, r.row);
            st.cells += 1;
            let one = FindScope {
                sheets: vec![s.name.clone()],
                range: Some(cell.clone()),
                ..FindScope::default()
            };
            let f = book.find(&Query::new(text), &one).unwrap();
            if f.total == 0 || f.hits.iter().any(|h| h.location.cell != cell) {
                st.misplaced += 1;
                notes.push(format!(
                    "只在 {cell} 里找「{text}」：{} 处，落在 {:?}",
                    f.total,
                    f.hits
                        .iter()
                        .map(|h| h.location.cell.as_str())
                        .collect::<Vec<_>>()
                ));
            }
            let mut q = Query::new(text);
            q.max_hits = 100;
            let f = book.find(&q, &FindScope::default()).unwrap();
            if !f.truncated
                && !f
                    .hits
                    .iter()
                    .any(|h| h.location.sheet == s.name && h.location.cell == cell)
            {
                st.missing += 1;
                notes.push(format!(
                    "整份找「{text}」：{} 处，没有「{}」{cell}",
                    f.total, s.name
                ));
            }
            if s.visibility != Visibility::Visible
                && f.hits.iter().any(|h| {
                    h.location.sheet == s.name
                        && h.location.hidden != Some(engine_excel::Hidden::Sheet)
                })
            {
                st.unmarked += 1;
            }
            if text.chars().any(|c| c.is_ascii_graphic()) {
                let w = wide(text);
                if book.find(&Query::new(&w), &one).unwrap().total == 0 {
                    st.wide += 1;
                    notes.push(format!("只在 {cell} 里找全角的「{w}」：没找到"));
                }
            }
            // where 查回这一行
            let col = engine_excel::addr::col_name(c.col);
            for (op, bad) in [
                (Op::Contains, &mut st.contains_bad),
                (Op::Eq, &mut st.equal_bad),
            ] {
                let got = book
                    .read(&Read {
                        sheet: s.name.clone(),
                        rows: Some(r.row.to_string()),
                        filter: vec![Cond {
                            column: Some(col.clone()),
                            op,
                            value: text.to_string(),
                        }],
                        ..Read::default()
                    })
                    .unwrap();
                if got.rows.len() != 1 {
                    *bad += 1;
                    notes.push(format!(
                        "查 {col} {} 「{text}」（第 {} 行）：没列出",
                        op.symbol(),
                        r.row
                    ));
                }
            }
        }
    }
    let started = Instant::now();
    let f = book
        .find(
            &Query::new("引擎核对用的不存在的词 zqxj"),
            &FindScope::default(),
        )
        .unwrap();
    let ms = started.elapsed().as_millis();
    st.total_ms += ms;
    if ms >= st.slowest.0 {
        st.slowest = (ms, rel.to_string());
    }
    report.push_str(&format!("找一个没有的词：{} 处，{ms} ms\n", f.total));
    for note in notes.iter().take(10) {
        report.push_str(&format!("查和找：{note}\n"));
    }
    if notes.len() > 10 {
        report.push_str(&format!("……查和找还有 {} 处\n", notes.len() - 10));
    }
}

/// 实际副本只在内存中改。每份选第一张可编辑的工作表，独立验证其余表也完整。
#[test]
#[ignore]
fn real_edits() {
    use engine_excel::{
        Error,
        edit::{Change, Edit, edit},
    };
    let root = PathBuf::from(std::env::var("ENGINE_EXCEL_REAL").expect("ENGINE_EXCEL_REAL=<目录>"));
    let mut written = 0;
    let mut refused = 0;
    for path in real_files(&root) {
        let ext = path
            .extension()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase();
        if !matches!(ext.as_str(), "xlsx" | "xlsm" | "csv" | "tsv") {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy();
        let open = Open::new(&name);
        let book = match Book::open(&bytes, &open) {
            Ok(b) => b,
            Err(Error::Locked) => {
                refused += 1;
                continue;
            }
            Err(e) => panic!("{name}: {e}"),
        };
        let mut edited = false;
        for info in &book.sheets {
            if info.kind != SheetKind::Worksheet {
                continue;
            }
            let request = Edit {
                changes: vec![Change {
                    sheet: info.name.clone(),
                    cell: "A1".into(),
                    value: "phase-one".into(),
                }],
                ..Edit::default()
            };
            let report = edit(&bytes, &open, &request).unwrap_or_else(|e| panic!("{name}: {e}"));
            if !report.rejected.is_empty() {
                continue;
            }
            let output = report.bytes.expect("已通过的改动应交回新文件");
            let reopened = Book::open(&output, &open).unwrap();
            let sheet = reopened.sheet(&info.name).unwrap();
            assert_eq!(sheet.cell(1, 1).unwrap().display(), "phase-one", "{name}");
            edited = true;
            break;
        }
        if edited {
            written += 1;
        } else {
            refused += 1;
        }
    }
    println!("核对并读回 {written} 份，因加密或所选位置不可改等原因跳过 {refused} 份");
    assert!(written > 0, "没有验收到任何可写样本");
}

/// 增删列：每份选第一张能改的工作表，在 A 列后加一列、删掉原来的 C 列（只有不到三列时只加），
/// 公开入口独立核对过才交文件；读回新列。拒绝的按原因归类打出来。原件只读，只在内存中改。
#[test]
#[ignore]
fn real_column_edits() {
    use engine_excel::{
        Error,
        edit::{AddCols, DeleteCols, Edit, edit},
    };
    let root = PathBuf::from(std::env::var("ENGINE_EXCEL_REAL").expect("ENGINE_EXCEL_REAL=<目录>"));
    let (mut written, mut skipped) = (0, 0);
    let mut reasons: BTreeMap<String, u32> = BTreeMap::new();
    for path in real_files(&root) {
        let ext = path
            .extension()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase();
        if !matches!(ext.as_str(), "xlsx" | "xlsm" | "csv" | "tsv") {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy();
        let open = Open::new(&name);
        let book = match Book::open(&bytes, &open) {
            Ok(b) => b,
            Err(Error::Locked) => {
                skipped += 1;
                continue;
            }
            Err(e) => panic!("{name}: {e}"),
        };
        let mut edited = false;
        for info in &book.sheets {
            if info.kind != SheetKind::Worksheet {
                continue;
            }
            let wide = book
                .sheet(&info.name)
                .is_ok_and(|s| s.rows.iter().any(|r| r.cells.iter().any(|c| c.col >= 3)));
            let request = Edit {
                add_cols: vec![AddCols {
                    sheet: info.name.clone(),
                    after: "A".into(),
                    cols: vec![vec!["phase-two".into(), "x".into()]],
                    from_row: 1,
                }],
                delete_cols: if wide {
                    vec![DeleteCols {
                        sheet: info.name.clone(),
                        cols: vec!["C".into()],
                    }]
                } else {
                    vec![]
                },
                ..Edit::default()
            };
            let report = edit(&bytes, &open, &request).unwrap_or_else(|e| panic!("{name}: {e}"));
            if !report.rejected.is_empty() {
                for r in &report.rejected {
                    // 归类：去掉表名、格子这些因文件而异的部分
                    let kind = r.split('：').next().unwrap_or(r);
                    let kind = kind.split('」').next_back().unwrap_or(kind);
                    *reasons.entry(kind.to_string()).or_default() += 1;
                }
                continue;
            }
            let output = report.bytes.expect("已通过的改动应交回新文件");
            let reopened = Book::open(&output, &open).unwrap();
            let sheet = reopened.sheet(&info.name).unwrap();
            assert_eq!(sheet.cell(2, 1).unwrap().display(), "phase-two", "{name}");
            assert_eq!(sheet.cell(2, 2).unwrap().display(), "x", "{name}");
            edited = true;
            break;
        }
        if edited {
            written += 1;
        } else {
            skipped += 1;
        }
    }
    println!("增删列核对并读回 {written} 份，跳过 {skipped} 份（加密，或每张表都不能增删列）");
    for (reason, n) in &reasons {
        println!("  拒绝 {n} 次：{reason}");
    }
    assert!(written > 0, "没有验收到任何可写样本");
}

/// 设格式（只在内存里）：每份挑第一张能改的工作表，B 列设百分比加粗、A1:C1 加底色和下边线、
/// B 列列宽 16、冻结第 1 行。写出后引擎自己独立核对，再读回 B 列已有的格子和版面。
#[test]
#[ignore]
fn real_formats() {
    use engine_excel::Error;
    use engine_excel::format::{
        CellFormat, ColumnWidth, FormatRequest, Freeze, format, layout, look,
    };
    let root = PathBuf::from(std::env::var("ENGINE_EXCEL_REAL").expect("ENGINE_EXCEL_REAL=<目录>"));
    let (mut written, mut refused, mut failed) = (0, 0, vec![]);
    for path in real_files(&root) {
        let ext = path
            .extension()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase();
        if !matches!(ext.as_str(), "xlsx" | "xlsm") {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let open = Open::new(&name);
        let book = match Book::open(&bytes, &open) {
            Ok(b) => b,
            Err(Error::Locked) => {
                refused += 1;
                continue;
            }
            Err(e) => panic!("{name}: {e}"),
        };
        let mut done = false;
        for info in &book.sheets {
            if info.kind != SheetKind::Worksheet {
                continue;
            }
            let sheet = info.name.clone();
            let request = FormatRequest {
                cells: vec![
                    CellFormat {
                        sheet: sheet.clone(),
                        range: "B".into(),
                        number_format: Some("0.0%".into()),
                        bold: Some(true),
                        ..CellFormat::default()
                    },
                    CellFormat {
                        sheet: sheet.clone(),
                        range: "A1:C1".into(),
                        fill: Some("#FFF2CC".into()),
                        border: Some("bottom".into()),
                        ..CellFormat::default()
                    },
                ],
                columns: vec![ColumnWidth {
                    sheet: sheet.clone(),
                    cols: "B".into(),
                    width: 16.0,
                }],
                freeze: vec![Freeze {
                    sheet: sheet.clone(),
                    cell: "A2".into(),
                }],
                ..FormatRequest::default()
            };
            let started = Instant::now();
            let report = match format(&bytes, &open, &request) {
                Ok(r) => r,
                Err(e) => {
                    failed.push(format!("{name}「{sheet}」：{e}"));
                    break;
                }
            };
            if !report.rejected.is_empty() {
                println!("{name}「{sheet}」拒绝：{:?}", report.rejected);
                continue;
            }
            let out = report.bytes.expect("通过的应交回新文件");
            let s = Book::open(&out, &open).unwrap().sheet(&sheet).unwrap();
            let mut checked = 0;
            for r in s.rows.iter().filter(|r| r.cell(2).is_some()).take(20) {
                let l = look(&out, &open, &sheet, &format!("B{}", r.row)).unwrap();
                assert!(
                    l.bold && l.number_format == "0.0%",
                    "{name}「{sheet}」B{}: {l:?}",
                    r.row
                );
                checked += 1;
            }
            let lay = layout(&out, &open, &sheet).unwrap();
            assert_eq!(lay.frozen.as_deref(), Some("A2"), "{name}「{sheet}」");
            assert!(
                lay.widths
                    .iter()
                    .any(|&(a, b, w)| a <= 2 && 2 <= b && (w - 16.0).abs() < 1e-9),
                "{name}「{sheet}」{:?}",
                lay.widths
            );
            println!(
                "{name}「{sheet}」：{} → {} 字节，读回 B 列 {checked} 格，{:?}",
                bytes.len(),
                out.len(),
                started.elapsed()
            );
            done = true;
            break;
        }
        if done {
            written += 1;
        } else {
            refused += 1;
        }
    }
    println!("设格式并读回 {written} 份，跳过 {refused} 份");
    assert!(failed.is_empty(), "{failed:#?}");
    assert!(written > 0, "没有验收到任何可写样本");
}

/// `excel_sheet` 在真实副本上：每份把第一张表改名（名字带空格和单引号，公式里要加引号），再单独复制第一张
/// 普通工作表、挪到最前。只在内存中改，写出后的独立核对在 `sheets::edit` 里跑；被拒绝的按原因计数。
#[test]
#[ignore]
fn real_sheets() {
    use engine_excel::Error;
    use engine_excel::sheets::{CopySheet, MoveSheet, RenameSheet, SheetEdit, edit};
    let root = PathBuf::from(std::env::var("ENGINE_EXCEL_REAL").expect("ENGINE_EXCEL_REAL=<目录>"));
    let mut done = BTreeMap::<&str, usize>::new();
    let mut refused = 0;
    let mut slowest = (0u128, String::new());
    for path in real_files(&root) {
        let ext = path
            .extension()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase();
        if !matches!(ext.as_str(), "xlsx" | "xlsm") {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let open = Open::new(&name);
        let book = match Book::open(&bytes, &open) {
            Ok(b) => b,
            Err(Error::Locked) => continue,
            Err(e) => panic!("{name}: {e}"),
        };
        let mut requests = vec![(
            "改名",
            SheetEdit {
                rename: vec![RenameSheet {
                    sheet: book.sheets[0].name.clone(),
                    to: "改 名's 表".into(),
                }],
                ..SheetEdit::default()
            },
        )];
        if let Some(ws) = book.sheets.iter().find(|s| s.kind == SheetKind::Worksheet) {
            requests.push((
                "复制",
                SheetEdit {
                    copy: vec![CopySheet {
                        sheet: ws.name.clone(),
                        name: "副本 1".into(),
                        after: None,
                    }],
                    moves: vec![MoveSheet {
                        sheet: "副本 1".into(),
                        to: 1,
                    }],
                    ..SheetEdit::default()
                },
            ));
        }
        for (what, req) in requests {
            let start = Instant::now();
            let result = edit(&bytes, &open, &req).unwrap_or_else(|e| panic!("{name} {what}: {e}"));
            let ms = start.elapsed().as_millis();
            if ms > slowest.0 {
                slowest = (ms, format!("{name} {what}"));
            }
            if let Some(out) = result.bytes {
                let first = Book::open(&out, &open).unwrap().sheets[0].name.clone();
                let want = if what == "改名" {
                    "改 名's 表"
                } else {
                    "副本 1"
                };
                assert_eq!(first, want, "{name}");
                *done.entry(what).or_default() += 1;
            } else {
                println!("{name} {what}：{}", result.rejected.join("；"));
                refused += 1;
            }
        }
    }
    println!(
        "写出并核对：{done:?}；拒绝 {refused} 次；最慢 {} ms（{}）",
        slowest.0, slowest.1
    );
    assert!(
        done.get("改名").copied().unwrap_or(0) > 0,
        "没有改名成功的样本"
    );
}

/// 表格对象：每个表格对象在第一行数据后面加一行、（数据不止一行时）删掉最后一行数据，各一批；公开入口独立
/// 核对过才交文件，读回表格的范围（加的扩进来、删的缩回去）。拒绝的按原因归类打出来。原件只读，只在内存中改。
#[test]
#[ignore]
fn real_table_edits() {
    use engine_excel::{
        Error,
        edit::{AddRows, DeleteRows, Edit, edit},
    };
    let root = PathBuf::from(std::env::var("ENGINE_EXCEL_REAL").expect("ENGINE_EXCEL_REAL=<目录>"));
    let (mut files, mut tables, mut written) = (0, 0, 0);
    let mut reasons: BTreeMap<String, u32> = BTreeMap::new();
    for path in real_files(&root) {
        let ext = path
            .extension()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase();
        if !matches!(ext.as_str(), "xlsx" | "xlsm") {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy();
        let open = Open::new(&name);
        let book = match Book::open(&bytes, &open) {
            Ok(b) => b,
            Err(Error::Locked) => continue,
            Err(e) => panic!("{name}: {e}"),
        };
        let found = book.tables();
        if found.is_empty() {
            continue;
        }
        files += 1;
        for t in found {
            tables += 1;
            let first_data = t.area.first_row + t.header_row as u32;
            let last_data = t.area.last_row - t.totals_row as u32;
            let mut cases = vec![(
                Edit {
                    add_rows: vec![AddRows {
                        sheet: t.sheet.clone(),
                        after: first_data,
                        rows: vec![vec!["phase-three".into()]],
                    }],
                    ..Edit::default()
                },
                t.area.last_row + 1,
            )];
            if last_data > first_data {
                cases.push((
                    Edit {
                        delete_rows: vec![DeleteRows {
                            sheet: t.sheet.clone(),
                            rows: vec![last_data],
                        }],
                        ..Edit::default()
                    },
                    t.area.last_row - 1,
                ));
            }
            for (request, last) in cases {
                let report =
                    edit(&bytes, &open, &request).unwrap_or_else(|e| panic!("{name}: {e}"));
                if !report.rejected.is_empty() {
                    for r in &report.rejected {
                        let kind = r.split('：').next().unwrap_or(r);
                        let kind = kind.split('」').next_back().unwrap_or(kind);
                        *reasons.entry(kind.to_string()).or_default() += 1;
                    }
                    continue;
                }
                let output = report.bytes.expect("已通过的改动应交回新文件");
                let now = Book::open(&output, &open).unwrap().tables();
                let moved = now.iter().find(|x| x.name == t.name).unwrap();
                assert_eq!(
                    (moved.area.first_row, moved.area.last_row),
                    (t.area.first_row, last),
                    "{name} {}",
                    t.name
                );
                written += 1;
            }
        }
    }
    println!("{files} 份里有 {tables} 个表格对象，增删行核对并读回 {written} 批");
    for (reason, n) in &reasons {
        println!("  拒绝 {n} 次：{reason}");
    }
    assert!(written > 0, "没有验收到任何有表格对象的样本");
}

/// `excel_chart` 在真实副本上：每份经概况（`excel_outline`）列出图表（不能崩），有图的再改第一张图的标题、在图点到的表第 1 行后
/// 插一行（图跟着移），每份再试着新建一张柱形图。只在内存中改，独立核对在各自的函数里跑；拒绝的按原因列出。
#[test]
#[ignore]
fn real_charts() {
    use engine_excel::Error;
    use engine_excel::chart::{ChartRequest, chart};
    use engine_excel::edit::{AddRows, Edit, edit};
    let root = PathBuf::from(std::env::var("ENGINE_EXCEL_REAL").expect("ENGINE_EXCEL_REAL=<目录>"));
    let (mut files, mut with_charts, mut listed) = (0, 0, 0);
    let mut done = BTreeMap::<&str, usize>::new();
    let mut refused = BTreeMap::<&str, usize>::new();
    let mut slowest = (0u128, String::new());
    for path in real_files(&root) {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let bytes = std::fs::read(&path).unwrap();
        let open = Open::new(&name);
        match engine_excel::sniff(&bytes, &name) {
            Ok(Format::Xlsx | Format::Xlsm) => {}
            Ok(_) | Err(Error::Locked) => continue,
            Err(e) => panic!("{name}: {e}"),
        }
        let start = Instant::now();
        let book = match Book::open(&bytes, &open) {
            Ok(b) => b,
            Err(e) => panic!("{name}: {e}"),
        };
        let outline = book.outline().unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(!outline.charts_broken, "{name}: 图表读不出");
        let charts = outline.charts;
        files += 1;
        let ms = start.elapsed().as_millis();
        if ms > slowest.0 {
            slowest = (ms, format!("{name} 概况"));
        }
        let mut tries: Vec<(&str, Result<engine_excel::edit::EditResult, Error>)> = vec![];
        if let Some(c) = charts.first() {
            with_charts += 1;
            listed += charts.len();
            let req: ChartRequest = serde_json::from_value(serde_json::json!({
                "edit": [{ "sheet": c.sheet, "chart": c.chart, "title": "改过的标题" }]
            }))
            .unwrap();
            tries.push(("改标题", chart(&bytes, &open, &req)));
            let data = c.series.iter().find_map(|s| s.values.clone());
            if let Some(sheet) = data
                .as_deref()
                .and_then(|v| v.rsplit_once('!'))
                .map(|(s, _)| s.trim_matches('\'').replace("''", "'"))
            {
                let req = Edit {
                    add_rows: vec![AddRows {
                        sheet,
                        after: 1,
                        rows: vec![vec!["插".into()]],
                    }],
                    ..Edit::default()
                };
                tries.push(("插行", edit(&bytes, &open, &req)));
            }
        }
        if let Some(ws) = book.sheets.iter().find(|s| s.kind == SheetKind::Worksheet) {
            let req: ChartRequest = serde_json::from_value(serde_json::json!({
                "add": [{ "sheet": ws.name, "type": "column", "data": "A1:B6" }]
            }))
            .unwrap();
            tries.push(("新建", chart(&bytes, &open, &req)));
        }
        for (what, result) in tries {
            let result = result.unwrap_or_else(|e| panic!("{name} {what}: {e}"));
            if result.bytes.is_some() {
                *done.entry(what).or_default() += 1;
            } else {
                println!("{name} {what}：{}", result.rejected.join("；"));
                *refused.entry(what).or_default() += 1;
            }
        }
    }
    println!(
        "列出 {files} 份，{with_charts} 份有图共 {listed} 张；写出并核对：{done:?}；拒绝：{refused:?}；最慢 {} ms（{}）",
        slowest.0, slowest.1
    );
    assert!(files > 0, "没有样本");
}
