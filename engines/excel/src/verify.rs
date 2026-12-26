//! 独立核对：用另一个读法（calamine）把同一份文件再读一遍，逐格比值和公式。
//! 读入用 against_calamine 检查（`read`）。写出用 compare：自己算出整批改动后每格应该是什么（不借写入器的代码），
//! 核对通过才交文件。设格式的核对在 `format`，工作表、图表、表格对象各有一份。
//! 这里的文件都不许 `use` 写入器（`crate::edit::ooxml`、`crate::format::write`、`crate::sheets` 的写入、
//! `crate::chart` 的写出），`tests/rules.rs` 守着。

use crate::addr::{MAX_COL, MAX_ROW, col_name, col_number};
use crate::error::{Error, Result};
use crate::value::{OFFSET_1904, parse_date};
use calamine::{Data, Reader};
use std::collections::{HashMap, HashSet};
use std::io::Cursor;

mod bulk;
mod chart_doc;
pub(crate) mod chart_ex;
mod chart_part;
mod charts;
mod columns;
mod copy;
mod cut;
pub(crate) mod format;
mod images;
mod links;
mod names;
mod notes;
mod pivot_edit;
mod pivots;
mod pkg;
mod plain;
mod read;
mod req;
mod rules;
mod sheets;
mod structured;
mod table;
mod tables;
mod tail;

/// 核对不过（各核对文件共用）。
fn fail<T>() -> Result<T> {
    Err(Error::VerifyFailed)
}

/// 名字一样（大小写不算）。
fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

pub(crate) use chart_part::{
    chart_axes, chart_data_kept, chart_series, chart_workbook, chart_xml, check_chart_workbook,
};
pub use chart_part::{chart_data, chart_part, chart_part_with_cancel};
pub use charts::charts;
pub(crate) use charts::charts_with;
pub use format::compare as compare_format;
pub use images::images;
pub(crate) use plain::{plain, prefixes_gone};
pub use read::{Problem, against_calamine};
pub use sheets::compare_sheets;
pub use table::table;

