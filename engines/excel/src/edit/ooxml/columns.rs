//! 表格对象里增删列、改列名（`docs/design.md` §8.6）：规划好以后、写出之前排一遍（`table_columns`）：表格里加的列定下列名，
//! 表头格子写成列名（文字）；删的列被结构化引用、透视表用着的拒绝；改表头格子的算出新列名。写完以后
//! （`follow_renames`）把 `tableColumn` 的名字和整份的结构化引用跟着改名。列名的规矩在 `crate::table::names`，
//! 结构化引用的认法、改写在 `crate::structured`。
use super::*;
use crate::structured::{self, Spot, SpotKind};
use crate::table::names::SameText;
use crate::table::names::{HeaderCell, column_names};

/// 一处改列名：(表格名, 旧列名, 新列名, 出自 `ops` 里的第几个)。
pub(super) type Rename = (String, String, String, usize);

/// 一句提醒或拒绝，和它出自 `ops` 里的第几个（说不清的是 `None`）。
pub(super) type Said = (Option<usize>, String);

/// 规划完的一批 `ops` 里碰到表格对象列的：定列名、改写表头格子、查删列。交回改列名的清单、提醒；
/// 不行的交 `Err`（几句原因）。
pub(super) fn table_columns(
    book: &mut Workbook,
    ops: &mut [Op],
    bytes: &[u8],
    open: &Open<'_>,
) -> Result<(Vec<Rename>, Vec<Said>), Vec<Said>> {
    let mut renames: Vec<Rename> = vec![];
    let mut warnings: Vec<Said> = vec![];
    let mut rejected: Vec<Said> = vec![];
    // 每个表格对象（部件）这一刻的列名，跟着这一批的改名、加列变
    let mut names: HashMap<String, Vec<String>> = book
        .tables
        .iter()
        .map(|t| {
            let cols = t
                .now
                .columns
                .iter()
                .map(|c| crate::xml::ooxml_unescape(&c.name))
                .collect();
            (t.part.clone(), cols)
        })
        .collect();
    let pivots = || -> Vec<crate::table::pivot::PivotUse> {
        Package::open(bytes, open.limits.max_part)
            .ok()
            .and_then(|p| crate::table::pivot::pivots(&p, open.cancel).ok())
            .unwrap_or_default()
    };
    // 表格对象上的切片器：(表格 id, 列 id)
    let slicers: Vec<(u32, u32)> = if book.tables.is_empty() {
        vec![]
    } else {
        Package::open(bytes, open.limits.max_part)
            .ok()
            .map(|p| crate::tables::table_slicers(&p.names, &|n| p.read(n).ok().flatten()))
            .unwrap_or_default()
    };
    let mut pivot_list: Option<Vec<crate::table::pivot::PivotUse>> = None;
    let mut pivot_use = |table: &str, field: &str| -> Option<String> {
        let list = pivot_list.get_or_insert_with(&pivots);
        list.iter()
            .find(|p| p.source_name.as_deref().is_some_and(|s| s.same_text(table)) && p.uses(field))
            .map(|p| p.name.clone())
    };
    // 改表头格子 = 改列名
    for (n, op) in ops.iter_mut().enumerate() {
        let Op::Cell { sheet, cell, value } = op else {
            continue;
        };
        let (Ok(i), Some((col, row))) = (book.sheet_index(sheet), parse_addr(cell)) else {
            continue;
        };
        let Some(t) = book.tables.iter().find(|t| {
            let a = t.now.area;
            t.sheet == i
                && t.now.header > 0
                && row == a.first_row
                && (a.first_col..=a.last_col).contains(&col)
        }) else {
            continue;
        };
        let k = (col - t.now.area.first_col) as usize;
        let list = names.get_mut(&t.part).expect("每个表格都有");
        let old = list[k].clone();
        let others: Vec<String> = list
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != k)
            .map(|(_, n)| n.clone())
            .collect();
        let named = match column_names(&[given(value)], &others) {
            Ok(n) => n[0].0.clone(),
            Err(why) => {
                rejected.push((Some(n), format!("{cell}：{why}")));
                continue;
            }
        };
        let asked = given_text(value);
        *value = format!("'{named}");
        if named == old {
            continue;
        }
        if has_slicer(&slicers, t, k) {
            rejected.push((
                Some(n),
                format!(
                    "{cell} 是表格对象「{}」的列名「{old}」，这一列上有切片器：先在 Excel 里删掉切片器再改",
                    t.now.name
                ),
            ));
            continue;
        }
        if let Some(p) = pivot_use(&t.now.name, &old) {
            rejected.push((
                Some(n),
                format!(
                    "{cell} 是表格对象「{}」的列名「{old}」，透视表「{p}」用着这个字段：改了名 Excel 刷新时它会从透视表里掉出去，先删了透视表再改",
                    t.now.name
                ),
            ));
            continue;
        }
        if asked.is_empty() {
            warnings.push((
                Some(n),
                format!(
                    "{cell} 是表格对象「{}」的表头，空着不行，写成了「{named}」",
                    t.now.name
                ),
            ));
        } else if named != asked {
            warnings.push((
                Some(n),
                format!(
                    "{cell} 和表格对象「{}」的别的列重名，写成了「{named}」",
                    t.now.name
                ),
            ));
        }
        list[k] = named.clone();
        renames.push((t.now.name.clone(), old, named, n));
    }
    // 表格里加的列
    let mut table_cols: HashMap<(String, u32), Vec<String>> = HashMap::new();
    for (n, op) in ops.iter_mut().enumerate() {
        let Op::AddCols {
            sheet,
            after,
            from_row,
            cols,
        } = op
        else {
            continue;
        };
        let Ok(i) = book.sheet_index(sheet) else {
            continue;
        };
        for t in book
            .tables
            .iter()
            .filter(|t| t.sheet == i && t.now.kind == "worksheet")
        {
            let a = t.now.area;
            if !(a.first_col <= *after && *after <= a.last_col) {
                continue;
            }
            let header = (t.now.header > 0).then_some(a.first_row);
            let cells: Vec<HeaderCell> = cols
                .iter()
                .map(|c| match header {
                    Some(r) if r >= *from_row => c
                        .get((r - *from_row) as usize)
                        .map_or(HeaderCell::Empty, |v| given(v)),
                    _ => HeaderCell::Empty,
                })
                .collect();
            let list = names.get_mut(&t.part).expect("每个表格都有");
            let fresh = match column_names(&cells, list) {
                Ok(n) => n,
                Err(why) => {
                    rejected.push((
                        Some(n),
                        format!("表「{sheet}」加在表格对象「{}」里的列：{why}", t.now.name),
                    ));
                    continue;
                }
            };
            if let Some(r) = header {
                // 表头格子写成列名（文字）；新列从表头下面才开始的，往上补到表头那一行
                if *from_row > r {
                    for c in cols.iter_mut() {
                        let mut v = vec![String::new(); (*from_row - r) as usize];
                        v.append(c);
                        *c = v;
                    }
                    *from_row = r;
                }
                for (c, (n, _)) in cols.iter_mut().zip(&fresh) {
                    let at = (r - *from_row) as usize;
                    if c.len() <= at {
                        c.resize(at + 1, String::new());
                    }
                    c[at] = format!("'{n}");
                }
            }
            let new: Vec<String> = fresh.iter().map(|(n, _)| n.clone()).collect();
            let at = (*after + 1 - a.first_col) as usize;
            list.splice(at..at, new.iter().cloned());
            let shown = new.iter().map(|n| format!("「{n}」")).collect::<String>();
            warnings.push((
                Some(n),
                match new.len() {
                    1 => format!("表格对象「{}」加了一列{shown}", t.now.name),
                    m => format!("表格对象「{}」加了 {m} 列{shown}", t.now.name),
                },
            ));
            for ((name, rewrite), c) in fresh.iter().zip(&cells) {
                if *rewrite && matches!(c, HeaderCell::Text(_)) {
                    warnings.push((
                        Some(n),
                        format!(
                            "新列和表格对象「{}」的别的列重名，列名写成了「{name}」",
                            t.now.name
                        ),
                    ));
                }
            }
            table_cols.insert((t.part.clone(), *after), new);
        }
    }
    // 表格里删的列
    let mut gone: HashMap<usize, Vec<u32>> = HashMap::new();
    for op in ops.iter() {
        if let Op::DeleteCol { sheet, col } = op
            && let Ok(i) = book.sheet_index(sheet)
        {
            gone.entry(i).or_default().push(*col);
        }
    }
    let mut hits: Vec<(&Table, Vec<(u32, String)>)> = vec![];
    for t in &book.tables {
        let a = t.now.area;
        let cols: Vec<(u32, String)> = gone
            .get(&t.sheet)
            .into_iter()
            .flatten()
            .filter(|c| (a.first_col..=a.last_col).contains(*c))
            .map(|c| {
                (
                    *c,
                    crate::xml::ooxml_unescape(&t.now.columns[(c - a.first_col) as usize].name),
                )
            })
            .collect();
        if cols.is_empty() {
            continue;
        }
        if cols.len() >= t.now.columns.len() {
            rejected.push((
                None,
                format!(
                    "这一批删光了表格对象「{}」（{}）的列：要整个去掉用 excel_table 的 delete_tables",
                    t.now.name, t.now.area
                ),
            ));
            continue;
        }
        hits.push((t, cols));
    }
    if !hits.is_empty() {
        match used_columns(book, &hits, bytes, open) {
            Ok(lines) => rejected.extend(lines.into_iter().map(|l| (None, l))),
            Err(e) => rejected.push((None, e.to_string())),
        }
        for (t, cols) in &hits {
            for (c, name) in cols {
                if has_slicer(&slicers, t, (c - t.now.area.first_col) as usize) {
                    rejected.push((
                        None,
                        format!(
                            "表格对象「{}」的列「{name}」上有切片器，不能删：先在 Excel 里删掉切片器",
                            t.now.name
                        ),
                    ));
                }
                if let Some(p) = pivot_use(&t.now.name, name) {
                    rejected.push((
                        None,
                        format!(
                            "表格对象「{}」的列「{name}」是透视表「{p}」用着的字段，不能删：先删了透视表",
                            t.now.name
                        ),
                    ));
                }
                warnings.push((
                    None,
                    format!("表格对象「{}」删了一列「{name}」", t.now.name),
                ));
            }
        }
    }
    if !rejected.is_empty() {
        return Err(rejected);
    }
    // 删的列上有筛选条件：条件跟着去掉，它藏起来的行放出来（整张表格的数据行都放）
    let mut unhide: Vec<(usize, u32, u32)> = vec![];
    for (t, cols) in &hits {
        let filtered = crate::table::objects::filter_columns(&t.xml);
        let a = t.now.area;
        if cols
            .iter()
            .any(|(c, _)| filtered.contains(&(c - a.first_col)))
        {
            unhide.push((
                t.sheet,
                a.first_row + t.now.header,
                a.last_row - t.now.totals,
            ));
            warnings.push((
                None,
                format!(
                    "表格对象「{}」删掉的列上有筛选条件，条件去掉了，表格里藏起来的行都显示出来；别的列的筛选条件留着，要的话在 Excel 里重新应用筛选",
                    t.now.name
                ),
            ));
        }
    }
    for (i, r1, r2) in unhide {
        for row in book.sheets[i]
            .rows
            .iter_mut()
            .filter(|r| (r1..=r2).contains(&r.r))
        {
            row.attrs = without_keys(&row.attrs, &["hidden"]);
        }
    }
    book.table_cols = table_cols;
    Ok((renames, warnings))
}

