//! 图表的独立核对。自己解包、自己解析 drawing 和 chart 部件，预期自己从请求算，不调用 `chart` 模块和
//! `edit::ooxml` 的函数。
//!
//! - [`charts`]：`excel_chart` 写出后，calamine 重读新旧两份，格子一格不变；每张表上的东西（图、图片、形状）
//!   的个数、先后、锚点，删组合里的图时剩下的组合，每张改过、新建的图（类型、系列、样子，`chart_doc`）照请求
//!   算出来对得上；没点名的部件逐字节一样。
//! - [`follows`]：`excel_edit` 增删行列后，所有图的 `f` 引用按行列去向换算（加在末尾的扩进去，数据透视图不扩）、
//!   表上的锚点按行列去向挪。

use super::chart_doc::{self, Expect, flat};
use super::chart_ex;
use super::fail;
use super::pkg::{Rel, Zip, owner_of, rels_name};
use super::{Contents, Workbook, check_contents, worksheet};
use crate::addr::{col_name, parse_cell};
use crate::chart::{AddChart, ChartRequest, DEFAULT_COLS, DEFAULT_ROWS, EditChart, EditMode};
use crate::error::{Error, Result};
use crate::{Cancel, Open};
use calamine::{Reader, SheetType};
use quick_xml::events::Event;
use std::collections::{HashMap, HashSet};
use std::io::Cursor;

// ---------- 小解析 ----------

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct N {
    pub(super) tag: String,
    pub(super) attrs: Vec<(String, String)>,
    pub(super) kids: Vec<N>,
    pub(super) text: String,
}

fn local(name: &str) -> String {
    name.rsplit(':').next().unwrap_or(name).to_string()
}

fn node(
    e: &quick_xml::events::BytesStart,
    resolver: &quick_xml::name::NamespaceResolver,
    chart: bool,
) -> N {
    use quick_xml::name::ResolveResult;
    let qualified = |name: &str, ns: ResolveResult<'_>| match ns {
        ResolveResult::Bound(uri) => format!("{name}{{{}}}", uri.0),
        ResolveResult::Unbound => format!("{name}{{}}"),
        ResolveResult::Unknown(prefix) => format!("{name}{{?{prefix}}}"),
    };
    let (ns, tag) = resolver.resolve_element(e.name());
    let tag = tag.as_ref();
    // 只把图表模型里相应 URI 的元素认成图表名称。扩展元素保留 URI，参与原样核对。
    let drawing = matches!(
        tag,
        "bodyPr"
            | "lstStyle"
            | "p"
            | "pPr"
            | "r"
            | "rPr"
            | "t"
            | "defRPr"
            | "endParaRPr"
            | "latin"
            | "ea"
            | "cs"
            | "ln"
            | "noFill"
            | "solidFill"
            | "gradFill"
            | "blipFill"
            | "pattFill"
            | "grpFill"
            | "srgbClr"
            | "schemeClr"
            | "lumMod"
            | "lumOff"
            | "xfrm"
            | "custGeom"
            | "prstGeom"
            | "effectLst"
            | "effectDag"
            | "scene3d"
            | "sp3d"
            | "prstDash"
            | "custDash"
            | "round"
            | "bevel"
            | "miter"
            | "headEnd"
            | "tailEnd"
    );
    let extension = tag == "fullRef"
        || tag == "datalabelsRange"
        || (tag.starts_with("filtered") && tag.ends_with("Series"));
    let tag = if chart
        && matches!(&ns, ResolveResult::Bound(uri) if uri.0 == "http://schemas.microsoft.com/office/drawing/2012/chart")
        && tag == "ser"
    {
        "filteredSer".into()
    } else if !chart
        || match &ns {
            ResolveResult::Bound(uri)
                if uri.0 == "http://schemas.openxmlformats.org/drawingml/2006/chart" =>
            {
                !drawing && !extension
            }
            ResolveResult::Bound(uri)
                if uri.0 == "http://schemas.openxmlformats.org/drawingml/2006/main" =>
            {
                drawing
            }
            ResolveResult::Bound(uri)
                if uri.0 == "http://schemas.microsoft.com/office/drawing/2012/chart" =>
            {
                extension || tag == "f"
            }
            _ => false,
        }
    {
        tag.to_string()
    } else {
        qualified(tag, ns)
    };

    N {
        attrs: e
            .attributes()
            .flatten()
            .filter(|a| !AsRef::<str>::as_ref(&a.key).starts_with("xmlns"))
            .map(|a| {
                let v = quick_xml::escape::unescape(&a.value)
                    .map_or_else(|_| a.value.to_string(), |c| c.into_owned());
                let (ns, key) = resolver.resolve_attribute(a.key);
                let key = if chart && !matches!(ns, ResolveResult::Unbound) {
                    qualified(key.as_ref(), ns)
                } else {
                    local(a.key.as_ref())
                };
                if tag == "Choice" && key == "Requires" {
                    let bindings = v
                        .split_whitespace()
                        .map(|prefix| {
                            match resolver
                                .resolve_element(quick_xml::name::QName(&format!("{prefix}:chart")))
                                .0
                            {
                                ResolveResult::Bound(uri) => uri.0.to_string(),
                                _ => String::new(),
                            }
                        })
                        .collect::<Vec<_>>();
                    return (key, bindings.join(" "));
                }
                (key, v)
            })
            .collect(),
        tag,
        ..N::default()
    }
}

pub(super) fn dom(xml: &str) -> Option<N> {
    let mut r = quick_xml::reader::NsReader::from_str(xml);
    let mut stack: Vec<N> = vec![];
    let mut chart = false;
    loop {
        match r.read_event().ok()? {
            Event::Start(e) => {
                if stack.is_empty() {
                    chart = e.local_name().as_ref() == "chartSpace"
                        && matches!(r.resolver().resolve_element(e.name()).0,
                            quick_xml::name::ResolveResult::Bound(uri) if uri.0 == "http://schemas.openxmlformats.org/drawingml/2006/chart");
                }
                stack.push(node(&e, r.resolver(), chart));
            }
            Event::Empty(e) => {
                let n = node(&e, r.resolver(), chart);
                match stack.last_mut() {
                    Some(p) => p.kids.push(n),
                    None => return Some(n),
                }
            }
            // 字先按原样（转义着）连起来，元素结束时一起反转义。
            Event::Text(t) => {
                if let Some(p) = stack.last_mut() {
                    p.text.push_str(&t);
                }
            }
            Event::GeneralRef(r) => {
                if let Some(p) = stack.last_mut() {
                    p.text.push('&');
                    p.text.push_str(&r);
                    p.text.push(';');
                }
            }
            Event::CData(t) => {
                if let Some(p) = stack.last_mut() {
                    p.text
                        .push_str(&t.replace('&', "&amp;").replace('<', "&lt;"));
                }
            }
            Event::End(_) => {
                let mut n = stack.pop()?;
                if n.text.contains('&') {
                    n.text = quick_xml::escape::unescape(&n.text)
                        .map_or_else(|_| n.text.clone(), |c| c.into_owned());
                }
                match stack.last_mut() {
                    Some(p) => p.kids.push(n),
                    None => return Some(n),
                }
            }
            Event::Eof => return None,
            _ => {}
        }
    }
}

impl N {
    pub(super) fn get(&self, tag: &str) -> Option<&N> {
        self.kids.iter().find(|k| k.tag == tag)
    }

    pub(super) fn at(&self, path: &[&str]) -> Option<&N> {
        path.iter().try_fold(self, |n, t| n.get(t))
    }

    pub(super) fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    pub(super) fn every<'a>(&'a self, tag: &str, out: &mut Vec<&'a N>) {
        for k in &self.kids {
            if k.tag == tag {
                out.push(k);
            }
            k.every(tag, out);
        }
    }

    /// 所有后代的字连起来。
    pub(super) fn all_text(&self) -> String {
        let mut s = self.text.clone();
        for k in &self.kids {
            s.push_str(&k.all_text());
        }
        s
    }
}

/// 除了引用（`f`）里的字，两棵树一样（`docs/design.md` §9：增删行列、改表名只动引用，系列的颜色、
/// 缓存、轴这些一字不变）。
pub(super) fn same_but_refs(a: &N, b: &N) -> bool {
    a.tag == b.tag
        && a.attrs == b.attrs
        && (a.tag == "f" || a.text == b.text)
        && a.kids.len() == b.kids.len()
        && a.kids.iter().zip(&b.kids).all(|(x, y)| same_but_refs(x, y))
}

// ---------- 表上的东西和图 ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct P {
    pub(super) col: u32,
    pub(super) col_off: i64,
    pub(super) row: u32,
    pub(super) row_off: i64,
}

pub(super) fn p_of(n: Option<&N>) -> Option<P> {
    let n = n?;
    let v = |t: &str| n.get(t).map(|x| x.text.trim().to_string());
    Some(P {
        col: v("col")?.parse().ok()?,
        col_off: v("colOff")?.parse().ok()?,
        row: v("row")?.parse().ok()?,
        row_off: v("rowOff")?.parse().ok()?,
    })
}

/// 一个锚点：种类、editAs、两端。
#[derive(Debug, Clone, PartialEq)]
struct Anchor {
    tag: String,
    edit_as: Option<String>,
    from: Option<P>,
    to: Option<P>,
}

fn anchors_in(n: &N, out: &mut Vec<Anchor>) {
    if n.tag.ends_with("Anchor") {
        out.push(Anchor {
            tag: n.tag.clone(),
            edit_as: n.attr("editAs").map(String::from),
            from: p_of(n.get("from")),
            to: p_of(n.get("to")),
        });
    } else {
        for k in &n.kids {
            anchors_in(k, out);
        }
    }
}

/// 一个系列统一写法后的 (名字, 分类, 值) 引用。
pub(super) type Refs = (Option<String>, Option<String>, Option<String>);

#[derive(Debug, Clone, PartialEq)]
struct Doc {
    kind: String,
    title: Option<String>,
    /// (名字、分类、值) 的引用，写法统一过。
    series: Vec<Refs>,
}

