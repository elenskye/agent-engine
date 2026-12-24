use super::{
    FRAMES_PER_MS, Frame, SECOND, Segment, Token,
    number::{closes, fuses, opens, parts, spell},
};
use engine_core::find::{normalize, wide};
use std::{ops::Range, slice};

/// 对齐用的一组词：一个数拆成几个词的（「3.」「5」）并成一组，要留一起留、要去一起去；别的一个词一组。
struct Group<'a> {
    key: String,
    tokens: &'a [Token],
}

fn groups(run: &[Token]) -> Vec<Group<'_>> {
    let mut text = String::new();
    let ends: Vec<_> = run
        .iter()
        .map(|t| {
            text.push_str(&t.text);
            text.len()
        })
        .collect();
    let norm = normalize(&text);
    let mut keys = vec![String::new(); run.len()];
    // 这个词和前一个词在同一个数里。
    let mut joined = vec![false; run.len()];
    // 前一个在数里的字：第几个数、哪个词。
    let mut last: Option<(usize, usize)> = None;
    let chars: Vec<char> = norm.text.chars().collect();
    // 第几个词从归一化后的哪个字起。
    let first = |word: usize| {
        let from = word.checked_sub(1).map_or(0, |w| ends[w]);
        norm.map.partition_point(|m| m.original.start < from)
    };
    for (i, (m, part)) in norm.map.iter().zip(parts(&text, &norm)).enumerate() {
        let owner = ends.partition_point(|end| *end <= m.original.start);
        if let Some(part) = part {
            match last {
                Some((number, from)) if number == part.number => {
                    joined[from + 1..=owner].fill(true)
                }
                // 「3，5」不是 35
                Some((_, from)) if from == owner => keys[owner].push(' '),
                _ => {}
            }
            last = Some((part.number, owner));
            keys[owner].push_str(&part.text);
        } else if let Some(piece) = spell(&chars, first(owner)..first(owner + 1), i) {
            last = last.filter(|_| !chars[i].is_alphanumeric());
            keys[owner].push_str(&piece);
        } else if chars[i] == ' '
            && i > first(owner)
            && latin(chars[i - 1])
            && chars.get(i + 1).is_some_and(|c| latin(*c))
            && i + 1 < first(owner + 1)
        {
            // 一个词里写着空格的英文（「now here」）不是「nowhere」
            keys[owner].push(' ');
        }
    }
    // 单独成词的标点跟着前面的数走。
    for i in 1..run.len() {
        joined[i] |= keys[i].is_empty()
            && !run[i].text.trim().is_empty()
            && (joined[i - 1] || keys[i - 1].ends_with(|c: char| c.is_ascii_digit()));
    }
    let mut groups = vec![];
    let mut from = 0;
    for to in 1..=run.len() {
        if joined.get(to) != Some(&true) {
            groups.push(Group {
                key: keys[from..to].concat(),
                tokens: &run[from..to],
            });
            from = to;
        }
    }
    groups
}

/// 靠空格分词的字母。
fn latin(c: char) -> bool {
    c.is_alphabetic() && c < '\u{250}'
}

fn blank(token: &Token) -> bool {
    token.spaced || token.text.ends_with(char::is_whitespace)
}

/// 一组词写出来的样子，接字用的空格也写上。
fn written(tokens: &[Token]) -> String {
    tokens
        .iter()
        .flat_map(|t| [t.text.as_str(), if t.spaced { " " } else { "" }])
        .collect()
}

/// 把末尾的标点换成 `other` 末尾的：「3.」照「三。」写成「3。」。
fn repunctuate(token: &mut Token, other: &str) {
    let body = |text: &str| {
        text.trim_end_matches(|c: char| !c.is_alphanumeric() && !closes(c))
            .len()
    };
    let tail = &other[body(other)..];
    if !tail.is_empty() {
        token.text.truncate(body(&token.text));
        token.text.push_str(tail);
    }
}

/// 刚放进去的一组。`other` 是对上的那一片怎么写的。
struct Placed {
    is_left: bool,
    text: String,
    other: Option<String>,
}

