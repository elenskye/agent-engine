use super::{FRAMES_PER_MS, Frame, SECOND, Segment, Token};
use engine_core::find::{normalize, wide};

/// 紧挨着数字、前面不是英文字母或数字的正负号（3-5、GPT-5 里的不是）：符号不同就是两个数。
fn sign(before: Option<char>, ch: char, after: Option<char>) -> bool {
    matches!(ch, '-' | '+')
        && after.is_some_and(|c| c.is_ascii_digit())
        && before.is_none_or(|c| !c.is_alphanumeric() || wide(c))
}

/// 每个词用来比的字。正负号单独成一个词的，也算进后面那个数里。
fn keys(run: &[Token]) -> Vec<String> {
    let mut keys = vec![String::new(); run.len()];
    let mut text = String::new();
    let ends: Vec<_> = run
        .iter()
        .map(|t| {
            text.push_str(&t.text);
            text.len()
        })
        .collect();
    let norm = normalize(&text);
    let chars: Vec<_> = norm.text.chars().collect();
    let mut signs = vec![];
    let owner = |i: usize| ends.partition_point(|end| *end <= norm.map[i].original.start);
    for (i, &ch) in chars.iter().enumerate() {
        let before = i.checked_sub(1).map(|i| chars[i]);
        if ch.is_alphanumeric() {
            keys[owner(i)].push(ch);
        } else if sign(before, ch, chars.get(i + 1).copied()) {
            keys[owner(i)].push(ch);
            if owner(i) != owner(i + 1) {
                keys[owner(i + 1)].push(ch);
                signs.push([owner(i), owner(i + 1)]);
            }
        }
    }
    // 单独的符号带上后面的数一起比：不然两边各一个「-」会被当成同一声，后面的数就丢了符号。
    for [sign, number] in signs {
        let number = keys[number].clone();
        keys[sign].push_str(&number);
    }
    keys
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
    let (lk, rk) = (keys(&l), keys(&r));
    // 接缝处本来就在重复，或者时间是整句的：哪个对哪个说不准，一个都不去。
    let unsure = coarse || repeated(&lk) || repeated(&rk);
    let pairs = if unsure {
        vec![]
    } else {
        aligned(&l, &r, &lk, &rk, tolerance)
    };
    // 两边都有没对上的同一个字，可能是同一声，也标。
    let lone_l: Vec<_> = (0..l.len())
        .filter(|i| pairs.iter().all(|p| p.0 != *i))
        .map(|i| &lk[i])
        .collect();
    let lone_r: Vec<_> = (0..r.len())
        .filter(|j| pairs.iter().all(|p| p.1 != *j))
        .map(|j| &rk[j])
        .collect();
    let mut from_left = true;
    let mut push = |token: Token, is_left: bool| {
        if from_left != is_left
            && let Some(last) = left.last_mut()
            && apart(&last.text, &token.text)
        {
            last.text.push(' ');
        }
        from_left = is_left;
        left.push(token);
    };
    let (mut i, mut j) = (0, 0);
    for (a, b) in pairs.iter().copied().chain([(l.len(), r.len())]) {
        let doubtful = unsure || i < a && j < b;
        for (run, keys, is_left) in [(&l[i..a], &lk[i..a], true), (&r[j..b], &rk[j..b], false)] {
            for (token, key) in run.iter().zip(keys) {
                let mut token = token.clone();
                token.seam |= doubtful || lone_l.contains(&key) && lone_r.contains(&key);
                push(token, is_left);
            }
        }
        if a < l.len() {
            let is_left = l[a].start / 2 + r[b].start / 2 < cut;
            let mut token = if is_left { &l[a] } else { &r[b] }.clone();
            token.seam = l[a].seam || r[b].seam;
            push(token, is_left);
        }
        (i, j) = (a + 1, b + 1);
    }
    for token in right.drain(..) {
        push(token, false);
    }
}

