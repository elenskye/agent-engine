//! 规划和写出：把每处新建、修改、删除换成预览和要写的部件，写不了的在这里拒绝；整批通过才写新文件。
//! 只重写动过的部件（表、它的关系、drawing、图、内容类型），别的按原压缩字节复制。
use super::build::{self, Cat, Series};
use super::model::{self, ChartDoc, OnSheet, kind_label, plot_kind};
use super::pkg::{
    CHART_CT, CONTENT_TYPES, DRAWING_CT, PKG_REL_NS, Pkg, REL_NS, SheetKind, damaged, dir_of,
    parse_rels, quote_sheet, relative, rels_of,
};
use super::{AddChart, ChartRequest, DEFAULT_COLS, DEFAULT_ROWS, MAX_POINTS, MAX_SERIES};
use crate::addr::{Area, MAX_COL, MAX_ROW, cell_name, parse_cell};
use crate::edit::EditResult;
use crate::xml::esc_attr;
use crate::xml::patch::{El, Patches, parse};
use crate::{Book, Cancel, Error, Open, Result, Value};
use std::collections::{HashMap, HashSet};
use std::io::Write;

const KINDS: &[&str] = &["column", "bar", "line", "pie"];
const DRAWING_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing";
const CHART_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart";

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
    kind: String,
    title: Option<String>,
    series: Vec<Series>,
    from: (u32, u32),
    to: (u32, u32),
}

