//! CSV 写入（改格子、增删行、增删列）。没改的记录、字段按原始字节复制，只把新内容按原编码写出；写完按原来认出的编码和分隔符读回，逐条核对。

use crate::addr::{MAX_COL, MAX_ROW, cell_name, col_name, parse_cell};
use crate::csv::{Csv, sheet_name};
use crate::edit::{Edit, EditResult, Item, Kind, Report};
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

/// 一批增删列：每处插入（在第几列后，0 是 A 列前；从第几行起；新列），要删的列（从 1 数）。
struct Cols<'a> {
    adds: Vec<(u32, u32, &'a [Vec<String>])>,
    gone: BTreeSet<u32>,
}

/// 增删列以后一条记录的一格：原来（改过格子以后）的第几格、空出来补齐的、第几处插入的第几列。
#[derive(Debug, Clone, Copy, PartialEq)]
enum Slot {
    Old(usize),
    Pad,
    New(usize, usize),
}

impl Cols<'_> {
    fn is_empty(&self) -> bool {
        self.adds.is_empty() && self.gone.is_empty()
    }

    /// 新加的一行（值照改之前的列排）增删列以后的样子：去掉要删的列，新列空着（`docs/decisions.md`「改与建」）。
    fn spread(&self, row: &[String]) -> Vec<String> {
        if self.is_empty() {
            return row.to_vec();
        }
        self.slots(0, row.len())
            .into_iter()
            .map(|slot| match slot {
                Slot::Old(i) => row[i].clone(),
                Slot::Pad | Slot::New(..) => String::new(),
            })
            .collect()
    }

    /// 第 `row` 行第 `group` 处插入的第 `k` 列的值。
    fn value(&self, row: u32, group: usize, k: usize) -> &str {
        let (_, from_row, cols) = self.adds[group];
        row.checked_sub(from_row)
            .and_then(|i| cols[k].get(i as usize))
            .map_or("", String::as_str)
    }

    /// 一条有 `len` 格的记录增删列以后的样子：原来的格子去掉要删的列，插入的列放在它的 after 列右边。
    /// 插在记录末尾以外、这一行又没有值的不补；末尾补出来的空格子去掉，所以没改到的短行原样。
    fn slots(&self, row: u32, len: usize) -> Vec<Slot> {
        let filled =
            |g: usize| (0..self.adds[g].2.len()).any(|k| !self.value(row, g, k).is_empty());
        let reach = (0..self.adds.len())
            .filter(|&g| filled(g))
            .map(|g| self.adds[g].0)
            .fold(len as u32, u32::max);
        let mut keyed: Vec<((u32, u8, usize), Slot)> = (1..=reach)
            .filter(|c| !self.gone.contains(c))
            .map(|c| {
                let slot = if c as usize <= len {
                    Slot::Old(c as usize - 1)
                } else {
                    Slot::Pad
                };
                ((c, 0, 0), slot)
            })
            .collect();
        for (g, &(after, _, cols)) in self.adds.iter().enumerate() {
            if after <= reach {
                keyed.extend((0..cols.len()).map(|k| ((after, 1, k), Slot::New(g, k))));
            }
        }
        keyed.sort_by_key(|(key, _)| *key);
        let mut slots: Vec<Slot> = keyed.into_iter().map(|(_, slot)| slot).collect();
        while let Some(&last) = slots.last() {
            match last {
                Slot::Pad => {}
                Slot::New(g, k) if self.value(row, g, k).is_empty() => {}
                _ => break,
            }
            slots.pop();
        }
        slots
    }
}

/// 改过格子以后的一格：原字节，或新写的值（要不要照原来加引号）。
enum Field<'a> {
    Raw(Range<usize>),
    Text(&'a str, bool),
}

/// 一批改动排好以后：每行改哪几格、删哪几行、在哪行后加哪些行（共加几行）、增删列。
struct Plan<'r> {
    /// 预览的每一处出自请求里哪一项：(组, 行或列, 第几格) → 第几项。改格子是 (行, 格)，删行是 (行, 0)，
    /// 加行、加列是 (after, 0)，删列是 (列, 0)。
    origin: BTreeMap<(&'static str, u32, u32), usize>,
    /// 表名（取文件名）。
    sheet: String,
    changes: BTreeMap<u32, BTreeMap<usize, &'r str>>,
    /// 查找替换换到的格子：预览已经列好了（前 50 格加总数），写的时候不再一格一格列。
    quiet: BTreeSet<(u32, usize)>,
    deletions: BTreeSet<u32>,
    additions: BTreeMap<u32, &'r [Vec<String>]>,
    added_count: usize,
    cols: Cols<'r>,
}

/// 原文件的样子：几条记录、最宽几格、第一个换行在哪、最后一条带不带换行。
struct Shape {
    row_count: u32,
    widest: usize,
    first_ending: Option<Range<usize>>,
    terminated: bool,
}

/// 一个格子的值写不出时的拒绝原因。
fn unwritable(what: String, encoding_name: &str) -> String {
    format!("{what}有 {encoding_name} 写不出的字，请换掉这些字，或先另存成 UTF-8")
}

