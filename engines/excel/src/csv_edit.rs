//! CSV 写入。没改的记录按原始字节复制，只把新内容按原编码写出；写完按原来认出的编码和分隔符读回，逐条核对。

use crate::addr::{MAX_COL, MAX_ROW, cell_name, col_name, parse_cell};
use crate::csv::{Csv, sheet_name};
use crate::edit::{Edit, EditResult};
use crate::{Error, Format, Open, Result, sniff};
use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE};
use engine_core::encoding::Newline;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

struct Layout<'a> {
    bytes: &'a [u8],
    encoding: &'static Encoding,
    delimiter: u8,
    guess_delimiter: bool,
    width: usize,
    at: usize,
}

struct Record {
    start: usize,
    fields: Vec<Range<usize>>,
    end: usize,
    next: usize,
}

/// 按字节切记录时遇到的问题。
enum Bad {
    /// 引号没闭合，或末尾的字符不完整：分不清格子的边界。
    Broken,
    /// 一条记录超过 Excel 的列数上限。
    TooWide,
}

impl Layout<'_> {
    fn unit(&self, at: usize) -> Option<u16> {
        let first = *self.bytes.get(at)?;
        if self.width == 1 {
            return Some(first.into());
        }
        let bytes = [first, *self.bytes.get(at + 1)?];
        Some(if self.encoding == UTF_16LE {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        })
    }

    fn quoted(&self, field: &Range<usize>) -> bool {
        self.encoding
            .decode_without_bom_handling(&self.bytes[field.clone()])
            .0
            .trim_start()
            .starts_with('"')
    }

    /// 下一条记录的字节区间。引号规则和 `csv.rs` 的 `Records` 一样（格子开头、前面只有空白的引号才算引号，
    /// 两个引号是一个引号）；两边要一起改，对不上时写后核对会报 `verify_failed`。
    fn record(&mut self) -> std::result::Result<Option<Record>, Bad> {
        if self.at == self.bytes.len() {
            return Ok(None);
        }
        let start = self.at;
        let mut fields = Vec::new();
        let mut field = start;
        let mut quoted = false;
        let mut content = field;
        let mut seen_quote = false;
        while let Some(unit) = self.unit(self.at) {
            if unit == u16::from(b'"') {
                if quoted {
                    if self.unit(self.at + self.width) == Some(unit) {
                        seen_quote = true;
                        self.at += self.width;
                    } else {
                        quoted = false;
                        let decoded = self
                            .encoding
                            .decode_without_bom_handling(&self.bytes[content..self.at])
                            .0;
                        seen_quote |= !decoded.trim().is_empty();
                        content = self.at + self.width;
                    }
                } else if !seen_quote
                    && self
                        .encoding
                        .decode_without_bom_handling(&self.bytes[content..self.at])
                        .0
                        .trim()
                        .is_empty()
                {
                    quoted = true;
                    content = self.at + self.width;
                }
            }
            if !quoted && (unit == u16::from(self.delimiter) || unit == 10 || unit == 13) {
                fields.push(field..self.at);
                let end = self.at;
                self.at += self.width;
                if unit != u16::from(self.delimiter) {
                    if unit == 13 && self.unit(self.at) == Some(10) {
                        self.at += self.width;
                    }
                    return Ok(Some(Record {
                        start,
                        fields,
                        end,
                        next: self.at,
                    }));
                }
                if fields.len() == MAX_COL as usize {
                    return Err(Bad::TooWide);
                }
                field = self.at;
                content = field;
                seen_quote = false;
            } else {
                self.at += self.width;
            }
        }
        if quoted || self.at != self.bytes.len() {
            return Err(Bad::Broken);
        }
        fields.push(field..self.at);
        Ok(Some(Record {
            start,
            fields,
            end: self.at,
            next: self.at,
        }))
    }

    fn encode(&self, text: &str) -> Option<Vec<u8>> {
        if self.width == 2 {
            return Some(
                text.encode_utf16()
                    .flat_map(|unit| {
                        if self.encoding == UTF_16LE {
                            unit.to_le_bytes()
                        } else {
                            unit.to_be_bytes()
                        }
                    })
                    .collect(),
            );
        }
        let (bytes, _, replaced) = self.encoding.encode(text);
        (!replaced).then(|| bytes.into_owned())
    }

    /// 一格的新字节。`=`、`+`、`-`、`@` 开头的照原样写：加引号挡不住 Excel 把它当公式。
    fn field(&self, value: &str, quoted: bool, newline: &str) -> Option<Vec<u8>> {
        let value = normalize_lines(value);
        let value = if newline == "\n" {
            value
        } else {
            value.replace('\n', newline)
        };
        if quoted
            || value.contains([char::from(self.delimiter), '"', '\r', '\n'])
            || (self.guess_delimiter && value.contains([',', ';', '\t']))
            || value.trim_start().starts_with(['\u{feff}', '<'])
        {
            self.encode(&format!("\"{}\"", value.replace('"', "\"\"")))
        } else {
            self.encode(&value)
        }
    }
}

