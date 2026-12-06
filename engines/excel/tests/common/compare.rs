//! 和旧代码逐格比：旧输出的几种写法怎么拆成格子、差别归哪一类有意的不同（DIFF.md）。
#![allow(dead_code)]

use super::section;

/// Pomelo `read_table` 的输出：`### 表名（n 行数据）` 下面每行一个 JSON 数组。
pub fn pomelo_tables(body: &str) -> Vec<(String, Vec<Vec<String>>)> {
    let mut out: Vec<(String, Vec<Vec<String>>)> = vec![];
    for line in body.lines() {
        if let Some(rest) = line.strip_prefix("### ") {
            let name = rest.rsplit_once('（').map_or(rest, |(n, _)| n);
            out.push((name.to_string(), vec![]));
        } else if let Some(last) = out.last_mut() {
            last.1.push(serde_json::from_str(line).unwrap());
        }
    }
    out
}

/// Pith `sheet_text` 的样子：表名一行，下面每行制表符隔开，表和表之间空一行。
pub fn tab_sheets(text: &str) -> Vec<(String, Vec<Vec<String>>)> {
    let mut out: Vec<(String, Vec<Vec<String>>)> = vec![];
    let mut fresh = true;
    for line in text.lines() {
        if line.is_empty() {
            fresh = true;
            continue;
        }
        if fresh {
            out.push((line.to_string(), vec![]));
            fresh = false;
        } else {
            out.last_mut()
                .unwrap()
                .1
                .push(line.split('\t').map(String::from).collect());
        }
    }
    out
}

/// Markdown 表格的一行：`| a | b |` → [a, b]；前面的 `N. ` 或第一格的行号另交。
pub fn markdown_cells(line: &str) -> (Option<String>, Vec<String>) {
    let (num, rest) = match line.split_once(". | ") {
        Some((n, r)) if n.chars().all(|c| c.is_ascii_digit()) => {
            (Some(n.to_string()), format!("| {r}"))
        }
        _ => (None, line.to_string()),
    };
    let inner = rest.trim().trim_start_matches('|').trim_end_matches('|');
    let cells: Vec<String> = inner.split(" | ").map(|c| c.trim().to_string()).collect();
    (num, cells)
}

pub const ODS_DATES: &str =
    ".ods 的日期、时长写成 2026-10-01、06:00（旧代码经 calamine 写 ISO 原文）";

/// 旧代码和本引擎同一格写得不一样时，归到哪一类有意的差别（DIFF.md 里一类一行）；归不了交 `None`。
pub fn why(theirs: &str, ours: &str) -> Option<&'static str> {
    use engine_excel::{date_text, number_text};
    let num = |s: &str| s.trim().parse::<f64>().ok();
    if ours.ends_with("（待 Excel 重算）") {
        return Some("没存结果的公式写「待 Excel 重算」");
    }
    if let Some(x) = num(theirs) {
        for offset in [0.0, engine_excel::OFFSET_1904] {
            for time_only in [false, true] {
                if date_text(x + offset, time_only).as_deref() == Some(ours) {
                    return Some("日期写成日期（旧代码经 calamine 写序号）");
                }
            }
        }
        if let Some(p) = ours.strip_suffix('%')
            && let Ok(p) = p.parse::<f64>()
            && (p - x * 100.0).abs() < 1e-6
        {
            return Some("百分比写成 12.5%（旧代码写 0.125）");
        }
        if num(ours).is_some_and(|y| y == x || number_text(x) == ours) {
            return Some("数字收掉浮点误差、按值写（0.30000000000000004 → 0.3）");
        }
    }
    if matches!((theirs, ours), ("true", "TRUE") | ("false", "FALSE")) {
        return Some("布尔写 TRUE、FALSE（旧代码经 calamine 写 true、false）");
    }
    // .ods 的日期、时长：旧代码经 calamine 写 ISO 原文（2026-10-01T12:00:00、PT6H0M0S）
    if theirs.contains('T') && theirs.len() >= 10 && theirs.as_bytes()[4] == b'-' {
        let t = theirs.replacen('T', " ", 1);
        let t = t.strip_suffix(":00").unwrap_or(&t);
        let t = t.strip_suffix(" 00:00").unwrap_or(t);
        if t == ours {
            return Some(ODS_DATES);
        }
    }
    if theirs.starts_with("PT") && ours.len() == 5 && ours.as_bytes()[2] == b':' {
        return Some(ODS_DATES);
    }
    if theirs.replace("\r\n", "\n") == ours {
        return Some("格子里的换行统一成 \\n（Pith 留着 CSV 原样的 \\r\\n）");
    }
    let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat(theirs) == flat(ours) {
        return Some("grid 留格子里原样的换行和空白（旧代码压成一行）");
    }
    if flat(theirs) == flat(ours).replace('|', "/") {
        return Some("grid 留原样的 |（旧代码换成 /）");
    }
    if let Some(cut) = theirs.strip_suffix('…')
        && flat(ours).replace('|', "/").starts_with(cut)
    {
        return Some("grid 不截断长格子（旧代码截到 200 字）");
    }
    None
}

