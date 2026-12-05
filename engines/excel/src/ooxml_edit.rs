//! OOXML 保真编辑。由 Pomelo Excel 工具箱移植，读取模型在 xlsx.rs。
use crate::addr::{Area, MAX_COL, MAX_ROW, col_name, parse_cell as parse_addr};
use crate::edit::{Edit, EditResult, NewSheet};
use crate::formula::{End, Ref, no_prefix, rewrite, translate, word_char};
use crate::value::{OFFSET_1904, civil_from_days};
use crate::xlsx::attr;
use crate::{Cancel, Error, Limits, Open};

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{Read, Write};

const WORKBOOK: &str = "xl/workbook.xml";
const WORKBOOK_RELS: &str = "xl/_rels/workbook.xml.rels";
const STYLES: &str = "xl/styles.xml";
const STRINGS: &str = "xl/sharedStrings.xml";
const CONTENT_TYPES: &str = "[Content_Types].xml";
const CALC_CHAIN: &str = "xl/calcChain.xml";
/// 普通日期和两位小数百分比的 numFmtId。
const FMT_DATE: u32 = 14;
const FMT_PERCENT: u32 = 10;
/// Excel 2010 以后加的函数：文件里要写成 `_xlfn.` 开头，否则 Excel 打开时显示 #NAME?。
const NEWER: &[&str] = &[
    "ACOT",
    "ACOTH",
    "AGGREGATE",
    "ARABIC",
    "BASE",
    "BETA.DIST",
    "BETA.INV",
    "BINOM.DIST",
    "BINOM.DIST.RANGE",
    "BINOM.INV",
    "BITAND",
    "BITLSHIFT",
    "BITOR",
    "BITRSHIFT",
    "BITXOR",
    "CEILING.MATH",
    "CEILING.PRECISE",
    "CHISQ.DIST",
    "CHISQ.DIST.RT",
    "CHISQ.INV",
    "CHISQ.INV.RT",
    "CHISQ.TEST",
    "COMBINA",
    "CONCAT",
    "CONFIDENCE.NORM",
    "CONFIDENCE.T",
    "COT",
    "COTH",
    "COVARIANCE.P",
    "COVARIANCE.S",
    "CSC",
    "CSCH",
    "DAYS",
    "DECIMAL",
    "ERF.PRECISE",
    "ERFC.PRECISE",
    "EXPON.DIST",
    "F.DIST",
    "F.DIST.RT",
    "F.INV",
    "F.INV.RT",
    "F.TEST",
    "FLOOR.MATH",
    "FLOOR.PRECISE",
    "FORECAST.LINEAR",
    "FORMULATEXT",
    "GAMMA",
    "GAMMA.DIST",
    "GAMMA.INV",
    "GAMMALN.PRECISE",
    "GAUSS",
    "HYPGEOM.DIST",
    "IFNA",
    "IFS",
    "IMCOSH",
    "IMCOT",
    "IMCSC",
    "IMCSCH",
    "IMSEC",
    "IMSECH",
    "IMSINH",
    "IMTAN",
    "ISFORMULA",
    "ISOWEEKNUM",
    "LOGNORM.DIST",
    "LOGNORM.INV",
    "MAXIFS",
    "MINIFS",
    "MODE.MULT",
    "MODE.SNGL",
    "MUNIT",
    "NEGBINOM.DIST",
    "NETWORKDAYS.INTL",
    "NORM.DIST",
    "NORM.INV",
    "NORM.S.DIST",
    "NORM.S.INV",
    "NUMBERVALUE",
    "PDURATION",
    "PERCENTILE.EXC",
    "PERCENTILE.INC",
    "PERCENTRANK.EXC",
    "PERCENTRANK.INC",
    "PERMUTATIONA",
    "PHI",
    "POISSON.DIST",
    "QUARTILE.EXC",
    "QUARTILE.INC",
    "RANK.AVG",
    "RANK.EQ",
    "RRI",
    "SEC",
    "SECH",
    "SHEET",
    "SHEETS",
    "SKEW.P",
    "STDEV.P",
    "STDEV.S",
    "SWITCH",
    "T.DIST",
    "T.DIST.2T",
    "T.DIST.RT",
    "T.INV",
    "T.INV.2T",
    "T.TEST",
    "TEXTJOIN",
    "UNICHAR",
    "UNICODE",
    "VAR.P",
    "VAR.S",
    "WEIBULL.DIST",
    "WORKDAY.INTL",
    "XLOOKUP",
    "XMATCH",
    "XOR",
    "Z.TEST",
];
/// 会溢出到好几格、或要给参数名另加前缀的函数：写不了，拒绝。
const SPILLING: &[&str] = &[
    "FILTER",
    "SORT",
    "SORTBY",
    "UNIQUE",
    "SEQUENCE",
    "RANDARRAY",
    "LAMBDA",
    "LET",
    "TEXTSPLIT",
    "VSTACK",
    "HSTACK",
    "TOCOL",
    "TOROW",
    "WRAPROWS",
    "WRAPCOLS",
    "TAKE",
    "DROP",
    "CHOOSECOLS",
    "CHOOSEROWS",
    "EXPAND",
    "MAP",
    "REDUCE",
    "SCAN",
    "MAKEARRAY",
    "BYROW",
    "BYCOL",
];

/// 内部的失败：拒绝原因（给模型看的一句话），或引擎错误（取消、太大、坏了）。
#[derive(Debug)]
enum Fail {
    Reject(String),
    Engine(Error),
}

impl From<String> for Fail {
    fn from(reason: String) -> Fail {
        Fail::Reject(reason)
    }
}

impl From<&str> for Fail {
    fn from(reason: &str) -> Fail {
        Fail::Reject(reason.into())
    }
}

impl From<Error> for Fail {
    fn from(e: Error) -> Fail {
        Fail::Engine(e)
    }
}

pub(crate) fn edit(bytes: &[u8], request: &Edit, open: &Open<'_>) -> crate::Result<EditResult> {
    let cancel = open.cancel;
    if let Some(cancel) = cancel {
        cancel.check()?;
    }
    let workbook = Workbook::read(bytes, open.limits.max_part, cancel);
    if let Some(cancel) = cancel {
        cancel.check()?;
    }
    let workbook = workbook?;
    let mut report = EditResult::default();
    for delete in &request.delete_rows {
        if delete.rows.is_empty() {
            report.rejected.push("没有指定要删除的工作表行".into());
        }
    }
    let mut ops = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut insertions = std::collections::HashSet::new();
    let plans = request
        .changes
        .iter()
        .map(|change| workbook.plan_cell(&change.sheet, &change.cell, &change.value))
        .chain(
            request
                .add_rows
                .iter()
                .map(|add| workbook.plan_add(&add.sheet, add.after, &add.rows)),
        )
        .chain(request.delete_rows.iter().flat_map(|delete| {
            delete
                .rows
                .iter()
                .map(|&row| workbook.plan_delete(&delete.sheet, row))
        }));
    for planned in plans {
        if let Some(cancel) = cancel {
            cancel.check()?;
        }
        let Planned {
            label,
            before,
            after,
            op,
        } = match planned {
            Ok(planned) => planned,
            Err(reason) => {
                report.rejected.push(reason);
                continue;
            }
        };
        if !seen.insert(label.clone()) {
            report.rejected.push(format!("{label} 重复操作"));
            continue;
        }
        if let Op::AddRows { sheet, after, .. } = &op {
            if !insertions.insert((sheet.clone(), *after)) {
                report
                    .rejected
                    .push(format!("{label} 与另一处插入使用同一位置"));
                continue;
            }
            for formula in workbook.ranges_ending_at(sheet, *after) {
                report.warnings.push(format!("{formula} 的范围会扩进新行"));
            }
        }
        report.preview.push(format!("{label}：{before} → {after}"));
        ops.push(op);
    }
    let deleted_rows: std::collections::HashSet<_> = ops
        .iter()
        .filter_map(|op| match op {
            Op::DeleteRow { sheet, row } => Some((sheet.as_str(), *row)),
            _ => None,
        })
        .collect();
    for op in &ops {
        if let Op::Cell { sheet, cell, .. } = op
            && let Some((_, row)) = parse_addr(cell)
            && deleted_rows.contains(&(sheet.as_str(), row))
        {
            report
                .rejected
                .push(format!("表「{sheet}」{cell} 所在行也在删除清单中"));
        }
    }
    if !report.rejected.is_empty() || ops.is_empty() {
        return Ok(report);
    }
    let output = apply_edits(bytes, workbook, &ops, open.limits.max_part, cancel);
    if let Some(cancel) = cancel {
        cancel.check()?;
    }
    match output {
        Ok(bytes) => report.bytes = Some(bytes),
        Err(Fail::Reject(reason)) => report.rejected.push(reason),
        Err(Fail::Engine(e)) => return Err(e),
    }
    Ok(report)
}

pub(crate) fn create(
    sheets: &[NewSheet],
    limits: &Limits,
    cancel: Option<&Cancel>,
) -> crate::Result<EditResult> {
    if let Some(cancel) = cancel {
        cancel.check()?;
    }
    let sheets = clean_sheets(sheets.to_vec());
    let output = new_xlsx(&sheets, limits, cancel);
    if let Some(cancel) = cancel {
        cancel.check()?;
    }
    match output {
        Ok(bytes) => {
            crate::verify::created(&bytes, &sheets, cancel)?;
            Ok(EditResult {
                preview: vec![preview(&sheets)],
                rejected: Vec::new(),
                warnings: Vec::new(),
                bytes: Some(bytes),
            })
        }
        Err(Fail::Reject(reason)) => Ok(EditResult {
            preview: Vec::new(),
            rejected: vec![reason],
            warnings: Vec::new(),
            bytes: None,
        }),
        Err(Fail::Engine(e)) => Err(e),
    }
}

fn check_cancel(cancel: Option<&Cancel>) -> Result<(), String> {
    if cancel.is_some_and(Cancel::is_cancelled) {
        return Err("操作已取消".into());
    }
    Ok(())
}

fn bad() -> String {
    "工作簿里有读不懂的 XML，不能这样改".into()
}

fn tail_bad(sheet: &str) -> String {
    format!("表「{sheet}」的条件格式、数据验证或超链接的范围认不出，不能增删行")
}

fn too_large(max: u64) -> Error {
    Error::TooLarge {
        limit_mb: max / (1024 * 1024),
    }
}

/// 解压一个部件，按真解压出来的字节数卡上限（ZIP 头里写的大小可能是假的）。
fn read_part(data: &[u8], name: &str, max: u64) -> crate::Result<Option<String>> {
    let damaged = Error::Damaged { part: "工作簿" };
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|_| damaged.clone())?;
    let f = match zip.by_name(name) {
        Ok(file) => file,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(_) => return Err(damaged),
    };
    if f.size() > max {
        return Err(too_large(max));
    }
    let mut bytes = Vec::new();
    crate::xlsx::Limited {
        inner: f,
        left: max,
    }
    .read_to_end(&mut bytes)
    .map_err(|e| {
        if crate::xlsx::is_too_large(&e) {
            too_large(max)
        } else {
            damaged.clone()
        }
    })?;
    String::from_utf8(bytes).map(Some).map_err(|_| damaged)
}

#[cfg(test)]
fn part(data: &[u8], name: &str) -> crate::Result<Option<String>> {
    read_part(data, name, Limits::default().max_part)
}

fn esc_attr(s: &str) -> String {
    esc(s).replace('"', "&quot;")
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// 文字里本来就有的 `_xHHHH_` 前面加 `_x005F`，免得 Excel 读成转义的字。
fn ooxml_escape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut last = 0;
    for (i, _) in s.match_indices("_x") {
        if b.len() >= i + 7 && b[i + 6] == b'_' && b[i + 2..i + 6].iter().all(u8::is_ascii_hexdigit)
        {
            out.push_str(&s[last..i]);
            out.push_str("_x005F");
            last = i;
        }
    }
    out.push_str(&s[last..]);
    out
}

fn unesc(s: &str) -> String {
    quick_xml::escape::unescape(s).map_or_else(|_| s.to_string(), |c| c.to_string())
}

/// 取共享或行内字符串的 `<t>`，略过注音。
fn t_text(xml: &str) -> String {
    let mut r = Reader::from_str(xml);
    let mut out = String::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if e.local_name().as_ref() == "t" => {
                let end = e.to_end().into_owned();
                if let Ok(span) = r.read_to_end(end.name()) {
                    out.push_str(&unesc(&xml[span.start as usize..span.end as usize]));
                }
            }
            Ok(Event::Start(e)) if e.local_name().as_ref() == "rPh" => {
                let end = e.to_end().into_owned();
                let _ = r.read_to_end(end.name());
            }
            Ok(Event::Eof) | Err(_) => return out,
            _ => {}
        }
    }
}

fn raw_attrs(e: &BytesStart, skip: &[&str]) -> String {
    let mut out = String::new();
    for a in e.attributes().flatten() {
        let key = a.key.as_ref().to_string();
        if !skip.contains(&key.as_str()) {
            out.push_str(&format!(" {key}=\"{}\"", a.value.replace('"', "&quot;")));
        }
    }
    out
}

/// 去掉 `raw_attrs` 写出的属性串里的几个属性（按本地名）。
fn without_keys(attrs: &str, keys: &[&str]) -> String {
    let mut out = String::new();
    let mut rest = attrs;
    while let Some(eq) = rest.find("=\"") {
        let Some(close) = rest[eq + 2..].find('"').map(|i| eq + 2 + i + 1) else {
            break;
        };
        let key = rest[..eq].trim();
        let local = key.rsplit(':').next().unwrap_or(key);
        if !keys.contains(&local) {
            out.push_str(&rest[..close]);
        }
        rest = &rest[close..];
    }
    out.push_str(rest);
    out
}

// 地址和公式引用

fn parse_range(s: &str) -> Option<(u32, u32, u32, u32)> {
    Area::parse(s).map(|a| (a.first_col, a.first_row, a.last_col, a.last_row))
}

/// 写入时的一步：在 `after` 后插 `count` 行，或一次删掉几行（行号从小到大、不重复）。
#[derive(Debug, Clone, Copy, PartialEq)]
enum Shift<'a> {
    Insert { after: u32, count: u32 },
    Delete(&'a [u32]),
}

impl Shift<'_> {
    fn one(self, row: u32) -> Option<u32> {
        match self {
            Shift::Insert { after, count } => Some(if row > after { row + count } else { row }),
            Shift::Delete(gone) => match gone.binary_search(&row) {
                Ok(_) => None,
                Err(below) => Some(row - below as u32),
            },
        }
    }

    /// 平移范围的两端，整段删光时返回空。停在最后一行（1048576）的范围照 Excel：末端留在最后一行。
    fn span(self, a: u32, b: u32) -> Option<(u32, u32)> {
        match self {
            Shift::Insert { .. } => Some((
                self.one(a)?,
                if b == MAX_ROW { MAX_ROW } else { self.one(b)? },
            )),
            Shift::Delete(gone) => {
                let x = a - gone.partition_point(|&d| d < a) as u32;
                let y = if b == MAX_ROW {
                    MAX_ROW
                } else {
                    b - gone.partition_point(|&d| d <= b) as u32
                };
                (y >= x).then_some((x, y))
            }
        }
    }
}

/// 平移公式对 `sheet` 行号的引用。`here` 是公式所在表。
fn shift_formula(formula: &str, here: &str, sheet: &str, m: Shift) -> Result<String, String> {
    let mut outside = false;
    rewrite(formula, &mut |named, r| {
        if !named.unwrap_or(here).eq_ignore_ascii_case(sheet) {
            return Ok(r.text());
        }
        let text = match r {
            Ref::One(e) => match m.one(e.row) {
                Some(row) if row > MAX_ROW => None,
                Some(row) => Some(Ref::One(End { row, ..e }).text()),
                None => Some("#REF!".into()),
            },
            Ref::Two(a, b) => match m.span(a.row.min(b.row), a.row.max(b.row)) {
                Some((x, y)) if x > MAX_ROW || y > MAX_ROW => None,
                Some((x, y)) => {
                    let (x, y) = if a.row <= b.row { (x, y) } else { (y, x) };
                    Some(Ref::Two(End { row: x, ..a }, End { row: y, ..b }).text())
                }
                None => Some("#REF!".into()),
            },
            Ref::Rows(a, b) => match m.span(a.0.min(b.0), a.0.max(b.0)) {
                Some((x, y)) if x > MAX_ROW || y > MAX_ROW => None,
                Some((x, y)) => {
                    let (x, y) = if a.0 <= b.0 { (x, y) } else { (y, x) };
                    Some(Ref::Rows((x, a.1), (y, b.1)).text())
                }
                None => Some("#REF!".into()),
            },
            Ref::Cols(..) => Some(r.text()),
        };
        text.ok_or_else(|| outside = true)
    })
    .map_err(|()| {
        if outside {
            "新增行会把引用移出 Excel 的行数上限".into()
        } else {
            "公式里有跨几张表的引用".into()
        }
    })
}

/// `target` 表上停在 `after` 行的范围要扩进新行吗。`here`、`row` 是公式所在的表和行；
/// 同一张表上，公式在范围里面（逐行累计）的不扩。
fn grows_into(formula: &str, here: &str, target: &str, row: u32, after: u32) -> bool {
    let mut hit = false;
    let _ = rewrite(formula, &mut |named, r| {
        if let Ref::Two(a, b) = r {
            hit |= ends_at(named, here, target, row, after, a.row, b.row);
        }
        Ok(r.text())
    });
    hit
}

fn ends_at(
    named: Option<&str>,
    here: &str,
    target: &str,
    row: u32,
    after: u32,
    a: u32,
    b: u32,
) -> bool {
    let (lo, hi) = (a.min(b), a.max(b));
    let same = here.eq_ignore_ascii_case(target);
    named.unwrap_or(here).eq_ignore_ascii_case(target)
        && hi == after
        && lo < after
        && (!same || row > after || row < lo)
}

/// 把合计类公式的范围扩进新增行（条件同 `grows_into`）。
fn grown_into(formula: &str, here: &str, target: &str, row: u32, after: u32, count: u32) -> String {
    rewrite(formula, &mut |named, r| {
        Ok(match r {
            Ref::Two(a, b) if ends_at(named, here, target, row, after, a.row, b.row) => {
                if a.row > b.row {
                    Ref::Two(
                        End {
                            row: after + count,
                            ..a
                        },
                        b,
                    )
                } else {
                    Ref::Two(
                        a,
                        End {
                            row: after + count,
                            ..b
                        },
                    )
                }
                .text()
            }
            r => r.text(),
        })
    })
    .unwrap_or_else(|_| formula.to_string())
}

/// 公式点到 `sheet` 了吗（认不出时按字面找表名，宁可多算）。
fn refers_to(formula: &str, sheet: &str) -> bool {
    let mut hit = false;
    let parsed = rewrite(formula, &mut |named, r| {
        hit |= named.is_some_and(|n| n.eq_ignore_ascii_case(sheet));
        Ok(r.text())
    });
    hit || (parsed.is_err() && formula.contains(sheet))
}

/// 检查公式是否直接引用自己。
fn names_itself(formula: &str, here: &str, col: u32, row: u32) -> bool {
    let mut hit = false;
    let _ = rewrite(formula, &mut |named, r| {
        if named.is_none_or(|n| n.eq_ignore_ascii_case(here)) {
            hit |= match r {
                Ref::One(e) => (e.col, e.row) == (col, row),
                Ref::Two(a, b) => {
                    col >= a.col.min(b.col)
                        && col <= a.col.max(b.col)
                        && row >= a.row.min(b.row)
                        && row <= a.row.max(b.row)
                }
                Ref::Rows(a, b) => row >= a.0.min(b.0) && row <= a.0.max(b.0),
                Ref::Cols(a, b) => col >= a.0.min(b.0) && col <= a.0.max(b.0),
            };
        }
        Ok(r.text())
    });
    hit
}

