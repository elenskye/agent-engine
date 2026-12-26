//! 公式里的引用：认出 `A1`、`$B$2`、`A1:C3`、`3:5`、`A:C`，带不带表名，按规则改写。
//! 照 Pomelo `youzi/excel.rs` 的 `rewrite`、`translate`。

use crate::addr::{MAX_COL, MAX_ROW, col_name, col_number};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct End {
    pub col: u32,
    pub col_abs: bool,
    pub row: u32,
    pub row_abs: bool,
}

impl End {
    fn text(&self) -> String {
        format!(
            "{}{}{}{}",
            if self.col_abs { "$" } else { "" },
            col_name(self.col),
            if self.row_abs { "$" } else { "" },
            self.row
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Ref {
    One(End),
    Two(End, End),
    Rows((u32, bool), (u32, bool)),
    Cols((u32, bool), (u32, bool)),
}

impl Ref {
    pub fn text(&self) -> String {
        let d = |abs: bool| if abs { "$" } else { "" };
        match self {
            Ref::One(e) => e.text(),
            Ref::Two(a, b) => format!("{}:{}", a.text(), b.text()),
            Ref::Rows(a, b) => format!("{}{}:{}{}", d(a.1), a.0, d(b.1), b.0),
            Ref::Cols(a, b) => format!("{}{}:{}{}", d(a.1), col_name(a.0), d(b.1), col_name(b.0)),
        }
    }
}

/// `$A$1`、`A1` 在 `chars[at..]` 开头：交回这一端和它的长度。
fn cell_at(chars: &[char], at: usize) -> Option<(End, usize)> {
    let mut i = at;
    let col_abs = chars.get(i) == Some(&'$');
    i += col_abs as usize;
    let c0 = i;
    while chars.get(i).is_some_and(char::is_ascii_alphabetic) {
        i += 1;
    }
    let col = col_number(&chars[c0..i].iter().collect::<String>().to_ascii_uppercase())?;
    let row_abs = chars.get(i) == Some(&'$');
    i += row_abs as usize;
    let r0 = i;
    while chars.get(i).is_some_and(char::is_ascii_digit) {
        i += 1;
    }
    let row: u32 = chars[r0..i].iter().collect::<String>().parse().ok()?;
    if row == 0 || row > MAX_ROW {
        return None;
    }
    Some((
        End {
            col,
            col_abs,
            row,
            row_abs,
        },
        i - at,
    ))
}

pub(crate) fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '.' || c == '\\' || !c.is_ascii() && !c.is_whitespace()
}

thread_local! {
    /// 正在改的工作簿里定义的名称（小写）。小写的 `foo:bar` 两边有一个是名称时不当整列。
    static NAMES: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// 在 `f` 里认引用时，`names`（工作簿里定义的名称）写成小写的 `x:y` 不当整列。做完换回原来的。
pub(crate) fn with_names<T>(names: &[String], f: impl FnOnce() -> T) -> T {
    let names: Vec<String> = names.iter().map(|n| n.to_lowercase()).collect();
    let old = NAMES.with(|cell| std::mem::replace(&mut *cell.borrow_mut(), names));
    let out = f();
    NAMES.with(|cell| *cell.borrow_mut() = old);
    out
}

thread_local! {
    /// 正在改的工作簿里的工作表（小写，照工作簿里的先后）：认跨几张表的引用（`一:三!A1`）包含哪几张。
    static SHEETS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// 在 `f` 里认跨几张表的引用时，`sheets` 是工作簿里工作表的先后。做完换回原来的（没给时一律认不出）。
pub(crate) fn with_sheets<T>(sheets: &[String], f: impl FnOnce() -> T) -> T {
    let sheets: Vec<String> = sheets.iter().map(|n| n.to_lowercase()).collect();
    let old = SHEETS.with(|cell| std::mem::replace(&mut *cell.borrow_mut(), sheets));
    let out = f();
    SHEETS.with(|cell| *cell.borrow_mut() = old);
    out
}

/// Excel 在跨度里的一张表上增删行列时，怎么改跨几张表的引用（`一:三!C5`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(
    dead_code,
    reason = "真机结果出来只改 SPAN_EDIT 一行，三种都写好、测过"
)]
pub(crate) enum SpanEdit {
    /// 不跟着改：还指原来的位置（引擎提醒）。
    Stays,
    /// 跟着这张表挪，像只点着它的引用一样。
    Follows,
    /// 只有改的是两头的表才跟着挪，改中间的不动。
    Ends,
}

/// 照哪一种做：写入器和核对都看这一处。还没在真 Excel 上验过，照「不跟着改」做；验的办法和怎么改见
/// `tests/office_known.rs` 的 `spans_when_one_sheet_gains_or_loses_lines`。
const SPAN_EDIT: SpanEdit = SpanEdit::Stays;

#[cfg(test)]
thread_local! {
    static SPAN_TEST: std::cell::Cell<Option<SpanEdit>> = const { std::cell::Cell::new(None) };
}

/// 测试里换一种做法跑 `f`。
#[cfg(test)]
pub(crate) fn with_span_edit<T>(how: SpanEdit, f: impl FnOnce() -> T) -> T {
    let old = SPAN_TEST.with(|c| c.replace(Some(how)));
    let out = f();
    SPAN_TEST.with(|c| c.set(old));
    out
}

pub(crate) fn span_edit() -> SpanEdit {
    #[cfg(test)]
    if let Some(how) = SPAN_TEST.with(std::cell::Cell::get) {
        return how;
    }
    SPAN_EDIT
}

/// 跨几张表的引用 `span`（`一:三`，两头含在内、照工作簿里的先后）包含 `sheet` 吗；两头有认不出的交 `None`。
pub(crate) fn span_holds(span: &str, sheet: &str) -> Option<bool> {
    let (a, b) = span.split_once(':')?;
    SHEETS.with(|cell| {
        let all = cell.borrow();
        let at = |n: &str| all.iter().position(|s| *s == n.trim().to_lowercase());
        let (i, j) = (at(a)?, at(b)?);
        let k = at(sheet)?;
        Some((i.min(j)..=i.max(j)).contains(&k))
    })
}

fn is_name(word: &str) -> bool {
    let word = word.to_lowercase();
    NAMES.with(|cell| cell.borrow().contains(&word))
}

/// `at` 处的引用：一格、一块、整行（`3:5`）或整列（`A:C`，大小写都认）。
fn ref_at(chars: &[char], at: usize) -> Option<(Ref, usize)> {
    let ends = |i: usize| {
        !chars
            .get(i)
            .is_some_and(|c| word_char(*c) || *c == '(' || *c == '!')
    };
    if let Some((a, n)) = cell_at(chars, at) {
        if chars.get(at + n) == Some(&':')
            && let Some((b, m)) = cell_at(chars, at + n + 1)
            && ends(at + n + 1 + m)
        {
            return Some((Ref::Two(a, b), n + 1 + m));
        }
        return ends(at + n).then_some((Ref::One(a), n));
    }
    let part = |mut i: usize, digits: bool| -> Option<((u32, bool), usize)> {
        let start = i;
        let abs = chars.get(i) == Some(&'$');
        i += abs as usize;
        let s = i;
        while chars.get(i).is_some_and(|c| {
            if digits {
                c.is_ascii_digit()
            } else {
                c.is_ascii_alphabetic()
            }
        }) {
            i += 1;
        }
        let raw: String = chars[s..i].iter().collect();
        // 小写、大小写混写的整列（`a:c`）也认（Excel 不分大小写）；工作簿里有同名的定义的名称时当名称。
        if !digits && !raw.chars().all(|c| c.is_ascii_uppercase()) && is_name(&raw) {
            return None;
        }
        let text = raw.to_ascii_uppercase();
        let n = if digits {
            text.parse::<u32>()
                .ok()
                .filter(|r| *r >= 1 && *r <= MAX_ROW)?
        } else {
            col_number(&text)?
        };
        Some(((n, abs), i - start))
    };
    for digits in [true, false] {
        if let Some((a, n)) = part(at, digits)
            && chars.get(at + n) == Some(&':')
            && let Some((b, m)) = part(at + n + 1, digits)
            && ends(at + n + 1 + m)
        {
            return Some((
                if digits {
                    Ref::Rows(a, b)
                } else {
                    Ref::Cols(a, b)
                },
                n + 1 + m,
            ));
        }
    }
    None
}

/// 改写一个引用：收到它点名的表（`None` 是本表）和引用，交回新的写法。
pub(crate) type RefFn<'a> = dyn FnMut(Option<&str>, Ref) -> Result<String, ()> + 'a;

/// 公式里的每个引用都交给 `f` 改写（`f` 收到它点名的表，`None` 是本表；指向别的工作簿的不交）。
/// 格子、整列的列字母大小写都认（Excel 不分；小写的整列两边有一个是 [`with_names`] 给的名称时不算）；
/// `f` 交回的写法和原来一样时留原来的字。
/// 字符串、名称、函数、结构化引用原样留着。跨好几张表的引用（`Sheet1:Sheet3!A1`）报错。
pub(crate) fn rewrite(formula: &str, f: &mut RefFn) -> Result<String, ()> {
    rewrite_spans(formula, f, false)
}

/// 计算列的公式能照原样填进新行吗：不是数组公式，也没有 `A1` 这样的引用（只有 `表1[[#This Row],[单价]]`
/// 这种结构化引用，换了行也不用改）。
pub(crate) fn fills_as_is(formula: &str, array: bool) -> bool {
    let mut plain = false;
    let parsed = rewrite(formula, &mut |_, r| {
        plain = true;
        Ok(r.text())
    });
    !array && parsed.is_ok() && !plain
}

/// 同 [`rewrite`]；`spans` 为真时跨好几张表的引用也交给 `f`（表名是 `Sheet1:Sheet3`），给只按位置挪、
/// 不看表名的改写（复制、填充、排序、共享公式展开）用。
pub(crate) fn rewrite_spans(formula: &str, f: &mut RefFn, spans: bool) -> Result<String, ()> {
    let chars: Vec<char> = formula.chars().collect();
    let mut out = String::with_capacity(formula.len());
    let mut i = 0;
    let mut sheet: Option<String> = None;
    let mut external = false;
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
            }
            '\'' => {
                // 带引号的表名，后面跟 !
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
                let text: String = chars[i..=j.min(chars.len() - 1)].iter().collect();
                out.push_str(&text);
                i = j + 1;
                if chars.get(i) == Some(&'!') {
                    out.push('!');
                    i += 1;
                    if name.contains(':') && !spans {
                        return Err(());
                    }
                    external = name.starts_with('[');
                    sheet = Some(name);
                }
            }
            '[' => {
                let mut depth = 0;
                while i < chars.len() {
                    out.push(chars[i]);
                    depth += (chars[i] == '[') as i32 - (chars[i] == ']') as i32;
                    i += 1;
                    if depth == 0 {
                        break;
                    }
                }
                external = true;
            }
            _ => {
                if let Some((r, n)) = ref_at(&chars, i) {
                    // 没变的引用照原来的写法（小写的 `a1` 不改成 `A1`）。
                    let new = if external {
                        r.text()
                    } else {
                        f(sheet.as_deref(), r)?
                    };
                    if new == r.text() {
                        out.extend(&chars[i..i + n]);
                    } else {
                        out.push_str(&new);
                    }
                    i += n;
                    sheet = None;
                    external = false;
                } else if word_char(c) || c == '$' {
                    let s = i;
                    while i < chars.len() && (word_char(chars[i]) || chars[i] == '$') {
                        i += 1;
                    }
                    let word: String = chars[s..i].iter().collect();
                    out.push_str(&word);
                    if chars.get(i) == Some(&'!') {
                        out.push('!');
                        i += 1;
                        sheet = Some(word);
                    } else if chars.get(i) == Some(&':')
                        && chars[i + 1..].iter().take_while(|c| word_char(**c)).count() > 0
                        && chars[i + 1..].iter().find(|c| !word_char(**c)) == Some(&'!')
                    {
                        if !spans {
                            return Err(());
                        }
                        let n = chars[i + 1..].iter().take_while(|c| word_char(**c)).count();
                        let last: String = chars[i + 1..i + 1 + n].iter().collect();
                        out.push(':');
                        out.push_str(&last);
                        out.push('!');
                        i += n + 2;
                        sheet = Some(format!("{word}:{last}"));
                    } else {
                        sheet = None;
                        external = false;
                    }
                } else {
                    out.push(c);
                    i += 1;
                    if c != ':' {
                        sheet = None;
                        external = false;
                    }
                }
            }
        }
    }
    Ok(out)
}

