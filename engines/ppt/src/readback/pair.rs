//! 双向唯一的证据才配对。
use super::snapshot::Node;
use crate::Result;
use engine_core::Cancel;
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct Pairs {
    pub matched: Vec<(usize, usize)>,
    pub removed: Vec<usize>,
    pub added: Vec<usize>,
    pub ambiguous_old: Vec<usize>,
    pub ambiguous_new: Vec<usize>,
}
fn unique(
    a: &[Node],
    b: &[Node],
    used_a: &mut BTreeSet<usize>,
    used_b: &mut BTreeSet<usize>,
    result: &mut Pairs,
    cancel: &Cancel,
    evidence: impl Fn(&Node, &Node) -> bool,
) -> Result<()> {
    let mut candidates = vec![Vec::new(); a.len()];
    let mut counts = vec![0; b.len()];
    for (i, x) in a.iter().enumerate() {
        cancel.check()?;
        if used_a.contains(&i) {
            continue;
        }
        for (j, y) in b.iter().enumerate() {
            if !used_b.contains(&j) && evidence(x, y) {
                candidates[i].push(j);
                counts[j] += 1;
            }
        }
    }
    for (i, c) in candidates.iter().enumerate() {
        if let [j] = c.as_slice()
            && counts[*j] == 1
        {
            used_a.insert(i);
            used_b.insert(*j);
            result.matched.push((i, *j));
        }
    }
    Ok(())
}
fn identity(a: &Node, b: &Node) -> bool {
    a.creation.is_some() && a.creation == b.creation
}
fn conflict(a: &Node, b: &Node) -> bool {
    a.creation.is_some() && b.creation.is_some() && a.creation != b.creation
}
fn kind(a: &Node, b: &Node) -> bool {
    a.get("kind") == b.get("kind")
}
fn content_position(a: &Node, b: &Node) -> bool {
    kind(a, b)
        && a.get("frame") == b.get("frame")
        && ((!a.body.is_empty() && a.body == b.body)
            || ["image", "chart", "connection", "rows"]
                .iter()
                .any(|k| !a.get(k).is_null() && a.get(k) == b.get(k))
            || a.same(b))
}
fn similarity(a: &str, b: &str) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.;
    }
    if a == b {
        return 1.;
    }
    f64::from(crate::edit::retext::likeness(a, b)).max(0.)
}
fn score(a: &Node, b: &Node, pages: bool, diagonal: f64) -> f64 {
    if !kind(a, b) {
        return 0.;
    }
    if pages {
        let title = similarity(&a.title, &b.title);
        let body = similarity(&a.body, &b.body);
        if a.title.is_empty() || b.title.is_empty() {
            return body;
        }
        if a.body.is_empty() || b.body.is_empty() {
            return title;
        }
        return 0.6 * title + 0.4 * body;
    }
    let frame = |n: &Node, k: &str| n.get("frame")[k].as_i64().unwrap_or(0) as f64;
    let distance = (frame(a, "x") - frame(b, "x")).hypot(frame(a, "y") - frame(b, "y"));
    let position = (1. - distance / diagonal.max(1.)).max(0.);
    let contents = similarity(&a.body, &b.body).max(
        if !a.get("image").is_null() && a.get("image") == b.get("image") {
            1.
        } else {
            0.
        },
    );
    0.7 * contents + 0.3 * position
}

