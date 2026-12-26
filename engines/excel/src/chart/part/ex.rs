//! 新式图表（ChartEx：瀑布、漏斗、旭日、树状、直方、排列、箱线）：`excel_chart` 和 [`super`] 的接口共用一份实现。
//! 只管图表部件的 XML；锚点、关系、样式配色部件的落包归调用方。
//!
//! 一份数据先排成 [`Feed`]（引用和缓存），[`build`] 写新图，[`look`] 改样子，[`renew`] 换数据，[`read`] 读。
//! 要的样子统一由 [`plan`] 校验。规矩见 `docs/design.md` §8.4「新式图表」。

pub(crate) mod build;
pub(crate) mod look;
pub(crate) mod read;
pub(crate) mod renew;
mod style;

pub use style::extended_style;

use super::{Binning, Bound, BoxLook, LabelLook, Look};
use crate::chart::rework::Which;
use crate::chart::style::{self as paint, Paint};

/// 能新建、能改的新式图表。
pub const EX_KINDS: &[&str] = &[
    "waterfall",
    "funnel",
    "sunburst",
    "treemap",
    "histogram",
    "pareto",
    "box_whisker",
];

/// 是不是新式图表的图型。
pub fn is_extended(kind: &str) -> bool {
    EX_KINDS.contains(&kind.trim())
}

/// 分类：整块引用，几级的字（上级在前，和表里从左到右一样）。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Cats {
    pub reference: String,
    pub by_rows: bool,
    pub levels: Vec<Vec<Option<String>>>,
}

/// 一个系列。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Vals {
    pub name_ref: Option<String>,
    pub name: String,
    pub reference: String,
    pub by_rows: bool,
    pub values: Vec<Option<f64>>,
    /// 值的格式码；没给是 `General`。
    pub format: Option<String>,
}

/// 喂给图的一份数据。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Feed {
    pub cats: Option<Cats>,
    pub series: Vec<Vals>,
}

impl Feed {
    /// 每个点从上级到下级的名字；没有分类的是空的。
    pub fn paths(&self) -> Result<Vec<String>, String> {
        self.cats
            .as_ref()
            .map_or_else(|| Ok(vec![]), |c| paths(&c.levels))
    }
}

/// 几级分类（上级在前）连成每个点的路径，上级省略时沿用同组的值，末级空白保留，用 XML 文字里不会出现的 NUL 分隔。
pub(crate) fn paths(levels: &[Vec<Option<String>>]) -> Result<Vec<String>, String> {
    let n = levels.iter().map(Vec::len).max().unwrap_or(0);
    let mut parents = vec![""; levels.len()];
    let mut bytes = crate::chart::MAX_CACHE_BYTES;
    let mut result = Vec::with_capacity(n);
    for i in 0..n {
        for (j, level) in levels.iter().enumerate() {
            let text = level.get(i).and_then(Option::as_deref).unwrap_or_default();
            if j + 1 == levels.len() || !text.is_empty() && parents[j] != text {
                parents[j] = text;
                parents[j + 1..].fill("");
            }
        }
        let size = parents.iter().map(|v| v.len() + 1).sum::<usize>();
        let Some(left) = bytes.checked_sub(size) else {
            return Err("分类路径展开超过 32 MiB".into());
        };
        bytes = left;
        result.push(parents.join("\0"));
    }
    Ok(result)
}

pub(crate) fn hierarchy(kind: &str) -> bool {
    matches!(kind, "sunburst" | "treemap")
}

/// `width` 列（行）数据里前几列是分类；`wordy` 是第一列有不是数的字。
pub(crate) fn shape(kind: &str, width: usize, wordy: bool) -> Result<usize, String> {
    let name = crate::chart::model::kind_label(kind);
    match kind {
        "waterfall" | "funnel" if width == 2 => Ok(1),
        "waterfall" | "funnel" => Err(format!(
            "{name}的 data 要两列：分类、数值（给了 {width} 列）"
        )),
        "sunburst" | "treemap" if width >= 2 => Ok(width - 1),
        "sunburst" | "treemap" => Err(format!(
            "{name}的 data 至少两列：一到几列分类（上级在左），最后一列数值"
        )),
        "histogram" if width == 1 => Ok(0),
        "histogram" => Err(format!(
            "{name}的 data 只要一列原始数值（给了 {width} 列），分箱由图来做"
        )),
        "pareto" if width <= 2 => Ok(width - 1),
        "pareto" => Err(format!(
            "{name}的 data 是一列原始数值，或分类、数值两列（给了 {width} 列）"
        )),
        "box_whisker" if wordy && width == 1 => Err(format!("{name}的 data 要有一列数值")),
        "box_whisker" => Ok(usize::from(wordy)),
        _ => Err(super::unknown_kind(kind)),
    }
}

