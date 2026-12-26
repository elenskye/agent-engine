//! 新式图表（ChartEx）的核对：结构合规范（编号、维度、分箱、累计线的归属、先后），请求要的都写上了，没点名的
//! 一样没动，换数据时单个点的设置和小计还跟着原来的分类。自己解析一遍，不用写的那边的代码。
use super::fail;
use crate::chart::{AddChart, Axes, Binning, Bound, BoxLook, EditChart, Labels, SeriesSet};
use crate::error::{Error, Result};
use quick_xml::NsReader;
use quick_xml::events::{BytesStart, Event};
use quick_xml::name::ResolveResult;
use std::collections::{HashMap, HashSet};

const CX: &str = "http://schemas.microsoft.com/office/drawing/2014/chartex";
const DRAWING: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";

/// 一个元素：`tag` 在 ChartEx 里是本地名，DrawingML 的前面加 `a:`，别的前面加整个 URI。
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct X {
    tag: String,
    attrs: Vec<(String, String)>,
    kids: Vec<X>,
    text: String,
}

fn named(ns: &ResolveResult<'_>, local: &str) -> Option<String> {
    Some(match ns {
        ResolveResult::Bound(u) if u.0 == CX => local.to_string(),
        ResolveResult::Bound(u) if u.0 == DRAWING => format!("a:{local}"),
        ResolveResult::Bound(u) => format!("{{{}}}{local}", u.0),
        ResolveResult::Unbound => format!("{{}}{local}"),
        ResolveResult::Unknown(_) => return None,
    })
}

/// 前缀没声明的当读不懂。
fn element(r: &NsReader<&[u8]>, e: &BytesStart<'_>) -> Option<X> {
    let (ns, local) = r.resolver().resolve_element(e.name());
    let mut out = X {
        tag: named(&ns, local.as_ref())?,
        ..X::default()
    };
    for a in e.attributes() {
        let a = a.ok()?;
        let key: &str = a.key.as_ref();
        if key == "xmlns" || key.starts_with("xmlns:") {
            continue;
        }
        let (ns, local) = r.resolver().resolve_attribute(a.key);
        let key = match ns {
            ResolveResult::Unbound => local.as_ref().to_string(),
            ResolveResult::Bound(u) => format!("{{{}}}{}", u.0, local.as_ref()),
            ResolveResult::Unknown(_) => return None,
        };
        let value = quick_xml::escape::unescape(&a.value).ok()?.into_owned();
        out.attrs.push((key, value));
    }
    out.attrs.sort();
    Some(out)
}

pub(super) fn tree(xml: &str) -> Option<X> {
    let mut r = NsReader::from_str(xml);
    let mut stack: Vec<X> = vec![];
    let mut root = None;
    loop {
        let done = match r.read_event().ok()? {
            Event::Start(e) => {
                stack.push(element(&r, &e)?);
                None
            }
            Event::Empty(e) => Some(element(&r, &e)?),
            Event::End(_) => stack.pop(),
            Event::Text(t) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&quick_xml::escape::unescape(&t).ok()?);
                }
                None
            }
            Event::GeneralRef(t) => {
                if let Some(top) = stack.last_mut() {
                    let raw = format!("&{};", &*t);
                    top.text.push_str(&quick_xml::escape::unescape(&raw).ok()?);
                }
                None
            }
            Event::CData(t) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&t);
                }
                None
            }
            Event::Eof => break,
            _ => None,
        };
        if let Some(x) = done {
            match stack.last_mut() {
                Some(p) => p.kids.push(x),
                None if root.is_none() => root = Some(x),
                None => return None,
            }
        }
    }
    let root = root.filter(|_| stack.is_empty())?;
    // 分类和数值都计入，重复引用同一份数据时每次都要算。
    let mut left = 200_000usize;
    let mut bytes = crate::chart::MAX_CACHE_BYTES;
    for ser in shown(&root) {
        if let Some(name) = ser.at(&["tx", "txData", "v"]) {
            bytes = bytes.checked_sub(name.text.len())?;
        }
        let Some(data) = data_of(&root, ser) else {
            continue;
        };
        let cats = data.all("strDim").find(|x| x.attr("type") == Some("cat"));
        let nums = data
            .all("numDim")
            .find(|x| matches!(x.attr("type"), Some("val" | "size")));
        for l in cats
            .into_iter()
            .flat_map(|d| d.all("lvl"))
            .chain(nums.and_then(|d| d.get("lvl")))
        {
            let n: usize = match l.attr("ptCount") {
                Some(v) => v.trim().parse().ok()?,
                None => l
                    .all("pt")
                    .filter_map(|p| p.num::<usize>("idx"))
                    .max()
                    .map_or(0, |i| i.saturating_add(1)),
            };
            if n > 32_000 {
                return None;
            }
            left = left.checked_sub(n.max(1))?;
            for pt in l.all("pt") {
                bytes = bytes.checked_sub(pt.text.len())?;
            }
        }
    }
    Some(root)
}

impl X {
    fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    fn get(&self, tag: &str) -> Option<&X> {
        self.kids.iter().find(|k| k.tag == tag)
    }

    fn at(&self, path: &[&str]) -> Option<&X> {
        path.iter().try_fold(self, |x, t| x.get(t))
    }

    fn all<'a>(&'a self, tag: &'a str) -> impl Iterator<Item = &'a X> + 'a {
        self.kids.iter().filter(move |k| k.tag == tag)
    }

    fn every<'a>(&'a self, tag: &str, out: &mut Vec<&'a X>) {
        for k in &self.kids {
            if k.tag == tag {
                out.push(k);
            }
            k.every(tag, out);
        }
    }

    fn drop(&mut self, tag: &str) {
        self.kids.retain(|k| k.tag != tag);
    }

    fn drop_attr(&mut self, key: &str) {
        self.attrs.retain(|(k, _)| k != key);
    }

    fn get_mut(&mut self, tag: &str) -> Option<&mut X> {
        self.kids.iter_mut().find(|k| k.tag == tag)
    }

    fn num<T: std::str::FromStr>(&self, key: &str) -> Option<T> {
        self.attr(key)?.trim().parse().ok()
    }

    /// `val` 属性，或直接写的字。
    fn value(&self) -> &str {
        self.attr("val").unwrap_or(&self.text).trim()
    }

    fn on(&self, key: &str) -> bool {
        matches!(self.attr(key), Some("1" | "true"))
    }
}

/// 这份 XML 是新式图表。
pub(super) fn is_extended(xml: &str) -> bool {
    let mut r = NsReader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) => {
                let (ns, local) = r.resolver().resolve_element(e.name());
                return local.as_ref() == "chartSpace"
                    && matches!(ns, ResolveResult::Bound(u) if u.0 == CX);
            }
            Ok(Event::Eof) | Err(_) => return false,
            _ => {}
        }
    }
}

fn series(root: &X) -> Vec<&X> {
    root.at(&["chart", "plotArea", "plotAreaRegion"])
        .map_or(vec![], |r| r.all("series").collect())
}

/// 看得见的系列（累计线不算）。
fn shown(root: &X) -> Vec<&X> {
    series(root)
        .into_iter()
        .filter(|s| s.attr("layoutId") != Some("paretoLine") && !s.on("hidden"))
        .collect()
}

pub(super) fn kind(root: &X) -> Option<&'static str> {
    let all: HashSet<&str> = series(root)
        .iter()
        .map(|s| s.attr("layoutId").unwrap_or(""))
        .collect();
    let mut all: Vec<&str> = all.into_iter().collect();
    all.sort_unstable();
    Some(match all.as_slice() {
        ["waterfall"] => "waterfall",
        ["funnel"] => "funnel",
        ["sunburst"] => "sunburst",
        ["treemap"] => "treemap",
        ["boxWhisker"] => "box_whisker",
        ["clusteredColumn"] => "histogram",
        ["clusteredColumn", "paretoLine"] => "pareto",
        _ => return None,
    })
}

fn data_of<'a>(root: &'a X, s: &X) -> Option<&'a X> {
    let id = s.get("dataId")?.attr("val")?.trim();
    root.get("chartData")?
        .all("data")
        .find(|d| d.attr("id").map(str::trim) == Some(id))
}

