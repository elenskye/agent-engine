//! 透视表（`excel_table` 的 `add_pivots`、`delete_pivots`）：读已有的透视表，规划删和建（写不了的在这里拒绝），
//! 写出部件（改已有的规划在 `pivot_edit.rs`，也在这里写出）。引擎只写定义：缓存设成打开时刷新、不带数据，从不汇总；筛选选值、日期分组只读数据源的一列。
//! 部件的写法见 `docs/design.md` §8.6，选型见 `docs/decisions.md`「表格对象和透视表」。核对在 `verify/pivots.rs`（不调这里）。

use super::apply::item;
use super::apply::{State, parse_range};
use super::names::SameText;
use super::pivot_edit::Edited;
use super::{AddPivot, PivotSort, TableRequest};
use crate::addr::{Area, MAX_ROW, cell_name, parse_cell};
use crate::cancel::check;
use crate::edit::Report;
use crate::edit::ooxml::Put;
use crate::error::Result;
use crate::pkg::{
    CONTENT_TYPES, NewPart, PKG_REL_NS, Package, REL_NS, Repack, SheetKind, SheetPart, damaged,
    relative, rels_edited, rels_of, repack, types_edited,
};
use crate::value::{Value, date_text, number_text};
use crate::xml::patch::{Patches, parse};
use crate::xml::{WORKBOOK_ORDER, esc_attr};
use crate::xmlns::MAIN;
use crate::{Cancel, Open};
use std::collections::{HashMap, HashSet};

const PIVOT_CT: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.pivotTable+xml";
const CACHE_CT: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.pivotCacheDefinition+xml";
const RECORDS_CT: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.pivotCacheRecords+xml";

// ---------- 读 ----------

/// 一张透视表：名字、缓存部件、数据源写的名字（表格对象名、定义的名称），缓存的字段和透视表用没用着它。
#[derive(Debug, Clone)]
pub(crate) struct PivotUse {
    pub name: String,
    pub cache: String,
    pub source_name: Option<String>,
    /// (缓存字段名, 透视表用着它：在行、列、筛选里，或是值字段)。
    pub fields: Vec<(String, bool)>,
}

impl PivotUse {
    /// 用着字段 `field` 吗（不分大小写）。
    pub(crate) fn uses(&self, field: &str) -> bool {
        self.fields
            .iter()
            .any(|(n, used)| *used && n.same_text(field))
    }
}