/// 数值合不合这种图。
pub(crate) fn values_ok(kind: &str, names: &[String], vals: &[Vec<Option<f64>>]) -> Vec<String> {
    let mut bad = vec![];
    for (name, v) in names.iter().zip(vals) {
        if v.iter().all(Option::is_none) {
            bad.push(format!("「{name}」这列一个数都没有"));
        }
        if hierarchy(kind)
            && let Some(i) = v.iter().position(|x| x.is_some_and(|x| x < 0.0))
        {
            bad.push(format!(
                "「{name}」第 {} 个是负数：{}的数值不能是负的",
                i + 1,
                crate::chart::model::kind_label(kind)
            ));
        }
    }
    bad
}

/// 要改成什么样，校验过的。
#[derive(Debug, Default)]
pub(crate) struct Plan {
    pub title: Option<String>,
    /// `Some(None)` 去掉图例。
    pub legend: Option<Option<&'static str>>,
    pub axes: Vec<(Which, Option<String>, Option<String>)>,
    pub series: Vec<SeriesPlan>,
    pub labels: Vec<(usize, Tag)>,
    /// 从 0 数。
    pub subtotals: Option<Vec<u32>>,
    pub binning: Option<Binning>,
}

#[derive(Debug, Default)]
pub(crate) struct SeriesPlan {
    pub at: usize,
    pub rename: Option<String>,
    /// `Some(None)` 恢复默认。
    pub color: Option<Option<Paint>>,
    pub boxes: Option<BoxLook>,
}

/// 数据标签里写了的几样。
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct Tag {
    pub show: Option<Vec<String>>,
    /// XML 里的写法；空的恢复默认。
    pub pos: Option<String>,
    pub fmt: Option<String>,
}

impl Tag {
    fn of(kind: &str, l: &LabelLook) -> Result<Tag, String> {
        let name = crate::chart::model::kind_label(kind);
        let mut show = None;
        if let Some(all) = &l.show {
            let mut out: Vec<String> = vec![];
            for s in all.iter().map(|s| s.trim()) {
                if s == "percent" {
                    return Err(format!("{name}的标签不能显示 percent"));
                }
                if !matches!(s, "value" | "category" | "series_name") {
                    return Err(format!(
                        "show 只能是 value、category、series_name（写的是「{s}」）"
                    ));
                }
                if !out.iter().any(|x| x == s) {
                    out.push(s.into());
                }
            }
            show = Some(out);
        }
        let pos = match l.position.as_deref().map(str::trim) {
            None => None,
            Some("") => Some(String::new()),
            Some("outside_end") if kind == "waterfall" => Some("outEnd".into()),
            Some(p) if kind == "waterfall" => {
                return Err(format!(
                    "{name}的标签位置只能是 outside_end（写的是「{p}」）"
                ));
            }
            Some(_) => return Err(format!("{name}的标签不能设位置")),
        };
        if let Some(f) = &l.number_format {
            crate::xml::text_ok(f).map_err(|why| format!("数字格式{why}"))?;
        }
        Ok(Tag {
            show,
            pos,
            fmt: l.number_format.as_ref().map(|f| f.trim().to_string()),
        })
    }

    fn with(&self, own: &Tag) -> Tag {
        Tag {
            show: own.show.clone().or(self.show.clone()),
            pos: own.pos.clone().or(self.pos.clone()),
            fmt: own.fmt.clone().or(self.fmt.clone()),
        }
    }
}

/// 校验样子要知道的几件事。
pub(crate) struct Facts<'a> {
    pub kind: &'a str,
    pub names: &'a [String],
    /// 第一个系列的值；不知道（缓存里没有，也没处查）的是 `None`。
    pub values: Option<&'a [Option<f64>]>,
    /// 按类别汇总的（有分类的排列图）：没有分箱。
    pub grouped: bool,
}

