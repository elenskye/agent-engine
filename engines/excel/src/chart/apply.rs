//! 规划和写出：把每处新建、修改、删除换成预览和要写的部件，写不了的在这里拒绝；整批通过才写新文件。
//! 只重写动过的部件（表、它的关系、drawing、图、内容类型），别的按原压缩字节复制。drawing、关系、内容类型
//! 的写法在 `crate::drawing`，组合图的分组在 `combo`，样子在 `style`。
use super::build::{self, Cat, Series};
use super::combo::{self, Target};
use super::model::{self, ChartDoc, OnSheet, kind_label};
use super::style::{self, Ap, Lab};
use super::{
    AddChart, Axes, AxisSet, ChartRequest, DEFAULT_COLS, DEFAULT_ROWS, EditChart, Labels,
    MAX_POINTS, MAX_SERIES, SeriesSet,
};
use crate::addr::{Area, MAX_COL, MAX_ROW, cell_name, parse_cell};
use crate::drawing::{Batch, CHART_TYPE};
use crate::edit::{EditResult, Item, Kind, Report};
use crate::formula::quote_sheet;
use crate::pkg::{A_NS, CHART_CT, NewPart, Package, SheetKind, damaged};
use crate::xml::patch::{El, Patches, parse};
use crate::{Book, Cancel, Open, Result, Value};
use std::collections::{BTreeMap, HashMap};

type Plain<T> = std::result::Result<T, String>;

const KINDS: &[&str] = &["column", "bar", "line", "area", "pie", "scatter"];

fn check(cancel: Option<&Cancel>) -> Result<()> {
    match cancel {
        Some(c) => Ok(c.check()?),
        None => Ok(()),
    }
}

/// 数据区域：在哪张表、哪块格子、按列还是按行分系列。
#[derive(Debug, Clone)]
struct Data {
    sheet: String,
    area: Area,
    by_rows: bool,
}

impl Data {
    fn text(&self) -> String {
        let how = if self.by_rows {
            "按行分系列"
        } else {
            "按列分系列"
        };
        format!("{}!{}（{how}）", quote_sheet(&self.sheet), self.area)
    }
}

struct NewChart {
    sheet: usize,
    xml: String,
    from: (u32, u32),
    to: (u32, u32),
}

struct Change {
    sheet: usize,
    chart: usize,
    xml: String,
}

/// 读格子的值：每张表读一次。
struct Cells<'a> {
    book: Option<Book>,
    bytes: &'a [u8],
    open: &'a Open<'a>,
    sheets: HashMap<String, crate::Sheet>,
}

impl Cells<'_> {
    fn sheet(&mut self, name: &str) -> Result<&crate::Sheet> {
        if self.book.is_none() {
            self.book = Some(Book::open(self.bytes, self.open)?);
        }
        if !self.sheets.contains_key(name) {
            let s = self.book.as_ref().unwrap().sheet(name)?;
            self.sheets.insert(name.to_string(), s);
        }
        Ok(&self.sheets[name])
    }
}

fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(x) | Value::Percent(x) => Some(*x),
        Value::Date { serial, .. } => Some(*serial),
        _ => None,
    }
}

fn abs_ref(sheet: &str, c1: u32, r1: u32, c2: u32, r2: u32) -> String {
    let one = |c: u32, r: u32| format!("${}${r}", crate::addr::col_name(c));
    if (c1, r1) == (c2, r2) {
        format!("{}!{}", quote_sheet(sheet), one(c1, r1))
    } else {
        format!("{}!{}:{}", quote_sheet(sheet), one(c1, r1), one(c2, r2))
    }
}

/// 按数据区域排出系列（第一行 / 第一列是系列名，另一边的第一格起是分类；散点图的分类是 x 值，要全是数）。
fn series_of(cells: &mut Cells<'_>, d: &Data, scatter: bool) -> Result<Plain<Vec<Series>>> {
    let s = cells.sheet(&d.sheet)?;
    let a = d.area;
    let text = |c: u32, r: u32| s.cell(c, r).map(|x| x.display()).filter(|t| !t.is_empty());
    let value = |c: u32, r: u32| s.cell(c, r).and_then(|x| number(&x.value));
    // (名字那格, 分类那一串, 值那一串)，每串是 (列, 行)。
    type Line = Vec<(u32, u32)>;
    let mut lines: Vec<((u32, u32), Line)> = vec![];
    let cats: Line;
    if d.by_rows {
        cats = (a.first_col + 1..=a.last_col)
            .map(|c| (c, a.first_row))
            .collect();
        for r in a.first_row + 1..=a.last_row {
            lines.push((
                (a.first_col, r),
                (a.first_col + 1..=a.last_col).map(|c| (c, r)).collect(),
            ));
        }
    } else {
        cats = (a.first_row + 1..=a.last_row)
            .map(|r| (a.first_col, r))
            .collect();
        for c in a.first_col + 1..=a.last_col {
            lines.push((
                (c, a.first_row),
                (a.first_row + 1..=a.last_row).map(|r| (c, r)).collect(),
            ));
        }
    }
    if lines.len() as u32 > MAX_SERIES {
        return Ok(Err(format!("系列太多（最多 {MAX_SERIES} 个）")));
    }
    if cats.len() as u32 > MAX_POINTS {
        return Ok(Err(format!("每个系列的点太多（最多 {MAX_POINTS} 个）")));
    }
    if scatter {
        for (n, &(c, r)) in cats.iter().enumerate() {
            if let Some(x) = s.cell(c, r)
                && !x.is_blank()
                && number(&x.value).is_none()
            {
                return Ok(Err(format!(
                    "散点图的 x 值要全是数（第 {} 格 {} 是「{}」）：文字的分类用折线图",
                    n + 1,
                    cell_name(c, r),
                    x.display()
                )));
            }
        }
    }
    let span = |l: &Line| {
        let (c1, r1) = l[0];
        let (c2, r2) = l[l.len() - 1];
        abs_ref(&d.sheet, c1, r1, c2, r2)
    };
    let all_numbers = scatter
        || cats.iter().all(|&(c, r)| {
            s.cell(c, r)
                .is_none_or(|x| x.is_blank() || matches!(x.value, Value::Number(_)))
        }) && cats.iter().any(|&(c, r)| value(c, r).is_some());
    let cat = Cat {
        reference: span(&cats),
        nums: all_numbers.then(|| cats.iter().map(|&(c, r)| value(c, r)).collect()),
        texts: cats.iter().map(|&(c, r)| text(c, r)).collect(),
    };
    Ok(Ok(lines
        .iter()
        .map(|((nc, nr), l)| Series {
            name_ref: abs_ref(&d.sheet, *nc, *nr, *nc, *nr),
            name: text(*nc, *nr).unwrap_or_default(),
            cat: Some(cat.clone()),
            val_ref: span(l),
            vals: l.iter().map(|&(c, r)| value(c, r)).collect(),
        })
        .collect()))
}

