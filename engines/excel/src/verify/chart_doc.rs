//! 图表核对的细处（`charts` 用）：自己读一张图的绘图元素、坐标轴组、每个系列的类型、颜色、数据标签、隐藏的系列、
//! 图例和轴标题；照请求自己排出预期（系列的类型和主次、数据标签、颜色写在哪、图例、轴）去比；再查 Excel 会修复的
//! 写法（轴号成对、次坐标轴、条形不混、数据标签的位置、系列编号、散点的 x、前缀都声明了）。规则见
//! `docs/decisions.md`「图表」；不调用 `chart` 模块的函数，位置表、分组的规矩在这里另写一份。
use super::charts::{N, Refs, canon};
use super::fail;
use crate::chart::{AddChart, EditChart, EditMode, Labels, SeriesSet};
use crate::error::{Error, Result};
use quick_xml::events::Event;
use std::collections::{HashMap, HashSet};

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

/// 读旧文件的轴号，两种 32 位整数写法认成同一根轴。
fn axis_num(n: Option<&N>) -> Option<u32> {
    let v = val(n)?.trim();
    v.parse()
        .ok()
        .or_else(|| v.parse::<i32>().ok().map(|i| i as u32))
}

fn axis_ids(plot: &N) -> Vec<u32> {
    plot.kids
        .iter()
        .filter(|n| n.tag == "axId")
        .filter_map(|n| axis_num(Some(n)))
        .collect()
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
pub(super) fn cached_name(s: &N) -> String {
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
    /// 在次轴上。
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
    if root.tag != "chartSpace" {
        return fail();
    }
    let chart = root.get("chart").ok_or(Error::VerifyFailed)?;
    let area = chart.get("plotArea").ok_or(Error::VerifyFailed)?;
    let mut plots: Vec<Plot<'_>> = vec![];
    for p in &area.kids {
        let Some(kind) = plot_kind(p) else { continue };
        let ids = axis_ids(p);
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
    let axes: Vec<_> = area
        .kids
        .iter()
        .filter(|a| a.tag.ends_with("Ax"))
        .filter_map(|a| Some((axis_num(a.get("axId"))?, a)))
        .collect();
    for plot in &mut plots {
        if let Some((a, b)) = plot.ax {
            let x = axes.iter().find(|(id, _)| *id == a).map(|(_, n)| *n);
            let y = axes.iter().find(|(id, _)| *id == b).map(|(_, n)| *n);
            if let (Some(x), Some(y)) = (x, y)
                && x.tag == "valAx"
                && (matches!(y.tag.as_str(), "catAx" | "dateAx")
                    || (plot.kind == "scatter"
                        && matches!(val(x.get("axPos")), Some("l" | "r"))
                        && matches!(val(y.get("axPos")), Some("b" | "t"))))
            {
                plot.ax = Some((b, a));
            }
        }
    }
    let primary = plots.iter().filter_map(|p| p.ax).min_by_key(|(a, b)| {
        let mut score = (0, 0, 0, usize::MAX);
        for (i, (id, axis)) in axes.iter().enumerate() {
            if id == a || id == b {
                score.0 += usize::from(val(axis.get("crosses")) == Some("max"));
                score.1 += usize::from(matches!(val(axis.get("axPos")), Some("t" | "r")));
                score.2 += usize::from(on(axis, "delete"));
                score.3 = score.3.min(i);
            }
        }
        score
    });
    for p in &mut plots {
        p.secondary = p.ax.is_some() && p.ax != primary;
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
                for s in w
                    .kids
                    .iter()
                    .filter(|k| matches!(k.tag.as_str(), "filteredSer" | "ser"))
                {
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
        let first = self
            .plots
            .iter()
            .filter(|p| !p.secondary)
            .find_map(|p| p.ax);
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
    let fill = n?.get("solidFill")?;
    if let Some(rgb) = fill.get("srgbClr") {
        return Some(rgb.attr("val")?.to_ascii_uppercase());
    }
    Some(fill.get("schemeClr")?.attr("val")?.to_string())
}

/// 系列的颜色写对了地方：柱、条、面积是填充；折线是线（有标记的标记也是）；散点是标记（线不是 `noFill` 的线也是）。
fn color_ok(s: &N, kind: &str, hex: &str) -> bool {
    if hex.is_empty() {
        let clear = |n: Option<&N>| {
            n.is_none_or(|n| {
                !n.kids.iter().any(|k| {
                    matches!(
                        k.tag.as_str(),
                        "solidFill" | "gradFill" | "blipFill" | "pattFill" | "grpFill"
                    )
                })
            })
        };
        let sp = s.get("spPr");
        return if matches!(kind, "line" | "scatter") {
            let marker = s.at(&["marker", "spPr"]);
            clear(sp.and_then(|s| s.get("ln")))
                && clear(marker)
                && clear(marker.and_then(|m| m.get("ln")))
        } else {
            clear(sp)
        };
    }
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

/// 用绘图类型实际显示的纯色核对迁移（RGB 或主题色及深浅）。
pub(super) fn series_paint(s: &N, kind: &str) -> Option<String> {
    let fill = match kind {
        "line" => s.at(&["spPr", "ln", "solidFill"]),
        _ => s.at(&["spPr", "solidFill"]),
    }?;
    Some(flat(fill))
}

/// 换成折线的新标记必须明确关闭；原折线、散点没有要求换色时，标记整个沿用。
pub(super) fn markers_match(was: &N, from: &str, got: &N, to: &str, recolored: bool) -> bool {
    if to == "line" && matches!(from, "column" | "bar" | "area" | "pie") {
        let markers: Vec<_> = got.kids.iter().filter(|n| n.tag == "marker").collect();
        return matches!(markers.as_slice(), [m] if m.kids.len() == 1 && val(m.get("symbol")) == Some("none"));
    }
    if from == to && matches!(from, "line" | "scatter") && !recolored {
        let markers = |n: &N| {
            n.kids
                .iter()
                .filter(|n| n.tag == "marker")
                .map(flat)
                .collect::<Vec<_>>()
        };
        return markers(was) == markers(got);
    }
    true
}

/// 换图型前后的颜色、单点设置。饼图逐块用主题色，离开饼图时不把逐块颜色带进普通系列。
fn converted_colors(was: &N, from: &str, got: &N, to: &str, explicit: bool) -> bool {
    let filled = |k: &str| matches!(k, "column" | "bar" | "area");
    let points = |s: &N| {
        s.kids
            .iter()
            .filter(|p| p.tag == "dPt")
            .map(flat)
            .collect::<Vec<_>>()
    };
    if to == "pie" {
        let count = num(got
            .at(&["val", "numRef", "numCache", "ptCount"])
            .or_else(|| got.at(&["val", "numLit", "ptCount"])))
        .unwrap_or(0)
        .min(32_000);
        let slices: Vec<_> = got.kids.iter().filter(|p| p.tag == "dPt").collect();
        return got.get("spPr").is_none()
            && slices.len() == count as usize
            && slices.iter().enumerate().all(|(i, p)| {
                let shade = [
                    (None, None),
                    (Some(60_000), None),
                    (Some(80_000), Some(20_000)),
                    (Some(80_000), None),
                    (Some(60_000), Some(40_000)),
                    (Some(50_000), None),
                    (Some(70_000), Some(30_000)),
                    (Some(70_000), None),
                    (Some(50_000), Some(50_000)),
                ][i / 6 % 9];
                num(p.get("idx")) == Some(i as u32)
                    && p.at(&["spPr", "solidFill", "schemeClr"]).is_some_and(|c| {
                        c.attr("val") == Some(format!("accent{}", i % 6 + 1).as_str())
                            && (num(c.get("lumMod")), num(c.get("lumOff"))) == shade
                    })
            });
    }
    let point_ok = if filled(from) && filled(to) {
        points(was) == points(got)
    } else {
        points(got).is_empty()
    };
    let color_ok = explicit
        || if (from == "line") != (to == "line") {
            series_paint(was, from) == series_paint(got, to)
        } else {
            was.get("spPr").map(flat) == got.get("spPr").map(flat)
        };
    point_ok && color_ok
}

fn on(n: &N, tag: &str) -> bool {
    n.get(tag)
        .is_some_and(|k| !matches!(k.attr("val"), Some("0" | "false")))
}

/// 标签搬家后的预期：逐点和系列的显示内容都保留，饼图百分比和引导线例外。
fn retained_labels(was: Option<&N>, got: Option<&N>, from_pie: bool) -> bool {
    let strip = |n: Option<&N>, old: bool| {
        n.map(|d| {
            let mut d = d.clone();
            fn strip_one(n: &mut N, from_pie: bool, old: bool) {
                n.kids.retain(|k| k.tag != "dLblPos");
                if from_pie && old && !on(n, "delete") {
                    n.kids
                        .retain(|k| !matches!(k.tag.as_str(), "showLeaderLines" | "leaderLines"));
                    if on(n, "showPercent") {
                        let value = on(n, "showVal");
                        let other = on(n, "showCatName") || on(n, "showSerName");
                        n.kids.retain(|k| k.tag != "showPercent");
                        n.kids.push(N {
                            tag: "showPercent".into(),
                            attrs: vec![("val".into(), "0".into())],
                            ..N::default()
                        });
                        if !value {
                            n.kids.retain(|k| k.tag != "numFmt");
                            n.kids.push(N {
                                tag: "numFmt".into(),
                                attrs: vec![
                                    ("formatCode".into(), "General".into()),
                                    ("sourceLinked".into(), "1".into()),
                                ],
                                ..N::default()
                            });
                            if !other {
                                n.kids.retain(|k| k.tag != "showVal");
                                n.kids.push(N {
                                    tag: "showVal".into(),
                                    attrs: vec![("val".into(), "1".into())],
                                    ..N::default()
                                });
                            }
                        }
                    }
                }
                for child in n.kids.iter_mut().filter(|k| k.tag == "dLbl") {
                    strip_one(child, from_pie, old);
                }
                if from_pie {
                    n.kids.sort_by(|a, b| a.tag.cmp(&b.tag));
                }
            }
            strip_one(&mut d, from_pie, old);
            flat(&d)
        })
    };
    strip(was, true) == strip(got, false)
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
    named: bool,
    pub(super) replaced: bool,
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
            w.color = Some(match c {
                "text1" => "tx1".into(),
                "text2" => "tx2".into(),
                "bg1" | "bg2" | "accent1" | "accent2" | "accent3" | "accent4" | "accent5"
                | "accent6" => c.into(),
                _ => c.strip_prefix('#').unwrap_or(c).to_ascii_uppercase(),
            });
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

/// 原位整换当成照同样的参数新建。
pub(super) fn as_add(e: &EditChart) -> Result<AddChart> {
    Ok(AddChart {
        sheet: e.sheet.clone(),
        kind: e.kind.clone().ok_or(Error::VerifyFailed)?,
        data: e.data.clone().ok_or(Error::VerifyFailed)?,
        series_in: e.series_in.clone(),
        title: e.title.clone(),
        at: None,
        size: None,
        series: e.series.clone(),
        legend: e.legend.clone(),
        axes: e.axes.clone(),
        data_labels: e.data_labels.clone(),
        subtotals: None,
        binning: None,
    })
}

impl Expect {
    /// 改一张图：`old` 是改之前的；`data` 给了是新数据的 (引用, 名字)。
    pub(super) fn edit(
        old: &Full<'_>,
        e: &EditChart,
        data: Option<Vec<(Refs, String)>>,
        mode: EditMode,
    ) -> Result<Expect> {
        if mode == EditMode::Replace {
            let fresh = as_add(e)?;
            let mut expect = Self::add(&fresh, data.ok_or(Error::VerifyFailed)?)?;
            expect.replaced = true;
            return Ok(expect);
        }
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
        let named = mode == EditMode::Name && fresh;
        let mut old_slots: Vec<Option<usize>> = (0..count)
            .map(|k| (k < old.series.len()).then_some(k))
            .collect();
        if named {
            let mut before = HashMap::<String, Vec<usize>>::new();
            let mut after = HashMap::<String, Vec<usize>>::new();
            for (i, s) in old.series.iter().enumerate() {
                before
                    .entry(cached_name(s.n).trim().to_lowercase())
                    .or_default()
                    .push(i);
            }
            for (i, name) in names.iter().enumerate() {
                after.entry(name.trim().to_lowercase()).or_default().push(i);
            }
            old_slots.fill(None);
            for (name, slots) in after {
                if let Some(source) = before.get(&name).filter(|s| s.len() == slots.len()) {
                    for (to, from) in slots.into_iter().zip(source) {
                        old_slots[to] = Some(*from);
                    }
                }
            }
            let gone = (0..old.series.len())
                .filter(|i| !old_slots.contains(&Some(*i)))
                .collect::<Vec<_>>();
            let added = old_slots
                .iter()
                .enumerate()
                .filter_map(|(i, s)| s.is_none().then_some(i))
                .collect::<Vec<_>>();
            if let ([a], [b]) = (gone.as_slice(), added.as_slice()) {
                old_slots[*b] = Some(*a);
            }
        }
        let mut wants: Vec<Want> = (0..count)
            .map(|k| {
                let slot = old_slots[k];
                let mut w = Want {
                    refs: match &data {
                        Some(d) => d[k].0.clone(),
                        None => refs_of(old.series[k].n),
                    },
                    kind: slot.map_or(main, |i| old.kind_of(i)).to_string(),
                    secondary: slot.is_some_and(|i| old.secondary_of(i)),
                    color: None,
                    lab: None,
                    old: slot,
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
            named,
            replaced: false,
        })
    }

    pub(super) fn replaced(mut self) -> Expect {
        self.replaced = true;
        self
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
            named: false,
            replaced: false,
        })
    }

    /// 轴号改名按绘图元素和轴在元素里的位置对上。重排时按主次两组对应。
    /// 只允许旧的超范围编号换名，旧的正常编号仍占着原号。
    pub(super) fn align_old_axes(&self, old: &mut N, new: &N) -> Result<()> {
        let before = full(old)?;
        let after = full(new)?;
        let mut all = vec![];
        if let Some(area) = old.at(&["chart", "plotArea"]) {
            for plot in area
                .kids
                .iter()
                .filter(|p| plot_kind(p).is_some() || p.tag.ends_with("Ax"))
            {
                all.extend(
                    plot.kids
                        .iter()
                        .filter(|k| matches!(k.tag.as_str(), "axId" | "crossAx")),
                );
            }
        }
        let used: HashSet<_> = all
            .iter()
            .filter_map(|n| axis_num(Some(n)))
            .filter(|id| *id <= i32::MAX as u32)
            .collect();
        let mut mapping = HashMap::new();
        let mut mapped = HashSet::new();
        let pairs: Vec<(u32, u32)> = if self.regrouped {
            let (a, b) = before.pairs();
            let (c, d) = after.pairs();
            [(a, c), (b, d)]
                .into_iter()
                .filter_map(|(x, y)| x.zip(y))
                .flat_map(|((x, y), (a, b))| [(x, a), (y, b)])
                .collect()
        } else {
            if before.plots.len() != after.plots.len() {
                return fail();
            }
            let mut pairs = vec![];
            for (a, b) in before.plots.iter().zip(&after.plots) {
                let a = axis_ids(a.n);
                let b = axis_ids(b.n);
                if a.len() != b.len() {
                    return fail();
                }
                pairs.extend(a.into_iter().zip(b));
            }
            pairs
        };
        for (a, b) in pairs {
            if a <= i32::MAX as u32 {
                if a != b {
                    return fail();
                }
            } else if let Some(&id) = mapping.get(&a) {
                if id != b {
                    return fail();
                }
            } else {
                if used.contains(&b) || !mapped.insert(b) {
                    return fail();
                }
                mapping.insert(a, b);
            }
        }
        let area = old
            .kids
            .iter_mut()
            .find(|n| n.tag == "chart")
            .and_then(|n| n.kids.iter_mut().find(|n| n.tag == "plotArea"))
            .ok_or(Error::VerifyFailed)?;
        for plot in area
            .kids
            .iter_mut()
            .filter(|p| plot_kind(p).is_some() || p.tag.ends_with("Ax"))
        {
            for n in plot
                .kids
                .iter_mut()
                .filter(|k| matches!(k.tag.as_str(), "axId" | "crossAx"))
            {
                if let Some(id) = axis_num(Some(n)).and_then(|id| mapping.get(&id))
                    && let Some((_, v)) = n.attrs.iter_mut().find(|(k, _)| k == "val")
                {
                    *v = id.to_string();
                }
            }
        }
        Ok(())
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
                return axis_sound(got);
            }
            self.rest_of_plot(got, o)?;
        }
        if got.series.len() != self.series.len() {
            return fail();
        }
        if self.named {
            let reserved: HashSet<u32> = old
                .into_iter()
                .flat_map(|o| o.hidden.iter())
                .filter_map(|s| num(s.n.get("order")))
                .collect();
            let expected = (0u32..).filter(|n| !reserved.contains(n));
            if got
                .series
                .iter()
                .zip(expected)
                .any(|(s, order)| num(s.n.get("order")) != Some(order))
            {
                return fail();
            }
        }
        let retyped = old.is_some_and(|o| {
            self.series
                .iter()
                .any(|w| w.old.is_some_and(|j| o.kind_of(j) != w.kind))
        });
        for (k, w) in self.series.iter().enumerate() {
            let s = got.series[k].n;
            let kind = got.kind_of(k);
            if kind == "pie"
                && old.is_some_and(|o| w.old.is_some_and(|j| o.kind_of(j) != "pie"))
                && !on(got.plots[got.series[k].plot].n, "varyColors")
            {
                return fail();
            }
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
                if self.named
                    && (w.color.is_none() && !color_ok(s, kind, "")
                        || w.lab.is_none() && s.get("dLbls").is_some())
                {
                    return fail();
                }
                continue;
            };
            let was = o.series[j].n;
            let keep = |t: &str| was.get(t).map(flat) == s.get(t).map(flat);
            if !keep("idx") || (!self.named && !keep("order")) {
                return fail();
            }
            let old_kind = o.kind_of(j);
            if !markers_match(was, old_kind, s, kind, w.color.is_some()) {
                return fail();
            }
            if old_kind != kind {
                if !converted_colors(was, old_kind, s, kind, w.color.is_some()) {
                    return fail();
                }
            } else if w.color.is_none() && !keep("spPr") {
                return fail();
            }
            let inherited = retyped
                .then(|| o.plots[o.series[j].plot].n.get("dLbls"))
                .flatten();
            if w.lab.is_none()
                && !retained_labels(
                    was.get("dLbls").or(inherited),
                    s.get("dLbls"),
                    old_kind == "pie" && kind != "pie",
                )
            {
                return fail();
            }
            let same_place = old_kind == kind && o.secondary_of(j) == w.secondary;
            if same_place && !self.data && w.color.is_none() && w.lab.is_none() {
                // 没点名、没挪的系列原样（换图型时继承绘图元素上的标签）。
                let mut before = was.clone();
                let mut after = s.clone();
                if retyped && inherited.is_some() && was.get("dLbls").is_none() {
                    before.kids.retain(|n| n.tag != "dLbls");
                    after.kids.retain(|n| n.tag != "dLbls");
                }
                if flat(&before) != flat(&after) {
                    return fail();
                }
            }
        }
        self.hidden_match(got, old, retyped)?;
        self.legend_match(got, old)?;
        self.axes_match(got, old)?;
        sound(got, xml, self.regrouped)
    }

    /// 绘图区里没点名的地方照旧（`docs/design.md` §9）：绘图区自己的布局、底色这些（不是绘图元素、不是轴的）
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
    fn hidden_match(&self, got: &Full<'_>, old: Option<&Full<'_>>, retyped: bool) -> Result<()> {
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
            if let Some(o) = old {
                let was = o
                    .hidden
                    .iter()
                    .find(|s| {
                        num(s.n.get("idx")) == num(h.n.get("idx")) && refs_of(s.n) == refs_of(h.n)
                    })
                    .ok_or(Error::VerifyFailed)?;
                let from = o.plots[was.plot].kind;
                if !markers_match(was.n, from, h.n, kind, false) {
                    return fail();
                }
                if retyped
                    && ((from != kind && !converted_colors(was.n, from, h.n, kind, false))
                        || !retained_labels(
                            was.n
                                .get("dLbls")
                                .or_else(|| o.plots[was.plot].n.get("dLbls")),
                            h.n.get("dLbls"),
                            from == "pie" && kind != "pie",
                        ))
                {
                    return fail();
                }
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
        // 没点名的、前后都在的轴：按主次组里的第几根对应，标题、格式照旧。
        if let Some(o) = old {
            let (a, b) = o.pairs();
            for (before, after) in [(a, primary), (b, second)] {
                let Some(((x, y), (u, v))) = before.zip(after) else {
                    continue;
                };
                for (was, id) in [(x, u), (y, v)] {
                    if asked.contains(&id) {
                        continue;
                    }
                    let b = o.axis(was).ok_or(Error::VerifyFailed)?;
                    let a = got.axis(id).ok_or(Error::VerifyFailed)?;
                    if title_of(a) != title_of(b)
                        || a.get("numFmt").map(flat) != b.get("numFmt").map(flat)
                    {
                        return fail();
                    }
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

/// 写出的轴号都在 Office 能识别的范围内，每根轴只定义一次，引用成对且都存在。
/// 三维图等非二维图只改标题，其中第三根系列轴不属于二维轴对。
pub(super) fn axis_sound(got: &Full<'_>) -> Result<()> {
    let valid = |n: &N| num(Some(n)).is_some_and(|id| (1..=i32::MAX as u32).contains(&id));
    let mut all = vec![];
    got.root.every("axId", &mut all);
    got.root.every("crossAx", &mut all);
    if !all.into_iter().all(valid) {
        return fail();
    }
    let mut defined = HashSet::new();
    for (id, a) in &got.axes {
        if !defined.insert(*id)
            || a.kids.iter().filter(|n| n.tag == "axId").count() != 1
            || a.kids.iter().filter(|n| n.tag == "crossAx").count() != 1
        {
            return fail();
        }
    }
    let area = got.chart.get("plotArea").ok_or(Error::VerifyFailed)?;
    if area.kids.iter().filter(|n| n.tag.ends_with("Ax")).count() != defined.len() {
        return fail();
    }
    for (id, a) in &got.axes {
        let cross = num(a.get("crossAx")).ok_or(Error::VerifyFailed)?;
        if cross == *id || !defined.contains(&cross) {
            return fail();
        }
    }
    let mut used = HashSet::new();
    for p in &got.plots {
        let ids = axis_ids(p.n);
        let unique: HashSet<_> = ids.iter().copied().collect();
        if ids.len() != unique.len() || !unique.is_subset(&defined) {
            return fail();
        }
        match (p.kind, ids.as_slice()) {
            ("pie", []) => {}
            ("pie", _) => return fail(),
            (_, [a, b]) => {
                let cross = |id| got.axis(id).and_then(|n| num(n.get("crossAx")));
                if cross(*a) != Some(*b) || cross(*b) != Some(*a) {
                    return fail();
                }
            }
            ("other", _) => {}
            _ => return fail(),
        }
        used.extend(unique);
    }
    if got.plots.iter().all(|p| p.kind != "other") && used != defined {
        return fail();
    }
    Ok(())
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
    axis_sound(got)?;
    let mut pairs: Vec<(u32, u32)> = vec![];
    for p in &got.plots {
        let Some((a, b)) = p.ax else {
            if p.kind != "pie" && p.kind != "other" {
                return fail();
            }
            continue;
        };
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
    if let (_, Some((cat, val_id))) = got.pairs() {
        let v = got.axis(val_id).ok_or(Error::VerifyFailed)?;
        let c = got.axis(cat).ok_or(Error::VerifyFailed)?;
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