struct Change {
    sheet: usize,
    chart: usize,
    title: Option<String>,
    series: Option<Vec<Series>>,
    kind: Option<String>,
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

/// 按数据区域排出系列（第一行 / 第一列是系列名，另一边的第一格起是分类）。
fn series_of(cells: &mut Cells<'_>, d: &Data) -> Result<std::result::Result<Vec<Series>, String>> {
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
    let span = |l: &Line| {
        let (c1, r1) = l[0];
        let (c2, r2) = l[l.len() - 1];
        abs_ref(&d.sheet, c1, r1, c2, r2)
    };
    let all_numbers = cats.iter().all(|&(c, r)| {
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
    pkg: &'a Pkg<'a>,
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
        self.all
            .iter()
            .position(|s| s.sheet.name == want)
            .or_else(|| {
                self.all
                    .iter()
                    .position(|s| s.sheet.name.to_lowercase() == want.to_lowercase())
            })
    }

    /// 放图的工作表。
    fn work_sheet(&self, want: &str) -> std::result::Result<usize, String> {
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
    fn chart_sheet(&self, want: &str, n: u32) -> std::result::Result<(usize, usize), String> {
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
                    "表「{}」上只有 {count} 张图，没有第 {n} 张（先不带 add、edit、delete 调用一次列出编号）",
                    s.sheet.name
                )
            });
        }
        Ok((i, n as usize - 1))
    }

    /// 数据区域：`A1:C13` 或 `'表'!A1:C13`。
    fn data(
        &self,
        home: usize,
        text: &str,
        series_in: Option<&str>,
    ) -> std::result::Result<Data, String> {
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

fn kind_of(k: &str) -> std::result::Result<String, String> {
    let k = k.trim();
    if KINDS.contains(&k) {
        Ok(k.to_string())
    } else {
        Err(format!(
            "type 只能是 column、bar、line、pie（写的是「{k}」）"
        ))
    }
}

fn describe(doc: &ChartDoc) -> String {
    let title = doc
        .title
        .as_deref()
        .map_or(String::new(), |t| format!("「{t}」"));
    format!("{}{title}", kind_label(&doc.kind))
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

/// 排好的一处修改：改动、预览、提醒。
type EditPlanned = (Change, String, Vec<String>);

pub(super) fn run(bytes: &[u8], open: &Open<'_>, req: &ChartRequest) -> Result<EditResult> {
    let cancel = open.cancel;
    let pkg = Pkg::open(bytes, open.limits.max_part)?;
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
    let mut report = EditResult::default();
    let mut adds: Vec<NewChart> = vec![];
    let mut changes: Vec<Change> = vec![];
    let mut deletes: Vec<(usize, usize)> = vec![];
    let mut touched: HashMap<(usize, usize), &'static str> = HashMap::new();
    // 每张表上已经占了的地方（自动摆放时躲开），新建的图也算进去。
    let mut taken: HashMap<usize, Vec<(u32, u32, u32, u32)>> = HashMap::new();

    // 改、删、新建都要在每一项里写 sheet；只写了顶层的（那是列出用的）时把这一点说出来。
    let per_item = |item: &str, why: String| {
        if item.trim().is_empty() && !req.sheet.trim().is_empty() && why.starts_with("sheet 写") {
            format!("sheet 要写在每一项里（顶层的 sheet 只在列出时用）：{why}")
        } else {
            why
        }
    };
    for e in &req.delete {
        check(cancel)?;
        let r = (|| -> Result<std::result::Result<(usize, usize), String>> {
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
            if on.charts[n].grouped {
                return Ok(Err(format!(
                    "表「{}」第 {} 张图在组合里，请在 Excel 里取消组合再删",
                    on.sheet.name,
                    n + 1
                )));
            }
            Ok(Ok((i, n)))
        })()?;
        match r {
            Ok((i, n)) => {
                let on = &plan.all[i];
                if touched.insert((i, n), "删").is_some() {
                    report.rejected.push(format!(
                        "表「{}」第 {} 张图在一批里出现了两次",
                        on.sheet.name,
                        n + 1
                    ));
                    continue;
                }
                report.preview.push(format!(
                    "表「{}」删第 {} 张图（{}）",
                    on.sheet.name,
                    n + 1,
                    describe(&on.charts[n].doc)
                ));
                deletes.push((i, n));
            }
            Err(why) => report.rejected.push(why),
        }
    }

    for e in &req.edit {
        check(cancel)?;
        let r = (|| -> Result<std::result::Result<EditPlanned, String>> {
            let (i, n) = match plan.chart_sheet(&e.sheet, e.chart) {
                Ok(x) => x,
                Err(why) => return Ok(Err(per_item(&e.sheet, why))),
            };
            let on = &plan.all[i];
            let doc = &on.charts[n].doc;
            let label = format!(
                "表「{}」第 {} 张图（{}）",
                on.sheet.name,
                n + 1,
                describe(doc)
            );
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
                return Ok(Err(format!(
                    "{label}：series_in 要和 data 一起给（只换系列方向也要把 data 照原样写上）"
                )));
            }
            if e.title.is_none() && e.data.is_none() && e.kind.is_none() {
                return Ok(Err(format!(
                    "{label}：没有给要改的（title、data、type 至少一样）"
                )));
            }
            if (e.data.is_some() || e.kind.is_some()) && !doc.editable {
                return Ok(Err(format!(
                    "{label}：只有单一的二维柱形图、条形图、折线图、饼图能改数据和类型，这张只能改标题"
                )));
            }
            let kind = match e.kind.as_deref().map(kind_of).transpose() {
                Ok(k) => k,
                Err(why) => return Ok(Err(why)),
            };
            let mut what = vec![];
            let mut warnings = vec![];
            if let Some(t) = &e.title {
                what.push(if t.trim().is_empty() {
                    "去掉标题".to_string()
                } else {
                    format!("标题改成「{}」", t.trim())
                });
            }
            let series = match &e.data {
                Some(text) => {
                    let d = match plan.data(i, text, e.series_in.as_deref()) {
                        Ok(d) => d,
                        Err(why) => return Ok(Err(format!("{label}：{why}"))),
                    };
                    what.push(format!("数据改成 {}", d.text()));
                    match series_of(&mut cells, &d)? {
                        Ok(s) => Some(s),
                        Err(why) => return Ok(Err(format!("{label}：{why}"))),
                    }
                }
                None => None,
            };
            if let Some(k) = &kind {
                what.push(format!("类型改成{}", kind_label(k)));
            }
            let final_kind = kind.clone().unwrap_or_else(|| doc.kind.clone());
            let count = series.as_ref().map_or(doc.series.len(), Vec::len);
            if final_kind == "pie" && count > 1 {
                warnings.push(format!(
                    "{label}：饼图只画第一个系列，其余 {} 个没有放进去",
                    count - 1
                ));
            }
            Ok(Ok((
                Change {
                    sheet: i,
                    chart: n,
                    title: e.title.as_ref().map(|t| t.trim().to_string()),
                    series,
                    kind,
                },
                format!("{label}：{}", what.join("、")),
                warnings,
            )))
        })()?;
        match r {
            Ok((c, line, warnings)) => {
                if let Some(prev) = touched.insert((c.sheet, c.chart), "改") {
                    report.rejected.push(format!(
                        "表「{}」第 {} 张图在一批里既{prev}又改，请分开提交",
                        plan.all[c.sheet].sheet.name,
                        c.chart + 1
                    ));
                    continue;
                }
                report.preview.push(line);
                report.warnings.extend(warnings);
                changes.push(c);
            }
            Err(why) => report.rejected.push(why),
        }
    }

    for a in &req.add {
        check(cancel)?;
        match plan_add(&plan, &mut cells, &mut taken, a)? {
            Ok((c, line, warnings)) => {
                report.preview.push(line);
                report.warnings.extend(warnings);
                adds.push(c);
            }
            Err(why) => report.rejected.push(per_item(&a.sheet, why)),
        }
    }
    if !report.rejected.is_empty() {
        report.preview.clear();
        return Ok(report);
    }
    match write(&plan, bytes, &adds, &changes, &deletes, cancel)? {
        Ok((out, warnings)) => {
            report.warnings.extend(warnings);
            report.bytes = Some(out);
        }
        Err(why) => report.rejected.push(why),
    }
    Ok(report)
}

type Planned = std::result::Result<(NewChart, String, Vec<String>), String>;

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
    if model::protected(plan.pkg, &on.sheet)? {
        return Ok(Err(format!("表「{name}」设了保护，不能加图")));
    }
    let kind = match kind_of(&a.kind) {
        Ok(k) => k,
        Err(why) => return Ok(Err(format!("表「{name}」新建图：{why}"))),
    };
    let d = match plan.data(i, &a.data, a.series_in.as_deref()) {
        Ok(d) => d,
        Err(why) => return Ok(Err(format!("表「{name}」新建图：{why}"))),
    };
    let mut series = match series_of(cells, &d)? {
        Ok(s) => s,
        Err(why) => return Ok(Err(format!("表「{name}」新建图：{why}"))),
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
        return Ok(Err(format!(
            "表「{name}」新建图：size 的 cols 在 1–100、rows 在 1–500 之间"
        )));
    }
    let occupied = taken.entry(i).or_insert_with(|| rects(on));
    let (col0, row0) = match a.at.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        Some(at) => match parse_cell(at) {
            Some((c, r)) => (c - 1, r - 1),
            None => {
                return Ok(Err(format!(
                    "表「{name}」新建图：at「{at}」不是格子的位置（写 E2 这样的）"
                )));
            }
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
    let title = a
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(String::from);
    let shown = Area {
        first_col: col0 + 1,
        first_row: row0 + 1,
        last_col: col0 + size.cols,
        last_row: row0 + size.rows,
    };
    let line = format!(
        "表「{name}」新建{}{}：数据 {}，{} 个系列，放在 {shown}",
        kind_label(&kind),
        title
            .as_deref()
            .map_or(String::new(), |t| format!("「{t}」")),
        d.text(),
        series.len()
    );
    Ok(Ok((
        NewChart {
            sheet: i,
            kind,
            title,
            series,
            from: (col0, row0),
            to: (col0 + size.cols, row0 + size.rows),
        },
        line,
        warnings,
    )))
}

// ---------- 改已有的图 ----------

fn val_of(e: &El) -> Option<&str> {
    e.attr("val")
}

/// 改一张图的 XML：标题、数据、类型。交回新 XML 和提醒。
fn edited(
    xml: &str,
    c: &Change,
    label: &str,
) -> std::result::Result<(String, Vec<String>), String> {
    let bad = || format!("{label}的 XML 认不出，不能改");
    let root = parse(xml).ok_or_else(bad)?;
    let cp = root.prefix().to_string();
    let (ap, declare) = match root.prefix_for(super::pkg::A_NS) {
        Some(p) if !p.is_empty() => (p, false),
        _ => ("a:".to_string(), true),
    };
    let chart = root.child("chart").ok_or_else(bad)?;
    let mut p = Patches::default();
    let mut warnings = vec![];
    if let Some(t) = &c.title {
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
                // 只换字，标题的版式、位置、底色、字体（`c:layout`、`c:overlay`、`c:spPr`、`c:txPr`）照旧。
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
            if let Some(d) = deleted.filter(|d| val_of(d) != Some("0")) {
                p.put(d.start, d.end, format!("<{cp}autoTitleDeleted val=\"0\"/>"));
            }
        }
    }
    if c.series.is_some() || c.kind.is_some() {
        let area = chart.child("plotArea").ok_or_else(bad)?;
        let plots = model::plots(chart);
        let [plot] = plots.as_slice() else {
            return Err(bad());
        };
        let old_kind = plot_kind(plot).ok_or_else(bad)?;
        let new_kind = c.kind.as_deref().unwrap_or(old_kind);
        let element = |k: &str| match k {
            "column" | "bar" => "barChart",
            "line" => "lineChart",
            _ => "pieChart",
        };
        let same_element = element(old_kind) == element(new_kind);
        let olds: Vec<&El> = plot.kids("ser").collect();
        let mut target = c.series.as_ref().map_or(olds.len(), Vec::len);
        if new_kind == "pie" {
            target = target.min(1);
        }
        // 新系列的编号避开整张图里用过的：别的绘图元素里的、`c:extLst` 里藏起来的
        // （`c15:filteredBarSeries` 这类）都算。
        let mut every = vec![];
        root.all("ser", &mut every);
        let next_of = |tag: &str| {
            every
                .iter()
                .filter_map(|s| {
                    s.child(tag)
                        .and_then(val_of)
                        .and_then(|v| v.parse::<u32>().ok())
                })
                .max()
                .map_or(0, |m| m + 1)
        };
        let mut next_idx = next_of("idx");
        let mut next_order = next_of("order");
        let mut sers = String::new();
        let mut dropped: Vec<&'static str> = vec![];
        for k in 0..target {
            let new = c.series.as_ref().map(|s| &s[k]);
            match olds.get(k) {
                Some(old) => {
                    let (x, d) = build::merged_ser(&cp, old, xml, new_kind, new, !same_element);
                    sers.push_str(&x);
                    dropped.extend(d);
                }
                None => {
                    sers.push_str(&build::ser_xml(
                        &cp,
                        new_kind,
                        next_idx,
                        next_order,
                        new.expect("新系列来自 data"),
                    ));
                    next_idx += 1;
                    next_order += 1;
                }
            }
        }
        if same_element {
            match (olds.first(), olds.last()) {
                (Some(a), Some(b)) => p.put(a.start, b.end, sers),
                _ => {
                    let stop = [
                        "dLbls",
                        "gapWidth",
                        "overlap",
                        "serLines",
                        "dropLines",
                        "hiLowLines",
                        "upDownBars",
                        "marker",
                        "smooth",
                        "firstSliceAng",
                        "axId",
                        "extLst",
                    ];
                    let at = plot
                        .children
                        .iter()
                        .find(|x| stop.contains(&x.local()))
                        .map_or(plot.inner_end, |x| x.start);
                    p.put(at, at, sers);
                }
            }
            if old_kind != new_kind {
                // 柱形图 ↔ 条形图：换方向和两根轴的位置。
                let dir = plot.child("barDir").ok_or_else(bad)?;
                let v = if new_kind == "bar" { "bar" } else { "col" };
                p.put(dir.start, dir.end, format!("<{cp}barDir val=\"{v}\"/>"));
                axis_positions(&mut p, area, &cp, new_kind);
            }
        } else {
            let grouping = plot.child("grouping").and_then(val_of);
            let old_ax: Vec<u32> = plot
                .kids("axId")
                .filter_map(|a| val_of(a).and_then(|v| v.parse::<u32>().ok()))
                .collect();
            if plot.child("dLbls").is_some() {
                dropped.push("数据标签");
            }
            let mut text;
            if new_kind == "pie" {
                text = build::plot_xml(&cp, new_kind, &sers, None, None);
                for ax in area.children.iter().filter(|x| x.local().ends_with("Ax")) {
                    p.put(ax.start, ax.end, "");
                }
            } else if old_kind == "pie" {
                let mut used: Vec<u32> = vec![];
                let mut ids = vec![];
                root.all("axId", &mut ids);
                used.extend(
                    ids.iter()
                        .filter_map(|a| val_of(a).and_then(|v| v.parse::<u32>().ok())),
                );
                let mut a = build::AXES.0;
                while used.contains(&a) || used.contains(&(a + 1)) {
                    a += 2;
                }
                text = build::plot_xml(&cp, new_kind, &sers, Some((a, a + 1)), None);
                text.push_str(&build::axes_xml(&cp, new_kind, (a, a + 1)));
            } else {
                let [x, y, ..] = old_ax.as_slice() else {
                    return Err(bad());
                };
                text = build::plot_xml(&cp, new_kind, &sers, Some((*x, *y)), grouping);
                axis_positions(&mut p, area, &cp, new_kind);
            }
            p.put(plot.start, plot.end, text);
        }
        dropped.sort_unstable();
        dropped.dedup();
        if !dropped.is_empty() {
            warnings.push(format!(
                "{label}：换了类型，原来的{}没有带过去",
                dropped.join("、")
            ));
        }
    }
    let out = p.apply(xml).ok_or_else(bad)?;
    Ok((out, warnings))
}

