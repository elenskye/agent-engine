//! ChartEx 换数据的 XML 那一半：引用、缓存、系列名换成新的，单个点的设置和小计跟着分类走；别的节点照旧。
use super::super::renew::{follow, pair};
use super::read::{self, Doc, data_of, dims};
use super::{Cats, Feed, Vals, build};
use crate::chart::rework::{LABEL, Plain, bad};
use crate::xml::patch::{El, Patches, parse};
use crate::xml::with_attr;

/// 能画几个系列的图：别的都只有一个，换数据时总是照原来那个。
pub(crate) fn several(kind: &str) -> bool {
    kind == "box_whisker"
}

/// 新的每个系列照原来的第几个，和要说明的。
pub(crate) fn pairs(
    doc: &Doc,
    names: &[String],
    ignore_case: bool,
) -> (Vec<Option<usize>>, Vec<String>) {
    if !several(&doc.kind) {
        return (vec![Some(0)], vec![]);
    }
    let key = |s: &str| {
        if ignore_case {
            s.trim().to_lowercase()
        } else {
            s.trim().to_owned()
        }
    };
    let old: Vec<_> = doc.series.iter().map(|s| key(&s.name)).collect();
    let new: Vec<_> = names.iter().map(|s| key(s)).collect();
    let p = pair(&old, &new);
    let mut notes = vec![];
    if let Some((a, b)) = p.renamed {
        notes.push(format!(
            "系列「{}」当作改名成「{}」，沿用它的颜色和格式",
            doc.series[a].name, names[b]
        ));
    } else if !p.lost.is_empty() {
        let gone: Vec<String> = p
            .lost
            .iter()
            .map(|i| format!("「{}」", doc.series[*i].name))
            .collect();
        notes.push(format!("去掉了系列{}", gone.join("")));
    }
    (p.from, notes)
}

/// 维度里换成新的引用和缓存；维度自己的标签照旧。
fn dim(xml: &str, d: &El, inside: &str) -> String {
    let open = d.tag(xml).trim_end_matches('>').trim_end_matches('/');
    format!("{open}>{inside}</{}>", d.name)
}

/// 一份数据换成新的，编号和别的维度照旧。
fn data(xml: &str, d: &El, cats: Option<&Cats>, v: &Vals) -> Plain<String> {
    let cp = d.prefix();
    let (cat, val) = dims(d);
    let val = val.ok_or_else(|| bad(LABEL))?;
    let mut p = Patches::default();
    let format = v.format.clone().or_else(|| {
        val.child("lvl")
            .and_then(|l| l.attr("formatCode"))
            .map(String::from)
    });
    p.put(
        val.start,
        val.end,
        dim(
            xml,
            val,
            &format!(
                "{}{}",
                build::formula(cp, &v.reference, v.by_rows),
                build::val_level(cp, &v.values, format.as_deref())
            ),
        ),
    );
    let inside = |c: &Cats| {
        format!(
            "{}{}",
            build::formula(cp, &c.reference, c.by_rows),
            build::cat_levels(cp, c)
        )
    };
    match (cat, cats) {
        (Some(old), Some(c)) => p.put(old.start, old.end, dim(xml, old, &inside(c))),
        (Some(old), None) => p.put(old.start, old.end, ""),
        (None, Some(c)) => p.put(
            d.inner,
            d.inner,
            format!("<{cp}strDim type=\"cat\">{}</{cp}strDim>", inside(c)),
        ),
        (None, None) => {}
    }
    cut(&p.apply(xml).ok_or_else(|| bad(LABEL))?, xml, d)
}

/// 整份换完以后，`el` 那一段是什么。
fn cut(new: &str, xml: &str, el: &El) -> Plain<String> {
    new.get(el.start..new.len() - (xml.len() - el.end))
        .map(String::from)
        .ok_or_else(|| bad(LABEL))
}