pub(crate) fn edit(bytes: &[u8], open: &Open<'_>, request: &Edit) -> Result<EditResult> {
    if let Some(cancel) = open.cancel {
        cancel.check()?;
    }
    let original = Csv::open(bytes, open.name, open.encoding)?;
    let info = &original.info;
    let mut result = Report::default();
    let Some((mut layout, bom)) = open_layout(bytes, open, info, &mut result) else {
        return Ok(result.into_result());
    };
    let name = sheet_name(open.name);
    if !request.fill.is_empty()
        || !request.sort.is_empty()
        || !request.notes.is_empty()
        || !request.links.is_empty()
    {
        result.reject_all(
            "CSV、TSV 只能改值：fill、sort、set_note、set_link 只对 .xlsx、.xlsm；请另存成 .xlsx 再做",
        );
        return Ok(result.into_result());
    }
    let replaced = replacements(request, &original, &name, &mut result);
    if result.is_rejected() {
        return Ok(result.into_result());
    }
    let plan = plan(
        request,
        &replaced,
        &name,
        &layout,
        &info.encoding.name,
        open,
        &mut result,
    )?;
    if result.is_rejected() {
        return Ok(result.into_result());
    }
    let Some(shape) = measure(&mut layout, open, &mut result)? else {
        return Ok(result.into_result());
    };
    if !fits(&plan, &shape, &mut result) {
        return Ok(result.into_result());
    }
    layout.at = bom;
    let output = write(
        bytes,
        bom,
        &mut layout,
        info,
        &plan,
        &shape,
        &original,
        open,
        &mut result,
    )?;
    check_back(&output, &original, info, &plan, open)?;
    // 别的程序（和下一次读）会重猜分隔符：猜出来的和原来的不一样时提醒。
    let delimiter = info.delimiter;
    if layout.guess_delimiter
        && Csv::open(&output, open.name, Some(&info.encoding.name))
            .is_ok_and(|again| again.info.delimiter != delimiter)
    {
        result.warn_all(format!(
            "改完后前几行里别的分隔符比「{}」多，别的程序或下次读时可能拆错列",
            delimiter.escape_default()
        ));
    }
    if !request.check_only {
        result.bytes = Some(output);
    }
    // 预览照文件里的先后写出来；items 照请求的先后排
    result.order(&[
        "changes",
        "replace",
        "add_rows",
        "delete_rows",
        "add_cols",
        "delete_cols",
    ]);
    Ok(result.into_result())
}

/// 按认出的编码和分隔符准备按字节切记录：(切法, BOM 的长度)。编码改了会动到别的字节、和指定的编码对不上、
/// 有解不通的字节时拒绝，交 `None`。
fn open_layout<'b>(
    bytes: &'b [u8],
    open: &Open<'_>,
    info: &crate::csv::CsvInfo,
    result: &mut Report,
) -> Option<(Layout<'b>, usize)> {
    let Some(encoding) = Encoding::for_label(info.encoding.name.as_bytes()).filter(|encoding| {
        encoding.is_ascii_compatible() || *encoding == UTF_16LE || *encoding == UTF_16BE
    }) else {
        result.reject_all(format!(
            "这份 CSV 的编码（{}）改了会动到别的字节，请另存成 UTF-8 再改",
            info.encoding.name
        ));
        return None;
    };
    let given: Option<String> = open.encoding.map(|label| label.chars().take(40).collect());
    if let Some(given) = &given
        && let Some(actual) = encoding_mismatch(bytes, encoding)
    {
        result.reject_all(format!(
            "内容像是 {actual}，和指定的编码「{given}」对不上；去掉 encoding 让引擎自己认，或改成对的编码"
        ));
        return None;
    }
    let bom = if info.encoding.bom {
        Encoding::for_bom(bytes).map_or(0, |(_, len)| len)
    } else {
        0
    };
    if info.encoding.replaced > 0 && encoding.decode_without_bom_handling(&bytes[bom..]).1 {
        result.reject_all(match &given {
            Some(given) => format!(
                "按指定的编码「{given}」有解不通的字节；去掉 encoding 让引擎自己认，或改成对的编码"
            ),
            None => format!(
                "CSV 里有按 {} 解不通的字节，保留原字节改不了；请在 Excel 里另存一份再改",
                info.encoding.name
            ),
        });
        return None;
    }
    let layout = Layout {
        bytes,
        encoding,
        delimiter: info.delimiter as u8,
        guess_delimiter: !open.name.to_ascii_lowercase().ends_with(".tsv"),
        width: if encoding == UTF_16LE || encoding == UTF_16BE {
            2
        } else {
            1
        },
        at: bom,
    };
    Some((layout, bom))
}