fn close(a: f64, b: f64) -> bool {
    a == b || (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

// ---------- 写出后的独立核对 ----------
//
// 不借写入器（`edit::ooxml`）的任何函数：值的认法、行的去向、公式里引用的换算都在这里另写一份，
// 用 calamine 读新旧两份文件来比。比的是格子的值、公式（规范化后）、合并格、定义的名称和表的清单；
// 样式（数字格式、字体、行高列宽）、条件格式、数据验证、超链接、筛选 calamine 读不出来，比不了。

/// 格子坐标这类小整数的哈希（Fx 的做法）：大表每格都要进出几次表，默认的 SipHash 占了核对的一大块
/// （`docs/decisions.md`「大表」）。文件里的坐标只是数，不怕碰撞攻击之外的问题；最坏只是慢。
#[derive(Default, Clone, Copy)]
pub(crate) struct CellHash(u64);

impl CellHash {
    fn add(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

impl std::hash::Hasher for CellHash {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.add(u64::from(b));
        }
    }
    fn write_u8(&mut self, n: u8) {
        self.add(u64::from(n));
    }
    fn write_u32(&mut self, n: u32) {
        self.add(u64::from(n));
    }
    fn write_u64(&mut self, n: u64) {
        self.add(n);
    }
    fn write_usize(&mut self, n: usize) {
        self.add(n as u64);
    }
}

pub(crate) type Fast = std::hash::BuildHasherDefault<CellHash>;

/// 只存有值或公式的格子：`(行, 列)` → (值, 公式)，都从 1 起。
type Contents = HashMap<(u32, u32), (Data, Option<String>), Fast>;
type Workbook<'a> = calamine::Xlsx<Cursor<&'a [u8]>>;

/// 从另一个解析器逐格读取，只存有值或公式的格子。最远一格在 XFD 也不展开矩形。
fn worksheet(
    book: &mut Workbook<'_>,
    sheet: &str,
    cancel: Option<&crate::Cancel>,
) -> Result<Contents> {
    let mut cells = Contents::default();
    let mut reader = book
        .worksheet_cells_reader(sheet)
        .map_err(|_| Error::VerifyFailed)?;
    while let Some(c) = reader
        .next_cell_with_formula()
        .map_err(|_| Error::VerifyFailed)?
    {
        if let Some(cancel) = cancel {
            cancel.check()?;
        }
        let value = match Data::from(c.value) {
            Data::Int(i) => Data::Float(i as f64),
            Data::String(s) if s.is_empty() => Data::Empty,
            other => other,
        };
        let formula = c.formula.filter(|s| !s.is_empty());
        if value != Data::Empty || formula.is_some() {
            cells.insert((c.pos.0 + 1, c.pos.1 + 1), (value, formula));
        }
    }
    Ok(cells)
}

/// 普通的数：可带一个正负号，只有数字和一个小数点，不以 0 打头（`0.5` 除外），最多 15 位数字。
fn plain_number(s: &str) -> Option<f64> {
    let body = s.strip_prefix(['+', '-']).unwrap_or(s);
    let digits = body.chars().filter(char::is_ascii_digit).count();
    let ok = digits > 0
        && digits <= 15
        && body.chars().all(|c| c.is_ascii_digit() || c == '.')
        && body.matches('.').count() <= 1
        && !(body.len() > 1 && body.starts_with('0') && !body.starts_with("0."));
    ok.then(|| s.parse::<f64>().ok())
        .flatten()
        .filter(|x| x.is_finite())
}

/// 一格新值写下去以后，另一个读法应该读到什么。`old` 是这一格原来读到的。
/// 规则：`'` 开头是文字，`=` 开头是公式（还没算，没有结果），TRUE/FALSE、数、百分比、日期按样子认；
/// 原来是文字格的，像编号的数（原来就是数字样的文字）、TRUE/FALSE、日期（原来不是日期）照文字写。
fn expect_cell(
    value: &str,
    old: Option<&(Data, Option<String>)>,
    date1904: bool,
) -> Option<(Data, Option<String>)> {
    let v = value.trim_end();
    if v.trim().is_empty() {
        return None;
    }
    let text = |s: &str| (!s.is_empty()).then(|| (Data::String(s.to_string()), None));
    if let Some(rest) = v.strip_prefix('\'') {
        return text(rest);
    }
    if let Some(f) = v.strip_prefix('=') {
        return Some((Data::Empty, Some(f.trim().to_string())));
    }
    let (had_text, old_text) = match old {
        Some((Data::String(s), None)) => (true, Some(s.as_str())),
        Some((Data::String(_), Some(_))) => (true, None),
        _ => (false, None),
    };
    let had_date = matches!(old, Some((Data::DateTime(_) | Data::DateTimeIso(_), _)));
    let code_like = old_text.is_some_and(|o| {
        o.parse::<f64>().is_ok() || o.chars().all(|c| c.is_ascii_digit() || c == '-')
    });
    let number = |x: f64| Some((Data::Float(x), None));
    if v == "TRUE" || v == "FALSE" {
        return if had_text {
            text(v)
        } else {
            Some((Data::Bool(v == "TRUE"), None))
        };
    }
    if let Some(x) = v.strip_suffix('%').and_then(plain_number) {
        return if code_like {
            text(v)
        } else {
            number(x / 100.0)
        };
    }
    if let Some(x) = plain_number(v) {
        return if code_like { text(v) } else { number(x) };
    }
    let serial = parse_date(v)
        .map(|x| if date1904 { x - OFFSET_1904 } else { x })
        .filter(|x| *x >= 0.0);
    if let Some(x) = serial {
        return if had_text && !had_date {
            text(v)
        } else {
            number(x)
        };
    }
    text(v)
}

/// 比公式用的写法：去掉开头的 `=`、字符串外的空白，字符串外一律大写，去掉 `_xlfn.` 这类前缀。最里层方括号
/// 里的列名（结构化引用、外部工作簿编号）原样留着，只差大小写、空格的列名也算不一样；`#` 起头的特殊项照样统一。
fn normalized(formula: &str) -> String {
    let formula = formula.trim_start().strip_prefix('=').unwrap_or(formula);
    let chars: Vec<char> = formula.chars().collect();
    let mut out = String::with_capacity(formula.len());
    let mut quoted = false;
    let mut k = 0;
    while k < chars.len() {
        let c = chars[k];
        if c == '"' {
            quoted = !quoted;
        }
        if quoted || c == '"' {
            out.push(c);
            k += 1;
            continue;
        }
        if c == '['
            && let Some(end) = leaf_end(&chars, k)
        {
            let inner: String = chars[k + 1..end].iter().collect();
            out.push('[');
            if inner.trim_start().starts_with('#') {
                out.extend(
                    inner
                        .chars()
                        .filter(|c| !c.is_whitespace())
                        .flat_map(char::to_uppercase),
                );
            } else {
                out.push_str(&inner);
            }
            out.push(']');
            k = end + 1;
            continue;
        }
        if !c.is_whitespace() {
            out.extend(c.to_uppercase());
        }
        k += 1;
    }
    for prefix in ["_XLFN.", "_XLWS.", "_XLUDF.", "_XLPM."] {
        out = out.replace(prefix, "");
    }
    out
}

/// `chars[at]` 的 `[` 到配对的 `]`，中间没有别的 `[`（`'` 转义下一个字）：最里层的一段。
fn leaf_end(chars: &[char], at: usize) -> Option<usize> {
    let mut k = at + 1;
    while k < chars.len() {
        match chars[k] {
            '\'' => k += 2,
            '[' => return None,
            ']' => return Some(k),
            _ => k += 1,
        }
    }
    None
}

fn check_contents(expected: Contents, mut actual: Contents) -> Result<()> {
    if expected.len() != actual.len() {
        return Err(Error::VerifyFailed);
    }
    for (pos, (value, formula)) in expected {
        let Some((got, got_formula)) = actual.remove(&pos) else {
            return Err(Error::VerifyFailed);
        };
        // 日期在文件里存成数，格式可能从上一行继承。
        let same_value = match (&value, &got) {
            (Data::Float(n), Data::DateTime(d)) => close(*n, d.as_f64()),
            _ => value == got,
        };
        let same_formula = match (&formula, &got_formula) {
            (Some(a), Some(b)) => normalized(a) == normalized(b),
            (None, None) => true,
            _ => false,
        };
        if !same_value || !same_formula {
            return Err(Error::VerifyFailed);
        }
    }
    Ok(())
}

/// 新建的工作簿：表名照清理后的顺序，每格照 [`expect_cell`]。
pub(crate) fn created(
    bytes: &[u8],
    sheets: &[crate::edit::NewSheet],
    cancel: Option<&crate::Cancel>,
) -> Result<()> {
    let mut out = Workbook::new(Cursor::new(bytes)).map_err(|_| Error::VerifyFailed)?;
    if out.sheet_names().iter().ne(sheets.iter().map(|s| &s.name)) {
        return Err(Error::VerifyFailed);
    }
    for sheet in sheets {
        let mut expected = Contents::default();
        for (r, row) in sheet.rows.iter().enumerate() {
            if let Some(cancel) = cancel {
                cancel.check()?;
            }
            for (c, value) in row.iter().enumerate() {
                if let Some(cell) = expect_cell(value, None, false) {
                    expected.insert((r as u32 + 1, c as u32 + 1), cell);
                }
            }
        }
        check_contents(expected, worksheet(&mut out, &sheet.name, cancel)?)?;
    }
    Ok(())
}

/// 改之前的一行：原来的第几行，或第 `after` 行后新加的第几行（从 0 起）。按表里从上到下的次序比大小。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    Old(u32),
    New(u32, u32),
}

impl At {
    fn key(self) -> (u32, u8, u32) {
        match self {
            At::Old(r) => (r, 0, 0),
            At::New(after, i) => (after, 1, i),
        }
    }
}

/// 一张表上一个方向（行或列）整批的增删，一次算出「改之前的行 → 改之后的行号」（列同理，下面只说行）。
#[derive(Debug, Default)]
struct Rows {
    deleted: Vec<u32>,
    /// (在第几行后, 加几行)，按行号排好。
    inserts: Vec<(u32, u32)>,
    /// `added[i]` 是 `inserts[..i]` 一共加了几行。
    added: Vec<u32>,
    /// 这个方向的上限：1048576 行或 16384 列。
    max: u32,
}

impl Rows {
    fn new(mut deleted: Vec<u32>, mut inserts: Vec<(u32, u32)>, max: u32) -> Rows {
        deleted.sort_unstable();
        deleted.dedup();
        inserts.sort_unstable();
        let mut added = vec![0];
        for (_, n) in &inserts {
            added.push(added.last().unwrap() + n);
        }
        Rows {
            deleted,
            inserts,
            added,
            max,
        }
    }

    fn is_deleted(&self, row: u32) -> bool {
        self.deleted.binary_search(&row).is_ok()
    }

    /// 在第 `after` 行后加了几行。
    fn inserted_at(&self, after: u32) -> Option<u32> {
        self.inserts
            .binary_search_by_key(&after, |(a, _)| *a)
            .ok()
            .map(|i| self.inserts[i].1)
    }

    /// 改之后的行号；被删的交 `None`。
    fn place(&self, at: At) -> Option<u32> {
        let added_above = |row: u32| self.added[self.inserts.partition_point(|(a, _)| *a < row)];
        match at {
            At::Old(row) => (!self.is_deleted(row)).then(|| {
                row - self.deleted.partition_point(|&d| d < row) as u32 + added_above(row)
            }),
            At::New(after, i) => Some(
                after - self.deleted.partition_point(|&d| d <= after) as u32
                    + added_above(after)
                    + i
                    + 1,
            ),
        }
    }

    /// 从 `at` 往下第一行还在的（包括它自己）。
    fn alive_from(&self, mut at: At) -> Option<At> {
        loop {
            match at {
                At::New(..) => return Some(at),
                At::Old(row) if row > self.max => return None,
                At::Old(row) if !self.is_deleted(row) => return Some(at),
                At::Old(row) => {
                    at = match self.inserted_at(row) {
                        Some(_) => At::New(row, 0),
                        None => At::Old(row + 1),
                    }
                }
            }
        }
    }

    /// 从 `at` 往上第一行还在的（包括它自己）。
    fn alive_until(&self, mut at: At) -> Option<At> {
        loop {
            match at {
                At::New(..) => return Some(at),
                At::Old(0) => return None,
                At::Old(row) if !self.is_deleted(row) => return Some(at),
                At::Old(row) => {
                    at = match self.inserted_at(row - 1) {
                        Some(n) => At::New(row - 1, n - 1),
                        None => At::Old(row - 1),
                    }
                }
            }
        }
    }

    /// 范围的末端在加行的位置上（`after` 之后到末端只隔着被删的原行）吗。
    fn ends_right_at(&self, after: u32, end: At) -> bool {
        match end {
            At::New(..) => false,
            At::Old(row) => {
                row == after
                    || (row > after
                        && self.deleted.partition_point(|&d| d <= row)
                            - self.deleted.partition_point(|&d| d <= after)
                            == (row - after) as usize
                        && self.inserts.iter().all(|(a, _)| *a <= after || *a >= row))
            }
        }
    }
}

/// 每张表（小写的表名）的加行：(在第几行后, 新行)。
type Added<'a> = HashMap<String, Vec<(u32, &'a [Vec<String>])>>;
/// 每张表（小写的表名）的加列：(在第几列后, 从第几行起, 新列)。
type AddedCols<'a> = HashMap<String, Vec<(u32, u32, &'a [Vec<String>])>>;

/// 整批请求的行、列去向，按表（小写的表名）分开。
struct Plan<'a> {
    sheets: HashMap<String, Rows>,
    /// 每张表的加行：(在第几行后, 新行)。
    added: Added<'a>,
    /// 列的去向，和行分开记。
    cols: HashMap<String, Rows>,
    added_cols: AddedCols<'a>,
    /// 工作簿里定义的名称：小写的 `foo:bar` 和它们同名时不当整列。
    names: Vec<String>,
    /// 工作簿里各张表的先后（小写）：认跨几张表的引用包含哪几张。
    order: Vec<String>,
    /// 表格对象改的列名：(表格名, 旧列名, 新列名)；表格对象原来在哪：(小写的表名, 表格名, 范围)。
    renames: Vec<(String, String, String)>,
    areas: Vec<tables::TableArea>,
}