/// 一个沿用的系列：换名字，单个点的设置搬到新位置。交回去掉了哪几个点的。
fn series(
    xml: &str,
    s: &El,
    v: &Vals,
    to: Option<&dyn Fn(u32) -> Option<u32>>,
) -> Plain<(String, Vec<u32>)> {
    let cp = s.prefix();
    let mut p = Patches::default();
    match s.child("tx") {
        Some(t) => p.put(t.start, t.end, build::tx_xml(cp, v)),
        None => p.put(s.inner, s.inner, build::tx_xml(cp, v)),
    }
    let mut gone = vec![];
    if let Some(to) = to {
        let spots = s.kids("dataPt").chain(
            s.child("dataLabels")
                .into_iter()
                .flat_map(|d| d.kids("dataLabel").chain(d.kids("dataLabelHidden"))),
        );
        for e in spots {
            let Some(old) = e.attr("idx").and_then(|i| i.trim().parse().ok()) else {
                continue;
            };
            match to(old) {
                Some(n) => {
                    let tag = e.tag(xml);
                    p.put(
                        e.start,
                        e.start + tag.len(),
                        with_attr(tag, "idx", Some(&n.to_string())),
                    );
                }
                None => {
                    gone.push(old);
                    p.put(e.start, e.end, "");
                }
            }
        }
        for t in s
            .path(&["layoutPr", "subtotals"])
            .into_iter()
            .flat_map(|t| t.kids("idx"))
        {
            let old = t.attr("val").and_then(|i| i.trim().parse().ok());
            let Some(n) = old.and_then(to) else {
                return Err(
                    "有小计的分类在新数据里没有了，说不准哪几个是小计：同一次里把 subtotals 重新写一遍"
                        .into(),
                );
            };
            let tag = t.tag(xml);
            p.put(
                t.start,
                t.start + tag.len(),
                with_attr(tag, "val", Some(&n.to_string())),
            );
        }
    }
    let new = p.apply(xml).ok_or_else(|| bad(LABEL))?;
    Ok((cut(&new, xml, s)?, gone))
}

