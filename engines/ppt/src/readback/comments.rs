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
    if a["element"] != b["element"] {
        return false;
    }
    let Some((old, new)) = a["element"].as_u64().and_then(|i| texts.get(&(i as usize))) else {
        return false;
    };
    let cell = a["cell"].as_str().unwrap_or("");
    // 只有带行列身份的格子才能形成表格锚点。按两边唯一的身份换算地址。
    let mut address = String::new();
    if !cell.is_empty() {
        let Some(at) = cell.find(|c: char| c.is_ascii_digit()) else {
            return false;
        };
        let col = cell[..at]
            .bytes()
            .fold(0, |v, b| v * 26 + usize::from(b - b'A') + 1);
        let Ok(row) = cell[at..].parse::<usize>() else {
            return false;
        };
        let (rows, _) = super::text::identities(&old.row_ids, &new.row_ids);
        let (cols, _) = super::text::identities(&old.column_ids, &new.column_ids);
        let (Some(Some(r)), Some(Some(c))) = (rows.get(row - 1), cols.get(col - 1)) else {
            return false;
        };
        address = crate::read::render::cell_address(r + 1, *c);
    }
    if !b["start"].is_null() && b["cell"].as_str().unwrap_or("") != address {
        return false;
    }
    let (Some(old), Some(new)) = (old.anchor_text.get(cell), new.anchor_text.get(&address)) else {
        return false;
    };
    if old == new || old_range.0 == old_range.1 {
        return cell != address && range(b) == Some(old_range) && a["quote"] == b["quote"];
    }
    // 展示用的字差会合并相邻的替换；锚点要保留中间每个对齐的字，再换回 UTF-16。
    let old: Vec<_> = String::from_utf16_lossy(old).chars().collect();
    let new: Vec<_> = String::from_utf16_lossy(new).chars().collect();
    let mut edits = Vec::new();
    let (mut x, mut y) = (0, 0);
    let (mut start, mut end) = (None, None);
    let mut previous = (0, 0);
    for (i, j) in super::pair::align(old.len(), new.len(), |i, j| old[i] == new[j]) {
        let a = i.map(|i| old[i]);
        let b = j.map(|j| new[j]);
        let next = (
            x + a.map_or(0, char::len_utf16),
            y + b.map_or(0, char::len_utf16),
        );
        if a == b {
            if previous != (x, y) {
                edits.push((previous.0..x, previous.1..y));
            }
            if x == old_range.0 {
                start = Some(y);
            }
            if next.0 == old_range.1 {
                end = Some(next.1);
            }
            previous = next;
        }
        (x, y) = next;
    }
    if previous != (x, y) {
        edits.push((previous.0..x, previous.1..y));
    }
    // 选中的字被改了，挂到整个框或同一格。
    let edited_selection = || {
        edits
            .iter()
            .any(|(x, _)| x.start < old_range.1 && old_range.0 < x.end)
    };
    let new_range = match range(b) {
        Some((0, 0)) if !cell.is_empty() => return edited_selection(),
        Some(range) => range,
        None => return b["start"].is_null() && edited_selection(),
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
    start.map_or_else(|| fits(old_range.0, new_range.0), |at| at == new_range.0)
        && end.map_or_else(|| fits(old_range.1, new_range.1), |at| at == new_range.1)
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

    #[test]
    fn f1_repeated_anchor() {
        let mut old = Node::new("1".into(), "框".into());
        let mut new = old.clone();
        old.anchor_text
            .insert(String::new(), "春甲夏甲秋".encode_utf16().collect());
        new.anchor_text
            .insert(String::new(), "东甲南甲西".encode_utf16().collect());
        let texts = std::collections::BTreeMap::from([(0, (&old, &new))]);
        let at = |i| json!({"element":0,"start":i,"len":1});
        assert!(!follows_text(&at(1), &at(3), &texts));
        assert!(follows_text(&at(1), &at(1), &texts));
        assert!(!follows_text(&at(1), &json!({"element":0}), &texts));
    }

    #[test]
    fn f1_cell_anchor() {
        let mut old = Node::new("1".into(), "表格".into());
        old.row_ids = vec![Some("1".into()), Some("2".into())];
        old.column_ids = old.row_ids.clone();
        old.anchor_text
            .insert("B2".into(), "甲乙".encode_utf16().collect());
        let mut new = old.clone();
        new.row_ids.insert(1, Some("3".into()));
        new.column_ids.insert(0, Some("3".into()));
        new.anchor_text.clear();
        new.anchor_text
            .insert("C3".into(), "甲乙".encode_utf16().collect());
        let at = |cell: &str, len| json!({"element":0,"cell":cell,"start":0,"len":len});
        let texts = std::collections::BTreeMap::from([(0, (&old, &new))]);
        assert!(follows_text(&at("B2", 0), &at("C3", 0), &texts));
        assert!(follows_text(&at("B2", 1), &at("C3", 1), &texts));
        assert!(!follows_text(&at("B2", 1), &at("B3", 1), &texts));
        let whole = json!({"element":0});
        assert!(!follows_text(&at("B2", 1), &whole, &texts));
        new.anchor_text
            .insert("C3".into(), "丙乙".encode_utf16().collect());
        let texts = std::collections::BTreeMap::from([(0, (&old, &new))]);
        assert!(follows_text(&at("B2", 1), &whole, &texts));
    }
    fn f9_cells(insert_row: bool, insert_col: bool) -> (Node, Node, String) {
        let mut old = Node::new("1".into(), "表格".into());
        old.row_ids = vec![Some("r1".into()), Some("r2".into())];
        old.column_ids = vec![Some("c1".into()), Some("c2".into())];
        old.anchor_text
            .insert("B2".into(), "前甲乙后".encode_utf16().collect());
        old.anchor_text
            .insert("A1".into(), "前甲乙后".encode_utf16().collect());
        let mut new = old.clone();
        if insert_row {
            new.row_ids.insert(0, Some("r0".into()));
        }
        if insert_col {
            new.column_ids.insert(0, Some("c0".into()));
        }
        let addr = crate::read::render::cell_address(
            2 + usize::from(insert_row),
            1 + usize::from(insert_col),
        );
        new.anchor_text.clear();
        new.anchor_text
            .insert(addr.clone(), "前丙丁后".encode_utf16().collect());
        new.anchor_text
            .insert("A1".into(), "前丙丁后".encode_utf16().collect());
        (old, new, addr)
    }

    fn f9_anchor(cell: &str, whole: bool) -> Value {
        if whole {
            json!({"element":0,"cell":cell,"start":0,"len":0,"quote":""})
        } else {
            json!({"element":0,"cell":cell,"start":1,"len":2,"quote":"甲乙"})
        }
    }

    #[test]
    fn f9_edited_cell_selection_becomes_whole_cell() {
        let (old, new, addr) = f9_cells(false, false);
        let texts = std::collections::BTreeMap::from([(0, (&old, &new))]);
        assert!(follows_text(
            &f9_anchor("B2", false),
            &f9_anchor(&addr, true),
            &texts
        ));
    }

    #[test]
    fn f9_edited_cell_selection_follows_insertions() {
        for (row, col) in [(true, false), (false, true), (true, true)] {
            let (old, new, addr) = f9_cells(row, col);
            let texts = std::collections::BTreeMap::from([(0, (&old, &new))]);
            assert!(
                follows_text(&f9_anchor("B2", false), &f9_anchor(&addr, true), &texts),
                "{addr}"
            );
        }
    }

    #[test]
    fn f9_edited_cell_selection_does_not_follow_other_cell() {
        let (old, new, _) = f9_cells(true, true);
        let texts = std::collections::BTreeMap::from([(0, (&old, &new))]);
        assert!(!follows_text(
            &f9_anchor("B2", false),
            &f9_anchor("A1", true),
            &texts
        ));
        let (old, mut new, addr) = f9_cells(false, false);
        new.anchor_text
            .insert(addr.clone(), "前甲乙末".encode_utf16().collect());
        let texts = std::collections::BTreeMap::from([(0, (&old, &new))]);
        assert!(!follows_text(
            &f9_anchor("B2", false),
            &f9_anchor(&addr, true),
            &texts
        ));
    }

    #[test]
    fn f9_whole_cell_anchor_follows_same_cell() {
        let (old, new, addr) = f9_cells(true, true);
        let texts = std::collections::BTreeMap::from([(0, (&old, &new))]);
        assert!(follows_text(
            &f9_anchor("B2", true),
            &f9_anchor(&addr, true),
            &texts
        ));
        let (old, new, _) = f9_cells(false, false);
        let texts = std::collections::BTreeMap::from([(0, (&old, &new))]);
        let anchor = f9_anchor("B2", true);
        let comments = json!([{"anchor": anchor, "author": "作者", "time":"1", "text":"意见"}]);
        let mut out = Readback {
            same_content: false,
            fingerprints: super::super::Fingerprints {
                original: String::new(),
                file: String::new(),
                original_sha256: String::new(),
                file_sha256: String::new(),
            },
            counts: Default::default(),
            sections: Default::default(),
            incomplete: vec![],
            uncovered: false,
            warnings: vec![],
            next: Default::default(),
        };
        compare(
            &comments,
            &comments,
            Place::default(),
            &[],
            &texts,
            &mut out,
        );
        assert!(out.sections.is_empty());
        assert!(!follows_text(&anchor, &f9_anchor("A1", true), &texts));
    }

    #[test]
    fn f9_whole_cell_anchor_does_not_follow_other_cell() {
        let (old, new, _) = f9_cells(true, true);
        let texts = std::collections::BTreeMap::from([(0, (&old, &new))]);
        assert!(!follows_text(
            &f9_anchor("B2", true),
            &f9_anchor("A1", true),
            &texts
        ));
    }
}