/// 读请求排改动：表名、格子位置、重复、写不出的字、新行列的值落在要删的列行上，有问题的记成拒绝。
fn plan<'r>(
    request: &'r Edit,
    replaced: &'r [(u32, usize, String, usize)],
    name: &str,
    layout: &Layout,
    encoding_name: &str,
    open: &Open<'_>,
    result: &mut Report,
) -> Result<Plan<'r>> {
    let matches_sheet = |requested: &str| {
        let requested = requested.trim();
        requested.is_empty() || requested.to_lowercase() == name.to_lowercase()
    };
    let mut origin = BTreeMap::new();
    let mut changes = BTreeMap::<u32, BTreeMap<usize, &str>>::new();
    let mut deletions = BTreeSet::new();
    let mut additions = BTreeMap::new();
    let no_sheet = |sheet: &str| format!("没有表「{sheet}」，这份 CSV 只有「{name}」一张表");
    // 这一处在哪张表上：认得出的写表名
    let on = |sheet: &str| {
        if matches_sheet(sheet) {
            name.to_string()
        } else {
            sheet.trim().to_string()
        }
    };
    for (k, delete) in request.delete_rows.iter().enumerate() {
        let item = |at: String| Item::new("delete_rows", k, Kind::Rows, &on(&delete.sheet), at);
        if delete.rows.is_empty() {
            result.reject(item(String::new()), "没有指定要删除的 CSV 行");
        }
        if !matches_sheet(&delete.sheet) {
            result.reject(item(String::new()), no_sheet(&delete.sheet));
            continue;
        }
        for &row in &delete.rows {
            if let Some(cancel) = open.cancel {
                cancel.check()?;
            }
            if !(1..=MAX_ROW).contains(&row) {
                result.reject(item(row.to_string()), format!("没有第 {row} 行"));
            } else if !deletions.insert(row) {
                result.reject(item(row.to_string()), format!("第 {row} 行重复删除"));
            } else {
                origin.insert(("delete_rows", row, 0), k);
            }
        }
    }
    let writable = |value: &str| !value.contains('\0') && layout.encode(value).is_some();
    for (k, change) in request.changes.iter().enumerate() {
        if let Some(cancel) = open.cancel {
            cancel.check()?;
        }
        let cell = change.cell.trim().to_ascii_uppercase();
        let at = if parse_cell(&cell).is_some() {
            cell
        } else {
            change.cell.clone()
        };
        let item = Item::new("changes", k, Kind::Cell, &on(&change.sheet), at)
            .after(change.value.trim_end());
        if !matches_sheet(&change.sheet) {
            result.reject(item, no_sheet(&change.sheet));
            continue;
        }
        let Some((col, row)) = parse_cell(&change.cell) else {
            result.reject(
                item,
                format!("「{}」不是格子的位置（写 B3 这样的）", change.cell),
            );
            continue;
        };
        if deletions.contains(&row) {
            result.reject(item, format!("{} 所在行同时被删除", change.cell));
        } else if !writable(&change.value) {
            result.reject(
                item,
                unwritable(format!("{} 的新值里", change.cell), encoding_name),
            );
        } else if changes
            .entry(row)
            .or_default()
            .insert(col as usize - 1, &change.value)
            .is_some()
        {
            result.reject(item, format!("{} 重复修改", change.cell));
        } else {
            origin.insert(("changes", row, col - 1), k);
        }
    }
    let mut added_count = 0;
    for (k, add) in request.add_rows.iter().enumerate() {
        if let Some(cancel) = open.cancel {
            cancel.check()?;
        }
        let item = Item::new(
            "add_rows",
            k,
            Kind::Rows,
            &on(&add.sheet),
            add.after.to_string(),
        );
        if !matches_sheet(&add.sheet) {
            result.reject(item, no_sheet(&add.sheet));
        } else if add.after > MAX_ROW {
            result.reject(item, format!("没有第 {} 行", add.after));
        } else if add.rows.iter().any(|row| row.len() > MAX_COL as usize) {
            result.reject(
                item,
                format!("第 {} 行后的新行超过 Excel 的 {MAX_COL} 列上限", add.after),
            );
        } else if !add.rows.iter().flatten().all(|value| writable(value)) {
            result.reject(
                item,
                unwritable(format!("第 {} 行后的新行里", add.after), encoding_name),
            );
        } else if add.rows.is_empty() {
            result.reject(item, format!("第 {} 行后没有要加的行", add.after));
        } else if additions.insert(add.after, add.rows.as_slice()).is_some() {
            result.reject(item, format!("第 {} 行后重复加行", add.after));
        } else {
            added_count += add.rows.len();
            origin.insert(("add_rows", add.after, 0), k);
        }
    }
    let mut cols = Cols {
        adds: vec![],
        gone: BTreeSet::new(),
    };
    let letters = |text: &str| -> std::result::Result<u32, String> {
        let text = text.trim();
        crate::addr::col_number(&text.to_ascii_uppercase())
            .ok_or_else(|| format!("「{text}」不是列字母（写 D 这样的）"))
    };
    for (k, delete) in request.delete_cols.iter().enumerate() {
        let item = |at: &str| {
            let upper = at.trim().to_ascii_uppercase();
            let at = if letters(&upper).is_ok() {
                upper
            } else {
                at.to_string()
            };
            Item::new("delete_cols", k, Kind::Cols, &on(&delete.sheet), at)
        };
        if delete.cols.is_empty() {
            result.reject(item(""), "没有指定要删除的 CSV 列");
        }
        if !matches_sheet(&delete.sheet) {
            result.reject(item(""), no_sheet(&delete.sheet));
            continue;
        }
        for col in &delete.cols {
            match letters(col) {
                Err(reason) => result.reject(item(col), reason),
                Ok(n) if !cols.gone.insert(n) => {
                    result.reject(item(col), format!("{} 列重复删除", col_name(n)))
                }
                Ok(n) => {
                    origin.insert(("delete_cols", n, 0), k);
                }
            }
        }
    }
    for (k, add) in request.add_cols.iter().enumerate() {
        if let Some(cancel) = open.cancel {
            cancel.check()?;
        }
        let after = if add.after.trim().is_empty() {
            Ok(0)
        } else {
            letters(&add.after)
        };
        let (place, at) = match &after {
            Ok(0) => ("A 列前".to_string(), String::new()),
            Ok(n) => (format!("{} 列后", col_name(*n)), col_name(*n)),
            Err(_) => (String::new(), add.after.clone()),
        };
        let tallest = add.cols.iter().map(Vec::len).max().unwrap_or(0);
        let item = Item::new("add_cols", k, Kind::Cols, &on(&add.sheet), at);
        if !matches_sheet(&add.sheet) {
            result.reject(item, no_sheet(&add.sheet));
        } else if let Err(reason) = after {
            result.reject(item, reason);
        } else if add.cols.is_empty() {
            result.reject(item, format!("{place}没有要加的列"));
        } else if !(1..=MAX_ROW).contains(&add.from_row)
            || tallest > (MAX_ROW - add.from_row.min(MAX_ROW) + 1) as usize
        {
            result.reject(item, format!("{place}的新列超过 Excel 的 {MAX_ROW} 行上限"));
        } else if !add.cols.iter().flatten().all(|value| writable(value)) {
            result.reject(item, unwritable(format!("{place}的新列里"), encoding_name));
        } else if let Ok(after) = after {
            if cols.adds.iter().any(|(a, _, _)| *a == after) {
                result.reject(item, format!("{place}重复加列"));
            } else {
                cols.adds.push((after, add.from_row, add.cols.as_slice()));
                origin.insert(("add_cols", after, 0), k);
            }
        }
    }
    cols.adds.sort_by_key(|(after, _, _)| *after);
    if !cols.is_empty() {
        for (k, change) in request.changes.iter().enumerate() {
            if let Some((col, _)) = parse_cell(&change.cell)
                && cols.gone.contains(&col)
            {
                let cell = change.cell.trim().to_ascii_uppercase();
                result.reject(
                    Item::new("changes", k, Kind::Cell, &on(&change.sheet), cell),
                    format!("{} 所在列同时被删除", change.cell),
                );
            }
        }
    }
    // 同一张表两个方向都动（`docs/decisions.md`「改与建」）：新行的值照改之前的列排，落在要删的列上的拒绝；新列的值落在要删的行上的也拒绝。
    for (k, add) in request.add_rows.iter().enumerate() {
        for (j, row) in add.rows.iter().enumerate() {
            for (c, v) in row.iter().enumerate() {
                let col = c as u32 + 1;
                if v.trim().is_empty() || !cols.gone.contains(&col) {
                    continue;
                }
                let place = if add.after == 0 {
                    "第 1 行前加的行".to_string()
                } else {
                    format!("第 {} 行后加的行", add.after)
                };
                let nth = if add.rows.len() > 1 {
                    format!("第 {} 行的", j + 1)
                } else {
                    String::new()
                };
                result.reject(
                    Item::new(
                        "add_rows",
                        k,
                        Kind::Rows,
                        &on(&add.sheet),
                        add.after.to_string(),
                    ),
                    format!(
                        "表「{name}」{place}：{nth}第 {} 个值「{}」落在这一批要删的 {} 列",
                        c + 1,
                        v.trim(),
                        col_name(col)
                    ),
                );
            }
        }
    }
    for (k, add) in request.add_cols.iter().enumerate() {
        for (j, column) in add.cols.iter().enumerate() {
            for (r, v) in column.iter().enumerate() {
                let row = add.from_row + r as u32;
                if v.trim().is_empty() || !deletions.contains(&row) {
                    continue;
                }
                let after = letters(&add.after).unwrap_or(0);
                let place = if after == 0 {
                    "A 列前加的列".to_string()
                } else {
                    format!("{} 列后加的列", col_name(after))
                };
                let nth = if add.cols.len() > 1 {
                    format!("第 {} 列的", j + 1)
                } else {
                    String::new()
                };
                let at = if after == 0 {
                    String::new()
                } else {
                    col_name(after)
                };
                result.reject(
                    Item::new("add_cols", k, Kind::Cols, &on(&add.sheet), at),
                    format!(
                        "表「{name}」{place}：{nth}值「{}」落在这一批要删的第 {row} 行",
                        v.trim()
                    ),
                );
            }
        }
    }
    for &(row, idx, ref value, k) in replaced {
        let cell = cell_name(idx as u32 + 1, row);
        let mut refuse = |line: String| result.refuse("replace", k, Some(&cell), line);
        if deletions.contains(&row) {
            refuse(format!("{cell} 所在行同时被删除"));
        } else if cols.gone.contains(&(idx as u32 + 1)) {
            refuse(format!("{cell} 所在列同时被删除"));
        } else if !writable(value) {
            refuse(unwritable(format!("{cell} 换完的字里"), encoding_name));
        } else if changes
            .entry(row)
            .or_default()
            .insert(idx, value.as_str())
            .is_some()
        {
            refuse(format!(
                "{cell}：set_cell 和 replace 点到同一格，一批里一格只能改一次，请分两批提交"
            ));
        }
    }
    let quiet = replaced.iter().map(|&(r, i, _, _)| (r, i)).collect();
    Ok(Plan {
        origin,
        sheet: name.to_string(),
        changes,
        quiet,
        deletions,
        additions,
        added_count,
        cols,
    })
}