/// 规划时的工作簿：每张表和上面的图。
struct Plan<'a> {
    all: Vec<OnSheet>,
    pkg: &'a Package<'a>,
}

impl Plan<'_> {
    fn names(&self, pick: impl Fn(&OnSheet) -> bool) -> String {
        self.all
            .iter()
            .filter(|s| pick(s))
            .map(|s| s.sheet.name.as_str())
            .collect::<Vec<_>>()
            .join("、")
    }

    fn by_name(&self, want: &str) -> Option<usize> {
        crate::book::pick_sheet(self.all.iter().map(|s| s.sheet.name.as_str()), want)
    }

    /// 放图的工作表。
    fn work_sheet(&self, want: &str) -> Plain<usize> {
        let want = want.trim();
        let is_work = |s: &OnSheet| s.sheet.kind == SheetKind::Work && s.sheet.part.is_some();
        let i = if want.is_empty() {
            let work: Vec<usize> = (0..self.all.len())
                .filter(|&i| is_work(&self.all[i]))
                .collect();
            match work.as_slice() {
                [one] => *one,
                _ => return Err(format!("sheet 写表名（有：{}）", self.names(is_work))),
            }
        } else {
            self.by_name(want)
                .ok_or_else(|| format!("没有叫「{want}」的表（有：{}）", self.names(|_| true)))?
        };
        if !is_work(&self.all[i]) {
            return Err(format!(
                "「{}」不是工作表，不能放图",
                self.all[i].sheet.name
            ));
        }
        Ok(i)
    }

    /// 有图的表（改、删用）。
    fn chart_sheet(&self, want: &str, n: u32) -> Plain<(usize, usize)> {
        let want = want.trim();
        let i = if want.is_empty() {
            let with: Vec<usize> = (0..self.all.len())
                .filter(|&i| !self.all[i].charts.is_empty())
                .collect();
            match with.as_slice() {
                [one] => *one,
                [] => return Err("这份表格里没有图表".into()),
                _ => {
                    return Err(format!(
                        "sheet 写图所在的表（有图的：{}）",
                        self.names(|s| !s.charts.is_empty())
                    ));
                }
            }
        } else {
            self.by_name(want)
                .ok_or_else(|| format!("没有叫「{want}」的表（有：{}）", self.names(|_| true)))?
        };
        let s = &self.all[i];
        let count = s.charts.len();
        if n == 0 || n as usize > count {
            return Err(if count == 0 {
                format!("表「{}」上没有图表", s.sheet.name)
            } else {
                format!(
                    "表「{}」上只有 {count} 张图，没有第 {n} 张（先用 excel_outline 列出编号）",
                    s.sheet.name
                )
            });
        }
        Ok((i, n as usize - 1))
    }

    /// 数据区域：`A1:C13` 或 `'表'!A1:C13`。
    fn data(&self, home: usize, text: &str, series_in: Option<&str>) -> Plain<Data> {
        let by_rows = match series_in.map(str::trim) {
            None | Some("" | "columns") => false,
            Some("rows") => true,
            Some(x) => return Err(format!("series_in 只能是 columns 或 rows（写的是「{x}」）")),
        };
        let text = text.trim();
        let (sheet, range) = match text.rsplit_once('!') {
            Some((s, r)) => {
                let s = s.trim();
                let s = match s.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')) {
                    Some(q) => q.replace("''", "'"),
                    None => s.to_string(),
                };
                let i = self
                    .by_name(&s)
                    .ok_or_else(|| format!("没有叫「{s}」的表（有：{}）", self.names(|_| true)))?;
                (i, r)
            }
            None => (home, text),
        };
        let on = &self.all[sheet];
        if on.sheet.kind != SheetKind::Work || on.sheet.part.is_none() {
            return Err(format!("「{}」不是工作表，取不了数据", on.sheet.name));
        }
        let area = Area::parse(range)
            .filter(|_| range.contains(':'))
            .ok_or_else(|| format!("data「{text}」不是区域的写法（写 A1:C13 这样的）"))?;
        if area.first_col == area.last_col || area.first_row == area.last_row {
            return Err(format!(
                "数据区域 {area} 至少要两行两列：{}",
                if by_rows {
                    "第一列是系列名、第一行是分类"
                } else {
                    "第一行是系列名、第一列是分类"
                }
            ));
        }
        Ok(Data {
            sheet: on.sheet.name.clone(),
            area,
            by_rows,
        })
    }
}

fn kind_of(k: &str) -> Plain<String> {
    let k = k.trim();
    if KINDS.contains(&k) {
        Ok(k.to_string())
    } else {
        Err(format!(
            "type 只能是 column、bar、line、area、pie、scatter（写的是「{k}」）"
        ))
    }
}

/// 图的类型的说法：组合图写「组合图（柱形图 + 折线图）」。
fn kind_text(doc: &ChartDoc) -> String {
    if doc.kinds.is_empty() {
        kind_label(&doc.kind)
    } else {
        let mut ks: Vec<String> = vec![];
        for k in &doc.kinds {
            let l = kind_label(k);
            if !ks.contains(&l) {
                ks.push(l);
            }
        }
        format!("组合图（{}）", ks.join(" + "))
    }
}

fn describe(doc: &ChartDoc) -> String {
    let title = doc
        .title
        .as_deref()
        .map_or(String::new(), |t| format!("「{t}」"));
    format!("{}{title}", kind_text(doc))
}