/// 坐标轴的位置：条形图的分类轴在左、数值轴在下，别的反过来。
fn axis_positions(p: &mut Patches, area: &El, cp: &str, kind: &str) {
    let (cat, val) = if kind == "bar" {
        ("l", "b")
    } else {
        ("b", "l")
    };
    for ax in &area.children {
        let want = match ax.local() {
            "catAx" | "dateAx" => cat,
            "valAx" => val,
            _ => continue,
        };
        if let Some(pos) = ax.child("axPos")
            && val_of(pos) != Some(want)
        {
            p.put(pos.start, pos.end, format!("<{cp}axPos val=\"{want}\"/>"));
        }
    }
}

// ---------- 写出 ----------

/// 关系文件里加、删几条。
#[derive(Default)]
struct RelEdit {
    remove: Vec<String>,
    add: Vec<(String, String, String)>,
}

fn rels_with(old: Option<&str>, edit: &RelEdit) -> std::result::Result<String, String> {
    let bad = || "关系文件认不出，不能改".to_string();
    let added: String = edit
        .add
        .iter()
        .map(|(id, ty, target)| {
            format!(
                "<Relationship Id=\"{}\" Type=\"{ty}\" Target=\"{}\"/>",
                esc_attr(id),
                esc_attr(target)
            )
        })
        .collect();
    match old {
        None => Ok(format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"{PKG_REL_NS}\">{added}</Relationships>"
        )),
        Some(xml) => {
            let root = parse(xml).ok_or_else(bad)?;
            let mut p = Patches::default();
            for r in root.kids("Relationship") {
                if r.attr("Id")
                    .is_some_and(|id| edit.remove.iter().any(|x| x == id))
                {
                    p.put(r.start, r.end, "");
                }
            }
            if !added.is_empty() {
                if root.empty {
                    let open = &xml[root.start..root.end];
                    let open = open.trim_end_matches("/>").trim_end();
                    p.put(
                        root.start,
                        root.end,
                        format!("{open}>{added}</{}>", root.name),
                    );
                } else {
                    p.put(root.inner_end, root.inner_end, added);
                }
            }
            p.apply(xml).ok_or_else(bad)
        }
    }
}

