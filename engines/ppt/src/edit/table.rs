//! 表格：行列、合并、列宽行高，写成 `a:tbl`。
use super::{
    Seed,
    text::{Align, Line, Look, Paint, paragraphs, parse},
};
use crate::{
    check::measure::{Style, lines},
    model::ThemeFonts,
};
use serde::Deserialize;
use std::fmt::Write;

/// PowerPoint 内置的「中度样式 2 - 强调 1」：颜色跟主题走。
pub(crate) const STYLE: &str = "{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}";
const POINT: f64 = 12_700.0;
/// 格子左右、上下的内边距合起来（磅）。
const SIDES: f64 = 14.4;
const ENDS: f64 = 7.2;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TableSpec {
    pub rows: Vec<Vec<String>>,
    pub header: Option<bool>,
    pub widths: Option<Vec<f64>>,
    pub merge: Vec<String>,
}

#[derive(Debug)]
pub(crate) struct Cell {
    pub text: Vec<Line>,
    /// 横跨几列、竖跨几行。
    pub span: (usize, usize),
    /// 被左边、被上面的格子盖住。
    pub covered: (bool, bool),
}
#[derive(Debug)]
pub(crate) struct Grid {
    pub columns: Vec<i64>,
    pub heights: Vec<i64>,
    pub cells: Vec<Vec<Cell>>,
    header: bool,
    /// 表头的字写明的颜色；`None` 跟着表格样式。
    pub header_color: Option<Paint>,
    /// 整列都是数字，靠右。
    numeric: Vec<bool>,
}

/// `B3`：列字母、行号从 1 起。
fn address(row: usize, col: usize) -> String {
    let letter = |n: usize| char::from(b'A' + n as u8);
    if col < 26 {
        format!("{}{}", letter(col), row + 1)
    } else {
        format!("{}{}{}", letter(col / 26 - 1), letter(col % 26), row + 1)
    }
}

fn parse_address(s: &str) -> Option<(usize, usize)> {
    let s = s.trim().to_ascii_uppercase();
    let digits = s.find(|c: char| c.is_ascii_digit())?;
    let (letters, number) = s.split_at(digits);
    if !(1..=2).contains(&letters.len()) || !letters.bytes().all(|b| b.is_ascii_uppercase()) {
        return None;
    }
    let col = letters
        .bytes()
        .fold(0, |n, b| n * 26 + usize::from(b - b'A') + 1);
    let row = number.parse::<usize>().ok()?;
    Some((row.checked_sub(1)?, col - 1))
}

/// 千分号、百分号、负号、± 都算数字。
fn is_number(s: &str) -> bool {
    !s.trim().is_empty()
        && s.trim().trim_start_matches('±').split('±').all(|part| {
            let part = part.trim().trim_end_matches(['%', '‰']).trim_end();
            let part = part.strip_prefix(['+', '-', '−']).unwrap_or(part);
            part.starts_with(|c: char| c.is_ascii_digit() || c == '.')
                && part.replace(',', "").parse::<f64>().is_ok()
        })
}

/// 把宽分给各列，加起来正好是 `total`。
pub(super) fn split(total: i64, shares: &[f64]) -> Vec<i64> {
    let sum: f64 = shares.iter().sum();
    let equal = sum == 0.0;
    let sum = if equal { shares.len() as f64 } else { sum };
    let mut done = 0.0;
    let mut edge = 0;
    shares
        .iter()
        .map(|share| {
            done += if equal { 1.0 } else { *share };
            let next = (total as f64 * done / sum).round() as i64;
            let width = next - edge;
            edge = next;
            width
        })
        .collect()
}