/// 表格对象 `t` 的第 `k` 列（从 0 数）上有切片器吗。
fn has_slicer(slicers: &[(u32, u32)], t: &Table, k: usize) -> bool {
    let table = crate::xml::patch::parse(&t.xml).and_then(|r| r.attr("id")?.parse::<u32>().ok());
    let column = crate::table::objects::column_xmls(&t.xml)
        .and_then(|c| crate::table::objects::column_id(c.get(k)?));
    matches!((table, column), (Some(a), Some(b)) if slicers.contains(&(a, b)))
}

/// 要写进表头的一格：`'` 开头的去掉 `'`，空的算没给，公式拒绝。列名照写的字（数、日期也照写的字）。
fn given(value: &str) -> HeaderCell {
    let v = value.trim();
    let v = v.strip_prefix('\'').unwrap_or(v);
    if v.is_empty() {
        HeaderCell::Empty
    } else if value.trim().starts_with('=') {
        HeaderCell::Bad("表头写的是公式，列名要是字".into())
    } else {
        HeaderCell::Text(v.to_string())
    }
}

fn given_text(value: &str) -> String {
    let v = value.trim();
    v.strip_prefix('\'').unwrap_or(v).to_string()
}

/// 要删的列被哪些结构化引用点名用到（格子、条件格式、数据验证、别的表格的计算列、图表、定义的名称）：
/// 每个表格的每列一句，列出前三处。删掉的那几列自己格子里的公式不算。
fn used_columns(
    book: &Workbook,
    hits: &[(&Table, Vec<(u32, String)>)],
    bytes: &[u8],
    open: &Open<'_>,
) -> crate::Result<Vec<String>> {
    let pkg = Package::open(bytes, open.limits.max_part)?;
    let mut found_per: Vec<Vec<Vec<String>>> =
        hits.iter().map(|(_, c)| vec![vec![]; c.len()]).collect();
    let sheet_name = |t: &Table| book.sheets[t.sheet].name.clone();
    structured::sweep(
        &pkg,
        &HashMap::new(),
        open.cancel,
        &mut |spot: &Spot, formula: &str| {
            for (h, (t, cols)) in hits.iter().enumerate() {
                let name = &t.now.name;
                if spot.kind == SpotKind::Table
                    && spot.own.as_deref().is_some_and(|o| o.same_text(name))
                {
                    continue; // 自己的计算列、汇总行在下面按列查
                }
                let here = spot
                    .sheet
                    .as_deref()
                    .is_some_and(|s| s.same_text(&sheet_name(t)));
                let at = spot.cell.as_deref().and_then(parse_addr);
                // 自己计算列里照计算列公式写的格子，和计算列算一处（下面按列查）
                let a = t.now.area;
                let calc_cell = spot.kind == SpotKind::Cell
                    && here
                    && at.is_some_and(|(c, r)| {
                        (a.first_col..=a.last_col).contains(&c)
                            && (a.first_row..=a.last_row).contains(&r)
                            && t.now.columns[(c - a.first_col) as usize].formula.as_deref()
                                == Some(formula)
                    });
                if calc_cell {
                    continue;
                }
                for (k, (col, cname)) in cols.iter().enumerate() {
                    let a = t.now.area;
                    let inside_gone = spot.kind == SpotKind::Cell
                        && here
                        && at.is_some_and(|(c, r)| {
                            c == *col && (a.first_row..=a.last_row).contains(&r)
                        });
                    if !inside_gone
                        && structured::uses_column(formula, name, spot.own.as_deref(), cname)
                    {
                        found_per[h][k].push(format!("{} ={formula}", spot.label()));
                    }
                }
            }
            None
        },
    )?;
    let mut out = vec![];
    for (h, (t, cols)) in hits.iter().enumerate() {
        let gone: Vec<&String> = cols.iter().map(|(_, n)| n).collect();
        for (k, (_, cname)) in cols.iter().enumerate() {
            let mut lines = vec![];
            // 自己的计算列（没删的那几列）在前
            for c in &t.now.columns {
                let n = crate::xml::ooxml_unescape(&c.name);
                if gone.contains(&&n) {
                    continue;
                }
                if let Some(f) = &c.formula
                    && structured::uses_column(f, &t.now.name, Some(&t.now.name), cname)
                {
                    lines.push(format!("表格对象「{}」的计算列「{n}」 ={f}", t.now.name));
                }
            }
            lines.extend(found_per[h][k].iter().cloned());
            if lines.is_empty() {
                continue;
            }
            let more = if lines.len() > 3 {
                format!(" 等 {} 处", lines.len())
            } else {
                String::new()
            };
            lines.truncate(3);
            out.push(format!(
                "表格对象「{}」的列「{cname}」被公式用着，不能删：{}{more}。先改掉这些公式",
                t.now.name,
                lines.join("；")
            ));
        }
    }
    Ok(out)
}