/// 表上的一个东西（`wsDr` 的一个子元素）。
#[derive(Debug, Clone)]
pub(super) struct Obj {
    anchors: Vec<Anchor>,
    /// 里面的每张图：chart 部件（新式图表前面加 `ex:`）、在不在组合（`grpSp`）里，照先后。
    charts: Vec<(String, bool)>,
    /// 每张图是东西里第几个带图的 `graphicFrame`（照 `chart_ids` 的先后数）。
    ords: Vec<usize>,
    pub(super) tree: N,
}

fn version_change(chart: &str, kind: &str, old: &Zip<'_>) -> Result<bool> {
    let (was, _, _) = chart_ex::summary(&text_at(old, chart)?)?;
    Ok((was == "funnel") != (kind == "funnel"))
}

fn set_version(node: &mut N, rid: &str, kind: &str) {
    if node.tag == "Choice"
        && node
            .at(&["graphicFrame", "graphic", "graphicData", "chart"])
            .and_then(|c| c.attr("id"))
            == Some(rid)
    {
        let version = if kind == "funnel" { "10/21" } else { "9/8" };
        for (key, value) in &mut node.attrs {
            if key == "Requires" {
                *value =
                    format!("http://schemas.microsoft.com/office/drawing/2015/{version}/chartex");
            }
        }
    }
    for child in &mut node.kids {
        if child.tag != "Fallback" {
            set_version(child, rid, kind);
        }
    }
}

