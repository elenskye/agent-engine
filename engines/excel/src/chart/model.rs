//! 读：每张表的 drawing（`crate::drawing`）上的每张图的类型、标题、系列、绘图元素和坐标轴组、隐藏的系列。
use super::part::ex::read as ext;
use super::{ChartInfo, SeriesInfo};
use crate::drawing::{self, Obj};
use crate::pkg::{Package, SheetKind, SheetPart, damaged, root_of};
use crate::xml::patch::El;
use crate::{Cancel, Result};
use std::cell::OnceCell;
use std::collections::HashMap;

/// 绘图区里的一个绘图元素（`c:barChart` 这类）。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlotMeta {
    pub kind: String,
    /// 在次坐标轴那组。
    pub secondary: bool,
    /// `c:grouping`（堆积、百分比堆积……）。
    pub grouping: Option<String>,
    /// 两个 `axId`（分类轴、数值轴；饼图没有）。
    pub ax: Option<(u32, u32)>,
    /// `c:extLst` 里藏着的系列个数。
    pub hidden: usize,
}

impl PlotMeta {
    pub fn stacked(&self) -> bool {
        matches!(self.grouping.as_deref(), Some("stacked" | "percentStacked"))
    }
}

/// 开关元素（`c:delete`、`c:showVal`……）在，而且没写成关。
pub(super) fn on(e: &El, local: &str) -> bool {
    e.child(local)
        .is_some_and(|x| !matches!(x.attr("val"), Some("0" | "false")))
}

/// 一张图（解析过的 chart 部件）。
#[derive(Debug, Clone)]
pub(crate) struct ChartDoc {
    pub kind: String,
    pub kinds: Vec<String>,
    pub title: Option<String>,
    pub title_ref: Option<String>,
    /// 看得见的系列，按 `c:order` 排（Excel「选择数据」里的先后）。
    pub series: Vec<SeriesInfo>,
    /// 每个系列在第几个绘图元素里（和 `series` 一一对应）。
    pub sers: Vec<usize>,
    pub plots: Vec<PlotMeta>,
    /// 隐藏的系列个数。
    pub hidden: usize,
    /// 能改数据、类型、系列和样子：二维的柱、条、折线、面积、饼、散点和它们的组合（§8.4）。
    pub editable: bool,
    pub pivot: bool,
    /// 新式图表（chartEx）。
    pub ex: bool,
    /// 新式图表读出来的样子；普通图没有。
    pub ext: Option<Box<ext::Doc>>,
}

/// 绘图区里一种图的类型。
pub(crate) fn plot_kind(plot: &El) -> Option<&'static str> {
    let dir = plot
        .child("barDir")
        .and_then(|d| d.attr("val"))
        .unwrap_or("col");
    Some(match plot.local() {
        "barChart" if dir == "bar" => "bar",
        "barChart" => "column",
        "bar3DChart" if dir == "bar" => "bar_3d",
        "bar3DChart" => "column_3d",
        "lineChart" => "line",
        "line3DChart" => "line_3d",
        "pieChart" => "pie",
        "pie3DChart" => "pie_3d",
        "doughnutChart" => "doughnut",
        "ofPieChart" => "of_pie",
        "areaChart" => "area",
        "area3DChart" => "area_3d",
        "scatterChart" => "scatter",
        "radarChart" => "radar",
        "bubbleChart" => "bubble",
        "stockChart" => "stock",
        "surfaceChart" => "surface",
        "surface3DChart" => "surface_3d",
        _ => return None,
    })
}

