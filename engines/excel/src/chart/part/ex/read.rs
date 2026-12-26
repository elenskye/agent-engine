//! 读一份 ChartEx：图型、系列、维度、标题、图例、坐标轴、分箱、小计、箱线图的画法。
//! Excel 写的 `cx:f` 是隐藏名称（`_xlchart.v1.0`）、没有缓存，由调用方给 `resolve` 换成真的引用；原写法不动。
use super::super::{Binning, Bound, BoxLook};
use crate::chart::rework::{LABEL, Plain, bad};
use crate::chart::style::{self, Paint};
use crate::xml::patch::{El, parse};

pub(crate) const CX: &str = "http://schemas.microsoft.com/office/drawing/2014/chartex";

/// 把 `cx:f` 里的写法换成普通引用；认不出交 `None`。
pub(crate) type Resolve<'a> = &'a dyn Fn(&str) -> Option<String>;

#[derive(Debug, Clone, Default)]
pub(crate) struct Doc {
    /// [`super::EX_KINDS`] 之一，或 `other`。
    pub kind: String,
    /// 不能改的原因。
    pub why: Option<String>,
    pub title: Option<String>,
    /// 有标题但没写字：Office 自己编一个。
    pub auto_title: bool,
    pub title_ref: Option<String>,
    /// 图例的位置（`r`、`l`、`t`、`b`、`tr`）。
    pub legend: Option<String>,
    pub axes: Vec<Axis>,
    /// 看得见的系列；排列图的累计线不算。
    pub series: Vec<Series>,
    pub hidden: usize,
    /// 小计是第几个点，从 0 数。
    pub subtotals: Vec<u32>,
    pub binning: Option<Binning>,
    /// 按类别汇总的排列图。
    pub grouped: bool,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Axis {
    /// `category`、`value`、`secondary`。
    pub axis: &'static str,
    pub title: Option<String>,
    pub format: Option<String>,
    pub shown: bool,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Series {
    /// 是 `plotAreaRegion` 里第几个系列。
    pub at: usize,
    pub name: String,
    pub name_ref: Option<String>,
    pub cats_ref: Option<String>,
    pub vals_ref: Option<String>,
    /// 引用横着数（`dir="row"`）。
    pub by_rows: bool,
    /// 几级分类，上级在前。
    pub levels: Vec<Vec<Option<String>>>,
    pub values: Vec<Option<f64>>,
    /// 值有缓存；Excel 自己写的没有。
    pub cached: bool,
    pub format: Option<String>,
    pub color: Option<Paint>,
    pub labels: Option<Labels>,
    pub boxes: Option<BoxLook>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Labels {
    pub show: Vec<String>,
    pub pos: Option<String>,
    pub format: Option<String>,
    /// 另设了标签的点。
    pub points: usize,
}

fn yes(e: &El, key: &str) -> bool {
    matches!(e.attr(key), Some("1" | "true"))
}

fn number(e: &El, key: &str) -> Option<f64> {
    e.attr(key)?.trim().parse().ok()
}

/// 根元素属于哪个命名空间。
pub(crate) fn root_ns(root: &El) -> &str {
    root.attrs
        .iter()
        .find(|(k, _)| match root.prefix().strip_suffix(':') {
            Some(p) => k.strip_prefix("xmlns:") == Some(p),
            None => k == "xmlns",
        })
        .map_or("", |(_, v)| v.as_str())
}

/// 这份 XML 是不是新式图表。
pub(crate) fn is_ex(xml: &str) -> bool {
    crate::xml::patch::shallow(xml).is_some_and(|r| r.local() == "chartSpace" && root_ns(&r) == CX)
}

/// `plotAreaRegion` 里的系列。
pub(crate) fn sers(root: &El) -> Vec<&El> {
    root.path(&["chart", "plotArea", "plotAreaRegion"])
        .map_or(vec![], |r| r.kids("series").collect())
}

/// `plotArea` 里的轴。
pub(crate) fn axes(root: &El) -> Vec<&El> {
    root.path(&["chart", "plotArea"])
        .map_or(vec![], |r| r.kids("axis").collect())
}

/// 系列用的那份数据。
pub(crate) fn data_of<'a>(root: &'a El, ser: &El) -> Option<&'a El> {
    let id = ser.child("dataId")?.attr("val")?.trim();
    root.child("chartData")?
        .kids("data")
        .find(|d| d.attr("id").map(str::trim) == Some(id))
}

/// 一份数据里的分类维度、数值维度。
pub(crate) fn dims(data: &El) -> (Option<&El>, Option<&El>) {
    (
        data.kids("strDim").find(|d| d.attr("type") == Some("cat")),
        data.kids("numDim")
            .find(|d| matches!(d.attr("type"), Some("val" | "size"))),
    )
}

/// 图型；认不出的交 `None`。
fn kind_of(sers: &[&El]) -> Option<&'static str> {
    let ids: Vec<&str> = sers
        .iter()
        .map(|s| s.attr("layoutId").unwrap_or(""))
        .collect();
    let all = |id: &str| ids.iter().all(|x| *x == id);
    let first = ids.first()?;
    Some(match *first {
        "waterfall" if all("waterfall") => "waterfall",
        "funnel" if all("funnel") => "funnel",
        "sunburst" if all("sunburst") => "sunburst",
        "treemap" if all("treemap") => "treemap",
        "boxWhisker" if all("boxWhisker") => "box_whisker",
        "clusteredColumn" if all("clusteredColumn") => "histogram",
        _ if ids.contains(&"paretoLine")
            && ids
                .iter()
                .all(|x| matches!(*x, "clusteredColumn" | "paretoLine")) =>
        {
            "pareto"
        }
        _ => return None,
    })
}

