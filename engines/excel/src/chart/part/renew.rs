//! 换数据（`engines/ppt/docs/design.md` §9）：系列按名字沿用原来的颜色、图型、次坐标轴，单个点的设置跟着分类名走；
//! 引用、缓存、工作簿一起换；标题、图例、坐标轴、整图的标签不动。
use super::data::{Data, number};
use super::info::{Cache, cache, category};
use super::sheet::{self, CatNumbers, Grid, REPLACE, Refs};
use super::{Done, LABEL, Part, Stop, checked, editable, labels, look};
use crate::Cancel;
use crate::chart::combo::{self, Target};
use crate::chart::model::{self, ChartDoc, on};
use crate::chart::rework::{self, Plain, bad};
use crate::chart::style::{self, Ap, Paint};
use crate::chart::{build, combo::current};
use crate::value::{NumKind, OFFSET_1904, code_kind, number_text, parse_date};
use crate::xml::patch::{El, Patches, chart_fragment, parse};
use std::collections::{HashMap, HashSet};

/// 新旧系列怎么对上：新的第几个照原来的第几个。
#[derive(Debug, Default, PartialEq)]
pub(super) struct Pairs {
    pub(super) from: Vec<Option<usize>>,
    /// 按改名对上的 (原来的, 新的)。
    pub(super) renamed: Option<(usize, usize)>,
    /// 原来的里没有沿用的。
    pub(super) lost: Vec<usize>,
}

/// 先把两边都只有一个、名字一样的锁定（两边重名的个数一样时照先后对）；剩下的两边各只有一个，按改名；
/// 再多就说不准谁是谁，都当新的。
pub(super) fn pair(old: &[String], new: &[String]) -> Pairs {
    let mut out = Pairs {
        from: vec![None; new.len()],
        ..Pairs::default()
    };
    let spots = |all: &[String], n: &str| -> Vec<usize> {
        (0..all.len()).filter(|&i| all[i].trim() == n).collect()
    };
    let mut used: HashSet<usize> = HashSet::new();
    for (k, n) in new.iter().enumerate() {
        let (a, b) = (spots(old, n.trim()), spots(new, n.trim()));
        if !a.is_empty() && a.len() == b.len() {
            let nth = b.iter().position(|x| *x == k).unwrap_or(0);
            out.from[k] = Some(a[nth]);
            used.insert(a[nth]);
        }
    }
    let left: Vec<usize> = (0..old.len()).filter(|i| !used.contains(i)).collect();
    let fresh: Vec<usize> = (0..new.len()).filter(|k| out.from[*k].is_none()).collect();
    match (left.as_slice(), fresh.as_slice()) {
        ([a], [b]) => {
            out.from[*b] = Some(*a);
            out.renamed = Some((*a, *b));
        }
        _ => out.lost = left,
    }
    out
}

/// 换一张图的数据：`data` 是改完以后的整份。`workbook` 是原来的内嵌工作簿；没有的补一份、引用改指它。
pub fn set_data(
    xml: &str,
    workbook: Option<&[u8]>,
    data: &Data,
    cancel: Option<&Cancel>,
) -> Done<Part> {
    set_data_with_subtotals(xml, workbook, data, None, cancel)
}