/// CSV 的查找替换（只改值，都是文字）：交回 (行, 第几格（从 0 数）, 换完的字, 第几项)，预览列前 50 格和一共几格。
fn replacements(
    request: &Edit,
    original: &Csv,
    name: &str,
    result: &mut Report,
) -> Vec<(u32, usize, String, usize)> {
    use crate::edit::ReplaceIn;
    let mut out = vec![];
    for (k, r) in request.replace.iter().enumerate() {
        let sheet = r.sheet.trim();
        let on = if sheet.is_empty() || sheet.to_lowercase() == name.to_lowercase() {
            name
        } else {
            sheet
        };
        let range = r.range.trim().to_ascii_uppercase();
        let whole = |result: &mut Report, line: String| {
            result.reject(
                Item::new("replace", k, Kind::Range, on, r.range.trim()),
                line,
            )
        };
        if !sheet.is_empty() && sheet.to_lowercase() != name.to_lowercase() {
            whole(
                result,
                format!("没有表「{sheet}」，这份 CSV 只有「{name}」一张表"),
            );
            continue;
        }
        if r.find.is_empty() {
            whole(result, "find 不能是空的".into());
            continue;
        }
        if r.within == ReplaceIn::Formulas {
            whole(result, "CSV、TSV 没有公式：within 写 values".into());
            continue;
        }
        let area = match r.range.trim() {
            "" => None,
            text => match crate::format::Target::parse(text) {
                Some(t) => Some(t.area()),
                None => {
                    whole(result, format!("「{text}」不是范围（写 A2:F200 这样的）"));
                    continue;
                }
            },
        };
        let (mut total, mut shown) = (0usize, 0usize);
        for (n, row) in original.rows().enumerate() {
            let num = n as u32 + 1;
            for (idx, text) in row.iter().enumerate() {
                if area.is_some_and(|a| !a.contains(idx as u32 + 1, num)) {
                    continue;
                }
                let Some(new) = crate::edit::ooxml::replaced_text(
                    text,
                    &r.find,
                    &r.with,
                    r.match_case,
                    r.whole_cell,
                ) else {
                    continue;
                };
                total += 1;
                if shown < 50 {
                    shown += 1;
                    let cell = cell_name(idx as u32 + 1, num);
                    let line = format!("{cell}：{} → {}", shown_text(text), shown_text(&new));
                    result.done(
                        Item::new("replace", k, Kind::Cell, name, cell)
                            .before(text.as_str())
                            .after(new.as_str()),
                        line,
                    );
                }
                out.push((num, idx, new, k));
            }
        }
        if total > crate::edit::ooxml::MAX_REPLACED {
            whole(
                result,
                format!(
                    "一处最多替换 {} 格，找到的超过了：缩小 range 分几批",
                    crate::edit::ooxml::MAX_REPLACED
                ),
            );
        }
        let line = format!("「{}」换成「{}」：一共替换 {total} 格", r.find, r.with);
        if total > shown {
            result.done(
                Item::new("replace", k, Kind::Range, name, range.clone())
                    .count((total - shown) as u64),
                format!("……另有 {} 格没列", total - shown),
            );
        }
        if total == 0 {
            result.done(Item::new("replace", k, Kind::Range, name, range), line);
            result.warn("replace", k, format!("没找到「{}」", r.find));
        } else {
            result.summary(line);
        }
    }
    out
}