/// 类型的中文名。
pub(crate) fn kind_label(kind: &str) -> String {
    let base = |k: &str| match k {
        "column" => "柱形图",
        "bar" => "条形图",
        "line" => "折线图",
        "pie" => "饼图",
        "area" => "面积图",
        "scatter" => "散点图",
        "doughnut" => "圆环图",
        "radar" => "雷达图",
        "bubble" => "气泡图",
        "stock" => "股价图",
        "surface" => "曲面图",
        "of_pie" => "复合饼图",
        "waterfall" => "瀑布图",
        "funnel" => "漏斗图",
        "sunburst" => "旭日图",
        "treemap" => "树状图",
        "histogram" => "直方图",
        "pareto" => "排列图",
        "box_whisker" => "箱线图",
        _ => "图",
    };
    match kind.strip_suffix("_3d") {
        Some(k) => format!("三维{}", base(k)),
        None if kind == "other" => "新式图表（地图等）".into(),
        None => base(kind).into(),
    }
}

/// 绘图区里的每种图。
pub(crate) fn plots(chart: &El) -> Vec<&El> {
    chart
        .child("plotArea")
        .map(|p| {
            p.children
                .iter()
                .filter(|c| plot_kind(c).is_some())
                .collect()
        })
        .unwrap_or_default()
}

fn reference(e: Option<&El>, xml: &str) -> Option<String> {
    let e = e?;
    for kind in ["numRef", "strRef", "multiLvlStrRef"] {
        if let Some(f) = e.path(&[kind, "f"]) {
            return Some(f.text(xml));
        }
    }
    (e.child("numLit").is_some() || e.child("strLit").is_some()).then(|| "图里的值".into())
}

fn first_cached(e: &El, xml: &str) -> Option<String> {
    let mut pts = vec![];
    e.all("v", &mut pts);
    pts.first().map(|v| v.text(xml))
}

fn series_of(ser: &El, xml: &str) -> SeriesInfo {
    let tx = ser.child("tx");
    let name_ref = tx
        .and_then(|t| t.path(&["strRef", "f"]))
        .map(|f| f.text(xml));
    let name = tx.and_then(|t| first_cached(t, xml));
    SeriesInfo {
        name,
        name_ref,
        categories: reference(ser.child("cat").or_else(|| ser.child("xVal")), xml),
        values: reference(ser.child("val").or_else(|| ser.child("yVal")), xml),
        kind: None,
        secondary: false,
    }
}

/// 轴号有时被存成有符号的 32 位整数。
pub(super) fn axis_id(v: &str) -> Option<u32> {
    let v = v.trim();
    v.parse()
        .ok()
        .or_else(|| v.parse::<i32>().ok().map(|n| n as u32))
}

/// 绘图元素的两个 `axId`。
pub(crate) fn ax_of(plot: &El) -> Option<(u32, u32)> {
    let ids: Vec<u32> = plot
        .kids("axId")
        .filter_map(|a| a.attr("val").and_then(axis_id))
        .collect();
    match ids.as_slice() {
        [a, b, ..] => Some((*a, *b)),
        _ => None,
    }
}

/// 绘图元素 `c:extLst` 里藏着的系列（`c15:filtered*Series` 里的 `c15:ser`）。
pub(crate) fn hidden_of(plot: &El) -> Vec<&El> {
    let mut out = vec![];
    for ext in plot.child("extLst").iter().flat_map(|l| l.kids("ext")) {
        for w in &ext.children {
            let l = w.local();
            if l.starts_with("filtered") && l.ends_with("Series") {
                out.extend(w.kids("filteredSer").chain(w.kids("ser")));
            }
        }
    }
    out
}

/// 看得见的系列，按 `c:order` 排（一样的照文件里的先后）：(第几个绘图元素, 系列)。
pub(crate) fn ordered<'a>(plots: &[&'a El]) -> Vec<(usize, &'a El)> {
    let mut all: Vec<(u32, usize, usize, &El)> = vec![];
    for (i, p) in plots.iter().enumerate() {
        for s in p.kids("ser") {
            let order = s
                .child("order")
                .and_then(|o| o.attr("val"))
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(u32::MAX);
            all.push((order, all.len(), i, s));
        }
    }
    all.sort_by_key(|(o, n, ..)| (*o, *n));
    all.into_iter().map(|(_, _, i, s)| (i, s)).collect()
}

