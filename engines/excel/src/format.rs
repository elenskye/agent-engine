//! 设格式（`excel_format`）：数字格式、字体、底色、对齐、换行、边框、列宽、行高、冻结窗格，合并格、条件格式、
//! 数据验证、筛选。只改 .xlsx、.xlsm；值和公式一格不动。写入在 `format::write`，写出后由 `verify::format` 另读一遍核对（不调用写入器的函数）。
//! 做法见 `docs/design.md` §7.1、`docs/decisions/0010-format.md`。

pub(crate) mod write;

use crate::addr::{Area, MAX_COL, MAX_ROW, col_number, parse_cell};
use crate::edit::EditResult;
use crate::{Error, Open, Result, verify};
use serde::{Deserialize, Serialize};

/// 有界范围（B2:D20）里一批最多建、改这么多格；整行最多这么多行。
pub const MAX_CELLS: u64 = 100_000;

/// 一处格子格式。没给的项照格子原来的样子。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CellFormat {
    pub sheet: String,
    /// `B3`、`B2:D20`、整列 `B` / `B:D`、整行 `3` / `3:5`。
    pub range: String,
    /// Excel 的格式码；`General` 恢复常规。
    pub number_format: Option<String>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub font_size: Option<f64>,
    /// `#RRGGBB`；空字符串恢复自动颜色。
    pub font_color: Option<String>,
    /// `#RRGGBB`；空字符串去掉底色。
    pub fill: Option<String>,
    /// `left`、`center`、`right`。
    pub align: Option<String>,
    /// `top`、`center`、`bottom`。
    pub valign: Option<String>,
    pub wrap: Option<bool>,
    /// `all`、`outline`、`bottom`、`none`。
    pub border: Option<String>,
}

/// 列宽（Excel 的字符宽度）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColumnWidth {
    #[serde(default)]
    pub sheet: String,
    /// `B` 或 `B:D`。
    pub cols: String,
    pub width: f64,
}

/// 行高（磅）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RowHeight {
    #[serde(default)]
    pub sheet: String,
    /// `1` 或 `1:3`。
    pub rows: String,
    pub height: f64,
}

/// 冻结在这一格的左上；空字符串（或 `A1`）取消冻结。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Freeze {
    #[serde(default)]
    pub sheet: String,
    pub cell: String,
}

/// 合并或拆开的一块。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MergeRange {
    pub sheet: String,
    pub range: String,
}

/// 一条条件格式：新加写 `range` 和 `kind`；改、删写 `rule`（excel_outline 列的编号）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Conditional {
    pub sheet: String,
    /// `B2:B20`、`B:B`，几块用逗号。
    pub range: Option<String>,
    pub rule: Option<u32>,
    pub delete: bool,
    /// `cell`、`text`、`formula`、`duplicate`、`unique`、`top`、`bottom`、`color_scale`、`data_bar`。
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub operator: Option<String>,
    pub value: Option<String>,
    pub value2: Option<String>,
    pub text: Option<String>,
    pub formula: Option<String>,
    pub count: Option<u32>,
    pub percent: Option<bool>,
    pub colors: Option<Vec<String>>,
    pub color: Option<String>,
    pub fill: Option<String>,
    pub font_color: Option<String>,
    pub bold: Option<bool>,
    pub stop: Option<bool>,
}

/// 一处数据验证：按范围设（新的盖掉旧的），或 `delete` 去掉这块上的。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Validation {
    pub sheet: String,
    pub range: String,
    /// `list`、`whole`、`decimal`、`date`、`text_length`、`custom`。
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub list: Option<Vec<String>>,
    pub source: Option<String>,
    pub operator: Option<String>,
    pub value: Option<String>,
    pub value2: Option<String>,
    pub formula: Option<String>,
    pub allow_blank: Option<bool>,
    pub prompt: Option<String>,
    pub error: Option<String>,
    pub strict: Option<bool>,
    pub delete: bool,
}

/// 筛选的一个条件（写法同 `excel_read` 的 `where`，`column` 必填；`=` 可写几个值）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FilterWhere {
    pub column: String,
    pub op: crate::Op,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub values: Vec<String>,
}

/// 一张表的筛选：`range` 空字符串去掉；不写 `where`（或空数组）只放下拉箭头。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Filter {
    pub sheet: String,
    pub range: String,
    #[serde(rename = "where")]
    pub conditions: Option<Vec<FilterWhere>>,
}