/// 整份的透视表和它们用着的字段。读不懂的透视表略过。
pub(crate) fn pivots(pkg: &Package, cancel: Option<&Cancel>) -> Result<Vec<PivotUse>> {
    let graph = pkg.graph()?;
    let mut out = vec![];
    let names: Vec<String> = {
        let mut v: Vec<String> = graph
            .kinds()
            .into_iter()
            .filter(|(_, k)| k == "pivotTable")
            .map(|(p, _)| p)
            .collect();
        v.sort();
        v
    };
    for part in names {
        check(cancel)?;
        let Some(xml) = pkg.read(&part)? else {
            continue;
        };
        let Some(root) = parse(&xml) else { continue };
        let name = root.attr("name").unwrap_or_default().to_string();
        let used: Vec<bool> = root
            .child("pivotFields")
            .map(|f| {
                f.kids("pivotField")
                    .map(|p| {
                        p.attr("axis").is_some()
                            || matches!(p.attr("dataField"), Some("1" | "true"))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let Some(cache) = graph
            .rels
            .get(&part)
            .into_iter()
            .flatten()
            .find(|r| r.kind == "pivotCacheDefinition" && !r.external)
            .map(|r| r.target.clone())
        else {
            continue;
        };
        let Some(cxml) = pkg.read(&cache)? else {
            continue;
        };
        let Some(croot) = parse(&cxml) else { continue };
        let source_name = croot
            .path(&["cacheSource", "worksheetSource"])
            .and_then(|w| w.attr("name"))
            .map(str::to_string);
        let mut fields: Vec<(String, bool)> = croot
            .child("cacheFields")
            .map(|f| {
                f.kids("cacheField")
                    .enumerate()
                    .map(|(i, c)| {
                        (
                            c.attr("name").unwrap_or_default().to_string(),
                            used.get(i).copied().unwrap_or(false),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        // 用着的分组字段，它的底（`fieldGroup base`）也算用着：改名、删了刷新后分组就断了
        let bases: Vec<usize> = croot
            .child("cacheFields")
            .map(|f| {
                f.kids("cacheField")
                    .enumerate()
                    .filter(|(i, _)| used.get(*i).copied().unwrap_or(false))
                    .filter_map(|(_, c)| c.child("fieldGroup")?.attr("base")?.parse().ok())
                    .collect()
            })
            .unwrap_or_default();
        for b in bases {
            if let Some(f) = fields.get_mut(b) {
                f.1 = true;
            }
        }
        out.push(PivotUse {
            name,
            cache,
            source_name,
            fields,
        });
    }
    Ok(out)
}

/// 已有的一张透视表部件：在哪张表、表的关系号、上次刷新的位置、筛选占几行几列、缓存。
pub(super) struct PivotPart {
    pub part: String,
    pub sheet: usize,
    pub rid: String,
    pub name: String,
    pub location: Area,
    pub pages: u32,
    pub page_cols: u32,
    pub filters: u32,
    across: bool,
    pub cache: Option<String>,
    /// 缓存设成了打开时刷新（刷新出多大事先不知道）。
    pub refresh: bool,
    /// 连着数据透视图、切片器、日程表。
    pub linked: bool,
}

impl PivotPart {
    // 两格一组的筛选字段之间、主体上面的空隙都可能写着别的内容。
    pub(super) fn occupied(&self) -> impl Iterator<Item = Area> + '_ {
        let cols = self.page_cols.max(1);
        let rows = self.pages.max(1);
        std::iter::once(self.location).chain((0..self.filters.min(16384)).map(move |i| {
            let (row, col) = if self.across {
                (i / cols, i % cols)
            } else {
                (i % rows, i / rows)
            };
            let r = self.area().first_row + row;
            let c = self.location.first_col + col * 3;
            Area {
                first_col: c,
                last_col: c + 1,
                first_row: r,
                last_row: r,
            }
        }))
    }

    pub(super) fn valid_filters(&self) -> bool {
        let cols = self.page_cols.max(1);
        if self.pages == 0 {
            return self.filters == 0 && self.page_cols == 0;
        }
        self.filters <= 16384
            && self.pages <= self.location.first_row.saturating_sub(2)
            && cols <= (16386 - self.location.first_col) / 3
            && self
                .filters
                .div_ceil(if self.across { cols } else { self.pages })
                == if self.across { self.pages } else { cols }
            && self.filters >= cols.max(self.pages)
    }

    pub(super) fn area(&self) -> Area {
        crate::tables::pivot_area(self.location, self.pages, self.page_cols)
    }
}

/// 整份的透视表部件（读不懂的略过）。
pub(super) fn read_parts(
    pkg: &Package<'_>,
    sheets: &[SheetPart],
    cancel: Option<&Cancel>,
) -> Result<Vec<PivotPart>> {
    let linked = crate::tables::linked_pivots(&pkg.names, &|p| pkg.read(p).ok().flatten());
    let mut out = vec![];
    for (i, s) in sheets.iter().enumerate() {
        let Some(part) = &s.part else { continue };
        if s.kind != SheetKind::Work {
            continue;
        }
        for rel in pkg.rels(part)? {
            if rel.external || rel.kind != "pivotTable" {
                continue;
            }
            check(cancel)?;
            let Some(xml) = pkg.read(&rel.target)? else {
                continue;
            };
            let Some(root) = parse(&xml) else { continue };
            let Some(loc) = root.child("location") else {
                continue;
            };
            let Some(location) = loc.attr("ref").and_then(parse_range) else {
                continue;
            };
            let num = |k: &str| {
                loc.attr(k)
                    .map_or(0, |v| v.trim().parse().unwrap_or(u32::MAX))
            };
            let cache = pkg
                .rels(&rel.target)?
                .into_iter()
                .find(|r| r.kind == "pivotCacheDefinition" && !r.external)
                .map(|r| r.target);
            let refresh = match &cache {
                Some(c) => pkg
                    .read(c)?
                    .and_then(|x| parse(&x))
                    .is_some_and(|r| matches!(r.attr("refreshOnLoad"), Some("1" | "true"))),
                None => false,
            };
            let name = root.attr("name").unwrap_or_default().to_string();
            out.push(PivotPart {
                part: rel.target.clone(),
                sheet: i,
                rid: rel.id.clone(),
                linked: linked.iter().any(|n| n.same_text(&name)),
                name,
                location,
                pages: num("rowPageCount"),
                page_cols: num("colPageCount"),
                filters: root
                    .child("pageFields")
                    .map_or(0, |f| f.kids("pageField").count() as u32),
                across: matches!(root.attr("pageOverThenDown"), Some("true" | "1")),
                cache,
                refresh,
            });
        }
    }
    Ok(out)
}

// ---------- 删 ----------

/// 删透视表的规划：找到、查连着的和保护，清格子的活放进 `cells`。交回删掉的（`st.pivots` 的下标）。
pub(super) fn plan_deletes(
    st: &mut State<'_>,
    req: &TableRequest,
    report: &mut Report,
    cells: &mut Vec<(String, u32, u32, Put)>,
) -> Result<Vec<usize>> {
    let mut gone: Vec<usize> = vec![];
    for (j, d) in req.delete_pivots.iter().enumerate() {
        check(st.cancel)?;
        let k = match locate(st, &d.pivot, &d.sheet) {
            Ok(k) => k,
            Err(why) => {
                report.reject(
                    item("delete_pivots", j, d.sheet.trim(), d.pivot.trim()),
                    why,
                );
                continue;
            }
        };
        let p = &st.pivots[k];
        let (name, si, area, linked) = (p.name.clone(), p.sheet, p.area(), p.linked);
        let sheet = st.sheets[si].name.clone();
        let it = item("delete_pivots", j, &sheet, &name);
        if gone.contains(&k) {
            report.reject(it, format!("透视表「{name}」在一批里出现了两次"));
            continue;
        }
        if linked {
            report.reject(
                it,
                format!(
                    "透视表「{name}」连着数据透视图、切片器或日程表：请用户在 Excel 里先删掉它们"
                ),
            );
            continue;
        }
        if !st.pivots[k].valid_filters() {
            report.reject(it, "透视表筛选字段的数量或位置不对，不能安全清格子");
            continue;
        }
        if st.sheet(si)?.protected {
            report.reject(
                it,
                format!("表「{sheet}」设了保护，不能删上面的透视表「{name}」"),
            );
            continue;
        }
        report.done(
            it.before(area.to_string()),
            format!("删了透视表「{name}」，清掉了「{sheet}」{area}"),
        );
        for a in st.pivots[k].occupied() {
            check(st.cancel)?;
            cells.push((
                sheet.clone(),
                a.first_col,
                a.first_row,
                Put::Clear(a.last_col, a.last_row),
            ));
            st.cleared.push((si, a));
        }
        for u in getpivotdata_users(st, &sheet)? {
            report.warn(
                "delete_pivots",
                j,
                format!("{u} 用 GETPIVOTDATA 取透视表「{name}」的数，删了以后会出错（#REF!）"),
            );
        }
        gone.push(k);
    }
    Ok(gone)
}

/// 用 GETPIVOTDATA 取表 `sheet` 上透视表的数的公式（前几处）：删、改透视表时只提醒。
pub(super) fn getpivotdata_users(st: &mut State<'_>, sheet: &str) -> Result<Vec<String>> {
    let quoted = format!("'{}'!", sheet.replace('\'', "''")).to_uppercase();
    let plain = format!("{sheet}!").to_uppercase();
    Ok(st
        .formulas()?
        .iter()
        .filter(|(spot, f)| {
            let up = f.to_uppercase();
            up.contains("GETPIVOTDATA(")
                && (up.contains(&quoted)
                    || up.contains(&plain)
                    || (spot.sheet.as_deref().is_some_and(|s| s.same_text(sheet))
                        && !up.contains('!')))
        })
        .map(|(spot, _)| spot.label())
        .take(5)
        .collect())
}

/// 按名字（和表名）找一张已有的透视表。
pub(super) fn locate(
    st: &State<'_>,
    pivot: &str,
    sheet: &str,
) -> std::result::Result<usize, String> {
    let (want, on) = (pivot.trim(), sheet.trim());
    let mut hits: Vec<usize> = (0..st.pivots.len())
        .filter(|&k| st.pivots[k].name.same_text(want))
        .collect();
    if !on.is_empty() {
        hits.retain(|&k| st.sheets[st.pivots[k].sheet].name.same_text(on));
    }
    match hits.as_slice() {
        [k] => Ok(*k),
        [] => Err(missing(st, want)),
        _ => {
            let sheets: Vec<&str> = hits
                .iter()
                .map(|&k| st.sheets[st.pivots[k].sheet].name.as_str())
                .collect();
            Err(format!(
                "几张表上都有叫「{want}」的透视表（「{}」）：写 sheet 说是哪张",
                sheets.join("」「")
            ))
        }
    }
}

fn missing(st: &State<'_>, want: &str) -> String {
    if st.pivots.is_empty() {
        return format!("没有叫「{want}」的透视表：这份文件里没有透视表");
    }
    let have: Vec<String> = st
        .pivots
        .iter()
        .map(|p| format!("「{}」（「{}」）", p.name, st.sheets[p.sheet].name))
        .collect();
    format!("没有叫「{want}」的透视表：有{}", have.join("、"))
}

// ---------- 建 ----------

/// 这一批做完以后的一个表格对象（新建透视表找数据源用）。
pub(super) struct TableGeom {
    pub name: String,
    pub sheet: usize,
    pub area: Area,
    pub header: bool,
    pub totals: bool,
    pub columns: Vec<String>,
}

/// 新透视表放哪：已有的表（下标），或新建的表（名字、放在哪张表后面）。
enum Target {
    Old(usize),
    New { name: String, after: String },
}

/// 缓存里的一个字段。
struct CacheField {
    name: String,
    num_fmt: u32,
    /// 分组加出来的（年、季度）：`databaseField="0"`。
    extra: bool,
    /// `<sharedItems …>`（分组加出来的没有）。
    shared: String,
    /// `<fieldGroup …>`。
    group: String,
    /// 透视表字段上要列出的项数（选值的筛选、分组的）。
    items: usize,
}

struct DataField {
    field: usize,
    name: String,
    subtotal: Option<&'static str>,
    /// `showDataAs`（占总计、占行、占列）。
    percent: Option<&'static str>,
    code: Option<String>,
    fmt: Option<u32>,
}

/// 规划好的一张新透视表。
pub(super) struct NewPivot {
    name: String,
    target: Target,
    /// 主体左上角（`location ref`）。
    body: (u32, u32),
    source: String,
    fields: Vec<CacheField>,
    rows: Vec<usize>,
    cols: Vec<usize>,
    pages: Vec<(usize, Option<usize>)>,
    values: Vec<DataField>,
    /// 右边的总计列、最下面的总计行。
    totals: (bool, bool),
    sorts: Vec<Sort>,
}

/// 一个字段的排序：(字段, 从大到小, 按第几个值字段)。
pub(super) type Sort = (usize, bool, Option<usize>);

/// 一批新建的透视表，和要改的样式表（自定义数字格式）。
#[derive(Default)]
pub(super) struct Adds {
    list: Vec<NewPivot>,
    styles: Option<(String, String)>,
}

impl Adds {
    pub(super) fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
}

/// 数据源读成：在哪张表、字段名、字段在哪列、数据行，写进缓存的 `worksheetSource`、给人看的写法。
pub(super) struct Source {
    pub sheet: usize,
    pub first_col: u32,
    pub rows: (u32, u32),
    pub fields: Vec<String>,
    pub xml: String,
    pub text: String,
}

/// 新建透视表的规划。`tables` 是这一批做完以后的表格对象，`gone` 是这一批删的透视表，`headers` 是这一批
/// 改写的表头格子（表, 列, 行）→ 字。
pub(super) fn plan_adds(
    st: &mut State<'_>,
    req: &TableRequest,
    tables: &[TableGeom],
    gone: &[usize],
    headers: &HashMap<(usize, u32, u32), String>,
    report: &mut Report,
) -> Result<Adds> {
    let mut adds = Adds::default();
    let mut new_sheets: Vec<String> = vec![];
    for (j, a) in req.add_pivots.iter().enumerate() {
        check(st.cancel)?;
        match plan_one(st, a, tables, gone, headers, &adds.list, &new_sheets)? {
            Ok((p, text)) => {
                let sheet = match &p.target {
                    Target::New { name, .. } => name.clone(),
                    Target::Old(i) => st.sheets[*i].name.clone(),
                };
                report.done(item("add_pivots", j, &sheet, &p.name), text);
                if !req.recalc {
                    report.warn("add_pivots", j, format!(
                        "透视表「{}」的格子要 Excel 打开时刷新才有数（引擎不汇总）；要现在看结果写 recalc=true",
                        p.name
                    ));
                }
                if let Target::New { name, .. } = &p.target {
                    new_sheets.push(name.clone());
                }
                adds.list.push(p);
            }
            Err(why) => {
                let at = a.name.clone().unwrap_or_default();
                let sheet = a.sheet.clone().unwrap_or_default();
                report.reject(item("add_pivots", j, &sheet, &at), why);
            }
        }
    }
    Ok(adds)
}

/// 自定义数字格式登记进样式表：新建的和改的一起。
pub(super) fn plan_formats(
    st: &State<'_>,
    adds: &mut Adds,
    edits: &mut [Edited],
    report: &mut Report,
) -> Result<()> {
    let codes: Vec<String> = adds
        .list
        .iter()
        .flat_map(|p| p.values.iter().filter_map(|v| v.code.clone()))
        .chain(edits.iter().flat_map(|e| e.codes()))
        .collect();
    if !codes.is_empty() {
        let graph = st.pkg.graph()?;
        let part = graph
            .kinds()
            .into_iter()
            .find(|(_, k)| k == "styles")
            .map(|(p, _)| p);
        let xml = match &part {
            Some(p) => st.pkg.read(p)?,
            None => None,
        };
        match crate::format::write::number_formats(xml.as_deref(), &codes) {
            Some((ids, new)) => {
                let mut ids = ids.into_iter();
                for v in adds.list.iter_mut().flat_map(|p| p.values.iter_mut()) {
                    if v.code.is_some() {
                        v.fmt = ids.next().filter(|id| *id != 0);
                    }
                }
                for e in edits.iter_mut() {
                    e.set_formats(&mut ids);
                }
                adds.styles = part.zip(new);
            }
            None => report.reject_all(
                "值字段的 number_format 要登记进样式表，这份文件的样式表读不懂（或没有）：先不写 number_format",
            ),
        }
    }
    Ok(())
}

/// 去掉 `[ ] : * ? / \`，截到 31 字。
fn clean_sheet_name(name: &str) -> String {
    let t: String = name
        .chars()
        .filter(|c| !matches!(c, '[' | ']' | ':' | '*' | '?' | '/' | '\\'))
        .collect();
    let t = t.trim().trim_matches('\'').trim();
    t.chars().take(31).collect()
}

/// `表!A1:E13` 拆成 (表名, 范围)；表名去掉引号。
pub(super) fn split_ref(text: &str) -> Option<(String, String)> {
    let t = text.trim().trim_start_matches('=');
    let at = t.rfind('!')?;
    let (s, r) = (&t[..at], &t[at + 1..]);
    Some((crate::formula::unquote_sheet(s), r.trim().to_string()))
}

/// 整列（`A:E`）、整行（`1:20`）的写法。
pub(super) fn whole_lines(r: &str) -> bool {
    let t = r.replace('$', "");
    let Some((a, b)) = t.split_once(':') else {
        return false;
    };
    let letters = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphabetic());
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    (letters(a) && letters(b)) || (digits(a) && digits(b))
}

pub(super) fn sheet_of(st: &State<'_>, name: &str) -> Option<usize> {
    st.sheets
        .iter()
        .position(|s| s.name == name)
        .or_else(|| st.sheets.iter().position(|s| s.name.same_text(name)))
}

/// 读成的数据源（字段名, (首行数据, 末行)），或拒绝的原因。
type Read = std::result::Result<(Vec<String>, (u32, u32)), String>;

/// 一块范围（表上的）读成数据源：第一行是字段名。
fn range_source(
    st: &mut State<'_>,
    sheet: usize,
    area: Area,
    headers: &HashMap<(usize, u32, u32), String>,
    what: &str,
) -> Result<Read> {
    if st.sheets[sheet].kind != SheetKind::Work {
        return Ok(Err(format!(
            "「{}」是图表页，做不了数据源",
            st.sheets[sheet].name
        )));
    }
    if area.last_row == area.first_row {
        return Ok(Err(format!(
            "数据源 {what} 只有一行：第一行是字段名，下面至少要有一行数据"
        )));
    }
    let s = st.sheet(sheet)?;
    let mut fields: Vec<String> = vec![];
    for c in area.first_col..=area.last_col {
        let text = headers
            .get(&(sheet, c, area.first_row))
            .cloned()
            .or_else(|| s.cell(c, area.first_row).map(|x| x.display()))
            .unwrap_or_default();
        if text.trim().is_empty() {
            return Ok(Err(format!(
                "数据源第一行的 {} 是空的：字段要有名字（先用 excel_edit 写上）",
                cell_name(c, area.first_row)
            )));
        }
        if fields.iter().any(|f| f.same_text(&text)) {
            return Ok(Err(format!("数据源第一行有两个「{text}」：字段名不能重名")));
        }
        fields.push(text);
    }
    Ok(Ok((fields, (area.first_row + 1, area.last_row))))
}

pub(super) fn resolve(
    st: &mut State<'_>,
    text: &str,
    tables: &[TableGeom],
    headers: &HashMap<(usize, u32, u32), String>,
) -> Result<std::result::Result<Source, String>> {
    let t = text.trim();
    // 表!范围
    if let Some((sheet, r)) = split_ref(t) {
        if whole_lines(&r) {
            return Ok(Err(format!(
                "数据源要有界的范围（不认整列、整行 {r}）：写成 A1:E200 这样；数据会变多时先做成表格对象"
            )));
        }
        let Some(si) = sheet_of(st, &sheet) else {
            return Ok(Err(format!("数据源 {t}：没有叫「{sheet}」的表")));
        };
        let Some(area) = parse_range(&r) else {
            return Ok(Err(format!("数据源 {t} 的范围看不懂：写成 表!A1:E200")));
        };
        let name = st.sheets[si].name.clone();
        let (fields, rows) = match range_source(st, si, area, headers, t)? {
            Ok(x) => x,
            Err(why) => return Ok(Err(why)),
        };
        return Ok(Ok(Source {
            sheet: si,
            first_col: area.first_col,
            rows,
            fields,
            xml: format!(
                "<worksheetSource ref=\"{area}\" sheet=\"{}\"/>",
                esc_attr(&name)
            ),
            text: format!("表「{name}」{area}"),
        }));
    }
    // 表格对象
    if let Some(g) = tables.iter().find(|g| g.name.same_text(t)) {
        let first = g.area.first_row + g.header as u32;
        let last = g.area.last_row - g.totals as u32;
        if last < first {
            return Ok(Err(format!("表格对象「{}」没有数据行", g.name)));
        }
        return Ok(Ok(Source {
            sheet: g.sheet,
            first_col: g.area.first_col,
            rows: (first, last),
            fields: g.columns.clone(),
            xml: format!("<worksheetSource name=\"{}\"/>", esc_attr(&g.name)),
            text: format!("「{}」（表格对象）", g.name),
        }));
    }
    // 定义的名称
    let found = st
        .book
        .defined_names()
        .iter()
        .filter(|d| !d.builtin && d.name.same_text(t))
        .min_by_key(|d| d.sheet.is_some())
        .map(|d| (d.name.clone(), d.refers_to.clone(), d.sheet.clone()));
    if let Some((name, refers, scope)) = found {
        let target = split_ref(&refers).and_then(|(s, r)| {
            let si = sheet_of(st, &s)?;
            let area = (!whole_lines(&r)).then(|| parse_range(&r)).flatten()?;
            Some((si, area))
        });
        let Some((si, area)) = target else {
            return Ok(Err(format!(
                "定义的名称「{name}」指的是 {refers}，不是一张表上有界的一块：数据源要写 表!A1:E200、表格对象名或指向一块格子的名称"
            )));
        };
        let (fields, rows) = match range_source(st, si, area, headers, &name)? {
            Ok(x) => x,
            Err(why) => return Ok(Err(why)),
        };
        return Ok(Ok(Source {
            sheet: si,
            first_col: area.first_col,
            rows,
            fields,
            // 只在一张表里有效的名称：Excel 照 `sheet` 找它
            xml: match &scope {
                Some(on) => format!(
                    "<worksheetSource name=\"{}\" sheet=\"{}\"/>",
                    esc_attr(&name),
                    esc_attr(on)
                ),
                None => format!("<worksheetSource name=\"{}\"/>", esc_attr(&name)),
            },
            text: format!("「{name}」（定义的名称 = {refers}）"),
        }));
    }
    Ok(Err(format!(
        "没有叫「{t}」的表格对象或定义的名称：范围要带表名，如 流水!A1:E13"
    )))
}

/// 一列里各格的种类。
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Text,
    Num,
    Date,
}

/// 缓存里写得出的日期：序号 0（1900-01-00）、60（Excel 的 1900-02-29）没有对应的 `xsd:dateTime`，只有时间的
/// 值（`time_only`）不是哪一天，都不当日期用。
pub(super) fn real_date(serial: f64, time_only: bool) -> bool {
    !time_only && serial >= 1.0 && serial.floor() != 60.0
}

/// 日期序号写成缓存里的样子：`2026-01-05T00:00:00`。
fn iso(serial: f64) -> String {
    let day = date_text(serial.floor(), false).unwrap_or_default();
    let secs = ((serial - serial.floor()) * 86_400.0).round() as i64;
    let secs = secs.clamp(0, 86_399);
    format!(
        "{day}T{:02}:{:02}:{:02}",
        secs / 3600,
        secs % 3600 / 60,
        secs % 60
    )
}

/// 日期序号的年、月、日。
fn ymd(serial: f64) -> (i64, u32, u32) {
    let t = date_text(serial.floor(), false).unwrap_or_default();
    let mut it = t.split('-');
    let y = it.next().and_then(|v| v.parse().ok()).unwrap_or(1900);
    let m = it.next().and_then(|v| v.parse().ok()).unwrap_or(1);
    let d = it.next().and_then(|v| v.parse().ok()).unwrap_or(1);
    (y, m, d)
}

/// 数据源一列的数据行：(行, 值)。
pub(super) fn column(st: &mut State<'_>, src: &Source, k: usize) -> Result<Vec<(u32, Value)>> {
    let col = src.first_col + k as u32;
    let s = st.sheet(src.sheet)?;
    Ok((src.rows.0..=src.rows.1)
        .map(|r| {
            (
                r,
                s.cell(col, r)
                    .map(|c| c.value.clone())
                    .unwrap_or(Value::Empty),
            )
        })
        .collect())
}

/// 筛选选一个值：列出这一列有哪些值（`sharedItems`），交回 (XML, 项数, 选中的下标)。
pub(super) fn pick(
    field: &str,
    values: &[(u32, Value)],
    want: &str,
) -> std::result::Result<(String, usize, usize), String> {
    let mut kind: Option<Kind> = None;
    let mut blank = false;
    // (显示的字, 写进缓存的项)
    let mut items: Vec<(String, String, f64)> = vec![];
    for (r, v) in values {
        let (k, shown, item, x) = match v {
            Value::Empty => {
                blank = true;
                continue;
            }
            Value::Text(t) if t.is_empty() => {
                blank = true;
                continue;
            }
            Value::Text(t) => (
                Kind::Text,
                t.clone(),
                format!("<s v=\"{}\"/>", esc_attr(t)),
                0.0,
            ),
            Value::Number(x) | Value::Percent(x) => (
                Kind::Num,
                v.display(),
                format!("<n v=\"{}\"/>", number_text(*x)),
                *x,
            ),
            Value::Date { serial, time_only } if !real_date(*serial, *time_only) => {
                return Err(format!(
                    "「{field}」列第 {r} 行是 {}：只有时间或 1900-01-00、1900-02-29 这样的日期写不进缓存，不能选值；不写 value 是全部",
                    v.display()
                ));
            }
            Value::Date { serial, .. } => (
                Kind::Date,
                v.display(),
                format!("<d v=\"{}\"/>", iso(*serial)),
                *serial,
            ),
            Value::Bool(_) | Value::Error(_) => {
                return Err(format!(
                    "「{field}」列第 {r} 行是 {}：只认文字、数或日期，不能选值；不写 value 是全部",
                    v.display()
                ));
            }
        };
        match kind {
            None => kind = Some(k),
            Some(was) if was != k => {
                return Err(format!(
                    "「{field}」列里文字、数、日期混着，不能选值；不写 value 是全部"
                ));
            }
            _ => {}
        }
        let dup = match k {
            Kind::Text => items.iter().any(|(s, _, _)| s.same_text(&shown)),
            _ => items.iter().any(|(_, _, y)| *y == x),
        };
        if !dup {
            items.push((shown, item, x));
        }
    }
    let Some(kind) = kind else {
        return Err(format!("「{field}」列里没有值，选不了"));
    };
    let at = items
        .iter()
        .position(|(s, _, _)| s == want)
        .or_else(|| items.iter().position(|(s, _, _)| s.same_text(want)));
    let Some(at) = at else {
        let have: Vec<&str> = items.iter().take(10).map(|(s, _, _)| s.as_str()).collect();
        return Err(format!(
            "「{field}」列里没有「{want}」：有 {}{}",
            have.join("、"),
            if items.len() > 10 { "…" } else { "" }
        ));
    };
    let mut attrs = String::new();
    let (lo, hi) = items
        .iter()
        .fold((f64::MAX, f64::MIN), |(a, b), (_, _, x)| {
            (a.min(*x), b.max(*x))
        });
    match kind {
        Kind::Text => {}
        Kind::Num => {
            if !blank {
                attrs.push_str(" containsSemiMixedTypes=\"0\"");
            }
            attrs.push_str(" containsString=\"0\"");
            if blank {
                attrs.push_str(" containsBlank=\"1\"");
            }
            attrs.push_str(" containsNumber=\"1\"");
            if items.iter().all(|(_, _, x)| x.fract() == 0.0) {
                attrs.push_str(" containsInteger=\"1\"");
            }
            attrs.push_str(&format!(
                " minValue=\"{}\" maxValue=\"{}\"",
                number_text(lo),
                number_text(hi)
            ));
        }
        Kind::Date => {
            if !blank {
                attrs.push_str(" containsSemiMixedTypes=\"0\"");
            }
            attrs.push_str(" containsNonDate=\"0\" containsDate=\"1\" containsString=\"0\"");
            if blank {
                attrs.push_str(" containsBlank=\"1\"");
            }
            attrs.push_str(&format!(" minDate=\"{}\" maxDate=\"{}\"", iso(lo), iso(hi)));
        }
    }
    if kind == Kind::Text && blank {
        attrs.push_str(" containsBlank=\"1\"");
    }
    let n = items.len() + blank as usize;
    let body: String = items.iter().map(|(_, x, _)| x.as_str()).collect::<String>()
        + if blank { "<m/>" } else { "" };
    Ok((
        format!("<sharedItems{attrs} count=\"{n}\">{body}</sharedItems>"),
        n,
        at,
    ))
}

/// 分组的一级：years 0、quarters 1、months 2（越大越细）。
fn level(by: &str) -> Option<u8> {
    match by.trim().to_ascii_lowercase().as_str() {
        "years" => Some(0),
        "quarters" => Some(1),
        "months" => Some(2),
        _ => None,
    }
}

const LEVEL_BY: [&str; 3] = ["years", "quarters", "months"];
const LEVEL_TEXT: [&str; 3] = ["按年", "按季度", "按月"];
const LEVEL_FIELD: [&str; 3] = ["年", "季度", ""];

/// 一级分组的项：头尾「<起」「>止」，中间是 2025年…、第一季…、1月…。
fn group_items(lv: u8, lo: f64, end: f64) -> Vec<String> {
    let (y0, m0, d0) = ymd(lo);
    let (y1, m1, d1) = ymd(end);
    let mut out = vec![format!("<{y0}/{m0}/{d0}")];
    match lv {
        0 => {
            let last = ymd(end - 1.0).0;
            out.extend((y0..=last).map(|y| format!("{y}年")));
        }
        1 => out.extend(["第一季", "第二季", "第三季", "第四季"].map(String::from)),
        _ => out.extend((1..=12).map(|m| format!("{m}月"))),
    }
    out.push(format!(">{y1}/{m1}/{d1}"));
    out
}

fn group_xml(lv: u8, base: usize, par: Option<usize>, lo: f64, end: f64) -> (String, usize) {
    let items = group_items(lv, lo, end);
    let body: String = items
        .iter()
        .map(|s| format!("<s v=\"{}\"/>", esc_attr(s)))
        .collect();
    let par = par.map(|p| format!(" par=\"{p}\"")).unwrap_or_default();
    (
        format!(
            "<fieldGroup{par} base=\"{base}\"><rangePr groupBy=\"{}\" startDate=\"{}\" endDate=\"{}\"/><groupItems count=\"{}\">{body}</groupItems></fieldGroup>",
            LEVEL_BY[lv as usize],
            iso(lo),
            iso(end),
            items.len()
        ),
        items.len(),
    )
}

pub(super) fn subtotal(
    f: Option<&str>,
) -> std::result::Result<(Option<&'static str>, &'static str), String> {
    match f.map(|x| x.trim().to_ascii_lowercase()).as_deref() {
        None | Some("" | "sum") => Ok((None, "求和项")),
        Some("count") => Ok((Some("count"), "计数项")),
        Some("average") => Ok((Some("average"), "平均值项")),
        Some("max") => Ok((Some("max"), "最大值项")),
        Some("min") => Ok((Some("min"), "最小值项")),
        Some(x) => Err(format!(
            "值字段的 function 只认 sum、count、average、max、min，没有「{x}」"
        )),
    }
}

/// `percent_of` 的写法 → `showDataAs`：没写交 `None`，`none` 交 `Some(None)`。
pub(super) fn percent(
    p: Option<&str>,
) -> std::result::Result<Option<Option<&'static str>>, String> {
    Ok(match p.map(str::trim) {
        None | Some("") => None,
        Some("none") => Some(None),
        Some("total") => Some(Some("percentOfTotal")),
        Some("row") => Some(Some("percentOfRow")),
        Some("column") => Some(Some("percentOfCol")),
        Some(x) => {
            return Err(format!(
                "percent_of 只认 none、total、row、column，没有「{x}」"
            ));
        }
    })
}

/// `showDataAs` 给人看的写法。
pub(super) fn percent_text(p: Option<&str>) -> &'static str {
    match p {
        Some("percentOfTotal") => "占总计",
        Some("percentOfRow") => "占行",
        Some("percentOfCol") => "占列",
        None | Some("normal") => "",
        Some(_) => "别的显示方式",
    }
}

/// `grand_totals` 的写法 → (右边的总计列, 最下面的总计行)。文件里 `colGrandTotals` 管右边那列、`rowGrandTotals` 管
/// 最下面那行（真 Excel 量过，和字面、界面上的叫法相反）。
pub(super) fn grand_totals(p: Option<&str>) -> std::result::Result<Option<(bool, bool)>, String> {
    Ok(match p.map(str::trim) {
        None | Some("") => None,
        Some("both") => Some((true, true)),
        Some("right") => Some((true, false)),
        Some("bottom") => Some((false, true)),
        Some("none") => Some((false, false)),
        Some(x) => {
            return Err(format!(
                "grand_totals 只认 both、right、bottom、none，没有「{x}」"
            ));
        }
    })
}

pub(super) fn totals_text(t: (bool, bool)) -> &'static str {
    match t {
        (true, true) => "行列都有",
        (true, false) => "只有右边的总计列",
        (false, true) => "只有最下面的总计行",
        (false, false) => "没有",
    }
}

/// `sort` 换成字段号：`axis` 是行、列上的字段，`values` 是值字段的 (显示名, 字段名)。
pub(super) fn plan_sorts(
    list: &[PivotSort],
    names: &[String],
    axis: &[usize],
    values: &[(String, String)],
) -> std::result::Result<Vec<Sort>, String> {
    let mut out: Vec<Sort> = vec![];
    for s in list {
        let want = s.field.trim();
        let Some(k) = axis.iter().copied().find(|&k| names[k].same_text(want)) else {
            return Err(format!("排序的字段「{want}」要在行或列上"));
        };
        if out.iter().any(|(f, _, _)| *f == k) {
            return Err(format!("字段「{want}」排了两次"));
        }
        let by = match s.by.as_deref().map(str::trim).filter(|b| !b.is_empty()) {
            None => None,
            Some(b) => {
                let named = values.iter().position(|(n, _)| n.same_text(b));
                let hits: Vec<usize> = (0..values.len())
                    .filter(|&i| values[i].1.same_text(b))
                    .collect();
                match (named, hits.as_slice()) {
                    (Some(i), _) => Some(i),
                    (None, [i]) => Some(*i),
                    _ => {
                        let have: Vec<&str> = values.iter().map(|v| v.0.as_str()).collect();
                        return Err(format!(
                            "排序的 by「{b}」要写一个值字段的显示名：有 {}",
                            have.join("、")
                        ));
                    }
                }
            }
        };
        out.push((k, s.descending, by));
    }
    Ok(out)
}

/// 一条排序给人看的写法。
pub(super) fn sort_text(name: &str, descending: bool, by: Option<&str>) -> String {
    let way = if descending {
        "从大到小"
    } else {
        "从小到大"
    };
    match by {
        Some(b) => format!("{name} 按 {b} {way}"),
        None => format!("{name} {way}"),
    }
}

/// 按第 `i` 个值字段的总计排（`pivotField` 里的 `autoSortScope`，照 Excel 的写法；-2 是「数值」）。
pub(super) fn sort_scope(i: usize) -> String {
    format!(
        "<autoSortScope><pivotArea dataOnly=\"0\" outline=\"0\" fieldPosition=\"0\"><references count=\"1\"><reference field=\"4294967294\" count=\"1\" selected=\"0\"><x v=\"{i}\"/></reference></references></pivotArea></autoSortScope>"
    )
}

/// 一块地方上挡着透视表刷新的东西（有值的格子、合并、表格对象、别的透视表），前几处。`hit` 说一格算不算在
/// 里面，`meets` 说一块范围碰不碰得到；`skip` 是正在改的那张透视表。
pub(super) fn in_the_way(
    st: &mut State<'_>,
    si: usize,
    tables: &[TableGeom],
    gone: &[usize],
    skip: Option<usize>,
    hit: &dyn Fn(u32, u32) -> bool,
    meets: &dyn Fn(Area) -> bool,
) -> Result<Vec<String>> {
    let mut hits: Vec<String> = vec![];
    // 这一批删、改的透视表清掉的格子不算
    let cleared: Vec<Area> = st
        .cleared
        .iter()
        .filter(|(s, _)| *s == si)
        .map(|(_, a)| *a)
        .collect();
    let s = st.sheet(si)?;
    for r in &s.rows {
        for x in r.cells.iter().filter(|x| hit(x.col, r.row)) {
            if cleared.iter().any(|a| a.contains(x.col, r.row)) {
                continue;
            }
            if x.formula.is_some() || !matches!(x.value, Value::Empty) {
                hits.push(cell_name(x.col, r.row));
            }
        }
        if hits.len() >= 3 {
            break;
        }
    }
    hits.truncate(3);
    for m in s.merged.iter().filter(|m| meets(**m)) {
        hits.push(format!("合并的格子 {m}"));
    }
    for g in tables.iter().filter(|g| g.sheet == si && meets(g.area)) {
        hits.push(format!("表格对象「{}」", g.name));
    }
    for (k, p) in st.pivots.iter().enumerate() {
        if p.sheet == si && !gone.contains(&k) && Some(k) != skip && p.occupied().any(meets) {
            hits.push(format!("透视表「{}」", p.name));
        }
    }
    Ok(hits)
}

type Planned = std::result::Result<(NewPivot, String), String>;

fn plan_one(
    st: &mut State<'_>,
    a: &AddPivot,
    tables: &[TableGeom],
    gone: &[usize],
    headers: &HashMap<(usize, u32, u32), String>,
    batch: &[NewPivot],
    new_sheets: &[String],
) -> Result<Planned> {
    macro_rules! bail {
        ($($t:tt)*) => { return Ok(Err(format!($($t)*))) };
    }
    let src = match resolve(st, &a.source, tables, headers)? {
        Ok(s) => s,
        Err(why) => return Ok(Err(why)),
    };
    if a.rows.is_empty() && a.columns.is_empty() && a.values.is_empty() {
        bail!(
            "透视表（数据源 {}）的 rows、columns、values 至少给一样",
            src.text
        );
    }
    let find = |n: &str| -> std::result::Result<usize, String> {
        src.fields
            .iter()
            .position(|f| f.same_text(n.trim()))
            .ok_or_else(|| {
                format!(
                    "数据源里没有字段「{}」：有 {}",
                    n.trim(),
                    src.fields.join("、")
                )
            })
    };
    // 轴上的字段
    let mut placed: Vec<usize> = vec![];
    let mut rows = vec![];
    let mut cols = vec![];
    let mut filters: Vec<(usize, Option<String>)> = vec![];
    for (list, out) in [(&a.rows, &mut rows), (&a.columns, &mut cols)] {
        for n in list.iter() {
            let k = match find(n) {
                Ok(k) => k,
                Err(why) => return Ok(Err(why)),
            };
            if placed.contains(&k) {
                bail!("字段「{}」在行、列、筛选里只能放一处", src.fields[k]);
            }
            placed.push(k);
            out.push(k);
        }
    }
    for f in &a.filters {
        let k = match find(&f.field) {
            Ok(k) => k,
            Err(why) => return Ok(Err(why)),
        };
        if placed.contains(&k) {
            bail!("字段「{}」在行、列、筛选里只能放一处", src.fields[k]);
        }
        placed.push(k);
        filters.push((k, f.value.clone()));
    }
    // 缓存字段：数据源的列，分组加的排在最后
    let mut fields: Vec<CacheField> = src
        .fields
        .iter()
        .map(|n| CacheField {
            name: n.clone(),
            num_fmt: 0,
            extra: false,
            shared: "<sharedItems/>".into(),
            group: String::new(),
            items: 0,
        })
        .collect();
    // 分组：字段 → 加出来的字段（从粗到细），最细一级的说法
    let mut grouped: HashMap<usize, (Vec<usize>, &'static str)> = HashMap::new();
    for g in &a.group {
        let k = match find(&g.field) {
            Ok(k) => k,
            Err(why) => return Ok(Err(why)),
        };
        let fname = src.fields[k].clone();
        if !rows.contains(&k) && !cols.contains(&k) {
            bail!("分组的字段「{fname}」要放在行或列上");
        }
        if grouped.contains_key(&k) {
            bail!("字段「{fname}」分了两次组");
        }
        let mut levels: Vec<u8> = vec![];
        for b in &g.by {
            match level(b) {
                Some(l) if !levels.contains(&l) => levels.push(l),
                Some(_) => {}
                None => bail!(
                    "group 的 by 只认 years、quarters、months，没有「{}」",
                    b.trim()
                ),
            }
        }
        if levels.is_empty() {
            bail!("字段「{fname}」的分组 by 至少写一级（years、quarters、months）");
        }
        levels.sort_unstable();
        let values = column(st, &src, k)?;
        let mut dates: Vec<f64> = vec![];
        let mut blank = false;
        for (r, v) in &values {
            match v {
                Value::Date { serial, time_only } if real_date(*serial, *time_only) => {
                    dates.push(serial.floor())
                }
                Value::Empty => blank = true,
                Value::Text(t) if t.is_empty() => blank = true,
                _ => bail!(
                    "「{fname}」列 {} 不是日期，分不了组",
                    cell_name(src.first_col + k as u32, *r)
                ),
            }
        }
        if dates.is_empty() {
            bail!("「{fname}」列里没有日期，分不了组");
        }
        let lo = dates.iter().copied().fold(f64::MAX, f64::min);
        let hi = dates.iter().copied().fold(f64::MIN, f64::max);
        let end = hi + 1.0;
        let finest = *levels.last().unwrap_or(&2);
        // 粗的几级各加一个字段，缓存里从细到粗排（季度在年前面）
        let coarse: Vec<u8> = levels[..levels.len() - 1].iter().rev().copied().collect();
        let mut extra_ids: Vec<(u8, usize)> = vec![];
        for lv in &coarse {
            let base = LEVEL_FIELD[*lv as usize];
            let taken = |n: &str| fields.iter().any(|f| f.name.same_text(n));
            let name = if taken(base) {
                (2..)
                    .map(|i| format!("{base}{i}"))
                    .find(|n| !taken(n))
                    .unwrap_or_default()
            } else {
                base.to_string()
            };
            fields.push(CacheField {
                name,
                num_fmt: 0,
                extra: true,
                shared: String::new(),
                group: String::new(),
                items: 0,
            });
            extra_ids.push((*lv, fields.len() - 1));
        }
        // par 串起来：原字段 → 细的加出来的 → 粗的
        let chain: Vec<usize> = std::iter::once(k)
            .chain(extra_ids.iter().map(|(_, i)| *i))
            .collect();
        let mut lv_of: Vec<u8> = vec![finest];
        lv_of.extend(extra_ids.iter().map(|(l, _)| *l));
        for (pos, &fi) in chain.iter().enumerate() {
            let (xml, n) = group_xml(lv_of[pos], k, chain.get(pos + 1).copied(), lo, end);
            fields[fi].group = xml;
            fields[fi].items = n;
        }
        let mut attrs = String::new();
        if !blank {
            attrs.push_str(" containsSemiMixedTypes=\"0\"");
        }
        attrs.push_str(" containsNonDate=\"0\" containsDate=\"1\" containsString=\"0\"");
        if blank {
            attrs.push_str(" containsBlank=\"1\"");
        }
        fields[k].shared = format!(
            "<sharedItems{attrs} minDate=\"{}\" maxDate=\"{}\"/>",
            iso(lo),
            iso(hi)
        );
        fields[k].num_fmt = 14;
        let extras_coarse_first: Vec<usize> = extra_ids.iter().rev().map(|(_, i)| *i).collect();
        grouped.insert(k, (extras_coarse_first, LEVEL_TEXT[finest as usize]));
    }
    // 筛选选值
    let mut pages: Vec<(usize, Option<usize>)> = vec![];
    for (k, value) in &filters {
        match value.as_deref().map(str::trim) {
            None | Some("") => pages.push((*k, None)),
            Some(v) => {
                let values = column(st, &src, *k)?;
                match pick(&src.fields[*k], &values, v) {
                    Ok((xml, n, at)) => {
                        fields[*k].shared = xml;
                        fields[*k].items = n;
                        pages.push((*k, Some(at)));
                    }
                    Err(why) => return Ok(Err(why)),
                }
            }
        }
    }
    // 值字段
    let mut values: Vec<DataField> = vec![];
    for v in &a.values {
        let k = match find(&v.field) {
            Ok(k) => k,
            Err(why) => return Ok(Err(why)),
        };
        let (sub, label) = match subtotal(v.function.as_deref()) {
            Ok(x) => x,
            Err(why) => return Ok(Err(why)),
        };
        let name = match v.name.as_deref().map(str::trim) {
            Some(n) if !n.is_empty() => {
                if let Some(f) = fields.iter().find(|f| f.name.same_text(n)) {
                    bail!(
                        "显示名「{n}」和字段「{}」同名：换个名字，如「{}合计」",
                        f.name,
                        f.name
                    );
                }
                if values.iter().any(|d| d.name.same_text(n)) {
                    bail!("两个值字段都叫「{n}」：换个名字");
                }
                n.to_string()
            }
            _ => {
                let base = format!("{label}:{}", src.fields[k]);
                let free = |n: &str| {
                    !values.iter().any(|d| d.name.same_text(n))
                        && !fields.iter().any(|f| f.name.same_text(n))
                };
                if free(&base) {
                    base
                } else {
                    (2..)
                        .map(|i| format!("{base}{i}"))
                        .find(|n| free(n))
                        .unwrap_or_default()
                }
            }
        };
        let code = v
            .number_format
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map(str::to_string);
        let percent = match percent(v.percent_of.as_deref()) {
            Ok(p) => p.flatten(),
            Err(why) => return Ok(Err(why)),
        };
        values.push(DataField {
            field: k,
            name,
            subtotal: sub,
            percent,
            // 占比照 Excel 写成 0.00%（内置 10 号）
            fmt: (percent.is_some() && code.is_none()).then_some(10),
            code,
        });
    }
    let totals = match grand_totals(a.grand_totals.as_deref()) {
        Ok(t) => t.unwrap_or((true, true)),
        Err(why) => return Ok(Err(why)),
    };
    // 名字
    let alive = |st: &State<'_>, k: usize| !gone.contains(&k) && k < st.pivots.len();
    let taken_anywhere = |n: &str| {
        (0..st.pivots.len()).any(|k| st.pivots[k].name.same_text(n))
            || batch.iter().any(|p| p.name.same_text(n))
    };
    let name = match a.name.as_deref().map(str::trim) {
        Some(n) if !n.is_empty() => {
            if n.chars().count() > 255 {
                bail!("透视表名「{n}」太长：最多 255 个字");
            }
            n.to_string()
        }
        _ => (1..)
            .map(|i| format!("数据透视表{i}"))
            .find(|n| !taken_anywhere(n))
            .unwrap_or_default(),
    };
    // 放哪
    let n_pages = pages.len() as u32;
    let sheet = a.sheet.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let cell = a.cell.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let (target, body, where_text) = match (sheet, cell) {
        (None, None) => {
            let base = a
                .new_sheet
                .as_deref()
                .map(clean_sheet_name)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| clean_sheet_name(&name));
            let base = if base.is_empty() {
                "数据透视表".to_string()
            } else {
                base
            };
            let taken = |n: &str| {
                st.sheets.iter().any(|s| s.name.same_text(n))
                    || new_sheets.iter().any(|s| s.same_text(n))
            };
            let sheet_name = if taken(&base) {
                (2..)
                    .map(|i| {
                        let tail = i.to_string();
                        let keep = 31 - tail.chars().count();
                        format!("{}{tail}", base.chars().take(keep).collect::<String>())
                    })
                    .find(|n| !taken(n))
                    .unwrap_or_default()
            } else {
                base
            };
            let row = 3.max(n_pages + 2);
            let after = st.sheets[src.sheet].name.clone();
            let text = format!("放在新表「{sheet_name}」A{row}");
            (
                Target::New {
                    name: sheet_name,
                    after,
                },
                (1, row),
                text,
            )
        }
        (Some(s), Some(c)) => {
            if a.new_sheet.as_deref().is_some_and(|x| !x.trim().is_empty()) {
                bail!("写了 sheet、cell 就是放在已有的表上，不用写 new_sheet");
            }
            let Some(si) = sheet_of(st, s) else {
                bail!(
                    "没有叫「{s}」的表：有「{}」",
                    st.sheets
                        .iter()
                        .map(|x| x.name.as_str())
                        .collect::<Vec<_>>()
                        .join("」「")
                );
            };
            let sname = st.sheets[si].name.clone();
            if st.sheets[si].kind != SheetKind::Work {
                bail!("「{sname}」是图表页，放不了透视表");
            }
            let Some((c0, r0)) = parse_cell(&c.replace('$', "").to_ascii_uppercase()) else {
                bail!("cell「{c}」看不懂：写成 H3 这样的一格");
            };
            let row = if n_pages > 0 { r0 + n_pages + 1 } else { r0 };
            if row > MAX_ROW {
                bail!("从 {} 往下放不下透视表", cell_name(c0, r0));
            }
            if st.sheet(si)?.protected {
                bail!("表「{sname}」设了保护，放不了透视表");
            }
            if let Some(p) = (0..st.pivots.len())
                .filter(|&k| alive(st, k) && st.pivots[k].sheet == si)
                .find(|&k| st.pivots[k].name.same_text(&name))
            {
                bail!("「{sname}」上已经有叫「{}」的透视表", st.pivots[p].name);
            }
            // 一张表上只放一张等刷新的透视表：刷新出来多大事先不知道，两张会互相压到
            let waiting = (0..st.pivots.len())
                .filter(|&k| alive(st, k) && st.pivots[k].sheet == si && st.pivots[k].refresh)
                .map(|k| st.pivots[k].name.clone())
                .chain(
                    batch
                        .iter()
                        .filter(|p| matches!(p.target, Target::Old(i) if i == si))
                        .map(|p| p.name.clone()),
                )
                .next();
            if let Some(w) = waiting {
                bail!(
                    "「{sname}」上已经有等 Excel 打开时刷新的透视表「{w}」：刷新出来多大事先不知道，两张会互相压到；放新表上"
                );
            }
            // 从 cell 往右、往下要空着
            let hits = in_the_way(
                st,
                si,
                tables,
                gone,
                None,
                &|c, r| c >= c0 && r >= r0,
                &|a| meets_quad(a, c0, r0),
            )?;
            if !hits.is_empty() {
                bail!(
                    "从 {} 往右、往下有内容（{}）：透视表刷新出来多大事先不知道，换个空地方或放新表",
                    cell_name(c0, r0),
                    hits.join("、")
                );
            }
            let text = if n_pages > 0 {
                format!(
                    "放在「{sname}」{}（筛选在上面，主体从 {} 起）",
                    cell_name(c0, r0),
                    cell_name(c0, row)
                )
            } else {
                format!("放在「{sname}」{}", cell_name(c0, r0))
            };
            (Target::Old(si), (c0, row), text)
        }
        _ => bail!("sheet 和 cell 要一起写（都不写就放新表）"),
    };
    // 行、列：分组加出来的排在原字段前面（从粗到细）
    let expand = |list: &[usize]| -> Vec<usize> {
        list.iter()
            .flat_map(|k| {
                let mut v: Vec<usize> = grouped.get(k).map(|g| g.0.clone()).unwrap_or_default();
                v.push(*k);
                v
            })
            .collect()
    };
    let (rows, cols) = (expand(&rows), expand(&cols));
    let names: Vec<String> = fields.iter().map(|f| f.name.clone()).collect();
    let axis: Vec<usize> = rows.iter().chain(&cols).copied().collect();
    let shown_values: Vec<(String, String)> = values
        .iter()
        .map(|v| (v.name.clone(), names[v.field].clone()))
        .collect();
    let sorts = match plan_sorts(&a.sort, &names, &axis, &shown_values) {
        Ok(s) => s,
        Err(why) => return Ok(Err(why)),
    };
    let shown = |k: &usize| match grouped.get(k) {
        Some((_, how)) => format!("{}（{how}）", fields[*k].name),
        None => fields[*k].name.clone(),
    };
    let mut parts: Vec<String> = vec![format!("数据源 {}", src.text)];
    if !rows.is_empty() {
        parts.push(format!(
            "行 {}",
            rows.iter().map(shown).collect::<Vec<_>>().join(" › ")
        ));
    }
    if !cols.is_empty() {
        parts.push(format!(
            "列 {}",
            cols.iter().map(shown).collect::<Vec<_>>().join(" › ")
        ));
    }
    if !values.is_empty() {
        parts.push(format!(
            "值 {}",
            values
                .iter()
                .map(|v| {
                    let how: Vec<&str> = [percent_text(v.percent), v.code.as_deref().unwrap_or("")]
                        .into_iter()
                        .filter(|t| !t.is_empty())
                        .collect();
                    if how.is_empty() {
                        v.name.clone()
                    } else {
                        format!("{}（{}）", v.name, how.join("，"))
                    }
                })
                .collect::<Vec<_>>()
                .join("、")
        ));
    }
    if !pages.is_empty() {
        let f: Vec<String> = filters
            .iter()
            .map(
                |(k, v)| match v.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
                    Some(v) => format!("{} = {v}", fields[*k].name),
                    None => fields[*k].name.clone(),
                },
            )
            .collect();
        parts.push(format!("筛选 {}", f.join("、")));
    }
    if totals != (true, true) {
        parts.push(format!("总计{}", totals_text(totals)));
    }
    if !sorts.is_empty() {
        let list: Vec<String> = sorts
            .iter()
            .map(|(k, d, by)| sort_text(&names[*k], *d, by.map(|i| values[i].name.as_str())))
            .collect();
        parts.push(format!("排序 {}", list.join("、")));
    }
    let text = format!("新建透视表「{name}」：{where_text}（{}）", parts.join("；"));
    Ok(Ok((
        NewPivot {
            name,
            target,
            body,
            source: src.xml,
            fields,
            rows,
            cols,
            pages,
            values,
            totals,
            sorts,
        },
        text,
    )))
}

/// 一块和从 (c, r) 往右、往下的地方有没有重叠。
fn meets_quad(a: Area, c: u32, r: u32) -> bool {
    a.last_col >= c && a.last_row >= r
}

// ---------- 写 ----------

fn cache_xml(p: &NewPivot) -> String {
    let fields: String = p
        .fields
        .iter()
        .map(|f| {
            format!(
                "<cacheField name=\"{}\" numFmtId=\"{}\"{}>{}{}</cacheField>",
                esc_attr(&f.name),
                f.num_fmt,
                if f.extra { " databaseField=\"0\"" } else { "" },
                f.shared,
                f.group
            )
        })
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<pivotCacheDefinition xmlns=\"{MAIN}\" xmlns:r=\"{REL_NS}\" r:id=\"rId1\" refreshOnLoad=\"1\" createdVersion=\"6\" refreshedVersion=\"6\" minRefreshableVersion=\"3\" recordCount=\"0\"><cacheSource type=\"worksheet\">{}</cacheSource><cacheFields count=\"{}\">{fields}</cacheFields></pivotCacheDefinition>",
        p.source,
        p.fields.len()
    )
}

pub(super) fn records_xml() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<pivotCacheRecords xmlns=\"{MAIN}\" xmlns:r=\"{REL_NS}\" count=\"0\"/>"
    )
}