/// 主轴按轴声明判断：次轴通常在上/右侧、交于最大值，或隐藏分类轴。
pub(crate) fn metas(chart: &El, plots: &[&El]) -> Vec<PlotMeta> {
    let axes: Vec<_> = chart
        .child("plotArea")
        .into_iter()
        .flat_map(|area| &area.children)
        .filter(|a| a.local().ends_with("Ax"))
        .collect();
    let axis = |id| {
        axes.iter().copied().find(|a| {
            a.child("axId")
                .and_then(|n| n.attr("val"))
                .and_then(axis_id)
                == Some(id)
        })
    };
    let pair = |plot: &&El| {
        let (a, b) = ax_of(plot)?;
        let swap = match (axis(a), axis(b)) {
            (Some(x), Some(y)) => {
                x.local() == "valAx"
                    && (matches!(y.local(), "catAx" | "dateAx")
                        || (plot_kind(plot) == Some("scatter")
                            && matches!(
                                x.child("axPos").and_then(|n| n.attr("val")),
                                Some("l" | "r")
                            )
                            && matches!(
                                y.child("axPos").and_then(|n| n.attr("val")),
                                Some("b" | "t")
                            )))
            }
            _ => false,
        };
        Some(if swap { (b, a) } else { (a, b) })
    };
    let primary = plots.iter().filter_map(pair).min_by_key(|&(a, b)| {
        let members: Vec<_> = axes
            .iter()
            .enumerate()
            .filter(|(_, axis)| {
                axis.child("axId")
                    .and_then(|id| id.attr("val"))
                    .and_then(axis_id)
                    .is_some_and(|id| id == a || id == b)
            })
            .collect();
        let crosses = members
            .iter()
            .filter(|(_, a)| a.child("crosses").and_then(|n| n.attr("val")) == Some("max"))
            .count();
        let upper = members
            .iter()
            .filter(|(_, a)| {
                matches!(
                    a.child("axPos").and_then(|n| n.attr("val")),
                    Some("t" | "r")
                )
            })
            .count();
        let deleted = members
            .iter()
            .filter(|(_, axis)| {
                axis.child("delete")
                    .is_some_and(|d| !matches!(d.attr("val"), Some("0" | "false")))
            })
            .count();
        (
            crosses,
            upper,
            deleted,
            members.first().map_or(usize::MAX, |(i, _)| *i),
        )
    });
    plots
        .iter()
        .map(|p| {
            let ax = pair(p);
            PlotMeta {
                kind: plot_kind(p).unwrap_or("other").to_string(),
                secondary: ax.is_some() && ax != primary,
                grouping: p
                    .child("grouping")
                    .and_then(|g| g.attr("val"))
                    .map(String::from),
                ax,
                hidden: hidden_of(p).len(),
            }
        })
        .collect()
}

/// 能改数据、类型、系列和样子的：只有一个饼图或一个散点图；或者柱、折线、面积（条形只和条形）组成的、
/// 最多两组坐标轴的组合，每个绘图元素的两根轴都在、同一组里同一种绘图元素只有一个。
fn can_edit(chart: &El, plots: &[&El], metas: &[PlotMeta]) -> bool {
    let kinds: Vec<&str> = metas.iter().map(|m| m.kind.as_str()).collect();
    match kinds.as_slice() {
        ["pie"] | ["scatter"] => return true,
        [] => return false,
        _ => {}
    }
    if !kinds
        .iter()
        .all(|k| matches!(*k, "column" | "bar" | "line" | "area"))
    {
        return false;
    }
    if kinds.contains(&"bar") && !kinds.iter().all(|k| *k == "bar") {
        return false;
    }
    let axes: Vec<u32> = chart
        .child("plotArea")
        .map(|a| {
            a.children
                .iter()
                .filter(|x| x.local().ends_with("Ax"))
                .filter_map(|x| axis_id(x.child("axId")?.attr("val")?))
                .collect()
        })
        .unwrap_or_default();
    let mut pairs = vec![];
    let mut seen = vec![];
    for (p, m) in plots.iter().zip(metas) {
        let Some((a, b)) = m.ax else {
            return false;
        };
        if !axes.contains(&a) || !axes.contains(&b) {
            return false;
        }
        if !pairs.contains(&(a, b)) {
            pairs.push((a, b));
        }
        let key = (p.local().to_string(), m.secondary);
        if seen.contains(&key) {
            return false;
        }
        seen.push(key);
    }
    pairs.len() <= 2
}