/// 一批格式改动。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FormatRequest {
    pub cells: Vec<CellFormat>,
    pub columns: Vec<ColumnWidth>,
    pub rows: Vec<RowHeight>,
    pub freeze: Vec<Freeze>,
    pub merge: Vec<MergeRange>,
    pub unmerge: Vec<MergeRange>,
    pub conditional: Vec<Conditional>,
    pub validation: Vec<Validation>,
    pub filter: Vec<Filter>,
    pub check_only: bool,
}

impl FormatRequest {
    /// 一处改动都没有。
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
            && self.columns.is_empty()
            && self.rows.is_empty()
            && self.freeze.is_empty()
            && self.merge.is_empty()
            && self.unmerge.is_empty()
            && self.conditional.is_empty()
            && self.validation.is_empty()
            && self.filter.is_empty()
    }

    /// 点到的表名（照请求的写法，没去重）：核对按它找改过的表。
    pub(crate) fn sheets(&self) -> Vec<&str> {
        let mut out: Vec<&str> = vec![];
        out.extend(self.cells.iter().map(|x| x.sheet.as_str()));
        out.extend(self.columns.iter().map(|x| x.sheet.as_str()));
        out.extend(self.rows.iter().map(|x| x.sheet.as_str()));
        out.extend(self.freeze.iter().map(|x| x.sheet.as_str()));
        out.extend(self.merge.iter().map(|x| x.sheet.as_str()));
        out.extend(self.unmerge.iter().map(|x| x.sheet.as_str()));
        out.extend(self.conditional.iter().map(|x| x.sheet.as_str()));
        out.extend(self.validation.iter().map(|x| x.sheet.as_str()));
        out.extend(self.filter.iter().map(|x| x.sheet.as_str()));
        out
    }
}

/// 预览或执行一批格式改动：只读输入；预览和真写走同样的生成和核对，预览只是不交字节。
pub fn format(bytes: &[u8], open: &Open<'_>, request: &FormatRequest) -> Result<EditResult> {
    if let Some(cancel) = open.cancel {
        cancel.check()?;
    }
    if request.is_empty() {
        return Err(Error::InvalidEdit("没有指定格式改动"));
    }
    crate::edit::guarded(
        bytes,
        open,
        request.check_only,
        || Err(Error::CsvNoFormat),
        || write::format(bytes, request, open),
        |before, output| verify::format::compare(before, output, request, open),
    )
}

/// 一格看起来的样子（核对那一侧的读法；测试和验收读回用）。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CellLook {
    /// 数字格式码（内置的写成码，如 `0%`、`General`）。
    pub number_format: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub font_size: Option<f64>,
    /// `#RRGGBB`（只认 rgb 写法；主题色、索引色是 `None`）。
    pub font_color: Option<String>,
    /// 实心底色 `#RRGGBB`。
    pub fill: Option<String>,
    pub align: Option<String>,
    pub valign: Option<String>,
    pub wrap: bool,
    /// 左、右、上、下边线的线型（`thin` 这样），没有线是 `None`。
    pub border: [Option<String>; 4],
}

/// 一张表的列宽、行高、冻结（核对那一侧的读法）。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Layout {
    /// (起列, 止列, 宽)。
    pub widths: Vec<(u32, u32, f64)>,
    /// (行号, 高)，只列写了行高的行。
    pub heights: Vec<(u32, f64)>,
    /// 冻结时冻结线右下的第一格（第一个窗口的）。
    pub frozen: Option<String>,
}

/// 读一格的样子（有格子用格子的样式，没有就看行、列的样式）。
pub fn look(bytes: &[u8], open: &Open<'_>, sheet: &str, cell: &str) -> Result<CellLook> {
    let (col, row) = parse_cell(cell).ok_or_else(|| Error::BadAddress { text: cell.into() })?;
    verify::format::look(bytes, open, sheet, col, row)
}

/// 读一张表的列宽、行高、冻结。
pub fn layout(bytes: &[u8], open: &Open<'_>, sheet: &str) -> Result<Layout> {
    verify::format::layout(bytes, open, sheet)
}

// ---------- 请求的读法（写入和核对共用：只是参数怎么理解，不是写法） ----------

/// 一处格式改动点到的位置。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Target {
    /// 有界范围。
    Area(Area),
    /// 整列（起、止）。
    Cols(u32, u32),
    /// 整行（起、止）。
    Rows(u32, u32),
}