fn check_range_bounds(sqref: &str, m: Shift, sheet: &str) -> Result<(), String> {
    for piece in sqref.split_whitespace() {
        let (_, start, _, end) = parse_range(piece).ok_or_else(|| tail_bad(sheet))?;
        if m.span(start, end)
            .is_some_and(|(x, y)| x > MAX_ROW || y > MAX_ROW)
        {
            return Err("新增行会把范围移出 Excel 的行数上限".into());
        }
    }
    Ok(())
}

/// 平移以空白分隔的一组范围。任一范围全删时返回空。
fn moved_sqref(sqref: &str, m: Shift) -> Option<String> {
    let mut out = vec![];
    for piece in sqref.split_whitespace() {
        let (a, b) = piece
            .split_once(':')
            .map_or((piece, None), |(a, b)| (a, Some(b)));
        let (ca, ra) = parse_addr(a)?;
        match b {
            None => out.push(format!("{}{}", col_name(ca), m.one(ra)?)),
            Some(b) => {
                let (cb, rb) = parse_addr(b)?;
                let (x, y) = m.span(ra, rb)?;
                out.push(format!("{}{x}:{}{y}", col_name(ca), col_name(cb)));
            }
        }
    }
    Some(out.join(" "))
}

// 保留原始 XML 的编辑模型

#[derive(Debug, Clone, PartialEq)]
enum FKind {
    Normal,
    Shared,
    Array,
    Table,
}

#[derive(Debug, Clone)]
struct Formula {
    kind: FKind,
    /// 公式文字。共享公式的子格省略它。
    text: String,
    si: Option<u32>,
    reference: Option<String>,
    /// 其它属性保留原样。
    attrs: String,
}

#[derive(Debug, Clone)]
struct Cell {
    col: u32,
    s: Option<u32>,
    t: Option<String>,
    other: String,
    f: Option<Formula>,
    /// 原始的 `<v>` 与 `<is>`。
    v: Option<String>,
    is_raw: Option<String>,
    rest: String,
    /// 未改动时保留整格 XML。
    raw: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct Row {
    r: u32,
    /// 除行号和 spans 外的原始属性。
    attrs: String,
    cells: Vec<Cell>,
}

#[derive(Debug, Clone)]
struct Sheet {
    name: String,
    part: String,
    protected: bool,
    /// 原工作表元素的命名空间前缀。
    pfx: String,
    head: String,
    rows: Vec<Row>,
    tail: String,
    merged: Vec<(u32, u32, u32, u32)>,
    /// 禁止增删行的原因。
    fixed: Vec<&'static str>,
    /// 列样式的起止列和编号。
    cols: Vec<(u32, u32, u32)>,
    /// `extLst` 里的公式（新版的条件格式、数据验证），增删别的表时看它们点没点到。
    ext_formulas: Vec<String>,
    changed: bool,
}

#[derive(Debug, Clone, Default)]
struct Styles {
    /// 每个格子样式的 numFmtId 和原 XML。
    xfs: Vec<(u32, String)>,
    custom: HashMap<u32, String>,
    /// 原有样式数量。
    read: usize,
}

fn is_date_code(code: &str) -> bool {
    let mut plain = String::new();
    let mut chars = code.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                for x in chars.by_ref() {
                    if x == '"' {
                        break;
                    }
                }
            }
            '[' => {
                for x in chars.by_ref() {
                    if x == ']' {
                        break;
                    }
                }
            }
            '\\' => {
                chars.next();
            }
            c => plain.push(c.to_ascii_lowercase()),
        }
    }
    plain != "general" && plain.contains(['y', 'm', 'd', 'h', 's'])
}

impl Styles {
    fn parse(xml: &str) -> Result<Styles, String> {
        let mut out = Styles::default();
        let mut r = Reader::from_str(xml);
        let mut in_xfs = false;
        loop {
            let at = r.buffer_position() as usize;
            match r.read_event() {
                Ok(Event::Start(e)) if e.local_name().as_ref() == "cellXfs" => in_xfs = true,
                Ok(Event::End(e)) if e.local_name().as_ref() == "cellXfs" => in_xfs = false,
                Ok(Event::Empty(e)) if e.local_name().as_ref() == "numFmt" => {
                    if let (Some(id), Some(code)) = (
                        attr(&e, "numFmtId").and_then(|v| v.parse().ok()),
                        attr(&e, "formatCode"),
                    ) {
                        out.custom.insert(id, code);
                    }
                }
                Ok(Event::Empty(e)) if in_xfs && e.local_name().as_ref() == "xf" => {
                    let id = attr(&e, "numFmtId")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0);
                    out.xfs
                        .push((id, xml[at..r.buffer_position() as usize].to_string()));
                }
                Ok(Event::Start(e)) if in_xfs && e.local_name().as_ref() == "xf" => {
                    let id = attr(&e, "numFmtId")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0);
                    let end = e.to_end().into_owned();
                    r.read_to_end(end.name()).map_err(|_| bad())?;
                    out.xfs
                        .push((id, xml[at..r.buffer_position() as usize].to_string()));
                }
                Ok(Event::Eof) => break,
                Err(_) => return Err(bad()),
                _ => {}
            }
        }
        out.read = out.xfs.len();
        Ok(out)
    }
    fn fmt(&self, s: Option<u32>) -> u32 {
        self.xfs.get(s.unwrap_or(0) as usize).map_or(0, |x| x.0)
    }
    fn is_date(&self, s: Option<u32>) -> bool {
        let id = self.fmt(s);
        matches!(id, 14..=22 | 27..=36 | 45..=47 | 50..=58)
            || self.custom.get(&id).is_some_and(|c| is_date_code(c))
    }
    fn is_percent(&self, s: Option<u32>) -> bool {
        let id = self.fmt(s);
        matches!(id, 9 | 10) || self.custom.get(&id).is_some_and(|c| c.contains('%'))
    }
    /// 复制基础样式并替换数字格式，已有相同样式时直接复用。
    fn with_fmt(&mut self, base: Option<u32>, fmt: u32) -> Option<u32> {
        let xml = self.xfs.get(base.unwrap_or(0) as usize)?.1.clone();
        let mut r = Reader::from_str(xml.as_str());
        let Ok(Event::Start(e) | Event::Empty(e)) = r.read_event() else {
            return None;
        };
        let start_end = r.buffer_position() as usize;
        let attrs = raw_attrs(&e, &["numFmtId", "applyNumberFormat"]);
        let closes = xml[..start_end].ends_with("/>");
        let tag = e.name().as_ref().to_string();
        let new = format!(
            "<{tag} numFmtId=\"{fmt}\" applyNumberFormat=\"1\"{attrs}{}{}",
            if closes { "/>" } else { ">" },
            &xml[start_end..]
        );
        if let Some(i) = self.xfs.iter().position(|x| x.1 == new) {
            return Some(i as u32);
        }
        self.xfs.push((fmt, new));
        Some(self.xfs.len() as u32 - 1)
    }
}

/// 1970-01-01 到 Excel 日期原点的天数。包含 Excel 的 1900 闰年兼容行为。
const EPOCH_1900: i64 = -25_569;
const EPOCH_1904: i64 = -24_107;

fn serial_text(x: f64, date1904: bool) -> String {
    let day = x.floor() as i64;
    let secs = ((x - x.floor()) * 86_400.0).round() as i64;
    let (hh, mm, ss) = (secs / 3600, secs % 3600 / 60, secs % 60);
    let time = if ss != 0 {
        format!("{hh:02}:{mm:02}:{ss:02}")
    } else {
        format!("{hh:02}:{mm:02}")
    };
    if day == 0 {
        return time;
    }
    let (y, m, d) = civil_from_days(day + if date1904 { EPOCH_1904 } else { EPOCH_1900 });
    if secs == 0 {
        format!("{y}-{m:02}-{d:02}")
    } else {
        format!("{y}-{m:02}-{d:02} {time}")
    }
}

/// 将日期及可选时间换成 Excel 序号。Excel 显示不了的（1900-03-01 之前、1904 制的 1904 年之前）交 `None`。
fn parse_date(s: &str, date1904: bool) -> Option<f64> {
    let x = crate::value::parse_date(s)?;
    if date1904 {
        let x = x - OFFSET_1904;
        (x >= 0.0).then_some(x)
    } else {
        Some(x)
    }
}

fn number_text(raw: &str) -> String {
    match raw.parse::<f64>() {
        Ok(x) if raw.len() > 16 => {
            let r = (x * 1e10).round() / 1e10;
            r.to_string()
        }
        _ => raw.to_string(),
    }
}

fn plain_number(s: &str) -> Option<f64> {
    let digits = s.trim_start_matches(['-', '+']);
    let leading_zero = digits.len() > 1 && digits.starts_with('0') && !digits.starts_with("0.");
    if s.is_empty()
        || leading_zero
        || digits.chars().filter(char::is_ascii_digit).count() > 15
        || !digits.chars().all(|c| c.is_ascii_digit() || c == '.')
        || digits.is_empty()
    {
        return None;
    }
    s.parse::<f64>().ok().filter(|x| x.is_finite())
}

/// 公式里的引用、函数名写成大写（字符串、带引号的表名、方括号里的不动），移动和查自引用都认得。
fn in_capitals(text: &str) -> String {
    let (mut in_str, mut in_sheet, mut depth) = (false, false, 0u32);
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '"' if !in_sheet && depth == 0 => in_str = !in_str,
            '\'' if !in_str && depth == 0 => in_sheet = !in_sheet,
            '[' if !in_str && !in_sheet => depth += 1,
            ']' if !in_str && !in_sheet && depth > 0 => depth -= 1,
            _ => {}
        }
        if in_str || in_sheet || depth > 0 {
            out.push(c);
        } else {
            out.push(c.to_ascii_uppercase());
        }
    }
    for (upper, lower) in [
        ("_XLFN.", "_xlfn."),
        ("_XLWS.", "_xlws."),
        ("_XLUDF.", "_xludf."),
        ("_XLPM.", "_xlpm."),
    ] {
        if out.contains(upper) {
            out = out.replace(upper, lower);
        }
    }
    out
}

fn formula_for_file(text: &str) -> Result<String, String> {
    let (mut depth, mut quoted, mut sheet_quoted) = (0i32, false, false);
    for c in text.chars() {
        match c {
            '"' if !sheet_quoted => quoted = !quoted,
            '\'' if !quoted => sheet_quoted = !sheet_quoted,
            '(' if !quoted && !sheet_quoted => depth += 1,
            ')' if !quoted && !sheet_quoted => {
                depth -= 1;
                if depth < 0 {
                    return Err("公式的括号对不上".into());
                }
            }
            _ => {}
        }
    }
    if depth != 0 || quoted || sheet_quoted {
        return Err("公式的括号或引号对不上".into());
    }
    if text.trim().is_empty()
        || text
            .trim_end()
            .ends_with(['+', '-', '*', '/', '^', '&', '=', '<', '>', ','])
    {
        return Err("公式没写完".into());
    }
    let mut out = String::new();
    let chars: Vec<char> = in_capitals(text).chars().collect();
    let mut i = 0;
    let (mut in_str, mut in_sheet) = (false, false);
    while i < chars.len() {
        match chars[i] {
            '"' if !in_sheet => in_str = !in_str,
            '\'' if !in_str => in_sheet = !in_sheet,
            _ => {}
        }
        if !in_str
            && !in_sheet
            && chars[i].is_ascii_alphabetic()
            && (i == 0 || !word_char(chars[i - 1]))
        {
            let s = i;
            while i < chars.len() && word_char(chars[i]) {
                i += 1;
            }
            let word: String = chars[s..i].iter().collect();
            if chars.get(i) == Some(&'(') {
                if SPILLING.contains(&word.as_str()) {
                    return Err(format!(
                        "{word} 这种函数写不了（会占好几格或要另写参数名），换成普通公式"
                    ));
                }
                if NEWER.contains(&word.as_str()) {
                    out.push_str("_xlfn.");
                }
            }
            out.push_str(&word);
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    Ok(out)
}

fn parse_sheet(
    name: String,
    part_name: String,
    xml: &str,
    rels: Option<&str>,
    cancel: Option<&Cancel>,
) -> Result<Sheet, String> {
    let mut r = Reader::from_str(xml);
    let mut rows: Vec<Row> = vec![];
    let mut cols = vec![];
    let (head_end, pfx, self_closed) = loop {
        match r.read_event() {
            Ok(Event::Start(e)) if e.local_name().as_ref() == "sheetData" => {
                break (
                    r.buffer_position() as usize,
                    e.name().as_ref().trim_end_matches("sheetData").to_string(),
                    false,
                );
            }
            Ok(Event::Empty(e)) if e.local_name().as_ref() == "sheetData" => {
                break (
                    r.buffer_position() as usize,
                    e.name().as_ref().trim_end_matches("sheetData").to_string(),
                    true,
                );
            }
            Ok(Event::Empty(e)) if e.local_name().as_ref() == "col" => {
                let num = |k: &str| attr(&e, k).and_then(|v| v.parse::<u32>().ok());
                if let (Some(a), Some(b), Some(s)) = (num("min"), num("max"), num("style")) {
                    cols.push((a, b, s));
                }
            }
            Ok(Event::Eof) => return Err(bad()),
            Err(_) => return Err(bad()),
            _ => {}
        }
    };
    let mut tail_start = head_end;
    if !self_closed {
        loop {
            let at = r.buffer_position() as usize;
            match r.read_event().map_err(|_| bad())? {
                Event::Start(e) if e.local_name().as_ref() == "row" => {
                    check_cancel(cancel)?;
                    let row = row_of(&e, rows.last().map_or(0, |x: &Row| x.r))?;
                    rows.push(row);
                    let n = rows.len() - 1;
                    read_cells(&mut r, xml, &mut rows[n])?;
                }
                Event::Empty(e) if e.local_name().as_ref() == "row" => {
                    check_cancel(cancel)?;
                    let row = row_of(&e, rows.last().map_or(0, |x: &Row| x.r))?;
                    rows.push(row);
                }
                Event::End(e) if e.local_name().as_ref() == "sheetData" => {
                    tail_start = at;
                    break;
                }
                Event::Eof => return Err(bad()),
                _ => {}
            }
        }
    }
    let close = format!("</{pfx}sheetData>");
    let (head, tail) = if self_closed {
        let before = xml[..head_end].trim_end_matches("/>").trim_end();
        (format!("{before}>"), format!("{close}{}", &xml[head_end..]))
    } else {
        (xml[..head_end].to_string(), xml[tail_start..].to_string())
    };
    let mut merged = vec![];
    let mut protected = false;
    let mut fixed = vec![];
    let mut t = tail_reader(&tail);
    let mut closed = false;
    let (mut in_ext, mut ext_formulas) = (false, vec![]);
    loop {
        match t.read_event() {
            Ok(Event::Start(e)) if in_ext && e.local_name().as_ref() == "f" => {
                let end = e.to_end().into_owned();
                let span = t.read_to_end(end.name()).map_err(|_| bad())?;
                ext_formulas.push(unesc(&tail[span.start as usize..span.end as usize]));
            }
            Ok(Event::End(e)) if e.local_name().as_ref() == "extLst" => in_ext = false,
            Ok(Event::Empty(e) | Event::Start(e)) => match e.local_name().as_ref() {
                "mergeCell" => merged.extend(attr(&e, "ref").and_then(|v| parse_range(&v))),
                "sheetProtection" => {
                    protected = matches!(attr(&e, "sheet").as_deref(), Some("1" | "true"))
                }
                "drawing" => fixed.push("图表或图片"),
                "legacyDrawing" => fixed.push("批注"),
                "tableParts" => fixed.push("表格对象"),
                "extLst" => {
                    in_ext = true;
                    fixed.push("扩展的条件格式")
                }
                _ => {}
            },
            Ok(Event::End(end)) if end.local_name().as_ref() == "worksheet" => closed = true,
            Ok(Event::Eof) => break,
            Err(_) => return Err(bad()),
            _ => {}
        }
    }
    if !closed {
        return Err(bad());
    }
    if rels.is_some_and(|x| x.contains("relationships/pivotTable")) {
        fixed.push("数据透视表");
    }
    if rels.is_some_and(|x| x.contains("relationships/comments")) && !fixed.contains(&"批注") {
        fixed.push("批注");
    }
    Ok(Sheet {
        name,
        part: part_name,
        protected,
        pfx,
        head,
        rows,
        tail,
        merged,
        fixed,
        cols,
        ext_formulas,
        changed: false,
    })
}

fn row_of(e: &BytesStart, last: u32) -> Result<Row, String> {
    let r = match attr(e, "r") {
        Some(r) => r.parse::<u32>().map_err(|_| bad())?,
        None => last + 1,
    };
    if r <= last || r > MAX_ROW {
        return Err(bad());
    }
    Ok(Row {
        r,
        attrs: raw_attrs(e, &["r", "spans"]),
        cells: vec![],
    })
}

fn read_cells(r: &mut Reader<&[u8]>, xml: &str, row: &mut Row) -> Result<(), String> {
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event().map_err(|_| bad())? {
            Event::Start(e) if e.local_name().as_ref() == "c" => {
                let mut c = cell_of(&e, row)?;
                read_children(r, xml, &mut c)?;
                c.raw = Some(xml[at..r.buffer_position() as usize].to_string());
                row.cells.push(c);
            }
            Event::Empty(e) if e.local_name().as_ref() == "c" => {
                let mut c = cell_of(&e, row)?;
                c.raw = Some(xml[at..r.buffer_position() as usize].to_string());
                row.cells.push(c);
            }
            Event::End(e) if e.local_name().as_ref() == "row" => return Ok(()),
            Event::Eof => return Err(bad()),
            _ => {}
        }
    }
}

fn cell_of(e: &BytesStart, row: &Row) -> Result<Cell, String> {
    let last = row.cells.last().map_or(0, |c| c.col);
    let col = match attr(e, "r") {
        Some(address) => {
            let (col, number) = parse_addr(&address).ok_or_else(bad)?;
            if number != row.r {
                return Err(bad());
            }
            col
        }
        None => last + 1,
    };
    if col <= last || col > MAX_COL {
        return Err(bad());
    }
    Ok(Cell {
        col,
        s: attr(e, "s").and_then(|v| v.parse().ok()),
        t: attr(e, "t"),
        other: raw_attrs(e, &["r", "s", "t"]),
        f: None,
        v: None,
        is_raw: None,
        rest: String::new(),
        raw: None,
    })
}

fn read_children(r: &mut Reader<&[u8]>, xml: &str, c: &mut Cell) -> Result<(), String> {
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event().map_err(|_| bad())? {
            Event::Start(e) => {
                let end = e.to_end().into_owned();
                let name = e.local_name().as_ref().to_string();
                let f = (name == "f").then(|| formula_of(&e));
                let span = r.read_to_end(end.name()).map_err(|_| bad())?;
                let inner = &xml[span.start as usize..span.end as usize];
                match name.as_str() {
                    "f" => {
                        c.f = f.map(|mut x| {
                            x.text = unesc(inner);
                            x
                        })
                    }
                    "v" => c.v = Some(inner.to_string()),
                    "is" => c.is_raw = Some(inner.to_string()),
                    _ => c.rest.push_str(&xml[at..r.buffer_position() as usize]),
                }
            }
            Event::Empty(e) => match e.local_name().as_ref() {
                "f" => c.f = Some(formula_of(&e)),
                "v" => c.v = Some(String::new()),
                _ => c.rest.push_str(&xml[at..r.buffer_position() as usize]),
            },
            Event::End(e) if e.local_name().as_ref() == "c" => return Ok(()),
            Event::Eof => return Err(bad()),
            _ => {}
        }
    }
}

