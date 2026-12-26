//! 真实副本的批量核对（手动跑，文件只在本机 `local/`，不进 Git）：
//!
//! ```sh
//! ENGINE_EXCEL_REAL=$PWD/local/excel cargo test --release -p engine-excel --features samples --test real -- --ignored --nocapture --test-threads=1
//! ```
//!
//! 每份：认格式、读进来、`outline`、每张表和 calamine 逐格对；流式读（开头、中间、最后几行）和整张读一样；
//! `grid`、`text` 和 Pomelo `read_table`、`table_query`，Pith `sheet_text`、`csv_rows` 的旧输出逐格比（差别按
//! DIFF.md 归类）。查和找：每张表抽几格，用它显示的文字回头找（只在这一格里找要落在这一格；整份找要
//! 找得到它；换成全角也找得到），再用 `where` 查回这一行（`contains` 和 `=`）；整份找一个没有的词，记最慢的一份。
//! 改文件（`real_edits` … `real_writes`）：每份能改的文件做一批代表性的改动，要么核对通过交文件、要么
//! 进 `rejected`；panic、`VerifyFailed` 算 Bug。`real_writes` 认 `ENGINE_EXCEL_ONLY`（路径里的字）、`ENGINE_EXCEL_CASE`
//! （改法名里的字）只跑一部分、不写报告。报告写进 `local/excel/real-report.txt`。.numbers 要借本机 Numbers
//! 导出，加 `ENGINE_EXCEL_NUMBERS=1` 才读。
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