/// 两张表逐格比：不一样的按 [`why`] 归类计数，归不了的记进 `odd`。
pub fn compare_cells(
    at: &str,
    theirs: &[Vec<String>],
    ours: &[Vec<String>],
    kinds: &mut std::collections::BTreeMap<&'static str, usize>,
    odd: &mut Vec<String>,
) {
    if theirs.len() != ours.len() {
        odd.push(format!(
            "{at}：旧代码 {} 行，本引擎 {} 行",
            theirs.len(),
            ours.len()
        ));
    }
    // 旧代码从 calamine 的范围起（左边可能有几列全是空的），本引擎从第一列有字的起
    let lead = |rows: &[Vec<String>]| {
        rows.iter()
            .map(|r| r.iter().take_while(|c| c.is_empty()).count())
            .min()
            .unwrap_or(0)
    };
    let shift = if lead(ours) == 0 { lead(theirs) } else { 0 };
    if shift > 0 {
        *kinds
            .entry("grid、text 从第一列有字的列起（旧代码从 calamine 的范围起，左边多几列空的）")
            .or_default() += 1;
    }
    let theirs: Vec<Vec<String>> = theirs
        .iter()
        .map(|r| r[shift.min(r.len())..].to_vec())
        .collect();
    for (i, (t, o)) in theirs.iter().zip(ours).enumerate() {
        let n = t.len().max(o.len());
        for j in 0..n {
            let a = t.get(j).map_or("", String::as_str);
            let b = o.get(j).map_or("", String::as_str);
            if a == b {
                continue;
            }
            match why(a, b) {
                Some(k) => *kinds.entry(k).or_default() += 1,
                None => odd.push(format!(
                    "{at} 第 {} 行第 {} 格：旧 {a:?}，新 {b:?}",
                    i + 1,
                    j + 1
                )),
            }
        }
    }
}

pub const CSV_ENCODING: &str =
    "CSV 的编码：Pith 把 Big5、没有 BOM 的 UTF-16 当成 GB18030 或 UTF-8 解（乱码）";
pub const CSV_CR: &str = "只用 \\r 换行的 CSV：Pith 不认（整份成了一行）";
pub const CSV_POMELO_SEP: &str = "分隔符：Pomelo 只看第一行、只认逗号和制表符（分号分隔的、第一行是表题或第一格带逗号的制表符 CSV 分错）";

