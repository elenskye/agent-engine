//! 公式里的表名：认出 `表!`、`'表 名'!`、`表1:表3!`（跨几张表），跳过字符串、错误值、外部工作簿 `[1]表!`；
//! 改名时只换表名这一段，别的字节不动。`formula::rewrite` 认的是引用、不交回表名的位置，所以这里另扫一遍。

/// 公式里的一处表名前缀（不含 `!`）。
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Prefix {
    /// 字节位置：前缀的头和尾（带引号时含引号）。
    pub start: usize,
    pub end: usize,
    /// 一张表一个名字；跨几张表的是两头两个。
    pub names: Vec<String>,
}

#[derive(Debug, Default)]
pub(super) struct Scanned {
    pub prefixes: Vec<Prefix>,
    /// 结构化引用前面的表格对象名（`表1[金额]` 的 `表1`）。
    pub tables: Vec<String>,
    /// 用了 INDIRECT（字符串里的表名改不了）。
    pub indirect: bool,
    /// 字符串里像表名的（`"#表!A1"`、`"'表 名'!A1"` 里 `!` 前面的那段）：改不了，只提醒。
    pub quoted: Vec<String>,
}

/// 字符串里 `!` 前面像表名的那几段：带引号的 `'表 名'`，或紧挨着的一串字母数字（`#表!A1` 的 `表`）。
fn names_in_string(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = vec![];
    for (k, &c) in chars.iter().enumerate() {
        if c != '!' || k == 0 {
            continue;
        }
        if chars[k - 1] == '\'' {
            // 往前找配对的引号（'' 是转义）。
            let mut j = k - 1;
            let mut name = String::new();
            let mut closed = false;
            while j > 0 {
                j -= 1;
                if chars[j] == '\'' {
                    if j > 0 && chars[j - 1] == '\'' {
                        name.insert(0, '\'');
                        j -= 1;
                        continue;
                    }
                    closed = true;
                    break;
                }
                name.insert(0, chars[j]);
            }
            if closed && !name.is_empty() {
                out.push(name);
            }
            continue;
        }
        let start = chars[..k]
            .iter()
            .rposition(|c| !word_char(*c))
            .map_or(0, |p| p + 1);
        if start < k {
            out.push(chars[start..k].iter().collect());
        }
    }
    out
}

fn word_char(c: char) -> bool {
    c.is_alphanumeric()
        || c == '_'
        || c == '.'
        || c == '\\'
        || (!c.is_ascii() && !c.is_whitespace())
}

pub(super) fn scan(formula: &str) -> Scanned {
    let b: Vec<(usize, char)> = formula.char_indices().collect();
    let n = b.len();
    let at = |i: usize| b.get(i).map(|x| x.1);
    let pos = |i: usize| b.get(i).map_or(formula.len(), |x| x.0);
    let mut out = Scanned::default();
    let mut i = 0;
    // 前一段是外部工作簿 `[1]`，后面的表名不是这份工作簿的。
    let mut external = false;
    // 上一个字符是前缀的 `!`（`表!A1:表!B2` 的第二段不当成跨表）。
    let mut after_bang = false;
    while i < n {
        let c = b[i].1;
        match c {
            '"' => {
                i += 1;
                let mut text = String::new();
                while i < n {
                    if b[i].1 == '"' {
                        if at(i + 1) == Some('"') {
                            text.push('"');
                            i += 2;
                            continue;
                        }
                        i += 1;
                        break;
                    }
                    text.push(b[i].1);
                    i += 1;
                }
                out.quoted.extend(names_in_string(&text));
                external = false;
                after_bang = false;
            }
            '#' => {
                i += 1;
                while at(i).is_some_and(|c| c.is_ascii_alphanumeric() || c == '/') {
                    i += 1;
                }
                if matches!(at(i), Some('!' | '?')) {
                    i += 1;
                }
                external = false;
                after_bang = false;
            }
            '\'' => {
                let mut name = String::new();
                let mut j = i + 1;
                while j < n {
                    if b[j].1 == '\'' {
                        if at(j + 1) == Some('\'') {
                            name.push('\'');
                            j += 2;
                            continue;
                        }
                        break;
                    }
                    name.push(b[j].1);
                    j += 1;
                }
                if j < n && at(j + 1) == Some('!') {
                    if !name.contains('[') && !external {
                        out.prefixes.push(Prefix {
                            start: pos(i),
                            end: pos(j + 1),
                            names: name.split(':').map(str::to_string).collect(),
                        });
                    }
                    i = j + 2;
                    after_bang = true;
                } else {
                    i = j + 1;
                    after_bang = false;
                }
                external = false;
            }
            '[' => {
                let mut depth = 0;
                while i < n {
                    depth += (b[i].1 == '[') as i32 - (b[i].1 == ']') as i32;
                    i += 1;
                    if depth == 0 {
                        break;
                    }
                }
                external = true;
                after_bang = false;
            }
            c if word_char(c) => {
                let s = i;
                while at(i).is_some_and(word_char) {
                    i += 1;
                }
                let word = &formula[pos(s)..pos(i)];
                match at(i) {
                    Some('!') => {
                        if !external {
                            out.prefixes.push(Prefix {
                                start: pos(s),
                                end: pos(i),
                                names: vec![word.to_string()],
                            });
                        }
                        i += 1;
                        external = false;
                        after_bang = true;
                        continue;
                    }
                    Some(':') if !after_bang && !external => {
                        let t = i + 1;
                        let mut k = t;
                        while at(k).is_some_and(word_char) {
                            k += 1;
                        }
                        if k > t && at(k) == Some('!') {
                            out.prefixes.push(Prefix {
                                start: pos(s),
                                end: pos(k),
                                names: vec![word.to_string(), formula[pos(t)..pos(k)].to_string()],
                            });
                            i = k + 1;
                            after_bang = true;
                            continue;
                        }
                    }
                    Some('[') => out.tables.push(word.to_string()),
                    Some('(') if word.eq_ignore_ascii_case("INDIRECT") => out.indirect = true,
                    _ => {}
                }
                if at(i) != Some('[') {
                    external = false;
                }
                after_bang = false;
            }
            _ => {
                i += 1;
                external = false;
                after_bang = false;
            }
        }
    }
    out
}

