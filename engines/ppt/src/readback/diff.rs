use super::{
    Change, Readback,
    pair::{self, Pairs},
    snapshot::{Node, Snapshot},
    text::{compare_rows, text_changes},
};
use crate::Result;
use engine_core::Cancel;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Default)]
pub(super) struct Place<'a> {
    old_page: Option<usize>,
    page: Option<usize>,
    pub(super) old: Option<&'a Node>,
    pub(super) new: Option<&'a Node>,
    layer: Option<&'a str>,
    /// 元素里更细的位置，如「格 B2 」。
    prefix: Option<&'a str>,
}
impl<'a> Place<'a> {
    pub(super) fn within(self, prefix: &'a str) -> Self {
        Self {
            prefix: Some(prefix),
            ..self
        }
    }
    pub(super) fn change(self, label: &str, prop: &str, before: Value, after: Value) -> Change {
        let page = self
            .page
            .or(self.old_page)
            .map(|n| format!("第 {n} 页 "))
            .unwrap_or_default();
        let object = self
            .new
            .or(self.old)
            .map(|n| format!("「{}」（{}） ", n.label, n.id))
            .unwrap_or_default();
        Change {
            page: self.page,
            old_page: self.old_page,
            id: self.new.map(|n| n.id.clone()),
            old_id: self.old.map(|n| n.id.clone()),
            label: format!("{page}{object}{}{label}", self.prefix.unwrap_or_default())
                .trim_end()
                .to_owned(),
            prop: prop.into(),
            before,
            after,
            details: self
                .layer
                .map_or(Value::Null, |layer| json!({"layer":layer})),
        }
    }
    pub(super) fn emit(
        self,
        out: &mut Readback,
        section: &str,
        prop: &str,
        before: &Value,
        after: &Value,
    ) {
        if before != after {
            out.push(
                section,
                self.change("", prop, before.clone(), after.clone()),
            );
        }
    }
}