/// 类型的简称（「折线」）。
fn short(kind: &str) -> String {
    kind_label(kind).trim_end_matches('图').to_string()
}

/// 表上已有东西占的格子：[列起, 列止) × [行起, 行止)，从 0 数。
fn rects(on: &OnSheet) -> Vec<(u32, u32, u32, u32)> {
    on.drawing
        .iter()
        .flat_map(|d| d.objs.iter())
        .filter_map(|o| o.cells())
        .map(|(c1, r1, c2, r2)| (c1 - 1, c2, r1 - 1, r2))
        .collect()
}

/// 有内容的最右一列（从 1 数，空表 0）。
fn last_used_col(s: &crate::Sheet) -> u32 {
    s.rows
        .iter()
        .flat_map(|r| r.cells.iter())
        .filter(|c| !c.is_blank())
        .map(|c| c.col)
        .max()
        .unwrap_or(0)
}

// ---------- 系列和样子的参数 ----------

/// 哪根坐标轴：分类轴（散点图的 x 轴）、数值轴、次数值轴。
#[derive(Debug, Clone, Copy, PartialEq)]
enum Which {
    Category,
    Value,
    Secondary,
}

/// 排好的样子：图例（`Some(None)` 去掉）、坐标轴、每个系列的颜色和数据标签。
#[derive(Debug, Default)]
struct Styles {
    legend: Option<Option<&'static str>>,
    axes: Vec<(Which, Option<String>, Option<String>)>,
    /// (第几个系列, 颜色, 数据标签)。
    looks: Vec<(usize, Option<String>, Option<Lab>)>,
}

impl Styles {
    fn is_empty(&self) -> bool {
        self.legend.is_none() && self.axes.is_empty() && self.looks.is_empty()
    }
}

/// 校验数据标签的写法，交回解析好的。
fn lab_of(l: &Labels, kind: &str, stacked: bool) -> Plain<Lab> {
    let mut show: Vec<String> = vec![];
    for s in l.show.clone().unwrap_or_else(|| vec!["value".into()]) {
        let s = s.trim().to_string();
        if !matches!(s.as_str(), "value" | "category" | "series_name" | "percent") {
            return Err(format!(
                "data_labels 的 show 只能是 value、category、series_name、percent（写的是「{s}」）"
            ));
        }
        if s == "percent" && kind != "pie" {
            return Err("只有饼图能显示百分比".into());
        }
        if !show.contains(&s) {
            show.push(s);
        }
    }
    let pos = match l
        .position
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        None => None,
        Some(_) if show.is_empty() => None,
        Some(p) => {
            if kind == "area" {
                return Err("面积图的数据标签不能设位置".into());
            }
            let ok = style::label_positions(kind, stacked);
            if style::position_code(p).is_none() || !ok.contains(&p) {
                let which = if stacked && matches!(kind, "column" | "bar") {
                    format!("堆积{}", kind_label(kind))
                } else {
                    kind_label(kind)
                };
                return Err(format!(
                    "{which}的数据标签位置只能是 {}（写的是「{p}」）",
                    ok.join("、")
                ));
            }
            Some(p.to_string())
        }
    };
    let fmt = match &l.number_format {
        Some(f) => {
            crate::xml::text_ok(f).map_err(|why| format!("数据标签的数字格式{why}"))?;
            Some(f.trim().to_string())
        }
        None => None,
    };
    Ok(Lab {
        show,
        pos,
        fmt: fmt.filter(|_| !l.show.as_ref().is_some_and(Vec::is_empty)),
    })
}

/// 系列和样子的参数校验完排好：每个系列的 (类型, 次)、样子、预览的几段。
struct Shaped {
    targets: Vec<Target>,
    styles: Styles,
    what: Vec<String>,
}