fn formula_of(e: &BytesStart) -> Formula {
    let kind = match attr(e, "t").as_deref() {
        Some("shared") => FKind::Shared,
        Some("array") => FKind::Array,
        Some("dataTable") => FKind::Table,
        _ => FKind::Normal,
    };
    Formula {
        kind,
        text: String::new(),
        si: attr(e, "si").and_then(|v| v.parse().ok()),
        reference: attr(e, "ref"),
        attrs: raw_attrs(e, &["t", "si", "ref"]),
    }
}

// 改动预览

/// 用改前的物理位置表示一次操作。
#[derive(Debug, Clone, PartialEq)]
enum Op {
    Cell {
        sheet: String,
        cell: String,
        value: String,
    },
    AddRows {
        sheet: String,
        after: u32,
        rows: Vec<Vec<String>>,
    },
    DeleteRow {
        sheet: String,
        row: u32,
    },
}

/// 预览中的改动和待执行操作。
#[derive(Debug, Clone, PartialEq)]
struct Planned {
    label: String,
    before: String,
    after: String,
    op: Op,
}

#[derive(Debug, Clone)]
struct Workbook {
    sheets: Vec<Sheet>,
    strings: Vec<String>,
    styles: Styles,
    has_styles: bool,
    date1904: bool,
    /// 图表部件里的 `c:f`：引用到哪张表，那张表就不能增删行。
    chart_formulas: Vec<String>,
    /// 透视缓存的来源表。
    pivot_sources: Vec<String>,
    cancel: Option<Cancel>,
    /// 删行的检查和行号无关，每张表算一次。
    delete_checked: RefCell<HashMap<usize, Result<(), String>>>,
}

/// 一段 XML 里所有叫 `local` 的元素的文字。
fn texts_of(xml: &str, local: &str) -> Result<Vec<String>, String> {
    let mut r = Reader::from_str(xml);
    let mut out = vec![];
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if e.local_name().as_ref() == local => {
                let end = e.to_end().into_owned();
                let span = r.read_to_end(end.name()).map_err(|_| bad())?;
                out.push(unesc(&xml[span.start as usize..span.end as usize]));
            }
            Ok(Event::Eof) => return Ok(out),
            Err(_) => return Err(bad()),
            _ => {}
        }
    }
}

impl Workbook {
    /// 打开要改的工作簿。每个部件按真解压的字节卡 `max_part`。
    fn read(data: &[u8], max_part: u64, cancel: Option<&Cancel>) -> crate::Result<Workbook> {
        Workbook::load(data, max_part, cancel).map_err(|fail| match fail {
            Fail::Engine(e) => e,
            Fail::Reject(_) if cancel.is_some_and(Cancel::is_cancelled) => Error::Cancelled,
            Fail::Reject(_) => Error::Damaged { part: "工作簿" },
        })
    }

    #[cfg(test)]
    fn open(data: &[u8], cancel: Option<&Cancel>) -> crate::Result<Workbook> {
        Workbook::read(data, Limits::default().max_part, cancel)
    }

    fn load(data: &[u8], max: u64, cancel: Option<&Cancel>) -> Result<Workbook, Fail> {
        let part = |name: &str| read_part(data, name, max);
        let workbook = part(WORKBOOK)?.ok_or_else(bad)?;
        let rels = part(WORKBOOK_RELS)?.ok_or_else(bad)?;
        let mut targets: HashMap<String, String> = HashMap::new();
        let mut r = Reader::from_str(rels.as_str());
        loop {
            match r.read_event() {
                Ok(Event::Empty(e) | Event::Start(e))
                    if e.local_name().as_ref() == "Relationship" =>
                {
                    if attr(&e, "Type").is_some_and(|kind| kind.ends_with("/worksheet"))
                        && attr(&e, "TargetMode").as_deref() != Some("External")
                        && let (Some(id), Some(target)) = (attr(&e, "Id"), attr(&e, "Target"))
                    {
                        targets.insert(
                            id,
                            target
                                .strip_prefix('/')
                                .map_or_else(|| format!("xl/{target}"), String::from),
                        );
                    }
                }
                Ok(Event::Eof) => break,
                Err(_) => return Err(bad().into()),
                _ => {}
            }
        }
        let (mut refs, mut date1904) = (vec![], false);
        let mut r = Reader::from_str(workbook.as_str());
        let mut closed = false;
        loop {
            match r.read_event() {
                Ok(Event::Empty(e) | Event::Start(e)) => match e.local_name().as_ref() {
                    "workbookPr" => {
                        date1904 = matches!(attr(&e, "date1904").as_deref(), Some("1" | "true"))
                    }
                    "sheet" => {
                        // attr 按局部名读取 r:id。
                        if let (Some(name), Some(target)) = (
                            attr(&e, "name"),
                            attr(&e, "id").and_then(|id| targets.get(&id).cloned()),
                        ) {
                            refs.push((name, target));
                        }
                    }
                    _ => {}
                },
                Ok(Event::End(end)) if end.local_name().as_ref() == "workbook" => closed = true,
                Ok(Event::Eof) => break,
                Err(_) => return Err(bad().into()),
                _ => {}
            }
        }
        if !closed || refs.is_empty() {
            return Err(bad().into());
        }
        let mut sheets = vec![];
        for (name, target) in refs {
            check_cancel(cancel)?;
            let xml = part(&target)?.ok_or_else(bad)?;
            let (dir, file) = target.rsplit_once('/').unwrap_or(("", &target));
            let rels = part(&format!("{dir}/_rels/{file}.rels"))?;
            sheets.push(parse_sheet(name, target, &xml, rels.as_deref(), cancel)?);
        }
        let strings = match part(STRINGS)? {
            Some(xml) => {
                let mut out = vec![];
                let mut r = Reader::from_str(xml.as_str());
                loop {
                    match r.read_event() {
                        Ok(Event::Start(e)) if e.local_name().as_ref() == "si" => {
                            let end = e.to_end().into_owned();
                            let span = r.read_to_end(end.name()).map_err(|_| bad())?;
                            out.push(t_text(&xml[span.start as usize..span.end as usize]));
                        }
                        Ok(Event::Empty(e)) if e.local_name().as_ref() == "si" => {
                            out.push(String::new())
                        }
                        Ok(Event::Eof) => break,
                        Err(_) => return Err(bad().into()),
                        _ => {}
                    }
                }
                out
            }
            None => vec![],
        };
        let styles_xml = part(STYLES)?;
        let styles = styles_xml
            .as_deref()
            .map(Styles::parse)
            .transpose()?
            .unwrap_or_default();
        let names: Vec<String> = zip::ZipArchive::new(std::io::Cursor::new(data))
            .map_err(|_| bad())?
            .file_names()
            .filter_map(|n| n.ok().map(|n| n.into_owned()))
            .collect();
        let (mut chart_formulas, mut pivot_sources) = (vec![], vec![]);
        for name in names {
            check_cancel(cancel)?;
            if name.starts_with("xl/charts/") && name.ends_with(".xml") && !name.contains("/_rels/")
            {
                chart_formulas.extend(texts_of(&part(&name)?.unwrap_or_default(), "f")?);
            } else if name.starts_with("xl/pivotCache/pivotCacheDefinition")
                && name.ends_with(".xml")
            {
                let xml = part(&name)?.unwrap_or_default();
                let mut r = Reader::from_str(xml.as_str());
                loop {
                    match r.read_event() {
                        Ok(Event::Empty(e) | Event::Start(e))
                            if e.local_name().as_ref() == "worksheetSource" =>
                        {
                            pivot_sources.extend(attr(&e, "sheet"));
                        }
                        Ok(Event::Eof) => break,
                        Err(_) => return Err(bad().into()),
                        _ => {}
                    }
                }
            }
        }
        Ok(Workbook {
            sheets,
            strings,
            styles,
            has_styles: styles_xml.is_some(),
            date1904,
            chart_formulas,
            pivot_sources,
            cancel: cancel.cloned(),
            delete_checked: RefCell::default(),
        })
    }

    fn sheet_index(&self, want: &str) -> Result<usize, String> {
        let want = want.trim();
        if want.is_empty() {
            return if self.sheets.len() == 1 {
                Ok(0)
            } else {
                Err(format!("sheet 写表名（有：{}）", self.sheet_names()))
            };
        }
        self.sheets
            .iter()
            .position(|s| s.name == want)
            .or_else(|| {
                self.sheets
                    .iter()
                    .position(|s| s.name.to_lowercase() == want.to_lowercase())
            })
            .ok_or_else(|| format!("没有叫「{want}」的表（有：{}）", self.sheet_names()))
    }

    fn sheet_names(&self) -> String {
        self.sheets
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>()
            .join("、")
    }

    /// 展开该格的共享公式。
    fn formula_text(&self, s: &Sheet, row: u32, c: &Cell) -> Option<String> {
        let f = c.f.as_ref()?;
        if f.kind == FKind::Shared && f.text.is_empty() {
            let si = f.si?;
            for r in &s.rows {
                for m in &r.cells {
                    if let Some(mf) = &m.f
                        && mf.kind == FKind::Shared
                        && mf.si == Some(si)
                        && !mf.text.is_empty()
                    {
                        return Some(translate(
                            &mf.text,
                            c.col as i64 - m.col as i64,
                            row as i64 - r.r as i64,
                        ));
                    }
                }
            }
            return None;
        }
        Some(f.text.clone())
    }

    /// 原有值的展示文字。
    fn value_text(&self, c: &Cell) -> String {
        let v = c.v.as_deref().unwrap_or("");
        match c.t.as_deref() {
            Some("s") => v
                .trim()
                .parse::<usize>()
                .ok()
                .and_then(|i| self.strings.get(i))
                .cloned()
                .unwrap_or_default(),
            Some("inlineStr") => c.is_raw.as_deref().map(t_text).unwrap_or_default(),
            Some("str") | Some("e") => unesc(v),
            Some("b") => {
                if v.trim() == "1" {
                    "TRUE".into()
                } else {
                    "FALSE".into()
                }
            }
            _ if v.is_empty() => String::new(),
            _ => match v.parse::<f64>() {
                Ok(x) if self.styles.is_date(c.s) => serial_text(x, self.date1904),
                Ok(x) if self.styles.is_percent(c.s) => format!("{}%", ((x * 1e8).round() / 1e6)),
                _ => number_text(v),
            },
        }
    }

    fn cell_text(&self, s: &Sheet, row: u32, c: &Cell) -> String {
        match self.formula_text(s, row, c) {
            Some(f) => {
                let v = self.value_text(c);
                let f = no_prefix(&f);
                if v.is_empty() {
                    format!("={f}")
                } else {
                    format!("={f}（结果 {v}）")
                }
            }
            None => self.value_text(c),
        }
    }

    #[cfg(test)]
    fn read_rows(
        &self,
        sheet: &str,
        from: u32,
        to: u32,
    ) -> Result<(String, String, Option<u32>), String> {
        let sheet = &self.sheets[self.sheet_index(sheet)?];
        let text = sheet
            .rows
            .iter()
            .filter(|r| (from..=to).contains(&r.r))
            .map(|r| {
                self.row_text(sheet, r)
                    .into_iter()
                    .map(|(col, text)| format!("{}={text}", col_name(col)))
                    .collect::<Vec<_>>()
                    .join(" | ")
            })
            .collect::<Vec<_>>()
            .join("\n");
        Ok((sheet.name.clone(), text, None))
    }

    fn row_text(&self, sheet: &Sheet, row: &Row) -> Vec<(u32, String)> {
        row.cells
            .iter()
            .map(|cell| (cell.col, self.cell_text(sheet, row.r, cell)))
            .filter(|(_, text)| !text.is_empty())
            .collect()
    }

    fn plan_cell(&self, sheet: &str, cell: &str, value: &str) -> Result<Planned, String> {
        let i = self.sheet_index(sheet)?;
        let s = &self.sheets[i];
        if s.protected {
            return Err(format!("表「{}」设了保护，不能改", s.name));
        }
        let (col, row) =
            parse_addr(cell).ok_or_else(|| format!("「{cell}」不是格子的位置（写 B3 这样的）"))?;
        let addr = format!("{}{row}", col_name(col));
        if let Some((a, b, _, _)) = s.merged.iter().find(|(a, b, c, d)| {
            col >= *a && col <= *c && row >= *b && row <= *d && (col, row) != (*a, *b)
        }) {
            return Err(format!(
                "{addr} 合并在别的格子里：改左上角的 {}{b}",
                col_name(*a)
            ));
        }
        let old = s
            .rows
            .iter()
            .find(|r| r.r == row)
            .and_then(|r| r.cells.iter().find(|c| c.col == col));
        if let Some(f) = old.and_then(|c| c.f.as_ref())
            && (f.kind == FKind::Array || f.kind == FKind::Table)
        {
            return Err(format!("{addr} 是数组公式，不能改"));
        }
        // 该格是否落在别的格子的数组公式范围内。
        for r in &s.rows {
            check_cancel(self.cancel.as_ref())?;
            for c in &r.cells {
                if let Some((a, b, e, d)) =
                    c.f.as_ref()
                        .filter(|f| f.kind == FKind::Array || f.kind == FKind::Table)
                        .and_then(|f| f.reference.as_deref())
                        .and_then(parse_range)
                    && col >= a
                    && col <= e
                    && row >= b
                    && row <= d
                {
                    return Err(format!(
                        "{addr} 在数组公式 {}{} 的范围里，不能改",
                        col_name(c.col),
                        r.r
                    ));
                }
            }
        }
        if let Some(f) = value.trim().strip_prefix('=') {
            let f = formula_for_file(f)?;
            if names_itself(&f, &s.name, col, row) {
                return Err(format!(
                    "公式用到了 {addr} 自己（循环引用）：行号照现在读到的写；加在合计这类范围最后一行后面的行，写入时范围会自己扩进来，不用改公式"
                ));
            }
        }
        let before = old.map(|c| self.cell_text(s, row, c)).unwrap_or_default();
        let after = value.trim_end().to_string();
        let label = format!("表「{}」{addr}", s.name);
        Ok(Planned {
            label,
            before,
            after: after.clone(),
            op: Op::Cell {
                sheet: s.name.clone(),
                cell: addr,
                value: after,
            },
        })
    }

    fn check_row_ops(&self, i: usize, m: Shift) -> Result<(), String> {
        let s = &self.sheets[i];
        if s.protected {
            return Err(format!("表「{}」设了保护，不能改", s.name));
        }
        if !s.fixed.is_empty() {
            return Err(format!(
                "表「{}」有{}，加行删行会错位：只能改格子",
                s.name,
                s.fixed.join("、")
            ));
        }
        if self.chart_formulas.iter().any(|f| refers_to(f, &s.name)) {
            return Err(format!(
                "有图表引用表「{}」，加行删行图表会错位：只能改格子",
                s.name
            ));
        }
        if self
            .pivot_sources
            .iter()
            .any(|p| p.eq_ignore_ascii_case(&s.name))
        {
            return Err(format!(
                "有数据透视表以表「{}」为数据源，加行删行会错位：只能改格子",
                s.name
            ));
        }
        if let Some(other) = self
            .sheets
            .iter()
            .find(|o| o.name != s.name && o.ext_formulas.iter().any(|f| refers_to(f, &s.name)))
        {
            return Err(format!(
                "表「{}」的扩展条件格式或数据验证引用了表「{}」，加行删行会错位：只能改格子",
                other.name, s.name
            ));
        }
        // 检查引用该表的公式能否平移。
        for other in &self.sheets {
            for r in &other.rows {
                check_cancel(self.cancel.as_ref())?;
                for c in &r.cells {
                    if let Some(text) =
                        c.f.as_ref()
                            .map(|f| f.text.as_str())
                            .filter(|t| !t.is_empty())
                    {
                        shift_formula(text, &other.name, &s.name, m).map_err(|e| {
                            format!(
                                "表「{}」{}{}：{e}，加行删行算不对",
                                other.name,
                                col_name(c.col),
                                r.r
                            )
                        })?;
                    }
                }
            }
        }
        Ok(())
    }

    fn plan_add(&self, sheet: &str, after: u32, rows: &[Vec<String>]) -> Result<Planned, String> {
        let i = self.sheet_index(sheet)?;
        let s = &self.sheets[i];
        if rows.is_empty() || rows.iter().all(|r| r.iter().all(|v| v.trim().is_empty())) {
            return Err("要加的行是空的".into());
        }
        if rows.len() > MAX_ROW as usize || after > MAX_ROW - rows.len() as u32 {
            return Err("超出了 Excel 的行数".into());
        }
        if rows.iter().any(|row| row.len() > MAX_COL as usize) {
            return Err("超出了 Excel 的列数".into());
        }
        self.check_row_ops(
            i,
            Shift::Insert {
                after,
                count: rows.len() as u32,
            },
        )?;
        if let Some((a, b, c, d)) = s
            .merged
            .iter()
            .find(|(_, b, _, d)| after >= *b && after < *d)
        {
            return Err(format!(
                "第 {after} 行在合并的 {}{b}:{}{d} 中间，不能在这里加行",
                col_name(*a),
                col_name(*c)
            ));
        }
        for v in rows.iter().flatten() {
            if let Some(f) = v.trim().strip_prefix('=') {
                formula_for_file(f)?;
            }
        }
        let text = rows
            .iter()
            .map(|r| r.iter().map(|v| v.trim()).collect::<Vec<_>>().join(" | "))
            .collect::<Vec<_>>()
            .join("\n");
        let label = format!("表「{}」第 {after} 行后加 {} 行", s.name, rows.len());
        Ok(Planned {
            label,
            before: String::new(),
            after: text,
            op: Op::AddRows {
                sheet: s.name.clone(),
                after,
                rows: rows.to_vec(),
            },
        })
    }

    /// 在 `sheet` 的第 `row` 行后加行时会扩进新行的范围（所有表上的），写成「表「…」B6（=…）」。
    fn ranges_ending_at(&self, sheet: &str, row: u32) -> Vec<String> {
        let Ok(i) = self.sheet_index(sheet) else {
            return vec![];
        };
        let target = &self.sheets[i].name;
        let mut out = vec![];
        for s in &self.sheets {
            for r in &s.rows {
                if check_cancel(self.cancel.as_ref()).is_err() {
                    return out;
                }
                for c in &r.cells {
                    let Some(f) = self.formula_text(s, r.r, c) else {
                        continue;
                    };
                    if grows_into(&f, &s.name, target, r.r, row) {
                        out.push(format!(
                            "表「{}」{}{}（={}）",
                            s.name,
                            col_name(c.col),
                            r.r,
                            no_prefix(&f)
                        ));
                    }
                }
            }
        }
        out
    }