/// 校验一份样子，毛病一次列全。`pick` 按系列名（或 `#几`）找第几个系列。
pub(crate) fn plan(
    f: &Facts<'_>,
    look: &Look,
    pick: &dyn Fn(&str) -> Result<usize, String>,
) -> Result<Plan, Vec<String>> {
    let mut bad: Vec<String> = vec![];
    let mut out = Plan::default();
    let name = crate::chart::model::kind_label(f.kind);
    let text = |what: &str, t: &Option<String>| -> Result<(), String> {
        match t.as_deref().map(crate::xml::text_ok) {
            Some(Err(why)) => Err(format!("{what}{why}")),
            _ => Ok(()),
        }
    };
    if let Err(why) = text("标题", &look.title) {
        bad.push(why);
    }
    out.title = look.title.as_ref().map(|t| t.trim().to_string());
    if let Some(l) = &look.legend {
        match paint::legend_code(l) {
            Ok(Some("tr")) => bad.push(format!(
                "{name}的图例不能放在右上角：只能是 right、left、top、bottom、none"
            )),
            Ok(code) => out.legend = Some(code),
            Err(why) => bad.push(why),
        }
    }

    for (n, a) in look.axes.iter().enumerate() {
        let at = format!("axes 第 {} 条：", n + 1);
        let which = match a.axis.trim() {
            "category" => Which::Category,
            "value" => Which::Value,
            "secondary" => Which::Secondary,
            x => {
                bad.push(format!(
                    "{at}axis 只能是 category、value、secondary（写的是「{x}」）"
                ));
                continue;
            }
        };
        if hierarchy(f.kind) {
            bad.push(format!("{at}{name}没有坐标轴"));
            continue;
        }
        if f.kind == "funnel" && which != Which::Category {
            bad.push(format!("{at}{name}只有分类轴"));
            continue;
        }
        if which == Which::Secondary && f.kind != "pareto" {
            bad.push(format!("{at}{name}没有次坐标轴"));
            continue;
        }
        if out.axes.iter().any(|(w, ..)| *w == which) {
            bad.push(format!("{at}{} 写了两条", a.axis.trim()));
            continue;
        }
        for (what, t) in [("标题", &a.title), ("数字格式", &a.number_format)] {
            if let Err(why) = text(what, t) {
                bad.push(format!("{at}{why}"));
            }
        }
        if a.title.is_some() || a.number_format.is_some() {
            let tidy = |t: &Option<String>| t.as_ref().map(|t| t.trim().to_string());
            out.axes
                .push((which, tidy(&a.title), tidy(&a.number_format)));
        }
    }

    for (n, s) in look.series.iter().enumerate() {
        let at = format!("series 第 {} 条：", n + 1);
        let k = match pick(&s.name) {
            Ok(k) => k,
            Err(why) => {
                bad.push(format!("{at}{why}"));
                continue;
            }
        };
        if out.series.iter().any(|p| p.at == k) {
            bad.push(format!("{at}同一个系列写了两条"));
            continue;
        }
        if s.kind.is_some() || s.secondary.is_some() {
            bad.push(format!("{at}{name}不能组合，不收 type、secondary"));
        }
        let mut one = SeriesPlan {
            at: k,
            ..SeriesPlan::default()
        };
        if let Some(t) = &s.rename {
            if t.trim().is_empty() {
                bad.push(format!("{at}rename 不能是空的"));
            } else if let Err(why) = crate::xml::text_ok(t) {
                bad.push(format!("{at}rename {why}"));
            }
            one.rename = Some(t.trim().to_string());
        }
        if let Some(c) = &s.color {
            match paint::series_color(c) {
                Ok(p) => one.color = Some(p),
                Err(why) => bad.push(format!("{at}{why}")),
            }
        }
        if let Some(b) = &s.box_whisker {
            if f.kind != "box_whisker" {
                bad.push(format!("{at}box_whisker 只有箱线图能设"));
            }
            if let Some(q) = b.quartile.as_deref().map(str::trim)
                && !matches!(q, "inclusive" | "exclusive")
            {
                bad.push(format!(
                    "{at}quartile 只能是 inclusive、exclusive（写的是「{q}」）"
                ));
            }
            one.boxes = Some(b.clone());
        }
        out.series.push(one);
    }

    let mut whole: Option<Tag> = None;
    let mut own: Vec<Option<Tag>> = vec![None; f.names.len()];
    for (n, l) in look.labels.iter().enumerate() {
        let at = format!("labels 第 {} 条：", n + 1);
        let tag = match Tag::of(f.kind, l) {
            Ok(t) => t,
            Err(why) => {
                bad.push(format!("{at}{why}"));
                continue;
            }
        };
        let slot = match l.series.as_deref().map(pick) {
            None => &mut whole,
            Some(Ok(k)) => &mut own[k],
            Some(Err(why)) => {
                bad.push(format!("{at}{why}"));
                continue;
            }
        };
        if slot.replace(tag).is_some() {
            bad.push(format!("{at}同一处标签写了两条"));
        }
    }
    for (k, mine) in own.into_iter().enumerate() {
        match (&whole, mine) {
            (None, None) => {}
            (Some(w), None) => out.labels.push((k, w.clone())),
            (None, Some(m)) => out.labels.push((k, m)),
            (Some(w), Some(m)) => out.labels.push((k, w.with(&m))),
        }
    }

    if let Some(all) = &look.subtotals {
        if f.kind != "waterfall" {
            bad.push("subtotals 只有瀑布图能设".into());
        } else {
            let mut seen = vec![];
            for &i in all {
                let missing = f.values.is_some_and(|v| {
                    v.get((i as usize).wrapping_sub(1))
                        .is_some_and(Option::is_none)
                });
                let count = f.values.map_or(usize::MAX, <[_]>::len);
                if i == 0 || i as usize > count {
                    bad.push(format!(
                        "subtotals 里的 {i} 不对：从 1 数，一共 {count} 个点"
                    ));
                } else if missing {
                    bad.push(format!("subtotals 里的第 {i} 个点没有数，不能当小计"));
                } else if seen.contains(&(i - 1)) {
                    bad.push(format!("subtotals 里的 {i} 写了两次"));
                } else {
                    seen.push(i - 1);
                }
            }
            seen.sort_unstable();
            out.subtotals = Some(seen);
        }
    }
    if let Some(b) = &look.binning {
        if !matches!(f.kind, "histogram" | "pareto") {
            bad.push("binning 只有直方图、排列图能设".into());
        } else if f.grouped {
            bad.push("这张排列图按类别汇总，没有分箱：要分箱，data 只给一列原始数值".into());
        } else {
            bad.extend(binning_ok(b));
            out.binning = Some(b.clone());
        }
    }
    if bad.is_empty() { Ok(out) } else { Err(bad) }
}

