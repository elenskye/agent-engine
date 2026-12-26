//! 读一份图表部件：图型、每个系列（名字、图型、次轴、颜色、引用、缓存、标签）、标题、图例、坐标轴。只看缓存，
//! 也就是画面上看到的；和工作簿对不对得上用 `verify::chart_part` 查。改不了的图（三维、新式图表）也读，说清为什么。
use super::ex;
use super::{Binning, BoxLook, LABEL, foreign, plain_ids, why_not};
use crate::chart::model::{self, kind_label, on};
use crate::chart::rework::bad;
use crate::chart::style::{self, Paint};
use crate::value::{NumKind, OFFSET_1904, code_kind, date_text, number_text};
use crate::xml::patch::{El, parse};
use serde::Serialize;

/// 一个系列最多读这么多点（Excel 的上限），再多就不读完，[`Info::complete`] 是 `false`。
pub(super) const MAX_POINTS: u32 = 32_000;
/// 全部系列加起来最多读这么多点。
pub(super) const MAX_TOTAL: usize = 200_000;

/// 一张图。
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Info {
    /// `column`、`bar`、`line`、`area`、`pie`、`scatter`；几种的是 `combo`；改不了的 `column_3d`、`stock`、`other` 等。
    pub kind: String,
    /// 组合图里有哪几种。
    pub kinds: Vec<String>,
    /// 中文的叫法：「柱形图」「组合图（柱形图 + 折线图）」。
    pub label: String,
    /// [`edit`](super::edit)、[`set_data`](super::set_data) 改得了吗；改不了的原因在 `why`。
    pub editable: bool,
    pub why: Option<String>,
    pub title: Option<String>,
    /// 标题跟着哪一格走。
    pub title_ref: Option<String>,
    /// 没写标题，但 PowerPoint 会拿系列名自己编一个。
    pub auto_title: bool,
    /// `right`、`left`、`top`、`bottom`、`top_right`、`none`。
    pub legend: String,
    pub axes: Vec<AxisInfo>,
    /// 看得见的系列，照图上的先后。
    pub series: Vec<SeriesInfo>,
    pub hidden_series: usize,
    /// 点太多没读完时是 `false`。
    pub complete: bool,
    /// 新式图表（ChartEx）。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub chart_ex: bool,
    /// 瀑布图的小计是第几个点，从 1 数。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtotals: Option<Vec<u32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binning: Option<Binning>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct AxisInfo {
    /// `category`、`value`、`secondary`。
    pub axis: String,
    pub title: Option<String>,
    /// 写死的数字格式；跟着数据的没有。
    pub number_format: Option<String>,
    /// 画出来吗（`c:delete` 不是 1）。
    pub shown: bool,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct SeriesInfo {
    pub name: String,
    pub name_ref: Option<String>,
    pub kind: String,
    pub secondary: bool,
    /// `standard`、`clustered`、`stacked`、`percentStacked`。
    pub grouping: Option<String>,
    /// 系列自己写的颜色：`#RRGGBB` 或主题色名（`accent1`、`text1`）；没写（跟着主题默认）的没有。
    pub color: Option<String>,
    /// 主题色调过深浅。
    pub shaded: bool,
    pub categories_ref: Option<String>,
    pub values_ref: Option<String>,
    /// 分类的字（散点图是 x）；日期写成 `2026-10-01`；没有的是空串。
    pub categories: Vec<String>,
    pub values: Vec<Option<f64>>,
    /// 值的格式码。
    pub value_format: Option<String>,
    pub labels: LabelInfo,
    /// 旭日图、树状图的几级分类，上级在前；`categories` 是连成一串的路径。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub levels: Vec<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub box_whisker: Option<BoxLook>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct LabelInfo {
    /// 显示什么；空的是没有标签。
    pub show: Vec<String>,
    /// 没写（默认的位置）的没有。
    pub position: Option<String>,
    pub number_format: Option<String>,
    /// 有几个点另设了标签。
    pub points: usize,
}

fn val<'a>(e: &'a El, local: &str) -> Option<&'a str> {
    e.child(local)?.attr("val")
}

fn number(e: Option<&str>) -> Option<f64> {
    e?.trim().parse().ok()
}

