//! 图表核对的细处（`charts` 用）：自己读一张图的绘图元素、坐标轴组、每个系列的类型、颜色、数据标签、隐藏的系列、
//! 图例和轴标题；照请求自己排出预期（系列的类型和主次、数据标签、颜色写在哪、图例、轴）去比；再查 Excel 会修复的
//! 写法（轴号成对、次坐标轴、条形不混、数据标签的位置、系列编号、散点的 x、前缀都声明了）。规则见
//! `docs/decisions/0016`；不调用 `chart` 模块的函数，位置表、分组的规矩在这里另写一份。
use super::charts::{N, Refs, canon};
use crate::chart::{AddChart, EditChart, Labels, SeriesSet};
use crate::error::{Error, Result};
use quick_xml::events::Event;
use std::collections::HashSet;

fn fail<T>() -> Result<T> {
    Err(Error::VerifyFailed)
}

/// 元素拍平成一行字（比两份一样不一样；前缀和命名空间声明不算，字去掉首尾空白）。
pub(super) fn flat(n: &N) -> String {
    let mut s = format!("<{}", n.tag);
    for (k, v) in &n.attrs {
        s.push_str(&format!(" {k}={v:?}"));
    }
    s.push('>');
    s.push_str(n.text.trim());
    for k in &n.kids {
        s.push_str(&flat(k));
    }
    s.push_str("</>");
    s
}

fn val(n: Option<&N>) -> Option<&str> {
    n?.attr("val")
}

fn num(n: Option<&N>) -> Option<u32> {
    val(n)?.trim().parse().ok()
}

/// 绘图元素的类型：这期能改的几种，别的绘图元素写 `other`，不是绘图元素交 `None`。
pub(super) fn plot_kind(p: &N) -> Option<&'static str> {
    Some(match p.tag.as_str() {
        "barChart" if val(p.get("barDir")) == Some("bar") => "bar",
        "barChart" => "column",
        "lineChart" => "line",
        "areaChart" => "area",
        "scatterChart" => "scatter",
        "pieChart" => "pie",
        t if t.ends_with("Chart") => "other",
        _ => return None,
    })
}

/// 一个系列的 (名字, 分类, 值) 引用，写法统一过。
pub(super) fn refs_of(s: &N) -> Refs {
    let f = |n: Option<&N>| {
        let n = n?;
        ["numRef", "strRef", "multiLvlStrRef"]
            .iter()
            .find_map(|r| n.at(&[r, "f"]))
            .map(|f| canon(&f.text))
    };
    (
        s.at(&["tx", "strRef", "f"]).map(|f| canon(&f.text)),
        f(s.get("cat").or_else(|| s.get("xVal"))),
        f(s.get("val").or_else(|| s.get("yVal"))),
    )
}

/// 系列名的缓存（第一个 `v`）。
fn cached_name(s: &N) -> String {
    let mut vs = vec![];
    if let Some(tx) = s.get("tx") {
        tx.every("v", &mut vs);
    }
    vs.first()
        .map_or(String::new(), |v| v.text.trim().to_string())
}