pub(super) fn compare(
    a: &Snapshot,
    b: &Snapshot,
    out: &mut Readback,
    cancel: &Cancel,
) -> Result<()> {
    if out.fingerprints.original == out.fingerprints.file {
        return Ok(());
    }
    let size = &a.settings["size"];
    let diagonal = (size["width"].as_i64().unwrap_or(1) as f64)
        .hypot(size["height"].as_i64().unwrap_or(1) as f64);
    let p = pair::pair(&a.pages, &b.pages, true, true, diagonal, cancel)?;
    let page_refs: BTreeMap<_, _> = p.matched.iter().map(|(i, j)| (i + 1, j + 1)).collect();
    for key in a
        .settings
        .keys()
        .chain(b.settings.keys())
        .collect::<BTreeSet<_>>()
    {
        let mut old = a.settings.get(key).unwrap_or(&Value::Null).clone();
        let mut new = b.settings.get(key).unwrap_or(&Value::Null).clone();
        if matches!(key.as_str(), "sections" | "shows") {
            // 加的、删的页在「页」里说；节和放映只比两边都有的页。
            let each = |list: &mut Value, keep: &dyn Fn(usize) -> Option<usize>| {
                for entry in list.as_array_mut().into_iter().flatten() {
                    if let Some(pages) = entry["pages"].as_array_mut() {
                        *pages = pages
                            .iter()
                            .filter_map(|p| keep(p.as_u64()? as usize).map(|n| json!(n)))
                            .collect();
                    }
                }
            };
            each(&mut old, &|n| page_refs.get(&n).copied());
            each(&mut new, &|n| {
                page_refs.values().any(|&v| v == n).then_some(n)
            });
        }
        remap(&mut old, "page", &page_refs);
        Place::default().emit(
            out,
            if matches!(key.as_str(), "size" | "sections" | "shows") {
                "pages"
            } else {
                "masters"
            },
            key,
            &old,
            &new,
        );
    }
    // 表格样式、全稿默认文字样式也是上游。
    let defaults_changed = ["table_styles", "presentation"]
        .iter()
        .any(|k| a.settings.get(*k) != b.settings.get(*k));
    let mut layout_refs = BTreeMap::new();
    let mut changed_layouts = BTreeSet::new();
    let votes: Vec<_> = p
        .matched
        .iter()
        .filter_map(|&(i, j)| {
            Some((
                a.pages[i].get("layout")[0].as_u64()? as usize,
                b.pages[j].get("layout")[0].as_u64()? as usize,
            ))
        })
        .collect();
    let masters = pair::layers(&a.masters, &b.masters, &votes, cancel)?;
    add_remove(
        &masters,
        &a.masters,
        &b.masters,
        Place::default(),
        "masters",
        out,
        false,
    );
    for (i, j) in masters.matched {
        let (old, new) = (&a.masters[i], &b.masters[j]);
        let before = out.sections.get("masters").map_or(0, Vec::len);
        let old_elements: Vec<_> = old
            .children
            .iter()
            .filter(|n| !n.id.contains("/L"))
            .cloned()
            .collect();
        let new_elements: Vec<_> = new
            .children
            .iter()
            .filter(|n| !n.id.contains("/L"))
            .cloned()
            .collect();
        let refs = master_elements(
            &old_elements,
            &new_elements,
            &new.id,
            old.get("theme") != new.get("theme") || old.get("styles") != new.get("styles"),
            diagonal,
            &page_refs,
            out,
            cancel,
        )?;
        master_fields(
            old,
            new,
            Place {
                old: Some(old),
                new: Some(new),
                layer: Some(&new.id),
                ..Place::default()
            },
            out,
            &page_refs,
            &refs,
            old.get("theme") != new.get("theme"),
        );
        let master_changed = out.sections.get("masters").map_or(0, Vec::len) > before;
        let old_layouts: Vec<_> = old
            .children
            .iter()
            .filter(|n| n.id.contains("/L"))
            .cloned()
            .collect();
        let new_layouts: Vec<_> = new
            .children
            .iter()
            .filter(|n| n.id.contains("/L"))
            .cloned()
            .collect();
        let lv: Vec<_> = p
            .matched
            .iter()
            .filter_map(|&(x, y)| {
                let l = a.pages[x].get("layout");
                let r = b.pages[y].get("layout");
                (l[0] == json!(i) && r[0] == json!(j)).then(|| {
                    (
                        l[1].as_u64().unwrap_or(0) as usize,
                        r[1].as_u64().unwrap_or(0) as usize,
                    )
                })
            })
            .collect();
        let layouts = pair::layers(&old_layouts, &new_layouts, &lv, cancel)?;
        add_remove(
            &layouts,
            &old_layouts,
            &new_layouts,
            Place::default(),
            "masters",
            out,
            false,
        );
        for (x, y) in layouts.matched {
            layout_refs.insert((i, x), (j, y));
            let (l, r) = (&old_layouts[x], &new_layouts[y]);
            let before = out.sections.get("masters").map_or(0, Vec::len);
            let refs = master_elements(
                &l.children,
                &r.children,
                &r.id,
                master_changed,
                diagonal,
                &page_refs,
                out,
                cancel,
            )?;
            master_fields(
                l,
                r,
                Place {
                    old: Some(l),
                    new: Some(r),
                    layer: Some(&r.id),
                    ..Place::default()
                },
                out,
                &page_refs,
                &refs,
                master_changed,
            );
            if master_changed || out.sections.get("masters").map_or(0, Vec::len) > before {
                changed_layouts.insert((i, x));
            }
        }
    }
    add_remove(&p, &a.pages, &b.pages, Place::default(), "pages", out, true);
    if let Some(changes) = out.sections.get_mut("pages") {
        for change in changes
            .iter_mut()
            .filter(|c| matches!(c.prop.as_str(), "added" | "deleted"))
        {
            let (snapshot, page, value) = if change.prop == "added" {
                (b, change.page, &mut change.after)
            } else {
                (a, change.old_page, &mut change.before)
            };
            let shows: Vec<_> = snapshot.settings["shows"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|show| {
                    show["pages"]
                        .as_array()
                        .is_some_and(|pages| pages.contains(&json!(page)))
                })
                .map(|show| &show["name"])
                .collect();
            if !shows.is_empty() {
                value["fields"]["shows"] = json!(shows);
            }
        }
    }

    for (i, j) in pair::moved(&p.matched) {
        out.push(
            "pages",
            Place {
                old_page: Some(i + 1),
                page: Some(j + 1),
                ..Place::default()
            }
            .change("挪页", "order", json!(i + 1), json!(j + 1)),
        );
    }
    for &(i, j) in &p.matched {
        cancel.check()?;
        let (x, y) = (&a.pages[i], &b.pages[j]);
        let place = Place {
            old_page: Some(i + 1),
            page: Some(j + 1),
            ..Place::default()
        };
        let layout_key = |n: &Node| {
            Some((
                n.get("layout")[0].as_u64()? as usize,
                n.get("layout")[1].as_u64()? as usize,
            ))
        };
        let old_layout = layout_key(x);
        let new_layout = layout_key(y);
        let layout = old_layout.and_then(|k| layout_refs.get(&k).copied()) == new_layout
            && old_layout.is_some() == new_layout.is_some();
        if !layout {
            let name = |s: &Snapshot, (m, l): (usize, usize)| {
                s.masters
                    .get(m)
                    .and_then(|m| m.children.iter().filter(|n| n.id.contains("/L")).nth(l))
                    .map(|n| json!({"name":n.label,"ref":n.id}))
                    .unwrap_or(Value::Null)
            };
            out.push(
                "pages",
                place.change(
                    "",
                    "layout",
                    old_layout.map_or(Value::Null, |k| name(a, k)),
                    new_layout.map_or(Value::Null, |k| name(b, k)),
                ),
            );
        }
        let refs = compare_elements(
            &x.children,
            &y.children,
            place,
            layout,
            old_layout.is_some_and(|key| changed_layouts.contains(&key))
                || !layout
                || defaults_changed,
            diagonal,
            &page_refs,
            out,
            cancel,
        )?;
        for key in x
            .fields
            .keys()
            .chain(y.fields.keys())
            .collect::<BTreeSet<_>>()
        {
            if matches!(
                key.as_str(),
                "layout" | "notes" | "notes_extra" | "comments"
            ) {
                continue;
            }
            if key == "background"
                && (!layout || old_layout.is_some_and(|key| changed_layouts.contains(&key)))
                && x.local["background"] == y.local["background"]
                && x.local["color_map"] == y.local["color_map"]
            {
                continue;
            }
            let mut old_value = x.get(key).clone();
            remap(&mut old_value, "page", &page_refs);
            remap(&mut old_value, "element", &refs);
            if key == "extra" {
                extra_change(place, "pages", key, &old_value, y.get(key), out);
            } else if matches!(
                key.as_str(),
                "hidden" | "background" | "relations" | "show_master_shapes"
            ) {
                place.emit(out, "pages", key, &old_value, y.get(key));
            } else {
                place.emit(out, "uncovered", key, &old_value, y.get(key));
            }
        }
        let before_notes = out.sections.get("notes").map_or(0, Vec::len);
        let mut old_notes = x.get("notes").clone();
        remap(&mut old_notes, "page", &page_refs);
        text_changes(&old_notes, y.get("notes"), place, "notes", false, out);
        if out.sections.get("notes").map_or(0, Vec::len) == before_notes {
            place.emit(out, "uncovered", "notes", &old_notes, y.get("notes"));
        }
        let mut notes_extra = x.get("notes_extra").clone();
        remap(&mut notes_extra, "page", &page_refs);
        place.emit(
            out,
            "notes",
            "notes_extra",
            &notes_extra,
            y.get("notes_extra"),
        );
        let mut comments = x.get("comments").clone();
        remap(&mut comments, "element", &refs);
        let before_comments = out.sections.values().map(Vec::len).sum::<usize>();
        let (old_nodes, new_nodes) = (flattened(&x.children), flattened(&y.children));
        // 字改过的元素：批注的起点跟着字移，不算换了地方。
        let edited: BTreeMap<_, _> = old_nodes
            .iter()
            .filter_map(|n| {
                let j = refs.get(&n.index)?;
                let other = new_nodes.iter().find(|m| m.index == *j)?;
                Some((*j, (n, other)))
            })
            .collect();
        let followed = super::comments::compare(
            &comments,
            y.get("comments"),
            place,
            &new_nodes,
            &edited,
            out,
        );
        if !followed && out.sections.values().map(Vec::len).sum::<usize>() == before_comments {
            place.emit(out, "uncovered", "comments", &comments, y.get("comments"));
        }
    }
    if let Some(changes) = out.sections.get_mut("masters") {
        for c in changes {
            let layer = c.details["layer"].as_str().map(str::to_owned);
            if let Some(layer) = layer {
                let used: Vec<_> = b
                    .pages
                    .iter()
                    .enumerate()
                    .filter_map(|(i, p)| {
                        let m = p.get("layout")[0].as_u64()?.checked_add(1)?;
                        let l = p.get("layout")[1].as_u64()?.checked_add(1)?;
                        let master = format!("M{m}");
                        let layout = format!("M{m}/L{l}");
                        (layer == master || layer == layout).then_some(i + 1)
                    })
                    .collect();
                if c.prop == "deleted" && c.old_id.as_deref() == Some(&layer) {
                    continue;
                }
                c.details["pages"] = json!(used);
                if used.is_empty() {
                    c.label.push_str("（没有页在用）");
                } else {
                    c.label.push_str(&format!(
                        "（影响第 {} 页）",
                        super::render::page_list(&used)
                    ));
                }
            }
        }
    }
    super::uniform::candidates(a, b, &p, out, cancel)?;
    if out.sections.values().all(Vec::is_empty) {
        out.push(
            "uncovered",
            Place::default().change(
                "规范内容有变化，未能归类",
                "content",
                Value::Null,
                Value::Null,
            ),
        );
    }
    Ok(())
}
fn unknown_nodes(value: &Value, out: &mut Vec<Value>) {
    if let Some(items) = value.as_array() {
        if items
            .first()
            .and_then(Value::as_str)
            .is_some_and(|n| n.starts_with('{'))
        {
            out.push(value.clone());
            return;
        }
        for item in items {
            unknown_nodes(item, out);
        }
    } else if let Some(items) = value.as_object() {
        for item in items.values() {
            unknown_nodes(item, out);
        }
    }
}
fn extra_change(
    place: Place<'_>,
    section: &str,
    prop: &str,
    before: &Value,
    after: &Value,
    out: &mut Readback,
) {
    let mut a = Vec::new();
    let mut b = Vec::new();
    unknown_nodes(before, &mut a);
    unknown_nodes(after, &mut b);
    let section = if a != b { "uncovered" } else { section };
    place.emit(out, section, prop, before, after);
}