impl Obj {
    /// Choice 的 Requires 是前缀列表，按解析时记下的绑定核对版本。
    fn version(&self, index: usize, kind: &str) -> Result<()> {
        let mut ids = vec![];
        chart_ids(&self.tree, false, &mut ids);
        let ord = *self.ords.get(index).ok_or(Error::VerifyFailed)?;
        let (rid, _) = ids.get(ord).ok_or(Error::VerifyFailed)?;
        let mut choices = vec![];
        self.tree.every("Choice", &mut choices);
        let choice = choices
            .into_iter()
            .find(|n| {
                n.at(&["graphicFrame", "graphic", "graphicData", "chart"])
                    .and_then(|c| c.attr("id"))
                    == Some(rid.as_str())
            })
            .ok_or(Error::VerifyFailed)?;
        let version = if kind == "funnel" { "10/21" } else { "9/8" };
        let uri = format!("http://schemas.microsoft.com/office/drawing/2015/{version}/chartex");
        if choice.attr("Requires") != Some(uri.as_str()) {
            return fail();
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub(super) struct Sheet {
    pub(super) name: String,
    pub(super) kind: String,
    pub(super) part: Option<String>,
    pub(super) drawing: Option<String>,
    pub(super) objs: Vec<Obj>,
}

/// `表!$A$1:$B$2` 统一成小写表名、不带 `$` 的大写区域，单格不写成区域。
pub(super) fn canon(r: &str) -> String {
    let r = r.trim();
    let (sheet, range) = match r.rsplit_once('!') {
        Some((s, x)) => (s, x),
        None => ("", r),
    };
    let sheet = match sheet.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        Some(q) => q.replace("''", "'"),
        None => sheet.to_string(),
    };
    let range = range.replace('$', "").to_uppercase();
    let range = match range.split_once(':') {
        Some((a, b)) if a == b => a.to_string(),
        _ => range,
    };
    format!("{}!{range}", sheet.to_lowercase())
}

fn doc_of(xml: &str, ex: bool) -> Result<Doc> {
    if ex {
        let (kind, title, refs) = chart_ex::summary(xml)?;
        let canon = |r: Option<String>| r.map(|r| canon(&r));
        return Ok(Doc {
            kind,
            title,
            series: refs
                .into_iter()
                .map(|(n, c, v)| (canon(n), canon(c), canon(v)))
                .collect(),
        });
    }
    let root = dom(xml).ok_or(Error::VerifyFailed)?;
    let chart = root.get("chart").ok_or(Error::VerifyFailed)?;
    let plot_area = chart.get("plotArea").ok_or(Error::VerifyFailed)?;
    let mut kinds = vec![];
    let mut series = vec![];
    for p in &plot_area.kids {
        let dir = p.at(&["barDir"]).and_then(|d| d.attr("val"));
        let kind = match (p.tag.as_str(), dir) {
            ("barChart", Some("bar")) => "bar",
            ("barChart", _) => "column",
            ("lineChart", _) => "line",
            ("pieChart", _) => "pie",
            ("areaChart", _) => "area",
            ("scatterChart", _) => "scatter",
            (t, _) if t.ends_with("Chart") => "other",
            _ => continue,
        };
        kinds.push(kind);
        for s in p.kids.iter().filter(|k| k.tag == "ser") {
            let f = |n: Option<&N>| {
                let n = n?;
                ["numRef", "strRef", "multiLvlStrRef"]
                    .iter()
                    .find_map(|r| n.at(&[r, "f"]))
                    .map(|f| canon(&f.text))
            };
            series.push((
                s.at(&["tx", "strRef", "f"]).map(|f| canon(&f.text)),
                f(s.get("cat").or_else(|| s.get("xVal"))),
                f(s.get("val").or_else(|| s.get("yVal"))),
            ));
        }
    }
    let title = chart.at(&["title", "tx", "rich"]).map(|rich| {
        rich.kids
            .iter()
            .filter(|p| p.tag == "p")
            .map(|p| {
                let mut ts = vec![];
                p.every("t", &mut ts);
                ts.iter().map(|t| t.all_text()).collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    });
    let title = title.or_else(|| {
        chart
            .at(&["title", "tx", "strRef", "f"])
            .map(|f| format!("= {}", f.text))
    });
    Ok(Doc {
        kind: match kinds.as_slice() {
            [one] => one.to_string(),
            _ => "other".into(),
        },
        title,
        series,
    })
}

pub(super) fn sheets_of(z: &Zip<'_>) -> Result<Vec<Sheet>> {
    let wb = z.workbook()?;
    let xml = z.text(&wb)?.ok_or(Error::VerifyFailed)?;
    let root = dom(&xml).ok_or(Error::VerifyFailed)?;
    let rels = z.rels(&wb)?;
    let mut list = vec![];
    root.every("sheet", &mut list);
    let mut out = vec![];
    for s in list {
        let name = s.attr("name").ok_or(Error::VerifyFailed)?.to_string();
        let rel = s.attr("id").and_then(|id| rels.iter().find(|r| r.id == id));
        let (kind, part) = match rel {
            Some(r) => (r.kind.clone(), Some(r.target.clone())),
            None => (String::new(), None),
        };
        let mut sheet = Sheet {
            name,
            kind,
            part: part.clone(),
            drawing: None,
            objs: vec![],
        };
        if let Some(part) = part.filter(|p| z.name(p).is_some()) {
            let drawing = z
                .rels(&part)?
                .into_iter()
                .find(|r| r.kind == "drawing" && z.name(&r.target).is_some());
            if let Some(Rel { target: d, .. }) = drawing {
                let dx = z.text(&d)?.ok_or(Error::VerifyFailed)?;
                let droot = dom(&dx).ok_or(Error::VerifyFailed)?;
                let drels = z.rels(&d)?;
                for k in &droot.kids {
                    let mut anchors = vec![];
                    anchors_in(k, &mut anchors);
                    let mut rids = vec![];
                    chart_ids(k, false, &mut rids);
                    let (charts, ords) = rids
                        .into_iter()
                        .enumerate()
                        .filter_map(|(ord, (id, grouped))| {
                            let r = drels.iter().find(|r| r.id == id)?;
                            let ex = match r.kind.as_str() {
                                "chart" => "",
                                "chartEx" => "ex:",
                                _ => return None,
                            };
                            Some(((format!("{ex}{}", r.target), grouped), ord))
                        })
                        .unzip();
                    sheet.objs.push(Obj {
                        anchors,
                        charts,
                        ords,
                        tree: k.clone(),
                    });
                }
                sheet.drawing = Some(d);
            }
        }
        out.push(sheet);
    }
    Ok(out)
}

/// 每个 `graphicFrame` 里 `chart` 的 `r:id` 和它在不在组合里；`Fallback` 里的是替身，不算。
fn chart_ids(n: &N, grouped: bool, out: &mut Vec<(String, bool)>) {
    for k in &n.kids {
        match k.tag.as_str() {
            "Fallback" => {}
            "grpSp" => chart_ids(k, true, out),
            "graphicFrame" => {
                let mut data = vec![];
                k.every("graphicData", &mut data);
                if let Some(id) = data
                    .iter()
                    .find_map(|g| g.get("chart").and_then(|c| c.attr("id")))
                {
                    out.push((id.to_string(), grouped));
                }
            }
            _ => chart_ids(k, grouped, out),
        }
    }
}

fn doc_at(z: &Zip<'_>, chart: &str) -> Result<Doc> {
    let (ex, part) = match chart.strip_prefix("ex:") {
        Some(p) => (true, p),
        None => (false, chart),
    };
    let xml = z.text(part)?.ok_or(Error::VerifyFailed)?;
    doc_of(&xml, ex)
}

fn part_of(chart: &str) -> &str {
    chart.strip_prefix("ex:").unwrap_or(chart)
}

/// 盖住的格子：[列起, 列止) × [行起, 行止)，从 0 数。
fn rect(a: &Anchor) -> Option<(u32, u32, u32, u32)> {
    let f = a.from?;
    let (c2, r2) = match a.to {
        Some(t) => (
            (t.col + u32::from(t.col_off > 0)).max(f.col + 1),
            (t.row + u32::from(t.row_off > 0)).max(f.row + 1),
        ),
        None => (f.col + 1, f.row + 1),
    };
    Some((f.col, c2, f.row, r2))
}

// ---------- excel_chart ----------

pub(super) fn find_sheet(sheets: &[Sheet], want: &str) -> Result<usize> {
    sheets
        .iter()
        .position(|s| s.name == want)
        .or_else(|| {
            sheets
                .iter()
                .position(|s| s.name.to_lowercase() == want.to_lowercase())
        })
        .ok_or(Error::VerifyFailed)
}

/// 表上的每张图：(第几个东西, 东西里的第几张)，照列出的编号排。
fn charts_on(s: &Sheet) -> Vec<(usize, usize)> {
    s.objs
        .iter()
        .enumerate()
        .flat_map(|(i, o)| (0..o.charts.len()).map(move |k| (i, k)))
        .collect()
}

/// 请求里的表名（空的照规矩补）。`with_charts` 是改、删：只有一张表上有图时可以省略。
fn sheet_for(sheets: &[Sheet], want: &str, with_charts: bool) -> Result<usize> {
    let want = want.trim();
    if !want.is_empty() {
        return find_sheet(sheets, want);
    }
    let pick: Vec<usize> = (0..sheets.len())
        .filter(|&i| {
            if with_charts {
                !charts_on(&sheets[i]).is_empty()
            } else {
                sheets[i].kind == "worksheet"
            }
        })
        .collect();
    match pick.as_slice() {
        [one] => Ok(*one),
        _ => fail(),
    }
}

/// `B12` → (2, 12)。只认 ASCII 的写法（`addr::parse_cell` 会把 `ß` 这类大写成字母）。
fn cell(s: &str) -> Option<(u32, u32)> {
    let s = s.trim();
    s.is_ascii().then(|| parse_cell(s)).flatten()
}

/// 照 data 自己排出系列的引用 (名字, 分类, 值) 和系列名那一格 (表, 列, 行)。
type NameCell = (String, u32, u32);

fn expected_series(
    sheets: &[Sheet],
    home: usize,
    data: &str,
    series_in: Option<&str>,
) -> Result<Vec<(Refs, NameCell)>> {
    let (sheet, range) = match data.trim().rsplit_once('!') {
        Some((s, r)) => {
            let s = s.trim();
            let s = match s.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')) {
                Some(q) => q.replace("''", "'"),
                None => s.to_string(),
            };
            (sheets[find_sheet(sheets, &s)?].name.clone(), r)
        }
        None => (sheets[home].name.clone(), data.trim()),
    };
    let (a, b) = range.split_once(':').ok_or(Error::VerifyFailed)?;
    let (c1, r1) = cell(a).ok_or(Error::VerifyFailed)?;
    let (c2, r2) = cell(b).ok_or(Error::VerifyFailed)?;
    let (c1, c2, r1, r2) = (c1.min(c2), c1.max(c2), r1.min(r2), r1.max(r2));
    let (rows, cols) = (r2 - r1, c2 - c1);
    let (series, pts) = if series_in == Some("rows") {
        (rows, cols)
    } else {
        (cols, rows)
    };
    if series == 0
        || pts == 0
        || series > crate::chart::MAX_SERIES
        || pts > crate::chart::MAX_POINTS
    {
        return fail();
    }
    let name = |c: u32, r: u32| {
        canon(&format!(
            "'{}'!{}{r}",
            sheet.replace('\'', "''"),
            col_name(c)
        ))
    };
    let span = |ca: u32, ra: u32, cb: u32, rb: u32| {
        canon(&format!(
            "'{}'!{}{ra}:{}{rb}",
            sheet.replace('\'', "''"),
            col_name(ca),
            col_name(cb)
        ))
    };
    let mut out = vec![];
    if series_in == Some("rows") {
        for r in r1 + 1..=r2 {
            out.push((
                (
                    Some(name(c1, r)),
                    Some(span(c1 + 1, r1, c2, r1)),
                    Some(span(c1 + 1, r, c2, r)),
                ),
                (sheet.clone(), c1, r),
            ));
        }
    } else {
        for c in c1 + 1..=c2 {
            out.push((
                (
                    Some(name(c, r1)),
                    Some(span(c1, r1 + 1, c1, r2)),
                    Some(span(c, r1 + 1, c, r2)),
                ),
                (sheet.clone(), c, r1),
            ));
        }
    }
    Ok(out)
}

/// 改完以后一张表上的一个东西：锚点和图（预期）。
#[derive(Debug, Clone)]
enum Want {
    /// 原来的东西；`docs` 是改过的图（东西里的第几张 → 预期）；`cut` 是删了里面几张图（不是整个东西）以后的
    /// 样子和删掉的是第几张。
    Old {
        obj: usize,
        docs: HashMap<usize, Shape>,
        cut: Option<(N, Vec<usize>)>,
    },
    New {
        from: P,
        to: P,
        doc: Shape,
    },
}

/// 一张图该是什么样：普通图，或新式图表。
#[derive(Debug, Clone)]
enum Shape {
    Plain(Expect),
    Extended(Box<Ext>),
}

/// 一张新式图表的预期。
#[derive(Debug, Clone)]
struct Ext {
    kind: String,
    ask: Ask,
    data: Option<ExtData>,
    /// 新建或原位整换；不然是改原来那张。
    fresh: bool,
    by_name: bool,
}

#[derive(Debug, Clone)]
enum Ask {
    Add(AddChart),
    Edit(EditChart),
}

#[derive(Default)]
pub(super) struct ChartSheet {
    values: Contents,
    formats: HashMap<(u32, u32), crate::value::NumKind>,
    date1904: bool,
}

/// 一格的字，没有的空着。
fn word(cells: &HashMap<String, ChartSheet>, sheet: &str, r: u32, c: u32) -> Option<String> {
    let at = (sheet.to_string(), c, r);
    Some(name_at(cells, &at)).filter(|t| !t.is_empty())
}

/// 新式图表的数据：每个系列的引用、名字、值，每个点从上级到下级的名字。
#[derive(Debug, Clone)]
struct ExtData {
    refs: Vec<Refs>,
    names: Vec<String>,
    values: Vec<Vec<Option<f64>>>,
    paths: Option<Vec<String>>,
}

/// 照 data 自己排：先看图型定几列分类，后面每列一个系列。
fn ext_data(
    os: &[Sheet],
    home: usize,
    kind: &str,
    data: &str,
    by_rows: bool,
    cells: &HashMap<String, ChartSheet>,
) -> Result<ExtData> {
    let sheet = os[data_sheet(os, home, data)?].name.clone();
    let (_, range) = data.trim().rsplit_once('!').unwrap_or(("", data.trim()));
    let (a, b) = match range.split_once(':') {
        Some((a, b)) => (cell(a), cell(b)),
        None => (cell(range), cell(range)),
    };
    let ((c1, r1), (c2, r2)) = (a.ok_or(Error::VerifyFailed)?, b.ok_or(Error::VerifyFailed)?);
    let (c1, c2, r1, r2) = (c1.min(c2), c1.max(c2), r1.min(r2), r1.max(r2));
    let (width, points) = if by_rows {
        (r2 - r1 + 1, c2 - c1)
    } else {
        (c2 - c1 + 1, r2 - r1)
    };
    if points == 0 || points > crate::chart::MAX_POINTS {
        return fail();
    }
    // (列, 行)：第几列（横着数时第几行）、第几个点（0 是表头）。
    let at = |line: u32, p: u32| {
        if by_rows {
            (c1 + p, r1 + line)
        } else {
            (c1 + line, r1 + p)
        }
    };
    let tab = cells
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(&sheet))
        .ok_or(Error::VerifyFailed)?
        .1;
    let text = |line: u32, p: u32| {
        let (c, r) = at(line, p);
        word(cells, &sheet, r, c)
    };
    let value = |line: u32, p: u32| {
        let (c, r) = at(line, p);
        let at = (r, c);
        let number = match &tab.values.get(&at)?.0 {
            calamine::Data::Float(x) => *x,
            calamine::Data::Int(i) => *i as f64,
            calamine::Data::DateTime(t) => t.as_f64(),
            _ => return None,
        };
        Some(
            if tab.date1904
                && matches!(
                    tab.formats.get(&at),
                    Some(crate::value::NumKind::Date { .. })
                )
            {
                number + crate::OFFSET_1904
            } else {
                number
            },
        )
    };
    let wordy = (1..=points).any(|p| text(0, p).is_some() && value(0, p).is_none());
    let levels = match kind {
        "waterfall" | "funnel" => 1,
        "sunburst" | "treemap" => width - 1,
        "histogram" => 0,
        "pareto" => width - 1,
        "box_whisker" => u32::from(wordy),
        _ => return fail(),
    };
    let one = kind != "box_whisker";
    if width <= levels || (one && width != levels + 1) {
        return fail();
    }
    let span = |l1: u32, p1: u32, l2: u32, p2: u32| {
        let ((ca, ra), (cb, rb)) = (at(l1, p1), at(l2, p2));
        canon(&format!(
            "'{}'!{}{ra}:{}{rb}",
            sheet.replace('\'', "''"),
            col_name(ca),
            col_name(cb)
        ))
    };
    let cats = (levels > 0).then(|| span(0, 1, levels - 1, points));
    let lines: Vec<u32> = (levels..width).collect();
    Ok(ExtData {
        refs: lines
            .iter()
            .map(|&l| {
                (
                    Some(span(l, 0, l, 0)),
                    cats.clone(),
                    Some(span(l, 1, l, points)),
                )
            })
            .collect(),
        names: lines
            .iter()
            .map(|&l| text(l, 0).unwrap_or_default())
            .collect(),
        values: lines
            .iter()
            .map(|&l| (1..=points).map(|p| value(l, p)).collect())
            .collect(),
        paths: (levels > 0)
            .then(|| {
                chart_ex::category_keys((1..=points).map(|p| {
                    (0..levels)
                        .map(|l| text(l, p).unwrap_or_default())
                        .collect()
                }))
            })
            .transpose()?,
    })
}

/// 引用里每个点从上级到下级的名字（Excel 写的图没有缓存，从格子读）。
/// 引用认不出、范围太大的当没有旧分类（`None`），有单点设置时由 `kept` 拦。
fn paths_at(
    cells: &HashMap<String, ChartSheet>,
    reference: &str,
    by_rows: bool,
) -> Option<Result<Vec<String>>> {
    let (sheet, range) = reference.trim().rsplit_once('!')?;
    let sheet = match sheet.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')) {
        Some(q) => q.replace("''", "'"),
        None => sheet.to_string(),
    };
    let (a, b) = range.split_once(':').unwrap_or((range, range));
    let ((c1, r1), (c2, r2)) = (cell(a)?, cell(b)?);
    let rows = r2.checked_sub(r1)?.checked_add(1)?;
    let cols = c2.checked_sub(c1)?.checked_add(1)?;
    if u64::from(rows) * u64::from(cols) > u64::from(crate::chart::MAX_POINTS) * 16 {
        return None;
    }
    let (levels, count) = if by_rows { (rows, cols) } else { (cols, rows) };
    Some(chart_ex::category_keys((0..count).map(|i| {
        (0..levels)
            .map(|l| {
                let (c, r) = if by_rows {
                    (c1 + i, r1 + l)
                } else {
                    (c1 + l, r1 + i)
                };
                word(cells, &sheet, r, c).unwrap_or_default()
            })
            .collect()
    })))
}

impl Ext {
    fn check(
        &self,
        after: &str,
        before: Option<&str>,
        names: &HashMap<String, String>,
        cells: &HashMap<String, ChartSheet>,
    ) -> Result<()> {
        let asked = match &self.ask {
            Ask::Add(a) => chart_ex::Asked::from(a),
            Ask::Edit(e) => chart_ex::Asked::from(e),
        };
        let resolve = |r: &str| -> String {
            names
                .get(&r.trim().to_lowercase())
                .cloned()
                .unwrap_or_else(|| r.to_string())
        };
        // 数据：引用、缓存、名字照请求排出来的。
        if let Some(d) = &self.data {
            let (_, _, refs) = chart_ex::summary(after)?;
            let refs: Vec<Refs> = refs
                .into_iter()
                .map(|(n, c, v)| {
                    let c2 = |r: Option<String>| r.map(|r| canon(&r));
                    (c2(n), c2(c), c2(v))
                })
                .collect();
            let mut expected_names = d.names.clone();
            let mut expected_refs = d.refs.clone();
            for item in &asked.series {
                if let Some(rename) = item.rename {
                    let k = chart_ex::pick(&d.names, &item.name)?;
                    expected_names[k] = rename.trim().to_owned();
                    expected_refs[k].0 = None;
                }
            }
            let same = refs == expected_refs && chart_ex::names(after)? == expected_names;
            let cached = chart_ex::cached(after)?;
            let values = cached.len() == d.values.len()
                && cached.iter().zip(&d.values).all(|(g, w)| {
                    g.len() == w.len()
                        && g.iter().zip(w).all(|(a, b)| match (a, b) {
                            (Some(a), Some(b)) => {
                                a == b || format!("{a:.13e}") == format!("{b:.13e}")
                            }
                            (None, None) => true,
                            _ => false,
                        })
                });
            let paths = match &d.paths {
                None => true,
                Some(want) => chart_ex::cached_paths(after)?
                    .iter()
                    .all(|got| got.as_ref() == Some(want)),
            };
            if !same || !values || !paths {
                return fail();
            }
        }
        if self.fresh {
            return chart_ex::check(after, None, &self.kind, &asked, None);
        }
        let old = before.ok_or(Error::VerifyFailed)?;
        let renewed = match &self.data {
            None => None,
            Some(d) => {
                let was = chart_ex::names(old)?;
                let from = if self.kind != "box_whisker" || self.by_name {
                    chart_ex::same_names(&was, &d.names, true)
                } else {
                    (0..d.names.len())
                        .map(|k| (k < was.len()).then_some(k))
                        .collect()
                };
                let from = if self.kind == "box_whisker" {
                    from
                } else {
                    vec![Some(0)]
                };
                let paths = match chart_ex::first_cats(old)? {
                    Some((r, by_rows, false)) => {
                        paths_at(cells, &resolve(&r), by_rows).transpose()?
                    }
                    _ => None,
                };
                Some(chart_ex::Renewed {
                    from,
                    paths,
                    names: Some(names),
                })
            }
        };
        chart_ex::check(after, Some(old), &self.kind, &asked, renewed.as_ref())
    }
}

/// 锚点里的成员（组合里能放的东西）。
const MEMBERS: &[&str] = &[
    "sp",
    "pic",
    "graphicFrame",
    "grpSp",
    "cxnSp",
    "contentPart",
    "AlternateContent",
];

/// 还有成员（空的组合不算）。
pub(super) fn has_members(n: &N) -> bool {
    n.kids
        .iter()
        .any(|k| MEMBERS.contains(&k.tag.as_str()) && (k.tag != "grpSp" || has_members(k)))
}

/// 去掉第 `gone` 几个带图的 `graphicFrame`（照 `chart_ids` 的先后数）；原来有成员、删完空了的组合一起去掉。
fn pruned(n: &N, gone: &[usize], seen: &mut usize) -> N {
    let mut out = N {
        kids: vec![],
        ..n.clone()
    };
    for k in &n.kids {
        match k.tag.as_str() {
            "Fallback" => out.kids.push(k.clone()),
            // 新式图表：两支兼容写法是一张图，一起去掉。
            "AlternateContent" => {
                let inner = pruned(k, gone, seen);
                let framed = |n: &N| {
                    n.get("Choice")
                        .is_some_and(|c| c.get("graphicFrame").is_some())
                };
                if framed(k) && !framed(&inner) {
                    continue;
                }
                out.kids.push(inner);
            }
            "graphicFrame" => {
                let mut data = vec![];
                k.every("graphicData", &mut data);
                if data
                    .iter()
                    .any(|g| g.get("chart").and_then(|c| c.attr("id")).is_some())
                {
                    let me = *seen;
                    *seen += 1;
                    if gone.contains(&me) {
                        continue;
                    }
                }
                out.kids.push(k.clone());
            }
            "grpSp" => {
                let g = pruned(k, gone, seen);
                if has_members(k) && !has_members(&g) {
                    continue;
                }
                out.kids.push(g);
            }
            _ => out.kids.push(pruned(k, gone, seen)),
        }
    }
    out
}

/// 东西里的锚点（`mc:AlternateContent` 取 `Choice` 里的）。
pub(super) fn anchor_node(n: &N) -> Option<&N> {
    if n.tag == "AlternateContent" {
        n.get("Choice")?
            .kids
            .iter()
            .find(|k| k.tag.ends_with("Anchor"))
    } else {
        Some(n).filter(|n| n.tag.ends_with("Anchor"))
    }
}

/// 系列名那一格的字（calamine 读的原文件）。
fn name_at(cells: &HashMap<String, ChartSheet>, (sheet, c, r): &NameCell) -> String {
    let Some((_, tab)) = cells
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(sheet))
    else {
        return String::new();
    };
    let at = (*r, *c);
    tab.values.get(&at).map_or_else(String::new, |(d, _)| {
        super::chart_part::category_text(d, tab.formats.get(&at), tab.date1904)
    })
}

