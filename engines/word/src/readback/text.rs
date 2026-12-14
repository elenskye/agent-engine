//! 先找相同的段，再在间隙里用 compare 的门槛配对；段内用同一个 Myers 求差。

use std::collections::BTreeMap;

use engine_core::Cancel;

use super::snapshot::{Block, Glyph};
use super::{Kind, Span, TextChange};
use crate::Result;
use crate::compare::diff::{Op, diff_preserving_edges};
use crate::compare::{PAIR_CELLS, pair_by_checked, paragraph_score, word_char};

type BlockKey<'a> = (u8, &'a str, Vec<(usize, &'a str)>);

fn block_keys(blocks: &[Block]) -> Vec<BlockKey<'_>> {
    blocks
        .iter()
        .map(|p| {
            (
                p.zone(),
                p.text.as_str(),
                p.objects.iter().map(|o| (o.at, o.key.as_str())).collect(),
            )
        })
        .collect()
}

pub(super) fn align(
    a: &[Block],
    b: &[Block],
    cancel: &Cancel,
    warnings: &mut Vec<String>,
) -> Result<Vec<(usize, usize)>> {
    let keys_a = block_keys(a);
    let keys_b = block_keys(b);
    let mut pairs = Vec::new();
    let (mut i, mut j) = (0, 0);
    for (next_i, next_j) in diff_preserving_edges(&keys_a, &keys_b, cancel)?
        .into_iter()
        .filter_map(|op| match op {
            Op::Same(i, j) => Some((i, j)),
            _ => None,
        })
        .chain([(a.len(), b.len())])
    {
        cancel.check()?;
        let (n, m) = (next_i - i, next_j - j);
        let (gap, unreliable) = pair_gap(
            n,
            m,
            |p, q| {
                let (x, y) = (&a[i + p], &b[j + q]);
                if x.zone() != y.zone() {
                    return None;
                }
                let score = paragraph_score(&x.text, &y.text)?;
                // 字重合度相同时，保留同一位置的文字更多的一对优先。
                if n.saturating_mul(m) > PAIR_CELLS {
                    let positional = x
                        .text
                        .chars()
                        .zip(y.text.chars())
                        .filter(|(x, y)| x == y)
                        .count();
                    let len = x.text.chars().count().max(y.text.chars().count()).max(1);
                    return Some(score + 0.01 * positional as f64 / len as f64);
                }
                Some(score)
            },
            cancel,
        )?;
        if unreliable {
            warnings.push(format!(
                "对齐不可靠：原样副本「{}」至「{}」，站主稿「{}」至「{}」。",
                a[i].place.label,
                a[next_i - 1].place.label,
                b[j].place.label,
                b[next_j - 1].place.label
            ));
        }
        pairs.extend(gap.into_iter().map(|(p, q)| (p + i, q + j)));
        if next_i < a.len() {
            pairs.push((next_i, next_j));
        }
        (i, j) = (next_i + 1, next_j + 1);
    }
    Ok(pairs)
}

