//! CSV（设计稿 §6）：编码用 engine-core 的（`decode`），分隔符和引号照 Pith `csv_rows`。
//!
//! 值都是文字，不按样子转成数字或日期（查询时 `>`、`<` 按看起来的样子比）。行号是第几条记录（从 1 起；引号里的
//! 换行不另算一行；空行照样占号）。整份解成文字留在内存里，读的时候一条一条解析，读到要的那行就停。

use crate::book::Row;
use crate::cancel::Cancel;
use crate::error::{Error, Result};
use crate::flow::{Flow, Scanned};
use crate::value::{Cell, Value};
use engine_core::encoding::{DecodeError, Encoding, Newline, decode};
use serde::Serialize;

/// CSV 的读法：编码、分隔符、原文的换行。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CsvInfo {
    pub encoding: Encoding,
    pub delimiter: char,
    pub newline: Option<Newline>,
}

impl CsvInfo {
    /// 给人看的写法：「UTF-8，逗号分隔」「GBK（猜的），制表符分隔」。
    pub fn label(&self) -> String {
        let sep = match self.delimiter {
            ',' => "逗号",
            '\t' => "制表符",
            ';' => "分号",
            _ => "其他符号",
        };
        format!("{}，{sep}分隔", self.encoding.label())
    }
}

pub(crate) struct Csv {
    text: String,
    pub(crate) info: CsvInfo,
}

impl Csv {
    /// 认编码、猜分隔符。`name` 是文件名（`.tsv` 直接用制表符）。
    pub(crate) fn open(bytes: &[u8], name: &str, encoding: Option<&str>) -> Result<Csv> {
        let d = decode(bytes, encoding).map_err(|e| match e {
            DecodeError::NotText => Error::NotSpreadsheet,
            DecodeError::BadEncodingName(n) => Error::BadEncodingName(n),
            _ => Error::UnknownEncoding,
        })?;
        let tsv = name.to_ascii_lowercase().ends_with(".tsv");
        let delimiter = if tsv { '\t' } else { delimiter(&d.text) };
        Ok(Csv {
            text: d.text,
            info: CsvInfo {
                encoding: d.encoding,
                delimiter,
                newline: d.newline,
            },
        })
    }

    /// 按已经认出的编码和分隔符再读一份（写后核对用，不重猜）。
    pub(crate) fn reopen(bytes: &[u8], info: &CsvInfo) -> Result<Csv> {
        let d = decode(bytes, Some(&info.encoding.name)).map_err(|_| Error::VerifyFailed)?;
        Ok(Csv {
            text: d.text,
            info: CsvInfo {
                encoding: d.encoding,
                delimiter: info.delimiter,
                newline: d.newline,
            },
        })
    }

    pub(crate) fn rows(&self) -> impl Iterator<Item = Vec<String>> + '_ {
        Records::new(&self.text, self.info.delimiter)
    }

    pub(crate) fn scan(
        &self,
        from: u32,
        cancel: Option<&Cancel>,
        visit: &mut dyn FnMut(Row) -> Flow,
    ) -> Result<Scanned> {
        let mut last_row = 0;
        let mut stopped = false;
        let mut err = None;
        records(&self.text, self.info.delimiter, &mut |n, fields| {
            if let Some(c) = cancel
                && let Err(e) = c.check()
            {
                err = Some(Error::from(e));
                return Flow::Stop;
            }
            let cells: Vec<Cell> = fields
                .into_iter()
                .enumerate()
                .filter(|(_, f)| !f.is_empty())
                .map(|(j, f)| Cell {
                    col: j as u32 + 1,
                    value: Value::Text(f),
                    formula: None,
                    stale: false,
                })
                .collect();
            if cells.is_empty() {
                return Flow::Go;
            }
            last_row = n;
            if n < from {
                return Flow::Go;
            }
            let flow = visit(Row {
                row: n,
                hidden: false,
                cells,
            });
            stopped |= flow == Flow::Stop;
            flow
        });
        if let Some(e) = err {
            return Err(e);
        }
        Ok(Scanned {
            frame: Some(Default::default()),
            arrays: vec![],
            complete: !stopped,
            last_row,
        })
    }
}

/// 看前 6 行，在引号外出现最多的分隔符；同样多时取后面的，全无时用逗号。
fn delimiter(text: &str) -> char {
    let separators = [',', '\t', ';'];
    let mut counts = [0; 3];
    let mut quoted = false;
    let mut at_start = true;
    let mut lines = 0;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\n' {
            lines += 1;
            if lines == 6 {
                break;
            }
        }
        if quoted {
            if c == '"' && chars.next_if_eq(&'"').is_none() {
                quoted = false;
            }
        } else if let Some(index) = separators.iter().position(|&separator| c == separator) {
            counts[index] += 1;
            at_start = true;
        } else if c == '"' && at_start {
            quoted = true;
            at_start = false;
        } else if c == '\n' || !c.is_whitespace() {
            at_start = c == '\n';
        }
    }
    separators
        .into_iter()
        .zip(counts)
        .max_by_key(|&(_, count)| count)
        .filter(|&(_, count)| count > 0)
        .map_or(',', |(separator, _)| separator)
}

