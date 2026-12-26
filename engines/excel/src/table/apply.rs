//! 规划和写出：照 `docs/design.md` §8.6 的先后（删透视表 → 删表格对象 → 改 → 新建 → 改透视表 → 新建透视表）把每一项换成预览和要写的东西，
//! 写不了的在这里拒绝；整批通过才写新文件。写的时候先写格子（表头改写成列名、汇总行），再换表格部件和表上的
//! `tableParts`，再把整份的结构化引用改一遍（改名、删表格），最后打包：只重写动过的部件，别的按原压缩字节复制。

use super::names::SameText;
use super::names::{HeaderCell, column_names, default_table_name, header_cell, table_name_problem};
use super::objects::{self, NewTable, TABLE_CT, TABLE_REL, TotalCell};
use super::{AddTable, EditTable, TableRequest, Total, pivot, pivot_edit};
use crate::addr::{Area, MAX_COL, MAX_ROW, cell_name, col_name, col_number};
use crate::cancel::check;
use crate::edit::ooxml::{Put, drop_calc_chain, put_cells, recalc_on_open};
use crate::edit::{EditResult, Item as Entry, Kind, Report};
use crate::pkg::{
    CONTENT_TYPES, NewPart, PKG_REL_NS, Package, Repack, SheetKind, SheetPart, damaged, relative,
    rels_edited, rels_of, repack, types_edited,
};
use crate::structured::{self, Geom, Item, Spot, SpotKind};
use crate::tables::{TableXml, parse_table};
use crate::xml::ooxml_unescape;
use crate::xml::patch::{Patches, parse};
use crate::{Book, Cancel, Open, Result, Sheet, Value};
use std::collections::{HashMap, HashSet};

/// 一张表的关系要改的：去掉的关系号、加的关系 (号, 类型, 目标, 外部的)。
pub(super) type RelChanges = (Vec<String>, Vec<(String, String, String, bool)>);

/// 已有的一个表格对象部件。
struct Tab {
    part: String,
    sheet: usize,
    /// 表的关系里指着它的编号。
    rid: String,
    xml: String,
    now: TableXml,
    id: u32,
}

impl Tab {
    /// 解码过的列名。
    fn columns(&self) -> Vec<String> {
        self.now
            .columns
            .iter()
            .map(|c| ooxml_unescape(&c.name))
            .collect()
    }
}

/// 新建的一个表格对象。
struct Added {
    sheet: usize,
    part: String,
    rid: String,
    xml: String,
}

/// 读进来的整份：表、表格对象、名称、透视表，和按需读的格子。
pub(super) struct State<'a> {
    pub(super) pkg: &'a Package<'a>,
    pub(super) book: Book,
    pub(super) sheets: Vec<SheetPart>,
    tabs: Vec<Tab>,
    defined: Vec<String>,
    pub(super) pivots: Vec<pivot::PivotPart>,
    uses: Vec<pivot::PivotUse>,
    /// 这一批删、改的透视表清掉的格子：(表, 范围)。
    pub(super) cleared: Vec<(usize, Area)>,
    /// 表格对象上的切片器：(表格 `id`, 列 `id`)。
    slicers: Vec<(u32, u32)>,
    /// 每张表自己的筛选范围。
    filters: Vec<Option<Area>>,
    /// 样式表里自定义的表格样式。
    custom_styles: Vec<String>,
    read: HashMap<usize, Sheet>,
    /// 整份的公式（规划时查「用着吗」用），第一次要时读。
    formulas: Option<Vec<(Spot, String)>>,
    pub(super) cancel: Option<&'a Cancel>,
}

impl State<'_> {
    pub(super) fn sheet(&mut self, i: usize) -> Result<&Sheet> {
        if !self.read.contains_key(&i) {
            let s = self.book.sheet(&self.sheets[i].name)?;
            self.read.insert(i, s);
        }
        Ok(&self.read[&i])
    }

    pub(super) fn formulas(&mut self) -> Result<&[(Spot, String)]> {
        if self.formulas.is_none() {
            let mut all = vec![];
            structured::sweep(self.pkg, &HashMap::new(), self.cancel, &mut |spot, f| {
                all.push((spot.clone(), f.to_string()));
                None
            })?;
            self.formulas = Some(all);
        }
        Ok(self.formulas.as_deref().unwrap_or_default())
    }

    /// 用着表格 `table` 的列 `col` 的地方（前几处）。透视表用着同名字段也算。
    fn column_users(&mut self, table: &str, col: &str) -> Result<Vec<String>> {
        let mut out: Vec<String> = self
            .formulas()?
            .iter()
            .filter(|(s, f)| structured::uses_column(f, table, s.own.as_deref(), col))
            .map(|(s, _)| s.label())
            .collect();
        out.extend(
            self.uses
                .iter()
                .filter(|p| {
                    p.source_name.as_deref().is_some_and(|n| n.same_text(table)) && p.uses(col)
                })
                .map(|p| format!("透视表「{}」", p.name)),
        );
        out.dedup();
        Ok(out)
    }

    fn find_tab(&self, name: &str) -> std::result::Result<usize, String> {
        let want = name.trim();
        self.tabs
            .iter()
            .position(|t| t.now.name.same_text(want) || t.now.display_name.same_text(want))
            .ok_or_else(|| {
                if self.tabs.is_empty() {
                    format!("没有叫「{want}」的表格对象：这份文件里没有表格对象")
                } else {
                    let have: Vec<&str> = self.tabs.iter().map(|t| t.now.name.as_str()).collect();
                    format!("没有叫「{want}」的表格对象：有「{}」", have.join("」「"))
                }
            })
    }

    fn sheet_index(&self, want: &str) -> std::result::Result<usize, String> {
        let want = want.trim();
        let work: Vec<usize> = (0..self.sheets.len())
            .filter(|&i| self.sheets[i].kind == SheetKind::Work)
            .collect();
        if want.is_empty() {
            if work.len() == 1 {
                return Ok(work[0]);
            }
            return Err(format!(
                "sheet 要写表名：有「{}」",
                self.sheets
                    .iter()
                    .map(|s| s.name.as_str())
                    .collect::<Vec<_>>()
                    .join("」「")
            ));
        }
        let names = self.sheets.iter().map(|s| s.name.as_str());
        let i = crate::book::pick_sheet(names, want).ok_or_else(|| {
            format!(
                "没有叫「{want}」的表：有「{}」",
                self.sheets
                    .iter()
                    .map(|s| s.name.as_str())
                    .collect::<Vec<_>>()
                    .join("」「")
            )
        })?;
        if self.sheets[i].kind != SheetKind::Work {
            return Err(format!(
                "「{}」是图表页，放不了表格对象",
                self.sheets[i].name
            ));
        }
        Ok(i)
    }
}

/// 范围的写法：`A2:E20`（整行整列、超出边界的不认）。
pub(super) fn parse_range(text: &str) -> Option<Area> {
    let t = text.trim().to_ascii_uppercase().replace('$', "");
    let (a, b) = t.split_once(':').unwrap_or((&t, &t));
    let p = |s: &str| crate::addr::parse_cell(s.trim());
    let ((c1, r1), (c2, r2)) = (p(a)?, p(b)?);
    if c1.max(c2) > MAX_COL || r1.max(r2) > MAX_ROW {
        return None;
    }
    Some(Area {
        first_col: c1.min(c2),
        first_row: r1.min(r2),
        last_col: c1.max(c2),
        last_row: r1.max(r2),
    })
}

/// 内置的表格样式名。
fn builtin_style(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let range = |prefix: &str, max: u32| {
        n.strip_prefix(prefix)
            .and_then(|k| k.parse::<u32>().ok())
            .is_some_and(|k| (1..=max).contains(&k))
    };
    range("tablestylelight", 21) || range("tablestylemedium", 28) || range("tablestyledark", 11)
}

