//! 表格、段落与字符范围的差异。
use super::{Readback, diff::Place, pair};
use serde_json::{Value, json};
fn cell_text(cell: &Value) -> String {
    cell["text"]["paras"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}
/// 存在双向唯一的身份时，它优先于内容证据。
pub(super) fn identities(
    a: &[Option<String>],
    b: &[Option<String>],
) -> (Vec<Option<usize>>, Vec<Option<usize>>) {
    let unique = |ids: &[Option<String>]| {
        let mut map = std::collections::BTreeMap::new();
        for (i, id) in ids.iter().enumerate() {
            if let Some(id) = id {
                map.entry(id.clone())
                    .and_modify(|v| *v = None)
                    .or_insert(Some(i));
            }
        }
        map
    };
    let (old, new) = (unique(a), unique(b));
    let (mut left, mut right) = (vec![None; a.len()], vec![None; b.len()]);
    for (id, index) in old {
        if let (Some(i), Some(Some(j))) = (index, new.get(&id)) {
            left[i] = Some(*j);
            right[*j] = Some(i);
        }
    }
    (left, right)
}
pub(super) fn compare_rows(
    place: Place<'_>,
    out: &mut Readback,
    cancel: &engine_core::Cancel,
) -> crate::Result<()> {
    let (Some(old), Some(new)) = (place.old, place.new) else {
        return Ok(());
    };
    let (Some(a), Some(b)) = (old.get("rows").as_array(), new.get("rows").as_array()) else {
        return Ok(());
    };
    let (Some(ac), Some(bc)) = (old.get("columns").as_array(), new.get("columns").as_array())
    else {
        return Ok(());
    };
    let column = |rows: &[Value], c: usize| {
        rows.iter()
            .map(|r| cell_text(&r["cells"][c]))
            .collect::<Vec<_>>()
    };
    let (at, bt) = (
        (0..ac.len()).map(|c| column(a, c)).collect::<Vec<_>>(),
        (0..bc.len()).map(|c| column(b, c)).collect::<Vec<_>>(),
    );
    let (left, right) = identities(&old.column_ids, &new.column_ids);
    let cols = pair::align(ac.len(), bc.len(), |i, j| {
        let (x, y) = (
            left.get(i).copied().flatten(),
            right.get(j).copied().flatten(),
        );
        if x.is_some() || y.is_some() {
            x == Some(j) && y == Some(i)
        } else {
            at[i] == bt[j]
                || at[i].first().is_some_and(|t| {
                    !t.is_empty()
                        && bt[j].first() == Some(t)
                        && at.iter().filter(|c| c.first() == Some(t)).count() == 1
                        && bt.iter().filter(|c| c.first() == Some(t)).count() == 1
                })
        }
    });
    let common: Vec<_> = cols
        .iter()
        .filter_map(|(i, j)| Some(((*i)?, (*j)?)))
        .collect();
    let row_text = |rows: &[Value], r: usize, old: bool| {
        common
            .iter()
            .map(|(i, j)| cell_text(&rows[r]["cells"][if old { *i } else { *j }]))
            .collect::<Vec<_>>()
    };
    let (left, right) = identities(&old.row_ids, &new.row_ids);
    let rows = pair::align(a.len(), b.len(), |i, j| {
        let (x, y) = (
            left.get(i).copied().flatten(),
            right.get(j).copied().flatten(),
        );
        if x.is_some() || y.is_some() {
            x == Some(j) && y == Some(i)
        } else {
            row_text(a, i, true) == row_text(b, j, false)
        }
    });
    for (i, j) in &cols {
        cancel.check()?;
        match (i, j) {
            (Some(i), Some(j)) => {
                place.emit(
                    out,
                    "geometry",
                    &format!("第 {} 列列宽", j + 1),
                    &ac[*i],
                    &bc[*j],
                );
                place.emit(
                    out,
                    "format",
                    &format!("第 {} 列其余属性", j + 1),
                    &old.get("column_extra")[*i],
                    &new.get("column_extra")[*j],
                );
            }
            (Some(i), None) => out.push(
                "objects",
                place.change(
                    &format!("第 {} 列", i + 1),
                    "column_deleted",
                    json!(at[*i]),
                    Value::Null,
                ),
            ),
            (None, Some(j)) => out.push(
                "objects",
                place.change(
                    &format!("第 {} 列", j + 1),
                    "column_added",
                    Value::Null,
                    json!(bt[*j]),
                ),
            ),
            _ => {}
        }
    }
    for (i, j) in &rows {
        cancel.check()?;
        match (i, j) {
            (Some(i), Some(j)) => {
                place.emit(
                    out,
                    "geometry",
                    &format!("第 {} 行行高", j + 1),
                    &a[*i]["height"],
                    &b[*j]["height"],
                );
                place.emit(
                    out,
                    "format",
                    &format!("第 {} 行其余属性", j + 1),
                    &a[*i]["extra"],
                    &b[*j]["extra"],
                );
                for (u, v) in &common {
                    let (x, y) = (&a[*i]["cells"][*u], &b[*j]["cells"][*v]);
                    let cell = crate::read::render::cell_address(j + 1, *v);
                    let (before, after) = (cell_text(x), cell_text(y));
                    place.emit(
                        out,
                        "objects",
                        &format!("格 {cell} 文字"),
                        &json!(before),
                        &json!(after),
                    );
                    let (mut before, mut after) = (x.clone(), y.clone());
                    let paras = |v: &Value| v["text"]["paras"].as_array().cloned();
                    if let (Some(old), Some(new)) = (paras(x), paras(y))
                        && old.len() == new.len()
                    {
                        // 段数一样：照段落的办法逐段、逐字比，带上是哪几个字。
                        let prefix = format!("格 {cell} ");
                        let inner = place.within(&prefix);
                        for (k, (p, q)) in old.iter().zip(&new).enumerate() {
                            inner.emit(
                                out,
                                "format",
                                &format!("第 {} 段段落格式", k + 1),
                                &p["format"],
                                &q["format"],
                            );
                            character_changes(p, q, k + 1, inner, "format", out, |_| false);
                        }
                        before["text"]["paras"] = Value::Null;
                        after["text"]["paras"] = Value::Null;
                    } else {
                        for val in [&mut before, &mut after] {
                            for p in val["text"]["paras"].as_array_mut().into_iter().flatten() {
                                p["text"] = Value::Null;
                                for r in p["runs"].as_array_mut().into_iter().flatten() {
                                    r["len"] = Value::Null;
                                }
                            }
                        }
                    }
                    place.emit(out, "format", &format!("格 {cell} 格式"), &before, &after);
                }
            }
            (Some(i), None) => out.push(
                "objects",
                place.change(
                    &format!("第 {} 行", i + 1),
                    "row_deleted",
                    json!(
                        (0..ac.len())
                            .map(|c| cell_text(&a[*i]["cells"][c]))
                            .collect::<Vec<_>>()
                    ),
                    Value::Null,
                ),
            ),
            (None, Some(j)) => out.push(
                "objects",
                place.change(
                    &format!("第 {} 行", j + 1),
                    "row_added",
                    Value::Null,
                    json!(
                        (0..bc.len())
                            .map(|c| cell_text(&b[*j]["cells"][c]))
                            .collect::<Vec<_>>()
                    ),
                ),
            ),
            _ => {}
        }
    }
    // 相邻的配对行列限定边界。增删产生的两侧边分别与原边核对。
    let rb: Vec<_> = rows
        .iter()
        .filter_map(|(i, j)| Some(((*i)?, (*j)?)))
        .collect();
    let old_b = old.get("table_borders");
    let new_b = new.get("table_borders");
    let boundary = |pairs: &[(usize, usize)], old_len: usize, new_len: usize| {
        let mut result = Vec::new();
        let mut previous = (0, 0);
        for (i, j) in pairs.iter().copied().chain([(old_len, new_len)]) {
            let (a, b) = previous;
            // 增删区内的每条边都与另一侧的原边比较。
            for k in 0..=(i - a).max(j - b) {
                result.push(((a + k).min(i), (b + k).min(j)));
            }
            previous = (i + 1, j + 1);
        }
        result
    };
    let mut edges_before = serde_json::Map::new();
    let mut edges_after = serde_json::Map::new();
    // 一条边在每一格都是同一种变法的只说一次。
    let mut edge = |name: String, cells: Vec<(String, &Value, &Value)>| {
        let same = cells
            .windows(2)
            .all(|w| (w[0].1, w[0].2) == (w[1].1, w[1].2));
        for (cell, x, y) in cells.into_iter().take(if same { 1 } else { usize::MAX }) {
            if x != y {
                let key = if same {
                    name.clone()
                } else {
                    format!("{name}（{cell}）")
                };
                edges_before.insert(key.clone(), x.clone());
                edges_after.insert(key, y.clone());
            }
        }
    };
    let line = |at: usize, len: usize, unit: &str, ends: [&str; 2]| match at {
        0 => format!("{}边线", ends[0]),
        _ if at == len => format!("{}边线", ends[1]),
        _ => format!("第 {at}、{} {unit}之间的线", at + 1),
    };
    for horizontal in [true, false] {
        let (axis, across, pairs, other, old_len, new_len, unit, cross, ends) = if horizontal {
            (
                "horizontal",
                &cols,
                &rb,
                &common,
                a.len(),
                b.len(),
                "行",
                "列",
                ["上", "下"],
            )
        } else {
            (
                "vertical",
                &rows,
                &common,
                &rb,
                ac.len(),
                bc.len(),
                "列",
                "行",
                ["左", "右"],
            )
        };
        let index = |at: usize, cell: usize, width: usize| {
            if horizontal {
                at * width + cell
            } else {
                cell * (width + 1) + at
            }
        };
        for (from, to) in boundary(pairs, old_len, new_len) {
            cancel.check()?;
            let before = line(from, old_len, unit, ends);
            let after = line(to, new_len, unit, ends);
            let name = if before == after {
                after
            } else {
                format!("{before} → {after}")
            };
            edge(
                name,
                other
                    .iter()
                    .map(|&(i, j)| {
                        (
                            format!("第 {} {cross}", j + 1),
                            &old_b[axis][index(from, i, ac.len())],
                            &new_b[axis][index(to, j, bc.len())],
                        )
                    })
                    .collect(),
            );
        }
        // 与增删方向垂直的边没有对应格子，按原稿或修改稿的位置单列。
        for (k, &(i, j)) in across.iter().enumerate() {
            cancel.check()?;
            let (cell, len, width, borders, action) = match (i, j) {
                (Some(i), None) => (i, old_len, ac.len(), old_b, "删除"),
                (None, Some(j)) => (j, new_len, bc.len(), new_b, "新增"),
                _ => continue,
            };
            for at in 0..=len {
                let v = &borders[axis][index(at, cell, width)];
                // 只有相邻的已配格才能解释线型；两条新增线互相不能作证。
                let copied=[k.checked_sub(1),Some(k+1)].into_iter().flatten()
                    .filter_map(|k|across.get(k))
                    .any(|&(x,y)|matches!((x,y),(Some(x),Some(y)) if borders[axis][index(at,if i.is_some(){x}else{y},width)]==*v));
                if v.is_null() || copied {
                    continue;
                }
                let (x, y) = if i.is_some() {
                    (v, &Value::Null)
                } else {
                    (&Value::Null, v)
                };
                edge(
                    format!(
                        "{action}第 {} {cross}的{}",
                        cell + 1,
                        line(at, len, unit, ends)
                    ),
                    vec![(String::new(), x, y)],
                );
            }
        }
    }
    place.emit(
        out,
        "objects",
        "table_borders",
        &json!(edges_before),
        &json!(edges_after),
    );
    Ok(())
}
pub(super) fn text_changes(
    a: &Value,
    b: &Value,
    place: Place<'_>,
    section: &str,
    upstream: bool,
    out: &mut Readback,
) -> bool {
    if a == b {
        return false;
    }
    if a.is_null() || b.is_null() {
        place.emit(out, section, "text", a, b);
        return false;
    }
    let (Some(aa), Some(bb)) = (a["paras"].as_array(), b["paras"].as_array()) else {
        place.emit(out, section, "text", a, b);
        return false;
    };
    let mut explained = false;
    let mut declarations = std::collections::BTreeMap::new();
    let format_section = if section == "text" { "format" } else { section };
    place.emit(out, format_section, "text_body", &a["format"], &b["format"]);
    let start = out.sections.get(format_section).map_or(0, Vec::len);
    for (oi, ni) in pair::align(aa.len(), bb.len(), |i, j| aa[i]["text"] == bb[j]["text"]) {
        let i = ni.or(oi).unwrap_or(0);
        let (Some(x), Some(y)) = (oi.and_then(|i| aa.get(i)), ni.and_then(|i| bb.get(i))) else {
            place.emit(
                out,
                section,
                &format!("段 {}", i + 1),
                oi.and_then(|i| aa.get(i)).unwrap_or(&Value::Null),
                ni.and_then(|i| bb.get(i)).unwrap_or(&Value::Null),
            );
            continue;
        };
        let old = x["text"].as_str().unwrap_or("");
        let new = y["text"].as_str().unwrap_or("");
        if old != new {
            let (a, b) = (
                old.chars().collect::<Vec<_>>(),
                new.chars().collect::<Vec<_>>(),
            );
            for (r, s) in text_spans(&a, &b) {
                let before: String = a[r.clone()].iter().collect();
                let after: String = b[s.clone()].iter().collect();
                let context: String = a[r.start.saturating_sub(8)..(r.end + 8).min(a.len())]
                    .iter()
                    .collect();
                out.push(
                    section,
                    place.change(
                        &format!("第 {} 段，第 {} 字（{}）", i + 1, r.start + 1, context),
                        "text",
                        json!(before),
                        json!(after),
                    ),
                );
            }
        }
        let level = y["format"]["level"].as_u64();
        // 先逐属性核对局部声明，再合并整段和整框。链接和字段种类不会继承。
        let mut inherited = |prop: &str| {
            if !upstream
                || level.is_none()
                || x["format"]["level"] != y["format"]["level"]
                || matches!(prop, "link" | "kind")
            {
                return false;
            }
            let (Some(old), Some(new)) = (place.old, place.new) else {
                return false;
            };
            let same = *declarations
                .entry((prop.to_owned(), level))
                .or_insert_with(|| {
                    super::uniform::declaration(old, prop, level)
                        == super::uniform::declaration(new, prop, level)
                });
            explained |= same;
            same
        };
        let mut format = x["format"].clone();
        if upstream {
            for key in [
                "align",
                "line",
                "before",
                "after",
                "bullet",
                "margin_left",
                "indent",
            ] {
                if format[key] != y["format"][key] && inherited(key) {
                    format[key] = y["format"][key].clone();
                }
            }
        }
        place.emit(
            out,
            format_section,
            &format!("第 {} 段段落格式", i + 1),
            &format,
            &y["format"],
        );
        character_changes(x, y, i + 1, place, format_section, out, inherited);
    }
    if let Some(items) = out.sections.get_mut(format_section) {
        let mut by_prop = std::collections::BTreeMap::<String, Vec<usize>>::new();
        for (i, c) in items.iter().enumerate().skip(start) {
            if c.details["range"].is_array() {
                by_prop.entry(c.prop.clone()).or_default().push(i);
            }
        }
        let mut remove = std::collections::BTreeSet::new();
        let total: usize = bb
            .iter()
            .map(|p| p["text"].as_str().unwrap_or("").chars().count())
            .sum();
        for (prop, indexes) in by_prop {
            if indexes.len() < 2 {
                continue;
            }
            let first = &items[indexes[0]];
            if !indexes.iter().all(|&i| items[i].after == first.after) {
                continue;
            }
            let covered: usize = indexes
                .iter()
                .map(|&i| {
                    let range = &items[i].details["range"];
                    (range[1].as_u64().unwrap() - range[0].as_u64().unwrap()) as usize
                })
                .sum();
            if covered != total {
                continue;
            }
            let same_before = indexes.iter().all(|&i| items[i].before == first.before);
            let before = if same_before {
                first.before.clone()
            } else {
                json!(
                    indexes
                        .iter()
                        .map(|&i| {
                            let c = &items[i];
                            (
                                format!(
                                    "第 {} 段 {}–{} 字",
                                    c.details["para"],
                                    c.details["range"][0].as_u64().unwrap() + 1,
                                    c.details["range"][1]
                                ),
                                c.before.clone(),
                            )
                        })
                        .collect::<std::collections::BTreeMap<_, _>>()
                )
            };
            let mut change = place.change(
                if bb.len() == 1 { "整段" } else { "整框" },
                &prop,
                before,
                first.after.clone(),
            );
            change.details = json!({"scope":if bb.len()==1 { "paragraph" } else { "frame" }, "ranges":indexes.iter().map(|&i| &items[i].details).collect::<Vec<_>>()});
            items[indexes[0]] = change;
            remove.extend(indexes.into_iter().skip(1));
        }
        let mut i = 0;
        items.retain(|_| {
            let keep = !remove.contains(&i);
            i += 1;
            keep
        });
    }
    explained
}

fn character_changes(
    a: &Value,
    b: &Value,
    para: usize,
    place: Place<'_>,
    section: &str,
    out: &mut Readback,
    mut inherited: impl FnMut(&str) -> bool,
) {
    let old: Vec<_> = a["text"].as_str().unwrap_or("").chars().collect();
    let new: Vec<_> = b["text"].as_str().unwrap_or("").chars().collect();
    fn styles(v: &Value) -> Vec<&Value> {
        v["runs"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|r| std::iter::repeat_n(&r["style"], r["len"].as_u64().unwrap_or(0) as usize))
            .collect()
    }
    let (old_styles, new_styles) = (styles(a), styles(b));
    if old_styles == new_styles {
        return;
    }
    let mut changes: std::collections::BTreeMap<String, Vec<(usize, usize, Value, Value)>> =
        std::collections::BTreeMap::new();
    let mut compare = |index: usize, x: &Value, y: &Value| {
        if x == y {
            return;
        }
        let xs = x["props"].as_object();
        let ys = y["props"].as_object();
        let keys = xs
            .into_iter()
            .flat_map(|v| v.keys())
            .chain(ys.into_iter().flat_map(|v| v.keys()))
            .map(String::as_str)
            .chain(["link", "kind"])
            .collect::<std::collections::BTreeSet<_>>();
        for key in keys {
            let (before, after) = if matches!(key, "link" | "kind") {
                (&x[key], &y[key])
            } else {
                (&x["props"][key], &y["props"][key])
            };
            if before == after {
                continue;
            }
            let list = changes.entry(key.into()).or_default();
            if let Some(last) = list.last_mut()
                && last.1 == index
                && last.2 == *before
                && last.3 == *after
            {
                last.1 += 1;
            } else {
                list.push((index, index + 1, before.clone(), after.clone()));
            }
        }
    };
    let (mut oi, mut ni) = (0, 0);
    let mut spans = text_spans(&old, &new);
    spans.push((old.len()..old.len(), new.len()..new.len()));
    for (ar, br) in spans {
        while oi < ar.start && ni < br.start {
            if let (Some(x), Some(y)) = (old_styles.get(oi), new_styles.get(ni)) {
                compare(ni, x, y);
            }
            oi += 1;
            ni += 1;
        }
        for n in 0..br.len() {
            let j = br.start + n;
            let Some(y) = new_styles.get(j) else {
                continue;
            };
            if n < ar.len() {
                if let Some(x) = old_styles.get(ar.start + n) {
                    compare(j, x, y);
                }
            } else {
                let left = ar.start.checked_sub(1).and_then(|i| old_styles.get(i));
                let right = old_styles.get(ar.end);
                if left == Some(y) || right == Some(y) {
                    continue;
                }
                if let Some(x) = left.or(right) {
                    compare(j, x, y);
                }
            }
        }
        oi = ar.end;
        ni = br.end;
    }
    for (prop, ranges) in changes {
        if inherited(&prop) {
            continue;
        }
        for (lo, hi, before, after) in ranges {
            let quote: String = new[lo.min(new.len())..hi.min(new.len())].iter().collect();
            let mut change =
                place.change(&format!("第 {para} 段「{quote}」"), &prop, before, after);
            change.details = json!({"para":para,"range":[lo,hi],"quote":quote});
            out.push(section, change);
        }
    }
}

/// 残项中只有字符范围随插入或删除平移，原有文字的格式未改。
pub(super) fn extra_shift_only(a: &Value, b: &Value, old: &Value, new: &Value) -> bool {
    let (Some(ap), Some(bp)) = (old["paras"].as_array(), new["paras"].as_array()) else {
        return false;
    };
    if ap.len() != 1 || bp.len() != 1 {
        return false;
    }
    let changes = super::narrow::leaves(a, b);
    if changes.is_empty()
        || changes.iter().any(|c| {
            !(c.path.contains("/chars/") && (c.path.ends_with("/2") || c.path.ends_with("/3")))
        })
    {
        return false;
    }
    let mut ax = Vec::new();
    let mut bx = Vec::new();
    fn ranges(v: &Value, out: &mut Vec<(usize, usize, Value)>) {
        if let Some(list) = v.as_array() {
            if list.first() == Some(&json!("chars")) && list.len() == 4 {
                out.push((
                    v[1].as_u64().unwrap_or(0) as usize,
                    v[2].as_u64().unwrap_or(0) as usize,
                    v[3].clone(),
                ));
            } else {
                for x in list {
                    ranges(x, out);
                }
            }
        }
    }
    ranges(a, &mut ax);
    ranges(b, &mut bx);
    if ax.len() != bx.len() {
        return false;
    }
    let old: Vec<_> = ap[0]["text"].as_str().unwrap_or("").chars().collect();
    let new: Vec<_> = bp[0]["text"].as_str().unwrap_or("").chars().collect();
    let alignment = pair::align(old.len(), new.len(), |i, j| old[i] == new[j]);
    for ((al, ah, av), (bl, bh, bv)) in ax.iter().zip(&bx) {
        if av != bv {
            return false;
        }
        let mut evidence = false;
        for &(i, j) in &alignment {
            if let (Some(i), Some(j)) = (i, j) {
                // 替换区的字也要核对是否仍落在范围内。只有未改的字能证明是平移。
                let marked = (*al..*ah).contains(&i);
                if marked != (*bl..*bh).contains(&j) {
                    return false;
                }
                evidence |= marked && old[i] == new[j];
            }
        }
        if !evidence {
            return false;
        }
    }
    true
}

/// 长段两端都改过时，先用中间的相同长片段分开，再用写入器的字差算法。
fn text_spans(a: &[char], b: &[char]) -> Vec<(std::ops::Range<usize>, std::ops::Range<usize>)> {
    if a.len().saturating_mul(b.len()) > 4_000_000 && a.len().min(b.len()) >= 128 {
        let head = a.len() / 2;
        let from = head.saturating_sub(32);
        let to = (head + 32).min(a.len());
        let anchor = &a[from..to];
        let at = if b.get(from..to) == Some(anchor) {
            Some(from)
        } else {
            let mut matches = b
                .windows(anchor.len())
                .enumerate()
                .filter(|(_, w)| *w == anchor)
                .map(|(i, _)| i);
            let hit = matches.next();
            if matches.next().is_none() { hit } else { None }
        };
        if let Some(at) = at {
            let mut first = text_spans(&a[..from], &b[..at]);
            let end = at + anchor.len();
            first.extend(
                text_spans(&a[to..], &b[end..])
                    .into_iter()
                    .map(|(r, s)| (r.start + to..r.end + to, s.start + end..s.end + end)),
            );
            return first;
        }
    }
    crate::edit::retext::diff(a, b)
}