// ---------- 结构 ----------

/// 每个元素里子元素的先后（用 `|` 隔开的占同一个位置）。
const ORDERS: &[(&str, &[&str])] = &[
    (
        "chartSpace",
        &[
            "chartData",
            "chart",
            "spPr",
            "txPr",
            "clrMapOvr",
            "fmtOvrs",
            "printSettings",
            "extLst",
        ],
    ),
    ("chartData", &["externalData", "data", "extLst"]),
    ("data", &["numDim|strDim", "extLst"]),
    ("numDim", &["f", "nf", "lvl"]),
    ("strDim", &["f", "nf", "lvl"]),
    ("chart", &["title", "plotArea", "legend", "extLst"]),
    ("title", &["tx", "spPr", "txPr", "extLst"]),
    ("legend", &["spPr", "txPr", "extLst"]),
    ("plotArea", &["plotAreaRegion", "axis", "spPr", "extLst"]),
    ("plotAreaRegion", &["plotSurface", "series", "extLst"]),
    (
        "series",
        &[
            "tx",
            "spPr",
            "valueColors",
            "valueColorPositions",
            "dataPt",
            "dataLabels",
            "dataId",
            "layoutPr",
            "axisId",
            "extLst",
        ],
    ),
    (
        "dataLabels",
        &[
            "numFmt",
            "spPr",
            "txPr",
            "visibility",
            "separator",
            "dataLabel",
            "dataLabelHidden",
            "extLst",
        ],
    ),
    (
        "layoutPr",
        &[
            "parentLabelLayout",
            "regionLabelLayout",
            "visibility",
            "aggregation|binning",
            "geography",
            "statistics",
            "subtotals",
            "extLst",
        ],
    ),
    (
        "axis",
        &[
            "catScaling|valScaling",
            "title",
            "units",
            "majorGridlines",
            "minorGridlines",
            "majorTickMarks",
            "minorTickMarks",
            "tickLabels",
            "numFmt",
            "spPr",
            "txPr",
            "extLst",
        ],
    ),
];

/// 只能有一个的（别的可以有几个）。
const MANY: &[&str] = &[
    "data",
    "axis",
    "series",
    "lvl",
    "dataPt",
    "dataLabel",
    "dataLabelHidden",
    "axisId",
    "numDim",
    "strDim",
];

fn ordered(x: &X) -> bool {
    if let Some((_, order)) = ORDERS.iter().find(|(t, _)| *t == x.tag) {
        let mut last = 0;
        let mut seen: HashSet<&str> = HashSet::new();
        for k in &x.kids {
            // 别的命名空间的（扩展）不管。
            if k.tag.contains([':', '{']) {
                continue;
            }
            let Some(at) = order.iter().position(|o| o.split('|').any(|t| t == k.tag)) else {
                return false;
            };
            if at < last || (!seen.insert(order[at]) && !MANY.contains(&k.tag.as_str())) {
                return false;
            }
            last = at;
        }
    }
    x.kids.iter().all(ordered)
}

/// 一级缓存：几个点、有哪几个；编号要从小到大、不出界。
fn points(lvl: &X) -> Option<(usize, HashMap<usize, String>)> {
    let count: usize = lvl.num("ptCount")?;
    if count > 32_000 {
        return None;
    }
    let mut out = HashMap::new();
    let mut last: Option<usize> = None;
    for p in lvl.all("pt") {
        let i: usize = p.num("idx")?;
        if i >= count || last.is_some_and(|l| i <= l) {
            return None;
        }
        last = Some(i);
        out.insert(i, p.text.clone());
    }
    Some((count, out))
}

/// 一份数据的一个维度，给调用方拿去和格子比。
pub(super) struct Dim {
    pub what: String,
    pub reference: String,
    pub by_rows: bool,
    pub numeric: bool,
    /// 几级缓存，照引用里的先后（上级在前）；没有缓存的是空的。
    pub levels: Vec<(usize, HashMap<usize, String>)>,
}

/// 图里每个系列（隐藏的也算）的维度和系列名。
pub(super) fn dims(root: &X) -> std::result::Result<Vec<Dim>, String> {
    let mut out = vec![];
    for (k, s) in series(root).into_iter().enumerate() {
        if s.attr("layoutId") == Some("paretoLine") {
            continue;
        }
        let name = s.at(&["tx", "txData", "v"]).map_or("", |v| v.text.as_str());
        let what = format!("系列 {}「{name}」", k + 1);
        if let Some(f) = s.at(&["tx", "txData", "f"]) {
            out.push(Dim {
                what: format!("{what}的名字"),
                reference: f.text.clone(),
                by_rows: false,
                numeric: false,
                levels: vec![(1, HashMap::from([(0, name.to_string())]))],
            });
        }
        let data = data_of(root, s).ok_or_else(|| format!("{what}没有数据"))?;
        for d in data
            .kids
            .iter()
            .filter(|d| matches!(d.tag.as_str(), "strDim" | "numDim"))
        {
            let numeric = d.tag == "numDim";
            let part = if numeric { "值" } else { "分类" };
            let f = d
                .get("f")
                .ok_or_else(|| format!("{what}的{part}没有引用"))?;
            let mut levels = d
                .all("lvl")
                .map(points)
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| format!("{what}的{part}：缓存里点的编号不对"))?;
            levels.reverse();
            out.push(Dim {
                what: format!("{what}的{part}"),
                reference: f.text.clone(),
                by_rows: f.attr("dir") == Some("row"),
                numeric,
                levels,
            });
        }
    }
    Ok(out)
}

fn need(ok: bool) -> Result<()> {
    if ok { Ok(()) } else { fail() }
}

/// 结构：先后、编号、维度、分箱这些合规范，写错一样 Office 就要修复或打不开。
pub(crate) fn sound(xml: &str) -> Result<()> {
    let root = tree(xml).ok_or(Error::VerifyFailed)?;
    need(root.tag == "chartSpace" && ordered(&root))?;
    let kind = kind(&root).ok_or(Error::VerifyFailed)?;
    let datas: Vec<&X> = root
        .get("chartData")
        .ok_or(Error::VerifyFailed)?
        .all("data")
        .collect();
    let mut ids = HashSet::new();
    for d in &datas {
        need(d.num::<u32>("id").is_some_and(|i| ids.insert(i)))?;
    }
    let area = root.at(&["chart", "plotArea"]).ok_or(Error::VerifyFailed)?;
    let axes: Vec<&X> = area.all("axis").collect();
    let mut axis_ids = HashSet::new();
    for a in &axes {
        need(a.num::<u32>("id").is_some_and(|i| axis_ids.insert(i)))?;
        need(a.get("catScaling").is_some() != a.get("valScaling").is_some())?;
    }
    let count = |tag: &str| axes.iter().filter(|a| a.get(tag).is_some()).count();
    let flat = matches!(kind, "sunburst" | "treemap");
    need(match kind {
        "sunburst" | "treemap" => axes.is_empty(),
        "funnel" => count("catScaling") == 1,
        "pareto" => count("catScaling") == 1 && count("valScaling") == 2,
        _ => count("catScaling") == 1 && count("valScaling") == 1,
    })?;

    let all = series(&root);
    let mut used = HashSet::new();
    let mut unique = HashSet::new();
    for s in &all {
        if let Some(id) = s.attr("uniqueId") {
            let inside = id.strip_prefix('{').and_then(|x| x.strip_suffix('}'));
            let parts: Vec<usize> = inside
                .map(|x| x.split('-').map(str::len).collect())
                .unwrap_or_default();
            need(parts == [8, 4, 4, 4, 12] && unique.insert(id.to_uppercase()))?;
        }
        for a in s.all("axisId") {
            need(a.value().parse().is_ok_and(|i: u32| axis_ids.contains(&i)))?;
        }
        if s.attr("layoutId") == Some("paretoLine") {
            let owner = s
                .num::<usize>("ownerIdx")
                .and_then(|i| all.get(i))
                .ok_or(Error::VerifyFailed)?;
            need(owner.attr("layoutId") == Some("clusteredColumn") && s.get("dataId").is_none())?;
            let axis = |s: &X| s.get("axisId").map(|a| a.value().to_string());
            need(axis(s).is_some() && axis(s) != axis(owner))?;
            continue;
        }
        let data = data_of(&root, s).ok_or(Error::VerifyFailed)?;
        need(used.insert(data.attr("id").unwrap_or("").to_string()))?;
        series_sound(s, data, kind, flat)?;
    }
    need(used.len() == datas.len())?;
    let line = all
        .iter()
        .filter(|s| s.attr("layoutId") == Some("paretoLine"))
        .count();
    need(kind != "pareto" || all.len() == line * 2)?;
    need(kind == "box_whisker" || kind == "funnel" || shown(&root).len() == 1)?;
    if let Some(l) = root.at(&["chart", "legend"]) {
        need(matches!(
            l.attr("pos"),
            None | Some("l" | "r" | "t" | "b" | "tr")
        ))?;
    }
    Ok(())
}