/// 小间隙走比较工具的完整矩阵（平分顺序：配对、删、加）。大间隙在带内求从左上到右下的最高总分：
/// 带围着主对角线开，`j − i` 落在 `[min(0, m−n) − B, max(0, m−n) + B]`，整块插入、删除多少段都在带内。
/// 带宽乘段数超过预算时退回按比例的窄带，并标「对齐不可靠」。
fn pair_gap(
    n: usize,
    m: usize,
    score: impl Fn(usize, usize) -> Option<f64>,
    cancel: &Cancel,
) -> Result<(Vec<(usize, usize)>, bool)> {
    if n == 0 || m == 0 {
        return Ok((Vec::new(), false));
    }
    if n.saturating_mul(m) <= PAIR_CELLS {
        return Ok((pair_by_checked(n, m, score, cancel)?, false));
    }
    const BAND: usize = 16;
    const BUDGET: usize = 1_000_000;
    const EPSILON: f64 = 1e-9;
    const PAIR: u8 = 1;
    const DELETE: u8 = 2;
    const INSERT: u8 = 4;
    let (below, above) = (n.saturating_sub(m) + BAND, m.saturating_sub(n) + BAND);
    let diagonal = n.saturating_mul(below + above + 1) <= BUDGET;
    let bounds = |i: usize| {
        if diagonal {
            (i.saturating_sub(below), m.min(i.saturating_add(above)))
        } else {
            let center = (i as u128 * m as u128 / n as u128) as usize;
            (
                center.saturating_sub(BAND),
                m.min(center.saturating_add(BAND)),
            )
        }
    };
    let mut steps = Vec::with_capacity(n + 1);
    let (mut next_lo, mut next) = (0, Vec::new());
    for i in (0..=n).rev() {
        cancel.check()?;
        let (lo, hi) = bounds(i);
        let mut current = vec![f64::NEG_INFINITY; hi - lo + 1];
        let mut row = vec![0; current.len()];
        let down = |j: usize| {
            j.checked_sub(next_lo)
                .and_then(|k| next.get(k))
                .copied()
                .unwrap_or(f64::NEG_INFINITY)
        };
        for j in (lo..=hi).rev() {
            let k = j - lo;
            if (i, j) == (n, m) {
                current[k] = 0.0;
                continue;
            }
            let right = current.get(k + 1).copied().unwrap_or(f64::NEG_INFINITY);
            let matched = if i < n && j < m && down(j + 1).is_finite() {
                score(i, j).map_or(f64::NEG_INFINITY, |s| s + down(j + 1))
            } else {
                f64::NEG_INFINITY
            };
            let below = down(j);
            let best = right.max(below).max(matched);
            current[k] = best;
            if best.is_finite() {
                row[k] = (u8::from((matched - best).abs() < EPSILON) * PAIR)
                    | (u8::from((below - best).abs() < EPSILON) * DELETE)
                    | (u8::from((right - best).abs() < EPSILON) * INSERT);
            }
        }
        steps.push(row);
        (next_lo, next) = (lo, current);
    }
    let mut out = Vec::new();
    let mut unreliable = !diagonal;
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        let (lo, hi) = bounds(i);
        let step = steps[n - i][j - lo];
        if step == 0 {
            return Ok((out, true));
        }
        if (lo > 0 && j == lo) || (hi < m && j == hi) {
            unreliable = true;
        }
        if step & PAIR != 0 {
            unreliable |= step != PAIR;
            out.push((i, j));
            i += 1;
            j += 1;
        } else if step & DELETE != 0 {
            i += 1;
        } else {
            j += 1;
        }
    }
    unreliable |= out.len() * 2 < n.min(m);
    Ok((out, unreliable))
}

/// 段内位置换到另一版的坐标。`pairs` 是 [`align_chars`] 对上的字（按先后）。
/// 起点：这个字对上了取它的新位置，否则取前一个对上的字之后。
pub(super) fn map_start(pairs: &[(usize, usize)], at: usize) -> usize {
    let k = pairs.partition_point(|&(i, _)| i < at);
    match pairs.get(k) {
        Some(&(i, j)) if i == at => j,
        _ => k.checked_sub(1).map_or(0, |k| pairs[k].1 + 1),
    }
}

/// 终点（不含）：前一个字对上了取它的新位置之后，否则同起点。
pub(super) fn map_end(pairs: &[(usize, usize)], at: usize) -> usize {
    if let Some(before) = at.checked_sub(1) {
        let k = pairs.partition_point(|&(i, _)| i < before);
        if let Some(&(i, j)) = pairs.get(k)
            && i == before
        {
            return j + 1;
        }
    }
    map_start(pairs, at)
}

