//! 透视表的独立核对：`excel_table` 的新建、删透视表（`check_table`），`excel_edit` 增删行列后透视表跟着挪
//! （`follow`）。自己解析工作簿的缓存清单、缓存定义、透视表定义、关系和内容类型，预期从请求和数据源
//! （calamine 读）自己算；不调用写入器（`crate::table::pivot`、`crate::edit::ooxml` 都不用）。

use super::charts::{N, dom};
use super::pkg::{Rel, Zip};
use super::{Contents, Workbook, pivot_edit, req, worksheet};
use super::{fail, same};
use crate::addr::{Area, parse_cell};
use crate::error::{Error, Result};
use crate::table::TableRequest;
use calamine::{Data, ExcelDateTime, ExcelDateTimeType, Reader as _};
use std::collections::HashMap;
use std::io::Cursor;

const PIVOT_CT: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.pivotTable+xml";
const CACHE_CT: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.pivotCacheDefinition+xml";
const RECORDS_CT: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.pivotCacheRecords+xml";

/// 包里的一张透视表。
#[derive(Clone)]
pub(super) struct Found {
    pub part: String,
    /// 表名（照工作簿里写的）。
    pub sheet: String,
    pub name: String,
    pub location: Area,
    pub pages: u32,
    pub page_cols: u32,
    filters: usize,
    across: bool,
    pub cache: Option<String>,
}

impl Found {
    fn occupied(&self) -> Result<Vec<Area>> {
        let mut areas = vec![self.location];
        let mut left = self.filters;
        let cols = self.page_cols.max(1);
        if left > 16384
            || self.pages > self.location.first_row.saturating_sub(2)
            || cols > 5461
            || self.pages.max(cols) > left as u32 && (self.pages != 0 || self.page_cols != 0)
        {
            return fail();
        }
        for i in 0..if self.across { self.pages } else { cols } {
            for j in 0..if self.across { cols } else { self.pages } {
                if left == 0 {
                    break;
                }
                let (r, c) = if self.across { (i, j) } else { (j, i) };
                let row = self.location.first_row - 1 - self.pages + r;
                let col = self.location.first_col + 3 * c;
                if col >= 16384 {
                    return fail();
                }
                areas.push(Area {
                    first_row: row,
                    last_row: row,
                    first_col: col,
                    last_col: col + 1,
                });
                left -= 1;
            }
        }
        if left != 0 {
            return fail();
        }
        Ok(areas)
    }

    /// 占的地方：`location` 加上面的筛选那几行（中间空一行），几列筛选时往右到最后一个值。
    pub(super) fn area(&self) -> Area {
        let mut a = self.location;
        if self.pages > 0 {
            a.first_row = a
                .first_row
                .saturating_sub(self.pages.saturating_add(1))
                .max(1);
            a.last_col = a
                .last_col
                .max(a.first_col + 3 * self.page_cols.clamp(1, 5462) - 2);
        }
        a
    }
}

fn range(text: &str) -> Option<Area> {
    let t = text.replace('$', "");
    let (a, b) = t.split_once(':').unwrap_or((&t, &t));
    let ((c1, r1), (c2, r2)) = (parse_cell(a.trim())?, parse_cell(b.trim())?);
    Some(Area {
        first_col: c1.min(c2),
        first_row: r1.min(r2),
        last_col: c1.max(c2),
        last_row: r1.max(r2),
    })
}

/// 整份的透视表（照表的先后、关系的先后）。
pub(super) fn found(zip: &Zip<'_>) -> Result<Vec<Found>> {
    let mut out = vec![];
    for (sheet, rel) in zip.sheets()? {
        let Some(rel) = rel else { continue };
        if rel.kind != "worksheet" {
            continue;
        }
        for r in zip.rels(&rel.target)? {
            if r.kind != "pivotTable" {
                continue;
            }
            let xml = zip.text(&r.target)?.ok_or(Error::VerifyFailed)?;
            let root = dom(&xml).ok_or(Error::VerifyFailed)?;
            let loc = root.get("location").ok_or(Error::VerifyFailed)?;
            let location = loc.attr("ref").and_then(range).ok_or(Error::VerifyFailed)?;
            let num = |k: &str| {
                loc.attr(k)
                    .map_or(0, |v| v.trim().parse().unwrap_or(u32::MAX))
            };
            let cache = zip
                .rels(&r.target)?
                .into_iter()
                .find(|x| x.kind == "pivotCacheDefinition")
                .map(|x| x.target);
            out.push(Found {
                part: r.target.clone(),
                sheet: sheet.clone(),
                name: root.attr("name").unwrap_or_default().to_string(),
                location,
                pages: num("rowPageCount"),
                page_cols: num("colPageCount"),
                filters: root.get("pageFields").map_or(0, |list| {
                    list.kids.iter().filter(|k| k.tag == "pageField").count()
                }),
                across: matches!(root.attr("pageOverThenDown"), Some("1" | "true")),
                cache,
            });
        }
    }
    Ok(out)
}

/// 照请求算出的一张新透视表：名字、放在哪张表、主体左上角、从哪一格起要空着。
struct AddWant {
    name: String,
    sheet: String,
    new: bool,
    body: (u32, u32),
    top: (u32, u32),
}

/// `excel_table` 一批透视表的预期：删掉的、新建的、新表。
pub(super) struct Expect {
    pub new_sheets: Vec<String>,
    /// (表名小写, 清掉的一块)。
    pub cleared: Vec<(String, Area)>,
    olds: Vec<Found>,
    gone: Vec<usize>,
    edits: Vec<EditWant>,
    adds: Vec<AddWant>,
}

/// 照请求算出的一处改动：第几张、另写不另写一份缓存、给没给数据源。
struct EditWant {
    at: usize,
    reshaped: bool,
    split: bool,
    source: bool,
}

impl Expect {
    /// 拆出但没换源的缓存（原件、副本）。
    pub(super) fn copies(&self, after: &[Found]) -> Result<Vec<(String, String)>> {
        self.edits
            .iter()
            .filter(|e| e.split && !e.source)
            .map(|e| {
                let old = &self.olds[e.at];
                let new = after
                    .iter()
                    .find(|n| same(&n.part, &old.part))
                    .ok_or(Error::VerifyFailed)?;
                Ok((
                    old.cache.clone().ok_or(Error::VerifyFailed)?,
                    new.cache.clone().ok_or(Error::VerifyFailed)?,
                ))
            })
            .collect()
    }

    /// 原地换源的缓存部件。
    pub(super) fn resourced(&self) -> Vec<String> {
        self.edits
            .iter()
            .filter(|e| e.source && !e.split)
            .filter_map(|e| self.olds[e.at].cache.clone())
            .collect()
    }
}

fn clean_sheet_name(name: &str) -> String {
    let t: String = name.chars().filter(|c| !"[]:*?/\\".contains(*c)).collect();
    let t = t.trim().trim_matches('\'').trim();
    t.chars().take(31).collect()
}