fn free_id(ids: &HashSet<String>) -> String {
    (1..)
        .map(|n| format!("rId{n}"))
        .find(|id| !ids.contains(id))
        .unwrap()
}

/// 新部件的编号：`xl/charts/chart{N}.xml` 里没用过的。
fn free_part(pkg: &Pkg<'_>, used: &HashSet<String>, stem: &str) -> String {
    let max = pkg
        .names
        .iter()
        .chain(used.iter())
        .filter_map(|n| {
            let l = n.to_lowercase();
            l.strip_prefix(&stem.to_lowercase())?
                .strip_suffix(".xml")?
                .parse::<u32>()
                .ok()
        })
        .max()
        .unwrap_or(0);
    (max + 1..)
        .map(|k| format!("{stem}{k}.xml"))
        .find(|n| !pkg.has(n) && !used.contains(n))
        .unwrap()
}

/// 工作表 XML 里放 `<drawing r:id>` 的位置：这些元素前面（schema 的先后），都没有就在末尾。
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
    "AlternateContent",
];

fn with_drawing(xml: &str, rid: &str) -> std::result::Result<String, String> {
    let bad = || "工作表的 XML 认不出，不能加图".to_string();
    let root = crate::xml::patch::shallow(xml).ok_or_else(bad)?;
    let pfx = root.prefix();
    let (rp, decl) = match root.prefix_for(REL_NS) {
        Some(p) if !p.is_empty() => (p, String::new()),
        _ => ("r:".to_string(), format!(" xmlns:r=\"{REL_NS}\"")),
    };
    let el = format!("<{pfx}drawing{decl} {rp}id=\"{}\"/>", esc_attr(rid));
    let at = root
        .children
        .iter()
        .find(|c| AFTER_DRAWING.contains(&c.local()))
        .map_or(root.inner_end, |c| c.start);
    let mut p = Patches::default();
    p.put(at, at, el);
    p.apply(xml).ok_or_else(bad)
}