fn series_sound(s: &X, data: &X, kind: &str, flat: bool) -> Result<()> {
    let nums: Vec<&X> = data.all("numDim").collect();
    let cats: Vec<&X> = data.all("strDim").collect();
    let [val] = nums.as_slice() else {
        return fail();
    };
    need(val.attr("type") == Some(if flat { "size" } else { "val" }))?;
    need(cats.len() <= 1 && cats.iter().all(|c| c.attr("type") == Some("cat")))?;
    let mut counts = HashSet::new();
    for d in nums.iter().chain(&cats) {
        need(d.get("f").is_some_and(|f| {
            !f.text.trim().is_empty() && matches!(f.attr("dir"), None | Some("col" | "row"))
        }))?;
        for l in d.all("lvl") {
            let (n, pts) = points(l).ok_or(Error::VerifyFailed)?;
            counts.insert(n);
            need(d.tag == "strDim" || pts.values().all(|v| v.trim().parse::<f64>().is_ok()))?;
        }
    }
    need(counts.len() <= 1 && val.all("lvl").count() <= 1)?;
    need(flat || cats.iter().all(|c| c.all("lvl").count() <= 1))?;
    need(!flat || cats.len() == 1)?;
    let count = counts.into_iter().next();

    let layout = s.get("layoutPr");
    let has = |t: &str| layout.and_then(|l| l.get(t));
    need(has("subtotals").is_none() || kind == "waterfall")?;
    need(has("statistics").is_none() || kind == "box_whisker")?;
    need(has("parentLabelLayout").is_none() || kind == "treemap")?;
    let bins = matches!(kind, "histogram" | "pareto");
    need(!bins || has("binning").is_some() != has("aggregation").is_some())?;
    need(bins || (has("binning").is_none() && has("aggregation").is_none()))?;
    need(has("aggregation").is_none() || !cats.is_empty())?;
    if let Some(t) = has("subtotals") {
        let mut seen = HashSet::new();
        for i in t.all("idx") {
            let i: usize = i.num("val").ok_or(Error::VerifyFailed)?;
            need(seen.insert(i) && count.is_none_or(|n| i < n))?;
        }
    }
    if let Some(b) = has("binning") {
        need(matches!(b.attr("intervalClosed"), None | Some("l" | "r")))?;
        let ways: Vec<&X> = b.all("binSize").chain(b.all("binCount")).collect();
        need(ways.len() <= 1 && ways.len() == b.kids.len())?;
        for w in ways {
            need(if w.tag == "binSize" {
                w.value().parse::<f64>().is_ok_and(|x| x > 0.0)
            } else {
                w.value().parse::<u32>().is_ok_and(|n| n > 0)
            })?;
        }
        let end = |k: &str| match b.attr(k) {
            None | Some("auto") => Ok(None),
            Some(v) => v
                .trim()
                .parse::<f64>()
                .map(Some)
                .map_err(|_| Error::VerifyFailed),
        };
        if let (Some(a), Some(b)) = (end("underflow")?, end("overflow")?) {
            need(a < b)?;
        }
    }
    if let Some(q) = has("statistics") {
        need(matches!(
            q.attr("quartileMethod"),
            None | Some("inclusive" | "exclusive")
        ))?;
    }
    if let Some(d) = s.get("dataLabels") {
        need(matches!(
            d.attr("pos"),
            None | Some("bestFit" | "b" | "ctr" | "inBase" | "inEnd" | "l" | "outEnd" | "r" | "t")
        ))?;
    }
    let mut spots = HashSet::new();
    for p in s.all("dataPt") {
        need(p.num::<u32>("idx").is_some_and(|i| spots.insert(i)))?;
    }
    Ok(())
}

// ---------- 请求 ----------

pub(crate) struct SeriesAsk<'a> {
    /// 系列名或 `#几`。
    pub name: String,
    pub color: Option<&'a str>,
    pub rename: Option<&'a str>,
    pub boxes: Option<&'a BoxLook>,
}

#[derive(Clone, Default)]
pub(crate) struct LabelAsk {
    pub name: Option<String>,
    pub show: Option<Vec<String>>,
    /// 参数里的写法；空的是恢复默认。
    pub pos: Option<String>,
    pub format: Option<String>,
}

/// 要了哪几样。
#[derive(Default)]
pub(crate) struct Asked<'a> {
    pub title: Option<&'a str>,
    pub legend: Option<&'a str>,
    /// (`category` / `value` / `secondary`, 标题, 数字格式)。
    pub axes: Vec<(&'a str, Option<&'a str>, Option<&'a str>)>,
    pub series: Vec<SeriesAsk<'a>>,
    pub labels: Vec<LabelAsk>,
    /// 系列自己的标签没写的字段照整张图的；不然系列写了就只照自己的。
    pub merge: bool,
    pub subtotals: Option<&'a [u32]>,
    pub binning: Option<&'a Binning>,
}

impl<'a> Asked<'a> {
    fn request(
        axes: Option<&'a Axes>,
        sets: &'a [SeriesSet],
        labels: Option<&'a Labels>,
    ) -> Asked<'a> {
        let name = |s: &SeriesSet| match (s.index, &s.name) {
            (Some(i), _) => format!("\0{i}"),
            (_, n) => n.clone().unwrap_or_default(),
        };
        // `excel_chart` 没写 `show` 是显示值，位置写空等于没写。
        let label = |l: &Labels, name: Option<String>| LabelAsk {
            name,
            show: Some(l.show.clone().unwrap_or_else(|| vec!["value".into()])),
            pos: l.position.clone().filter(|p| !p.trim().is_empty()),
            format: l.number_format.clone(),
        };
        let mut out = Asked::default();
        if let Some(a) = axes {
            for (w, set) in [
                ("category", &a.category),
                ("value", &a.value),
                ("secondary", &a.secondary),
            ] {
                if let Some(s) = set {
                    out.axes
                        .push((w, s.title.as_deref(), s.number_format.as_deref()));
                }
            }
        }
        out.labels.extend(labels.map(|l| label(l, None)));
        for s in sets {
            if s.color.is_some() || s.rename.is_some() || s.box_whisker.is_some() {
                out.series.push(SeriesAsk {
                    name: name(s),
                    color: s.color.as_deref(),
                    rename: s.rename.as_deref(),
                    boxes: s.box_whisker.as_ref(),
                });
            }
            if let Some(l) = &s.data_labels {
                out.labels.push(label(l, Some(name(s))));
            }
        }
        out
    }
}

impl<'a> From<&'a AddChart> for Asked<'a> {
    fn from(a: &'a AddChart) -> Self {
        Asked {
            title: a.title.as_deref(),
            legend: a.legend.as_deref(),
            subtotals: a.subtotals.as_deref(),
            binning: a.binning.as_ref(),
            ..Asked::request(a.axes.as_ref(), &a.series, a.data_labels.as_ref())
        }
    }
}

impl<'a> From<&'a EditChart> for Asked<'a> {
    fn from(a: &'a EditChart) -> Self {
        Asked {
            title: a.title.as_deref(),
            legend: a.legend.as_deref(),
            subtotals: a.subtotals.as_deref(),
            binning: a.binning.as_ref(),
            ..Asked::request(a.axes.as_ref(), &a.series, a.data_labels.as_ref())
        }
    }
}

