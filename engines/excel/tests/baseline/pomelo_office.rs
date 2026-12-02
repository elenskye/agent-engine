//! More kinds of files for 柚子 (v0.4.5), turned into what files.rs stores:
//! - Word (.docx / .doc): macOS `textutil` → plain text.
//! - PowerPoint (.pptx): each slide's text (the zip's `ppt/slides/slideN.xml`, `<a:t>` runs, one line
//!   per paragraph), one segment per slide.
//! - Excel (.xlsx / .xlsm / .xls / .ods: calamine) and CSV (UTF-8 / UTF-16): sheets of rows, the first
//!   row the header. Up to `BIG_ROWS` data rows the whole table is sent; a bigger one stores only its
//!   header and first `PREVIEW_ROWS` rows, and the question gets `pomelo_table` to look up the rest
//!   (read again from the stored copy each time).
//! - Web pages: the article's text as Markdown (dom_smoothie, a Readability port); the copy is that
//!   text, with the address kept.
//! - Images (PNG / JPEG / GIF / WebP / HEIC): no text; sent to cloud models only (local ones are told
//!   they can't see it). Shrunk to `MAX_SIDE` px on the long side first (macOS `sips`); HEIC → JPEG.
//! - Images inside documents (v0.8): a Word / PowerPoint file's own images (from its zip, placed by the text near
//!   them or their slide; vector ones can't be sent); a PDF is looked at page by page, drawn whole (`image_pages` says
//!   which hold images). Listed by `images_text`, sent by `look_at`; skills/files.rs and knowledge.rs offer them.
#![allow(clippy::all, dead_code, unused)]
// 旧代码原样复制（只在测试里当对照，不进库），见 tests/baseline.rs 开头。
use std::io::Read;
use std::path::Path;

pub const BIG_ROWS: usize = 200;
pub const PREVIEW_ROWS: usize = 50;
/// Rows one 查表 call returns at most.
pub const MAX_QUERY_ROWS: usize = 200;
pub const TABLE_TOOL: &str = "pomelo_table";
const SEGMENT_CHARS: usize = 6000;
const MAX_CELL: usize = 200;

// ---------- tables ----------

#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    pub name: String,
    /// The header first; trailing empty rows and columns dropped.
    pub rows: Vec<Vec<String>>,
}

impl Sheet {
    pub fn data_rows(&self) -> usize {
        self.rows.len().saturating_sub(1)
    }
}

pub fn is_table(ext: &str) -> bool {
    matches!(ext, "xlsx" | "xlsm" | "xls" | "ods" | "csv")
}

/// Every non-empty sheet of a spreadsheet or CSV file.
pub fn read_table(path: &Path, ext: &str) -> Result<Vec<Sheet>, String> {
    let sheets = if ext == "csv" {
        let data = std::fs::read(path).map_err(|e| format!("无法读取文件：{e}"))?;
        let text = super::files::decode(&data).map_err(|_| "认不出 CSV 的文字编码，请另存为 UTF-8 的 CSV 再添加".to_string())?;
        let name = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "表".into());
        vec![Sheet { name, rows: parse_csv(&text) }]
    } else {
        use calamine::{open_workbook_auto, Reader};
        let mut wb = open_workbook_auto(path).map_err(|_| "读不了这个表格文件，可能已损坏或加了密码".to_string())?;
        let mut out = vec![];
        for name in wb.sheet_names() {
            let Ok(range) = wb.worksheet_range(&name) else { continue };
            let rows = range.rows().map(|r| r.iter().map(|c| cell(&c.to_string())).collect()).collect();
            out.push(Sheet { name, rows });
        }
        out
    };
    let sheets: Vec<Sheet> = sheets.into_iter().map(trimmed).filter(|s| !s.rows.is_empty()).collect();
    if sheets.is_empty() {
        return Err("表格是空的，没有可以读取的内容".into());
    }
    Ok(sheets)
}

fn cell(s: &str) -> String {
    let flat: String = s.split_whitespace().collect::<Vec<_>>().join(" ").replace('|', "/");
    if flat.chars().count() > MAX_CELL {
        format!("{}…", flat.chars().take(MAX_CELL).collect::<String>())
    } else {
        flat
    }
}