/// `names` 是改完以后每个系列的名字；`doc` 是改之前的图（新建的是照 `type` 写出来的那张）；`kind` 是改的类型。
/// `adding` 时预览照新建的写（「「支出」折线、次坐标轴」）。
#[allow(clippy::too_many_arguments)]
fn shape(
    names: &[String],
    doc: &ChartDoc,
    kind: Option<&str>,
    series: &[SeriesSet],
    legend: Option<&str>,
    axes: Option<&Axes>,
    labels: Option<&Labels>,
    adding: bool,
) -> Plain<Shaped> {
    let count = names.len();
    // 点名的系列。
    let mut picked: Vec<usize> = vec![];
    for (n, s) in series.iter().enumerate() {
        let which = format!("series 第 {} 项", n + 1);
        let name = s.name.as_deref().map(str::trim).filter(|x| !x.is_empty());
        let k = match (s.index, name) {
            (Some(_), Some(_)) => return Err(format!("{which}：index 和 name 只写一个")),
            (None, None) => return Err(format!("{which}：要写 index 或 name")),
            (Some(i), None) => {
                if i == 0 || i as usize > count {
                    return Err(format!("{which}：没有第 {i} 个系列（一共 {count} 个）"));
                }
                i as usize - 1
            }
            (None, Some(want)) => {
                let low = want.to_lowercase();
                let hits: Vec<usize> = (0..count)
                    .filter(|&k| names[k].trim().to_lowercase() == low)
                    .collect();
                match hits.as_slice() {
                    [one] => *one,
                    [] => {
                        return Err(format!(
                            "{which}：没有叫「{want}」的系列（有：{}）",
                            names
                                .iter()
                                .map(|x| format!("「{x}」"))
                                .collect::<Vec<_>>()
                                .join("、")
                        ));
                    }
                    many => {
                        return Err(format!(
                            "{which}：有 {} 个系列叫「{want}」，请写 index",
                            many.len()
                        ));
                    }
                }
            }
        };
        if picked.contains(&k) {
            return Err(format!("系列 {} 在 series 里写了两次", k + 1));
        }
        if let Some(t) = s.kind.as_deref().map(str::trim)
            && !KINDS.contains(&t)
        {
            return Err(format!(
                "{which}：type 只能是 column、bar、line、area（写的是「{t}」）"
            ));
        }
        picked.push(k);
    }
    let moves: Vec<combo::Move<'_>> = series
        .iter()
        .zip(&picked)
        .map(|(s, &k)| (k, s.kind.as_deref().map(str::trim), s.secondary))
        .collect();
    let targets = combo::resolve(doc, count, kind, &moves)?;
    let slots = combo::layout(&doc.plots, &targets);
    let stacked = |k: usize| {
        slots
            .iter()
            .find(|s| s.members.contains(&k))
            .is_some_and(combo::Slot::stacked)
    };
    let pie = targets.iter().all(|t| t.0 == "pie");
    let scatter = targets.iter().all(|t| t.0 == "scatter");
    let mut styles = Styles::default();
    let mut what: Vec<String> = vec![];
    let now = combo::current(doc);

    // 每个系列：类型、坐标轴、颜色、数据标签。
    let whole = match labels {
        Some(l) => {
            let mut out = vec![];
            for (k, t) in targets.iter().enumerate() {
                out.push(lab_of(l, &t.0, stacked(k)).map_err(|why| {
                    if count > 1 {
                        format!("系列 {}「{}」：{why}", k + 1, names[k])
                    } else {
                        why
                    }
                })?);
            }
            Some(out)
        }
        None => None,
    };
    let mut notes: Vec<String> = vec![];
    for k in 0..count {
        let set = picked.iter().position(|&p| p == k).map(|n| &series[n]);
        let t = &targets[k];
        let mut parts: Vec<String> = vec![];
        let was = now
            .get(k)
            .cloned()
            .unwrap_or_else(|| (doc.kind.clone(), false));
        if adding {
            if *t != was {
                parts.push(short(&t.0));
                if t.1 {
                    parts.push("次坐标轴".into());
                }
            }
        } else {
            if t.0 != was.0 && set.is_some_and(|s| s.kind.is_some()) {
                parts.push(format!("改成{}", short(&t.0)));
            }
            if t.1 != was.1 {
                parts.push(
                    if t.1 {
                        "走次坐标轴"
                    } else {
                        "回主坐标轴"
                    }
                    .into(),
                );
            }
        }
        let color = match set.and_then(|s| s.color.as_deref()) {
            Some(c) => {
                if t.0 == "pie" {
                    return Err("饼图每块颜色不同，不能设系列颜色".into());
                }
                let hex = style::color(c)?;
                parts.push(format!("颜色 #{hex}"));
                Some(hex)
            }
            None => None,
        };
        let lab = match set.and_then(|s| s.data_labels.as_ref()) {
            Some(l) => {
                let lab = lab_of(l, &t.0, stacked(k))?;
                parts.push(format!("数据标签：{}", lab.text()));
                Some(lab)
            }
            None => whole.as_ref().map(|w| w[k].clone()),
        };
        if color.is_some() || lab.is_some() {
            styles.looks.push((k, color, lab));
        }
        if !parts.is_empty() {
            let name = if names[k].is_empty() {
                String::new()
            } else {
                format!("「{}」", names[k])
            };
            notes.push(if adding {
                format!(
                    "{}{}",
                    if name.is_empty() {
                        format!("系列 {}", k + 1)
                    } else {
                        name
                    },
                    parts.join("、")
                )
            } else {
                format!("系列 {}{name}{}", k + 1, parts.join("、"))
            });
        }
    }
    if let Some(first) = whole.as_ref().and_then(|w| w.first()) {
        what.push(format!("数据标签：{}", first.text()));
    }
    if let Some(l) = legend {
        let code = style::legend_code(l)?;
        what.push(format!("图例{}", style::legend_name(code)));
        styles.legend = Some(code);
    }
    if let Some(a) = axes {
        let given = [
            (Which::Category, a.category.as_ref()),
            (Which::Value, a.value.as_ref()),
            (Which::Secondary, a.secondary.as_ref()),
        ];
        if pie && given.iter().any(|(_, x)| x.is_some()) {
            return Err("饼图没有坐标轴，不能设 axes".into());
        }
        for (w, set) in given {
            let Some(AxisSet {
                title,
                number_format,
            }) = set
            else {
                continue;
            };
            if w == Which::Secondary && !targets.iter().any(|t| t.1) {
                return Err("没有走次坐标轴的系列，不能设 axes.secondary".into());
            }
            let name = match (w, scatter) {
                (Which::Category, true) => "x 轴",
                (Which::Value, true) => "y 轴",
                (Which::Category, false) => "分类轴",
                (Which::Value, false) => "数值轴",
                (Which::Secondary, _) => "次数值轴",
            };
            if let Some(t) = title {
                crate::xml::text_ok(t).map_err(|why| format!("{name}标题{why}"))?;
                what.push(if t.trim().is_empty() {
                    format!("去掉{name}标题")
                } else {
                    format!("{name}标题「{}」", t.trim())
                });
            }
            if let Some(f) = number_format {
                crate::xml::text_ok(f).map_err(|why| format!("{name}的数字格式{why}"))?;
                what.push(if f.trim().is_empty() {
                    format!("{name}格式跟着格子")
                } else {
                    format!("{name}格式 {}", f.trim())
                });
            }
            if title.is_some() || number_format.is_some() {
                styles.axes.push((
                    w,
                    title.as_ref().map(|t| t.trim().to_string()),
                    number_format.as_ref().map(|f| f.trim().to_string()),
                ));
            }
        }
    }
    notes.extend(what);
    Ok(Shaped {
        targets,
        styles,
        what: notes,
    })
}

// ---------- 改图的 XML ----------

fn bad(label: &str) -> String {
    format!("{label}的 XML 认不出，不能改")
}