pub(super) fn pair(
    a: &[Node],
    b: &[Node],
    pages: bool,
    same_layout: bool,
    diagonal: f64,
    cancel: &Cancel,
) -> Result<Pairs> {
    let mut result = Pairs::default();
    let mut used_a = BTreeSet::new();
    let mut used_b = BTreeSet::new();
    if !pages {
        unique(
            a,
            b,
            &mut used_a,
            &mut used_b,
            &mut result,
            cancel,
            |x, y| kind(x, y) && identity(x, y),
        )?;
    }
    unique(
        a,
        b,
        &mut used_a,
        &mut used_b,
        &mut result,
        cancel,
        |x, y| {
            if pages {
                x.same(y)
            } else {
                content_position(x, y)
            }
        },
    )?;
    let disagree = a
        .iter()
        .filter(|x| {
            b.iter()
                .any(|y| x.id == y.id && score(x, y, true, diagonal) < 0.2)
        })
        .count();
    let trust_ids = !pages || disagree * 2 <= a.len().min(b.len());
    if trust_ids {
        unique(
            a,
            b,
            &mut used_a,
            &mut used_b,
            &mut result,
            cancel,
            |x, y| {
                kind(x, y)
                    && if pages {
                        x.id == y.id
                    } else {
                        x.id.rsplit('/').next() == y.id.rsplit('/').next()
                    }
                    && !conflict(x, y)
                    && if pages {
                        let own = score(x, y, true, diagonal);
                        let stronger = |v: f64| v >= 0.6 && v >= own + 0.15;
                        !(a.iter().any(|z| stronger(score(z, y, true, diagonal)))
                            && b.iter().any(|z| stronger(score(x, z, true, diagonal))))
                            && (own > 0.
                                || !a.iter().any(|z| score(z, y, true, diagonal) >= 0.6)
                                    && !b.iter().any(|z| score(x, z, true, diagonal) >= 0.6))
                    } else {
                        (x.label == y.label
                            || !x.body.is_empty() && x.body == y.body
                            || !x.get("slot").is_null()
                                && x.get("slot")["kind"] == y.get("slot")["kind"]
                                && x.get("slot")["idx"] == y.get("slot")["idx"])
                            && !a.iter().any(|z| z.id != x.id && content_position(z, y))
                            && !b.iter().any(|z| z.id != y.id && content_position(x, z))
                    }
            },
        )?;
    }
    if pages {
        unique(
            a,
            b,
            &mut used_a,
            &mut used_b,
            &mut result,
            cancel,
            identity,
        )?;
    } else if same_layout {
        unique(
            a,
            b,
            &mut used_a,
            &mut used_b,
            &mut result,
            cancel,
            |x, y| {
                kind(x, y)
                    && !conflict(x, y)
                    && !x.get("slot").is_null()
                    && x.get("slot")["kind"] == y.get("slot")["kind"]
                    && x.get("slot")["idx"] == y.get("slot")["idx"]
            },
        )?;
    }
    let mut scores = vec![vec![0.; b.len()]; a.len()];
    for (i, x) in a.iter().enumerate() {
        cancel.check()?;
        if used_a.contains(&i) {
            continue;
        }
        for (j, y) in b.iter().enumerate() {
            if !used_b.contains(&j) {
                scores[i][j] = score(x, y, pages, diagonal);
            }
        }
    }
    for i in 0..a.len() {
        cancel.check()?;
        let mut row: Vec<_> = scores[i].iter().copied().enumerate().collect();
        row.sort_by(|a, b| b.1.total_cmp(&a.1));
        if let Some(&(j, best)) = row.first()
            && best >= 0.6
            && best - row.get(1).map_or(0., |x| x.1) >= 0.15
            && scores
                .iter()
                .enumerate()
                .all(|(k, r)| k == i || best - r[j] >= 0.15)
        {
            used_a.insert(i);
            used_b.insert(j);
            result.matched.push((i, j));
        }
    }
    for (i, row) in scores.iter().enumerate() {
        if !used_a.contains(&i) {
            if row
                .iter()
                .enumerate()
                .any(|(j, s)| !used_b.contains(&j) && *s >= 0.6)
            {
                result.ambiguous_old.push(i);
            } else {
                result.removed.push(i);
            }
        }
    }
    for j in 0..b.len() {
        if !used_b.contains(&j) {
            if scores
                .iter()
                .enumerate()
                .any(|(i, r)| !used_a.contains(&i) && r[j] >= 0.6)
            {
                result.ambiguous_new.push(j);
            } else {
                result.added.push(j);
            }
        }
    }
    result.matched.sort_unstable();
    Ok(result)
}

/// 按最长递增序列留下未挪动的页（或元素）。
pub(super) fn moved(pairs: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut tails: Vec<usize> = Vec::new();
    let mut prev = vec![None; pairs.len()];
    for (i, &(_, j)) in pairs.iter().enumerate() {
        let at = tails.partition_point(|&k| pairs[k].1 < j);
        if at > 0 {
            prev[i] = Some(tails[at - 1]);
        }
        if at == tails.len() {
            tails.push(i);
        } else {
            tails[at] = i;
        }
    }
    let mut keep = BTreeSet::new();
    let mut next = tails.last().copied();
    while let Some(i) = next {
        keep.insert(i);
        next = prev[i];
    }
    pairs
        .iter()
        .enumerate()
        .filter_map(|(i, p)| (!keep.contains(&i)).then_some(*p))
        .collect()
}