/// Without trailing empty rows / columns (and fully empty rows anywhere).
fn trimmed(mut s: Sheet) -> Sheet {
    s.rows.retain(|r| r.iter().any(|c| !c.is_empty()));
    let width = s.rows.iter().map(|r| r.iter().rposition(|c| !c.is_empty()).map_or(0, |i| i + 1)).max().unwrap_or(0);
    for r in &mut s.rows {
        r.resize(width, String::new());
    }
    s
}

/// RFC 4180-ish: commas (or tabs when a line has no comma but tabs), quotes with "" inside, CRLF.
pub fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let first = text.lines().next().unwrap_or("");
    let sep = if !first.contains(',') && first.contains('\t') { '\t' } else { ',' };
    let (mut rows, mut row, mut field, mut quoted) = (vec![], vec![], String::new(), false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            '"' if quoted => quoted = false,
            '"' if field.is_empty() => quoted = true,
            c if c == sep && !quoted => row.push(cell(&std::mem::take(&mut field))),
            '\n' if !quoted => {
                row.push(cell(&std::mem::take(&mut field)));
                rows.push(std::mem::take(&mut row));
            }
            '\r' if !quoted => {}
            c => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(cell(&field));
        rows.push(row);
    }
    rows
}

fn line(cells: &[String]) -> String {
    format!("| {} |", cells.join(" | "))
}

fn header(s: &Sheet) -> String {
    let h = &s.rows[0];
    format!("{}\n|{}", line(h), " --- |".repeat(h.len().max(1)))
}

/// Data row `i` (1-based) with its number in front.
fn numbered(s: &Sheet, i: usize) -> String {
    format!("{i}. {}", line(&s.rows[i]))
}


/// pomelo_table: rows of one sheet by number range, by a word, or by a column's value.
pub fn table_query(sheets: &[Sheet], args: &serde_json::Value) -> Result<String, String> {
    let text = |k: &str| args[k].as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    let num = |k: &str| args[k].as_u64().or_else(|| args[k].as_str().and_then(|s| s.trim().parse().ok())).map(|n| n as usize);
    let s = match text("sheet") {
        Some(name) => sheets.iter().find(|s| s.name == name).or_else(|| sheets.iter().find(|s| s.name.contains(&name))).ok_or_else(|| format!("没有叫「{name}」的表（有：{}）", sheets.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join("、")))?,
        None => &sheets[0],
    };
    let n = s.data_rows();
    let picked: Vec<usize> = match text("view").as_deref().unwrap_or("rows") {
        "find" => {
            let w = text("keyword").ok_or("find 要填 keyword")?.to_lowercase();
            (1..=n).filter(|&i| s.rows[i].iter().any(|c| c.to_lowercase().contains(&w))).collect()
        }
        "column" => {
            let col = text("column").ok_or("column 要填列名")?;
            let j = s.rows[0].iter().position(|h| *h == col).or_else(|| s.rows[0].iter().position(|h| h.contains(&col))).ok_or_else(|| format!("没有「{col}」这一列（有：{}）", s.rows[0].join("、")))?;
            let v = text("value").ok_or("column 要填 value")?.to_lowercase();
            (1..=n).filter(|&i| s.rows[i][j].to_lowercase() == v || s.rows[i][j].to_lowercase().contains(&v)).collect()
        }
        "rows" => {
            let from = num("from").unwrap_or(1).max(1);
            let to = num("to").unwrap_or(from + MAX_QUERY_ROWS - 1).min(n);
            if from > n {
                return Err(format!("表「{}」只有 {n} 行", s.name));
            }
            (from..=to).collect()
        }
        _ => return Err("view 只能是 rows / find / column".into()),
    };
    let shown: Vec<String> = picked.iter().take(MAX_QUERY_ROWS).map(|&i| numbered(s, i)).collect();
    let more = if picked.len() > shown.len() { format!("\n……还有 {} 行没列出（可以缩小范围再查）", picked.len() - shown.len()) } else { String::new() };
    Ok(format!("表「{}」（共 {n} 行）里找到 {} 行（行号在前）：\n{}\n{}{more}", s.name, picked.len(), header(s), shown.join("\n")))
}