/// 换标题：只换字，标题的版式、位置、底色、字体照旧；空的去掉（`autoTitleDeleted` 1）。
fn titled(xml: &str, t: &str, label: &str) -> Plain<String> {
    let root = parse(xml).ok_or_else(|| bad(label))?;
    let cp = root.prefix().to_string();
    let (ap, declare) = match root.prefix_for(A_NS) {
        Some(p) if !p.is_empty() => (p, false),
        _ => ("a:".to_string(), true),
    };
    let chart = root.child("chart").ok_or_else(|| bad(label))?;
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
                let tx = build::title_tx(&cp, &ap, declare, t, ti.path(&["tx", "rich"]), xml);
                match ti.child("tx") {
                    Some(old) => p.put(old.start, old.end, tx),
                    None => p.put(ti.inner, ti.inner, tx),
                }
            }
            Some(ti) => p.put(ti.start, ti.end, build::title_xml(&cp, &ap, declare, t)),
            None => p.put(
                chart.inner,
                chart.inner,
                build::title_xml(&cp, &ap, declare, t),
            ),
        }
        if let Some(d) = deleted.filter(|d| d.attr("val") != Some("0")) {
            p.put(d.start, d.end, format!("<{cp}autoTitleDeleted val=\"0\"/>"));
        }
    }
    p.apply(xml).ok_or_else(|| bad(label))
}

