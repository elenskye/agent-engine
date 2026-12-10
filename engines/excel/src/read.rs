//! 按行读一张表、按条件查大表（设计稿 §5）；整张表的显示文字（`grid`）和纯文字（`text`）。
//!
//! 都是从上往下流式读（`docs/decisions.md`「读」）：按行号读到要的最后一行就停；按条件查时读到范围的尽头，只留符合的行。

use crate::addr::{Area, MAX_ROW, col_name, col_number};
use crate::book::{Book, Frame, Row, SheetKind, Visibility, guess_header, name};
use crate::error::{Error, Result};
use crate::flow::Flow;
use crate::value::{Cell, Value, parse_date};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

/// 读的样子。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum View {
    /// 带地址：`3：A=房租 | B=3000 | D==B3*2（结果 6000）`，公式写出来。要改格子时用。
    #[default]
    Cells,
    /// Markdown 表格：表头 + 每行前面是行号，格子只写值。读大表时用。
    Table,
}

/// 条件里怎么比。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Op {
    #[serde(rename = "=")]
    Eq,
    #[serde(rename = "!=")]
    Ne,
    #[serde(rename = ">")]
    Gt,
    #[serde(rename = ">=")]
    Ge,
    #[serde(rename = "<")]
    Lt,
    #[serde(rename = "<=")]
    Le,
    #[serde(rename = "contains")]
    Contains,
    #[serde(rename = "empty")]
    Empty,
    #[serde(rename = "not_empty")]
    NotEmpty,
}

impl Op {
    pub fn symbol(self) -> &'static str {
        match self {
            Op::Eq => "=",
            Op::Ne => "!=",
            Op::Gt => ">",
            Op::Ge => ">=",
            Op::Lt => "<",
            Op::Le => "<=",
            Op::Contains => "含",
            Op::Empty => "是空的",
            Op::NotEmpty => "不是空的",
        }
    }
}

/// 一个条件：`column`（表头里的列名或列字母；不写就是这一行的任何一格）`op` `value`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cond {
    #[serde(default)]
    pub column: Option<String>,
    pub op: Op,
    #[serde(default)]
    pub value: String,
}

/// 默认最多几行、上限。
pub const DEFAULT_LIMIT: usize = 200;
pub const MAX_LIMIT: usize = 1000;
/// 默认最多几个字、上限。
pub const DEFAULT_MAX_CHARS: usize = 20_000;
pub const MAX_MAX_CHARS: usize = 100_000;
/// `table` 视图里一格最多几个字（照 Pomelo `office.rs`）。
pub const TABLE_CELL_CHARS: usize = 200;

/// `excel_read` 的参数。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Read {
    /// 表名；只有一张表时可以不写。
    pub sheet: String,
    /// 物理行号的范围：`"3-200"`、`"5"`、`"300-"`；不写就是整张表。
    pub rows: Option<String>,
    /// 只要这几列：`"A-E"`、`"A,C,F"`、`"金额,日期"`（表头里的列名），可以混着写。
    pub columns: Option<String>,
    /// 几个条件，都要满足。
    #[serde(rename = "where")]
    pub filter: Vec<Cond>,
    pub view: View,
    /// 最多几行（默认 200，上限 1000）。
    pub limit: Option<usize>,
    /// 最多几个字（默认 20000，上限 100000），截在行边上。
    pub max_chars: Option<usize>,
    /// 表头是第几行；不写就猜。
    pub header_row: Option<u32>,
    /// 表格对象或透视表的名字：给了就读它占的那块（`sheet` 可以不写），`rows`、`columns`、`where` 在它的范围里起作用。
    pub table: Option<String>,
}

/// `excel_read` 的结果。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Rows {
    pub sheet: String,
    pub view: View,
    /// 要的行号范围（`to` 是 `None`：到表的最后）。
    pub from: u32,
    pub to: Option<u32>,
    pub header_row: Option<u32>,
    pub header: Vec<(u32, String)>,
    /// 只取了这几列（空的是全部）。
    pub columns: Vec<u32>,
    /// 列出来的行（只留 `columns` 里的格子）。
    pub rows: Vec<Row>,
    /// 范围里符合条件的一共几行；没给条件、读满就停了的时候不知道（`None`）。
    pub matched: Option<usize>,
    /// 还有没列出的：接着读时 `rows` 写这个，别的参数照旧。
    pub next: Option<String>,
    /// 读到了表的最后时，有内容的最后一行（范围里没内容时用来提示）。
    pub last_row: Option<u32>,
    /// 按 `table` 读的时候，表格对象或透视表的名字。
    pub table: Option<String>,
    /// 写给模型的样子。
    pub text: String,
}