/// 同批另给小计时，旧小计不用再按分类追踪。
pub fn set_data_with_subtotals(
    xml: &str,
    workbook: Option<&[u8]>,
    data: &Data,
    subtotals: Option<&[u32]>,
    cancel: Option<&Cancel>,
) -> Done<Part> {
    crate::cancel::check(cancel)?;
    data.check_size(xml.len(), cancel)?;
    if super::ex::read::is_ex(xml) {
        return super::extended::set_data(xml, workbook, data, subtotals, cancel);
    }
    let (plain, doc) = editable(xml)?;
    let plain = rework::stable_prefixes(&plain).ok_or_else(|| bad(LABEL))?;
    let root = parse(&plain).ok_or_else(|| bad(LABEL))?;
    let chart = root.child("chart").ok_or_else(|| bad(LABEL))?;
    let plots = model::plots(chart);
    let olds: Vec<(usize, &El)> = model::ordered(&plots);
    if let Some(why) = blocked(&root, &doc, &olds, workbook.is_some()) {
        return Err(format!("{why}，不能只换数据：{REPLACE}").into());
    }
    data.fits(&doc.kind)?;
    let mut notes: Vec<String> = vec![];
    let names: Vec<String> = doc
        .series
        .iter()
        .map(|s| s.name.clone().unwrap_or_default())
        .collect();
    let pairs = pair(&names, &data.names);
    let targets = aimed(&doc, &pairs, data, &names, &mut notes)?;

    // 分类：原来是数（日期、年份）、新的也全是，就接着当数写；别的一律是字。
    let cats: Vec<Cache> = olds
        .iter()
        .map(|(_, s)| cache(s.child("cat").or_else(|| s.child("xVal")), &plain))
        .collect();
    let shift = if on(&root, "date1904") {
        OFFSET_1904
    } else {
        0.0
    };
    let first = cats.first().ok_or_else(|| bad(LABEL))?;
    let numbers = cat_numbers(&doc.kind, first, data, shift);

    let moves: Vec<_> = cats
        .iter()
        .map(|old| {
            crate::cancel::check(cancel)?;
            Ok(
                if let Some((nums, _)) = &numbers
                    && old.numeric
                {
                    let key = |n: Option<f64>| {
                        n.map_or(String::new(), |n| {
                            if n == 0.0 { "0".into() } else { n.to_string() }
                        })
                    };
                    follow(
                        &old.points
                            .iter()
                            .map(|p| key(p.as_deref().and_then(|t| number(t.trim()))))
                            .collect::<Vec<_>>(),
                        &nums.iter().map(|&n| key(n)).collect::<Vec<_>>(),
                    )
                } else {
                    let original: Vec<String> = old
                        .points
                        .iter()
                        .map(|p| {
                            p.as_deref()
                                .map_or(String::new(), |t| category(t, old, shift))
                        })
                        .collect();
                    follow(&original, &data.cats)
                },
            )
        })
        .collect::<crate::Result<_>>()?;
    let ambiguous = plots.iter().enumerate().any(|(p, plot)| {
        if plot.path(&["dLbls", "dLbl"]).is_none() {
            return false;
        }
        let mut inherited = olds
            .iter()
            .enumerate()
            .filter(|(_, (i, s))| *i == p && s.child("dLbls").is_none())
            .map(|(i, _)| &moves[i]);
        inherited
            .next()
            .is_some_and(|first| inherited.any(|m| m != first))
    });
    let plain = if ambiguous {
        let label_bytes: usize = plots
            .iter()
            .filter_map(|p| {
                let labels = p.child("dLbls")?;
                labels.child("dLbl")?;
                Some(
                    (labels.end - labels.start)
                        * p.kids("ser").filter(|s| s.child("dLbls").is_none()).count(),
                )
            })
            .sum();
        data.check_size(plain.len() + label_bytes, cancel)?;
        notes.push("有绘图元素的系列原来的分类不同，逐点标签分别搬到系列里".into());
        labels::sunk(&plain, true)?
    } else {
        plain
    };
    let root = parse(&plain).ok_or_else(|| bad(LABEL))?;
    let chart = root.child("chart").ok_or_else(|| bad(LABEL))?;
    let plots = model::plots(chart);
    let olds = model::ordered(&plots);

    // 放在工作簿的哪一块。
    let place = match workbook {
        None => None,
        Some(_) => {
            let refs: Vec<Refs> = doc
                .series
                .iter()
                .zip(&olds)
                .zip(&cats)
                .map(|((i, (_, s)), c)| Refs {
                    name: i.name_ref.clone(),
                    cats: c.reference.clone(),
                    values: cache(s.child("val").or_else(|| s.child("yVal")), &plain).reference,
                })
                .collect();
            Some(sheet::locate(&refs, false)?)
        }
    };
    let grid = place.as_ref().map_or_else(Grid::fresh, |p| p.grid.clone());

    // 每个系列的新数据；格式码照原来的，新加的照第一个沿用的。
    let format_of = |o: usize| cache(value_of(olds[o].1), &plain).format;
    let common = pairs
        .from
        .iter()
        .flatten()
        .next()
        .copied()
        .or(Some(0))
        .and_then(format_of);
    let mut extra = 0usize;
    for from in &pairs.from {
        let val_format = from.map_or(common.clone(), format_of);
        extra += 5
            * (val_format.as_ref().map_or(0, String::len)
                + numbers
                    .as_ref()
                    .and_then(|n| n.1.as_ref())
                    .map_or(0, String::len)
                + grid.sheet.len() * 3);
        extra += root.prefix().len() * (8 * data.points() + 64);
        crate::cancel::check(cancel)?;
        if extra > super::MAX_CHART_XML {
            return Err(crate::Error::too_large(super::MAX_CHART_XML as u64).into());
        }
    }
    data.check_size(plain.len() + extra, cancel)?;
    let mut series = data.series_at(&grid, numbers.clone(), cancel)?;
    for (s, from) in series.iter_mut().zip(&pairs.from) {
        s.format = from.map_or(common.clone(), format_of);
    }
    let formats: Vec<Option<String>> = series.iter().map(|s| s.format.clone()).collect();

    // 单个点跟着分类名走：同名的照第几次出现对。
    let old_cats: Vec<String> = first
        .points
        .iter()
        .map(|p| {
            p.as_deref()
                .map_or(String::new(), |t| category(t, first, shift))
        })
        .collect();

    let (cp, (ap, declare)) = (root.prefix().to_string(), style::drawing_prefix(&root));
    let a = Ap { ap: &ap, declare };
    let metas = &doc.plots;
    let idx_of = |s: &El| -> Option<u32> { s.child("idx")?.attr("val")?.trim().parse().ok() };
    let mut idx: HashSet<u32> = pairs
        .from
        .iter()
        .flatten()
        .filter_map(|o| idx_of(olds[*o].1))
        .collect();
    let mut colors: Vec<Paint> = pairs
        .from
        .iter()
        .flatten()
        .map(|o| {
            let (p, s) = olds[*o];
            style::own_color(s, &metas[p].kind)
                // 自己没写颜色的，PowerPoint 按编号给。
                .unwrap_or_else(|| style::accent(idx_of(s).unwrap_or(0) as usize))
        })
        .collect();
    let mut gone: Vec<u32> = vec![];
    let mut sers: Vec<String> = vec![];
    for (k, (from, s)) in pairs.from.iter().zip(&series).enumerate() {
        crate::cancel::check(cancel)?;
        let kind = targets[k].0.as_str();
        let x = match from {
            Some(o) => {
                let moved = &moves[*o];
                let to = |i: u32| moved.get(i as usize).copied().flatten();
                let (x, _) = build::merged_ser(&cp, olds[*o].1, &plain, kind, Some(s), kind, false);
                let (x, lost) = labels::moved_points(&x, olds[*o].1, &to)?;
                gone.extend(lost);
                let (x, lost) = points(&x, olds[*o].1, &to, kind, data.points() as u32, &cp, &a)?;
                if kind != "pie" {
                    gone.extend(lost);
                }
                x
            }
            None => {
                let n = (0..).find(|i| !idx.contains(i)).unwrap_or(0);
                idx.insert(n);
                let paint = (0..)
                    .map(style::accent)
                    .take(54)
                    .find(|c| !colors.contains(c))
                    .unwrap_or_else(|| style::accent(n as usize));
                colors.push(paint.clone());
                let like: Vec<&El> = olds
                    .iter()
                    .filter(|(p, _)| metas[*p].kind == kind && !metas[*p].secondary)
                    .map(|(_, s)| *s)
                    .collect();
                let x = match like.first() {
                    Some(sib) => {
                        let (x, _) =
                            build::merged_ser(&cp, sib, &plain, kind, Some(s), kind, false);
                        alike(&x, sib, n, &like, &plain)?
                    }
                    None => build::ser_xml(&cp, kind, n, 0, s),
                };
                style::with_color(&x, &root, &cp, &a, kind, &paint)?
            }
        };
        sers.push(with_val(&x, &root, "order", k as u32)?);
    }
    let mut plot_patches = Patches::default();
    if !ambiguous {
        for (p, plot) in plots.iter().enumerate() {
            crate::cancel::check(cancel)?;
            if plot.path(&["dLbls", "dLbl"]).is_none() {
                continue;
            }
            let Some((i, _)) = olds
                .iter()
                .enumerate()
                .find(|(_, (i, s))| *i == p && s.child("dLbls").is_none())
                .or_else(|| olds.iter().enumerate().find(|(_, (i, _))| *i == p))
            else {
                continue;
            };
            let (x, lost) = labels::moved_points(plot.raw(&plain), plot, &|k| {
                moves[i].get(k as usize).copied().flatten()
            })?;
            gone.extend(lost);
            plot_patches.put(plot.start, plot.end, x);
        }
    }
    gone.sort_unstable();
    gone.dedup();
    if !gone.is_empty() {
        let list: Vec<String> = gone
            .iter()
            .filter_map(|i| old_cats.get(*i as usize))
            .map(|c| format!("「{c}」"))
            .collect();
        notes.push(format!(
            "分类{}没有了，它们单独设的颜色、标签一起去掉了",
            list.join("、")
        ));
    }

    let plain = plot_patches.apply(&plain).ok_or_else(|| bad(LABEL))?;
    let (mut out, dropped) = combo::rebuild(&plain, &sers, &targets, false)?;
    if !dropped.is_empty() {
        notes.push(format!("原来的{}没有带过去", dropped.join("、")));
    }
    if doc.plots.iter().any(|p| p.secondary) && !targets.iter().any(|t| t.1) {
        notes.push("次坐标轴上的系列都没有了，次坐标轴一起去掉了".into());
    }
    if numbers.is_none() && first.numeric {
        let (x, changed) = plain_axis(&out)?;
        out = x;
        if changed {
            notes.push("新的分类不全是日期，日期轴改成了普通的分类轴".into());
        }
    }
    out = around(
        &out,
        &doc,
        &pairs,
        data,
        old_cats == data.cats,
        place.as_ref(),
        &mut notes,
    )?;
    clipped(&out, data, &targets, &mut notes);

    let book = match (workbook, &place) {
        (Some(bytes), Some(p)) => {
            sheet::rewrite(bytes, p, data, numbers.as_ref(), &pairs.from, cancel)?
        }
        _ => sheet::new_workbook(data, numbers.as_ref(), &formats, shift != 0.0, cancel)?,
    };
    checked(Some(xml), &out, Some(&book), false, cancel)?;
    Ok(Part {
        xml: out,
        workbook: Some(book),
        notes,
    })
}