fn master_fields(
    old: &Node,
    new: &Node,
    place: Place<'_>,
    out: &mut Readback,
    page_refs: &BTreeMap<usize, usize>,
    refs: &BTreeMap<usize, usize>,
    inherited: bool,
) {
    for key in old
        .fields
        .keys()
        .chain(new.fields.keys())
        .collect::<BTreeSet<_>>()
    {
        let mut old_value = old.get(key).clone();
        remap(&mut old_value, "page", page_refs);
        remap(&mut old_value, "element", refs);
        if inherited
            && key == "background"
            && old.local["background"] == new.local["background"]
            && old.local["color_map"] == new.local["color_map"]
        {
            continue;
        }
        if inherited && key == "styles" && old.local["styles"] == new.local["styles"] {
            continue;
        }
        if key == "theme_extra" && old.get("theme") != new.get("theme") {
            continue;
        }
        if key == "theme" && old.get("theme") != new.get("theme") {
            extra_change(
                place,
                "masters",
                "theme",
                &json!({"theme":old.get("theme"),"extra":old.get("theme_extra")}),
                &json!({"theme":new.get("theme"),"extra":new.get("theme_extra")}),
                out,
            );
        } else if matches!(key.as_str(), "extra" | "theme_extra") {
            extra_change(place, "masters", key, &old_value, new.get(key), out);
        } else if matches!(
            key.as_str(),
            "name"
                | "kind"
                | "background"
                | "styles"
                | "relations"
                | "theme"
                | "show_master_shapes"
        ) {
            place.emit(out, "masters", key, &old_value, new.get(key));
        } else {
            place.emit(out, "uncovered", key, &old_value, new.get(key));
        }
    }
}
#[allow(clippy::too_many_arguments)]
fn master_elements(
    a: &[Node],
    b: &[Node],
    layer: &str,
    inherited: bool,
    diagonal: f64,
    page_refs: &BTreeMap<usize, usize>,
    out: &mut Readback,
    cancel: &Cancel,
) -> Result<BTreeMap<usize, usize>> {
    let before: BTreeMap<_, _> = out
        .sections
        .iter()
        .map(|(k, v)| (k.clone(), v.len()))
        .collect();
    let refs = compare_elements(
        a,
        b,
        Place {
            layer: Some(layer),
            ..Place::default()
        },
        true,
        inherited,
        diagonal,
        page_refs,
        out,
        cancel,
    )?;
    let mut changes = Vec::new();
    for section in ["objects", "geometry", "text", "format"] {
        if let Some(entries) = out.sections.get_mut(section) {
            changes.extend(entries.drain(before.get(section).copied().unwrap_or(0)..));
        }
    }
    for mut change in changes {
        if change.details.is_null() {
            change.details = json!({});
        }
        change.details["layer"] = json!(layer);
        change.label = format!("{layer} {}", change.label);
        out.push("masters", change);
    }
    for section in ["uncovered", "unmatched"] {
        if let Some(entries) = out.sections.get_mut(section) {
            for change in entries
                .iter_mut()
                .skip(before.get(section).copied().unwrap_or(0))
            {
                if change.details.is_null() {
                    change.details = json!({});
                }
                change.details["layer"] = json!(layer);
                change.label = format!("{layer} {}", change.label);
            }
        }
    }
    Ok(refs)
}
fn add_remove(
    p: &Pairs,
    a: &[Node],
    b: &[Node],
    place: Place<'_>,
    section: &str,
    out: &mut Readback,
    pages: bool,
) {
    for (list, indices, old, ambiguous) in [
        (a, &p.removed, true, false),
        (b, &p.added, false, false),
        (a, &p.ambiguous_old, true, true),
        (b, &p.ambiguous_new, false, true),
    ] {
        for &i in indices {
            let n = &list[i];
            let mut place = place;
            if pages {
                if old {
                    place.old_page = Some(i + 1);
                } else {
                    place.page = Some(i + 1);
                }
            } else if old {
                place.old = Some(n);
            } else {
                place.new = Some(n);
            }
            if section == "masters" && place.layer.is_none() {
                place.layer = Some(&n.id);
            }
            out.push(
                if ambiguous { "unmatched" } else { section },
                place.change(
                    if ambiguous {
                        "对应关系不唯一"
                    } else if old {
                        if n.get("kind") == "group" && n.children.is_empty() {
                            "拆组"
                        } else {
                            "删除"
                        }
                    } else {
                        if n.get("kind") == "group" && n.children.is_empty() {
                            "组成组合"
                        } else {
                            "新增"
                        }
                    },
                    if old { "deleted" } else { "added" },
                    if old { n.content() } else { Value::Null },
                    if old { Value::Null } else { n.content() },
                ),
            );
        }
    }
}
fn inside(n: &Node, group: &Node) -> bool {
    n.id.strip_prefix(&group.id)
        .is_some_and(|rest| rest.starts_with('/'))
}
/// 整组一起加、一起删的只报组合，里面的不再各报一条。
fn group_roots(list: &[Node], indices: &[usize], kept: impl Fn(usize) -> bool) -> Vec<usize> {
    let whole = |g: usize| {
        list[g].get("kind") == "group"
            && (0..list.len()).all(|k| !inside(&list[k], &list[g]) || indices.contains(&k))
            && !kept(g)
    };
    indices
        .iter()
        .copied()
        .filter(|&i| {
            !indices
                .iter()
                .any(|&g| inside(&list[i], &list[g]) && whole(g))
        })
        .collect()
}
/// 组合没了、里面的还在：只说拆了组，不把还在的孩子写成删掉的。
fn without_kept(list: &[Node], kept: impl Fn(usize) -> bool) -> Vec<Node> {
    list.iter()
        .map(|n| {
            let mut n = n.clone();
            if n.get("kind") == "group" && (0..list.len()).any(|k| kept(k) && inside(&list[k], &n))
            {
                n.children.clear();
            }
            n
        })
        .collect()
}
/// 组合的孩子与普通元素一起配；身份仍带完整组合路径。
fn flattened(list: &[Node]) -> Vec<Node> {
    let mut result = Vec::new();
    let mut stack: Vec<_> = list.iter().rev().collect();
    while let Some(n) = stack.pop() {
        result.push(n.clone());
        stack.extend(n.children.iter().rev());
    }
    result
}
fn remap(value: &mut Value, key: &str, refs: &BTreeMap<usize, usize>) {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                if k == key
                    && let Some(n) = v.as_u64()
                {
                    *v = refs
                        .get(&(n as usize))
                        .map_or(json!({"deleted":n}), |v| json!(v));
                } else {
                    remap(v, key, refs);
                }
            }
        }
        Value::Array(list) => list.iter_mut().for_each(|v| remap(v, key, refs)),
        _ => {}
    }
}
/// 只在两端都是矩形且线框恰好是接点之间的包围框时，能由接点解释移动。
fn connector_explained(line: &Node, nodes: &[Node]) -> bool {
    let point = |end: &Value| -> Option<(i64, i64)> {
        let node = nodes
            .iter()
            .find(|n| Some(n.index as u64) == end["element"].as_u64())?;
        if node.get("shape") != "rect" {
            return None;
        }
        let frame = node.get("frame");
        if frame["rotation"].as_i64() != Some(0)
            || frame["flip_h"] == true
            || frame["flip_v"] == true
        {
            return None;
        }
        let (x, y, w, h) = (
            frame["x"].as_i64()?,
            frame["y"].as_i64()?,
            frame["width"].as_i64()?,
            frame["height"].as_i64()?,
        );
        Some(match end["site"].as_u64()? {
            0 => (x + w / 2, y),
            1 => (x, y + h / 2),
            2 => (x + w / 2, y + h),
            3 => (x + w, y + h / 2),
            _ => return None,
        })
    };
    let ends = line.get("connection");
    let (Some((x, y)), Some((u, v))) = (point(&ends[0]), point(&ends[1])) else {
        return false;
    };
    let f = line.get("frame");
    f["x"] == json!(x.min(u))
        && f["y"] == json!(y.min(v))
        && f["width"] == json!((x - u).abs())
        && f["height"] == json!((y - v).abs())
        && f["rotation"] == json!(0)
        && f["flip_h"] == json!(x > u)
        && f["flip_v"] == json!(y > v)
}
#[allow(clippy::too_many_arguments)]
fn compare_elements(
    a: &[Node],
    b: &[Node],
    place: Place<'_>,
    layout: bool,
    upstream: bool,
    diagonal: f64,
    page_refs: &BTreeMap<usize, usize>,
    out: &mut Readback,
    cancel: &Cancel,
) -> Result<BTreeMap<usize, usize>> {
    let (mut a, b) = (flattened(a), flattened(b));
    let mut p = pair::pair(&a, &b, false, layout, diagonal, cancel)?;
    let refs: BTreeMap<_, _> = p
        .matched
        .iter()
        .map(|&(i, j)| (a[i].index, b[j].index))
        .collect();
    if !layout {
        // 新版式的空占位符跟着换版式；保留内容证据在同一条里。
        if let Some(change) = out.sections.get_mut("pages").and_then(|v| {
            v.iter_mut()
                .rev()
                .find(|c| c.page == place.page && c.prop == "layout")
        }) {
            let added: Vec<_> = p
                .added
                .iter()
                .copied()
                .filter(|&j| {
                    !b[j].get("slot").is_null()
                        && b[j].body.is_empty()
                        && b[j].get("kind") == "shape"
                })
                .collect();
            if !added.is_empty() {
                change.details = json!({"added_placeholders":added.iter().map(|&j|b[j].content()).collect::<Vec<_>>()});
                p.added.retain(|j| !added.contains(j));
            }
        }
    }
    add_remove(
        &Pairs {
            removed: group_roots(&a, &p.removed, |i| p.matched.iter().any(|m| m.0 == i)),
            added: group_roots(&b, &p.added, |j| p.matched.iter().any(|m| m.1 == j)),
            ambiguous_old: p.ambiguous_old.clone(),
            ambiguous_new: p.ambiguous_new.clone(),
            matched: vec![],
        },
        &without_kept(&a, |i| p.matched.iter().any(|m| m.0 == i)),
        &without_kept(&b, |j| p.matched.iter().any(|m| m.1 == j)),
        place,
        "objects",
        out,
        false,
    );
    let moved = pair::moved(&p.matched);
    for (i, j) in moved {
        let place = Place {
            old: Some(&a[i]),
            new: Some(&b[j]),
            ..place
        };
        let neighbors = |list: &[Node], at: usize, old: bool| {
            let matched = |k: usize| {
                p.matched
                    .iter()
                    .any(|&(i, j)| if old { i == k } else { j == k })
            };
            json!({"below":(0..at).rev().find(|&k|matched(k)).map(|k|json!({"name":list[k].label,"id":list[k].id})),"above":(at+1..list.len()).find(|&k|matched(k)).map(|k|json!({"name":list[k].label,"id":list[k].id}))})
        };
        let before = neighbors(&a, i, true);
        let after = neighbors(&b, j, false);
        let old_rank = p.matched.iter().filter(|&&(k, _)| k < i).count();
        let new_rank = p.matched.iter().filter(|&&(_, k)| k < j).count();
        let direction = if new_rank > old_rank {
            "上移"
        } else {
            "下移"
        };
        let mut change = place.change(direction, "order", before, after);
        change.details = json!({"direction":direction});
        out.push("objects", change);
    }
    // 配对以后统一换算，逐格比较、局部声明和兜底比较都用同一份页引用。
    for &(i, _) in &p.matched {
        cancel.check()?;
        let node = &mut a[i];
        remap(&mut node.local, "page", page_refs);
        for v in node.fields.values_mut() {
            remap(v, "page", page_refs);
        }
    }
    for &(i, j) in &p.matched {
        cancel.check()?;
        let (x, y) = (&a[i], &b[j]);
        let place = Place {
            old: Some(x),
            new: Some(y),
            ..place
        };
        let old_parent = x.id.rsplit_once('/').map(|(p, _)| p);
        let new_parent = y.id.rsplit_once('/').map(|(p, _)| p);
        let mapped_parent = old_parent.and_then(|p_id| {
            p.matched
                .iter()
                .find(|&&(i, _)| a[i].id == p_id)
                .map(|&(_, j)| b[j].id.as_str())
        });
        let old_exists = old_parent.is_none() || mapped_parent.is_some();
        let new_exists = new_parent.is_none()
            || p.matched
                .iter()
                .any(|&(_, j)| Some(b[j].id.as_str()) == new_parent);
        if old_exists && new_exists && mapped_parent != new_parent {
            out.push(
                "objects",
                place.change(
                    if new_parent.is_none() {
                        "移出组合"
                    } else {
                        "放进组合"
                    },
                    "group",
                    json!(old_parent),
                    json!(new_parent),
                ),
            );
        }
        let inherited = upstream && x.local == y.local;
        let same_slot = x.get("slot")["kind"] == y.get("slot")["kind"]
            && x.get("slot")["idx"] == y.get("slot")["idx"];
        let derived = |prop: &str| {
            upstream
                && same_slot
                && super::uniform::declaration(x, prop, None)
                    == super::uniform::declaration(y, prop, None)
        };
        let table_begin = out.sections.values().map(Vec::len).sum::<usize>();
        if x.get("kind") == "table"
            && !inherited
            && ["rows", "columns", "table_borders", "column_extra"]
                .iter()
                .any(|k| x.get(k) != y.get(k))
        {
            compare_rows(place, out, cancel)?;
        }
        let table_reported = out.sections.values().map(Vec::len).sum::<usize>() > table_begin;
        let mut unexplained = Vec::new();
        let group_moved =
            x.id.rsplit_once('/')
                .zip(y.id.rsplit_once('/'))
                .is_some_and(|((old, _), (new, _))| {
                    p.matched.iter().any(|&(i, j)| {
                        a[i].id == old && b[j].id == new && a[i].get("frame") != b[j].get("frame")
                    })
                })
                && x.get("own_frame") == y.get("own_frame");
        for key in x
            .fields
            .keys()
            .chain(y.fields.keys())
            .collect::<BTreeSet<_>>()
        {
            let mut old_value = x.get(key).clone();
            remap(&mut old_value, "element", &refs);
            let (v, w) = (&old_value, y.get(key));
            if v == w {
                continue;
            }
            let field_begin = out.sections.values().map(Vec::len).sum::<usize>();
            match key.as_str() {
                "text" => {
                    if inherited {
                        continue;
                    }
                    let before = out.sections.get("text").map_or(0, Vec::len);
                    let derived_text =
                        text_changes(v, w, place, "text", upstream && same_slot, out);
                    if x.get("text")["format"]["autofit"] == "grow"
                        && x.get("frame")["height"] != y.get("frame")["height"]
                        && let Some(c) =
                            out.sections.get_mut("text").and_then(|v| v.get_mut(before))
                    {
                        c.label.push_str("（同时改变了高度）");
                        c.before = json!({"text":c.before,"height":x.get("frame")["height"]});
                        c.after = json!({"text":c.after,"height":y.get("frame")["height"]});
                    }
                    if derived_text {
                        continue;
                    }
                }
                "rows" | "columns" | "table_borders" | "column_extra"
                    if x.get("kind") == "table" =>
                {
                    if inherited || table_reported {
                        continue;
                    }
                }
                "diagram_drawing" => {
                    if x.get("diagram") == y.get("diagram") {
                        place.emit(out, "uncovered", "SmartArt 绘图缓存", v, w);
                    } else {
                        continue;
                    }
                }
                "chart_extra" => {
                    if x.get("chart") == y.get("chart") {
                        extra_change(place, "objects", "chart_style", v, w, out);
                    } else {
                        continue;
                    }
                }
                "chart" => extra_change(
                    place,
                    "objects",
                    "chart",
                    &json!({"chart":v,"extra":x.get("chart_extra")}),
                    &json!({"chart":w,"extra":y.get("chart_extra")}),
                    out,
                ),
                "frame" | "own_frame" => {
                    if inherited
                        || derived("frame") && x.get("own_frame") == y.get("own_frame")
                        || group_moved
                        || key == "own_frame"
                            && (x.get("frame") != y.get("frame")
                                || x.id.contains('/') != y.id.contains('/'))
                    {
                        continue;
                    }
                    // 裁切时 PowerPoint 同时调整可见外框，保留两个值。
                    let grow_text =
                        x.get("text")["format"]["autofit"] == "grow" && x.body != y.body;
                    if grow_text && key == "frame" {
                        let mut a = v.clone();
                        let mut b = w.clone();
                        if let Some(m) = a.as_object_mut() {
                            m.remove("height");
                        }
                        if let Some(m) = b.as_object_mut() {
                            m.remove("height");
                        }
                        if a == b {
                            continue;
                        }
                    }
                    if x.get("crop") != y.get("crop") {
                        continue;
                    }
                    if x.get("kind") == "connector" && key == "frame" {
                        let mut ends = x.get("connection").clone();
                        remap(&mut ends, "element", &refs);
                        if &ends == y.get("connection")
                            && connector_explained(x, &a)
                            && connector_explained(y, &b)
                            && x.get("shape") == y.get("shape")
                            && x.get("extra") == y.get("extra")
                        {
                            continue;
                        }
                    }
                    place.emit(out, "geometry", key, v, w);
                }
                "crop" => place.emit(
                    out,
                    "objects",
                    "crop",
                    &json!({"crop":v,"frame":x.get("frame")}),
                    &json!({"crop":w,"frame":y.get("frame")}),
                ),
                "connection" => {
                    let ends = |value: &Value, list: &[Node]| {
                        json!(value.as_array().into_iter().flatten().map(|j|{if j.is_null(){Value::Null}else{let node=j["element"].as_u64().and_then(|i|list.iter().find(|n|n.index==i as usize));json!({"name":node.map(|n|n.label.as_str()),"id":node.map(|n|n.id.as_str()),"site":j["site"]})}}).collect::<Vec<_>>())
                    };
                    let mut c = place.change("连接点", key, v.clone(), w.clone());
                    c.details =
                        json!({"old_ends":ends(x.get("connection"),&a),"new_ends":ends(w,&b)});
                    out.push("objects", c);
                }
                "fill" | "slot" => {
                    if inherited
                        || key == "fill" && derived("fill")
                        || key == "slot" && upstream && same_slot
                    {
                        continue;
                    }
                    place.emit(out, "format", key, v, w);
                }
                "extra" => {
                    if super::text::extra_shift_only(v, w, x.get("text"), y.get("text")) {
                        continue;
                    }
                    extra_change(place, "objects", "extra", v, w, out);
                }
                _ => place.emit(out, "objects", key, v, w),
            }
            if out.sections.values().map(Vec::len).sum::<usize>() == field_begin {
                unexplained.push(key.as_str());
            }
        }
        if !unexplained.is_empty() {
            out.push(
                "uncovered",
                place.change(
                    "规范内容有变化，未能归类",
                    &unexplained.join("、"),
                    json!(
                        unexplained
                            .iter()
                            .map(|k| (*k, x.get(k)))
                            .collect::<BTreeMap<_, _>>()
                    ),
                    json!(
                        unexplained
                            .iter()
                            .map(|k| (*k, y.get(k)))
                            .collect::<BTreeMap<_, _>>()
                    ),
                ),
            );
        }
    }
    Ok(refs)
}