impl Target {
    /// `B3`、`B2:D20`、`B`、`B:D`、`3`、`3:5`；可带 `$`，前后顺序不限。
    pub(crate) fn parse(s: &str) -> Option<Target> {
        let s: String = s
            .trim()
            .to_uppercase()
            .chars()
            .filter(|c| *c != '$')
            .collect();
        let (a, b) = match s.split_once(':') {
            Some((a, b)) => (a.trim().to_string(), b.trim().to_string()),
            None => (s.clone(), s.clone()),
        };
        if a.is_empty() || b.is_empty() {
            return None;
        }
        let sorted = |x: u32, y: u32| (x.min(y), x.max(y));
        if a.chars().all(|c| c.is_ascii_digit()) && b.chars().all(|c| c.is_ascii_digit()) {
            let (x, y) = (a.parse().ok()?, b.parse().ok()?);
            if x == 0 || y == 0 || x > MAX_ROW || y > MAX_ROW {
                return None;
            }
            let (x, y) = sorted(x, y);
            return Some(Target::Rows(x, y));
        }
        if a.chars().all(|c| c.is_ascii_alphabetic()) && b.chars().all(|c| c.is_ascii_alphabetic())
        {
            let (x, y) = (col_number(&a)?, col_number(&b)?);
            if x > MAX_COL || y > MAX_COL {
                return None;
            }
            let (x, y) = sorted(x, y);
            return Some(Target::Cols(x, y));
        }
        let (c1, r1) = parse_cell(&a)?;
        let (c2, r2) = parse_cell(&b)?;
        let (first_col, last_col) = sorted(c1, c2);
        let (first_row, last_row) = sorted(r1, r2);
        Some(Target::Area(Area {
            first_col,
            first_row,
            last_col,
            last_row,
        }))
    }

    /// 给人看的写法：`B2:D20`、`B:D 列`、`第 3–5 行`。
    pub(crate) fn label(&self) -> String {
        match *self {
            Target::Area(a) => a.to_string(),
            Target::Cols(x, y) => format!("{} 列", span(x, y, crate::addr::col_name)),
            Target::Rows(x, y) if x == y => format!("第 {x} 行"),
            Target::Rows(x, y) => format!("第 {x}–{y} 行"),
        }
    }
}

impl Target {
    /// 写满的一块：整列是第 1 到最后一行，整行是 A 到最后一列。
    pub(crate) fn area(&self) -> Area {
        match *self {
            Target::Area(a) => a,
            Target::Cols(x, y) => Area {
                first_col: x,
                first_row: 1,
                last_col: y,
                last_row: MAX_ROW,
            },
            Target::Rows(x, y) => Area {
                first_col: 1,
                first_row: x,
                last_col: MAX_COL,
                last_row: y,
            },
        }
    }
}

/// 条件格式、数据验证的范围：`B2:B9`、`B:B`、`3:5`，几块用逗号（或空格）。认不出交 `None`。
pub(crate) fn areas_of(s: &str) -> Option<Vec<Area>> {
    let pieces: Vec<&str> = s
        .split([',', '，', ' '])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    if pieces.is_empty() {
        return None;
    }
    pieces
        .into_iter()
        .map(|p| Target::parse(p).map(|t| t.area()))
        .collect()
}