/// 公共子序列作锚点，锚点之间按原来的相对位置比较。
pub(super) fn align(
    old: usize,
    new: usize,
    same: impl Fn(usize, usize) -> bool,
) -> Vec<(Option<usize>, Option<usize>)> {
    let mut anchors = Vec::new();
    if old.saturating_mul(new) <= 2_000_000 {
        let width = new + 1;
        let mut dp = vec![0u32; (old + 1) * width];
        for i in (0..old).rev() {
            for j in (0..new).rev() {
                dp[i * width + j] = if same(i, j) {
                    1 + dp[(i + 1) * width + j + 1]
                } else {
                    dp[(i + 1) * width + j].max(dp[i * width + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < old && j < new {
            if same(i, j) {
                anchors.push((i, j));
                i += 1;
                j += 1;
            } else if dp[(i + 1) * width + j] >= dp[i * width + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
    } else {
        let head = (0..old.min(new)).take_while(|&i| same(i, i)).count();
        let tail = (0..old.min(new) - head)
            .take_while(|&i| same(old - 1 - i, new - 1 - i))
            .count();
        anchors.extend((0..head).map(|i| (i, i)));
        anchors.extend((0..tail).rev().map(|i| (old - 1 - i, new - 1 - i)));
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    for (x, y) in anchors.into_iter().chain([(old, new)]) {
        while i < x || j < y {
            let a = (i < x).then_some(i);
            let b = (j < y).then_some(j);
            out.push((a, b));
            i += usize::from(a.is_some());
            j += usize::from(b.is_some());
        }
        if x < old && y < new {
            out.push((Some(x), Some(y)));
            i = x + 1;
            j = y + 1;
        }
    }
    out
}

/// 母版与版式按唯一名字/种类、占位符位置组合、使用它的页配对。
pub(super) fn layers(
    a: &[Node],
    b: &[Node],
    votes: &[(usize, usize)],
    cancel: &Cancel,
) -> Result<Pairs> {
    let mut result = Pairs::default();
    let mut used_a = BTreeSet::new();
    let mut used_b = BTreeSet::new();
    unique(
        a,
        b,
        &mut used_a,
        &mut used_b,
        &mut result,
        cancel,
        |x, y| !x.label.is_empty() && x.label == y.label && kind(x, y),
    )?;
    let slots = |n: &Node| {
        n.children
            .iter()
            .filter(|e| !e.get("slot").is_null())
            .map(|e| {
                (
                    e.get("slot")["kind"].clone(),
                    e.get("slot")["idx"].clone(),
                    e.get("frame").clone(),
                )
            })
            .collect::<Vec<_>>()
    };
    unique(
        a,
        b,
        &mut used_a,
        &mut used_b,
        &mut result,
        cancel,
        |x, y| {
            let s = slots(x);
            !s.is_empty() && s == slots(y)
        },
    )?;
    let counts = |i, j| votes.iter().filter(|&&(x, y)| x == i && y == j).count();
    for i in 0..a.len() {
        cancel.check()?;
        if used_a.contains(&i) {
            continue;
        }
        let total_a = votes.iter().filter(|&&(x, _)| x == i).count();
        for j in 0..b.len() {
            if used_b.contains(&j) {
                continue;
            }
            let total_b = votes.iter().filter(|&&(_, y)| y == j).count();
            let count = counts(i, j);
            if count * 2 > total_a && count * 2 > total_b {
                used_a.insert(i);
                used_b.insert(j);
                result.matched.push((i, j));
                break;
            }
        }
    }
    for (i, x) in a.iter().enumerate() {
        if !used_a.contains(&i) {
            if b.iter().enumerate().any(|(j, y)| {
                !used_b.contains(&j) && kind(x, y) && (x.label == y.label || counts(i, j) > 0)
            }) {
                result.ambiguous_old.push(i);
            } else {
                result.removed.push(i);
            }
        }
    }
    for (j, y) in b.iter().enumerate() {
        if !used_b.contains(&j) {
            if a.iter().enumerate().any(|(i, x)| {
                !used_a.contains(&i) && kind(x, y) && (x.label == y.label || counts(i, j) > 0)
            }) {
                result.ambiguous_new.push(j);
            } else {
                result.added.push(j);
            }
        }
    }
    result.matched.sort_unstable();
    Ok(result)
}
