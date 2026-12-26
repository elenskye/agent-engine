//! 改一份图表 XML 里和格子、表、包无关的几步：换标题、换类型和数据后重排、样子（颜色、标签、坐标轴、图例）。
//! `excel_chart`（`apply`）和只管一份图表部件的公开接口（`part`）共用。
use super::build::{self, Series};
use super::combo::{self, Target};
use super::labels;
use super::model::{self, kind_label};
use super::style::{self, Ap, Font, Lab, Paint};
use crate::formula::quote_sheet;
use crate::pkg::{A_NS, C_NS};
use crate::xml::patch::{El, Patches, parse};

/// 部件接口里的通用叫法。
pub(super) const LABEL: &str = "图表";

/// 有的程序把轴号写成负数或大于 i32::MAX 的无符号数。Office 可能不认这两种写法。
/// 按第一次出现的先后分配未使用的小正数；有符号和无符号的同一轴用同一个新号。
pub(super) fn plain_ids(xml: &str) -> Option<String> {
    let root = parse(xml)?;
    let mut ids = vec![];
    if let Some(area) = root.path(&["chart", "plotArea"]) {
        for plot in &area.children {
            if plot.namespace.as_deref() == Some(C_NS)
                && (plot.local().ends_with("Chart") || plot.local().ends_with("Ax"))
            {
                ids.extend(plot.kids("axId"));
                ids.extend(plot.kids("crossAx"));
            }
        }
    }
    ids.sort_by_key(|e| e.start);
    let mut used: std::collections::HashSet<u32> = ids
        .iter()
        .filter_map(|e| model::axis_id(e.attr("val")?))
        .collect();
    let mut assigned = std::collections::HashMap::new();
    let mut next = build::AXES.0..=i32::MAX as u32;
    let mut p = Patches::default();
    for e in ids {
        let Some(id) = e.attr("val").and_then(model::axis_id) else {
            continue;
        };
        if id > i32::MAX as u32 {
            let id = match assigned.get(&id) {
                Some(&n) => n,
                None => {
                    let n = next.find(|n| !used.contains(n))?;
                    used.insert(n);
                    assigned.insert(id, n);
                    n
                }
            };
            let tag = e.tag(xml);
            let tag = crate::xml::with_attr(tag, "val", Some(&id.to_string()));
            p.put(e.start, e.start + e.tag(xml).len(), tag);
        }
    }
    p.apply(xml)
}