fn table_xml(p: &NewPivot, cache_id: u32) -> String {
    let n_values = p.values.len();
    let mut col_fields: Vec<i64> = p.cols.iter().map(|&k| k as i64).collect();
    if n_values >= 2 {
        col_fields.push(-2);
    }
    // Excel 存回的：列字段（连「值」）几个，数据就从第几加一行起
    let first_data_row = col_fields.len() + 1;
    let first_data_col = if p.rows.is_empty() { 0 } else { 1 };
    let pages = if p.pages.is_empty() {
        String::new()
    } else {
        format!(" rowPageCount=\"{}\" colPageCount=\"1\"", p.pages.len())
    };
    let mut fields = String::new();
    for (k, f) in p.fields.iter().enumerate() {
        let axis = if p.rows.contains(&k) {
            Some("axisRow")
        } else if p.cols.contains(&k) {
            Some("axisCol")
        } else if p.pages.iter().any(|(x, _)| *x == k) {
            Some("axisPage")
        } else {
            None
        };
        let data = p.values.iter().any(|v| v.field == k);
        let mut tag = String::from("<pivotField");
        if let Some(a) = axis {
            tag.push_str(&format!(" axis=\"{a}\""));
        }
        if data {
            tag.push_str(" dataField=\"1\"");
        }
        tag.push_str(" showAll=\"0\"");
        let sort = p.sorts.iter().find(|s| s.0 == k);
        if let Some((_, desc, _)) = sort {
            tag.push_str(if *desc {
                " sortType=\"descending\""
            } else {
                " sortType=\"ascending\""
            });
        }
        let scope = sort.and_then(|s| s.2).map(sort_scope).unwrap_or_default();
        match axis {
            None => fields.push_str(&format!("{tag}/>")),
            Some(_) => {
                let listed = f.items;
                let items: String = (0..listed)
                    .map(|i| format!("<item x=\"{i}\"/>"))
                    .collect::<String>()
                    + "<item t=\"default\"/>";
                fields.push_str(&format!(
                    "{tag}><items count=\"{}\">{items}</items>{scope}</pivotField>",
                    listed + 1
                ));
            }
        }
    }
    let list = |name: &str, v: &[i64]| {
        if v.is_empty() {
            String::new()
        } else {
            let body: String = v.iter().map(|x| format!("<field x=\"{x}\"/>")).collect();
            format!("<{name} count=\"{}\">{body}</{name}>", v.len())
        }
    };
    let rows: Vec<i64> = p.rows.iter().map(|&k| k as i64).collect();
    let page_fields = if p.pages.is_empty() {
        String::new()
    } else {
        let body: String = p
            .pages
            .iter()
            .map(|(k, item)| match item {
                Some(i) => format!("<pageField fld=\"{k}\" item=\"{i}\" hier=\"-1\"/>"),
                None => format!("<pageField fld=\"{k}\" hier=\"-1\"/>"),
            })
            .collect();
        format!(
            "<pageFields count=\"{}\">{body}</pageFields>",
            p.pages.len()
        )
    };
    let data_fields = if p.values.is_empty() {
        String::new()
    } else {
        let body: String = p
            .values
            .iter()
            .map(|v| {
                format!(
                    "<dataField name=\"{}\" fld=\"{}\"{}{} baseField=\"0\" baseItem=\"0\"{}/>",
                    esc_attr(&v.name),
                    v.field,
                    v.subtotal
                        .map(|s| format!(" subtotal=\"{s}\""))
                        .unwrap_or_default(),
                    v.percent
                        .map(|s| format!(" showDataAs=\"{s}\""))
                        .unwrap_or_default(),
                    v.fmt
                        .map(|f| format!(" numFmtId=\"{f}\""))
                        .unwrap_or_default()
                )
            })
            .collect();
        format!(
            "<dataFields count=\"{}\">{body}</dataFields>",
            p.values.len()
        )
    };
    let totals = [
        ("colGrandTotals", p.totals.0),
        ("rowGrandTotals", p.totals.1),
    ]
    .iter()
    .filter(|(_, on)| !on)
    .map(|(k, _)| format!(" {k}=\"0\""))
    .collect::<String>();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<pivotTableDefinition xmlns=\"{MAIN}\" name=\"{}\" cacheId=\"{cache_id}\" applyNumberFormats=\"0\" applyBorderFormats=\"0\" applyFontFormats=\"0\" applyPatternFormats=\"0\" applyAlignmentFormats=\"0\" applyWidthHeightFormats=\"1\" dataCaption=\"值\" updatedVersion=\"6\" minRefreshableVersion=\"3\" useAutoFormatting=\"1\"{totals} itemPrintTitles=\"1\" createdVersion=\"6\" indent=\"0\" outline=\"1\" outlineData=\"1\" multipleFieldFilters=\"0\" rowHeaderCaption=\"行标签\" colHeaderCaption=\"列标签\" grandTotalCaption=\"总计\"><location ref=\"{}\" firstHeaderRow=\"1\" firstDataRow=\"{first_data_row}\" firstDataCol=\"{first_data_col}\"{pages}/><pivotFields count=\"{}\">{fields}</pivotFields>{}{}{page_fields}{data_fields}<pivotTableStyleInfo name=\"PivotStyleLight16\" showRowHeaders=\"1\" showColHeaders=\"1\" showRowStripes=\"0\" showColStripes=\"0\" showLastColumn=\"1\"/></pivotTableDefinition>",
        esc_attr(&p.name),
        cell_name(p.body.0, p.body.1),
        p.fields.len(),
        list("rowFields", &rows),
        list("colFields", &col_fields),
    )
}