fn value_of(s: &El) -> Option<&El> {
    s.child("val").or_else(|| s.child("yVal"))
}

/// 只换数据会丢东西、对不上的图，说是什么。
fn blocked(
    root: &El,
    doc: &ChartDoc,
    sers: &[(usize, &El)],
    workbook: bool,
) -> Option<&'static str> {
    let has = |l: &str| {
        let mut v = vec![];
        root.all(l, &mut v);
        !v.is_empty()
    };
    if doc.series.is_empty() {
        return Some("图里一个系列都没有");
    }
    if doc.hidden > 0 {
        return Some("图里有筛选掉的系列");
    }
    // Office 筛选掉分类时，原来的整块引用记在扩展里。
    if has("fullRef") {
        return Some("图里有筛选掉的分类");
    }
    let mut labels = vec![];
    root.all("dLbl", &mut labels);
    root.all("dLbls", &mut labels);
    if has("datalabelsRange") || labels.iter().any(|l| l.path(&["tx", "strRef"]).is_some()) {
        return Some("标签的字来自另外的格子");
    }
    if sers
        .iter()
        .any(|(_, s)| s.path(&["cat", "multiLvlStrRef"]).is_some())
    {
        return Some("分类有好几级");
    }
    if sers.iter().any(|(_, s)| {
        s.kids("errBars").any(|e| {
            ["plus", "minus"]
                .iter()
                .any(|side| e.path(&[side, "numRef"]).is_some())
        })
    }) {
        return Some("误差线的值来自另外的格子");
    }
    if !workbook && root.child("externalData").is_some() {
        return Some("图表连着工作簿，却读不到它（外链的文件，或内嵌的丢了）");
    }
    None
}