/// 重排会把系列、标签从一个作用域搬到另一个。为图表和 DrawingML 选整份都有效的别名，
/// 只有需要时才在根上补声明、换元素名。原来的声明（包括扩展、QName 属性用的）全部保留。
pub(super) fn stable_prefixes(xml: &str) -> Option<String> {
    let root = parse(xml)?;
    if root.namespace.as_deref() != Some(C_NS) {
        return Some(xml.to_string());
    }
    fn elements<'a>(el: &'a El, out: &mut Vec<&'a El>) {
        out.push(el);
        for child in &el.children {
            elements(child, out);
        }
    }
    let mut all = vec![];
    elements(&root, &mut all);
    let key = |prefix: &str| {
        prefix
            .strip_suffix(':')
            .map_or("xmlns".into(), |p| format!("xmlns:{p}"))
    };
    let mut declared: std::collections::HashMap<&str, std::collections::HashSet<&str>> =
        std::collections::HashMap::new();
    for e in &all {
        for (k, v) in &e.attrs {
            if k == "xmlns" || k.starts_with("xmlns:") {
                declared.entry(k).or_default().insert(v);
            }
        }
    }
    let safe = |prefix: &str, uri: &str| {
        declared
            .get(key(prefix).as_str())
            .is_none_or(|uris| uris.len() == 1 && uris.contains(uri))
    };
    let mut p = Patches::default();
    let mut declarations = String::new();
    for (uri, preferred) in [(C_NS, "c"), (A_NS, "a")] {
        let old = if uri == C_NS {
            Some(root.prefix().to_string())
        } else {
            root.prefix_for(uri)
        };
        let usable = |prefix: &str| (uri == C_NS || !prefix.is_empty()) && safe(prefix, uri);
        let prefix = old
            .filter(|p| usable(p))
            .or_else(|| {
                all.iter()
                    .filter(|e| e.namespace.as_deref() == Some(uri))
                    .map(|e| e.prefix())
                    .find(|p| !p.is_empty() && usable(p))
                    .map(str::to_string)
            })
            .or_else(|| {
                (0..)
                    .map(|i| {
                        if i == 0 {
                            format!("{preferred}:")
                        } else {
                            format!("{preferred}{i}:")
                        }
                    })
                    .find(|p| usable(p) && !declarations.contains(&key(p)))
            });
        let prefix = prefix?;
        let k = key(&prefix);
        if !root.bindings.iter().any(|(n, v)| n == &k && v == uri) {
            declarations.push_str(&format!(" {k}=\"{uri}\""));
        }
        for e in all
            .iter()
            .filter(|e| e.namespace.as_deref() == Some(uri) && e.prefix() != prefix)
        {
            let local = e.name.rsplit(':').next()?;
            let name = format!("{prefix}{local}");
            p.put(e.start + 1, e.start + 1 + e.name.len(), &name);
            if !e.empty {
                p.put(e.inner_end + 2, e.inner_end + 2 + e.name.len(), &name);
            }
        }
    }
    for e in all.iter().filter(|e| {
        matches!(
            e.local(),
            "ser" | "filteredSer" | "dLbls" | "txPr" | "rich" | "pPr" | "rPr" | "bodyPr"
        )
    }) {
        let mut local = String::new();
        for (k, v) in e.bindings.iter() {
            if !e.attrs.iter().any(|(n, _)| n == k)
                && (!root.bindings.iter().any(|(n, value)| n == k && value == v)
                    || declared.get(k.as_str()).is_some_and(|uris| uris.len() > 1))
            {
                local.push_str(&format!(" {k}=\"{}\"", crate::xml::esc_attr(v)));
            }
        }
        if !e.bindings.iter().any(|(k, _)| k == "xmlns") && declared.contains_key("xmlns") {
            local.push_str(" xmlns=\"\"");
        }
        if !local.is_empty() {
            let at = e.inner - if e.empty { 2 } else { 1 };
            p.put(at, at, local);
        }
    }
    if !declarations.is_empty() {
        let at = root.inner - if root.empty { 2 } else { 1 };
        p.put(at, at, declarations);
    }
    p.apply(xml)
}

pub(super) type Plain<T> = std::result::Result<T, String>;

pub(super) fn abs_ref(sheet: &str, c1: u32, r1: u32, c2: u32, r2: u32) -> String {
    let one = |c: u32, r: u32| format!("${}${r}", crate::addr::col_name(c));
    if (c1, r1) == (c2, r2) {
        format!("{}!{}", quote_sheet(sheet), one(c1, r1))
    } else {
        format!("{}!{}:{}", quote_sheet(sheet), one(c1, r1), one(c2, r2))
    }
}

/// 类型的简称（「折线」）。
pub(super) fn short(kind: &str) -> String {
    kind_label(kind).trim_end_matches('图').to_string()
}

/// 哪根坐标轴：分类轴（散点图的 x 轴）、数值轴、次数值轴。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Which {
    Category,
    Value,
    Secondary,
}

/// 排好的样子：图例（`Some(None)` 去掉）、坐标轴、每个系列的颜色和数据标签。
#[derive(Debug, Default)]
pub(super) struct Styles {
    pub legend: Option<Option<&'static str>>,
    pub axes: Vec<(Which, Option<String>, Option<String>)>,
    /// (第几个系列, 颜色, 数据标签)。
    pub looks: Vec<(usize, Option<Paint>, Option<Lab>)>,
    pub reset_colors: Vec<usize>,
    /// 新加的轴标题的字；已有的标题照旧。
    pub font: Option<Font>,
}

impl Styles {
    pub fn is_empty(&self) -> bool {
        self.legend.is_none()
            && self.axes.is_empty()
            && self.looks.is_empty()
            && self.reset_colors.is_empty()
    }
}

pub(super) fn bad(label: &str) -> String {
    format!("{label}的 XML 认不出，不能改")
}

