use super::{FRAMES_PER_MS, Frame, SECOND, Segment, Token};
use engine_core::find::normalize;

fn key(text: &str) -> String {
    normalize(text)
        .text
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// 在重叠区做顺序对齐，先最大化匹配数，再最小化时间误差。
pub(super) fn words(left: &mut Vec<Token>, right: &mut Vec<Token>, cut: Frame) {
    let tolerance = 200 * FRAMES_PER_MS;
    let low = cut.saturating_sub(SECOND / 2 + tolerance);
    let high = cut + SECOND / 2 + tolerance;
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
    let lk: Vec<_> = l.iter().map(|t| key(&t.text)).collect();
    let rk: Vec<_> = r.iter().map(|t| key(&t.text)).collect();
    let width = r.len() + 1;
    let mut dp = vec![(0usize, 0i64); (l.len() + 1) * width];
    let compatible = |i: usize, j: usize| {
        !lk[i].is_empty()
            && lk[i] == rk[j]
            && l[i].start.abs_diff(r[j].start) <= tolerance
            && l[i].speaker == r[j].speaker
    };
    for i in (0..l.len()).rev() {
        for j in (0..r.len()).rev() {
            let mut best = dp[(i + 1) * width + j].max(dp[i * width + j + 1]);
            if compatible(i, j) {
                let (n, error) = dp[(i + 1) * width + j + 1];
                best = best.max((n + 1, error - l[i].start.abs_diff(r[j].start) as i64));
            }
            dp[i * width + j] = best;
        }
    }
    let matches = dp[0].0;
    let lkeys: Vec<_> = lk.iter().map(String::as_str).collect();
    let rkeys: Vec<_> = rk.iter().map(String::as_str).collect();
    let repeating = repeated(&lkeys) || repeated(&rkeys);
    // 对上的字仍去重；若未对上的字太多，就全部保留并标切点。
    let ambiguous = matches == 0 || matches * 2 < l.len().max(r.len()) || repeating;
    let (mut i, mut j) = (0, 0);
    while i < l.len() || j < r.len() {
        if !repeating && i < l.len() && j < r.len() && compatible(i, j) {
            let (n, error) = dp[(i + 1) * width + j + 1];
            if dp[i * width + j] == (n + 1, error - l[i].start.abs_diff(r[j].start) as i64) {
                let mut token = if l[i].start / 2 + r[j].start / 2 < cut {
                    l[i].clone()
                } else {
                    r[j].clone()
                };
                token.seam |= ambiguous || l[i].seam || r[j].seam;
                left.push(token);
                i += 1;
                j += 1;
                continue;
            }
        }
        let take_left = j == r.len()
            || (i < l.len()
                && if repeating {
                    l[i].start <= r[j].start
                } else {
                    let down = dp[(i + 1) * width + j];
                    let across = dp[i * width + j + 1];
                    down > across || (down == across && l[i].start <= r[j].start)
                });
        if take_left {
            if ambiguous || l[i].start < cut {
                let mut t = l[i].clone();
                t.seam |= ambiguous;
                left.push(t);
            }
            i += 1;
        } else {
            if ambiguous || r[j].start >= cut {
                let mut t = r[j].clone();
                t.seam |= ambiguous;
                left.push(t);
            }
            j += 1;
        }
    }
    left.append(right);
}

fn repeated(keys: &[&str]) -> bool {
    (1..=keys.len() / 2).any(|n| {
        keys.windows(n * 2)
            .any(|w| !w[..n].contains(&"") && w[..n] == w[n..])
    })
}

fn han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{323af}')
}

// 保留原文位置，汉字逐字、英文按词对齐。
fn units(text: &str) -> Vec<(String, usize, bool)> {
    let norm = normalize(text);
    let mut result: Vec<(String, usize, bool)> = Vec::new();
    let mut in_word = false;
    for (ch, m) in norm.text.chars().zip(norm.map) {
        if !ch.is_alphanumeric() {
            if ch != '\'' {
                in_word = false;
            }
            continue;
        }
        let is_han = han(ch);
        if !is_han && in_word {
            result.last_mut().unwrap().0.push(ch);
        } else {
            result.push((ch.to_string(), m.original.start, is_han));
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
    // 一秒内最多约 8 个汉字或 4 个英文词，中英混说按比例计。
    let matched = (1..=l.len().min(r.len()).min(8)).rev().find(|&n| {
        let tail = &l[l.len() - n..];
        let head = &r[..n];
        let han = tail.iter().filter(|v| v.2).count();
        let english = n - han;
        han + english * 2 <= 8
            && (han >= 3 || english >= 2)
            && tail.iter().zip(head).all(|(a, b)| a.0 == b.0)
            && !repeated(&tail.iter().map(|v| v.0.as_str()).collect::<Vec<_>>())
    });
    if let Some(n) = matched {
        let start = r.get(n).map_or(right.text.len(), |v| v.1);
        right.text.drain(..start);
    } else {
        left.seam = true;
        right.seam = true;
    }
}