/// 重叠区里先对齐：文字一样、时间差 0.2 秒以内的只留一份。没对上的两边都留，每处先前一片、后后一片：
/// 按时间归一边会两边都丢（同一个字两片的时间恰好落在切点两侧），这样真实的字一个都不会少。
pub(super) fn words(left: &mut Vec<Token>, right: &mut Vec<Token>, cut: Frame) {
    let tolerance = 200 * FRAMES_PER_MS;
    // 一片的时间能差 0.3 秒；左边不能到 1 秒，那以前的段可能已经给出去了。
    let reach = SECOND / 2 + 300 * FRAMES_PER_MS;
    let low = cut.saturating_sub(reach);
    let high = cut + reach;
    let a = left
        .iter()
        .rposition(|t| t.start < low)
        .map_or(0, |i| i + 1);
    let b = right
        .iter()
        .position(|t| t.start > high)
        .unwrap_or(right.len());
    let l = left.split_off(a);
    let r: Vec<_> = right.drain(..b).collect();
    // 没有逐字时间的整句，盖住的那几个字对不出来。
    let across = left.last_mut().filter(|t| !t.timed && t.end > low);
    let coarse = !r.is_empty()
        && (across.is_some() || !l.is_empty() && l.iter().chain(&r).any(|t| !t.timed));
    if coarse && let Some(token) = across {
        token.seam = true;
    }
    let (l, r) = (groups(&l), groups(&r));
    // 接缝处本来就在重复，或者时间是整句的：哪个对哪个说不准，一个都不去。
    let unsure = coarse || repeated(&keys(&l)) || repeated(&keys(&r));
    let pairs = if unsure {
        vec![]
    } else {
        aligned(&l, &r, tolerance)
    };
    // 两边都有没对上的同一个字，可能是同一声，也标。
    let lone_l: Vec<_> = (0..l.len())
        .filter(|i| pairs.iter().all(|p| !p.0.contains(i)))
        .map(|i| &l[i].key)
        .collect();
    let lone_r: Vec<_> = (0..r.len())
        .filter(|j| pairs.iter().all(|p| !p.1.contains(j)))
        .map(|j| &r[j].key)
        .collect();
    let mut placed = left.last().map(|t| Placed {
        is_left: true,
        text: written(slice::from_ref(t)),
        other: None,
    });
    let mut push = |tokens: Vec<Token>, is_left: bool, other: Option<String>, clash: bool| {
        let text = written(&tokens);
        if let Some(prev) = placed.as_ref().filter(|p| p.is_left != is_left)
            && let Some(last) = left.last_mut()
        {
            // 换了一片，前后两组里有对上的：在听到两组的那一片里分得开，接起来也要分开。
            let apart_there = match (&prev.other, &other) {
                (Some(before), _) => !fuses(before, &text),
                (None, Some(after)) => !fuses(&prev.text, after),
                (None, None) => false,
            };
            if apart_there && fuses(&prev.text, &text) {
                if let Some(before) = &prev.other {
                    repunctuate(last, before);
                }
                last.spaced = fuses(&last.text, &text);
            } else if apart(
                &last.text,
                &text,
                clash && last.start.abs_diff(tokens[0].start) <= tolerance,
            ) {
                last.spaced = true;
            }
        }
        placed = Some(Placed {
            is_left,
            text,
            other,
        });
        left.extend(tokens);
    };
    let (mut i, mut j) = (0, 0);
    let end = (l.len()..l.len(), r.len()..r.len());
    for (a, b) in pairs.iter().cloned().chain([end]) {
        let clash = i < a.start && j < b.start;
        for (run, is_left) in [(&l[i..a.start], true), (&r[j..b.start], false)] {
            for group in run {
                let lone = lone_l.contains(&&group.key) && lone_r.contains(&&group.key);
                let mut tokens = group.tokens.to_vec();
                for token in &mut tokens {
                    token.seam |= unsure || clash || lone;
                }
                push(tokens, is_left, None, clash);
            }
        }
        (i, j) = (a.end, b.end);
        if !a.is_empty() {
            let tokens = |run: &[Group]| run.iter().flat_map(|g| g.tokens).cloned().collect();
            let (a, b): (Vec<Token>, Vec<Token>) = (tokens(&l[a]), tokens(&r[b]));
            let is_left = a[0].start / 2 + b[0].start / 2 < cut;
            let seam = a.iter().chain(&b).any(|t| t.seam);
            let spaced = [&a, &b].iter().any(|t| t.last().is_some_and(blank));
            let (mut tokens, other) = if is_left { (a, b) } else { (b, a) };
            // 哪边后面有空格就留着：「3. 」「5」是两个数，不能连成 3.5。
            if let Some(last) = tokens.last_mut() {
                last.spaced |= !blank(last) && spaced;
            }
            for token in &mut tokens {
                token.seam = seam;
            }
            push(tokens, is_left, Some(written(&other)), false);
        }
    }
    for token in right.drain(..) {
        push(vec![token], false, None, false);
    }
}