/// 元素和它里面所有带前缀的属性里，值是 `ids` 里某个关系编号的（`r:id`、`r:embed`、`r:link` 这类）。
fn rel_ids_in(e: &El, ids: &HashSet<&str>, out: &mut HashSet<String>) {
    for (k, v) in &e.attrs {
        if k.contains(':') && !k.starts_with("xmlns") && ids.contains(v.as_str()) {
            out.insert(v.clone());
        }
    }
    for c in &e.children {
        rel_ids_in(c, ids, out);
    }
}

/// 去掉工作表 XML 里指着 `rids` 的 `<drawing r:id>`。
fn without_drawing(xml: &str, rids: &[String]) -> std::result::Result<String, String> {
    let bad = || "工作表的 XML 认不出，不能删图".to_string();
    let root = crate::xml::patch::shallow(xml).ok_or_else(bad)?;
    let mut p = Patches::default();
    for c in root.kids("drawing") {
        if c.attr("id").is_some_and(|id| rids.iter().any(|r| r == id)) {
            p.put(c.start, c.end, "");
        }
    }
    p.apply(xml).ok_or_else(bad)
}

/// 内容类型：去掉删了的部件的 Override，加上新部件的。
fn content_types(
    xml: &str,
    removed: &HashSet<String>,
    added: &[(String, &str)],
) -> std::result::Result<String, String> {
    let bad = || "内容类型认不出，不能改".to_string();
    let root = parse(xml).ok_or_else(bad)?;
    let mut p = Patches::default();
    let gone: HashSet<String> = removed
        .iter()
        .map(|r| format!("/{}", r.to_lowercase()))
        .collect();
    for o in root.kids("Override") {
        if o.attr("PartName")
            .is_some_and(|n| gone.contains(&n.to_lowercase()))
        {
            p.put(o.start, o.end, "");
        }
    }
    let new: String = added
        .iter()
        .map(|(part, ct)| {
            format!(
                "<Override PartName=\"/{}\" ContentType=\"{ct}\"/>",
                esc_attr(part)
            )
        })
        .collect();
    if !new.is_empty() {
        p.put(root.inner_end, root.inner_end, new);
    }
    p.apply(xml).ok_or_else(bad)
}