/// 显示尺寸（EMU）超过 1 磅且超过较大一边的 2% 才算改了。Word 另存会取整到整磅（实测最多差 0.65 磅）。
fn size_changed(a: Option<i64>, b: Option<i64>) -> bool {
    const POINT: i64 = 12_700;
    match (a, b) {
        (Some(x), Some(y)) => {
            let d = (x - y).abs();
            d > POINT && d as f64 > 0.02 * x.abs().max(y.abs()) as f64
        }
        (None, None) => false,
        _ => true,
    }
}

/// 裁切（十万分之一）任一边超过 2% 才算改了
fn crop_changed(a: [i64; 4], b: [i64; 4]) -> bool {
    a.iter().zip(b).any(|(x, y)| (x - y).abs() > 2_000)
}

pub(super) fn align_chars(
    a: &[Glyph],
    b: &[Glyph],
    cancel: &Cancel,
) -> Result<impl Iterator<Item = (usize, usize)>> {
    let a: Vec<_> = a.iter().map(|g| g.ch).collect();
    let b: Vec<_> = b.iter().map(|g| g.ch).collect();
    Ok(diff_preserving_edges(&a, &b, cancel)?
        .into_iter()
        .filter_map(|op| match op {
            Op::Same(i, j) => Some((i, j)),
            _ => None,
        }))
}

fn tokens(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut word = text.chars().next().is_some_and(word_char);
    for (i, ch) in text.char_indices().skip(1) {
        let w = word_char(ch);
        if !(w && word) {
            out.push(&text[start..i]);
            start = i;
        }
        word = w;
    }
    if !text.is_empty() {
        out.push(&text[start..]);
    }
    out
}

fn spans(before: &str, after: &str, cancel: &Cancel) -> Result<Vec<Span>> {
    let (a, b) = (tokens(before), tokens(after));
    let ops = diff_preserving_edges(&a, &b, cancel)?;
    let mut spans = Vec::new();
    let mut at = 0;
    let mut change = None;
    for op in ops {
        match op {
            Op::Same(i, _) => {
                if let Some(c) = change.take() {
                    spans.push(c);
                }
                at += a[i].chars().count();
            }
            Op::Del(i) => {
                let c = change.get_or_insert_with(|| Span {
                    at,
                    before: String::new(),
                    after: String::new(),
                });
                c.before.push_str(a[i]);
                at += a[i].chars().count();
            }
            Op::Ins(j) => {
                let c = change.get_or_insert_with(|| Span {
                    at,
                    before: String::new(),
                    after: String::new(),
                });
                c.after.push_str(b[j]);
            }
        }
    }
    spans.extend(change);
    Ok(spans)
}

pub(super) fn object_note(
    old: Option<&Block>,
    new: Option<&Block>,
    cancel: &Cancel,
) -> Result<Option<String>> {
    let a = old.map_or(&[][..], |p| p.objects.as_slice());
    let b = new.map_or(&[][..], |p| p.objects.as_slice());
    let keys_a: Vec<_> = a.iter().map(|o| o.key.as_str()).collect();
    let keys_b: Vec<_> = b.iter().map(|o| o.key.as_str()).collect();
    let ops = diff_preserving_edges(&keys_a, &keys_b, cancel)?;
    let mut added = BTreeMap::<_, usize>::new();
    let (mut image, mut size, mut crop, mut moved) = (false, false, false, false);
    let mut deleted = BTreeMap::<_, usize>::new();
    for op in ops {
        match op {
            Op::Del(i) => *deleted.entry(a[i].what).or_default() += 1,
            Op::Ins(j) => *added.entry(b[j].what).or_default() += 1,
            Op::Same(i, j) => {
                let (x, y) = (&a[i], &b[j]);
                moved |= x.at != y.at;
                image |= x.image != y.image;
                let (sx, sy) = (
                    x.geometry.map_or([None; 2], |g| g.0),
                    y.geometry.map_or([None; 2], |g| g.0),
                );
                size |= size_changed(sx[0], sy[0]) || size_changed(sx[1], sy[1]);
                crop |= crop_changed(
                    x.geometry.map_or([0; 4], |g| g.1),
                    y.geometry.map_or([0; 4], |g| g.1),
                );
            }
        }
    }
    let mut parts = Vec::new();
    for (verb, objects) in [("增加", added), ("删去", deleted)] {
        parts.extend(
            objects
                .into_iter()
                .map(|(what, n)| format!("{verb} {n} 处{what}")),
        );
    }
    if parts.is_empty() && moved && old.map(|p| &p.text) == new.map(|p| &p.text) {
        parts.push("段内对象的位置变了".into());
    }
    for (changed, note) in [
        (image, "换了图片"),
        (size, "图片显示尺寸变了"),
        (crop, "图片裁切变了"),
    ] {
        if changed {
            parts.push(note.into());
        }
    }
    Ok((!parts.is_empty()).then(|| parts.join("、")))
}