/// 编号选择器以内含 XML 禁用字符的串传递，避免和字面名称 #1 混淆。
/// 点名的是第几个：一模一样的、不分大小写的都只认唯一一个，再认 `#几`。
pub(super) fn pick(names: &[String], want: &str) -> Result<usize> {
    let want = want.trim();
    if let Some(index) = want.strip_prefix('\0') {
        return index
            .parse::<usize>()
            .ok()
            .filter(|i| (1..=names.len()).contains(i))
            .map(|i| i - 1)
            .ok_or(Error::VerifyFailed);
    }
    for same in [
        &(|n: &str| n == want) as &dyn Fn(&str) -> bool,
        &|n: &str| n.to_lowercase() == want.to_lowercase(),
    ] {
        let hits: Vec<usize> = (0..names.len())
            .filter(|&k| !want.is_empty() && same(names[k].trim()))
            .collect();
        match hits.as_slice() {
            [] => {}
            [one] => return Ok(*one),
            _ => return fail(),
        }
    }
    want.strip_prefix('#')
        .and_then(|n| n.trim().parse::<usize>().ok())
        .filter(|n| (1..=names.len()).contains(n))
        .map(|n| n - 1)
        .ok_or(Error::VerifyFailed)
}

fn name_of(s: &X) -> String {
    s.at(&["tx", "txData", "v"])
        .map_or(String::new(), |v| v.text.clone())
}

/// 每个系列的标签要什么。
fn labels_asked(asked: &Asked<'_>, names: &[String]) -> Result<HashMap<usize, LabelAsk>> {
    let mut out = HashMap::new();
    let whole = asked.labels.iter().find(|l| l.name.is_none());
    if let Some(w) = whole {
        out.extend((0..names.len()).map(|k| (k, w.clone())));
    }
    for l in &asked.labels {
        let Some(name) = &l.name else { continue };
        let k = pick(names, name)?;
        let mut mine = l.clone();
        if let (true, Some(w)) = (asked.merge, whole) {
            mine.show = mine.show.or(w.show.clone());
            mine.pos = mine.pos.or(w.pos.clone());
            mine.format = mine.format.or(w.format.clone());
        }
        out.insert(k, mine);
    }
    Ok(out)
}