impl Plan<'_> {
    /// 换算好的公式再跟着改列名。`here`、`at` 是公式原来所在的表和 (行, 列)，认它在哪个表格对象里
    /// （不带表名的 `[@列]` 指那个表格）。
    fn renamed(&self, formula: String, here: Option<&str>, at: Option<(u32, u32)>) -> String {
        if self.renames.is_empty() {
            return formula;
        }
        let own = here.zip(at).and_then(|(s, (row, col))| {
            let s = s.to_lowercase();
            self.areas
                .iter()
                .find(|(sh, _, a)| {
                    *sh == s && (a.0..=a.2).contains(&col) && (a.1..=a.3).contains(&row)
                })
                .map(|(_, n, _)| n.as_str())
        });
        let mut f = formula;
        for (t, o, n) in &self.renames {
            f = structured::renamed_column(&f, t, own, o, n);
        }
        f
    }

    /// 引用点名的表在一个方向上的去向（`all` 是 `sheets` 或 `cols`）。跨几张表的引用（`一:三`）照
    /// `formula::span_edit` 说的：不跟着挪、跟着跨度里改了的那张、只跟着两头的。
    fn named<'p>(&'p self, all: &'p HashMap<String, Rows>, target: &str) -> Option<&'p Rows> {
        use crate::formula::SpanEdit;
        let Some((a, b)) = target.split_once(':') else {
            return all.get(&target.to_lowercase());
        };
        let at = |n: &str| {
            let n = n.trim().to_lowercase();
            self.order.iter().position(|s| *s == n)
        };
        let (a, b) = (at(a)?, at(b)?);
        let held: Vec<usize> = match crate::formula::span_edit() {
            SpanEdit::Stays => return None,
            SpanEdit::Follows => (a.min(b)..=a.max(b)).collect(),
            SpanEdit::Ends => vec![a, b],
        };
        held.into_iter().find_map(|k| all.get(&self.order[k]))
    }

    fn rows(&self, sheet: &str) -> Option<&Rows> {
        self.sheets.get(&sheet.to_lowercase())
    }

    fn cols(&self, sheet: &str) -> Option<&Rows> {
        self.cols.get(&sheet.to_lowercase())
    }

    /// 拆成先后两步：只加行列的，和加完以后（号照加完的算）只删行列的。条件格式、数据验证的公式照新的
    /// 左上角平移发生在删的那一步（`rules.rs`）。
    fn phases(&self) -> (Plan<'static>, Plan<'static>) {
        let split = |all: &HashMap<String, Rows>| {
            let mut adds = HashMap::new();
            let mut gone = HashMap::new();
            for (sheet, rows) in all {
                let only = Rows::new(vec![], rows.inserts.clone(), rows.max);
                let deleted: Vec<u32> = rows
                    .deleted
                    .iter()
                    .filter_map(|&d| only.place(At::Old(d)))
                    .collect();
                gone.insert(sheet.clone(), Rows::new(deleted, vec![], rows.max));
                adds.insert(sheet.clone(), only);
            }
            (adds, gone)
        };
        let ((rows_a, rows_d), (cols_a, cols_d)) = (split(&self.sheets), split(&self.cols));
        let plan = |sheets, cols| Plan {
            sheets,
            added: HashMap::new(),
            cols,
            added_cols: HashMap::new(),
            names: self.names.clone(),
            order: self.order.clone(),
            renames: vec![],
            areas: vec![],
        };
        (plan(rows_a, cols_a), plan(rows_d, cols_d))
    }
}

/// 换算一条公式时的上下文。
struct Where<'a> {
    /// 公式所在的表；定义的名称没有。
    here: Option<&'a str>,
    /// 公式所在的行、列。
    at: Option<At>,
    at_col: Option<At>,
    /// 新行里的公式：这一组加行（在第几行后、加几行）。它的行号按「只做完这一组」算。
    own: Option<(u32, u32)>,
    /// 新列里的公式：这一组加列，列号同理。
    own_col: Option<(u32, u32)>,
    /// 合计类的范围扩不扩进新行新列（格子里的公式、用户定义的名称扩）。
    grow: bool,
}

impl Where<'_> {
    /// 不在哪一格上的公式（定义的名称、图表）：只换算带表名的引用，范围不扩。
    fn nowhere() -> Self {
        Where {
            here: None,
            at: None,
            at_col: None,
            own: None,
            own_col: None,
            grow: false,
        }
    }
}

/// 公式点到的表在一个方向上的换算：这个方向的去向、新行（列）公式自己那组、公式所在的号。
#[derive(Clone, Copy)]
struct Line<'p> {
    lines: &'p Rows,
    own: Option<(u32, u32)>,
    at: Option<At>,
}

impl Line<'_> {
    fn one(self, n: u32) -> Option<u32> {
        self.lines.place(old_row(self.own, n))
    }
}

/// 公式里的一个引用端点。
#[derive(Debug, Clone, Copy)]
struct End {
    col: u32,
    col_abs: bool,
    row: u32,
    row_abs: bool,
}

enum Piece {
    Cell(End),
    Row(u32, bool),
    Col(u32, bool),
}

fn word_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | '$' | '\\')
}

/// `$A$1`、`B3`、`$3`、`C` 各是什么。整列的字母大小写都认，小写的和 `names`（工作簿里定义的名称）同名时
/// 当名称。
fn piece(word: &str, names: &[String]) -> Option<Piece> {
    let (col_abs, rest) = match word.strip_prefix('$') {
        Some(r) => (true, r),
        None => (false, word),
    };
    let letters = rest.chars().take_while(char::is_ascii_alphabetic).count();
    let (col, rest) = rest.split_at(letters);
    let (row_abs, digits) = match rest.strip_prefix('$') {
        Some(r) => (true, r),
        None => (false, rest),
    };
    let col_no = || col_number(&col.to_ascii_uppercase());
    let row_number = || {
        (!digits.is_empty()
            && digits.chars().all(|c| c.is_ascii_digit())
            && !digits.starts_with('0'))
        .then(|| digits.parse::<u32>().ok())
        .flatten()
        .filter(|r| (1..=MAX_ROW).contains(r))
    };
    match (col.is_empty(), digits.is_empty() && !row_abs) {
        (false, true) => col_no()
            .filter(|_| {
                col.chars().all(|c| c.is_ascii_uppercase())
                    || !names.iter().any(|n| n.eq_ignore_ascii_case(col))
            })
            .map(|c| Piece::Col(c, col_abs)),
        (true, false) if !col_abs => row_number().map(|r| Piece::Row(r, row_abs)),
        (false, false) => {
            let col = col_no()?;
            Some(Piece::Cell(End {
                col,
                col_abs,
                row: row_number()?,
                row_abs,
            }))
        }
        _ => None,
    }
}

fn end_text(e: End, col: u32, row: u32) -> String {
    format!(
        "{}{}{}{row}",
        if e.col_abs { "$" } else { "" },
        col_name(col),
        if e.row_abs { "$" } else { "" }
    )
}

/// 列字母（大小写都认）→ 列号，空字符串是 0（A 列前）。
fn column(letters: &str) -> Option<u32> {
    let letters = letters.trim();
    if letters.is_empty() {
        return Some(0);
    }
    col_number(&letters.to_ascii_uppercase())
}

