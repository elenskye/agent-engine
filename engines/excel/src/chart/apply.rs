//! 规划和写出：把每处新建、修改、删除换成预览和要写的部件，写不了的在这里拒绝；整批通过才写新文件。
//! 只重写动过的部件（表、它的关系、drawing、图、内容类型），别的按原压缩字节复制。drawing、关系、内容类型
//! 的写法在 `crate::drawing`，组合图的分组在 `combo`，样子在 `style`。
mod ex;

use super::build::{self, Cat, Series};
use super::combo::{self, Target};
use super::model::{self, ChartDoc, OnSheet, Placed, kind_label};
use super::part::{EX_KINDS, extended_style, is_extended};
use super::rework::{self, Plain, Styles, Which, abs_ref, short, styled, titled};
use super::style::{self, Lab};
use super::{
    AddChart, Axes, AxisSet, ChartRequest, DEFAULT_COLS, DEFAULT_ROWS, EditChart, EditMode, Labels,
    MAX_POINTS, MAX_SERIES, SeriesSet,
};
use crate::addr::{Area, MAX_COL, MAX_ROW, cell_name, parse_cell};
use crate::cancel::check;
use crate::drawing::{self, Batch, CHART_TYPE};
use crate::edit::{EditResult, Item, Kind, Report};
use crate::formula::quote_sheet;
use crate::pkg::{CHART_CT, NewPart, Package, SheetKind, damaged, relative, rels_of};
use crate::{Book, Cancel, Open, Result, Value};
use std::collections::{BTreeMap, HashMap};

const KINDS: &[&str] = super::part::KINDS;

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

/// 新式图表和它的样式、配色部件的内容类型、关系类型。
const CHART_EX_CT: &str = "application/vnd.ms-office.chartex+xml";
const CHART_EX_TYPE: &str = "http://schemas.microsoft.com/office/2014/relationships/chartEx";
const STYLE_CT: &str = "application/vnd.ms-office.chartstyle+xml";
const STYLE_TYPE: &str = "http://schemas.microsoft.com/office/2011/relationships/chartStyle";
const COLORS_CT: &str = "application/vnd.ms-office.chartcolorstyle+xml";
const COLORS_TYPE: &str = "http://schemas.microsoft.com/office/2011/relationships/chartColorStyle";

struct NewChart {
    sheet: usize,
    /// 新式图表的图型；普通图没有。
    ex: Option<String>,
    xml: String,
    from: (u32, u32),
    to: (u32, u32),
}

struct Change {
    sheet: usize,
    chart: usize,
    /// 改完是哪种新式图表（普通图没有）；和原来不一样时连部件、关系、drawing 里的外壳一起换。
    ex: Option<String>,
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

/// 按数据区域排出系列（第一行 / 第一列是系列名，另一边的第一格起是分类；散点图的分类是 x 值，要全是数）。
fn series_of(cells: &mut Cells<'_>, d: &Data, scatter: bool) -> Result<Plain<Vec<Series>>> {
    let a = d.area;
    let (rows, cols) = (a.last_row - a.first_row, a.last_col - a.first_col);
    let (series, points) = if d.by_rows {
        (rows, cols)
    } else {
        (cols, rows)
    };
    if series > MAX_SERIES {
        return Ok(Err(format!("系列太多（最多 {MAX_SERIES} 个）")));
    }
    if points > MAX_POINTS {
        return Ok(Err(format!("每个系列的点太多（最多 {MAX_POINTS} 个）")));
    }
    let s = cells.sheet(&d.sheet)?;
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
        format: None,
    };
    Ok(Ok(lines
        .iter()
        .map(|((nc, nr), l)| Series {
            name_ref: abs_ref(&d.sheet, *nc, *nr, *nc, *nr),
            name: text(*nc, *nr).unwrap_or_default(),
            cat: Some(cat.clone()),
            val_ref: span(l),
            vals: l.iter().map(|&(c, r)| value(c, r)).collect(),
            format: None,
        })
        .collect()))
}

type Plan<'a> = drawing::Plan<'a, Placed>;