/// 改文件的工具在真实副本上（只在内存里改）：每份能改的文件挑一张有数据的工作表，跑一批有代表性的改动
/// （同批增删行列、备注超链接、查找替换、填充、排序、条件格式和数据验证、筛选、合并、加删藏表和名称、复制带对象的表、
/// 建图和改图删图、建改删表格对象和透视表、插换删图片）。每次要么核对通过交出文件（读得回来），要么有明确的
/// `rejected`；panic、`VerifyFailed` 都算 Bug。结果按工具、改法、拒绝原因归类，写进 `local/excel/real-report.txt`
/// 「改文件」那一段（读的那段由 `real_copies` 写，两个都要写时加 `--test-threads=1`）。
#[test]
#[ignore]
fn real_writes() {
    use engine_excel::Error;
    use engine_excel::addr::{cell_name, col_name};
    use serde_json::{Value as J, json};
    let root = PathBuf::from(std::env::var("ENGINE_EXCEL_REAL").expect("ENGINE_EXCEL_REAL=<目录>"));
    // 只跑路径里带这段字的文件、改法里带这段字的（查 Bug 用；这时不写报告）
    let only = std::env::var("ENGINE_EXCEL_ONLY").ok();
    let case = std::env::var("ENGINE_EXCEL_CASE").ok();
    let mut report = String::new();
    let (mut files, mut calls) = (0, 0);
    let mut done = BTreeMap::<String, usize>::new();
    let mut refused = BTreeMap::<String, usize>::new();
    let mut errors = BTreeMap::<String, usize>::new();
    let mut refused_calls = 0;
    let mut bugs: Vec<String> = vec![];
    let mut slowest = (0u128, String::new());
    for path in real_files(&root) {
        let rel = path
            .strip_prefix(&root)
            .unwrap_or(&path)
            .to_string_lossy()
            .to_string();
        if only.as_deref().is_some_and(|o| !rel.contains(o)) {
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let bytes = std::fs::read(&path).unwrap();
        let open = Open::new(&name);
        let csv = match engine_excel::sniff(&bytes, &name) {
            Ok(Format::Xlsx | Format::Xlsm) => false,
            Ok(Format::Csv) => true,
            Ok(_) | Err(Error::Locked) => continue,
            Err(e) => panic!("{rel}: {e}"),
        };
        let book = match Book::open(&bytes, &open) {
            Ok(b) => b,
            Err(Error::Locked) => continue,
            Err(e) => panic!("{rel}: {e}"),
        };
        let outline = book.outline().unwrap_or_else(|e| panic!("{rel}: {e}"));
        files += 1;
        report.push_str(&format!("\n## {rel}\n"));
        let cases = cases(&book, &outline, csv);
        for (tool, label, args) in cases {
            let key = format!("{tool} {label}");
            if case.as_deref().is_some_and(|c| !key.contains(c)) {
                continue;
            }
            calls += 1;
            let started = Instant::now();
            let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                call(tool, &bytes, &open, args.clone())
            }));
            let ms = started.elapsed().as_millis();
            if ms > slowest.0 {
                slowest = (ms, format!("{rel} {key}"));
            }
            let line = match run {
                Err(_) => {
                    bugs.push(format!("{rel} {key}：崩溃 {args}"));
                    "崩溃".to_string()
                }
                Ok(Err(Error::VerifyFailed)) => {
                    bugs.push(format!("{rel} {key}：核对没过 {args}"));
                    "核对没过".to_string()
                }
                Ok(Err(e)) => {
                    *errors.entry(format!("{key}：{}", e.kind())).or_default() += 1;
                    format!("错误 {}：{e}", e.kind())
                }
                Ok(Ok(r)) => match r.bytes {
                    Some(out) => match Book::open(&out, &open) {
                        Ok(_) => {
                            *done.entry(key.clone()).or_default() += 1;
                            format!("交文件（{} → {} 字节）", bytes.len(), out.len())
                        }
                        Err(e) => {
                            bugs.push(format!("{rel} {key}：交出的文件读不回 {e}"));
                            format!("交出的文件读不回：{e}")
                        }
                    },
                    None if r.rejected.is_empty() => {
                        bugs.push(format!("{rel} {key}：没文件也没拒绝"));
                        "没文件也没拒绝".to_string()
                    }
                    None => {
                        refused_calls += 1;
                        for reason in &r.rejected {
                            *refused
                                .entry(format!("{key}：{}", reason_kind(reason)))
                                .or_default() += 1;
                        }
                        format!("拒绝：{}", r.rejected.join("；"))
                    }
                },
            };
            if only.is_some() || case.is_some() {
                println!("{rel} {key}：{line}");
            }
            report.push_str(&format!("- {key}（{ms} ms）：{line}\n"));
        }
    }
    let mut summary = format!(
        "# 改文件\n\n{files} 份能改的文件，{calls} 次改动；交文件 {}，拒绝 {refused_calls}（原因 {} 条），别的错误 {}，Bug（崩溃、核对没过、没文件也没拒绝、交出的读不回）{}；\
         最慢 {} ms（{}）\n\n交文件：\n",
        done.values().sum::<usize>(),
        refused.values().sum::<usize>(),
        errors.values().sum::<usize>(),
        bugs.len(),
        slowest.0,
        slowest.1
    );
    for (k, n) in &done {
        summary.push_str(&format!("- {k}：{n}\n"));
    }
    summary.push_str("\n拒绝（按原因）：\n");
    for (k, n) in &refused {
        summary.push_str(&format!("- {k}：{n}\n"));
    }
    summary.push_str("\n别的错误：\n");
    for (k, n) in &errors {
        summary.push_str(&format!("- {k}：{n}\n"));
    }
    summary.push_str("\nBug：\n");
    for b in &bugs {
        summary.push_str(&format!("- {b}\n"));
    }
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/excel/real-report.txt");
    let old = std::fs::read_to_string(&out).unwrap_or_default();
    let head = old.split("\n# 改文件\n").next().unwrap_or("").trim_end();
    if only.is_none() && case.is_none() {
        std::fs::write(&out, format!("{head}\n\n{summary}{report}")).unwrap();
    }
    println!("{summary}");
    assert!(bugs.is_empty(), "{bugs:#?}");
    assert!(done.values().sum::<usize>() > 0, "没有交出任何文件");

    /// 一份文件要跑的改动：（工具、改法、请求的 JSON）。
    fn cases(
        book: &Book,
        outline: &engine_excel::Outline,
        csv: bool,
    ) -> Vec<(&'static str, String, J)> {
        let mut out: Vec<(&'static str, String, J)> = vec![];
        let sheets = &outline.sheets;
        let ws: Vec<_> = sheets
            .iter()
            .filter(|s| s.kind == SheetKind::Worksheet)
            .collect();
        let Some(s) = ws
            .iter()
            .find(|s| {
                s.visibility == Visibility::Visible
                    && !s.protected
                    && s.rows >= 3
                    && s.last_col >= 2
            })
            .or(ws.first())
        else {
            return out;
        };
        let name = s.name.clone();
        let q = format!("'{}'", name.replace('\'', "''"));
        let h = s.header_row.unwrap_or(1).max(1);
        let last = s.last_row.max(h + 1);
        let lc = s.last_col.max(2);
        let lcn = col_name(lc);
        let head = |c: u32| {
            s.header
                .iter()
                .find(|(col, t)| *col == c && !t.trim().is_empty())
                .map(|(_, t)| t.clone())
        };
        // excel_edit：同批两个方向、查找替换、填充、排序
        let mut both = json!({
            "changes": [{ "sheet": name, "cell": cell_name(2, h + 1), "value": "7" }],
            "add_rows": [{ "sheet": name, "after": h + 1, "rows": [["新行", "1"]] }],
            "add_cols": [{ "sheet": name, "after": "A", "cols": [["新列"]] }],
        });
        if last >= h + 3 {
            both["delete_rows"] = json!([{ "sheet": name, "rows": [last] }]);
        }
        if lc >= 3 {
            both["delete_cols"] = json!([{ "sheet": name, "cols": [lcn] }]);
        }
        out.push(("edit", "两个方向".into(), both));
        let first = book
            .sheet(&name)
            .ok()
            .and_then(|sh| sh.cell(h + 1, 1).map(|c| c.display()))
            .filter(|t| !t.trim().is_empty() && t.chars().count() < 40);
        if let Some(t) = first {
            out.push((
                "edit",
                "查找替换".into(),
                json!({ "replace": [{ "sheet": name, "find": t, "with": "替换后" }] }),
            ));
        }
        let fill_end = last.min(h + 4);
        if fill_end > h + 1 {
            out.push((
                "edit",
                "填充".into(),
                json!({ "fill": [{ "sheet": name, "range": format!("B{}:B{fill_end}", h + 1) }] }),
            ));
        }
        if last >= h + 2 {
            out.push((
                "edit",
                "排序".into(),
                json!({ "sort": [{ "sheet": name, "range": format!("A{h}:{lcn}{}", last.min(h + 2000)),
                    "by": [{ "column": "A", "descending": true }] }] }),
            ));
        }
        if csv {
            return out;
        }
        out.push((
            "edit",
            "备注超链接".into(),
            json!({
                "notes": [{ "sheet": name, "cell": cell_name(lc + 1, h), "text": "核对" }],
                "links": [{ "sheet": name, "cell": cell_name(lc + 2, h), "url": "https://example.invalid/a", "text": "链接" }],
            }),
        ));
        // excel_format：条件格式、数据验证、筛选、合并和格子
        let mut rules = vec![
            json!({ "sheet": name, "range": format!("B{}:B{last}", h + 1), "type": "cell", "operator": ">", "value": "0", "fill": "#FFC7CE" }),
            json!({ "sheet": name, "range": format!("{lcn}{}:{lcn}{last}", h + 1), "type": "data_bar", "color": "#638EC6" }),
        ];
        if s.counts.as_ref().is_some_and(|c| c.conditional > 0) {
            rules.push(json!({ "sheet": name, "rule": 1, "delete": true }));
        }
        let free = col_name(lc + 1);
        out.push((
            "format",
            "条件格式和数据验证".into(),
            json!({
                "conditional": rules,
                "validation": [{ "sheet": name, "range": format!("{free}{}:{free}{last}", h + 1), "type": "list", "list": ["是", "否"] }],
            }),
        ));
        out.push((
            "format",
            "筛选".into(),
            json!({ "filter": [{ "sheet": name, "range": format!("A{h}:{lcn}{last}") }] }),
        ));
        out.push((
            "format",
            "合并和格子".into(),
            json!({
                "merge": [{ "sheet": name, "range": format!("{}:{}", cell_name(lc + 2, h), cell_name(lc + 3, h)) }],
                "cells": [{ "sheet": name, "range": "B", "number_format": "0.00", "italic": true }],
                "rows": [{ "sheet": name, "rows": h.to_string(), "height": 22 }],
            }),
        ));
        // excel_sheet：加、藏、名称；删最后一张；复制带对象的表
        let mut sheet_req = json!({
            "add": [{ "name": "核对新表", "rows": [["项", "值"], ["a", "1"]] }],
            "names": [{ "name": "核对名", "refers_to": format!("={q}!$A$1") }],
        });
        if let Some(other) = sheets
            .iter()
            .find(|x| x.name != name && x.visibility == Visibility::Visible)
        {
            sheet_req["hide"] = json!([other.name]);
        }
        out.push(("sheet", "加表藏表名称".into(), sheet_req));
        if sheets.len() > 1 {
            out.push((
                "sheet",
                "删表".into(),
                json!({ "delete": [sheets.last().unwrap().name] }),
            ));
        }
        let with_objects: Vec<&str> = ws
            .iter()
            .filter(|w| {
                !w.tables.is_empty()
                    || w.counts
                        .as_ref()
                        .is_some_and(|c| c.notes > 0 || c.conditional > 0 || c.validations > 0)
                    || outline.charts.iter().any(|c| c.sheet == w.name)
                    || outline.images.iter().any(|i| i.sheet == w.name)
            })
            .map(|w| w.name.as_str())
            .take(6)
            .collect();
        for w in if with_objects.is_empty() {
            vec![name.as_str()]
        } else {
            with_objects
        } {
            out.push((
                "sheet",
                "复制".into(),
                json!({ "copy": [{ "sheet": w, "name": "核对副本" }] }),
            ));
        }
        // excel_chart：新建（带系列、图例、轴、标签）、改已有的、换类型、删
        let end = last.min(h + 12);
        let mut add = vec![json!({
            "sheet": name, "type": "column", "data": format!("A{h}:B{end}"), "title": "核对",
            "legend": "bottom", "series": [{ "index": 1, "color": "#70AD47" }],
            "data_labels": { "show": ["value"] }, "axes": { "value": { "title": "值", "number_format": "#,##0" } },
        })];
        if lc >= 3 {
            add.push(
                json!({ "sheet": name, "type": "column", "data": format!("A{h}:C{end}"),
                "series": [{ "index": 2, "type": "line", "secondary": true }] }),
            );
        }
        out.push(("chart", "新建".into(), json!({ "add": add })));
        for c in outline.charts.iter().take(5) {
            out.push((
                "chart",
                "改图".into(),
                json!({ "edit": [{ "sheet": c.sheet, "chart": c.chart, "title": "改过", "legend": "right",
                    "series": [{ "index": 1, "color": "#ED7D31", "data_labels": { "show": ["value"] } }],
                    "axes": { "value": { "title": "值" } } }] }),
            ));
        }
        if let Some(c) = outline.charts.first() {
            out.push((
                "chart",
                "换类型".into(),
                json!({ "edit": [{ "sheet": c.sheet, "chart": c.chart, "type": "line" }] }),
            ));
            out.push((
                "chart",
                "删图".into(),
                json!({ "delete": [{ "sheet": c.sheet, "chart": c.chart }] }),
            ));
        }
        // excel_table：建、改、删表格对象，建、删透视表
        let tcol = col_name(lc.min(8));
        out.push((
            "table",
            "建表格对象".into(),
            json!({ "add_tables": [{ "sheet": name, "range": format!("A{h}:{tcol}{}", last.min(h + 50)), "totals_row": true }] }),
        ));
        let tables: Vec<_> = sheets.iter().flat_map(|x| &x.tables).collect();
        for t in tables.iter().take(5) {
            out.push((
                "table",
                "改表格对象".into(),
                json!({ "edit_tables": [{ "table": t.name, "to": format!("{}_核对", t.name), "style": "TableStyleLight9" }] }),
            ));
        }
        if let Some(t) = tables.first() {
            out.push((
                "table",
                "删表格对象".into(),
                json!({ "delete_tables": [t.name] }),
            ));
        }
        if let (Some(a), Some(b)) = (head(1), head(2)) {
            out.push((
                "table",
                "建透视表".into(),
                json!({ "add_pivots": [{ "source": format!("{q}!A{h}:{lcn}{last}"), "rows": [a], "values": [{ "field": b }] }] }),
            ));
        }
        if let Some(p) = sheets.iter().flat_map(|x| &x.pivots).next() {
            out.push((
                "table",
                "删透视表".into(),
                json!({ "delete_pivots": [{ "sheet": p.sheet, "pivot": p.name }] }),
            ));
        }
        // 改透视表：每张各改一遍（改名、换算法加占比、去掉一个行字段、行列对调、加总计排序）
        for p in sheets.iter().flat_map(|x| &x.pivots).take(12) {
            let edit = |mut v: J| {
                v["pivot"] = json!(p.name);
                v["sheet"] = json!(p.sheet);
                json!({ "edit_pivots": [v] })
            };
            let values: Vec<J> = p
                .value_fields
                .iter()
                .map(|v| json!({ "field": v.field, "name": v.name }))
                .collect();
            out.push((
                "table",
                "透视表改名".into(),
                edit(json!({ "to": format!("{}_核对", p.name) })),
            ));
            if let Some(v) = p.value_fields.first() {
                out.push(("table", "透视表换算法".into(), edit(json!({ "values": [{ "field": v.field, "function": "max", "percent_of": "total" }] }))));
                out.push(("table", "透视表加值字段".into(), edit(json!({ "values": values.iter().cloned().chain([json!({ "field": v.field, "function": "count", "name": "核对笔数" })]).collect::<Vec<_>>() }))));
            }
            out.push((
                "table",
                "透视表去行字段".into(),
                edit(json!({ "rows": p.rows.iter().skip(1).collect::<Vec<_>>() })),
            ));
            out.push((
                "table",
                "透视表行列对调".into(),
                edit(json!({ "rows": p.columns, "columns": p.rows })),
            ));
            out.push(("table", "透视表总计排序".into(), edit(json!({ "grand_totals": "none", "sort": p.rows.iter().take(1).map(|r| json!({ "field": r, "descending": true })).collect::<Vec<_>>() }))));
            out.push((
                "table",
                "透视表筛选去掉".into(),
                edit(json!({ "filters": [] })),
            ));
        }
        // 有透视表数据源的表加删行（透视表跟着挪）
        if let Some(src) = sheets.iter().find(|x| !x.pivot_sources.is_empty()) {
            let r = src.header_row.unwrap_or(1) + 1;
            out.push((
                "edit",
                "透视数据源加删行".into(),
                json!({ "add_rows": [{ "sheet": src.name, "after": r, "rows": [["新行"]] }],
                    "delete_rows": [{ "sheet": src.name, "rows": [src.last_row.max(r + 1)] }] }),
            ));
        }
        // excel_image：插、换、删
        out.push((
            "image",
            "插图".into(),
            json!({ "add": [{ "sheet": name, "path": "logo.png", "at": cell_name(lc + 2, h), "alt": "核对" }] }),
        ));
        if let Some(i) = outline.images.iter().find(|i| !i.linked) {
            out.push((
                "image",
                "换图".into(),
                json!({ "replace": [{ "sheet": i.sheet, "image": i.image, "path": "square.png", "fit": "ratio" }] }),
            ));
            out.push((
                "image",
                "删图片".into(),
                json!({ "delete": [{ "sheet": i.sheet, "image": i.image }] }),
            ));
        }
        out
    }

    fn call(
        tool: &str,
        bytes: &[u8],
        open: &Open<'_>,
        args: J,
    ) -> engine_excel::Result<engine_excel::edit::EditResult> {
        use engine_excel::{chart, edit, format, image, sheets, table};
        match tool {
            "edit" => edit::edit(bytes, open, &serde_json::from_value(args).unwrap()),
            "format" => format::format(bytes, open, &serde_json::from_value(args).unwrap()),
            "sheet" => sheets::edit(bytes, open, &serde_json::from_value(args).unwrap()),
            "chart" => chart::chart(bytes, open, &serde_json::from_value(args).unwrap()),
            "table" => table::table(bytes, open, &serde_json::from_value(args).unwrap()),
            "image" => {
                let mut req: image::ImageRequest = serde_json::from_value(args).unwrap();
                for p in req.paths() {
                    let png = if p == "logo.png" {
                        engine_excel::samples::logo_png()
                    } else {
                        engine_excel::samples::square_png()
                    };
                    req.files.insert(p, Ok(png));
                }
                image::image(bytes, open, &req)
            }
            _ => unreachable!(),
        }
    }

    /// 拒绝的话归类：「…」里的名字、数字换掉。
    fn reason_kind(r: &str) -> String {
        let mut out = String::new();
        let mut inside = false;
        let mut digits = false;
        for ch in r.chars() {
            match ch {
                '「' => {
                    inside = true;
                    out.push_str("「…」");
                }
                '」' => inside = false,
                _ if inside => {}
                c if c.is_ascii_digit() => {
                    if !digits {
                        out.push('N');
                    }
                    digits = true;
                    continue;
                }
                c => out.push(c),
            }
            digits = false;
        }
        out
    }
}
