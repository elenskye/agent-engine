//! 读：每张表的 drawing、上面的每个东西（锚点、指向哪个图）、每张图的类型、标题、系列。
use super::{ChartInfo, SeriesInfo};
use crate::addr::cell_name;
use crate::pkg::{Package, Rel, SheetKind, SheetPart, damaged, root_of};
use crate::xml::patch::El;
use crate::{Cancel, Result};

/// 锚点里的一端：列、行（从 0 数）和偏移（EMU）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pos {
    pub col: u32,
    pub col_off: i64,
    pub row: u32,
    pub row_off: i64,
}

fn pos_of(e: &El, xml: &str) -> Option<Pos> {
    let num = |l: &str| e.child(l).map(|c| c.text(xml).trim().to_string());
    Some(Pos {
        col: num("col")?.parse().ok()?,
        col_off: num("colOff")?.parse().ok()?,
        row: num("row")?.parse().ok()?,
        row_off: num("rowOff")?.parse().ok()?,
    })
}

/// drawing 里的一个东西（`wsDr` 下的一个子元素：锚点，或包着锚点的 `mc:AlternateContent`）。
#[derive(Debug, Clone)]
pub(crate) struct Obj {
    pub start: usize,
    pub end: usize,
    pub from: Option<Pos>,
    pub to: Option<Pos>,
    /// 里面每张图的关系编号（`c:chart` 或 `cx:chart` 的 `r:id`）和它在不在组合（`grpSp`）里，照先后。
    pub charts: Vec<(String, bool)>,
}

impl Obj {
    /// 盖住的格子范围（左上、右下，都从 1 数）。
    pub fn cells(&self) -> Option<(u32, u32, u32, u32)> {
        let f = self.from?;
        let (c2, r2) = match self.to {
            Some(t) => (
                (t.col + u32::from(t.col_off > 0)).max(f.col + 1),
                (t.row + u32::from(t.row_off > 0)).max(f.row + 1),
            ),
            None => (f.col + 1, f.row + 1),
        };
        Some((f.col + 1, f.row + 1, c2, r2))
    }