/// 一张表的显示文字（知识库、Pith 的正文用）：有内容的行，从最左到最右用到的列，每格是显示的样子。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Grid {
    pub sheet: String,
    pub header_row: Option<u32>,
    /// `cells[0]` 是第几列（从 1 起）；空表是 0。
    pub first_col: u32,
    pub last_col: u32,
    pub rows: Vec<GridRow>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GridRow {
    pub row: u32,
    pub hidden: bool,
    /// 每列一格（`first_col` 起，没有内容的是空字符串），日期、百分比是显示的样子，公式只给结果。
    pub cells: Vec<String>,
}

impl Grid {
    /// 表头那一格的写法：`B 金额`（没有表头、或这一列表头是空的就只写列字母）。
    fn head_cell(&self, col: u32) -> String {
        let name = self
            .header_row
            .and_then(|h| self.rows.iter().find(|r| r.row == h))
            .and_then(|r| r.cells.get((col - self.first_col) as usize))
            .map(|t| table_text(t))
            .unwrap_or_default();
        if name.is_empty() {
            col_name(col)
        } else {
            format!("{} {name}", col_name(col))
        }
    }

    /// Markdown 表格的表头两行：`| 行 | A 项目 | B 金额 |` 和分隔行。
    pub fn markdown_header(&self) -> String {
        let cols: Vec<String> = (self.first_col..=self.last_col)
            .map(|c| self.head_cell(c))
            .collect();
        markdown_head(&cols)
    }

    /// 第 `i` 行（`rows[i]`）的 Markdown：`| 4 | 房租 | 3000 |`，格子压成一行、`|` 换成 `/`、超过 200 字截断。
    pub fn markdown_row(&self, i: usize) -> String {
        let r = &self.rows[i];
        let cells: Vec<String> = r.cells.iter().map(|t| table_text(t)).collect();
        markdown_line(r.row, r.hidden, &cells)
    }
}

fn markdown_head(cols: &[String]) -> String {
    format!(
        "| 行 | {} |\n| --- |{}",
        cols.join(" | "),
        " --- |".repeat(cols.len())
    )
}

pub(crate) fn markdown_line(row: u32, hidden: bool, cells: &[String]) -> String {
    format!(
        "| {row}{} | {} |",
        if hidden { "（隐藏的行）" } else { "" },
        cells.join(" | ")
    )
}

/// `table` 视图里一格的字：压成一行（连着的空白并成一个空格）、`|` 换成 `/`、超过 200 字截断（照 Pomelo）。
fn table_text(s: &str) -> String {
    let flat: String = name(s).replace('|', "/");
    if flat.chars().count() > TABLE_CELL_CHARS {
        format!(
            "{}…",
            flat.chars().take(TABLE_CELL_CHARS).collect::<String>()
        )
    } else {
        flat
    }
}

/// `table` 视图里一格：只写值；没存结果的公式写「（待 Excel 重算）」。
pub(crate) fn table_cell(c: &Cell) -> String {
    let v = c.display();
    if c.formula.is_some() && c.stale && v.is_empty() {
        "（待 Excel 重算）".into()
    } else {
        table_text(&v)
    }
}

/// 表头行里每列的字：(列号, 列名)。
type Header = Vec<(u32, String)>;

// ---------- 参数的读法 ----------

/// `"3-200"`、`"5"`、`"300-"`、`"3:200"`、`"3–200"` → (从, 到)。
pub(crate) fn parse_rows(spec: Option<&str>) -> Result<(u32, Option<u32>)> {
    let Some(spec) = spec.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok((1, None));
    };
    let bad = || Error::BadAddress {
        text: spec.to_string(),
    };
    let num = |s: &str| -> Result<u32> {
        let n: u32 = s.trim().parse().map_err(|_| bad())?;
        if (1..=MAX_ROW).contains(&n) {
            Ok(n)
        } else {
            Err(bad())
        }
    };
    match spec.split_once(['-', ':', '–', '—', '~']) {
        None => {
            let n = num(spec)?;
            Ok((n, Some(n)))
        }
        Some((a, b)) => {
            let from = if a.trim().is_empty() { 1 } else { num(a)? };
            let to = if b.trim().is_empty() {
                None
            } else {
                Some(num(b)?)
            };
            if to.is_some_and(|t| t < from) {
                return Err(bad());
            }
            Ok((from, to))
        }
    }
}

/// 表头里找列名：先精确，再比归一化后的（大小写、空白、全角半角、简繁）。
fn by_header(item: &str, header: &[(u32, String)]) -> Option<u32> {
    header
        .iter()
        .find(|(_, h)| h == item)
        .or_else(|| {
            let want = folded(item);
            header.iter().find(|(_, h)| folded(h) == want)
        })
        .map(|(c, _)| *c)
}

