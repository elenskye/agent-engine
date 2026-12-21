//! 组合图：系列按 (类型, 主 / 次坐标轴) 分组，每组一个绘图元素；绘图元素的先后（面积 → 柱或条 → 折线，主在次前）；
//! 坐标轴的增删和轴号；改已有的图时认出主次两组、挪系列、加删次坐标轴，隐藏的系列（`c15:filtered*Series`）跟着
//! 换名、搬家。规则见 `docs/decisions.md`「图表」。
use super::build::{self, AXES, element, merged_ser};
use super::model::{self, ChartDoc, PlotMeta};
use super::rework;
use super::style::{self, Ap};
use crate::xml::patch::{El, Patches, parse};

/// 隐藏的系列所在的 `c:ext`。
pub(super) const C15_URI: &str = "{02D57815-91ED-43cb-92C2-25804820EDAC}";
pub(super) const C15_NS: &str = "http://schemas.microsoft.com/office/drawing/2012/chart";

/// 一个系列画成什么、走不走次坐标轴。
pub(super) type Target = (String, bool);

fn rank(kind: &str) -> u8 {
    match kind {
        "area" => 0,
        "column" | "bar" => 1,
        "line" => 2,
        _ => 3,
    }
}

/// 改完以后的一个绘图元素。
#[derive(Debug, Clone)]
pub(super) struct Slot {
    pub kind: String,
    pub secondary: bool,
    /// 沿用原来的第几个绘图元素（同一种元素、同一组坐标轴）。
    pub reuse: Option<usize>,
    /// 堆积方式：沿用的照旧；新的接这一组里没了的那个绘图元素的（柱 ↔ 折线时堆积留着）。
    pub grouping: Option<String>,
    /// 里面的系列（按 `c:order` 的第几个）。
    pub members: Vec<usize>,
}

impl Slot {
    pub fn stacked(&self) -> bool {
        matches!(self.grouping.as_deref(), Some("stacked" | "percentStacked"))
    }
}

/// 按每个系列的 (类型, 次坐标轴) 排出绘图元素。
pub(super) fn layout(plots: &[PlotMeta], targets: &[Target]) -> Vec<Slot> {
    let mut keys: Vec<Target> = vec![];
    for t in targets {
        if !keys.contains(t) {
            keys.push(t.clone());
        }
    }
    keys.sort_by_key(|(k, s)| (*s, rank(k)));
    let mut taken = vec![false; plots.len()];
    let mut slots: Vec<Slot> = keys
        .into_iter()
        .map(|(kind, secondary)| {
            let reuse = (0..plots.len()).find(|&j| {
                !taken[j]
                    && plots[j].secondary == secondary
                    && element(&plots[j].kind) == element(&kind)
            });
            if let Some(j) = reuse {
                taken[j] = true;
            }
            let members = targets
                .iter()
                .enumerate()
                .filter(|(_, t)| t.0 == kind && t.1 == secondary)
                .map(|(i, _)| i)
                .collect();
            Slot {
                grouping: reuse.and_then(|j| plots[j].grouping.clone()),
                kind,
                secondary,
                reuse,
                members,
            }
        })
        .collect();
    for s in slots.iter_mut().filter(|s| s.reuse.is_none()) {
        s.grouping = (0..plots.len())
            .find(|&j| !taken[j] && plots[j].secondary == s.secondary)
            .and_then(|j| plots[j].grouping.clone())
            .filter(|_| matches!(s.kind.as_str(), "column" | "bar" | "line" | "area"));
    }
    slots
}

/// 每个系列现在的 (类型, 次坐标轴)。
pub(super) fn current(doc: &ChartDoc) -> Vec<Target> {
    doc.sers
        .iter()
        .map(|&i| (doc.plots[i].kind.clone(), doc.plots[i].secondary))
        .collect()
}

/// 一个系列的类型和坐标轴的改动：(第几个, `type`, `secondary`)。
pub(super) type Move<'a> = (usize, Option<&'a str>, Option<bool>);