/// 每个新系列画成什么、走哪根轴，和要说明的。
fn aimed(
    doc: &ChartDoc,
    pairs: &Pairs,
    data: &Data,
    names: &[String],
    notes: &mut Vec<String>,
) -> Done<Vec<Target>> {
    let now = current(doc);
    let main = doc
        .plots
        .iter()
        .find(|p| !p.secondary)
        .map_or(doc.kind.clone(), |p| p.kind.clone());
    let targets: Vec<Target> = pairs
        .from
        .iter()
        .map(|f| f.map_or((main.clone(), false), |o| now[o].clone()))
        .collect();
    if targets.iter().all(|t| t.1) {
        return Err(Stop::from(format!(
            "留下的系列都在次坐标轴上，主坐标轴一个都没有：先用 edit 把至少一个挪回主坐标轴，或者{REPLACE}"
        )));
    }
    let list = |all: &[usize], from: &[String]| {
        all.iter()
            .map(|i| format!("「{}」", from[*i]))
            .collect::<Vec<_>>()
            .join("")
    };
    let added: Vec<usize> = (0..data.names.len())
        .filter(|k| pairs.from[*k].is_none())
        .collect();
    if let Some((a, b)) = pairs.renamed {
        notes.push(format!(
            "系列「{}」当作改名成「{}」，沿用它的颜色和格式",
            names[a], data.names[b]
        ));
    } else if !pairs.lost.is_empty() && !added.is_empty() {
        notes.push(format!(
            "系列{}和新的{}对不上谁是谁：原来的颜色、图型没有沿用，新的用主题色、走主坐标轴",
            list(&pairs.lost, names),
            list(&added, &data.names)
        ));
    } else if !added.is_empty() {
        notes.push(format!("新加的系列{}用主题色", list(&added, &data.names)));
    } else if !pairs.lost.is_empty() {
        notes.push(format!("去掉了系列{}", list(&pairs.lost, names)));
    }
    Ok(targets)
}