/// 标题写的字：`rich`，或 `txData` 和（写了的话）`txPr` 里的那一遍，两处要一样。
fn title_of(holder: &X) -> Result<Option<String>> {
    let Some(t) = holder.get("title") else {
        return Ok(None);
    };
    let paras = |x: &X| -> String {
        x.all("a:p")
            .map(|p| {
                let mut ts = vec![];
                p.every("a:t", &mut ts);
                ts.iter().map(|t| t.text.as_str()).collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    if let Some(r) = t.at(&["tx", "rich"]) {
        return Ok(Some(paras(r)));
    }
    let said = t.at(&["tx", "txData", "v"]).map(|v| v.text.clone());
    if let (Some(said), Some(p)) = (&said, t.get("txPr")) {
        let again = paras(p);
        need(again.is_empty() || again == *said)?;
    }
    Ok(Some(said.unwrap_or_default()))
}

fn axis_named<'a>(root: &'a X, want: &str) -> Option<&'a X> {
    let axes: Vec<&X> = root.at(&["chart", "plotArea"])?.all("axis").collect();
    if want == "category" {
        return axes.into_iter().find(|a| a.get("catScaling").is_some());
    }
    let line = series(root)
        .into_iter()
        .find(|s| s.attr("layoutId") == Some("paretoLine"))
        .and_then(|s| s.get("axisId"))
        .map(X::value);
    axes.into_iter()
        .filter(|a| a.get("valScaling").is_some())
        .find(|a| (line.is_some() && a.attr("id") == line) == (want == "secondary"))
}

fn text_ok(holder: &X, want: Option<&str>) -> Result<()> {
    let Some(want) = want.map(str::trim) else {
        return Ok(());
    };
    let got = title_of(holder)?;
    need(match want {
        "" => got.is_none(),
        w => got.as_deref() == Some(w),
    })
}

fn format_ok(holder: &X, want: Option<&str>) -> Result<()> {
    let Some(want) = want.map(str::trim) else {
        return Ok(());
    };
    let got = holder.get("numFmt");
    need(match want {
        "" => got.is_none_or(|n| n.on("sourceLinked")),
        w => got.is_some_and(|n| n.attr("formatCode") == Some(w) && !n.on("sourceLinked")),
    })
}

/// 要的都写上了。
fn granted(root: &X, asked: &Asked<'_>, names: &[String]) -> Result<()> {
    let chart = root.get("chart").ok_or(Error::VerifyFailed)?;
    text_ok(chart, asked.title)?;
    if let Some(l) = asked.legend {
        let want = match l.trim() {
            "right" => Some("r"),
            "left" => Some("l"),
            "top" => Some("t"),
            "bottom" => Some("b"),
            "none" => None,
            _ => return fail(),
        };
        need(chart.get("legend").map(|x| x.attr("pos").unwrap_or("r")) == want)?;
    }
    for (which, title, format) in &asked.axes {
        if title.is_none() && format.is_none() {
            continue;
        }
        let a = axis_named(root, which.trim()).ok_or(Error::VerifyFailed)?;
        text_ok(a, *title)?;
        format_ok(a, *format)?;
    }
    let sers = shown(root);
    need(sers.len() == names.len())?;
    for s in &asked.series {
        let x = sers[pick(names, &s.name)?];
        if let Some(n) = s.rename {
            need(name_of(x) == n.trim())?;
        }
        if let Some(c) = s.color {
            if matches!(x.attr("layoutId"), Some("treemap" | "sunburst" | "funnel"))
                && let Some(tx) = x.at(&["dataLabels", "txPr"])
            {
                let rgb = x
                    .at(&["spPr", "a:solidFill", "a:srgbClr"])
                    .and_then(|n| u32::from_str_radix(n.value(), 16).ok())
                    .unwrap_or(0);
                let light =
                    (rgb >> 16) * 299 + ((rgb >> 8) & 255) * 587 + (rgb & 255) * 114 > 170000;
                let expected = if light { "404040" } else { "FFFFFF" };
                for p in tx.all("a:p") {
                    for fill in [
                        p.at(&["a:pPr", "a:defRPr", "a:solidFill"]),
                        p.at(&["a:endParaRPr", "a:solidFill"]),
                    ]
                    .into_iter()
                    .flatten()
                    {
                        need(fill.get("a:srgbClr").is_some_and(|v| v.value() == expected))?;
                    }
                }
            }
            let got = x.at(&["spPr", "a:solidFill"]).and_then(|f| f.kids.first());
            need(match c.trim() {
                "" => got.is_none(),
                c => got.is_some_and(|g| {
                    let v = g.attr("val").unwrap_or("");
                    let theme = match c {
                        "text1" => "tx1",
                        "text2" => "tx2",
                        c => c,
                    };
                    match g.tag.as_str() {
                        "a:schemeClr" => v == theme && g.kids.is_empty(),
                        _ => v.eq_ignore_ascii_case(c.trim_start_matches('#')),
                    }
                }),
            })?;
        }
        if let Some(b) = s.boxes {
            let see = x.at(&["layoutPr", "visibility"]);
            for (key, want) in [
                ("meanLine", b.mean_line),
                ("meanMarker", b.mean_marker),
                ("nonoutliers", b.inner_points),
                ("outliers", b.outliers),
            ] {
                need(want.is_none_or(|w| see.is_some_and(|v| v.on(key)) == w))?;
            }
            if let Some(q) = b.quartile.as_deref().map(str::trim) {
                let got = x.at(&["layoutPr", "statistics"]);
                need(got.and_then(|s| s.attr("quartileMethod")) == Some(q))?;
            }
        }
    }
    for (k, l) in labels_asked(asked, names)? {
        let got = sers[k].get("dataLabels");
        if l.show.as_ref().is_some_and(Vec::is_empty) {
            need(got.is_none())?;
            continue;
        }
        let got = got.ok_or(Error::VerifyFailed)?;
        if let Some(show) = &l.show {
            let see = got.get("visibility").ok_or(Error::VerifyFailed)?;
            for (word, key) in [
                ("value", "value"),
                ("category", "categoryName"),
                ("series_name", "seriesName"),
            ] {
                need(see.on(key) == show.iter().any(|s| s.trim() == word))?;
            }
        }
        if let Some(p) = l.pos.as_deref().map(str::trim) {
            need(got.attr("pos") == (!p.is_empty()).then_some("outEnd"))?;
        }
        format_ok(got, l.format.as_deref())?;
    }
    let first = sers.first().and_then(|s| s.get("layoutPr"));
    if let Some(want) = asked.subtotals {
        let mut got: Vec<u32> = first.and_then(|l| l.get("subtotals")).map_or(vec![], |t| {
            t.all("idx").filter_map(|i| i.num("val")).collect()
        });
        let mut want: Vec<u32> = want.iter().map(|i| i.wrapping_sub(1)).collect();
        got.sort_unstable();
        want.sort_unstable();
        need(got == want)?;
    }
    if let Some(b) = asked.binning {
        let got = first
            .and_then(|l| l.get("binning"))
            .ok_or(Error::VerifyFailed)?;
        let way = |tag: &str| got.get(tag).and_then(|w| w.value().parse::<f64>().ok());
        need(b.size.is_none_or(|x| way("binSize") == Some(x)))?;
        need(
            b.count
                .is_none_or(|n| way("binCount") == Some(f64::from(n))),
        )?;
        need(b.auto != Some(true) || got.kids.is_empty())?;
        if let Some(c) = &b.closed {
            let left = got.attr("intervalClosed") == Some("l");
            need(left == (c.trim() == "left"))?;
        }
        for (key, want) in [("underflow", &b.underflow), ("overflow", &b.overflow)] {
            need(match want {
                Some(Bound::At(x)) => got.num::<f64>(key) == Some(*x),
                Some(Bound::Word(_)) => got.attr(key) == Some("auto"),
                None => b.auto != Some(true) || got.attr(key).is_none(),
            })?;
        }
    }
    Ok(())
}

/// 字的属性里写明了颜色。
fn inked(x: &X) -> bool {
    x.get("a:solidFill").is_some_and(|f| f.kids.len() == 1)
}

/// 新写的标签：压在色块上的几种写明颜色（跟着样式部件是深灰字，看不清）。
fn labels_readable(s: &X) -> bool {
    let on_block = matches!(s.attr("layoutId"), Some("sunburst" | "treemap" | "funnel"));
    let Some(d) = s.get("dataLabels").filter(|_| on_block) else {
        return true;
    };
    d.at(&["txPr", "a:p"]).is_some_and(|p| {
        p.at(&["a:pPr", "a:defRPr"]).is_some_and(inked) && p.get("a:endParaRPr").is_some_and(inked)
    })
}

/// 新建的图：写了字号的字都写了颜色（只写字号，PowerPoint 画成红的）；标签看得清；树状图的大类名也压在块上。
fn readable(root: &X) -> Result<()> {
    for tag in ["a:defRPr", "a:rPr", "a:endParaRPr"] {
        let mut all = vec![];
        root.every(tag, &mut all);
        need(all.iter().all(|r| r.attr("sz").is_none() || inked(r)))?;
    }
    let all = shown(root);
    need(all.iter().all(|s| labels_readable(s)))?;
    need(all.iter().all(|s| {
        s.attr("layoutId") != Some("treemap")
            || s.at(&["layoutPr", "parentLabelLayout"])
                .is_some_and(|l| l.attr("val") == Some("overlapping"))
    }))
}

// ---------- 没点名的没动 ----------

/// 去掉点名要改的几样；两边都这样去一遍，剩下的要一模一样。`lone` 是只有一边有的（整个是这次加上、去掉的）。
fn strip_title(holder: &mut X, lone: bool) {
    if lone {
        holder.drop("title");
        return;
    }
    if let Some(t) = holder.get_mut("title") {
        let fixed = t.at(&["tx", "rich"]).map(|r| {
            let mut r = r.clone();
            r.drop("a:p");
            r
        });
        t.drop("tx");
        t.kids.extend(fixed);
        if let Some(p) = t.get_mut("txPr") {
            p.drop("a:p");
        }
    }
}

const FILLS: &[&str] = &[
    "a:solidFill",
    "a:gradFill",
    "a:pattFill",
    "a:blipFill",
    "a:grpFill",
    "a:noFill",
];

fn strip_series(x: &mut X, asked: Option<&SeriesAsk<'_>>, label: Option<&LabelAsk>, lone: bool) {
    if let Some(a) = asked {
        if a.rename.is_some() {
            x.drop("tx");
        }
        if a.color.is_some()
            && matches!(x.attr("layoutId"), Some("treemap" | "sunburst" | "funnel"))
            && let Some(tx) = x.get_mut("dataLabels").and_then(|d| d.get_mut("txPr"))
        {
            for para in tx.kids.iter_mut().filter(|p| p.tag == "a:p") {
                for prop in &mut para.kids {
                    if prop.tag == "a:pPr" {
                        if let Some(r) = prop.get_mut("a:defRPr") {
                            r.drop("a:solidFill")
                        }
                    } else if prop.tag == "a:endParaRPr" {
                        prop.drop("a:solidFill")
                    }
                }
            }
        }
        if a.color.is_some()
            && let Some(sp) = x.get_mut("spPr")
        {
            sp.kids.retain(|k| !FILLS.contains(&k.tag.as_str()));
        }
        if let (Some(b), Some(l)) = (a.boxes, x.get_mut("layoutPr")) {
            let keys: Vec<&str> = [
                ("meanLine", b.mean_line),
                ("meanMarker", b.mean_marker),
                ("nonoutliers", b.inner_points),
                ("outliers", b.outliers),
            ]
            .iter()
            .filter(|(_, v)| v.is_some())
            .map(|(k, _)| *k)
            .collect();
            if let Some(v) = l.get_mut("visibility") {
                for k in keys {
                    v.drop_attr(k);
                }
            }
            if b.quartile.is_some()
                && let Some(s) = l.get_mut("statistics")
            {
                s.drop_attr("quartileMethod");
            }
        }
    }
    if let Some(l) = label {
        if lone || l.show.as_ref().is_some_and(Vec::is_empty) {
            x.drop("dataLabels");
        } else if let Some(d) = x.get_mut("dataLabels") {
            if l.show.is_some() {
                d.drop("visibility");
            }
            if l.pos.is_some() {
                d.drop_attr("pos");
            }
            if l.format.is_some() {
                d.drop("numFmt");
            }
        }
    }
}

fn strip_layout(x: &mut X, asked: &Asked<'_>) {
    let Some(l) = x.get_mut("layoutPr") else {
        return;
    };
    if asked.subtotals.is_some() {
        l.drop("subtotals");
    }
    if let (Some(b), Some(x)) = (asked.binning, l.get_mut("binning")) {
        let reset = b.auto == Some(true);
        if b.size.is_some() || b.count.is_some() || reset {
            x.kids.clear();
        }
        if b.closed.is_some() {
            x.drop_attr("intervalClosed");
        }
        if b.underflow.is_some() || reset {
            x.drop_attr("underflow");
        }
        if b.overflow.is_some() || reset {
            x.drop_attr("overflow");
        }
    }
}

/// 空壳（改色时撑出来的 `spPr` 这类）去掉，元素之间的空白不算。
fn tidy(x: &mut X) {
    if !x.kids.is_empty() && x.text.trim().is_empty() {
        x.text.clear();
    }
    x.kids.iter_mut().for_each(tidy);
    x.kids.retain(|k| {
        !(matches!(
            k.tag.as_str(),
            "spPr" | "layoutPr" | "visibility" | "statistics"
        ) && k.kids.is_empty()
            && k.attrs.is_empty())
    });
}

/// 换过数据的维度只留壳。
fn strip_dims(d: &mut X) {
    for k in &mut d.kids {
        if matches!(k.tag.as_str(), "numDim" | "strDim") {
            k.kids.clear();
        }
    }
    d.drop("strDim");
}

/// 下级留空不继承；上级变了就从它下面重新开始。
pub(super) fn category_keys(lines: impl Iterator<Item = Vec<String>>) -> Result<Vec<String>> {
    let mut prior = Vec::<String>::new();
    let mut bytes = crate::chart::MAX_CACHE_BYTES;
    let mut keys = vec![];
    for mut line in lines {
        let leaf = line.len().saturating_sub(1);
        for (level, item) in line.iter_mut().take(leaf).enumerate() {
            if !item.is_empty() && prior.get(level) != Some(item) {
                break;
            }
            if let Some(value) = prior.get(level) {
                item.clone_from(value);
            }
        }
        let Some(left) = bytes.checked_sub(line.iter().map(|v| v.len() + 1).sum::<usize>()) else {
            return fail();
        };
        bytes = left;
        keys.push(line.join("\0"));
        prior = line;
    }
    Ok(keys)
}

/// 每个点从上级到下级的名字，第几次出现；没有分类的是空的。
fn paths(data: &X) -> Option<Result<Vec<String>>> {
    let c = data.get("strDim")?;
    let mut levels = c.all("lvl").map(points).collect::<Option<Vec<_>>>()?;
    levels.reverse();
    let n = levels.first()?.0;
    if levels.iter().any(|l| l.0 != n) {
        return None;
    }
    Some(category_keys((0..n).map(|i| {
        levels
            .iter()
            .map(|(_, p)| p.get(&i).cloned().unwrap_or_default())
            .collect()
    })))
}

fn nth(names: &[String], i: usize) -> Option<(String, usize)> {
    let me = names.get(i)?;
    Some((me.clone(), names[..i].iter().filter(|n| *n == me).count()))
}

/// 把按编号记的点（单独的颜色、标签、小计）换成「哪个分类的第几次出现」；`live` 里没有的去掉。
fn by_name(s: &mut X, names: &[String], live: &[String]) -> Result<()> {
    let known: HashSet<(String, usize)> = (0..live.len()).filter_map(|i| nth(live, i)).collect();
    let rename = |x: &mut X, key: &str| -> Result<bool> {
        let i = x.num::<usize>(key).ok_or(Error::VerifyFailed)?;
        let at = nth(names, i).ok_or(Error::VerifyFailed)?;
        x.drop_attr(key);
        x.attrs.push((key.into(), format!("{}#{}", at.0, at.1)));
        Ok(known.contains(&at))
    };
    let mut kept = vec![];
    for mut k in std::mem::take(&mut s.kids) {
        match k.tag.as_str() {
            "dataPt" => {
                if rename(&mut k, "idx")? {
                    kept.push(k);
                }
            }
            "dataLabels" => {
                let mut inner = vec![];
                for mut l in std::mem::take(&mut k.kids) {
                    if !matches!(l.tag.as_str(), "dataLabel" | "dataLabelHidden")
                        || rename(&mut l, "idx")?
                    {
                        inner.push(l);
                    }
                }
                k.kids = inner;
                kept.push(k);
            }
            "layoutPr" => {
                if let Some(t) = k.get_mut("subtotals") {
                    for i in &mut t.kids {
                        // 小计丢了等于改了图的意思，不许。
                        need(rename(i, "val")?)?;
                    }
                }
                kept.push(k);
            }
            _ => kept.push(k),
        }
    }
    s.kids = kept;
    Ok(())
}

/// 换了数据：新的每个系列照原来的第几个；原来每个点的分类（Excel 写的图没有缓存，由调用方从格子读）。
pub(super) struct Renewed<'a> {
    pub names: Option<&'a HashMap<String, String>>,
    pub from: Vec<Option<usize>>,
    pub paths: Option<Vec<String>>,
}