    fn plan_delete(&self, sheet: &str, row: u32) -> Result<Planned, String> {
        let i = self.sheet_index(sheet)?;
        let s = &self.sheets[i];
        if !(1..=MAX_ROW).contains(&row) {
            return Err(format!("表「{}」没有第 {row} 行", s.name));
        }
        let checked = self.delete_checked.borrow().get(&i).cloned();
        let checked = checked.unwrap_or_else(|| {
            let result = self.check_row_ops(i, Shift::Delete(&[row]));
            self.delete_checked.borrow_mut().insert(i, result.clone());
            result
        });
        checked?;
        if let Some((a, b, c, d)) = s.merged.iter().find(|(_, b, _, d)| row >= *b && row <= *d) {
            return Err(format!(
                "第 {row} 行有合并的格子（{}{b}:{}{d}），不能删",
                col_name(*a),
                col_name(*c)
            ));
        }
        if vanishes(&s.tail, Shift::Delete(&[row])) {
            return Err(format!("第 {row} 行有条件格式、数据验证或超链接，不能删"));
        }
        let before = s
            .rows
            .iter()
            .find(|r| r.r == row)
            .map(|found| {
                self.row_text(s, found)
                    .into_iter()
                    .map(|(c, t)| format!("{}={t}", col_name(c)))
                    .collect::<Vec<_>>()
                    .join(" | ")
            })
            .unwrap_or_default();
        Ok(Planned {
            label: format!("表「{}」删第 {row} 行", s.name),
            before,
            after: String::new(),
            op: Op::DeleteRow {
                sheet: s.name.clone(),
                row,
            },
        })
    }
}

// 写入

/// 按 Excel 类型识别的新值。
#[derive(Debug, Clone, PartialEq)]
enum Typed {
    Empty,
    Num(f64),
    Text(String),
    Bool(bool),
    Formula(String),
    Date(f64),
    Percent(f64),
}

/// 用原格子类型保留数字形的文字和日期格式。
fn typed(
    value: &str,
    old: Option<&str>,
    had_text: bool,
    had_date: bool,
    date1904: bool,
) -> Result<Typed, String> {
    let v = value.trim_end();
    if v.trim().is_empty() {
        return Ok(Typed::Empty);
    }
    if v.encode_utf16().count() > 32_767
        || v.chars().any(|c| {
            (c < ' ' && !matches!(c, '\t' | '\n' | '\r')) || matches!(c, '\u{fffe}' | '\u{ffff}')
        })
    {
        return Err("格子文字太长或含 XML 无法保存的字符".into());
    }
    if let Some(text) = v.strip_prefix('\'') {
        return Ok(Typed::Text(text.to_string()));
    }
    if let Some(f) = v.strip_prefix('=') {
        return Ok(Typed::Formula(formula_for_file(f.trim())?));
    }
    let code_like = had_text
        && old.is_some_and(|o| {
            o.parse::<f64>().is_ok() || o.chars().all(|c| c.is_ascii_digit() || c == '-')
        });
    if v == "TRUE" || v == "FALSE" {
        return Ok(if had_text {
            Typed::Text(v.into())
        } else {
            Typed::Bool(v == "TRUE")
        });
    }
    if let Some(x) = v.strip_suffix('%').and_then(plain_number) {
        return Ok(if code_like {
            Typed::Text(v.into())
        } else {
            Typed::Percent(x / 100.0)
        });
    }
    if let Some(x) = plain_number(v) {
        return Ok(if code_like {
            Typed::Text(v.into())
        } else {
            Typed::Num(x)
        });
    }
    if let Some(x) = parse_date(v, date1904) {
        return Ok(if had_text && !had_date {
            Typed::Text(v.into())
        } else {
            Typed::Date(x)
        });
    }
    Ok(Typed::Text(v.to_string()))
}

/// 写入新值并保留样式，必要时补日期或百分比格式。
fn fill(cell: &mut Cell, styles: &mut Styles, has_styles: bool, value: Typed, pfx: &str) {
    cell.raw = None;
    cell.other.clear();
    cell.rest.clear();
    cell.f = None;
    cell.v = None;
    cell.is_raw = None;
    cell.t = None;
    match value {
        Typed::Empty => {}
        Typed::Num(x) => cell.v = Some(x.to_string()),
        Typed::Bool(b) => {
            cell.t = Some("b".into());
            cell.v = Some(if b { "1".into() } else { "0".into() });
        }
        Typed::Text(t) => {
            cell.t = Some("inlineStr".into());
            let space = if t != t.trim() || t.contains('\n') {
                " xml:space=\"preserve\""
            } else {
                ""
            };
            cell.is_raw = Some(format!(
                "<{pfx}t{space}>{}</{pfx}t>",
                esc(&ooxml_escape(&t))
            ));
        }
        Typed::Formula(f) => {
            cell.f = Some(Formula {
                kind: FKind::Normal,
                text: f,
                si: None,
                reference: None,
                attrs: String::new(),
            })
        }
        Typed::Date(x) => {
            if has_styles && !styles.is_date(cell.s) {
                cell.s = styles.with_fmt(cell.s, FMT_DATE).or(cell.s);
            }
            cell.v = Some(x.to_string());
        }
        Typed::Percent(x) => {
            if has_styles && !styles.is_percent(cell.s) {
                cell.s = styles.with_fmt(cell.s, FMT_PERCENT).or(cell.s);
            }
            cell.v = Some(x.to_string());
        }
    }
}

impl Sheet {
    /// 新格子优先继承行样式，其次继承列样式。
    fn new_cell_style(&self, row: &Row, col: u32) -> Option<u32> {
        if row.attrs.contains("customFormat=\"1\"")
            && let Some(s) = row
                .attrs
                .split(" s=\"")
                .nth(1)
                .and_then(|x| x.split('"').next())
                .and_then(|v| v.parse().ok())
        {
            return Some(s);
        }
        self.cols
            .iter()
            .find(|(a, b, _)| col >= *a && col <= *b)
            .map(|x| x.2)
    }

    fn expand_shared(&mut self, only: Option<u32>) {
        let mut masters: HashMap<u32, (u32, u32, String)> = HashMap::new();
        for r in &self.rows {
            for c in &r.cells {
                if let Some(f) = &c.f
                    && f.kind == FKind::Shared
                    && !f.text.is_empty()
                    && let Some(si) = f.si
                {
                    masters.insert(si, (c.col, r.r, f.text.clone()));
                }
            }
        }
        for r in &mut self.rows {
            let row = r.r;
            for c in &mut r.cells {
                let Some(f) = c.f.as_mut() else { continue };
                if f.kind != FKind::Shared || only.is_some_and(|o| f.si != Some(o)) {
                    continue;
                }
                if let Some((mc, mr, text)) = f.si.and_then(|si| masters.get(&si)) {
                    f.text = translate(text, c.col as i64 - *mc as i64, row as i64 - *mr as i64);
                    f.kind = FKind::Normal;
                    f.si = None;
                    f.reference = None;
                    c.raw = None;
                }
            }
        }
    }

    fn set(
        &mut self,
        styles: &mut Styles,
        has_styles: bool,
        date1904: bool,
        strings: &[String],
        (col, row): (u32, u32),
        value: &str,
    ) -> Result<(), String> {
        // 改掉共享公式主格之前先展开子格。
        let master_si = self
            .rows
            .iter()
            .find(|r| r.r == row)
            .and_then(|r| r.cells.iter().find(|c| c.col == col))
            .and_then(|c| c.f.as_ref())
            .filter(|f| f.kind == FKind::Shared && !f.text.is_empty())
            .and_then(|f| f.si);
        if let Some(si) = master_si {
            self.expand_shared(Some(si));
        }
        let at = match self.rows.binary_search_by_key(&row, |r| r.r) {
            Ok(i) => i,
            Err(i) => {
                self.rows.insert(
                    i,
                    Row {
                        r: row,
                        ..Row::default()
                    },
                );
                i
            }
        };
        let style = self.new_cell_style(&self.rows[at], col);
        let pfx = self.pfx.clone();
        let r = &mut self.rows[at];
        let ci = match r.cells.binary_search_by_key(&col, |c| c.col) {
            Ok(i) => i,
            Err(i) => {
                r.cells.insert(
                    i,
                    Cell {
                        col,
                        s: style,
                        t: None,
                        other: String::new(),
                        f: None,
                        v: None,
                        is_raw: None,
                        rest: String::new(),
                        raw: None,
                    },
                );
                i
            }
        };
        let c = &mut r.cells[ci];
        let was_text = matches!(c.t.as_deref(), Some("s" | "inlineStr" | "str"));
        let old = match c.t.as_deref() {
            Some("s") => {
                c.v.as_deref()
                    .and_then(|v| v.trim().parse::<usize>().ok())
                    .and_then(|i| strings.get(i))
                    .cloned()
            }
            Some("inlineStr") => c.is_raw.as_deref().map(t_text),
            _ => None,
        };
        let v = typed(
            value,
            old.as_deref(),
            was_text,
            styles.is_date(c.s),
            date1904,
        )?;
        fill(c, styles, has_styles, v, &pfx);
        self.changed = true;
        Ok(())
    }

    /// 在指定位置后插行，照抄上一行的行高和每格样式（不抄隐藏、分级）。
    /// `adjust` 把新行里写的公式（第几行新行）换到这一刻的行号，见 `new_row_formula`。
    #[allow(clippy::too_many_arguments)]
    fn insert_rows(
        &mut self,
        styles: &mut Styles,
        has_styles: bool,
        date1904: bool,
        after: u32,
        rows: &[Vec<String>],
        adjust: &dyn Fn(String, u32) -> Result<String, String>,
        cancel: Option<&Cancel>,
    ) -> Result<(), String> {
        let count = rows.len() as u32;
        if self
            .rows
            .last()
            .is_some_and(|row| row.r > after && row.r > MAX_ROW - count)
        {
            return Err("新增行会把现有数据移出 Excel 的行数上限".into());
        }
        let model = self.rows.iter().find(|r| r.r == after).cloned();
        self.move_rows(Shift::Insert { after, count }, cancel)?;
        let at = self.rows.partition_point(|r| r.r <= after);
        let attrs = model
            .as_ref()
            .map(|m| without_keys(&m.attrs, &["hidden", "outlineLevel", "collapsed"]))
            .unwrap_or_default();
        for (k, values) in rows.iter().enumerate() {
            check_cancel(cancel)?;
            let number = after + k as u32 + 1;
            let mut row = Row {
                r: number,
                attrs: attrs.clone(),
                cells: vec![],
            };
            let width = values.len() as u32;
            for col in 1..=width.max(
                model
                    .as_ref()
                    .and_then(|m| m.cells.last().map(|c| c.col))
                    .unwrap_or(0),
            ) {
                let value = values.get(col as usize - 1).map_or("", |v| v.as_str());
                let s = model
                    .as_ref()
                    .and_then(|m| m.cells.iter().find(|c| c.col == col))
                    .and_then(|c| c.s);
                if s.is_none() && value.trim().is_empty() {
                    continue;
                }
                let mut c = Cell {
                    col,
                    s,
                    t: None,
                    other: String::new(),
                    f: None,
                    v: None,
                    is_raw: None,
                    rest: String::new(),
                    raw: None,
                };
                let v = match typed(value, None, false, styles.is_date(s), date1904)? {
                    Typed::Formula(f) => Typed::Formula(adjust(f, number)?),
                    v => v,
                };
                fill(&mut c, styles, has_styles, v, &self.pfx.clone());
                row.cells.push(c);
            }
            self.rows.insert(at + k, row);
        }
        self.changed = true;
        Ok(())
    }

    /// 平移行号以及工作表内与行绑定的范围。
    fn move_rows(&mut self, m: Shift, cancel: Option<&Cancel>) -> Result<(), String> {
        self.expand_shared(None);
        if let Shift::Delete(gone) = m {
            self.rows.retain(|r| gone.binary_search(&r.r).is_err());
        }
        let name = self.name.clone();
        for r in &mut self.rows {
            check_cancel(cancel)?;
            if let Some(n) = m.one(r.r)
                && n != r.r
            {
                r.r = n;
                for c in &mut r.cells {
                    c.raw = None;
                }
            }
            for c in &mut r.cells {
                if let Some(f) =
                    c.f.as_mut()
                        .filter(|f| f.kind == FKind::Array || f.kind == FKind::Table)
                    && let Some(reference) = &f.reference
                {
                    check_range_bounds(reference, m, &name)?;
                    if let Some(moved) = moved_sqref(reference, m) {
                        f.reference = Some(moved);
                        c.raw = None;
                    }
                }
            }
        }
        if self.merged.iter().any(|(_, first, _, last)| {
            m.span(*first, *last)
                .is_some_and(|(x, y)| x > MAX_ROW || y > MAX_ROW)
        }) {
            return Err("新增行会把合并范围移出 Excel 的行数上限".into());
        }
        self.merged = self
            .merged
            .iter()
            .filter_map(|(a, b, c, d)| m.span(*b, *d).map(|(x, y)| (*a, x, *c, y)))
            .collect();
        self.tail = moved_tail(&self.tail, &self.name, m)?;
        self.changed = true;
        Ok(())
    }

    fn formulas_moved(
        &mut self,
        sheet: &str,
        m: Shift,
        cancel: Option<&Cancel>,
    ) -> Result<(), String> {
        let needs_expanding = self.name == sheet
            || self.rows.iter().any(|r| {
                r.cells.iter().any(|c| {
                    c.f.as_ref().is_some_and(|f| {
                        f.kind == FKind::Shared
                            && (f.text.contains(sheet) || refers_to(&f.text, sheet))
                    })
                })
            });
        if needs_expanding {
            self.expand_shared(None);
        }
        let here = self.name.clone();
        let insert = match m {
            Shift::Insert { after, count } => Some((after, count)),
            Shift::Delete(_) => None,
        };
        for r in &mut self.rows {
            check_cancel(cancel)?;
            for c in &mut r.cells {
                let Some(f) = c.f.as_mut() else { continue };
                if f.text.is_empty() {
                    continue;
                }
                let mut new = shift_formula(&f.text, &here, sheet, m)?;
                if let Some((after, count)) =
                    insert.filter(|(after, _)| grows_into(&f.text, &here, sheet, r.r, *after))
                {
                    new = grown_into(&new, &here, sheet, r.r, after, count);
                }
                if new != f.text {
                    f.text = new;
                    c.raw = None;
                    self.changed = true;
                }
            }
        }
        // 别的表上的条件格式、数据验证公式点到这张表的，也跟着移。
        if self.name != sheet
            && let Some(tail) = moved_rule_formulas(&self.tail, &here, sheet, m)?
        {
            self.tail = tail;
            self.changed = true;
        }
        Ok(())
    }

    fn xml(&self) -> String {
        let p = &self.pfx;
        let mut out =
            String::with_capacity(self.head.len() + self.tail.len() + self.rows.len() * 64);
        let (mut first, mut last_col, mut last_row, mut first_row) = (MAX_COL, 0, 0, 0);
        let mut body = String::new();
        for r in &self.rows {
            if !r.cells.is_empty() {
                first_row = if first_row == 0 { r.r } else { first_row };
                last_row = r.r;
                first = first.min(r.cells[0].col);
                last_col = last_col.max(r.cells[r.cells.len() - 1].col);
            }
            body.push_str(&format!("<{p}row r=\"{}\"{}", r.r, r.attrs));
            if r.cells.is_empty() {
                body.push_str("/>");
                continue;
            }
            body.push('>');
            for c in &r.cells {
                match &c.raw {
                    Some(raw) => body.push_str(raw),
                    None => body.push_str(&cell_xml(p, r.r, c)),
                }
            }
            body.push_str(&format!("</{p}row>"));
        }
        // 已使用范围。
        let head = if first_row > 0 {
            with_dimension(
                &self.head,
                &format!(
                    "{}{first_row}:{}{last_row}",
                    col_name(first),
                    col_name(last_col)
                ),
            )
        } else {
            self.head.clone()
        };
        out.push_str(&head);
        out.push_str(&body);
        out.push_str(&self.tail);
        out
    }
}

fn cell_xml(p: &str, row: u32, c: &Cell) -> String {
    let mut out = format!("<{p}c r=\"{}{row}\"", col_name(c.col));
    if let Some(s) = c.s {
        out.push_str(&format!(" s=\"{s}\""));
    }
    if let Some(t) = &c.t {
        out.push_str(&format!(" t=\"{t}\""));
    }
    out.push_str(&c.other);
    let mut inner = String::new();
    if let Some(f) = &c.f {
        inner.push_str(&format!("<{p}f"));
        match f.kind {
            FKind::Shared => inner.push_str(" t=\"shared\""),
            FKind::Array => inner.push_str(" t=\"array\""),
            FKind::Table => inner.push_str(" t=\"dataTable\""),
            FKind::Normal => {}
        }
        if let Some(reference) = &f.reference {
            inner.push_str(&format!(" ref=\"{}\"", esc_attr(reference)));
        }
        if let Some(si) = f.si {
            inner.push_str(&format!(" si=\"{si}\""));
        }
        inner.push_str(&f.attrs);
        if f.text.is_empty() {
            inner.push_str("/>");
        } else {
            inner.push_str(&format!(">{}</{p}f>", esc(&f.text)));
        }
    }
    if let Some(v) = &c.v {
        inner.push_str(&format!("<{p}v>{v}</{p}v>"));
    }
    if let Some(is) = &c.is_raw {
        inner.push_str(&format!("<{p}is>{is}</{p}is>"));
    }
    inner.push_str(&c.rest);
    if inner.is_empty() {
        out.push_str("/>");
    } else {
        out.push_str(&format!(">{inner}</{p}c>"));
    }
    out
}

fn with_dimension(head: &str, range: &str) -> String {
    let Some(at) = head.find("dimension ") else {
        return head.to_string();
    };
    let Some(open) = head[at..].find("ref=\"").map(|i| at + i + 5) else {
        return head.to_string();
    };
    let Some(close) = head[open..].find('"').map(|i| open + i) else {
        return head.to_string();
    };
    format!("{}{range}{}", &head[..open], &head[close..])
}

/// 读取 sheetData 尾部，从结束标签开始。
fn tail_reader(tail: &str) -> Reader<&[u8]> {
    let mut r = Reader::from_str(tail);
    r.config_mut().allow_unmatched_ends = true;
    r
}

/// sheetData 后带行引用的元素和属性。
const POINTING: &[(&str, &str)] = &[
    ("mergeCell", "ref"),
    ("conditionalFormatting", "sqref"),
    ("dataValidation", "sqref"),
    ("hyperlink", "ref"),
    ("autoFilter", "ref"),
    ("sortState", "ref"),
    ("sortCondition", "ref"),
];

/// 移动后是否会留下无范围的元素。
fn vanishes(tail: &str, m: Shift) -> bool {
    let mut r = tail_reader(tail);
    loop {
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) => {
                if let Some((_, key)) = POINTING.iter().find(|(n, _)| *n == e.local_name().as_ref())
                    && attr(&e, key).is_some_and(|v| moved_sqref(&v, m).is_none())
                {
                    return true;
                }
            }
            Ok(Event::Eof) | Err(_) => return false,
            _ => {}
        }
    }
}