impl Expect {
    pub(super) fn of(before: &[u8], req: &TableRequest, max: u64) -> Result<Expect> {
        let zip = Zip::open(before, max)?;
        let sheets: Vec<String> = zip.sheets()?.into_iter().map(|(n, _)| n).collect();
        let olds = found(&zip)?;
        let mut gone = vec![];
        let mut cleared = vec![];
        let locate = |pivot: &str, sheet: &str| -> Result<usize> {
            let hits: Vec<usize> = (0..olds.len())
                .filter(|&k| same(&olds[k].name, pivot.trim()))
                .filter(|&k| sheet.trim().is_empty() || same(&olds[k].sheet, sheet.trim()))
                .collect();
            match hits.as_slice() {
                [k] => Ok(*k),
                _ => fail(),
            }
        };
        for d in &req.delete_pivots {
            let k = locate(&d.pivot, &d.sheet)?;
            gone.push(k);
            cleared.extend(
                olds[k]
                    .occupied()?
                    .into_iter()
                    .map(|area| (olds[k].sheet.to_lowercase(), area)),
            );
        }
        // 改的：还有别的透视表用着同一份缓存的，另写一份
        let mut edits: Vec<EditWant> = vec![];
        let mut names: Vec<String> = olds.iter().map(|o| o.name.clone()).collect();
        for e in &req.edit_pivots {
            // 前面几处改过的名字不算：请求一律照改之前的写
            let k = locate(&e.pivot, &e.sheet)?;
            if gone.contains(&k) || edits.iter().any(|x| x.at == k) {
                return fail();
            }
            let reshaped = pivot_edit::reshaped(e);
            let split = reshaped
                && (0..olds.len()).any(|j| {
                    j != k
                        && !gone.contains(&j)
                        && !edits.iter().any(|x| x.at == j && x.split)
                        && match (&olds[j].cache, &olds[k].cache) {
                            (Some(p), Some(q)) => same(p, q),
                            _ => false,
                        }
                });
            if reshaped {
                cleared.extend(
                    olds[k]
                        .occupied()?
                        .into_iter()
                        .map(|area| (olds[k].sheet.to_lowercase(), area)),
                );
            }
            if let Some(to) = e.to.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
                names[k] = to.to_string();
            }
            edits.push(EditWant {
                at: k,
                reshaped,
                split,
                source: e.source.as_deref().is_some_and(|s| !s.trim().is_empty()),
            });
        }
        let mut adds: Vec<AddWant> = vec![];
        let mut new_sheets: Vec<String> = vec![];
        for a in &req.add_pivots {
            let name = match a.name.as_deref().map(str::trim) {
                Some(n) if !n.is_empty() => n.to_string(),
                _ => (1..)
                    .map(|i| format!("数据透视表{i}"))
                    .find(|n| {
                        !names.iter().any(|o| same(o, n)) && !adds.iter().any(|w| same(&w.name, n))
                    })
                    .unwrap_or_default(),
            };
            let n = a.filters.len() as u32;
            let sheet = a.sheet.as_deref().map(str::trim).filter(|s| !s.is_empty());
            let cell = a.cell.as_deref().map(str::trim).filter(|s| !s.is_empty());
            match (sheet, cell) {
                (Some(s), Some(c)) => {
                    let actual = sheets
                        .iter()
                        .find(|x| *x == s)
                        .or_else(|| sheets.iter().find(|x| same(x, s)))
                        .ok_or(Error::VerifyFailed)?;
                    let (c0, r0) = parse_cell(&c.replace('$', "").to_ascii_uppercase())
                        .ok_or(Error::VerifyFailed)?;
                    let row = if n > 0 { r0 + n + 1 } else { r0 };
                    adds.push(AddWant {
                        name,
                        sheet: actual.clone(),
                        new: false,
                        body: (c0, row),
                        top: (c0, r0),
                    });
                }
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
                    let taken = |x: &str| {
                        sheets.iter().any(|s| same(s, x)) || new_sheets.iter().any(|s| same(s, x))
                    };
                    let sheet = if taken(&base) {
                        (2..)
                            .map(|i| {
                                let tail = i.to_string();
                                let keep = 31 - tail.chars().count();
                                format!("{}{tail}", base.chars().take(keep).collect::<String>())
                            })
                            .find(|x| !taken(x))
                            .unwrap_or_default()
                    } else {
                        base
                    };
                    new_sheets.push(sheet.clone());
                    let row = 3.max(n + 2);
                    adds.push(AddWant {
                        name,
                        sheet,
                        new: true,
                        body: (1, row),
                        top: (1, 1),
                    });
                }
                _ => return fail(),
            }
        }
        Ok(Expect {
            new_sheets,
            cleared,
            olds,
            gone,
            edits,
            adds,
        })
    }
}

/// 这一批做完以后的一个表格对象（`verify/table.rs` 算好交过来）。
pub(super) struct Tab {
    pub sheet: String,
    pub name: String,
    pub area: Area,
    pub header: bool,
    pub totals: bool,
    pub columns: Vec<String>,
}

/// 格子的字，照 `excel_read` 的写法（数收掉 `.0`，日期 `2026-10-01`）。
pub(super) fn text_of(d: &Data) -> String {
    match d {
        Data::String(s) => s.clone(),
        Data::Float(x) => number(*x),
        Data::Int(i) => i.to_string(),
        Data::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
        Data::DateTime(dt) => req::date_text(dt.as_f64()).unwrap_or_default(),
        Data::DateTimeIso(s) | Data::DurationIso(s) => s.clone(),
        Data::Error(e) => e.to_string(),
        Data::Empty => String::new(),
    }
}

fn number(x: f64) -> String {
    if x.fract() == 0.0 && x.abs() < 1e15 {
        format!("{}", x as i64)
    } else {
        let r = (x * 1e10).round() / 1e10;
        format!("{r}")
    }
}

/// 日期序号（取整天）→ `2026-01-05T00:00:00`。
/// 写得进缓存的日期（序号 0、60 没有对应的日子）。
pub(super) fn real_day(serial: f64) -> bool {
    serial >= 1.0 && serial.floor() != 60.0
}

fn iso_day(serial: f64) -> String {
    format!(
        "{}T00:00:00",
        req::date_text(serial.floor()).unwrap_or_default()
    )
}

fn year_of(serial: f64) -> i64 {
    req::date_text(serial.floor())
        .and_then(|t| t.split('-').next().and_then(|y| y.parse().ok()))
        .unwrap_or(1900)
}

/// 数据源：缓存里该写的 `worksheetSource`（ref, sheet, name），字段名，数据在哪。
pub(super) struct Src {
    pub ws: (Option<String>, Option<String>, Option<String>),
    pub sheet: String,
    pub first_col: u32,
    pub rows: (u32, u32),
    pub fields: Vec<String>,
}

pub(super) fn split_ref(text: &str) -> Option<(String, String)> {
    let t = text.trim().trim_start_matches('=');
    let at = t.rfind('!')?;
    let (s, r) = (&t[..at], &t[at + 1..]);
    let s = if s.len() >= 2 && s.starts_with('\'') && s.ends_with('\'') {
        s[1..s.len() - 1].replace("''", "'")
    } else {
        s.to_string()
    };
    Some((s, r.trim().to_string()))
}

/// 定义的名称：(名字, 只在哪张表里有效, 公式)，照工作簿里写的先后。
pub(super) type Scoped = Vec<(String, Option<String>, String)>;

/// 工作簿部件里的定义的名称（`localSheetId` 换成表名）。
fn scoped_names(zip: &Zip<'_>) -> Result<Scoped> {
    let sheets: Vec<String> = zip.sheets()?.into_iter().map(|(n, _)| n).collect();
    let xml = zip.text(&zip.workbook()?)?.ok_or(Error::VerifyFailed)?;
    let root = dom(&xml).ok_or(Error::VerifyFailed)?;
    Ok(root
        .get("definedNames")
        .map(|d| {
            d.kids
                .iter()
                .filter(|k| k.tag == "definedName")
                .map(|k| {
                    let local = k
                        .attr("localSheetId")
                        .and_then(|v| v.parse::<usize>().ok())
                        .and_then(|i| sheets.get(i).cloned());
                    (
                        k.attr("name").unwrap_or_default().to_string(),
                        local,
                        k.all_text().trim().to_string(),
                    )
                })
                .collect()
        })
        .unwrap_or_default())
}

fn source(
    text: &str,
    tabs: &[Tab],
    sheets: &[String],
    names: &[(String, Option<String>, String)],
    cells: &mut dyn FnMut(&str) -> Result<Contents>,
) -> Result<Src> {
    let t = text.trim();
    let actual = |s: &str| {
        sheets
            .iter()
            .find(|x| *x == s)
            .or_else(|| sheets.iter().find(|x| same(x, s)))
            .cloned()
    };
    let header = |sheet: &str,
                  area: Area,
                  cells: &mut dyn FnMut(&str) -> Result<Contents>|
     -> Result<Vec<String>> {
        let c = cells(sheet)?;
        Ok((area.first_col..=area.last_col)
            .map(|col| {
                c.get(&(area.first_row, col))
                    .map(|x| text_of(&x.0))
                    .unwrap_or_default()
            })
            .collect())
    };
    if let Some((s, r)) = split_ref(t) {
        let sheet = actual(&s).ok_or(Error::VerifyFailed)?;
        let area = req::bounded(&r).ok_or(Error::VerifyFailed)?;
        let fields = header(&sheet, area, cells)?;
        return Ok(Src {
            ws: (Some(area.to_string()), Some(sheet.clone()), None),
            sheet,
            first_col: area.first_col,
            rows: (area.first_row + 1, area.last_row),
            fields,
        });
    }
    if let Some(tab) = tabs.iter().find(|x| same(&x.name, t)) {
        let sheet = sheets
            .iter()
            .find(|x| x.to_lowercase() == tab.sheet)
            .cloned()
            .ok_or(Error::VerifyFailed)?;
        return Ok(Src {
            ws: (None, None, Some(tab.name.clone())),
            sheet,
            first_col: tab.area.first_col,
            rows: (
                tab.area.first_row + tab.header as u32,
                tab.area.last_row - tab.totals as u32,
            ),
            fields: tab.columns.clone(),
        });
    }
    // 整份的优先；只有局部的取第一个，缓存要写上它所在的表
    let (name, scope, formula) = names
        .iter()
        .filter(|(n, _, _)| same(n, t))
        .min_by_key(|(_, s, _)| s.is_some())
        .cloned()
        .ok_or(Error::VerifyFailed)?;
    let (s, r) = split_ref(&formula).ok_or(Error::VerifyFailed)?;
    let sheet = actual(&s).ok_or(Error::VerifyFailed)?;
    let area = req::bounded(&r).ok_or(Error::VerifyFailed)?;
    let fields = header(&sheet, area, cells)?;
    Ok(Src {
        ws: (None, scope, Some(name)),
        sheet,
        first_col: area.first_col,
        rows: (area.first_row + 1, area.last_row),
        fields,
    })
}