fn letters(item: &str) -> Option<u32> {
    let t = item.trim();
    if t.is_empty() || !t.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    col_number(&t.to_ascii_uppercase())
}

fn no_column(item: &str, header: &[(u32, String)]) -> Error {
    Error::NoColumn {
        name: item.to_string(),
        have: header
            .iter()
            .map(|(c, h)| format!("{} {h}", col_name(*c)))
            .collect(),
    }
}

/// 一列：列名（先）或列字母。
pub(crate) fn one_column(item: &str, header: &[(u32, String)]) -> Result<u32> {
    let item = item.trim();
    header
        .iter()
        .find(|(_, h)| h == item)
        .map(|(c, _)| *c)
        .or_else(|| letters(item))
        .or_else(|| by_header(item, header))
        .ok_or_else(|| no_column(item, header))
}

/// `"A-E"`、`"A,C"`、`"金额，日期"`、混着写 → 排好的列号。
pub(crate) fn parse_columns(spec: Option<&str>, header: &[(u32, String)]) -> Result<Vec<u32>> {
    let Some(spec) = spec.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(vec![]);
    };
    let mut out = vec![];
    for item in spec.split([',', '，', '、', ';', '；']) {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        if let Ok(c) = one_column(item, header) {
            out.push(c);
            continue;
        }
        let range = item
            .split_once(['-', ':', '–', '—'])
            .and_then(|(a, b)| Some((letters(a)?, letters(b)?)));
        match range {
            Some((a, b)) => out.extend(a.min(b)..=a.max(b)),
            None => return Err(no_column(item, header)),
        }
    }
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

// ---------- 条件 ----------

/// 比大小用的数：数字、百分比（存的是 0.125）、日期（1900 年起算的序号；`time` 是不是带时间）。
#[derive(Debug, Clone, Copy, PartialEq)]
enum Num {
    Plain(f64),
    Pct(f64),
    Date { serial: f64, time: bool },
}

/// 文字看起来是数、百分比还是日期（CSV 的格子、条件里写的值都按这个认）。
fn text_num(s: &str) -> Option<Num> {
    let t = s.trim();
    if !t.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    if let Some(p) = t.strip_suffix('%') {
        return p
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|x| x.is_finite())
            .map(|x| Num::Pct(x / 100.0));
    }
    if let Ok(x) = t.parse::<f64>() {
        return x.is_finite().then_some(Num::Plain(x));
    }
    parse_date(t).map(|serial| Num::Date {
        serial,
        time: t.contains(':'),
    })
}

fn cell_num(v: &Value) -> Option<Num> {
    match v {
        Value::Number(x) => Some(Num::Plain(*x)),
        Value::Percent(x) => Some(Num::Pct(*x)),
        Value::Date { serial, .. } => Some(Num::Date {
            serial: *serial,
            time: true,
        }),
        Value::Text(s) => text_num(s),
        _ => None,
    }
}

