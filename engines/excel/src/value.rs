//! 格子的值和写给模型的样子（设计稿 §3，照 Pomelo `value_text`、`cell_text`）。

use serde::Serialize;

/// 一格的值。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum Value {
    Empty,
    Text(String),
    Number(f64),
    /// 日期或时间：Excel 的序号，一律按 1900 年起算（1904 年起算的读的时候已经换算过）。
    /// `time_only`：格式只有时、分、秒（如 `h:mm`），只写时间。
    Date {
        serial: f64,
        time_only: bool,
    },
    /// 百分比格式的数：存的是 0.125，写成 `12.5%`。
    Percent(f64),
    Bool(bool),
    /// `#REF!`、`#DIV/0!` 这类，照原样。
    Error(String),
}

impl Value {
    /// 给人、给模型看的样子：日期 `2026-10-01`、百分比 `12.5%`，数字收掉浮点误差。
    pub fn display(&self) -> String {
        match self {
            Value::Empty => String::new(),
            Value::Text(s) | Value::Error(s) => s.clone(),
            Value::Number(x) => number_text(*x),
            Value::Date { serial, time_only } => {
                date_text(*serial, *time_only).unwrap_or_else(|| number_text(*serial))
            }
            Value::Percent(x) => format!("{}%", number_text((x * 1e8).round() / 1e6)),
            Value::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
        }
    }

    pub fn is_empty(&self) -> bool {
        matches!(self, Value::Empty)
    }

    /// 是文字（表头、行名的猜法用）。
    pub fn is_text(&self) -> bool {
        matches!(self, Value::Text(s) if !s.trim().is_empty())
    }
}

/// 一格：列号、值、公式（不带 `=`，去掉了 `_xlfn.`）、结果是不是待 Excel 重算。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Cell {
    pub col: u32,
    pub value: Value,
    pub formula: Option<String>,
    /// 公式没存结果，或整份要 Excel 打开时全量重算。
    pub stale: bool,
}

impl Cell {
    /// 值的样子（见 [`Value::display`]）。
    pub fn display(&self) -> String {
        self.value.display()
    }

    /// 写给模型的样子：公式写成 `=B3*2（结果 6000）`，没重算的写 `（结果待 Excel 重算）`。
    pub fn text(&self) -> String {
        match &self.formula {
            Some(f) if self.stale => format!("={f}（结果待 Excel 重算）"),
            Some(f) => match self.display() {
                v if v.is_empty() => format!("={f}（结果为空）"),
                v => format!("={f}（结果 {v}）"),
            },
            None => self.display(),
        }
    }

    /// 什么都没有：没有值也没有公式。
    pub fn is_blank(&self) -> bool {
        self.formula.is_none()
            && match &self.value {
                Value::Empty => true,
                Value::Text(s) => s.is_empty(),
                _ => false,
            }
    }
}

/// 数字的样子：最短能读回原数的写法；超过 16 位的收到 10 位小数（`0.30000000000000004` → `0.3`），
/// 很小的用科学记数。
pub fn number_text(x: f64) -> String {
    if !x.is_finite() {
        return x.to_string();
    }
    if x != 0.0 && x.abs() < 1e-6 {
        return format!("{x:e}");
    }
    let plain = x.to_string();
    if plain.len() > 16 {
        let r = (x * 1e10).round() / 1e10;
        if r.is_finite() {
            return r.to_string();
        }
    }
    plain
}

/// Excel 能显示的最后一天（9999-12-31）的序号。
const LAST_SERIAL: f64 = 2_958_465.999_999;
/// 1970-01-01 到 Excel 序号 0（1899-12-30，算上那个不存在的 1900-02-29）的天数。
const EPOCH_1900: i64 = -25_569;
/// 1904 年起算的序号加上它，就是 1900 年起算的。
pub const OFFSET_1904: f64 = 1462.0;