/// 按实际展开量扣除整张图的剩余点数。
fn level(lvl: &El, xml: &str, budget: &mut usize) -> Plain<Vec<Option<String>>> {
    let idx = |point: &El| point.attr("idx")?.trim().parse::<usize>().ok();
    let said = lvl
        .attr("ptCount")
        .map(|n| n.trim().parse::<usize>())
        .transpose()
        .map_err(|_| bad(LABEL))?;
    let n = said.unwrap_or_else(|| {
        lvl.kids("pt")
            .filter_map(idx)
            .max()
            .map_or(0, |i| i.saturating_add(1))
    });
    if n > super::super::info::MAX_POINTS as usize || n.max(1) > *budget {
        return Err("图表缓存点数超限".into());
    }
    *budget -= n.max(1);
    let mut out = vec![None; n];
    for p in lvl.kids("pt") {
        let slot = idx(p)
            .and_then(|i| out.get_mut(i))
            .ok_or_else(|| bad(LABEL))?;
        *slot = Some(p.text(xml));
    }
    Ok(out)
}

/// 标题的字：`rich` 的几段连起来，不然是 `txData` 里的。
pub(crate) fn title_text(title: &El, xml: &str) -> Option<String> {
    let tx = title.child("tx")?;
    if let Some(rich) = tx.child("rich") {
        let all: Vec<String> = rich
            .kids("p")
            .map(|p| {
                let mut ts = vec![];
                p.all("t", &mut ts);
                ts.iter().map(|t| t.text(xml)).collect()
            })
            .collect();
        return Some(all.join("\n"));
    }
    Some(tx.path(&["txData", "v"])?.text(xml))
}

/// 写死的数字格式。
fn fixed_format(e: &El) -> Option<String> {
    let n = e.child("numFmt")?;
    (!yes(n, "sourceLinked")).then(|| n.attr("formatCode").map(String::from))?
}