/// 解析一个新式图表部件。`resolve` 把 Excel 写的隐藏名称（`_xlchart.v1.0`）换成它指的格子。
fn extended_doc(xml: &str, resolve: ext::Resolve<'_>) -> Result<ChartDoc> {
    let doc = ext::doc(xml, resolve).map_err(|_| damaged())?;
    Ok(ChartDoc {
        kind: doc.kind.clone(),
        kinds: vec![],
        title: doc.title.clone(),
        title_ref: doc.title_ref.clone(),
        series: doc
            .series
            .iter()
            .map(|s| SeriesInfo {
                name: Some(s.name.clone()).filter(|n| !n.is_empty()),
                name_ref: s.name_ref.clone(),
                categories: s.cats_ref.clone(),
                values: s.vals_ref.clone(),
                kind: None,
                secondary: false,
            })
            .collect(),
        sers: vec![],
        plots: vec![],
        hidden: doc.hidden,
        editable: doc.why.is_none(),
        pivot: false,
        ex: true,
        ext: Some(Box::new(doc)),
    })
}

/// 工作簿里的隐藏名称：小写的名字 → 它指的格子。
fn chart_names(pkg: &Package<'_>) -> Result<HashMap<String, String>> {
    let xml = pkg.read(&pkg.workbook_path()?)?.ok_or_else(damaged)?;
    let root = root_of(&xml)?;
    Ok(root
        .child("definedNames")
        .into_iter()
        .flat_map(|l| l.kids("definedName"))
        .filter_map(|d| {
            let name = d.attr("name")?.to_lowercase();
            let to = d.text(&xml);
            name.starts_with("_xlchart.")
                .then(|| (name, to.trim().trim_start_matches('=').to_string()))
        })
        .collect())
}

/// 解析一个普通的 chart 部件。
pub(crate) fn chart_doc(xml: &str) -> Result<ChartDoc> {
    let root = root_of(xml)?;
    let chart = root.child("chart").ok_or_else(damaged)?;
    let plots = plots(chart);
    let metas = metas(chart, &plots);
    let kinds: Vec<String> = metas.iter().map(|m| m.kind.clone()).collect();
    let kind = match kinds.as_slice() {
        [one] => one.clone(),
        [] => "other".into(),
        _ => "combo".into(),
    };
    let combo = kinds.len() > 1;
    // 同一种画在两组坐标轴上（如两个折线元素）也算组合图，`kinds` 每种只写一次
    let mut kinds = kinds;
    let mut seen = std::collections::HashSet::new();
    kinds.retain(|k| seen.insert(k.clone()));
    let mut series = vec![];
    let mut sers = vec![];
    for (i, s) in ordered(&plots) {
        let mut info = series_of(s, xml);
        if combo {
            info.kind = Some(metas[i].kind.clone());
            info.secondary = metas[i].secondary;
        }
        series.push(info);
        sers.push(i);
    }
    let (mut title, mut title_ref) = (None, None);
    if let Some(t) = chart.child("title") {
        if let Some(rich) = t.path(&["tx", "rich"]) {
            let paras: Vec<String> = rich
                .kids("p")
                .map(|p| {
                    let mut ts = vec![];
                    p.all("t", &mut ts);
                    ts.iter().map(|t| t.text(xml)).collect::<String>()
                })
                .collect();
            title = Some(paras.join(" "));
        } else if let Some(r) = t.path(&["tx", "strRef"]) {
            title_ref = r.child("f").map(|f| f.text(xml));
            title = first_cached(r, xml);
        }
    }
    let pivot = root.child("pivotSource").is_some();
    let editable = !pivot && can_edit(chart, &plots, &metas);
    Ok(ChartDoc {
        kinds: if combo { kinds } else { vec![] },
        kind,
        title,
        title_ref,
        series,
        sers,
        hidden: metas.iter().map(|m| m.hidden).sum(),
        plots: metas,
        editable,
        pivot,
        ex: false,
        ext: None,
    })
}