/// 关系上的 `r:id`（前缀不定）。
pub(super) fn rel_id(e: &crate::xml::patch::El) -> Option<&str> {
    e.attrs
        .iter()
        .find(|(k, _)| k.ends_with(":id"))
        .map(|(_, v)| v.as_str())
}

/// 扩展里跟着透视表的条件格式（`<x14:conditionalFormatting pivot="1">`，范围写在 `xm:sqref`）一并去掉；
/// 一组去空了连它的 `ext` 去掉，`extLst` 去空了也去掉。
fn drop_pivot_rules(xml: &str, root: &crate::xml::patch::El, areas: &[Area], patch: &mut Patches) {
    let Some(list) = root.child("extLst") else {
        return;
    };
    // `shallow` 不看子元素里面：这一段另解析（前缀的声明在根上，这里只按本地名认）
    let Some(tree) = parse(&xml[list.start..list.end]) else {
        return;
    };
    let hit = |cf: &crate::xml::patch::El| {
        matches!(cf.attr("pivot"), Some("1" | "true"))
            && cf.child("sqref").is_some_and(|s| {
                s.text(&xml[list.start..list.end])
                    .split_whitespace()
                    .filter_map(|r| Area::parse(&r.replace('$', "")))
                    .any(|a| areas.iter().any(|p| a.intersects(p)))
            })
    };
    let mut cut: Vec<(usize, usize)> = vec![];
    let mut whole = 0;
    for ext in &tree.children {
        let groups: Vec<_> = ext.kids("conditionalFormattings").collect();
        let rules: Vec<_> = groups
            .iter()
            .flat_map(|g| g.kids("conditionalFormatting"))
            .collect();
        let gone: Vec<_> = rules.iter().filter(|cf| hit(cf)).collect();
        if !gone.is_empty() && gone.len() == rules.len() && groups.len() == ext.children.len() {
            cut.push((ext.start, ext.end));
            whole += 1;
        } else {
            cut.extend(gone.iter().map(|cf| (cf.start, cf.end)));
        }
    }
    if whole > 0 && whole == tree.children.len() {
        cut = vec![(0, list.end - list.start)];
    }
    for (a, b) in cut {
        patch.put(list.start + a, list.start + b, "");
    }
}