/// 换了类型、分组或数据：排出每个系列改完的 XML，交给 `combo::rebuild` 重排绘图区。交回新 XML 和提醒。
fn regrouped(
    xml: &str,
    targets: &[Target],
    data: Option<&[Series]>,
    label: &str,
) -> Plain<(String, Vec<String>)> {
    let root = parse(xml).ok_or_else(|| bad(label))?;
    let cp = root.prefix().to_string();
    let chart = root.child("chart").ok_or_else(|| bad(label))?;
    let plots = model::plots(chart);
    let metas = model::metas(&plots);
    let olds = model::ordered(&plots);
    let slots = combo::layout(&metas, targets);
    // 新系列的编号避开整张图里用过的（隐藏的也算）。
    let mut every: Vec<&El> = vec![];
    root.all("ser", &mut every);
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
    for (k, (kind, _)) in targets.iter().enumerate() {
        let new = data.map(|d| &d[k]);
        let stacked = slots
            .iter()
            .find(|s| s.members.contains(&k))
            .is_some_and(combo::Slot::stacked);
        match olds.get(k) {
            Some((pi, old)) => {
                let moved = build::element(&metas[*pi].kind) != build::element(kind);
                if new.is_none() && !moved {
                    sers.push(old.raw(xml).to_string());
                    continue;
                }
                let (x, d) = build::merged_ser(&cp, old, xml, kind, new, moved);
                dropped.extend(d);
                if moved || metas[*pi].stacked() != stacked {
                    let (x, s) = style::strip_position(&x, kind, stacked)?;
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
    let (out, more) = combo::rebuild(xml, &sers, targets)?;
    dropped.extend(more);
    dropped.sort_unstable();
    dropped.dedup();
    let mut warnings = vec![];
    if !dropped.is_empty() {
        warnings.push(format!(
            "{label}：换了类型，原来的{}没有带过去",
            dropped.join("、")
        ));
    }
    if stripped {
        warnings.push(format!(
            "{label}：原来的数据标签位置新类型不支持，去掉了（Excel 照默认的放）"
        ));
    }
    Ok((out, warnings))
}

/// 样子：每个系列的颜色和数据标签、坐标轴的标题和格式、图例。交回新 XML 和提醒。
fn styled(xml: &str, s: &Styles, names: &[String], label: &str) -> Plain<(String, Vec<String>)> {
    let mut xml = xml.to_string();
    let mut warnings = vec![];
    if !s.looks.is_empty() {
        let root = parse(&xml).ok_or_else(|| bad(label))?;
        let cp = root.prefix().to_string();
        let (ap, declare) = match root.prefix_for(A_NS) {
            Some(p) if !p.is_empty() => (p, false),
            _ => ("a:".to_string(), true),
        };
        let a = Ap { ap: &ap, declare };
        let chart = root.child("chart").ok_or_else(|| bad(label))?;
        let plots = model::plots(chart);
        let metas = model::metas(&plots);
        let sers = model::ordered(&plots);
        let mut p = Patches::default();
        for (k, color, lab) in &s.looks {
            let (pi, ser) = sers.get(*k).ok_or_else(|| bad(label))?;
            let kind = metas[*pi].kind.as_str();
            let mut x = ser.raw(&xml).to_string();
            if let Some(hex) = color {
                x = style::with_color(&x, &cp, &a, kind, hex)?;
            }
            if let Some(lab) = lab {
                let (y, points) = style::with_labels(&x, &cp, kind, lab)?;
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
        let metas = model::metas(&model::plots(chart));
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
            xml = style::with_axis(&xml, id, t.as_deref(), f.as_deref())?;
        }
    }
    if let Some(code) = s.legend {
        xml = style::with_legend(&xml, code)?;
    }
    Ok((xml, warnings))
}

// ---------- 规划 ----------

/// 排好的一处修改：改动、预览、提醒。
type EditPlanned = (Change, String, Vec<String>);

pub(super) fn run(bytes: &[u8], open: &Open<'_>, req: &ChartRequest) -> Result<EditResult> {
    let cancel = open.cancel;
    let pkg = Package::open(bytes, open.limits.max_part)?.cached();
    let plan = Plan {
        all: model::read_all(&pkg, cancel)?,
        pkg: &pkg,
    };
    let mut cells = Cells {
        book: None,
        bytes,
        open,
        sheets: HashMap::new(),
    };
    let mut report = Report::default();
    // 请求里一项：位置是图的编号（从 1 数）
    let item = |op: &str, k: usize, sheet: &str, n: u32| {
        Item::new(op, k, Kind::Chart, sheet, n.to_string())
    };
    let mut adds: Vec<NewChart> = vec![];
    let mut changes: Vec<Change> = vec![];
    let mut deletes: Vec<(usize, usize)> = vec![];
    let mut touched: HashMap<(usize, usize), &'static str> = HashMap::new();
    // 每张表上已经占了的地方（自动摆放时躲开），新建的图也算进去。
    let mut taken: HashMap<usize, Vec<(u32, u32, u32, u32)>> = HashMap::new();

    // 改、删、新建都要在每一项里写 sheet；只写了顶层的（清单里没有）时把这一点说出来。
    let per_item = |item: &str, why: String| {
        if item.trim().is_empty() && !req.sheet.trim().is_empty() && why.starts_with("sheet 写") {
            format!("sheet 要写在每一项里（顶层的 sheet 不起作用）：{why}")
        } else {
            why
        }
    };
    for (k, e) in req.delete.iter().enumerate() {
        check(cancel)?;
        let r = (|| -> Result<Plain<(usize, usize)>> {
            let (i, n) = match plan.chart_sheet(&e.sheet, e.chart) {
                Ok(x) => x,
                Err(why) => return Ok(Err(per_item(&e.sheet, why))),
            };
            let on = &plan.all[i];
            if on.sheet.kind == SheetKind::Chart {
                return Ok(Err(format!(
                    "「{}」是图表页，图不能单独删：要删就用 excel_sheet 删掉这张图表页",
                    on.sheet.name
                )));
            }
            if model::protected(plan.pkg, &on.sheet)? {
                return Ok(Err(format!("表「{}」设了保护，不能改图", on.sheet.name)));
            }
            Ok(Ok((i, n)))
        })()?;
        match r {
            Ok((i, n)) => {
                let on = &plan.all[i];
                let it = item("delete", k, &on.sheet.name, e.chart);
                if touched.insert((i, n), "删").is_some() {
                    report.reject(
                        it,
                        format!("表「{}」第 {} 张图在一批里出现了两次", on.sheet.name, n + 1),
                    );
                    continue;
                }
                let what = describe(&on.charts[n].doc);
                report.done(
                    it.before(what.clone()),
                    format!(
                        "表「{}」删第 {} 张图（{what}{}）",
                        on.sheet.name,
                        n + 1,
                        if on.charts[n].grouped {
                            "，在组合里"
                        } else {
                            ""
                        }
                    ),
                );
                deletes.push((i, n));
            }
            Err(why) => report.reject(item("delete", k, &e.sheet, e.chart), why),
        }
    }

    for (k, e) in req.edit.iter().enumerate() {
        check(cancel)?;
        let r = plan_edit(&plan, &mut cells, e, &per_item)?;
        match r {
            Ok((c, line, warnings)) => {
                let it = item("edit", k, &plan.all[c.sheet].sheet.name, e.chart);
                if let Some(prev) = touched.insert((c.sheet, c.chart), "改") {
                    report.reject(
                        it,
                        format!(
                            "表「{}」第 {} 张图在一批里既{prev}又改，请分开提交",
                            plan.all[c.sheet].sheet.name,
                            c.chart + 1
                        ),
                    );
                    continue;
                }
                report.done(it, line);
                for w in warnings {
                    report.warn("edit", k, w);
                }
                changes.push(c);
            }
            Err(why) => report.reject(item("edit", k, &e.sheet, e.chart), why),
        }
    }

    for (k, a) in req.add.iter().enumerate() {
        check(cancel)?;
        match plan_add(&plan, &mut cells, &mut taken, a)? {
            Ok((c, line, warnings)) => {
                // 新图会拿到的编号：这张表上删完剩下的，加上这一批前面新建的
                let on = &plan.all[c.sheet];
                let gone = deletes.iter().filter(|d| d.0 == c.sheet).count();
                let before = adds.iter().filter(|x| x.sheet == c.sheet).count();
                let n = (on.charts.len() - gone + before + 1) as u32;
                report.done(item("add", k, &on.sheet.name, n), line);
                for w in warnings {
                    report.warn("add", k, w);
                }
                adds.push(c);
            }
            Err(why) => {
                let it = Item::new("add", k, Kind::Chart, &a.sheet, "");
                report.reject(it, per_item(&a.sheet, why));
            }
        }
    }
    // 照请求的先后（清单里是 add、edit、delete）
    report.order(&["add", "edit", "delete"]);
    if report.is_rejected() {
        return Ok(report.into_result());
    }
    match write(&plan, bytes, &adds, &changes, &deletes, cancel)? {
        Ok(out) => report.bytes = Some(out),
        Err(why) => report.reject_all(why),
    }
    Ok(report.into_result())
}

fn plan_edit(
    plan: &Plan<'_>,
    cells: &mut Cells<'_>,
    e: &EditChart,
    per_item: &dyn Fn(&str, String) -> String,
) -> Result<Plain<EditPlanned>> {
    let (i, n) = match plan.chart_sheet(&e.sheet, e.chart) {
        Ok(x) => x,
        Err(why) => return Ok(Err(per_item(&e.sheet, why))),
    };
    let on = &plan.all[i];
    let placed = &on.charts[n];
    let doc = &placed.doc;
    let label = format!(
        "表「{}」第 {} 张图（{}）",
        on.sheet.name,
        n + 1,
        describe(doc)
    );
    let fail = |why: String| Ok(Err(format!("{label}：{why}")));
    if model::protected(plan.pkg, &on.sheet)? {
        return Ok(Err(format!("表「{}」设了保护，不能改图", on.sheet.name)));
    }
    if doc.ex {
        return Ok(Err(format!("{label}是新式图表，只能列出，不能改")));
    }
    if doc.pivot {
        return Ok(Err(format!(
            "{label}是数据透视图，只能列出：请在 Excel 里改透视表"
        )));
    }
    if e.series_in.is_some() && e.data.is_none() {
        return fail("series_in 要和 data 一起给（只换系列方向也要把 data 照原样写上）".into());
    }
    if let Some(Err(why)) = e.title.as_deref().map(crate::xml::text_ok) {
        return fail(format!("标题{why}"));
    }
    let styling =
        !e.series.is_empty() || e.legend.is_some() || e.axes.is_some() || e.data_labels.is_some();
    if e.title.is_none() && e.data.is_none() && e.kind.is_none() && !styling {
        return fail(
            "没有给要改的（title、data、type、series、legend、axes、data_labels 至少一样）".into(),
        );
    }
    if (e.data.is_some() || e.kind.is_some() || styling) && !doc.editable {
        return fail("只有二维的柱形图、条形图、折线图、面积图、饼图、散点图和它们的组合能改数据、类型、系列和样子，这张只能改标题".into());
    }
    let kind = match e.kind.as_deref().map(kind_of).transpose() {
        Ok(k) => k,
        Err(why) => return fail(why),
    };
    if let Some(k) = &kind {
        let was_scatter = doc.kind == "scatter";
        if was_scatter != (k == "scatter") {
            return fail(
                "散点图只能和散点图互换类型（x、y 值的写法和别的图不一样）：要换就删了重建".into(),
            );
        }
        if doc.plots.len() > 1 && k == "pie" {
            return fail("组合图不能直接换成饼图：要换就删了重建".into());
        }
    }
    let mut what = vec![];
    let mut warnings = vec![];
    if let Some(t) = &e.title {
        what.push(if t.trim().is_empty() {
            "去掉标题".to_string()
        } else {
            format!("标题改成「{}」", t.trim())
        });
    }
    let final_kind = kind.clone().unwrap_or_else(|| doc.kind.clone());
    let mut data = match &e.data {
        Some(text) => {
            let d = match plan.data(i, text, e.series_in.as_deref()) {
                Ok(d) => d,
                Err(why) => return fail(why),
            };
            what.push(format!("数据改成 {}", d.text()));
            match series_of(cells, &d, final_kind == "scatter")? {
                Ok(s) => Some(s),
                Err(why) => return fail(why),
            }
        }
        None => None,
    };
    if let Some(k) = &kind {
        let hidden = if doc.hidden > 0 {
            format!("（隐藏的 {} 个系列一起换）", doc.hidden)
        } else {
            String::new()
        };
        what.push(format!("类型改成{}{hidden}", kind_label(k)));
    }
    let mut count = data.as_ref().map_or(doc.series.len(), Vec::len);
    let restructure = data.is_some() || kind.is_some();
    if restructure && final_kind == "pie" && count > 1 {
        warnings.push(format!(
            "{label}：饼图只画第一个系列，其余 {} 个没有放进去",
            count - 1
        ));
        count = 1;
        if let Some(d) = &mut data {
            d.truncate(1);
        }
    }
    let names: Vec<String> = match &data {
        Some(d) => d.iter().map(|s| s.name.clone()).collect(),
        None => doc
            .series
            .iter()
            .take(count)
            .map(|s| s.name.clone().unwrap_or_default())
            .collect(),
    };
    let shaped = if !restructure && !styling {
        Shaped {
            targets: combo::current(doc),
            styles: Styles::default(),
            what: vec![],
        }
    } else {
        match shape(
            &names,
            doc,
            kind.as_deref(),
            &e.series,
            e.legend.as_deref(),
            e.axes.as_ref(),
            e.data_labels.as_ref(),
            false,
        ) {
            Ok(s) => s,
            Err(why) => return fail(why),
        }
    };
    what.extend(shaped.what.iter().cloned());
    // 写出这张图的新 XML。
    let mut xml = plan.pkg.read(&placed.part)?.ok_or_else(damaged)?;
    let short_label = format!("表「{}」第 {} 张图", on.sheet.name, n + 1);
    let edited = (|| -> Plain<(String, Vec<String>)> {
        let mut w = vec![];
        if let Some(t) = &e.title {
            xml = titled(&xml, t.trim(), &short_label)?;
        }
        let rebuild = restructure || (styling && shaped.targets != combo::current(doc));
        if rebuild {
            let (x, more) = regrouped(&xml, &shaped.targets, data.as_deref(), &short_label)?;
            xml = x;
            w.extend(more);
        }
        if !shaped.styles.is_empty() {
            let (x, more) = styled(&xml, &shaped.styles, &names, &short_label)?;
            xml = x;
            w.extend(more);
        }
        Ok((std::mem::take(&mut xml), w))
    })();
    let (new, more) = match edited {
        Ok(x) => x,
        Err(why) => return fail(why),
    };
    warnings.extend(more);
    Ok(Ok((
        Change {
            sheet: i,
            chart: n,
            xml: new,
        },
        format!("{label}：{}", what.join("、")),
        warnings,
    )))
}

type Planned = Plain<(NewChart, String, Vec<String>)>;

fn plan_add(
    plan: &Plan<'_>,
    cells: &mut Cells<'_>,
    taken: &mut HashMap<usize, Vec<(u32, u32, u32, u32)>>,
    a: &AddChart,
) -> Result<Planned> {
    let i = match plan.work_sheet(&a.sheet) {
        Ok(i) => i,
        Err(why) => return Ok(Err(why)),
    };
    let on = &plan.all[i];
    let name = on.sheet.name.clone();
    let fail = |why: String| Ok(Err(format!("表「{name}」新建图：{why}")));
    if model::protected(plan.pkg, &on.sheet)? {
        return Ok(Err(format!("表「{name}」设了保护，不能加图")));
    }
    let kind = match kind_of(&a.kind) {
        Ok(k) => k,
        Err(why) => return fail(why),
    };
    let d = match plan.data(i, &a.data, a.series_in.as_deref()) {
        Ok(d) => d,
        Err(why) => return fail(why),
    };
    let mut series = match series_of(cells, &d, kind == "scatter")? {
        Ok(s) => s,
        Err(why) => return fail(why),
    };
    let mut warnings = vec![];
    if kind == "pie" && series.len() > 1 {
        warnings.push(format!(
            "表「{name}」新建的饼图只画第一个系列，其余 {} 个没有放进去",
            series.len() - 1
        ));
        series.truncate(1);
    }
    if series.iter().all(|s| s.vals.iter().all(Option::is_none)) {
        warnings.push(format!(
            "表「{name}」新建图的数据区域 {} 里没有数，图是空的",
            d.area
        ));
    }
    let size = a.size.unwrap_or(super::Size {
        cols: DEFAULT_COLS,
        rows: DEFAULT_ROWS,
    });
    if !(1..=100).contains(&size.cols) || !(1..=500).contains(&size.rows) {
        return fail("size 的 cols 在 1–100、rows 在 1–500 之间".into());
    }
    if let Some(Err(why)) = a.title.as_deref().map(crate::xml::text_ok) {
        return fail(format!("标题{why}"));
    }
    let title = a
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(String::from);
    // 先照 type 写一张，再按 series 分组、加样子。
    let base = build::chart_xml(&kind, title.as_deref(), &series);
    let doc = model::chart_doc(&base, false)?;
    let names: Vec<String> = series.iter().map(|s| s.name.clone()).collect();
    let shaped = match shape(
        &names,
        &doc,
        None,
        &a.series,
        a.legend.as_deref(),
        a.axes.as_ref(),
        a.data_labels.as_ref(),
        true,
    ) {
        Ok(s) => s,
        Err(why) => return fail(why),
    };
    let label = format!("表「{name}」新建图");
    let built = (|| -> Plain<(String, Vec<String>)> {
        let mut xml = base.clone();
        if shaped.targets != combo::current(&doc) {
            let sers: Vec<String> = shaped
                .targets
                .iter()
                .zip(&series)
                .enumerate()
                .map(|(k, ((t, _), s))| build::ser_xml("c:", t, k as u32, k as u32, s))
                .collect();
            xml = combo::rebuild(&xml, &sers, &shaped.targets)?.0;
        }
        if shaped.styles.is_empty() {
            Ok((xml, vec![]))
        } else {
            styled(&xml, &shaped.styles, &names, &label)
        }
    })();
    let (xml, more) = match built {
        Ok(x) => x,
        Err(why) => return fail(why),
    };
    warnings.extend(more);

    let occupied = taken.entry(i).or_insert_with(|| rects(on));
    let (col0, row0) = match a.at.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        Some(at) => match parse_cell(at) {
            Some((c, r)) => (c - 1, r - 1),
            None => return fail(format!("at「{at}」不是格子的位置（写 E2 这样的）")),
        },
        None => {
            let used = last_used_col(cells.sheet(&name)?);
            let data_end = if d.sheet == name { d.area.last_col } else { 0 };
            let col0 = used.max(data_end) + 2;
            // 最上面一个放得下的位置：第 1 行，或某个已有东西下面空一行。
            let free = |r: u32| {
                !occupied.iter().any(|(c1, c2, r1, r2)| {
                    col0 < *c2 && *c1 < col0 + size.cols && r < *r2 && *r1 < r + size.rows
                })
            };
            let mut tries: Vec<u32> = occupied.iter().map(|o| o.3 + 1).collect();
            tries.push(0);
            tries.sort_unstable();
            let row0 = tries.into_iter().find(|&r| free(r)).unwrap_or(0);
            (col0, row0)
        }
    };
    // 右下角落在 (col0 + cols, row0 + rows) 那一格的左上角（从 0 数），它也得在 XFD 列、第 1048576 行以内。
    if col0 + size.cols >= MAX_COL || row0 + size.rows >= MAX_ROW {
        return Ok(Err(format!(
            "表「{name}」新建图放不下：从 {} 起 {} 列 × {} 行会超出 Excel 的最后一列（XFD）或最后一行（1048576）：把 at 往左、往上挪，或把 size 改小",
            cell_name(col0 + 1, row0 + 1),
            size.cols,
            size.rows
        )));
    }
    occupied.push((col0, col0 + size.cols, row0, row0 + size.rows));
    let shown = Area {
        first_col: col0 + 1,
        first_row: row0 + 1,
        last_col: col0 + size.cols,
        last_row: row0 + size.rows,
    };
    let slots = combo::layout(&doc.plots, &shaped.targets);
    let mut line = format!(
        "表「{name}」新建{}{}：数据 {}，{} 个系列，放在 {shown}",
        combo::label(&slots),
        title
            .as_deref()
            .map_or(String::new(), |t| format!("「{t}」")),
        d.text(),
        series.len()
    );
    for w in &shaped.what {
        line.push('；');
        line.push_str(w);
    }
    Ok(Ok((
        NewChart {
            sheet: i,
            xml,
            from: (col0, row0),
            to: (col0 + size.cols, row0 + size.rows),
        },
        line,
        warnings,
    )))
}

// ---------- 写出 ----------

fn write(
    plan: &Plan<'_>,
    bytes: &[u8],
    adds: &[NewChart],
    changes: &[Change],
    deletes: &[(usize, usize)],
    cancel: Option<&Cancel>,
) -> Result<Plain<Vec<u8>>> {
    let pkg = plan.pkg;
    let mut b = Batch::default();

    // 改图：只改那张图的 chart 部件。
    for c in changes {
        b.modified.insert(
            plan.all[c.sheet].charts[c.chart].part.clone(),
            c.xml.clone(),
        );
    }

    // 删图：锚点里只去掉那个 graphicFrame（组合的规矩见 `drawing::cut`）。
    let mut by_sheet: BTreeMap<usize, Vec<(usize, Vec<usize>)>> = BTreeMap::new();
    for &(i, n) in deletes {
        let p = &plan.all[i].charts[n];
        by_sheet.entry(i).or_default().push((p.obj, p.path.clone()));
    }
    for (i, cuts) in by_sheet {
        check(cancel)?;
        let on = &plan.all[i];
        let d = on.drawing.as_ref().ok_or_else(damaged)?;
        let sheet_part = on.sheet.part.clone().ok_or_else(damaged)?;
        let adding = adds.iter().any(|a| a.sheet == i);
        if let Err(why) = b.remove(pkg, &sheet_part, d, &cuts, adding)? {
            return Ok(Err(why));
        }
    }

    // 新建：每张表一份 drawing（没有就新建），图追加在最后。
    let mut sheets: Vec<usize> = adds.iter().map(|a| a.sheet).collect();
    sheets.sort_unstable();
    sheets.dedup();
    for i in sheets {
        check(cancel)?;
        let on = &plan.all[i];
        let sheet_part = on.sheet.part.clone().ok_or_else(damaged)?;
        let d = on.drawing.as_ref();
        let mut t = b.target(pkg, d);
        let mut anchors = String::new();
        for a in adds.iter().filter(|a| a.sheet == i) {
            let part = b.new_part(pkg, "xl/charts/chart", ".xml");
            b.created.push((part.clone(), NewPart::Text(a.xml.clone())));
            b.types.push((part.clone(), CHART_CT));
            let rid = b.link(&mut t, CHART_TYPE, &part);
            anchors.push_str(&build::anchor_xml(&t.xp, a.from, a.to, t.next_id, &rid));
            t.next_id += 1;
        }
        if let Err(why) = b.place(pkg, &sheet_part, &t, d, anchors)? {
            return Ok(Err(why));
        }
    }
    b.finish(pkg, bytes, cancel)
}