/// 平移尾部元素的引用属性及规则公式。一批删行删光了某条规则的范围时拒绝。
fn moved_tail(tail: &str, sheet: &str, m: Shift) -> Result<String, String> {
    let mut patches: Vec<(usize, usize, String)> = vec![];
    let mut r = tail_reader(tail);
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) => {
                let name = e.local_name().as_ref().to_string();
                if let Some((_, key)) = POINTING.iter().find(|(n, _)| *n == name.as_str())
                    && let Some(old) = attr(&e, key)
                {
                    check_range_bounds(&old, m, sheet)?;
                    let new = moved_sqref(&old, m).ok_or_else(|| {
                        format!("表「{sheet}」要删的行盖住了整段条件格式、数据验证或超链接，不能删")
                    })?;
                    let end = r.buffer_position() as usize;
                    let raw = &tail[at..end];
                    if let Some((a, b)) = attribute_value(raw, key) {
                        patches.push((at + a, at + b, esc_attr(&new)));
                    }
                }
                if matches!(name.as_str(), "formula" | "formula1" | "formula2") {
                    // 自闭合元素没有公式文字。
                    if tail[at..r.buffer_position() as usize].ends_with("/>") {
                        continue;
                    }
                    let end = e.to_end().into_owned();
                    let span = r.read_to_end(end.name()).map_err(|_| tail_bad(sheet))?;
                    let (a, b) = (span.start as usize, span.end as usize);
                    let new = shift_formula(&unesc(&tail[a..b]), sheet, sheet, m)
                        .map_err(|e| format!("表「{sheet}」的条件格式或数据验证：{e}"))?;
                    patches.push((a, b, esc(&new)));
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => return Err(tail_bad(sheet)),
            _ => {}
        }
    }
    patches.sort_by_key(|p| std::cmp::Reverse(p.0));
    let mut out = tail.to_string();
    for (a, b, t) in patches {
        out.replace_range(a..b, &t);
    }
    Ok(out)
}

/// 别的表（`here`）上的条件格式、数据验证公式里点到 `sheet` 的引用跟着移；没变时交 `None`，原字节不动。
fn moved_rule_formulas(
    tail: &str,
    here: &str,
    sheet: &str,
    m: Shift,
) -> Result<Option<String>, String> {
    let mut patches: Vec<(usize, usize, String)> = vec![];
    let mut r = tail_reader(tail);
    loop {
        match r.read_event() {
            Ok(Event::Start(e))
                if matches!(e.local_name().as_ref(), "formula" | "formula1" | "formula2") =>
            {
                let end = e.to_end().into_owned();
                let span = r.read_to_end(end.name()).map_err(|_| tail_bad(here))?;
                let (a, b) = (span.start as usize, span.end as usize);
                let old = unesc(&tail[a..b]);
                let new = shift_formula(&old, here, sheet, m)
                    .map_err(|e| format!("表「{here}」的条件格式或数据验证：{e}"))?;
                if new != old {
                    patches.push((a, b, esc(&new)));
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => return Err(tail_bad(here)),
            _ => {}
        }
    }
    if patches.is_empty() {
        return Ok(None);
    }
    let mut out = tail.to_string();
    for (a, b, t) in patches.into_iter().rev() {
        out.replace_range(a..b, &t);
    }
    Ok(Some(out))
}

/// 平移定义名称对工作表的引用。
fn moved_names(workbook: &str, sheet: &str, m: Shift) -> Result<String, String> {
    let mut patches = vec![];
    let mut r = Reader::from_str(workbook);
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if e.local_name().as_ref() == "definedName" => {
                let end = e.to_end().into_owned();
                let span = r.read_to_end(end.name()).map_err(|_| bad())?;
                let (a, b) = (span.start as usize, span.end as usize);
                let new = shift_formula(&unesc(&workbook[a..b]), "", sheet, m)
                    .map_err(|e| format!("工作簿里定义的名称：{e}，加行删行算不对"))?;
                patches.push((a, b, esc(&new)));
            }
            Ok(Event::Eof) => break,
            Err(_) => return Err(bad()),
            _ => {}
        }
    }
    let mut out = workbook.to_string();
    for (a, b, t) in patches.into_iter().rev() {
        out.replace_range(a..b, &t);
    }
    Ok(out)
}

fn attribute_value(tag: &str, key: &str) -> Option<(usize, usize)> {
    for (index, _) in tag.match_indices(key) {
        if index == 0 || !tag.as_bytes()[index - 1].is_ascii_whitespace() {
            continue;
        }
        let rest = tag[index + key.len()..].trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(quote @ ('"' | '\'')) = rest.chars().next() else {
            continue;
        };
        let start = tag.len() - rest.len() + 1;
        let end = tag[start..].find(quote)? + start;
        return Some((start, end));
    }
    None
}

/// 要求 Excel 打开时全量重算。
fn with_recalc(workbook: &str) -> String {
    let mut r = Reader::from_str(workbook);
    // calcPr 按工作簿格式规定的顺序插入。
    let mut after = None;
    let mut pfx = String::new();
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) if e.local_name().as_ref() == "calcPr" => {
                let end = r.buffer_position() as usize;
                let tag = &workbook[at..end];
                if let Some((a, b)) = attribute_value(tag, "fullCalcOnLoad") {
                    if matches!(&tag[a..b], "1" | "true") {
                        return workbook.to_owned();
                    }
                    let mut result = workbook.to_owned();
                    result.replace_range(at + a..at + b, "1");
                    return result;
                }
                let close = if tag.ends_with("/>") {
                    end - 2
                } else {
                    end - 1
                };
                return format!(
                    "{} fullCalcOnLoad=\"1\"{}",
                    &workbook[..close],
                    &workbook[close..]
                );
            }
            Ok(Event::End(e))
                if matches!(
                    e.local_name().as_ref(),
                    "sheets" | "externalReferences" | "definedNames" | "functionGroups"
                ) =>
            {
                after = Some(r.buffer_position() as usize);
                pfx = e
                    .name()
                    .as_ref()
                    .rsplit_once(':')
                    .map_or(String::new(), |(p, _)| format!("{p}:"));
            }
            Ok(Event::Empty(e))
                if matches!(
                    e.local_name().as_ref(),
                    "externalReferences" | "definedNames" | "functionGroups"
                ) =>
            {
                after = Some(r.buffer_position() as usize);
                pfx = e
                    .name()
                    .as_ref()
                    .rsplit_once(':')
                    .map_or(String::new(), |(p, _)| format!("{p}:"));
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    match after {
        Some(at) => format!(
            "{}<{pfx}calcPr fullCalcOnLoad=\"1\"/>{}",
            &workbook[..at],
            &workbook[at..]
        ),
        None => workbook.to_string(),
    }
}

/// 只移除计算链的关系和内容类型。
fn without_calc_chain(xml: &str) -> Result<Option<String>, String> {
    let mut reader = Reader::from_str(xml);
    let mut remove = Vec::new();
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event().map_err(|_| bad())?;
        let e = match &event {
            Event::Start(e) | Event::Empty(e) => e,
            Event::Eof => break,
            _ => continue,
        };
        let is_chain = match e.local_name().as_ref() {
            "Relationship" => attr(e, "Type").is_some_and(|ty| ty.ends_with("/calcChain")),
            "Override" => attr(e, "PartName").as_deref() == Some("/xl/calcChain.xml"),
            _ => false,
        };
        if is_chain {
            if matches!(event, Event::Start(_)) {
                reader.read_to_end(e.name()).map_err(|_| bad())?;
            }
            remove.push(start..reader.buffer_position() as usize);
        }
    }
    if remove.is_empty() {
        return Ok(None);
    }
    let mut output = xml.to_string();
    for span in remove.into_iter().rev() {
        output.replace_range(span, "");
    }
    Ok(Some(output))
}

/// 按选定操作输出工作簿。
#[cfg(test)]
fn apply(data: &[u8], ops: &[Op]) -> Result<Vec<u8>, Fail> {
    apply_edits(
        data,
        Workbook::open(data, None)?,
        ops,
        Limits::default().max_part,
        None,
    )
}

/// 一张表上的一步移动：插行（带新行的值），或一次删掉几行。
enum Step<'a> {
    Add {
        sheet: &'a str,
        after: u32,
        rows: &'a [Vec<String>],
    },
    Delete {
        sheet: &'a str,
        rows: Vec<u32>,
    },
}

/// 增删行的做法和处理顺序无关：先做完所有插入（从下往上），再每张表一次删掉要删的行。
/// 删的行号按插入换算（原行号加上它上面插进来的行数），所以插在被删范围里的新行留在范围里。
fn steps(ops: &[Op]) -> Vec<Step<'_>> {
    let mut adds: Vec<(&str, u32, &[Vec<String>])> = ops
        .iter()
        .filter_map(|o| match o {
            Op::AddRows { sheet, after, rows } => Some((sheet.as_str(), *after, rows.as_slice())),
            _ => None,
        })
        .collect();
    adds.sort_by_key(|(_, after, _)| std::cmp::Reverse(*after));
    let mut deletes: Vec<(&str, Vec<u32>)> = vec![];
    for op in ops {
        if let Op::DeleteRow { sheet, row } = op {
            let above: usize = adds
                .iter()
                .filter(|(s, after, _)| s == sheet && after < row)
                .map(|(_, _, rows)| rows.len())
                .sum();
            let row = row + above as u32;
            match deletes.iter_mut().find(|(s, _)| s == sheet) {
                Some((_, rows)) => rows.push(row),
                None => deletes.push((sheet, vec![row])),
            }
        }
    }
    let mut out: Vec<Step> = adds
        .into_iter()
        .map(|(sheet, after, rows)| Step::Add { sheet, after, rows })
        .collect();
    for (sheet, mut rows) in deletes {
        rows.sort_unstable();
        rows.dedup();
        out.push(Step::Delete { sheet, rows });
    }
    out
}

/// 新行里的公式按「原表只做完这一组插入」的行号写：新行占 `after+1 … after+count`，原来在
/// `after` 下面的行下移 `count`，所以新行能引用自己。已经做过的插入（`done`：表、after、行数，
/// 都在它下面）换到这套行号里照常挪（合计照常扩）；之后的插入和最后的删除像对别的公式一样作用在它上面。
fn new_row_formula(
    formula: String,
    here: &str,
    row: u32,
    after: u32,
    count: u32,
    done: &[(String, u32, u32)],
) -> Result<String, String> {
    let mut f = formula;
    for (sheet, a, c) in done {
        let a = if sheet.eq_ignore_ascii_case(here) && *a > after {
            a + count
        } else {
            *a
        };
        let m = Shift::Insert {
            after: a,
            count: *c,
        };
        let moved = shift_formula(&f, here, sheet, m)?;
        f = if grows_into(&f, here, sheet, row, a) {
            grown_into(&moved, here, sheet, row, a, *c)
        } else {
            moved
        };
    }
    Ok(f)
}

fn apply_edits(
    data: &[u8],
    mut book: Workbook,
    ops: &[Op],
    max_part: u64,
    cancel: Option<&Cancel>,
) -> Result<Vec<u8>, Fail> {
    let mut workbook = read_part(data, WORKBOOK, max_part)?.ok_or_else(bad)?;
    let (date1904, has_styles) = (book.date1904, book.has_styles);
    let strings = std::mem::take(&mut book.strings);
    // 先按原行号修改格子。
    for op in ops {
        check_cancel(cancel)?;
        if let Op::Cell { sheet, cell, value } = op {
            let i = book.sheet_index(sheet)?;
            let (col, row) = parse_addr(cell).ok_or_else(|| format!("「{cell}」不是格子的位置"))?;
            let styles = &mut book.styles;
            book.sheets[i].set(styles, has_styles, date1904, &strings, (col, row), value)?;
        }
    }
    // 再从下向上增删行，避免上方位置改变。
    let mut done: Vec<(String, u32, u32)> = vec![];
    for step in steps(ops) {
        check_cancel(cancel)?;
        let (sheet, m) = match &step {
            Step::Add {
                sheet, after, rows, ..
            } => (
                *sheet,
                Shift::Insert {
                    after: *after,
                    count: rows.len() as u32,
                },
            ),
            Step::Delete { sheet, rows } => (*sheet, Shift::Delete(rows)),
        };
        let i = book.sheet_index(sheet)?;
        let name = book.sheets[i].name.clone();
        if !book.sheets[i].fixed.is_empty() {
            return Err(format!(
                "表「{name}」有{}，加行删行会错位",
                book.sheets[i].fixed.join("、")
            )
            .into());
        }
        for other in book.sheets.iter_mut() {
            other.formulas_moved(&name, m, cancel)?;
        }
        match &step {
            Step::Add { after, rows, .. } => {
                let (after, count) = (*after, rows.len() as u32);
                let adjust =
                    |f: String, row: u32| new_row_formula(f, &name, row, after, count, &done);
                let styles = &mut book.styles;
                book.sheets[i]
                    .insert_rows(styles, has_styles, date1904, after, rows, &adjust, cancel)?;
            }
            Step::Delete { .. } => book.sheets[i].move_rows(m, cancel)?,
        }
        workbook = moved_names(&workbook, &name, m)?;
        if let Step::Add { after, rows, .. } = step {
            done.push((name, after, rows.len() as u32));
        }
    }
    workbook = with_recalc(&workbook);
    let changed: HashMap<String, String> = book
        .sheets
        .iter()
        .filter(|s| s.changed)
        .map(|s| (s.part.clone(), s.xml()))
        .collect();
    let styles_xml = if book.styles.xfs.len() > book.styles.read {
        read_part(data, STYLES, max_part)?.map(|x| with_new_xfs(&x, &book.styles))
    } else {
        None
    };
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|_| bad())?;
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for i in 0..zip.len() {
        check_cancel(cancel)?;
        let name = zip
            .name_for_index(i)
            .ok_or_else(bad)?
            .map_err(|_| bad())?
            .to_string();
        let new: Option<String> = match name.as_str() {
            CALC_CHAIN => continue,
            WORKBOOK => Some(workbook.clone()),
            WORKBOOK_RELS | CONTENT_TYPES => match read_part(data, &name, max_part)? {
                Some(xml) => without_calc_chain(&xml)?,
                None => None,
            },
            STYLES => styles_xml.clone(),
            n => changed.get(n).cloned(),
        };
        let written = match new {
            Some(text) => w
                .start_file(name, opts)
                .and_then(|()| Ok(w.write_all(text.as_bytes())?)),
            None => {
                let f = zip.by_index_raw(i).map_err(|_| bad())?;
                w.raw_copy_file(f)
            }
        };
        written.map_err(|_| "写新文件时出错，没有生成文件".to_string())?;
    }
    Ok(w.finish()
        .map_err(|_| "写新文件时出错，没有生成文件".to_string())?
        .into_inner())
}

fn with_new_xfs(xml: &str, styles: &Styles) -> String {
    let added: String = styles.xfs[styles.read..]
        .iter()
        .map(|x| x.1.as_str())
        .collect();
    let Some(close) = xml
        .find("</cellXfs>")
        .or_else(|| xml.find(":cellXfs>").and_then(|i| xml[..i].rfind("</")))
    else {
        return xml.to_string();
    };
    let mut out = format!("{}{added}{}", &xml[..close], &xml[close..]);
    if let Some(at) = out.find("cellXfs ")
        && let Some(c) = out[at..].find("count=\"").map(|i| at + i + 7)
        && let Some(e) = out[c..].find('"').map(|i| c + i)
    {
        out.replace_range(c..e, &styles.xfs.len().to_string());
    }
    out
}

/// 去掉 Excel 禁用的表名字符并处理重名。
fn clean_sheets(sheets: Vec<NewSheet>) -> Vec<NewSheet> {
    let mut seen = std::collections::HashSet::new();
    sheets
        .into_iter()
        .enumerate()
        .map(|(i, s)| {
            let clean: String = s
                .name
                .chars()
                .map(|c| {
                    if ":\\/?*[]".contains(c) || c.is_control() {
                        ' '
                    } else {
                        c
                    }
                })
                .collect();
            let clean = clean
                .trim()
                .trim_matches('\'')
                .trim()
                .chars()
                .take(28)
                .collect::<String>();
            let base = if clean.is_empty() {
                format!("Sheet{}", i + 1)
            } else {
                clean
            };
            let mut name = base.clone();
            let mut k = 2;
            while !seen.insert(name.to_lowercase()) {
                let suffix = format!(" {k}");
                let prefix: String = base.chars().take(31 - suffix.len()).collect();
                name = format!("{prefix}{suffix}");
                k += 1;
            }
            NewSheet { name, rows: s.rows }
        })
        .collect()
}

const NEW_STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="2"><font><sz val="12"/><name val="PingFang SC"/></font><font><b/><sz val="12"/><name val="PingFang SC"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="4"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/><xf numFmtId="14" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/><xf numFmtId="10" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/></cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#;

/// 加粗的日期、百分比（样式 4、5），接在 `</cellXfs>` 前面。
const HEADER_XFS: &str = r#"<xf numFmtId="14" fontId="1" fillId="0" borderId="0" xfId="0" applyNumberFormat="1" applyFont="1"/><xf numFmtId="10" fontId="1" fillId="0" borderId="0" xfId="0" applyNumberFormat="1" applyFont="1"/></cellXfs>"#;

fn text_width(s: &str) -> f64 {
    s.chars()
        .map(|c| if c.is_ascii() { 1.0 } else { 2.0 })
        .sum::<f64>()
        .clamp(6.0, 60.0)
        + 2.0
}

/// 按格子类型生成工作簿，第一行加粗。
fn new_xlsx(
    sheets: &[NewSheet],
    limits: &Limits,
    cancel: Option<&Cancel>,
) -> Result<Vec<u8>, Fail> {
    if sheets.is_empty() || sheets.iter().all(|s| s.rows.is_empty()) {
        return Err("没有内容".into());
    }
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let mut put = |name: &str, text: &str| -> Result<(), String> {
        w.start_file(name, opts).map_err(|e| e.to_string())?;
        w.write_all(text.as_bytes()).map_err(|e| e.to_string())
    };
    let overrides: String = (1..=sheets.len()).map(|i| format!(r#"<Override PartName="/xl/worksheets/sheet{i}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#)).collect();
    put(
        CONTENT_TYPES,
        &format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>{overrides}</Types>"#
        ),
    )?;
    put(
        "_rels/.rels",
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
    )?;
    let list: String = sheets
        .iter()
        .enumerate()
        .map(|(i, s)| {
            format!(
                r#"<sheet name="{}" sheetId="{}" r:id="rId{}"/>"#,
                esc_attr(&s.name),
                i + 1,
                i + 1
            )
        })
        .collect();
    put(
        WORKBOOK,
        &format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>{list}</sheets><calcPr fullCalcOnLoad="1"/></workbook>"#
        ),
    )?;
    let rels: String = (1..=sheets.len()).map(|i| format!(r#"<Relationship Id="rId{i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{i}.xml"/>"#)).collect();
    put(
        WORKBOOK_RELS,
        &format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rels}<Relationship Id="rId{}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#,
            sheets.len() + 1
        ),
    )?;
    // 表头里有日期、百分比时多加两种样式：加粗 + 日期、加粗 + 百分比。
    let header_formats = sheets
        .iter()
        .filter_map(|s| s.rows.first())
        .flatten()
        .any(|v| {
            matches!(
                typed(v, None, false, false, false),
                Ok(Typed::Date(_) | Typed::Percent(_))
            )
        });
    if header_formats {
        put(
            STYLES,
            &NEW_STYLES
                .replace(r#"<cellXfs count="4">"#, r#"<cellXfs count="6">"#)
                .replace("</cellXfs>", HEADER_XFS),
        )?;
    } else {
        put(STYLES, NEW_STYLES)?;
    }
    for (i, s) in sheets.iter().enumerate() {
        let mut body = String::new();
        let mut widths: Vec<f64> = vec![];
        if s.rows.len() > MAX_ROW as usize {
            return Err("超出了 Excel 的行数".into());
        }
        for (ri, row) in s.rows.iter().enumerate() {
            check_cancel(cancel)?;
            if row.len() > MAX_COL as usize {
                return Err("超出了 Excel 的列数".into());
            }
            let n = ri as u32 + 1;
            body.push_str(&format!("<row r=\"{n}\">"));
            for (ci, value) in row.iter().enumerate() {
                let col = ci as u32 + 1;
                if widths.len() <= ci {
                    widths.resize(ci + 1, 6.0);
                }
                widths[ci] = widths[ci].max(text_width(value));
                let v = typed(value, None, false, false, false)?;
                if v == Typed::Empty {
                    continue;
                }
                let s = match (&v, ri) {
                    (Typed::Date(_), 0) => Some(4),
                    (Typed::Percent(_), 0) => Some(5),
                    (_, 0) => Some(1),
                    (Typed::Date(_), _) => Some(2),
                    (Typed::Percent(_), _) => Some(3),
                    _ => None,
                };
                let mut c = Cell {
                    col,
                    s,
                    t: None,
                    other: String::new(),
                    f: None,
                    v: None,
                    is_raw: None,
                    rest: String::new(),
                    raw: None,
                };
                let mut none = Styles::default();
                fill(&mut c, &mut none, false, v, "");
                body.push_str(&cell_xml("", n, &c));
            }
            body.push_str("</row>");
            if body.len() as u64 > limits.max_part {
                return Err(too_large(limits.max_part).into());
            }
        }
        let cols = if widths.is_empty() {
            String::new()
        } else {
            format!(
                "<cols>{}</cols>",
                widths
                    .iter()
                    .enumerate()
                    .map(|(k, w)| format!(
                        r#"<col min="{0}" max="{0}" width="{1:.1}" customWidth="1"/>"#,
                        k + 1,
                        w
                    ))
                    .collect::<String>()
            )
        };
        put(
            &format!("xl/worksheets/sheet{}.xml", i + 1),
            &format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">{cols}<sheetData>{body}</sheetData></worksheet>"#
            ),
        )?;
    }
    let made = w.finish().map_err(|e| e.to_string())?.into_inner();
    if made.len() as u64 > limits.max_file {
        return Err(too_large(limits.max_file).into());
    }
    Ok(made)
}