pub(super) fn changed(old: &Block, new: &Block, cancel: &Cancel) -> Result<Option<TextChange>> {
    let mut notes: Vec<_> = object_note(Some(old), Some(new), cancel)?
        .into_iter()
        .collect();
    let links_moved = if old.links.is_empty() && new.links.is_empty() {
        false
    } else if old.links.len() != new.links.len() {
        true
    } else {
        // 链接的字符范围换到站主稿的坐标再比：链接前面改了字不算链接变了
        let pairs: Vec<_> = align_chars(&old.glyphs, &new.glyphs, cancel)?.collect();
        old.links
            .iter()
            .zip(&new.links)
            .any(|(([s, e], _), ([t, f], _))| {
                [map_start(&pairs, *s), map_end(&pairs, *e)] != [*t, *f]
            })
    };
    for (changed, label) in [
        (
            old.breaks
                .iter()
                .map(|(_, kind)| kind)
                .ne(new.breaks.iter().map(|(_, kind)| kind))
                || (old.text == new.text && old.breaks != new.breaks),
            "断行类型或位置变了",
        ),
        (links_moved, "超链接字符范围变了"),
    ] {
        if changed {
            notes.push(label.into());
        }
    }
    let note = (!notes.is_empty()).then(|| notes.join("、"));
    if old.text == new.text && note.is_none() {
        return Ok(None);
    }
    Ok(Some(TextChange {
        kind: Kind::Changed,
        para: Some(new.place.number),
        old_para: Some(old.place.number),
        container: new.place.container.clone(),
        label: new.place.label.clone(),
        style: new.style.clone(),
        before: old.text.clone(),
        after: new.text.clone(),
        spans: if old.text == new.text {
            Vec::new()
        } else {
            spans(&old.text, &new.text, cancel)?
        },
        revisions: new.place.revisions.clone(),
        note,
    }))
}

pub(super) fn added(new: &Block, cancel: &Cancel) -> Result<TextChange> {
    Ok(TextChange {
        kind: Kind::Added,
        para: Some(new.place.number),
        old_para: None,
        container: new.place.container.clone(),
        label: new.place.label.clone(),
        style: new.style.clone(),
        before: String::new(),
        after: new.text.clone(),
        spans: Vec::new(),
        revisions: new.place.revisions.clone(),
        note: object_note(None, Some(new), cancel)?,
    })
}

pub(super) fn deleted(old: &Block, before: usize, cancel: &Cancel) -> Result<TextChange> {
    Ok(TextChange {
        kind: Kind::Deleted,
        para: Some(before),
        old_para: Some(old.place.number),
        container: old.place.container.clone(),
        label: format!("{}（在站主稿第 {before} 段前）", old.place.label),
        style: old.style.clone(),
        before: old.text.clone(),
        after: String::new(),
        spans: Vec::new(),
        revisions: Vec::new(),
        note: object_note(Some(old), None, cancel)?,
    })
}