fn close(a: f64, b: f64) -> bool {
    a == b || (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

fn order(a: f64, b: f64) -> Ordering {
    if close(a, b) {
        Ordering::Equal
    } else {
        a.partial_cmp(&b).unwrap_or(Ordering::Equal)
    }
}

/// 格子和条件里的值按数比：百分比格子对不带 `%` 的数时按显示的数比（12.5% 对 12.5），日期对不带时间的日子时
/// 只比到天。两边不是同一类（日期对百分比）交 `None`。
fn compare(cell: Num, want: Num) -> Option<Ordering> {
    use Num::*;
    match (cell, want) {
        (Plain(a), Plain(b)) | (Pct(a), Pct(b)) | (Plain(a), Pct(b)) => Some(order(a, b)),
        (Pct(a), Plain(b)) => Some(order(a * 100.0, b)),
        (Date { serial: a, .. }, Date { serial: b, time }) => {
            Some(order(if time { a } else { a.floor() }, b))
        }
        (Date { serial: a, .. }, Plain(b)) | (Plain(a), Date { serial: b, .. }) => {
            Some(order(a, b))
        }
        _ => None,
    }
}

/// 文字比较用的样子：engine-core 的归一化（大小写、全角半角、简繁、弯直引号、多余空白）。
fn folded(s: &str) -> String {
    engine_core::find::normalize(s).text
}

/// 解好列号的条件（`excel_read` 的 `where`；`excel_format` 的筛选也用它判断一行）。
pub(crate) struct Test {
    col: Option<u32>,
    op: Op,
    /// 条件里的值归一化后的样子。
    text: String,
    num: Option<Num>,
    /// 写给模型的样子：`B 金额 > 100`。
    label: String,
}

impl Test {
    fn new(c: &Cond, header: &[(u32, String)]) -> Result<Test> {
        let col = match c.column.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(item) => Some(one_column(item, header)?),
            None => None,
        };
        Test::at(col, c, header)
    }

    /// 列号已经解好（`None` 是这一行的任何一格）。
    pub(crate) fn at(col: Option<u32>, c: &Cond, header: &[(u32, String)]) -> Result<Test> {
        if col.is_none() && !matches!(c.op, Op::Contains | Op::Eq) {
            return Err(Error::BadCondition {
                text: format!(
                    "「{}」要写 column（哪一列）；不写列的只能用 contains 或 =",
                    c.op.symbol()
                ),
            });
        }
        if !matches!(c.op, Op::Empty | Op::NotEmpty) && c.value.trim().is_empty() {
            return Err(Error::BadCondition {
                text: format!("「{}」要写 value（和什么比）", c.op.symbol()),
            });
        }
        let column = match col {
            Some(n) => match header.iter().find(|(h, _)| *h == n) {
                Some((_, h)) => format!("{} {h}", col_name(n)),
                None => col_name(n),
            },
            None => "任何一格".into(),
        };
        let label = match c.op {
            Op::Empty | Op::NotEmpty => format!("{column}{}", c.op.symbol()),
            Op::Contains => format!("{column}含「{}」", c.value.trim()),
            op => format!("{column} {} {}", op.symbol(), c.value.trim()),
        };
        Ok(Test {
            col,
            op: c.op,
            text: folded(&c.value),
            num: text_num(&c.value),
            label,
        })
    }

    fn cell_ok(&self, cell: Option<&Cell>) -> bool {
        let shown = cell.map_or(String::new(), |c| c.display());
        let empty = shown.trim().is_empty();
        match self.op {
            Op::Empty => empty,
            Op::NotEmpty => !empty,
            Op::Contains => folded(&shown).contains(&self.text),
            op => {
                if empty {
                    return op == Op::Ne;
                }
                let ord = match (cell.and_then(|c| cell_num(&c.value)), self.num) {
                    (Some(a), Some(b)) => compare(a, b),
                    // 文字对文字：比归一化后的（不分大小写、全角半角、简繁），>、< 照字的先后
                    (None, None) => Some(folded(&shown).cmp(&self.text)),
                    _ => None,
                };
                match (op, ord) {
                    (Op::Eq, Some(o)) => o == Ordering::Equal,
                    (Op::Eq, None) => folded(&shown) == self.text,
                    (Op::Ne, Some(o)) => o != Ordering::Equal,
                    (Op::Ne, None) => folded(&shown) != self.text,
                    (Op::Gt, Some(o)) => o == Ordering::Greater,
                    (Op::Ge, Some(o)) => o != Ordering::Less,
                    (Op::Lt, Some(o)) => o == Ordering::Less,
                    (Op::Le, Some(o)) => o != Ordering::Greater,
                    _ => false,
                }
            }
        }
    }

    pub(crate) fn row_ok(&self, row: &Row) -> bool {
        match self.col {
            Some(c) => self.cell_ok(row.cell(c)),
            None => row.cells.iter().any(|c| self.cell_ok(Some(c))),
        }
    }
}

// ---------- 读 ----------

/// 范围里的合并格、数组公式和行有交集的。
fn overlapping(areas: &[Area], first: u32, last: u32, cols: &[u32]) -> Vec<Area> {
    areas
        .iter()
        .copied()
        .filter(|a| a.first_row <= last && a.last_row >= first)
        .filter(|a| cols.is_empty() || cols.iter().any(|c| (a.first_col..=a.last_col).contains(c)))
        .collect()
}

fn join_areas(areas: &[Area]) -> String {
    areas
        .iter()
        .map(Area::to_string)
        .collect::<Vec<_>>()
        .join("、")
}

/// 表的说明：隐藏、保护、不能增删行。
pub(crate) fn sheet_notes(
    visibility: Visibility,
    protected: bool,
    fixed: &[crate::Fixed],
) -> String {
    let mut notes = vec![];
    match visibility {
        Visibility::Visible => {}
        Visibility::Hidden => notes.push("隐藏的表".to_string()),
        Visibility::VeryHidden => notes.push("很隐藏的表，只能在 VBA 里取消隐藏".to_string()),
    }
    if protected {
        notes.push("设了保护，不能改".into());
    }
    if !fixed.is_empty() {
        notes.push(format!(
            "有{}，只能改格子、不能加行删行",
            fixed
                .iter()
                .map(|f| f.label())
                .collect::<Vec<_>>()
                .join("、")
        ));
    }
    if notes.is_empty() {
        String::new()
    } else {
        format!("（{}）", notes.join("，"))
    }
}

/// 隐藏的列写成 `D`、`F:H`，只列 `cols`（空的是全部）里的。
fn hidden_cols_text(hidden: &[(u32, u32)], first: u32, last: u32) -> String {
    hidden
        .iter()
        .filter(|(a, b)| *a <= last && *b >= first)
        .map(|(a, b)| {
            let (a, b) = ((*a).max(first), (*b).min(last));
            if a == b {
                col_name(a)
            } else {
                format!("{}:{}", col_name(a), col_name(b))
            }
        })
        .collect::<Vec<_>>()
        .join("、")
}

fn range_text(from: u32, to: Option<u32>) -> String {
    match to {
        Some(t) if t == from => format!("第 {from} 行"),
        Some(t) => format!("第 {from}–{t} 行"),
        None if from == 1 => "整张表".into(),
        None => format!("第 {from} 行起"),
    }
}

impl Book {
    /// 表头：给了 `header_row` 就用它，不然从前 10 行有内容的里猜。只读到表头那里就停。
    pub(crate) fn header_of(
        &self,
        idx: usize,
        given: Option<u32>,
    ) -> Result<(Option<u32>, Header)> {
        if let Some(h) = given {
            if !(1..=MAX_ROW).contains(&h) {
                return Err(Error::BadAddress {
                    text: h.to_string(),
                });
            }
            let mut found = None;
            self.scan(idx, false, 1, &mut |r| {
                if r.row == h {
                    found = Some(r.header());
                }
                if r.row >= h { Flow::Stop } else { Flow::Go }
            })?;
            return Ok((Some(h), found.unwrap_or_default()));
        }
        let mut head: Vec<Row> = vec![];
        self.scan(idx, false, 1, &mut |r| {
            head.push(r);
            if head.len() >= crate::book::HEADER_LOOK {
                Flow::Stop
            } else {
                Flow::Go
            }
        })?;
        let h = guess_header(&head);
        let header = h
            .and_then(|h| head.iter().find(|r| r.row == h))
            .map_or(vec![], Row::header);
        Ok((h, header))
    }

    /// 按行读一张表，或按条件查（`excel_read`）。行号永远是文件里的行号。
    pub fn read(&self, q: &Read) -> Result<Rows> {
        let scope = match q.table.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            Some(t) => Some(self.scope(t, &q.sheet)?),
            None => None,
        };
        let idx = match &scope {
            Some(s) => s.idx,
            None => self.index(&q.sheet)?,
        };
        let info = self.sheets[idx].clone();
        let (from, to) = parse_rows(q.rows.as_deref())?;
        let (from, to) = match &scope {
            Some(s) => s.rows(from, to)?,
            None => (from, to),
        };
        let limit = q.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
        let max_chars = q
            .max_chars
            .unwrap_or(DEFAULT_MAX_CHARS)
            .clamp(1, MAX_MAX_CHARS);
        let (header_row, header) = match &scope {
            Some(s) if q.header_row.is_none() => match &s.header {
                Some(h) => h.clone(),
                None => {
                    let (h, top) = self.header_of(idx, Some(s.area.first_row))?;
                    (h, s.within(top))
                }
            },
            _ => self.header_of(idx, q.header_row)?,
        };
        let columns = parse_columns(q.columns.as_deref(), &header)?;
        let columns = match &scope {
            Some(s) => s.columns(columns, &header)?,
            None => columns,
        };
        let tests: Vec<Test> = q
            .filter
            .iter()
            .map(|c| Test::new(c, &header))
            .collect::<Result<_>>()?;
        let table = q.view == View::Table;
        // 按表格对象、透视表读又带了条件时，只在数据行里找：表头行、汇总行不算命中，也不计数。
        let outside: Vec<u32> = match &scope {
            Some(s) if !tests.is_empty() => header_row.into_iter().chain(s.totals).collect(),
            _ => vec![],
        };

        let mut given: Vec<Row> = vec![];
        let mut chars = 0usize;
        let mut matched = 0usize;
        let mut left: Option<u32> = None;
        let out = self.scan(idx, true, from, &mut |row| {
            if row.row < from {
                return Flow::Go;
            }
            if to.is_some_and(|t| row.row > t) {
                return Flow::Stop;
            }
            if table && Some(row.row) == header_row {
                return Flow::Go;
            }
            if outside.contains(&row.row) {
                return Flow::Go;
            }
            if !tests.iter().all(|t| t.row_ok(&row)) {
                return Flow::Go;
            }
            let shown = project(row, &columns);
            if !shown.cells.iter().any(|c| !c.is_blank()) {
                return Flow::Go;
            }
            matched += 1;
            if left.is_none() && given.len() < limit {
                let n = estimate(&shown, table) + 1;
                if given.is_empty() || chars + n <= max_chars {
                    chars += n;
                    given.push(shown);
                    return Flow::Go;
                }
            }
            if left.is_none() {
                left = Some(shown.row);
            }
            if tests.is_empty() {
                Flow::Stop
            } else {
                Flow::Go
            }
        })?;
        let frame = out.frame.unwrap_or_default();
        let mut rows = Rows {
            sheet: info.name.clone(),
            view: q.view,
            from,
            to,
            header_row,
            header,
            columns,
            rows: given,
            matched: (!tests.is_empty() || left.is_none()).then_some(matched),
            next: None,
            last_row: out.complete.then_some(out.last_row),
            table: scope.as_ref().map(|s| s.name.clone()),
            text: String::new(),
        };
        // 写出来超过字数的，从后面去掉几行
        loop {
            rows.next = left.map(|r| match to {
                Some(t) => format!("{r}-{t}"),
                None => format!("{r}-"),
            });
            rows.text = render(&rows, &info, &frame, &out.arrays, self.recalc, &tests);
            if let Some(s) = &scope {
                rows.text.insert_str(0, &format!("{}\n", s.note));
            }
            if rows.text.chars().count() <= max_chars || rows.rows.len() <= 1 {
                break;
            }
            let dropped = rows.rows.pop().unwrap();
            left = Some(dropped.row);
        }
        if rows.rows.len() == 1 && rows.text.chars().count() > max_chars {
            rows.text = rows.text.chars().take(max_chars).collect::<String>()
                + "…（这一行太长，后面的截掉了；用 columns 只取几列再读）";
        }
        Ok(rows)
    }

    /// 整张表的显示文字（知识库、Pith 的正文用）。有内容的行；格子是显示的样子，公式只给结果。
    pub fn grid(&self, sheet: &str) -> Result<Grid> {
        self.grid_at(self.index(sheet)?)
    }

    /// 第 `idx` 张表的 [`Book::grid`]。
    pub fn grid_at(&self, idx: usize) -> Result<Grid> {
        let mut rows: Vec<Row> = vec![];
        self.scan(idx, false, 1, &mut |r| {
            if r.cells.iter().any(|c| !c.display().trim().is_empty()) {
                rows.push(r);
            }
            Flow::Go
        })?;
        let header_row = guess_header(&rows);
        let first_col = rows
            .iter()
            .filter_map(|r| r.cells.iter().find(|c| !c.display().is_empty()))
            .map(|c| c.col)
            .min()
            .unwrap_or(0);
        let last_col = rows
            .iter()
            .filter_map(|r| r.cells.iter().rev().find(|c| !c.display().is_empty()))
            .map(|c| c.col)
            .max()
            .unwrap_or(0);
        let rows = rows
            .into_iter()
            .map(|r| {
                let mut cells = vec![String::new(); (last_col + 1 - first_col.max(1)) as usize];
                for c in &r.cells {
                    if (first_col..=last_col).contains(&c.col) {
                        cells[(c.col - first_col) as usize] = c.display();
                    }
                }
                GridRow {
                    row: r.row,
                    hidden: r.hidden,
                    cells,
                }
            })
            .collect();
        Ok(Grid {
            sheet: self.sheets[idx].name.clone(),
            header_row,
            first_col,
            last_col,
            rows,
        })
    }

    /// 纯文字（Pith 原来的样子）：每张有内容的表，表名一行（CSV 不写），下面每行的格子用制表符隔开（显示的样子，
    /// 压成一行，行尾的空格子不写），表和表之间空一行。
    pub fn text(&self) -> Result<String> {
        let mut out = String::new();
        for (idx, info) in self.sheets.iter().enumerate() {
            if info.kind == SheetKind::Chart {
                continue;
            }
            let grid = self.grid_at(idx)?;
            if grid.rows.is_empty() {
                continue;
            }
            if !out.is_empty() {
                out.push('\n');
            }
            // CSV 只有一张表，名字是文件名，不写（照 Pith 读 CSV 的样子）
            if self.format != crate::Format::Csv {
                out.push_str(&info.name);
                out.push('\n');
            }
            for r in &grid.rows {
                let cells: Vec<String> = r.cells.iter().map(|c| name(c)).collect();
                let end = cells
                    .iter()
                    .rposition(|c| !c.is_empty())
                    .map_or(0, |i| i + 1);
                out.push_str(&cells[..end].join("\t"));
                out.push('\n');
            }
        }
        Ok(out)
    }
}