/// 序号 → `2026-10-01`、`2026-10-01 12:00`、`06:00`。照 Excel 的显示：1900 年当闰年（序号 60 是
/// 1900-02-29，1900-03-01 之前的都按 Excel 的算法差一天），序号 0 是 `1900-01-00`。超出范围交 `None`。
pub fn date_text(serial: f64, time_only: bool) -> Option<String> {
    if !(0.0..=LAST_SERIAL).contains(&serial) {
        return None;
    }
    let mut day = serial.floor() as i64;
    let mut secs = ((serial - serial.floor()) * 86_400.0).round() as i64;
    if secs >= 86_400 {
        day += 1;
        secs -= 86_400;
    }
    let (hh, mm, ss) = (secs / 3600, secs % 3600 / 60, secs % 60);
    let time = if ss != 0 {
        format!("{hh:02}:{mm:02}:{ss:02}")
    } else {
        format!("{hh:02}:{mm:02}")
    };
    if time_only || (day == 0 && secs != 0) {
        return Some(time);
    }
    let date = match day {
        0 => "1900-01-00".to_string(),
        60 => "1900-02-29".to_string(),
        1..=59 => ymd(day + 1 + EPOCH_1900),
        _ => ymd(day + EPOCH_1900),
    };
    Some(if secs == 0 {
        date
    } else {
        format!("{date} {time}")
    })
}

fn ymd(days_since_1970: i64) -> String {
    let (y, m, d) = civil_from_days(days_since_1970);
    format!("{y}-{m:02}-{d:02}")
}

/// `2026-10-01`、`2026/10/1`，带不带时间 → 1900 年起算的序号（日期在 1900-03-01 之后；更早的交 `None`）。
pub fn parse_date(s: &str) -> Option<f64> {
    let s = s.trim();
    let (date, time) = match s.split_once(['T', ' ']) {
        Some((a, b)) => (a, Some(b)),
        None => (s, None),
    };
    let parts: Vec<&str> = date.split(['-', '/']).collect();
    if parts.len() != 3 || parts[0].len() != 4 {
        return None;
    }
    let (y, m, d) = (
        parts[0].parse::<i64>().ok()?,
        parts[1].parse::<u32>().ok()?,
        parts[2].parse::<u32>().ok()?,
    );
    if !(1..=12).contains(&m)
        || !(1..=31).contains(&d)
        || civil_from_days(days_from_civil(y, m, d)) != (y, m, d)
    {
        return None;
    }
    let day = days_from_civil(y, m, d) - EPOCH_1900;
    if day < 61 {
        return None;
    }
    let mut x = day as f64;
    if let Some(t) = time {
        let t = t.trim().trim_end_matches('Z');
        let t = t.split(['+']).next().unwrap_or(t);
        let bits: Vec<f64> = t
            .split(':')
            .map(|p| p.parse().ok())
            .collect::<Option<_>>()?;
        if !(2..=3).contains(&bits.len())
            || bits[0] > 23.0
            || bits[1] > 59.0
            || bits.get(2).is_some_and(|s| *s >= 60.0)
        {
            return None;
        }
        x += (bits[0] * 3600.0 + bits[1] * 60.0 + bits.get(2).copied().unwrap_or(0.0)) / 86_400.0;
    }
    Some(x)
}

/// `2026-10-01T12:00:00.000` → 1900 年起算的序号。Excel 把只有时间的写成 `1899-12-31T06:00:00.000`（序号 0），
/// 1900-03-01 之前的照 Excel 的算法（1900 年当闰年）。
pub(crate) fn iso_serial(s: &str) -> Option<f64> {
    let s = s.trim();
    if let Some(x) = parse_date(s) {
        return Some(x);
    }
    let (date, time) = s.split_once('T').unwrap_or((s, ""));
    let p: Vec<i64> = date
        .split('-')
        .map(|x| x.parse().ok())
        .collect::<Option<_>>()?;
    if p.len() != 3 {
        return None;
    }
    let (y, m, d) = (p[0], p[1] as u32, p[2] as u32);
    // 1900-02-29 历法上没有，只有 Excel 的序号 60（1900 年当闰年）会被别的程序写成它
    let day = if (y, m, d) == (1900, 2, 29) {
        60
    } else if civil_from_days(days_from_civil(y, m, d)) != (y, m, d) {
        return None;
    } else {
        days_from_civil(y, m, d) - days_from_civil(1899, 12, 31)
    };
    if !(0..=60).contains(&day) {
        return None;
    }
    let mut x = day as f64;
    if !time.is_empty() {
        let bits: Vec<f64> = time
            .trim_end_matches('Z')
            .split(':')
            .map(|p| p.parse().ok())
            .collect::<Option<_>>()?;
        if bits.len() >= 2 {
            x += (bits[0] * 3600.0 + bits[1] * 60.0 + bits.get(2).copied().unwrap_or(0.0))
                / 86_400.0;
        }
    }
    Some(x)
}