/// 照 data 排出的 (引用, 系列名)。
fn data_of(
    os: &[Sheet],
    home: usize,
    data: &str,
    series_in: Option<&str>,
    cells: &HashMap<String, ChartSheet>,
) -> Result<Vec<(Refs, String)>> {
    Ok(expected_series(os, home, data, series_in.map(str::trim))?
        .into_iter()
        .map(|(refs, at)| (refs, name_at(cells, &at)))
        .collect())
}

/// 七种新式图表。
fn extended_kind(k: &str) -> bool {
    matches!(
        k,
        "waterfall" | "funnel" | "sunburst" | "treemap" | "histogram" | "pareto" | "box_whisker"
    )
}

/// 把第 `gone` 几张图的外壳换成一个空位，别的照旧：换了一类图时用来比「外面一样」。编号、名字留下来一起比。
fn blanked(n: &N, gone: &[usize], seen: &mut usize) -> N {
    let mut out = N {
        kids: vec![],
        ..n.clone()
    };
    for k in &n.kids {
        if k.tag == "Fallback" {
            out.kids.push(k.clone());
            continue;
        }
        let frame = match k.tag.as_str() {
            "graphicFrame" => Some(k),
            "AlternateContent" => k.at(&["Choice", "graphicFrame"]),
            _ => None,
        };
        let mut data = vec![];
        if let Some(f) = frame {
            f.every("graphicData", &mut data);
        }
        let chart = data
            .iter()
            .any(|g| g.get("chart").and_then(|c| c.attr("id")).is_some());
        if chart {
            let me = *seen;
            *seen += 1;
            if gone.contains(&me) {
                let f = frame.unwrap_or(k);
                out.kids.push(N {
                    tag: "图".into(),
                    kids: ["nvGraphicFramePr", "xfrm"]
                        .iter()
                        .filter_map(|t| f.get(t).cloned())
                        .collect(),
                    ..N::default()
                });
                continue;
            }
        }
        out.kids.push(if chart || k.tag == "graphicFrame" {
            k.clone()
        } else {
            blanked(k, gone, seen)
        });
    }
    out
}

/// 工作簿里 Excel 给新式图表起的隐藏名称：小写的名字 → 它指的格子。
pub(super) fn chart_names(z: &Zip<'_>) -> Result<HashMap<String, String>> {
    let xml = z.text(&z.workbook()?)?.ok_or(Error::VerifyFailed)?;
    let root = dom(&xml).ok_or(Error::VerifyFailed)?;
    let mut all = vec![];
    root.every("definedName", &mut all);
    let mut names = HashMap::new();
    for d in all {
        let Some(n) = d
            .attr("name")
            .map(str::to_lowercase)
            .filter(|n| n.starts_with("_xlchart."))
        else {
            continue;
        };
        if names.insert(n, d.text.trim().to_owned()).is_some() {
            return fail();
        }
    }
    Ok(names)
}

fn text_at(z: &Zip<'_>, chart: &str) -> Result<String> {
    z.text(part_of(chart))?.ok_or(Error::VerifyFailed)
}

/// 一张图的 XML 和解析好的树。
fn tree_at(z: &Zip<'_>, part: &str) -> Result<(String, N)> {
    let xml = z.text(part)?.ok_or(Error::VerifyFailed)?;
    let root = dom(&xml).ok_or(Error::VerifyFailed)?;
    Ok((xml, root))
}

fn data_sheet(sheets: &[Sheet], home: usize, data: &str) -> Result<usize> {
    match data.trim().rsplit_once('!') {
        Some((s, _)) => {
            let s = s.trim();
            let s = match s.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')) {
                Some(q) => q.replace("''", "'"),
                None => s.to_string(),
            };
            find_sheet(sheets, &s)
        }
        None => Ok(home),
    }
}

