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
/// 锚着的字所在的元素改过字，起点、长短、原话跟着变：不是站主挪了批注。
fn follows_text(a: &Value, b: &Value, edited: &BTreeSet<usize>) -> bool {
    !a["start"].is_null()
        && !b["start"].is_null()
        && a["cell"] == b["cell"]
        && a["element"] == b["element"]
        && b["element"]
            .as_u64()
            .is_some_and(|n| edited.contains(&(n as usize)))
}
pub(super) fn compare(
    a: &Value,
    b: &Value,
    place: Place<'_>,
    nodes: &[Node],
    edited: &BTreeSet<usize>,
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
            if key == "anchor" && x[key] != y[key] && follows_text(&x[key], &y[key], edited) {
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