fn binning(b: &El, xml: &str) -> Binning {
    // `binCount`、`binSize` 有的写成 `val` 属性，有的直接写字。
    let get = |l: &str| -> Option<f64> {
        let e = b.child(l)?;
        match e.attr("val") {
            Some(v) => v.trim().parse().ok(),
            None => e.text(xml).trim().parse().ok(),
        }
    };
    let end = |key: &str| -> Option<Bound> {
        let v = b.attr(key)?.trim();
        Some(match v.parse() {
            Ok(x) => Bound::At(x),
            Err(_) => Bound::Word(v.into()),
        })
    };
    let (size, count) = (get("binSize"), get("binCount").map(|n| n as u32));
    Binning {
        auto: (size.is_none() && count.is_none()).then_some(true),
        size,
        count,
        closed: Some(
            if b.attr("intervalClosed") == Some("l") {
                "left"
            } else {
                "right"
            }
            .into(),
        ),
        underflow: end("underflow"),
        overflow: end("overflow"),
    }
}

fn boxes(ser: &El) -> BoxLook {
    let see = ser.path(&["layoutPr", "visibility"]);
    let on = |key: &str| Some(see.is_some_and(|v| yes(v, key)));
    BoxLook {
        mean_line: on("meanLine"),
        mean_marker: on("meanMarker"),
        inner_points: on("nonoutliers"),
        outliers: on("outliers"),
        quartile: ser
            .path(&["layoutPr", "statistics"])
            .and_then(|s| s.attr("quartileMethod"))
            .map(String::from),
    }
}

fn labels(ser: &El) -> Option<Labels> {
    let d = ser.child("dataLabels")?;
    let see = d.child("visibility");
    Some(Labels {
        show: [
            ("value", "value"),
            ("category", "categoryName"),
            ("series_name", "seriesName"),
        ]
        .iter()
        .filter(|(n, key)| see.map_or(*n == "value", |v| yes(v, key)))
        .map(|(n, _)| n.to_string())
        .collect(),
        pos: d.attr("pos").map(String::from),
        format: fixed_format(d),
        points: d.kids("dataLabel").count() + d.kids("dataLabelHidden").count(),
    })
}

/// 每根轴是哪一根。累计线挂着的那根数值轴是次轴。
pub(crate) fn axis_names(root: &El, xml: &str) -> Vec<Option<&'static str>> {
    let line: Option<String> = sers(root)
        .iter()
        .find(|s| s.attr("layoutId") == Some("paretoLine"))
        .and_then(|s| s.child("axisId"))
        .map(|a| a.attr("val").map_or_else(|| a.text(xml), String::from))
        .map(|t| t.trim().to_string());
    let (mut cat, mut val, mut second) = (false, false, false);
    axes(root)
        .iter()
        .map(|a| {
            if a.child("catScaling").is_some() {
                return (!std::mem::replace(&mut cat, true)).then_some("category");
            }
            a.child("valScaling")?;
            let own = line.is_some() && a.attr("id").map(str::trim) == line.as_deref();
            if own || val {
                (!std::mem::replace(&mut second, true)).then_some("secondary")
            } else {
                val = true;
                Some("value")
            }
        })
        .collect()
}