/// `excel_chart` 写出后的核对。
pub fn charts(before: &[u8], after: &[u8], request: &ChartRequest, open: &Open<'_>) -> Result<()> {
    charts_with(before, after, request, open, &[])
}

pub(crate) fn charts_with(
    before: &[u8],
    after: &[u8],
    request: &ChartRequest,
    open: &Open<'_>,
    modes: &[EditMode],
) -> Result<()> {
    let cancel = open.cancel;
    let max = open.limits.max_part;
    super::pkg::rewritten_parts_sound(before, after, max)?;
    let (old, new) = (Zip::open(before, max)?, Zip::open(after, max)?);
    let (os, ns) = (sheets_of(&old)?, sheets_of(&new)?);
    if os.len() != ns.len()
        || os
            .iter()
            .zip(&ns)
            .any(|(a, b)| a.name != b.name || a.kind != b.kind || a.part != b.part)
    {
        return fail();
    }
    let keep = !request.add.is_empty() || request.edit.iter().any(|e| e.data.is_some());
    let (used_cols, cells) = same_cells(before, after, keep, cancel)?;
    let plan = Expected::of(&os, &old, request, &used_cols, &cells, cancel, modes)?;
    plan.objects_match(&os, &ns, &old, &new, &cells, cancel)?;
    let may_change = plan.parts_match(&os, &ns, &old, &new, cancel)?;
    package_whole(&old, &new, &ns, &may_change, cancel)
}

pub(super) fn check(cancel: Option<&Cancel>) -> Result<()> {
    cancel.map_or(Ok(()), |c| Ok(c.check()?))
}

/// 格子一格不变（calamine 读新旧两份）。交每张工作表用到的最右一列（新图默认放在它右边）；`keep` 时也交原来的
/// 格子（取系列名）。
pub(super) fn same_cells(
    before: &[u8],
    after: &[u8],
    keep: bool,
    cancel: Option<&Cancel>,
) -> Result<(HashMap<String, u32>, HashMap<String, ChartSheet>)> {
    let mut ob = Workbook::new(Cursor::new(before)).map_err(|_| Error::VerifyFailed)?;
    let mut nb = Workbook::new(Cursor::new(after)).map_err(|_| Error::VerifyFailed)?;
    if ob.sheets_metadata() != nb.sheets_metadata() {
        return fail();
    }
    let mut used_cols: HashMap<String, u32> = HashMap::new();
    let mut cells: HashMap<String, ChartSheet> = HashMap::new();
    for s in ob.sheets_metadata().to_vec() {
        check(cancel)?;
        if s.typ != SheetType::WorkSheet {
            continue;
        }
        let a = worksheet(&mut ob, &s.name, cancel)?;
        used_cols.insert(s.name.clone(), a.keys().map(|(_, c)| *c).max().unwrap_or(0));
        if keep {
            let formats = if a.values().any(|(v, _)| {
                matches!(
                    v,
                    calamine::Data::Int(_) | calamine::Data::Float(_) | calamine::Data::DateTime(_)
                )
            }) {
                super::format::chart_formats(before, &s.name)?
            } else {
                HashMap::new()
            };
            cells.insert(
                s.name.clone(),
                ChartSheet {
                    date1904: ob.has_1904_epoch(),
                    values: a.clone(),
                    formats,
                },
            );
        }
        check_contents(a, worksheet(&mut nb, &s.name, cancel)?)?;
    }
    Ok((used_cols, cells))
}

/// 从请求排出的、每张表改完以后的东西。
struct Expected {
    wants: Vec<Vec<Want>>,
    /// 删掉的东西：(第几张表, 第几个)。
    deleted: Vec<(usize, usize)>,
    /// 改过的图的部件（小写）。
    edited_parts: HashSet<String>,
    /// 加了图的表。
    added_on: HashSet<usize>,
    /// 普通图和新式图表互换过的：(第几张表, 原来的部件)。
    rehosted: Vec<(usize, String)>,
}

impl Expected {
    fn of(
        os: &[Sheet],
        old: &Zip<'_>,
        request: &ChartRequest,
        used_cols: &HashMap<String, u32>,
        cells: &HashMap<String, ChartSheet>,
        cancel: Option<&Cancel>,
        modes: &[EditMode],
    ) -> Result<Expected> {
        let mut wants: Vec<Vec<Want>> = os
            .iter()
            .map(|s| {
                (0..s.objs.len())
                    .map(|i| Want::Old {
                        obj: i,
                        docs: HashMap::new(),
                        cut: None,
                    })
                    .collect()
            })
            .collect();
        let mut deleted: Vec<(usize, usize)> = vec![];
        let mut edited_parts: HashSet<String> = HashSet::new();
        let mut rehosted: Vec<(usize, String)> = vec![];
        // 删：每个东西里删掉的是第几张图。
        let mut cuts: Vec<((usize, usize), Vec<usize>)> = vec![];
        for d in &request.delete {
            let i = sheet_for(os, &d.sheet, true)?;
            let (obj, k) = *charts_on(&os[i])
                .get((d.chart as usize).wrapping_sub(1))
                .ok_or(Error::VerifyFailed)?;
            match cuts.iter_mut().find(|(at, _)| *at == (i, obj)) {
                Some((_, ks)) => ks.push(k),
                None => cuts.push(((i, obj), vec![k])),
            }
        }
        for ((i, obj), ks) in cuts {
            let o = &os[i].objs[obj];
            let ords: Vec<usize> = ks.iter().map(|&k| o.ords[k]).collect();
            let left = pruned(&o.tree, &ords, &mut 0);
            deleted.push((i, obj));
            if anchor_node(&left).is_some_and(has_members) {
                if let Want::Old { cut, .. } = &mut wants[i][obj] {
                    *cut = Some((left, ks));
                }
            } else {
                wants[i].retain(|w| !matches!(w, Want::Old { obj: o, .. } if *o == obj));
            }
        }
        for (index, e) in request.edit.iter().enumerate() {
            check(cancel)?;
            let i = sheet_for(os, &e.sheet, true)?;
            let (obj, k) = *charts_on(&os[i])
                .get((e.chart as usize).wrapping_sub(1))
                .ok_or(Error::VerifyFailed)?;
            let chart = os[i].objs[obj].charts[k].0.clone();
            let mode = modes.get(index).copied().unwrap_or_default();
            let old_ex = chart.starts_with("ex:");
            let kind = match (&e.kind, old_ex) {
                (Some(k), _) => k.trim().to_string(),
                (None, true) => doc_at(old, &chart)?.kind,
                (None, false) => String::new(),
            };
            let doc = if extended_kind(&kind) {
                if !old_ex && mode != EditMode::Replace {
                    return fail();
                }
                Shape::Extended(Box::new(Ext {
                    data: match &e.data {
                        Some(d) => Some(ext_data(
                            os,
                            i,
                            &kind,
                            d,
                            e.series_in.as_deref().map(str::trim) == Some("rows"),
                            cells,
                        )?),
                        None => None,
                    },
                    kind,
                    ask: Ask::Edit(e.clone()),
                    fresh: mode == EditMode::Replace,
                    by_name: mode == EditMode::Name,
                }))
            } else {
                let data = match &e.data {
                    Some(d) => Some(data_of(os, i, d, e.series_in.as_deref(), cells)?),
                    None => None,
                };
                if old_ex {
                    // 新式图表换成普通图：没有旧的可比，照新建查。
                    if mode != EditMode::Replace {
                        return fail();
                    }
                    let a = chart_doc::as_add(e)?;
                    Shape::Plain(Expect::add(&a, data.ok_or(Error::VerifyFailed)?)?.replaced())
                } else {
                    let (_, root) = tree_at(old, &chart)?;
                    Shape::Plain(Expect::edit(&chart_doc::full(&root)?, e, data, mode)?)
                }
            };
            if let Shape::Extended(e) = &doc
                && old_ex
                && e.fresh
                && version_change(&chart, &e.kind, old)?
            {
                edited_parts.insert(
                    os[i]
                        .drawing
                        .as_ref()
                        .ok_or(Error::VerifyFailed)?
                        .to_lowercase(),
                );
            }
            // 换了一类图：部件、关系、外壳都是新的，旧的可以跟着去掉。
            if old_ex != matches!(doc, Shape::Extended(_)) {
                rehosted.push((i, part_of(&chart).to_string()));
            }
            edited_parts.insert(part_of(&chart).to_lowercase());
            if let Some(Want::Old { docs, .. }) = wants[i]
                .iter_mut()
                .find(|w| matches!(w, Want::Old { obj: o, .. } if *o == obj))
            {
                docs.insert(k, doc);
            } else {
                return fail();
            }
        }
        let mut taken: HashMap<usize, Vec<(u32, u32, u32, u32)>> = HashMap::new();
        let mut added_on: HashSet<usize> = HashSet::new();
        for a in &request.add {
            check(cancel)?;
            let i = sheet_for(os, &a.sheet, false)?;
            added_on.insert(i);
            let kind = a.kind.trim();
            let doc = if extended_kind(kind) {
                let by_rows = a.series_in.as_deref().map(str::trim) == Some("rows");
                Shape::Extended(Box::new(Ext {
                    kind: kind.to_string(),
                    data: Some(ext_data(os, i, kind, &a.data, by_rows, cells)?),
                    ask: Ask::Add(a.clone()),
                    fresh: true,
                    by_name: false,
                }))
            } else {
                Shape::Plain(Expect::add(
                    a,
                    data_of(os, i, &a.data, a.series_in.as_deref(), cells)?,
                )?)
            };
            let (cols, rows) = a
                .size
                .map_or((DEFAULT_COLS, DEFAULT_ROWS), |s| (s.cols, s.rows));
            let rects = taken.entry(i).or_insert_with(|| {
                os[i]
                    .objs
                    .iter()
                    .filter_map(|o| o.anchors.first().and_then(rect))
                    .collect()
            });
            let (c0, r0) = match a.at.as_deref().map(str::trim).filter(|x| !x.is_empty()) {
                Some(at) => {
                    let (c, r) = cell(at).ok_or(Error::VerifyFailed)?;
                    (c - 1, r - 1)
                }
                None => free_spot(os, i, &a.data, used_cols, rects, (cols, rows))?,
            };
            rects.push((c0, c0 + cols, r0, r0 + rows));
            let p = |col: u32, row: u32| P {
                col,
                col_off: 0,
                row,
                row_off: 0,
            };
            wants[i].push(Want::New {
                from: p(c0, r0),
                to: p(c0 + cols, r0 + rows),
                doc,
            });
        }
        Ok(Expected {
            wants,
            deleted,
            edited_parts,
            added_on,
            rehosted,
        })
    }