/// 分类当数写的话是什么（照原来的格式码）；该写成字的交 `None`。
fn cat_numbers(kind: &str, old: &Cache, data: &Data, shift: f64) -> Option<CatNumbers> {
    if kind == "scatter" {
        return Some((data.xs(), old.format.clone()));
    }
    if !old.numeric {
        return None;
    }
    let date = matches!(
        code_kind(old.format.as_deref().unwrap_or("General")),
        NumKind::Date { .. }
    );
    let nums: Vec<Option<f64>> = data
        .cats
        .iter()
        .map(|t| {
            number(t).or_else(|| {
                date.then(|| parse_date(t).map(|x| x - shift))
                    .flatten()
                    .filter(|x| *x >= 0.0)
            })
        })
        .collect();
    nums.iter()
        .all(Option::is_some)
        .then(|| (nums, old.format.clone()))
}

/// 原来的第几个点现在是第几个：同名的照第几次出现对，名字没了的交 `None`。
pub(super) fn follow(old: &[String], new: &[String]) -> Vec<Option<u32>> {
    let mut spots: HashMap<&str, Vec<u32>> = HashMap::new();
    for (i, n) in new.iter().enumerate() {
        spots.entry(n).or_default().push(i as u32);
    }
    let mut seen: HashMap<&str, usize> = HashMap::new();
    old.iter()
        .map(|n| {
            let nth = seen.entry(n).or_default();
            *nth += 1;
            spots.get(n.as_str())?.get(*nth - 1).copied()
        })
        .collect()
}

/// 直属元素 `local` 的 `val` 换成 `n`。
fn with_val(ser: &str, scope: &El, local: &str, n: u32) -> Plain<String> {
    let root = chart_fragment(ser, scope).ok_or_else(|| bad(LABEL))?;
    let e = root.child(local).ok_or_else(|| bad(LABEL))?;
    let mut p = Patches::default();
    p.put(
        e.start,
        e.start + e.tag(ser).len(),
        crate::xml::with_attr(e.tag(ser), "val", Some(&n.to_string())),
    );
    p.apply(ser).ok_or_else(|| bad(LABEL))
}

