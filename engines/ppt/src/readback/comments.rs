//! 批注的身份独立于所在列表的次序。
use super::{Readback, diff::Place, snapshot::Node};
use serde_json::{Value, json};
use std::collections::BTreeSet;
fn pair(a: &[Value], b: &[Value]) -> (Vec<(usize, usize)>, BTreeSet<usize>, BTreeSet<usize>) {
    let (mut used_a, mut used_b) = (BTreeSet::new(), BTreeSet::new());
    let mut pairs = Vec::new();
    for key in [0, 1, 2] {
        let same = |x: &Value, y: &Value| {
            if key == 0 {
                !x["time"].is_null()
                    && !x["author"].is_null()
                    && x["time"] == y["time"]
                    && x["author"] == y["author"]
            } else if key == 1 {
                x["text"] == y["text"]
            } else {
                x["author"] == y["author"]
                    && (x["time"].is_null() || y["time"].is_null())
                    && x["anchor"] == y["anchor"]
            }
        };
        let mut pending = Vec::new();
        for (i, x) in a.iter().enumerate() {
            if used_a.contains(&i) {
                continue;
            }
            let candidates: Vec<_> = b
                .iter()
                .enumerate()
                .filter(|(j, y)| !used_b.contains(j) && same(x, y))
                .collect();
            if let [(j, y)] = candidates.as_slice()
                && a.iter()
                    .enumerate()
                    .filter(|(i, x)| !used_a.contains(i) && same(x, y))
                    .count()
                    == 1
            {
                pending.push((i, *j));
            }
        }
        for (i, j) in pending {
            used_a.insert(i);
            used_b.insert(j);
            pairs.push((i, j));
        }
    }
    (pairs, used_a, used_b)
}
fn details(comment: &Value, nodes: &[Node]) -> Value {
    let anchor = &comment["anchor"];
    let element = anchor["element"]
        .as_u64()
        .and_then(|i| nodes.iter().find(|n| n.index == i as usize))
        .map(|n| format!("「{}」（{}）", n.label, n.id))
        .unwrap_or_else(|| "页面".into());
    json!({"author":comment["author"],"time":comment["time"],"anchor":anchor,"anchor_label":element,"text":comment["text"]})
}
/// 锚点是不是跟着字走的：照字的改动把原来的起点、终点各换算一遍，落在改动里的可以在那一段的任何地方。
/// 选中的字自己被改了、因此挂到整个框的也算跟着走；换到别的字上就不算。
fn follows_text(
    a: &Value,
    b: &Value,
    texts: &std::collections::BTreeMap<usize, (&Node, &Node)>,
) -> bool {
    let range = |v: &Value| {
        let start = v["start"].as_u64()? as usize;
        Some((start, start + v["len"].as_u64()? as usize))
    };
    let Some(old_range) = range(a) else {
        return false;
    };
    if a["cell"] != b["cell"] || a["element"] != b["element"] {
        return false;
    }
    let Some((old, new)) = a["element"].as_u64().and_then(|i| texts.get(&(i as usize))) else {
        return false;
    };
    let cell = a["cell"].as_str().unwrap_or("");
    let (Some(old), Some(new)) = (old.anchor_text.get(cell), new.anchor_text.get(cell)) else {
        return false;
    };
    if old == new {
        return false;
    }
    let old: Vec<_> = String::from_utf16_lossy(old).chars().collect();
    let new: Vec<_> = String::from_utf16_lossy(new).chars().collect();
    let units = |chars: &[char]| chars.iter().map(|c| c.len_utf16()).sum::<usize>();
    let edits: Vec<_> = crate::edit::retext::diff(&old, &new)
        .into_iter()
        .map(|(x, y)| {
            let (from, to) = (units(&old[..x.start]), units(&new[..y.start]));
            (from..from + units(&old[x]), to..to + units(&new[y]))
        })
        .collect();
    // 选中的字没了，挂到整个框。
    let Some(new_range) = range(b) else {
        return b["start"].is_null()
            && edits
                .iter()
                .any(|(x, _)| x.start < old_range.1 && old_range.0 < x.end);
    };
    let fits = |at: usize, got: usize| {
        let mut moved = at as i64;
        for (x, y) in &edits {
            if x.end < at {
                moved += y.len() as i64 - x.len() as i64;
            } else if x.start <= at {
                return (y.start..=y.end).contains(&got);
            }
        }
        moved == got as i64
    };
    fits(old_range.0, new_range.0) && fits(old_range.1, new_range.1)
}
pub(super) fn compare(
    a: &Value,
    b: &Value,
    place: Place<'_>,
    nodes: &[Node],
    texts: &std::collections::BTreeMap<usize, (&Node, &Node)>,
    out: &mut Readback,
) -> bool {
    let mut followed = false;
    let (a, b) = (
        a.as_array().map(Vec::as_slice).unwrap_or(&[]),
        b.as_array().map(Vec::as_slice).unwrap_or(&[]),
    );
    let (pairs, used_a, used_b) = pair(a, b);
    for (i, j) in pairs {
        let (x, y) = (&a[i], &b[j]);
        let details = details(y, nodes);
        for (key, prop, label) in [
            ("text", "comment_text", "批注改字"),
            ("resolved", "comment_resolved", "解决状态"),
            ("anchor", "comment_anchor", "挂的位置"),
            ("author", "comment_author", "作者"),
            ("time", "comment_time", "时间"),
        ] {
            if key == "anchor" && x[key] != y[key] && follows_text(&x[key], &y[key], texts) {
                followed = true;
            } else if x[key] != y[key] {
                let mut change = place.change(label, prop, x[key].clone(), y[key].clone());
                change.details = details.clone();
                out.push("comments", change);
            }
        }
        let (old, new) = (
            x["replies"].as_array().map(Vec::as_slice).unwrap_or(&[]),
            y["replies"].as_array().map(Vec::as_slice).unwrap_or(&[]),
        );
        let (matches, used_old, used_new) = pair(old, new);
        for (i, j) in matches {
            if old[i] != new[j] {
                let mut c =
                    place.change("回复改动", "comment_reply", old[i].clone(), new[j].clone());
                c.details = details.clone();
                out.push("comments", c);
            }
        }
        for (i, r) in old.iter().enumerate() {
            if !used_old.contains(&i) {
                let mut c = place.change("删除回复", "comment_deleted", r.clone(), Value::Null);
                c.details = details.clone();
                let ambiguous = new.iter().enumerate().any(|(j, x)| {
                    !used_new.contains(&j)
                        && ((r["author"] == x["author"] && r["time"] == x["time"])
                            || r["text"] == x["text"])
                });
                out.push(if ambiguous { "unmatched" } else { "comments" }, c);
            }
        }
        for (i, r) in new.iter().enumerate() {
            if !used_new.contains(&i) {
                let mut c = place.change("新增回复", "comment_added", Value::Null, r.clone());
                c.details = details.clone();
                let ambiguous = old.iter().enumerate().any(|(j, x)| {
                    !used_old.contains(&j)
                        && ((r["author"] == x["author"] && r["time"] == x["time"])
                            || r["text"] == x["text"])
                });
                out.push(if ambiguous { "unmatched" } else { "comments" }, c);
            }
        }
    }
    for (list, other, used, other_used, deleted) in [
        (a, b, &used_a, &used_b, true),
        (b, a, &used_b, &used_a, false),
    ] {
        for (i, v) in list.iter().enumerate() {
            if used.contains(&i) {
                continue;
            }
            let ambiguous = other.iter().enumerate().any(|(j, x)| {
                !other_used.contains(&j)
                    && (v["author"] == x["author"] && v["time"] == x["time"]
                        || v["text"] == x["text"])
            });
            let mut c = place.change(
                if ambiguous {
                    "批注对不准"
                } else if deleted {
                    "删除批注"
                } else {
                    "新增批注"
                },
                if deleted { "deleted" } else { "added" },
                if deleted { v.clone() } else { Value::Null },
                if deleted { Value::Null } else { v.clone() },
            );
            c.details = details(v, nodes);
            out.push(if ambiguous { "unmatched" } else { "comments" }, c);
        }
    }
    followed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchor_follows_the_text_but_not_to_other_words() {
        let node = |text: &str| {
            let mut n = Node::new("1".into(), "框".into());
            n.anchor_text
                .insert(String::new(), text.encode_utf16().collect());
            n
        };
        let at = |start: usize, len: usize| json!({"element":0,"cell":null,"start":start,"len":len,"quote":"…"});
        let whole = json!({"element":0,"cell":null,"start":null,"len":null,"quote":null});
        for (old, new, from, to, follows) in [
            ("潮汐决定时间", "先说潮汐决定时间", (0, 2), at(2, 2), true),
            // 选中的字自己改了：锚点照旧、变长、没了
            ("潮汐决定时间", "潮水决定时间", (0, 2), at(0, 2), true),
            ("潮汐决定时间", "潮水的涨落决定时间", (0, 2), at(0, 5), true),
            ("潮汐决定时间", "海决定时间", (0, 2), whole.clone(), true),
            // 字也改了，批注却到了别的字上
            ("甲乙", "甲乙丙", (0, 1), at(1, 1), false),
            ("潮汐决定时间", "潮水决定时间", (0, 2), at(2, 2), false),
            ("潮汐决定时间", "潮汐决定暴露时间", (0, 2), whole, false),
            ("甲乙", "甲乙", (0, 1), at(1, 1), false),
        ] {
            let (a, b) = (node(old), node(new));
            let texts = std::collections::BTreeMap::from([(0, (&a, &b))]);
            assert_eq!(
                follows_text(&at(from.0, from.1), &to, &texts),
                follows,
                "{old} → {new} {to}"
            );
        }
    }
}