pub(crate) fn doc(xml: &str, resolve: Resolve<'_>) -> Plain<Doc> {
    let root = parse(xml).ok_or_else(|| bad(LABEL))?;
    if root.local() != "chartSpace" || root_ns(&root) != CX {
        return Err(bad(LABEL));
    }
    let chart = root.child("chart").ok_or_else(|| bad(LABEL))?;
    let sers = sers(&root);
    let kind = kind_of(&sers);
    let mut out = Doc {
        kind: kind.unwrap_or("other").into(),
        legend: chart
            .child("legend")
            .map(|l| l.attr("pos").unwrap_or("r").to_string()),
        ..Doc::default()
    };
    if let Some(t) = chart.child("title") {
        out.title = title_text(t, xml);
        out.auto_title = out.title.is_none();
        out.title_ref = t.path(&["tx", "txData", "f"]).map(|f| f.text(xml));
    }
    // `_xlchart` 这类名字换成它指的地方；认不出的照原样给。
    let reference = |e: Option<&El>| {
        e.map(|f| {
            let t = f.text(xml);
            resolve(&t).unwrap_or(t)
        })
    };
    let mut budget = super::super::info::MAX_TOTAL;
    let mut bytes = 32 * 1024 * 1024usize;
    let mut wild = false;
    for (at, s) in sers.iter().enumerate() {
        if s.attr("layoutId") == Some("paretoLine") {
            continue;
        }
        if yes(s, "hidden") {
            out.hidden += 1;
            continue;
        }
        let data = data_of(&root, s);
        // 同一个 dataId 每展开一次都要付字符串的代价。
        if let Some(d) = data {
            bytes = bytes
                .checked_sub(d.end - d.start)
                .ok_or("图表缓存展开超过 32 MiB")?;
        }
        let (cat, val) = data.map_or((None, None), dims);
        wild |= val.is_none();
        let name = s.path(&["tx", "txData"]);
        if let Some(tx) = name {
            bytes = bytes
                .checked_sub(tx.end - tx.start)
                .ok_or("图表缓存展开超过 32 MiB")?;
        }
        let lvl = val.and_then(|v| v.child("lvl"));
        let mut levels: Vec<Vec<Option<String>>> = vec![];
        if let Some(c) = cat {
            for l in c.kids("lvl") {
                let points = level(l, xml, &mut budget)?;
                if levels
                    .first()
                    .is_some_and(|first| first.len() != points.len())
                {
                    return Err(bad(LABEL));
                }
                levels.push(points);
            }
        }
        levels.reverse();
        let mut values = vec![];
        if let Some(l) = lvl {
            values = level(l, xml, &mut budget)?
                .into_iter()
                .map(|v| v?.trim().parse().ok())
                .collect();
        }
        out.series.push(Series {
            at,
            name: name
                .and_then(|t| t.child("v"))
                .map_or(String::new(), |v| v.text(xml)),
            name_ref: reference(name.and_then(|t| t.child("f"))),
            cats_ref: reference(cat.and_then(|c| c.child("f"))),
            vals_ref: reference(val.and_then(|c| c.child("f"))),
            by_rows: val
                .and_then(|c| c.child("f")?.attr("dir"))
                .is_some_and(|d| d == "row"),
            levels,
            values,
            cached: lvl.is_some(),
            format: lvl.and_then(|l| l.attr("formatCode")).map(String::from),
            color: style::own_color(s, "column"),
            labels: labels(s),
            boxes: (kind == Some("box_whisker")).then(|| boxes(s)),
        });
    }
    let main = out.series.first().map(|s| sers[s.at]);
    if let Some(p) = main.and_then(|s| s.child("layoutPr")) {
        out.subtotals = p.child("subtotals").map_or(vec![], |t| {
            t.kids("idx")
                .filter_map(|i| i.attr("val")?.trim().parse().ok())
                .collect()
        });
        out.binning = p.child("binning").map(|b| binning(b, xml));
        out.grouped = p.child("aggregation").is_some();
    }
    let axes = axes(&root);
    for (at, name) in axis_names(&root, xml).into_iter().enumerate() {
        let Some(axis) = name else { continue };
        let a = axes[at];
        let limit = |key: &str| number(a.child("valScaling")?, key);
        out.axes.push(Axis {
            axis,
            title: a.child("title").and_then(|t| title_text(t, xml)),
            format: fixed_format(a),
            shown: !yes(a, "hidden"),
            min: limit("min"),
            max: limit("max"),
        });
    }
    let mut refs = vec![];
    root.all("f", &mut refs);
    let outside = refs.iter().any(|f| {
        let t = f.text(xml);
        t.contains('[') || resolve(&t).is_some_and(|r| r.contains('['))
    });
    let map = sers.iter().any(|s| s.attr("layoutId") == Some("regionMap"));
    out.why = if map {
        Some("地图图表不能改，只能看".into())
    } else if kind.is_none() {
        Some("这种新式图表认不出，不能改，只能看".into())
    } else if outside {
        Some("图表的数据连着别的文件，不能改".into())
    } else if out.series.is_empty() || wild {
        Some("图表里有系列没有数据，不能改".into())
    } else {
        None
    };
    Ok(out)
}
