//! 数字连同里面的符号（3.5、5%、¥5、1:30、1.2.3）当一个整体：差一个符号就是另一个数。

use engine_core::find::{Normalized, normalize, wide};
use std::ops::Range;

/// 归一化后的一个字属于第几个数、比的时候写成什么。
#[derive(Clone, Debug)]
pub(super) struct Part {
    pub number: usize,
    /// 千分位的逗号、百分号前的空格写成空的：写法不同，是同一个数。
    pub text: String,
}

fn currency(c: char) -> bool {
    matches!(c, '$' | '\u{a2}'..='\u{a5}' | '\u{e3f}' | '\u{20a0}'..='\u{20cf}')
}

/// 紧挨在数字前面、算进这个数的符号。`source` 是原文里的字，`before` 是再前面一个。
fn prefix(ch: char, source: char, before: Option<char>) -> bool {
    match ch {
        // 前面是英文字母的（GPT-5）、破折号不是正负号
        '-' | '+' => {
            !matches!(source, '—' | '―') && before.is_none_or(|c| !c.is_alphanumeric() || wide(c))
        }
        '.' => before.is_none_or(|c| matches!(c, ' ' | '-' | '+') || currency(c) || wide(c)),
        '±' | '#' | '<' | '>' | '≤' | '≥' | '≈' | '~' | '=' | '×' | '√' => true,
        _ => currency(ch),
    }
}

/// 紧跟在数字后面、算进这个数的符号；句子的标点不算。
fn suffix(ch: char) -> bool {
    matches!(ch, '%' | '‰' | '‱' | '°' | '′' | '+') || currency(ch)
}

/// 两个数字中间，哪些只是把两个数隔开的标点；别的符号都把两边连成一个数。
fn separates(ch: char) -> bool {
    ch.is_alphanumeric()
        || ch.is_whitespace()
        || matches!(
            ch,
            ',' | '、' | ';' | '。' | '!' | '?' | '…' | '|' | '"' | '\'' | '(' | ')' | '[' | ']'
        )
        || matches!(ch, '\u{3008}'..='\u{3011}' | '\u{3014}'..='\u{301b}')
}

/// 汉字数字的一位：零到十、两。
fn han_digit(c: char) -> Option<usize> {
    match c {
        '〇' => Some(0),
        '两' => Some(2),
        c => "零一二三四五六七八九十".chars().position(|d| d == c),
    }
}

/// 写数用的字：汉字数字、阿拉伯数字、百千万亿点。
fn numeral(c: char) -> bool {
    han_digit(c).is_some() || c.is_ascii_digit() || matches!(c, '百' | '千' | '万' | '亿' | '点')
}

fn symbol(c: char) -> bool {
    c == '-' || opens(c) || closes(c)
}

/// 不在 [`parts`] 里的字，比的时候写成什么。`word` 是它所在的词。
/// 词去掉两头的句子标点，正好一个汉字数字，才写成阿拉伯数字（「三种」「3种」）；
/// 带别的数字、顿号、百分号、正负号、货币的（三十、三、五、五%）照原样，标点符号也算。
pub(super) fn spell(chars: &[char], word: Range<usize>, at: usize) -> Option<String> {
    let ch = chars[at];
    let edge = |i: &usize| chars[*i].is_alphanumeric() || symbol(chars[*i]);
    let plain = ch.is_alphanumeric().then(|| ch.to_string());
    let (Some(from), Some(to)) = (word.clone().find(edge), word.rev().find(edge)) else {
        return plain;
    };
    let inner = &chars[from..=to];
    if !inner.iter().any(|c| han_digit(*c).is_some()) {
        return plain;
    }
    // 紧挨着的词接着写这个数的，也不是单独一个。
    let joins = |c: Option<&char>| c.is_some_and(|c| numeral(*c) || symbol(*c));
    let after = chars[to + 1..].iter().find(|c| **c != ' ');
    let single = inner.iter().filter(|c| numeral(**c)).count() == 1
        && !inner.iter().any(|c| *c == '、' || symbol(*c))
        && !joins(from.checked_sub(1).map(|i| &chars[i]))
        && !joins(after);
    if single {
        return han_digit(ch).map(|n| n.to_string()).or(plain);
    }
    ((from..=to).contains(&at) && ch != ' ').then(|| ch.to_string())
}