/// 标题的字（几段用换行连）；引用格子的写 `= 引用`。
pub(super) fn title_of(holder: &N) -> Option<String> {
    let t = holder.get("title")?;
    if let Some(rich) = t.at(&["tx", "rich"]) {
        return Some(
            rich.kids
                .iter()
                .filter(|p| p.tag == "p")
                .map(|p| {
                    let mut ts = vec![];
                    p.every("t", &mut ts);
                    ts.iter().map(|t| t.all_text()).collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    t.at(&["tx", "strRef", "f"])
        .map(|f| format!("= {}", f.text))
}

pub(super) struct Plot<'a> {
    pub n: &'a N,
    pub kind: &'static str,
    pub ax: Option<(u32, u32)>,
    pub stacked: bool,
    /// 两个 `axId` 不是第一个有坐标轴的绘图元素那一对。
    pub secondary: bool,
}

pub(super) struct Ser<'a> {
    pub n: &'a N,
    pub plot: usize,
}

pub(super) struct Hidden<'a> {
    pub n: &'a N,
    pub wrapper: String,
    pub plot: usize,
}

/// 读好的一张图。
pub(super) struct Full<'a> {
    pub root: &'a N,
    pub chart: &'a N,
    pub plots: Vec<Plot<'a>>,
    /// 看得见的系列，按 `c:order` 排（一样的照文件里的先后）。
    pub series: Vec<Ser<'a>>,
    pub hidden: Vec<Hidden<'a>>,
    /// (轴号, 轴)。
    pub axes: Vec<(u32, &'a N)>,
}

pub(super) fn full(root: &N) -> Result<Full<'_>> {
    let chart = root.get("chart").ok_or(Error::VerifyFailed)?;
    let area = chart.get("plotArea").ok_or(Error::VerifyFailed)?;
    let mut plots: Vec<Plot<'_>> = vec![];
    for p in &area.kids {
        let Some(kind) = plot_kind(p) else { continue };
        let ids: Vec<u32> = p
            .kids
            .iter()
            .filter(|k| k.tag == "axId")
            .filter_map(|k| num(Some(k)))
            .collect();
        plots.push(Plot {
            n: p,
            kind,
            ax: match ids.as_slice() {
                [a, b, ..] => Some((*a, *b)),
                _ => None,
            },
            stacked: matches!(val(p.get("grouping")), Some("stacked" | "percentStacked")),
            secondary: false,
        });
    }
    let first = plots.iter().find_map(|p| p.ax);
    for p in &mut plots {
        p.secondary = p.ax.is_some() && p.ax != first;
    }
    let mut all: Vec<(u32, usize, usize, &N)> = vec![];
    let mut hidden = vec![];
    for (i, p) in plots.iter().enumerate() {
        for s in p.n.kids.iter().filter(|k| k.tag == "ser") {
            all.push((num(s.get("order")).unwrap_or(u32::MAX), all.len(), i, s));
        }
        for ext in p.n.get("extLst").iter().flat_map(|l| l.kids.iter()) {
            for w in ext
                .kids
                .iter()
                .filter(|w| w.tag.starts_with("filtered") && w.tag.ends_with("Series"))
            {
                for s in w.kids.iter().filter(|k| k.tag == "ser") {
                    hidden.push(Hidden {
                        n: s,
                        wrapper: w.tag.clone(),
                        plot: i,
                    });
                }
            }
        }
    }
    all.sort_by_key(|(o, n, ..)| (*o, *n));
    let axes = area
        .kids
        .iter()
        .filter(|a| a.tag.ends_with("Ax"))
        .filter_map(|a| Some((num(a.get("axId"))?, a)))
        .collect();
    Ok(Full {
        root,
        chart,
        series: all
            .into_iter()
            .map(|(_, _, plot, n)| Ser { n, plot })
            .collect(),
        plots,
        hidden,
        axes,
    })
}

impl Full<'_> {
    fn kind_of(&self, k: usize) -> &'static str {
        self.plots[self.series[k].plot].kind
    }

    fn secondary_of(&self, k: usize) -> bool {
        self.plots[self.series[k].plot].secondary
    }

    /// 主坐标轴那一对、次坐标轴那一对。
    fn pairs(&self) -> (Pair, Pair) {
        let first = self.plots.iter().find_map(|p| p.ax);
        let second = self
            .plots
            .iter()
            .filter_map(|p| p.ax)
            .find(|a| Some(*a) != first);
        (first, second)
    }

    fn axis(&self, id: u32) -> Option<&N> {
        self.axes.iter().find(|(i, _)| *i == id).map(|(_, a)| *a)
    }
}

// ---------- 位置表、颜色、数据标签（另写一份） ----------

/// 数据标签位置：参数里的写法 → XML 里的。
fn code(p: &str) -> Option<&'static str> {
    Some(match p {
        "center" => "ctr",
        "inside_end" => "inEnd",
        "inside_base" => "inBase",
        "outside_end" => "outEnd",
        "left" => "l",
        "right" => "r",
        "above" => "t",
        "below" => "b",
        "best_fit" => "bestFit",
        _ => return None,
    })
}

/// 这种图（堆积的柱、条另算）能用的位置（XML 里的写法）。面积图一个都不能写。
fn allowed(kind: &str, stacked: bool) -> &'static [&'static str] {
    match kind {
        "column" | "bar" if stacked => &["ctr", "inEnd", "inBase"],
        "column" | "bar" => &["ctr", "inEnd", "inBase", "outEnd"],
        "line" | "scatter" => &["ctr", "l", "r", "t", "b"],
        "pie" => &["ctr", "inEnd", "outEnd", "bestFit"],
        _ => &[],
    }
}

/// 预期的数据标签：显示值、分类名、系列名、百分比；位置；数字格式 (格式码, 跟着格子)。
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Lab {
    show: [bool; 4],
    pos: Option<&'static str>,
    fmt: Option<(String, bool)>,
}