    /// 逐张表比：东西的个数、先后、锚点、图。
    fn objects_match(
        &self,
        os: &[Sheet],
        ns: &[Sheet],
        old: &Zip<'_>,
        new: &Zip<'_>,
        cells: &HashMap<String, ChartSheet>,
        cancel: Option<&Cancel>,
    ) -> Result<()> {
        let names = chart_names(old)?;
        for (i, list) in self.wants.iter().enumerate() {
            check(cancel)?;
            let got = &ns[i].objs;
            if got.len() != list.len() {
                return fail();
            }
            for (w, g) in list.iter().zip(got) {
                match w {
                    Want::Old { obj, docs, cut } => {
                        let o = &os[i].objs[*obj];
                        let left: Vec<(usize, &(String, bool))> = o
                            .charts
                            .iter()
                            .enumerate()
                            .filter(|(k, _)| !cut.as_ref().is_some_and(|(_, ks)| ks.contains(k)))
                            .collect();
                        if o.anchors != g.anchors || left.len() != g.charts.len() {
                            return fail();
                        }
                        // 在删过成员的树上只放行换壳、兼容声明的必要改动。
                        let swapped = |k: usize| {
                            docs.get(&k).is_some_and(|d| {
                                matches!(d, Shape::Extended(_)) != o.charts[k].0.starts_with("ex:")
                            })
                        };

                        {
                            let gone: Vec<_> = left
                                .iter()
                                .enumerate()
                                .filter(|(_, (k, _))| swapped(*k))
                                .map(|(j, _)| g.ords[j])
                                .collect();
                            let mut expected = std::borrow::Cow::Borrowed(
                                cut.as_ref().map_or(&o.tree, |(trimmed, _)| trimmed),
                            );
                            for (&k, doc) in docs {
                                if let Shape::Extended(w) = doc
                                    && w.fresh
                                    && !swapped(k)
                                    && version_change(&o.charts[k].0, &w.kind, old)?
                                {
                                    let mut ids = vec![];
                                    chart_ids(&o.tree, false, &mut ids);
                                    let (id, _) = ids
                                        .get(*o.ords.get(k).ok_or(Error::VerifyFailed)?)
                                        .ok_or(Error::VerifyFailed)?;
                                    set_version(expected.to_mut(), id, &w.kind);
                                }
                            }
                            let compare = |tree: &N| {
                                if gone.is_empty() {
                                    flat(tree)
                                } else {
                                    flat(&blanked(tree, &gone, &mut 0))
                                }
                            };
                            if compare(&expected) != compare(&g.tree) {
                                return fail();
                            }
                        }
                        for (position, ((k, (oc, og)), (gc, gg))) in
                            left.into_iter().zip(&g.charts).enumerate()
                        {
                            if og != gg || (oc != gc) != swapped(k) {
                                return fail();
                            }
                            match docs.get(&k) {
                                Some(Shape::Extended(want)) => {
                                    if !gc.starts_with("ex:")
                                        || (swapped(k) && old.name(part_of(gc)).is_some())
                                    {
                                        return fail();
                                    }
                                    if want.fresh {
                                        g.version(position, &want.kind)?;
                                    }
                                    let nx = text_at(new, gc)?;
                                    let ox = match swapped(k) {
                                        true => None,
                                        false => Some(text_at(old, oc)?),
                                    };
                                    want.check(&nx, ox.as_deref(), &names, cells)?;
                                }
                                Some(Shape::Plain(want)) => {
                                    if swapped(k) && old.name(part_of(gc)).is_some() {
                                        return fail();
                                    }
                                    if swapped(k) {
                                        let (nx, nroot) = tree_at(new, gc)?;
                                        want.check(&chart_doc::full(&nroot)?, &nx, None)?;
                                        continue;
                                    }
                                    let (_, mut oroot) = tree_at(old, oc)?;
                                    let (nx, nroot) = tree_at(new, gc)?;
                                    if want.replaced {
                                        want.check(&chart_doc::full(&nroot)?, &nx, None)?;
                                    } else {
                                        want.align_old_axes(&mut oroot, &nroot)?;
                                        want.check(
                                            &chart_doc::full(&nroot)?,
                                            &nx,
                                            Some(&chart_doc::full(&oroot)?),
                                        )?;
                                    }
                                }
                                None => {
                                    if doc_at(new, gc)? != doc_at(old, oc)? {
                                        return fail();
                                    }
                                }
                            }
                        }
                    }
                    Want::New { from, to, doc } => {
                        let [a] = g.anchors.as_slice() else {
                            return fail();
                        };
                        if a.tag != "twoCellAnchor" || a.from != Some(*from) || a.to != Some(*to) {
                            return fail();
                        }
                        let [(gc, false)] = g.charts.as_slice() else {
                            return fail();
                        };
                        let ex = matches!(doc, Shape::Extended(_));
                        if gc.starts_with("ex:") != ex || old.name(part_of(gc)).is_some() {
                            return fail();
                        }
                        match doc {
                            Shape::Extended(want) => {
                                g.version(0, &want.kind)?;
                                want.check(&text_at(new, gc)?, None, &names, cells)?;
                            }
                            Shape::Plain(want) => {
                                let (nx, nroot) = tree_at(new, gc)?;
                                want.check(&chart_doc::full(&nroot)?, &nx, None)?;
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// 部件：没点名的逐字节一样；删掉的只能是删了的图和它独有的部件；新的只能是图、drawing 和关系。
    /// 交可以变的部件（小写），给 `package_whole` 接着查。
    fn parts_match<'z>(
        self,
        os: &[Sheet],
        ns: &[Sheet],
        old: &Zip<'z>,
        new: &Zip<'z>,
        cancel: Option<&Cancel>,
    ) -> Result<HashSet<String>> {
        let Expected {
            wants,
            deleted,
            edited_parts,
            added_on,
            rehosted,
        } = self;
        let mut may_change: HashSet<String> = HashSet::new();
        may_change.insert("[content_types].xml".into());
        may_change.extend(edited_parts);
        let mut obsolete = HashSet::new();
        for (zip, sheets, before) in [(old, os, true), (new, ns, false)] {
            for (part, _) in sheets
                .iter()
                .flat_map(|s| &s.objs)
                .flat_map(|o| &o.charts)
                .filter(|(p, _)| p.starts_with("ex:"))
            {
                check(cancel)?;
                let (_, root) = tree_at(zip, part_of(part))?;
                if root.get("chartData").is_none() {
                    continue;
                }
                let mut formulas = vec![];
                root.every("f", &mut formulas);
                for f in formulas {
                    let name = f.text.trim().to_lowercase();
                    if name.starts_with("_xlchart.") {
                        if before {
                            obsolete.insert(name);
                        } else {
                            obsolete.remove(&name);
                        }
                    }
                }
            }
        }
        if !obsolete.is_empty() {
            let wb = old.workbook()?;
            let mut expected =
                dom(&old.text(&wb)?.ok_or(Error::VerifyFailed)?).ok_or(Error::VerifyFailed)?;
            // 从旧包的其余引用独立判断。定义自身的 name 属性不算使用。
            let mut uses = vec![];
            expected.every("definedName", &mut uses);
            for d in uses {
                let value = d.text.to_lowercase();
                obsolete.retain(|n| !value.contains(n.as_str()));
            }
            for file in &old.names {
                check(cancel)?;
                if obsolete.is_empty() {
                    break;
                }
                let low = file.to_lowercase();
                if low == wb.to_lowercase() || !low.ends_with(".xml") && !low.ends_with(".vml") {
                    continue;
                }
                let Some(content) = new.text(file)? else {
                    continue;
                };
                let decoded = quick_xml::escape::unescape(&content)
                    .map_err(|_| Error::VerifyFailed)?
                    .to_lowercase();
                obsolete.retain(|n| !decoded.contains(n.as_str()));
            }
            if let Some(list) = expected.kids.iter_mut().find(|n| n.tag == "definedNames") {
                list.kids.retain(|n| {
                    !n.attr("name")
                        .is_some_and(|a| obsolete.contains(&a.to_lowercase()))
                });
            }
            let got =
                dom(&new.text(&wb)?.ok_or(Error::VerifyFailed)?).ok_or(Error::VerifyFailed)?;
            if expected != got {
                return fail();
            }
            may_change.insert(wb.to_lowercase());
        }
        let mut may_go: HashSet<String> = HashSet::new();
        let mut queue: Vec<String> = vec![];
        for (i, part) in rehosted {
            let d = os[i].drawing.clone().ok_or(Error::VerifyFailed)?;
            may_change.insert(d.to_lowercase());
            may_change.insert(rels_name(&d).to_lowercase());
            queue.push(part);
        }
        for &(i, obj) in &deleted {
            let d = os[i].drawing.clone().ok_or(Error::VerifyFailed)?;
            may_change.insert(d.to_lowercase());
            may_change.insert(rels_name(&d).to_lowercase());
            // 删掉的东西里用到的关系（图，`Fallback` 里的替身图片这类）指着的部件可以跟着去掉。
            let droot =
                dom(&old.text(&d)?.ok_or(Error::VerifyFailed)?).ok_or(Error::VerifyFailed)?;
            let mut used = HashSet::new();
            values(droot.kids.get(obj).ok_or(Error::VerifyFailed)?, &mut used);
            queue.extend(
                old.rels(&d)?
                    .into_iter()
                    .filter(|r| used.contains(&r.id))
                    .map(|r| r.target),
            );
        }
        // 东西删光了、又没新建的表：整个 drawing 去掉，表 XML 只少了 `<drawing r:id/>`，表的关系里不再有它。
        for (i, list) in wants.iter().enumerate() {
            let gone = list.is_empty()
                && !added_on.contains(&i)
                && deleted.iter().any(|(d, _)| *d == i)
                && os[i].drawing.is_some();
            if !gone {
                if os[i].drawing.is_some() && ns[i].drawing != os[i].drawing {
                    return fail();
                }
                continue;
            }
            let part = os[i].part.clone().ok_or(Error::VerifyFailed)?;
            let d = os[i].drawing.clone().ok_or(Error::VerifyFailed)?;
            if ns[i].drawing.is_some()
                || new.rels(&part)?.iter().any(|r| r.kind == "drawing")
                || strip_drawing(&old.text(&part)?.ok_or(Error::VerifyFailed)?)
                    != new.text(&part)?.ok_or(Error::VerifyFailed)?
            {
                return fail();
            }
            may_change.insert(part.to_lowercase());
            may_change.insert(rels_name(&part).to_lowercase());
            queue.push(d);
        }
        while let Some(p) = queue.pop() {
            if !may_go.insert(p.to_lowercase()) {
                continue;
            }
            may_go.insert(rels_name(&p).to_lowercase());
            queue.extend(old.rels(&p)?.into_iter().map(|r| r.target));
        }
        for &i in &added_on {
            let part = os[i].part.clone().ok_or(Error::VerifyFailed)?;
            may_change.insert(part.to_lowercase());
            may_change.insert(rels_name(&part).to_lowercase());
            if let Some(d) = &os[i].drawing {
                may_change.insert(d.to_lowercase());
                may_change.insert(rels_name(d).to_lowercase());
            } else {
                // 新 drawing：表 XML 只多了一个 <drawing r:id/>，放在 CT_Worksheet 规定的位置。
                let (a, b) = (old.text(&part)?, new.text(&part)?);
                let b = b.ok_or(Error::VerifyFailed)?;
                if strip_drawing(&b) != a.ok_or(Error::VerifyFailed)? || !drawing_in_order(&b) {
                    return fail();
                }
            }
        }
        for name in &old.names {
            check(cancel)?;
            let low = name.to_lowercase();
            match new.name(name) {
                None => {
                    if !may_go.contains(&low) {
                        return fail();
                    }
                }
                Some(_) if may_change.contains(&low) => {}
                Some(_) => {
                    if old.bytes(name)? != new.bytes(name)? {
                        return fail();
                    }
                }
            }
        }
        for name in &new.names {
            let low = name.to_lowercase();
            if old.name(name).is_none()
                && !(low.ends_with(".rels")
                    || low.starts_with("xl/charts/")
                    || low.starts_with("xl/drawings/"))
            {
                return fail();
            }
        }
        Ok(may_change)
    }
}

/// 新图没给位置时放在哪：数据和已有内容右边空一列，从上往下第一处不和别的东西重叠的地方（从 0 数）。
fn free_spot(
    os: &[Sheet],
    i: usize,
    data: &str,
    used_cols: &HashMap<String, u32>,
    rects: &[(u32, u32, u32, u32)],
    (cols, rows): (u32, u32),
) -> Result<(u32, u32)> {
    let d = data_sheet(os, i, data)?;
    let data_end = if d == i {
        let (_, range) = data.trim().rsplit_once('!').unwrap_or(("", data.trim()));
        range
            .split(':')
            .filter_map(cell)
            .map(|(c, _)| c)
            .max()
            .unwrap_or(0)
    } else {
        0
    };
    let used = used_cols.get(&os[i].name).copied().unwrap_or(0);
    let c0 = used.max(data_end) + 2;
    let free = |r: u32| {
        !rects
            .iter()
            .any(|&(a1, a2, b1, b2)| c0 < a2 && a1 < c0 + cols && r < b2 && b1 < r + rows)
    };
    let mut tries: Vec<u32> = rects.iter().map(|x| x.3 + 1).collect();
    tries.push(0);
    tries.sort_unstable();
    let r0 = tries.into_iter().find(|&r| free(r)).unwrap_or(0);
    Ok((c0, r0))
}

const DRAWING_CT: &str = "application/vnd.openxmlformats-officedocument.drawing+xml";
const CHART_CT: &str = "application/vnd.openxmlformats-officedocument.drawingml.chart+xml";

const CHART_EX_CT: &str = "application/vnd.ms-office.chartex+xml";

/// 这次写的新式图表带着样式、配色两个部件，类型都对：少一个 PowerPoint 就打不开整份文件。
fn dressed(
    old: &Zip<'_>,
    new: &Zip<'_>,
    may_change: &HashSet<String>,
    types: &HashMap<String, String>,
    part: &str,
) -> Result<bool> {
    if old.name(part).is_some() || !touched(old, may_change, part) {
        return Ok(true);
    }
    let rels = new.rels(part)?;
    Ok([
        ("chartStyle", "application/vnd.ms-office.chartstyle+xml"),
        (
            "chartColorStyle",
            "application/vnd.ms-office.chartcolorstyle+xml",
        ),
    ]
    .iter()
    .all(|(kind, ct)| {
        rels.iter().any(|r| {
            r.kind == *kind
                && new.name(&r.target).is_some()
                && types.get(&r.target.to_lowercase()).map(String::as_str) == Some(*ct)
        })
    }))
}

/// 一个部件新加的或改过（`may_change` 里）。
fn touched(old: &Zip<'_>, may_change: &HashSet<String>, part: &str) -> bool {
    old.name(part).is_none() || may_change.contains(&part.to_lowercase())
}

/// 改图后的包是不是完整的（只查新加的、改过的部件，原文件里本来就有的毛病不算）：
/// - 内容类型：每个 drawing、chart 部件有 Override（类型对）；删掉的部件没有留下 Override。
/// - drawing 里 `cNvPr id` 不重复。
/// - 关系的目标部件都在；改过的 drawing 的每条关系都有东西用着。
/// - 没有没人指着的 chart 部件。
pub(super) fn package_whole(
    old: &Zip<'_>,
    new: &Zip<'_>,
    ns: &[Sheet],
    may_change: &HashSet<String>,
    cancel: Option<&Cancel>,
) -> Result<()> {
    let check = || cancel.map_or(Ok(()), Cancel::check);
    let (ot, nt) = (overrides(old)?, overrides(new)?);
    let typed = |part: &str, want: Option<&str>| {
        let low = part.to_lowercase();
        let got = nt.get(&low);
        let fine = match want {
            Some(ct) => got.map(String::as_str) == Some(ct),
            None => got.is_some(),
        };
        // 原文件里就这样、又没改动的不算。
        fine || (!touched(old, may_change, part) && ot.get(&low) == got)
    };
    for s in ns {
        check()?;
        let Some(d) = &s.drawing else { continue };
        if !typed(d, Some(DRAWING_CT)) {
            return fail();
        }
        for (c, _) in s.objs.iter().flat_map(|o| &o.charts) {
            let ok = match c.strip_prefix("ex:") {
                Some(p) => typed(p, Some(CHART_EX_CT)) && dressed(old, new, may_change, &nt, p)?,
                None => typed(c, Some(CHART_CT)),
            };
            if !ok {
                return fail();
            }
        }
        if !touched(old, may_change, d) {
            continue;
        }
        let new_root = dom(&new.text(d)?.ok_or(Error::VerifyFailed)?).ok_or(Error::VerifyFailed)?;
        let old_root = match old.text(d)? {
            Some(x) => Some(dom(&x).ok_or(Error::VerifyFailed)?),
            None => None,
        };
        // cNvPr id 不重复（原来就重复的那几个不算）。替身和 `Choice` 里的是同一个东西，不算；
        // Excel 给每个新式图表的替身都写 0。
        fn shown<'a>(n: &'a N, all: &mut Vec<&'a N>) {
            for k in n.kids.iter().filter(|k| k.tag != "Fallback") {
                if k.tag == "cNvPr" {
                    all.push(k);
                }
                shown(k, all);
            }
        }
        let twice = |root: &N| {
            let mut all = vec![];
            shown(root, &mut all);
            let mut seen = HashSet::new();
            all.iter()
                .filter_map(|e| e.attr("id"))
                .filter(|id| !seen.insert(id.to_string()))
                .map(String::from)
                .collect::<HashSet<String>>()
        };
        let was = old_root.as_ref().map(twice).unwrap_or_default();
        if !twice(&new_root).is_subset(&was) {
            return fail();
        }
        // 每条关系都有东西用着（原来就没人用的不算）。
        let mut used = HashSet::new();
        values(&new_root, &mut used);
        let mut used_before = HashSet::new();
        if let Some(r) = &old_root {
            values(r, &mut used_before);
        }
        let idle_before: HashSet<String> = old
            .rels(d)?
            .into_iter()
            .filter(|r| !used_before.contains(&r.id))
            .map(|r| r.id)
            .collect();
        if new
            .rels(d)?
            .iter()
            .any(|r| !used.contains(&r.id) && !idle_before.contains(&r.id))
        {
            return fail();
        }
    }
    // 删掉的部件不留 Override。
    for name in &old.names {
        if new.name(name).is_none() && nt.contains_key(&name.to_lowercase()) {
            return fail();
        }
    }
    // 新加的、改过的关系部件：目标都在（原来就指着不存在的部件的那几条不算）。
    for name in new
        .names
        .iter()
        .filter(|n| n.to_lowercase().ends_with(".rels"))
    {
        check()?;
        if !touched(old, may_change, name) {
            continue;
        }
        let owner = owner_of(name);
        let before: HashSet<String> = old
            .rels(&owner)?
            .into_iter()
            .filter(|r| old.name(&r.target).is_none())
            .map(|r| r.target.to_lowercase())
            .collect();
        for Rel { target, .. } in new.rels(&owner)? {
            if new.name(&target).is_none() && !before.contains(&target.to_lowercase()) {
                return fail();
            }
        }
    }
    // 没人指着的 chart 部件（原来就没人指着的不算）。
    let (od, nd) = (targets(old)?, targets(new)?);
    for name in &new.names {
        let low = name.to_lowercase();
        if !low.starts_with("xl/charts/") || low.contains("/_rels/") || nd.contains(&low) {
            continue;
        }
        if old.name(name).is_none() || od.contains(&low) {
            return fail();
        }
    }
    Ok(())
}

/// 内容类型里的 Override：小写的部件名（不带开头的 `/`）→ 类型。
pub(super) fn overrides(z: &Zip<'_>) -> Result<HashMap<String, String>> {
    let xml = z.text("[Content_Types].xml")?.ok_or(Error::VerifyFailed)?;
    let root = dom(&xml).ok_or(Error::VerifyFailed)?;
    Ok(root
        .kids
        .iter()
        .filter(|k| k.tag == "Override")
        .filter_map(|k| {
            let name = k.attr("PartName")?;
            Some((
                name.trim_start_matches('/').to_lowercase(),
                k.attr("ContentType")?.to_string(),
            ))
        })
        .collect())
}

/// 包里所有关系指着的部件（小写）。
pub(super) fn targets(z: &Zip<'_>) -> Result<HashSet<String>> {
    let mut out = HashSet::new();
    for name in z
        .names
        .iter()
        .filter(|n| n.to_lowercase().ends_with(".rels"))
    {
        out.extend(
            z.rels(&owner_of(name))?
                .into_iter()
                .map(|r| r.target.to_lowercase()),
        );
    }
    Ok(out)
}

/// 元素和它里面所有属性的值。
pub(super) fn values(n: &N, out: &mut HashSet<String>) {
    out.extend(n.attrs.iter().map(|(_, v)| v.clone()));
    for k in &n.kids {
        values(k, out);
    }
}

/// CT_Worksheet 里 `drawing` 前后的元素。
const BEFORE_DRAWING: &[&str] = &[
    "sheetPr",
    "dimension",
    "sheetViews",
    "sheetFormatPr",
    "cols",
    "sheetData",
    "sheetCalcPr",
    "sheetProtection",
    "protectedRanges",
    "scenarios",
    "autoFilter",
    "sortState",
    "dataConsolidate",
    "customSheetViews",
    "mergeCells",
    "phoneticPr",
    "conditionalFormatting",
    "dataValidations",
    "hyperlinks",
    "printOptions",
    "pageMargins",
    "pageSetup",
    "headerFooter",
    "rowBreaks",
    "colBreaks",
    "customProperties",
    "cellWatches",
    "ignoredErrors",
    "smartTags",
];
const AFTER_DRAWING: &[&str] = &[
    "legacyDrawing",
    "legacyDrawingHF",
    "drawingHF",
    "picture",
    "oleObjects",
    "controls",
    "webPublishItems",
    "tableParts",
    "extLst",
];

/// 工作表 XML 里 `<drawing>` 的位置合 CT_Worksheet 的先后：上面那些都在它前面，下面那些都在它后面。
/// 只扫根下面一层（不解析格子）。
pub(super) fn drawing_in_order(xml: &str) -> bool {
    let mut r = quick_xml::Reader::from_str(xml);
    let mut depth = 0usize;
    let mut seen_drawing = false;
    loop {
        let (name, opens) = match r.read_event() {
            Ok(Event::Start(e)) => (local(e.name().as_ref()), true),
            Ok(Event::Empty(e)) => (local(e.name().as_ref()), false),
            Ok(Event::End(_)) => {
                depth = depth.saturating_sub(1);
                continue;
            }
            Ok(Event::Eof) => return seen_drawing,
            Err(_) => return false,
            _ => continue,
        };
        if depth == 1 {
            if name == "drawing" {
                if seen_drawing {
                    return false;
                }
                seen_drawing = true;
            } else if seen_drawing && BEFORE_DRAWING.contains(&name.as_str())
                || !seen_drawing && AFTER_DRAWING.contains(&name.as_str())
            {
                return false;
            }
        }
        if opens {
            depth += 1;
        }
    }
}

/// 去掉工作表 XML 里的 `<drawing …/>`（任何前缀）。
pub(super) fn strip_drawing(xml: &str) -> String {
    let mut i = 0;
    while let Some(at) = xml[i..].find('<').map(|k| k + i) {
        let rest = &xml[at + 1..];
        let name_end = rest
            .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
            .unwrap_or(rest.len());
        let name = &rest[..name_end];
        if name.rsplit(':').next() == Some("drawing")
            && let Some(close) = rest.find("/>")
        {
            return format!("{}{}", &xml[..at], &xml[at + 1 + close + 2..]);
        }
        i = at + 1;
    }
    xml.to_string()
}

// ---------- 增删行列时图跟着移 ----------

/// 一个号（从 1 数）改完以后在哪、原来那一行（列）是不是删了；挪不出来交 `None`。
/// 把一个公式换成另一种写法。
pub(super) type Rewrite<'a> = &'a dyn Fn(&str) -> String;

pub(super) type Place<'a> = &'a dyn Fn(&str, bool, u32) -> Option<(u32, bool)>;

/// `excel_edit` 增删行列后的核对：每个 chart 部件里的 `f` 照 `grow` 换算（加在末尾的扩进去；数据透视图照
/// `shift`，不扩。两个都交回统一过写法的公式，`norm` 把新文件里的写法统一），每张表 drawing 里的锚点照 `place` 挪。
pub(super) fn follows(
    before: &[u8],
    after: &[u8],
    (shift, grow): (Rewrite<'_>, Rewrite<'_>),
    norm: Rewrite<'_>,
    place: Place<'_>,
    open: &Open<'_>,
) -> Result<()> {
    let check = || open.cancel.map_or(Ok(()), Cancel::check);
    let max = open.limits.max_part;
    let (old, new) = (Zip::open(before, max)?, Zip::open(after, max)?);
    for name in &old.names {
        check()?;
        let low = name.to_lowercase();
        if !(low.starts_with("xl/charts/") && low.ends_with(".xml")) {
            continue;
        }
        let (Some(a), Some(b)) = (old.text(name)?, new.text(name)?) else {
            return fail();
        };
        let (Some(a), Some(b)) = (dom(&a), dom(&b)) else {
            return fail();
        };
        let (mut fa, mut fb) = (vec![], vec![]);
        a.every("f", &mut fa);
        b.every("f", &mut fb);
        let moved = if a.get("pivotSource").is_some() {
            shift
        } else {
            grow
        };
        if fa.len() != fb.len()
            || fa
                .iter()
                .zip(&fb)
                .any(|(x, y)| moved(&x.text) != norm(&y.text))
            || !same_but_refs(&a, &b)
        {
            return fail();
        }
    }
    let (os, ns) = (sheets_of(&old)?, sheets_of(&new)?);
    if os.len() != ns.len() {
        return fail();
    }
    for (o, n) in os.iter().zip(&ns) {
        check()?;
        if o.drawing != n.drawing || o.objs.len() != n.objs.len() {
            return fail();
        }
        for (oo, no) in o.objs.iter().zip(&n.objs) {
            if oo.anchors.len() != no.anchors.len() {
                return fail();
            }
            for (a, b) in oo.anchors.iter().zip(&no.anchors) {
                if moved_anchor(a, &o.name, place).as_ref() != Some(b) {
                    return fail();
                }
            }
        }
    }
    Ok(())
}

/// 一端按行、列去向挪：落在删掉的行（列）上的挪到下面第一行（列）的开头。
fn moved_end(p: P, sheet: &str, place: Place<'_>) -> Option<P> {
    let (row, row_gone) = place(sheet, true, p.row + 1)?;
    let (col, col_gone) = place(sheet, false, p.col + 1)?;
    Some(P {
        col: col - 1,
        col_off: if col_gone { 0 } else { p.col_off },
        row: row - 1,
        row_off: if row_gone { 0 } else { p.row_off },
    })
}

/// `to` 端：偏移为 0（又不和 `from` 在同一行、列）时它是最后盖住那一行（列）的下边（右边），跟着那一行走：
/// 那一行还在就是它的新号；删了就是下面第一行还在的（或紧接着插进来的第一行）的上边。紧贴下边插的行不算进来。
fn moved_to(t: P, f: P, sheet: &str, place: Place<'_>) -> Option<P> {
    let mut out = moved_end(t, sheet, place)?;
    let bottom = |row: bool, n: u32| -> Option<u32> {
        let (p, gone) = place(sheet, row, n)?;
        Some(if gone { p - 1 } else { p })
    };
    if t.row_off == 0 && t.row > f.row {
        out.row = bottom(true, t.row)?;
    }
    if t.col_off == 0 && t.col > f.col {
        out.col = bottom(false, t.col)?;
    }
    Some(out)
}

fn moved_anchor(a: &Anchor, sheet: &str, place: Place<'_>) -> Option<Anchor> {
    let mut out = a.clone();
    let fixed = a.tag == "absoluteAnchor" || a.edit_as.as_deref() == Some("absolute");
    if fixed {
        return Some(out);
    }
    if let Some(f) = a.from {
        let nf = moved_end(f, sheet, place)?;
        out.from = Some(nf);
        if let Some(t) = a.to {
            out.to = Some(if a.edit_as.as_deref() == Some("oneCell") {
                P {
                    col: (t.col as i64 + nf.col as i64 - f.col as i64).max(0) as u32,
                    row: (t.row as i64 + nf.row as i64 - f.row as i64).max(0) as u32,
                    ..t
                }
            } else {
                moved_to(t, f, sheet, place)?
            });
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refs_are_compared_in_one_spelling() {
        assert_eq!(canon("'销售'!$B$2:$B$13"), canon("销售!B2:B13"));
        assert_eq!(canon("Sheet1!$B$2:$B$2"), canon("'sheet1'!B2"));
        assert_ne!(canon("'销售'!$B$2:$B$13"), canon("'销售'!$B$2:$B$14"));
        assert_eq!(
            strip_drawing("<worksheet><x:drawing r:id=\"rId9\"/></worksheet>"),
            "<worksheet></worksheet>"
        );
    }
    #[test]
    fn huge_reference() {
        assert!(paths_at(&HashMap::new(), "Sheet1!$A$1:$Z$30000", false).is_none());
    }
}
