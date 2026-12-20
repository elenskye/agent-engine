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
pub(super) fn declaration(n: &Node, prop: &str, level: Option<u64>) -> Vec<Value> {
    fn visit(
        node: &Value,
        parent: &str,
        prop: &str,
        level: Option<u64>,
        in_level: bool,
        position: (usize, usize),
        values: &mut Vec<Value>,
    ) {
        let name = node[0].as_str().unwrap_or("");
        let in_level = if name == "a:p" {
            let p = node[3]
                .as_array()
                .into_iter()
                .flatten()
                .find(|v| v[0] == "a:pPr");
            level.is_none()
                || level
                    == Some(
                        p.and_then(|p| p[1]["lvl"].as_str())
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(0),
                    )
        } else if let Some(n) = name
            .strip_prefix("a:lvl")
            .and_then(|v| v.strip_suffix("pPr"))
            .and_then(|v| v.parse::<u64>().ok())
        {
            level.is_none() || level == n.checked_sub(1)
        } else {
            in_level
        };
        if in_level {
            let value = match prop {
                "frame" if matches!(name, "a:xfrm" | "p:xfrm") => Some(node.clone()),
                "fill"
                    if matches!(parent, "p:spPr" | "p:grpSpPr" | "p:style")
                        && matches!(
                            name,
                            "a:solidFill"
                                | "a:noFill"
                                | "a:gradFill"
                                | "a:pattFill"
                                | "a:blipFill"
                                | "a:grpFill"
                                | "a:fillRef"
                        ) =>
                {
                    Some(node.clone())
                }
                "color"
                    if matches!(parent, "a:rPr" | "a:defRPr")
                        && matches!(
                            name,
                            "a:solidFill" | "a:noFill" | "a:gradFill" | "a:pattFill" | "a:blipFill"
                        ) =>
                {
                    Some(node.clone())
                }
                "color" if name == "a:fontRef" => Some(node[3].clone()),
                "latin" | "ea" | "cs" if name == "a:fontRef" => node[1].get("idx").cloned(),
                "size" | "bold" | "italic" | "underline" | "spacing" | "strike" | "baseline"
                | "caps"
                    if matches!(name, "a:rPr" | "a:defRPr") =>
                {
                    let attr = match prop {
                        "size" => "sz",
                        "bold" => "b",
                        "italic" => "i",
                        "underline" => "u",
                        "spacing" => "spc",
                        "caps" => "cap",
                        _ => prop,
                    };
                    node[1].get(attr).cloned()
                }
                "latin" if name == "a:latin" => Some(node.clone()),
                "ea" if name == "a:ea" => Some(node.clone()),
                "cs" if name == "a:cs" => Some(node.clone()),
                "align" | "margin_left" | "indent"
                    if name == "a:pPr"
                        || name == "a:defPPr"
                        || name.starts_with("a:lvl") && name.ends_with("pPr") =>
                {
                    node[1]
                        .get(match prop {
                            "align" => "algn",
                            "margin_left" => "marL",
                            _ => "indent",
                        })
                        .cloned()
                }
                "line" if name == "a:lnSpc" => Some(node.clone()),
                "before" if name == "a:spcBef" => Some(node.clone()),
                "after" if name == "a:spcAft" => Some(node.clone()),
                "bullet"
                    if matches!(name, "a:buNone" | "a:buChar" | "a:buAutoNum" | "a:buBlip") =>
                {
                    Some(node.clone())
                }
                _ => None,
            };
            if let Some(v) = value {
                // 段默认、列表级别和字符覆盖作用范围不同，即使同值也不能互相抵消。
                values.push(json!([position, parent, name, v]));
            }
        }
        let (mut para, mut run) = position;
        for child in node[3].as_array().into_iter().flatten() {
            match child[0].as_str() {
                Some("a:p") => {
                    para += 1;
                    run = 0;
                }
                Some("a:r" | "a:fld" | "a:br") => run += 1,
                _ => {}
            }
            visit(child, name, prop, level, in_level, (para, run), values);
        }
    }
    let mut values = Vec::new();
    visit(&n.local, "", prop, level, true, (0, 0), &mut values);
    values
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
        if old.get("layout").is_null() || new.get("layout").is_null() {
            continue;
        }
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
                        && declaration(e, prop, text_level) != declaration(other, prop, text_level)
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