/// 单个点的设置搬到新的位置，没去处的去掉。饼图原来逐块写了颜色的，新的块也给一个没用过的。
/// 交回新 XML 和去掉了哪几个点的。
fn points(
    ser: &str,
    scope: &El,
    to: &dyn Fn(u32) -> Option<u32>,
    kind: &str,
    count: u32,
    cp: &str,
    a: &Ap<'_>,
) -> Plain<(String, Vec<u32>)> {
    let root = chart_fragment(ser, scope).ok_or_else(|| bad(LABEL))?;
    let olds: Vec<&El> = root.kids("dPt").collect();
    let Some(first) = olds.first() else {
        return Ok((ser.to_string(), vec![]));
    };
    let mut kept: Vec<(u32, String)> = vec![];
    let mut colors: Vec<Paint> = vec![];
    let mut gone = vec![];
    let mut p = Patches::default();
    let mut colored = false;
    for d in &olds {
        p.put(d.start, d.end, "");
        let Some((i, at)) = d
            .child("idx")
            .and_then(|i| Some((i, i.attr("val")?.trim().parse::<u32>().ok()?)))
        else {
            continue;
        };
        let color = style::own_color(d, "pie");
        colored |= color.is_some();
        match to(at) {
            Some(new) => {
                let raw = d.raw(ser);
                let (s, e) = (i.start - d.start, i.end - d.start);
                kept.push((
                    new,
                    format!(
                        "{}{}{}",
                        &raw[..s],
                        crate::xml::with_attr(i.raw(ser), "val", Some(&new.to_string())),
                        &raw[e..]
                    ),
                ));
                colors.extend(color);
            }
            None => gone.push(at),
        }
    }
    if kind == "pie" && colored {
        for i in 0..count {
            if kept.iter().any(|(k, _)| *k == i) {
                continue;
            }
            let paint = (i as usize..)
                .map(style::accent)
                .take(54)
                .find(|c| !colors.contains(c))
                .unwrap_or_else(|| style::accent(i as usize));
            kept.push((i, style::slice(cp, a, i, &paint)));
            colors.push(paint);
        }
    }
    kept.sort_by_key(|(i, _)| *i);
    let all: String = kept.into_iter().map(|(_, x)| x).collect();
    p.put(first.start, first.start, all);
    Ok((p.apply(ser).ok_or_else(|| bad(LABEL))?, gone))
}

/// 新系列照旁边一个的样子：线的粗细、标记、平滑这些留着；单个点的、趋势线、误差线、扩展（里面有不能重复的编号）
/// 不要；标签只有原来每个系列都一样时才照着来。
fn alike(ser: &str, scope: &El, idx: u32, like: &[&El], xml: &str) -> Plain<String> {
    let root = chart_fragment(ser, scope).ok_or_else(|| bad(LABEL))?;
    let labels: Vec<Option<&str>> = like
        .iter()
        .map(|s| s.child("dLbls").map(|d| d.raw(xml)))
        .collect();
    let same = labels.windows(2).all(|w| w[0] == w[1]);
    let mut p = Patches::default();
    for c in &root.children {
        let drop = match c.local() {
            "dPt" | "trendline" | "errBars" | "extLst" => true,
            "dLbls" => !same,
            _ => false,
        };
        if drop {
            p.put(c.start, c.end, "");
        }
    }
    let x = p.apply(ser).ok_or_else(|| bad(LABEL))?;
    let (x, _) = labels::moved_points(&x, scope, &|_| None)?;
    with_val(&x, scope, "idx", idx)
}

/// 日期轴换成普通的分类轴：分类成了字，日期轴会把它们都堆在一头。日期轴才有的几样和写死的起止日期去掉。
fn plain_axis(xml: &str) -> Plain<(String, bool)> {
    let root = parse(xml).ok_or_else(|| bad(LABEL))?;
    let area = root
        .path(&["chart", "plotArea"])
        .ok_or_else(|| bad(LABEL))?;
    let mut p = Patches::default();
    let mut changed = false;
    for a in area.kids("dateAx") {
        changed = true;
        let name = format!("{}catAx", a.prefix());
        let open = a.tag(xml).replacen(&a.name, &name, 1);
        p.put(a.start, a.inner, open);
        let mut end = format!("<{}noMultiLvlLbl val=\"0\"/>", a.prefix());
        if let Some(e) = a.child("extLst") {
            p.put(e.start, e.start, std::mem::take(&mut end));
        }
        p.put(a.inner_end, a.end, format!("{end}</{name}>"));
        for c in &a.children {
            if matches!(
                c.local(),
                "baseTimeUnit" | "majorUnit" | "majorTimeUnit" | "minorUnit" | "minorTimeUnit"
            ) {
                p.put(c.start, c.end, "");
            }
        }
        for c in a.child("scaling").iter().flat_map(|s| s.children.iter()) {
            if matches!(c.local(), "min" | "max") {
                p.put(c.start, c.end, "");
            }
        }
    }
    Ok((p.apply(xml).ok_or_else(|| bad(LABEL))?, changed))
}

