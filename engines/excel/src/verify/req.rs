//! 核对自己的一份请求读法：范围（一格、一块、整列、整行，只写到列的 `A1:F`）、`sqref` 的几块、列名或列字母、
//! 日期序号的写法。写入器用 `format::Target`、`format::filter_area`、`read::one_column`、`value::date_text`；
//! 核对不借它们（`tests/rules.rs` 守着），一处读错不会两边一起错。

use crate::addr::{Area, MAX_COL, MAX_ROW, col_number, parse_cell};

/// 去掉 `$`、大写。
fn plain(s: &str) -> String {
    s.trim()
        .to_uppercase()
        .chars()
        .filter(|c| *c != '$')
        .collect()
}

/// 请求里的范围：一块、整列（起、止）、整行（起、止）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Span {
    Area(Area),
    Cols(u32, u32),
    Rows(u32, u32),
}

impl Span {
    /// `B3`、`B2:D20`、`B`、`B:D`、`3`、`3:5`；可带 `$`，前后顺序不限。
    pub(super) fn parse(s: &str) -> Option<Span> {
        let s = plain(s);
        let (a, b) = s.split_once(':').unwrap_or((&s, &s));
        let (a, b) = (a.trim(), b.trim());
        if a.is_empty() || b.is_empty() {
            return None;
        }
        let digits = |x: &str| x.chars().all(|c| c.is_ascii_digit());
        let alpha = |x: &str| x.chars().all(|c| c.is_ascii_alphabetic());
        if digits(a) && digits(b) {
            let (x, y): (u32, u32) = (a.parse().ok()?, b.parse().ok()?);
            if x == 0 || y == 0 || x > MAX_ROW || y > MAX_ROW {
                return None;
            }
            return Some(Span::Rows(x.min(y), x.max(y)));
        }
        if alpha(a) && alpha(b) {
            let (x, y) = (col_number(a)?, col_number(b)?);
            if x > MAX_COL || y > MAX_COL {
                return None;
            }
            return Some(Span::Cols(x.min(y), x.max(y)));
        }
        bounded(&s).map(Span::Area)
    }

    /// 写满的一块：整列从第 1 行到最后一行，整行从 A 到最后一列。
    pub(super) fn area(self) -> Area {
        match self {
            Span::Area(a) => a,
            Span::Cols(x, y) => Area {
                first_col: x,
                first_row: 1,
                last_col: y,
                last_row: MAX_ROW,
            },
            Span::Rows(x, y) => Area {
                first_col: 1,
                first_row: x,
                last_col: MAX_COL,
                last_row: y,
            },
        }
    }
}

/// 写满的一块（见 [`Span::area`]）。
pub(super) fn area(s: &str) -> Option<Area> {
    Span::parse(s).map(Span::area)
}

/// 只认有界的一块（`B2:D20`、`B3`），整列整行不算。
pub(super) fn bounded(s: &str) -> Option<Area> {
    let s = plain(s);
    let (a, b) = s.split_once(':').unwrap_or((&s, &s));
    let (c1, r1) = parse_cell(a)?;
    let (c2, r2) = parse_cell(b)?;
    Some(Area {
        first_col: c1.min(c2),
        first_row: r1.min(r2),
        last_col: c1.max(c2),
        last_row: r1.max(r2),
    })
}

/// 请求里的几块：逗号、全角逗号、空格分开。
pub(super) fn areas(s: &str) -> Option<Vec<Area>> {
    let pieces: Vec<&str> = s
        .split([',', '，', ' '])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    if pieces.is_empty() {
        return None;
    }
    pieces.into_iter().map(area).collect()
}

/// 文件里 `sqref` 的几块（空格分开，整列整行也认）；有一块认不出交 `None`。
pub(super) fn sqref(s: &str) -> Option<Vec<Area>> {
    s.split_whitespace().map(area).collect()
}

/// 筛选、排序的范围：有界的一块，或只写到列的 `A1:F`（到 `last(首列, 末列)` 那一行，至少是第一行）。
pub(super) fn to_last_row(range: &str, last: impl Fn(u32, u32) -> u32) -> Option<Area> {
    let s = plain(range);
    if let Some((a, b)) = s.split_once(':')
        && !b.is_empty()
        && b.chars().all(|c| c.is_ascii_alphabetic())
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
    bounded(&s)
}

/// 一列：先认表头里一字不差的列名，再认列字母，再认归一化后一样的列名。
pub(super) fn column(item: &str, header: &[(u32, String)]) -> Option<u32> {
    let item = item.trim();
    if let Some((c, _)) = header.iter().find(|(_, h)| h == item) {
        return Some(*c);
    }
    if !item.is_empty() && item.chars().all(|c| c.is_ascii_alphabetic()) {
        return col_number(&item.to_ascii_uppercase()).filter(|c| *c <= MAX_COL);
    }
    let want = engine_core::find::normalize(item).text;
    header
        .iter()
        .find(|(_, h)| engine_core::find::normalize(h).text == want)
        .map(|(c, _)| *c)
}

/// 1900 年起算的序号 → `2026-10-01`（有时刻带 ` 12:30`）。1900-02-29 照 Excel 算一天。
pub(super) fn date_text(serial: f64) -> Option<String> {
    chart_date(serial, false)
}

pub(super) fn chart_date(serial: f64, time_only: bool) -> Option<String> {
    if !(0.0..=2_958_465.999_999).contains(&serial) {
        return None;
    }
    let mut day = serial.floor() as i64;
    let mut secs = ((serial - serial.floor()) * 86_400.0).round() as i64;
    if secs >= 86_400 {
        day += 1;
        secs -= 86_400;
    }
    let time = match secs % 60 {
        0 => format!("{:02}:{:02}", secs / 3600, secs % 3600 / 60),
        s => format!("{:02}:{:02}:{s:02}", secs / 3600, secs % 3600 / 60),
    };
    if time_only || day == 0 && secs != 0 {
        return Some(time);
    }
    let date = match day {
        0 => "1900-01-00".to_string(),
        60 => "1900-02-29".to_string(),
        1..=59 => civil(day + 1 - 25_569),
        _ => civil(day - 25_569),
    };
    Some(if secs == 0 {
        date
    } else {
        format!("{date} {time}")
    })
}

/// 1970-01-01 起的天数 → 年-月-日（公历）。
fn civil(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_like_excel() {
        assert_eq!(area("D:D").unwrap().to_string(), "D1:D1048576");
        assert_eq!(area("$3:$5").unwrap().to_string(), "A3:XFD5");
        assert_eq!(area("b9:a2").unwrap().to_string(), "A2:B9");
        assert!(bounded("D:D").is_none());
        assert_eq!(sqref("A1:B2 D:D").unwrap().len(), 2);
        assert!(sqref("A1 ??").is_none());
        assert_eq!(to_last_row("A1:F", |_, _| 9).unwrap().to_string(), "A1:F9");
        let header = vec![(2, "分数".to_string())];
        assert_eq!(column("分数", &header), Some(2));
        assert_eq!(column("c", &header), Some(3));
        assert_eq!(date_text(46_296.0).as_deref(), Some("2026-10-01"));
        assert_eq!(date_text(60.0).as_deref(), Some("1900-02-29"));
        assert_eq!(date_text(1.5).as_deref(), Some("1900-01-01 12:00"));
    }
}
