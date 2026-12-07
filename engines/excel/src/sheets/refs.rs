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
    /// 所有字符串的字（查字符串里写着的名称用）。
    pub strings: Vec<String>,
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
                out.strings.push(text);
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

/// 公式里一处可能是定义的名称的词前面写的范围。
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Scope {
    /// 没写：先找所在表的局部名称，再找整份的。
    Bare,
    /// `名单!起点`、`'名 单'!起点`：那张表的局部名称（没有就是整份的）。
    Sheet(String),
    /// `[0]!分数`（图表里这样写本工作簿）：整份的。
    Book,
}

/// 公式里一处可能是定义的名称的词（不是函数、表名、表格对象名、格子地址）。
#[derive(Debug, Clone, PartialEq)]
pub(super) struct NameRef {
    /// 名字这个词的字节位置（不含前面的表名）。
    pub start: usize,
    pub end: usize,
    pub name: String,
    pub scope: Scope,
}

/// 像格子地址（`A1`、`XFD1048576`）的词。
fn cell_like(word: &str) -> bool {
    let letters = word.chars().take_while(char::is_ascii_alphabetic).count();
    let digits = &word[letters..];
    if !(1..=3).contains(&letters)
        || digits.is_empty()
        || !digits.bytes().all(|b| b.is_ascii_digit())
    {
        return false;
    }
    let col = word[..letters]
        .to_ascii_uppercase()
        .bytes()
        .fold(0u32, |n, b| n * 26 + u32::from(b - b'A' + 1));
    let row: u64 = digits.parse().unwrap_or(0);
    col <= 16384 && (1..=1_048_576).contains(&row)
}

/// 找出公式里可能是定义的名称的词：跳过字符串、错误值、函数名、表名前缀、表格对象名和方括号里的、`$` 连着的、
/// 像格子地址的、整列整行（`A:C`、`1:3`）的、外部工作簿的。`known` 是工作簿的名称：挨着 `:` 的短词（`fee:B5`）
/// 在里面就算名称，不当整列。认不认得这个名字由调用方查。
pub(super) fn name_refs(formula: &str, known: &[String]) -> Vec<NameRef> {
    #[derive(PartialEq)]
    enum Qual {
        None,
        Of(Scope),
        /// 外部工作簿或跨几张表的前缀：后面的不是这份工作簿的名称。
        Skip,
    }
    let b: Vec<(usize, char)> = formula.char_indices().collect();
    let n = b.len();
    let at = |i: usize| b.get(i).map(|x| x.1);
    let pos = |i: usize| b.get(i).map_or(formula.len(), |x| x.0);
    let mut out = vec![];
    let mut i = 0;
    let mut qual = Qual::None;
    let mut after_bracket = false;
    let mut dollar = false;
    let mut after_colon = false;
    while i < n {
        let c = b[i].1;
        match c {
            '"' => {
                i += 1;
                while i < n {
                    if b[i].1 == '"' {
                        if at(i + 1) == Some('"') {
                            i += 2;
                            continue;
                        }
                        i += 1;
                        break;
                    }
                    i += 1;
                }
            }
            '#' => {
                i += 1;
                while at(i).is_some_and(|c| c.is_ascii_alphanumeric() || c == '/') {
                    i += 1;
                }
                if matches!(at(i), Some('!' | '?')) {
                    i += 1;
                }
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
                    qual = if name.contains('[') || name.contains(':') || after_bracket {
                        Qual::Skip
                    } else {
                        Qual::Of(Scope::Sheet(name))
                    };
                    i = j + 2;
                    after_bracket = false;
                    dollar = false;
                    after_colon = false;
                    continue;
                }
                i = j + 1;
            }
            '[' => {
                let s = i;
                let mut depth = 0;
                while i < n {
                    depth += (b[i].1 == '[') as i32 - (b[i].1 == ']') as i32;
                    i += 1;
                    if depth == 0 {
                        break;
                    }
                }
                if &formula[pos(s)..pos(i)] == "[0]" && at(i) == Some('!') {
                    qual = Qual::Of(Scope::Book);
                    i += 1;
                    after_bracket = false;
                } else {
                    qual = Qual::None;
                    after_bracket = true;
                }
                dollar = false;
                after_colon = false;
                continue;
            }
            '$' => {
                i += 1;
                dollar = true;
                continue;
            }
            c if word_char(c) => {
                let s = i;
                while at(i).is_some_and(word_char) {
                    i += 1;
                }
                let word = &formula[pos(s)..pos(i)];
                let next = at(i);
                if next == Some('!') {
                    qual = if after_bracket {
                        Qual::Skip
                    } else {
                        Qual::Of(Scope::Sheet(word.to_string()))
                    };
                    i += 1;
                    after_bracket = false;
                    dollar = false;
                    after_colon = false;
                    continue;
                }
                if next == Some(':') && qual == Qual::None && !after_bracket {
                    let t = i + 1;
                    let mut k = t;
                    while at(k).is_some_and(word_char) {
                        k += 1;
                    }
                    if k > t && at(k) == Some('!') {
                        qual = Qual::Skip;
                        i = k + 1;
                        dollar = false;
                        after_colon = false;
                        continue;
                    }
                }
                let line = word.bytes().all(|b| b.is_ascii_digit())
                    || (word.len() <= 3
                        && word.bytes().all(|b| b.is_ascii_alphabetic())
                        && !known.iter().any(|k| k.eq_ignore_ascii_case(word)));
                let candidate = qual != Qual::Skip
                    && !after_bracket
                    && !dollar
                    && !matches!(next, Some('(' | '[' | '$'))
                    && !word.starts_with(|c: char| c.is_ascii_digit())
                    && !cell_like(word)
                    && !(line && (after_colon || next == Some(':')));
                if candidate {
                    let scope = match std::mem::replace(&mut qual, Qual::None) {
                        Qual::Of(s) => s,
                        _ => Scope::Bare,
                    };
                    out.push(NameRef {
                        start: pos(s),
                        end: pos(i),
                        name: word.to_string(),
                        scope,
                    });
                }
                qual = Qual::None;
                after_bracket = false;
                dollar = false;
                after_colon = false;
                continue;
            }
            _ => {
                i += 1;
            }
        }
        qual = Qual::None;
        after_bracket = false;
        dollar = false;
        after_colon = c == ':';
    }
    out
}

