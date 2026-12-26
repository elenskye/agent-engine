//! `excel_table` 的独立核对（表格对象部分）：自己读新旧两份的表格部件（`verify/tables.rs` 的读法）、格子
//! （calamine）、定义的名称、透视缓存的数据源，照请求自己算每个表格该是什么样、每条公式改完该是什么，和新文件比。
//! 不调用写入器（`crate::table` 的 `apply`、`objects`、`names`、`pivot`，`crate::structured`）。

use super::pivots::{Expect, Tab, check_table};
use super::pkg::{Zip, rewritten_parts_sound};
use super::structured::{self as vs, Shape};
use super::tables::{Part, Tables, decoded, has_plain_refs};
use super::{Contents, Workbook, check_contents, normalized, worksheet};
use super::{fail, same};
use crate::addr::{Area, col_number};
use crate::error::{Error, Result};
use crate::table::{TableRequest, Total};
use calamine::{Data, Reader as _};
use std::collections::HashMap;
use std::io::Cursor;

/// 汇总行一格该是什么。
#[derive(Debug, Clone, PartialEq)]
enum TotalWant {
    /// 照旧（属性和格子都不变）。
    Keep,
    None,
    Label(String),
    /// `totalsRowFunction` 的写法和 SUBTOTAL 的代码。
    Func(String, u32),
}

/// 一个表格对象该有的样子。
#[derive(Debug, Clone)]
struct Want {
    sheet: String,
    name: String,
    area: (u32, u32, u32, u32),
    header: bool,
    totals: bool,
    /// 列名；新起的（照表头格子）是 `None`，到新文件里对着规矩查。
    columns: Vec<Option<String>>,
    /// 新起的列在旧文件表头格子里是什么（查规矩用）。
    header_was: Vec<Option<Data>>,
    style: Option<String>,
    totals_cells: Vec<TotalWant>,
    /// 汇总行整行清空（关汇总行）：(行, 首列, 末列)。
    cleared: Option<(u32, u32, u32)>,
    /// 旧部件（新建的没有）。
    old: Option<Part>,
    /// 表头格子要写成列名（新建、改范围）。
    header_cells: bool,
    /// 扩进来的新行：(从, 到)。
    fill: Option<(u32, u32)>,
}

fn sum_code(f: &str) -> Option<(&'static str, u32)> {
    Some(match f.trim().to_lowercase().as_str() {
        "" | "sum" => ("sum", 109),
        "average" => ("average", 101),
        "count" => ("count", 103),
        "count_numbers" => ("countNums", 102),
        "max" => ("max", 104),
        "min" => ("min", 105),
        "std_dev" => ("stdDev", 107),
        "var" => ("var", 110),
        _ => return None,
    })
}

fn range_of(text: &str) -> Option<(u32, u32, u32, u32)> {
    let a = Area::parse(&text.trim().to_ascii_uppercase().replace('$', ""))?;
    Some((a.first_col, a.first_row, a.last_col, a.last_row))
}

fn area_of(t: (u32, u32, u32, u32)) -> Area {
    Area {
        first_col: t.0,
        first_row: t.1,
        last_col: t.2,
        last_row: t.3,
    }
}

/// 两块格子有没有重叠。
fn meets(a: Area, b: Area) -> bool {
    a.first_col <= b.last_col
        && b.first_col <= a.last_col
        && a.first_row <= b.last_row
        && b.first_row <= a.last_row
}

/// 汇总里的「列名或列字母」→ 第几列。
fn col_index(names: &[Option<String>], first: u32, want: &str) -> Option<usize> {
    let w = want.trim();
    if let Some(k) = names
        .iter()
        .position(|n| n.as_deref().is_some_and(|n| same(n, w)))
    {
        return Some(k);
    }
    let c = col_number(&w.to_ascii_uppercase())
        .filter(|_| w.chars().all(|c| c.is_ascii_alphabetic()))?;
    let k = c.checked_sub(first)? as usize;
    (k < names.len()).then_some(k)
}

fn total_want(t: &Total) -> Option<TotalWant> {
    Some(match (&t.label, &t.function) {
        (Some(l), _) => TotalWant::Label(l.clone()),
        (None, f) => match f.as_deref().unwrap_or("sum").trim() {
            "none" => TotalWant::None,
            x => {
                let (n, c) = sum_code(x)?;
                TotalWant::Func(n.into(), c)
            }
        },
    })
}

/// 把 `formula` 照删掉的表格（换普通引用）和改名改一遍。`#This Row` 换不了交 `None`。
fn rewritten(
    formula: &str,
    here: (Option<&str>, Option<u32>, Option<&str>),
    gone: &[(Part, String, Vec<String>)],
    renames: &[(String, String)],
) -> Option<String> {
    let mut f = formula.to_string();
    for (p, sheet, cols) in gone {
        let shape = Shape {
            name: &p.name,
            sheet,
            area: area_of(p.area),
            header: p.header > 0,
            totals: p.totals > 0,
            columns: cols,
        };
        f = vs::plain(&f, &shape, here)?;
    }
    for (old, new) in renames {
        f = vs::renamed_table(&f, old, new);
    }
    Some(f)
}