/// 按整批的行、列去向换算一条公式。自己扫一遍：跳过字符串、方括号，认 `A1`、`$A$1`、`A1:B9`、`3:5`、`A:C`、
/// `表!A1`、`'表 名'!A1`（大小写都认）。被删的单格、整段被删的范围写成 `#REF!`。
fn moved<'p>(formula: &str, plan: &'p Plan<'_>, at: &Where<'_>) -> String {
    let chars: Vec<char> = formula.chars().collect();
    let mut out = String::with_capacity(formula.len() + 8);
    let mut sheet: Option<String> = None;
    let mut external = false;
    let mut i = 0;
    let word_at = |i: usize| {
        let n = chars[i..].iter().take_while(|c| word_char(**c)).count();
        (n > 0).then(|| (chars[i..i + n].iter().collect::<String>(), n))
    };
    while i < chars.len() {
        let c = chars[i];
        match c {
            '"' => {
                out.push(c);
                i += 1;
                while i < chars.len() {
                    out.push(chars[i]);
                    i += 1;
                    if chars[i - 1] == '"' {
                        if chars.get(i) == Some(&'"') {
                            out.push('"');
                            i += 1;
                        } else {
                            break;
                        }
                    }
                }
                sheet = None;
            }
            '\'' => {
                let mut name = String::new();
                let mut j = i + 1;
                while j < chars.len() {
                    if chars[j] == '\'' {
                        if chars.get(j + 1) == Some(&'\'') {
                            name.push('\'');
                            j += 2;
                            continue;
                        }
                        break;
                    }
                    name.push(chars[j]);
                    j += 1;
                }
                out.extend(&chars[i..(j + 1).min(chars.len())]);
                i = j + 1;
                if chars.get(i) == Some(&'!') {
                    out.push('!');
                    i += 1;
                    external = name.starts_with('[');
                    sheet = Some(name);
                }
            }
            '[' => {
                let mut depth = 0;
                while i < chars.len() {
                    depth += (chars[i] == '[') as i32 - (chars[i] == ']') as i32;
                    out.push(chars[i]);
                    i += 1;
                    if depth == 0 {
                        break;
                    }
                }
                external = true;
            }
            c if word_char(c) => {
                let (word, n) = word_at(i).unwrap_or_default();
                let next = chars.get(i + n).copied();
                if next == Some('!') {
                    out.push_str(&word);
                    out.push('!');
                    i += n + 1;
                    sheet = Some(word);
                    continue;
                }
                let first = (next != Some('('))
                    .then(|| piece(&word, &plan.names))
                    .flatten();
                // `一:三!C5`：两头不用引号的写法
                if first.is_none()
                    && sheet.is_none()
                    && next == Some(':')
                    && let Some((last, m)) = word_at(i + n + 1)
                    && chars.get(i + n + 1 + m) == Some(&'!')
                {
                    let both = format!("{word}:{last}");
                    out.push_str(&both);
                    out.push('!');
                    i += n + m + 2;
                    sheet = Some(both);
                    continue;
                }
                // 第二段：`:` 后面同一种写法。
                let second = (next == Some(':'))
                    .then(|| word_at(i + n + 1))
                    .flatten()
                    .filter(|(_, m)| chars.get(i + n + 1 + m) != Some(&'('))
                    .and_then(|(w, m)| piece(&w, &plan.names).map(|p| (p, m)));
                let target = sheet.take().or_else(|| at.here.map(str::to_string));
                let same_sheet = at
                    .here
                    .zip(target.as_deref())
                    .is_some_and(|(h, t)| h.eq_ignore_ascii_case(t));
                let across = target.as_deref().is_some_and(|t| t.contains(':'));
                let line = |lines: Option<&'p Rows>, own: Option<(u32, u32)>, at: Option<At>| {
                    lines.filter(|_| !external).map(|lines| Line {
                        lines,
                        own: own.filter(|_| same_sheet),
                        at,
                    })
                };
                let row_line = line(
                    target.as_deref().and_then(|t| plan.named(&plan.sheets, t)),
                    at.own,
                    at.at,
                );
                let col_line = line(
                    target.as_deref().and_then(|t| plan.named(&plan.cols, t)),
                    at.own_col,
                    at.at_col,
                );
                external = false;
                let moves = row_line.is_some() || col_line.is_some();
                // 一个方向上的范围：没有这个方向的增删时不动。
                let ends = |l: Option<Line>, a: u32, b: u32, grow: bool| match l {
                    None => Some((a, b)),
                    Some(l) => span(l, grow && at.grow && !across, same_sheet, a, b),
                };
                match (first, second) {
                    (Some(Piece::Cell(a)), Some((Piece::Cell(b), m))) => {
                        let text = if moves {
                            match (
                                ends(row_line, a.row, b.row, true),
                                ends(col_line, a.col, b.col, true),
                            ) {
                                (Some((r1, r2)), Some((c1, c2))) => {
                                    format!("{}:{}", end_text(a, c1, r1), end_text(b, c2, r2))
                                }
                                _ => "#REF!".into(),
                            }
                        } else {
                            chars[i..i + n + 1 + m].iter().collect()
                        };
                        out.push_str(&text);
                        i += n + 1 + m;
                    }
                    (Some(Piece::Row(a, a_abs)), Some((Piece::Row(b, b_abs), m))) => {
                        let text = match row_line {
                            None => chars[i..i + n + 1 + m].iter().collect(),
                            Some(l) => {
                                span(l, false, same_sheet, a, b).map_or("#REF!".into(), |(x, y)| {
                                    let d = |abs: bool| if abs { "$" } else { "" };
                                    format!("{}{x}:{}{y}", d(a_abs), d(b_abs))
                                })
                            }
                        };
                        out.push_str(&text);
                        i += n + 1 + m;
                    }
                    (Some(Piece::Col(a, a_abs)), Some((Piece::Col(b, b_abs), m))) => {
                        let text = match col_line {
                            None => chars[i..i + n + 1 + m].iter().collect(),
                            Some(l) => {
                                span(l, false, same_sheet, a, b).map_or("#REF!".into(), |(x, y)| {
                                    let d = |abs: bool| if abs { "$" } else { "" };
                                    format!(
                                        "{}{}:{}{}",
                                        d(a_abs),
                                        col_name(x),
                                        d(b_abs),
                                        col_name(y)
                                    )
                                })
                            }
                        };
                        out.push_str(&text);
                        i += n + 1 + m;
                    }
                    (Some(Piece::Cell(a)), _) => {
                        let text = if moves {
                            let row = row_line.map_or(Some(a.row), |l| l.one(a.row));
                            let col = col_line.map_or(Some(a.col), |l| l.one(a.col));
                            match (row, col) {
                                (Some(row), Some(col)) => end_text(a, col, row),
                                _ => "#REF!".into(),
                            }
                        } else {
                            word
                        };
                        out.push_str(&text);
                        i += n;
                    }
                    _ => {
                        out.push_str(&word);
                        i += n;
                    }
                }
            }
            _ => {
                out.push(c);
                i += 1;
                sheet = None;
                external = false;
            }
        }
    }
    out
}

/// 新行公式里的行号（「只做完这一组加行」的行号）换回改之前的行。
fn old_row(own: Option<(u32, u32)>, row: u32) -> At {
    match own {
        Some((after, n)) if row > after && row <= after + n => At::New(after, row - after - 1),
        Some((after, n)) if row > after + n => At::Old(row - n),
        _ => At::Old(row),
    }
}

/// 一个范围（`a`、`b` 两端在这个方向上的号，可以倒着写）换算后的两端，顺序和原来一样；整段删光交 `None`。
/// 停在最后一行（列）的末端不动。`grow` 时，末端刚好在加行（列）位置上的合计范围扩进新行（列）：
/// 范围不止一行（列），公式不在范围里（在别的表上，或在范围下面、上面）。
fn span(line: Line<'_>, grow: bool, same_sheet: bool, a: u32, b: u32) -> Option<(u32, u32)> {
    let rows = line.lines;
    let (lo_row, hi_row) = (a.min(b), a.max(b));
    let lo = old_row(line.own, lo_row);
    let hi = old_row(line.own, hi_row);
    let (lo, hi) = if lo.key() <= hi.key() {
        (lo, hi)
    } else {
        (hi, lo)
    };
    let first = rows.place(rows.alive_from(lo)?)?;
    let last = if hi_row == rows.max && line.own.is_none() {
        rows.max
    } else {
        let mut end = hi;
        if grow {
            for &(after, count) in rows.inserts.iter().rev() {
                let mine = same_sheet && matches!(line.at, Some(At::New(a, _)) if a == after);
                let outside = !same_sheet
                    || line
                        .at
                        .is_some_and(|l| l.key() > At::Old(after).key() || l.key() < lo.key());
                if !mine
                    && outside
                    && lo.key() < At::Old(after).key()
                    && end.key() >= At::Old(after).key()
                    && rows.ends_right_at(after, end)
                {
                    end = At::New(after, count - 1);
                }
            }
        }
        rows.place(rows.alive_until(end)?)?
    };
    (first <= last).then_some(if a <= b { (first, last) } else { (last, first) })
}

