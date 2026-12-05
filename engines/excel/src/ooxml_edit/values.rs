//! 新值怎么认（数字、百分比、日期、公式、照原样的文字）、公式写进文件的样子（大写、`_xlfn.` 前缀、拒绝的函数），以及填进格子。
use super::*;

/// Excel 2010 以后加的函数：文件里要写成 `_xlfn.` 开头，否则 Excel 打开时显示 #NAME?。
pub(super) const NEWER: &[&str] = &[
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
pub(super) const SPILLING: &[&str] = &[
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

/// 预览用的日期写法，照读的那份（`value::date_text`）；1904 制先换算，超出 Excel 能显示的范围时写数字。
pub(super) fn serial_text(x: f64, date1904: bool) -> String {
    let serial = if date1904 { x + OFFSET_1904 } else { x };
    crate::value::date_text(serial, false).unwrap_or_else(|| crate::value::number_text(x))
}

/// 将日期及可选时间换成 Excel 序号。Excel 显示不了的（1900-03-01 之前、1904 制的 1904 年之前）交 `None`。
pub(super) fn parse_date(s: &str, date1904: bool) -> Option<f64> {
    let x = crate::value::parse_date(s)?;
    if date1904 {
        let x = x - OFFSET_1904;
        (x >= 0.0).then_some(x)
    } else {
        Some(x)
    }
}

pub(super) fn plain_number(s: &str) -> Option<f64> {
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
pub(super) fn in_capitals(text: &str) -> String {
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

pub(super) fn formula_for_file(text: &str) -> Result<String, String> {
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

/// 按 Excel 类型识别的新值。
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Typed {
    Empty,
    Num(f64),
    Text(String),
    Bool(bool),
    Formula(String),
    Date(f64),
    Percent(f64),
}

/// 用原格子类型保留数字形的文字和日期格式。
pub(super) fn typed(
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
pub(super) fn fill(
    cell: &mut Cell,
    styles: &mut Styles,
    has_styles: bool,
    value: Typed,
    pfx: &str,
) {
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