/// `c:cat`、`c:val` 里的那份缓存（或写死的值）：引用、格式码、每个点。
pub(super) struct Cache {
    pub reference: Option<String>,
    pub format: Option<String>,
    pub points: Vec<Option<String>>,
    /// 是数（`numCache`、`numLit`）。
    pub numeric: bool,
    whole: bool,
}

pub(super) fn cache(e: Option<&El>, xml: &str) -> Cache {
    let mut out = Cache {
        reference: None,
        format: None,
        points: vec![],
        numeric: false,
        whole: true,
    };
    let Some(e) = e else { return out };
    let source = ["numRef", "strRef", "multiLvlStrRef", "numLit", "strLit"]
        .iter()
        .find_map(|tag| e.child(tag));
    out.reference = source.and_then(|s| s.child("f")).map(|f| f.text(xml));
    let Some(holder) = source.and_then(|s| match s.local() {
        "numRef" => s.child("numCache"),
        "strRef" => s.child("strCache"),
        // 几级的分类只读最里面一级（紧挨着轴的那一级在最前面）。
        "multiLvlStrRef" => s.path(&["multiLvlStrCache", "lvl"]),
        _ => Some(s),
    }) else {
        return out;
    };
    out.numeric = matches!(holder.local(), "numCache" | "numLit");
    out.format = holder.child("formatCode").map(|f| f.text(xml));
    let said = holder
        .child("ptCount")
        .or_else(|| source.and_then(|s| s.path(&["multiLvlStrCache", "ptCount"])))
        .and_then(|c| c.attr("val")?.trim().parse::<u32>().ok());
    let pts: Vec<(u32, String)> = holder
        .kids("pt")
        .filter_map(|p| {
            Some((
                p.attr("idx")?.trim().parse().ok()?,
                p.child("v").map_or(String::new(), |v| v.text(xml)),
            ))
        })
        .collect();
    let n = said.unwrap_or_else(|| {
        pts.iter()
            .map(|(i, _)| i.saturating_add(1))
            .max()
            .unwrap_or(0)
    });
    out.whole = n <= MAX_POINTS;
    out.points = vec![None; n.min(MAX_POINTS) as usize];
    for (i, v) in pts {
        if let Some(slot) = out.points.get_mut(i as usize) {
            *slot = Some(v);
        }
    }
    out
}

/// 分类的字：数照数写，日期格式的写成日期。
pub(super) fn category(text: &str, c: &Cache, shift: f64) -> String {
    if !c.numeric {
        return text.to_string();
    }
    let Ok(x) = text.trim().parse::<f64>() else {
        return text.to_string();
    };
    match code_kind(c.format.as_deref().unwrap_or("General")) {
        NumKind::Date { time_only } => {
            date_text(x + shift, time_only).unwrap_or_else(|| number_text(x))
        }
        _ => number_text(x),
    }
}

fn color(p: &Paint) -> (String, bool) {
    match p {
        Paint::Rgb(hex) => (format!("#{hex}"), false),
        Paint::Scheme(name, shade) => (
            match *name {
                "tx1" => "text1",
                "tx2" => "text2",
                n => n,
            }
            .to_string(),
            shade.is_some(),
        ),
    }
}

fn labels(ser: &El, plot: &El) -> LabelInfo {
    let Some(d) = ser.child("dLbls").or_else(|| plot.child("dLbls")) else {
        return LabelInfo::default();
    };
    let points = d.kids("dLbl").count();
    if on(d, "delete") {
        return LabelInfo {
            points,
            ..LabelInfo::default()
        };
    }
    let show: Vec<String> = [
        ("value", "showVal"),
        ("category", "showCatName"),
        ("series_name", "showSerName"),
        ("percent", "showPercent"),
    ]
    .iter()
    .filter(|(_, x)| on(d, x))
    .map(|(n, _)| n.to_string())
    .collect();
    LabelInfo {
        position: val(d, "dLblPos")
            .and_then(style::position_of_code)
            .map(String::from),
        number_format: fixed_format(d),
        show,
        points,
    }
}

/// 写死的数字格式（`sourceLinked` 不是 1 的）。
fn fixed_format(e: &El) -> Option<String> {
    let n = e.child("numFmt")?;
    (!matches!(n.attr("sourceLinked"), Some("1" | "true")))
        .then(|| n.attr("formatCode").map(String::from))?
}

