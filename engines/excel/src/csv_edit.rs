//! CSV 写入。按原始字节区间复制，只编码新内容，再用 CSV 读法逐行核对。

use crate::addr::{MAX_COL, MAX_ROW, cell_name, parse_cell};
use crate::csv::{Csv, sheet_name};
use crate::edit::{Edit, EditResult};
use crate::{Error, Format, Open, Result, sniff};
use encoding_rs::{Encoding, UTF_16BE, UTF_16LE};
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

    fn record(&mut self) -> Result<Option<Record>> {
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
                    return Err(Error::InvalidEdit("CSV 列数超过 Excel 上限"));
                }
                field = self.at;
                content = field;
                seen_quote = false;
            } else {
                self.at += self.width;
            }
        }
        if quoted || self.at != self.bytes.len() {
            return Err(Error::InvalidEdit("CSV 有未闭合的引号或不完整的字符"));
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

pub(crate) fn edit(bytes: &[u8], open: &Open<'_>, request: &Edit) -> Result<EditResult> {
    if let Some(cancel) = open.cancel {
        cancel.check()?;
    }
    let too_large = || Error::TooLarge {
        limit_mb: open.limits.max_file / (1024 * 1024),
    };
    if bytes.len() as u64 > open.limits.max_file {
        return Err(too_large());
    }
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
        result
            .rejected
            .push("这种 CSV 编码不能在保留原字节的情况下编辑".into());
        return Ok(result);
    };
    if info.encoding.replaced > 0 && encoding.decode_without_bom_handling(bytes).1 {
        result.rejected.push("CSV 有无法按原编码解读的字节".into());
        return Ok(result);
    }
    let bom = if info.encoding.bom {
        Encoding::for_bom(bytes).map_or(0, |(_, len)| len)
    } else {
        0
    };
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
    for delete in &request.delete_rows {
        if delete.rows.is_empty() {
            result.rejected.push("没有指定要删除的 CSV 行".into());
        }
        for &row in &delete.rows {
            if let Some(cancel) = open.cancel {
                cancel.check()?;
            }
            if !matches_sheet(&delete.sheet) || !(1..=MAX_ROW).contains(&row) {
                result
                    .rejected
                    .push(format!("不能删除表「{}」第 {row} 行", delete.sheet));
            } else if !deletions.insert(row) {
                result.rejected.push(format!("第 {row} 行重复删除"));
            }
        }
    }
    let writable = |value: &str| !value.contains('\0') && layout.encode(value).is_some();
    for change in &request.changes {
        if let Some(cancel) = open.cancel {
            cancel.check()?;
        }
        let Some((col, row)) = parse_cell(&change.cell).filter(|_| matches_sheet(&change.sheet))
        else {
            result.rejected.push(format!(
                "找不到表「{}」的地址「{}」",
                change.sheet, change.cell
            ));
            continue;
        };
        if deletions.contains(&row) {
            result
                .rejected
                .push(format!("{} 所在行同时被删除", change.cell));
        } else if !writable(&change.value) {
            result
                .rejected
                .push(format!("{} 的文字无法用原编码写入", change.cell));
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
        if !matches_sheet(&add.sheet) || add.after > MAX_ROW {
            result.rejected.push(format!(
                "不能在表「{}」第 {} 行后加行",
                add.sheet, add.after
            ));
        } else if add
            .rows
            .iter()
            .any(|row| row.len() > MAX_COL as usize || !row.iter().all(|value| writable(value)))
        {
            result.rejected.push(format!(
                "第 {} 行后的新行列数超限或含原编码无法写入的文字",
                add.after
            ));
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
    while let Some(row) = layout.record()? {
        if let Some(cancel) = open.cancel {
            cancel.check()?;
        }
        row_count += 1;
        if row_count > MAX_ROW {
            return Err(Error::InvalidEdit("CSV 行数超过 Excel 上限"));
        }
        if first_ending.is_none() && row.end != row.next {
            first_ending = Some(row.end..row.next);
        }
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
            .push("改完后的 CSV 行数超过 Excel 上限".into());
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
    let mut previous_ending = first_ending.map_or(fallback_ending.as_slice(), |span| &bytes[span]);
    let mut output = bytes[..bom].to_vec();
    let mut old_rows = original.rows();
    layout.at = bom;
    for row_num in 0..=row_count {
        if let Some(cancel) = open.cancel {
            cancel.check()?;
        }
        let record = if row_num == 0 { None } else { layout.record()? };
        if let Some(record) = &record {
            let old = old_rows.next().ok_or(Error::VerifyFailed)?;
            if old.len() != record.fields.len() {
                return Err(Error::VerifyFailed);
            }
            let ending = &bytes[record.end..record.next];
            if !ending.is_empty() {
                previous_ending = ending;
            }
            if deletions.contains(&row_num) {
                result
                    .preview
                    .push(format!("第 {row_num} 行：删除 {old:?}"));
            } else if let Some(row_changes) = changes.get(&row_num) {
                let newline = encoding.decode_without_bom_handling(previous_ending).0;
                let mut copied = record.start;
                let mut width = old.len();
                for (&idx, &value) in row_changes {
                    let previous = old.get(idx).map_or("", String::as_str);
                    result.preview.push(format!(
                        "{}：{previous:?} → {value:?}",
                        cell_name(idx as u32 + 1, row_num)
                    ));
                    if let Some(field) = record.fields.get(idx) {
                        output.extend_from_slice(&bytes[copied..field.start]);
                        if previous == normalize_lines(value) {
                            output.extend_from_slice(&bytes[field.clone()]);
                        } else {
                            let keep_empty_row =
                                old.len() == 1 && record.end == record.next && value.is_empty();
                            output.extend(
                                layout
                                    .field(value, keep_empty_row || layout.quoted(field), &newline)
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
                output.extend_from_slice(&bytes[copied..record.next]);
            } else {
                output.extend_from_slice(&bytes[record.start..record.next]);
            }
        }
        if let Some(rows) = additions.get(&row_num) {
            let at_unterminated_end = record
                .as_ref()
                .is_some_and(|record| record.next == bytes.len() && record.end == record.next);
            if at_unterminated_end && !deletions.contains(&row_num) {
                output.extend_from_slice(previous_ending);
            }
            let newline = encoding.decode_without_bom_handling(previous_ending).0;
            for (idx, row) in rows.iter().enumerate() {
                if let Some(cancel) = open.cancel {
                    cancel.check()?;
                }
                result
                    .preview
                    .push(format!("第 {row_num} 行后：增加 {row:?}"));
                if row.is_empty() {
                    output.extend(layout.encode("\"\"").ok_or(Error::VerifyFailed)?);
                }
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
                if !at_unterminated_end || idx + 1 < rows.len() {
                    output.extend_from_slice(previous_ending);
                }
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
    if sniff(&output, open.name) != Ok(Format::Csv) {
        return Err(Error::VerifyFailed);
    }
    let written = Csv::open(&output, open.name, open.encoding).map_err(|_| Error::VerifyFailed)?;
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
    fn csv_rejects_ambiguous_delimiter_and_conflicting_or_out_of_range_rows() {
        let open = Open::new("data.csv");
        let mut request = Edit {
            delete_rows: vec![DeleteRows {
                sheet: String::new(),
                rows: vec![1, 3],
            }],
            ..Edit::default()
        };
        let input = b"a;b\nx,y,w;z\nthird;row";
        assert!(matches!(
            edit(input, &open, &request),
            Err(Error::VerifyFailed)
        ));
        request.check_only = true;
        assert!(matches!(
            edit(input, &open, &request),
            Err(Error::VerifyFailed)
        ));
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