#[cfg(all(test, feature = "samples"))]
mod tests {
    use super::*;
    #[test]
    fn unexplained_element_change_alongside_known_change() {
        let doc = crate::Document::open(crate::samples::report(), &crate::Open::default()).unwrap();
        let c = Cancel::new();
        let a = super::super::snapshot(&doc, &c).unwrap();
        let mut b = super::super::snapshot(&doc, &c).unwrap();
        let page = &mut b.pages[7];
        let table = page
            .children
            .iter_mut()
            .find(|n| n.get("kind") == "table")
            .unwrap();
        let rows = table.fields.get_mut("rows").unwrap();
        rows[2]["cells"][1]["text"]["paras"][0]["runs"][0]["len"] = json!(4);
        page.children[0].fields.insert("name".into(), json!("改名"));
        b.pages[1]
            .fields
            .insert("unknown_page_field".into(), json!(1));
        let comments = b.pages[2]
            .fields
            .get_mut("comments")
            .unwrap()
            .as_array_mut()
            .unwrap();
        assert!(comments.len() > 1);
        comments.reverse();
        b.masters[0]
            .fields
            .insert("unknown_master_field".into(), json!(2));
        let mut result = Readback {
            same_content: false,
            fingerprints: super::super::Fingerprints {
                original: a.fingerprint(),
                file: b.fingerprint(),
                original_sha256: String::new(),
                file_sha256: String::new(),
            },
            counts: BTreeMap::new(),
            sections: BTreeMap::new(),
            incomplete: vec![],
            warnings: vec![],
            uncovered: false,
            next: BTreeMap::new(),
        };
        compare(&a, &b, &mut result, &c).unwrap();
        assert!(result.sections.get("uncovered").is_some_and(|list| {
            list.iter()
                .any(|c| c.page == Some(8) && c.id.as_deref() == Some("3"))
        }));
        assert!(
            result.sections["uncovered"]
                .iter()
                .any(|c| c.page == Some(2) && c.prop == "unknown_page_field")
        );
        assert!(
            result.sections["uncovered"]
                .iter()
                .any(|c| c.prop == "unknown_master_field")
        );
        assert!(
            result.sections["uncovered"]
                .iter()
                .any(|c| c.page == Some(3) && c.prop == "comments")
        );
    }
}