/// 换标题：只换字，标题的版式、位置、底色、字体照旧；空的去掉（`autoTitleDeleted` 1）。`font` 是新加的标题的字。
pub(super) fn titled(xml: &str, t: &str, font: Option<Font>, label: &str) -> Plain<String> {
    let root = parse(xml).ok_or_else(|| bad(label))?;
    let chart = root.child("chart").ok_or_else(|| bad(label))?;
    let normalized;
    let (xml, root) = if !t.is_empty() && chart.path(&["title", "tx", "rich"]).is_some() {
        normalized = stable_prefixes(xml).ok_or_else(|| bad(label))?;
        (
            normalized.as_str(),
            parse(&normalized).ok_or_else(|| bad(label))?,
        )
    } else {
        (xml, root)
    };
    let chart = root.child("chart").ok_or_else(|| bad(label))?;
    let cp = chart.prefix().to_string();
    let (ap, declare) = style::drawing_prefix(chart);
    let mut p = Patches::default();
    let title = chart.child("title");
    let deleted = chart.child("autoTitleDeleted");
    if t.is_empty() {
        let flag = format!("<{cp}autoTitleDeleted val=\"1\"/>");
        match (title, deleted) {
            (Some(ti), Some(d)) => {
                p.put(ti.start, ti.end, "");
                p.put(d.start, d.end, flag);
            }
            (Some(ti), None) => p.put(ti.start, ti.end, flag),
            (None, Some(d)) => p.put(d.start, d.end, flag),
            (None, None) => p.put(chart.inner, chart.inner, flag),
        }
    } else {
        match title {
            Some(ti) if !ti.empty => {
                let (ap, declare) = style::drawing_prefix(ti);
                let tx =
                    build::title_tx(ti.prefix(), &ap, declare, t, ti.path(&["tx", "rich"]), xml);
                match ti.child("tx") {
                    Some(old) => p.put(old.start, old.end, tx),
                    None => p.put(ti.inner, ti.inner, tx),
                }
            }
            Some(ti) => p.put(
                ti.start,
                ti.end,
                build::title_xml(&cp, &ap, declare, t, font),
            ),
            None => p.put(
                chart.inner,
                chart.inner,
                build::title_xml(&cp, &ap, declare, t, font),
            ),
        }
        if let Some(d) = deleted.filter(|d| d.attr("val") != Some("0")) {
            p.put(d.start, d.end, format!("<{cp}autoTitleDeleted val=\"0\"/>"));
        }
    }
    p.apply(xml).ok_or_else(|| bad(label))
}

/// 重排完的 XML、换类型时没带过去的设置、有没有去掉新类型不支持的标签位置。
pub(super) struct Regrouped {
    pub xml: String,
    pub dropped: Vec<&'static str>,
    pub stripped: bool,
    pub percent: bool,
}