/// 一批里的工作：格子、表格部件、表上的 `tableParts`、改名、删除、透视缓存。
#[derive(Default)]
struct Work {
    cells: Vec<(String, u32, u32, Put)>,
    /// 改过的已有表格部件（部件 → XML）。
    tables: HashMap<String, String>,
    added: Vec<Added>,
    deleted: Vec<usize>,
    /// 这一批改过范围、开关过汇总行的表格对象 → 改完的范围（含汇总行），后面的改、建照它比。
    moved: HashMap<usize, Area>,
    renames: Vec<(String, String)>,
    /// 表 → 要放出来的行。
    unhide: HashMap<usize, Vec<u32>>,
    /// 透视缓存部件 → (worksheetSource 要设的属性)。
    caches: HashMap<String, Vec<(&'static str, Option<String>)>>,
    /// 数据源（表格对象）的数据区变了、要打开时刷新的透视缓存部件。
    refresh: HashSet<String>,
    style_note: bool,
    /// 删的表格对象名 → `delete_tables` 第几项；改名的旧名 → `edit_tables` 第几项（跟着改的公式挂在哪）。
    deleted_op: Vec<(String, usize)>,
    renamed_op: Vec<(String, usize)>,
}

/// 参数的组照清单的先后（`items` 照它排）。
const GROUPS: [&str; 6] = [
    "add_tables",
    "edit_tables",
    "delete_tables",
    "add_pivots",
    "edit_pivots",
    "delete_pivots",
];

/// 请求里一项：表格对象、透视表的名字。
pub(super) fn item(op: &str, k: usize, sheet: &str, name: &str) -> Entry {
    let kind = if op.ends_with("pivots") {
        Kind::Pivot
    } else {
        Kind::Table
    };
    Entry::new(op, k, kind, sheet, name)
}

/// 预览的几行记到这一项上；透视表的数据源跟着改的是 follow（透视表在哪张表上这里不知道，不给表名）。
fn lines(report: &mut Report, it: &Entry, preview: Vec<String>) {
    for line in preview {
        let pivot = line
            .strip_prefix("透视表「")
            .and_then(|r| r.split_once('」'))
            .filter(|(_, rest)| rest.starts_with("的数据源"))
            .map(|(n, _)| n.to_string());
        match pivot {
            Some(n) => {
                report.follow(Entry::new(&it.op, it.index, Kind::Pivot, "", n), line);
            }
            None => report.done(it.clone(), line),
        }
    }
}

pub(super) fn run(bytes: &[u8], open: &Open<'_>, req: &TableRequest) -> Result<EditResult> {
    let cancel = open.cancel;
    let pkg = Package::open(bytes, open.limits.max_part)?.cached();
    let mut st = read_state(&pkg, bytes, open)?;
    let mut report = Report::default();
    let mut work = Work::default();

    // 名字：这一刻还在的表格对象名，这一批删掉、改掉的旧名（不许再起）。
    let mut live: Vec<String> = st.tabs.iter().map(|t| t.now.name.clone()).collect();
    let mut retired: Vec<String> = vec![];
    let mut touched: HashSet<String> = HashSet::new();
    let mut next_id = st.tabs.iter().map(|t| t.id).max().unwrap_or(0);
    // 这一批新建的占的地方：(表, 范围)
    let mut taken: Vec<(usize, Area)> = vec![];

    // 1. 删透视表
    let gone = pivot::plan_deletes(&mut st, req, &mut report, &mut work.cells)?;

    // 2. 删表格对象
    for (k, name) in req.delete_tables.iter().enumerate() {
        check(cancel)?;
        let i = match st.find_tab(name) {
            Ok(i) => i,
            Err(why) => {
                report.reject(item("delete_tables", k, "", name), why);
                continue;
            }
        };
        let t = &st.tabs[i];
        let tname = t.now.name.clone();
        let sheet = st.sheets[t.sheet].name.clone();
        let it = item("delete_tables", k, &sheet, &tname);
        if !touched.insert(tname.to_lowercase()) {
            report.reject(it, format!("表格对象「{tname}」在一批里出现了两次"));
            continue;
        }
        if let Some(why) = blocked(&mut st, i)? {
            report.reject(it, why);
            continue;
        }
        let t = &st.tabs[i];
        if st.slicers.iter().any(|(id, _)| *id == t.id) {
            report.reject(
                it,
                format!("表格对象「{tname}」上有切片器，不能删：先在 Excel 里删掉切片器"),
            );
            continue;
        }
        report.done(
            it.clone().before(t.now.area.to_string()),
            format!(
                "表格对象「{tname}」（「{sheet}」{}）变回普通区域",
                t.now.area
            ),
        );
        work.deleted_op.push((tname.clone(), k));
        // 以它为数据源的透视表改成表名加范围（不含汇总行）
        let data = Area {
            last_row: t.now.area.last_row - t.now.totals,
            ..t.now.area
        };
        for p in st.uses.iter().filter(|p| {
            p.source_name
                .as_deref()
                .is_some_and(|n| n.same_text(&tname))
        }) {
            lines(
                &mut report,
                &it,
                vec![format!(
                    "透视表「{}」的数据源改成 表「{sheet}」{data}",
                    p.name
                )],
            );
            work.caches.insert(
                p.cache.clone(),
                vec![
                    ("name", None),
                    ("ref", Some(data.to_string())),
                    ("sheet", Some(sheet.clone())),
                ],
            );
        }
        if !objects::filter_columns(&t.xml).is_empty() {
            let rows: Vec<u32> =
                (t.now.area.first_row + t.now.header..=t.now.area.last_row).collect();
            work.unhide.entry(t.sheet).or_default().extend(rows);
            report.warn(
                "delete_tables",
                k,
                format!("表格对象「{tname}」的筛选去掉了，筛选藏起来的行都显示出来"),
            );
        }
        work.style_note = true;
        live.retain(|n| !n.same_text(&tname));
        retired.push(tname);
        work.deleted.push(i);
    }

    // 3. 改表格对象
    for (k, e) in req.edit_tables.iter().enumerate() {
        check(cancel)?;
        let i = match st.find_tab(&e.table) {
            Ok(i) => i,
            Err(why) => {
                report.reject(item("edit_tables", k, "", &e.table), why);
                continue;
            }
        };
        let tname = st.tabs[i].now.name.clone();
        let sheet = st.sheets[st.tabs[i].sheet].name.clone();
        let it = item("edit_tables", k, &sheet, &tname);
        if !touched.insert(tname.to_lowercase()) {
            report.reject(it, format!("表格对象「{tname}」在一批里出现了两次"));
            continue;
        }
        if let Some(why) = blocked(&mut st, i)? {
            report.reject(it, why);
            continue;
        }
        match edit_one(&mut st, i, e, &live, &retired, &taken, &mut work)? {
            Ok(done) => {
                let part = &st.tabs[i].part;
                if let Some(now) = work.tables.get(part).and_then(|x| parse_table(x)) {
                    work.moved.insert(i, now.area);
                }
                lines(&mut report, &it, done.preview);
                for w in done.warnings {
                    report.warn("edit_tables", k, w);
                }
                if let Some(new) = &done.renamed {
                    live.retain(|n| !n.same_text(&tname));
                    live.push(new.clone());
                    retired.push(tname.clone());
                    work.renamed_op.push((tname.clone(), k));
                }
            }
            Err(why) => report.reject(it, why),
        }
    }

    // 4. 新建表格对象
    for (k, a) in req.add_tables.iter().enumerate() {
        check(cancel)?;
        match add_one(&mut st, a, &live, &retired, &taken, &mut next_id, &work)? {
            Ok(done) => {
                let sheet = st.sheets[done.added.sheet].name.clone();
                let it = item("add_tables", k, &sheet, &done.name);
                lines(&mut report, &it, done.preview);
                for w in done.warnings {
                    report.warn("add_tables", k, w);
                }
                live.push(done.name.clone());
                taken.push((done.added.sheet, done.area));
                work.cells.extend(done.cells);
                work.added.push(done.added);
            }
            Err(why) => {
                let at = a.name.clone().unwrap_or_else(|| a.range.clone());
                report.reject(item("add_tables", k, &a.sheet, &at), why);
            }
        }
    }

    // 5. 改、新建透视表：数据源按这一批做完的表格对象找
    let finals = final_tables(&st, &work);
    let headers: HashMap<(usize, u32, u32), String> = work
        .cells
        .iter()
        .filter_map(|(sheet, c, r, put)| match put {
            Put::Text(t) => {
                let i = st.sheets.iter().position(|s| &s.name == sheet)?;
                Some(((i, *c, *r), t.clone()))
            }
            _ => None,
        })
        .collect();
    let mut edits = pivot_edit::plan(
        &mut st,
        req,
        &pivot_edit::After {
            tables: &finals,
            headers: &headers,
            sources: &work.caches,
            gone: &gone,
        },
        &mut report,
        &mut work.cells,
    )?;
    let mut adds = pivot::plan_adds(&mut st, req, &finals, &gone, &headers, &mut report)?;
    pivot::plan_formats(&st, &mut adds, &mut edits, &mut report)?;

    report.order(&GROUPS);
    if report.is_rejected() {
        return Ok(report.into_result());
    }
    write(bytes, &pkg, &mut st, work, &mut report, open)?;
    if !report.is_rejected()
        && (!gone.is_empty() || !adds.is_empty() || !edits.is_empty())
        && let Some(out) = report.bytes.take()
    {
        report.bytes = pivot::write(&out, open, &st, &gone, (adds, edits), &mut report)?;
    }
    Ok(report.ordered_result(&GROUPS))
}

/// 这一批做完以后的表格对象：没删的（改过的照新部件）和新建的。
fn final_tables(st: &State<'_>, work: &Work) -> Vec<pivot::TableGeom> {
    let geom = |sheet: usize, t: &TableXml| pivot::TableGeom {
        name: t.name.clone(),
        sheet,
        area: t.area,
        header: t.header > 0,
        totals: t.totals > 0,
        columns: t.columns.iter().map(|c| ooxml_unescape(&c.name)).collect(),
    };
    let mut out = vec![];
    for (i, t) in st.tabs.iter().enumerate() {
        if work.deleted.contains(&i) {
            continue;
        }
        match work.tables.get(&t.part).and_then(|x| parse_table(x)) {
            Some(now) => out.push(geom(t.sheet, &now)),
            None => out.push(geom(t.sheet, &t.now)),
        }
    }
    for a in &work.added {
        if let Some(now) = parse_table(&a.xml) {
            out.push(geom(a.sheet, &now));
        }
    }
    out
}

/// 改、删前先看：连着外部数据、设了保护的拒绝。
fn blocked(st: &mut State<'_>, i: usize) -> Result<Option<String>> {
    let t = &st.tabs[i];
    let name = t.now.name.clone();
    if t.now.kind != "worksheet" {
        return Ok(Some(format!(
            "表格对象「{name}」连着外部数据（查询表）或 XML 映射，只能看"
        )));
    }
    let s = t.sheet;
    if st.sheet(s)?.protected {
        return Ok(Some(format!(
            "表「{}」设了保护，不能改上面的表格对象「{name}」",
            st.sheets[s].name
        )));
    }
    Ok(None)
}

/// 一块格子做不做得成表格对象：碰到的几条一句里全说出来（用「；」连）。`skip` 是改范围时的这张表格自己。
fn area_problems(
    st: &mut State<'_>,
    sheet: usize,
    area: Area,
    skip: Option<usize>,
    taken: &[(usize, Area)],
    work: &Work,
) -> Result<Vec<String>> {
    let mut out = vec![];
    // 别的表格对象照这一批改完的范围比
    let tabs: Vec<(String, Area)> = st
        .tabs
        .iter()
        .enumerate()
        .filter(|(k, t)| t.sheet == sheet && Some(*k) != skip && !work.deleted.contains(k))
        .map(|(k, t)| {
            let area = work.moved.get(&k).copied().unwrap_or(t.now.area);
            (t.now.name.clone(), area)
        })
        .collect();
    let pivots: Vec<(String, Area)> = st
        .pivots
        .iter()
        .filter(|p| p.sheet == sheet)
        .map(|p| (p.name.clone(), p.area()))
        .collect();
    let filter = st.filters[sheet];
    let s = st.sheet(sheet)?;
    for m in s.merged.iter().filter(|m| m.intersects(&area)) {
        out.push(format!("合并的格子 {m}"));
    }
    for a in s
        .arrays
        .iter()
        .filter(|a| a.intersects(&area) && (a.first_col, a.first_row) != (a.last_col, a.last_row))
    {
        out.push(format!("多格的数组公式 {a}"));
    }
    for (n, a) in tabs.iter().filter(|(_, a)| a.intersects(&area)) {
        out.push(format!("表格对象「{n}」（{a}）"));
    }
    for (_, a) in taken
        .iter()
        .filter(|(k, a)| *k == sheet && a.intersects(&area))
    {
        out.push(format!("这一批新建的表格对象（{a}）"));
    }
    for (n, a) in pivots.iter().filter(|(_, a)| a.intersects(&area)) {
        out.push(format!("透视表「{n}」（{a}）"));
    }
    if let Some(f) = filter.filter(|f| f.intersects(&area)) {
        out.push(format!("这张表的筛选 {f}（先用 excel_format 去掉筛选）"));
    }
    Ok(out)
}

/// 一行（`row`）里 `c1..=c2` 有没有值或公式，交回第一处有内容的格子。
fn row_content(s: &Sheet, row: u32, c1: u32, c2: u32) -> Option<String> {
    let r = s.row(row)?;
    r.cells
        .iter()
        .find(|c| {
            (c1..=c2).contains(&c.col) && (c.formula.is_some() || !matches!(c.value, Value::Empty))
        })
        .map(|c| cell_name(c.col, row))
}

/// 汇总行那一行放得下吗：不超过上限，表格的几列里空着，没有合并格、别的表格、透视表。
fn totals_row_problem(
    st: &mut State<'_>,
    sheet: usize,
    name: &str,
    area: Area,
    skip: Option<usize>,
    taken: &[(usize, Area)],
    work: &Work,
) -> Result<Option<String>> {
    let row = area.last_row + 1;
    if row > MAX_ROW {
        return Ok(Some(format!(
            "表格对象「{name}」的汇总行要放在第 {row} 行，超出了 Excel 的行数上限"
        )));
    }
    let line = Area {
        first_row: row,
        last_row: row,
        ..area
    };
    let s = st.sheet(sheet)?;
    if row_content(s, row, area.first_col, area.last_col).is_some() {
        return Ok(Some(format!(
            "表格对象「{name}」的汇总行要放在第 {row} 行，{line} 里有内容：先在下面加一行空行（excel_edit 的 add_rows）"
        )));
    }
    let more = area_problems(st, sheet, line, skip, taken, work)?;
    if !more.is_empty() {
        return Ok(Some(format!(
            "表格对象「{name}」的汇总行要放在第 {row} 行，碰到了{}",
            more.join("；")
        )));
    }
    Ok(None)
}

/// 汇总行每列的样子：给了 `totals` 只算给了的列；没给照 Excel（第一列「汇总」，最后一列全是数就求和，不然计数；
/// 只有一列时只写函数）。`cols` 是 (列号, 列名)。
fn totals_plan(
    s: &Sheet,
    cols: &[(u32, String)],
    data: (u32, u32),
    totals: &[Total],
) -> std::result::Result<Vec<TotalCell>, String> {
    let mut out = vec![TotalCell::None; cols.len()];
    if totals.is_empty() {
        let last = cols.len() - 1;
        let col = cols[last].0;
        let numbers = (data.0..=data.1).all(|r| {
            matches!(
                s.cell(col, r).map(|c| &c.value),
                None | Some(Value::Empty | Value::Number(_) | Value::Percent(_))
            )
        });
        out[last] = TotalCell::Function(if numbers { "sum" } else { "count" });
        if cols.len() > 1 {
            out[0] = TotalCell::Label("汇总".into());
        }
        return Ok(out);
    }
    for t in totals {
        let k = column_index(cols, &t.column)?;
        out[k] = match (&t.label, &t.function) {
            (Some(l), _) => TotalCell::Label(l.clone()),
            (None, f) => match objects::total_function(f.as_deref().unwrap_or("sum")) {
                Some(Some((name, _))) => TotalCell::Function(name),
                Some(None) => TotalCell::None,
                None => {
                    return Err(format!(
                        "汇总的算法「{}」不认识：写 sum、average、count、count_numbers、max、min、std_dev、var 或 none",
                        f.as_deref().unwrap_or_default()
                    ));
                }
            },
        };
    }
    Ok(out)
}

/// 「列名或列字母」→ 第几列（从 0 数）。
fn column_index(cols: &[(u32, String)], want: &str) -> std::result::Result<usize, String> {
    let w = want.trim();
    if let Some(k) = cols.iter().position(|(_, n)| n.same_text(w)) {
        return Ok(k);
    }
    if w.chars().all(|c| c.is_ascii_alphabetic())
        && let Some(c) = col_number(&w.to_ascii_uppercase())
        && let Some(k) = cols.iter().position(|(x, _)| *x == c)
    {
        return Ok(k);
    }
    Err(format!(
        "汇总里的列「{w}」不在表格里：有 {}",
        cols.iter()
            .map(|(_, n)| n.as_str())
            .collect::<Vec<_>>()
            .join("、")
    ))
}

/// 汇总格的公式。
fn subtotal(code: u32, table: &str, col: &str) -> String {
    format!(
        "SUBTOTAL({code},{table}[{}])",
        structured::column_text(col, false)
    )
}

/// 汇总行一格要写的东西。
fn total_put(cell: &TotalCell, table: &str, col: &str) -> Put {
    match cell {
        TotalCell::None => Put::Empty,
        TotalCell::Label(l) => Put::Text(l.clone()),
        TotalCell::Function(f) => match objects::subtotal_code(f) {
            Some(code) => Put::Formula(subtotal(code, table, col)),
            None => Put::Empty,
        },
    }
}

/// 一列 `tableColumn` 设成这样的汇总（去掉原来的标签、函数、自定义公式）。
fn column_totals(col: &str, cell: &TotalCell) -> String {
    let col = objects::column_without_totals_formula(col);
    let (label, function) = match cell {
        TotalCell::None => (None, None),
        TotalCell::Label(l) => (Some(l.clone()), None),
        TotalCell::Function(f) => (None, Some(f.to_string())),
    };
    objects::column_with(
        &col,
        &[("totalsRowLabel", label), ("totalsRowFunction", function)],
    )
}

/// 样式名行不行。
fn style_problem(st: &State<'_>, style: &str) -> Option<String> {
    if style.is_empty()
        || builtin_style(style)
        || st.custom_styles.iter().any(|s| s.same_text(style))
    {
        return None;
    }
    Some(format!(
        "没有叫「{style}」的表格样式：内置的有 TableStyleLight1–21、TableStyleMedium1–28、TableStyleDark1–11"
    ))
}

struct Done {
    preview: Vec<String>,
    warnings: Vec<String>,
    renamed: Option<String>,
}

/// 改一个表格对象：范围 → 名字 → 样式 → 汇总行。拒绝交 `Ok(Err(原因))`。
fn edit_one(
    st: &mut State<'_>,
    i: usize,
    e: &EditTable,
    live: &[String],
    retired: &[String],
    taken: &[(usize, Area)],
    work: &mut Work,
) -> Result<std::result::Result<Done, String>> {
    let t = &st.tabs[i];
    let tname = t.now.name.clone();
    let sheet = t.sheet;
    let sheet_name = st.sheets[sheet].name.clone();
    let mut xml = t.xml.clone();
    let mut area = t.now.area;
    let header = t.now.header > 0;
    let mut totals = t.now.totals > 0;
    let mut cols: Vec<String> = objects::column_xmls(&xml).ok_or_else(damaged)?;
    let mut names = t.columns();
    let old_area = area;
    let mut preview = vec![];
    let mut warnings = vec![];
    let mut cells: Vec<(String, u32, u32, Put)> = vec![];
    let fail = |why: String| Ok(Err(format!("表格对象「{tname}」：{why}")));

    if e.range.is_none()
        && e.to.is_none()
        && e.style.is_none()
        && e.totals_row.is_none()
        && e.totals.is_none()
    {
        return fail("没有要改的：range、to、style、totals_row、totals 至少给一样".into());
    }

    // 范围
    if let Some(text) = &e.range {
        let Some(new) = parse_range(text) else {
            return fail(format!("范围「{text}」要写成 A1:E20 这样（不认整行整列）"));
        };
        if new.first_row != area.first_row {
            return fail(format!(
                "表头行（第 {} 行）不能挪，新范围要从第 {} 行起",
                area.first_row, area.first_row
            ));
        }
        if !new.intersects(&area) {
            return fail(format!("新范围 {new} 要和原来的 {area} 重叠"));
        }
        if totals && new.last_row != area.last_row {
            return fail(format!(
                "有汇总行，只能改列：要扩行先关掉汇总行（另一批改），或用 excel_edit 在表格里加行；新范围最后一行要是 {}",
                area.last_row
            ));
        }
        if new.last_row < area.first_row + header as u32 + totals as u32 {
            return fail("新范围里要留一行数据".into());
        }
        let problems = area_problems(st, sheet, new, Some(i), taken, work)?;
        if !problems.is_empty() {
            return fail(format!("新范围 {new} 碰到了{}", problems.join("；")));
        }
        // 去掉的列被用着拒绝
        let mut gone = vec![];
        for (k, n) in names.iter().enumerate() {
            let c = area.first_col + k as u32;
            if !(new.first_col..=new.last_col).contains(&c) {
                gone.push(n.clone());
            }
        }
        // 去掉的列上有切片器拒绝
        let tid = st.tabs[i].id;
        for (k, n) in names.iter().enumerate() {
            let c = area.first_col + k as u32;
            let id = objects::column_id(&cols[k]);
            if !(new.first_col..=new.last_col).contains(&c)
                && st
                    .slicers
                    .iter()
                    .any(|s| Some(*s) == id.map(|id| (tid, id)))
            {
                return fail(format!(
                    "去掉的列「{n}」上有切片器：先在 Excel 里删掉切片器"
                ));
            }
        }
        for n in &gone {
            let users = st.column_users(&tname, n)?;
            if !users.is_empty() {
                return fail(format!(
                    "去掉的列「{n}」被用着：{}；先改掉这些引用",
                    users.iter().take(5).cloned().collect::<Vec<_>>().join("、")
                ));
            }
        }
        // 新的列：原来的列照留，多出来的照表头格子起名
        let kept: Vec<String> = names
            .iter()
            .enumerate()
            .filter(|(k, _)| (new.first_col..=new.last_col).contains(&(area.first_col + *k as u32)))
            .map(|(_, n)| n.clone())
            .collect();
        let s = st.sheet(sheet)?;
        let mut fresh_cells = vec![];
        let mut fresh_cols = vec![];
        for c in new.first_col..=new.last_col {
            if (area.first_col..=area.last_col).contains(&c) {
                continue;
            }
            fresh_cols.push(c);
            fresh_cells.push(if header {
                header_cell(s.cell(c, area.first_row), &cell_name(c, area.first_row))
            } else {
                HeaderCell::Empty
            });
        }
        let fresh = match column_names(&fresh_cells, &kept) {
            Ok(v) => v,
            Err(why) => return fail(why),
        };
        let pfx = objects::prefix_of(&xml);
        let mut id = objects::max_column_id(&xml);
        let mut out_cols = vec![];
        let mut out_names = vec![];
        let mut map: HashMap<u32, u32> = HashMap::new();
        let mut gone_cols = vec![];
        for c in new.first_col..=new.last_col {
            let k = (c - new.first_col) as usize;
            if (area.first_col..=area.last_col).contains(&c) {
                let old = (c - area.first_col) as usize;
                map.insert(old as u32, k as u32);
                out_cols.push(cols[old].clone());
                out_names.push(names[old].clone());
            } else {
                let j = fresh_cols.iter().position(|x| *x == c).unwrap_or(0);
                let (n, rewrite) = &fresh[j];
                let Some(next) = id.checked_add(1) else {
                    return fail("列编号已用完".into());
                };
                id = next;
                out_cols.push(objects::new_column(&pfx, id, n));
                out_names.push(n.clone());
                if header && *rewrite {
                    cells.push((sheet_name.clone(), c, area.first_row, Put::Text(n.clone())));
                    warnings.push(format!(
                        "「{sheet_name}」{} 写成了列名「{n}」",
                        cell_name(c, area.first_row)
                    ));
                }
            }
        }
        for c in area.first_col..=area.last_col {
            if !(new.first_col..=new.last_col).contains(&c) {
                gone_cols.push(c);
            }
        }
        // 去掉的列上有筛选条件：条件跟着去掉，它藏起来的行放出来（分不清是哪个条件藏的，整张表格的数据行都放）
        let filtered = objects::filter_columns(&xml);
        if gone_cols
            .iter()
            .any(|c| filtered.contains(&(c - area.first_col)))
        {
            let rows = area.first_row + header as u32..=area.last_row - totals as u32;
            work.unhide.entry(sheet).or_default().extend(rows);
            warnings.push(format!(
                "表格对象「{tname}」去掉的列上有筛选条件，条件去掉了，表格里藏起来的行都显示出来；别的列的筛选条件留着，要的话在 Excel 里重新应用筛选"
            ));
        }
        // 新行：计算列照公式填（只有结构化引用的）
        if new.last_row > area.last_row {
            let calc = t_columns(&st.tabs[i]);
            let s = st.sheet(sheet)?;
            for (k, col) in calc.iter().enumerate() {
                let c = area.first_col + k as u32;
                let Some(f) = &col.formula else { continue };
                if !(new.first_col..=new.last_col).contains(&c)
                    || !crate::formula::fills_as_is(f, col.array)
                {
                    continue;
                }
                for r in area.last_row + 1..=new.last_row {
                    let empty = s
                        .cell(c, r)
                        .is_none_or(|x| x.formula.is_none() && matches!(x.value, Value::Empty));
                    if empty {
                        cells.push((sheet_name.clone(), c, r, Put::Formula(f.clone())));
                    }
                }
                warnings.push(format!(
                    "新行的 {} 列（{}）照计算列填了公式 ={f}",
                    col_name(c),
                    ooxml_unescape(&col.name)
                ));
            }
        }
        let row_problem = if header && new.last_row == new.first_row {
            Some("只有表头行".to_string())
        } else {
            None
        };
        if let Some(p) = row_problem {
            return fail(p);
        }
        xml = objects::with_columns(&xml, &out_cols).ok_or_else(damaged)?;
        xml = objects::root_attrs(&xml, &[("ref", Some(new.to_string()))]).ok_or_else(damaged)?;
        if header {
            let filter = Area {
                last_row: new.last_row - totals as u32,
                ..new
            };
            xml = objects::child_attrs(&xml, "autoFilter", &[("ref", Some(filter.to_string()))])
                .ok_or_else(damaged)?;
        }
        if new.first_col != area.first_col || new.last_col != area.last_col {
            xml = objects::with_columns_moved(&xml, &|k| map.get(&k).copied(), &gone_cols)
                .ok_or_else(damaged)?;
            xml = objects::without_child(&xml, "sortState").ok_or_else(damaged)?;
        }
        preview.push(format!("表格对象「{tname}」的范围 {area} → {new}"));
        cols = out_cols;
        names = out_names;
        area = new;
    }

    // 改名
    let final_name = match &e.to {
        Some(to) => {
            let to = to.trim().to_string();
            if to == tname {
                tname.clone()
            } else {
                let others: Vec<String> = live
                    .iter()
                    .filter(|n| !n.same_text(&tname))
                    .cloned()
                    .collect();
                if let Some(why) = table_name_problem(&to, &others, &st.defined) {
                    return fail(why);
                }
                if let Some(r) = retired.iter().find(|r| r.same_text(&to)) {
                    return fail(format!(
                        "「{r}」这一批刚删掉或改掉，新名字换一个（或分两批）"
                    ));
                }
                xml = objects::root_attrs(
                    &xml,
                    &[
                        ("name", Some(to.clone())),
                        ("displayName", Some(to.clone())),
                    ],
                )
                .ok_or_else(damaged)?;
                preview.push(format!("表格对象「{tname}」改名为「{to}」"));
                for p in st.uses.iter().filter(|p| {
                    p.source_name
                        .as_deref()
                        .is_some_and(|n| n.same_text(&tname))
                }) {
                    preview.push(format!("透视表「{}」的数据源改成 「{to}」", p.name));
                    work.caches
                        .insert(p.cache.clone(), vec![("name", Some(to.clone()))]);
                }
                to
            }
        }
        None => tname.clone(),
    };

    // 样式
    if let Some(style) = &e.style {
        let style = style.trim();
        if let Some(why) = style_problem(st, style) {
            return fail(why);
        }
        let value = (!style.is_empty()).then(|| style.to_string());
        let root = parse(&xml).ok_or_else(damaged)?;
        if root.child("tableStyleInfo").is_some() {
            xml = objects::child_attrs(&xml, "tableStyleInfo", &[("name", value)])
                .ok_or_else(damaged)?;
        } else if let Some(v) = value {
            let pfx = objects::prefix_of(&xml);
            xml = objects::with_child(
                &xml,
                "tableStyleInfo",
                &format!(
                    "<{pfx}tableStyleInfo name=\"{}\" showFirstColumn=\"0\" showLastColumn=\"0\" showRowStripes=\"1\" showColumnStripes=\"0\"/>",
                    crate::xml::esc_attr(&v)
                ),
            )
            .ok_or_else(damaged)?;
        }
        preview.push(if style.is_empty() {
            format!("表格对象「{tname}」去掉了表格样式")
        } else {
            format!("表格对象「{tname}」的样式换成 {style}")
        });
    }

    // 汇总行
    let want = match (e.totals_row, &e.totals) {
        (Some(false), Some(list)) if !list.is_empty() => {
            return fail("totals_row=false 又给了 totals：二选一".into());
        }
        (Some(w), _) => w,
        (None, Some(_)) => true,
        (None, None) => totals,
    };
    let col_list: Vec<(u32, String)> = names
        .iter()
        .enumerate()
        .map(|(k, n)| (area.first_col + k as u32, n.clone()))
        .collect();
    if want && !totals {
        if let Some(why) = totals_row_problem(st, sheet, &tname, area, Some(i), taken, work)? {
            return Ok(Err(why));
        }
        let s = st.sheet(sheet)?;
        let plan = match totals_plan(
            s,
            &col_list,
            (area.first_row + header as u32, area.last_row),
            e.totals.as_deref().unwrap_or_default(),
        ) {
            Ok(p) => p,
            Err(why) => return fail(why),
        };
        let row = area.last_row + 1;
        for (k, cell) in plan.iter().enumerate() {
            cols[k] = column_totals(&cols[k], cell);
            if *cell != TotalCell::None {
                cells.push((
                    sheet_name.clone(),
                    col_list[k].0,
                    row,
                    total_put(cell, &final_name, &names[k]),
                ));
            }
        }
        area.last_row = row;
        xml = objects::with_columns(&xml, &cols).ok_or_else(damaged)?;
        xml = objects::root_attrs(
            &xml,
            &[
                ("ref", Some(area.to_string())),
                ("totalsRowCount", Some("1".into())),
                ("totalsRowShown", None),
            ],
        )
        .ok_or_else(damaged)?;
        preview.push(format!("表格对象「{tname}」加了汇总行（第 {row} 行）"));
        totals = true;
    } else if !want && totals {
        let row = area.last_row;
        let users: Vec<String> = st
            .formulas()?
            .iter()
            .filter(|(s, f)| structured::uses_item(f, &tname, s.own.as_deref(), Item::Totals))
            .map(|(s, _)| s.label())
            .collect();
        if !users.is_empty() {
            return fail(format!(
                "汇总行被 {tname}[#Totals] 这样的引用用着：{}；先改掉再关汇总行",
                users.iter().take(5).cloned().collect::<Vec<_>>().join("、")
            ));
        }
        let plain = plain_users(st, &sheet_name, row, area.first_col, area.last_col)?;
        if !plain.is_empty() {
            warnings.push(format!(
                "关掉的汇总行（第 {row} 行）被普通引用点到：{}；那几格清空了，这些公式要自己看",
                plain.iter().take(5).cloned().collect::<Vec<_>>().join("、")
            ));
        }
        for c in area.first_col..=area.last_col {
            cells.push((sheet_name.clone(), c, row, Put::Empty));
        }
        for col in &mut cols {
            *col = objects::column_without_totals_formula(col);
            *col = objects::column_with(
                col,
                &[("totalsRowLabel", None), ("totalsRowFunction", None)],
            );
        }
        area.last_row = row - 1;
        xml = objects::with_columns(&xml, &cols).ok_or_else(damaged)?;
        xml = objects::root_attrs(
            &xml,
            &[
                ("ref", Some(area.to_string())),
                ("totalsRowCount", None),
                ("totalsRowShown", None),
            ],
        )
        .ok_or_else(damaged)?;
        preview.push(format!(
            "表格对象「{tname}」去掉了汇总行（第 {row} 行清空）"
        ));
        totals = false;
    } else if want && totals && e.totals.is_some() {
        let row = area.last_row;
        for t in e.totals.as_deref().unwrap_or_default() {
            let k = match column_index(&col_list, &t.column) {
                Ok(k) => k,
                Err(why) => return fail(why),
            };
            let cell = match (&t.label, &t.function) {
                (Some(l), _) => TotalCell::Label(l.clone()),
                (None, f) => match objects::total_function(f.as_deref().unwrap_or("sum")) {
                    Some(Some((n, _))) => TotalCell::Function(n),
                    Some(None) => TotalCell::None,
                    None => {
                        return fail(format!(
                            "汇总的算法「{}」不认识",
                            f.as_deref().unwrap_or_default()
                        ));
                    }
                },
            };
            cols[k] = column_totals(&cols[k], &cell);
            cells.push((
                sheet_name.clone(),
                col_list[k].0,
                row,
                total_put(&cell, &final_name, &names[k]),
            ));
        }
        xml = objects::with_columns(&xml, &cols).ok_or_else(damaged)?;
        preview.push(format!(
            "表格对象「{tname}」改了汇总行（第 {row} 行）的算法"
        ));
    }
    // 数据区（不含表头、汇总行）变了：以它为数据源的透视缓存打开时刷新
    let data_of = |a: Area, tot: bool| Area {
        first_row: a.first_row + header as u32,
        last_row: a.last_row - tot as u32,
        ..a
    };
    if data_of(old_area, st.tabs[i].now.totals > 0) != data_of(area, totals) {
        for p in st.uses.iter().filter(|p| {
            p.source_name
                .as_deref()
                .is_some_and(|n| n.same_text(&tname))
        }) {
            work.refresh.insert(p.cache.clone());
            warnings.push(format!(
                "透视表「{}」的数据源「{final_name}」变了，Excel 打开时刷新",
                p.name
            ));
        }
    }

    work.tables.insert(st.tabs[i].part.clone(), xml);
    work.cells.extend(cells);
    let renamed = (final_name != tname).then(|| final_name.clone());
    if let Some(n) = &renamed {
        work.renames.push((tname.clone(), n.clone()));
    }
    Ok(Ok(Done {
        preview,
        warnings,
        renamed,
    }))
}

fn t_columns(t: &Tab) -> Vec<crate::tables::TableColumn> {
    t.now.columns.clone()
}

/// 普通引用点到「`sheet`」第 `row` 行 `c1..=c2` 的公式（关汇总行时提醒）。
fn plain_users(st: &mut State<'_>, sheet: &str, row: u32, c1: u32, c2: u32) -> Result<Vec<String>> {
    use crate::formula::Ref;
    let mut out = vec![];
    for (spot, f) in st.formulas()? {
        let here = spot.sheet.as_deref();
        let mut hit = false;
        let _ = crate::formula::rewrite(f, &mut |target, r| {
            let on = match target {
                Some(t) => t.same_text(sheet),
                None => spot.kind != SpotKind::Name && here.is_some_and(|h| h.same_text(sheet)),
            };
            if on {
                let (a, b) = match r {
                    Ref::One(e) => ((e.col, e.row), (e.col, e.row)),
                    Ref::Two(x, y) => ((x.col, x.row), (y.col, y.row)),
                    Ref::Rows(x, y) => ((1, x.0), (MAX_COL, y.0)),
                    Ref::Cols(x, y) => ((x.0, 1), (y.0, MAX_ROW)),
                };
                let lo_r = a.1.min(b.1);
                let hi_r = a.1.max(b.1);
                let lo_c = a.0.min(b.0);
                let hi_c = a.0.max(b.0);
                if lo_r <= row && row <= hi_r && lo_c <= c2 && c1 <= hi_c {
                    hit = true;
                }
            }
            Ok(r.text())
        });
        if hit {
            out.push(spot.label());
        }
    }
    Ok(out)
}

struct AddDone {
    preview: Vec<String>,
    warnings: Vec<String>,
    name: String,
    area: Area,
    cells: Vec<(String, u32, u32, Put)>,
    added: Added,
}

/// 新建一个表格对象。拒绝交 `Ok(Err(原因))`。
fn add_one(
    st: &mut State<'_>,
    a: &AddTable,
    live: &[String],
    retired: &[String],
    taken: &[(usize, Area)],
    next_id: &mut u32,
    work: &Work,
) -> Result<std::result::Result<AddDone, String>> {
    let sheet = match st.sheet_index(&a.sheet) {
        Ok(i) => i,
        Err(why) => return Ok(Err(why)),
    };
    let sheet_name = st.sheets[sheet].name.clone();
    let Some(mut area) = parse_range(&a.range) else {
        return Ok(Err(format!(
            "范围「{}」要写成 A2:E20 这样（含表头行，不认整行整列）",
            a.range
        )));
    };
    let place = format!("「{sheet_name}」{area}");
    if st.sheet(sheet)?.protected {
        return Ok(Err(format!("表「{sheet_name}」设了保护，不能建表格对象")));
    }
    // 只给了表头行：下面一行算第一行数据，要空着
    if a.header && area.first_row == area.last_row {
        if area.last_row >= MAX_ROW {
            return Ok(Err(format!("{place} 只有表头行，下面没有地方放数据")));
        }
        let s = st.sheet(sheet)?;
        if let Some(at) = row_content(s, area.last_row + 1, area.first_col, area.last_col) {
            return Ok(Err(format!(
                "{place} 只有表头行，下一行算第一行数据，要空着（{at} 有内容）：range 写到最后一行数据"
            )));
        }
        area.last_row += 1;
    }
    let mut problems = area_problems(st, sheet, area, None, taken, work)?;
    // 表头
    let s = st.sheet(sheet)?;
    let cells: Vec<HeaderCell> = (area.first_col..=area.last_col)
        .map(|c| {
            if a.header {
                header_cell(s.cell(c, area.first_row), &cell_name(c, area.first_row))
            } else {
                HeaderCell::Empty
            }
        })
        .collect();
    let named = match column_names(&cells, &[]) {
        Ok(v) => Some(v),
        Err(why) => {
            problems.push(why);
            None
        }
    };
    if !problems.is_empty() {
        return Ok(Err(format!(
            "{place} 做不成表格对象：{}",
            problems.join("；")
        )));
    }
    let named = named.unwrap_or_default();
    // 名字
    let name = match &a.name {
        Some(n) if !n.trim().is_empty() => {
            let n = n.trim().to_string();
            if let Some(why) = table_name_problem(&n, live, &st.defined) {
                return Ok(Err(why));
            }
            if let Some(r) = retired.iter().find(|r| r.same_text(&n)) {
                return Ok(Err(format!(
                    "「{r}」这一批刚删掉或改掉，新名字换一个（或分两批）"
                )));
            }
            n
        }
        _ => {
            let mut all: Vec<String> = live.to_vec();
            all.extend(retired.iter().cloned());
            default_table_name(&all, &st.defined)
        }
    };
    let style = a.style.trim();
    if let Some(why) = style_problem(st, style) {
        return Ok(Err(why));
    }
    let mut out_cells: Vec<(String, u32, u32, Put)> = vec![];
    let mut warnings = vec![];
    for (k, (n, rewrite)) in named.iter().enumerate() {
        let c = area.first_col + k as u32;
        if a.header && *rewrite {
            out_cells.push((sheet_name.clone(), c, area.first_row, Put::Text(n.clone())));
            warnings.push(format!(
                "「{sheet_name}」{} 写成了列名「{n}」",
                cell_name(c, area.first_row)
            ));
        }
    }
    let col_list: Vec<(u32, String)> = named
        .iter()
        .enumerate()
        .map(|(k, (n, _))| (area.first_col + k as u32, n.clone()))
        .collect();
    let with_totals = a.totals_row || !a.totals.is_empty();
    let mut plan = vec![TotalCell::None; col_list.len()];
    if with_totals {
        if let Some(why) = totals_row_problem(st, sheet, &name, area, None, taken, work)? {
            return Ok(Err(why));
        }
        let s = st.sheet(sheet)?;
        plan = match totals_plan(
            s,
            &col_list,
            (area.first_row + a.header as u32, area.last_row),
            &a.totals,
        ) {
            Ok(p) => p,
            Err(why) => return Ok(Err(why)),
        };
        let row = area.last_row + 1;
        for (k, cell) in plan.iter().enumerate() {
            if *cell != TotalCell::None {
                out_cells.push((
                    sheet_name.clone(),
                    col_list[k].0,
                    row,
                    total_put(cell, &name, &col_list[k].1),
                ));
            }
        }
        area.last_row = row;
    }
    *next_id += 1;
    let columns: Vec<(String, TotalCell)> =
        col_list.iter().map(|(_, n)| n.clone()).zip(plan).collect();
    let xml = objects::table_xml(&NewTable {
        id: *next_id,
        name: &name,
        area,
        header: a.header,
        totals: with_totals,
        columns: &columns,
        style,
    });
    let mut preview = vec![format!(
        "新建表格对象「{name}」：「{sheet_name}」{area}（列 {}{}{}）",
        col_list
            .iter()
            .map(|(_, n)| n.as_str())
            .collect::<Vec<_>>()
            .join(" · "),
        if with_totals {
            format!("；汇总行第 {} 行", area.last_row)
        } else {
            String::new()
        },
        if style.is_empty() {
            "；没有样式".to_string()
        } else {
            format!("；样式 {style}")
        }
    )];
    if !a.header {
        preview.push(format!(
            "表格对象「{name}」没有表头行，列名记成 列1、列2…，格子没动"
        ));
    }
    // 部件名、关系号
    let part = free_part(st, work);
    let rid = free_rid(st, sheet, work)?;
    Ok(Ok(AddDone {
        preview,
        warnings,
        name,
        area,
        cells: out_cells,
        added: Added {
            sheet,
            part,
            rid,
            xml,
        },
    }))
}

/// 没人用的 `xl/tables/tableN.xml`（包里的、这一批新建的都不算）。
fn free_part(st: &State<'_>, work: &Work) -> String {
    (1..)
        .map(|n| format!("xl/tables/table{n}.xml"))
        .find(|p| !st.pkg.has(p) && !work.added.iter().any(|a| a.part.eq_ignore_ascii_case(p)))
        .unwrap_or_default()
}

/// 表的关系里没用过的 `rIdN`。
fn free_rid(st: &State<'_>, sheet: usize, work: &Work) -> Result<String> {
    let part = st.sheets[sheet].part.clone().ok_or_else(damaged)?;
    let used: Vec<String> = st.pkg.rels(&part)?.into_iter().map(|r| r.id).collect();
    Ok((1..)
        .map(|n| format!("rId{n}"))
        .find(|id| {
            !used.contains(id) && !work.added.iter().any(|a| a.sheet == sheet && a.rid == *id)
        })
        .unwrap_or_default())
}

/// 读进来：表、表格对象、名称、透视表的位置、表自己的筛选、自定义表格样式。
fn read_state<'a>(pkg: &'a Package<'a>, bytes: &[u8], open: &'a Open<'a>) -> Result<State<'a>> {
    let cancel = open.cancel;
    let sheets = pkg.sheets(cancel)?;
    let book = Book::open(bytes, open)?;
    let mut tabs = vec![];
    let mut filters = vec![];
    for (i, s) in sheets.iter().enumerate() {
        check(cancel)?;
        let mut filter = None;
        if let Some(part) = &s.part {
            if s.kind == SheetKind::Work
                && let Some(xml) = pkg.read(part)?
                && let Some(root) = crate::xml::patch::shallow(&xml)
            {
                filter = root
                    .child("autoFilter")
                    .and_then(|f| f.attr("ref"))
                    .and_then(parse_range);
            }
            for rel in pkg.rels(part)? {
                if rel.external {
                    continue;
                }
                if rel.kind == "table" {
                    let xml = pkg.read(&rel.target)?.ok_or_else(damaged)?;
                    let now = parse_table(&xml).ok_or_else(damaged)?;
                    let id = parse(&xml)
                        .and_then(|r| r.attr("id").and_then(|v| v.parse().ok()))
                        .unwrap_or(0);
                    tabs.push(Tab {
                        part: rel.target.clone(),
                        sheet: i,
                        rid: rel.id.clone(),
                        xml,
                        now,
                        id,
                    });
                }
            }
        }
        filters.push(filter);
    }
    let wb = pkg.read(&pkg.workbook_path()?)?.ok_or_else(damaged)?;
    let defined: Vec<String> = parse(&wb)
        .and_then(|r| {
            r.child("definedNames").map(|d| {
                d.kids("definedName")
                    .filter_map(|n| n.attr("name").map(str::to_string))
                    .collect()
            })
        })
        .unwrap_or_default();
    let mut custom_styles = vec![];
    let graph = pkg.graph()?;
    if let Some(styles) = graph
        .kinds()
        .into_iter()
        .find(|(_, k)| k == "styles")
        .map(|(p, _)| p)
        && let Some(x) = pkg.read(&styles)?
        && let Some(root) = parse(&x)
        && let Some(ts) = root.child("tableStyles")
    {
        custom_styles = ts
            .kids("tableStyle")
            .filter_map(|t| t.attr("name").map(str::to_string))
            .collect();
    }
    let uses = pivot::pivots(pkg, cancel)?;
    let pivots = pivot::read_parts(pkg, &sheets, cancel)?;
    let slicers = crate::tables::table_slicers(&pkg.names, &|p| pkg.read(p).ok().flatten());
    Ok(State {
        pkg,
        book,
        sheets,
        tabs,
        defined,
        pivots,
        uses,
        cleared: vec![],
        slicers,
        filters,
        custom_styles,
        read: HashMap::new(),
        formulas: None,
        cancel,
    })
}

/// 写出：格子 → 表格部件和 `tableParts` → 整份的结构化引用 → 透视缓存 → 工作簿 → 打包。
fn write(
    bytes: &[u8],
    pkg: &Package<'_>,
    st: &mut State<'_>,
    work: Work,
    report: &mut Report,
    open: &Open<'_>,
) -> Result<()> {
    let cancel = open.cancel;
    let formulas_touched =
        !work.cells.is_empty() || !work.renames.is_empty() || !work.deleted.is_empty();
    let mut parts: HashMap<String, String> =
        put_cells(bytes, open.limits.max_part, cancel, work.cells)?;
    let read = |parts: &HashMap<String, String>, p: &str| -> Result<String> {
        match parts.get(p) {
            Some(x) => Ok(x.clone()),
            None => pkg.read(p)?.ok_or_else(damaged),
        }
    };
    // 放出筛选藏起来的行
    for (sheet, rows) in &work.unhide {
        let part = st.sheets[*sheet].part.clone().ok_or_else(damaged)?;
        let xml = read(&parts, &part)?;
        parts.insert(part, objects::unhide_rows(&xml, rows));
    }
    // 表格部件
    for (p, x) in &work.tables {
        parts.insert(p.clone(), x.clone());
    }
    let mut removed: HashSet<String> = HashSet::new();
    let mut created: Vec<(String, NewPart)> = vec![];
    let mut rel_changes: HashMap<usize, RelChanges> = HashMap::new();
    for &i in &work.deleted {
        let t = &st.tabs[i];
        let sheet_part = st.sheets[t.sheet].part.clone().ok_or_else(damaged)?;
        let xml = read(&parts, &sheet_part)?;
        parts.insert(
            sheet_part,
            objects::sheet_without_part(&xml, &t.rid).ok_or_else(damaged)?,
        );
        rel_changes
            .entry(t.sheet)
            .or_default()
            .0
            .push(t.rid.clone());
        removed.insert(t.part.clone());
        let own_rels = rels_of(&t.part);
        if pkg.has(&own_rels) {
            removed.insert(own_rels);
        }
    }
    for a in &work.added {
        let sheet_part = st.sheets[a.sheet].part.clone().ok_or_else(damaged)?;
        let xml = read(&parts, &sheet_part)?;
        parts.insert(
            sheet_part.clone(),
            objects::sheet_with_part(&xml, &a.rid).ok_or_else(damaged)?,
        );
        rel_changes.entry(a.sheet).or_default().1.push((
            a.rid.clone(),
            TABLE_REL.into(),
            relative(&sheet_part, &a.part),
            false,
        ));
        created.push((a.part.clone(), NewPart::Text(a.xml.clone())));
    }
    for (sheet, (gone, add)) in &rel_changes {
        let sheet_part = st.sheets[*sheet].part.clone().ok_or_else(damaged)?;
        let rels_path = rels_of(&sheet_part);
        match pkg.actual(&rels_path) {
            Some(actual) => {
                let xml = pkg.read(&actual)?.ok_or_else(damaged)?;
                parts.insert(actual, rels_edited(&xml, gone, add).ok_or_else(damaged)?);
            }
            None => {
                let body: String = add
                    .iter()
                    .map(|(id, ty, target, _)| {
                        format!(
                            "<Relationship Id=\"{id}\" Type=\"{ty}\" Target=\"{}\"/>",
                            crate::xml::esc_attr(target)
                        )
                    })
                    .collect();
                created.push((
                    rels_path,
                    NewPart::Text(format!(
                        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"{PKG_REL_NS}\">{body}</Relationships>"
                    )),
                ));
            }
        }
    }

    // 整份的结构化引用：改名、删表格
    if !work.renames.is_empty() || !work.deleted.is_empty() {
        let gone: Vec<(String, String, Area, u32, u32, Vec<String>)> = work
            .deleted
            .iter()
            .map(|&i| {
                let t = &st.tabs[i];
                (
                    t.now.name.clone(),
                    st.sheets[t.sheet].name.clone(),
                    t.now.area,
                    t.now.header,
                    t.now.totals,
                    t.columns(),
                )
            })
            .collect();
        let mut stuck: Vec<String> = vec![];
        let mut strings: Vec<String> = vec![];
        let names: Vec<String> = gone
            .iter()
            .map(|g| g.0.clone())
            .chain(work.renames.iter().map(|r| r.0.clone()))
            .collect();
        let swept = structured::sweep(pkg, &parts, cancel, &mut |spot, f| {
            if spot.kind == SpotKind::Table
                && spot
                    .own
                    .as_deref()
                    .is_some_and(|o| gone.iter().any(|g| g.0.same_text(o)))
            {
                return None;
            }
            for n in &names {
                if structured::in_strings(f, n) {
                    strings.push(format!("{} 的字符串里写着 {n}[…]，没改", spot.label()));
                }
            }
            let mut out = f.to_string();
            for (name, sheet, area, header, totals, columns) in &gone {
                let g = Geom {
                    name,
                    sheet,
                    area: *area,
                    header: *header > 0,
                    totals: *totals > 0,
                    columns,
                };
                match structured::to_a1(&out, &g, spot.here()) {
                    Ok(Some(new)) => out = new,
                    Ok(None) => {}
                    Err(()) => stuck.push(format!(
                        "{} 用了表格对象「{name}」的本行引用（[@列]），转不成普通引用：先改掉它再删表格",
                        spot.label()
                    )),
                }
            }
            for (old, new) in &work.renames {
                if let Some(x) = structured::rename_table(&out, old, new) {
                    out = x;
                }
            }
            (out != f).then_some(out)
        })?;
        // 跟着改的公式挂在引起它的那一项上：先看删的表格对象，再看改名的
        let op_of = |old: &str| -> Option<(&'static str, usize)> {
            let low = old.to_lowercase();
            let hit = |list: &[(String, usize)]| {
                list.iter()
                    .find(|(n, _)| low.contains(&n.to_lowercase()))
                    .map(|x| x.1)
            };
            hit(&work.deleted_op)
                .map(|k| ("delete_tables", k))
                .or_else(|| hit(&work.renamed_op).map(|k| ("edit_tables", k)))
        };
        if !stuck.is_empty() {
            for line in stuck {
                let k = work
                    .deleted_op
                    .iter()
                    .find(|(n, _)| line.contains(&format!("「{n}」")))
                    .map(|x| x.1);
                match k {
                    Some(k) => report.refuse("delete_tables", k, None, line),
                    None => report.reject_all(line),
                }
            }
            return Ok(());
        }
        for (n, (it, line)) in swept.items.into_iter().zip(&swept.lines).enumerate() {
            if n == 50 {
                report.summary(format!("一共改写了 {} 处公式", swept.lines.len()));
                break;
            }
            let Some((op, k)) = it.before.as_deref().and_then(op_of) else {
                continue;
            };
            let mut it = it;
            it.op = op.into();
            it.index = k;
            report.follow(it, line.clone());
        }
        strings.dedup();
        for w in strings {
            report.warn_all(w);
        }
        parts.extend(swept.parts);
    }
    if work.style_note {
        report.warn_all("表格样式的颜色不会留下（格子自己的格式留着）");
    }

    // 透视缓存的数据源
    for (cache, attrs) in &work.caches {
        let xml = read(&parts, cache)?;
        let root = parse(&xml).ok_or_else(damaged)?;
        let Some(ws) = root.path(&["cacheSource", "worksheetSource"]) else {
            continue;
        };
        let mut tag = ws.tag(&xml).to_string();
        for (k, v) in attrs {
            tag = crate::xml::with_attr(&tag, k, v.as_deref());
        }
        let mut p = Patches::default();
        p.put(ws.start, if ws.empty { ws.end } else { ws.inner }, tag);
        parts.insert(cache.clone(), p.apply(&xml).ok_or_else(damaged)?);
    }
    for cache in &work.refresh {
        let xml = read(&parts, cache)?;
        let root = parse(&xml).ok_or_else(damaged)?;
        let tag = root.tag(&xml);
        let mut p = Patches::default();
        p.put(
            root.start,
            root.start + tag.len(),
            crate::xml::with_attr(tag, "refreshOnLoad", Some("1")),
        );
        parts.insert(cache.clone(), p.apply(&xml).ok_or_else(damaged)?);
    }

    // 工作簿：要重算、去掉计算链
    let wb_path = pkg.workbook_path()?;
    let wb_rels = pkg.actual(&rels_of(&wb_path)).ok_or_else(damaged)?;
    let mut types = pkg.read(CONTENT_TYPES)?.ok_or_else(damaged)?;
    if formulas_touched {
        let wb = read(&parts, &wb_path)?;
        parts.insert(wb_path.clone(), recalc_on_open(&wb));
        let rels = read(&parts, &wb_rels)?;
        if let Some(new) = drop_calc_chain(&rels)? {
            parts.insert(wb_rels.clone(), new);
            for r in pkg.rels(&wb_path)? {
                if r.kind == "calcChain" && !r.external {
                    removed.insert(r.target);
                }
            }
        }
        if let Some(new) = drop_calc_chain(&types)? {
            types = new;
        }
    }
    let gone_parts: Vec<String> = removed.iter().cloned().collect();
    let added_types: Vec<(String, String)> = work
        .added
        .iter()
        .map(|a| (a.part.clone(), TABLE_CT.to_string()))
        .collect();
    let types = types_edited(&types, &gone_parts, &added_types).ok_or_else(damaged)?;
    parts.insert(
        pkg.actual(CONTENT_TYPES)
            .unwrap_or_else(|| CONTENT_TYPES.into()),
        types,
    );
    for r in &removed {
        parts.remove(r);
    }
    check(cancel)?;
    let out = repack(
        bytes,
        Repack {
            replaced: parts,
            removed,
            created,
        },
        cancel,
    )?;
    report.bytes = Some(out);
    Ok(())
}
