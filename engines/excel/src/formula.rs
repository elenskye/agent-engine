//! 公式里的引用：认出 `A1`、`$B$2`、`A1:C3`、`3:5`、`A:C`，带不带表名，按规则改写。
//! 照 Pomelo `youzi/excel.rs` 的 `rewrite`、`translate`；v0.3 增删行时再搬移动的那几个。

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

/// `at` 处的引用：一格、一块、整行（`3:5`）或整列（`A:C`）。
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
        // 整列只认大写（Excel 存的总是大写）：小写的 `foo:bar` 多半是两个定义的名称。
        while chars.get(i).is_some_and(|c| {
            if digits {
                c.is_ascii_digit()
            } else {
                c.is_ascii_uppercase()
            }
        }) {
            i += 1;
        }
        let text: String = chars[s..i].iter().collect::<String>().to_ascii_uppercase();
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
/// 格子的列字母大小写都认（Excel 不分），整列（`A:C`）只认大写；`f` 交回的写法和原来一样时留原来的字。
/// 字符串、名称、函数、结构化引用原样留着。跨好几张表的引用（`Sheet1:Sheet3!A1`）报错。
pub(crate) fn rewrite(formula: &str, f: &mut RefFn) -> Result<String, ()> {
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
                    if name.contains(':') {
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
                        return Err(());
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
    rewrite(formula, &mut |_, r| {
        Ok(match r {
            Ref::One(e) => Ref::One(end(e)),
            Ref::Two(a, b) => Ref::Two(end(a), end(b)),
            Ref::Rows(a, b) => Ref::Rows((row(a.0, a.1), a.1), (row(b.0, b.1), b.1)),
            Ref::Cols(a, b) => Ref::Cols((col(a.0, a.1), a.1), (col(b.0, b.1), b.1)),
        }
        .text())
    })
    .unwrap_or_else(|_| formula.to_string())
}

/// 去掉 Excel 给新函数加的前缀（`_xlfn.`、`_xlfn._xlws.`）。
pub(crate) fn no_prefix(formula: &str) -> String {
    formula.replace("_xlfn._xlws.", "").replace("_xlfn.", "")
}

#[cfg(test)]
mod tests {
    use super::*;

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
        // 小写的格子和范围也认；没挪的照原样，挪了的写成大写。整列只认大写：`foo:bar` 是名称
        assert_eq!(
            translate("sum(a1:b2)+$a$1+c:d+C:D+log10(x1)+SUM(foo:bar)", 1, 0),
            "sum(B1:C2)+$a$1+c:d+D:E+log10(Y1)+SUM(foo:bar)"
        );
        assert_eq!(
            no_prefix("_xlfn.XLOOKUP(A1,B:B,C:C)+_xlfn._xlws.SORT(A1:A3)"),
            "XLOOKUP(A1,B:B,C:C)+SORT(A1:A3)"
        );
    }
}