/// 用 calamine 独立读取新旧工作簿，按整批请求（改格子、增删行、增删列）算出每格、合并格、定义的名称
/// 应该变成什么，逐项比。
pub fn compare(
    before: &[u8],
    after: &[u8],
    request: &crate::edit::Edit,
    open: &crate::Open<'_>,
) -> Result<()> {
    // 大表只改几格：没点名、逐字节一样的行先一起拿掉（`cut.rs`）。
    let step = crate::steps::step("核对：没动的行");
    let less = cut::reduced(before, after, request, open.limits.max_part)?;
    drop(step);
    let (before, after) = less
        .as_ref()
        .map_or((before, after), |(a, b)| (a.as_slice(), b.as_slice()));
    let step = crate::steps::step("核对：改写的部件读得通");
    pkg::rewritten_parts_sound(before, after, open.limits.max_part)?;
    drop(step);
    let step = crate::steps::step("核对：calamine 打开两份");
    let mut original = Workbook::new(Cursor::new(before)).map_err(|_| Error::VerifyFailed)?;
    let tables = tables::Tables::read(before, open.limits.max_part)?;
    let mut output = Workbook::new(Cursor::new(after)).map_err(|_| Error::VerifyFailed)?;
    if original.sheets_metadata() != output.sheets_metadata()
        || original.has_1904_epoch() != output.has_1904_epoch()
    {
        return Err(Error::VerifyFailed);
    }
    let sheets = original.sheets_metadata().to_vec();
    let names: Vec<String> = original
        .defined_names()
        .iter()
        .map(|(n, _)| n.clone())
        .collect();
    // 表格对象里的列（改列名、加列删列）：写进表头的值换成写下去的列名，后面照换过的请求算
    let mut asked = request.clone();
    let columns = tables.columns(&mut asked, &sheets)?;
    let request = &asked;
    let mut plan = batch(request, &sheets, names)?;
    plan.renames = columns.renames.clone();
    plan.areas = columns.areas.clone();
    names_match(&original, &output, &plan)?;
    // 这一批碰不到、部件也按原压缩字节复制的表新旧一定一样，不再用 calamine 读（`docs/design.md` §9「没动的跳过」）。
    let kept = pkg::Kept::read(before, after, open.limits.max_part)?;
    let quiet = untouched(request, &plan, &sheets);
    let skip = |name: &str| kept.sheet(name) && quiet.contains(&name.to_lowercase());
    let edges = (
        tables.edge_rows(),
        tables::Tables::read(after, open.limits.max_part)?.edge_rows(),
    );
    let mut seen: HashMap<String, (Contents, Contents)> = HashMap::new();
    drop(step);
    let step = crate::steps::step("核对：逐表比格子、合并格");
    // 填充、排序要比样式：自己读表 XML。
    let xml = if request.fill.is_empty() && request.sort.is_empty() {
        None
    } else {
        Some(bulk::Xml::open(before, after, open.limits.max_part)?)
    };
    for sheet in &sheets {
        if sheet.typ != calamine::SheetType::WorkSheet {
            continue;
        }
        let name = sheet.name.as_str();
        if skip(name) {
            continue;
        }
        let key = name.to_lowercase();
        let expect = Sheets {
            plan: &plan,
            tables: &tables,
            sheets: &sheets,
            date1904: original.has_1904_epoch(),
            cancel: open.cancel,
            xml: xml.as_ref(),
        };
        let (expected, old_edges) =
            expect.expected_cells(&mut original, name, request, edges.0.get(&key))?;
        let actual = worksheet(&mut output, name, open.cancel)?;
        seen.insert(
            key.clone(),
            (old_edges, on_rows(&actual, edges.1.get(&key))),
        );
        check_contents(expected, actual)?;
        merged_match(&mut original, &mut output, name, &plan)?;
    }
    header_styles(before, after, &plan, &tables, open)?;
    drop(step);
    let step = crate::steps::step("核对：表尾、图表、透视表");
    // 条件格式、数据验证的范围，超链接的格子和位置（calamine 读不出，自己读 XML）。
    tail::compare_tails(
        before,
        after,
        &plan,
        request,
        open.limits.max_part,
        open.cancel,
    )?;
    // 增删行列时：图表的引用、drawing 里的锚点跟着挪（verify/charts.rs）。
    if !plan.sheets.is_empty() || !plan.cols.is_empty() {
        let shift =
            |f: &str| normalized(&plan.renamed(moved(f, &plan, &Where::nowhere()), None, None));
        let place = |sheet: &str, row: bool, n: u32| {
            let lines = if row {
                plan.rows(sheet)
            } else {
                plan.cols(sheet)
            };
            match lines {
                None => Some((n, false)),
                Some(l) => Some((l.place(l.alive_from(At::Old(n))?)?, l.is_deleted(n))),
            }
        };
        let grow = |f: &str| {
            normalized(&plan.renamed(
                moved(
                    f,
                    &plan,
                    &Where {
                        grow: true,
                        ..Where::nowhere()
                    },
                ),
                None,
                None,
            ))
        };
        charts::follows(before, after, (&shift, &grow), &normalized, &place, open)?;
    }
    // 透视表的位置、数据源跟着挪，数据源变了的缓存打开时刷新（verify/pivots.rs）。
    {
        let shift = |f: &str| moved(f, &plan, &Where::nowhere());
        let grow = |f: &str| {
            moved(
                f,
                &plan,
                &Where {
                    grow: true,
                    ..Where::nowhere()
                },
            )
        };
        let names = |book: &Workbook<'_>| book.defined_names().to_vec();
        let touched: Vec<String> = plan
            .sheets
            .keys()
            .chain(plan.cols.keys())
            .cloned()
            .collect();
        pivots::follows(
            before,
            after,
            &shift,
            &grow,
            &normalized,
            (&names(&original), &names(&output)),
            &touched,
            open.limits.max_part,
        )?;
    }
    drop(step);
    let _step = crate::steps::step("核对：表格对象");
    tables.check(
        after,
        &plan,
        &columns,
        (&mut original, &mut output),
        (&seen, &skip),
        open.cancel,
    )
}

/// 表头（表格对象的，或不在表格对象里、读的一侧猜的，下面一行有内容）正下面加的行不许带着表头的样式：表头和下面
/// 那行样式不一样的列，新格子的样式不是表头的。
fn header_styles(
    before: &[u8],
    after: &[u8],
    plan: &Plan<'_>,
    tables: &tables::Tables,
    open: &crate::Open<'_>,
) -> Result<()> {
    for (sheet, groups) in &plan.added {
        for &(at, rows) in groups {
            let header = match tables.is_header(sheet, at) {
                Some(yes) => yes,
                None => {
                    let old = crate::book::Book::open(before, open)?.sheet(sheet)?;
                    let below = old.row(at + 1);
                    old.header_row() == Some(at)
                        && below.is_some_and(|r| r.cells.iter().any(|c| !c.is_blank()))
                }
            };
            if !header {
                continue;
            }
            let xml = bulk::Xml::open(before, after, open.limits.max_part)?;
            let (old, new) = (xml.styles(sheet, false)?, xml.styles(sheet, true)?);
            let lines = plan.rows(sheet).ok_or(Error::VerifyFailed)?;
            // 同一批里删掉了表头下面那行：照的是再下面的，不比
            if lines.place(At::Old(at + 1)).is_none() {
                continue;
            }
            for (&(row, col), style) in &old {
                if row != at || *style == 0 || old.get(&(at + 1, col)) == Some(style) {
                    continue;
                }
                let Some(col) = plan
                    .cols(sheet)
                    .map_or(Some(col), |c| c.place(At::Old(col)))
                else {
                    continue;
                };
                for k in 0..rows.len() as u32 {
                    let row = lines.place(At::New(at, k)).ok_or(Error::VerifyFailed)?;
                    if new.get(&(row, col)) == Some(style) {
                        return fail();
                    }
                }
            }
        }
    }
    Ok(())
}

/// 请求里的表名 → 小写的表名（只有一张表时可以不写）。
fn resolve(sheets: &[calamine::Sheet], name: &str) -> Result<String> {
    let wanted = name.trim().to_lowercase();
    sheets
        .iter()
        .find(|s| (wanted.is_empty() && sheets.len() == 1) || s.name.to_lowercase() == wanted)
        .map(|s| s.name.to_lowercase())
        .ok_or(Error::VerifyFailed)
}

/// 整批的行、列去向和新行、新列。
fn batch<'r>(
    request: &'r crate::edit::Edit,
    sheets: &[calamine::Sheet],
    names: Vec<String>,
) -> Result<Plan<'r>> {
    let mut deleted: HashMap<String, Vec<u32>> = HashMap::new();
    let mut inserts: HashMap<String, Vec<(u32, u32)>> = HashMap::new();
    let mut added: Added<'_> = HashMap::new();
    for add in &request.add_rows {
        let sheet = resolve(sheets, &add.sheet)?;
        inserts
            .entry(sheet.clone())
            .or_default()
            .push((add.after, add.rows.len() as u32));
        added
            .entry(sheet)
            .or_default()
            .push((add.after, add.rows.as_slice()));
    }
    for delete in &request.delete_rows {
        deleted
            .entry(resolve(sheets, &delete.sheet)?)
            .or_default()
            .extend(&delete.rows);
    }
    let mut deleted_cols: HashMap<String, Vec<u32>> = HashMap::new();
    let mut col_inserts: HashMap<String, Vec<(u32, u32)>> = HashMap::new();
    let mut added_cols: AddedCols<'_> = HashMap::new();
    for add in &request.add_cols {
        let sheet = resolve(sheets, &add.sheet)?;
        let after = column(&add.after).ok_or(Error::VerifyFailed)?;
        col_inserts
            .entry(sheet.clone())
            .or_default()
            .push((after, add.cols.len() as u32));
        added_cols
            .entry(sheet)
            .or_default()
            .push((after, add.from_row, add.cols.as_slice()));
    }
    for delete in &request.delete_cols {
        let sheet = resolve(sheets, &delete.sheet)?;
        for letters in &delete.cols {
            let col = column(letters).filter(|c| *c > 0);
            deleted_cols
                .entry(sheet.clone())
                .or_default()
                .push(col.ok_or(Error::VerifyFailed)?);
        }
    }
    let lines = |mut deleted: HashMap<String, Vec<u32>>,
                 mut inserts: HashMap<String, Vec<(u32, u32)>>,
                 max: u32| {
        let mut moved: Vec<String> = deleted.keys().chain(inserts.keys()).cloned().collect();
        moved.sort();
        moved.dedup();
        moved
            .into_iter()
            .map(|s| {
                let rows = Rows::new(
                    deleted.remove(&s).unwrap_or_default(),
                    inserts.remove(&s).unwrap_or_default(),
                    max,
                );
                (s, rows)
            })
            .collect::<HashMap<_, _>>()
    };
    Ok(Plan {
        sheets: lines(deleted, inserts, MAX_ROW),
        added,
        cols: lines(deleted_cols, col_inserts, MAX_COL),
        added_cols,
        names,
        order: sheets.iter().map(|s| s.name.to_lowercase()).collect(),
        renames: vec![],
        areas: vec![],
    })
}