type Written = std::result::Result<(Vec<u8>, Vec<String>), String>;

fn write(
    plan: &Plan<'_>,
    bytes: &[u8],
    adds: &[NewChart],
    changes: &[Change],
    deletes: &[(usize, usize)],
    cancel: Option<&Cancel>,
) -> Result<Written> {
    let pkg = plan.pkg;
    let mut warnings = vec![];
    let mut modified: HashMap<String, String> = HashMap::new();
    let mut created: Vec<(String, String)> = vec![];
    let mut new_types: Vec<(String, &str)> = vec![];
    let mut used: HashSet<String> = HashSet::new();
    let mut rel_edits: std::collections::BTreeMap<String, RelEdit> = Default::default();
    let mut drawing_patches: HashMap<String, Patches> = HashMap::new();
    let mut dropped_charts: Vec<String> = vec![];

    // 改图：只改那张图的 chart 部件。
    for c in changes {
        check(cancel)?;
        let on = &plan.all[c.sheet];
        let placed = &on.charts[c.chart];
        let label = format!("表「{}」第 {} 张图", on.sheet.name, c.chart + 1);
        let xml = pkg.read(&placed.part)?.ok_or_else(damaged)?;
        match edited(&xml, c, &label) {
            Ok((new, w)) => {
                warnings.extend(w);
                modified.insert(placed.part.clone(), new);
            }
            Err(why) => return Ok(Err(why)),
        }
    }

    // 删图：去掉锚点；锚点里用到的关系（图、组合外的图片这类）没有留下的东西再用时一起去掉，指着的部件放进
    // 待删的队列（没有别的关系再指着时连同它独有的部件去掉）。一张表上的东西删光了、又没在这张表上新建时，
    // 整个 drawing 去掉：表 XML 里的 `<drawing r:id>`、表的这条关系一起去掉，drawing 部件进待删的队列。
    let mut by_sheet: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
    for &(i, n) in deletes {
        by_sheet
            .entry(i)
            .or_default()
            .push(plan.all[i].charts[n].obj);
    }
    for (i, mut objs) in by_sheet {
        check(cancel)?;
        objs.sort_unstable();
        objs.dedup();
        let on = &plan.all[i];
        let d = on.drawing.as_ref().ok_or_else(damaged)?;
        let ids: HashSet<&str> = d.rels.iter().map(|r| r.id.as_str()).collect();
        let used = |k: usize| {
            let mut out = HashSet::new();
            rel_ids_in(&d.root.children[k], &ids, &mut out);
            out
        };
        if objs.len() == d.objs.len() && !adds.iter().any(|a| a.sheet == i) {
            let sheet_part = on.sheet.part.clone().ok_or_else(damaged)?;
            let gone: Vec<String> = pkg
                .rels(&sheet_part)?
                .into_iter()
                .filter(|r| {
                    !r.external && r.is("drawing") && r.target.eq_ignore_ascii_case(&d.part)
                })
                .map(|r| r.id)
                .collect();
            let xml = pkg.read(&sheet_part)?.ok_or_else(damaged)?;
            match without_drawing(&xml, &gone) {
                Ok(x) => {
                    modified.insert(sheet_part.clone(), x);
                }
                Err(why) => return Ok(Err(why)),
            }
            rel_edits
                .entry(rels_of(&sheet_part))
                .or_default()
                .remove
                .extend(gone);
            dropped_charts.push(d.part.clone());
            continue;
        }
        let keep: HashSet<String> = (0..d.objs.len())
            .filter(|k| !objs.contains(k))
            .flat_map(used)
            .collect();
        let patches = drawing_patches.entry(d.part.clone()).or_default();
        let mut dropped: HashSet<String> = HashSet::new();
        for &k in &objs {
            patches.put(d.objs[k].start, d.objs[k].end, "");
            dropped.extend(used(k).into_iter().filter(|r| !keep.contains(r)));
        }
        for r in d.rels.iter().filter(|r| dropped.contains(&r.id)) {
            rel_edits
                .entry(rels_of(&d.part))
                .or_default()
                .remove
                .push(r.id.clone());
            if !r.external {
                dropped_charts.push(r.target.clone());
            }
        }
    }

    // 新建：每张表一份 drawing（没有就新建），图追加在最后。
    let mut by_sheet: Vec<usize> = adds.iter().map(|a| a.sheet).collect();
    by_sheet.sort_unstable();
    by_sheet.dedup();
    for i in by_sheet {
        check(cancel)?;
        let on = &plan.all[i];
        let sheet_part = on.sheet.part.clone().ok_or_else(damaged)?;
        let mine: Vec<&NewChart> = adds.iter().filter(|a| a.sheet == i).collect();
        let (drawing_part, xp, mut next_id, mut rel_ids, existing) = match &on.drawing {
            Some(d) => {
                let mut ids = vec![];
                d.root.all("cNvPr", &mut ids);
                let max = ids
                    .iter()
                    .filter_map(|e| e.attr("id").and_then(|v| v.parse::<u32>().ok()))
                    .max()
                    .unwrap_or(1);
                let rel_ids: HashSet<String> = d.rels.iter().map(|r| r.id.clone()).collect();
                (
                    d.part.clone(),
                    d.root.prefix().to_string(),
                    max + 1,
                    rel_ids,
                    true,
                )
            }
            None => {
                let part = free_part(pkg, &used, "xl/drawings/drawing");
                used.insert(part.clone());
                (part, "xdr:".to_string(), 2, HashSet::new(), false)
            }
        };
        let mut anchors = String::new();
        for a in mine {
            let chart_part = free_part(pkg, &used, "xl/charts/chart");
            used.insert(chart_part.clone());
            let rid = free_id(&rel_ids);
            rel_ids.insert(rid.clone());
            created.push((
                chart_part.clone(),
                build::chart_xml(&a.kind, a.title.as_deref(), &a.series),
            ));
            new_types.push((chart_part.clone(), CHART_CT));
            rel_edits
                .entry(rels_of(&drawing_part))
                .or_default()
                .add
                .push((
                    rid.clone(),
                    CHART_TYPE.into(),
                    relative(&drawing_part, &chart_part),
                ));
            anchors.push_str(&build::anchor_xml(&xp, a.from, a.to, next_id, &rid));
            next_id += 1;
        }
        if existing {
            let d = on.drawing.as_ref().unwrap();
            let root = &d.root;
            let patches = drawing_patches.entry(d.part.clone()).or_default();
            if root.empty {
                let open = d.xml[root.start..root.end]
                    .trim_end_matches("/>")
                    .trim_end();
                patches.put(
                    root.start,
                    root.end,
                    format!("{open}>{anchors}</{}>", root.name),
                );
            } else {
                patches.put(root.inner_end, root.inner_end, anchors);
            }
        } else {
            created.push((drawing_part.clone(), build::drawing_xml(&anchors)));
            new_types.push((drawing_part.clone(), DRAWING_CT));
            let sheet_rels = pkg.rels(&sheet_part)?;
            let ids: HashSet<String> = sheet_rels.iter().map(|r| r.id.clone()).collect();
            let rid = free_id(&ids);
            rel_edits
                .entry(rels_of(&sheet_part))
                .or_default()
                .add
                .push((
                    rid.clone(),
                    DRAWING_TYPE.into(),
                    relative(&sheet_part, &drawing_part),
                ));
            let xml = pkg.read(&sheet_part)?.ok_or_else(damaged)?;
            match with_drawing(&xml, &rid) {
                Ok(x) => {
                    modified.insert(sheet_part.clone(), x);
                }
                Err(why) => return Ok(Err(why)),
            }
        }
    }

    for (part, patches) in drawing_patches {
        let d = plan
            .all
            .iter()
            .filter_map(|s| s.drawing.as_ref())
            .find(|d| d.part == part)
            .ok_or_else(damaged)?;
        match patches.apply(&d.xml) {
            Some(x) => {
                modified.insert(part, x);
            }
            None => return Ok(Err("drawing 认不出，不能改".into())),
        }
    }
    for (rels, edit) in &rel_edits {
        let old = pkg.read(rels)?;
        match rels_with(old.as_deref(), edit) {
            Ok(x) => {
                if old.is_some() {
                    modified.insert(rels.clone(), x);
                } else {
                    created.push((rels.clone(), x));
                }
            }
            Err(why) => return Ok(Err(why)),
        }
    }

    // 删了关系的 chart 部件：别的关系都不再指着它时去掉，连同它独有的部件。
    let mut removed: HashSet<String> = HashSet::new();
    let mut queue = dropped_charts;
    while let Some(part) = queue.pop() {
        check(cancel)?;
        if removed.contains(&part) || !pkg.has(&part) {
            continue;
        }
        if referenced(pkg, &part, &modified, &removed)? {
            continue;
        }
        removed.insert(part.clone());
        let rels = rels_of(&part);
        if pkg.has(&rels) {
            for r in pkg.rels(&part)? {
                if !r.external {
                    queue.push(r.target);
                }
            }
            removed.insert(rels);
        }
    }
    for part in &removed {
        modified.remove(part);
    }

    let types = pkg.content_types()?;
    if !removed.is_empty() || !new_types.is_empty() {
        match content_types(&types, &removed, &new_types) {
            Ok(x) => {
                modified.insert(CONTENT_TYPES.into(), x);
            }
            Err(why) => return Ok(Err(why)),
        }
    }

    // 写 ZIP：删的跳过，改的重写，别的原压缩字节复制，新部件在最后。
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|_| damaged())?;
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let failed = |_| Error::Damaged { part: "工作簿" };
    for idx in 0..zip.len() {
        check(cancel)?;
        let name = zip
            .name_for_index(idx)
            .ok_or_else(damaged)?
            .map_err(|_| damaged())?
            .to_string();
        let actual = |set: &HashMap<String, String>| {
            set.iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(&name))
                .map(|(_, v)| v.clone())
        };
        if removed.iter().any(|r| r.eq_ignore_ascii_case(&name)) {
            continue;
        }
        match actual(&modified) {
            Some(text) => {
                w.start_file(name, opts).map_err(failed)?;
                w.write_all(text.as_bytes()).map_err(|_| damaged())?;
            }
            None => {
                let f = zip.by_index_raw(idx).map_err(|_| damaged())?;
                w.raw_copy_file(f).map_err(failed)?;
            }
        }
    }
    for (name, text) in created {
        w.start_file(name, opts).map_err(failed)?;
        w.write_all(text.as_bytes()).map_err(|_| damaged())?;
    }
    let out = w.finish().map_err(failed)?.into_inner();
    Ok(Ok((out, warnings)))
}

/// 还有没有别的关系指着这个部件（改过的关系按改后的算，删掉的不算）。
fn referenced(
    pkg: &Pkg<'_>,
    part: &str,
    modified: &HashMap<String, String>,
    removed: &HashSet<String>,
) -> Result<bool> {
    for name in &pkg.names {
        if !name.ends_with(".rels") || removed.contains(name) {
            continue;
        }
        let owner = {
            let (dir, file) = name.rsplit_once('/').unwrap_or(("", name));
            let dir = dir.strip_suffix("_rels").unwrap_or(dir);
            format!("{dir}{}", file.strip_suffix(".rels").unwrap_or(file))
        };
        if removed.contains(&owner) {
            continue;
        }
        let xml = match modified.get(name) {
            Some(x) => x.clone(),
            None => pkg.read(name)?.unwrap_or_default(),
        };
        if parse_rels(&xml, dir_of(&owner))
            .iter()
            .any(|r| !r.external && r.target.eq_ignore_ascii_case(part))
        {
            return Ok(true);
        }
    }
    Ok(false)
}