/// 跟着改列名改写的公式：每处一行（`lines`），和它的 item（`op`、`index` 由 `edit_book` 填）、出自第几个改名。
pub(super) struct Swept {
    pub(super) found: Vec<(usize, crate::edit::Item)>,
    pub(super) lines: Vec<String>,
}

/// 改完列名的新包、改写的公式、提醒。
type Followed = (Vec<u8>, Swept, Vec<String>);

/// 写完以后跟着改列名：`tableColumn` 的名字，整份的结构化引用。交回新包和预览的几行（改写了哪些公式）、提醒。
pub(super) fn follow_renames(
    data: &[u8],
    renames: &[Rename],
    max_part: u64,
    cancel: Option<&Cancel>,
) -> Result<Followed, Fail> {
    let pkg = Package::open(data, max_part)?;
    let mut extra: HashMap<String, String> = HashMap::new();
    let parts: Vec<String> = pkg
        .graph()?
        .kinds()
        .into_iter()
        .filter(|(_, k)| k == "table")
        .map(|(p, _)| p)
        .collect();
    for (table, old, new, _) in renames {
        for part in &parts {
            let Some(xml) = extra
                .get(part)
                .cloned()
                .map(Some)
                .unwrap_or(pkg.read(part)?)
            else {
                continue;
            };
            let Some(t) = crate::tables::parse_table(&xml) else {
                continue;
            };
            if !t.name.same_text(table) {
                continue;
            }
            let mut cols = crate::table::objects::column_xmls(&xml).ok_or_else(bad)?;
            let Some(k) = t
                .columns
                .iter()
                .position(|c| crate::xml::ooxml_unescape(&c.name) == *old)
            else {
                continue;
            };
            cols[k] =
                crate::table::objects::column_with(&cols[k], &[("name", Some(ooxml_escape(new)))]);
            let xml = crate::table::objects::with_columns(&xml, &cols).ok_or_else(bad)?;
            extra.insert(part.clone(), xml);
        }
    }
    let mut warnings = vec![];
    // 以改了列名的表格对象为数据源的透视缓存：打开时刷新（用着的字段改名在规划时就拒了）
    let caches: Vec<String> = pkg
        .graph()?
        .kinds()
        .into_iter()
        .filter(|(_, k)| k == "pivotCacheDefinition")
        .map(|(p, _)| p)
        .collect();
    for part in caches {
        let Some(xml) = pkg.read(&part)? else {
            continue;
        };
        let source = crate::xml::patch::parse(&xml).and_then(|r| {
            r.path(&["cacheSource", "worksheetSource"])
                .and_then(|w| w.attr("name").map(str::to_string))
        });
        let Some(source) = source else { continue };
        if let Some((table, ..)) = renames.iter().find(|(t, ..)| t.same_text(&source)) {
            extra.insert(part, refreshed(&xml, None)?);
            let w = format!("以表格对象「{table}」为数据源的透视表改了列名，Excel 打开时刷新");
            if !warnings.contains(&w) {
                warnings.push(w);
            }
        }
    }
    // 每处改写出自第几个改名（和 `swept.lines` 一一对应）
    let mut who = vec![];
    let swept = structured::sweep(&pkg, &extra, cancel, &mut |spot: &Spot, formula: &str| {
        let mut f = formula.to_string();
        let mut first = None;
        for (n, (table, old, new, _)) in renames.iter().enumerate() {
            if let Some(g) = structured::rename_column(&f, table, spot.own.as_deref(), old, new) {
                f = g;
                first.get_or_insert(n);
            }
            if structured::in_strings(&f, table) {
                let w = format!(
                    "{} 的字符串里写着 {table}[…]，没改：列「{old}」改名成了「{new}」，要的话自己改",
                    spot.label()
                );
                if !warnings.contains(&w) {
                    warnings.push(w);
                }
            }
        }
        if f == formula {
            return None;
        }
        who.push(first.unwrap_or(0));
        Some(f)
    })?;
    let followed = Swept {
        found: who.into_iter().zip(swept.items).collect(),
        lines: swept.lines,
    };
    let mut job = Repack::default();
    job.replaced.extend(extra);
    job.replaced.extend(swept.parts);
    Ok((repack(data, job, cancel)?, followed, warnings))
}