const SHOWS: [&str; 6] = [
    "showLegendKey",
    "showVal",
    "showCatName",
    "showSerName",
    "showPercent",
    "showBubbleSize",
];

fn lab_want(l: &Labels) -> Lab {
    let list = l.show.clone().unwrap_or_else(|| vec!["value".into()]);
    let on = |k: &str| list.iter().any(|s| s.trim() == k);
    let show = [
        on("value"),
        on("category"),
        on("series_name"),
        on("percent"),
    ];
    let any = show.iter().any(|x| *x);
    Lab {
        show,
        pos: l
            .position
            .as_deref()
            .map(str::trim)
            .and_then(code)
            .filter(|_| any),
        fmt: l
            .number_format
            .as_deref()
            .filter(|_| any)
            .map(|f| match f.trim() {
                "" => ("General".to_string(), true),
                f => (f.to_string(), false),
            }),
    }
}

/// 系列上的数据标签：要 6 个 `show*` 都写了、没有单个点的设置。
fn lab_got(s: &N) -> Option<Lab> {
    let d = s.get("dLbls")?;
    if d.get("dLbl").is_some() || SHOWS.iter().any(|k| d.get(k).is_none()) {
        return None;
    }
    let on = |k: &str| matches!(val(d.get(k)), Some("1" | "true"));
    let pos = val(d.get("dLblPos")).map(|p| {
        allowed("pie", false)
            .iter()
            .chain(allowed("line", false))
            .chain(allowed("column", false))
            .find(|c| **c == p)
            .copied()
            .unwrap_or("?")
    });
    Some(Lab {
        show: [
            on("showVal"),
            on("showCatName"),
            on("showSerName"),
            on("showPercent"),
        ],
        pos,
        fmt: d.get("numFmt").map(|n| {
            (
                n.attr("formatCode").unwrap_or("").to_string(),
                matches!(n.attr("sourceLinked"), Some("1" | "true")),
            )
        }),
    })
}

fn solid(n: Option<&N>) -> Option<String> {
    Some(
        n?.at(&["solidFill", "srgbClr"])?
            .attr("val")?
            .to_ascii_uppercase(),
    )
}

/// 系列的颜色写对了地方：柱、条、面积是填充；折线是线（有标记的标记也是）；散点是标记（线不是 `noFill` 的线也是）。
fn color_ok(s: &N, kind: &str, hex: &str) -> bool {
    let hex = Some(hex.to_string());
    let sp = s.get("spPr");
    let line = sp.and_then(|x| x.get("ln"));
    let marker = s.get("marker");
    let marked = marker.is_some_and(|m| val(m.get("symbol")) != Some("none"));
    let marker_fill = marker.and_then(|m| m.get("spPr"));
    match kind {
        "line" => solid(line) == hex && (!marked || solid(marker_fill) == hex),
        "scatter" => {
            let hidden_line = line.is_some_and(|l| l.get("noFill").is_some());
            solid(marker_fill) == hex && (line.is_none() || hidden_line || solid(line) == hex)
        }
        _ => solid(sp) == hex,
    }
}

// ---------- 照请求排出的预期 ----------

/// 一个系列的预期。
#[derive(Debug, Clone)]
struct Want {
    refs: Refs,
    kind: String,
    secondary: bool,
    color: Option<String>,
    lab: Option<Lab>,
    /// 改之前是第几个系列（新加的没有）。
    old: Option<usize>,
}

/// 一组坐标轴的两个 `axId`。
type Pair = Option<(u32, u32)>;

/// 一根轴该有的样子：(0 分类轴 / 1 数值轴 / 2 次数值轴, 标题, (格式码, `sourceLinked`))。
type AxisWant = (u8, Option<String>, Option<(String, bool)>);

/// 一张图的预期（新建的或改过的）。
#[derive(Debug, Clone)]
pub(super) struct Expect {
    title: Option<String>,
    series: Vec<Want>,
    /// 给了 `legend`：`Some(None)` 去掉。
    legend: Option<Option<&'static str>>,
    /// (0 分类轴 / 1 数值轴 / 2 次数值轴, 标题, 格式)。
    axes: Vec<AxisWant>,
    /// 给了 `type`：隐藏的系列也该是这一种。
    kind: Option<String>,
    /// 只改了标题。
    title_only: bool,
    /// 类型、分组、数据变了（绘图元素重排过）。
    regrouped: bool,
    /// 给了 data（系列的缓存重写过）。
    data: bool,
}