/// 两段字直接连起来，接头处会不会读成一个数（「3.」「5人」、「三」「五人」）。
pub(super) fn fuses(before: &str, after: &str) -> bool {
    let text = format!("{before}{after}");
    if before.ends_with(char::is_whitespace) || after.starts_with(char::is_whitespace) {
        return false;
    }
    let norm = normalize(&text);
    let at = norm
        .map
        .partition_point(|m| m.original.start < before.len());
    let chars: Vec<char> = norm.text.chars().collect();
    let parts = parts(&text, &norm);
    let Some((a, b)) = at.checked_sub(1).zip((at < chars.len()).then_some(at)) else {
        return false;
    };
    let same = matches!((&parts[a], &parts[b]), (Some(a), Some(b)) if a.number == b.number);
    same || numeral(chars[a]) && numeral(chars[b])
}

/// 每个归一化后的字各属于哪个数；不在数里的是 `None`。
pub(super) fn parts(text: &str, norm: &Normalized) -> Vec<Option<Part>> {
    let chars: Vec<char> = norm.text.chars().collect();
    let source = |i: usize| text[norm.map[i].original.start..].chars().next();
    let digit = |i: usize| chars.get(i).is_some_and(char::is_ascii_digit);
    let digits = |from: usize| (from..).take_while(|&i| digit(i)).count();
    let mut parts: Vec<Option<Part>> = vec![None; chars.len()];
    let (mut at, mut free, mut number) = (0, 0, 0);
    while at < chars.len() {
        if !digit(at) {
            at += 1;
            continue;
        }
        let mut put = |i: usize, text: String| parts[i] = Some(Part { number, text });
        let mut from = at;
        while from > free {
            let i = from - 1;
            let before = i.checked_sub(1).map(|i| chars[i]);
            if prefix(chars[i], source(i).unwrap_or_default(), before) {
                put(i, chars[i].into());
            } else if chars[i] == ' ' && i > free && before.is_some_and(currency) {
                put(i, String::new());
            } else {
                break;
            }
            from = i;
        }
        // 这一组数字从哪起；`grouped` 是前面已经有千分位，`decimal` 是在小数点后面。
        let (mut group, mut grouped, mut decimal) = (at, false, false);
        while at < chars.len() {
            let ch = chars[at];
            if digit(at) {
                // 5² 不是 52
                let raised = at > group
                    && !source(at).is_some_and(|c| matches!(c, '0'..='9' | '０'..='９'))
                    && norm.map[at].original != norm.map[at - 1].original;
                put(at, if raised { format!("^{ch}") } else { ch.into() });
            } else if ch == ','
                && source(at) == Some(',')
                && !decimal
                && digits(at + 1) == 3
                && (at - group == 3 || !grouped && at - group < 3)
            {
                put(at, String::new());
                (group, grouped) = (at + 1, true);
            } else if digit(at + 1) && !separates(ch) {
                let ch = match ch {
                    '⁄' | '÷' => '/',
                    '∶' => ':',
                    '~' | '〜' => '-',
                    ch => ch,
                };
                put(at, ch.into());
                (group, grouped, decimal) = (at + 1, false, ch == '.');
            } else {
                break;
            }
            at += 1;
        }
        while let Some(&ch) = chars.get(at) {
            if suffix(ch) {
                put(at, ch.into());
            } else if ch == ' ' && matches!(chars.get(at + 1), Some('%' | '‰')) {
                put(at, String::new());
            } else {
                break;
            }
            at += 1;
        }
        (free, number) = (at, number + 1);
    }
    parts
}

/// 开头是不是数字前的货币、约数一类符号；正负号不算。
pub(super) fn opens(ch: char) -> bool {
    !matches!(ch, '-' | '+' | '.') && prefix(ch, ch, None)
}

/// 结尾是不是数字后的百分号一类符号。
pub(super) fn closes(ch: char) -> bool {
    suffix(ch)
}