/// `excel_table` 写出的新文件和请求对得上吗：表格对象在这里，透视表交 `verify/pivots.rs`。
pub fn table(
    before: &[u8],
    after: &[u8],
    req: &TableRequest,
    open: &crate::Open<'_>,
) -> Result<()> {
    let max = open.limits.max_part;
    let cancel = open.cancel;
    rewritten_parts_sound(before, after, max)?;
    let pivots = Expect::of(before, req, max)?;
    let old = Tables::read(before, max)?;
    let new = Tables::read(after, max)?;
    let mut original = Workbook::new(Cursor::new(before)).map_err(|_| Error::VerifyFailed)?;
    let mut output = Workbook::new(Cursor::new(after)).map_err(|_| Error::VerifyFailed)?;
    // 表照旧，只多出放新透视表的新表
    let kept: Vec<_> = output
        .sheets_metadata()
        .iter()
        .filter(|s| !pivots.new_sheets.contains(&s.name))
        .cloned()
        .collect();
    let added = output.sheets_metadata().len() - kept.len();
    if original.sheets_metadata() != kept.as_slice() || added != pivots.new_sheets.len() {
        return fail();
    }
    let sheet_names: Vec<String> = original.sheet_names().to_vec();
    let actual_sheet = |low: &str| {
        sheet_names
            .iter()
            .find(|n| n.to_lowercase() == low)
            .cloned()
    };
    let defined: Vec<(String, String)> = original.defined_names().to_vec();
    let mut cells: HashMap<String, Contents> = HashMap::new();
    let read = |book: &mut Workbook<'_>, name: &str| worksheet(book, name, cancel);
    // 图表页没有格子（calamine 读不了），当空表
    let charts: Vec<String> = original
        .sheets_metadata()
        .iter()
        .filter(|s| s.typ != calamine::SheetType::WorkSheet)
        .map(|s| s.name.clone())
        .collect();
    for n in &sheet_names {
        let c = if charts.contains(n) {
            Contents::default()
        } else {
            read(&mut original, n)?
        };
        cells.insert(n.to_lowercase(), c);
    }

    // 照请求算
    let mut list: Vec<Want> = old
        .0
        .iter()
        .map(|(s, p)| Want {
            sheet: s.clone(),
            name: p.name.clone(),
            area: p.area,
            header: p.header > 0,
            totals: p.totals > 0,
            columns: p.columns.iter().map(|c| Some(decoded(c))).collect(),
            header_was: vec![None; p.columns.len()],
            style: p.style.clone(),
            totals_cells: vec![TotalWant::Keep; p.columns.len()],
            cleared: None,
            old: Some(p.clone()),
            header_cells: false,
            fill: None,
        })
        .collect();
    let mut retired: Vec<String> = vec![];
    let mut gone: Vec<(Part, String, Vec<String>)> = vec![];
    let mut renames: Vec<(String, String)> = vec![];
    let find = |list: &[Want], n: &str| {
        list.iter().position(|w| {
            same(&w.name, n.trim()) || w.old.as_ref().is_some_and(|p| same(&p.attr_name, n.trim()))
        })
    };
    for name in &req.delete_tables {
        let Some(i) = find(&list, name) else {
            return fail();
        };
        let w = list.remove(i);
        let p = w.old.ok_or(Error::VerifyFailed)?;
        let sheet = actual_sheet(&w.sheet).ok_or(Error::VerifyFailed)?;
        let cols = p.columns.iter().map(|c| decoded(c)).collect();
        retired.push(p.name.clone());
        gone.push((p, sheet, cols));
    }
    for e in &req.edit_tables {
        let Some(i) = find(&list, &e.table) else {
            return fail();
        };
        let w = &mut list[i];
        let first_row = w.area.1;
        if let Some(text) = &e.range {
            let r = range_of(text).ok_or(Error::VerifyFailed)?;
            let mut cols = vec![];
            let mut was = vec![];
            let mut tw = vec![];
            for c in r.0..=r.2 {
                if (w.area.0..=w.area.2).contains(&c) {
                    let k = (c - w.area.0) as usize;
                    cols.push(w.columns[k].clone());
                    was.push(None);
                    tw.push(w.totals_cells[k].clone());
                } else {
                    cols.push(None);
                    was.push(cells[&w.sheet].get(&(first_row, c)).map(|x| x.0.clone()));
                    tw.push(TotalWant::Keep);
                }
            }
            if r.3 > w.area.3 && !w.totals {
                w.fill = Some((w.area.3 + 1, r.3));
            }
            w.columns = cols;
            w.header_was = was;
            w.totals_cells = tw;
            w.area = r;
            w.header_cells = w.header;
        }
        if let Some(to) = &e.to
            && to.trim() != w.name
        {
            renames.push((w.name.clone(), to.trim().to_string()));
            retired.push(w.name.clone());
            w.name = to.trim().to_string();
        }
        if let Some(s) = &e.style {
            w.style = (!s.trim().is_empty()).then(|| s.trim().to_string());
        }
        let want_totals = e.totals_row.unwrap_or(w.totals || e.totals.is_some());
        let given = e.totals.as_deref().unwrap_or_default();
        if want_totals && !w.totals {
            let plan = default_totals(w, given, &cells[&w.sheet])?;
            w.totals_cells = plan;
            w.area.3 += 1;
            w.totals = true;
        } else if !want_totals && w.totals {
            w.cleared = Some((w.area.3, w.area.0, w.area.2));
            w.area.3 -= 1;
            w.totals = false;
            w.totals_cells = vec![TotalWant::None; w.columns.len()];
        } else if w.totals {
            for t in given {
                let k = col_index(&w.columns, w.area.0, &t.column).ok_or(Error::VerifyFailed)?;
                w.totals_cells[k] = total_want(t).ok_or(Error::VerifyFailed)?;
            }
        }
    }
    for a in &req.add_tables {
        let sheet_low = if a.sheet.trim().is_empty() {
            if sheet_names.len() == 1 {
                sheet_names[0].to_lowercase()
            } else {
                // 只有一张工作表时可以不写；calamine 的清单含图表页，按工作表数
                let work: Vec<&String> = original
                    .sheets_metadata()
                    .iter()
                    .filter(|s| s.typ == calamine::SheetType::WorkSheet)
                    .map(|s| &s.name)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .collect();
                if work.len() != 1 {
                    return fail();
                }
                work[0].to_lowercase()
            }
        } else {
            a.sheet.trim().to_lowercase()
        };
        let mut r = range_of(&a.range).ok_or(Error::VerifyFailed)?;
        if a.header && r.1 == r.3 {
            r.3 += 1;
        }
        let name = match &a.name {
            Some(n) if !n.trim().is_empty() => n.trim().to_string(),
            _ => (1..)
                .map(|n| format!("表{n}"))
                .find(|n| {
                    !list.iter().any(|w| same(&w.name, n))
                        && !retired.iter().any(|x| same(x, n))
                        && !defined.iter().any(|(d, _)| same(d, n))
                })
                .unwrap_or_default(),
        };
        let n = (r.2 - r.0 + 1) as usize;
        let was: Vec<Option<Data>> = (r.0..=r.2)
            .map(|c| {
                if a.header {
                    cells[&sheet_low].get(&(r.1, c)).map(|x| x.0.clone())
                } else {
                    None
                }
            })
            .collect();
        let columns: Vec<Option<String>> = if a.header {
            vec![None; n]
        } else {
            (1..=n).map(|k| Some(format!("列{k}"))).collect()
        };
        let mut w = Want {
            sheet: sheet_low.clone(),
            name,
            area: r,
            header: a.header,
            totals: false,
            columns,
            header_was: was,
            style: (!a.style.trim().is_empty()).then(|| a.style.trim().to_string()),
            totals_cells: vec![TotalWant::None; n],
            cleared: None,
            old: None,
            header_cells: a.header,
            fill: None,
        };
        if a.totals_row || !a.totals.is_empty() {
            w.totals_cells = default_totals(&w, &a.totals, &cells[&sheet_low])?;
            w.area.3 += 1;
            w.totals = true;
        }
        list.push(w);
    }

    // 表格部件对上；同一张表上的表格对象两两不重叠
    if new.0.len() != list.len() {
        return fail();
    }
    for (k, (s, p)) in new.0.iter().enumerate() {
        let a = area_of(p.area);
        if new.0[k + 1..]
            .iter()
            .any(|(s2, q)| s2 == s && meets(area_of(q.area), a))
        {
            return fail();
        }
    }
    let mut ids = vec![];
    for (sheet, p) in &new.0 {
        if ids.contains(&p.id) {
            return fail();
        }
        ids.push(p.id);
        let mut cids = p.col_ids.clone();
        cids.sort_unstable();
        cids.dedup();
        if cids.len() != p.col_ids.len()
            || defined.iter().any(|(d, _)| same(d, &p.name))
            || new.0.iter().filter(|(_, q)| same(&q.name, &p.name)).count() != 1
        {
            return fail();
        }
        let Some(w) = list.iter_mut().find(|w| same(&w.name, &p.name)) else {
            return fail();
        };
        // `name` 属性：没改名的照旧，改了名、新建的和公式里的名字一样
        let attr_ok = match &w.old {
            Some(o) if o.name == p.name => p.attr_name == o.attr_name,
            _ => p.attr_name == p.name,
        };
        if !attr_ok {
            return fail();
        }
        if &w.sheet != sheet
            || w.area != p.area
            || w.header != (p.header > 0)
            || w.totals != (p.totals > 0)
            || w.style != p.style
        {
            return fail();
        }
        let names: Vec<String> = p.columns.iter().map(|c| decoded(c)).collect();
        if names.len() != w.columns.len() {
            return fail();
        }
        for (k, n) in names.iter().enumerate() {
            match &w.columns[k] {
                Some(x) if x != n => return fail(),
                Some(_) => {}
                None => {
                    if !name_follows(n, w.header_was[k].as_ref(), &names[..k]) {
                        return fail();
                    }
                }
            }
        }
        w.columns = names.into_iter().map(Some).collect();
        // 筛选范围
        let filter = p
            .inner
            .iter()
            .find(|(k, _)| k == "autoFilter")
            .map(|(_, a)| *a);
        // 原来没有筛选（表头上不显示筛选按钮）的照旧没有
        let had_filter = w
            .old
            .as_ref()
            .is_none_or(|o| o.inner.iter().any(|(k, _)| k == "autoFilter"));
        let want_filter = (w.header && had_filter)
            .then(|| (w.area.0, w.area.1, w.area.2, w.area.3 - w.totals as u32));
        if filter != want_filter {
            return fail();
        }
        // 汇总行的属性
        for (k, t) in w.totals_cells.iter().enumerate() {
            let (l, f) = (&p.totals_label[k], &p.totals_func[k]);
            let ok = match t {
                TotalWant::Keep => match &w.old {
                    Some(o) => {
                        let ok_k = (w.area.0 + k as u32)
                            .checked_sub(o.area.0)
                            .map(|x| x as usize);
                        match ok_k.filter(|x| *x < o.columns.len()) {
                            Some(j) => o.totals_label[j] == *l && o.totals_func[j] == *f,
                            None => l.is_none() && f.is_none(),
                        }
                    }
                    None => l.is_none() && f.is_none(),
                },
                TotalWant::None => l.is_none() && f.is_none(),
                TotalWant::Label(x) => l.as_deref() == Some(x.as_str()) && f.is_none(),
                TotalWant::Func(x, _) => f.as_deref() == Some(x.as_str()) && l.is_none(),
            };
            if !ok {
                return fail();
            }
        }
        // 计算列：照删表格、改名改过
        if let Some(o) = &w.old {
            let own = Some(o.name.as_str());
            let want: Option<Vec<(String, String, bool)>> = o
                .formulas
                .iter()
                .map(|(k, f, arr)| {
                    let f2 = rewritten(f, (None, None, own), &gone, &renames)?;
                    Some((o.columns[*k].clone(), normalized(&f2), *arr))
                })
                .collect();
            let want = want.ok_or(Error::VerifyFailed)?;
            let got: Vec<(String, String, bool)> = p
                .formulas
                .iter()
                .map(|(k, f, arr)| (p.columns[*k].clone(), normalized(f), *arr))
                .collect();
            let mut want = want;
            want.retain(|(c, _, _)| p.columns.contains(c));
            if want != got {
                return fail();
            }
        } else if !p.formulas.is_empty() {
            return fail();
        }
    }
    wiring(after, max)?;

    // 格子
    for n in &sheet_names {
        let low = n.to_lowercase();
        let mut expected = Contents::default();
        for ((row, col), (v, f)) in &cells[&low] {
            // 删掉的透视表清掉的格子
            if pivots
                .cleared
                .iter()
                .any(|(s, a)| *s == low && a.contains(*col, *row))
            {
                continue;
            }
            let own = old
                .0
                .iter()
                .find(|(s, p)| {
                    *s == low
                        && (p.area.0..=p.area.2).contains(col)
                        && (p.area.1..=p.area.3).contains(row)
                })
                .map(|(_, p)| p.name.clone());
            let f = match f {
                Some(f) => Some(
                    rewritten(f, (Some(n), Some(*row), own.as_deref()), &gone, &renames)
                        .ok_or(Error::VerifyFailed)?,
                ),
                None => None,
            };
            expected.insert((*row, *col), (v.clone(), f));
        }
        for w in list.iter().filter(|w| w.sheet == low) {
            let names: Vec<String> = w
                .columns
                .iter()
                .map(|c| c.clone().unwrap_or_default())
                .collect();
            if w.header_cells {
                for (k, name) in names.iter().enumerate() {
                    let at = (w.area.1, w.area.0 + k as u32);
                    expected.insert(at, (Data::String(name.clone()), None));
                }
            }
            if let Some((r1, r2)) = w.fill
                && let Some(o) = &w.old
            {
                for (k, f, arr) in &o.formulas {
                    let c = o.area.0 + *k as u32;
                    if *arr || has_plain_refs(f) || !(w.area.0..=w.area.2).contains(&c) {
                        continue;
                    }
                    // 新行的计算列公式也照删表格、改名改过
                    for r in r1..=r2 {
                        let f = rewritten(f, (Some(n), Some(r), Some(&o.name)), &gone, &renames)
                            .ok_or(Error::VerifyFailed)?;
                        expected.entry((r, c)).or_insert((Data::Empty, Some(f)));
                    }
                }
            }
            if let Some((r, c1, c2)) = w.cleared {
                for c in c1..=c2 {
                    expected.remove(&(r, c));
                }
            }
            if w.totals {
                let r = w.area.3;
                for (k, t) in w.totals_cells.iter().enumerate() {
                    let at = (r, w.area.0 + k as u32);
                    match t {
                        TotalWant::Keep => {}
                        TotalWant::None => {
                            if w.old.as_ref().is_some_and(|o| o.totals > 0) {
                                expected.remove(&at);
                            }
                        }
                        TotalWant::Label(l) => {
                            expected.insert(at, (Data::String(l.clone()), None));
                        }
                        TotalWant::Func(_, code) => {
                            let f = format!(
                                "SUBTOTAL({code},{}[{}])",
                                w.name,
                                vs::written(&names[k], false)
                            );
                            expected.insert(at, (Data::Empty, Some(f)));
                        }
                    }
                }
            }
        }
        expected.retain(|_, (v, f)| !(matches!(v, Data::Empty) && f.is_none()));
        let got = if charts.contains(n) {
            Contents::default()
        } else {
            read(&mut output, n)?
        };
        check_contents(expected, got)?;
    }

    // 定义的名称
    let want_names: Option<Vec<(String, String)>> = defined
        .iter()
        .map(|(n, f)| {
            Some((
                n.clone(),
                normalized(&rewritten(f, (None, None, None), &gone, &renames)?),
            ))
        })
        .collect();
    let got_names: Vec<(String, String)> = output
        .defined_names()
        .iter()
        .map(|(n, f)| (n.clone(), normalized(f)))
        .collect();
    if want_names.ok_or(Error::VerifyFailed)? != got_names {
        return fail();
    }

    // 放新透视表的新表是空的
    for n in &pivots.new_sheets {
        if !read(&mut output, n)?.is_empty() {
            return fail();
        }
    }
    // 数据区（不含表头、汇总行）变了的表格对象：以它为数据源的缓存要打开时刷新
    let moved: Vec<String> = list
        .iter()
        .filter_map(|w| {
            let o = w.old.as_ref()?;
            let was = (o.area.0, o.area.1 + o.header, o.area.2, o.area.3 - o.totals);
            let now = (
                w.area.0,
                w.area.1 + w.header as u32,
                w.area.2,
                w.area.3 - w.totals as u32,
            );
            (was != now).then(|| o.name.clone())
        })
        .collect();
    caches_match(
        before,
        after,
        max,
        (&gone, &renames, &moved),
        &pivots.resourced(),
        &pivots.copies(&super::pivots::found(&Zip::open(after, max)?)?)?,
    )?;
    // calamine 读不到的公式：条件格式、数据验证、扩展里的 xm:f、图表、汇总行公式
    let loose: Vec<String> = req
        .edit_tables
        .iter()
        .filter(|e| e.totals_row.is_some() || e.totals.is_some() || e.range.is_some())
        .map(|e| e.table.trim().to_string())
        .collect();
    sides_match(before, after, max, &gone, &renames, &loose, cancel)?;
    // 删掉的表格对象：整份里不再有点它的引用
    let dead: Vec<String> = gone.iter().map(|(p, _, _)| p.name.clone()).collect();
    if !dead.is_empty() {
        no_mentions(after, max, &dead, cancel)?;
    }
    let tabs: Vec<Tab> = list
        .iter()
        .map(|w| Tab {
            sheet: w.sheet.clone(),
            name: w.name.clone(),
            area: area_of(w.area),
            header: w.header,
            totals: w.totals,
            columns: w
                .columns
                .iter()
                .map(|c| c.clone().unwrap_or_default())
                .collect(),
        })
        .collect();
    check_table(before, after, req, open, &tabs, &pivots)
}