/// 照 `map` 换公式里的名称（交 `Some(新名字)` 的换掉）；没换的交 `None`。
pub(super) fn names_renamed(
    formula: &str,
    known: &[String],
    map: &mut dyn FnMut(&NameRef) -> Option<String>,
) -> Option<String> {
    let mut out = String::with_capacity(formula.len() + 8);
    let mut last = 0;
    let mut changed = false;
    for r in name_refs(formula, known) {
        let Some(new) = map(&r) else { continue };
        out.push_str(&formula[last..r.start]);
        out.push_str(&new);
        last = r.end;
        changed = true;
    }
    changed.then(|| {
        out.push_str(&formula[last..]);
        out
    })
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
pub(crate) fn prefix_text(names: &[&str]) -> String {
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
    fn finds_name_words_only() {
        let refs = |f: &str| -> Vec<(String, Scope)> {
            name_refs(f, &[])
                .into_iter()
                .map(|r| (r.name, r.scope))
                .collect()
        };
        assert_eq!(
            refs(r#"AVERAGE(分数)+SUM(名单!起点,'名 单'!税率)&"分数"+[0]!合计+[1]表!外部"#),
            vec![
                ("分数".into(), Scope::Bare),
                ("起点".into(), Scope::Sheet("名单".into())),
                ("税率".into(), Scope::Sheet("名 单".into())),
                ("合计".into(), Scope::Book),
            ]
        );
        assert_eq!(
            refs("SUM(A1:B2,$C$3,A:C,1:3,表1[金额],一月:三月!D4)+TRUE+Rate*2"),
            vec![("TRUE".into(), Scope::Bare), ("Rate".into(), Scope::Bare)]
        );
        assert_eq!(refs("#REF!+#NAME?"), vec![]);
        let mut map = |r: &NameRef| (r.name == "分数").then(|| "成绩".to_string());
        assert_eq!(
            names_renamed("AVERAGE(分数)+名单!分数+\"分数\"", &[], &mut map).unwrap(),
            "AVERAGE(成绩)+名单!成绩+\"分数\""
        );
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
