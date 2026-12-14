//! 先找相同的段，再在间隙里用 compare 的门槛配对；段内用同一个 Myers 求差。

use std::collections::BTreeMap;

use engine_core::Cancel;

use super::snapshot::{Block, Glyph};
use super::{Kind, Span, TextChange};
use crate::Result;
use crate::compare::diff::{MAX_D, Op, diff, replace_all};
use crate::compare::{PAIR_CELLS, pair_by, paragraph_score, word_char};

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

pub(super) fn align(a: &[Block], b: &[Block], cancel: &Cancel) -> Result<Vec<(usize, usize)>> {
    let keys_a = block_keys(a);
    let keys_b = block_keys(b);
    let ops = diff(&keys_a, &keys_b, MAX_D).unwrap_or_default();
    let mut pairs = Vec::new();
    let (mut i, mut j) = (0, 0);
    for (next_i, next_j) in ops
        .into_iter()
        .filter_map(|op| match op {
            Op::Same(i, j) => Some((i, j)),
            _ => None,
        })
        .chain([(a.len(), b.len())])
    {
        cancel.check()?;
        pairs.extend(
            pair_gap(next_i - i, next_j - j, |p, q| {
                let (x, y) = (&a[i + p], &b[j + q]);
                (x.zone() == y.zone())
                    .then(|| paragraph_score(&x.text, &y.text))
                    .flatten()
            })
            .into_iter()
            .map(|(p, q)| (p + i, q + j)),
        );
        if next_i < a.len() {
            pairs.push((next_i, next_j));
        }
        (i, j) = (next_i + 1, next_j + 1);
    }
    Ok(pairs)
}

/// 一块没对上的段配对。块太大（超过 compare 的封顶）时 compare 整块不配，读回另有后备：
/// 前后两头按位置配过门槛的，中间剩下的够小再交 compare 配，两边段数相等就按位置配。
fn pair_gap(
    n: usize,
    m: usize,
    score: impl Fn(usize, usize) -> Option<f64>,
) -> Vec<(usize, usize)> {
    if n.saturating_mul(m) <= PAIR_CELLS {
        return pair_by(n, m, score);
    }
    let mut head = 0;
    while head < n.min(m) && score(head, head).is_some() {
        head += 1;
    }
    let mut tail = 0;
    while tail < (n - head).min(m - head) && score(n - 1 - tail, m - 1 - tail).is_some() {
        tail += 1;
    }
    let mut out: Vec<_> = (0..head).map(|k| (k, k)).collect();
    let (rest_n, rest_m) = (n - head - tail, m - head - tail);
    if rest_n.saturating_mul(rest_m) <= PAIR_CELLS {
        out.extend(
            pair_by(rest_n, rest_m, |p, q| score(head + p, head + q))
                .into_iter()
                .map(|(p, q)| (head + p, head + q)),
        );
    } else if rest_n == rest_m {
        out.extend(
            (head..head + rest_n)
                .filter(|&k| score(k, k).is_some())
                .map(|k| (k, k)),
        );
    }
    out.extend((0..tail).rev().map(|k| (n - 1 - k, m - 1 - k)));
    out
}

pub(super) fn align_chars(a: &[Glyph], b: &[Glyph]) -> impl Iterator<Item = (usize, usize)> {
    let a: Vec<_> = a.iter().map(|g| g.ch).collect();
    let b: Vec<_> = b.iter().map(|g| g.ch).collect();
    diff(&a, &b, MAX_D)
        .into_iter()
        .flatten()
        .filter_map(|op| match op {
            Op::Same(i, j) => Some((i, j)),
            _ => None,
        })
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

fn spans(before: &str, after: &str) -> Vec<Span> {
    let (a, b) = (tokens(before), tokens(after));
    let ops = diff(&a, &b, MAX_D).unwrap_or_else(|| replace_all(a.len(), b.len()));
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
    spans
}

fn object_note(old: Option<&Block>, new: Option<&Block>) -> Option<String> {
    let a = old.map_or(&[][..], |p| p.objects.as_slice());
    let b = new.map_or(&[][..], |p| p.objects.as_slice());
    let keys_a: Vec<_> = a.iter().map(|o| o.key.as_str()).collect();
    let keys_b: Vec<_> = b.iter().map(|o| o.key.as_str()).collect();
    let ops = diff(&keys_a, &keys_b, MAX_D).unwrap_or_else(|| replace_all(a.len(), b.len()));
    let mut added = BTreeMap::<_, usize>::new();
    let mut deleted = BTreeMap::<_, usize>::new();
    for op in ops {
        match op {
            Op::Del(i) => *deleted.entry(a[i].what).or_default() += 1,
            Op::Ins(j) => *added.entry(b[j].what).or_default() += 1,
            Op::Same(..) => {}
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
    if parts.is_empty()
        && a.iter().zip(b).any(|(x, y)| x.at != y.at)
        && old.map(|p| &p.text) == new.map(|p| &p.text)
    {
        parts.push("段内对象的位置变了".into());
    }
    (!parts.is_empty()).then(|| parts.join("、"))
}

pub(super) fn changed(old: &Block, new: &Block) -> Option<TextChange> {
    let note = object_note(Some(old), Some(new)).or_else(|| {
        let swapped = old.objects.len() == new.objects.len()
            && old
                .objects
                .iter()
                .zip(&new.objects)
                .any(|(x, y)| x.key == y.key && x.image != y.image);
        swapped.then(|| "换了图片".to_string())
    });
    if old.text == new.text && note.is_none() {
        return None;
    }
    Some(TextChange {
        kind: Kind::Changed,
        para: Some(new.place.number),
        old_para: Some(old.place.number),
        container: new.place.container.clone(),
        label: new.place.label.clone(),
        style: new.style.clone(),
        before: old.text.clone(),
        after: new.text.clone(),
        spans: spans(&old.text, &new.text),
        revisions: new.place.revisions.clone(),
        note,
    })
}

pub(super) fn added(new: &Block) -> TextChange {
    TextChange {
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
        note: object_note(None, Some(new)),
    }
}

pub(super) fn deleted(old: &Block, before: usize) -> TextChange {
    TextChange {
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
        note: object_note(Some(old), None),
    }
}