/// 汇总行每列该是什么：给了 `totals` 只算给了的；没给照 Excel（第一列「汇总」，最后一列全是数就求和、不然计数）。
fn default_totals(w: &Want, given: &[Total], cells: &Contents) -> Result<Vec<TotalWant>> {
    let n = w.columns.len();
    let mut out = vec![TotalWant::None; n];
    if given.is_empty() {
        let col = w.area.2;
        let first = w.area.1 + w.header as u32;
        let numbers = (first..=w.area.3).all(|r| {
            matches!(
                cells.get(&(r, col)).map(|x| &x.0),
                None | Some(Data::Empty | Data::Float(_) | Data::Int(_))
            )
        });
        out[n - 1] = if numbers {
            TotalWant::Func("sum".into(), 109)
        } else {
            TotalWant::Func("count".into(), 103)
        };
        if n > 1 {
            out[0] = TotalWant::Label("汇总".into());
        }
        return Ok(out);
    }
    for t in given {
        // 新起的列名这时还不知道：按列名找不到时按列字母找，再找不到就看新文件（由比较兜底）
        let k = match col_index(&w.columns, w.area.0, &t.column) {
            Some(k) => k,
            None => w
                .header_was
                .iter()
                .position(|x| matches!(x, Some(Data::String(s)) if same(s, &t.column)))
                .ok_or(Error::VerifyFailed)?,
        };
        out[k] = total_want(t).ok_or(Error::VerifyFailed)?;
    }
    Ok(out)
}