/// 标题的字：几段用换行连起来；跟着格子走的是缓存里的。
fn title_text(holder: &El, xml: &str) -> Option<String> {
    let t = holder.child("title")?;
    if let Some(rich) = t.path(&["tx", "rich"]) {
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
    let mut v = vec![];
    t.child("tx")?.all("v", &mut v);
    v.first().map(|v| v.text(xml))
}

/// 新式图表。
fn extended(xml: &str) -> Result<Info, String> {
    let doc = ex::read::doc(xml, &|_| None)?;
    let mut total = 0;
    let mut complete = true;
    let series = doc
        .series
        .iter()
        .map(|s| {
            let cats = s.levels.iter().map(Vec::len).max().unwrap_or(0);
            total += cats * s.levels.len().max(1) + s.values.len();
            complete &= total <= MAX_TOTAL
                && cats < MAX_POINTS as usize
                && s.values.len() < MAX_POINTS as usize;
            let color = s.color.as_ref().map(color);
            let words = |l: &Vec<Option<String>>| -> Vec<String> {
                l.iter().map(|t| t.clone().unwrap_or_default()).collect()
            };
            SeriesInfo {
                name: s.name.clone(),
                name_ref: s.name_ref.clone(),
                kind: doc.kind.clone(),
                shaded: color.as_ref().is_some_and(|c| c.1),
                color: color.map(|c| c.0),
                categories_ref: s.cats_ref.clone(),
                values_ref: s.vals_ref.clone(),
                categories: if complete {
                    (0..cats)
                        .map(|at| {
                            s.levels
                                .iter()
                                .filter_map(|l| l.get(at)?.as_deref())
                                .collect::<Vec<_>>()
                                .join(" / ")
                        })
                        .collect()
                } else {
                    vec![]
                },
                values: if complete { s.values.clone() } else { vec![] },
                value_format: s.format.clone(),
                labels: s
                    .labels
                    .as_ref()
                    .map_or(LabelInfo::default(), |l| LabelInfo {
                        show: l.show.clone(),
                        position: l
                            .pos
                            .as_deref()
                            .and_then(style::position_of_code)
                            .map(String::from),
                        number_format: l.format.clone(),
                        points: l.points,
                    }),
                levels: if ex::hierarchy(&doc.kind) && complete {
                    s.levels.iter().map(words).collect()
                } else {
                    vec![]
                },
                box_whisker: s.boxes.clone(),
                ..SeriesInfo::default()
            }
        })
        .collect();
    Ok(Info {
        label: kind_label(&doc.kind),
        editable: doc.why.is_none(),
        why: doc.why,
        title: doc.title,
        title_ref: doc.title_ref,
        auto_title: doc.auto_title,
        legend: match doc.legend.as_deref() {
            None => "none",
            Some("l") => "left",
            Some("t") => "top",
            Some("b") => "bottom",
            Some("tr") => "top_right",
            Some(_) => "right",
        }
        .into(),
        axes: doc
            .axes
            .into_iter()
            .map(|a| AxisInfo {
                axis: a.axis.into(),
                title: a.title,
                number_format: a.format,
                shown: a.shown,
                min: a.min,
                max: a.max,
            })
            .collect(),
        series,
        hidden_series: doc.hidden,
        complete,
        chart_ex: true,
        subtotals: (doc.kind == "waterfall").then(|| doc.subtotals.iter().map(|i| i + 1).collect()),
        binning: doc.binning,
        kind: doc.kind,
        ..Info::default()
    })
}

/// 读一份图表部件。只有 XML 坏了、根本不是图表的才出错。
pub fn read(xml: &str) -> Result<Info, String> {
    if ex::read::is_ex(xml) {
        return extended(xml);
    }
    let xml = plain_ids(xml).ok_or_else(|| bad(LABEL))?;
    let root = parse(&xml).ok_or_else(|| bad(LABEL))?;
    if let Some(why) = foreign(&root) {
        if root.local() != "chartSpace" {
            return Err(why);
        }
        return Ok(Info {
            kind: "other".into(),
            label: kind_label("other"),
            why: Some(why),
            legend: "none".into(),
            complete: true,
            ..Info::default()
        });
    }
    let doc = model::chart_doc(&xml).map_err(|_| bad(LABEL))?;
    let chart = root.child("chart").ok_or_else(|| bad(LABEL))?;
    let plots = model::plots(chart);
    let why = why_not(&root, &doc, &xml);
    // `c:date1904` 写 1 的，分类里的日期从 1904 年起算。
    let shift = if on(&root, "date1904") {
        OFFSET_1904
    } else {
        0.0
    };
    let mut out = Info {
        label: if doc.kinds.is_empty() {
            kind_label(&doc.kind)
        } else {
            format!(
                "组合图（{}）",
                doc.kinds
                    .iter()
                    .map(|k| kind_label(k))
                    .collect::<Vec<_>>()
                    .join(" + ")
            )
        },
        kind: doc.kind.clone(),
        kinds: doc.kinds.clone(),
        editable: why.is_none(),
        why,
        title: title_text(chart, &xml),
        title_ref: doc.title_ref.clone(),
        legend: match chart.child("legend") {
            None => "none",
            Some(l) => match val(l, "legendPos") {
                Some("l") => "left",
                Some("t") => "top",
                Some("b") => "bottom",
                Some("tr") => "top_right",
                _ => "right",
            },
        }
        .into(),
        hidden_series: doc.hidden,
        complete: true,
        ..Info::default()
    };
    // 有标题却没写字，或单系列没说不要自动标题：PowerPoint 都拿系列名当标题。
    out.auto_title = out.title.is_none()
        && (chart.child("title").is_some()
            || (doc.series.len() == 1 && !on(chart, "autoTitleDeleted")));
    let mut total = 0;
    for ((i, s), info) in model::ordered(&plots).into_iter().zip(&doc.series) {
        let meta = &doc.plots[i];
        let cats = cache(s.child("cat").or_else(|| s.child("xVal")), &xml);
        let vals = cache(s.child("val").or_else(|| s.child("yVal")), &xml);
        let own = style::own_color(s, &meta.kind).map(|p| color(&p));
        total += cats.points.len() + vals.points.len();
        out.complete &= cats.whole && vals.whole && total <= MAX_TOTAL;
        let full = total <= MAX_TOTAL;
        out.series.push(SeriesInfo {
            name: info.name.clone().unwrap_or_default(),
            name_ref: info.name_ref.clone(),
            kind: meta.kind.clone(),
            secondary: meta.secondary,
            grouping: meta.grouping.clone(),
            shaded: own.as_ref().is_some_and(|c| c.1),
            color: own.map(|c| c.0),
            categories: if full {
                cats.points
                    .iter()
                    .map(|p| {
                        p.as_deref()
                            .map_or(String::new(), |t| category(t, &cats, shift))
                    })
                    .collect()
            } else {
                vec![]
            },
            categories_ref: cats.reference,
            values: if full {
                vals.points.iter().map(|p| number(p.as_deref())).collect()
            } else {
                vec![]
            },
            values_ref: vals.reference,
            value_format: vals.format,
            labels: labels(s, plots[i]),
            ..SeriesInfo::default()
        });
    }
    let pair = |second: bool| {
        doc.plots
            .iter()
            .find(|m| m.secondary == second)
            .and_then(|m| m.ax)
    };
    let wanted = [
        ("category", pair(false).map(|p| p.0)),
        ("value", pair(false).map(|p| p.1)),
        ("secondary", pair(true).map(|p| p.1)),
    ];
    for (name, id) in wanted {
        let Some(a) = id.and_then(|id| {
            chart
                .child("plotArea")?
                .children
                .iter()
                .filter(|a| a.local().ends_with("Ax"))
                .find(|a| val(a, "axId").and_then(|v| v.trim().parse::<u32>().ok()) == Some(id))
        }) else {
            continue;
        };
        let limit = |l: &str| number(a.path(&["scaling", l]).and_then(|x| x.attr("val")));
        out.axes.push(AxisInfo {
            axis: name.into(),
            title: title_text(a, &xml),
            number_format: fixed_format(a),
            shown: !on(a, "delete"),
            min: limit("min"),
            max: limit("max"),
        });
    }
    Ok(out)
}