/// 独立推算 PowerPoint 另存丢失的字色；给旧树补预期颜色，再做全树比较。
fn expect_ink(n: &mut X, block: Option<&str>) -> Result<()> {
    let block = if n.tag == "series"
        && matches!(n.attr("layoutId"), Some("sunburst" | "treemap" | "funnel"))
    {
        let rgb = n
            .at(&["spPr", "a:solidFill", "a:srgbClr"])
            .and_then(|c| u32::from_str_radix(c.value(), 16).ok())
            .unwrap_or(0);
        let light = (rgb >> 16) * 299 + ((rgb >> 8) & 255) * 587 + (rgb & 255) * 114 > 170000;
        Some(if light { "404040" } else { "FFFFFF" })
    } else {
        block
    };
    if matches!(n.tag.as_str(), "a:defRPr" | "a:endParaRPr" | "a:rPr")
        && n.attr("sz").is_some()
        && n.kids.iter().all(|c| !FILLS.contains(&c.tag.as_str()))
    {
        let color=match block{
            Some(v)=>format!(r#"<a:srgbClr val="{v}"/>"#),
            None=>r#"<a:schemeClr val="tx1"><a:lumMod val="65000"/><a:lumOff val="35000"/></a:schemeClr>"#.into()
        };
        let fill = tree(&format!(
            r#"<a:solidFill xmlns:a="{DRAWING}">{color}</a:solidFill>"#
        ))
        .ok_or(Error::VerifyFailed)?;
        n.kids.insert(
            usize::from(n.kids.first().is_some_and(|c| c.tag == "a:ln")),
            fill,
        );
        return Ok(());
    }
    for c in &mut n.kids {
        if n.tag != "series" || c.tag == "dataLabels" {
            expect_ink(c, block)?
        }
    }
    Ok(())
}

/// 没点名的一样没动。
fn kept(before: &X, after: &X, asked: &Asked<'_>, renewed: Option<&Renewed<'_>>) -> Result<()> {
    let mut fixed;
    let before = if before.at(&["chartData", "externalData"]).is_some() {
        fixed = before.clone();
        expect_ink(&mut fixed, None)?;
        &fixed
    } else {
        before
    };
    let (mut a, mut b) = (before.clone(), after.clone());
    let lone = |x: Option<&X>, y: Option<&X>, tag: &str| {
        x.and_then(|x| x.get(tag)).is_some() != y.and_then(|y| y.get(tag)).is_some()
    };
    // 整张图的标题、图例。
    let (ca, cb) = (before.get("chart"), after.get("chart"));
    for x in [&mut a, &mut b] {
        let c = x.get_mut("chart").ok_or(Error::VerifyFailed)?;
        if asked.title.is_some() {
            strip_title(c, lone(ca, cb, "title"));
        }
        if asked.legend.is_some() {
            if lone(ca, cb, "legend") {
                c.drop("legend");
            } else if let Some(l) = c.get_mut("legend") {
                l.drop_attr("pos");
            }
        }
    }
    for (which, title, format) in &asked.axes {
        let id = |r: &X| axis_named(r, which.trim()).and_then(|x| x.attr("id").map(String::from));
        let (ia, ib) = (id(before), id(after));
        need(ia == ib)?;
        let only = lone(
            axis_named(before, which.trim()),
            axis_named(after, which.trim()),
            "title",
        );
        for x in [&mut a, &mut b] {
            let area = x
                .get_mut("chart")
                .and_then(|c| c.get_mut("plotArea"))
                .ok_or(Error::VerifyFailed)?;
            for ax in area.kids.iter_mut().filter(|k| k.tag == "axis") {
                if ax.attr("id").map(String::from) != ia {
                    continue;
                }
                if title.is_some() {
                    strip_title(ax, only);
                }
                if format.is_some() {
                    ax.drop("numFmt");
                }
            }
        }
    }

    // 系列逐个比；剩下的（隐藏的、累计线）整个比。
    let (sa, sb) = (shown(before), shown(after));
    let names: Vec<String> = match renewed {
        // 点名照改完以后的名字；改了名的照请求反推不出，按先后。
        Some(_) => sb.iter().map(|s| name_of(s)).collect(),
        None => sa.iter().map(|s| name_of(s)).collect(),
    };
    let from: Vec<Option<usize>> = match renewed {
        Some(r) => r.from.clone(),
        None => (0..sa.len()).map(Some).collect(),
    };
    need(from.len() == sb.len())?;
    let labels = labels_asked(asked, &names)?;
    let mut asks: HashMap<usize, &SeriesAsk<'_>> = HashMap::new();
    for s in &asked.series {
        asks.insert(pick(&names, &s.name)?, s);
    }
    for (k, o) in from.iter().enumerate() {
        let Some(o) = o else { continue };
        let (x, y) = (*sa.get(*o).ok_or(Error::VerifyFailed)?, sb[k]);
        let one = x.get("dataLabels").is_some() != y.get("dataLabels").is_some();
        need(!one || labels_readable(y))?;
        let (dx, dy) = (data_of(before, x), data_of(after, y));
        let (dx, dy) = (
            dx.ok_or(Error::VerifyFailed)?,
            dy.ok_or(Error::VerifyFailed)?,
        );
        let (mut x, mut y) = (x.clone(), y.clone());
        if let Some(r) = renewed {
            let old = match &r.paths {
                Some(p) => Some(p.clone()),
                None => paths(dx).transpose()?,
            };

            let new = paths(dy).transpose()?;
            if old.is_none() || new.is_none() {
                let pinned = |s: &X| {
                    s.get("dataPt").is_some()
                        || s.get("dataLabels").is_some_and(|d| {
                            d.kids
                                .iter()
                                .any(|l| matches!(l.tag.as_str(), "dataLabel" | "dataLabelHidden"))
                        })
                };
                need(
                    asked.subtotals.is_some() || x.at(&["layoutPr", "subtotals", "idx"]).is_none(),
                )?;
                need(!pinned(&x) || dx.get("strDim").is_none() && dy.get("strDim").is_none())?;
            }
            if let (Some(old), Some(new)) = (old, new) {
                if asked.subtotals.is_some() {
                    strip_layout(&mut x, asked);
                    strip_layout(&mut y, asked);
                }
                by_name(&mut x, &old, &new)?;
                by_name(&mut y, &new, &new)?;
            }
            x.drop("tx");
            y.drop("tx");
        }
        for s in [&mut x, &mut y] {
            strip_series(s, asks.get(&k).copied(), labels.get(&k), one);
            strip_layout(s, asked);
            tidy(s);
        }
        need(x == y)?;
        let (mut dx, mut dy) = (dx.clone(), dy.clone());
        if renewed.is_some() {
            strip_dims(&mut dx);
            strip_dims(&mut dy);
        }
        tidy(&mut dx);
        tidy(&mut dy);
        need(dx == dy)?;
    }
    // 隐藏的系列：样子不动；和看得见的共用分类格子的，分类缓存跟着换，值不许变。
    fn hidden(root: &X) -> Vec<&X> {
        series(root)
            .into_iter()
            .filter(|s| s.on("hidden") || s.attr("layoutId") == Some("paretoLine"))
            .collect()
    }
    let old_hidden = hidden(before);
    let new_hidden = hidden(after);
    need(old_hidden == new_hidden)?;
    fn visible(root: &X) -> Option<&X> {
        shown(root)
            .first()
            .and_then(|s| data_of(root, s))
            .and_then(|d| d.get("strDim"))
    }
    let old_cat = visible(before);
    for (s, t) in old_hidden.into_iter().zip(new_hidden) {
        let (a, b) = (data_of(before, s), data_of(after, t));
        let formula = |x: &X| {
            x.get("f").map(|f| {
                let raw = f.text.trim();
                let area = renewed
                    .and_then(|r| r.names)
                    .and_then(|names| names.get(&raw.to_lowercase()));
                super::charts::canon(area.map_or(raw, String::as_str))
            })
        };
        if renewed.is_some()
            && let (Some(dx), Some(dy)) = (a, b)
            && let Some(cat) = dx.get("strDim")
            && formula(cat).is_some()
            && formula(cat) == old_cat.and_then(formula)
        {
            let mut expected = dx.clone();
            let live = visible(after).ok_or(Error::VerifyFailed)?;
            need(formula(live) == formula(cat))?;
            let target = expected.get_mut("strDim").ok_or(Error::VerifyFailed)?;
            target.kids = live
                .kids
                .iter()
                .filter(|k| matches!(k.tag.as_str(), "f" | "lvl"))
                .cloned()
                .collect();
            target.kids.extend(
                cat.kids
                    .iter()
                    .filter(|k| k.tag != "f" && k.tag != "lvl")
                    .cloned(),
            );
            need(expected == *dy)?;
        } else {
            need(a == b)?;
        }
    }
    // 别的（底子、坐标轴、扩展）。
    for x in [&mut a, &mut b] {
        x.get_mut("chartData")
            .ok_or(Error::VerifyFailed)?
            .drop("data");
        x.get_mut("chart")
            .and_then(|c| c.get_mut("plotArea"))
            .and_then(|c| c.get_mut("plotAreaRegion"))
            .ok_or(Error::VerifyFailed)?
            .drop("series");
        tidy(x);
    }
    need(a == b)
}

// ---------- 入口 ----------

/// 只改样子：要的都写上了，没点名的（数据、引用、缓存也算）一样没动。
pub(crate) fn edited(before: &str, after: &str, asked: &Asked<'_>) -> Result<()> {
    let a = tree(before).ok_or(Error::VerifyFailed)?;
    let b = tree(after).ok_or(Error::VerifyFailed)?;
    let names: Vec<String> = shown(&a).iter().map(|s| name_of(s)).collect();
    granted(&b, asked, &names)?;
    kept(&a, &b, asked, None)
}

/// 新建的一张：图型对，要的都写上了。
pub(crate) fn created(xml: &str, kind: &str, asked: &Asked<'_>) -> Result<()> {
    check(xml, None, kind, asked, None)
}

/// 只换数据（内嵌工作簿的图）：系列按名字对，图的样子、点的设置、小计没有跑掉。
pub(crate) fn renewed(
    before: &str,
    after: &str,
    workbook: Option<&[u8]>,
    subtotals: Option<&[u32]>,
) -> Result<()> {
    let a = tree(before).ok_or(Error::VerifyFailed)?;
    let b = tree(after).ok_or(Error::VerifyFailed)?;
    let names = |x: &X| shown(x).iter().map(|s| name_of(s)).collect::<Vec<_>>();
    let from = match kind(&a) {
        Some("box_whisker") => same_names(&names(&a), &names(&b), false),
        _ => vec![Some(0)],
    };
    let paths = match (first_cats(before)?, workbook) {
        (Some((r, rows, false)), Some(bytes)) => {
            Some(super::chart_part::old_categories(bytes, &r, rows)?)
        }
        _ => None,
    };
    let asked = Asked {
        subtotals,
        ..Asked::default()
    };
    if subtotals.is_some() {
        granted(&b, &asked, &names(&b))?;
    }
    kept(
        &a,
        &b,
        &asked,
        Some(&Renewed {
            from,
            paths,
            names: None,
        }),
    )
}

/// 名字一样的对上（重名的个数一样时照先后）；两边各剩一个的当改名。
pub(super) fn same_names(old: &[String], new: &[String], loose: bool) -> Vec<Option<usize>> {
    let key = |n: &String| {
        let n = n.trim();
        if loose {
            n.to_lowercase()
        } else {
            n.to_string()
        }
    };
    let (old, new): (Vec<_>, Vec<_>) = (
        old.iter().map(key).collect(),
        new.iter().map(key).collect::<Vec<_>>(),
    );
    let spots = |all: &[String], n: &String| -> Vec<usize> {
        (0..all.len()).filter(|&i| all[i] == *n).collect()
    };
    let mut out: Vec<Option<usize>> = new
        .iter()
        .enumerate()
        .map(|(k, n)| {
            let (a, b) = (spots(&old, n), spots(&new, n));
            (a.len() == b.len()).then(|| a[b.iter().position(|x| *x == k).unwrap_or(0)])
        })
        .collect();
    let left: Vec<usize> = (0..old.len())
        .filter(|i| !out.contains(&Some(*i)))
        .collect();
    let fresh: Vec<usize> = (0..new.len()).filter(|k| out[*k].is_none()).collect();
    if let ([a], [b]) = (left.as_slice(), fresh.as_slice()) {
        out[*b] = Some(*a);
    }
    out
}

/// `excel_chart` 的一张图（新建、原位整换、修改）该是什么样。
pub(super) fn check(
    after: &str,
    before: Option<&str>,
    want_kind: &str,
    asked: &Asked<'_>,
    data: Option<&Renewed<'_>>,
) -> Result<()> {
    let new = tree(after).ok_or(Error::VerifyFailed)?;
    if before.is_none_or(|b| sound(b).is_ok()) {
        sound(after)?;
    }
    need(kind(&new) == Some(want_kind))?;
    match before {
        None => {
            let names: Vec<String> = shown(&new).iter().map(|s| name_of(s)).collect();
            granted(&new, &unnamed(asked, &names)?, &names)?;
            readable(&new)?;
            // 没要标题就不能有。
            let title = asked.title.map(str::trim).filter(|t| !t.is_empty());
            need(title.is_some() || new.at(&["chart", "title"]).is_none())
        }
        Some(b) => {
            let old = tree(b).ok_or(Error::VerifyFailed)?;
            let names: Vec<String> = match data {
                Some(_) => shown(&new).iter().map(|s| name_of(s)).collect(),
                None => shown(&old).iter().map(|s| name_of(s)).collect(),
            };
            let asked = unnamed(asked, &names)?;
            granted(&new, &asked, &names)?;
            kept(&old, &new, &asked, data)
        }
    }
}

/// 改了名的系列，写完的图上叫新名字：把点名换成编号，免得按旧名找不到。`names` 是图上读到的。
fn unnamed<'a>(asked: &Asked<'a>, names: &[String]) -> Result<Asked<'a>> {
    let find = |want: &str| -> Result<String> {
        if let Ok(k) = pick(names, want) {
            return Ok(format!("\0{}", k + 1));
        }
        // 请求里点的是旧名：找改成了的那个新名字。
        let new = asked
            .series
            .iter()
            .find(|s| s.name.trim() == want.trim())
            .and_then(|s| s.rename)
            .ok_or(Error::VerifyFailed)?;
        Ok(format!("\0{}", pick(names, new)? + 1))
    };
    Ok(Asked {
        title: asked.title,
        legend: asked.legend,
        axes: asked.axes.clone(),
        series: asked
            .series
            .iter()
            .map(|s| {
                Ok(SeriesAsk {
                    name: find(&s.name)?,
                    color: s.color,
                    rename: s.rename,
                    boxes: s.boxes,
                })
            })
            .collect::<Result<_>>()?,
        labels: asked
            .labels
            .iter()
            .map(|l| {
                Ok(LabelAsk {
                    name: l.name.as_deref().map(find).transpose()?,
                    ..l.clone()
                })
            })
            .collect::<Result<_>>()?,
        merge: asked.merge,
        subtotals: asked.subtotals,
        binning: asked.binning,
    })
}