/// 1970-01-01 起的天数（Howard Hinnant 的算法，Pomelo `modules/common.rs` 同一份）。
pub(crate) fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = y - (m <= 2) as i64;
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// 1970-01-01 起的天数 → (年, 月, 日)。
pub(crate) fn civil_from_days(n: i64) -> (i64, u32, u32) {
    let z = n + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + (m <= 2) as i64, m, d)
}

/// 数字格式是哪一类。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum NumKind {
    Plain,
    Date { time_only: bool },
    Percent,
}

/// 内置格式号的类别（ECMA-376 18.8.30，加上中文、日文 Excel 的 27–36、50–58 号日期）。
pub(crate) fn builtin_kind(id: u32) -> NumKind {
    match id {
        9 | 10 => NumKind::Percent,
        18..=21 | 45..=47 => NumKind::Date { time_only: true },
        14..=17 | 22 | 27..=31 | 34..=36 | 50..=58 => NumKind::Date { time_only: false },
        32 | 33 => NumKind::Date { time_only: true },
        _ => NumKind::Plain,
    }
}

/// 自定义格式的类别：引号、方括号、反斜杠后面的不算；有 y/d/e，或只有 m 没有 h/s，是日期；只有 h/m/s 是时间；
/// 有 `%` 是百分比。`[h]`、`[mm]` 这类经过的时间算时间。照 Pomelo `is_date_code`，补上了只有时间的。
pub(crate) fn code_kind(code: &str) -> NumKind {
    // 有好几段（正数;负数;零;文字）时只看第一段
    let mut plain = String::new();
    let mut elapsed = false;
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
                let mut inside = String::new();
                for x in chars.by_ref() {
                    if x == ']' {
                        break;
                    }
                    inside.push(x);
                }
                if !inside.is_empty()
                    && inside
                        .chars()
                        .all(|x| matches!(x, 'h' | 'H' | 'm' | 'M' | 's' | 'S'))
                {
                    elapsed = true;
                }
            }
            '\\' | '_' | '*' => {
                chars.next();
            }
            ';' => break,
            // 科学记数的 E+、E-，不是年份
            'e' | 'E' if matches!(chars.peek(), Some('+' | '-')) => {
                chars.next();
            }
            c => plain.push(c.to_ascii_lowercase()),
        }
    }
    if plain.trim() == "general" || plain.contains('@') && !plain.contains(['y', 'd', 'h', 's']) {
        return NumKind::Plain;
    }
    let date = plain.contains(['y', 'd', 'e']);
    let time = plain.contains(['h', 's']) || elapsed;
    let month = plain.contains('m');
    if date || (month && !time) {
        return NumKind::Date { time_only: false };
    }
    if time {
        return NumKind::Date { time_only: true };
    }
    if plain.contains('%') {
        return NumKind::Percent;
    }
    NumKind::Plain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_as_excel_shows_them() {
        let d = |x| date_text(x, false).unwrap();
        assert_eq!(d(46296.0), "2026-10-01");
        assert_eq!(d(46296.5), "2026-10-01 12:00");
        assert_eq!(date_text(0.25, false).unwrap(), "06:00");
        assert_eq!(date_text(46296.25, true).unwrap(), "06:00");
        assert_eq!(d(46296.0 + 1.0 / 86_400.0), "2026-10-01 00:00:01");
        // 四舍五入进到第二天
        assert_eq!(d(46_296.999_999_9), "2026-10-02");
        // 1900 年当闰年
        assert_eq!(
            (d(1.0), d(59.0), d(60.0), d(61.0), d(0.0)),
            (
                "1900-01-01".into(),
                "1900-02-28".into(),
                "1900-02-29".into(),
                "1900-03-01".into(),
                "1900-01-00".into()
            )
        );
        // 1904 年起算的换算后
        assert_eq!(d(44835.0 + OFFSET_1904), "2026-10-02");
        assert_eq!(d(OFFSET_1904), "1904-01-01");
        assert_eq!(
            (date_text(-1.0, false), date_text(3e6, false)),
            (None, None)
        );
    }

    #[test]
    fn iso_dates_as_excel_counts_them() {
        assert_eq!(iso_serial("2026-10-01T00:00:00.000"), Some(46296.0));
        assert_eq!(iso_serial("1899-12-31T06:00:00.000"), Some(0.25));
        assert_eq!(iso_serial("1900-01-01T00:00:00"), Some(1.0));
        assert_eq!(iso_serial("1900-02-28T00:00:00.000"), Some(59.0));
        assert_eq!(iso_serial("1900-02-29T00:00:00"), Some(60.0)); // Excel 的序号 60，别的程序照它写
        assert_eq!(iso_serial("1901-02-29"), None);
        assert_eq!(iso_serial("1900-03-01"), Some(61.0));
    }

    #[test]
    fn dates_read_back() {
        assert_eq!(parse_date("2026-10-01"), Some(46296.0));
        assert_eq!(parse_date("2026/10/1 12:00"), Some(46296.5));
        assert_eq!(parse_date("2026-10-01T12:00:00"), Some(46296.5));
        assert_eq!(parse_date("2026-10-01T06:00:00Z"), Some(46296.25));
        assert_eq!(
            (
                parse_date("2026-02-30"),
                parse_date("26-1-1"),
                parse_date("1900-01-01")
            ),
            (None, None, None)
        );
    }

    #[test]
    fn numbers_without_float_noise() {
        assert_eq!(
            (number_text(3000.0), number_text(120.5), number_text(-42.0)),
            ("3000".into(), "120.5".into(), "-42".into())
        );
        assert_eq!(number_text(0.300_000_000_000_000_04), "0.3");
        assert_eq!(
            number_text(1.234_567_890_123_456_7e19),
            "12345678901234567000"
        );
        assert_eq!(number_text(1e-20), "1e-20");
        assert_eq!(Value::Percent(0.125).display(), "12.5%");
        assert_eq!(Value::Percent(0.0375).display(), "3.75%");
    }

    #[test]
    fn formats_by_kind() {
        let date = NumKind::Date { time_only: false };
        let time = NumKind::Date { time_only: true };
        assert_eq!(code_kind("yyyy\"年\"m\"月\"d\"日\""), date);
        assert_eq!(code_kind("[$-804]yyyy\"年\"m\"月\"d\"日\" dddd"), date);
        assert_eq!(code_kind("[DBNum1][$-804]General"), NumKind::Plain);
        assert_eq!(code_kind("#,##0.00\" days\""), NumKind::Plain);
        assert_eq!(code_kind("0.0%"), NumKind::Percent);
        assert_eq!(code_kind("h:mm"), time);
        assert_eq!(code_kind("[h]:mm"), time);
        assert_eq!(code_kind("mmm"), date);
        assert_eq!(code_kind("0.00_);[Red](0.00)"), NumKind::Plain);
        assert_eq!(code_kind("@"), NumKind::Plain);
        assert_eq!(code_kind("0.00E+00"), NumKind::Plain);
        assert_eq!(code_kind("e\"年\"m\"月\"d\"日\""), date);
        assert_eq!(
            (
                builtin_kind(14),
                builtin_kind(20),
                builtin_kind(10),
                builtin_kind(4)
            ),
            (date, time, NumKind::Percent, NumKind::Plain)
        );
    }

    #[test]
    fn cell_text_for_the_model() {
        let c = |value, formula: Option<&str>, stale| Cell {
            col: 1,
            value,
            formula: formula.map(String::from),
            stale,
        };
        assert_eq!(
            c(Value::Number(6000.0), Some("B3*2"), false).text(),
            "=B3*2（结果 6000）"
        );
        assert_eq!(
            c(Value::Number(6000.0), Some("B3*2"), true).text(),
            "=B3*2（结果待 Excel 重算）"
        );
        assert_eq!(
            c(Value::Text(String::new()), Some("IF(A1,\"\",1)"), false).text(),
            "=IF(A1,\"\",1)（结果为空）"
        );
        assert_eq!(
            c(
                Value::Date {
                    serial: 46296.0,
                    time_only: false
                },
                None,
                false
            )
            .text(),
            "2026-10-01"
        );
        assert!(
            c(Value::Empty, None, false).is_blank()
                && !c(Value::Empty, Some("A1"), true).is_blank()
        );
    }
}