/// 写出：在表格对象写好的 `bytes` 上，先建新表，再去掉删的透视表（部件、关系、没人用的缓存），换掉改的，加新的
/// （缓存定义、空的记录、透视表、关系、内容类型、工作簿的 `pivotCaches`），自定义数字格式进样式表。
/// 有拒绝（如工作簿结构保护，建不了新表）时交 `None`。
pub(super) fn write(
    bytes: &[u8],
    open: &Open<'_>,
    st: &State<'_>,
    gone: &[usize],
    (adds, edits): (Adds, Vec<Edited>),
    report: &mut Report,
) -> Result<Option<Vec<u8>>> {
    let cancel = open.cancel;
    let new_sheets: Vec<crate::sheets::AddSheet> = adds
        .list
        .iter()
        .filter_map(|p| match &p.target {
            Target::New { name, after } => Some(crate::sheets::AddSheet {
                name: name.clone(),
                after: Some(after.clone()),
                rows: vec![],
            }),
            Target::Old(_) => None,
        })
        .collect();
    let base: Vec<u8>;
    let data: &[u8] = if new_sheets.is_empty() {
        bytes
    } else {
        let done = crate::sheets::add_blank(bytes, open, new_sheets)?;
        if !done.rejected.is_empty() {
            for why in done.rejected {
                report.reject_all(why);
            }
            return Ok(None);
        }
        base = done.bytes.ok_or_else(damaged)?;
        &base
    };
    let pkg = Package::open(data, open.limits.max_part)?;
    let sheets = pkg.sheets(cancel)?;
    let wb_path = pkg.workbook_path()?;
    let mut replaced: HashMap<String, String> = HashMap::new();
    let mut removed: HashSet<String> = HashSet::new();
    let mut created: Vec<(String, NewPart)> = vec![];
    let mut types_added: Vec<(String, String)> = vec![];
    // 部件 → (去掉的关系号, 加的关系)
    let mut rels: HashMap<String, super::apply::RelChanges> = HashMap::new();
    let wb_rels = pkg.rels(&wb_path)?;

    // 删
    let kept_caches: HashSet<String> = (0..st.pivots.len())
        .filter(|k| !gone.contains(k))
        .filter_map(|k| st.pivots[k].cache.clone())
        .map(|c| c.to_lowercase())
        .collect();
    let mut dropped_caches: Vec<String> = vec![];
    for &k in gone {
        check(cancel)?;
        let p = &st.pivots[k];
        let sheet_part = st.sheets[p.sheet].part.clone().ok_or_else(damaged)?;
        rels.entry(sheet_part).or_default().0.push(p.rid.clone());
        removed.insert(p.part.clone());
        let own = rels_of(&p.part);
        if pkg.has(&own) {
            removed.insert(own);
        }
        if let Some(c) = &p.cache
            && !kept_caches.contains(&c.to_lowercase())
            && !dropped_caches.iter().any(|d| d.same_text(c))
        {
            dropped_caches.push(c.clone());
            for r in pkg.rels(c)? {
                if !r.external && r.kind == "pivotCacheRecords" {
                    removed.insert(r.target);
                }
            }
            removed.insert(c.clone());
            let own = rels_of(c);
            if pkg.has(&own) {
                removed.insert(own);
            }
            for r in wb_rels
                .iter()
                .filter(|r| !r.external && r.target.same_text(c))
            {
                rels.entry(wb_path.clone())
                    .or_default()
                    .0
                    .push(r.id.clone());
            }
        }
    }
    let dropped_ids: Vec<String> = rels.get(&wb_path).map(|r| r.0.clone()).unwrap_or_default();
    // 删掉的透视表留在表上的条件格式（`pivot="1"`，跟着透视表的）一并去掉
    let mut cleared: HashMap<usize, Vec<Area>> = HashMap::new();
    for &k in gone {
        cleared
            .entry(st.pivots[k].sheet)
            .or_default()
            .extend(st.pivots[k].occupied());
    }
    for (si, areas) in &cleared {
        let part = st.sheets[*si].part.clone().ok_or_else(damaged)?;
        let Some(actual) = pkg.actual(&part) else {
            continue;
        };
        let xml = pkg.read(&actual)?.ok_or_else(damaged)?;
        let root = crate::xml::patch::shallow(&xml).ok_or_else(damaged)?;
        let mut patch = Patches::default();
        drop_pivot_rules(&xml, &root, areas, &mut patch);
        for cf in root.kids("conditionalFormatting") {
            let hit = matches!(cf.attr("pivot"), Some("1" | "true"))
                && cf
                    .attr("sqref")
                    .unwrap_or_default()
                    .split_whitespace()
                    .filter_map(|r| Area::parse(&r.replace('$', "")))
                    .any(|a| areas.iter().any(|p| a.intersects(p)));
            if hit {
                patch.put(cf.start, cf.end, "");
            }
        }
        if !patch.is_empty() {
            replaced.insert(actual, patch.apply(&xml).ok_or_else(damaged)?);
        }
    }

    // 建
    let wb_xml = pkg.read(&wb_path)?.ok_or_else(damaged)?;
    let wb_root = parse(&wb_xml).ok_or_else(damaged)?;
    let caches_el = wb_root.child("pivotCaches");
    let mut next_cache = caches_el
        .map(|c| {
            c.kids("pivotCache")
                .filter_map(|x| x.attr("cacheId").and_then(|v| v.parse::<u32>().ok()))
                .max()
                .unwrap_or(0)
        })
        .unwrap_or(0);
    let mut used_names: Vec<String> = pkg.names.iter().map(|n| n.to_lowercase()).collect();
    let mut free = |dir: &str, stem: &str| -> String {
        let name = (1..)
            .map(|n| format!("{dir}{stem}{n}.xml"))
            .find(|n| !used_names.contains(&n.to_lowercase()))
            .unwrap_or_default();
        used_names.push(name.to_lowercase());
        name
    };
    let mut used_wb_ids: Vec<String> = wb_rels.iter().map(|r| r.id.clone()).collect();
    let mut new_caches: Vec<(u32, String)> = vec![];
    for p in &adds.list {
        check(cancel)?;
        let sheet_name = match &p.target {
            Target::Old(i) => st.sheets[*i].name.clone(),
            Target::New { name, .. } => name.clone(),
        };
        let sheet_part = sheets
            .iter()
            .find(|s| s.name == sheet_name)
            .and_then(|s| s.part.clone())
            .ok_or_else(damaged)?;
        next_cache += 1;
        let cache = free("xl/pivotCache/", "pivotCacheDefinition");
        let records = free("xl/pivotCache/", "pivotCacheRecords");
        let table = free("xl/pivotTables/", "pivotTable");
        created.push((cache.clone(), NewPart::Text(cache_xml(p))));
        created.push((
            rels_of(&cache),
            NewPart::Text(rels_doc(&[(
                "rId1",
                "pivotCacheRecords",
                relative(&cache, &records),
            )])),
        ));
        created.push((records.clone(), NewPart::Text(records_xml())));
        created.push((table.clone(), NewPart::Text(table_xml(p, next_cache))));
        created.push((
            rels_of(&table),
            NewPart::Text(rels_doc(&[(
                "rId1",
                "pivotCacheDefinition",
                relative(&table, &cache),
            )])),
        ));
        types_added.push((cache.clone(), CACHE_CT.into()));
        types_added.push((records, RECORDS_CT.into()));
        types_added.push((table.clone(), PIVOT_CT.into()));
        // 工作簿关系
        let wid = (1..)
            .map(|n| format!("rId{n}"))
            .find(|id| !used_wb_ids.contains(id))
            .unwrap_or_default();
        used_wb_ids.push(wid.clone());
        rels.entry(wb_path.clone()).or_default().1.push((
            wid.clone(),
            format!("{REL_NS}/pivotCacheDefinition"),
            relative(&wb_path, &cache),
            false,
        ));
        new_caches.push((next_cache, wid));
        // 表的关系
        let have: Vec<String> = pkg.rels(&sheet_part)?.into_iter().map(|r| r.id).collect();
        let entry = rels.entry(sheet_part.clone()).or_default();
        let sid = (1..)
            .map(|n| format!("rId{n}"))
            .find(|id| !have.contains(id) && !entry.1.iter().any(|a| &a.0 == id))
            .unwrap_or_default();
        entry.1.push((
            sid,
            format!("{REL_NS}/pivotTable"),
            relative(&sheet_part, &table),
            false,
        ));
    }

    // 改
    for e in edits {
        check(cancel)?;
        let actual = |p: &str| pkg.actual(p).ok_or_else(damaged);
        let (part, cache) = (actual(&e.part)?, actual(&e.cache)?);
        if !e.refresh {
            replaced.insert(part, e.xml(None));
            continue;
        }
        let xml = pkg.read(&cache)?.ok_or_else(damaged)?;
        let own = pkg
            .rels(&cache)?
            .into_iter()
            .find(|r| !r.external && r.kind == "pivotCacheRecords");
        if !e.split {
            let new = e
                .cache_xml(&xml, own.is_some(), false)
                .ok_or_else(damaged)?;
            replaced.insert(cache, new);
            if let Some(r) = own {
                replaced.insert(actual(&r.target)?, records_xml());
            }
            replaced.insert(part, e.xml(None));
            continue;
        }
        // 自己的一份缓存：定义抄原来的，记录是空的
        next_cache += 1;
        let copy = free("xl/pivotCache/", "pivotCacheDefinition");
        let new = e.cache_xml(&xml, own.is_some(), true).ok_or_else(damaged)?;
        created.push((copy.clone(), NewPart::Text(new)));
        types_added.push((copy.clone(), CACHE_CT.into()));
        if own.is_some() {
            let records = free("xl/pivotCache/", "pivotCacheRecords");
            created.push((
                rels_of(&copy),
                NewPart::Text(rels_doc(&[(
                    "rId1",
                    "pivotCacheRecords",
                    relative(&copy, &records),
                )])),
            ));
            created.push((records.clone(), NewPart::Text(records_xml())));
            types_added.push((records, RECORDS_CT.into()));
        }
        let wid = (1..)
            .map(|n| format!("rId{n}"))
            .find(|id| !used_wb_ids.contains(id))
            .unwrap_or_default();
        used_wb_ids.push(wid.clone());
        rels.entry(wb_path.clone()).or_default().1.push((
            wid.clone(),
            format!("{REL_NS}/pivotCacheDefinition"),
            relative(&wb_path, &copy),
            false,
        ));
        new_caches.push((next_cache, wid));
        // 透视表改指这一份
        let have = pkg.rels(&part)?;
        let entry = rels.entry(part.clone()).or_default();
        for r in have.iter().filter(|r| r.kind == "pivotCacheDefinition") {
            entry.0.push(r.id.clone());
        }
        let pid = (1..)
            .map(|n| format!("rId{n}"))
            .find(|id| !have.iter().any(|r| &r.id == id))
            .unwrap_or_default();
        entry.1.push((
            pid,
            format!("{REL_NS}/pivotCacheDefinition"),
            relative(&part, &copy),
            false,
        ));
        replaced.insert(part, e.xml(Some(next_cache)));
    }

    // 工作簿的 pivotCaches
    if !dropped_ids.is_empty() || !new_caches.is_empty() {
        let pfx = wb_root.prefix().to_string();
        let r_pfx = wb_root.prefix_for(REL_NS);
        let new: String = new_caches
            .iter()
            .map(|(id, rid)| match &r_pfx {
                Some(r) => format!("<{pfx}pivotCache cacheId=\"{id}\" {r}id=\"{rid}\"/>"),
                None => format!(
                    "<{pfx}pivotCache cacheId=\"{id}\" xmlns:r=\"{REL_NS}\" r:id=\"{rid}\"/>"
                ),
            })
            .collect();
        let mut patch = Patches::default();
        match caches_el {
            Some(el) => {
                let kids: Vec<_> = el.kids("pivotCache").collect();
                let left = kids
                    .iter()
                    .filter(|x| !rel_id(x).is_some_and(|id| dropped_ids.iter().any(|d| d == id)))
                    .count();
                if left + new_caches.len() == 0 {
                    patch.put(el.start, el.end, "");
                } else if el.empty {
                    patch.put(
                        el.start,
                        el.end,
                        format!("<{pfx}pivotCaches>{new}</{pfx}pivotCaches>"),
                    );
                } else {
                    for x in &kids {
                        if rel_id(x).is_some_and(|id| dropped_ids.iter().any(|d| d == id)) {
                            patch.put(x.start, x.end, "");
                        }
                    }
                    if !new.is_empty() {
                        patch.put(el.inner_end, el.inner_end, new);
                    }
                }
            }
            None => {
                if !new.is_empty() {
                    let at = wb_root.place("pivotCaches", WORKBOOK_ORDER);
                    patch.put(
                        at,
                        at,
                        format!("<{pfx}pivotCaches>{new}</{pfx}pivotCaches>"),
                    );
                }
            }
        }
        if !patch.is_empty() {
            replaced.insert(wb_path.clone(), patch.apply(&wb_xml).ok_or_else(damaged)?);
        }
    }

    // 关系
    for (part, (gone_ids, add)) in &rels {
        let path = rels_of(part);
        match pkg.actual(&path) {
            Some(actual) => {
                let xml = pkg.read(&actual)?.ok_or_else(damaged)?;
                replaced.insert(
                    actual,
                    rels_edited(&xml, gone_ids, add).ok_or_else(damaged)?,
                );
            }
            None => {
                let body: String = add
                    .iter()
                    .map(|(id, ty, target, _)| {
                        format!(
                            "<Relationship Id=\"{id}\" Type=\"{ty}\" Target=\"{}\"/>",
                            esc_attr(target)
                        )
                    })
                    .collect();
                created.push((
                    path,
                    NewPart::Text(format!(
                        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"{PKG_REL_NS}\">{body}</Relationships>"
                    )),
                ));
            }
        }
    }

    // 样式表、内容类型
    if let Some((part, xml)) = adds.styles {
        let actual = pkg.actual(&part).unwrap_or(part);
        replaced.insert(actual, xml);
    }
    let types = pkg.read(CONTENT_TYPES)?.ok_or_else(damaged)?;
    let gone_parts: Vec<String> = removed.iter().cloned().collect();
    let types = types_edited(&types, &gone_parts, &types_added).ok_or_else(damaged)?;
    replaced.insert(
        pkg.actual(CONTENT_TYPES)
            .unwrap_or_else(|| CONTENT_TYPES.into()),
        types,
    );
    let removed: HashSet<String> = removed
        .into_iter()
        .map(|r| pkg.actual(&r).unwrap_or(r))
        .collect();
    for r in &removed {
        replaced.remove(r);
    }
    check(cancel)?;
    let out = repack(
        data,
        Repack {
            replaced,
            removed,
            created,
        },
        cancel,
    )?;
    Ok(Some(out))
}