/// 几块写成文件里 `sqref` 的样子（空格分开）。
pub(crate) fn sqref_of(areas: &[Area]) -> String {
    areas
        .iter()
        .map(Area::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

/// 比较符：工具里的写法 → 文件里的（条件格式 `cellIs`、数据验证共用）。
pub(crate) fn op_name(op: &str) -> Option<&'static str> {
    Some(match op.trim() {
        ">" => "greaterThan",
        ">=" => "greaterThanOrEqual",
        "<" => "lessThan",
        "<=" => "lessThanOrEqual",
        "=" => "equal",
        "!=" => "notEqual",
        "between" => "between",
        "not_between" => "notBetween",
        _ => return None,
    })
}

/// 筛选的范围：`A1:F200`，或只写到列的 `A1:F`（到 `last(首列, 末列)` 那一行，至少是表头行）。
pub(crate) fn filter_area(range: &str, last: impl Fn(u32, u32) -> u32) -> Option<Area> {
    let s: String = range
        .trim()
        .to_uppercase()
        .chars()
        .filter(|c| *c != '$')
        .collect();
    if let Some((a, b)) = s.split_once(':')
        && b.chars().all(|c| c.is_ascii_alphabetic())
        && !b.is_empty()
    {
        let (c1, r1) = parse_cell(a)?;
        let c2 = col_number(b)?;
        if c2 > MAX_COL {
            return None;
        }
        let (first_col, last_col) = (c1.min(c2), c1.max(c2));
        return Some(Area {
            first_col,
            first_row: r1,
            last_col,
            last_row: last(first_col, last_col).max(r1),
        });
    }
    match Target::parse(&s)? {
        Target::Area(a) => Some(a),
        _ => None,
    }
}

/// 筛选的一个条件解好列：外层的都要满足，`=` 写了几个值时满足一个就行（`alts`）。
pub(crate) struct FilterTest {
    pub(crate) col: u32,
    pub(crate) alts: Vec<crate::read::Test>,
}

impl FilterTest {
    pub(crate) fn row_ok(&self, row: &crate::Row) -> bool {
        self.alts.iter().any(|t| t.row_ok(row))
    }
}

/// 筛选条件 → 每条的检查。`header` 是范围第一行的列名（只留范围里的列）。列名先认表头里的字，再认列字母；
/// 都要落在范围里。写法和 `excel_read` 的 `where` 一样，按格子存的值比（公式格按上次存的结果）。
pub(crate) fn filter_tests(
    conds: &[FilterWhere],
    header: &[(u32, String)],
    area: Area,
) -> std::result::Result<Vec<FilterTest>, String> {
    use crate::Op;
    let names = || {
        header
            .iter()
            .map(|(c, h)| format!("{} {h}", crate::addr::col_name(*c)))
            .collect::<Vec<_>>()
            .join("、")
    };
    let mut out = vec![];
    for c in conds {
        let item = c.column.trim();
        if item.is_empty() {
            return Err("筛选条件要写 column（列名或列字母）".into());
        }
        let col = crate::read::one_column(item, header).map_err(|_| {
            format!(
                "筛选范围第一行没有叫「{item}」的列（有：{}）",
                if header.is_empty() {
                    "没有列名".to_string()
                } else {
                    names()
                }
            )
        })?;
        if col < area.first_col || col > area.last_col {
            return Err(format!("「{item}」不在筛选范围 {area} 里",));
        }
        let values: Vec<String> = if c.values.is_empty() {
            vec![c.value.clone()]
        } else {
            if c.op != Op::Eq {
                return Err(format!(
                    "values 只能和 = 一起写（「{item}」写的是 {}）",
                    c.op.symbol()
                ));
            }
            if !c.value.trim().is_empty() {
                return Err(format!("「{item}」value 和 values 只写一样"));
            }
            c.values.clone()
        };
        let mut alts = vec![];
        for v in values {
            if !matches!(c.op, Op::Empty | Op::NotEmpty) && v.trim().is_empty() {
                return Err(format!(
                    "「{item}」{} 要写 value（和什么比）",
                    c.op.symbol()
                ));
            }
            let cond = crate::Cond {
                column: None,
                op: c.op,
                value: v,
            };
            alts.push(crate::read::Test::at(Some(col), &cond, header).map_err(|e| e.to_string())?);
        }
        out.push(FilterTest { col, alts });
    }
    Ok(out)
}

/// 行列范围也收 `excel_read` 的写法：两头都是纯数字或都是纯字母时 `3-5`、`B–D` 当 `3:5`、`B:D`。
fn colon(s: &str) -> std::borrow::Cow<'_, str> {
    if s.contains(':') {
        return s.into();
    }
    let Some((a, b)) = s.split_once(['-', '–']) else {
        return s.into();
    };
    let (a, b) = (a.trim(), b.trim());
    let digits = |x: &str| !x.is_empty() && x.chars().all(|c| c.is_ascii_digit());
    let letters = |x: &str| !x.is_empty() && x.chars().all(|c| c.is_ascii_alphabetic());
    if (digits(a) && digits(b)) || (letters(a) && letters(b)) {
        format!("{a}:{b}").into()
    } else {
        s.into()
    }
}

/// 列的范围 `B:D` / `B`（也收 `B-D`；不收行号）。
pub(crate) fn parse_cols(s: &str) -> Option<(u32, u32)> {
    match Target::parse(&colon(s))? {
        Target::Cols(a, b) => Some((a, b)),
        _ => None,
    }
}

/// 行的范围 `1:3` / `1`（也收 `1-3`；不收列字母）。
pub(crate) fn parse_rows(s: &str) -> Option<(u32, u32)> {
    match Target::parse(&colon(s))? {
        Target::Rows(a, b) => Some((a, b)),
        _ => None,
    }
}

pub(crate) fn span(a: u32, b: u32, name: fn(u32) -> String) -> String {
    if a == b {
        name(a)
    } else {
        format!("{}:{}", name(a), name(b))
    }
}

/// `#RRGGBB`（`#` 可省、大小写都行）→ Excel 的 `FFRRGGBB`；空字符串交 `Some("")`。认不出交 `None`。
pub(crate) fn argb(s: &str) -> Option<String> {
    let s = s.trim();
    if s.is_empty() {
        return Some(String::new());
    }
    let hex = s.strip_prefix('#').unwrap_or(s);
    (hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| format!("FF{}", hex.to_ascii_uppercase()))
}