/// 一条一条交出记录：(第几条, 各格的字)。引号里可以有分隔符、换行，两个引号是一个引号；格子开头（前面只有空白）的
/// 引号才算引号（照 Pith `csv_rows`）。文字已经统一成 `\n`。
fn records(text: &str, delim: char, f: &mut dyn FnMut(u32, Vec<String>) -> Flow) {
    for (n, row) in Records::new(text, delim).enumerate() {
        if f(n as u32 + 1, row) == Flow::Stop {
            return;
        }
    }
}

/// 按字符切记录。引号规则和 `edit/csv.rs` 的 `Layout::record`（按字节）是两份：改这里要同时改那边，
/// 对不上时写后核对会兜住（`verify_failed`）。
struct Records<'a> {
    chars: std::iter::Peekable<std::str::Chars<'a>>,
    delim: char,
}

impl<'a> Records<'a> {
    fn new(text: &'a str, delim: char) -> Self {
        Self {
            chars: text.chars().peekable(),
            delim,
        }
    }
}

impl Iterator for Records<'_> {
    type Item = Vec<String>;

    fn next(&mut self) -> Option<Self::Item> {
        self.chars.peek()?;
        let (mut row, mut cell, mut quoted) = (Vec::new(), String::new(), false);
        while let Some(c) = self.chars.next() {
            if quoted {
                match c {
                    '"' if self.chars.peek() == Some(&'"') => {
                        cell.push('"');
                        self.chars.next();
                    }
                    '"' => quoted = false,
                    _ => cell.push(c),
                }
            } else if c == '"' && cell.trim().is_empty() {
                cell.clear();
                quoted = true;
            } else if c == self.delim {
                row.push(std::mem::take(&mut cell));
            } else if c == '\n' {
                break;
            } else if c != '\r' {
                cell.push(c);
            }
        }
        row.push(cell);
        Some(row)
    }
}

/// 表名：文件名去掉目录和扩展名。
pub(crate) fn sheet_name(name: &str) -> String {
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
    if stem.trim().is_empty() {
        "CSV".into()
    } else {
        stem.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(text: &str) -> Vec<Vec<String>> {
        let mut out = vec![];
        records(text, delimiter(text), &mut |_, r| {
            out.push(r);
            Flow::Go
        });
        out
    }

    /// Pith `research/content.rs` 的 `csv_handles_quotes_and_delimiters`（只比格子）。
    #[test]
    fn pith_csv_rows() {
        let text = decode(
            "年份,\"说明, 带逗号\",\"带\"\"引号\"\"\"\r\n2024,\"两行\n内容\",1.25\n".as_bytes(),
            None,
        )
        .unwrap()
        .text;
        assert_eq!(
            rows(&text),
            vec![
                vec!["年份", "说明, 带逗号", "带\"引号\""],
                vec!["2024", "两行\n内容", "1.25"]
            ]
        );
        assert_eq!(
            rows("a;b;c\n1;2;3"),
            vec![vec!["a", "b", "c"], vec!["1", "2", "3"]]
        );
        assert_eq!(rows("a\tb\n1\t2\n"), vec![vec!["a", "b"], vec!["1", "2"]]);
    }

    /// Pomelo `youzi/office.rs` 的 `csv_quotes_tabs_and_trims`。
    #[test]
    fn pomelo_parse_csv() {
        let text = decode(
            "名称,备注\r\n\"苹果, 红\",\"说 \"\"好\"\"\"\n香蕉,\n,\n".as_bytes(),
            None,
        )
        .unwrap()
        .text;
        assert_eq!(
            rows(&text),
            [
                vec!["名称", "备注"],
                vec!["苹果, 红", "说 \"好\""],
                vec!["香蕉", ""],
                vec!["", ""]
            ]
        );
        assert_eq!(rows("a\tb\n1\t2")[1], ["1", "2"]);
    }

    #[test]
    fn names_and_labels() {
        assert_eq!(sheet_name("local/csv/2024 数据.csv"), "2024 数据");
        assert_eq!(sheet_name("a.b.tsv"), "a.b");
        assert_eq!(sheet_name(".csv"), "CSV");
        let c = Csv::open("a;b\n1;2\n".as_bytes(), "x.csv", None).unwrap();
        assert_eq!(c.info.label(), "UTF-8，分号分隔");
        let c = Csv::open("a,b\n".as_bytes(), "x.tsv", None).unwrap();
        assert_eq!(c.info.delimiter, '\t');
        assert_eq!(
            Csv::open(b"a", "x.csv", Some("klingon")).err(),
            Some(Error::BadEncodingName("klingon".into()))
        );
    }
}