/// 透视表定义里一串 `field x`。
pub(super) fn xs(root: &N, list: &str) -> Vec<i64> {
    root.get(list)
        .map(|l| {
            l.kids
                .iter()
                .filter_map(|f| f.attr("x").and_then(|v| v.parse().ok()))
                .collect()
        })
        .unwrap_or_default()
}

/// 一个元素的 `count` 和它的子元素个数对得上（没写 `count` 也行）。
pub(super) fn counted(n: &N) -> bool {
    n.attr("count")
        .is_none_or(|c| c.parse::<usize>().ok() == Some(n.kids.len()))
}

/// 工作簿缓存清单、关系、内容类型、透视表和缓存部件一一对上；交回 缓存部件 → cacheId。
fn wiring(zip: &Zip<'_>) -> Result<HashMap<String, u32>> {
    let wb = zip.workbook()?;
    let wb_rels = zip.rels(&wb)?;
    let types = zip
        .text("[Content_Types].xml")?
        .ok_or(Error::VerifyFailed)?;
    // 部件名不分大小写：每条 Override 的 (部件, 类型)
    let overrides: Vec<(String, String)> = dom(&types)
        .map(|t| {
            t.kids
                .iter()
                .filter(|k| k.tag == "Override")
                .map(|k| {
                    (
                        k.attr("PartName").unwrap_or_default().to_lowercase(),
                        k.attr("ContentType").unwrap_or_default().to_string(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let typed = |part: &str, ct: &str| {
        let want = format!("/{}", part.to_lowercase());
        overrides.iter().any(|(p, c)| *p == want && c == ct)
    };
    let root = dom(&zip.text(&wb)?.ok_or(Error::VerifyFailed)?).ok_or(Error::VerifyFailed)?;
    let mut caches: HashMap<String, u32> = HashMap::new();
    if let Some(list) = root.get("pivotCaches") {
        if list.kids.is_empty() {
            return fail();
        }
        for c in &list.kids {
            let id: u32 = c
                .attr("cacheId")
                .and_then(|v| v.parse().ok())
                .ok_or(Error::VerifyFailed)?;
            let rel = c.attr("id").ok_or(Error::VerifyFailed)?;
            let target = wb_rels
                .iter()
                .find(|r| r.id == rel && r.kind == "pivotCacheDefinition")
                .map(|r| r.target.to_lowercase())
                .ok_or(Error::VerifyFailed)?;
            if caches.values().any(|v| *v == id) || caches.contains_key(&target) {
                return fail();
            }
            if zip.name(&target).is_none() || !typed(&target, CACHE_CT) {
                return fail();
            }
            for r in zip.rels(&target)? {
                if r.kind == "pivotCacheRecords"
                    && (zip.name(&r.target).is_none() || !typed(&r.target, RECORDS_CT))
                {
                    return fail();
                }
            }
            caches.insert(target, id);
        }
    }
    let mut pointed: Vec<String> = vec![];
    for (_, rel) in zip.sheets()? {
        let Some(rel) = rel else { continue };
        for r in zip
            .rels(&rel.target)?
            .iter()
            .filter(|r| r.kind == "pivotTable")
        {
            let low = r.target.to_lowercase();
            if zip.name(&low).is_none() || !typed(&r.target, PIVOT_CT) || pointed.contains(&low) {
                return fail();
            }
            pointed.push(low);
            let caches_of: Vec<Rel> = zip
                .rels(&r.target)?
                .into_iter()
                .filter(|x| x.kind == "pivotCacheDefinition")
                .collect();
            let [c] = caches_of.as_slice() else {
                return fail();
            };
            let Some(id) = caches.get(&c.target.to_lowercase()) else {
                return fail();
            };
            let xml = zip.text(&r.target)?.ok_or(Error::VerifyFailed)?;
            let p = dom(&xml).ok_or(Error::VerifyFailed)?;
            if p.attr("cacheId").and_then(|v| v.parse::<u32>().ok()) != Some(*id) {
                return fail();
            }
        }
    }
    for n in &zip.names {
        let low = n.to_lowercase();
        if low.contains("_rels") || !low.ends_with(".xml") {
            continue;
        }
        if low.starts_with("xl/pivottables/") && !pointed.contains(&low) {
            return fail();
        }
        if low.starts_with("xl/pivotcache/pivotcachedefinition") && !caches.contains_key(&low) {
            return fail();
        }
    }
    Ok(caches)
}

/// `excel_table` 写出的透视表和请求对得上吗。`tabs` 是这一批做完以后的表格对象。
pub(super) fn check_table(
    before: &[u8],
    after: &[u8],
    req: &TableRequest,
    open: &crate::Open<'_>,
    tabs: &[Tab],
    exp: &Expect,
) -> Result<()> {
    let max = open.limits.max_part;
    let (a, b) = (Zip::open(before, max)?, Zip::open(after, max)?);
    let caches = wiring(&b)?;
    let now = found(&b)?;
    // 没删的透视表部件逐字节不变，删掉的不在了；没人用的缓存去掉了
    let kept: Vec<&Found> = (0..exp.olds.len())
        .filter(|k| !exp.gone.contains(k))
        .map(|k| &exp.olds[k])
        .collect();
    let edited = |part: &str| exp.edits.iter().any(|e| same(&exp.olds[e.at].part, part));
    for o in &kept {
        if (!edited(&o.part) && a.bytes(&o.part)? != b.bytes(&o.part)?)
            || !now.iter().any(|n| same(&n.part, &o.part))
        {
            return fail();
        }
    }
    let sheet_parts = b.sheets()?;
    for &k in &exp.gone {
        let o = &exp.olds[k];
        if now
            .iter()
            .any(|n| same(&n.part, &o.part) && same(&n.sheet, &o.sheet))
        {
            return fail();
        }
        // 跟着透视表的条件格式（`pivot="1"`）一并去掉了
        let part = sheet_parts
            .iter()
            .find(|(n, _)| same(n, &o.sheet))
            .and_then(|(_, r)| r.as_ref().map(|r| r.target.clone()));
        let areas = o.occupied()?;
        if let Some(xml) = match part {
            Some(p) => b.text(&p)?,
            None => None,
        } && pivot_formats(&xml)
            .iter()
            .any(|a| areas.iter().any(|b| meets(*a, *b)))
        {
            return fail();
        }
        if let Some(c) = &o.cache {
            let moved = |p: &str| {
                exp.edits
                    .iter()
                    .any(|e| e.split && same(&exp.olds[e.at].part, p))
            };
            let used = kept
                .iter()
                .any(|x| !moved(&x.part) && x.cache.as_deref().is_some_and(|y| same(y, c)));
            if used != b.name(c).is_some() {
                return fail();
            }
        }
    }
    let fresh: Vec<&Found> = now
        .iter()
        .filter(|n| !kept.iter().any(|o| same(&o.part, &n.part)))
        .collect();
    if fresh.len() != exp.adds.len() {
        return fail();
    }
    // 同一张表上不重名
    for n in &now {
        if now
            .iter()
            .filter(|m| same(&m.sheet, &n.sheet) && same(&m.name, &n.name))
            .count()
            != 1
        {
            return fail();
        }
    }
    // 没改的透视表用着的缓存和记录，除了数据源（`verify/table.rs` 查）和打开时刷新，一字不差
    let mut ours: Vec<String> = vec![];
    for e in exp.edits.iter().filter(|e| e.reshaped && !e.split) {
        if let Some(c) = &exp.olds[e.at].cache {
            ours.push(c.clone());
            ours.extend(a.rels(c)?.into_iter().map(|r| r.target));
        }
    }
    for n in &a.names {
        let low = n.to_lowercase();
        let ours = ours.iter().any(|c| same(c, n));
        if ours || !low.contains("pivotcache/") || low.contains("_rels") {
            continue;
        }
        let (Some(x), Some(y)) = (a.text(n)?, b.text(n)?) else {
            continue;
        };
        let loose = [
            ("worksheetSource", "name"),
            ("worksheetSource", "ref"),
            ("worksheetSource", "sheet"),
            ("pivotCacheDefinition", "refreshOnLoad"),
        ];
        if x != y && !same_but(&x, &y, &loose) {
            return fail();
        }
    }
    if req.add_pivots.is_empty() && req.edit_pivots.is_empty() {
        return Ok(());
    }
    let mut before_book = Workbook::new(Cursor::new(before)).map_err(|_| Error::VerifyFailed)?;
    let mut after_book = Workbook::new(Cursor::new(after)).map_err(|_| Error::VerifyFailed)?;
    let sheets: Vec<String> = after_book.sheet_names().to_vec();
    let names = scoped_names(&b)?;
    let mut memo: HashMap<String, Contents> = HashMap::new();
    let date1904 = after_book.has_1904_epoch();
    let cancel = open.cancel;
    let styles = custom_formats(&b)?;
    let mut cells = |s: &str| -> Result<Contents> {
        if let Some(c) = memo.get(s) {
            return Ok(c.clone());
        }
        let actual = sheets
            .iter()
            .find(|x| *x == s)
            .or_else(|| sheets.iter().find(|x| same(x, s)))
            .ok_or(Error::VerifyFailed)?;
        let mut c = worksheet(&mut after_book, actual, cancel)?;
        if date1904 {
            to_1900(&mut c);
        }
        memo.insert(s.to_string(), c.clone());
        Ok(c)
    };
    let def = |zip: &Zip<'_>, part: &str| -> Result<N> {
        let xml = zip.text(part)?.ok_or(Error::VerifyFailed)?;
        dom(&xml).ok_or(Error::VerifyFailed)
    };
    for (ask, want) in req.edit_pivots.iter().zip(&exp.edits) {
        let o = &exp.olds[want.at];
        let got = now
            .iter()
            .find(|n| same(&n.part, &o.part) && same(&n.sheet, &o.sheet))
            .ok_or(Error::VerifyFailed)?;
        let (Some(c0), Some(c1)) = (&o.cache, &got.cache) else {
            return fail();
        };
        // 自己的一份缓存是新部件，别的就地改；只改名字的缓存在上面比过
        if want.split != a.name(c1).is_none() || (!want.split && !same(c0, c1)) {
            return fail();
        }
        let src = match ask.source.as_deref().filter(|_| want.source) {
            Some(t) => Some(source(t, tabs, &sheets, &names, &mut cells)?),
            None => None,
        };
        let shape = pivot_edit::check(
            &pivot_edit::Ask {
                ask,
                was: (&def(&a, &o.part)?, &def(&a, c0)?),
                now: (&def(&b, &got.part)?, &def(&b, c1)?),
                src: src.as_ref(),
                tabs,
                names: &names,
                styles: &styles,
                split: want.split,
            },
            &mut cells,
        )?;
        if !want.reshaped {
            continue;
        }
        // 记录清空了；另写的一份，数据源和原来那份现在写的一样
        for r in b.rels(c1)?.iter().filter(|r| r.kind == "pivotCacheRecords") {
            let n = def(&b, &r.target)?;
            if !n.kids.is_empty() || n.attr("count") != Some("0") {
                return fail();
            }
        }
        // 形状会变的：从左上往右、往下除了它自己原来那块，原来都空着
        if shape {
            let (body, top) = (got.location, got.area());
            let hit = |c: u32, r: u32| {
                (c >= body.first_col && r >= body.first_row)
                    || (r < body.first_row
                        && r >= top.first_row
                        && (c == top.first_col || c == top.first_col + 1))
            };
            let low = o.sheet.to_lowercase();
            let old = worksheet(&mut before_book, &o.sheet, cancel)?;
            let blocked = old.keys().any(|(r, c)| {
                hit(*c, *r)
                    && !exp
                        .cleared
                        .iter()
                        .any(|(s, a)| *s == low && a.contains(*c, *r))
            });
            let beside = now.iter().any(|n| {
                !same(&n.part, &got.part)
                    && same(&n.sheet, &got.sheet)
                    && n.area().last_col >= body.first_col
                    && n.area().last_row >= body.first_row
            });
            if blocked || beside {
                return fail();
            }
        }
    }
    for (ask, want) in req.add_pivots.iter().zip(&exp.adds) {
        let Some(got) = fresh
            .iter()
            .find(|n| same(&n.sheet, &want.sheet) && same(&n.name, &want.name))
        else {
            return fail();
        };
        let src = source(&ask.source, tabs, &sheets, &names, &mut cells)?;
        // 放的地方：主体左上角；那一块原来空着（新表整张空着）
        if (got.location.first_col, got.location.first_row) != want.body
            || got.location.first_col != got.location.last_col
            || got.location.first_row != got.location.last_row
            || got.pages != ask.filters.len() as u32
        {
            return fail();
        }
        if want.new {
            if !cells(&want.sheet)?.is_empty() {
                return fail();
            }
        } else {
            let old = worksheet(&mut before_book, &want.sheet, cancel)?;
            let low = want.sheet.to_lowercase();
            if old.keys().any(|(r, c)| {
                *r >= want.top.1
                    && *c >= want.top.0
                    && !exp
                        .cleared
                        .iter()
                        .any(|(s, a)| *s == low && a.contains(*c, *r))
            }) {
                return fail();
            }
        }
        let xml = b.text(&got.part)?.ok_or(Error::VerifyFailed)?;
        let pt = dom(&xml).ok_or(Error::VerifyFailed)?;
        let cache_part = got.cache.clone().ok_or(Error::VerifyFailed)?;
        if !caches.contains_key(&cache_part.to_lowercase()) {
            return fail();
        }
        let cxml = b.text(&cache_part)?.ok_or(Error::VerifyFailed)?;
        let cache = dom(&cxml).ok_or(Error::VerifyFailed)?;
        let data = cells(&src.sheet)?;
        one(ask, &src, &pt, &cache, &data, &styles)?;
    }
    Ok(())
}

/// 表上跟着透视表的条件格式的范围：`worksheet` 直属的 `<conditionalFormatting pivot="1" sqref="…">`，和扩展里
/// `pivot="1"` 的（范围写在里面的 `xm:sqref`）。
fn pivot_formats(xml: &str) -> Vec<Area> {
    use quick_xml::events::Event;
    let mut out = vec![];
    let mut r = quick_xml::Reader::from_str(xml);
    // 正在读的条件格式跟着透视表；正在读它的 `sqref`
    let (mut ours, mut inside) = (false, false);
    loop {
        match r.read_event() {
            Ok(Event::Start(e) | Event::Empty(e))
                if e.local_name().as_ref() == "conditionalFormatting" =>
            {
                ours = matches!(crate::xml::attr(&e, "pivot").as_deref(), Some("1" | "true"));
                let sq = crate::xml::attr(&e, "sqref").unwrap_or_default();
                if ours {
                    out.extend(sq.split_whitespace().filter_map(range));
                }
            }
            Ok(Event::Start(e)) => inside = ours && e.local_name().as_ref() == "sqref",
            Ok(Event::Text(t)) if inside => {
                out.extend(t.split_whitespace().filter_map(range));
            }
            Ok(Event::End(e)) => {
                inside = false;
                ours &= e.local_name().as_ref() != "conditionalFormatting";
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

fn meets(a: Area, b: Area) -> bool {
    a.first_col <= b.last_col
        && b.first_col <= a.last_col
        && a.first_row <= b.last_row
        && b.first_row <= a.last_row
}

/// 样式表里自定义的数字格式：编号 → 格式码。
fn custom_formats(zip: &Zip<'_>) -> Result<HashMap<u32, String>> {
    let wb = zip.workbook()?;
    let Some(rel) = zip.rels(&wb)?.into_iter().find(|r| r.kind == "styles") else {
        return Ok(HashMap::new());
    };
    let Some(xml) = zip.text(&rel.target)? else {
        return Ok(HashMap::new());
    };
    let root = dom(&xml).ok_or(Error::VerifyFailed)?;
    Ok(root
        .get("numFmts")
        .map(|l| {
            l.kids
                .iter()
                .filter_map(|f| {
                    Some((
                        f.attr("numFmtId")?.parse().ok()?,
                        f.attr("formatCode")?.to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default())
}

/// 1904 年起算的格子换成 1900 年起算的序号（缓存里的日期写成年月日，按 1900 年起算算）。
fn to_1900(cells: &mut Contents) {
    for (d, _) in cells.values_mut() {
        if let Data::DateTime(dt) = d {
            let kind = if dt.is_duration() {
                ExcelDateTimeType::TimeDelta
            } else {
                ExcelDateTimeType::DateTime
            };
            *d = Data::DateTime(ExcelDateTime::new(
                dt.as_f64() + crate::value::OFFSET_1904,
                kind,
                false,
            ));
        }
    }
}

/// 一列的数据行：(行, 值)。
pub(super) fn column(src: &Src, k: usize, data: &Contents) -> Vec<(u32, Data)> {
    let col = src.first_col + k as u32;
    (src.rows.0..=src.rows.1)
        .map(|r| {
            (
                r,
                data.get(&(r, col))
                    .map(|x| x.0.clone())
                    .unwrap_or(Data::Empty),
            )
        })
        .collect()
}

/// 一张新透视表的缓存和定义照请求对一遍。
fn one(
    ask: &crate::table::AddPivot,
    src: &Src,
    pt: &N,
    cache: &N,
    data: &Contents,
    styles: &HashMap<u32, String>,
) -> Result<()> {
    // 缓存：打开时刷新、数据源
    if cache.attr("refreshOnLoad") != Some("1") {
        return fail();
    }
    let ws = cache
        .at(&["cacheSource", "worksheetSource"])
        .ok_or(Error::VerifyFailed)?;
    if cache.at(&["cacheSource"]).and_then(|s| s.attr("type")) != Some("worksheet") {
        return fail();
    }
    let got_ws = (
        ws.attr("ref").map(str::to_string),
        ws.attr("sheet").map(str::to_string),
        ws.attr("name").map(str::to_string),
    );
    let ws_ok = match (&src.ws, &got_ws) {
        ((Some(r1), Some(s1), None), (Some(r2), Some(s2), None)) => r1 == r2 && s1 == s2,
        ((None, s1, Some(n1)), (None, s2, Some(n2))) => same(n1, n2) && s1 == s2,
        _ => false,
    };
    if !ws_ok {
        return fail();
    }
    let cf = cache.get("cacheFields").ok_or(Error::VerifyFailed)?;
    if !counted(cf) {
        return fail();
    }
    let fields: Vec<&N> = cf.kids.iter().collect();
    let names: Vec<String> = fields
        .iter()
        .map(|f| f.attr("name").unwrap_or_default().to_string())
        .collect();
    let n_src = src.fields.len();
    if names.len() < n_src || names[..n_src] != src.fields[..] {
        return fail();
    }
    for (k, f) in fields.iter().enumerate() {
        let extra = f.attr("databaseField") == Some("0");
        if extra != (k >= n_src) {
            return fail();
        }
    }
    let find = |n: &str| src.fields.iter().position(|f| same(f, n.trim()));
    // 分组：最细一级在原字段上，粗的是后面的字段，从细到粗排，par 串起来
    let mut extras_of: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut next = n_src;
    for g in &ask.group {
        let k = find(&g.field).ok_or(Error::VerifyFailed)?;
        let mut levels: Vec<u8> =
            g.by.iter()
                .filter_map(|b| match b.trim().to_lowercase().as_str() {
                    "years" => Some(0),
                    "quarters" => Some(1),
                    "months" => Some(2),
                    _ => None,
                })
                .collect();
        levels.sort_unstable();
        levels.dedup();
        let dates: Vec<f64> = column(src, k, data)
            .iter()
            .filter_map(|(_, d)| match d {
                Data::DateTime(dt) => Some(dt.as_f64()),
                _ => None,
            })
            .collect();
        if dates.iter().any(|x| !real_day(*x)) {
            return fail();
        }
        let dates: Vec<f64> = dates.iter().map(|x| x.floor()).collect();
        let lo = dates.iter().copied().fold(f64::MAX, f64::min);
        let hi = dates.iter().copied().fold(f64::MIN, f64::max);
        if dates.is_empty() {
            return fail();
        }
        // 分组的底：共享项只有日期，有空格子才写 containsBlank，最早最晚的那天
        let blank = column(src, k, data)
            .iter()
            .any(|(_, d)| matches!(d, Data::Empty));
        let si = fields
            .get(k)
            .and_then(|f| f.get("sharedItems"))
            .ok_or(Error::VerifyFailed)?;
        let flag = |key: &str| matches!(si.attr(key), Some("1" | "true"));
        let off = |key: &str| matches!(si.attr(key), Some("0" | "false"));
        let day = |v: Option<&str>| v.and_then(|t| t.split('T').next()).map(str::to_string);
        if !flag("containsDate")
            || !off("containsNonDate")
            || !off("containsString")
            || off("containsSemiMixedTypes") == blank
            || flag("containsBlank") != blank
            || day(si.attr("minDate")) != day(Some(&iso_day(lo)))
            || day(si.attr("maxDate")) != day(Some(&iso_day(hi)))
        {
            return fail();
        }
        let coarse: Vec<u8> = levels[..levels.len() - 1].iter().rev().copied().collect();
        let mut chain = vec![k];
        let mut lv = vec![*levels.last().ok_or(Error::VerifyFailed)?];
        for l in &coarse {
            let base = if *l == 0 { "年" } else { "季度" };
            let name = names.get(next).ok_or(Error::VerifyFailed)?;
            let numbered = name
                .strip_prefix(base)
                .is_some_and(|t| t.is_empty() || t.parse::<u32>().is_ok());
            if !numbered {
                return fail();
            }
            chain.push(next);
            lv.push(*l);
            next += 1;
        }
        for (pos, &fi) in chain.iter().enumerate() {
            let fg = fields[fi].get("fieldGroup").ok_or(Error::VerifyFailed)?;
            let par = fg.attr("par").and_then(|v| v.parse::<usize>().ok());
            if fg.attr("base").and_then(|v| v.parse::<usize>().ok()) != Some(k)
                || par != chain.get(pos + 1).copied()
            {
                return fail();
            }
            let rp = fg.get("rangePr").ok_or(Error::VerifyFailed)?;
            let by = ["years", "quarters", "months"][lv[pos] as usize];
            if rp.attr("groupBy") != Some(by)
                || rp.attr("startDate") != Some(iso_day(lo).as_str())
                || rp.attr("endDate") != Some(iso_day(hi + 1.0).as_str())
            {
                return fail();
            }
            let gi = fg.get("groupItems").ok_or(Error::VerifyFailed)?;
            let want = match lv[pos] {
                0 => (year_of(hi) - year_of(lo) + 1) as usize + 2,
                1 => 6,
                _ => 14,
            };
            if !counted(gi) || gi.kids.len() != want {
                return fail();
            }
        }
        extras_of.insert(k, chain[1..].iter().rev().copied().collect());
    }
    if next != names.len() {
        return fail();
    }
    // 轴
    let expand = |list: &[String]| -> Result<Vec<i64>> {
        let mut out = vec![];
        for n in list {
            let k = find(n).ok_or(Error::VerifyFailed)?;
            out.extend(extras_of.get(&k).into_iter().flatten().map(|x| *x as i64));
            out.push(k as i64);
        }
        Ok(out)
    };
    let rows = expand(&ask.rows)?;
    let mut cols = expand(&ask.columns)?;
    if ask.values.len() >= 2 {
        cols.push(-2);
    }
    if xs(pt, "rowFields") != rows || xs(pt, "colFields") != cols {
        return fail();
    }
    // 主体里数据从第几行、第几列起；筛选几列并排
    let loc = pt.get("location").ok_or(Error::VerifyFailed)?;
    let num = |k: &str| loc.attr(k).and_then(|v| v.parse::<u32>().ok());
    if num("firstDataRow") != Some(cols.len() as u32 + 1)
        || num("firstDataCol") != Some(if rows.is_empty() { 0 } else { 1 })
        || (!ask.filters.is_empty() && num("colPageCount") != Some(1))
    {
        return fail();
    }
    let pf = pt.get("pivotFields").ok_or(Error::VerifyFailed)?;
    if !counted(pf) || pf.kids.len() != fields.len() {
        return fail();
    }
    for (k, f) in pf.kids.iter().enumerate() {
        if let Some(items) = f.get("items") {
            if !counted(items) {
                return fail();
            }
            // 每一项指着缓存里有的共享项（分组的指分组项）
            let limit = match fields[k].at(&["fieldGroup", "groupItems"]) {
                Some(g) => g.kids.len(),
                None => fields[k].get("sharedItems").map_or(0, |x| x.kids.len()),
            };
            let bad = items.kids.iter().any(|i| {
                i.attr("x")
                    .is_some_and(|x| x.parse::<usize>().map_or(true, |x| x >= limit))
            });
            if bad {
                return fail();
            }
        }
        let axis = f.attr("axis");
        let want_axis = if rows.contains(&(k as i64)) {
            Some("axisRow")
        } else if cols.contains(&(k as i64)) {
            Some("axisCol")
        } else if ask.filters.iter().any(|x| find(&x.field) == Some(k)) {
            Some("axisPage")
        } else {
            None
        };
        if axis != want_axis {
            return fail();
        }
        let data_field = ask.values.iter().any(|v| find(&v.field) == Some(k));
        if matches!(f.attr("dataField"), Some("1" | "true")) != data_field {
            return fail();
        }
        // 分组字段的项数等于分组项数
        if axis.is_some()
            && let Some(gi) = fields[k].at(&["fieldGroup", "groupItems"])
        {
            let n = f.get("items").map_or(0, |i| i.kids.len());
            if n != gi.kids.len() + 1 {
                return fail();
            }
        }
    }
    // 筛选
    let pages = pt.get("pageFields");
    let page_list: Vec<&N> = pages.map(|p| p.kids.iter().collect()).unwrap_or_default();
    if page_list.len() != ask.filters.len() || pages.is_some_and(|p| !counted(p)) {
        return fail();
    }
    for (f, pg) in ask.filters.iter().zip(&page_list) {
        let k = find(&f.field).ok_or(Error::VerifyFailed)?;
        if pg.attr("fld").and_then(|v| v.parse::<usize>().ok()) != Some(k) {
            return fail();
        }
        match f.value.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            None => {
                if pg.attr("item").is_some() {
                    return fail();
                }
            }
            Some(v) => {
                let shared = fields[k].get("sharedItems").ok_or(Error::VerifyFailed)?;
                let at: usize = pg
                    .attr("item")
                    .and_then(|x| x.parse().ok())
                    .ok_or(Error::VerifyFailed)?;
                let item = shared.kids.get(at).ok_or(Error::VerifyFailed)?;
                if !counted(shared) || !item_is(item, v) {
                    return fail();
                }
                // 项数：这一列不重的值（文字不分大小写），有空的加一项
                let col = column(src, k, data);
                let mut seen: Vec<String> = vec![];
                let mut blank = false;
                for (_, d) in &col {
                    let key = match d {
                        Data::Empty => {
                            blank = true;
                            continue;
                        }
                        Data::String(s) => s.to_lowercase(),
                        Data::DateTime(dt) if real_day(dt.as_f64()) => {
                            format!("d{}", dt.as_f64())
                        }
                        Data::Float(x) => format!("n{x}"),
                        Data::Int(i) => format!("n{}", *i as f64),
                        _ => return fail(),
                    };
                    if !seen.contains(&key) {
                        seen.push(key);
                    }
                }
                if shared.kids.len() != seen.len() + blank as usize {
                    return fail();
                }
                let pfield = &pf.kids[k];
                let n = pfield.get("items").map_or(0, |i| i.kids.len());
                if n != shared.kids.len() + 1 {
                    return fail();
                }
            }
        }
    }
    // 值字段：字段、算法、显示名（不重、不和字段同名）、数字格式
    let df = pt.get("dataFields");
    let dfs: Vec<&N> = df.map(|d| d.kids.iter().collect()).unwrap_or_default();
    if dfs.len() != ask.values.len() || df.is_some_and(|d| !counted(d)) {
        return fail();
    }
    let mut shown: Vec<String> = vec![];
    for (v, d) in ask.values.iter().zip(&dfs) {
        let k = find(&v.field).ok_or(Error::VerifyFailed)?;
        if d.attr("fld").and_then(|x| x.parse::<usize>().ok()) != Some(k) {
            return fail();
        }
        let (sub, label) = match v
            .function
            .as_deref()
            .map(|f| f.trim().to_lowercase())
            .as_deref()
        {
            None | Some("" | "sum") => (None, "求和项"),
            Some("count") => (Some("count"), "计数项"),
            Some("average") => (Some("average"), "平均值项"),
            Some("max") => (Some("max"), "最大值项"),
            Some("min") => (Some("min"), "最小值项"),
            _ => return fail(),
        };
        if d.attr("subtotal") != sub {
            return fail();
        }
        let name = d.attr("name").unwrap_or_default().to_string();
        match v.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
            Some(n) => {
                if name != n {
                    return fail();
                }
            }
            None => {
                let base = format!("{label}:{}", src.fields[k]);
                let ok = name == base
                    || name
                        .strip_prefix(base.as_str())
                        .is_some_and(|t| t.parse::<u32>().is_ok());
                if !ok {
                    return fail();
                }
            }
        }
        if names.iter().any(|f| same(f, &name)) || shown.iter().any(|s| same(s, &name)) {
            return fail();
        }
        shown.push(name);
        let as_text = match v.percent_of.as_deref().map(str::trim) {
            None | Some("" | "none") => None,
            Some("total") => Some("percentOfTotal"),
            Some("row") => Some("percentOfRow"),
            Some("column") => Some("percentOfCol"),
            _ => return fail(),
        };
        if d.attr("showDataAs") != as_text {
            return fail();
        }
        let code = v
            .number_format
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty());
        let id: Option<u32> = d.attr("numFmtId").and_then(|x| x.parse().ok());
        match (code, id) {
            (None, None) if as_text.is_none() => {}
            (None, Some(10)) if as_text.is_some() => {}
            (Some(c), Some(id)) => {
                let got = styles
                    .get(&id)
                    .map(String::as_str)
                    .or_else(|| super::format::builtin(id));
                if got != Some(c) {
                    return fail();
                }
            }
            (Some("General"), None) => {}
            _ => return fail(),
        }
    }
    // 总计、排序
    let on = |k: &str| !matches!(pt.attr(k), Some("0" | "false"));
    let totals = match ask.grand_totals.as_deref().map(str::trim) {
        None | Some("" | "both") => (true, true),
        Some("right") => (true, false),
        Some("bottom") => (false, true),
        Some("none") => (false, false),
        _ => return fail(),
    };
    if (on("colGrandTotals"), on("rowGrandTotals")) != totals {
        return fail();
    }
    let mut left = ask.sort.len();
    for (k, f) in pf.kids.iter().enumerate() {
        let said = ask.sort.iter().find(|s| {
            same(s.field.trim(), &names[k]) && matches!(f.attr("axis"), Some("axisRow" | "axisCol"))
        });
        let scope = f.get("autoSortScope").map(pivot_edit::sorted_by);
        let ok = match said {
            None => f.attr("sortType").is_none() && scope.is_none(),
            Some(s) => {
                left -= 1;
                let way = if s.descending {
                    "descending"
                } else {
                    "ascending"
                };
                let by = s.by.as_deref().map(str::trim).filter(|b| !b.is_empty());
                let want = by.map(|v| {
                    shown
                        .iter()
                        .position(|n| same(n, v))
                        .or_else(|| ask.values.iter().position(|x| same(x.field.trim(), v)))
                });
                f.attr("sortType") == Some(way) && scope == want && want != Some(None)
            }
        };
        if !ok {
            return fail();
        }
    }
    if left != 0 {
        return fail();
    }
    Ok(())
}

/// 筛选选中的那一项是不是请求的值（文字不分大小写；数按数比；日期比日期那一段）。
pub(super) fn item_is(item: &N, want: &str) -> bool {
    let v = item.attr("v").unwrap_or_default();
    match item.tag.as_str() {
        "s" => same(v, want),
        "n" => {
            let w = want.trim();
            let got: Option<f64> = v.parse().ok();
            let asked: Option<f64> = match w.strip_suffix('%') {
                Some(p) => p.trim().parse::<f64>().ok().map(|x| x / 100.0),
                None => w.parse().ok(),
            };
            matches!((got, asked), (Some(a), Some(b)) if (a - b).abs() <= 1e-9 * a.abs().max(1.0))
        }
        "d" => {
            let day = v.split('T').next().unwrap_or_default();
            want.trim().starts_with(day)
        }
        _ => false,
    }
}

// ---------- excel_edit：增删行列后透视表跟着挪 ----------

/// `'表'!A1:B2`。
fn quoted(sheet: &str, area: &str) -> String {
    format!("'{}'!{area}", sheet.replace('\'', "''"))
}

/// 一条换算过的 `表!范围` 的范围；`#REF!` 或认不出交 `None`。
fn area_of(formula: &str) -> Option<Area> {
    if formula.contains("#REF!") {
        return None;
    }
    split_ref(formula).and_then(|(_, r)| range(&r))
}

/// 包里各表格对象（小写名字 → 范围和列名）。
fn table_shapes(zip: &Zip<'_>) -> Result<HashMap<String, (String, Vec<String>)>> {
    let mut out = HashMap::new();
    for name in &zip.names {
        let low = name.to_lowercase();
        if !(low.starts_with("xl/tables/") && low.ends_with(".xml")) {
            continue;
        }
        let Some(root) = zip.text(name)?.as_deref().and_then(dom) else {
            continue;
        };
        if root.tag != "table" {
            continue;
        }
        let cols = root
            .get("tableColumns")
            .map(|c| {
                c.kids
                    .iter()
                    .filter_map(|k| k.attr("name").map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        out.insert(
            root.attr("name").unwrap_or_default().to_lowercase(),
            (root.attr("ref").unwrap_or_default().to_string(), cols),
        );
    }
    Ok(out)
}

/// 两份 XML 逐个事件比：`allowed` 里（元素本地名, 属性名）的属性可以不一样（另查），别的一字不差。
fn same_but(a: &str, b: &str, allowed: &[(&str, &str)]) -> bool {
    use quick_xml::Reader;
    use quick_xml::events::Event;
    let (mut ra, mut rb) = (Reader::from_str(a), Reader::from_str(b));
    let attrs = |e: &quick_xml::events::BytesStart<'_>| -> Option<Vec<(String, String)>> {
        let local = e.local_name().as_ref().to_string();
        let mut v = vec![];
        for x in e.attributes() {
            let x = x.ok()?;
            let key = x.key.local_name().as_ref().to_string();
            if !allowed.iter().any(|(el, k)| *el == local && *k == key) {
                v.push((x.key.as_ref().to_string(), x.value.to_string()));
            }
        }
        v.sort();
        Some(v)
    };
    loop {
        match (ra.read_event(), rb.read_event()) {
            (Ok(Event::Eof), Ok(Event::Eof)) => return true,
            (Ok(Event::Start(x)), Ok(Event::Start(y)))
            | (Ok(Event::Empty(x)), Ok(Event::Empty(y))) => {
                if x.name().as_ref() != y.name().as_ref()
                    || attrs(&x).is_none()
                    || attrs(&x) != attrs(&y)
                {
                    return false;
                }
            }
            (Ok(x), Ok(y)) => {
                if std::mem::discriminant(&x) != std::mem::discriminant(&y)
                    || x.as_ref() != y.as_ref()
                {
                    return false;
                }
            }
            _ => return false,
        }
    }
}

/// 定义的名称：(名字, 公式)。
type Names<'a> = &'a [(String, String)];

/// 改前改后两份的格子，只读用得着的表（表头那一行）。
struct Cells<'a> {
    zips: (&'a Zip<'a>, &'a Zip<'a>),
    bytes: (&'a [u8], &'a [u8]),
    books: (Option<Workbook<'a>>, Option<Workbook<'a>>),
    memo: HashMap<(bool, String), Contents>,
    sheets: Vec<(String, Option<Rel>)>,
}

impl<'a> Cells<'a> {
    fn new(zips: (&'a Zip<'a>, &'a Zip<'a>), bytes: (&'a [u8], &'a [u8])) -> Result<Cells<'a>> {
        Ok(Cells {
            sheets: zips.0.sheets()?,
            zips,
            bytes,
            books: (None, None),
            memo: HashMap::new(),
        })
    }

    /// 表 `sheet` 上 `a` 第一行各格的字（去掉首尾空白、小写）。`after` 读改后的。
    fn heads(&mut self, after: bool, sheet: &str, a: Area) -> Result<Vec<String>> {
        let key = (after, sheet.to_lowercase());
        if !self.memo.contains_key(&key) {
            let (data, slot) = if after {
                (self.bytes.1, &mut self.books.1)
            } else {
                (self.bytes.0, &mut self.books.0)
            };
            if slot.is_none() {
                *slot = Some(Workbook::new(Cursor::new(data)).map_err(|_| Error::VerifyFailed)?);
            }
            let book = slot.as_mut().ok_or(Error::VerifyFailed)?;
            let c = worksheet(book, sheet, None)?;
            self.memo.insert(key.clone(), c);
        }
        let c = &self.memo[&key];
        Ok((a.first_col..=a.last_col)
            .map(|col| {
                c.get(&(a.first_row, col))
                    .map(|x| text_of(&x.0).trim().to_lowercase())
                    .unwrap_or_default()
            })
            .collect())
    }

    /// 表 `sheet` 的部件或共享字符串变了没有（没变就不用读格子）。
    fn changed(&self, sheet: &str) -> Result<bool> {
        let (old, new) = self.zips;
        let Some(part) = self
            .sheets
            .iter()
            .find(|(n, _)| same(n, sheet))
            .and_then(|(_, r)| r.as_ref().map(|r| r.target.clone()))
        else {
            return Ok(true);
        };
        if old.bytes(&part)? != new.bytes(&part)? {
            return Ok(true);
        }
        let wb = old.workbook()?;
        for r in old
            .rels(&wb)?
            .into_iter()
            .filter(|r| r.kind == "sharedStrings")
        {
            if old.bytes(&r.target)? != new.bytes(&r.target)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// 范围的表头改前改后不一样（`b`、`n` 是改前改后的范围）。
    fn moved(&mut self, s1: &str, b: Area, s2: &str, n: Area) -> Result<bool> {
        if !self.changed(s1)? && !self.changed(s2)? {
            return Ok(false);
        }
        Ok(self.heads(false, s1, b)? != self.heads(true, s2, n)?)
    }
}

/// `excel_edit` 之后的透视表：位置照 `shift` 挪（不扩）；表加范围的数据源照 `grow` 挪（停在加行列位置上的
/// 扩进去，同合计）；数据源变了的缓存（范围变了、名称的公式变了、表格对象的范围或列名变了）要
/// `refreshOnLoad="1"`、别处一字不差；没变的缓存、透视表部件逐字节一样。`names` 是改前改后的定义的名称，
/// `touched` 是增删了行列的表（小写）。另查该挡的没挡（`blocked`）。
#[allow(clippy::too_many_arguments)]
pub(super) fn follows(
    before: &[u8],
    after: &[u8],
    shift: &dyn Fn(&str) -> String,
    grow: &dyn Fn(&str) -> String,
    norm: &dyn Fn(&str) -> String,
    names: (Names<'_>, Names<'_>),
    touched: &[String],
    max: u64,
) -> Result<()> {
    let (old, new) = (Zip::open(before, max)?, Zip::open(after, max)?);
    let (was, now) = (found(&old)?, found(&new)?);
    if was.len() != now.len() {
        return fail();
    }
    let (tables_was, tables_now) = (table_shapes(&old)?, table_shapes(&new)?);
    let name_of = |list: &[(String, String)], n: &str| -> Vec<String> {
        list.iter()
            .filter(|(k, _)| same(k, n))
            .map(|(_, f)| norm(f))
            .collect()
    };
    let mut cells = Cells::new((&old, &new), (before, after))?;
    let mut caches: Vec<String> = vec![];
    for (a, b) in was.iter().zip(&now) {
        if a.part != b.part || a.cache != b.cache || a.name != b.name {
            return fail();
        }
        let want = area_of(&shift(&quoted(&a.sheet, &a.location.to_string())));
        if want != Some(b.location) {
            return fail();
        }
        let (x, y) = (old.text(&a.part)?, new.text(&b.part)?);
        let (Some(x), Some(y)) = (x, y) else {
            return fail();
        };
        if a.location == b.location {
            if x != y {
                return fail();
            }
        } else if !same_but(&x, &y, &[("location", "ref")]) {
            return fail();
        }
        caches.extend(a.cache.clone().filter(|c| !caches.contains(c)));
    }
    for name in &old.names {
        let low = name.to_lowercase();
        if !(low.starts_with("xl/pivotcache/pivotcachedefinition") && low.ends_with(".xml")) {
            continue;
        }
        let (Some(x), Some(y)) = (old.text(name)?, new.text(name)?) else {
            return fail();
        };
        let changed = if !caches.contains(name) {
            None
        } else {
            let root = dom(&x).ok_or(Error::VerifyFailed)?;
            let ws = root.at(&["cacheSource", "worksheetSource"]);
            let worksheet = root.get("cacheSource").and_then(|c| c.attr("type"))
                == Some("worksheet")
                && ws.is_some_and(|w| !w.attrs.iter().any(|(k, _)| k == "r:id" || k == "id"));
            match ws.filter(|_| worksheet) {
                None => None,
                Some(w) => match (w.attr("name"), w.attr("sheet"), w.attr("ref")) {
                    // 表格对象：范围或列名变了；名称：公式变了，或认得出的范围表头改了
                    (Some(n), _, _) => {
                        let low = n.to_lowercase();
                        let moved = match tables_was.get(&low) {
                            Some(t) => tables_now.get(&low) != Some(t),
                            None => {
                                let (fa, fb) = (name_of(names.0, n), name_of(names.1, n));
                                fa != fb
                                    || match (place(&fa), place(&fb)) {
                                        (Some((s1, b)), Some((s2, n))) => {
                                            cells.moved(&s1, b, &s2, n)?
                                        }
                                        _ => false,
                                    }
                            }
                        };
                        moved.then_some(None)
                    }
                    // 认不出的范围（整列 `A:E`）：那张表不许增删行列（`blocked` 查），缓存不该动
                    (None, Some(s), Some(r)) => {
                        match range(r).filter(|_| !r.contains(':') || bounded(r)) {
                            None => None,
                            Some(old_area) => {
                                let new_area = area_of(&grow(&quoted(s, &old_area.to_string())))
                                    .ok_or(Error::VerifyFailed)?;
                                if new_area != old_area {
                                    Some(Some(new_area))
                                } else {
                                    // 范围没变、表头改了（改的是没用着的字段）：只设刷新
                                    cells.moved(s, old_area, s, new_area)?.then_some(None)
                                }
                            }
                        }
                    }
                    _ => None,
                },
            }
        };
        match changed {
            None if x != y => return fail(),
            None => {}
            Some(area) => {
                let allowed: &[(&str, &str)] = &[
                    ("pivotCacheDefinition", "refreshOnLoad"),
                    ("worksheetSource", "ref"),
                ];
                if !same_but(&x, &y, allowed) {
                    return fail();
                }
                let root = dom(&y).ok_or(Error::VerifyFailed)?;
                if !matches!(root.attr("refreshOnLoad"), Some("1" | "true")) {
                    return fail();
                }
                let got = root
                    .at(&["cacheSource", "worksheetSource"])
                    .and_then(|w| w.attr("ref"));
                let old_ref = dom(&x).and_then(|r| {
                    r.at(&["cacheSource", "worksheetSource"])
                        .and_then(|w| w.attr("ref").map(str::to_string))
                });
                match area {
                    Some(a) if got.and_then(range) != Some(a) => return fail(),
                    None if got.map(str::to_string) != old_ref => return fail(),
                    _ => {}
                }
            }
        }
    }
    blocked((&old, &new), &mut cells, &was, names, norm, touched)
}

/// 名称的公式（只有一条、`表!A1:E13` 这样有界的）指着的表和范围。
fn place(fs: &[String]) -> Option<(String, Area)> {
    let [f] = fs else { return None };
    let (s, r) = split_ref(f)?;
    (r.contains(':') && bounded(&r)).then_some(())?;
    Some((s, range(&r)?))
}

/// `A1:E13` 这样两头都有行号、列字母的范围（整列 `A:E`、整行 `1:13` 不算）。
fn bounded(r: &str) -> bool {
    r.replace('$', "").split(':').all(|p| {
        p.chars().any(|c| c.is_ascii_digit()) && p.chars().any(|c| c.is_ascii_alphabetic())
    })
}

/// 数据源（核对自己的认法）。
enum VSrc {
    /// 表、改前改后的范围。
    Range(String, Area, Area),
    /// 表格对象的名字（小写）、所在的表。
    Table(String, String),
    /// 名称：公式里提到的表，改前改后认得出的 (表, 范围)。
    Name(Vec<String>, Option<(String, Area)>, Option<(String, Area)>),
    /// 本工作簿某张表上认不出的范围。
    Blocked(String),
    Other,
}

/// 连着切片器、日程表、数据透视图的透视表名字（小写）。
fn linked_names(zip: &Zip<'_>) -> Result<Vec<String>> {
    let mut out = vec![];
    for n in &zip.names {
        let low = n.to_lowercase();
        if low.contains("_rels") || !low.ends_with(".xml") {
            continue;
        }
        let chart = low.starts_with("xl/charts/chart");
        let cache = low.starts_with("xl/slicercaches/") || low.starts_with("xl/timelinecaches/");
        if !chart && !cache {
            continue;
        }
        let Some(root) = zip.text(n)?.as_deref().and_then(dom) else {
            continue;
        };
        let mut found = vec![];
        if cache {
            root.every("pivotTable", &mut found);
            out.extend(
                found
                    .iter()
                    .filter_map(|p| p.attr("name"))
                    .map(str::to_lowercase),
            );
        } else {
            root.every("pivotSource", &mut found);
            for p in found {
                if let Some(t) = p.get("name").map(|x| x.all_text()) {
                    out.push(t.rsplit('!').next().unwrap_or(&t).trim().to_lowercase());
                }
            }
        }
    }
    Ok(out)
}

/// 各表格对象（小写名字）在哪张表上（小写）。
fn table_sheets(zip: &Zip<'_>) -> Result<HashMap<String, String>> {
    let mut out = HashMap::new();
    for (sheet, rel) in zip.sheets()? {
        let Some(rel) = rel else { continue };
        for r in zip
            .rels(&rel.target)?
            .into_iter()
            .filter(|r| r.kind == "table")
        {
            if let Some(name) = zip
                .text(&r.target)?
                .as_deref()
                .and_then(dom)
                .and_then(|t| t.attr("name").map(str::to_lowercase))
            {
                out.insert(name, sheet.to_lowercase());
            }
        }
    }
    Ok(out)
}

/// 增删行列该挡的没挡：连着切片器的透视表和它的数据源那几张表、认不出范围的数据源那几张表不许增删行列；
/// 透视表用着的字段（含分组字段的底）在数据源表头里原来有、改完没了的（删了那列、改了表头）不许。
fn blocked(
    (old, new): (&Zip<'_>, &Zip<'_>),
    cells: &mut Cells<'_>,
    was: &[Found],
    names: (Names<'_>, Names<'_>),
    norm: &dyn Fn(&str) -> String,
    touched: &[String],
) -> Result<()> {
    if was.is_empty() {
        return Ok(());
    }
    let linked = linked_names(old)?;
    let tsheets = table_sheets(old)?;
    let (tables_was, tables_now) = (table_shapes(old)?, table_shapes(new)?);
    let sheets: Vec<String> = old.sheets()?.into_iter().map(|(n, _)| n).collect();
    let hit = |s: &str| touched.iter().any(|t| same(t, s));
    let named = |list: Names<'_>, n: &str| -> Vec<String> {
        list.iter()
            .filter(|(k, _)| same(k, n))
            .map(|(_, f)| norm(f))
            .collect()
    };
    let mut seen: Vec<String> = vec![];
    for a in was {
        let Some(cpart) = &a.cache else { continue };
        let (Some(px), Some(cx)) = (old.text(&a.part)?, old.text(cpart)?) else {
            continue;
        };
        let (Some(pt), Some(cache)) = (dom(&px), dom(&cx)) else {
            continue;
        };
        let ws = cache
            .at(&["cacheSource", "worksheetSource"])
            .filter(|w| !w.attrs.iter().any(|(k, _)| k == "r:id" || k == "id"))
            .filter(|_| {
                cache
                    .get("cacheSource")
                    .and_then(|c| c.attr("type"))
                    .unwrap_or("worksheet")
                    == "worksheet"
            });
        let src = match ws.map(|w| (w.attr("name"), w.attr("sheet"), w.attr("ref"))) {
            Some((Some(n), _, _)) => match tsheets.get(&n.to_lowercase()) {
                Some(s) => VSrc::Table(n.to_lowercase(), s.clone()),
                None => {
                    let (fa, fb) = (named(names.0, n), named(names.1, n));
                    let on: Vec<String> = sheets
                        .iter()
                        .filter(|s| {
                            fa.iter()
                                .any(|f| f.to_lowercase().contains(&s.to_lowercase()))
                        })
                        .cloned()
                        .collect();
                    VSrc::Name(on, place(&fa), place(&fb))
                }
            },
            Some((None, Some(s), Some(r))) if bounded(r) => {
                let Some(b) = range(r) else { continue };
                let now = new
                    .text(cpart)?
                    .as_deref()
                    .and_then(dom)
                    .and_then(|c| {
                        c.at(&["cacheSource", "worksheetSource"])
                            .and_then(|w| w.attr("ref").and_then(range))
                    })
                    .unwrap_or(b);
                VSrc::Range(s.to_string(), b, now)
            }
            Some((None, Some(s), _)) => VSrc::Blocked(s.to_string()),
            _ => VSrc::Other,
        };
        let on: Vec<String> = match &src {
            VSrc::Range(s, ..) | VSrc::Table(_, s) | VSrc::Blocked(s) => vec![s.clone()],
            VSrc::Name(on, Some((s, _)), _) => {
                let mut v = on.clone();
                v.push(s.clone());
                v
            }
            VSrc::Name(on, ..) => on.clone(),
            VSrc::Other => vec![],
        };
        if linked.contains(&a.name.to_lowercase()) && (hit(&a.sheet) || on.iter().any(|s| hit(s))) {
            return fail();
        }
        let unknown = matches!(src, VSrc::Blocked(_) | VSrc::Name(_, None, _));
        if unknown && on.iter().any(|s| hit(s)) {
            return fail();
        }
        // 用着的字段：行、列、筛选、值，和用着的分组字段的底
        let fields: Vec<&N> = cache
            .get("cacheFields")
            .map(|f| f.kids.iter().collect())
            .unwrap_or_default();
        let mut used: Vec<usize> = pt
            .get("pivotFields")
            .map(|f| {
                f.kids
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| {
                        p.attr("axis").is_some()
                            || matches!(p.attr("dataField"), Some("1" | "true"))
                    })
                    .map(|(k, _)| k)
                    .collect()
            })
            .unwrap_or_default();
        let bases: Vec<usize> = used
            .iter()
            .filter_map(|k| {
                fields
                    .get(*k)?
                    .get("fieldGroup")?
                    .attr("base")?
                    .parse()
                    .ok()
            })
            .collect();
        used.extend(bases);
        let used: Vec<String> = used
            .iter()
            .filter_map(|k| fields.get(*k).and_then(|f| f.attr("name")))
            .map(|n| n.trim().to_lowercase())
            .collect();
        let key = format!("{}|{}", cpart.to_lowercase(), a.part.to_lowercase());
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        let (was_heads, now_heads) = match &src {
            VSrc::Range(s, b, n) => {
                if !cells.changed(s)? {
                    continue;
                }
                (cells.heads(false, s, *b)?, cells.heads(true, s, *n)?)
            }
            VSrc::Name(_, Some((s1, b)), Some((s2, n))) => {
                if !cells.changed(s1)? && !cells.changed(s2)? {
                    continue;
                }
                (cells.heads(false, s1, *b)?, cells.heads(true, s2, *n)?)
            }
            VSrc::Table(t, _) => {
                let cols = |m: &HashMap<String, (String, Vec<String>)>| -> Vec<String> {
                    m.get(t)
                        .map(|x| x.1.iter().map(|c| c.trim().to_lowercase()).collect())
                        .unwrap_or_default()
                };
                (cols(&tables_was), cols(&tables_now))
            }
            _ => continue,
        };
        if used
            .iter()
            .any(|u| was_heads.contains(u) && !now_heads.contains(u))
        {
            return fail();
        }
    }
    Ok(())
}