/// 连着的几组拼起来，和里面每一组从第几个字节起。两个数之间隔开：「3、」「5」不是「35」；
/// 原文写着空格的英文词也隔开：「now 」「here」不是「nowhere」。
fn spelled(run: &[Group]) -> (String, Vec<usize>) {
    let mut text = String::new();
    let mut spaced = false;
    let starts = run
        .iter()
        .map(|g| {
            let number = |c: Option<char>| c.is_some_and(|c| !c.is_alphabetic());
            let word = |c: Option<char>| c.is_some_and(latin);
            let (before, after) = (text.chars().next_back(), g.key.chars().next());
            spaced |= g.tokens[0].text.starts_with(char::is_whitespace);
            if number(before) && number(after) || spaced && word(before) && word(after) {
                text.push(' ');
            }
            text.push_str(&g.key);
            spaced = g.tokens.last().is_some_and(blank);
            text.len() - g.key.len()
        })
        .collect();
    (text, starts)
}

/// 两截是不是同一声：文字一样、起点差在 `tolerance` 内，差多少。一边几组对另一边几组的，只认拆法不同、
/// 没有哪一刀切在同一处的（切得一样的本来就能一组对一组），每一刀也要落在对面那一组的时间里。
fn same(l: &[Group], r: &[Group], tolerance: Frame) -> Option<Frame> {
    let first = |g: &Group| g.tokens[0].start;
    let speaker = l[0].tokens[0].speaker;
    let whole = |g: &Group| !g.key.is_empty() && g.tokens[0].speaker == speaker;
    let apart = first(&l[0]).abs_diff(first(&r[0]));
    if apart > tolerance || !l.iter().chain(r).all(whole) {
        return None;
    }
    let ((a, a_starts), (b, b_starts)) = (spelled(l), spelled(r));
    let inside = |run: &[Group], starts: &[usize], other: &[Group], cuts: &[usize]| {
        run.iter().zip(starts).skip(1).all(|(group, start)| {
            let at = cuts.partition_point(|c| c <= start) - 1;
            let end = other[at].tokens.last().map_or(0, |t| t.end);
            cuts[at] != *start && first(group) <= end + tolerance
        })
    };
    (a == b && inside(l, &a_starts, r, &b_starts) && inside(r, &b_starts, l, &a_starts))
        .then_some(apart)
}

/// 对上的一处：前一片第几组到第几组、后一片第几组到第几组。
type Pair = (Range<usize>, Range<usize>);

/// 顺序对齐，先对上的组最多，再拆得最细，再时间差最小。两边拆词不同的，连着几组对连着几组。
fn aligned(l: &[Group], r: &[Group], tolerance: Frame) -> Vec<Pair> {
    // 一处最多几组。
    const MOST: usize = 3;
    let width = r.len() + 1;
    let mut dp = vec![(0usize, 0usize, 0i64); (l.len() + 1) * width];
    let matched = |dp: &[(usize, usize, i64)], i: usize, j: usize| {
        (i + 1..=l.len().min(i + MOST))
            .flat_map(|a| (j + 1..=r.len().min(j + MOST)).map(move |b| (a, b)))
            .filter_map(|(a, b)| {
                let apart = same(&l[i..a], &r[j..b], tolerance)?;
                let (groups, pairs, error) = dp[a * width + b];
                let score = (groups + a - i + b - j, pairs + 1, error - apart as i64);
                Some((score, (i..a, j..b)))
            })
            .max_by_key(|(score, _)| *score)
    };
    for i in (0..l.len()).rev() {
        for j in (0..r.len()).rev() {
            let skip = dp[(i + 1) * width + j].max(dp[i * width + j + 1]);
            dp[i * width + j] = matched(&dp, i, j).map_or(skip, |m| m.0.max(skip));
        }
    }
    let mut pairs = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < l.len() && j < r.len() {
        let best = dp[i * width + j];
        if let Some((_, pair)) = matched(&dp, i, j).filter(|m| m.0 == best) {
            (i, j) = (pair.0.end, pair.1.end);
            pairs.push(pair);
        } else if dp[(i + 1) * width + j] == best {
            i += 1;
        } else {
            j += 1;
        }
    }
    pairs
}

/// 前一片末尾的空格修掉了，和后一片的字接上时要不要补。
/// `clash` 是同一时刻两边认得不一样、都留着的：「3.」和「3.5」不能连成一个。
fn apart(before: &str, after: &str, clash: bool) -> bool {
    let (Some(a), Some(b)) = (before.chars().next_back(), after.chars().next()) else {
        return false;
    };
    let number = !clash && b.is_ascii_digit() && matches!(a, '.' | ',' | ':');
    !wide(a)
        && !wide(b)
        && (b.is_alphanumeric() || opens(b) || clash && b == '.')
        && (a.is_alphanumeric() || closes(a) || matches!(a, '.' | ',' | ':' | ';' | '!' | '?'))
        && !number
}