fn legend_code(s: &str) -> Option<Option<&'static str>> {
    Some(match s.trim() {
        "right" => Some("r"),
        "left" => Some("l"),
        "top" => Some("t"),
        "bottom" => Some("b"),
        "top_right" => Some("tr"),
        "none" => None,
        _ => return None,
    })
}

/// 点名的系列是第几个（从 0 数）：按编号或名字（不分大小写）。
fn pick(s: &SeriesSet, names: &[String]) -> Result<usize> {
    match (
        s.index,
        s.name.as_deref().map(str::trim).filter(|n| !n.is_empty()),
    ) {
        (Some(i), None) if i >= 1 && (i as usize) <= names.len() => Ok(i as usize - 1),
        (None, Some(want)) => {
            let low = want.to_lowercase();
            let hits: Vec<usize> = (0..names.len())
                .filter(|&k| names[k].trim().to_lowercase() == low)
                .collect();
            match hits.as_slice() {
                [one] => Ok(*one),
                _ => fail(),
            }
        }
        _ => fail(),
    }
}

/// 系列、样子的参数套到每个系列上，排出图例、坐标轴。
#[allow(clippy::too_many_arguments)]
fn shaped(
    wants: &mut [Want],
    names: &[String],
    sets: &[SeriesSet],
    labels: Option<&Labels>,
    legend: Option<&str>,
    axes: Option<&crate::chart::Axes>,
) -> Result<(Option<Option<&'static str>>, Vec<AxisWant>)> {
    if let Some(l) = labels {
        for w in wants.iter_mut() {
            w.lab = Some(lab_want(l));
        }
    }
    for s in sets {
        let k = pick(s, names)?;
        let w = &mut wants[k];
        if let Some(t) = &s.kind {
            w.kind = t.trim().to_string();
        }
        if let Some(sec) = s.secondary {
            w.secondary = sec;
        }
        if let Some(c) = &s.color {
            let c = c.trim();
            w.color = Some(c.strip_prefix('#').unwrap_or(c).to_ascii_uppercase());
        }
        if let Some(l) = &s.data_labels {
            w.lab = Some(lab_want(l));
        }
    }
    let legend = match legend {
        Some(l) => Some(legend_code(l).ok_or(Error::VerifyFailed)?),
        None => None,
    };
    let mut out = vec![];
    if let Some(a) = axes {
        for (n, set) in [&a.category, &a.value, &a.secondary]
            .into_iter()
            .enumerate()
        {
            if let Some(s) = set {
                out.push((
                    n as u8,
                    s.title.as_deref().map(|t| t.trim().to_string()),
                    s.number_format.as_deref().map(|f| match f.trim() {
                        "" => ("General".to_string(), true),
                        f => (f.to_string(), false),
                    }),
                ));
            }
        }
    }
    Ok((legend, out))
}

impl Expect {
    /// 改一张图：`old` 是改之前的；`data` 给了是新数据的 (引用, 名字)。
    pub(super) fn edit(
        old: &Full<'_>,
        e: &EditChart,
        data: Option<Vec<(Refs, String)>>,
    ) -> Result<Expect> {
        let kind = e.kind.as_deref().map(|k| k.trim().to_string());
        let styling = !e.series.is_empty()
            || e.legend.is_some()
            || e.axes.is_some()
            || e.data_labels.is_some();
        let fresh = data.is_some();
        let restructure = fresh || kind.is_some();
        let main = old
            .plots
            .iter()
            .find(|p| !p.secondary)
            .map_or("column", |p| p.kind);
        let mut count = data.as_ref().map_or(old.series.len(), Vec::len);
        let single = |k: &str| {
            kind.as_deref() == Some(k) || (kind.is_none() && old.plots.len() == 1 && main == k)
        };
        if restructure && single("pie") {
            count = count.min(1);
        }
        let names: Vec<String> = match &data {
            Some(d) => d.iter().take(count).map(|(_, n)| n.clone()).collect(),
            None => old.series.iter().map(|s| cached_name(s.n)).collect(),
        };
        let mut wants: Vec<Want> = (0..count)
            .map(|k| {
                let has = k < old.series.len();
                let mut w = Want {
                    refs: match &data {
                        Some(d) => d[k].0.clone(),
                        None => refs_of(old.series[k].n),
                    },
                    kind: if has { old.kind_of(k) } else { main }.to_string(),
                    secondary: has && old.secondary_of(k),
                    color: None,
                    lab: None,
                    old: has.then_some(k),
                };
                if let Some(t) = &kind {
                    w.kind = t.clone();
                    if matches!(t.as_str(), "pie" | "scatter") {
                        w.secondary = false;
                    }
                }
                w
            })
            .collect();
        let (legend, axes) = if styling {
            shaped(
                &mut wants,
                &names,
                &e.series,
                e.data_labels.as_ref(),
                e.legend.as_deref(),
                e.axes.as_ref(),
            )?
        } else {
            (None, vec![])
        };
        let regrouped = restructure
            || wants.iter().enumerate().any(|(k, w)| {
                k >= old.series.len()
                    || w.kind != old.kind_of(k)
                    || w.secondary != old.secondary_of(k)
            });
        Ok(Expect {
            title: match &e.title {
                Some(t) => Some(t.trim().to_string()).filter(|t| !t.is_empty()),
                None => title_of(old.chart),
            },
            series: wants,
            legend,
            axes,
            kind,
            title_only: !restructure && !styling,
            regrouped,
            data: fresh,
        })
    }