/// 写进公式的表名要不要加引号：只有字母、数字、`_`、`.`，不以数字开头，不像格子地址、R1C1、TRUE/FALSE 的才不加。
fn needs_quotes(name: &str) -> bool {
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

/// 一个或两个表名写成公式里的前缀（不含 `!`）。
pub(super) fn prefix_text(names: &[&str]) -> String {
    if names.iter().any(|n| needs_quotes(n)) {
        format!("'{}'", names.join(":").replace('\'', "''"))
    } else {
        names.join(":")
    }
}

/// 照 `map`（表名 → 新名字，没改的交 `None`）换公式里的表名；没换的交 `None`。
pub(super) fn renamed(formula: &str, map: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let mut out = String::with_capacity(formula.len() + 8);
    let mut last = 0;
    let mut changed = false;
    for p in scan(formula).prefixes {
        let new: Vec<Option<String>> = p.names.iter().map(|n| map(n)).collect();
        if new.iter().all(Option::is_none) {
            continue;
        }
        let names: Vec<&str> = new
            .iter()
            .zip(&p.names)
            .map(|(n, old)| n.as_deref().unwrap_or(old))
            .collect();
        out.push_str(&formula[last..p.start]);
        out.push_str(&prefix_text(&names));
        last = p.end;
        changed = true;
    }
    changed.then(|| {
        out.push_str(&formula[last..]);
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(f: &str) -> Vec<Vec<String>> {
        scan(f).prefixes.into_iter().map(|p| p.names).collect()
    }

    #[test]
    fn finds_sheet_prefixes_only_outside_strings() {
        assert_eq!(
            names(r#"SUM('预算 表'!B3:B5)+数据!A1+"汇总!A1"&IF(#REF!,1,Bob!$C$2)"#),
            vec![vec!["预算 表"], vec!["数据"], vec!["Bob"]]
        );
        assert_eq!(names("'Bob''s 表'!B2"), vec![vec!["Bob's 表"]]);
        assert_eq!(names("SUM(一月:三月!B2)"), vec![vec!["一月", "三月"]]);
        assert_eq!(names("SUM('一 月:三月'!B2)"), vec![vec!["一 月", "三月"]]);
        assert_eq!(
            names("[1]汇总!A1+'[2]x'!B1+'C:\\[a.xlsx]b'!C1"),
            Vec::<Vec<String>>::new()
        );
        assert_eq!(names("数据!A1:数据!B2"), vec![vec!["数据"], vec!["数据"]]);
        assert_eq!(names("A1:B2+SUM(3:5)"), Vec::<Vec<String>>::new());
        let s = scan("SUM(表1[金额])+INDIRECT(\"a!A1\")");
        assert_eq!(s.tables, ["表1"]);
        assert!(s.indirect);
        assert_eq!(s.quoted, ["a"]);
        let s = scan(r##"HYPERLINK("#Data!A1","去")&"'Bob''s 表'!B2"&"OldData!x"&"!""##);
        assert_eq!(s.quoted, ["Data", "Bob's 表", "OldData"]);
    }

    #[test]
    fn renames_with_quotes_as_needed() {
        let map = |n: &str| match n.to_lowercase().as_str() {
            "预算 表" => Some("收支".to_string()),
            "数据" => Some("预算 表".to_string()),
            "bob" => Some("Bob's".to_string()),
            "一月" => Some("A1".to_string()),
            _ => None,
        };
        assert_eq!(
            renamed(r#"'预算 表'!B3+数据!A1&"数据!A1"+bob!C2+其他!A1"#, &map).unwrap(),
            r#"收支!B3+'预算 表'!A1&"数据!A1"+'Bob''s'!C2+其他!A1"#
        );
        assert_eq!(
            renamed("SUM(一月:三月!B2)", &map).unwrap(),
            "SUM('A1:三月'!B2)"
        );
        assert_eq!(renamed("SUM(B2)", &map), None);
    }

    #[test]
    fn quoting_follows_excel() {
        for (name, quoted) in [
            ("数据", false),
            ("Sheet1", false),
            ("预算 表", true),
            ("A1", true),
            ("R2C3", true),
            ("rc", true),
            ("Report", false),
            ("2026", true),
            ("TRUE", true),
            ("a-b", true),
        ] {
            assert_eq!(needs_quotes(name), quoted, "{name}");
        }
    }
}
