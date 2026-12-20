//! 将比较结果收窄到改动的叶子，保留可核对的路径。
use super::{Change, pair};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, PartialEq)]
pub(super) struct Leaf {
    pub path: String,
    pub before: Value,
    pub after: Value,
}
fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.into()
    } else {
        format!("{path}/{key}")
    }
}
fn xml(v: &Value) -> bool {
    v.as_array().is_some_and(|v| {
        v.len() == 4 && v[0].is_string() && v[1].is_object() && v[2].is_string() && v[3].is_array()
    })
}
fn child_entries(v: &Value) -> impl Iterator<Item = (String, &Value)> {
    let mut counts = BTreeMap::new();
    v.as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(move |(i, c)| {
            let name = c[0].as_str().unwrap_or("");
            let key = if name.is_empty() {
                i.to_string()
            } else {
                let n = counts.entry(name).or_insert(0);
                *n += 1;
                if *n == 1 {
                    name.to_owned()
                } else {
                    format!("{name}[{n}]")
                }
            };
            (key, c)
        })
}
fn children(v: &Value) -> BTreeMap<String, &Value> {
    child_entries(v).collect()
}
pub(super) fn leaves(a: &Value, b: &Value) -> Vec<Leaf> {
    let mut result = Vec::new();
    walk(a, b, "", &mut result);
    result
}
fn walk(a: &Value, b: &Value, path: &str, out: &mut Vec<Leaf>) {
    if a == b {
        return;
    }
    if (xml(a) || a.is_null())
        && (xml(b) || b.is_null())
        && (xml(a) || xml(b))
        && (a.is_null() || b.is_null() || a[0] == b[0])
    {
        let node = if xml(a) { a } else { b };
        let name = node[0].as_str().unwrap();
        let path = if path
            .rsplit('/')
            .next()
            .is_some_and(|p| p == name || p.starts_with(&format!("{name}[")))
        {
            path.to_owned()
        } else {
            join(path, name)
        };
        let before = out.len();
        if let Some(attrs) = a[1].as_object().or(b[1].as_object()) {
            let keys = attrs
                .keys()
                .chain(a[1].as_object().into_iter().flat_map(|v| v.keys()))
                .chain(b[1].as_object().into_iter().flat_map(|v| v.keys()))
                .collect::<BTreeSet<_>>();
            for key in keys {
                walk(
                    &a[1][key],
                    &b[1][key],
                    &join(&path, &format!("@{key}")),
                    out,
                );
            }
        }
        if a[2].as_str().unwrap_or("") != b[2].as_str().unwrap_or("") {
            walk(&a[2], &b[2], &join(&path, "文字"), out);
        }
        let (a_children, b_children) = (children(&a[3]), children(&b[3]));
        // 按名字收窄会抹掉异名孩子的先后。只比两侧都有的孩子，增删不另报换序。
        let order = |v: &Value, other: &BTreeMap<String, &Value>| {
            child_entries(v)
                .filter_map(|(key, _)| other.contains_key(&key).then_some(key))
                .collect::<Vec<_>>()
        };
        let x = order(&a[3], &b_children);
        let y = order(&b[3], &a_children);
        if x != y {
            out.push(Leaf {
                path: join(&path, "子项顺序"),
                before: json!(x),
                after: json!(y),
            });
        }
        for key in a_children
            .keys()
            .chain(b_children.keys())
            .collect::<BTreeSet<_>>()
        {
            walk(
                a_children.get(key).copied().unwrap_or(&Value::Null),
                b_children.get(key).copied().unwrap_or(&Value::Null),
                &join(&path, key),
                out,
            );
        }
        if before == out.len() {
            out.push(Leaf {
                path,
                before: if a.is_null() {
                    Value::Null
                } else {
                    json!(true)
                },
                after: if b.is_null() {
                    Value::Null
                } else {
                    json!(true)
                },
            });
        }
        return;
    }
    // 颜色、字体、单位是一个设计值，保留角色及单位便于说明。
    let atomic = |v: &Value| {
        v.is_object()
            && (v.get("rgb").is_some()
                || v.get("digest").is_some()
                || v.get("role").is_some() && v.get("name").is_some()
                || v.get("points").is_some()
                || v.get("percent").is_some())
    };
    if !atomic(a) && !atomic(b) {
        if let (Some(x), Some(y)) = (a.as_object(), b.as_object()) {
            for key in x.keys().chain(y.keys()).collect::<BTreeSet<_>>() {
                walk(&a[key], &b[key], &join(path, key), out);
            }
            return;
        }
        if let (Some(x), Some(y)) = (a.as_array(), b.as_array()) {
            let pairs = if x.len() == y.len() {
                (0..x.len()).map(|i| (Some(i), Some(i))).collect()
            } else {
                pair::align(x.len(), y.len(), |i, j| x[i] == y[j])
            };
            for (i, j) in pairs {
                let key = match (i, j) {
                    (Some(i), None) => format!("删{}", i + 1),
                    (None, Some(j)) => format!("加{}", j + 1),
                    (_, Some(j)) => format!("{}", j + 1),
                    _ => continue,
                };
                walk(
                    i.map_or(&Value::Null, |i| &x[i]),
                    j.map_or(&Value::Null, |j| &y[j]),
                    &join(path, &key),
                    out,
                );
            }
            return;
        }
    }
    out.push(Leaf {
        path: path.into(),
        before: a.clone(),
        after: b.clone(),
    });
}
/// 页和元素新增删除只交阅读所需的信息。
pub(super) fn summary(node: &Value) -> Value {
    let fields = &node["fields"];
    let mut s = BTreeMap::new();
    for key in [
        "kind", "name", "frame", "hidden", "alt", "layout", "link", "shows",
    ] {
        if !fields[key].is_null() {
            s.insert(key, json!(fields[key]));
        }
    }
    let text = |v: &Value| {
        v["paras"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n")
    };
    if let Some(role) = fields["slot"]["kind"].as_str() {
        s.insert("slot", json!(role));
    }
    if fields.get("layout").is_some() {
        s.insert("kind", json!("page"));
    }
    if fields["kind"] == "picture" && fields["image"]["width"].is_number() {
        s.insert(
            "image_size",
            json!({"width":fields["image"]["width"],"height":fields["image"]["height"]}),
        );
    }
    let plain = text(&fields["text"]);
    if !plain.is_empty() {
        s.insert("text", json!(plain));
    }
    let notes = text(&fields["notes"]);
    if !notes.is_empty() {
        s.insert("notes", json!(notes));
    }
    if let Some(comments) = fields["comments"].as_array().filter(|v| !v.is_empty()) {
        s.insert("comments", json!(comments));
    }
    if let Some(rows) = fields["rows"].as_array() {
        s.insert(
            "rows",
            json!(
                rows.iter()
                    .map(|r| r["cells"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|c| text(&c["text"]))
                        .collect::<Vec<_>>())
                    .collect::<Vec<_>>()
            ),
        );
        s.insert("row_count", json!(rows.len()));
        s.insert(
            "column_count",
            json!(fields["columns"].as_array().map_or(0, Vec::len)),
        );
    }
    if let Some(children) = node["children"].as_array().filter(|v| !v.is_empty()) {
        s.insert(
            "children",
            json!(children.iter().map(summary).collect::<Vec<_>>()),
        );
    }
    json!(s)
}

pub(super) fn change(c: &mut Change) {
    if matches!(c.prop.as_str(), "added" | "deleted")
        && (c.before.get("fields").is_some() || c.after.get("fields").is_some())
    {
        if !c.before.is_null() {
            c.before = summary(&c.before);
        }
        if !c.after.is_null() {
            c.after = summary(&c.after);
        }
        return;
    }
    if c.before == c.after
        || matches!(c.prop.as_str(), "sections" | "shows")
        || ((c.before.is_null() || c.after.is_null()) && !(xml(&c.before) || xml(&c.after)))
        || c.prop == "order" && c.before.is_object()
        || matches!(
            c.prop.as_str(),
            "comment_added"
                | "comment_deleted"
                | "row_added"
                | "row_deleted"
                | "column_added"
                | "column_deleted"
        )
    {
        return;
    }
    if c.prop == "layout" {
        if let Some(items) = c
            .details
            .get_mut("added_placeholders")
            .and_then(Value::as_array_mut)
        {
            for item in items {
                *item = summary(item);
            }
        }
        return;
    }
    if c.prop == "chart"
        && let Some(series) = c.before["chart"]["series"].as_array()
    {
        let names = series.iter().map(|s| s["name"].clone()).collect::<Vec<_>>();
        if c.details.is_null() {
            c.details = json!({});
        }
        c.details["series"] = json!(names);
        c.details["categories"] = c.before["chart"]["categories"].clone();
        if series.iter().any(|s| s["categories"].is_array()) {
            c.details["series_categories"] =
                json!(series.iter().map(|s| &s["categories"]).collect::<Vec<_>>());
        }
    }
    let mut all = leaves(&c.before, &c.after);
    // 模型和 XML 缓存的同一数据点只展示一次。用图型内的系列次序和缓存
    // 的显式 idx 对应到模型，前后值完全一样才去掉重复项。
    if c.prop == "chart" {
        let model_path = |v: &Value, parts: &[&str]| -> Option<String> {
            let extra = &v["extra"];
            let chart = children(&extra.get("xml").unwrap_or(extra)[3]);
            let plot = children(&chart.get("c:chart")?[3]);
            let groups = plot.get("c:plotArea")?[3].as_array()?;
            let series_count = |group: &Value| {
                group[3]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|n| n[0] == "c:ser")
                    .count()
            };
            if groups.iter().map(series_count).sum::<usize>()
                != v["chart"]["series"].as_array()?.len()
            {
                return None;
            }
            let mut group = None;
            let mut offset = 0;
            for g in groups {
                if g[0] == parts[4] {
                    if group.is_some() {
                        return None;
                    }
                    group = Some((g, offset));
                }
                offset += series_count(g);
            }
            let (group, offset) = group?;
            let series = if parts[5] == "c:ser" {
                1
            } else {
                parts[5]
                    .strip_prefix("c:ser[")?
                    .strip_suffix(']')?
                    .parse::<usize>()
                    .ok()?
            };
            let mut node = group;
            for part in &parts[5..10] {
                node = *children(&node[3]).get(*part)?;
            }
            let point = node[1]["idx"].as_str()?.parse::<usize>().ok()? + 1;
            let orders = groups
                .iter()
                .flat_map(|g| g[3].as_array().into_iter().flatten())
                .filter(|n| n[0] == "c:ser")
                .map(|n| {
                    children(&n[3])
                        .get("c:order")
                        .and_then(|n| n[1]["val"].as_str())
                        .and_then(|v| v.parse::<u32>().ok())
                });
            let rank = crate::model::chart::series_order(orders)
                .iter()
                .position(|&i| i == offset + series - 1)?
                + 1;
            Some(format!("chart/series/{rank}/values/{point}"))
        };
        let duplicate: BTreeSet<_> = all
            .iter()
            .filter_map(|l| {
                let path = l
                    .path
                    .strip_prefix("extra/xml/")
                    .map(|tail| format!("extra/{tail}"));
                let parts: Vec<_> = path.as_deref().unwrap_or(&l.path).split('/').collect();
                if !parts.starts_with(&["extra", "c:chartSpace", "c:chart", "c:plotArea"])
                    || parts.len() != 12
                    || parts[6..9] != ["c:val", "c:numRef", "c:numCache"]
                    || parts[10..] != ["c:v", "文字"]
                {
                    return None;
                }
                let path = model_path(&c.before, &parts)?;
                if model_path(&c.after, &parts).as_deref() != Some(&path) {
                    return None;
                }
                all.iter()
                    .any(|other| {
                        other.path == path && other.before == l.before && other.after == l.after
                    })
                    .then(|| l.path.clone())
            })
            .collect();
        all.retain(|l| !duplicate.contains(&l.path));
    }
    // 主题色、主题字体在模型里已经各列一条，XML 里的同一处不再说一遍。
    if c.prop == "theme" {
        let color = |v: &Value, i: &str| {
            let i = i.parse::<usize>().ok()?.checked_sub(1)?;
            v["theme"]["colors"][i][0].as_str().map(str::to_owned)
        };
        let mut duplicate = BTreeSet::new();
        for leaf in &all {
            let parts: Vec<_> = leaf.path.split('/').collect();
            let (suffix, rgb) = match parts.as_slice() {
                ["theme", "colors", i, "2"] => {
                    let Some(name) = color(&c.after, i) else {
                        continue;
                    };
                    (format!("/a:clrScheme/a:{name}/a:srgbClr/@val"), true)
                }
                ["theme", kind, script]
                    if matches!(*kind, "major" | "minor")
                        && matches!(*script, "latin" | "ea" | "cs") =>
                {
                    (
                        format!("/a:fontScheme/a:{kind}Font/a:{script}/@typeface"),
                        false,
                    )
                }
                _ => continue,
            };
            let same = |x: &Value, y: &Value| {
                if rgb {
                    x.as_str()
                        .zip(y.as_str())
                        .is_some_and(|(x, y)| x.trim_start_matches('#').eq_ignore_ascii_case(y))
                } else {
                    x == y
                }
            };
            for other in &all {
                if other.path.starts_with("extra/")
                    && other.path.ends_with(&suffix)
                    && same(&leaf.before, &other.before)
                    && same(&leaf.after, &other.after)
                {
                    duplicate.insert(other.path.clone());
                }
            }
        }
        all.retain(|l| !duplicate.contains(&l.path));
        for leaf in &mut all {
            let parts: Vec<_> = leaf.path.split('/').collect();
            if let ["theme", "colors", i, "2"] = parts.as_slice()
                && let Some(name) = color(&c.after, i)
            {
                leaf.path = format!("theme/colors/{name}");
            }
        }
    }
    if all.is_empty() {
        return;
    }
    if all.len() == 1 {
        let leaf = all.into_iter().next().unwrap();
        if !leaf.path.is_empty() {
            if c.details.is_null() {
                c.details = json!({});
            }
            c.details["path"] = json!(leaf.path);
        }
        c.before = leaf.before;
        c.after = leaf.after;
    } else {
        c.before = json!(
            all.iter()
                .map(|l| (&l.path, &l.before))
                .collect::<BTreeMap<_, _>>()
        );
        c.after = json!(
            all.iter()
                .map(|l| (&l.path, &l.after))
                .collect::<BTreeMap<_, _>>()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn xml_paths_and_array_insertion() {
        let a = json!(["a:ln",{"w":"1"},"",[["a:solidFill",{},"",[]]]]);
        let b = json!(["a:ln",{"w":"2"},"",[["a:solidFill",{},"",[]],["a:round",{},"",[]]]]);
        let d = leaves(&a, &b);
        assert_eq!(d[0].path, "a:ln/@w");
        assert_eq!(d[1].path, "a:ln/a:round");
        let v = leaves(&json!(["A", "C"]), &json!(["A", "B", "C"]));
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].after, "B");
    }
}