    /// 新建一张图：`data` 是 (引用, 名字)。
    pub(super) fn add(a: &AddChart, data: Vec<(Refs, String)>) -> Result<Expect> {
        let kind = a.kind.trim().to_string();
        let mut data = data;
        if kind == "pie" {
            data.truncate(1);
        }
        let names: Vec<String> = data.iter().map(|(_, n)| n.clone()).collect();
        let mut wants: Vec<Want> = data
            .into_iter()
            .map(|(refs, _)| Want {
                refs,
                kind: kind.clone(),
                secondary: false,
                color: None,
                lab: None,
                old: None,
            })
            .collect();
        let (legend, axes) = shaped(
            &mut wants,
            &names,
            &a.series,
            a.data_labels.as_ref(),
            a.legend.as_deref(),
            a.axes.as_ref(),
        )?;
        let default = (wants.len() > 1 || kind == "pie").then_some("r");
        Ok(Expect {
            title: a
                .title
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(String::from),
            series: wants,
            legend: Some(legend.unwrap_or(default)),
            axes,
            kind: None,
            title_only: false,
            regrouped: true,
            data: true,
        })
    }

    /// 新文件里的这张图（`xml` 是原文，查前缀）和预期、改之前的（新建的没有）比。
    pub(super) fn check(&self, got: &Full<'_>, xml: &str, old: Option<&Full<'_>>) -> Result<()> {
        if title_of(got.chart) != self.title {
            return fail();
        }
        // 图上别的地方（底色、字体、`c:chart` 外面的）没动。
        if let Some(o) = old {
            let rest = |root: &N, skip: &[&str]| -> Vec<String> {
                root.kids
                    .iter()
                    .filter(|k| !skip.contains(&k.tag.as_str()))
                    .map(flat)
                    .collect()
            };
            if rest(o.root, &["chart"]) != rest(got.root, &["chart"]) {
                return fail();
            }
            let mut skip = vec!["title", "autoTitleDeleted"];
            if !self.title_only {
                skip.extend(["plotArea", "legend"]);
            }
            if rest(o.chart, &skip) != rest(got.chart, &skip) {
                return fail();
            }
            if self.title_only {
                return Ok(());
            }
            self.rest_of_plot(got, o)?;
        }
        if got.series.len() != self.series.len() {
            return fail();
        }
        for (k, w) in self.series.iter().enumerate() {
            let s = got.series[k].n;
            let kind = got.kind_of(k);
            if refs_of(s) != w.refs || kind != w.kind || got.secondary_of(k) != w.secondary {
                return fail();
            }
            match &w.color {
                Some(hex) if !color_ok(s, kind, hex) => return fail(),
                _ => {}
            }
            match &w.lab {
                Some(l) if lab_got(s).as_ref() != Some(l) => return fail(),
                _ => {}
            }
            let Some((o, j)) = old.zip(w.old) else {
                continue;
            };
            let was = o.series[j].n;
            let keep = |t: &str| was.get(t).map(flat) == s.get(t).map(flat);
            if !keep("idx") || !keep("order") {
                return fail();
            }
            if w.color.is_none() && !keep("spPr") {
                return fail();
            }
            if w.lab.is_none() {
                // 没改的数据标签照旧；换了类型时不合新类型的位置可以去掉。
                let strip = |n: Option<&N>| {
                    n.map(|d| {
                        let mut d = d.clone();
                        d.kids.retain(|x| x.tag != "dLblPos");
                        for x in &mut d.kids {
                            x.kids.retain(|y| y.tag != "dLblPos");
                        }
                        flat(&d)
                    })
                };
                if !keep("dLbls") && strip(was.get("dLbls")) != strip(s.get("dLbls")) {
                    return fail();
                }
            }
            let same_place = o.kind_of(j) == kind && o.secondary_of(j) == w.secondary;
            if same_place && !self.data && w.color.is_none() && w.lab.is_none() {
                // 没点名、没挪的系列原样。
                if flat(was) != flat(s) {
                    return fail();
                }
            }
        }
        self.hidden_match(got, old)?;
        self.legend_match(got, old)?;
        self.axes_match(got, old)?;
        sound(got, xml, self.regrouped)
    }