impl Plan<'_> {
    /// 放图的工作表。
    fn work_sheet(&self, want: &str) -> Plain<usize> {
        let i = self.target(want)?;
        if !self.all[i].is_work() {
            return Err(format!(
                "「{}」不是工作表，不能放图",
                self.all[i].sheet.name
            ));
        }
        Ok(i)
    }

    /// 有图的表（改、删用）。
    fn chart_sheet(&self, want: &str, n: u32) -> Plain<(usize, usize)> {
        self.numbered(want, n, ["图表", "图", "上"])
    }

    /// 数据区域：`A1:C13` 或 `'表'!A1:C13`。
    /// `thin` 时一列（一行）也行：新式图表有的只要一列数。
    fn data(&self, home: usize, text: &str, series_in: Option<&str>, thin: bool) -> Plain<Data> {
        let by_rows = match series_in.map(str::trim) {
            None | Some("" | "columns") => false,
            Some("rows") => true,
            Some(x) => return Err(format!("series_in 只能是 columns 或 rows（写的是「{x}」）")),
        };
        let text = text.trim();
        let (sheet, range) = match crate::formula::split_sheet(text) {
            Some((s, r)) => (self.by_name(&s)?, r),
            None => (home, text),
        };
        let on = &self.all[sheet];
        if !on.is_work() {
            return Err(format!("「{}」不是工作表，取不了数据", on.sheet.name));
        }
        let area = Area::parse(range)
            .filter(|_| range.contains(':'))
            .ok_or_else(|| format!("data「{text}」不是区域的写法（写 A1:C13 这样的）"))?;
        if !thin && (area.first_col == area.last_col || area.first_row == area.last_row) {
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
    if KINDS.contains(&k) || is_extended(k) {
        Ok(k.to_string())
    } else {
        Err(format!(
            "type 只能是 {}、{}（写的是「{k}」）",
            KINDS.join("、"),
            EX_KINDS.join("、")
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

/// 数据标签的写法本身对不对（和图型无关），交回解析好的。这种图能不能这样写看 [`lab_fits`]。
fn lab_of(l: &Labels) -> Plain<Lab> {
    let mut show: Vec<String> = vec![];
    for s in l.show.clone().unwrap_or_else(|| vec!["value".into()]) {
        let s = s.trim().to_string();
        if !matches!(s.as_str(), "value" | "category" | "series_name" | "percent") {
            return Err(format!(
                "labels 的 show 只能是 value、category、series_name、percent（写的是「{s}」）"
            ));
        }
        if !show.contains(&s) {
            show.push(s);
        }
    }
    let pos = l
        .position
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty() && !show.is_empty())
        .map(String::from);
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

/// 这种图能写这份标签吗：只拿系列最后生效的那份来问。
fn lab_fits(lab: &Lab, kind: &str, stacked: bool) -> Plain<()> {
    if kind != "pie" && lab.show.iter().any(|s| s == "percent") {
        return Err("只有饼图能显示百分比".into());
    }
    let Some(p) = lab.pos.as_deref() else {
        return Ok(());
    };
    if kind == "area" {
        return Err("面积图的数据标签不能设位置".into());
    }
    let ok = style::label_positions(kind, stacked);
    if style::position_code(p).is_some() && ok.contains(&p) {
        return Ok(());
    }
    let which = if stacked && matches!(kind, "column" | "bar") {
        format!("堆积{}", kind_label(kind))
    } else {
        kind_label(kind)
    };
    Err(format!(
        "{which}的数据标签位置只能是 {}（写的是「{p}」）",
        ok.join("、")
    ))
}

/// 系列和样子的参数校验完排好：每个系列的 (类型, 次)、样子、预览的几段。
struct Shaped {
    targets: Vec<Target>,
    styles: Styles,
    what: Vec<String>,
}

/// `series` 里每一项点的是第几个系列（从 0 数）；同一样写了两次的拒绝。
fn picked(names: &[String], series: &[SeriesSet]) -> Plain<Vec<usize>> {
    let count = names.len();
    let mut picked: Vec<usize> = vec![];
    for (n, s) in series.iter().enumerate() {
        let which = format!("series 第 {} 项", n + 1);
        let name = s.name.as_deref().map(str::trim).filter(|x| !x.is_empty());
        let k = match (s.index, name) {
            (Some(_), Some(_)) => return Err(format!("{which}：name 只写系列名或 #N")),
            (None, None) => return Err(format!("{which}：name 要写系列名或 #N")),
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
                            "{which}：有 {} 个系列叫「{want}」，请写 name: \"#N\"",
                            many.len()
                        ));
                    }
                }
            }
        };
        let label_only = |s: &SeriesSet| {
            s.data_labels.is_some()
                && s.kind.is_none()
                && s.secondary.is_none()
                && s.color.is_none()
                && s.rename.is_none()
                && s.box_whisker.is_none()
        };
        if picked.iter().enumerate().any(|(i, p)| {
            *p == k
                && (label_only(&series[i]) == label_only(s)
                    || (series[i].data_labels.is_some() && s.data_labels.is_some()))
        }) {
            return Err(format!("系列 {} 在 series 或 labels 里写了两次", k + 1));
        }
        picked.push(k);
    }
    Ok(picked)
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
    pairing: Option<&[Option<usize>]>,
) -> Plain<Shaped> {
    let count = names.len();
    let picked = picked(names, series)?;
    for (n, s) in series.iter().enumerate() {
        if let Some(t) = s.kind.as_deref().map(str::trim)
            && !KINDS.contains(&t)
        {
            return Err(format!(
                "series 第 {} 项：type 只能是 column、bar、line、area（写的是「{t}」）",
                n + 1
            ));
        }
    }
    let moves: Vec<combo::Move<'_>> = series
        .iter()
        .zip(&picked)
        .map(|(s, &k)| (k, s.kind.as_deref().map(str::trim), s.secondary))
        .collect();
    let targets = combo::resolve_with(doc, count, kind, &moves, pairing)?;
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
    let whole = labels.map(lab_of).transpose()?;
    let mut used = false;
    let mut notes: Vec<String> = vec![];
    for k in 0..count {
        let sets: Vec<_> = picked
            .iter()
            .enumerate()
            .filter(|(_, p)| **p == k)
            .map(|(n, _)| &series[n])
            .collect();
        let set = sets
            .iter()
            .copied()
            .find(|s| s.kind.is_some() || s.secondary.is_some() || s.color.is_some());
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
                let paint = style::series_color(c)?;
                parts.push(format!(
                    "颜色 {}",
                    if c.trim().is_empty() {
                        "恢复默认"
                    } else {
                        c
                    }
                ));
                if paint.is_none() {
                    styles.reset_colors.push(k);
                }
                paint
            }
            None => None,
        };
        let lab = match sets.iter().find_map(|s| s.data_labels.as_ref()) {
            Some(l) => {
                let lab = lab_of(l)?;
                lab_fits(&lab, &t.0, stacked(k))?;
                parts.push(format!("数据标签：{}", lab.text()));
                Some(lab)
            }
            // 整图的只管自己没写的系列，也只照这些系列的图型查。
            None => {
                if let Some(w) = &whole {
                    used = true;
                    lab_fits(w, &t.0, stacked(k)).map_err(|why| {
                        if count > 1 {
                            format!("系列 {}「{}」：{why}", k + 1, names[k])
                        } else {
                            why
                        }
                    })?;
                }
                whole.clone()
            }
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
    if let Some(w) = &whole {
        if let Some(p) = w.pos.as_deref().filter(|_| !used)
            && style::position_code(p).is_none()
        {
            return Err(format!("整图标签的 position 没有「{p}」这种"));
        }
        if count > 0 {
            what.push(format!("数据标签：{}", w.text()));
        }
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
                return Err("没有走次坐标轴的系列，不能设 axis 为 secondary 的 axes 项".into());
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

// ---------- 规划 ----------

/// 排好的一处修改：改动、预览、提醒。
type EditPlanned = (Change, String, Vec<String>);

pub(super) fn run(
    bytes: &[u8],
    open: &Open<'_>,
    req: &ChartRequest,
    modes: &[EditMode],
) -> Result<EditResult> {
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
                let what = describe(&on.items[n].doc);
                report.done(
                    it.before(what.clone()),
                    format!(
                        "表「{}」删第 {} 张图（{what}{}）",
                        on.sheet.name,
                        n + 1,
                        if on.items[n].grouped {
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
        let r = plan_edit(
            &plan,
            &mut cells,
            e,
            modes.get(k).copied().unwrap_or_default(),
            &per_item,
        )?;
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
                let n = (on.items.len() - gone + before + 1) as u32;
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
    mode: EditMode,
    per_item: &dyn Fn(&str, String) -> String,
) -> Result<Plain<EditPlanned>> {
    let (i, n) = match plan.chart_sheet(&e.sheet, e.chart) {
        Ok(x) => x,
        Err(why) => return Ok(Err(per_item(&e.sheet, why))),
    };
    let on = &plan.all[i];
    let placed = &on.items[n];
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
    if let Some(why) = doc.ext.as_ref().and_then(|d| d.why.as_ref()) {
        return fail(why.clone());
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
    let styling = !e.series.is_empty()
        || e.legend.is_some()
        || e.axes.is_some()
        || e.data_labels.is_some()
        || e.subtotals.is_some()
        || e.binning.is_some();
    if e.title.is_none() && e.data.is_none() && e.kind.is_none() && !styling {
        return fail(
            "没有给要改的（title、data、type、series、legend、axes、labels、subtotals、binning 至少一样）".into(),
        );
    }
    if (e.data.is_some() || e.kind.is_some() || styling) && !doc.editable {
        return fail("只有二维的柱形图、条形图、折线图、面积图、饼图、散点图和它们的组合能改数据、类型、系列和样子，这张只能改标题".into());
    }
    let kind = match e.kind.as_deref().map(kind_of).transpose() {
        Ok(k) => k,
        Err(why) => return fail(why),
    };
    let wish = ex::Wish::from(e);
    let to = kind.clone().unwrap_or_else(|| doc.kind.clone());
    if is_extended(&to) && (doc.ex || mode == EditMode::Replace) {
        return plan_extended(plan, cells, e, mode, (i, n), &to, &label);
    }
    if (doc.ex || is_extended(&to)) && mode != EditMode::Replace {
        return fail(format!(
            "{}不能直接改成{}：用 replace 原位整换",
            kind_label(&doc.kind),
            kind_label(&to)
        ));
    }
    if let Some(why) = wish.only_extended() {
        return fail(why.into());
    }
    if let Some(k) = &kind
        && mode != EditMode::Replace
    {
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
            let d = match plan.data(i, text, e.series_in.as_deref(), false) {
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
    if mode == EditMode::Replace {
        let data = data.as_ref().ok_or_else(damaged)?;
        let title = e.title.as_deref().map(str::trim).filter(|t| !t.is_empty());
        let base = build::chart_xml(&final_kind, title, data, None)?;
        let fresh = model::chart_doc(&base)?;
        let shaped = match shape(
            &names,
            &fresh,
            None,
            &e.series,
            e.legend.as_deref(),
            e.axes.as_ref(),
            e.data_labels.as_ref(),
            true,
            None,
        ) {
            Ok(s) => s,
            Err(why) => return fail(why),
        };
        let result = (|| -> Plain<(String, Vec<String>)> {
            let mut xml = base;
            if shaped.targets != combo::current(&fresh) {
                let sers = shaped
                    .targets
                    .iter()
                    .zip(data)
                    .enumerate()
                    .map(|(k, ((kind, _), s))| build::ser_xml("c:", kind, k as u32, k as u32, s))
                    .collect::<Vec<_>>();
                xml = combo::rebuild(&xml, &sers, &shaped.targets, false)?.0;
            }
            styled(&xml, &shaped.styles, &names, &label)
        })();
        return match result {
            Ok((xml, more)) => {
                warnings.extend(more);
                Ok(Ok((
                    Change {
                        sheet: i,
                        chart: n,
                        ex: None,
                        xml,
                    },
                    format!("{label}：原位整换{}", kind_label(&final_kind)),
                    warnings,
                )))
            }
            Err(why) => fail(why),
        };
    }
    let pairing = (mode == EditMode::Name && data.is_some()).then(|| {
        let old = doc
            .series
            .iter()
            .map(|s| s.name.as_deref().unwrap_or_default().trim().to_lowercase())
            .collect::<Vec<_>>();
        let new = names
            .iter()
            .map(|s| s.trim().to_lowercase())
            .collect::<Vec<_>>();
        let mut pairs = vec![None; new.len()];
        for (k, name) in new.iter().enumerate() {
            let a = old
                .iter()
                .enumerate()
                .filter_map(|(i, n)| (n == name).then_some(i))
                .collect::<Vec<_>>();
            let b = new
                .iter()
                .enumerate()
                .filter_map(|(i, n)| (n == name).then_some(i))
                .collect::<Vec<_>>();
            if !a.is_empty() && a.len() == b.len() {
                pairs[k] = Some(a[b.iter().position(|i| *i == k).unwrap()]);
            }
        }
        let left = (0..old.len())
            .filter(|i| !pairs.contains(&Some(*i)))
            .collect::<Vec<_>>();
        let fresh = (0..new.len())
            .filter(|i| pairs[*i].is_none())
            .collect::<Vec<_>>();
        if let ([a], [b]) = (left.as_slice(), fresh.as_slice()) {
            pairs[*b] = Some(*a);
        }
        pairs
    });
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
            pairing.as_deref(),
        ) {
            Ok(s) => s,
            Err(why) => return fail(why),
        }
    };
    what.extend(shaped.what.iter().cloned());
    // 写出这张图的新 XML。
    let original = plan.pkg.read(&placed.part)?.ok_or_else(damaged)?;
    let mut xml = rework::plain_ids(&original).ok_or_else(damaged)?;
    let short_label = format!("表「{}」第 {} 张图", on.sheet.name, n + 1);
    let edited = (|| -> Plain<(String, Vec<String>)> {
        let mut w = vec![];
        if let Some(t) = &e.title {
            xml = titled(&xml, t.trim(), None, &short_label)?;
        }
        let rebuild = restructure || (styling && shaped.targets != combo::current(doc));
        if rebuild {
            let done = rework::regrouped(
                &xml,
                &shaped.targets,
                data.as_deref(),
                pairing.as_deref(),
                false,
                &short_label,
            )?;
            xml = done.xml;
            if !done.dropped.is_empty() {
                w.push(format!(
                    "{short_label}：换了类型，原来的{}没有带过去",
                    done.dropped.join("、")
                ));
            }
            if done.percent {
                w.push(format!(
                    "{short_label}：百分比标签只有饼图能显示，改成了显示值"
                ));
            }
            if done.stripped {
                w.push(format!(
                    "{short_label}：原来的数据标签位置新类型不支持，去掉了（Excel 照默认的放）"
                ));
            }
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
            ex: None,
            xml: new,
        },
        format!("{label}：{}", what.join("、")),
        warnings,
    )))
}

/// 改成（或改动）一张新式图表。
fn plan_extended(
    plan: &Plan<'_>,
    cells: &mut Cells<'_>,
    e: &EditChart,
    mode: EditMode,
    (i, n): (usize, usize),
    kind: &str,
    label: &str,
) -> Result<Plain<EditPlanned>> {
    let fail = |why: String| Ok(Err(format!("{label}：{why}")));
    let placed = &plan.all[i].items[n];
    let wish = ex::Wish::from(e);
    let mut what = vec![];
    if let Some(t) = &e.title {
        what.push(if t.trim().is_empty() {
            "去掉标题".to_string()
        } else {
            format!("标题改成「{}」", t.trim())
        });
    }
    let feed = match &e.data {
        None => None,
        Some(text) => {
            let d = match plan.data(i, text, e.series_in.as_deref(), true) {
                Ok(d) => d,
                Err(why) => return fail(why),
            };
            what.push(format!("数据改成 {}", d.text()));
            match ex::feed(cells, &d, kind)? {
                Ok(f) => Some(f),
                Err(why) => return fail(why),
            }
        }
    };
    let change = |xml: String| Change {
        sheet: i,
        chart: n,
        ex: Some(kind.to_string()),
        xml,
    };
    if mode == EditMode::Replace {
        let feed = feed.as_ref().ok_or_else(damaged)?;
        return match ex::create(kind, feed, &wish) {
            Ok(d) => Ok(Ok((
                change(d.xml),
                format!("{label}：原位整换{}", kind_label(kind)),
                d.warnings,
            ))),
            Err(why) => fail(why),
        };
    }
    let old = placed.doc.ext.as_ref().ok_or_else(damaged)?;
    if kind != old.kind {
        return fail(format!(
            "{}不能直接改成{}：用 replace 原位整换",
            kind_label(&old.kind),
            kind_label(kind)
        ));
    }
    let xml = plan.pkg.read(&placed.part)?.ok_or_else(damaged)?;
    let by_name = mode == EditMode::Name;
    match ex::edit(cells, &xml, old, feed.as_ref(), by_name, &wish)? {
        Ok(d) => {
            what.extend(d.what);
            Ok(Ok((
                change(d.xml),
                format!("{label}：{}", what.join("、")),
                d.warnings
                    .into_iter()
                    .map(|w| format!("{label}：{w}"))
                    .collect(),
            )))
        }
        Err(why) => fail(why),
    }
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
    let extended = is_extended(&kind);
    let d = match plan.data(i, &a.data, a.series_in.as_deref(), extended) {
        Ok(d) => d,
        Err(why) => return fail(why),
    };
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
    let mut warnings = vec![];
    let drawn = if extended {
        let feed = match ex::feed(cells, &d, &kind)? {
            Ok(f) => f,
            Err(why) => return fail(why),
        };
        match ex::create(&kind, &feed, &ex::Wish::from(a)) {
            Ok(x) => {
                warnings.extend(x.warnings);
                (x.xml, kind_label(&kind), x.names.len(), x.what)
            }
            Err(why) => return fail(why),
        }
    } else {
        if let Some(why) = ex::Wish::from(a).only_extended() {
            return fail(why.into());
        }
        let mut series = match series_of(cells, &d, kind == "scatter")? {
            Ok(s) => s,
            Err(why) => return fail(why),
        };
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
        // 先照 type 写一张，再按 series 分组、加样子。
        let base = build::chart_xml(&kind, title.as_deref(), &series, None)?;
        let doc = model::chart_doc(&base)?;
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
            None,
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
                xml = combo::rebuild(&xml, &sers, &shaped.targets, false)?.0;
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
        let slots = combo::layout(&doc.plots, &shaped.targets);
        (xml, combo::label(&slots), series.len(), shaped.what)
    };
    let (xml, called, count, what) = drawn;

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
    let mut line = format!(
        "表「{name}」新建{}{}：数据 {}，{} 个系列，放在 {shown}",
        called,
        title
            .as_deref()
            .map_or(String::new(), |t| format!("「{t}」")),
        d.text(),
        count
    );
    for w in &what {
        line.push('；');
        line.push_str(w);
    }
    Ok(Ok((
        NewChart {
            sheet: i,
            ex: extended.then_some(kind),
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

    // 每张表的 drawing 只排一次关系号、形状号，换外壳和新建接着用同一份。
    let mut spots: BTreeMap<usize, drawing::Target> = BTreeMap::new();

    // 改图：只改那张图的 chart 部件；普通图和新式图表互换时部件、关系、drawing 里的外壳一起换。
    for c in changes {
        let on = &plan.all[c.sheet];
        let p = &on.items[c.chart];
        let version_change = c.ex.as_ref().is_some_and(|kind| {
            p.doc
                .ext
                .as_ref()
                .is_some_and(|old| (kind == "funnel") != (old.kind == "funnel"))
        });
        if p.doc.ex == c.ex.is_some() && !version_change {
            b.modified.insert(p.part.clone(), c.xml.clone());
            continue;
        }
        let d = on.drawing.as_ref().ok_or_else(damaged)?;
        if version_change {
            let host = drawing::host(d, p.obj, &p.path).ok_or_else(damaged)?;
            let choice = host.child("Choice").ok_or_else(damaged)?;
            let (prefix, uri) = if c.ex.as_deref() == Some("funnel") {
                (
                    "cx2",
                    "http://schemas.microsoft.com/office/drawing/2015/10/21/chartex",
                )
            } else {
                (
                    "cx1",
                    "http://schemas.microsoft.com/office/drawing/2015/9/8/chartex",
                )
            };
            let tag = choice.tag(&d.xml);
            let tag2 = crate::xml::with_attr(tag, "Requires", Some(prefix));
            let key = format!("xmlns:{prefix}");
            let tag2 = crate::xml::with_attr(&tag2, &key, Some(uri));
            b.patches(d)
                .put(choice.start, choice.start + tag.len(), tag2);
            b.modified.insert(p.part.clone(), c.xml.clone());
            continue;
        }
        let t = spots
            .entry(c.sheet)
            .or_insert_with(|| b.target(pkg, Some(d)));
        let rid = new_chart(&mut b, pkg, t, c.ex.is_some(), &c.xml);
        let host = drawing::host(d, p.obj, &p.path).ok_or_else(damaged)?;
        let frame = d.at(p.obj, &p.path).ok_or_else(damaged)?;
        let Some(new) = build::rehosted(&d.xml, frame, c.ex.as_deref(), &rid) else {
            return Ok(Err("图表在 drawing 里的写法认不出，不能整换".into()));
        };
        b.patches(d).put(host.start, host.end, new);
        b.unlink(d, host);
    }

    // 删图：锚点里只去掉那个 graphicFrame（组合的规矩见 `drawing::cut`）。
    let mut by_sheet: BTreeMap<usize, Vec<(usize, Vec<usize>)>> = BTreeMap::new();
    for &(i, n) in deletes {
        let p = &plan.all[i].items[n];
        // 新式图表连两支兼容写法的外壳一起删。
        let path = match &plan.all[i].drawing {
            Some(d) if p.doc.ex => drawing::host_path(d, p.obj, &p.path).to_vec(),
            _ => p.path.clone(),
        };
        by_sheet.entry(i).or_default().push((p.obj, path));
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
        let mut t = match spots.remove(&i) {
            Some(t) => t,
            None => b.target(pkg, d),
        };
        let mut anchors = String::new();
        for a in adds.iter().filter(|a| a.sheet == i) {
            let rid = new_chart(&mut b, pkg, &mut t, a.ex.is_some(), &a.xml);
            anchors.push_str(&build::anchor_xml(
                &t.xp,
                a.from,
                a.to,
                t.next_id,
                &rid,
                a.ex.as_deref(),
            ));
            t.next_id += 1;
        }
        if let Err(why) = b.place(pkg, &sheet_part, &t, d, anchors)? {
            return Ok(Err(why));
        }
    }
    // 只回收本批失去最后一个引用的名称。多张图可能共用分类。
    let mut gone = std::collections::HashSet::new();
    let mut kept = std::collections::HashSet::new();
    for (i, on) in plan.all.iter().enumerate() {
        for (j, p) in on.items.iter().enumerate().filter(|(_, p)| p.doc.ex) {
            check(cancel)?;
            let old = pkg.read(&p.part)?.ok_or_else(damaged)?;
            let changed = changes.iter().find(|c| c.sheet == i && c.chart == j);
            let after = if deletes.contains(&(i, j)) {
                ""
            } else {
                changed.map_or(&old, |c| &c.xml)
            };
            for (xml, set) in [(old.as_str(), &mut gone), (after, &mut kept)] {
                if !xml.contains('_') {
                    continue;
                }
                let root = crate::xml::patch::parse(xml).ok_or_else(damaged)?;
                let mut refs = vec![];
                root.all("f", &mut refs);
                set.extend(
                    refs.iter()
                        .map(|f| f.text(xml).trim().to_lowercase())
                        .filter(|n| n.starts_with("_xlchart.")),
                );
            }
        }
    }
    gone.retain(|n| !kept.contains(n));
    if !gone.is_empty() {
        let path = pkg.workbook_path()?;
        let xml = pkg.read(&path)?.ok_or_else(damaged)?;
        let root = crate::xml::patch::parse(&xml).ok_or_else(damaged)?;
        let mut removed: std::collections::HashSet<_> = deletes
            .iter()
            .map(|&(i, j)| plan.all[i].items[j].part.as_str())
            .collect();
        for c in changes {
            let p = &plan.all[c.sheet].items[c.chart];
            if p.doc.ex != c.ex.is_some() {
                removed.insert(p.part.as_str());
            }
        }
        for name in &pkg.names {
            if removed.contains(name.as_str()) {
                continue;
            }
            check(cancel)?;
            if gone.is_empty() {
                break;
            }
            let low = name.to_lowercase();
            if low == path.to_lowercase() || !low.ends_with(".xml") && !low.ends_with(".vml") {
                continue;
            }
            let text;
            let content = if let Some(current) = b.modified.get(name) {
                current
            } else {
                let Some(original) = pkg.uncached(name)? else {
                    continue;
                };
                text = original;
                &text
            };
            let decoded = quick_xml::escape::unescape(content)
                .map_err(|_| damaged())?
                .to_lowercase();
            gone.retain(|n| !decoded.contains(n.as_str()));
        }
        if let Some(list) = root.child("definedNames") {
            for entry in list.kids("definedName") {
                let formula = entry.text(&xml).to_lowercase();
                gone.retain(|n| !formula.contains(n.as_str()));
            }
        }
        let mut patches = crate::xml::patch::Patches::default();
        if let Some(names) = root.child("definedNames") {
            for n in names.kids("definedName") {
                if n.attr("name")
                    .is_some_and(|a| gone.contains(&a.to_lowercase()))
                {
                    patches.put(n.start, n.end, "");
                }
            }
        }
        b.modified
            .insert(path, patches.apply(&xml).ok_or_else(damaged)?);
    }
    b.finish(pkg, bytes, cancel)
}

/// 登记一个新的图表部件（新式图表连样式、配色两个），交回 drawing 里指着它的关系号。
fn new_chart(
    b: &mut Batch,
    pkg: &Package<'_>,
    t: &mut drawing::Target,
    ex: bool,
    xml: &str,
) -> String {
    let (stem, ct, ty) = if ex {
        ("xl/charts/chartEx", CHART_EX_CT, CHART_EX_TYPE)
    } else {
        ("xl/charts/chart", CHART_CT, CHART_TYPE)
    };
    let part = b.new_part(pkg, stem, ".xml");
    b.created
        .push((part.clone(), NewPart::Text(xml.to_string())));
    b.types.push((part.clone(), ct));
    if ex {
        let (style, colors) = extended_style();
        for (stem, xml, ct, ty) in [
            ("xl/charts/style", style, STYLE_CT, STYLE_TYPE),
            ("xl/charts/colors", colors, COLORS_CT, COLORS_TYPE),
        ] {
            let side = b.new_part(pkg, stem, ".xml");
            b.created.push((side.clone(), NewPart::Text(xml)));
            b.types.push((side.clone(), ct));
            let edit = b.rels.entry(rels_of(&part)).or_default();
            let id = format!("rId{}", edit.add.len() + 1);
            edit.add.push((id, ty.into(), relative(&part, &side)));
        }
    }
    b.link(t, ty, &part)
}

#[test]
fn sibling_text() {
    use crate::Open;
    use crate::chart::{EditMode, chart, chart_with};
    use crate::edit::{NewSheet, create};
    use crate::pkg::{Package, Repack, repack};
    use serde_json::json;
    use std::collections::HashMap;
    let open = Open::new("表.xlsx");
    let book = create(
        &[NewSheet {
            name: "表".into(),
            rows: vec![
                vec!["项".into(), "量".into()],
                vec!["甲".into(), "1".into()],
                vec!["乙".into(), "2".into()],
            ],
        }],
        None,
    )
    .unwrap()
    .bytes
    .unwrap();
    let add =
        serde_json::from_value(json!({"add":[{"sheet":"表","type":"funnel","data":"A1:B3"}]}))
            .unwrap();
    let one = chart(&book, &open, &add).unwrap().bytes.unwrap();
    let part = "xl/drawings/drawing1.xml";
    let xml = Package::open(&one, open.limits.max_part)
        .unwrap()
        .read(part)
        .unwrap()
        .unwrap();
    let xml=xml.replace("</xdr:wsDr>",r#"<xdr:absoluteAnchor><xdr:pos x="0" y="0"/><xdr:ext cx="100" cy="100"/><xdr:sp><xdr:txBody><a:p><a:r><a:t>safe</a:t></a:r></a:p></xdr:txBody></xdr:sp><xdr:clientData/></xdr:absoluteAnchor></xdr:wsDr>"#);
    let src = repack(
        &one,
        Repack {
            replaced: HashMap::from([(part.to_string(), xml)]),
            ..Default::default()
        },
        None,
    )
    .unwrap();
    let ask = serde_json::from_value(
        json!({"edit":[{"sheet":"表","chart":1,"type":"waterfall","data":"A1:B3"}]}),
    )
    .unwrap();
    let modes = [EditMode::Replace];
    let out = chart_with(&src, &open, &ask, &modes)
        .unwrap()
        .bytes
        .unwrap();
    let xml = Package::open(&out, open.limits.max_part)
        .unwrap()
        .read(part)
        .unwrap()
        .unwrap();
    assert!(xml.contains("safe"));
    let bad = repack(
        &out,
        Repack {
            replaced: HashMap::from([(part.to_string(), xml.replace("safe", "bad"))]),
            ..Default::default()
        },
        None,
    )
    .unwrap();
    assert!(crate::verify::charts_with(&src, &bad, &ask, &open, &modes).is_err());
}