fn binning_ok(b: &Binning) -> Vec<String> {
    let mut bad = vec![];
    let ways = usize::from(b.size.is_some())
        + usize::from(b.count.is_some())
        + usize::from(b.auto == Some(true));
    if ways > 1 {
        bad.push("binning 的 size、count、auto 只能写一种".into());
    }
    if b.size.is_some_and(|x| !x.is_finite() || x <= 0.0) {
        bad.push("binning 的 size 要大于 0".into());
    }
    if b.count == Some(0) || b.count.is_some_and(|n| n > crate::chart::MAX_POINTS) {
        bad.push(format!(
            "binning 的 count 在 1–{} 之间",
            crate::chart::MAX_POINTS
        ));
    }
    if let Some(c) = b.closed.as_deref().map(str::trim)
        && !matches!(c, "left" | "right")
    {
        bad.push(format!(
            "binning 的 closed 只能是 left、right（写的是「{c}」）"
        ));
    }
    for (what, x) in [("underflow", &b.underflow), ("overflow", &b.overflow)] {
        match x {
            Some(Bound::Word(w)) if w.trim() != "auto" => bad.push(format!(
                "binning 的 {what} 写一个数或 auto（写的是「{w}」）"
            )),
            Some(Bound::At(x)) if !x.is_finite() => {
                bad.push(format!("binning 的 {what} 要是普通的数"));
            }
            _ => {}
        }
    }
    if let (Some(Bound::At(low)), Some(Bound::At(high))) = (&b.underflow, &b.overflow)
        && low >= high
    {
        bad.push("binning 的 overflow 要大于 underflow".into());
    }
    bad
}

/// 一个数在 XML 里的写法。
pub(crate) fn num(x: f64) -> String {
    if x == 0.0 { "0".into() } else { x.to_string() }
}

#[test]
fn distinct_paths() {
    let keys = paths(&[
        vec![Some("A / B".into()), Some("A".into())],
        vec![Some("C".into()), Some("B / C".into())],
    ])
    .unwrap();
    assert_ne!(keys[0], keys[1]);
    let moved = super::renew::follow(&keys, &[keys[1].clone(), keys[0].clone()]);
    assert_eq!(moved, [Some(1), Some(0)]);
}

#[test]
fn carried_parent() {
    let keys = paths(&[
        vec![Some("北".into()), None, Some("南".into()), None],
        vec![Some("其他".into()); 4],
    ])
    .unwrap();
    assert_ne!(keys[1], keys[3]);
}