/// 共享公式的主格写法 → 离主格 `(dcol, drow)` 的子格自己的写法（相对引用跟着挪，`$` 的不动）。
pub(crate) fn translate(formula: &str, dcol: i64, drow: i64) -> String {
    let col = |n: u32, abs: bool| {
        if abs {
            n
        } else {
            (n as i64 + dcol).clamp(1, MAX_COL as i64) as u32
        }
    };
    let row = |n: u32, abs: bool| {
        if abs {
            n
        } else {
            (n as i64 + drow).clamp(1, MAX_ROW as i64) as u32
        }
    };
    let end = |e: End| End {
        col: col(e.col, e.col_abs),
        row: row(e.row, e.row_abs),
        ..e
    };
    rewrite_spans(
        formula,
        &mut |_, r| {
            Ok(match r {
                Ref::One(e) => Ref::One(end(e)),
                Ref::Two(a, b) => Ref::Two(end(a), end(b)),
                Ref::Rows(a, b) => Ref::Rows((row(a.0, a.1), a.1), (row(b.0, b.1), b.1)),
                Ref::Cols(a, b) => Ref::Cols((col(a.0, a.1), a.1), (col(b.0, b.1), b.1)),
            }
            .text())
        },
        true,
    )
    .unwrap_or_else(|_| formula.to_string())
}

