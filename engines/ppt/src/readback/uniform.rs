//! 从配上的原稿对象独立枚举适用范围。
use super::{
    Change, Readback,
    pair::{self, Pairs},
    snapshot::{Node, Snapshot},
};
use crate::Result;
use engine_core::Cancel;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    master: usize,
    layout: Option<usize>,
    role: String,
    idx: Option<u64>,
    prop: String,
    level: Option<u64>,
    before: String,
}
#[derive(Default)]
struct Scope {
    applicable: usize,
    hits: BTreeMap<String, Vec<(usize, String)>>,
}
fn whole(n: &Node, prop: &str, level: Option<u64>) -> Option<Value> {
    if matches!(prop, "frame" | "fill") {
        return Some(n.get(prop).clone());
    }
    let paragraphs = n.get("text")["paras"]
        .as_array()?
        .iter()
        .filter(|p| p["format"]["level"].as_u64() == level);
    let values: Vec<_> = if matches!(prop, "align" | "line" | "before" | "after" | "bullet") {
        paragraphs.map(|p| p["format"][prop].clone()).collect()
    } else {
        paragraphs
            .flat_map(|p| p["runs"].as_array().into_iter().flatten())
            .map(|r| r["style"]["props"][prop].clone())
            .collect()
    };
    let first = values.first()?;
    (!first.is_null() && values.iter().all(|v| v == first)).then(|| first.clone())
}
pub(super) fn candidates(
    a: &Snapshot,
    b: &Snapshot,
    pairs: &Pairs,
    out: &mut Readback,
    cancel: &Cancel,
) -> Result<()> {
    let mut scopes: BTreeMap<Key, Scope> = BTreeMap::new();
    for &(i, j) in &pairs.matched {
        cancel.check()?;
        let (old, new) = (&a.pages[i], &b.pages[j]);
        let master = old.get("layout")[0].as_u64().unwrap_or(0) as usize;
        let layout = old.get("layout")[1].as_u64().unwrap_or(0) as usize;
        let size = &a.settings["size"];
        let diagonal = (size["width"].as_i64().unwrap_or(1) as f64)
            .hypot(size["height"].as_i64().unwrap_or(1) as f64);
        let matched = pair::pair(
            &old.children,
            &new.children,
            false,
            old.get("layout") == new.get("layout"),
            diagonal,
            cancel,
        )?;
        for (x, y) in matched.matched {
            let (e, other) = (&old.children[x], &new.children[y]);
            let Some(role) = e.get("slot")["kind"].as_str() else {
                continue;
            };
            let levels = e.get("text")["paras"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| p["format"]["level"].as_u64())
                .collect::<BTreeSet<_>>();
            let props = [
                "size",
                "color",
                "bold",
                "italic",
                "latin",
                "ea",
                "underline",
                "spacing",
                "align",
                "line",
                "before",
                "after",
                "bullet",
            ];
            for (prop, text_level) in levels
                .into_iter()
                .flat_map(|level| props.into_iter().map(move |prop| (prop, Some(level))))
                .chain([("frame", None), ("fill", None)])
            {
                let Some(before) = whole(e, prop, text_level) else {
                    continue;
                };
                if prop == "frame" && before.is_null() {
                    continue;
                }
                for level in [None, Some(layout)] {
                    let key = Key {
                        master,
                        layout: level,
                        role: role.into(),
                        idx: level.and(e.get("slot")["idx"].as_u64()),
                        prop: prop.into(),
                        level: text_level,
                        before: before.to_string(),
                    };
                    let scope = scopes.entry(key).or_default();
                    scope.applicable += 1;
                    if let Some(after) = whole(other, prop, text_level)
                        && before != after
                        && e.local != other.local
                    {
                        scope
                            .hits
                            .entry(after.to_string())
                            .or_default()
                            .push((j + 1, other.id.clone()));
                    }
                }
            }
        }
    }
    let mut candidates = Vec::new();
    for (key, scope) in &scopes {
        for (after, hits) in &scope.hits {
            if hits.iter().map(|(p, _)| p).collect::<BTreeSet<_>>().len() >= 2 {
                candidates.push((key, after, hits, scope.applicable));
            }
        }
    }
    // 全改优先，再取命中最多的范围。同样的命中优先具体版式。
    candidates.sort_by_key(|(key, _, hits, total)| {
        (
            hits.len() != *total,
            std::cmp::Reverse(hits.len()),
            if hits.len() == *total {
                key.layout.is_some()
            } else {
                key.layout.is_none()
            },
        )
    });
    let mut covered = BTreeSet::new();
    for (key, after, hits, total) in candidates {
        if hits
            .iter()
            .any(|h| covered.contains(&(key.prop.clone(), key.level, h.clone())))
        {
            continue;
        }
        covered.extend(
            hits.iter()
                .map(|h| (key.prop.clone(), key.level, h.clone())),
        );
        let section = if hits.len() == total {
            "uniform"
        } else {
            "repeated"
        };
        let scope = if let Some(l) = key.layout {
            a.masters[key.master]
                .children
                .iter()
                .filter(|n| n.id.contains("/L"))
                .nth(l)
                .map(|n| format!("版式 {}", n.label))
                .unwrap_or_else(|| format!("版式 {}", l + 1))
        } else if a.masters.len() == 1 {
            "全稿".into()
        } else {
            format!("母版 {}", a.masters[key.master].label)
        };
        let before: Value = serde_json::from_str(&key.before).unwrap_or(Value::Null);
        let after: Value = serde_json::from_str(after).unwrap_or(Value::Null);
        out.push(
            section,
            Change {
                page: None,
                old_page: None,
                id: None,
                old_id: None,
                label: format!(
                    "{scope} {} {} 处里的 {} 处，页 {:?}",
                    if matches!(key.role.as_str(),"title"|"center_title"){"标题".into()}else{format!("{}{}",key.role,key.level.map_or(String::new(),|l|format!("第 {} 级",l+1)))},
                    total,
                    hits.len(),
                    hits.iter().map(|(p, _)| *p).collect::<BTreeSet<_>>()
                ),
                prop: key.prop.clone(),
                before,
                after,
                details:json!({"master":key.master+1,"layout":key.layout.map(|v|v+1),"slot":key.role,"level":key.level,"scope":scope,"hits":hits,"applicable":total}),
            },
        );
    }
    Ok(())
}