/// 新起的列名合不合规矩（对着原来的表头格子）：文字照原样或加数字；空的是「列N」；数、日期写成了字。
fn name_follows(name: &str, was: Option<&Data>, left: &[String]) -> bool {
    if name.is_empty() || left.iter().any(|l| same(l, name)) {
        return false;
    }
    match was {
        Some(Data::String(s)) if !s.is_empty() => {
            name == s || (name.starts_with(s.as_str()) && name[s.len()..].parse::<u32>().is_ok())
        }
        None | Some(Data::Empty) => name
            .strip_prefix("列")
            .is_some_and(|k| k.parse::<u32>().is_ok()),
        Some(Data::Error(_)) => false,
        Some(_) => true,
    }
}

/// 工作表 `sheetData` 以外（条件格式的 `formula`、`cfvo`，数据验证的 `formula1/2`，扩展里的 `xm:f`）或图表里
/// （`c:f`）的公式，照文件里的先后。
fn side_formulas(xml: &str, chart: bool) -> Result<Vec<String>> {
    use quick_xml::Reader;
    use quick_xml::events::Event;
    let mut out = vec![];
    let mut r = Reader::from_str(xml);
    r.config_mut().check_end_names = false;
    loop {
        let event = r.read_event().map_err(|_| Error::VerifyFailed)?;
        let (e, empty) = match &event {
            Event::Start(e) => (e.clone(), false),
            Event::Empty(e) => (e.clone(), true),
            Event::Eof => break,
            _ => continue,
        };
        let local = e.local_name().as_ref().to_string();
        // 格子另比；跟着透视表的条件格式交 `verify/pivots.rs`
        let pivot_cf = local == "conditionalFormatting"
            && matches!(crate::xml::attr(&e, "pivot").as_deref(), Some("1" | "true"));
        if !chart && (local == "sheetData" || pivot_cf) {
            if !empty {
                r.read_to_end(e.to_end().name())
                    .map_err(|_| Error::VerifyFailed)?;
            }
            continue;
        }
        let texty = if chart {
            local == "f"
        } else {
            matches!(local.as_str(), "f" | "formula" | "formula1" | "formula2")
        };
        if texty {
            if empty {
                out.push(String::new());
                continue;
            }
            let span = r
                .read_to_end(e.to_end().name())
                .map_err(|_| Error::VerifyFailed)?;
            let raw = &xml[span.start as usize..span.end as usize];
            if raw.contains('<') {
                out.extend(side_formulas(raw, chart)?);
            } else {
                out.push(crate::xml::unescape_raw(raw));
            }
            continue;
        }
        if !chart && local == "cfvo" && crate::xml::attr(&e, "type").as_deref() == Some("formula") {
            out.extend(crate::xml::attr(&e, "val"));
        }
        // 超链接的位置（写法同公式，结构化引用跟着改名、删表格）
        if !chart && local == "hyperlink" {
            out.extend(crate::xml::attr(&e, "location"));
        }
    }
    Ok(out)
}