/// 像 Excel 复制、填充、排序那样挪公式：相对引用按 `(dcol, drow)` 挪，`$` 的不动；挪出表外的引用写成 `#REF!`
/// （和 [`translate`] 不同，那个是读共享公式用的，挪不出去）。
pub(crate) fn copied(formula: &str, dcol: i64, drow: i64) -> String {
    let col = |n: u32, abs: bool| {
        let to = if abs { n as i64 } else { n as i64 + dcol };
        (1..=MAX_COL as i64).contains(&to).then_some(to as u32)
    };
    let row = |n: u32, abs: bool| {
        let to = if abs { n as i64 } else { n as i64 + drow };
        (1..=MAX_ROW as i64).contains(&to).then_some(to as u32)
    };
    let end = |e: End| {
        Some(End {
            col: col(e.col, e.col_abs)?,
            row: row(e.row, e.row_abs)?,
            ..e
        })
    };
    rewrite_spans(
        formula,
        &mut |_, r| {
            let moved = match r {
                Ref::One(e) => end(e).map(Ref::One),
                Ref::Two(a, b) => end(a).zip(end(b)).map(|(a, b)| Ref::Two(a, b)),
                Ref::Rows(a, b) => row(a.0, a.1)
                    .zip(row(b.0, b.1))
                    .map(|(x, y)| Ref::Rows((x, a.1), (y, b.1))),
                Ref::Cols(a, b) => col(a.0, a.1)
                    .zip(col(b.0, b.1))
                    .map(|(x, y)| Ref::Cols((x, a.1), (y, b.1))),
            };
            Ok(moved.map_or_else(|| "#REF!".to_string(), |r| r.text()))
        },
        true,
    )
    .unwrap_or_else(|_| formula.to_string())
}

