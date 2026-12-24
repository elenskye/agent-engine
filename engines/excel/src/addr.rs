//! 格子地址：列字母和数字互换，`B3`、`A1:F200` 的读法（照 Pomelo `excel.rs`）。

use std::fmt;

/// Excel 的行列上限。
pub const MAX_ROW: u32 = 1_048_576;
pub const MAX_COL: u32 = 16_384;

/// 列号 → 列字母：1 → `A`，27 → `AA`。
pub fn col_name(mut col: u32) -> String {
    let mut out = vec![];
    while col > 0 {
        out.push((b'A' + ((col - 1) % 26) as u8) as char);
        col = (col - 1) / 26;
    }
    out.iter().rev().collect()
}

/// 列字母 → 列号（只认大写，最多三位、不超过 `XFD`）。
pub(crate) fn col_number(letters: &str) -> Option<u32> {
    if letters.is_empty() || letters.len() > 3 {
        return None;
    }
    let mut n = 0u32;
    for c in letters.chars() {
        if !c.is_ascii_uppercase() {
            return None;
        }
        n = n * 26 + (c as u32 - 'A' as u32 + 1);
    }
    (n <= MAX_COL).then_some(n)
}

/// `B12`（大小写、`$` 都认）→ (列, 行) = (2, 12)。
pub fn parse_cell(s: &str) -> Option<(u32, u32)> {
    let s = s.trim().to_uppercase().replace('$', "");
    let split = s.find(|c: char| c.is_ascii_digit())?;
    let (col, row) = s.split_at(split);
    let (c, r) = (col_number(col)?, row.parse::<u32>().ok()?);
    (1..=MAX_ROW).contains(&r).then_some((c, r))
}

/// 地址：`B3`。
pub fn cell_name(col: u32, row: u32) -> String {
    format!("{}{row}", col_name(col))
}

/// 一块长方形的格子（都从 1 起，含两头）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
pub struct Area {
    pub first_col: u32,
    pub first_row: u32,
    pub last_col: u32,
    pub last_row: u32,
}

impl Area {
    /// `A1:F200` 或单独一格 `B3`。
    pub fn parse(s: &str) -> Option<Area> {
        let (a, b) = s.split_once(':').unwrap_or((s, s));
        let (c1, r1) = parse_cell(a)?;
        let (c2, r2) = parse_cell(b)?;
        Some(Area {
            first_col: c1.min(c2),
            first_row: r1.min(r2),
            last_col: c1.max(c2),
            last_row: r1.max(r2),
        })
    }

    pub fn contains(&self, col: u32, row: u32) -> bool {
        (self.first_col..=self.last_col).contains(&col)
            && (self.first_row..=self.last_row).contains(&row)
    }

    /// 有没有共同的格子。
    pub(crate) fn intersects(&self, other: &Area) -> bool {
        self.first_col <= other.last_col
            && other.first_col <= self.last_col
            && self.first_row <= other.last_row
            && other.first_row <= self.last_row
    }

    /// (首列, 首行, 末列, 末行)。
    pub(crate) fn bounds(&self) -> (u32, u32, u32, u32) {
        (self.first_col, self.first_row, self.last_col, self.last_row)
    }

    /// 左上角那格。
    pub fn top_left(&self) -> String {
        cell_name(self.first_col, self.first_row)
    }
}

impl fmt::Display for Area {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.first_col == self.last_col && self.first_row == self.last_row {
            write!(f, "{}", cell_name(self.first_col, self.first_row))
        } else {
            write!(
                f,
                "{}:{}",
                cell_name(self.first_col, self.first_row),
                cell_name(self.last_col, self.last_row)
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn areas_that_share_a_cell_intersect() {
        let meet = |a: &str, b: &str| {
            let (a, b) = (Area::parse(a).unwrap(), Area::parse(b).unwrap());
            assert_eq!(a.intersects(&b), b.intersects(&a));
            a.intersects(&b)
        };
        // 共一个角、完全包含、十字交叉；紧挨着的不算
        assert!(meet("B2:C3", "C3:D4") && meet("A1:E9", "C3") && meet("A3:E4", "C1:D9"));
        assert!(!meet("B2:C3", "D2:E3") && !meet("B2:C3", "B4:C5"));
    }

    #[test]
    fn addresses_both_ways() {
        assert_eq!(
            (col_name(1), col_name(26), col_name(27), col_name(16_384)),
            ("A".into(), "Z".into(), "AA".into(), "XFD".into())
        );
        assert_eq!(parse_cell("b12"), Some((2, 12)));
        assert_eq!(parse_cell("$XFD$1048576"), Some((16_384, 1_048_576)));
        assert_eq!(
            (
                parse_cell("XFE1"),
                parse_cell("A0"),
                parse_cell("A1048577"),
                parse_cell("12")
            ),
            (None, None, None, None)
        );
        let a = Area::parse("F200:A1").unwrap();
        assert_eq!(
            (a.to_string(), a.top_left()),
            ("A1:F200".into(), "A1".into())
        );
        assert!(a.contains(3, 100) && !a.contains(7, 1));
        assert_eq!(Area::parse("B3").unwrap().to_string(), "B3");
    }
}