/// 和旧代码逐格比（`saved` 是这份文件的旧输出）：Pomelo `read_table` ↔ `grid`，`table_query` ↔ `table` 视图，
/// Pith `sheet_text` ↔ `text`，CSV 另比 Pith `csv_rows`、`table_text`。整份解错、分错的 CSV 按文件归类。
/// 交回比了几节。
pub fn compare_with_old(
    path: &str,
    book: &engine_excel::Book,
    saved: &str,
    kinds: &mut std::collections::BTreeMap<&'static str, usize>,
    odd: &mut Vec<String>,
) -> usize {
    use engine_excel::{Read, View};
    use std::collections::BTreeMap;
    let mut seen = 0;
    // CSV：整份解错、分错的先按文件归类，不再逐格比
    let (mut pith_ok, mut pomelo_ok) = (true, true);
    if let Some(info) = &book.csv {
        let enc = &info.encoding;
        let pith_decodes = enc.bom
            || enc.name == "UTF-8"
            || (enc.name == "GBK" && enc.by == engine_excel::DetectedBy::Guess);
        if !pith_decodes {
            *kinds.entry(CSV_ENCODING).or_default() += 1;
            pith_ok = false;
        }
        if info.newline == Some(engine_excel::Newline::Cr) {
            *kinds.entry(CSV_CR).or_default() += 1;
            pith_ok = false;
        }
        // Pomelo 只看第一行：有逗号就是逗号，不然有制表符就是制表符，都没有是逗号
        let first = book
            .read(&Read {
                limit: Some(1),
                ..Read::default()
            })
            .unwrap();
        let first_line = match first.rows.first() {
            Some(r) if r.row == 1 => r
                .cells
                .iter()
                .map(|c| c.display())
                .collect::<Vec<_>>()
                .join(&info.delimiter.to_string()),
            _ => String::new(),
        };
        let pomelo_sep = if first_line.contains(',') {
            ','
        } else if first_line.contains('\t') {
            '\t'
        } else {
            ','
        };
        if pomelo_sep != info.delimiter {
            *kinds.entry(CSV_POMELO_SEP).or_default() += 1;
            pomelo_ok = false;
        }
        if pith_ok {
            if let Some(body) = section(saved, "pith content.rs · decode + csv_rows") {
                let theirs: Vec<Vec<String>> = body
                    .lines()
                    .map(|l| serde_json::from_str::<Vec<String>>(l).unwrap())
                    .filter(|r| r.iter().any(|c| !c.trim().is_empty()))
                    .collect();
                let ours: Vec<Vec<String>> = book
                    .grid_at(0)
                    .unwrap()
                    .rows
                    .into_iter()
                    .map(|r| r.cells)
                    .collect();
                compare_cells(&format!("{path} csv_rows"), &theirs, &ours, kinds, odd);
            }
            if let Some(body) = section(saved, "pith content.rs · table_text") {
                let split = |t: &str| -> Vec<Vec<String>> {
                    t.lines()
                        .map(|l| l.split('\t').map(String::from).collect())
                        .collect()
                };
                compare_cells(
                    &format!("{path} table_text"),
                    &split(body),
                    &split(&book.text().unwrap()),
                    kinds,
                    odd,
                );
            }
            seen += 1;
        }
    }
    // Pomelo read_table ↔ grid（Pomelo 不留没内容的表）
    if let Some(body) = section(saved, "pomelo office.rs · read_table")
        && !body.starts_with("错误")
        && pomelo_ok
    {
        for (name, theirs) in pomelo_tables(body) {
            let g = book.grid(&name).unwrap();
            let ours: Vec<Vec<String>> = g.rows.iter().map(|r| r.cells.clone()).collect();
            compare_cells(
                &format!("{path}「{name}」read_table"),
                &theirs,
                &ours,
                kinds,
                odd,
            );
            seen += 1;
        }
    }
    // Pomelo table_query rows ↔ table 视图：Pomelo 的第一行有内容的当表头、数据行从 1 数；本引擎用物理行号、
    // 猜的表头。按「第几行有内容的」对上再比格子。
    if let Some(body) = section(saved, "pomelo office.rs · table_query rows")
        && !body.starts_with("错误")
        && pomelo_ok
    {
        let name = body
            .split_once('「')
            .and_then(|(_, r)| r.split_once('」'))
            .map(|(n, _)| n)
            .unwrap();
        let g = book.grid(name).unwrap();
        let ours = book
            .read(&Read {
                sheet: name.into(),
                view: View::Table,
                limit: Some(1000),
                max_chars: Some(100_000),
                ..Read::default()
            })
            .unwrap();
        let ours_by_row: BTreeMap<u32, Vec<String>> = ours
            .text
            .lines()
            .filter(|l| {
                l.starts_with("| ") && !l.starts_with("| 行 |") && !l.starts_with("| --- |")
            })
            .map(|l| {
                let (_, cells) = markdown_cells(l);
                let row: u32 = cells[0].trim_end_matches("（隐藏的行）").parse().unwrap();
                (row, cells[1..].to_vec())
            })
            .collect();
        let (mut theirs, mut mine) = (vec![], vec![]);
        for l in body.lines().filter(|l| {
            l.split_once(". |")
                .is_some_and(|(n, _)| n.chars().all(|c| c.is_ascii_digit()))
        }) {
            let (n, cells) = markdown_cells(l);
            let k: usize = n.unwrap().parse().unwrap();
            let row = g.rows[k].row;
            if Some(row) == ours.header_row {
                continue; // 本引擎当表头的那行不在 table 视图里
            }
            theirs.push(cells);
            mine.push(ours_by_row.get(&row).cloned().unwrap_or_default());
        }
        compare_cells(
            &format!("{path}「{name}」table_query"),
            &theirs,
            &mine,
            kinds,
            odd,
        );
        seen += 1;
    }
    // Pith sheet_text ↔ text
    if let Some(body) = section(saved, "pith content.rs · sheet_text")
        && !body.starts_with("错误")
    {
        let theirs = tab_sheets(body);
        let ours = tab_sheets(&book.text().unwrap());
        let names =
            |x: &[(String, Vec<Vec<String>>)]| x.iter().map(|s| s.0.clone()).collect::<Vec<_>>();
        if names(&theirs) != names(&ours) {
            odd.push(format!(
                "{path} sheet_text：表不一样，旧 {:?}，新 {:?}",
                names(&theirs),
                names(&ours)
            ));
        }
        for ((name, t), (_, o)) in theirs.iter().zip(&ours) {
            compare_cells(&format!("{path}「{name}」sheet_text"), t, o, kinds, odd);
        }
        seen += 1;
    }

    seen
}