/// 改完以后每个系列的 (类型, 次坐标轴)：原来的系列照旧（按先后对上），多出来的照第一个主坐标轴绘图元素的类型；
/// `kind` 把每个系列换成这一种（次坐标轴上的照旧在次坐标轴）；`moves` 再改点名的几个。不合规矩的交拒绝的原因。
pub(super) fn resolve(
    doc: &ChartDoc,
    count: usize,
    kind: Option<&str>,
    moves: &[Move<'_>],
) -> Result<Vec<Target>, String> {
    resolve_with(doc, count, kind, moves, None)
}

pub(super) fn resolve_with(
    doc: &ChartDoc,
    count: usize,
    kind: Option<&str>,
    moves: &[Move<'_>],
    pairing: Option<&[Option<usize>]>,
) -> Result<Vec<Target>, String> {
    let now = current(doc);
    let main = doc
        .plots
        .iter()
        .find(|p| !p.secondary)
        .map_or(doc.kind.clone(), |p| p.kind.clone());
    let mut out: Vec<Target> = (0..count)
        .map(|k| {
            pairing
                .map_or(Some(k), |p| p[k])
                .and_then(|i| now.get(i))
                .cloned()
                .unwrap_or((main.clone(), false))
        })
        .collect();
    if let Some(k) = kind {
        for t in &mut out {
            t.0 = k.to_string();
            if matches!(k, "pie" | "scatter") {
                t.1 = false;
            }
        }
    }
    let single = |k: &str| matches!(k, "pie" | "scatter");
    let final_kind = kind.map_or(doc.kind.as_str(), |k| k);
    if !moves.is_empty()
        && (single(final_kind) || out.iter().any(|t| single(&t.0)))
        && moves.iter().any(|(_, k, s)| k.is_some() || s.is_some())
    {
        return Err("饼图、散点图不能放进组合".into());
    }
    for (i, k, s) in moves {
        if let Some(k) = k {
            if single(k) {
                return Err("饼图、散点图不能放进组合".into());
            }
            out[*i].0 = k.to_string();
        }
        if let Some(s) = s {
            out[*i].1 = *s;
        }
    }
    let bars = out.iter().filter(|t| t.0 == "bar").count();
    if bars > 0 && bars < out.len() {
        return Err("条形图只能和条形图组合（横条的坐标轴和柱、折线、面积对不上）".into());
    }
    if !out.is_empty() && out.iter().all(|t| t.1) {
        return Err("至少一个系列要留在主坐标轴".into());
    }
    Ok(out)
}

/// 新图（或改完的图）是什么：一种的给这一种，几种的给「组合图（柱形图 + 折线图）」。
pub(super) fn label(slots: &[Slot]) -> String {
    let mut kinds: Vec<&str> = vec![];
    for s in slots {
        if !kinds.contains(&s.kind.as_str()) {
            kinds.push(&s.kind);
        }
    }
    match kinds.as_slice() {
        [one] if slots.len() == 1 => model::kind_label(one),
        _ => format!(
            "组合图（{}）",
            kinds
                .iter()
                .map(|k| model::kind_label(k))
                .collect::<Vec<_>>()
                .join(" + ")
        ),
    }
}

/// 隐藏的系列包在哪个元素里。
pub(super) fn filtered(kind: &str) -> &'static str {
    match kind {
        "column" | "bar" => "filteredBarSeries",
        "line" => "filteredLineSeries",
        "area" => "filteredAreaSeries",
        "scatter" => "filteredScatterSeries",
        _ => "filteredPieSeries",
    }
}

/// 一段隐藏系列的 `c:ext`（每个系列一个包）。`xp` 是 c15 的前缀（带冒号）。
fn hidden_ext(cp: &str, xp: &str, kind: &str, sers: &[String]) -> String {
    let w = filtered(kind);
    let body: String = sers
        .iter()
        .map(|s| format!("<{xp}{w}>{s}</{xp}{w}>"))
        .collect();
    format!(
        "<{cp}ext uri=\"{C15_URI}\" xmlns:{}=\"{C15_NS}\">{body}</{cp}ext>",
        xp.trim_end_matches(':')
    )
}

/// 一个元素换掉里面几段（`(开始, 结束, 字)`，都是整份 XML 里的位置）后的原文。
fn sub(xml: &str, el: &El, edits: Vec<(usize, usize, String)>) -> Option<String> {
    let mut p = Patches::default();
    for (s, e, t) in edits {
        p.put(s - el.start, e - el.start, t);
    }
    p.apply(&xml[el.start..el.end])
}

/// 系列在绘图元素里放的位置：这些元素前面。
const AFTER_SERS: &[&str] = &[
    "dLbls",
    "dropLines",
    "gapWidth",
    "overlap",
    "serLines",
    "hiLowLines",
    "upDownBars",
    "marker",
    "smooth",
    "firstSliceAng",
    "holeSize",
    "axId",
    "extLst",
];

/// 换了分组、类型、数据以后重排绘图区：`sers` 是改完的每个系列（按 `c:order`），`targets` 是它们的 (类型, 次)。
/// 沿用的绘图元素只换系列（柱 ↔ 条换 `barDir`）；新的按类型写；空了的去掉；次坐标轴按要不要加、删；隐藏的系列
/// 跟着它的绘图元素换名，绘图元素没了的搬进同一组坐标轴剩下的第一个。交回新 XML 和丢掉的设置。
pub(super) fn rebuild(
    xml: &str,
    sers: &[String],
    targets: &[Target],
    migrate_hidden: bool,
) -> Result<(String, Vec<&'static str>), String> {
    let bad = || "图的 XML 认不出，不能改".to_string();
    let root = parse(xml).ok_or_else(bad)?;
    let cp = root.prefix().to_string();
    let chart = root.child("chart").ok_or_else(bad)?;
    let area = chart.child("plotArea").ok_or_else(bad)?;
    let olds = model::plots(chart);
    if olds.is_empty() {
        return Err(bad());
    }
    let metas = model::metas(chart, &olds);
    let slots = layout(&metas, targets);
    let mut dropped: Vec<&'static str> = vec![];

    // 坐标轴：主一组、次一组；要的没有就新起轴号，不要的去掉。
    let axes: Vec<&El> = area
        .children
        .iter()
        .filter(|x| x.local().ends_with("Ax"))
        .collect();
    let ax_id = |a: &El| -> Option<u32> { a.child("axId")?.attr("val")?.trim().parse().ok() };
    let primary = metas.iter().find(|m| !m.secondary).and_then(|m| m.ax);
    let second = metas.iter().find(|m| m.secondary).and_then(|m| m.ax);
    let mut used: Vec<u32> = vec![];
    {
        let mut ids = vec![];
        root.all("axId", &mut ids);
        root.all("crossAx", &mut ids);
        used.extend(
            ids.iter()
                .filter_map(|a| a.attr("val").and_then(|v| v.trim().parse::<u32>().ok())),
        );
    }
    let mut fresh = || {
        let a = (AXES.0..i32::MAX as u32)
            .step_by(2)
            .find(|a| !used.contains(a) && !used.contains(&(a + 1)))
            .ok_or_else(bad)?;
        used.extend([a, a + 1]);
        Ok::<_, String>((a, a + 1))
    };
    let kinds_of = |sec: bool| -> Vec<&str> {
        slots
            .iter()
            .filter(|s| s.secondary == sec)
            .map(|s| s.kind.as_str())
            .collect()
    };
    let pie = slots.iter().all(|s| s.kind == "pie");
    let need_second = slots.iter().any(|s| s.secondary);
    let mut new_axes = String::new();
    let mut gone_axes: Vec<u32> = vec![];
    let primary = if pie {
        gone_axes.extend(axes.iter().filter_map(|a| ax_id(a)));
        None
    } else {
        match primary {
            Some(p) => Some(p),
            None => {
                let p = fresh()?;
                let k = kinds_of(false);
                new_axes.push_str(&build::axes_xml(
                    &cp,
                    k.first().copied().unwrap_or("column"),
                    p,
                    build::cross_between(&k),
                ));
                Some(p)
            }
        }
    };
    let second = match (need_second, second) {
        (true, Some(s)) => Some(s),
        (true, None) => {
            let s = fresh()?;
            let k = kinds_of(true);
            new_axes.push_str(&build::secondary_axes_xml(
                &cp,
                k.first().copied().unwrap_or("line"),
                s,
                build::cross_between(&k),
            ));
            Some(s)
        }
        (false, Some((a, b))) => {
            gone_axes.extend([a, b]);
            None
        }
        (false, None) => None,
    };

    // 隐藏的系列：每个原来的绘图元素的搬到哪个新的里去。
    let (ap, declare) = style::drawing_prefix(&root);
    let xp = olds
        .iter()
        .flat_map(|p| model::hidden_of(p))
        .next()
        .map(|s| s.prefix())
        .filter(|p| !p.is_empty() && *p != cp && *p != ap)
        .map(str::to_string)
        .unwrap_or_else(|| {
            (0..)
                .map(|n| format!("c15{n}:"))
                .find(|p| p != &cp && p != &ap)
                .unwrap()
        });
    let a = Ap { ap: &ap, declare };
    let mut hidden: Vec<Vec<String>> = vec![vec![]; slots.len()];
    let mut moved_in = vec![false; slots.len()];
    for (j, p) in olds.iter().enumerate() {
        let list = model::hidden_of(p);
        if list.is_empty() {
            continue;
        }
        let dest = slots
            .iter()
            .position(|s| s.reuse == Some(j))
            .or_else(|| slots.iter().position(|s| s.secondary == metas[j].secondary))
            .unwrap_or(0);
        let to = &slots[dest];
        if to.reuse != Some(j) {
            moved_in[dest] = true;
        }
        for h in list {
            if element(&to.kind) == p.local() {
                hidden[dest].push(h.raw(xml).to_string());
            } else {
                let (x, d) =
                    merged_ser(&cp, h, xml, &to.kind, None, &metas[j].kind, migrate_hidden);
                let x = if migrate_hidden {
                    rework::converted_color(&x, h, &metas[j].kind, &to.kind, &cp, &a, &mut dropped)?
                        .0
                } else {
                    x
                };
                let (x, _) = style::strip_position(&x, h, &to.kind, to.stacked())?;
                hidden[dest].push(x);
                dropped.extend(d);
            }
        }
    }

    // 每个新的绘图元素。
    let mut text = String::new();
    for (n, s) in slots.iter().enumerate() {
        let body: String = s.members.iter().map(|&k| sers[k].as_str()).collect();
        let ax = if s.kind == "pie" {
            None
        } else if s.secondary {
            second
        } else {
            primary
        };
        match s.reuse {
            Some(j) => {
                let p = olds[j];
                let mut edits: Vec<(usize, usize, String)> = vec![];
                let old_sers: Vec<&El> = p.kids("ser").collect();
                match (old_sers.first(), old_sers.last()) {
                    (Some(a), Some(_)) => {
                        edits.push((a.start, a.end, body));
                        edits.extend(
                            old_sers
                                .iter()
                                .skip(1)
                                .map(|s| (s.start, s.end, String::new())),
                        );
                    }
                    _ => {
                        let at = p
                            .children
                            .iter()
                            .find(|x| AFTER_SERS.contains(&x.local()))
                            .map_or(p.inner_end, |x| x.start);
                        edits.push((at, at, body));
                    }
                }
                if metas[j].kind != s.kind
                    && let Some(dir) = p.child("barDir")
                {
                    let v = if s.kind == "bar" { "bar" } else { "col" };
                    edits.push((dir.start, dir.end, format!("<{cp}barDir val=\"{v}\"/>")));
                }
                if moved_in[n] {
                    let ext = hidden_ext(&cp, &xp, &s.kind, &hidden[n]);
                    match p.child("extLst") {
                        Some(l) => match l.kids("ext").find(|e| e.attr("uri") == Some(C15_URI)) {
                            Some(e) => edits.push((e.start, e.end, ext)),
                            None => edits.push((l.inner_end, l.inner_end, ext)),
                        },
                        None => edits.push((
                            p.inner_end,
                            p.inner_end,
                            format!("<{cp}extLst>{ext}</{cp}extLst>"),
                        )),
                    }
                }
                text.push_str(&sub(xml, p, edits).ok_or_else(bad)?);
            }
            None => {
                let ext = if hidden[n].is_empty() {
                    String::new()
                } else {
                    format!(
                        "<{cp}extLst>{}</{cp}extLst>",
                        hidden_ext(&cp, &xp, &s.kind, &hidden[n])
                    )
                };
                text.push_str(&build::plot_xml(
                    &cp,
                    &s.kind,
                    &body,
                    ax,
                    s.grouping.as_deref(),
                    &ext,
                ));
            }
        }
    }
    for (j, p) in olds.iter().enumerate() {
        if !slots.iter().any(|s| s.reuse == Some(j)) && p.child("dLbls").is_some() {
            dropped.push("整张图的数据标签");
        }
    }

    let mut p = Patches::default();
    p.put(olds[0].start, olds[0].end, text);
    for o in &olds[1..] {
        p.put(o.start, o.end, "");
    }
    // 留着的坐标轴：这一组的类型变了时改位置（条形图的分类轴在左边）和 `crossBetween`。
    let group_changed = |sec: bool| {
        let mut a: Vec<&str> = metas
            .iter()
            .filter(|m| m.secondary == sec)
            .map(|m| m.kind.as_str())
            .collect();
        let mut b = kinds_of(sec);
        a.sort_unstable();
        a.dedup();
        b.sort_unstable();
        b.dedup();
        a != b
    };
    for (sec, pair) in [(false, primary), (true, second)] {
        let Some((cat, val)) = pair else { continue };
        if !group_changed(sec) {
            continue;
        }
        let kinds = kinds_of(sec);
        let bar = kinds.contains(&"bar");
        let (cat_pos, val_pos) = match (sec, bar) {
            (false, true) => ("l", "b"),
            (false, false) => ("b", "l"),
            (true, true) => ("r", "t"),
            (true, false) => ("b", "r"),
        };
        for a in axes
            .iter()
            .filter(|a| !gone_axes.contains(&ax_id(a).unwrap_or(0)))
        {
            let id = ax_id(a);
            let want = if id == Some(cat) {
                cat_pos
            } else if id == Some(val) {
                val_pos
            } else {
                continue;
            };
            if let Some(pos) = a.child("axPos")
                && pos.attr("val") != Some(want)
            {
                p.put(pos.start, pos.end, format!("<{cp}axPos val=\"{want}\"/>"));
            }
            if id == Some(val)
                && let Some(cb) = a.child("crossBetween")
            {
                let want = build::cross_between(&kinds);
                if cb.attr("val") != Some(want) {
                    p.put(
                        cb.start,
                        cb.end,
                        format!("<{cp}crossBetween val=\"{want}\"/>"),
                    );
                }
            }
        }
    }
    for a in &axes {
        if ax_id(a).is_some_and(|id| gone_axes.contains(&id)) {
            p.put(a.start, a.end, "");
        }
    }
    if !new_axes.is_empty() {
        let at = axes.last().map_or(olds[olds.len() - 1].end, |a| a.end);
        p.put(at, at, new_axes);
    }
    let out = p.apply(xml).ok_or_else(bad)?;
    dropped.sort_unstable();
    dropped.dedup();
    Ok((out, dropped))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(kind: &str, secondary: bool, grouping: Option<&str>) -> PlotMeta {
        PlotMeta {
            kind: kind.into(),
            secondary,
            grouping: grouping.map(String::from),
            ax: Some(if secondary { (3, 4) } else { (1, 2) }),
            hidden: 0,
        }
    }

    #[test]
    fn slots_go_area_bar_line_primary_first() {
        let plots = [meta("column", false, Some("stacked"))];
        let t = |k: &str, s: bool| (k.to_string(), s);
        let slots = layout(
            &plots,
            &[t("line", true), t("column", false), t("area", false)],
        );
        let got: Vec<(&str, bool, Option<usize>)> = slots
            .iter()
            .map(|s| (s.kind.as_str(), s.secondary, s.reuse))
            .collect();
        assert_eq!(
            got,
            [
                ("area", false, None),
                ("column", false, Some(0)),
                ("line", true, None)
            ]
        );
        assert!(slots[1].stacked() && !slots[0].stacked());
        // 整张换成折线：柱形图没了，堆积接过来。
        let slots = layout(&plots, &[t("line", false)]);
        assert!(slots[0].stacked() && slots[0].reuse.is_none());
    }
}