/// 去掉 Excel 给新函数加的前缀（`_xlfn.`、`_xlfn._xlws.`）。
pub(crate) fn no_prefix(formula: &str) -> String {
    formula.replace("_xlfn._xlws.", "").replace("_xlfn.", "")
}

/// 写进公式的表名要不要加引号（照 Excel 在格子公式里的写法，`docs/decisions.md`「复制表和别的程序写的文件」）：只有字母（含汉字这类 Unicode 字母）、
/// 数字、`_`、`.`，不以数字开头，不像格子地址、R1C1、TRUE/FALSE 的才不加。新图的 `c:f`、改名、透视表的数据源、
/// 删表格对象改成的普通引用都照它写；读的时候加不加引号都认。
pub(crate) fn needs_quotes(name: &str) -> bool {
    let Some(first) = name.chars().next() else {
        return true;
    };
    if !(first.is_alphabetic() || first == '_') {
        return true;
    }
    if name
        .chars()
        .any(|c| !(c.is_alphanumeric() || c == '_' || c == '.'))
    {
        return true;
    }
    let letters = name.chars().take_while(char::is_ascii_alphabetic).count();
    if (1..=3).contains(&letters)
        && name
            .chars()
            .nth(letters)
            .is_some_and(|c| c.is_ascii_digit())
    {
        return true;
    }
    let up = name.to_ascii_uppercase();
    let mut chars = up.chars();
    let (a, b) = (chars.next(), chars.next());
    if matches!(a, Some('R' | 'C'))
        && (b.is_none() || b.is_some_and(|c| c.is_ascii_digit() || c == 'C' || c == 'R'))
    {
        return true;
    }
    matches!(up.as_str(), "TRUE" | "FALSE")
}

/// 表名在公式里的写法（不含 `!`）：要引号的加引号，里面的 `'` 写两个。
pub(crate) fn quote_sheet(name: &str) -> String {
    if needs_quotes(name) {
        format!("'{}'", name.replace('\'', "''"))
    } else {
        name.to_string()
    }
}

/// `quote_sheet` 反过来：两头都是单引号的去掉引号、`''` 换回 `'`，别的照原样。
pub(crate) fn unquote_sheet(s: &str) -> String {
    s.strip_prefix('\'')
        .and_then(|x| x.strip_suffix('\''))
        .map_or_else(|| s.to_string(), |x| x.replace("''", "'"))
}