/// 定义的名称：只换算带表名的引用。用户的名称里停在加行（列）位置上的范围扩进新行（列），和格子里的合计
/// 一样；Excel 自己的（`_xlnm.` 开头，打印区域、筛选范围这些）不扩。
fn names_match(original: &Workbook<'_>, output: &Workbook<'_>, plan: &Plan<'_>) -> Result<()> {
    let names = |book: &Workbook<'_>| {
        book.defined_names()
            .iter()
            .map(|(n, f)| (n.clone(), f.clone()))
            .collect::<Vec<_>>()
    };
    let expected_names: Vec<(String, String)> = names(original)
        .into_iter()
        .map(|(n, f)| {
            let f = moved(
                &f,
                plan,
                &Where {
                    here: None,
                    at: None,
                    at_col: None,
                    own: None,
                    own_col: None,
                    grow: !n.to_ascii_lowercase().starts_with("_xlnm."),
                },
            );
            (n, normalized(&plan.renamed(f, None, None)))
        })
        .collect();
    let actual_names: Vec<(String, String)> = names(output)
        .into_iter()
        .map(|(n, f)| (n, normalized(&f)))
        .collect();
    if expected_names != actual_names {
        return Err(Error::VerifyFailed);
    }
    Ok(())
}

/// 算一张表预期的格子要用的：整批的去向、表格对象、表的清单。
struct Sheets<'a> {
    plan: &'a Plan<'a>,
    tables: &'a tables::Tables,
    sheets: &'a [calamine::Sheet],
    date1904: bool,
    cancel: Option<&'a crate::Cancel>,
    xml: Option<&'a bulk::Xml<'a>>,
}

impl Sheets<'_> {
    fn check(&self) -> Result<()> {
        if let Some(cancel) = self.cancel {
            cancel.check()?;
        }
        Ok(())
    }

    /// 一张表改完以后的格子：原来的格子改过值、按行列去向挪，加上新行、新列。另交原来在 `rows` 这几行上的格子
    /// （表格对象的表头行、汇总行，`tables.rs` 后面要比，不再读一遍）。
    fn expected_cells(
        &self,
        original: &mut Workbook<'_>,
        name: &str,
        request: &crate::edit::Edit,
        rows: Option<&HashSet<u32>>,
    ) -> Result<(Contents, Contents)> {
        let (plan, date1904) = (self.plan, self.date1904);
        let key = name.to_lowercase();
        let mut cells = worksheet(original, name, self.cancel)?;
        let edges = on_rows(&cells, rows);
        let bulk = !(request.replace.is_empty()
            && request.fill.is_empty()
            && request.sort.is_empty()
            && request.links.is_empty());
        let was = if bulk {
            cells.clone()
        } else {
            Contents::default()
        };
        for change in &request.changes {
            if resolve(self.sheets, &change.sheet)? != key {
                continue;
            }
            let (col, row) = crate::addr::parse_cell(&change.cell).ok_or(Error::VerifyFailed)?;
            let old = cells.remove(&(row, col));
            if let Some(cell) = expect_cell(&change.value, old.as_ref(), date1904) {
                cells.insert((row, col), cell);
            }
        }
        // 查找替换、填充、排序、超链接显示的字（verify/bulk.rs），按改之前的位置。
        let old_styles = match self.xml {
            Some(x) if !(request.fill.is_empty() && request.sort.is_empty()) => {
                Some(x.styles(name, false)?)
            }
            _ => None,
        };
        let styles_want = if bulk {
            bulk::Apply {
                request,
                key: &key,
                sheets: self.sheets,
                date1904,
                names: &plan.names,
                styles: old_styles.as_ref(),
            }
            .run(&was, &mut cells)?
        } else {
            vec![]
        };
        let here_rows = plan.rows(name);
        let here_cols = plan.cols(name);
        if let (false, Some(x)) = (styles_want.is_empty(), self.xml) {
            let got = x.styles(name, true)?;
            bulk::styles_match(&styles_want, &got, |row, col| {
                let row = here_rows.map_or(Some(row), |r| r.place(At::Old(row)))?;
                let col = here_cols.map_or(Some(col), |c| c.place(At::Old(col)))?;
                Some((row, col))
            })?;
        }
        let mut expected = Contents::with_capacity_and_hasher(cells.len(), Fast::default());
        for ((row, col), (value, formula)) in cells {
            self.check()?;
            let Some(new_row) = here_rows.map_or(Some(row), |r| r.place(At::Old(row))) else {
                continue;
            };
            let Some(new_col) = here_cols.map_or(Some(col), |c| c.place(At::Old(col))) else {
                continue;
            };
            let formula = formula.map(|f| {
                let f = moved(
                    &f,
                    plan,
                    &Where {
                        here: Some(name),
                        at: Some(At::Old(row)),
                        at_col: Some(At::Old(col)),
                        own: None,
                        own_col: None,
                        grow: true,
                    },
                );
                plan.renamed(f, Some(name), Some((row, col)))
            });
            expected.insert((new_row, new_col), (value, formula));
        }
        if let (Some(rows), Some(groups)) = (here_rows, plan.added.get(&key)) {
            for &(after, new_rows) in groups {
                let count = new_rows.len() as u32;
                // 落在表格对象里的新行，没给值的计算列该有计算列的公式。
                let new_rows = self.tables.filled(&key, after, new_rows);
                for (i, values) in new_rows.iter().enumerate() {
                    self.check()?;
                    let at = At::New(after, i as u32);
                    let row = rows.place(at).ok_or(Error::VerifyFailed)?;
                    for (c, value) in values.iter().enumerate() {
                        let Some((value, formula)) = expect_cell(value, None, date1904) else {
                            continue;
                        };
                        // 新行的值照改之前的列排，同一批增删的列照常换算（`docs/decisions.md`「改与建」）
                        let old_col = c as u32 + 1;
                        let col = here_cols
                            .map_or(Some(old_col), |l| l.place(At::Old(old_col)))
                            .ok_or(Error::VerifyFailed)?;
                        let formula = formula.map(|f| {
                            let f = moved(
                                &f,
                                plan,
                                &Where {
                                    here: Some(name),
                                    at: Some(at),
                                    at_col: here_cols.map(|_| At::Old(old_col)),
                                    own: Some((after, count)),
                                    own_col: None,
                                    grow: true,
                                },
                            );
                            plan.renamed(f, Some(name), Some((after, old_col)))
                        });
                        expected.insert((row, col), (value, formula));
                    }
                }
            }
        }
        // 新列：第 k 列从 from_row 行往下，列号按整批的列去向；公式的列号按「只做完这一组加列」算。
        if let (Some(cols), Some(groups)) = (here_cols, plan.added_cols.get(&key)) {
            for &(after, from_row, new_cols) in groups {
                let count = new_cols.len() as u32;
                for (k, values) in new_cols.iter().enumerate() {
                    let at = At::New(after, k as u32);
                    let col = cols.place(at).ok_or(Error::VerifyFailed)?;
                    for (j, value) in values.iter().enumerate() {
                        self.check()?;
                        let Some((value, formula)) = expect_cell(value, None, date1904) else {
                            continue;
                        };
                        let row = here_rows
                            .map_or(Some(from_row + j as u32), |r| {
                                r.place(At::Old(from_row + j as u32))
                            })
                            .ok_or(Error::VerifyFailed)?;
                        let formula = formula.map(|f| {
                            let f = moved(
                                &f,
                                plan,
                                &Where {
                                    here: Some(name),
                                    at: here_rows.map(|_| At::Old(from_row + j as u32)),
                                    at_col: Some(at),
                                    own: None,
                                    own_col: Some((after, count)),
                                    grow: true,
                                },
                            );
                            plan.renamed(f, Some(name), Some((from_row + j as u32, after)))
                        });
                        expected.insert((row, col), (value, formula));
                    }
                }
            }
        }
        Ok((expected, edges))
    }
}