    /// 绘图区里没点名的地方照旧（`0017`「核对补盲点」）：绘图区自己的布局、底色这些（不是绘图元素、不是轴的）
    /// 一直不动；没重排时，每个绘图元素里系列以外的设置（分组、间距、重叠……；改了数据标签的不算 `dLbls`）
    /// 和每根轴除标题、数字格式以外的（刻度、网格线、位置、字体……）也照旧。
    fn rest_of_plot(&self, got: &Full<'_>, old: &Full<'_>) -> Result<()> {
        let others = |f: &Full<'_>| -> Vec<String> {
            f.chart
                .get("plotArea")
                .map(|a| {
                    a.kids
                        .iter()
                        .filter(|k| plot_kind(k).is_none() && !k.tag.ends_with("Ax"))
                        .map(flat)
                        .collect()
                })
                .unwrap_or_default()
        };
        if others(old) != others(got) {
            return fail();
        }
        if self.regrouped {
            return Ok(());
        }
        let labels = self.series.iter().any(|w| w.lab.is_some());
        let settings = |p: &Plot<'_>| -> Vec<String> {
            p.n.kids
                .iter()
                .filter(|k| k.tag != "ser" && !(labels && k.tag == "dLbls"))
                .map(flat)
                .collect()
        };
        if old.plots.len() != got.plots.len()
            || old
                .plots
                .iter()
                .zip(&got.plots)
                .any(|(a, b)| a.kind != b.kind || settings(a) != settings(b))
        {
            return fail();
        }
        let ids = |f: &Full<'_>| f.axes.iter().map(|(i, _)| *i).collect::<Vec<_>>();
        if ids(old) != ids(got) {
            return fail();
        }
        let rest = |a: &N| {
            (
                a.tag.clone(),
                a.attrs.clone(),
                a.kids
                    .iter()
                    .filter(|k| !matches!(k.tag.as_str(), "title" | "numFmt"))
                    .map(flat)
                    .collect::<Vec<_>>(),
            )
        };
        if old
            .axes
            .iter()
            .zip(&got.axes)
            .any(|((_, a), (_, b))| rest(a) != rest(b))
        {
            return fail();
        }
        Ok(())
    }

    /// 隐藏的系列：个数、引用和改之前一样，包的名字照它所在的绘图元素；换了类型的跟着是新类型。
    fn hidden_match(&self, got: &Full<'_>, old: Option<&Full<'_>>) -> Result<()> {
        let mut want: Vec<String> = old
            .map(|o| {
                o.hidden
                    .iter()
                    .map(|h| format!("{:?}", refs_of(h.n)))
                    .collect()
            })
            .unwrap_or_default();
        let mut have: Vec<String> = got
            .hidden
            .iter()
            .map(|h| format!("{:?}", refs_of(h.n)))
            .collect();
        want.sort();
        have.sort();
        if want != have {
            return fail();
        }
        for h in &got.hidden {
            let kind = got.plots[h.plot].kind;
            if h.wrapper != wrapper(kind) || self.kind.as_deref().is_some_and(|k| k != kind) {
                return fail();
            }
        }
        Ok(())
    }

    fn legend_match(&self, got: &Full<'_>, old: Option<&Full<'_>>) -> Result<()> {
        let l = got.chart.get("legend");
        match self.legend {
            Some(None) => {
                if l.is_some() {
                    return fail();
                }
            }
            Some(Some(code)) => {
                let Some(l) = l else { return fail() };
                // 新建的图例照写；改位置的去掉手动拖的位置。
                if val(l.get("legendPos")).unwrap_or("r") != code || l.get("layout").is_some() {
                    return fail();
                }
            }
            None => {
                if let Some(o) = old
                    && o.chart.get("legend").map(flat) != l.map(flat)
                {
                    return fail();
                }
            }
        }
        Ok(())
    }

    fn axes_match(&self, got: &Full<'_>, old: Option<&Full<'_>>) -> Result<()> {
        let (primary, second) = got.pairs();
        let mut asked: Vec<u32> = vec![];
        for (which, title, fmt) in &self.axes {
            let id = match which {
                0 => primary.map(|p| p.0),
                1 => primary.map(|p| p.1),
                _ => second.map(|p| p.1),
            }
            .ok_or(Error::VerifyFailed)?;
            asked.push(id);
            let a = got.axis(id).ok_or(Error::VerifyFailed)?;
            if let Some(t) = title {
                let want = Some(t.clone()).filter(|t| !t.is_empty());
                if title_of(a) != want {
                    return fail();
                }
            }
            if let Some((code, linked)) = fmt {
                let n = a.get("numFmt").ok_or(Error::VerifyFailed)?;
                if n.attr("formatCode") != Some(code.as_str())
                    || matches!(n.attr("sourceLinked"), Some("1" | "true")) != *linked
                {
                    return fail();
                }
            }
        }
        // 没点名的、前后都在的轴：标题、格式照旧。
        if let Some(o) = old {
            for (id, a) in &got.axes {
                if asked.contains(id) {
                    continue;
                }
                if let Some(b) = o.axis(*id)
                    && (title_of(a) != title_of(b)
                        || a.get("numFmt").map(flat) != b.get("numFmt").map(flat))
                {
                    return fail();
                }
            }
        }
        Ok(())
    }
}