/// 看得见的系列的 (名字的引用, 分类的引用, 值的引用) 和图型、标题，给没点名的图比新旧用，也给引用比预期用。
pub(super) type Refs = (Option<String>, Option<String>, Option<String>);

pub(super) fn summary(xml: &str) -> Result<(String, Option<String>, Vec<Refs>)> {
    let root = tree(xml).ok_or(Error::VerifyFailed)?;
    let chart = root.get("chart").ok_or(Error::VerifyFailed)?;
    let refs = shown(&root)
        .into_iter()
        .map(|s| {
            let data = data_of(&root, s);
            let f = |tag: &str| data.and_then(|d| d.at(&[tag, "f"])).map(|f| f.text.clone());
            (
                s.at(&["tx", "txData", "f"]).map(|f| f.text.clone()),
                f("strDim"),
                f("numDim"),
            )
        })
        .collect();
    Ok((
        kind(&root).unwrap_or("other").to_string(),
        title_of(chart)?,
        refs,
    ))
}

/// 系列名。
pub(super) fn names(xml: &str) -> Result<Vec<String>> {
    let root = tree(xml).ok_or(Error::VerifyFailed)?;
    Ok(shown(&root).iter().map(|s| name_of(s)).collect())
}

/// 看得见的每个系列缓存的值。
pub(super) fn cached(xml: &str) -> Result<Vec<Vec<Option<f64>>>> {
    let root = tree(xml).ok_or(Error::VerifyFailed)?;
    shown(&root)
        .into_iter()
        .map(|s| {
            let lvl = data_of(&root, s)
                .and_then(|d| d.at(&["numDim", "lvl"]))
                .ok_or(Error::VerifyFailed)?;
            let (n, pts) = points(lvl).ok_or(Error::VerifyFailed)?;
            Ok((0..n)
                .map(|i| pts.get(&i).and_then(|v| v.trim().parse().ok()))
                .collect())
        })
        .collect()
}