/// 落在这几行上的格子。
fn on_rows(cells: &Contents, rows: Option<&HashSet<u32>>) -> Contents {
    match rows {
        Some(rows) if !rows.is_empty() => cells
            .iter()
            .filter(|((r, _), _)| rows.contains(r))
            .map(|(k, v)| (*k, v.clone()))
            .collect(),
        _ => Contents::default(),
    }
}

/// 这一批碰不到、新旧该一样的表（小写的表名）：没有增删行列、没改表格对象的列名（这些会改别的表上的公式），
/// 请求里也没有一项点到它。表名认不出（只有一张表时不写也行）的算点到每张表。
fn untouched(
    request: &crate::edit::Edit,
    plan: &Plan<'_>,
    sheets: &[calamine::Sheet],
) -> HashSet<String> {
    let mut quiet: HashSet<String> = sheets.iter().map(|s| s.name.to_lowercase()).collect();
    if !(plan.sheets.is_empty() && plan.cols.is_empty() && plan.renames.is_empty()) {
        return HashSet::new();
    }
    let named = request
        .changes
        .iter()
        .map(|c| &c.sheet)
        .chain(request.replace.iter().map(|c| &c.sheet))
        .chain(request.fill.iter().map(|c| &c.sheet))
        .chain(request.sort.iter().map(|c| &c.sheet))
        .chain(request.notes.iter().map(|c| &c.sheet))
        .chain(request.links.iter().map(|c| &c.sheet));
    for name in named {
        match resolve(sheets, name) {
            Ok(s) => {
                quiet.remove(&s);
            }
            Err(_) => return HashSet::new(),
        }
    }
    quiet
}