/// 用 Markdown 预览每张表的前几行。
fn preview(sheets: &[NewSheet]) -> String {
    const ROWS: usize = 30;
    sheets
        .iter()
        .map(|s| {
            let width = s.rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
            let line = |r: &[String]| {
                format!(
                    "| {} |",
                    (0..width)
                        .map(|i| r
                            .get(i)
                            .map_or("", |v| v.as_str())
                            .replace('|', "\\|")
                            .replace('\n', " "))
                        .collect::<Vec<_>>()
                        .join(" | ")
                )
            };
            let mut out = vec![format!("**{}**", s.name), String::new()];
            if let Some(h) = s.rows.first() {
                out.push(line(h));
                out.push(format!("|{}", " --- |".repeat(width)));
            }
            out.extend(s.rows.iter().skip(1).take(ROWS).map(|r| line(r)));
            if s.rows.len() > ROWS + 1 {
                out.push(String::new());
                out.push(format!("……还有 {} 行", s.rows.len() - ROWS - 1));
            }
            out.join("\n")
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use calamine::{Data, Reader as _};

    fn create(sheets: &[NewSheet], cancel: Option<&Cancel>) -> crate::Result<EditResult> {
        super::create(sheets, &Limits::default(), cancel)
    }

    fn edit(data: &[u8], request: &Edit, cancel: Option<&Cancel>) -> crate::Result<EditResult> {
        let mut open = Open::new("预算.xlsx");
        open.cancel = cancel;
        crate::edit::edit(data, &open, request)
    }

    fn new_xlsx(sheets: &[NewSheet], cancel: Option<&Cancel>) -> Result<Vec<u8>, Fail> {
        super::new_xlsx(sheets, &Limits::default(), cancel)
    }

    fn zipped(parts: &[(&str, &str)]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, text) in parts {
            w.start_file(*name, opts).unwrap();
            w.write_all(text.as_bytes()).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    const BASELINE_INPUT: &[u8] = include_bytes!("../tests/fixtures/edit/edit-input.xlsx");

    fn sample_xlsx() -> Vec<u8> {
        BASELINE_INPUT.to_vec()
    }

    #[test]
    fn pomelo_byte_baseline() {
        let data = BASELINE_INPUT;
        let book = Workbook::open(data, None).unwrap();
        let op_rows = vec![vec![
            "水费".into(),
            "60".into(),
            "2026-10-20".into(),
            "=B5*2".into(),
        ]];
        let ops = [
            book.plan_cell("预算 表", "B3", "3200").unwrap().op,
            book.plan_cell("预算 表", "F3", "2026-12-25").unwrap().op,
            book.plan_cell("预算 表", "A5", "宽带 <100M> & 电话")
                .unwrap()
                .op,
            book.plan_cell("预算 表", "F4", "=XLOOKUP(A3,A3:A5,B3:B5)")
                .unwrap()
                .op,
            book.plan_add("预算 表", 4, &op_rows).unwrap().op,
            book.plan_delete("预算 表", 3).unwrap().op,
        ];
        assert!(
            apply(data, &ops).unwrap() == include_bytes!("../tests/fixtures/edit/edit-output.xlsx")
        );

        let sheets = vec![NewSheet {
            name: "十月开销".into(),
            rows: vec![
                vec![
                    "项目".into(),
                    "金额".into(),
                    "日期".into(),
                    "比例".into(),
                    "两倍".into(),
                ],
                vec![
                    "房租".into(),
                    "3000".into(),
                    "2026-10-01".into(),
                    "12.5%".into(),
                    "=B2*2".into(),
                ],
                vec!["编号".into(), "'007".into()],
            ],
        }];
        let made = create(&sheets, None).unwrap().bytes.unwrap();
        assert!(made == include_bytes!("../tests/fixtures/edit/create-output.xlsx"));
    }

    #[test]
    fn public_edit_matches_pomelo_bytes() {
        use crate::edit::{AddRows, Change, DeleteRows};

        let request = Edit {
            changes: vec![
                Change {
                    sheet: "预算 表".into(),
                    cell: "B3".into(),
                    value: "3200".into(),
                },
                Change {
                    sheet: "预算 表".into(),
                    cell: "F3".into(),
                    value: "2026-12-25".into(),
                },
            ],
            add_rows: vec![AddRows {
                sheet: "预算 表".into(),
                after: 5,
                rows: vec![vec!["物业费".into(), "150".into()]],
            }],
            delete_rows: vec![DeleteRows {
                sheet: "预算 表".into(),
                rows: vec![4],
            }],
            check_only: false,
        };
        let report =
            crate::edit::edit(BASELINE_INPUT, &crate::Open::new("预算.xlsx"), &request).unwrap();
        assert!(report.rejected.is_empty());
        assert!(
            report.bytes.unwrap()
                == include_bytes!("../tests/fixtures/edit/public-edit-output.xlsx")
        );
    }

    #[test]
    fn preview_refusal_and_cancellation_return_no_bytes() {
        use crate::edit::{AddRows, Change, DeleteRows};

        let data = BASELINE_INPUT;
        let mut request = Edit {
            changes: vec![Change {
                sheet: "预算 表".into(),
                cell: "B3".into(),
                value: "3200".into(),
            }],
            add_rows: vec![AddRows {
                sheet: "预算 表".into(),
                after: 5,
                rows: vec![vec!["物业费".into()]],
            }],
            check_only: true,
            ..Edit::default()
        };
        let result = edit(data, &request, None).unwrap();
        assert!(result.bytes.is_none() && result.rejected.is_empty());
        assert!(result.preview[0].contains("3000 → 3200"));
        assert!(result.warnings[0].contains("范围会扩进新行"));

        request.check_only = false;
        request.delete_rows.push(DeleteRows {
            sheet: "预算 表".into(),
            rows: vec![3],
        });
        let result = edit(data, &request, None).unwrap();
        assert!(result.bytes.is_none() && result.rejected[0].contains("删除清单"));

        let cancel = Cancel::new();
        cancel.cancel();
        assert!(matches!(
            edit(data, &request, Some(&cancel)),
            Err(Error::Cancelled)
        ));
        assert!(matches!(create(&[], Some(&cancel)), Err(Error::Cancelled)));
    }

    #[test]
    fn row_overflow_is_refused_even_in_preview() {
        use crate::edit::AddRows;

        let made = new_xlsx(
            &[NewSheet {
                name: "边界".into(),
                rows: vec![vec!["末行文字".into()]],
            }],
            None,
        )
        .unwrap();
        let mut source = zip::ZipArchive::new(std::io::Cursor::new(made)).unwrap();
        let mut target = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for i in 0..source.len() {
            let name = source.name_for_index(i).unwrap().unwrap().into_owned();
            let mut member = source.by_index(i).unwrap();
            if name.ends_with("/sheet1.xml") {
                let mut xml = String::new();
                member.read_to_string(&mut xml).unwrap();
                let xml = xml
                    .replace("r=\"1\"", "r=\"1048576\"")
                    .replace("r=\"A1\"", "r=\"A1048576\"");
                target
                    .start_file(&name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                target.write_all(xml.as_bytes()).unwrap();
            } else {
                target.raw_copy_file(member).unwrap();
            }
        }
        let data = target.finish().unwrap().into_inner();
        let result = edit(
            &data,
            &Edit {
                add_rows: vec![AddRows {
                    sheet: "边界".into(),
                    after: 0,
                    rows: vec![vec!["首行".into()]],
                }],
                check_only: true,
                ..Edit::default()
            },
            None,
        )
        .unwrap();
        assert!(result.bytes.is_none() && result.rejected[0].contains("移出 Excel 的行数上限"));
        assert!(
            shift_formula(
                "SUM(A1048576)",
                "边界",
                "边界",
                Shift::Insert { after: 0, count: 1 }
            )
            .unwrap_err()
            .contains("行数上限")
        );
    }

    #[test]
    fn macro_part_is_preserved_in_xlsm() {
        use crate::edit::Change;

        let mut source = zip::ZipArchive::new(std::io::Cursor::new(BASELINE_INPUT)).unwrap();
        let mut target = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for i in 0..source.len() {
            let name = source.name_for_index(i).unwrap().unwrap().into_owned();
            let mut member = source.by_index(i).unwrap();
            if matches!(name.as_str(), CONTENT_TYPES | WORKBOOK_RELS) {
                let mut xml = String::new();
                member.read_to_string(&mut xml).unwrap();
                let xml = if name == CONTENT_TYPES {
                    xml.replace("spreadsheetml.sheet.main+xml", "ms-excel.sheet.macroEnabled.main+xml")
                        .replace("</Types>", "<Override PartName=\"/xl/vbaProject.bin\" ContentType=\"application/vnd.ms-office.vbaProject\"/></Types>")
                } else {
                    xml.replace("</Relationships>", "<Relationship Id=\"rId99\" Type=\"http://schemas.microsoft.com/office/2006/relationships/vbaProject\" Target=\"vbaProject.bin\"/></Relationships>")
                };
                target.start_file(&name, options).unwrap();
                target.write_all(xml.as_bytes()).unwrap();
            } else {
                target.raw_copy_file(member).unwrap();
            }
        }
        let macro_part = [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1, 0xff, 0];
        target.start_file("xl/vbaProject.bin", options).unwrap();
        target.write_all(&macro_part).unwrap();
        let data = target.finish().unwrap().into_inner();
        let open = crate::Open::new("预算.xlsm");
        assert_eq!(
            crate::Book::open(&data, &open).unwrap().format,
            crate::Format::Xlsm
        );
        let result = crate::edit::edit(
            &data,
            &open,
            &Edit {
                changes: vec![Change {
                    sheet: "预算 表".into(),
                    cell: "B3".into(),
                    value: "3200".into(),
                }],
                ..Edit::default()
            },
        )
        .unwrap();
        let output = result.bytes.unwrap();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&output)).unwrap();
        let mut vba = Vec::new();
        archive
            .by_name("xl/vbaProject.bin")
            .unwrap()
            .read_to_end(&mut vba)
            .unwrap();
        assert_eq!(vba, macro_part);
        assert!(
            part(&output, CONTENT_TYPES)
                .unwrap()
                .unwrap()
                .contains("macroEnabled.main+xml")
        );
        assert!(
            part(&output, WORKBOOK_RELS)
                .unwrap()
                .unwrap()
                .contains("vbaProject.bin")
        );
    }

    /// A sheet as calamine (another reader) sees it: values by (row, col), 1-based.
    fn sheet_of(data: &[u8], name: &str) -> calamine::Range<Data> {
        let mut wb =
            calamine::open_workbook_auto_from_rs(std::io::Cursor::new(data.to_vec())).unwrap();
        wb.worksheet_range(name).unwrap()
    }

    fn value(r: &calamine::Range<Data>, row: u32, col: u32) -> Data {
        r.get_value((row - 1, col - 1))
            .cloned()
            .unwrap_or(Data::Empty)
    }

    fn formula_of_cell(data: &[u8], name: &str, addr: &str) -> String {
        let mut wb =
            calamine::open_workbook_auto_from_rs(std::io::Cursor::new(data.to_vec())).unwrap();
        let (c, r) = parse_addr(addr).unwrap();
        wb.worksheet_formula(name)
            .unwrap()
            .get_value((r - 1, c - 1))
            .cloned()
            .unwrap_or_default()
    }

    #[test]
    fn cells_change_keeping_everything_else() {
        let data = sample_xlsx();
        let b = Workbook::open(&data, None).unwrap();
        // numbers, a date in a date cell, a percent, text, a formula, emptied, a code that stays text, a new cell
        let ops: Vec<Op> = [
            ("B3", "3200"),
            ("C4", "2026-11-05"),
            ("E3", "20%"),
            ("A5", "宽带 <100M> & 电话"),
            ("B5", "=B4+1"),
            ("B4", ""),
            ("E4", "008"),
            ("G9", "新的"),
        ]
        .iter()
        .map(|(c, v)| b.plan_cell("预算 表", c, v).unwrap().op)
        .collect();
        let out = apply(&data, &ops).unwrap();
        let r = sheet_of(&out, "预算 表");
        assert_eq!(value(&r, 3, 2), Data::Float(3200.0));
        assert_eq!(value(&r, 3, 5), Data::Float(0.2));
        assert_eq!(value(&r, 5, 1), Data::String("宽带 <100M> & 电话".into()));
        assert_eq!(value(&r, 4, 5), Data::String("008".into()));
        assert_eq!(value(&r, 9, 7), Data::String("新的".into()));
        assert_eq!(value(&r, 4, 2), Data::Empty);
        assert_eq!(formula_of_cell(&out, "预算 表", "B5"), "B4+1");
        let again = Workbook::open(&out, None).unwrap();
        let (_, text, _) = again.read_rows("预算 表", 1, 100).unwrap();
        assert!(text.contains("C=2026-11-05"), "{text}"); // read back as a date: the format stayed
        assert!(text.contains("A=合计"), "{text}");
        // untouched: the other sheet's bytes, the strings; a full recalc asked, the calc chain gone
        assert_eq!(
            part(&out, "xl/worksheets/sheet2.xml").unwrap(),
            part(&data, "xl/worksheets/sheet2.xml").unwrap()
        );
        assert_eq!(part(&out, STRINGS).unwrap(), part(&data, STRINGS).unwrap());
        assert!(
            part(&out, WORKBOOK)
                .unwrap()
                .unwrap()
                .contains(r#"<calcPr calcId="191029" fullCalcOnLoad="1"/>"#)
        );
        assert!(part(&out, CALC_CHAIN).unwrap().is_none());
        assert!(
            !part(&out, CONTENT_TYPES)
                .unwrap()
                .unwrap()
                .contains("calcChain")
                && !part(&out, WORKBOOK_RELS)
                    .unwrap()
                    .unwrap()
                    .contains("calcChain")
        );
        // the dimension follows; a row kept its look
        let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap().unwrap();
        assert!(
            xml.contains(r#"<dimension ref="A1:G9"/>"#)
                && xml.contains(
                    r#"<row r="1" ht="20" customHeight="1"><c r="A1" s="1" t="s"><v>0</v></c>"#
                ),
            "{xml}"
        );
    }

    #[test]
    fn a_shared_master_going_keeps_its_children() {
        let data = sample_xlsx();
        let b = Workbook::open(&data, None).unwrap();
        let op = b.plan_cell("预算 表", "D3", "1").unwrap().op;
        let out = apply(&data, &[op]).unwrap();
        assert_eq!(formula_of_cell(&out, "预算 表", "D4"), "B4*2");
        assert_eq!(formula_of_cell(&out, "预算 表", "D5"), "B5*2");
        assert_eq!(value(&sheet_of(&out, "预算 表"), 3, 4), Data::Float(1.0));
    }

    #[test]
    fn a_plain_cell_gets_a_date_or_percent_format() {
        let data = sample_xlsx();
        let b = Workbook::open(&data, None).unwrap();
        let ops = vec![
            b.plan_cell("预算 表", "F3", "2026-12-25").unwrap().op,
            b.plan_cell("预算 表", "F4", "50%").unwrap().op,
            b.plan_cell("预算 表", "C3", "'2026-01-01").unwrap().op,
        ];
        let out = apply(&data, &ops).unwrap();
        let again = Workbook::open(&out, None).unwrap();
        let (_, text, _) = again.read_rows("预算 表", 1, 100).unwrap();
        assert!(
            text.contains("F=2026-12-25")
                && text.contains("F=50%")
                && text.contains("C=2026-01-01"),
            "{text}"
        );
        let styles = part(&out, STYLES).unwrap().unwrap();
        assert!(styles.contains(r#"<cellXfs count="6">"#), "{styles}");
        assert_eq!(
            value(&sheet_of(&out, "预算 表"), 3, 3),
            Data::String("2026-01-01".into())
        );
    }

    #[test]
    fn what_cant_change_is_refused() {
        let b = Workbook::open(&sample_xlsx(), None).unwrap();
        assert!(
            b.plan_cell("预算 表", "B1", "x")
                .unwrap_err()
                .contains("改左上角的 A1")
        );
        assert!(
            b.plan_cell("预算 表", "什么", "x")
                .unwrap_err()
                .contains("不是格子")
        );
        assert!(
            b.plan_cell("预算 表", "B3", "=SUM(A1")
                .unwrap_err()
                .contains("括号")
        );
        assert!(
            b.plan_cell("预算 表", "B3", "=A1+")
                .unwrap_err()
                .contains("没写完")
        );
        assert!(
            b.plan_cell("预算 表", "B3", "=FILTER(A1:A3,B1:B3>0)")
                .unwrap_err()
                .contains("FILTER")
        );
        // a formula on its own cell (the 合计 taken past itself)
        assert!(
            b.plan_cell("预算 表", "B6", "=SUM(B3:B6)")
                .unwrap_err()
                .contains("循环引用")
        );
        assert!(
            b.plan_cell("预算 表", "B6", "=SUM(B3:B5)+'预算 表'!B6")
                .unwrap_err()
                .contains("循环引用")
        );
        assert!(b.plan_cell("预算 表", "B6", "=SUM(B3:B5)+引用!B6").is_ok());
        assert!(b.plan_delete("预算 表", 1).unwrap_err().contains("合并"));
        assert!(b.plan_delete("预算 表", 99).is_ok()); // 空行也能删
        assert!(
            b.plan_delete("预算 表", 0)
                .unwrap_err()
                .contains("没有第 0 行")
        );
    }

    #[test]
    fn newer_functions_get_excels_name() {
        let data = sample_xlsx();
        let b = Workbook::open(&data, None).unwrap();
        let out = apply(
            &data,
            &[
                b.plan_cell("预算 表", "F3", "=xlookup(A3,A3:A5,B3:B5)")
                    .unwrap()
                    .op,
                b.plan_cell("预算 表", "F4", r#"=IF(A3="XLOOKUP(",1,2)"#)
                    .unwrap()
                    .op,
            ],
        )
        .unwrap();
        let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap().unwrap();
        assert!(
            xml.contains("<f>_xlfn.XLOOKUP(A3,A3:A5,B3:B5)</f>")
                && xml.contains(r#"IF(A3="XLOOKUP(",1,2)"#),
            "{xml}"
        );
        let (_, text, _) = Workbook::open(&out, None)
            .unwrap()
            .read_rows("预算 表", 3, 3)
            .unwrap();
        assert!(text.contains("F==XLOOKUP(A3,A3:A5,B3:B5)"), "{text}");
    }

    #[test]
    fn adding_rows_moves_whats_below() {
        let data = sample_xlsx();
        let b = Workbook::open(&data, None).unwrap();
        let p = b
            .plan_add(
                "预算 表",
                4,
                &[
                    vec![
                        "水费".into(),
                        "60".into(),
                        "2026-10-20".into(),
                        "=B5*2".into(),
                    ],
                    vec!["电费".into(), "70".into()],
                ],
            )
            .unwrap();
        assert_eq!(
            (p.label.as_str(), p.after.as_str()),
            (
                "表「预算 表」第 4 行后加 2 行",
                "水费 | 60 | 2026-10-20 | =B5*2\n电费 | 70"
            )
        );
        let out = apply(&data, &[p.op]).unwrap();
        let r = sheet_of(&out, "预算 表");
        assert_eq!(value(&r, 5, 1), Data::String("水费".into()));
        assert_eq!(value(&r, 6, 2), Data::Float(70.0));
        assert_eq!(value(&r, 7, 1), Data::String("网费".into()));
        assert_eq!(value(&r, 8, 1), Data::String("合计".into()));
        // the new date got the look of the one above; formulas follow, the total's range grew
        let again = Workbook::open(&out, None).unwrap();
        let (_, text, _) = again.read_rows("预算 表", 5, 5).unwrap();
        assert!(text.contains("C=2026-10-20"), "{text}");
        assert_eq!(formula_of_cell(&out, "预算 表", "B8"), "SUM(B3:B7)");
        assert_eq!(formula_of_cell(&out, "预算 表", "D7"), "B7*2");
        assert_eq!(formula_of_cell(&out, "预算 表", "D4"), "B4*2");
        // other sheets and the defined name too; a reference above stays
        assert_eq!(formula_of_cell(&out, "引用", "A1"), "'预算 表'!B8*2");
        assert_eq!(formula_of_cell(&out, "引用", "B1"), "'预算 表'!B4");
        assert!(
            part(&out, WORKBOOK)
                .unwrap()
                .unwrap()
                .contains("'预算 表'!$B$8")
        );
        // conditional format and its rule
        let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap().unwrap();
        assert!(
            xml.contains(r#"sqref="B3:B7""#) && xml.contains("<formula>B3&gt;100</formula>"),
            "{xml}"
        );
        // added right after the last item: the 合计 below takes it in (Excel would not); another sheet's range stays
        assert_eq!(
            b.ranges_ending_at("预算 表", 5),
            ["表「预算 表」B6（=SUM(B3:B5)）"]
        );
        assert!(b.ranges_ending_at("预算 表", 4).is_empty());
        let out = apply(
            &data,
            &[
                b.plan_add("预算 表", 5, &[vec!["物业费".into(), "150".into()]])
                    .unwrap()
                    .op,
            ],
        )
        .unwrap();
        assert_eq!(formula_of_cell(&out, "预算 表", "B7"), "SUM(B3:B6)");
        assert_eq!(formula_of_cell(&out, "预算 表", "D5"), "B5*2");
        assert_eq!(formula_of_cell(&out, "引用", "A1"), "'预算 表'!B7*2");
    }

    #[test]
    fn a_range_grows_only_from_outside_its_rows() {
        assert_eq!(grown_into("SUM(B3:B5)", "S", "S", 9, 5, 2), "SUM(B3:B7)"); // a total below
        assert_eq!(grown_into("SUM(B5:B3)", "S", "S", 1, 5, 1), "SUM(B6:B3)"); // above, written backwards
        assert!(!grows_into("SUM(B3:B5)", "S", "S", 5, 5)); // a running total inside the rows
        assert!(
            !grows_into("SUM(B3:D3)", "S", "S", 9, 3)
                && !grows_into("B5*2", "S", "S", 9, 5)
                && !grows_into("其他!B3:B5", "S", "S", 9, 5)
        );
        assert!(grows_into("'S'!B3:B5", "S", "S", 9, 5));
    }

    #[test]
    fn deleting_rows_moves_whats_below() {
        let data = sample_xlsx();
        let b = Workbook::open(&data, None).unwrap();
        let p = b.plan_delete("预算 表", 4).unwrap();
        assert!(p.before.starts_with("A=水电 | B=120.5"), "{}", p.before);
        let out = apply(&data, &[p.op]).unwrap();
        let r = sheet_of(&out, "预算 表");
        assert_eq!(value(&r, 4, 1), Data::String("网费".into()));
        assert_eq!(value(&r, 5, 1), Data::String("合计".into()));
        assert_eq!(formula_of_cell(&out, "预算 表", "B5"), "SUM(B3:B4)");
        assert_eq!(formula_of_cell(&out, "预算 表", "D4"), "B4*2");
        // a cell that pointed at the deleted row
        assert_eq!(formula_of_cell(&out, "引用", "B1"), "'预算 表'!#REF!");
        assert_eq!(formula_of_cell(&out, "引用", "A1"), "'预算 表'!B5*2");
        let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap().unwrap();
        assert!(xml.contains(r#"sqref="B3:B4""#), "{xml}");
    }

    #[test]
    fn several_changes_use_the_numbers_as_read() {
        let data = sample_xlsx();
        let b = Workbook::open(&data, None).unwrap();
        let ops = vec![
            b.plan_delete("预算 表", 3).unwrap().op,
            b.plan_add("预算 表", 5, &[vec!["加的".into()]]).unwrap().op,
            b.plan_cell("预算 表", "B5", "90").unwrap().op,
            b.plan_delete("预算 表", 4).unwrap().op,
        ];
        let out = apply(&data, &ops).unwrap();
        let r = sheet_of(&out, "预算 表");
        assert_eq!(value(&r, 3, 1), Data::String("网费".into()));
        assert_eq!(value(&r, 3, 2), Data::Float(90.0));
        assert_eq!(value(&r, 4, 1), Data::String("加的".into()));
        assert_eq!(value(&r, 5, 1), Data::String("合计".into()));
        // 加一行、删一行 around the total: it sums what is left
        let out = apply(
            &data,
            &[
                b.plan_delete("预算 表", 4).unwrap().op,
                b.plan_add("预算 表", 5, &[vec!["物业费".into(), "150".into()]])
                    .unwrap()
                    .op,
            ],
        )
        .unwrap();
        assert_eq!(
            (
                value(&sheet_of(&out, "预算 表"), 5, 1),
                formula_of_cell(&out, "预算 表", "B6")
            ),
            (Data::String("物业费".into()), "SUM(B3:B5)".into())
        );
    }

    #[test]
    fn a_sheet_with_a_chart_keeps_its_rows() {
        let chart = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="r"><sheetData><row r="1"><c r="A1"><v>1</v></c></row><row r="2"><c r="A2"><v>2</v></c></row></sheetData><drawing r:id="rId1"/></worksheet>"#;
        let locked = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData><sheetProtection sheet="1"/></worksheet>"#;
        let spanning = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1"><f>SUM(a:b!A1)</f></c></row></sheetData></worksheet>"#;
        let workbook = r#"<workbook xmlns="m" xmlns:r="r"><sheets><sheet name="图" sheetId="1" r:id="rId1"/><sheet name="锁" sheetId="2" r:id="rId2"/><sheet name="跨" sheetId="3" r:id="rId3"/></sheets></workbook>"#;
        let rels = r#"<Relationships xmlns="p"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="/xl/worksheets/sheet3.xml"/></Relationships>"#;
        let data = zipped(&[
            (WORKBOOK, workbook),
            (WORKBOOK_RELS, rels),
            ("xl/worksheets/sheet1.xml", chart),
            ("xl/worksheets/sheet2.xml", locked),
            ("xl/worksheets/sheet3.xml", spanning),
        ]);
        let b = Workbook::open(&data, None).unwrap();
        assert!(b.plan_cell("图", "A1", "9").is_ok());
        assert!(b.plan_delete("图", 1).unwrap_err().contains("图表或图片"));
        assert!(b.plan_cell("锁", "A1", "9").unwrap_err().contains("保护"));
        assert!(
            b.plan_add("跨", 1, &[vec!["x".into()]])
                .unwrap_err()
                .contains("跨几张表")
        );
        assert!(b.sheets[1].protected && !b.sheets[0].fixed.is_empty());
        // no calcPr yet: one is added after the sheets
        let out = apply(&data, &[b.plan_cell("图", "A1", "9").unwrap().op]).unwrap();
        assert!(
            part(&out, WORKBOOK)
                .unwrap()
                .unwrap()
                .contains(r#"</sheets><calcPr fullCalcOnLoad="1"/>"#)
        );
    }

    #[test]
    fn references_move_the_way_excel_moves_them() {
        let ins = Shift::Insert { after: 5, count: 2 };
        let del = Shift::Delete(&[5]);
        let f = |s: &str, m| shift_formula(s, "S", "S", m).unwrap();
        assert_eq!(f("A5+A6+$B$7", ins), "A5+A8+$B$9");
        assert_eq!(f("SUM(A1:A10)", ins), "SUM(A1:A12)");
        assert_eq!(f("A5+A6", del), "#REF!+A5");
        assert_eq!(f("SUM(A5:A9)", del), "SUM(A5:A8)");
        assert_eq!(f("SUM(A1:A5)", del), "SUM(A1:A4)");
        assert_eq!(f("SUM(A5:A5)", del), "SUM(#REF!)");
        assert_eq!(f("SUM(6:9)+SUM(A:A)", ins), "SUM(8:11)+SUM(A:A)");
        assert_eq!(
            f(r#"IF(A9="A9",LOG10(A9),TAXES2024)"#, del),
            r#"IF(A8="A9",LOG10(A8),TAXES2024)"#
        );
        assert_eq!(
            shift_formula("别的!A9+A9", "S", "S", del).unwrap(),
            "别的!A9+A8"
        );
        assert_eq!(
            shift_formula("'S'!A9+A9", "别的", "S", del).unwrap(),
            "'S'!A8+A9"
        );
        assert_eq!(
            shift_formula("[1]S!A9+A9", "S", "S", del).unwrap(),
            "[1]S!A9+A8"
        );
        assert_eq!(
            translate("$A$1+A1+B$2+$C3+SUM(A1:A2)", 1, 2),
            "$A$1+B3+C$2+$C5+SUM(B3:B4)"
        );
        assert_eq!(
            moved_sqref("A1:B3 D9", Shift::Delete(&[5])).unwrap(),
            "A1:B3 D8"
        );
        assert_eq!(moved_sqref("A5", Shift::Delete(&[5])), None);
    }

    #[test]
    fn dates_both_ways() {
        assert_eq!(serial_text(46296.0, false), "2026-10-01");
        assert_eq!(serial_text(46296.5, false), "2026-10-01 12:00");
        assert_eq!(serial_text(44835.0, true), "2026-10-02");
        assert_eq!(serial_text(0.25, false), "06:00");
        assert_eq!(parse_date("2026-10-01", false), Some(46296.0));
        assert_eq!(parse_date("2026/10/1 12:00", false), Some(46296.5));
        assert_eq!(parse_date("2026-02-30", false), None);
        assert_eq!(parse_date("26-1-1", false), None);
    }

    #[test]
    fn a_new_workbook() {
        let sheets = clean_sheets(vec![
            NewSheet {
                name: "预算/十月".into(),
                rows: vec![
                    vec![
                        "项目".into(),
                        "金额".into(),
                        "日期".into(),
                        "比例".into(),
                        "两倍".into(),
                    ],
                    vec![
                        "房租".into(),
                        "3000".into(),
                        "2026-10-01".into(),
                        "12.5%".into(),
                        "=B2*2".into(),
                    ],
                    vec!["编号".into(), "'007".into()],
                ],
            },
            NewSheet {
                name: "预算 十月".into(),
                rows: vec![vec!["x".into()]],
            },
        ]);
        assert_eq!(sheets[0].name, "预算 十月");
        assert_eq!(sheets[1].name, "预算 十月 2");
        let data = new_xlsx(&sheets, None).unwrap();
        let r = sheet_of(&data, "预算 十月");
        assert_eq!(value(&r, 1, 1), Data::String("项目".into()));
        assert_eq!(value(&r, 2, 2), Data::Float(3000.0));
        assert_eq!(value(&r, 2, 4), Data::Float(0.125));
        assert_eq!(value(&r, 3, 2), Data::String("007".into()));
        assert_eq!(formula_of_cell(&data, "预算 十月", "E2"), "B2*2");
        let b = Workbook::open(&data, None).unwrap();
        let (_, text, _) = b.read_rows("预算 十月", 1, 9).unwrap();
        assert!(
            text.contains("C=2026-10-01") && text.contains("D=12.5%"),
            "{text}"
        );
        // what it made can be changed like any other
        let out = apply(
            &data,
            &[
                b.plan_add("预算 十月", 2, &[vec!["水费".into(), "60".into()]])
                    .unwrap()
                    .op,
            ],
        )
        .unwrap();
        assert_eq!(
            value(&sheet_of(&out, "预算 十月"), 3, 1),
            Data::String("水费".into())
        );
        assert!(preview(&sheets).contains("| 房租 | 3000 | 2026-10-01 | 12.5% | =B2*2 |"));
        assert!(new_xlsx(&[], None).is_err());
    }

    // ---------- 审核后补的 ----------

    const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

    /// 带内容类型、样式的小工作簿：`sheets` 是 (表名, worksheet 里面的 XML)。
    fn book_of(sheets: &[(&str, &str)], extra: &[(&str, &str)], workbook_tail: &str) -> Vec<u8> {
        let list: String = sheets
            .iter()
            .enumerate()
            .map(|(i, (n, _))| {
                format!(
                    r#"<sheet name="{}" sheetId="{}" r:id="rId{}"/>"#,
                    esc_attr(n),
                    i + 1,
                    i + 1
                )
            })
            .collect();
        let rels: String = (1..=sheets.len()).map(|i| format!(r#"<Relationship Id="rId{i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{i}.xml"/>"#)).collect();
        let types: String = (1..=sheets.len()).map(|i| format!(r#"<Override PartName="/xl/worksheets/sheet{i}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#)).collect();
        let mut parts: Vec<(String, String)> = vec![
            (CONTENT_TYPES.into(), format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>{types}</Types>"#)),
            ("_rels/.rels".into(), r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#.into()),
            (WORKBOOK.into(), format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="{MAIN}" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>{list}</sheets>{workbook_tail}</workbook>"#)),
            (WORKBOOK_RELS.into(), format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rels}<Relationship Id="rId100" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#)),
            (STYLES.into(), format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><styleSheet xmlns="{MAIN}"><fonts count="1"><font><sz val="11"/></font></fonts><fills count="1"><fill><patternFill patternType="none"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/></cellXfs></styleSheet>"#)),
        ];
        for (i, (_, body)) in sheets.iter().enumerate() {
            parts.push((
                format!("xl/worksheets/sheet{}.xml", i + 1),
                format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="{MAIN}">{body}</worksheet>"#),
            ));
        }
        for (n, t) in extra {
            parts.push((n.to_string(), t.to_string()));
        }
        let refs: Vec<(&str, &str)> = parts
            .iter()
            .map(|(n, t)| (n.as_str(), t.as_str()))
            .collect();
        zipped(&refs)
    }

    /// 第 1..=n 行，A 列是行号。
    fn numbered(n: u32) -> String {
        let rows: String = (1..=n)
            .map(|r| format!(r#"<row r="{r}"><c r="A{r}"><v>{r}</v></c></row>"#))
            .collect();
        format!("<sheetData>{rows}</sheetData>")
    }

    fn one_change(cell: &str, value: &str) -> Edit {
        Edit {
            changes: vec![crate::edit::Change {
                sheet: String::new(),
                cell: cell.into(),
                value: value.into(),
            }],
            ..Edit::default()
        }
    }

    /// 把 ZIP 头里这个部件解压后的大小改成假的 `size`（本地头和中央目录都改）。
    fn lie_about_size(mut data: Vec<u8>, name: &str, size: u32) -> Vec<u8> {
        let le = |d: &[u8], at: usize| u16::from_le_bytes([d[at], d[at + 1]]) as usize;
        let mut i = 0;
        while i + 4 <= data.len() {
            let (name_len_at, name_at, size_at) = match &data[i..i + 4] {
                b"PK\x03\x04" => (26, 30, 22),
                b"PK\x01\x02" => (28, 46, 24),
                _ => {
                    i += 1;
                    continue;
                }
            };
            let n = le(&data, i + name_len_at);
            if data.get(i + name_at..i + name_at + n) == Some(name.as_bytes()) {
                data[i + size_at..i + size_at + 4].copy_from_slice(&size.to_le_bytes());
            }
            i += 4;
        }
        data
    }

    #[test]
    fn a_part_is_limited_by_what_it_unpacks_to() {
        let data = book_of(&[("S", &numbered(300))], &[], "");
        let data = lie_about_size(data, "xl/worksheets/sheet1.xml", 1500);
        let mut open = crate::Open::new("x.xlsx");
        open.limits.max_part = 2000;
        // ZIP 头说得比真的小：zip 包自己就按声明的大小停下，算坏了，不会一直解压下去
        let result = crate::edit::edit(&data, &open, &one_change("A1", "9"));
        assert!(matches!(result, Err(Error::Damaged { .. })), "{result:?}");
        // 调用方的上限比部件小：报太大，不说坏了
        let honest = book_of(&[("S", &numbered(300))], &[], "");
        let result = Workbook::read(&honest, 2000, None);
        assert!(
            matches!(result, Err(Error::TooLarge { .. })),
            "{:?}",
            result.err()
        );
    }

    #[test]
    fn other_sheets_rules_follow_a_move() {
        let rules = r#"<dataValidations count="1"><dataValidation type="list" sqref="D2:D10"><formula1>Lists!$A$1:$A$3</formula1></dataValidation></dataValidations>"#;
        let data = book_of(
            &[
                ("Data", &format!("{}{rules}", numbered(2))),
                ("Lists", &numbered(3)),
            ],
            &[],
            "",
        );
        let b = Workbook::open(&data, None).unwrap();
        let out = apply(
            &data,
            &[b.plan_add("Lists", 1, &[vec!["新".into()]]).unwrap().op],
        )
        .unwrap();
        let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap().unwrap();
        assert!(
            xml.contains("<formula1>Lists!$A$1:$A$4</formula1>"),
            "{xml}"
        );
    }

    #[test]
    fn charts_pivots_and_extended_rules_elsewhere_keep_rows() {
        let chart = r#"<c:chartSpace xmlns:c="c"><c:chart><c:plotArea><c:barChart><c:ser><c:val><c:numRef><c:f>Lists!$A$1:$A$3</c:f></c:numRef></c:val></c:ser></c:barChart></c:plotArea></c:chart></c:chartSpace>"#;
        let pivot = r#"<pivotCacheDefinition xmlns="m"><cacheSource type="worksheet"><worksheetSource ref="A1:A3" sheet="Lists"/></cacheSource></pivotCacheDefinition>"#;
        let ext = r#"<extLst><ext uri="x"><x14:dataValidations xmlns:x14="x14" xmlns:xm="xm"><x14:dataValidation><x14:formula1><xm:f>Lists!$A$1:$A$3</xm:f></x14:formula1><xm:sqref>D2</xm:sqref></x14:dataValidation></x14:dataValidations></ext></extLst>"#;
        let add = |data: &[u8], sheet: &str| {
            Workbook::open(data, None)
                .unwrap()
                .plan_add(sheet, 1, &[vec!["新".into()]])
                .map(|_| ())
        };
        let data = book_of(
            &[("Data", &numbered(2)), ("Lists", &numbered(3))],
            &[("xl/charts/chart1.xml", chart)],
            "",
        );
        assert!(add(&data, "Lists").unwrap_err().contains("图表"));
        assert!(add(&data, "Data").is_ok());
        let data = book_of(
            &[("Data", &numbered(2)), ("Lists", &numbered(3))],
            &[("xl/pivotCache/pivotCacheDefinition1.xml", pivot)],
            "",
        );
        assert!(add(&data, "Lists").unwrap_err().contains("透视表"));
        let data = book_of(
            &[
                ("Data", &format!("{}{ext}", numbered(2))),
                ("Lists", &numbered(3)),
            ],
            &[],
            "",
        );
        assert!(add(&data, "Lists").unwrap_err().contains("表「Data」"));
    }

    #[test]
    fn lowercase_references_are_written_in_capitals() {
        let data = book_of(&[("S", &numbered(5))], &[], "");
        let b = Workbook::open(&data, None).unwrap();
        let out = apply(
            &data,
            &[
                b.plan_cell("S", "B1", "=sum(a2:a4)").unwrap().op,
                b.plan_add("S", 1, &[vec!["9".into()]]).unwrap().op,
            ],
        )
        .unwrap();
        assert_eq!(formula_of_cell(&out, "S", "B1"), "SUM(A3:A5)");
        assert!(
            b.plan_cell("S", "A1", "=a1+1")
                .unwrap_err()
                .contains("循环引用")
        );
        assert_eq!(
            formula_for_file(
                r#"if(a1="abc",'my sheet'!a1,Tbl[[#this row],[col]],_xlfn.ifna(b2,0))"#
            )
            .unwrap(),
            r#"IF(A1="abc",'my sheet'!A1,TBL[[#this row],[col]],_xlfn.IFNA(B2,0))"#
        );
    }

    #[test]
    fn new_rows_take_height_and_looks_but_stay_visible() {
        let sheet = r#"<sheetData><row r="1"><c r="A1"><v>1</v></c></row><row r="2" ht="30" customHeight="1" hidden="1" outlineLevel="1" collapsed="1"><c r="A2"><v>2</v></c></row></sheetData>"#;
        let data = book_of(&[("S", sheet)], &[], "");
        let b = Workbook::open(&data, None).unwrap();
        let out = apply(
            &data,
            &[b.plan_add("S", 2, &[vec!["3".into()]]).unwrap().op],
        )
        .unwrap();
        let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap().unwrap();
        assert!(
            xml.contains(r#"<row r="3" ht="30" customHeight="1">"#),
            "{xml}"
        );
    }

    #[test]
    fn whole_column_ranges_stop_at_the_last_row() {
        let ins = Shift::Insert { after: 5, count: 2 };
        let del = Shift::Delete(&[5]);
        let f = |s: &str, m| shift_formula(s, "S", "S", m);
        assert_eq!(f("SUM(A2:A1048576)", ins).unwrap(), "SUM(A2:A1048576)");
        assert_eq!(f("SUM(A9:A1048576)", ins).unwrap(), "SUM(A11:A1048576)");
        assert_eq!(f("SUM(9:1048576)", ins).unwrap(), "SUM(11:1048576)");
        assert_eq!(f("SUM(A2:A1048576)", del).unwrap(), "SUM(A2:A1048576)");
        assert!(f("SUM(A2:A1048575)", ins).is_err());
        let rules = r#"<dataValidations count="1"><dataValidation type="whole" sqref="B2:B1048576"><formula1>0</formula1></dataValidation></dataValidations>"#;
        let data = book_of(&[("S", &format!("{}{rules}", numbered(5)))], &[], "");
        let b = Workbook::open(&data, None).unwrap();
        let out = apply(
            &data,
            &[b.plan_add("S", 1, &[vec!["9".into()]]).unwrap().op],
        )
        .unwrap();
        let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap().unwrap();
        assert!(xml.contains(r#"sqref="B3:B1048576""#), "{xml}");
    }

    #[test]
    fn dates_excel_cannot_show_stay_text() {
        let t = |v: &str, d1904| typed(v, None, false, false, d1904).unwrap();
        assert_eq!(t("1900-01-01", false), Typed::Text("1900-01-01".into()));
        assert_eq!(t("1899-12-31", false), Typed::Text("1899-12-31".into()));
        assert_eq!(t("1900-03-01", false), Typed::Date(61.0));
        assert_eq!(t("1904-01-02", true), Typed::Date(1.0));
        assert_eq!(t("1903-12-31", true), Typed::Text("1903-12-31".into()));
    }

    #[test]
    fn text_that_looks_like_an_ooxml_escape_survives() {
        let text = "_x0041_ 和 _x005f_";
        let data = book_of(&[("S", &numbered(2))], &[], "");
        let out = crate::edit::edit(&data, &crate::Open::new("x.xlsx"), &one_change("A1", text))
            .unwrap()
            .bytes
            .unwrap();
        assert_eq!(value(&sheet_of(&out, "S"), 1, 1), Data::String(text.into()));
        let made = create(
            &[NewSheet {
                name: "S".into(),
                rows: vec![vec!["h".into()], vec![text.into()]],
            }],
            None,
        )
        .unwrap()
        .bytes
        .unwrap();
        assert_eq!(
            value(&sheet_of(&made, "S"), 2, 1),
            Data::String(text.into())
        );
    }

    #[test]
    fn functions_newer_than_the_file_format() {
        assert_eq!(
            formula_for_file("IFNA(A1,0)+STDEV.S(A1:A2)+CEILING.MATH(1)+DAYS(A1,A2)").unwrap(),
            "_xlfn.IFNA(A1,0)+_xlfn.STDEV.S(A1:A2)+_xlfn.CEILING.MATH(1)+_xlfn.DAYS(A1,A2)"
        );
        assert!(formula_for_file("TEXTSPLIT(A1,\",\")").is_err());
        assert!(formula_for_file("VSTACK(A1:A2,B1:B2)").is_err());
        assert!(formula_for_file("LET(x,1,x+1)").is_err());
    }

    #[test]
    fn a_new_header_keeps_dates_and_percents() {
        let made = create(
            &[NewSheet {
                name: "S".into(),
                rows: vec![
                    vec!["2026-10-01".into(), "12.5%".into(), "名".into()],
                    vec!["a".into(), "b".into(), "c".into()],
                ],
            }],
            None,
        )
        .unwrap()
        .bytes
        .unwrap();
        let (_, text, _) = Workbook::open(&made, None)
            .unwrap()
            .read_rows("S", 1, 1)
            .unwrap();
        assert!(
            text.contains("A=2026-10-01") && text.contains("B=12.5%"),
            "{text}"
        );
    }

    #[test]
    fn an_empty_row_can_go() {
        let sheet = r#"<sheetData><row r="1"><c r="A1"><f>A5</f></c></row><row r="2"><c r="A2"><v>2</v></c></row><row r="5"><c r="A5"><v>5</v></c></row></sheetData>"#;
        let data = book_of(&[("S", sheet)], &[], "");
        let b = Workbook::open(&data, None).unwrap();
        let out = apply(&data, &[b.plan_delete("S", 3).unwrap().op]).unwrap();
        assert_eq!(value(&sheet_of(&out, "S"), 4, 1), Data::Float(5.0));
        assert_eq!(formula_of_cell(&out, "S", "A1"), "A4");
    }

    #[test]
    fn shared_formulas_elsewhere_expand_for_quoted_names() {
        let used = r#"<sheetData><row r="1"><c r="B1"><f t="shared" ref="B1:B10" si="0">'Bob''s'!A1</f></c></row><row r="10"><c r="B10"><f t="shared" si="0"/></c></row></sheetData>"#;
        let data = book_of(&[("Bob's", &numbered(12)), ("Use", used)], &[], "");
        let b = Workbook::open(&data, None).unwrap();
        let out = apply(
            &data,
            &[b.plan_add("Bob's", 5, &[vec!["9".into()]]).unwrap().op],
        )
        .unwrap();
        assert_eq!(formula_of_cell(&out, "Use", "B10"), "'Bob''s'!A11");
        assert_eq!(formula_of_cell(&out, "Use", "B1"), "'Bob''s'!A1");
    }

    #[test]
    fn full_recalc_goes_after_empty_function_groups() {
        let data = book_of(&[("S", &numbered(2))], &[], "<functionGroups/>");
        let b = Workbook::open(&data, None).unwrap();
        let out = apply(&data, &[b.plan_cell("S", "A1", "9").unwrap().op]).unwrap();
        let wb = part(&out, WORKBOOK).unwrap().unwrap();
        assert!(
            wb.contains(r#"<functionGroups/><calcPr fullCalcOnLoad="1"/>"#),
            "{wb}"
        );
    }

    #[test]
    fn a_total_on_another_sheet_grows_too() {
        let sum = r#"<sheetData><row r="1"><c r="A1"><f>SUM(Data!A2:A5)</f></c></row></sheetData>"#;
        let data = book_of(&[("Data", &numbered(5)), ("Sum", sum)], &[], "");
        let b = Workbook::open(&data, None).unwrap();
        let out = apply(
            &data,
            &[b.plan_add("Data", 5, &[vec!["9".into()]]).unwrap().op],
        )
        .unwrap();
        assert_eq!(formula_of_cell(&out, "Sum", "A1"), "SUM(Data!A2:A6)");
        let warned = b.ranges_ending_at("Data", 5);
        assert!(
            warned.iter().any(|w| w.contains("表「Sum」A1")),
            "{warned:?}"
        );
    }

    #[test]
    fn a_preview_runs_every_check() {
        let mut open = crate::Open::new("预算.xlsx");
        open.limits.max_file = BASELINE_INPUT.len() as u64;
        let request = Edit {
            add_rows: vec![crate::edit::AddRows {
                sheet: "预算 表".into(),
                after: 5,
                rows: vec![vec!["很长很长的一行字".repeat(20); 8]; 50],
            }],
            check_only: true,
            ..Edit::default()
        };
        let result = crate::edit::edit(BASELINE_INPUT, &open, &request);
        assert!(matches!(result, Err(Error::TooLarge { .. })), "{result:?}");
    }

    #[test]
    fn plain_messages() {
        let spanning =
            r#"<sheetData><row r="1"><c r="A1"><f>SUM(a:b!A1)</f></c></row></sheetData>"#;
        let odd = r#"<sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData><conditionalFormatting sqref="A:A"><cfRule type="expression" priority="1"><formula>A1&gt;0</formula></cfRule></conditionalFormatting>"#;
        let data = book_of(&[("跨", spanning), ("怪", odd)], &[], "");
        let b = Workbook::open(&data, None).unwrap();
        let why = b.plan_add("跨", 1, &[vec!["x".into()]]).unwrap_err();
        assert!(why.contains("A1：公式里有跨几张表的引用"), "{why}");
        let request = Edit {
            add_rows: vec![crate::edit::AddRows {
                sheet: "怪".into(),
                after: 1,
                rows: vec![vec!["x".into()]],
            }],
            ..Edit::default()
        };
        let result = crate::edit::edit(&data, &crate::Open::new("x.xlsx"), &request).unwrap();
        assert!(
            !result.rejected.is_empty() && !result.rejected[0].contains("密码"),
            "{:?}",
            result.rejected
        );
    }

    /// 新行里的公式按「只做完这一组插入」的行号；同一批别的增删照常挪它。
    fn added_with(rows: u32, ops: impl Fn(&Workbook) -> Vec<Op>) -> Vec<u8> {
        let data = book_of(&[("S", &numbered(rows))], &[], "");
        let b = Workbook::open(&data, None).unwrap();
        apply(&data, &ops(&b)).unwrap()
    }

    #[test]
    fn a_new_row_formula_counts_rows_after_its_own_insert() {
        // 第 1 行后加 `=A5`：只做完这次插入时的第 5 行 = 原第 4 行；第 3 行后又加了一行，它最后在第 6 行
        let out = added_with(6, |b| {
            vec![
                b.plan_add("S", 3, &[vec!["x".into()]]).unwrap().op,
                b.plan_add("S", 1, &[vec!["=A5".into()]]).unwrap().op,
            ]
        });
        assert_eq!(formula_of_cell(&out, "S", "A2"), "A6");
        assert_eq!(value(&sheet_of(&out, "S"), 6, 1), Data::Float(4.0));
    }

    #[test]
    fn a_new_row_can_point_at_itself_among_other_moves() {
        // 第 4 行后加一行：B 指它自己的 A（第 5 行），再加原第 8 行（这时是第 9 行）；
        // 同一批：删第 2 行（在它上面）、第 6 行后加一行、删第 7 行（都在它下面）
        let out = added_with(8, |b| {
            vec![
                b.plan_delete("S", 2).unwrap().op,
                b.plan_add("S", 4, &[vec!["7".into(), "=A5*2+A9".into()]])
                    .unwrap()
                    .op,
                b.plan_add("S", 6, &[vec!["x".into()]]).unwrap().op,
                b.plan_delete("S", 7).unwrap().op,
            ]
        });
        let r = sheet_of(&out, "S");
        assert_eq!(value(&r, 4, 1), Data::Float(7.0));
        assert_eq!(value(&r, 8, 1), Data::Float(8.0));
        assert_eq!(formula_of_cell(&out, "S", "B4"), "A4*2+A8");
    }

    #[test]
    fn new_rows_of_one_insert_point_at_each_other() {
        let out = added_with(4, |b| {
            vec![
                b.plan_delete("S", 1).unwrap().op,
                b.plan_add("S", 2, &[vec!["1".into()], vec!["=A3+1".into()]])
                    .unwrap()
                    .op,
            ]
        });
        assert_eq!(value(&sheet_of(&out, "S"), 2, 1), Data::Float(1.0));
        assert_eq!(formula_of_cell(&out, "S", "A3"), "A2+1");
    }

    #[test]
    fn a_new_row_pointing_at_a_deleted_row_gets_ref() {
        // 第 2 行后加 `=A5`（原第 4 行），同一批删了第 4 行
        let out = added_with(6, |b| {
            vec![
                b.plan_add("S", 2, &[vec!["=A5+A6".into()]]).unwrap().op,
                b.plan_delete("S", 4).unwrap().op,
            ]
        });
        assert_eq!(formula_of_cell(&out, "S", "A3"), "#REF!+A5");
    }

    /// A 列 1–12、B1 一条合计；走公开入口（独立核对），交回 B1 写出的公式。
    fn total_after(total: &str, adds: &[u32], deletes: &[u32]) -> String {
        let rows: String = (1..=12)
            .map(|r| {
                let b = if r == 1 {
                    format!("<c r=\"B1\"><f>{total}</f></c>")
                } else {
                    String::new()
                };
                format!(r#"<row r="{r}"><c r="A{r}"><v>{r}</v></c>{b}</row>"#)
            })
            .collect();
        let data = book_of(&[("S", &format!("<sheetData>{rows}</sheetData>"))], &[], "");
        let request = Edit {
            add_rows: adds
                .iter()
                .map(|&after| crate::edit::AddRows {
                    sheet: String::new(),
                    after,
                    rows: vec![vec!["100".into()]],
                })
                .collect(),
            delete_rows: vec![crate::edit::DeleteRows {
                sheet: String::new(),
                rows: deletes.to_vec(),
            }],
            ..Edit::default()
        };
        let result = crate::edit::edit(&data, &crate::Open::new("x.xlsx"), &request).unwrap();
        assert!(result.rejected.is_empty(), "{:?}", result.rejected);
        formula_of_cell(&result.bytes.unwrap(), "S", "B1")
    }

    #[test]
    fn inserts_and_deletes_do_not_depend_on_order() {
        // 插在被删的两行中间：新行留在范围里，原来两行删掉后剩它
        assert_eq!(total_after("SUM(A2:A3)", &[2], &[2, 3]), "SUM(A2:A2)");
        // 插在被删行正后面
        assert_eq!(total_after("SUM(A2:A12)", &[3], &[3]), "SUM(A2:A12)");
        // 插在被删的一段前一行之后、删的行挨着
        assert_eq!(total_after("SUM(A2:A12)", &[4], &[4, 5]), "SUM(A2:A11)");
        // 插在两条被删行中间、一次两处插入
        assert_eq!(
            total_after("SUM(A2:A12)", &[6, 9], &[6, 7, 10]),
            "SUM(A2:A11)"
        );
        // 加在范围最后一行后面（合计扩进来），同时删掉最后一行
        assert_eq!(total_after("SUM(A2:A12)", &[12], &[12]), "SUM(A2:A12)");
        // 插在范围上面、删范围里第一行
        assert_eq!(total_after("SUM(A3:A5)", &[1], &[3]), "SUM(A4:A5)");
    }

    #[test]
    fn many_deleted_rows_move_once() {
        let rows: String = (1..=60)
            .map(|r| {
                format!(
                    r#"<row r="{r}"><c r="A{r}"><v>{r}</v></c><c r="B{r}"><f>A{r}*2</f></c></row>"#
                )
            })
            .collect();
        let sheet = format!(
            r#"<sheetData>{rows}<row r="61"><c r="A61"><f>SUM(A1:A60)</f></c></row></sheetData><conditionalFormatting sqref="C20:C30"><cfRule type="expression" priority="1"><formula>A20&gt;0</formula></cfRule></conditionalFormatting>"#
        );
        let data = book_of(
            &[
                ("S", &sheet),
                (
                    "T",
                    r#"<sheetData><row r="1"><c r="A1"><f>S!A40+SUM(S!A2:A9)</f></c></row></sheetData>"#,
                ),
            ],
            &[],
            "",
        );
        let gone: Vec<u32> = (2..=40).step_by(2).collect();
        let b = Workbook::open(&data, None).unwrap();
        let ops: Vec<Op> = gone
            .iter()
            .map(|&r| b.plan_delete("S", r).unwrap().op)
            .collect();
        let at_once = apply(&data, &ops).unwrap();
        let mut one_by_one = data.clone();
        for &r in gone.iter().rev() {
            let b = Workbook::open(&one_by_one, None).unwrap();
            one_by_one = apply(&one_by_one, &[b.plan_delete("S", r).unwrap().op]).unwrap();
        }
        for sheet in ["xl/worksheets/sheet1.xml", "xl/worksheets/sheet2.xml"] {
            assert_eq!(
                part(&at_once, sheet).unwrap(),
                part(&one_by_one, sheet).unwrap()
            );
        }
        // 一批删光一段条件格式：拒绝，不留下错的范围
        let small = book_of(
            &[(
                "S",
                &format!(
                    "{}{}",
                    numbered(6),
                    r#"<conditionalFormatting sqref="C3:C4"><cfRule type="expression" priority="1"><formula>A3&gt;0</formula></cfRule></conditionalFormatting>"#
                ),
            )],
            &[],
            "",
        );
        let b = Workbook::open(&small, None).unwrap();
        let ops: Vec<Op> = [3, 4]
            .iter()
            .map(|&r| b.plan_delete("S", r).unwrap().op)
            .collect();
        assert!(apply(&small, &ops).is_err());
    }
}