/// 隐藏的系列包在哪个元素里。
fn wrapper(kind: &str) -> &'static str {
    match kind {
        "column" | "bar" => "filteredBarSeries",
        "line" => "filteredLineSeries",
        "area" => "filteredAreaSeries",
        "scatter" => "filteredScatterSeries",
        "pie" => "filteredPieSeries",
        _ => "?",
    }
}

/// 绘图元素的先后：面积 → 柱或条 → 折线（别的在后面）。
fn rank(kind: &str) -> u8 {
    match kind {
        "area" => 0,
        "column" | "bar" => 1,
        "line" => 2,
        _ => 3,
    }
}

/// Excel 会修复的写法都没有（只查改过的、新建的图）：
/// - 每个绘图元素的两个轴号都在绘图区里，那两根轴互相 `crossAx`；最多两组坐标轴；没人用的轴没有。
/// - 次坐标轴那组：数值轴 `crosses="max"`，分类轴 `delete="1"`。
/// - 同一组坐标轴里条形不和别的混着。
/// - 数据标签的位置合乎所在绘图元素的类型（面积图不写位置；堆积的柱、条没有 `outEnd`）。
/// - 系列的 `idx` 整张图（含隐藏的）不重复；散点图的系列写 `xVal`（数）、`yVal`，别的不写。
/// - `regrouped` 时绘图元素照 面积 → 柱 → 折线、先主后次排。
/// - 元素、属性用到的前缀都声明了。
pub(super) fn sound(got: &Full<'_>, xml: &str, regrouped: bool) -> Result<()> {
    let mut pairs: Vec<(u32, u32)> = vec![];
    for p in &got.plots {
        let Some((a, b)) = p.ax else {
            if p.kind != "pie" && p.kind != "other" {
                return fail();
            }
            continue;
        };
        let cross = |x: u32| got.axis(x).and_then(|n| num(n.get("crossAx")));
        if cross(a) != Some(b) || cross(b) != Some(a) {
            return fail();
        }
        if !pairs.contains(&(a, b)) {
            pairs.push((a, b));
        }
    }
    if pairs.len() > 2 {
        return fail();
    }
    if pairs.is_empty() != got.axes.is_empty() && got.plots.iter().all(|p| p.kind != "other") {
        return fail();
    }
    for (id, _) in &got.axes {
        if !pairs.iter().any(|(a, b)| a == id || b == id) {
            return fail();
        }
    }
    if let [_, (cat, val_id)] = pairs.as_slice() {
        let v = got.axis(*val_id).ok_or(Error::VerifyFailed)?;
        let c = got.axis(*cat).ok_or(Error::VerifyFailed)?;
        if val(v.get("crosses")) != Some("max")
            || !matches!(val(c.get("delete")), Some("1" | "true"))
        {
            return fail();
        }
    }
    for pair in &pairs {
        let kinds: Vec<&str> = got
            .plots
            .iter()
            .filter(|p| p.ax == Some(*pair))
            .map(|p| p.kind)
            .collect();
        if kinds.contains(&"bar") && kinds.iter().any(|k| *k != "bar") {
            return fail();
        }
    }
    let mut idx: HashSet<u32> = HashSet::new();
    for (i, p) in got.plots.iter().enumerate() {
        let list = allowed(p.kind, p.stacked);
        let checks_pos = p.kind != "other";
        let mut poses = vec![];
        if let Some(d) = p.n.get("dLbls") {
            d.every("dLblPos", &mut poses);
        }
        let sers: Vec<&N> = got
            .series
            .iter()
            .filter(|s| s.plot == i)
            .map(|s| s.n)
            .chain(got.hidden.iter().filter(|h| h.plot == i).map(|h| h.n))
            .collect();
        for s in &sers {
            if let Some(d) = s.get("dLbls") {
                d.every("dLblPos", &mut poses);
            }
            if let Some(n) = num(s.get("idx"))
                && !idx.insert(n)
            {
                return fail();
            }
            let scatter_data = s.get("xVal").is_some() || s.get("yVal").is_some();
            let cat_data = s.get("cat").is_some() || s.get("val").is_some();
            match p.kind {
                "scatter" => {
                    if cat_data || s.at(&["xVal", "strRef"]).is_some() {
                        return fail();
                    }
                }
                "other" => {}
                _ => {
                    if scatter_data {
                        return fail();
                    }
                }
            }
        }
        if checks_pos
            && poses
                .iter()
                .any(|x| !val(Some(x)).is_some_and(|v| list.contains(&v)))
        {
            return fail();
        }
    }
    if regrouped {
        let keys: Vec<(bool, u8)> = got
            .plots
            .iter()
            .map(|p| (p.secondary, rank(p.kind)))
            .collect();
        if keys.windows(2).any(|w| w[0] > w[1]) {
            return fail();
        }
    }
    if !prefixes_declared(xml) {
        return fail();
    }
    Ok(())
}