fn shown_text(text: &str) -> String {
    if text.is_empty() {
        "（空）".into()
    } else {
        shown(text)
    }
}

/// 先切一遍原文件，量出它的样子；太宽、太长的拒绝，交 `None`。
fn measure(layout: &mut Layout<'_>, open: &Open<'_>, result: &mut Report) -> Result<Option<Shape>> {
    let mut row_count = 0;
    let mut widest = 0;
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
                result.reject_all(format!(
                    "CSV 第 {} 行超过 Excel 的 {MAX_COL} 列上限，改不了",
                    row_count + 1
                ));
                return Ok(None);
            }
        };
        row_count += 1;
        if row_count > MAX_ROW {
            result.reject_all(format!("CSV 超过 Excel 的 {MAX_ROW} 行上限，改不了"));
            return Ok(None);
        }
        widest = widest.max(row.fields.len());
        if first_ending.is_none() && row.end != row.next {
            first_ending = Some(row.end..row.next);
        }
        terminated = row.end != row.next;
    }
    Ok(Some(Shape {
        row_count,
        widest,
        first_ending,
        terminated,
    }))
}

/// 改动的行在原表里、改完不超过 Excel 的行列上限；不行的记成拒绝，交 `false`。
fn fits(plan: &Plan, shape: &Shape, result: &mut Report) -> bool {
    let Plan {
        changes,
        deletions,
        additions,
        added_count,
        cols,
        ..
    } = plan;
    let row_count = shape.row_count;
    let col_rows = cols.adds.iter().filter_map(|(_, from_row, new)| {
        let last = new
            .iter()
            .filter_map(|c| c.iter().rposition(|v| !v.is_empty()))
            .max()?;
        Some(from_row + last as u32)
    });
    for row in changes
        .keys()
        .chain(deletions.iter())
        .chain(additions.keys())
        .copied()
        .chain(col_rows)
    {
        if row > row_count {
            result.reject_all(format!("第 {row} 行超出原表范围（共 {row_count} 行）"));
        }
    }
    if result.is_rejected() {
        return false;
    }
    let new_cols: usize = cols.adds.iter().map(|(_, _, c)| c.len()).sum();
    if shape.widest.max(
        changes
            .values()
            .filter_map(|c| c.keys().max())
            .max()
            .map_or(0, |i| i + 1),
    ) + new_cols
        > MAX_COL as usize
    {
        result.reject_all(format!("改完后的 CSV 超过 Excel 的 {MAX_COL} 列上限"));
        return false;
    }
    if row_count as usize - deletions.len() + added_count > MAX_ROW as usize {
        result.reject_all(format!("改完后的 CSV 超过 Excel 的 {MAX_ROW} 行上限"));
        return false;
    }
    true
}