/// 合并格：按行列去向挪，整块删光的不再有。
fn merged_match(
    original: &mut Workbook<'_>,
    output: &mut Workbook<'_>,
    name: &str,
    plan: &Plan<'_>,
) -> Result<()> {
    let (here_rows, here_cols) = (plan.rows(name), plan.cols(name));
    let merged = |book: &mut Workbook<'_>| -> Result<Vec<(u32, u32, u32, u32)>> {
        let mut all: Vec<_> = book
            .merge_cells_by_sheet_name(name)
            .map_err(|_| Error::VerifyFailed)?
            .into_iter()
            .map(|d| (d.start.0 + 1, d.start.1 + 1, d.end.0 + 1, d.end.1 + 1))
            .collect();
        all.sort_unstable();
        Ok(all)
    };
    let ends = |lines: Option<&Rows>, a: u32, b: u32| match lines {
        None => Some((a, b)),
        Some(lines) => {
            let first = lines.place(lines.alive_from(At::Old(a))?)?;
            let last = lines.place(lines.alive_until(At::Old(b))?)?;
            (first <= last).then_some((first, last))
        }
    };
    let mut expected_merged: Vec<_> = merged(original)?
        .into_iter()
        .filter_map(|(r1, c1, r2, c2)| {
            let (r1, r2) = ends(here_rows, r1, r2)?;
            let (c1, c2) = ends(here_cols, c1, c2)?;
            Some((r1, c1, r2, c2))
        })
        .collect();
    expected_merged.sort_unstable();
    if expected_merged != merged(output)? {
        return Err(Error::VerifyFailed);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Open;
    use crate::edit::{
        AddCols, AddRows, Change, DeleteCols, DeleteRows, Edit, NewSheet, create, edit,
    };
    use std::io::{Read, Write};

    fn book(sheets: &[(&str, Vec<Vec<&str>>)]) -> Vec<u8> {
        let sheets: Vec<NewSheet> = sheets
            .iter()
            .map(|(name, rows)| NewSheet {
                name: name.to_string(),
                rows: rows
                    .iter()
                    .map(|r| r.iter().map(|s| s.to_string()).collect())
                    .collect(),
            })
            .collect();
        create(&sheets, None).unwrap().bytes.unwrap()
    }

    fn column(n: u32) -> Vec<Vec<&'static str>> {
        (1..=n)
            .map(|i| vec![&*Box::leak(i.to_string().into_boxed_str())])
            .collect()
    }

    fn add(sheet: &str, after: u32, rows: &[&[&str]]) -> AddRows {
        AddRows {
            sheet: sheet.into(),
            after,
            rows: rows
                .iter()
                .map(|r| r.iter().map(|s| s.to_string()).collect())
                .collect(),
        }
    }

    fn delete(sheet: &str, rows: &[u32]) -> DeleteRows {
        DeleteRows {
            sheet: sheet.into(),
            rows: rows.to_vec(),
        }
    }

    /// 走公开入口（写入 + 独立核对），交回新文件。
    fn edited(data: &[u8], request: &Edit) -> Vec<u8> {
        let result = edit(data, &Open::new("t.xlsx"), request).unwrap();
        assert!(result.rejected.is_empty(), "{:?}", result.rejected);
        result.bytes.unwrap()
    }

    fn formula(data: &[u8], sheet: &str, row: u32, col: u32) -> Option<String> {
        let mut wb = Workbook::new(Cursor::new(data)).unwrap();
        worksheet(&mut wb, sheet, None)
            .unwrap()
            .remove(&(row, col))
            .and_then(|(_, f)| f)
            .map(|f| normalized(&f))
    }

    /// 把新文件某张表 XML 里的一段字换掉、重新打包（造写坏的输出）。
    fn tampered(data: &[u8], part: &str, from: &str, to: &str) -> Vec<u8> {
        let mut zip = zip::ZipArchive::new(Cursor::new(data)).unwrap();
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let mut hit = false;
        for i in 0..zip.len() {
            let mut f = zip.by_index(i).unwrap();
            let name = f.name().unwrap().to_string();
            let mut text = vec![];
            f.read_to_end(&mut text).unwrap();
            if name == part {
                let xml = String::from_utf8(text).unwrap();
                hit = xml.contains(from);
                text = xml.replacen(from, to, 1).into_bytes();
            }
            w.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            w.write_all(&text).unwrap();
        }
        assert!(hit, "{part} 里没有 {from}");
        w.finish().unwrap().into_inner()
    }

    #[test]
    fn wrong_moves_in_the_output_are_caught() {
        let source = book(&[(
            "表",
            vec![
                vec!["项目", "金额"],
                vec!["甲", "3"],
                vec!["乙", "4"],
                vec!["丙", "5"],
                vec!["合计", "=SUM(B2:B4)"],
                vec!["两倍", "=B5*2"],
            ],
        )]);
        let request = Edit {
            add_rows: vec![add("表", 4, &[&["丁", "6"]])],
            ..Edit::default()
        };
        let good = edited(&source, &request);
        assert_eq!(formula(&good, "表", 6, 2).as_deref(), Some("SUM(B2:B5)"));
        assert_eq!(formula(&good, "表", 7, 2).as_deref(), Some("B6*2"));
        let open = Open::new("t.xlsx");
        assert_eq!(compare(&source, &good, &request, &open), Ok(()));
        let sheet = "xl/worksheets/sheet1.xml";
        for (from, to) in [
            ("SUM(B2:B5)", "SUM(B2:B4)"), // 没扩
            ("SUM(B2:B5)", "SUM(B2:B6)"), // 多扩了
            ("B6*2", "B5*2"),             // 没移
            ("B6*2", "B7*2"),             // 移错一行
        ] {
            let bad = tampered(&good, sheet, from, to);
            assert_eq!(
                compare(&source, &bad, &request, &open),
                Err(Error::VerifyFailed),
                "{from} → {to}"
            );
        }
        // 什么都没改的输出也不放行
        assert_eq!(
            compare(&source, &source, &request, &open),
            Err(Error::VerifyFailed)
        );
    }

    #[test]
    fn a_total_on_another_sheet_grows_through_the_public_entry() {
        let source = book(&[
            (
                "数据",
                vec![
                    vec!["项", "数"],
                    vec!["a", "1"],
                    vec!["b", "2"],
                    vec!["c", "3"],
                ],
            ),
            ("汇总", vec![vec!["=SUM(数据!B2:B4)", "=数据!B3"]]),
        ]);
        let out = edited(
            &source,
            &Edit {
                add_rows: vec![add("数据", 4, &[&["d", "4"]])],
                delete_rows: vec![delete("数据", &[2])],
                ..Edit::default()
            },
        );
        assert_eq!(
            formula(&out, "汇总", 1, 1).as_deref(),
            Some("SUM(数据!B2:B4)")
        );
        assert_eq!(formula(&out, "汇总", 1, 2).as_deref(), Some("数据!B2"));
    }

    #[test]
    fn lowercase_formulas_whole_columns_and_row_ranges() {
        let source = book(&[(
            "表",
            vec![
                vec!["1", "=SUM(A:A)"],
                vec!["2", "=SUM(3:5)"],
                vec!["3"],
                vec!["4"],
                vec!["5"],
                vec!["6"],
            ],
        )]);
        let out = edited(
            &source,
            &Edit {
                changes: vec![Change {
                    sheet: String::new(),
                    cell: "C1".into(),
                    value: "=sum(a3:a5)+a6".into(),
                }],
                delete_rows: vec![delete("", &[4])],
                ..Edit::default()
            },
        );
        assert_eq!(formula(&out, "表", 1, 2).as_deref(), Some("SUM(A:A)"));
        assert_eq!(formula(&out, "表", 2, 2).as_deref(), Some("SUM(3:4)"));
        assert_eq!(formula(&out, "表", 1, 3).as_deref(), Some("SUM(A3:A4)+A5"));
    }

    #[test]
    fn formulas_in_new_rows_count_rows_after_their_own_insert() {
        let source = book(&[("表", column(10))]);
        let cases: Vec<(Edit, (u32, &str))> = vec![
            (
                Edit {
                    add_rows: vec![add("", 3, &[&["x"]]), add("", 1, &[&["=A5"]])],
                    ..Edit::default()
                },
                (2, "A6"),
            ),
            (
                Edit {
                    add_rows: vec![add("", 4, &[&["=A4*2+A9"]]), add("", 6, &[&["y"]])],
                    delete_rows: vec![delete("", &[2, 7])],
                    ..Edit::default()
                },
                (4, "A3*2+A8"),
            ),
            (
                Edit {
                    add_rows: vec![add("", 2, &[&["=A5+A6"]])],
                    delete_rows: vec![delete("", &[4])],
                    ..Edit::default()
                },
                (3, "#REF!+A5"),
            ),
            (
                Edit {
                    add_rows: vec![add("", 2, &[&["1"], &["=A3+1"]])],
                    ..Edit::default()
                },
                (4, "A3+1"),
            ),
        ];
        for (request, (row, want)) in cases {
            let out = edited(&source, &request);
            assert_eq!(formula(&out, "表", row, 1).as_deref(), Some(want));
        }
    }

    #[test]
    fn a_thousand_deleted_rows_check_in_one_pass() {
        let mut rows = column(1200);
        rows.push(vec!["=SUM(A1:A1200)"]);
        let source = book(&[("表", rows)]);
        let started = std::time::Instant::now();
        let out = edited(
            &source,
            &Edit {
                delete_rows: vec![delete("", &(100..1100).collect::<Vec<_>>())],
                ..Edit::default()
            },
        );
        assert_eq!(formula(&out, "表", 201, 1).as_deref(), Some("SUM(A1:A200)"));
        assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
    }
    #[test]
    fn wrong_column_moves_in_the_output_are_caught() {
        let source = book(&[
            (
                "表",
                vec![
                    vec!["项目", "一月", "二月", "合计"],
                    vec!["房租", "3", "4", "=SUM(B2:C2)"],
                    vec!["两倍", "=D2*2"],
                ],
            ),
            ("汇总", vec![vec!["=SUM(表!B2:C2)", "=表!$C$2"]]),
        ]);
        let request = Edit {
            add_cols: vec![AddCols {
                sheet: "表".into(),
                after: "C".into(),
                cols: vec![vec!["三月".into(), "5".into()]],
                from_row: 1,
            }],
            ..Edit::default()
        };
        let good = edited(&source, &request);
        assert_eq!(formula(&good, "表", 2, 5).as_deref(), Some("SUM(B2:D2)"));
        assert_eq!(formula(&good, "表", 3, 2).as_deref(), Some("E2*2"));
        assert_eq!(
            formula(&good, "汇总", 1, 1).as_deref(),
            Some("SUM(表!B2:D2)")
        );
        assert_eq!(formula(&good, "汇总", 1, 2).as_deref(), Some("表!$C$2"));
        let open = Open::new("t.xlsx");
        assert_eq!(compare(&source, &good, &request, &open), Ok(()));
        for (part, from, to) in [
            ("sheet1", "SUM(B2:D2)", "SUM(B2:C2)"), // 没扩
            ("sheet1", "SUM(B2:D2)", "SUM(B2:E2)"), // 多扩了
            ("sheet1", "E2*2", "D2*2"),             // 没移
            ("sheet1", "E2*2", "F2*2"),             // 移错一列
            ("sheet1", r#"r="D2""#, r#"r="D9""#),   // 新列的值放错行
            ("sheet2", "SUM(表!B2:D2)", "SUM(表!B2:C2)"),
        ] {
            let part = format!("xl/worksheets/{part}.xml");
            let bad = tampered(&good, &part, from, to);
            assert_eq!(
                compare(&source, &bad, &request, &open),
                Err(Error::VerifyFailed),
                "{from} → {to}"
            );
        }
        assert_eq!(
            compare(&source, &source, &request, &open),
            Err(Error::VerifyFailed)
        );

        let request = Edit {
            delete_cols: vec![DeleteCols {
                sheet: "表".into(),
                cols: vec!["B".into()],
            }],
            ..Edit::default()
        };
        let good = edited(&source, &request);
        assert_eq!(formula(&good, "表", 2, 3).as_deref(), Some("SUM(B2:B2)"));
        assert_eq!(formula(&good, "表", 3, 1), None);
        assert_eq!(formula(&good, "汇总", 1, 2).as_deref(), Some("表!$B$2"));
        assert_eq!(compare(&source, &good, &request, &open), Ok(()));
        let bad = tampered(&good, "xl/worksheets/sheet2.xml", "表!$B$2", "表!$C$2");
        assert_eq!(
            compare(&source, &bad, &request, &open),
            Err(Error::VerifyFailed)
        );
    }

    #[test]
    fn wrong_rule_ranges_and_link_places_are_caught() {
        let plain = book(&[("表", column(6)), ("汇总", vec![vec!["1"]])]);
        let source = tampered(
            &plain,
            "xl/worksheets/sheet1.xml",
            "</sheetData>",
            r#"</sheetData><conditionalFormatting sqref="A2:A5 A6"><cfRule type="expression" priority="1" dxfId="0"><formula>A2&gt;1</formula></cfRule></conditionalFormatting><dataValidations count="1"><dataValidation type="whole" sqref="A3"><formula1>0</formula1></dataValidation></dataValidations><hyperlinks><hyperlink ref="A4" location="表!A6" display="x"/></hyperlinks>"#,
        );
        let source = tampered(
            &source,
            "xl/worksheets/sheet2.xml",
            "</sheetData>",
            r#"</sheetData><hyperlinks><hyperlink ref="A1" location="表!A5" display="y"/></hyperlinks>"#,
        );
        let request = Edit {
            delete_rows: vec![delete("表", &[3])],
            add_rows: vec![add("表", 4, &[&["x"]])],
            ..Edit::default()
        };
        let good = edited(&source, &request);
        let open = Open::new("t.xlsx");
        assert_eq!(compare(&source, &good, &request, &open), Ok(()));
        for (part, from, to) in [
            ("sheet1", r#"sqref="A2:A5 A6""#, r#"sqref="A2:A4 A6""#), // 范围没扩进新行
            ("sheet1", r#"sqref="A2:A5 A6""#, r#"sqref="A2:A5""#),    // 少了一段
            ("sheet1", r#"ref="A3""#, r#"ref="A4""#),                 // 超链接的格子没移
            ("sheet1", r#"location="表!A6""#, r#"location="表!A7""#), // 位置挪错
            ("sheet2", r#"location="表!A5""#, r#"location="表!A4""#), // 别的表上的位置挪错
        ] {
            let part = format!("xl/worksheets/{part}.xml");
            let bad = tampered(&good, &part, from, to);
            assert_eq!(
                compare(&source, &bad, &request, &open),
                Err(Error::VerifyFailed),
                "{from} → {to}"
            );
        }
        // 整条落空的数据验证不该还在
        let bad = tampered(
            &good,
            "xl/worksheets/sheet1.xml",
            "</sheetData>",
            r#"</sheetData><dataValidations count="1"><dataValidation type="whole" sqref="A3"><formula1>0</formula1></dataValidation></dataValidations>"#,
        );
        assert_eq!(
            compare(&source, &bad, &request, &open),
            Err(Error::VerifyFailed)
        );
    }
}