/// 一张表上的图：drawing 里第几个东西、chart 部件、解析结果。
#[derive(Debug, Clone)]
pub(crate) struct Placed {
    pub obj: usize,
    /// 在组合（`grpSp`）里（能改、能删）。
    pub grouped: bool,
    /// 从东西往下到 `graphicFrame` 的路径（删的时候用）。
    pub path: Vec<usize>,
    pub part: String,
    pub doc: ChartDoc,
}

pub(crate) type OnSheet = drawing::OnSheet<Placed>;

/// 这张表设了保护吗（图表页看 content、objects）。只扫表 XML 的顶层元素。
pub(crate) fn protected(pkg: &Package<'_>, sheet: &SheetPart) -> Result<bool> {
    let Some(part) = &sheet.part else {
        return Ok(false);
    };
    let xml = pkg.read(part)?.ok_or_else(damaged)?;
    let root = crate::xml::patch::shallow(&xml).ok_or_else(damaged)?;
    Ok(root.child("sheetProtection").is_some_and(|p| {
        let on = |k: &str| matches!(p.attr(k), Some("1" | "true"));
        if sheet.kind == SheetKind::Chart {
            on("content") || on("objects")
        } else {
            on("sheet")
        }
    }))
}

/// 读出每张表上的图。
pub(crate) fn read_all(pkg: &Package<'_>, cancel: Option<&Cancel>) -> Result<Vec<OnSheet>> {
    // 有新式图表才去读工作簿里的名称。
    let names: OnceCell<HashMap<String, String>> = OnceCell::new();
    drawing::read_all(pkg, cancel, |d| {
        let mut charts = vec![];
        for (i, obj) in d.objs.iter().enumerate() {
            for c in &obj.charts {
                let Some(crel) = d.rels.iter().find(|r| r.id == c.rid && !r.external) else {
                    continue;
                };
                let ex = crel.is("chartEx");
                if !(crel.is("chart") || ex) {
                    continue;
                }
                let Some(cxml) = pkg.read(&crel.target)? else {
                    continue;
                };
                let doc = if ex {
                    if names.get().is_none() {
                        let _ = names.set(chart_names(pkg)?);
                    }
                    let known = names.get().ok_or_else(damaged)?;
                    extended_doc(&cxml, &|t| known.get(&t.trim().to_lowercase()).cloned())?
                } else {
                    chart_doc(&cxml)?
                };
                charts.push(Placed {
                    obj: i,
                    grouped: c.grouped,
                    path: c.path.clone(),
                    part: crel.target.clone(),
                    doc,
                });
            }
        }
        Ok(charts)
    })
}

/// 列出时的一张图。
pub(crate) fn info(on: &OnSheet, n: usize) -> ChartInfo {
    let p = &on.items[n];
    let obj = on.drawing.as_ref().map(|d| &d.objs[p.obj]);
    let chartsheet = on.sheet.kind == SheetKind::Chart;
    ChartInfo {
        sheet: on.sheet.name.clone(),
        chart: n as u32 + 1,
        chartsheet,
        kind: p.doc.kind.clone(),
        kinds: p.doc.kinds.clone(),
        title: p.doc.title.clone(),
        title_ref: p.doc.title_ref.clone(),
        series: p.doc.series.clone(),
        hidden_series: p.doc.hidden,
        at: if chartsheet {
            None
        } else {
            obj.and_then(Obj::at_text)
        },
        editable: p.doc.editable,
        grouped: p.grouped,
        pivot: p.doc.pivot,
        chart_ex: p.doc.ex,
    }
}