/// 顺序对齐，先对上的最多，再时间差最小。
fn aligned(
    l: &[Token],
    r: &[Token],
    lk: &[String],
    rk: &[String],
    tolerance: Frame,
) -> Vec<(usize, usize)> {
    let width = r.len() + 1;
    let mut dp = vec![(0usize, 0i64); (l.len() + 1) * width];
    let matched = |dp: &[(usize, i64)], i: usize, j: usize| {
        let apart = l[i].start.abs_diff(r[j].start);
        (!lk[i].is_empty() && lk[i] == rk[j] && apart <= tolerance && l[i].speaker == r[j].speaker)
            .then(|| {
                let (n, error) = dp[(i + 1) * width + j + 1];
                (n + 1, error - apart as i64)
            })
    };
    for i in (0..l.len()).rev() {
        for j in (0..r.len()).rev() {
            let skip = dp[(i + 1) * width + j].max(dp[i * width + j + 1]);
            dp[i * width + j] = matched(&dp, i, j).map_or(skip, |m| m.max(skip));
        }
    }
    let mut pairs = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < l.len() && j < r.len() {
        let best = dp[i * width + j];
        if matched(&dp, i, j) == Some(best) {
            pairs.push((i, j));
            (i, j) = (i + 1, j + 1);
        } else if dp[(i + 1) * width + j] == best {
            i += 1;
        } else {
            j += 1;
        }
    }
    pairs
}

/// 前一片末尾的空格修掉了，和后一片的字接上时要不要补。
fn apart(before: &str, after: &str) -> bool {
    let (Some(a), Some(b)) = (before.chars().next_back(), after.chars().next()) else {
        return false;
    };
    let number = b.is_ascii_digit() && matches!(a, '.' | ',' | ':');
    !wide(a)
        && !wide(b)
        && b.is_alphanumeric()
        && (a.is_alphanumeric() || matches!(a, '.' | ',' | ':' | ';' | '!' | '?'))
        && !number
}

fn repeated<S: AsRef<str> + PartialEq>(keys: &[S]) -> bool {
    (1..=keys.len() / 2).any(|n| {
        keys.windows(n * 2)
            .any(|w| w[..n].iter().all(|k| !k.as_ref().is_empty()) && w[..n] == w[n..])
    })
}

fn han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{323af}')
}

// 记下每个单元在原文里到哪为止，汉字逐字、英文按词对齐。
fn units(text: &str) -> Vec<(String, usize, bool)> {
    let norm = normalize(text);
    let mut result: Vec<(String, usize, bool)> = Vec::new();
    let mut in_word = false;
    let mut before = None;
    let mut chars = norm.text.chars().zip(norm.map).peekable();
    while let Some((ch, m)) = chars.next() {
        let previous = before.replace(ch);
        if !ch.is_alphanumeric() {
            if sign(previous, ch, chars.peek().map(|c| c.0)) {
                result.push((ch.to_string(), m.original.end, false));
                in_word = true;
            } else if ch != '\'' {
                in_word = false;
            }
            continue;
        }
        let is_han = han(ch);
        if !is_han && in_word {
            let last = result.last_mut().unwrap();
            last.0.push(ch);
            last.1 = m.original.end;
        } else {
            result.push((ch.to_string(), m.original.end, is_han));
        }
        in_word = !is_han;
    }
    result
}

pub(super) fn text(original_left: &str, left: &mut Segment, right: &mut Segment) {
    if original_left.trim().is_empty() || right.text.trim().is_empty() {
        return;
    }
    let l = units(original_left);
    let r = units(&right.text);
    let mut lengths = (1..=l.len().min(r.len())).filter(|&n| {
        let tail = &l[l.len() - n..];
        tail.iter().zip(&r[..n]).all(|(a, b)| a.0 == b.0)
    });
    // 对得上的长度不止一种，就说不准重复到哪。
    let only = lengths.next().filter(|_| lengths.next().is_none());
    // 一秒内最多约 8 个汉字或 4 个英文词，中英混说按比例计。
    let matched = only.filter(|&n| {
        let tail = &l[l.len() - n..];
        let han = tail.iter().filter(|v| v.2).count();
        let english = n - han;
        han + english * 2 <= 8
            && (han >= 3 || english >= 2)
            && !repeated(&tail.iter().map(|v| v.0.as_str()).collect::<Vec<_>>())
    });
    if let Some(n) = matched {
        // 只去掉重复的字：后面的负号、货币符号、空格是下文的。
        right.text.drain(..r[n - 1].1);
        if r.len() == n {
            // 只剩标点、百分号的不成一段，前一片没写的补给它。
            if left.text.ends_with(char::is_alphanumeric) {
                left.text.push_str(&right.text);
            }
            right.text.clear();
        }
    } else {
        left.seam = true;
        right.seam = true;
    }
}