/// 换数据。`doc` 是 [`read::doc`] 读的原图；`old` 是原来每个点的分类（没有分类的给空的）；`from` 见 [`pairs`]。
/// `clear` 时小计先清掉（请求另给了新的）。
pub(crate) fn refed(
    xml: &str,
    doc: &Doc,
    old: &[String],
    feed: &Feed,
    from: &[Option<usize>],
    clear: bool,
    notes: &mut Vec<String>,
) -> Plain<String> {
    let xml = &if clear && doc.kind == "waterfall" {
        super::look::subtotals(xml, doc.series[0].at, &[])?
    } else {
        xml.to_string()
    };
    let kind = doc.kind.as_str();
    if doc.kind == "pareto" && doc.grouped != feed.cats.is_some() {
        return Err(if doc.grouped {
            "这张排列图按类别汇总，data 要两列：分类、数值；改成分箱要用 replace"
        } else {
            "这张排列图给原始数值分箱，data 只要一列；改成按类别汇总要用 replace"
        }
        .into());
    }
    let root = parse(xml).ok_or_else(|| bad(LABEL))?;
    let sers = read::sers(&root);
    let chart_data = root.child("chartData").ok_or_else(|| bad(LABEL))?;
    let olds: Vec<(&El, &El)> = doc
        .series
        .iter()
        .map(|s| Some((sers[s.at], data_of(&root, sers[s.at])?)))
        .collect::<Option<_>>()
        .ok_or_else(|| bad(LABEL))?;
    let hidden: Vec<&El> = sers
        .iter()
        .copied()
        .filter(|s| {
            s.attr("layoutId") != Some("paretoLine")
                && !olds.iter().any(|(o, _)| o.start == s.start)
        })
        .collect();
    let used: Vec<usize> = olds
        .iter()
        .map(|(_, d)| d.start)
        .chain(hidden.iter().filter_map(|s| Some(data_of(&root, s)?.start)))
        .collect();
    if used.iter().enumerate().any(|(i, d)| used[..i].contains(d)) {
        return Err("图里几个系列共用一份数据，不能只换数据：用 replace 整张重做".into());
    }

    let paths = feed.paths()?;
    if old.is_empty() || paths.is_empty() {
        let anchored = olds.iter().any(|(s, _)| {
            s.child("dataPt").is_some()
                || s.child("dataLabels").is_some_and(|l| {
                    l.child("dataLabel").is_some() || l.child("dataLabelHidden").is_some()
                })
        });
        if !doc.subtotals.is_empty() && !clear
            || anchored
                && (!old.is_empty() || !paths.is_empty() || doc.series[0].cats_ref.is_some())
        {
            return Err("分类对不上小计或单个点的设置，请重新指定小计或用 replace 整张重做".into());
        }
    }
    let moved = follow(old, &paths);
    let to = |i: u32| moved.get(i as usize).copied().flatten();
    let to: Option<&dyn Fn(u32) -> Option<u32>> =
        (!old.is_empty() && !paths.is_empty()).then_some(&to);

    let mut p = Patches::default();
    // 筛选掉的系列和看得见的共用分类：分类的格子变了，它们的缓存也要换；点数变了就对不上了。
    for s in &hidden {
        let Some(d) = data_of(&root, s) else { continue };
        let (cat, val) = dims(d);
        let text = |e: Option<&El>| e.and_then(|e| e.child("f")).map(|f| f.text(xml));
        let same = text(cat).is_some() && text(cat) == text(dims(olds[0].1).0);
        let no = || {
            Err(
                "图里有筛选掉的系列，它们的数据也在这一块里，不能只换数据：用 replace 整张重做"
                    .to_string(),
            )
        };
        if feed
            .series
            .iter()
            .any(|v| Some(&v.reference) == text(val).as_ref())
        {
            return no();
        }
        match (&feed.cats, cat) {
            (Some(c), Some(e)) if same => {
                if Some(&c.reference) != doc.series[0].cats_ref.as_ref() {
                    return no();
                }
                let cp = e.prefix();
                let new = format!(
                    "{}{}",
                    build::formula(cp, &c.reference, c.by_rows),
                    build::cat_levels(cp, c)
                );
                p.put(e.start, e.end, dim(xml, e, &new));
            }
            (None, _) if same => return no(),
            _ => {}
        }
    }

    let mut gone = vec![];
    let cats = feed.cats.as_ref();
    if several(kind) {
        let mut next = chart_data
            .kids("data")
            .filter_map(|d| d.attr("id")?.trim().parse::<u32>().ok())
            .max()
            .map_or(0, |n| n + 1);
        // 新系列的画法照原来的：都一样才照。
        let layouts: Vec<Option<&str>> = olds
            .iter()
            .map(|(s, _)| s.child("layoutPr").map(|l| l.raw(xml)))
            .collect();
        let common = layouts
            .windows(2)
            .all(|w| w[0] == w[1])
            .then(|| layouts.first().copied().flatten())
            .flatten();
        let (mut all, mut datas) = (vec![], vec![]);
        for (k, (v, o)) in feed.series.iter().zip(from).enumerate() {
            match o {
                Some(o) => {
                    let (s, d) = olds[*o];
                    let (x, lost) = series(xml, s, v, to)?;
                    gone.extend(lost);
                    all.push(x);
                    datas.push(data(xml, d, cats, v)?);
                }
                None => {
                    let cp = olds[0].0.prefix();
                    let mut x = build::series_xml(cp, kind, k, next, cats, v);
                    if let Some(l) = common {
                        let at = parse(&x).ok_or_else(|| bad(LABEL))?;
                        if let Some(old) = at.child("layoutPr") {
                            x.replace_range(old.start..old.end, l);
                        }
                    }
                    all.push(x);
                    let mut v = v.clone();
                    v.format = v.format.or(doc.series[0].format.clone());
                    datas.push(build::data_xml(cp, kind, next, cats, &v));
                    next += 1;
                }
            }
        }
        let spans = |els: Vec<&El>, new: String, p: &mut Patches| {
            for (i, e) in els.iter().enumerate() {
                p.put(e.start, e.end, if i == 0 { new.as_str() } else { "" });
            }
        };
        spans(olds.iter().map(|o| o.0).collect(), all.concat(), &mut p);
        spans(olds.iter().map(|o| o.1).collect(), datas.concat(), &mut p);
    } else {
        let v = feed.series.first().ok_or_else(|| bad(LABEL))?;
        let (s, d) = olds[0];
        let (x, lost) = series(xml, s, v, to)?;
        gone.extend(lost);
        p.put(s.start, s.end, x);
        p.put(d.start, d.end, data(xml, d, cats, v)?);
    }
    gone.sort_unstable();
    gone.dedup();
    if !gone.is_empty() {
        let list: Vec<String> = gone
            .iter()
            .filter_map(|i| old.get(*i as usize))
            .map(|c| format!("「{c}」"))
            .collect();
        notes.push(format!(
            "分类{}没有了，它们单独设的颜色、标签一起去掉了",
            list.join("、")
        ));
    }
    p.apply(xml).ok_or_else(|| bad(LABEL))
}