/// 系列、分类变了以后，图上别处跟着出错的几样：自动冒出来的标题、按编号记的图例条目、跟着那一块格子走的标题。
fn around(
    xml: &str,
    doc: &ChartDoc,
    pairs: &Pairs,
    data: &Data,
    same_cats: bool,
    place: Option<&sheet::Place>,
    notes: &mut Vec<String>,
) -> Plain<String> {
    let mut xml = xml.to_string();
    let root = parse(&xml).ok_or_else(|| bad(LABEL))?;
    let chart = root.child("chart").ok_or_else(|| bad(LABEL))?;
    // 原来几个系列、没有标题；只剩一个时 PowerPoint 会拿系列名编一个，标题就「动」了。
    let auto = chart.child("title").is_none()
        && !on(chart, "autoTitleDeleted")
        && doc.series.len() > 1
        && data.names.len() == 1;
    let same = if doc.kind == "pie" {
        same_cats
    } else {
        pairs.lost.is_empty() && pairs.from.iter().enumerate().all(|(k, f)| *f == Some(k))
    };
    let entries: Vec<(usize, usize)> = chart
        .child("legend")
        .filter(|_| !same)
        .map(|l| l.kids("legendEntry").map(|e| (e.start, e.end)).collect())
        .unwrap_or_default();
    if !entries.is_empty() {
        let mut p = Patches::default();
        for (s, e) in entries {
            p.put(s, e, "");
        }
        xml = p.apply(&xml).ok_or_else(|| bad(LABEL))?;
        notes.push("图例里单独藏掉、改过字体的条目恢复了（它们按先后记，系列变了就指错）".into());
    }
    if auto {
        xml = rework::titled(&xml, "", None, LABEL)?;
    }
    // 标题跟着要换的格子走，或者原来没有工作簿：写成死的字，画面上不变。
    let linked = std::cell::Cell::new(false);
    let block = place.map(|p| {
        let area = |s, n| p.grid.area(s, n);
        (
            area(p.lines.len(), p.points),
            area(data.names.len(), data.points()),
            p.grid.sheet.clone(),
        )
    });
    let out = look::literal_titles(&xml, &|_, r| {
        let Some(r) = r else { return false };
        let hit = block.as_ref().is_none_or(|(old, new, name)| {
            sheet::inside(r, name, old) || sheet::inside(r, name, new)
        });
        linked.set(linked.get() || hit);
        hit
    })?;
    if linked.get() {
        notes.push("有标题原来跟着数据里的格子走，改成了写死的字（字没变）".into());
    }
    Ok(out)
}

/// 坐标轴写死了最大、最小值，新数据出了界：会被截掉，说一声（坐标轴不替人改）。
fn clipped(xml: &str, data: &Data, targets: &[Target], notes: &mut Vec<String>) {
    let Ok(info) = super::read(xml) else { return };
    for a in &info.axes {
        let second = match a.axis.as_str() {
            "value" => false,
            "secondary" => true,
            _ => continue,
        };
        let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
        for stacked in [false, true] {
            let mine: Vec<usize> = (0..targets.len())
                .filter(|&k| {
                    let g = info.series.get(k).and_then(|s| s.grouping.as_deref());
                    targets[k].1 == second
                        && g != Some("percentStacked")
                        && (g == Some("stacked")) == stacked
                })
                .collect();
            for i in 0..data.points() {
                let here = mine.iter().filter_map(|&k| data.vals[k][i]);
                if stacked {
                    let (mut up, mut down) = (0.0, 0.0);
                    for v in here {
                        if v > 0.0 { up += v } else { down += v }
                    }
                    (low, high) = (low.min(down), high.max(up));
                } else {
                    for v in here {
                        (low, high) = (low.min(v), high.max(v));
                    }
                }
            }
        }
        let name = if second { "次数值轴" } else { "数值轴" };
        if let Some(m) = a.max.filter(|m| high > *m) {
            notes.push(format!(
                "{name}写死了最大值 {}，新数据有 {}，超出的部分画不出来",
                number_text(m),
                number_text(high)
            ));
        }
        if let Some(m) = a.min.filter(|m| low < *m) {
            notes.push(format!(
                "{name}写死了最小值 {}，新数据有 {}，低于它的画不出来",
                number_text(m),
                number_text(low)
            ));
        }
    }
}