/// 换了类型、分组或数据：排出每个系列改完的 XML，交给 `combo::rebuild` 重排绘图区。交回新 XML 和没带过去的。
/// 部件接口的主次轴搬家也下沉标签；工作簿只在实际换图型时下沉，沿用原来其他请求的输出。
pub(super) fn regrouped(
    xml: &str,
    targets: &[Target],
    data: Option<&[Series]>,
    pairing: Option<&[Option<usize>]>,
    sink_labels: bool,
    label: &str,
) -> Plain<Regrouped> {
    let normalized = stable_prefixes(xml).ok_or_else(|| bad(label))?;
    let xml = normalized.as_str();
    let root = parse(xml).ok_or_else(|| bad(label))?;
    let chart = root.child("chart").ok_or_else(|| bad(label))?;
    let plots = model::plots(chart);
    let metas = model::metas(chart, &plots);
    let ordered = model::ordered(&plots);
    let changes_type = targets.iter().enumerate().any(|(k, t)| {
        pairing
            .map_or(Some(k), |p| p[k])
            .and_then(|i| ordered.get(i))
            .is_some_and(|(i, _)| metas[*i].kind != t.0)
    });
    let sunk;
    let (xml, root) = if sink_labels || changes_type {
        sunk = labels::sunk(xml, false)?;
        (sunk.as_str(), parse(&sunk).ok_or_else(|| bad(label))?)
    } else {
        (xml, root)
    };
    let cp = root.prefix().to_string();
    let chart = root.child("chart").ok_or_else(|| bad(label))?;
    let plots = model::plots(chart);
    let metas = model::metas(chart, &plots);
    let olds = model::ordered(&plots);
    let slots = combo::layout(&metas, targets);
    // 新系列的编号避开整张图里用过的（隐藏的也算）。
    let mut every: Vec<&El> = vec![];
    root.all("ser", &mut every);
    root.all("filteredSer", &mut every);
    let next_of = |tag: &str| {
        every
            .iter()
            .filter_map(|s| s.child(tag)?.attr("val")?.trim().parse::<u32>().ok())
            .max()
            .map_or(0, |m| m + 1)
    };
    let (mut next_idx, mut next_order) = (next_of("idx"), next_of("order"));
    let mut sers: Vec<String> = vec![];
    let mut dropped: Vec<&'static str> = vec![];
    let mut stripped = false;
    let mut percent = false;
    let (ap, declare) = style::drawing_prefix(&root);
    let a = Ap { ap: &ap, declare };
    for (k, (kind, _)) in targets.iter().enumerate() {
        let new = data.map(|d| &d[k]);
        let stacked = slots
            .iter()
            .find(|s| s.members.contains(&k))
            .is_some_and(combo::Slot::stacked);
        match pairing.map_or(Some(k), |p| p[k]).and_then(|i| olds.get(i)) {
            Some((pi, old)) => {
                let moved = build::element(&metas[*pi].kind) != build::element(kind);
                if new.is_none() && !moved {
                    sers.push(old.raw(xml).to_string());
                    continue;
                }
                let old_kind = &metas[*pi].kind;
                let (x, d) = build::merged_ser(&cp, old, xml, kind, new, old_kind, true);
                dropped.extend(d);
                let (x, changed) = converted_color(&x, old, old_kind, kind, &cp, &a, &mut dropped)?;
                percent |= changed;
                if moved || metas[*pi].stacked() != stacked {
                    let (x, s) = style::strip_position(&x, old, kind, stacked)?;
                    stripped |= s;
                    sers.push(x);
                } else {
                    sers.push(x);
                }
            }
            None => {
                let s = new.ok_or_else(|| bad(label))?;
                sers.push(build::ser_xml(&cp, kind, next_idx, next_order, s));
                next_idx += 1;
                next_order += 1;
            }
        }
    }
    if pairing.is_some() {
        // 可见顺序按新区域排列；跳过隐藏系列占用的 order。
        let hidden = plots
            .iter()
            .flat_map(|p| model::hidden_of(p))
            .filter_map(|s| s.child("order")?.attr("val")?.trim().parse::<u32>().ok())
            .collect::<Vec<_>>();
        for (ser, k) in sers
            .iter_mut()
            .zip((0u32..).filter(|k| !hidden.contains(k)))
        {
            let root = parse(ser).ok_or_else(|| bad(label))?;
            let order = root.child("order").ok_or_else(|| bad(label))?;
            let mut patch = Patches::default();
            patch.put(order.start, order.end, format!("<{cp}order val=\"{k}\"/>"));
            *ser = patch.apply(ser).ok_or_else(|| bad(label))?;
        }
    }
    let (out, more) = combo::rebuild(xml, &sers, targets, changes_type)?;
    dropped.extend(more);
    dropped.sort_unstable();
    dropped.dedup();
    Ok(Regrouped {
        xml: out,
        dropped,
        stripped,
        percent,
    })
}