/// 新的关系部件：(编号, 类型的最后一段, 目标)。
fn rels_doc(list: &[(&str, &str, String)]) -> String {
    let body: String = list
        .iter()
        .map(|(id, ty, target)| {
            format!(
                "<Relationship Id=\"{id}\" Type=\"{REL_NS}/{ty}\" Target=\"{}\"/>",
                esc_attr(target)
            )
        })
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"{PKG_REL_NS}\">{body}</Relationships>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_items_follow_excel() {
        // 2025-11-03 是 45964
        let lo = 45964.0;
        let end = lo + 178.0;
        let months = group_items(2, lo, end);
        assert_eq!(months.len(), 14);
        assert_eq!(months[0], "<2025/11/3");
        assert_eq!(months[1], "1月");
        let years = group_items(0, lo, end);
        assert_eq!(years[1..years.len() - 1], ["2025年", "2026年"]);
        assert_eq!(group_items(1, lo, end).len(), 6);
        assert_eq!(iso(lo), "2025-11-03T00:00:00");
    }

    #[test]
    fn sheet_names_are_cleaned() {
        assert_eq!(clean_sheet_name("a/b:c"), "abc");
        assert_eq!(clean_sheet_name(&"长".repeat(40)).chars().count(), 31);
        assert!(whole_lines("A:E"));
        assert!(whole_lines("$1:$20"));
        assert!(!whole_lines("A1:E2"));
        assert_eq!(
            split_ref("'预算 表'!A2:C5"),
            Some(("预算 表".into(), "A2:C5".into()))
        );
    }
}