/// 看得见的每个系列缓存的分类，从上级到下级连起来。
pub(super) fn cached_paths(xml: &str) -> Result<Vec<Option<Vec<String>>>> {
    let root = tree(xml).ok_or(Error::VerifyFailed)?;
    shown(&root)
        .into_iter()
        .map(|s| data_of(&root, s).and_then(paths).transpose())
        .collect()
}

/// 第一个系列的分类：(引用, 是不是横着数, 有没有缓存)。
pub(super) fn first_cats(xml: &str) -> Result<Option<(String, bool, bool)>> {
    let root = tree(xml).ok_or(Error::VerifyFailed)?;
    Ok(shown(&root)
        .first()
        .and_then(|s| data_of(&root, s))
        .and_then(|d| d.get("strDim"))
        .and_then(|d| {
            let f = d.get("f")?;
            Some((
                f.text.clone(),
                f.attr("dir") == Some("row"),
                d.get("lvl").is_some(),
            ))
        }))
}

#[test]
fn oversized_level() {
    let root = X {
        attrs: vec![("ptCount".into(), "200001".into())],
        ..X::default()
    };
    assert!(points(&root).is_none());
}

#[test]
fn wrong_level_order() {
    let xml = r#"<c:data xmlns:c="http://schemas.microsoft.com/office/drawing/2014/chartex"><c:strDim type="cat">
      <c:lvl ptCount="2"><c:pt idx="0">C</c:pt><c:pt idx="1">B / C</c:pt></c:lvl>
      <c:lvl ptCount="2"><c:pt idx="0">A / B</c:pt><c:pt idx="1">A</c:pt></c:lvl>
    </c:strDim></c:data>"#;
    let a = paths(&tree(xml).unwrap()).unwrap().unwrap();
    assert_ne!(a[0], a[1]);
}

#[test]
fn carried_cache() {
    let data=tree(r#"<c:data xmlns:c="http://schemas.microsoft.com/office/drawing/2014/chartex"><c:strDim type="cat"><c:lvl ptCount="2"><c:pt idx="1">其他</c:pt></c:lvl><c:lvl ptCount="2"><c:pt idx="0">北</c:pt></c:lvl></c:strDim></c:data>"#).unwrap();
    assert_eq!(paths(&data).unwrap().unwrap()[1], "北\0其他");
}

#[test]
fn expanded_paths_fail_closed() {
    let xml = format!(
        r#"<c:chartSpace xmlns:c="{CX}">
    <c:chartData><c:data id="0"><c:strDim type="cat">
        <c:lvl ptCount="2000"><c:pt idx="1">错</c:pt></c:lvl>
        <c:lvl ptCount="2000"><c:pt idx="0">{}</c:pt></c:lvl>
    </c:strDim></c:data></c:chartData>
    <c:chart><c:plotArea><c:plotAreaRegion><c:series><c:dataId val="0"/></c:series></c:plotAreaRegion></c:plotArea></c:chart>
    </c:chartSpace>"#,
        "x".repeat(20000)
    );
    assert_eq!(
        cached_paths(&xml.replace("2000\"", "2\"")).unwrap()[0]
            .as_ref()
            .unwrap()
            .len(),
        2
    );
    assert!(cached_paths(&xml).is_err());
}

#[test]
fn decoded_cache_limit() {
    let series = r#"<c:series><c:dataId val="0"/></c:series>"#;
    let xml = format!(
        r#"<c:chartSpace xmlns:c="{CX}">
        <c:chartData><c:data id="0"><c:strDim type="cat">
        <c:lvl ptCount="1"><c:pt idx="0">{}</c:pt></c:lvl>
        </c:strDim></c:data></c:chartData>
        <c:chart><c:plotArea><c:plotAreaRegion>{}</c:plotAreaRegion></c:plotArea></c:chart>
        </c:chartSpace>"#,
        "&amp;".repeat(8192),
        series.repeat(4096)
    );
    assert!(tree(&xml).is_some());
    assert!(tree(&xml.replace("</c:pt>", "错</c:pt>")).is_none());
}