/// 格式码：`General`（不分大小写）统一写法，别的去掉首尾空白。
pub(crate) fn code_of(s: &str) -> String {
    let s = s.trim();
    if s.eq_ignore_ascii_case("general") {
        "General".into()
    } else {
        s.to_string()
    }
}

/// 格式码能不能写进文件：不空、不超过 255 字、没有控制字符、引号和方括号成对、最多四段。
pub(crate) fn code_problem(code: &str) -> Option<&'static str> {
    if code.is_empty() {
        return Some("格式码是空的");
    }
    if code.chars().count() > 255 {
        return Some("格式码超过 255 个字");
    }
    if code.chars().any(char::is_control) {
        return Some("格式码里有控制字符");
    }
    let (mut quoted, mut bracket, mut sections) = (false, false, 1);
    let mut chars = code.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' if !bracket => quoted = !quoted,
            '\\' if !quoted => {
                chars.next();
            }
            '[' if !quoted => {
                if bracket {
                    return Some("格式码的方括号没配对");
                }
                bracket = true
            }
            ']' if !quoted => {
                if !bracket {
                    return Some("格式码的方括号没配对");
                }
                bracket = false
            }
            ';' if !quoted && !bracket => sections += 1,
            _ => {}
        }
    }
    if quoted {
        return Some("格式码的引号没配对");
    }
    if bracket {
        return Some("格式码的方括号没配对");
    }
    if sections > 4 {
        return Some("格式码最多四段（正数;负数;零;文字）");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_parse_every_written_form() {
        let area = |a, b, c, d| {
            Target::Area(Area {
                first_col: a,
                first_row: b,
                last_col: c,
                last_row: d,
            })
        };
        assert_eq!(Target::parse("B3"), Some(area(2, 3, 2, 3)));
        assert_eq!(Target::parse("D20:B2"), Some(area(2, 2, 4, 20)));
        assert_eq!(Target::parse("$B$2:$D$20"), Some(area(2, 2, 4, 20)));
        assert_eq!(Target::parse("b"), Some(Target::Cols(2, 2)));
        assert_eq!(Target::parse("D:B"), Some(Target::Cols(2, 4)));
        assert_eq!(Target::parse("3"), Some(Target::Rows(3, 3)));
        assert_eq!(Target::parse("5:3"), Some(Target::Rows(3, 5)));
        for bad in ["", "0", "B0", "B2:B", "B:3", "1048577", "XFE", "A1:", "甲"] {
            assert_eq!(Target::parse(bad), None, "{bad}");
        }
        assert_eq!(Target::Rows(3, 5).label(), "第 3–5 行");
        assert_eq!(Target::Cols(2, 4).label(), "B:D 列");
    }

    #[test]
    fn row_and_column_spans_take_dashes_too() {
        assert_eq!(parse_rows("3-5"), Some((3, 5)));
        assert_eq!(parse_rows(" 5 – 3 "), Some((3, 5)));
        assert_eq!(parse_rows("1:3"), Some((1, 3)));
        assert_eq!(parse_cols("B-D"), Some((2, 4)));
        assert_eq!(parse_cols("d–b"), Some((2, 4)));
        assert_eq!(parse_cols("B:D"), Some((2, 4)));
        for bad in ["B-3", "3-", "-3", "B2-D4", "3-5-7"] {
            assert_eq!(parse_rows(bad), None, "{bad}");
            assert_eq!(parse_cols(bad), None, "{bad}");
        }
        assert_eq!(parse_cols("3-5"), None);
        assert_eq!(parse_rows("B-D"), None);
    }

    #[test]
    fn colors_and_codes() {
        assert_eq!(argb("#ff0000").as_deref(), Some("FFFF0000"));
        assert_eq!(argb("00FF00").as_deref(), Some("FF00FF00"));
        assert_eq!(argb("").as_deref(), Some(""));
        assert_eq!(argb("red"), None);
        assert_eq!(code_of(" general "), "General");
        assert_eq!(code_problem("0.0%"), None);
        assert_eq!(code_problem(r#"yyyy"年"m"月""#), None);
        assert_eq!(code_problem("[Red]#,##0;[Blue]-#,##0;0;@"), None);
        assert!(code_problem("\"abc").is_some());
        assert!(code_problem("[Red#").is_some());
        assert!(code_problem("0;0;0;0;0").is_some());
    }
}