/// 只留 `cols` 里的格子（空的是全部）。
fn project(mut row: Row, cols: &[u32]) -> Row {
    if !cols.is_empty() {
        row.cells.retain(|c| cols.binary_search(&c.col).is_ok());
    }
    row
}

/// 先估一行写出来几个字（`table` 视图按这一行自己的格子估，写出来以后再按实际的截）。
fn estimate(row: &Row, table: bool) -> usize {
    if table {
        row.row.to_string().len()
            + 4
            + row
                .cells
                .iter()
                .map(|c| table_cell(c).chars().count() + 3)
                .sum::<usize>()
    } else {
        row.line().chars().count()
    }
}

fn render(
    rows: &Rows,
    info: &crate::SheetInfo,
    frame: &Frame,
    arrays: &[Area],
    recalc: bool,
    tests: &[Test],
) -> String {
    let notes = sheet_notes(info.visibility, frame.protected, &frame.fixed);
    let mut out = format!("表「{}」{notes}：", info.name);
    if info.kind == SheetKind::Chart {
        out.push_str("图表页，没有格子。");
        return out;
    }
    let cond = tests
        .iter()
        .map(|t| t.label.as_str())
        .collect::<Vec<_>>()
        .join("，且 ");
    let range = range_text(rows.from, rows.to);
    let n = rows.rows.len();
    let (first, last) = (
        rows.rows.first().map_or(rows.from, |r| r.row),
        rows.rows.last().map_or(rows.from, |r| r.row),
    );
    if n == 0 {
        if !tests.is_empty() {
            out.push_str(&format!("{range}里没有符合（{cond}）的行。"));
        } else if rows.last_row == Some(0) {
            out.push_str("空的，没有格子。");
        } else {
            out.push_str(&format!("{range}没有内容"));
            if let Some(l) = rows.last_row {
                out.push_str(&format!("（有内容的到第 {l} 行）"));
            }
            out.push('。');
        }
        return out;
    }
    if tests.is_empty() {
        out.push_str(&format!(
            "{range}，列出第 {first}–{last} 行里有内容的 {n} 行"
        ));
        if !rows.columns.is_empty() {
            out.push_str(&format!("（只取 {}）", cols_text(&rows.columns)));
        }
        out.push('。');
    } else {
        out.push_str(&format!(
            "{range}里符合（{cond}）的有 {} 行，列出 {n} 行",
            rows.matched.unwrap_or(n)
        ));
        if !rows.columns.is_empty() {
            out.push_str(&format!("（只取 {}）", cols_text(&rows.columns)));
        }
        out.push('。');
    }
    out.push('\n');
    match rows.header_row {
        Some(h) if !rows.header.is_empty() => out.push_str(&format!(
            "表头第 {h} 行：{}",
            rows.header
                .iter()
                .map(|(c, t)| format!("{} {t}", col_name(*c)))
                .collect::<Vec<_>>()
                .join(" · ")
        )),
        Some(h) => out.push_str(&format!("表头第 {h} 行是空的")),
        None if !rows.header.is_empty() => out.push_str(&format!(
            "没有表头行，列名：{}",
            rows.header
                .iter()
                .map(|(c, t)| format!("{} {t}", col_name(*c)))
                .collect::<Vec<_>>()
                .join(" · ")
        )),
        None => out.push_str("猜不出表头（可以用 header_row 指定）"),
    }
    let merged = overlapping(&frame.merged, first, last, &rows.columns);
    if !merged.is_empty() {
        out.push_str(&format!(
            "\n合并的格子 {}（只改左上角那格）",
            join_areas(&merged)
        ));
    }
    let arrays = overlapping(arrays, first, last, &rows.columns);
    if !arrays.is_empty() {
        out.push_str(&format!("\n数组公式 {}（不能改）", join_areas(&arrays)));
    }
    let shown_first = rows.columns.first().copied().unwrap_or(1);
    let shown_last = rows.columns.last().copied().unwrap_or(crate::addr::MAX_COL);
    let hidden = hidden_cols_text(&frame.hidden_cols, shown_first, shown_last);
    if !hidden.is_empty() {
        out.push_str(&format!("\n隐藏的列 {hidden}"));
    }
    if recalc {
        out.push_str("\n整份要 Excel 打开时重算，公式的结果都待 Excel 重算。");
    }
    out.push('\n');
    if rows.view == View::Table {
        let cols = table_cols(rows);
        let head: Vec<String> = cols
            .iter()
            .map(|c| match rows.header.iter().find(|(h, _)| h == c) {
                Some((_, t)) => format!("{} {}", col_name(*c), table_text(t)),
                None => col_name(*c),
            })
            .collect();
        out.push_str(&markdown_head(&head));
        for r in &rows.rows {
            let cells: Vec<String> = cols
                .iter()
                .map(|c| r.cell(*c).map_or(String::new(), table_cell))
                .collect();
            out.push('\n');
            out.push_str(&markdown_line(r.row, r.hidden, &cells));
        }
    } else {
        for (i, r) in rows.rows.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            out.push_str(&r.line());
        }
    }
    if let Some(next) = &rows.next {
        match rows.matched {
            Some(m) if m > n => out.push_str(&format!(
                "\n……还有 {} 行没列出，接着读：rows=\"{next}\"",
                m - n
            )),
            _ => out.push_str(&format!("\n……还有，接着读：rows=\"{next}\"")),
        }
    }
    out
}