/// 换图型时迁移系列颜色，饼图逐块用主题色；从饼图换走时去掉百分比标签。
pub(super) fn converted_color(
    ser: &str,
    old: &El,
    old_kind: &str,
    kind: &str,
    cp: &str,
    a: &Ap<'_>,
    dropped: &mut Vec<&'static str>,
) -> Plain<(String, bool)> {
    let by_line = |k: &str| matches!(k, "line" | "scatter");
    let mut x = ser.to_string();
    if kind != old_kind {
        if kind == "pie" {
            x = style::with_points(&x, old, cp, a)?;
        } else if by_line(kind) != by_line(old_kind) {
            let root = crate::xml::patch::chart_fragment(&x, old).ok_or_else(|| bad(LABEL))?;
            let shape = root.child("spPr");
            let holder = if by_line(old_kind) {
                shape.and_then(|s| s.child("ln"))
            } else {
                shape
            };
            let solid = holder
                .and_then(|h| h.child("solidFill"))
                .map(|f| f.raw(&x).to_string());
            if solid.is_none()
                && holder.is_some_and(|h| {
                    h.children.iter().any(|f| {
                        matches!(
                            f.local(),
                            "gradFill" | "pattFill" | "blipFill" | "noFill" | "grpFill"
                        )
                    })
                })
            {
                dropped.push("系列填充或线条的格式");
            }
            x = style::without_shape(&x, old)?;
            if let Some(solid) = solid {
                x = style::with_solid(&x, old, cp, a, kind, &solid)?;
            }
        }
        if old_kind == "pie" {
            return labels::from_pie(&x, old);
        }
    }
    Ok((x, false))
}

/// 样子：每个系列的颜色和数据标签、坐标轴的标题和格式、图例。交回新 XML 和提醒。
pub(super) fn styled(
    xml: &str,
    s: &Styles,
    names: &[String],
    label: &str,
) -> Plain<(String, Vec<String>)> {
    let mut xml = xml.to_string();
    let mut warnings = vec![];
    if !s.looks.is_empty() || !s.reset_colors.is_empty() {
        xml = stable_prefixes(&xml).ok_or_else(|| bad(label))?;
        let root = parse(&xml).ok_or_else(|| bad(label))?;
        let cp = root.prefix().to_string();
        let (ap, declare) = style::drawing_prefix(&root);
        let a = Ap { ap: &ap, declare };
        let chart = root.child("chart").ok_or_else(|| bad(label))?;
        let plots = model::plots(chart);
        let metas = model::metas(chart, &plots);
        let sers = model::ordered(&plots);
        let mut p = Patches::default();
        let mut looks = s.looks.clone();
        for &k in &s.reset_colors {
            if !looks.iter().any(|x| x.0 == k) {
                looks.push((k, None, None));
            }
        }
        for (k, color, lab) in &looks {
            let (pi, ser) = sers.get(*k).ok_or_else(|| bad(label))?;
            let kind = metas[*pi].kind.as_str();
            let mut x = ser.raw(&xml).to_string();
            if let Some(paint) = color {
                x = style::with_color(&x, ser, &cp, &a, kind, paint)?;
            } else if s.reset_colors.contains(k) {
                x = style::without_color(&x, ser, kind)?;
            }
            if let Some(lab) = lab {
                let (y, points) = style::with_labels(&x, ser, &cp, kind, lab)?;
                x = y;
                if points {
                    let name = names.get(*k).filter(|n| !n.is_empty());
                    warnings.push(format!(
                        "{label}：系列 {}{} 单个点的数据标签设置去掉了",
                        k + 1,
                        name.map_or(String::new(), |n| format!("「{n}」"))
                    ));
                }
            }
            p.put(ser.start, ser.end, x);
        }
        xml = p.apply(&xml).ok_or_else(|| bad(label))?;
    }
    if !s.axes.is_empty() {
        let root = parse(&xml).ok_or_else(|| bad(label))?;
        let chart = root.child("chart").ok_or_else(|| bad(label))?;
        let metas = model::metas(chart, &model::plots(chart));
        let primary = metas.iter().find(|m| !m.secondary).and_then(|m| m.ax);
        let second = metas.iter().find(|m| m.secondary).and_then(|m| m.ax);
        let ids: Vec<(u32, &Option<String>, &Option<String>)> = s
            .axes
            .iter()
            .map(|(w, t, f)| {
                let id = match w {
                    Which::Category => primary.map(|p| p.0),
                    Which::Value => primary.map(|p| p.1),
                    Which::Secondary => second.map(|p| p.1),
                };
                id.map(|id| (id, t, f)).ok_or_else(|| bad(label))
            })
            .collect::<Plain<_>>()?;
        for (id, t, f) in ids {
            xml = style::with_axis(&xml, id, t.as_deref(), f.as_deref(), s.font)?;
        }
    }
    if let Some(code) = s.legend {
        xml = style::with_legend(&xml, code)?;
    }
    Ok((xml, warnings))
}