impl Grid {
    /// `size` 是字号（磅）；`area` 是位置的宽高。
    pub fn plan(
        spec: &TableSpec,
        area: (i64, i64),
        size: f64,
        fonts: &ThemeFonts,
    ) -> Result<Self, Vec<String>> {
        let mut wrong = Vec::new();
        let rows = spec.rows.len();
        let cols = spec.rows.iter().map(Vec::len).max().unwrap_or(0);
        if cols == 0 {
            return Err(vec!["表格要有 rows，至少一行一格".into()]);
        }
        if rows > 100 || cols > 30 {
            return Err(vec![format!(
                "表格有 {rows} 行 {cols} 列，最多 100 行、30 列，请拆成几张"
            )]);
        }
        let header = spec.header.unwrap_or(true);
        let mut cells: Vec<Vec<Cell>> = spec
            .rows
            .iter()
            .map(|row| {
                (0..cols)
                    .map(|c| Cell {
                        text: parse(row.get(c).map_or("", String::as_str), false),
                        span: (1, 1),
                        covered: (false, false),
                    })
                    .collect()
            })
            .collect();
        for range in &spec.merge {
            let ends = range
                .split_once(':')
                .and_then(|(a, b)| Some((parse_address(a)?, parse_address(b)?)));
            let Some(((r1, c1), (r2, c2))) = ends else {
                wrong.push(format!("合并「{range}」写法不对，要写成 A1:B1"));
                continue;
            };
            let (top, bottom, left, right) = (r1.min(r2), r1.max(r2), c1.min(c2), c1.max(c2));
            if bottom >= rows || right >= cols {
                wrong.push(format!("合并「{range}」出了表格（{rows} 行 {cols} 列）"));
                continue;
            }
            if (top, left) == (bottom, right) {
                wrong.push(format!("合并「{range}」只有一格"));
                continue;
            }
            let inside = || (top..=bottom).flat_map(move |r| (left..=right).map(move |c| (r, c)));
            if inside()
                .any(|(r, c)| cells[r][c].span != (1, 1) || cells[r][c].covered != (false, false))
            {
                wrong.push(format!("合并「{range}」和别的合并重叠"));
                continue;
            }
            for (r, c) in inside().skip(1) {
                if cells[r][c]
                    .text
                    .iter()
                    .any(|l| !l.plain().trim().is_empty())
                {
                    wrong.push(format!(
                        "合并「{range}」会盖住 {} 里的字：字都写在左上那格 {}",
                        address(r, c),
                        address(top, left)
                    ));
                }
                cells[r][c].covered = (c > left, r > top);
            }
            cells[top][left].span = (right - left + 1, bottom - top + 1);
        }

        // 表头有竖着合并的格子，合并到哪一行都算表头。
        let heads = cells[0].iter().map(|c| c.span.1).max().unwrap_or(1);
        let body = || cells.iter().skip(if header { heads } else { 0 });
        let numeric = (0..cols)
            .map(|c| {
                let mut texts = body()
                    .map(|row| {
                        row[c]
                            .text
                            .iter()
                            .map(Line::plain)
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .filter(|s| !s.trim().is_empty())
                    .peekable();
                texts.peek().is_some() && texts.all(|s| is_number(&s))
            })
            .collect();
        let ea = fonts
            .scripts
            .iter()
            .find(|(script, _)| script == "Hans")
            .map_or(&fonts.ea, |(_, font)| font);
        let style = |row: usize, line: &Line| Style {
            latin: &fonts.latin,
            ea,
            size,
            bold: header && row == 0 || line.runs.iter().any(|(_, bold)| *bold),
            italic: false,
        };
        let shares: Vec<f64> = match &spec.widths {
            Some(w) if w.len() != cols => {
                wrong.push(format!("widths 有 {} 个，表格有 {cols} 列", w.len()));
                vec![1.0; cols]
            }
            Some(w) if w.iter().any(|v| !v.is_finite() || *v <= 0.0) => {
                wrong.push("widths 里的数都要大于 0".into());
                vec![1.0; cols]
            }
            Some(w) => w.clone(),
            None => {
                let average = area.0 as f64 / POINT / cols as f64;
                (0..cols)
                    .map(|c| {
                        cells
                            .iter()
                            .enumerate()
                            .filter(|(_, row)| row[c].span.0 == 1)
                            .flat_map(|(r, row)| row[c].text.iter().map(move |line| (r, line)))
                            .map(|(r, line)| {
                                crate::check::measure::width(&line.plain(), &style(r, line))
                            })
                            .fold(0.0, f64::max)
                            + SIDES
                    })
                    // 再长的列也给别的列留地方，再短的列也不挤成一条。
                    .map(|w| w.clamp(average * 0.4, average * 2.5))
                    .collect()
            }
        };
        let columns = split(area.0, &shares);
        if columns.iter().any(|w| *w <= 0) {
            wrong.push("widths 里有一列太窄，放不下".into());
        }
        if !wrong.is_empty() {
            return Err(wrong);
        }

        let need = |r: usize, c: usize| {
            let cell = &cells[r][c];
            let width: i64 = columns[c..c + cell.span.0].iter().sum();
            let count: usize = cell
                .text
                .iter()
                .map(|line| lines(&line.plain(), &style(r, line), width as f64 / POINT - SIDES))
                .sum();
            ((count as f64 * size * 1.2 + ENDS) * POINT).ceil() as i64
        };
        let mut heights: Vec<i64> = (0..rows)
            .map(|r| {
                (0..cols)
                    // 被盖住的格子是空的，但行总要有一行字高。
                    .filter(|&c| cells[r][c].span.1 == 1)
                    .map(|c| need(r, c))
                    .max()
                    .unwrap_or_else(|| ((size * 1.2 + ENDS) * POINT).ceil() as i64)
            })
            .collect();
        for (r, row) in cells.iter().enumerate() {
            for (c, cell) in row.iter().enumerate().filter(|(_, cell)| cell.span.1 > 1) {
                let last = r + cell.span.1 - 1;
                let have: i64 = heights[r..=last].iter().sum();
                heights[last] += (need(r, c) - have).max(0);
            }
        }
        // 写的行高比字要的矮，PowerPoint 一打开就撑高；有富余时放宽一点，不硬撑满。
        let total: i64 = heights.iter().sum();
        let stretch = (area.1 as f64 / total as f64).clamp(1.0, 1.3);
        for h in &mut heights {
            *h = (*h as f64 * stretch) as i64;
        }
        Ok(Self {
            columns,
            heights,
            cells,
            header,
            header_color: None,
            numeric,
        })
    }

    pub fn xml(&self, look: &Look, seed: &Seed) -> String {
        const A16: &str = "http://schemas.microsoft.com/office/drawing/2014/main";
        let mut xml = format!(
            r#"<a:tbl><a:tblPr{} bandRow="1"><a:tableStyleId>{STYLE}</a:tableStyleId></a:tblPr><a:tblGrid>"#,
            if self.header { r#" firstRow="1""# } else { "" }
        );
        for (c, width) in self.columns.iter().enumerate() {
            let _ = write!(
                xml,
                r#"<a:gridCol w="{width}"><a:extLst><a:ext uri="{{9D8B030D-6E8A-4147-A177-3AD203B41FA5}}"><a16:colId xmlns:a16="{A16}" val="{}"/></a:ext></a:extLst></a:gridCol>"#,
                seed.with(&format!("列 {c}")).number()
            );
        }
        xml.push_str("</a:tblGrid>");
        for (r, row) in self.cells.iter().enumerate() {
            let _ = write!(xml, r#"<a:tr h="{}">"#, self.heights[r]);
            for (c, cell) in row.iter().enumerate() {
                xml.push_str("<a:tc");
                // 被盖住的格子在合并块的首行、首列也带跨度，和 PowerPoint 写的一样。
                let (wide, tall) = match cell.covered {
                    (false, false) => cell.span,
                    (true, false) => (1, self.origin(r, c).1),
                    (false, true) => (self.origin(r, c).0, 1),
                    (true, true) => (1, 1),
                };
                for (key, n) in [("rowSpan", tall), ("gridSpan", wide)] {
                    if n > 1 {
                        let _ = write!(xml, r#" {key}="{n}""#);
                    }
                }
                for (key, on) in [("hMerge", cell.covered.0), ("vMerge", cell.covered.1)] {
                    if on {
                        let _ = write!(xml, r#" {key}="1""#);
                    }
                }
                let look = Look {
                    align: look.align.or(if self.header && r == 0 && cell.span.0 > 1 {
                        Some(Align::Center)
                    } else {
                        self.numeric[c].then_some(Align::Right)
                    }),
                    color: look
                        .color
                        .clone()
                        .or_else(|| self.header_color.clone().filter(|_| self.header && r == 0)),
                    ..look.clone()
                };
                let _ = write!(
                    xml,
                    r#"><a:txBody><a:bodyPr/><a:lstStyle/>{}</a:txBody><a:tcPr anchor="ctr"/></a:tc>"#,
                    paragraphs(&cell.text, &look)
                );
            }
            let _ = write!(
                xml,
                r#"<a:extLst><a:ext uri="{{0D108BD9-81ED-4DB2-BD59-A6C34878D82A}}"><a16:rowId xmlns:a16="{A16}" val="{}"/></a:ext></a:extLst></a:tr>"#,
                seed.with(&format!("行 {r}")).number()
            );
        }
        xml.push_str("</a:tbl>");
        xml
    }

    /// 盖住这一格的合并块跨几列、几行。
    pub(super) fn origin(&self, mut r: usize, mut c: usize) -> (usize, usize) {
        while self.cells[r][c].covered.1 {
            r -= 1;
        }
        while self.cells[r][c].covered.0 {
            c -= 1;
        }
        self.cells[r][c].span
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        for yes in ["1,234.5", "-3", "−3.2%", "3.2 ± 0.4", "±5", "12‰", "+.5"] {
            assert!(is_number(yes), "{yes}");
        }
        for no in ["", "约 4", "2026-12-19", "1.2.3", "inf", "NaN", "3 个", "-"] {
            assert!(!is_number(no), "{no}");
        }
    }

    #[test]
    fn widths_add_up() {
        for total in [7_999_999, 12_192_000, 31] {
            let parts = split(total, &[1.0, 1.0, 1.0, 0.7, 2.3]);
            assert_eq!(parts.iter().sum::<i64>(), total);
        }
        assert_eq!(address(2, 27), "AB3");
        assert_eq!(parse_address("ab3"), Some((2, 27)));
    }
}