/// `'表 名'!A1:C5` 拆成 (表名, `!` 后面的原文)：表名去掉两头的空白和引号。没有 `!` 交 `None`。
pub(crate) fn split_sheet(text: &str) -> Option<(String, &str)> {
    let (s, r) = text.rsplit_once('!')?;
    Some((unquote_sheet(s.trim()), r))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_structured_formulas_are_filled_as_is() {
        assert!(fills_as_is("明细[[#This Row],[金额]]*2", false));
        assert!(fills_as_is("Sales[[#This Row],[Q1]]+1", false));
        assert!(!fills_as_is("B2*2", false));
        assert!(!fills_as_is("明细[[#This Row],[金额]]*2", true));
    }

    #[test]
    fn copies_move_references_across_sheet_spans() {
        // 真实文件里排序跨几张表的引用（`Sheet1:Sheet3!A1`）原来原样留着，核对拦下
        assert_eq!(
            copied("SUM(Sheet1:Sheet3!A1)+'一 月:三月'!B$2", 0, 2),
            "SUM(Sheet1:Sheet3!A3)+'一 月:三月'!B$2"
        );
        assert_eq!(
            copied("MIN(Sheet1:Sheet3!A1)", 0, -1),
            "MIN(Sheet1:Sheet3!#REF!)"
        );
        assert_eq!(
            translate("AVERAGE(Sheet1:Sheet3!A1:B2)", 1, 1),
            "AVERAGE(Sheet1:Sheet3!B2:C3)"
        );
        assert!(rewrite("SUM(Sheet1:Sheet3!A1)", &mut |_, r| Ok(r.text())).is_err());
    }

    #[test]
    fn quoting_follows_excel() {
        for (name, quoted) in [
            ("数据", false),
            ("月度", false),
            ("Sheet1", false),
            ("预算 表", true),
            ("A1", true),
            ("R2C3", true),
            ("rc", true),
            ("Report", false),
            ("2026", true),
            ("1月", true),
            ("TRUE", true),
            ("a-b", true),
        ] {
            assert_eq!(needs_quotes(name), quoted, "{name}");
        }
        assert_eq!(quote_sheet("销售"), "销售");
        assert_eq!(quote_sheet("Bob's 表"), "'Bob''s 表'");
        assert_eq!(quote_sheet("1月"), "'1月'");
    }

    #[test]
    fn shared_formulas_move_like_excel() {
        assert_eq!(
            translate("$A$1+A1+B$2+$C3+SUM(A1:A2)", 1, 2),
            "$A$1+B3+C$2+$C5+SUM(B3:B4)"
        );
        assert_eq!(
            translate("SUM(Sheet1!A1,'My Sheet'!$B2)", 1, 1),
            "SUM(Sheet1!B2,'My Sheet'!$B3)"
        );
        assert_eq!(
            translate(r#"IF(A1="A1",LOG10(A1),TAXES2024)"#, 0, 1),
            r#"IF(A2="A1",LOG10(A2),TAXES2024)"#
        );
        assert_eq!(translate("[1]S!A1+A1", 0, 1), "[1]S!A1+A2");
        assert_eq!(translate("SUM(3:5)+SUM(A:B)", 1, 1), "SUM(4:6)+SUM(B:C)");
        // 小写的格子、范围、整列也认；没挪的照原样，挪了的写成大写。超过 XFD 的 `xyz:zzz` 是名称
        assert_eq!(
            translate("sum(a1:b2)+$a$1+c:d+$a:$a+C:D+log10(x1)+SUM(xyz:zzz)", 1, 0),
            "sum(B1:C2)+$a$1+D:E+$a:$a+D:E+log10(Y1)+SUM(xyz:zzz)"
        );
        // 工作簿里定义了的名称：小写的 `foo:bar` 当名称，大写的照旧是整列
        let names = ["Foo".to_string()];
        assert_eq!(
            with_names(&names, || translate("SUM(foo:bar)+SUM(b:b)+FOO:FOO", 1, 0)),
            "SUM(foo:bar)+SUM(C:C)+FOP:FOP"
        );
        assert_eq!(translate("SUM(foo:bar)", 1, 0), "SUM(FOP:BAS)");
        assert_eq!(
            no_prefix("_xlfn.XLOOKUP(A1,B:B,C:C)+_xlfn._xlws.SORT(A1:A3)"),
            "XLOOKUP(A1,B:B,C:C)+SORT(A1:A3)"
        );
    }
}