/// 元素名和属性名用到的前缀都在它自己或外面声明过。
pub(super) fn prefixes_declared(xml: &str) -> bool {
    let mut r = quick_xml::Reader::from_str(xml);
    let mut stack: Vec<Vec<String>> = vec![];
    loop {
        let (e, empty) = match r.read_event() {
            Ok(Event::Start(e)) => (e.into_owned(), false),
            Ok(Event::Empty(e)) => (e.into_owned(), true),
            Ok(Event::End(_)) => {
                stack.pop();
                continue;
            }
            Ok(Event::Eof) => return true,
            Err(_) => return false,
            _ => continue,
        };
        let mut mine = vec![];
        let mut used = vec![];
        let name: String = AsRef::<str>::as_ref(&e.name()).to_string();
        if let Some((p, _)) = name.split_once(':') {
            used.push(p.to_string());
        }
        for a in e.attributes().flatten() {
            let k: String = AsRef::<str>::as_ref(&a.key).to_string();
            if let Some(p) = k.strip_prefix("xmlns:") {
                mine.push(p.to_string());
            } else if let Some((p, _)) = k.split_once(':')
                && p != "xmlns"
                && p != "xml"
            {
                used.push(p.to_string());
            }
        }
        let known = |p: &str| mine.iter().any(|m| m == p) || stack.iter().flatten().any(|m| m == p);
        if used.iter().any(|p| !known(p)) {
            return false;
        }
        if !empty {
            stack.push(mine);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undeclared_prefixes_are_caught() {
        assert!(prefixes_declared(
            "<c:a xmlns:c=\"u\"><c:b><x:c xmlns:x=\"v\" x:k=\"1\"/></c:b></c:a>"
        ));
        assert!(!prefixes_declared("<c:a xmlns:c=\"u\"><c15:ser/></c:a>"));
        assert!(!prefixes_declared(
            "<c:a xmlns:c=\"u\"><c:b r:id=\"1\"/></c:a>"
        ));
    }

    #[test]
    fn label_positions_follow_the_kind() {
        assert!(allowed("column", true).iter().all(|p| *p != "outEnd"));
        assert!(allowed("area", false).is_empty());
        assert_eq!(code("above"), Some("t"));
    }
}