/// 逐条写字节：没改的记录、字段按原字节复制，改的、新加的按原编码写；预览一起写进 `result`。
#[allow(clippy::too_many_arguments)]
fn write(
    bytes: &[u8],
    bom: usize,
    layout: &mut Layout<'_>,
    info: &crate::csv::CsvInfo,
    plan: &Plan,
    shape: &Shape,
    original: &Csv,
    open: &Open<'_>,
    result: &mut Report,
) -> Result<Vec<u8>> {
    let too_large = || Error::too_large(open.limits.max_file);
    let Plan {
        changes,
        deletions,
        additions,
        cols,
        ..
    } = plan;
    let encoding = layout.encoding;
    let default_newline = match info.newline {
        Some(Newline::Crlf) => "\r\n",
        Some(Newline::Cr) => "\r",
        _ => "\n",
    };
    let fallback_ending = layout.encode(default_newline).ok_or(Error::VerifyFailed)?;
    let separator = layout
        .encode(&info.delimiter.to_string())
        .ok_or(Error::VerifyFailed)?;
    let empty_field = layout.encode("\"\"").ok_or(Error::VerifyFailed)?;
    let mut ending = shape
        .first_ending
        .clone()
        .map_or(fallback_ending.as_slice(), |span| &bytes[span]);
    let mut output = bytes[..bom].to_vec();
    // 最后写出的一条：在 output 里的起点、内容的终点（不含换行）；它后面有没有换行。
    let mut last: Option<(usize, usize)> = None;
    let mut open_end = false;
    let mut old_rows = original.rows();
    // 要删的列原来的字，写进预览。
    let mut gone_text: BTreeMap<u32, Vec<String>> =
        cols.gone.iter().map(|&c| (c, vec![])).collect();
    for row_num in 0..=shape.row_count {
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
                let text = row_text(&old);
                result.done(
                    plan.item("delete_rows", row_num, 0, Kind::Rows, row_num.to_string())
                        .before(text.as_str()),
                    format!("第 {row_num} 行：删除 {text}"),
                );
            } else {
                let start = output.len();
                let newline = encoding.decode_without_bom_handling(ending).0;
                let row = Row {
                    bytes,
                    layout,
                    record,
                    old: &old,
                    num: row_num,
                    newline: &newline,
                    separator: &separator,
                    plan,
                };
                if !cols.is_empty() {
                    row.with_cols(
                        changes.get(&row_num),
                        cols,
                        &mut gone_text,
                        &mut output,
                        result,
                    )?;
                } else if let Some(row_changes) = changes.get(&row_num) {
                    row.with_changes(row_changes, &mut output, result)?;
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
                let text = row_text(row);
                result.done(
                    plan.item("add_rows", row_num, 0, Kind::Rows, row_num.to_string())
                        .after(text.as_str()),
                    format!("{place}：增加 {text}"),
                );
                if open_end {
                    output.extend_from_slice(ending);
                }
                let start = output.len();
                // 这批也增删列：新行的值照改之前的列排，换到增删列以后的位置，新列空着
                let row = &cols.spread(row);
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
    col_previews(plan, gone_text, result);
    if let Some((start, end)) = last {
        // 原文件末尾没有换行，新文件也不带。
        if shape.row_count > 0 && !shape.terminated && !open_end {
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
    Ok(output)
}

/// 正在写的一条原记录。
struct Row<'a> {
    bytes: &'a [u8],
    layout: &'a Layout<'a>,
    record: &'a Record,
    /// 原来读出来的各格。
    old: &'a [String],
    num: u32,
    newline: &'a str,
    separator: &'a [u8],
    plan: &'a Plan<'a>,
}

impl Row<'_> {
    /// 预览里的一处改格子。
    fn preview(&self, idx: usize, value: &str, result: &mut Report) -> String {
        let previous = self.old.get(idx).map_or("", String::as_str);
        if self.plan.quiet.contains(&(self.num, idx)) {
            return previous.to_string();
        }
        let cell = cell_name(idx as u32 + 1, self.num);
        let line = format!("{cell}：{} → {}", shown_text(previous), shown_text(value));
        result.done(
            self.plan
                .item("changes", self.num, idx as u32, Kind::Cell, cell)
                .before(previous)
                .after(value.trim_end()),
            line,
        );
        previous.to_string()
    }

    /// 这批有增删列：先改格子，再照增删列以后的格子排；一格没动的整条照原字节。
    fn with_cols(
        &self,
        row_changes: Option<&BTreeMap<usize, &str>>,
        cols: &Cols,
        gone_text: &mut BTreeMap<u32, Vec<String>>,
        output: &mut Vec<u8>,
        result: &mut Report,
    ) -> Result<()> {
        let (bytes, layout, record, row_num) = (self.bytes, self.layout, self.record, self.num);
        let mut fields: Vec<Field> = record.fields.iter().cloned().map(Field::Raw).collect();
        for (&idx, &value) in row_changes.into_iter().flatten() {
            let previous = self.preview(idx, value, result);
            while fields.len() <= idx {
                fields.push(Field::Text("", false));
            }
            if previous != normalize_lines(value) {
                let quoted = record.fields.get(idx).is_some_and(|f| layout.quoted(f));
                fields[idx] = Field::Text(value, quoted);
            }
        }
        for (&col, text) in gone_text.iter_mut() {
            if let Some(v) = self.old.get(col as usize - 1).filter(|v| !v.is_empty()) {
                text.push(format!("{row_num}={}", shown(v)));
            }
        }
        let slots = cols.slots(row_num, fields.len());
        let untouched = slots.len() == record.fields.len()
            && slots.iter().enumerate().all(|(i, s)| *s == Slot::Old(i))
            && fields.iter().all(|f| matches!(f, Field::Raw(_)));
        if untouched {
            output.extend_from_slice(&bytes[record.start..record.end]);
            return Ok(());
        }
        for (n, slot) in slots.iter().enumerate() {
            if n > 0 {
                output.extend_from_slice(self.separator);
            }
            let (value, quoted) = match *slot {
                Slot::Old(i) => match &fields[i] {
                    Field::Raw(range) => {
                        output.extend_from_slice(&bytes[range.clone()]);
                        continue;
                    }
                    Field::Text(value, quoted) => (*value, *quoted),
                },
                Slot::Pad => continue,
                Slot::New(g, k) => {
                    let model = cols.adds[g].0.max(1) as usize - 1;
                    let quoted = record.fields.get(model).is_some_and(|f| layout.quoted(f));
                    (cols.value(row_num, g, k), quoted)
                }
            };
            output.extend(
                layout
                    .field(value, quoted, self.newline)
                    .ok_or(Error::VerifyFailed)?,
            );
        }
        Ok(())
    }

    /// 只改格子：改的格子换成新写的，别的字节照原样；超出原记录的格子在末尾补齐。
    fn with_changes(
        &self,
        row_changes: &BTreeMap<usize, &str>,
        output: &mut Vec<u8>,
        result: &mut Report,
    ) -> Result<()> {
        let (bytes, layout, record) = (self.bytes, self.layout, self.record);
        let mut copied = record.start;
        let mut width = self.old.len();
        for (&idx, &value) in row_changes {
            let previous = self.preview(idx, value, result);
            if let Some(field) = record.fields.get(idx) {
                output.extend_from_slice(&bytes[copied..field.start]);
                if previous == normalize_lines(value) {
                    output.extend_from_slice(&bytes[field.clone()]);
                } else {
                    output.extend(
                        layout
                            .field(value, layout.quoted(field), self.newline)
                            .ok_or(Error::VerifyFailed)?,
                    );
                }
                copied = field.end;
            } else {
                output.extend_from_slice(&bytes[copied..record.end]);
                for _ in width..=idx {
                    output.extend_from_slice(self.separator);
                }
                output.extend(
                    layout
                        .field(value, false, self.newline)
                        .ok_or(Error::VerifyFailed)?,
                );
                copied = record.end;
                width = idx + 1;
            }
        }
        output.extend_from_slice(&bytes[copied..record.end]);
        Ok(())
    }
}

/// 增删列的预览：加了哪几列、写了什么，删掉的列原来有什么。
fn col_previews(plan: &Plan, gone_text: BTreeMap<u32, Vec<String>>, result: &mut Report) {
    for (after, from_row, new) in &plan.cols.adds {
        let place = if *after == 0 {
            "A 列前".to_string()
        } else {
            format!("{} 列后", col_name(*after))
        };
        let text: Vec<String> = new
            .iter()
            .map(|col| {
                let cells: Vec<String> = col
                    .iter()
                    .enumerate()
                    .filter(|(_, v)| !v.is_empty())
                    .map(|(i, v)| format!("{}={}", from_row + i as u32, shown(v)))
                    .collect();
                if cells.is_empty() {
                    "（空列）".into()
                } else {
                    cells.join(" | ")
                }
            })
            .collect();
        let at = if *after == 0 {
            String::new()
        } else {
            col_name(*after)
        };
        let text = text.join("；");
        result.done(
            plan.item("add_cols", *after, 0, Kind::Cols, at)
                .after(text.as_str())
                .many(new.len() as u64),
            format!("{place}：增加 {} 列：{text}", new.len()),
        );
    }
    for (col, text) in gone_text {
        let text = if text.is_empty() {
            "（空列）".into()
        } else {
            text.join(" | ")
        };
        let before = if text == "（空列）" {
            String::new()
        } else {
            text.clone()
        };
        result.done(
            plan.item("delete_cols", col, 0, Kind::Cols, col_name(col))
                .before(before),
            format!("{} 列：删除 {text}", col_name(col)),
        );
    }
}

impl Plan<'_> {
    /// 预览的一处：照 `origin` 找它出自请求里的第几项。
    fn item(&self, op: &'static str, a: u32, b: u32, kind: Kind, at: String) -> Item {
        let index = self.origin.get(&(op, a, b)).copied().unwrap_or_default();
        Item::new(op, index, kind, &self.sheet, at)
    }
}

/// 核对：按原来认出的编码和分隔符读回（不重猜），逐条和「原记录 + 这批改动」比。
fn check_back(
    output: &[u8],
    original: &Csv,
    info: &crate::csv::CsvInfo,
    plan: &Plan,
    open: &Open<'_>,
) -> Result<()> {
    let Plan {
        changes,
        deletions,
        additions,
        cols,
        ..
    } = plan;
    if sniff(output, open.name) != Ok(Format::Csv) {
        return Err(Error::VerifyFailed);
    }
    let written = Csv::reopen(output, info).map_err(|_| Error::VerifyFailed)?;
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
            if !cols.is_empty() {
                let moved: Vec<String> = cols
                    .slots(row, expected.len())
                    .into_iter()
                    .map(|slot| match slot {
                        Slot::Old(i) => expected[i].clone(),
                        Slot::Pad => String::new(),
                        Slot::New(g, k) => normalize_lines(cols.value(row, g, k)),
                    })
                    .collect();
                expected = if moved.is_empty() {
                    vec![String::new()]
                } else {
                    moved
                };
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
                let row = cols.spread(row);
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
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::edit::{AddCols, AddRows, Change, DeleteCols, DeleteRows, Edit, edit};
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
            ..Edit::default()
        };
        let checked = edit(bytes, &open, &request).unwrap();
        assert!(checked.bytes.is_none());
        assert!(checked.rejected.is_empty());
        assert_eq!(checked.preview.len(), 3);
        // 预览照请求的先后：改格子、加行、删行
        assert!(checked.preview[0].contains("B4"));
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
    fn columns(after: &str, from_row: u32, values: &[&[&str]], gone: &[&str]) -> Edit {
        Edit {
            add_cols: if values.is_empty() {
                vec![]
            } else {
                vec![AddCols {
                    sheet: String::new(),
                    after: after.into(),
                    from_row,
                    cols: values
                        .iter()
                        .map(|c| c.iter().map(|v| v.to_string()).collect())
                        .collect(),
                }]
            },
            delete_cols: if gone.is_empty() {
                vec![]
            } else {
                vec![DeleteCols {
                    sheet: String::new(),
                    cols: gone.iter().map(|c| c.to_string()).collect(),
                }]
            },
            ..Edit::default()
        }
    }

    #[test]
    fn csv_columns_keep_untouched_fields_and_short_rows() {
        let open = Open::new("data.csv");
        let input = b"a,b,c\r\n1,\"x,y\", 3 \r\nshort\r\n";
        let mut request = columns("A", 1, &[&["n1", "n2"]], &["B"]);
        request.changes.push(Change {
            sheet: String::new(),
            cell: "C1".into(),
            value: "c2".into(),
        });
        let result = edit(input, &open, &request).unwrap();
        assert!(result.rejected.is_empty(), "{:?}", result.rejected);
        assert_eq!(
            result.preview,
            [
                "C1：c → c2",
                "A 列后：增加 1 列：1=n1 | 2=n2",
                "B 列：删除 1=b | 2=x,y",
            ]
        );
        // 没改的字段（带空格的 ` 3 `）原样；短行没有值的不补
        assert_eq!(result.bytes.unwrap(), b"a,n1,c2\r\n1,n2, 3 \r\nshort\r\n");
        // 插在末尾以外、这一行有值的才补空格子
        let result = edit(b"a,b\nc\n", &open, &columns("C", 2, &[&["x"]], &[])).unwrap();
        assert_eq!(result.bytes.unwrap(), b"a,b\nc,,,x\n");
        // 一行删光了是空行
        let result = edit(b"a,b\nc\n", &open, &columns("", 1, &[], &["A"])).unwrap();
        assert_eq!(result.bytes.unwrap(), b"b\n\n");
    }

    #[test]
    fn csv_column_before_a_follows_the_quotes_of_its_neighbour() {
        let open = Open::new("data.csv");
        let input = b"\"h1\";h2\nv1;v2\n";
        let result = edit(input, &open, &columns("", 2, &[&["new"]], &[])).unwrap();
        assert_eq!(result.preview, ["A 列前：增加 1 列：2=new"]);
        assert_eq!(result.bytes.unwrap(), b"\"\";\"h1\";h2\nnew;v1;v2\n");
    }

    #[test]
    fn tsv_columns_in_utf16() {
        let encode =
            |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
        let open = Open::new("data.tsv");
        let input = encode("\u{feff}甲\t乙\r丙\t丁");
        let result = edit(&input, &open, &columns("B", 1, &[&["x", "y\tz"]], &["A"])).unwrap();
        assert_eq!(result.bytes.unwrap(), encode("\u{feff}乙\tx\r丁\t\"y\tz\""));
    }

    #[test]
    fn csv_columns_are_refused_with_rows_or_outside_the_table() {
        let open = Open::new("data.csv");
        let input = b"a,b\n1,2\n";
        let refused = |request: &Edit| {
            let result = edit(input, &open, request).unwrap();
            assert!(result.bytes.is_none());
            result.rejected.join("\n")
        };
        // 同一张表既加列又删行：新列的值落在要删的行上拒绝（`docs/decisions.md`「改与建」）
        let mut request = columns("A", 1, &[&["x", "y"]], &[]);
        request.delete_rows.push(DeleteRows {
            sheet: String::new(),
            rows: vec![2],
        });
        assert_eq!(
            refused(&request),
            "表「data」A 列后加的列：值「y」落在这一批要删的第 2 行"
        );
        let mut request = columns("", 1, &[], &["B"]);
        request.changes.push(Change {
            sheet: String::new(),
            cell: "B2".into(),
            value: "9".into(),
        });
        assert!(refused(&request).contains("所在列同时被删除"));
        assert!(refused(&columns("A", 2, &[&["x", "y"]], &[])).contains("超出原表范围"));
        assert!(refused(&columns("1", 1, &[&["x"]], &[])).contains("不是列字母"));
        assert!(refused(&columns("", 1, &[], &["B", "b"])).contains("重复删除"));
        let mut gbk = Open::new("data.csv");
        gbk.encoding = Some("gbk");
        let result = edit(
            &GBK.encode("城市,说明\r\n北京,旧").0,
            &gbk,
            &columns("A", 1, &[&["😀"]], &[]),
        )
        .unwrap();
        assert!(
            result.rejected[0].contains("写不出的字"),
            "{:?}",
            result.rejected
        );
    }
}