fn keys<'a>(groups: &'a [Group]) -> Vec<&'a str> {
    groups.iter().map(|g| g.key.as_str()).collect()
}

fn repeated(keys: &[&str]) -> bool {
    (1..=keys.len() / 2).any(|n| {
        keys.windows(n * 2)
            .any(|w| w[..n].iter().all(|k| !k.is_empty()) && w[..n] == w[n..])
    })
}

fn han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{323af}')
}

/// 对齐用的一个单元：汉字逐字，英文按词，一个数连同里面的符号算一个。
struct Unit {
    key: String,
    /// 在原文里到哪为止。
    end: usize,
    /// 不算数字后面的百分号一类：`key` 有多长、原文到哪。
    core: (usize, usize),
    /// 抵几个词：3.5 照旧算两个。
    words: usize,
    han: bool,
}

fn units(text: &str) -> Vec<Unit> {
    let norm = normalize(text);
    let mut result: Vec<Unit> = Vec::new();
    let mut in_word = false;
    let mut number = None;
    // 这个数里上一个数字以后有没有隔着符号。
    let mut broken = false;
    let chars: Vec<char> = norm.text.chars().collect();
    for (i, (m, part)) in norm.map.iter().zip(parts(text, &norm)).enumerate() {
        let ch = chars[i];
        let end = m.original.end;
        let digit = ch.is_ascii_digit();
        let (piece, joins) = match &part {
            Some(part) => {
                let same = number == Some(part.number);
                broken &= same;
                (part.text.clone(), same || in_word && digit)
            }
            None if ch.is_alphanumeric() => (
                spell(&chars, i..i + 1, i).unwrap_or_default(),
                in_word && !han(ch),
            ),
            None => {
                in_word &= ch == '\'';
                continue;
            }
        };
        number = part.map(|p| p.number);
        if !joins {
            result.push(Unit {
                key: String::new(),
                end,
                core: (0, end),
                words: 1,
                han: han(ch),
            });
        }
        let unit = result.last_mut().expect("刚放进去");
        unit.key.push_str(&piece);
        unit.end = end;
        if ch.is_alphanumeric() {
            unit.words += usize::from(digit && broken);
            broken = false;
            unit.core = (unit.key.len(), end);
        } else {
            // 开头的正负号、货币符号不算隔着
            broken = unit.core.0 > 0;
        }
        in_word = ch.is_alphanumeric() && !han(ch);
    }
    result
}

pub(super) fn text(original_left: &str, left: &mut Segment, right: &mut Segment) {
    if original_left.trim().is_empty() || right.text.trim().is_empty() {
        return;
    }
    let l = units(original_left);
    let r = units(&right.text);
    // 前一片正好停在数字上，后一片多个百分号：是没听完，补给它。
    let open = left.text.ends_with(char::is_alphanumeric);
    let completes = |a: &Unit, b: &Unit| {
        open && a.core.0 == a.key.len() && b.core.0 < b.key.len() && b.key[..b.core.0] == a.key
    };
    let mut lengths = (1..=l.len().min(r.len())).filter(|&n| {
        let tail = &l[l.len() - n..];
        let same =
            |(i, (a, b)): (usize, (&Unit, &Unit))| a.key == b.key || i + 1 == n && completes(a, b);
        tail.iter().zip(&r[..n]).enumerate().all(same)
    });
    // 对得上的长度不止一种，就说不准重复到哪。
    let only = lengths.next().filter(|_| lengths.next().is_none());
    // 一秒内最多约 8 个汉字或 4 个英文词，中英混说按比例计。
    let matched = only.filter(|&n| {
        let tail = &l[l.len() - n..];
        let han = tail.iter().filter(|v| v.han).count();
        let english: usize = tail.iter().filter(|v| !v.han).map(|v| v.words).sum();
        han + english * 2 <= 8
            && (han >= 3 || english >= 2)
            && !repeated(&tail.iter().map(|v| v.key.as_str()).collect::<Vec<_>>())
    });
    if let Some(n) = matched {
        let unit = &r[n - 1];
        if l[l.len() - 1].key != unit.key {
            left.text.push_str(&right.text[unit.core.1..unit.end]);
        }
        // 只去掉重复的字：后面的负号、货币符号、空格是下文的。
        right.text.drain(..unit.end);
        if r.len() == n {
            // 只剩标点的不成一段，前一片没写的补给它。
            if open {
                left.text.push_str(&right.text);
            }
            right.text.clear();
        }
    } else {
        left.seam = true;
        right.seam = true;
    }
}