    pub fn at_text(&self) -> Option<String> {
        let (c1, r1, c2, r2) = self.cells()?;
        Some(if self.to.is_some() {
            format!("{}:{}", cell_name(c1, r1), cell_name(c2, r2))
        } else {
            format!("{} 起", cell_name(c1, r1))
        })
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Drawing {
    pub part: String,
    pub xml: String,
    pub root: El,
    pub objs: Vec<Obj>,
    pub rels: Vec<Rel>,
}

/// 锚点里的每个 `graphicFrame` 指着的图：(关系编号, 在不在组合里)。组合可以套组合；`mc:AlternateContent`
/// 只看 `Choice`（`Fallback` 是给旧版本看的替身）。
fn frames(e: &El, grouped: bool, out: &mut Vec<(String, bool)>) {
    for c in &e.children {
        match c.local() {
            "grpSp" => frames(c, true, out),
            "Fallback" => {}
            "graphicFrame" => {
                let mut data = vec![];
                c.all("graphicData", &mut data);
                if let Some(rid) = data
                    .iter()
                    .find_map(|g| g.child("chart").and_then(|x| x.attr("id")))
                {
                    out.push((rid.to_string(), grouped));
                }
            }
            _ => frames(c, grouped, out),
        }
    }
}

fn obj_of(e: &El, xml: &str) -> Obj {
    let anchor_el = if e.local() == "AlternateContent" {
        e.child("Choice")
            .and_then(|c| c.children.iter().find(|a| a.local().ends_with("Anchor")))
    } else {
        Some(e)
    };
    let mut obj = Obj {
        start: e.start,
        end: e.end,
        from: None,
        to: None,
        charts: vec![],
    };
    if let Some(a) = anchor_el {
        obj.from = a.child("from").and_then(|f| pos_of(f, xml));
        obj.to = a.child("to").and_then(|f| pos_of(f, xml));
        frames(a, false, &mut obj.charts);
    }
    obj
}

pub(crate) fn read_drawing(pkg: &Package<'_>, part: &str) -> Result<Drawing> {
    let xml = pkg.read(part)?.ok_or_else(damaged)?;
    let root = root_of(&xml)?;
    let objs = root.children.iter().map(|e| obj_of(e, &xml)).collect();
    let rels = pkg.rels(part)?;
    Ok(Drawing {
        part: part.to_string(),
        xml,
        root,
        objs,
        rels,
    })
}

/// 一张图（解析过的 chart 部件）。
#[derive(Debug, Clone)]
pub(crate) struct ChartDoc {
    pub kind: String,
    pub kinds: Vec<String>,
    pub title: Option<String>,
    pub title_ref: Option<String>,
    pub series: Vec<SeriesInfo>,
    /// 单一的二维柱、条、折线、饼（能改数据和类型）。
    pub editable: bool,
    pub pivot: bool,
    /// 新式图表（chartEx）。
    pub ex: bool,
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
        _ => "图",
    };
    match kind.strip_suffix("_3d") {
        Some(k) => format!("三维{}", base(k)),
        None if kind == "other" => "新式图表（瀑布图、树状图等）".into(),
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
    }
}

/// 解析一个 chart 部件。`ex` 是新式图表（只认出类型）。
pub(crate) fn chart_doc(xml: &str, ex: bool) -> Result<ChartDoc> {
    let root = root_of(xml)?;
    if ex {
        return Ok(ChartDoc {
            kind: "other".into(),
            kinds: vec![],
            title: None,
            title_ref: None,
            series: vec![],
            editable: false,
            pivot: false,
            ex: true,
        });
    }
    let chart = root.child("chart").ok_or_else(damaged)?;
    let plots = plots(chart);
    let kinds: Vec<String> = plots
        .iter()
        .filter_map(|p| plot_kind(p).map(String::from))
        .collect();
    let kind = match kinds.as_slice() {
        [one] => one.clone(),
        [] => "other".into(),
        _ => "combo".into(),
    };
    let mut series = vec![];
    for p in &plots {
        series.extend(p.kids("ser").map(|s| series_of(s, xml)));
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
    let editable =
        !pivot && kinds.len() == 1 && matches!(kind.as_str(), "column" | "bar" | "line" | "pie");
    Ok(ChartDoc {
        kind: if kinds.len() > 1 {
            "combo".into()
        } else {
            kind
        },
        kinds: if kinds.len() > 1 { kinds } else { vec![] },
        title,
        title_ref,
        series,
        editable,
        pivot,
        ex: false,
    })
}

/// 一张表上的图：drawing 里第几个东西、chart 部件、解析结果。
#[derive(Debug, Clone)]
pub(crate) struct Placed {
    pub obj: usize,
    /// 在组合（`grpSp`）里：能改标题和数据，不能单独删。
    pub grouped: bool,
    pub part: String,
    pub doc: ChartDoc,
}

/// 一张表（工作表或图表页）和上面的图。
#[derive(Debug, Clone)]
pub(crate) struct OnSheet {
    pub sheet: SheetPart,
    /// 表的 drawing。
    pub drawing: Option<Drawing>,
    pub charts: Vec<Placed>,
}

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

/// 读出每张表上的图。drawing 从表的关系里找（一张表最多一个），不读表的格子。
pub(crate) fn read_all(pkg: &Package<'_>, cancel: Option<&Cancel>) -> Result<Vec<OnSheet>> {
    let mut out = vec![];
    for sheet in pkg.sheets(cancel)? {
        if let Some(c) = cancel {
            c.check()?;
        }
        let (mut drawing, mut charts) = (None, vec![]);
        if let (Some(part), SheetKind::Work | SheetKind::Chart) = (&sheet.part, sheet.kind) {
            let rels = pkg.rels(part)?;
            let rel = rels
                .iter()
                .find(|r| !r.external && r.is("drawing") && pkg.has(&r.target));
            if let Some(rel) = rel {
                let d = read_drawing(pkg, &rel.target)?;
                for (i, obj) in d.objs.iter().enumerate() {
                    for (rid, grouped) in &obj.charts {
                        let Some(crel) = d.rels.iter().find(|r| &r.id == rid && !r.external) else {
                            continue;
                        };
                        let ex = crel.is("chartEx");
                        if !(crel.is("chart") || ex) {
                            continue;
                        }
                        let Some(cxml) = pkg.read(&crel.target)? else {
                            continue;
                        };
                        charts.push(Placed {
                            obj: i,
                            grouped: *grouped,
                            part: crel.target.clone(),
                            doc: chart_doc(&cxml, ex)?,
                        });
                    }
                }
                drawing = Some(d);
            }
        }
        out.push(OnSheet {
            sheet,
            drawing,
            charts,
        });
    }
    Ok(out)
}

/// 列出时的一张图。
pub(crate) fn info(on: &OnSheet, n: usize) -> ChartInfo {
    let p = &on.charts[n];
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