/// 表格部件根上公式里用的名字（`displayName`，没有时 `name`）。
fn table_name(xml: &str) -> Option<String> {
    use quick_xml::Reader;
    use quick_xml::events::Event;
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event().ok()? {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "table" => {
                return crate::xml::attr(&e, "displayName")
                    .or_else(|| crate::xml::attr(&e, "name"));
            }
            Event::Eof => return None,
            _ => {}
        }
    }
}

/// 表格部件里每列的汇总行公式：(列名, 公式)。
fn totals_formulas(xml: &str) -> Result<Vec<(String, String)>> {
    use quick_xml::Reader;
    use quick_xml::events::Event;
    let mut out = vec![];
    let mut col = String::new();
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event().map_err(|_| Error::VerifyFailed)? {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "tableColumn" => {
                col = decoded(&crate::xml::attr(&e, "name").unwrap_or_default());
            }
            Event::Start(e) if e.local_name().as_ref() == "totalsRowFormula" => {
                let span = r
                    .read_to_end(e.to_end().name())
                    .map_err(|_| Error::VerifyFailed)?;
                let raw = &xml[span.start as usize..span.end as usize];
                out.push((col.clone(), crate::xml::unescape_raw(raw)));
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(out)
}

/// 两份都有的工作表、图表、表格部件里 calamine 读不到的公式：原来的照删表格、改名改过以后和新的一样。
/// 表格的汇总行公式按列名比；`loose` 里的表格（改了范围、汇总行）可以少掉汇总行公式。
fn sides_match(
    before: &[u8],
    after: &[u8],
    max: u64,
    gone: &[(Part, String, Vec<String>)],
    renames: &[(String, String)],
    loose: &[String],
    cancel: Option<&crate::Cancel>,
) -> Result<()> {
    use super::names::{Part as Kind, parts};
    let old = Zip::open(before, max)?;
    let new = Zip::open(after, max)?;
    let names: Vec<String> = old.sheets()?.into_iter().map(|(n, _)| n).collect();
    for (path, kind, at) in parts(&old)? {
        if let Some(c) = cancel {
            c.check()?;
        }
        let (Some(a), Some(b)) = (old.text(&path)?, new.text(&path)?) else {
            continue;
        };
        let sheet = at.and_then(|i| names.get(i)).map(String::as_str);
        match kind {
            Kind::Sheet | Kind::Chart => {
                let chart = kind == Kind::Chart;
                let want: Option<Vec<String>> = side_formulas(&a, chart)?
                    .iter()
                    .map(|f| {
                        rewritten(f, (sheet, None, None), gone, renames).map(|f| normalized(&f))
                    })
                    .collect();
                let got: Vec<String> = side_formulas(&b, chart)?
                    .iter()
                    .map(|f| normalized(f))
                    .collect();
                if want.ok_or(Error::VerifyFailed)? != got {
                    return fail();
                }
            }
            Kind::Table => {
                let Some(own) = table_name(&a) else {
                    return fail();
                };
                let was = totals_formulas(&a)?;
                let now = totals_formulas(&b)?;
                for (col, f) in &now {
                    let Some((_, f0)) = was.iter().find(|(c, _)| c == col) else {
                        return fail();
                    };
                    let w = rewritten(f0, (sheet, None, Some(&own)), gone, renames)
                        .ok_or(Error::VerifyFailed)?;
                    if normalized(&w) != normalized(f) {
                        return fail();
                    }
                }
                let may_drop = loose.iter().any(|n| same(n, &own));
                if !may_drop && was.iter().any(|(c, _)| !now.iter().any(|(d, _)| d == c)) {
                    return fail();
                }
            }
            Kind::Pivot => {}
        }
    }
    Ok(())
}

/// 整份里点着 `dead`（删掉的表格对象）的公式：格子、条件格式、数据验证、图表、表格部件、定义的名称、透视缓存的
/// 数据源。有就核对不过。
fn no_mentions(
    after: &[u8],
    max: u64,
    dead: &[String],
    cancel: Option<&crate::Cancel>,
) -> Result<()> {
    use quick_xml::Reader;
    use quick_xml::events::Event;
    let zip = Zip::open(after, max)?;
    for n in &zip.names {
        let low = n.to_lowercase();
        // customXml 里是别的程序存的数据（常是 UTF-16），没有公式
        if !low.ends_with(".xml")
            || low.starts_with("customxml/")
            || low.contains("sharedstrings")
            || low.contains("pivotcacherecords")
            || low.starts_with("docprops/")
        {
            continue;
        }
        if let Some(c) = cancel {
            c.check()?;
        }
        let Some(xml) = zip.text(n)? else { continue };
        let mut r = Reader::from_str(&xml);
        r.config_mut().check_end_names = false;
        let mut found: Vec<String> = vec![];
        loop {
            let event = r.read_event().map_err(|_| Error::VerifyFailed)?;
            let e = match &event {
                Event::Start(e) | Event::Empty(e) => e.clone(),
                Event::Eof => break,
                _ => continue,
            };
            let local = e.local_name().as_ref().to_string();
            match local.as_str() {
                "f"
                | "formula"
                | "formula1"
                | "formula2"
                | "calculatedColumnFormula"
                | "totalsRowFormula"
                | "definedName"
                    if matches!(event, Event::Start(_)) =>
                {
                    let span = r
                        .read_to_end(e.to_end().name())
                        .map_err(|_| Error::VerifyFailed)?;
                    let raw = &xml[span.start as usize..span.end as usize];
                    if raw.contains('<') {
                        // `<x14:formula1><xm:f>…`：里面的字
                        let text: String = raw
                            .split('<')
                            .filter_map(|p| p.split_once('>').map(|x| x.1))
                            .collect::<Vec<_>>()
                            .join(" ");
                        found.push(crate::xml::unescape_raw(&text));
                    } else {
                        found.push(crate::xml::unescape_raw(raw));
                    }
                }
                "cfvo" => found.extend(crate::xml::attr(&e, "val")),
                "worksheetSource" => found.extend(crate::xml::attr(&e, "name")),
                "hyperlink" => found.extend(crate::xml::attr(&e, "location")),
                _ => {}
            }
        }
        if found
            .iter()
            .any(|f| dead.iter().any(|d| vs::mentions(f, d)))
        {
            return fail();
        }
    }
    Ok(())
}

/// 表、关系、`tableParts`、内容类型一一对上，没有没人指着的表格部件。
fn wiring(after: &[u8], max: u64) -> Result<()> {
    let zip = Zip::open(after, max)?;
    let types = zip
        .text("[Content_Types].xml")?
        .ok_or(Error::VerifyFailed)?;
    let mut pointed: Vec<String> = vec![];
    for (_, sheet) in zip.sheets()? {
        let Some(sheet) = sheet else { continue };
        if sheet.kind != "worksheet" {
            continue;
        }
        let rels: Vec<_> = zip
            .rels(&sheet.target)?
            .into_iter()
            .filter(|r| r.kind == "table")
            .collect();
        let xml = zip.text(&sheet.target)?.ok_or(Error::VerifyFailed)?;
        let (count, ids) = table_parts(&xml).ok_or(Error::VerifyFailed)?;
        if rels.is_empty() {
            if count.is_some() || !ids.is_empty() {
                return fail();
            }
            continue;
        }
        if count != Some(ids.len() as u32) || ids.len() != rels.len() {
            return fail();
        }
        for r in &rels {
            if !ids.contains(&r.id) {
                return fail();
            }
            if !types.contains(&format!("PartName=\"/{}\"", r.target)) {
                return fail();
            }
            pointed.push(r.target.to_lowercase());
        }
    }
    for n in &zip.names {
        let low = n.to_lowercase();
        if low.starts_with("xl/tables/")
            && low.ends_with(".xml")
            && !low.contains("_rels")
            && !pointed.contains(&low)
        {
            return fail();
        }
    }
    Ok(())
}

/// 表 XML 里的 `tableParts`：(count, 每个 `tablePart` 的关系号)。
fn table_parts(xml: &str) -> Option<(Option<u32>, Vec<String>)> {
    use quick_xml::Reader;
    use quick_xml::events::Event;
    let mut r = Reader::from_str(xml);
    let mut count = None;
    let mut ids = vec![];
    loop {
        match r.read_event().ok()? {
            Event::Start(e) | Event::Empty(e) => match e.local_name().as_ref() {
                "tableParts" => {
                    count = Some(
                        crate::xml::attr(&e, "count")
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(u32::MAX),
                    );
                }
                "tablePart" => ids.push(crate::xml::attr(&e, "id")?),
                _ => {}
            },
            Event::Eof => return Some((count, ids)),
            _ => {}
        }
    }
}

/// 删掉的表格对象、改名的（旧名, 新名）、数据区变了的。
type TableChanges<'a> = (
    &'a [(Part, String, Vec<String>)],
    &'a [(String, String)],
    &'a [String],
);

/// 透视缓存的数据源：删掉的表格改成表名加范围，改名的跟着改，别的不变。`resourced` 是请求换了数据源的缓存
/// （`verify/pivot_edit.rs` 查）。
fn caches_match(
    before: &[u8],
    after: &[u8],
    max: u64,
    (gone, renames, moved): TableChanges<'_>,
    resourced: &[String],
    copies: &[(String, String)],
) -> Result<()> {
    let (a, b) = (Zip::open(before, max)?, Zip::open(after, max)?);
    // (name, ref, sheet)
    type Source = (Option<String>, Option<String>, Option<String>);
    let source = |zip: &Zip<'_>, n: &str| -> Result<Option<Source>> {
        let Some(x) = zip.text(n)? else {
            return Ok(None);
        };
        let mut r = quick_xml::Reader::from_str(&x);
        loop {
            match r.read_event() {
                Ok(quick_xml::events::Event::Start(e) | quick_xml::events::Event::Empty(e))
                    if e.local_name().as_ref() == "worksheetSource" =>
                {
                    let g = |k| crate::xml::attr(&e, k);
                    return Ok(Some((g("name"), g("ref"), g("sheet"))));
                }
                Ok(quick_xml::events::Event::Eof) | Err(_) => return Ok(None),
                _ => {}
            }
        }
    };
    // 拆出的副本也从原文件推导。原缓存可能已被同批另一张透视表换了源。
    let kept = a
        .names
        .iter()
        .filter(|n| {
            let low = n.to_lowercase();
            low.contains("pivotcachedefinition")
                && !low.contains("_rels")
                && !resourced.iter().any(|r| same(r, n))
                && b.name(n).is_some()
        })
        .map(|n| (n, n));
    for (n, target) in kept.chain(copies.iter().map(|(n, t)| (n, t))) {
        let old = source(&a, n)?;
        let got = source(&b, target)?;
        let Some(old) = old else {
            if got.is_some() {
                return fail();
            }
            continue;
        };
        let got = got.ok_or(Error::VerifyFailed)?;
        let mut want = old.clone();
        if let Some(name) = &old.0 {
            if let Some((p, sheet, _)) = gone.iter().find(|(p, _, _)| same(&p.name, name)) {
                let data = Area {
                    first_col: p.area.0,
                    first_row: p.area.1,
                    last_col: p.area.2,
                    last_row: p.area.3 - p.totals,
                };
                want = (None, Some(data.to_string()), Some(sheet.clone()));
            } else if let Some((_, new)) = renames.iter().find(|(o, _)| same(o, name)) {
                want = (Some(new.clone()), old.1.clone(), old.2.clone());
            }
        }
        if want != got {
            return fail();
        }
        let refreshed = b.text(target)?.is_some_and(|x| {
            x.contains("refreshOnLoad=\"1\"") || x.contains("refreshOnLoad=\"true\"")
        });
        if let Some(name) = &old.0
            && moved.iter().any(|m| same(m, name))
            && !refreshed
        {
            return fail();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_column_names_are_checked_against_the_header() {
        let text = |s: &str| Some(Data::String(s.into()));
        assert!(name_follows("金额", text("金额").as_ref(), &[]));
        assert!(name_follows(
            "金额2",
            text("金额").as_ref(),
            &["金额".into()]
        ));
        assert!(!name_follows(
            "金额",
            text("金额").as_ref(),
            &["金额".into()]
        ));
        assert!(name_follows("列3", None, &[]));
        assert!(!name_follows("x", None, &[]));
        assert!(name_follows("2024", Some(&Data::Float(2024.0)), &[]));
    }
}
