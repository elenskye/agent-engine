//! 透视表跟着增删行列（`0015`）：打开时读每个透视表的位置、筛选行数和缓存的数据源；规划时挡压到透视表的增删、
//! 删到数据源表头、删掉用着的字段那一列、加在数据源里却没写字段名的列；写出时挪 `location ref`、挪或扩缩
//! `worksheetSource ref`（同合计的规矩），数据源变了的缓存加 `refreshOnLoad="1"`。缓存里存的旧数据不动。
//! 连着切片器、日程表、数据透视图的透视表照旧挡。
use super::*;
use crate::xml::patch::{Patches, parse};

/// 一个透视表。
#[derive(Debug, Clone)]
pub(super) struct PivotAt {
    pub(super) part: String,
    pub(super) sheet: usize,
    pub(super) name: String,
    pub(super) location: Area,
    pub(super) pages: u32,
    pub(super) page_cols: u32,
    /// `Pivots::caches` 的下标。
    pub(super) cache: Option<usize>,
    pub(super) linked: bool,
    /// 用着的缓存字段（在行、列、筛选里，是值字段，或是用着的分组字段的底）。
    pub(super) used: Vec<usize>,
}

impl PivotAt {
    /// 占的地方：`location` 加上面的筛选字段那几行（中间空一行），筛选几列并排时往右到最后一个值。
    fn area(&self) -> Area {
        let mut a = self.location;
        if self.pages > 0 {
            a.first_row = a.first_row.saturating_sub(self.pages + 1).max(1);
            a.last_col = a.last_col.max(a.first_col + 3 * self.page_cols.max(1) - 2);
        }
        a
    }
}

/// 缓存的数据源。
#[derive(Debug, Clone)]
pub(super) enum Source {
    /// 表加范围。
    Range { sheet: usize, area: Area },
    /// 表格对象（跟着表格对象变，`tables.rs` 管）和它所在的表。
    Table { name: String, sheet: usize },
    /// 定义的名称和它指向的表、范围（认得出时）；认不出时 `sheets` 是公式里提到的表，那几张表不许增删行列。
    Name {
        name: String,
        at: Option<(usize, Area)>,
        sheets: Vec<usize>,
    },
    /// 本工作簿某张表上、`ref` 认不出的（整列 `A:E` 这类）：那张表不许增删行列，写出时不动。
    Blocked { sheet: usize, re: String },
    /// 外部、合并计算：不管。
    Other,
}

#[derive(Debug, Clone)]
pub(super) struct CacheAt {
    pub(super) part: String,
    pub(super) source: Source,
    pub(super) fields: Vec<String>,
    /// 来自数据源列的字段数（不算计算字段、分组出来的字段）。
    pub(super) db: usize,
    /// 打开时数据源表头那一行的字（认得出范围时；`Workbook::read_heads` 填）。
    pub(super) heads: Vec<String>,
}

impl CacheAt {
    /// 数据源所在的表（认不出范围的名称是公式里提到的表）。
    fn sheets(&self) -> Vec<usize> {
        match &self.source {
            Source::Range { sheet, .. }
            | Source::Table { sheet, .. }
            | Source::Blocked { sheet, .. }
            | Source::Name {
                at: Some((sheet, _)),
                ..
            } => vec![*sheet],
            Source::Name { sheets, .. } => sheets.clone(),
            Source::Other => vec![],
        }
    }

    /// 数据源在哪张表的哪一块（表加范围、认得出的名称）。
    fn place(&self) -> Option<(usize, Area)> {
        match &self.source {
            Source::Range { sheet, area }
            | Source::Name {
                at: Some((sheet, area)),
                ..
            } => Some((*sheet, *area)),
            _ => None,
        }
    }

    /// 数据源在第 `i` 张表上、却认不出是哪一块。
    fn unknown_on(&self, i: usize) -> bool {
        match &self.source {
            Source::Blocked { sheet, .. } => *sheet == i,
            Source::Name {
                at: None, sheets, ..
            } => sheets.contains(&i),
            _ => false,
        }
    }