/// `table` 视图的列：给了 `columns` 就是它们；不然从表头和这几行用到的最左一列到最右一列。
fn table_cols(rows: &Rows) -> Vec<u32> {
    if !rows.columns.is_empty() {
        return rows.columns.clone();
    }
    let cols = rows.header.iter().map(|(c, _)| *c).chain(
        rows.rows
            .iter()
            .flat_map(|r| r.cells.iter().filter(|c| !c.is_blank()).map(|c| c.col)),
    );
    let (mut lo, mut hi) = (u32::MAX, 0);
    for c in cols {
        lo = lo.min(c);
        hi = hi.max(c);
    }
    if hi == 0 { vec![] } else { (lo..=hi).collect() }
}

fn cols_text(cols: &[u32]) -> String {
    // 连着的并成 A:C
    let mut parts: Vec<String> = vec![];
    let mut i = 0;
    while i < cols.len() {
        let mut j = i;
        while j + 1 < cols.len() && cols[j + 1] == cols[j] + 1 {
            j += 1;
        }
        parts.push(if j > i + 1 {
            format!("{}:{}", col_name(cols[i]), col_name(cols[j]))
        } else if j == i + 1 {
            format!("{}、{}", col_name(cols[i]), col_name(cols[j]))
        } else {
            col_name(cols[i])
        });
        i = j + 1;
    }
    parts.join("、")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_and_columns_specs() {
        assert_eq!(parse_rows(None).unwrap(), (1, None));
        assert_eq!(parse_rows(Some("3-200")).unwrap(), (3, Some(200)));
        assert_eq!(parse_rows(Some(" 5 ")).unwrap(), (5, Some(5)));
        assert_eq!(parse_rows(Some("300-")).unwrap(), (300, None));
        assert_eq!(parse_rows(Some("3–9")).unwrap(), (3, Some(9)));
        for bad in ["0", "9-3", "a-b", "1048577", "3-x"] {
            assert_eq!(
                parse_rows(Some(bad)).unwrap_err().kind(),
                "bad_address",
                "{bad}"
            );
        }
        let header = vec![
            (1, "项目".to_string()),
            (2, "金额".into()),
            (4, "Note A".into()),
        ];
        assert_eq!(parse_columns(Some("A-C"), &header).unwrap(), [1, 2, 3]);
        assert_eq!(
            parse_columns(Some("金额，d、a"), &header).unwrap(),
            [1, 2, 4]
        );
        assert_eq!(parse_columns(Some("note a"), &header).unwrap(), [4]);
        let e = parse_columns(Some("单价"), &header).unwrap_err();
        assert_eq!(e.kind(), "no_column");
        assert!(e.to_string().contains("A 项目、B 金额、D Note A"), "{e}");
    }

    #[test]
    fn numbers_dates_and_percents_compare_as_shown() {
        let pct = Num::Pct(0.125);
        assert_eq!(
            compare(pct, text_num("12.5%").unwrap()),
            Some(Ordering::Equal)
        );
        assert_eq!(
            compare(pct, text_num("10").unwrap()),
            Some(Ordering::Greater)
        );
        let day = Num::Date {
            serial: 46296.5,
            time: true,
        };
        assert_eq!(
            compare(day, text_num("2026-10-01").unwrap()),
            Some(Ordering::Equal)
        );
        assert_eq!(
            compare(day, text_num("2026-10-01 06:00").unwrap()),
            Some(Ordering::Greater)
        );
        assert_eq!(
            compare(Num::Plain(0.1 + 0.2), text_num("0.3").unwrap()),
            Some(Ordering::Equal)
        );
        assert_eq!(compare(day, pct), None);
        assert_eq!(text_num("abc"), None);
        assert_eq!(text_num("inf"), None);
    }
}