fn normalize_lines(value: &str) -> String {
    value.replace("\r\n", "\n").replace('\r', "\n")
}

/// 预览里的一格：换行换成空格，和 `cells` 视图一样。
fn shown(value: &str) -> String {
    normalize_lines(value).replace('\n', " ")
}

/// 预览里的一行：`A=甲 | C=丙`，空格子不写。
fn row_text(row: &[String]) -> String {
    let cells: Vec<String> = row
        .iter()
        .enumerate()
        .filter(|(_, v)| !v.is_empty())
        .map(|(c, v)| format!("{}={}", col_name(c as u32 + 1), shown(v)))
        .collect();
    if cells.is_empty() {
        "（空行）".into()
    } else {
        cells.join(" | ")
    }
}

/// 指定的编码和内容明显对不上：内容有别的 BOM，或是带非 ASCII 字的合法 UTF-8。
fn encoding_mismatch(bytes: &[u8], given: &'static Encoding) -> Option<&'static str> {
    match Encoding::for_bom(bytes) {
        Some((bom, _)) if bom != given => Some(bom.name()),
        Some(_) => None,
        None => (given != UTF_8 && !bytes.is_ascii() && std::str::from_utf8(bytes).is_ok())
            .then(|| UTF_8.name()),
    }
}

pub(crate) fn edit(bytes: &[u8], open: &Open<'_>, request: &Edit) -> Result<EditResult> {
    if let Some(cancel) = open.cancel {
        cancel.check()?;
    }
    let too_large = || Error::TooLarge {
        limit_mb: open.limits.max_file / (1024 * 1024),
    };
    let original = Csv::open(bytes, open.name, open.encoding)?;
    let info = &original.info;
    let name = sheet_name(open.name);
    let matches_sheet = |requested: &str| {
        let requested = requested.trim();
        requested.is_empty() || requested.to_lowercase() == name.to_lowercase()
    };
    let mut result = EditResult::default();
    let Some(encoding) = Encoding::for_label(info.encoding.name.as_bytes()).filter(|encoding| {
        encoding.is_ascii_compatible() || *encoding == UTF_16LE || *encoding == UTF_16BE
    }) else {
        result.rejected.push(format!(
            "这份 CSV 的编码（{}）改了会动到别的字节，请另存成 UTF-8 再改",
            info.encoding.name
        ));
        return Ok(result);
    };
    let given: Option<String> = open.encoding.map(|label| label.chars().take(40).collect());
    if let Some(given) = &given
        && let Some(actual) = encoding_mismatch(bytes, encoding)
    {
        result.rejected.push(format!(
            "内容像是 {actual}，和指定的编码「{given}」对不上；去掉 encoding 让引擎自己认，或改成对的编码"
        ));
        return Ok(result);
    }
    let bom = if info.encoding.bom {
        Encoding::for_bom(bytes).map_or(0, |(_, len)| len)
    } else {
        0
    };
    if info.encoding.replaced > 0 && encoding.decode_without_bom_handling(&bytes[bom..]).1 {
        result.rejected.push(match &given {
            Some(given) => format!(
                "按指定的编码「{given}」有解不通的字节；去掉 encoding 让引擎自己认，或改成对的编码"
            ),
            None => format!(
                "CSV 里有按 {} 解不通的字节，保留原字节改不了；请在 Excel 里另存一份再改",
                info.encoding.name
            ),
        });
        return Ok(result);
    }
    let delimiter = info.delimiter;
    let mut layout = Layout {
        bytes,
        encoding,
        delimiter: delimiter as u8,
        guess_delimiter: !open.name.to_ascii_lowercase().ends_with(".tsv"),
        width: if encoding == UTF_16LE || encoding == UTF_16BE {
            2
        } else {
            1
        },
        at: bom,
    };

    let mut changes = BTreeMap::<u32, BTreeMap<usize, &str>>::new();
    let mut deletions = BTreeSet::new();
    let mut additions = BTreeMap::new();
    let no_sheet = |sheet: &str| format!("没有表「{sheet}」，这份 CSV 只有「{name}」一张表");
    for delete in &request.delete_rows {
        if delete.rows.is_empty() {
            result.rejected.push("没有指定要删除的 CSV 行".into());
        }
        if !matches_sheet(&delete.sheet) {
            result.rejected.push(no_sheet(&delete.sheet));
            continue;
        }
        for &row in &delete.rows {
            if let Some(cancel) = open.cancel {
                cancel.check()?;
            }
            if !(1..=MAX_ROW).contains(&row) {
                result.rejected.push(format!("没有第 {row} 行"));
            } else if !deletions.insert(row) {
                result.rejected.push(format!("第 {row} 行重复删除"));
            }
        }
    }
    let writable = |value: &str| !value.contains('\0') && layout.encode(value).is_some();
    let unwritable = |what: String| {
        format!(
            "{what}有 {} 写不出的字，请换掉这些字，或先另存成 UTF-8",
            info.encoding.name
        )
    };
    for change in &request.changes {
        if let Some(cancel) = open.cancel {
            cancel.check()?;
        }
        if !matches_sheet(&change.sheet) {
            result.rejected.push(no_sheet(&change.sheet));
            continue;
        }
        let Some((col, row)) = parse_cell(&change.cell) else {
            result
                .rejected
                .push(format!("「{}」不是格子的位置（写 B3 这样的）", change.cell));
            continue;
        };
        if deletions.contains(&row) {
            result
                .rejected
                .push(format!("{} 所在行同时被删除", change.cell));
        } else if !writable(&change.value) {
            result
                .rejected
                .push(unwritable(format!("{} 的新值里", change.cell)));
        } else if changes
            .entry(row)
            .or_default()
            .insert(col as usize - 1, &change.value)
            .is_some()
        {
            result.rejected.push(format!("{} 重复修改", change.cell));
        }
    }
    let mut added_count = 0;
    for add in &request.add_rows {
        if let Some(cancel) = open.cancel {
            cancel.check()?;
        }
        if !matches_sheet(&add.sheet) {
            result.rejected.push(no_sheet(&add.sheet));
        } else if add.after > MAX_ROW {
            result.rejected.push(format!("没有第 {} 行", add.after));
        } else if add.rows.iter().any(|row| row.len() > MAX_COL as usize) {
            result.rejected.push(format!(
                "第 {} 行后的新行超过 Excel 的 {MAX_COL} 列上限",
                add.after
            ));
        } else if !add.rows.iter().flatten().all(|value| writable(value)) {
            result
                .rejected
                .push(unwritable(format!("第 {} 行后的新行里", add.after)));
        } else if add.rows.is_empty() {
            result
                .rejected
                .push(format!("第 {} 行后没有要加的行", add.after));
        } else if additions.insert(add.after, add.rows.as_slice()).is_some() {
            result
                .rejected
                .push(format!("第 {} 行后重复加行", add.after));
        } else {
            added_count += add.rows.len();
        }
    }
    if !result.rejected.is_empty() {
        return Ok(result);
    }

    let mut row_count = 0;
    let mut first_ending = None;
    // 原文件最后一条记录带不带换行；改完照原样。
    let mut terminated = true;
    loop {
        if let Some(cancel) = open.cancel {
            cancel.check()?;
        }
        let row = match layout.record() {
            Ok(Some(row)) => row,
            Ok(None) => break,
            Err(Bad::Broken) => return Err(Error::CsvBroken),
            Err(Bad::TooWide) => {
                result.rejected.push(format!(
                    "CSV 第 {} 行超过 Excel 的 {MAX_COL} 列上限，改不了",
                    row_count + 1
                ));
                return Ok(result);
            }
        };
        row_count += 1;
        if row_count > MAX_ROW {
            result
                .rejected
                .push(format!("CSV 超过 Excel 的 {MAX_ROW} 行上限，改不了"));
            return Ok(result);
        }
        if first_ending.is_none() && row.end != row.next {
            first_ending = Some(row.end..row.next);
        }
        terminated = row.end != row.next;
    }
    for &row in changes
        .keys()
        .chain(deletions.iter())
        .chain(additions.keys())
    {
        if row > row_count {
            result
                .rejected
                .push(format!("第 {row} 行超出原表范围（共 {row_count} 行）"));
        }
    }
    if !result.rejected.is_empty() {
        return Ok(result);
    }
    if row_count as usize - deletions.len() + added_count > MAX_ROW as usize {
        result
            .rejected
            .push(format!("改完后的 CSV 超过 Excel 的 {MAX_ROW} 行上限"));
        return Ok(result);
    }

    let default_newline = match info.newline {
        Some(Newline::Crlf) => "\r\n",
        Some(Newline::Cr) => "\r",
        _ => "\n",
    };
    let fallback_ending = layout.encode(default_newline).ok_or(Error::VerifyFailed)?;
    let separator = layout
        .encode(&delimiter.to_string())
        .ok_or(Error::VerifyFailed)?;
    let empty_field = layout.encode("\"\"").ok_or(Error::VerifyFailed)?;
    let mut ending = first_ending.map_or(fallback_ending.as_slice(), |span| &bytes[span]);
    let mut output = bytes[..bom].to_vec();
    // 最后写出的一条：在 output 里的起点、内容的终点（不含换行）；它后面有没有换行。
    let mut last: Option<(usize, usize)> = None;
    let mut open_end = false;
    let mut old_rows = original.rows();
    layout.at = bom;
    for row_num in 0..=row_count {
        if let Some(cancel) = open.cancel {
            cancel.check()?;
        }
        let record = if row_num == 0 {
            None
        } else {
            Some(layout.record().ok().flatten().ok_or(Error::VerifyFailed)?)
        };
        if let Some(record) = &record {
            let old = old_rows.next().ok_or(Error::VerifyFailed)?;
            if old.len() != record.fields.len() {
                return Err(Error::VerifyFailed);
            }
            let own = &bytes[record.end..record.next];
            if !own.is_empty() {
                ending = own;
            }
            if deletions.contains(&row_num) {
                result
                    .preview
                    .push(format!("第 {row_num} 行：删除 {}", row_text(&old)));
            } else {
                let start = output.len();
                if let Some(row_changes) = changes.get(&row_num) {
                    let newline = encoding.decode_without_bom_handling(ending).0;
                    let mut copied = record.start;
                    let mut width = old.len();
                    for (&idx, &value) in row_changes {
                        let previous = old.get(idx).map_or("", String::as_str);
                        result.preview.push(format!(
                            "{}：{} → {}",
                            cell_name(idx as u32 + 1, row_num),
                            shown(previous),
                            shown(value)
                        ));
                        if let Some(field) = record.fields.get(idx) {
                            output.extend_from_slice(&bytes[copied..field.start]);
                            if previous == normalize_lines(value) {
                                output.extend_from_slice(&bytes[field.clone()]);
                            } else {
                                output.extend(
                                    layout
                                        .field(value, layout.quoted(field), &newline)
                                        .ok_or(Error::VerifyFailed)?,
                                );
                            }
                            copied = field.end;
                        } else {
                            output.extend_from_slice(&bytes[copied..record.end]);
                            for _ in width..=idx {
                                output.extend_from_slice(&separator);
                            }
                            output.extend(
                                layout
                                    .field(value, false, &newline)
                                    .ok_or(Error::VerifyFailed)?,
                            );
                            copied = record.end;
                            width = idx + 1;
                        }
                    }
                    output.extend_from_slice(&bytes[copied..record.end]);
                } else {
                    output.extend_from_slice(&bytes[record.start..record.end]);
                }
                last = Some((start, output.len()));
                output.extend_from_slice(own);
                open_end = own.is_empty();
            }
        }
        if let Some(rows) = additions.get(&row_num) {
            let newline = encoding.decode_without_bom_handling(ending).0;
            let place = if row_num == 0 {
                "最前面".to_string()
            } else {
                format!("第 {row_num} 行后")
            };
            for row in rows.iter() {
                if let Some(cancel) = open.cancel {
                    cancel.check()?;
                }
                result
                    .preview
                    .push(format!("{place}：增加 {}", row_text(row)));
                if open_end {
                    output.extend_from_slice(ending);
                }
                let start = output.len();
                for (column, value) in row.iter().enumerate() {
                    if column > 0 {
                        output.extend_from_slice(&separator);
                    }
                    let quoted = (row.len() == 1 && value.is_empty())
                        || record
                            .as_ref()
                            .and_then(|r| r.fields.get(column))
                            .is_some_and(|f| layout.quoted(f));
                    output.extend(
                        layout
                            .field(value, quoted, &newline)
                            .ok_or(Error::VerifyFailed)?,
                    );
                }
                if row.is_empty() {
                    output.extend_from_slice(&empty_field);
                }
                last = Some((start, output.len()));
                output.extend_from_slice(ending);
                open_end = false;
                if output.len() as u64 > open.limits.max_file {
                    return Err(too_large());
                }
            }
        }
        if output.len() as u64 > open.limits.max_file {
            return Err(too_large());
        }
    }
    if old_rows.next().is_some() {
        return Err(Error::VerifyFailed);
    }
    if let Some((start, end)) = last {
        // 原文件末尾没有换行，新文件也不带。
        if row_count > 0 && !terminated && !open_end {
            output.truncate(end);
            open_end = true;
        }
        // 不带换行的最后一条是空的，读不出来：写成一对引号。
        if open_end && start == end {
            output.extend_from_slice(&empty_field);
        }
    }
    if output.len() as u64 > open.limits.max_file {
        return Err(too_large());
    }

    // 核对：按原来认出的编码和分隔符读回（不重猜），逐条和「原记录 + 这批改动」比。
    if sniff(&output, open.name) != Ok(Format::Csv) {
        return Err(Error::VerifyFailed);
    }
    let written = Csv::reopen(&output, info).map_err(|_| Error::VerifyFailed)?;
    if written.info.encoding.replaced != info.encoding.replaced {
        return Err(Error::VerifyFailed);
    }
    let mut actual = written.rows();
    for (idx, old) in std::iter::once(Vec::new())
        .chain(original.rows())
        .enumerate()
    {
        if let Some(cancel) = open.cancel {
            cancel.check()?;
        }
        let row = idx as u32;
        if row != 0 && !deletions.contains(&row) {
            let mut expected = old;
            if let Some(row_changes) = changes.get(&row) {
                for (&idx, &value) in row_changes {
                    if idx >= expected.len() {
                        expected.resize(idx + 1, String::new());
                    }
                    expected[idx] = normalize_lines(value);
                }
            }
            if actual.next() != Some(expected) {
                return Err(Error::VerifyFailed);
            }
        }
        if let Some(rows) = additions.get(&row) {
            for row in *rows {
                if let Some(cancel) = open.cancel {
                    cancel.check()?;
                }
                let expected = if row.is_empty() {
                    vec![String::new()]
                } else {
                    row.iter().map(|v| normalize_lines(v)).collect()
                };
                if actual.next() != Some(expected) {
                    return Err(Error::VerifyFailed);
                }
            }
        }
    }
    if actual.next().is_some() {
        return Err(Error::VerifyFailed);
    }
    // 别的程序（和下一次读）会重猜分隔符：猜出来的和原来的不一样时提醒。
    if layout.guess_delimiter
        && Csv::open(&output, open.name, Some(&info.encoding.name))
            .is_ok_and(|again| again.info.delimiter != delimiter)
    {
        result.warnings.push(format!(
            "改完后前几行里别的分隔符比「{}」多，别的程序或下次读时可能拆错列",
            delimiter.escape_default()
        ));
    }
    if !request.check_only {
        result.bytes = Some(output);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use crate::edit::{AddRows, Change, DeleteRows, Edit, edit};
    use crate::{Book, Cancel, Error, Open, Value};
    use encoding_rs::GBK;

    #[test]
    fn csv_preserves_untouched_bytes_and_uses_original_row_addresses() {
        let bytes = b"\xef\xbb\xbfh;v\r\n\"drop\";old\r\n keep ;\"p\"\"q\"\n\"multi\nline\";end";
        let open = Open::new("data.csv");
        let mut request = Edit {
            changes: vec![Change {
                sheet: "DATA".into(),
                cell: "B4".into(),
                value: "=SUM(A1,B2)".into(),
            }],
            add_rows: vec![AddRows {
                sheet: String::new(),
                after: 1,
                rows: vec![vec!["001".into(), "a,b,c;d".into()]],
            }],
            delete_rows: vec![DeleteRows {
                sheet: String::new(),
                rows: vec![2],
            }],
            check_only: true,
        };
        let checked = edit(bytes, &open, &request).unwrap();
        assert!(checked.bytes.is_none());
        assert!(checked.rejected.is_empty());
        assert_eq!(checked.preview.len(), 3);
        assert!(checked.preview[2].contains("B4"));
        request.check_only = false;
        let result = edit(bytes, &open, &request).unwrap();
        assert_eq!(result.preview, checked.preview);
        let output = result.bytes.unwrap();
        assert_eq!(
            output,
            b"\xef\xbb\xbfh;v\r\n001;\"a,b,c;d\"\r\n keep ;\"p\"\"q\"\n\"multi\nline\";\"=SUM(A1,B2)\""
        );
        let sheet = Book::open(&output, &open).unwrap().sheet("").unwrap();
        let literal = sheet.cell(2, 4).unwrap();
        assert_eq!(literal.value, Value::Text("=SUM(A1,B2)".into()));
        assert!(literal.formula.is_none());
        assert_eq!(sheet.cell(1, 2).unwrap().text(), "001");
    }

    #[test]
    fn tsv_keeps_utf16_bom_cr_and_quotes_in_both_byte_orders() {
        for little_endian in [true, false] {
            let encode = |text: &str| -> Vec<u8> {
                text.encode_utf16()
                    .flat_map(|unit| {
                        if little_endian {
                            unit.to_le_bytes()
                        } else {
                            unit.to_be_bytes()
                        }
                    })
                    .collect()
            };
            let input = encode("\u{feff}甲\t\"原字\"\r乙\t末尾");
            let open = Open::new("data.tsv");
            let result = edit(
                &input,
                &open,
                &Edit {
                    changes: vec![Change {
                        sheet: String::new(),
                        cell: "B1".into(),
                        value: "字😀\n\"字\"".into(),
                    }],
                    add_rows: vec![AddRows {
                        sheet: String::new(),
                        after: 2,
                        rows: vec![vec!["丙".into(), "末".into()]],
                    }],
                    ..Edit::default()
                },
            )
            .unwrap();
            let output = result.bytes.unwrap();
            assert_eq!(
                output,
                encode("\u{feff}甲\t\"字😀\r\"\"字\"\"\"\r乙\t末尾\r丙\t末")
            );
            let sheet = Book::open(&output, &open).unwrap().sheet("").unwrap();
            assert_eq!(sheet.cell(2, 1).unwrap().text(), "字😀\n\"字\"");
            assert_eq!(sheet.cell(2, 3).unwrap().text(), "末");
        }
    }

    #[test]
    fn csv_gbk_rejects_unencodable_text_for_entire_batch() {
        let mut open = Open::new("数据.csv");
        open.encoding = Some("gbk");
        let input = GBK.encode("城市,说明\r\n北京,旧记录").0;
        let mut request = Edit {
            changes: vec![
                Change {
                    sheet: String::new(),
                    cell: "B2".into(),
                    value: "新记录".into(),
                },
                Change {
                    sheet: String::new(),
                    cell: "A2".into(),
                    value: "😀".into(),
                },
            ],
            ..Edit::default()
        };
        let rejected = edit(&input, &open, &request).unwrap();
        assert_eq!(rejected.rejected.len(), 1);
        assert!(rejected.bytes.is_none());
        request.changes.pop();
        let output = edit(&input, &open, &request).unwrap().bytes.unwrap();
        assert_eq!(output, GBK.encode("城市,说明\r\n北京,新记录").0.as_ref());
        assert_eq!(
            Book::open(&output, &open)
                .unwrap()
                .sheet("")
                .unwrap()
                .cell(2, 2)
                .unwrap()
                .text(),
            "新记录"
        );
    }

    #[test]
    fn csv_handles_empty_and_ragged_rows_at_the_file_boundaries() {
        let open = Open::new("a.csv");
        let request = Edit {
            delete_rows: vec![DeleteRows {
                sheet: String::new(),
                rows: vec![1, 2, 3],
            }],
            ..Edit::default()
        };
        let empty = edit(b"x\n\ntail", &open, &request).unwrap().bytes.unwrap();
        assert!(empty.is_empty());
        assert!(
            Book::open(&empty, &open)
                .unwrap()
                .sheet("")
                .unwrap()
                .rows
                .is_empty()
        );

        let request = Edit {
            add_rows: vec![AddRows {
                sheet: String::new(),
                after: 0,
                rows: vec![vec![], vec!["first".into()]],
            }],
            ..Edit::default()
        };
        assert_eq!(
            edit(&empty, &open, &request).unwrap().bytes.unwrap(),
            b"\"\"\nfirst\n"
        );
        let mut request = request;
        request.changes = vec![
            Change {
                sheet: String::new(),
                cell: "C2".into(),
                value: "c".into(),
            },
            Change {
                sheet: String::new(),
                cell: "E2".into(),
                value: "e".into(),
            },
        ];
        assert_eq!(
            edit(b"header\r\ntail", &open, &request)
                .unwrap()
                .bytes
                .unwrap(),
            b"\"\"\r\nfirst\r\nheader\r\ntail,,c,,e"
        );
        request.add_rows.clear();
        request.changes.truncate(1);
        request.changes[0].cell = "A1".into();
        request.changes[0].value.clear();
        assert_eq!(
            edit(b"one", &open, &request).unwrap().bytes.unwrap(),
            b"\"\""
        );
    }

    #[test]
    fn csv_keeps_its_delimiter_and_rejects_conflicting_or_out_of_range_rows() {
        let open = Open::new("data.csv");
        let mut request = Edit {
            delete_rows: vec![DeleteRows {
                sheet: String::new(),
                rows: vec![1, 3],
            }],
            ..Edit::default()
        };
        // 删完只剩逗号多的那行：照原来的分号读回、交文件，提醒别的程序可能拆错列。
        let input = b"a;b\nx,y,w;z\nthird;row";
        let result = edit(input, &open, &request).unwrap();
        assert_eq!(result.bytes.unwrap(), b"x,y,w;z");
        assert_eq!(result.warnings.len(), 1);
        request.check_only = true;
        let result = edit(input, &open, &request).unwrap();
        assert!(result.rejected.is_empty() && result.bytes.is_none());
        request.delete_rows[0].rows[1] = 4;
        let result = edit(input, &open, &request).unwrap();
        assert_eq!(result.rejected.len(), 1);
        assert!(result.bytes.is_none());
        request.changes.push(Change {
            sheet: String::new(),
            cell: "A1".into(),
            value: "conflict".into(),
        });
        let result = edit(input, &open, &request).unwrap();
        assert!(!result.rejected.is_empty());
        assert!(result.bytes.is_none());
    }

    #[test]
    fn semicolon_csv_with_decimal_commas_can_lose_its_header() {
        let open = Open::new("eu.csv");
        let request = Edit {
            delete_rows: vec![DeleteRows {
                sheet: String::new(),
                rows: vec![1],
            }],
            ..Edit::default()
        };
        let result = edit(b"X;Y;Z\n1,5;2,5;3,5\n4,5;5,5;6,5\n", &open, &request).unwrap();
        assert_eq!(result.preview, ["第 1 行：删除 A=X | B=Y | C=Z"]);
        assert_eq!(result.bytes.unwrap(), b"1,5;2,5;3,5\n4,5;5,5;6,5\n");
    }

    #[test]
    fn given_encoding_that_does_not_fit_the_content_is_refused() {
        let request = Edit {
            changes: vec![Change {
                sheet: String::new(),
                cell: "B2".into(),
                value: "é".into(),
            }],
            ..Edit::default()
        };
        let utf8 = "名字,值\n甲乙,1\n".as_bytes();
        let mut bom = b"\xef\xbb\xbf".to_vec();
        bom.extend_from_slice(b"a,b\n1,2\n");
        for (input, label) in [
            (utf8, "windows-1252"),
            (utf8, "gbk"),
            (&bom[..], "windows-1252"),
        ] {
            let mut open = Open::new("data.csv");
            open.encoding = Some(label);
            let result = edit(input, &open, &request).unwrap();
            assert!(result.bytes.is_none(), "{label}");
            assert!(result.rejected[0].contains("去掉 encoding"), "{label}");
        }
        // 对得上的照样能改
        let mut open = Open::new("data.csv");
        open.encoding = Some("utf-8");
        let out = edit(utf8, &open, &request).unwrap().bytes.unwrap();
        assert_eq!(out, "名字,值\n甲乙,é\n".as_bytes());
    }

    #[test]
    fn the_last_line_keeps_whether_it_had_a_newline() {
        let open = Open::new("a.csv");
        let delete = |rows: Vec<u32>| Edit {
            delete_rows: vec![DeleteRows {
                sheet: String::new(),
                rows,
            }],
            ..Edit::default()
        };
        let run =
            |input: &[u8], request: &Edit| edit(input, &open, request).unwrap().bytes.unwrap();
        assert_eq!(run(b"a\nb\nc", &delete(vec![3])), b"a\nb");
        assert_eq!(run(b"a\nb\nc\n", &delete(vec![3])), b"a\nb\n");
        assert_eq!(run(b"a\r\n\r\nc", &delete(vec![3])), b"a\r\n\"\"");
        let mut request = delete(vec![3]);
        request.add_rows.push(AddRows {
            sheet: String::new(),
            after: 2,
            rows: vec![vec!["x".into()]],
        });
        assert_eq!(run(b"a\nb\nc", &request), b"a\nb\nx");
        request.delete_rows.clear();
        request.add_rows[0].after = 3;
        assert_eq!(run(b"a\nb\nc", &request), b"a\nb\nc\nx");
        assert_eq!(run(b"a\nb\nc\n", &request), b"a\nb\nc\nx\n");
        let result = edit(b"a\nb\nc", &open, &request).unwrap();
        assert_eq!(result.preview, ["第 3 行后：增加 A=x"]);
        request.add_rows[0].after = 0;
        let result = edit(b"a\nb\nc", &open, &request).unwrap();
        assert_eq!(result.preview, ["最前面：增加 A=x"]);
    }

    #[test]
    fn unclosed_quote_is_a_damaged_file() {
        let open = Open::new("a.csv");
        let request = Edit {
            changes: vec![Change {
                sheet: String::new(),
                cell: "A1".into(),
                value: "z".into(),
            }],
            ..Edit::default()
        };
        let e = edit(b"a,b\n\"x,y\n", &open, &request).unwrap_err();
        assert_eq!(e, Error::CsvBroken);
        assert_eq!(e.kind(), "damaged");
    }

    #[test]
    fn csv_checks_output_size_in_preview_and_honors_cancellation() {
        let mut open = Open::new("data.csv");
        open.limits.max_file = 5;
        let request = Edit {
            changes: vec![Change {
                sheet: String::new(),
                cell: "A1".into(),
                value: "too big".into(),
            }],
            check_only: true,
            ..Edit::default()
        };
        assert!(matches!(
            edit(b"small", &open, &request),
            Err(Error::TooLarge { .. })
        ));
        let cancel = Cancel::new();
        cancel.cancel();
        open.cancel = Some(&cancel);
        assert!(matches!(
            edit(b"small", &open, &request),
            Err(Error::Cancelled)
        ));
    }
}
