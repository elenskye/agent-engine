//! 格子的值和写给模型的样子（设计稿 §3，照 Pomelo `value_text`、`cell_text`）。

use serde::Serialize;

/// 排序时 ASCII 字符的先后（写入器和核对共用的约定，要改只改这一处）。连字符和撇号不在里面：Excel 先当它们不存在，
/// 别的都一样时有它们的排后面。标点之间照 Excel 的文档；文档说数字排在标点前面，和系统的排序规则相反，没用真 Excel
/// 验过，这里照系统的（验的办法见 `tests/office_known.rs` 的 `text_sorts_in_excels_order`）。
pub(crate) const SORT_ORDER: &str =
    " !\"#$%&()*,./:;?@[\\]^_`{|}~+<=>0123456789abcdefghijklmnopqrstuvwxyz";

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

/// 全是数字、不超过 `max` 的一段（`parse` 自己还认 `+5`）。
fn digits(s: &str, max: u32) -> Option<u32> {
    s.bytes().all(|b| b.is_ascii_digit()).then_some(())?;
    s.parse().ok().filter(|n| *n <= max)
}

/// `12:30`、`12:30:05.5`，后面可以带 `Z`、`+08:00`（钟点照写的算，不换算时区）→ 一天里的几分之几。
pub(crate) fn time_part(t: &str) -> Option<f64> {
    let t = match t.split_once('+') {
        Some((t, zone)) => {
            let (h, m) = match zone.split_once(':') {
                Some(x) => x,
                None if zone.len() == 4 => (zone.get(..2)?, zone.get(2..)?),
                None => (zone, "0"),
            };
            digits(h, 23).and(digits(m, 59))?;
            t
        }
        None => t.strip_suffix('Z').unwrap_or(t),
    };
    let (h, rest) = t.split_once(':')?;
    let (m, s) = rest.split_once(':').unwrap_or((rest, "0"));
    let (h, m) = (f64::from(digits(h, 23)?), f64::from(digits(m, 59)?));
    if s.contains(|c: char| c != '.' && !c.is_ascii_digit()) {
        return None;
    }
    let s = s.parse::<f64>().ok().filter(|s| *s < 60.0)?;
    Some((h * 3600.0 + m * 60.0 + s) / 86_400.0)
}

/// `2026-10-01`、`2026/10/1`，带不带时间 → ((年, 月, 日), 时间)；日子在历法上有没有由调用处查。
fn date_parts(s: &str) -> Option<((i64, u32, u32), f64)> {
    let s = s.trim();
    let (date, time) = match s.split_once(['T', ' ']) {
        Some((a, b)) => (a, time_part(b.trim())?),
        None => (s, 0.0),
    };
    let parts: Vec<&str> = date.split(['-', '/']).collect();
    let [y, m, d] = parts[..] else { return None };
    let y = digits(y, 9999).filter(|_| y.len() == 4)?;
    Some(((y.into(), digits(m, 12)?, digits(d, 31)?), time))
}

/// 1970-01-01 起的天数；历法上没有的日子交 `None`。
fn civil_day((y, m, d): (i64, u32, u32)) -> Option<i64> {
    let n = days_from_civil(y, m, d);
    (civil_from_days(n) == (y, m, d)).then_some(n)
}

/// `2026-10-01`、`2026/10/1`，带不带时间 → 1900 年起算的序号（日期在 1900-03-01 之后；更早的交 `None`）。
pub fn parse_date(s: &str) -> Option<f64> {
    let (date, time) = date_parts(s)?;
    let day = civil_day(date)? - EPOCH_1900;
    (day >= 61).then_some(day as f64 + time)
}

/// `2026-10-01T12:00:00.000` → 1900 年起算的序号。Excel 把只有时间的写成 `1899-12-31T06:00:00.000`（序号 0），
/// 1900-03-01 之前的照 Excel 的算法（1900 年当闰年）。
pub(crate) fn iso_serial(s: &str) -> Option<f64> {
    let (date, time) = date_parts(s)?;
    // 1900-02-29 历法上没有，只有 Excel 的序号 60（1900 年当闰年）会被别的程序写成它
    let day = if date == (1900, 2, 29) {
        60
    } else {
        let day = civil_day(date)? - EPOCH_1900;
        if day < 61 { day - 1 } else { day }
    };
    (day >= 0).then_some(day as f64 + time)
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

    /// 负的、不是有限数的、超界的时间和残缺的时区都不是日期。
    #[test]
    fn broken_times_are_not_dates() {
        for time in [
            "-1:00",
            "NaN:00",
            "inf:00",
            "12:-5",
            "12:00:-1",
            "12:00:NaN",
            "25:00",
            "12:60",
            "12:00:60",
            "12",
            "12.5:00",
            "",
            "12:30+abc",
            "12:30+",
            "12:30+99:00",
            "12:30+中文",
            "12:30ZZ",
            "12:30Z+08:00",
        ] {
            for day in ["2026-10-01", "1900-01-01"] {
                let s = format!("{day}T{time}");
                assert_eq!((parse_date(&s), iso_serial(&s)), (None, None), "{s}");
            }
        }
        for time in [
            "06:00",
            "6:00",
            "06:00:00.000",
            "06:00Z",
            "06:00+08:00",
            "06:00+0800",
            "06:00+08",
        ] {
            assert_eq!(
                parse_date(&format!("2026-10-01T{time}")),
                Some(46296.25),
                "{time}"
            );
            assert_eq!(
                iso_serial(&format!("1900-01-01T{time}")),
                Some(1.25),
                "{time}"
            );
        }
        assert_eq!(parse_date("2026-+1-+1"), None);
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