    /// 数据源在第 `i` 张表上的范围（表格对象的不算，`tables.rs` 管）。
    fn area_on(&self, i: usize) -> Option<Area> {
        match &self.source {
            Source::Range { sheet, area } if *sheet == i => Some(*area),
            Source::Name {
                at: Some((sheet, area)),
                ..
            } if *sheet == i => Some(*area),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct Pivots {
    pub(super) list: Vec<PivotAt>,
    pub(super) caches: Vec<CacheAt>,
    /// 打开时各表格对象的范围（部件 → 范围），写出后比，变了的数据源要刷新。
    pub(super) table_areas: Vec<(String, Area)>,
}

/// 读整份的透视表和缓存（读不懂的透视表略过）。
pub(super) fn read_pivots(
    pkg: &Package<'_>,
    workbook: &str,
    sheets: &[Sheet],
    tables: &[Table],
    cancel: Option<&Cancel>,
) -> Result<Pivots, Fail> {
    let mut out = Pivots {
        table_areas: tables
            .iter()
            .map(|t| (t.part.clone(), t.now.area))
            .collect(),
        ..Pivots::default()
    };
    let linked = crate::tables::linked_pivots(&pkg.names, &|p| pkg.read(p).ok().flatten());
    for (i, s) in sheets.iter().enumerate() {
        for rel in pkg.rels(&s.part)? {
            if rel.external || !rel.is("pivotTable") {
                continue;
            }
            check_cancel(cancel)?;
            let Some(xml) = pkg.read(&rel.target)? else {
                continue;
            };
            let Some(root) = parse(&xml) else { continue };
            let Some(loc) = root.child("location") else {
                continue;
            };
            let Some(location) = loc
                .attr("ref")
                .and_then(|r| Area::parse(&r.replace('$', "")))
            else {
                continue;
            };
            let num = |k: &str| loc.attr(k).and_then(|v| v.parse().ok()).unwrap_or(0);
            let name = root.attr("name").unwrap_or_default().to_string();
            let mut used: Vec<usize> = root
                .child("pivotFields")
                .map(|f| {
                    f.kids("pivotField")
                        .enumerate()
                        .filter(|(_, p)| {
                            p.attr("axis").is_some()
                                || matches!(p.attr("dataField"), Some("1" | "true"))
                        })
                        .map(|(k, _)| k)
                        .collect()
                })
                .unwrap_or_default();
            let cache_part = pkg
                .rels(&rel.target)?
                .into_iter()
                .find(|r| r.is("pivotCacheDefinition") && !r.external)
                .map(|r| r.target);
            let cache = match cache_part {
                Some(part) => match out.caches.iter().position(|c| c.part == part) {
                    Some(k) => Some(k),
                    None => {
                        let Some(cxml) = pkg.read(&part)? else {
                            continue;
                        };
                        out.caches
                            .push(read_cache(part, &cxml, workbook, sheets, tables));
                        Some(out.caches.len() - 1)
                    }
                },
                None => None,
            };
            if let Some(c) = cache {
                // 用着的分组字段，它的底（`fieldGroup base`）也算用着
                let bases = &out.caches[c].fields;
                let cxml = pkg.read(&out.caches[c].part)?.unwrap_or_default();
                if let Some(croot) = parse(&cxml) {
                    let groups: Vec<Option<usize>> = croot
                        .child("cacheFields")
                        .map(|f| {
                            f.kids("cacheField")
                                .map(|c| {
                                    c.child("fieldGroup")
                                        .and_then(|g| g.attr("base"))
                                        .and_then(|b| b.parse().ok())
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    let extra: Vec<usize> = used
                        .iter()
                        .filter_map(|k| groups.get(*k).copied().flatten())
                        .filter(|b| *b < bases.len())
                        .collect();
                    used.extend(extra);
                }
            }
            used.sort_unstable();
            used.dedup();
            out.list.push(PivotAt {
                part: rel.target.clone(),
                sheet: i,
                linked: linked.iter().any(|n| n.eq_ignore_ascii_case(&name)),
                name,
                location,
                pages: num("rowPageCount"),
                page_cols: num("colPageCount"),
                cache,
                used,
            });
        }
    }
    Ok(out)
}

fn read_cache(
    part: String,
    xml: &str,
    workbook: &str,
    sheets: &[Sheet],
    tables: &[Table],
) -> CacheAt {
    let root = parse(xml);
    let fields = root
        .as_ref()
        .and_then(|r| r.child("cacheFields"))
        .map(|f| {
            f.kids("cacheField")
                .map(|c| c.attr("name").unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default();
    let db = root
        .as_ref()
        .and_then(|r| r.child("cacheFields"))
        .map_or(0, |f| {
            f.kids("cacheField")
                .filter(|c| !matches!(c.attr("databaseField"), Some("0" | "false")))
                .count()
        });
    let source = root
        .as_ref()
        .and_then(|r| {
            let cs = r.child("cacheSource")?;
            if cs.attr("type") != Some("worksheet") {
                return None;
            }
            let w = cs.child("worksheetSource")?;
            if w.attrs.iter().any(|(k, _)| k.ends_with(":id") || k == "id") {
                return None;
            }
            if let Some(name) = w.attr("name") {
                let name = name.to_string();
                if let Some(t) = tables
                    .iter()
                    .find(|t| t.now.name.eq_ignore_ascii_case(&name))
                {
                    return Some(Source::Table {
                        name,
                        sheet: t.sheet,
                    });
                }
                let formulas = defined_name(workbook, &name).unwrap_or_default();
                let at = Some(&formulas)
                    .filter(|f| f.len() == 1)
                    .and_then(|f| sheet_area(&f[0], sheets));
                // 认不出范围（整列、OFFSET、几张表各一个同名的）：公式里提到的表都挡
                let named = sheets
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| formulas.iter().any(|f| refers_to(f, &s.name)))
                    .map(|(k, _)| k)
                    .collect();
                return Some(Source::Name {
                    name,
                    at,
                    sheets: named,
                });
            }
            let sheet = w.attr("sheet")?;
            let i = sheets
                .iter()
                .position(|s| s.name.eq_ignore_ascii_case(sheet))?;
            let re = w.attr("ref").unwrap_or_default();
            Some(match Area::parse(&re.replace('$', "")) {
                Some(area) => Source::Range { sheet: i, area },
                None => Source::Blocked {
                    sheet: i,
                    re: re.to_string(),
                },
            })
        })
        .unwrap_or(Source::Other);
    CacheAt {
        part,
        source,
        fields,
        db,
        heads: vec![],
    }
}

/// `表!$A$1:$E$13` 这样一段指向的表和范围；别的写法交 `None`。
fn sheet_area(formula: &str, sheets: &[Sheet]) -> Option<(usize, Area)> {
    let (s, r) = formula.trim().rsplit_once('!')?;
    let s = s
        .strip_prefix('\'')
        .and_then(|x| x.strip_suffix('\''))
        .map_or_else(|| s.to_string(), |x| x.replace("''", "'"));
    let i = sheets
        .iter()
        .position(|x| x.name.eq_ignore_ascii_case(&s))?;
    let r = r.replace('$', "");
    if !r.contains(':') {
        return None;
    }
    Some((i, Area::parse(&r)?))
}

impl Workbook {
    /// 规划时查透视表挡不挡这一步（删的一处一处查；删光数据行要看整批，写出时查）。
    pub(super) fn check_pivots(&self, i: usize, m: Shift) -> Result<(), String> {
        let axis = m.axis();
        let verb = axis.verb();
        let span_of = |a: &Area| match axis {
            Axis::Row => (a.first_row, a.last_row),
            Axis::Col => (a.first_col, a.last_col),
        };
        for p in &self.pivots.list {
            let cache = p.cache.map(|c| &self.pivots.caches[c]);
            let on_source = cache.is_some_and(|c| c.sheets().contains(&i));
            if p.sheet != i && !on_source {
                continue;
            }
            if p.linked {
                return Err(format!(
                    "透视表「{}」连着切片器、日程表或数据透视图，{verb}会错位：只能改格子",
                    p.name
                ));
            }
            if p.sheet == i {
                let area = p.area();
                let (lo, hi) = span_of(&area);
                let hit = match m {
                    Shift::Insert { after, .. } | Shift::InsertCols { after, .. } => {
                        (lo..hi).contains(&after)
                    }
                    Shift::Delete(gone) | Shift::DeleteCols(gone) => {
                        gone.iter().any(|g| (lo..=hi).contains(g))
                    }
                };
                if hit {
                    return Err(format!(
                        "压到透视表「{}」（「{}」{area}）：透视表的行列请在 Excel 里改",
                        p.name, self.sheets[i].name
                    ));
                }
            }
            let Some(cache) = cache else { continue };
            if cache.unknown_on(i) {
                return Err(format!(
                    "透视表「{}」的数据源（{}）认不出是哪一块，{verb}跟不上：只能改格子",
                    p.name,
                    self.source_text(cache)
                ));
            }
            let Some(src) = cache.area_on(i) else {
                continue;
            };
            match m {
                Shift::Delete(gone) if gone.contains(&src.first_row) => {
                    return Err(format!(
                        "删到了透视表「{}」数据源（{}）的表头行：透视表按表头认字段，先删了透视表再删行",
                        p.name,
                        self.source_text(cache)
                    ));
                }
                Shift::DeleteCols(gone) => {
                    let inside: Vec<u32> = gone
                        .iter()
                        .copied()
                        .filter(|c| (src.first_col..=src.last_col).contains(c))
                        .collect();
                    if inside.is_empty() {
                        continue;
                    }
                    // 缓存等刷新时（加过列还没在 Excel 里刷新）字段和列对不上，按位置找会找错
                    let width = (src.last_col - src.first_col + 1) as usize;
                    if cache.db != width {
                        return Err(format!(
                            "透视表「{}」的缓存和数据源（{}）的列对不上（加过列还没刷新）：先在 Excel 里打开刷新一次再删列",
                            p.name,
                            self.source_text(cache)
                        ));
                    }
                    let used: Vec<String> = p
                        .used
                        .iter()
                        .filter_map(|k| cache.fields.get(*k))
                        .map(|f| f.trim().to_lowercase())
                        .collect();
                    for c in inside {
                        let k = (c - src.first_col) as usize;
                        let head = self.header_text(i, src.first_row, c);
                        let by_name = used.iter().position(|f| *f == head.trim().to_lowercase());
                        let field = if p.used.contains(&k) {
                            cache.fields.get(k).cloned()
                        } else {
                            by_name.and_then(|n| cache.fields.get(p.used[n]).cloned())
                        };
                        if let Some(field) = field {
                            return Err(format!(
                                "删掉的 {} 列是透视表「{}」用着字段「{field}」：删了 Excel 刷新时它会从透视表里掉出去，先删了透视表再删列",
                                col_name(c),
                                p.name
                            ));
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// 加在透视表数据源里（含紧贴最后一列后面、会扩进去的）的列，表头那格要写字段名：空的字段名 Excel 刷新时报错。
    pub(super) fn check_pivot_cols(
        &self,
        i: usize,
        after: u32,
        from_row: u32,
        cols: &[Vec<String>],
    ) -> Result<(), String> {
        for p in &self.pivots.list {
            let Some(cache) = p.cache.map(|c| &self.pivots.caches[c]) else {
                continue;
            };
            let Some(src) = cache.area_on(i) else {
                continue;
            };
            // 插在里面的撑大范围；紧贴最后一列后面的照合计的规矩扩进去
            if !(src.first_col <= after && after <= src.last_col) {
                continue;
            }
            let head = src.first_row;
            let empty = cols.iter().any(|c| {
                head < from_row
                    || c.get((head - from_row) as usize)
                        .is_none_or(|v| v.trim().is_empty())
            });
            if empty {
                return Err(format!(
                    "加的列落在透视表「{}」的数据源（{}）里，表头（第 {head} 行）要写字段名：空的字段名 Excel 刷新时报错",
                    p.name,
                    self.source_text(cache)
                ));
            }
        }
        Ok(())
    }

    fn source_text(&self, cache: &CacheAt) -> String {
        match &cache.source {
            Source::Range { sheet, area } => formula_of(&self.sheets[*sheet].name, *area),
            Source::Blocked { sheet, re } => {
                let s = crate::sheets::refs::prefix_text(&[self.sheets[*sheet].name.as_str()]);
                format!("{s}!{re}")
            }
            Source::Table { name, .. } => format!("表格对象「{name}」"),
            Source::Name { name, .. } => format!("「{name}」"),
            Source::Other => String::new(),
        }
    }

    /// 打开时记下各缓存数据源的表头（改格子之前）。
    pub(super) fn read_heads(&mut self) {
        let heads: Vec<Vec<String>> = self
            .pivots
            .caches
            .iter()
            .map(|c| {
                c.place()
                    .map(|(i, a)| self.heads_of(i, a))
                    .unwrap_or_default()
            })
            .collect();
        for (c, h) in self.pivots.caches.iter_mut().zip(heads) {
            c.heads = h;
        }
    }

    /// 第 `i` 张表上 `a` 第一行各格的字。
    fn heads_of(&self, i: usize, a: Area) -> Vec<String> {
        (a.first_col..=a.last_col)
            .map(|c| self.header_text(i, a.first_row, c))
            .collect()
    }

    /// 第 `i` 张表 `row` 行 `col` 列的字（表头格子）。
    fn header_text(&self, i: usize, row: u32, col: u32) -> String {
        let s = &self.sheets[i];
        s.rows
            .iter()
            .find(|r| r.r == row)
            .and_then(|r| r.cells.iter().find(|c| c.col == col))
            .map(|c| self.value_text(c))
            .unwrap_or_default()
    }
}

/// 写出时跟着挪的透视表、缓存。
pub(super) struct PivotFollow {
    /// (部件, 名字, 表名, 原来的位置, 现在的位置公式 `'表'!A3:B7`)。
    pivots: Vec<(String, String, String, Area, String)>,
    caches: Vec<CacheFollow>,
    table_areas: Vec<(String, Area)>,
}

struct CacheFollow {
    part: String,
    source: Source,
    /// 表加范围：现在的公式（`'流水'!A1:E13`）和原来的。
    now: Option<(String, String)>,
    /// 扩进去的行列（「第 14 行」「F 列」）。
    grew: Vec<String>,
    /// 用它的透视表。
    names: Vec<String>,
    /// 打开时的表头、用着的字段名（各透视表合起来）。
    heads: Vec<String>,
    used: Vec<String>,
}

fn formula_of(sheet: &str, area: Area) -> String {
    format!("{}!{area}", crate::sheets::refs::prefix_text(&[sheet]))
}

impl PivotFollow {
    pub(super) fn read(book: &Workbook) -> PivotFollow {
        let p = &book.pivots;
        let caches = p
            .caches
            .iter()
            .enumerate()
            .map(|(k, c)| {
                let now = match &c.source {
                    Source::Range { sheet, area } => {
                        let f = formula_of(&book.sheets[*sheet].name, *area);
                        Some((f.clone(), f))
                    }
                    _ => None,
                };
                let users = p.list.iter().filter(|x| x.cache == Some(k));
                let mut used: Vec<String> = users
                    .clone()
                    .flat_map(|x| x.used.iter().filter_map(|u| c.fields.get(*u).cloned()))
                    .collect();
                used.dedup();
                CacheFollow {
                    part: c.part.clone(),
                    source: c.source.clone(),
                    now,
                    grew: vec![],
                    names: users.map(|x| x.name.clone()).collect(),
                    heads: c.heads.clone(),
                    used,
                }
            })
            .collect();
        PivotFollow {
            pivots: p
                .list
                .iter()
                .map(|x| {
                    let sheet = book.sheets[x.sheet].name.clone();
                    let f = formula_of(&sheet, x.location);
                    (x.part.clone(), x.name.clone(), sheet, x.location, f)
                })
                .collect(),
            caches,
            table_areas: p.table_areas.clone(),
        }
    }

    /// 这张表做了一步增删以后，挪透视表的位置和数据源。
    pub(super) fn moved(&mut self, sheet: &str, m: Shift) -> Result<(), String> {
        let axis = m.axis();
        let unit = axis.unit();
        for (_, name, on, _, f) in &mut self.pivots {
            if !on.eq_ignore_ascii_case(sheet) {
                continue;
            }
            let new = shift_formula(f, "", sheet, m)?;
            if new.contains("#REF!") {
                return Err(format!("要删的{unit}盖住了透视表「{name}」"));
            }
            *f = new;
        }
        for c in &mut self.caches {
            let Some((f, _)) = &mut c.now else { continue };
            if !refers_to(f, sheet) {
                continue;
            }
            let mut new = shift_formula(f, "", sheet, m)?;
            if let Some((after, count)) = m.inserted()
                && grows_into(axis, f, "", sheet, 0, after)
            {
                new = grown_into(axis, &new, "", sheet, 0, after, count);
                let (a, b) = (after + 1, after + count);
                c.grew.push(match (axis, a == b) {
                    (Axis::Row, true) => format!("第 {a} 行"),
                    (Axis::Row, false) => format!("第 {a}–{b} 行"),
                    (Axis::Col, true) => format!("{} 列", col_name(a)),
                    (Axis::Col, false) => format!("{}–{} 列", col_name(a), col_name(b)),
                });
            }
            let who = c.names.join("」「");
            if new.contains("#REF!") {
                return Err(format!(
                    "要删的{unit}盖住了透视表「{who}」的整个数据源（{f}）：先删了透视表"
                ));
            }
            if header_only(&new) && !header_only(f) {
                return Err(format!(
                    "删完透视表「{who}」的数据源（{f}）只剩表头：先删了透视表再删{unit}"
                ));
            }
            *f = new;
        }
        Ok(())
    }

    /// 写完以后：改了的透视表、缓存部件和提醒。`before`、`after` 是改前改后的工作簿 XML；`book` 是改完的
    /// 工作簿（表、表格对象，共享字符串放回去了）。
    pub(super) fn finish(
        &self,
        pkg: &Package<'_>,
        before: &str,
        after: &str,
        book: &Workbook,
    ) -> Result<(HashMap<String, String>, Vec<String>), Fail> {
        let tables = &book.tables;
        let mut parts = HashMap::new();
        let mut warnings = vec![];
        for (part, name, _, was, f) in &self.pivots {
            let now = f
                .rsplit_once('!')
                .and_then(|(_, r)| Area::parse(r))
                .ok_or_else(bad)?;
            if now == *was {
                continue;
            }
            let xml = pkg.read(part)?.ok_or_else(bad)?;
            let root = parse(&xml).ok_or_else(bad)?;
            let loc = root.child("location").ok_or_else(bad)?;
            let mut p = Patches::default();
            p.put(
                loc.start,
                loc.start + loc.tag(&xml).len(),
                crate::table::objects::with_attr(loc.tag(&xml), "ref", Some(&now.to_string())),
            );
            parts.insert(part.clone(), p.apply(&xml).ok_or_else(bad)?);
            warnings.push(format!("透视表「{name}」{was} → {now}"));
        }
        for c in &self.caches {
            let who = c.names.join("」「");
            let heads_moved = self.heads_moved(c, after, book)?;
            let head_note = || format!("透视表「{who}」数据源的表头改了，Excel 打开时刷新");
            let new_ref = match (&c.source, &c.now) {
                (Source::Range { .. }, Some((now, was))) if now != was => {
                    let area = now.rsplit_once('!').map(|(_, r)| r).ok_or_else(bad)?;
                    warnings.push(if c.grew.is_empty() {
                        format!("透视表「{who}」的数据源变成 {now}，Excel 打开时刷新")
                    } else {
                        let grew = c.grew.join("、");
                        let gap = if grew.starts_with('第') { "" } else { " " };
                        format!(
                            "透视表「{who}」的数据源扩进了{gap}{grew}（{now}），Excel 打开时刷新"
                        )
                    });
                    Some(area.to_string())
                }
                (Source::Range { .. }, _) if heads_moved => {
                    warnings.push(head_note());
                    None
                }
                (Source::Name { name, .. }, _) => {
                    let (a, b) = (defined_name(before, name)?, defined_name(after, name)?);
                    if a == b {
                        if !heads_moved {
                            continue;
                        }
                        warnings.push(head_note());
                        let xml = pkg.read(&c.part)?.ok_or_else(bad)?;
                        parts.insert(c.part.clone(), refreshed(&xml, None)?);
                        continue;
                    }
                    if b.iter().any(|f| f.contains("#REF!")) {
                        return Err(Fail::Reject(format!(
                            "透视表「{who}」的数据源「{name}」被删光了：先删了透视表"
                        )));
                    }
                    if b.iter().any(|f| header_only(f)) && !a.iter().any(|f| header_only(f)) {
                        return Err(Fail::Reject(format!(
                            "删完透视表「{who}」的数据源「{name}」只剩表头：先删了透视表再删行"
                        )));
                    }
                    warnings.push(format!(
                        "透视表「{who}」的数据源「{name}」变了，Excel 打开时刷新"
                    ));
                    None
                }
                (Source::Table { name, .. }, _) => {
                    let Some(t) = tables
                        .iter()
                        .find(|t| t.now.name.eq_ignore_ascii_case(name))
                    else {
                        continue;
                    };
                    let was = self
                        .table_areas
                        .iter()
                        .find(|(p, _)| *p == t.part)
                        .map(|(_, a)| *a);
                    if was == Some(t.now.area) {
                        continue;
                    }
                    warnings.push(format!(
                        "透视表「{who}」的数据源「{name}」变了，Excel 打开时刷新"
                    ));
                    None
                }
                _ => continue,
            };
            let xml = pkg.read(&c.part)?.ok_or_else(bad)?;
            parts.insert(c.part.clone(), refreshed(&xml, new_ref.as_deref())?);
        }
        Ok((parts, warnings))
    }

    /// 数据源（表加范围、认得出的名称）的表头和打开时比：用着的字段名没了就拒绝（Excel 刷新时它会从透视表里
    /// 掉出去，`0015`）；别的变了交 `true`（缓存要刷新）。
    fn heads_moved(&self, c: &CacheFollow, after: &str, book: &Workbook) -> Result<bool, Fail> {
        let place = match (&c.source, &c.now) {
            (Source::Range { .. }, Some((now, _))) => sheet_area(now, &book.sheets),
            (
                Source::Name {
                    name, at: Some(_), ..
                },
                _,
            ) => defined_name(after, name)?
                .first()
                .and_then(|f| sheet_area(f, &book.sheets)),
            _ => return Ok(false),
        };
        let Some((i, a)) = place else {
            return Ok(false);
        };
        let low =
            |v: &[String]| -> Vec<String> { v.iter().map(|h| h.trim().to_lowercase()).collect() };
        let (was, now) = (low(&c.heads), low(&book.heads_of(i, a)));
        for u in &c.used {
            let k = u.trim().to_lowercase();
            if was.contains(&k) && !now.contains(&k) {
                return Err(Fail::Reject(format!(
                    "透视表「{}」用着的字段「{u}」在数据源的表头里没了（表头改了或那一列删了）：Excel 刷新时它会从透视表里掉出去，先删了透视表或在 Excel 里改",
                    c.names.join("」「")
                )));
            }
        }
        Ok(was != now)
    }
}

/// 只有一行的范围（`表!A1:E1`）。
fn header_only(formula: &str) -> bool {
    formula
        .rsplit_once('!')
        .map_or(formula, |(_, r)| r)
        .replace('$', "")
        .split_once(':')
        .and_then(|(a, b)| Some((parse_addr(a)?, parse_addr(b)?)))
        .is_some_and(|((_, r1), (_, r2))| r1 == r2)
}

/// 缓存定义设成打开时刷新；`new_ref` 给了就换 `worksheetSource ref`。
pub(super) fn refreshed(xml: &str, new_ref: Option<&str>) -> Result<String, Fail> {
    let root = parse(xml).ok_or_else(bad)?;
    let mut p = Patches::default();
    let tag = root.tag(xml);
    p.put(
        root.start,
        root.start + tag.len(),
        crate::table::objects::with_attr(tag, "refreshOnLoad", Some("1")),
    );
    if let Some(r) = new_ref {
        let w = root
            .path(&["cacheSource", "worksheetSource"])
            .ok_or_else(bad)?;
        let tag = w.tag(xml);
        p.put(
            w.start,
            w.start + tag.len(),
            crate::table::objects::with_attr(tag, "ref", Some(r)),
        );
    }
    Ok(p.apply(xml).ok_or_else(bad)?)
}

/// 工作簿里叫 `name` 的定义的名称的公式（几张表各有一个同名的时都交）。
pub(super) fn defined_name(workbook: &str, name: &str) -> Result<Vec<String>, String> {
    let mut r = Reader::from_str(workbook);
    let mut out = vec![];
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if e.local_name().as_ref() == "definedName" => {
                let hit = attr(&e, "name").is_some_and(|n| n.eq_ignore_ascii_case(name));
                let end = e.to_end().into_owned();
                let span = r.read_to_end(end.name()).map_err(|_| bad())?;
                if hit {
                    out.push(unescape_raw(
                        &workbook[span.start as usize..span.end as usize],
                    ));
                }
            }
            Ok(Event::Eof) => return Ok(out),
            Err(_) => return Err(bad()),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_only_ranges() {
        assert!(header_only("流水!$A$1:$E$1"));
        assert!(!header_only("'流 水'!A1:E2"));
        assert!(!header_only("流水!A1"));
    }

    #[test]
    fn refreshed_sets_the_flag_and_the_range() {
        let xml = r#"<pivotCacheDefinition xmlns="m" r:id="rId1"><cacheSource type="worksheet"><worksheetSource ref="A1:E13" sheet="流水"/></cacheSource></pivotCacheDefinition>"#;
        let out = refreshed(xml, Some("A1:E14")).unwrap();
        assert!(out.contains(r#"refreshOnLoad="1""#), "{out}");
        assert!(out.contains(r#"ref="A1:E14""#), "{out}");
        let again = refreshed(&out, None).unwrap();
        assert_eq!(again.matches("refreshOnLoad").count(), 1);
    }
}
