//! 设格式（`excel_format`）：数字格式、字体、底色、对齐、换行、边框、列宽、行高、冻结窗格。只改 .xlsx、.xlsm；
//! 值和公式一格不动。写入在 `format::write`，写出后由 `verify::format` 另读一遍核对（不调用写入器的函数）。
//! 做法见 `docs/design.md` §7.1、`docs/decisions/0010-format.md`。

pub(crate) mod write;

use crate::addr::{Area, MAX_COL, MAX_ROW, col_number, parse_cell};
use crate::edit::EditResult;
use crate::{Error, Format, Open, Result, sniff, verify};
use serde::Deserialize;

/// 有界范围（B2:D20）里一批最多建、改这么多格；整行最多这么多行。
pub const MAX_CELLS: u64 = 100_000;

/// 一处格子格式。没给的项照格子原来的样子。
#[derive(Debug, Clone, Default, Deserialize)]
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
#[derive(Debug, Clone, Deserialize)]
pub struct ColumnWidth {
    #[serde(default)]
    pub sheet: String,
    /// `B` 或 `B:D`。
    pub cols: String,
    pub width: f64,
}

/// 行高（磅）。
#[derive(Debug, Clone, Deserialize)]
pub struct RowHeight {
    #[serde(default)]
    pub sheet: String,
    /// `1` 或 `1:3`。
    pub rows: String,
    pub height: f64,
}

/// 冻结在这一格的左上；空字符串（或 `A1`）取消冻结。
#[derive(Debug, Clone, Deserialize)]
pub struct Freeze {
    #[serde(default)]
    pub sheet: String,
    pub cell: String,
}

/// 一批格式改动。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FormatRequest {
    pub cells: Vec<CellFormat>,
    pub columns: Vec<ColumnWidth>,
    pub rows: Vec<RowHeight>,
    pub freeze: Vec<Freeze>,
    pub check_only: bool,
}

/// 预览或执行一批格式改动：只读输入；预览和真写走同样的生成和核对，预览只是不交字节。
pub fn format(bytes: &[u8], open: &Open<'_>, request: &FormatRequest) -> Result<EditResult> {
    if let Some(cancel) = open.cancel {
        cancel.check()?;
    }
    if request.cells.is_empty()
        && request.columns.is_empty()
        && request.rows.is_empty()
        && request.freeze.is_empty()
    {
        return Err(Error::InvalidEdit("没有指定格式改动"));
    }
    if bytes.len() as u64 > open.limits.max_file {
        return Err(Error::TooLarge {
            limit_mb: open.limits.max_file / (1024 * 1024),
        });
    }
    match sniff(bytes, open.name)? {
        Format::Csv => Err(Error::CsvNoFormat),
        Format::Xlsx | Format::Xlsm => {
            let mut result = write::format(bytes, request, open)?;
            if let Some(output) = result.bytes.as_deref() {
                if output.len() as u64 > open.limits.max_file {
                    return Err(Error::TooLarge {
                        limit_mb: open.limits.max_file / (1024 * 1024),
                    });
                }
                verify::format::compare(bytes, output, request, open)?;
            }
            if request.check_only {
                result.bytes = None;
            }
            Ok(result)
        }
        _ => Err(Error::ReadOnlyFormat),
    }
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

/// 列的范围 `B:D` / `B`（不收行号）。
pub(crate) fn parse_cols(s: &str) -> Option<(u32, u32)> {
    match Target::parse(s)? {
        Target::Cols(a, b) => Some((a, b)),
        _ => None,
    }
}

/// 行的范围 `1:3` / `1`（不收列字母）。
pub(crate) fn parse_rows(s: &str) -> Option<(u32, u32)> {
    match Target::parse(s)? {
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
