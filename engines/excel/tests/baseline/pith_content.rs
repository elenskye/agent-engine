//! Pith `src-tauri/src/research/content.rs` 的表格和 CSV 部分（`decode`、`csv_rows`、`table_text`、`sheet_text`）。
#![allow(clippy::all, dead_code, unused)]
// 旧代码原样复制（只在测试里当对照，不进库），见 tests/baseline.rs 开头。
use calamine::Reader;
use std::io::Cursor;

/// 把字节解码成文字：BOM → 服务器 / 网页自己声明的编码 → UTF-8 → GB18030（中文网站最常见的非 UTF-8 编码）
pub fn decode(bytes: &[u8], content_type: Option<&str>) -> String {
    if let Some((enc, bom)) = encoding_rs::Encoding::for_bom(bytes) {
        return enc.decode_without_bom_handling(&bytes[bom..]).0.into_owned();
    }
    let label_in = |s: &str| -> Option<&'static encoding_rs::Encoding> {
        let lower = s.to_ascii_lowercase();
        let at = lower.find("charset")?;
        let rest = lower[at + 7..].trim_start().strip_prefix('=')?.trim_start().trim_start_matches(['"', '\'']);
        let label: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).collect();
        encoding_rs::Encoding::for_label(label.as_bytes())
    };
    let declared = content_type.and_then(label_in).or_else(|| label_in(&String::from_utf8_lossy(&bytes[..bytes.len().min(4096)])));
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    let enc = declared.filter(|e| *e != encoding_rs::UTF_8).unwrap_or(encoding_rs::GB18030);
    enc.decode_without_bom_handling(bytes).0.into_owned()
}

// ---------- CSV ----------

/// 解析 CSV（带引号的单元格里可以有分隔符、换行、两个引号表示一个引号）。分隔符按前几行猜：逗号、制表符或分号。
pub fn csv_rows(text: &str) -> Vec<Vec<String>> {
    // 看前几行（第一行可能是表题，里面没有分隔符）
    let head: String = text.lines().take(6).collect::<Vec<_>>().join("\n");
    let count = |d: char| head.matches(d).count();
    let delimiter = [',', '\t', ';'].into_iter().max_by_key(|d| count(*d)).filter(|d| count(*d) > 0).unwrap_or(',');
    let mut rows = Vec::new();
    let (mut row, mut cell, mut quoted) = (Vec::new(), String::new(), false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    cell.push('"');
                    chars.next();
                }
                '"' => quoted = false,
                _ => cell.push(c),
            }
        } else if c == '"' && cell.trim().is_empty() {
            cell.clear();
            quoted = true;
        } else if c == delimiter {
            row.push(std::mem::take(&mut cell));
        } else if c == '\n' {
            row.push(std::mem::take(&mut cell));
            rows.push(std::mem::take(&mut row));
        } else if c != '\r' {
            cell.push(c);
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}

fn table_text(rows: &[Vec<String>]) -> String {
    let mut out = String::new();
    for row in rows {
        let cells: Vec<String> = row.iter().map(|c| c.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
        let end = cells.iter().rposition(|c| !c.is_empty()).map(|i| i + 1).unwrap_or(0);
        if end > 0 {
            out.push_str(&cells[..end].join("\t"));
            out.push('\n');
        }
    }
    out
}

// ---------- 表格文件 ----------

fn sheet_text(bytes: &[u8]) -> Result<String, String> {
    let mut book = calamine::open_workbook_auto_from_rs(Cursor::new(bytes)).map_err(|e| format!("表格文件读不了：{e}"))?;
    let mut out = String::new();
    for name in book.sheet_names().to_vec() {
        let Ok(range) = book.worksheet_range(&name) else { continue };
        let rows: Vec<Vec<String>> = range.rows().map(|r| r.iter().map(|c| if matches!(c, calamine::Data::Empty) { String::new() } else { c.to_string() }).collect()).collect();
        let body = table_text(&rows);
        if body.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&name);
        out.push('\n');
        out.push_str(&body);
    }
    if out.trim().is_empty() { Err("表格里没有内容".into()) } else { Ok(out) }
}


// ---------- 垫片：给对照工具开的口子（原文件里 table_text、sheet_text 是私有的） ----------

pub fn table_text_for_baseline(rows: &[Vec<String>]) -> String {
    table_text(rows)
}

pub fn sheet_text_for_baseline(bytes: &[u8]) -> Result<String, String> {
    sheet_text(bytes)
}
