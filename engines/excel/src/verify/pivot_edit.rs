//! `excel_table` 的 `edit_pivots` 的独立核对：拿改之前的定义和请求，按字段名（不按写入器的字段号）自己算出改完该是
//! 什么样，和新文件里的定义、缓存逐样比。没点名的样式、布局、手动格式、扩展要原样；去掉的格式、筛选条件必须真的点着
//! 去掉了的字段或值。规矩见 `docs/design.md` §8.6。不调写入器。

use super::charts::N;
use super::pivots::{Scoped, Src, Tab, column, counted, item_is, real_day, split_ref, text_of, xs};
use super::{Contents, fail, req, same};
use crate::addr::Area;
use crate::error::{Error, Result};
use crate::table::{EditPivot, PivotValue};
use crate::xml::ooxml_unescape;
use calamine::Data;
use std::collections::HashMap;

/// 「数值」在 `reference field` 里的写法。
const DATA_REF: i64 = 4_294_967_294;

const SUBTOTALS: [(&str, &str); 11] = [
    ("sumSubtotal", "sum"),
    ("countASubtotal", "countA"),
    ("avgSubtotal", "avg"),
    ("maxSubtotal", "max"),
    ("minSubtotal", "min"),
    ("productSubtotal", "product"),
    ("countSubtotal", "count"),
    ("stdDevSubtotal", "stdDev"),
    ("stdDevPSubtotal", "stdDevP"),
    ("varSubtotal", "var"),
    ("varPSubtotal", "varP"),
];

/// 只改名字的不算：格子不清、缓存不动。
pub(super) fn reshaped(e: &EditPivot) -> bool {
    e.source.is_some()
        || e.rows.is_some()
        || e.columns.is_some()
        || e.values.is_some()
        || e.filters.is_some()
        || e.grand_totals.is_some()
        || e.sort.is_some()
}

fn int(n: &N, key: &str) -> Option<i64> {
    n.attr(key).and_then(|v| v.parse().ok())
}

fn yes(n: &N, key: &str) -> Option<bool> {
    n.attr(key).map(|v| matches!(v, "1" | "true"))
}

fn kids<'a>(n: &'a N, list: &str) -> Vec<&'a N> {
    n.get(list)
        .map(|l| l.kids.iter().collect())
        .unwrap_or_default()
}

/// 两个元素一样，`but` 里的属性不比。
fn alike(a: &N, b: &N, but: &[&str]) -> bool {
    attrs_but(a, but) == attrs_but(b, but)
        && a.tag == b.tag
        && a.text.trim() == b.text.trim()
        && a.kids.len() == b.kids.len()
        && a.kids.iter().zip(&b.kids).all(|(x, y)| alike(x, y, &[]))
}

fn attrs_but<'a>(n: &'a N, but: &[&str]) -> Vec<(&'a str, &'a str)> {
    let mut v: Vec<(&str, &str)> = n
        .attrs
        .iter()
        .filter(|(k, _)| !but.contains(&k.as_str()))
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    v.sort_unstable();
    v
}

/// 一份定义加它的缓存。
struct Def<'a> {
    pt: &'a N,
    cache: Vec<&'a N>,
    names: Vec<String>,
    fields: Vec<&'a N>,
    rows: Vec<i64>,
    cols: Vec<i64>,
    pages: Vec<&'a N>,
    data: Vec<&'a N>,
}

impl<'a> Def<'a> {
    fn of(pt: &'a N, cache: &'a N) -> Result<Def<'a>> {
        for list in [
            "pivotFields",
            "rowFields",
            "colFields",
            "pageFields",
            "dataFields",
            "formats",
            "chartFormats",
            "filters",
        ] {
            if pt
                .get(list)
                .is_some_and(|l| !counted(l) || l.kids.is_empty())
            {
                return fail();
            }
        }
        if cache.get("cacheFields").is_none_or(|l| !counted(l)) {
            return fail();
        }
        let list = kids(cache, "cacheFields");
        let d = Def {
            pt,
            names: list
                .iter()
                .map(|f| ooxml_unescape(f.attr("name").unwrap_or_default()))
                .collect(),
            cache: list,
            fields: kids(pt, "pivotFields"),
            rows: xs(pt, "rowFields"),
            cols: xs(pt, "colFields"),
            pages: kids(pt, "pageFields"),
            data: kids(pt, "dataFields"),
        };
        if d.fields.len() != d.cache.len() {
            return fail();
        }
        Ok(d)
    }

    fn at(&self, name: &str) -> Option<usize> {
        self.names.iter().position(|n| same(n, name.trim()))
    }

    fn name(&self, i: i64) -> Option<&str> {
        self.names.get(usize::try_from(i).ok()?).map(String::as_str)
    }

    /// 轴上的字段名，「数值」不算。
    fn axis(&self, list: &[i64]) -> Result<Vec<String>> {
        list.iter()
            .filter(|x| **x >= 0)
            .map(|x| self.name(*x).map(str::to_string).ok_or(Error::VerifyFailed))
            .collect()
    }

    fn page_names(&self) -> Result<Vec<String>> {
        self.pages
            .iter()
            .map(|p| {
                int(p, "fld")
                    .and_then(|x| self.name(x))
                    .map(str::to_string)
                    .ok_or(Error::VerifyFailed)
            })
            .collect()
    }

    /// 字段 `i` 的项指着的那一串。
    fn shared(&self, i: usize) -> Vec<&'a N> {
        let f = self.cache[i];
        f.at(&["fieldGroup", "groupItems"])
            .or_else(|| f.get("sharedItems"))
            .map(|s| s.kids.iter().collect())
            .unwrap_or_default()
    }

    /// 筛选选中的那个值。
    fn picked(&self, page: &N) -> Result<Option<&'a N>> {
        let Some(at) = int(page, "item") else {
            return Ok(None);
        };
        let f = int(page, "fld").ok_or(Error::VerifyFailed)? as usize;
        let items = kids(self.fields.get(f).ok_or(Error::VerifyFailed)?, "items");
        let x = items
            .get(at as usize)
            .and_then(|i| int(i, "x"))
            .ok_or(Error::VerifyFailed)?;
        self.shared(f)
            .get(x as usize)
            .copied()
            .map(Some)
            .ok_or(Error::VerifyFailed)
    }

    /// 字段在哪条轴的第几个。
    fn place(&self, i: i64) -> Option<(char, usize)> {
        let on = |l: &[i64]| l.iter().position(|x| *x == i);
        on(&self.rows)
            .map(|p| ('r', p))
            .or_else(|| on(&self.cols).map(|p| ('c', p)))
            .or_else(|| {
                self.pages
                    .iter()
                    .position(|p| int(p, "fld") == Some(i))
                    .map(|p| ('p', p))
            })
    }
}

/// 数据源现在的表头。认不出的（`OFFSET`、整行、同名两列）交 `None`：字段照缓存里的。
fn heads(
    ws: &N,
    tabs: &[Tab],
    names: &Scoped,
    cached: &[String],
    cells: &mut dyn FnMut(&str) -> Result<Contents>,
) -> Result<Option<Vec<String>>> {
    let (sheet, area) = match (ws.attr("name"), ws.attr("sheet"), ws.attr("ref")) {
        (Some(n), _, _) => {
            if let Some(t) = tabs.iter().find(|t| same(&t.name, n)) {
                return Ok(Some(t.columns.clone()));
            }
            let hits: Vec<&String> = names
                .iter()
                .filter(|(x, _, _)| same(x, n))
                .map(|(_, _, f)| f)
                .collect();
            let [f] = hits.as_slice() else {
                return Ok(None);
            };
            let Some((s, r)) = split_ref(f) else {
                return Ok(None);
            };
            match req::bounded(&r) {
                Some(a) => (s, a),
                None => return Ok(None),
            }
        }
        (None, Some(s), Some(r)) => match req::Span::parse(r) {
            Some(req::Span::Area(a)) => (s.to_string(), a),
            Some(x @ req::Span::Cols(..)) => (s.to_string(), x.area()),
            _ => return Ok(None),
        },
        _ => return Ok(None),
    };
    let c = match cells(&sheet) {
        Ok(c) => c,
        Err(_) => return Ok(None),
    };
    let mut out: Vec<String> = vec![];
    for (i, col) in (area.first_col..=area.last_col).enumerate() {
        let shown = match c.get(&(area.first_row, col)).map(|x| &x.0) {
            Some(Data::String(s)) if !s.trim().is_empty() => s.clone(),
            // 数、日期的表头：缓存里是照格子格式写的字
            Some(d) if !text_of(d).is_empty() => {
                cached.get(i).cloned().unwrap_or_else(|| text_of(d))
            }
            _ => return fail(),
        };
        if out.iter().any(|x| same(x, &shown)) {
            return Ok(None);
        }
        out.push(shown);
    }
    Ok(Some(out))
}

/// 一处核对要的东西。
pub(super) struct Ask<'a> {
    pub ask: &'a EditPivot,
    /// 改之前、改之后的定义和缓存。
    pub was: (&'a N, &'a N),
    pub now: (&'a N, &'a N),
    /// 请求给了数据源时，照请求读出来的。
    pub src: Option<&'a Src>,
    /// 数据源（没给时按缓存里写的）的那张表，查筛选的值。
    pub tabs: &'a [Tab],
    pub names: &'a Scoped,
    pub styles: &'a HashMap<u32, String>,
    /// 另写了一份缓存。
    pub split: bool,
}

/// 交回这一处改完形状会不会变（变的要查右边、下面空不空）。
pub(super) fn check(x: &Ask<'_>, cells: &mut dyn FnMut(&str) -> Result<Contents>) -> Result<bool> {
    let ask = x.ask;
    let (pa, pb) = (x.was.0, x.now.0);
    // 名字
    let want = ask
        .to
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .unwrap_or(pa.attr("name").unwrap_or_default());
    if pb.attr("name") != Some(want) {
        return fail();
    }
    if !reshaped(ask) {
        return if alike(pa, pb, &["name"]) {
            Ok(false)
        } else {
            fail()
        };
    }
    let a = Def::of(x.was.0, x.was.1)?;
    let b = Def::of(x.now.0, x.now.1)?;

    // 根上的属性、没点名的部分原样；行列的项清掉，由 Excel 重写
    let loose = [
        "name",
        "cacheId",
        "colGrandTotals",
        "rowGrandTotals",
        "dataOnRows",
        "dataPosition",
    ];
    if attrs_but(pa, &loose) != attrs_but(pb, &loose) {
        return fail();
    }
    let own = [
        "location",
        "pivotFields",
        "rowFields",
        "rowItems",
        "colFields",
        "colItems",
        "pageFields",
        "dataFields",
        "formats",
        "conditionalFormats",
        "chartFormats",
        "filters",
    ];
    let rest = |n: &'_ N| -> Vec<N> {
        n.kids
            .iter()
            .filter(|k| !own.contains(&k.tag.as_str()))
            .cloned()
            .collect()
    };
    let (ra, rb) = (rest(pa), rest(pb));
    if ra.len() != rb.len() || !ra.iter().zip(&rb).all(|(p, q)| alike(p, q, &[])) {
        return fail();
    }
    if pb.get("rowItems").is_some() || pb.get("colItems").is_some() {
        return fail();
    }

    // 字段的先后
    let db: Vec<String> = a
        .names
        .iter()
        .zip(&a.cache)
        .filter(|(_, f)| yes(f, "databaseField") != Some(false))
        .map(|(n, _)| n.clone())
        .collect();
    let ws = x
        .now
        .1
        .at(&["cacheSource", "worksheetSource"])
        .ok_or(Error::VerifyFailed)?;
    let current = match x.src {
        Some(s) => Some(s.fields.clone()),
        None => heads(ws, x.tabs, x.names, &db, cells)?,
    };
    let same_heads = current
        .as_ref()
        .is_none_or(|c| c.len() == db.len() && c.iter().zip(&db).all(|(p, q)| same(p, q)));
    let mut want: Vec<String> = match (&current, same_heads) {
        (Some(c), false) => c.clone(),
        _ => a.names.clone(),
    };
    if !same_heads {
        for (n, f) in a.names.iter().zip(&a.cache) {
            if yes(f, "databaseField") != Some(false) {
                continue;
            }
            // 分组的底没了的跟着去掉；计算字段一直在
            let base = f
                .get("fieldGroup")
                .and_then(|g| int(g, "base"))
                .and_then(|i| a.name(i));
            let alive = f.attr("formula").is_some()
                || base.is_some_and(|b| want.iter().any(|w| same(w, b)));
            if alive {
                want.push(n.clone());
            }
        }
    }
    if want.len() != b.names.len() || !want.iter().zip(&b.names).all(|(p, q)| same(p, q)) {
        return fail();
    }
    let now_of = |i: i64| -> Option<i64> { a.name(i).and_then(|n| b.at(n)).map(|i| i as i64) };

    // 行、列、筛选
    let list = |ask: &Option<Vec<String>>, old: Vec<String>| ask.clone().unwrap_or(old);
    let rows = list(&ask.rows, a.axis(&a.rows)?);
    let cols = list(&ask.columns, a.axis(&a.cols)?);
    let pages: Vec<String> = match &ask.filters {
        Some(l) => l.iter().map(|f| f.field.clone()).collect(),
        None => a.page_names()?,
    };
    let equal = |p: &[String], q: &[String]| {
        p.len() == q.len() && p.iter().zip(q).all(|(x, y)| same(x.trim(), y))
    };
    if !equal(&rows, &b.axis(&b.rows)?)
        || !equal(&cols, &b.axis(&b.cols)?)
        || !equal(&pages, &b.page_names()?)
    {
        return fail();
    }

    // 值字段，和「数值」在哪
    let origin = values(x, &a, &b)?;
    let many = b.data.len() >= 2;
    let on_rows = a.rows.contains(&-2);
    let holds = |l: &[i64]| l.iter().filter(|x| **x == -2).count();
    if holds(&b.rows) != (many && on_rows) as usize || holds(&b.cols) != (many && !on_rows) as usize
    {
        return fail();
    }
    if many {
        let (was, now, kept) = if on_rows {
            (&a.rows, &b.rows, ask.rows.is_none())
        } else {
            (&a.cols, &b.cols, ask.columns.is_none())
        };
        let at = |l: &[i64]| l.iter().position(|x| *x == -2);
        let stays = kept && at(was).is_some();
        let spot = if stays { at(was) } else { Some(now.len() - 1) };
        if at(now) != spot
            || (yes(pb, "dataOnRows") == Some(true)) != on_rows
            || pb.attr("dataPosition") != pa.attr("dataPosition").filter(|_| stays)
        {
            return fail();
        }
    }

    // 总计
    let on = |n: &N, k: &str| yes(n, k) != Some(false);
    let totals = match ask.grand_totals.as_deref().map(str::trim) {
        None | Some("") => (on(pa, "colGrandTotals"), on(pa, "rowGrandTotals")),
        Some("both") => (true, true),
        Some("right") => (true, false),
        Some("bottom") => (false, true),
        Some("none") => (false, false),
        _ => return fail(),
    };
    if (on(pb, "colGrandTotals"), on(pb, "rowGrandTotals")) != totals {
        return fail();
    }

    // 逐个字段
    let mut reset: Vec<i64> = vec![];
    for i in 0..b.names.len() {
        if field(x, &a, &b, i, &origin, cells)? {
            reset.push(i as i64);
        }
    }
    // 筛选选的值
    for p in &b.pages {
        let i = int(p, "fld").ok_or(Error::VerifyFailed)?;
        let name = b.name(i).ok_or(Error::VerifyFailed)?;
        let was = a.pages.iter().find(|q| {
            int(q, "fld")
                .and_then(|x| a.name(x))
                .is_some_and(|n| same(n, name))
        });
        let said = ask
            .filters
            .iter()
            .flatten()
            .find(|f| same(f.field.trim(), name))
            .and_then(|f| f.value.as_deref())
            .map(str::trim);
        let got = b.picked(p)?;
        let ok = match said {
            Some("") => got.is_none(),
            Some(v) => got.is_some_and(|n| item_is(n, v)),
            None => match was {
                Some(q) => match (a.picked(q)?, got) {
                    (Some(m), Some(n)) => m.tag == n.tag && m.attr("v") == n.attr("v"),
                    (None, None) => true,
                    _ => false,
                },
                None => got.is_none(),
            },
        };
        let bare = match was {
            Some(q) => attrs_but(q, &["fld", "item"]) == attrs_but(p, &["fld", "item"]),
            None => attrs_but(p, &["fld", "item"]) == [("hier", "-1")],
        };
        if !ok || !bare {
            return fail();
        }
    }

    // 点着字段的格式、筛选条件：能换算的都在、照原来的先后，换算不了的去掉了
    let back = |j: i64| -> Option<i64> {
        origin
            .iter()
            .position(|o| *o == usize::try_from(j).ok())
            .map(|i| i as i64)
    };
    let refer = |i: i64, on_axis: bool| -> Option<i64> {
        let n = now_of(i)?;
        let here = b.place(n)?;
        (!reset.contains(&n) && (!on_axis || a.place(i) == Some(here))).then_some(n)
    };
    for group in ["formats", "conditionalFormats", "chartFormats"] {
        let old = kids(pa, group);
        let want: Vec<N> = old
            .iter()
            .filter_map(|n| renumber(n, &refer, &back))
            .collect();
        let got = kids(pb, group);
        if want.len() != got.len()
            || !want.iter().zip(&got).all(|(p, q)| alike(p, q, &[]))
            || (group == "conditionalFormats" && want.len() != old.len())
        {
            return fail();
        }
    }
    let mut want: Vec<N> = vec![];
    for f in kids(pa, "filters") {
        let at = int(f, "fld").and_then(now_of);
        let Some(i) = at.filter(|i| b.rows.contains(i) || b.cols.contains(i)) else {
            continue;
        };
        let mut n = f.clone();
        put(&mut n, "fld", i);
        if let Some(m) = int(f, "iMeasureFld") {
            let Some(m) = back(m) else { continue };
            put(&mut n, "iMeasureFld", m);
        }
        if f.attr("mpFld").is_none() {
            want.push(n);
        }
    }
    let got = kids(pb, "filters");
    if want.len() != got.len() || !want.iter().zip(&got).all(|(p, q)| alike(p, q, &[])) {
        return fail();
    }

    // 位置
    let axes_same = a.rows == b.rows && a.cols == b.cols;
    let shape = a.data.len() != b.data.len()
        || !axes_same
        || a.pages.len() != b.pages.len()
        || x.src.is_some()
        || ask
            .grand_totals
            .as_deref()
            .is_some_and(|g| !g.trim().is_empty())
        || ask.filters.iter().flatten().any(|f| f.value.is_some())
        || !same_heads;
    place(&a, &b, axes_same)?;
    cache(x, &a, &b)?;
    Ok(shape)
}

fn put(n: &mut N, key: &str, v: i64) {
    if let Some(x) = n.attrs.iter_mut().find(|(k, _)| k == key) {
        x.1 = v.to_string();
    }
}

/// 一段里的字段号、值字段号换成新的；点着去掉了的交 `None`。
fn renumber(
    n: &N,
    field: &dyn Fn(i64, bool) -> Option<i64>,
    measure: &dyn Fn(i64) -> Option<i64>,
) -> Option<N> {
    let mut out = n.clone();
    let real = |v: &i64| *v >= 0 && *v != DATA_REF;
    let at = int(n, "field");
    let mut values = false;
    if n.tag == "pivotArea" || n.tag == "reference" {
        if let Some(i) = at.filter(real) {
            let on_axis = n.tag == "pivotArea" && n.attr("axis").is_some();
            put(&mut out, "field", field(i, on_axis)?);
        } else {
            values = n.tag == "reference" && at.is_some();
        }
    }
    out.kids = n
        .kids
        .iter()
        .map(|k| {
            if values && k.tag == "x" {
                let mut k = k.clone();
                let v = int(&k, "v").and_then(measure)?;
                put(&mut k, "v", v);
                Some(k)
            } else {
                renumber(k, field, measure)
            }
        })
        .collect::<Option<Vec<N>>>()?;
    Some(out)
}

/// 主体左上角、筛选几行、数据从哪起。
fn place(a: &Def<'_>, b: &Def<'_>, axes_same: bool) -> Result<()> {
    let (la, lb) = (
        a.pt.get("location").ok_or(Error::VerifyFailed)?,
        b.pt.get("location").ok_or(Error::VerifyFailed)?,
    );
    let area = |n: &N| n.attr("ref").and_then(req::area).ok_or(Error::VerifyFailed);
    let (old, new) = (area(la)?, area(lb)?);
    if new.first_col != old.first_col
        || (new.last_col, new.last_row) != (new.first_col, new.first_row)
    {
        return fail();
    }
    let n = b.pages.len() as u32;
    let mut free = vec!["ref"];
    if a.pages.len() == b.pages.len() {
        if new.first_row != old.first_row {
            return fail();
        }
    } else {
        let count = |k: &str| int(lb, k).unwrap_or(0) as u32;
        if count("rowPageCount") != n || count("colPageCount") != (n > 0) as u32 {
            return fail();
        }
        let was = int(la, "rowPageCount").unwrap_or(0) as u32;
        let top = if was > 0 {
            old.first_row.saturating_sub(was + 1).max(1)
        } else {
            old.first_row
        };
        // 主体不动（上面放得下筛选），或者从原来的顶往下推
        let stays = new.first_row == old.first_row && (n == 0 || old.first_row > n + 1);
        if !stays && new.first_row != top + n + 1 {
            return fail();
        }
        free.extend(["rowPageCount", "colPageCount"]);
    }
    if !axes_same {
        let flat = |x: &i64| {
            *x >= 0
                && b.fields.get(*x as usize).is_some_and(|f| {
                    yes(f, "compact") == Some(false) || yes(f, "outline") == Some(false)
                })
        };
        let labels = match b.rows.split_last() {
            None => 0,
            Some((_, outer)) => 1 + outer.iter().filter(|x| flat(x)).count(),
        };
        if int(lb, "firstHeaderRow") != Some(1)
            || int(lb, "firstDataRow") != Some(b.cols.len() as i64 + 1)
            || int(lb, "firstDataCol") != Some(labels as i64)
        {
            return fail();
        }
        free.extend(["firstHeaderRow", "firstDataRow", "firstDataCol"]);
    }
    if !alike(la, lb, &free) {
        return fail();
    }
    Ok(())
}

/// 缓存：打开时刷新、数据源、别的原样；字段的共享项在 `field` 里查。
fn cache(x: &Ask<'_>, a: &Def<'_>, b: &Def<'_>) -> Result<()> {
    let (ca, cb) = (x.was.1, x.now.1);
    if yes(cb, "refreshOnLoad") != Some(true) {
        return fail();
    }
    let mut free = vec!["refreshOnLoad", "recordCount"];
    if x.split {
        free.extend(["id", "uid"]);
    }
    if attrs_but(ca, &free) != attrs_but(cb, &free)
        || int(cb, "recordCount").is_some_and(|n| n != 0)
        || ca.kids.len() != cb.kids.len()
    {
        return fail();
    }
    for (p, q) in ca.kids.iter().zip(&cb.kids) {
        if p.tag != q.tag {
            return fail();
        }
        match p.tag.as_str() {
            "cacheFields" => {}
            // 没给数据源时该是什么：共用的那份、就地改的都由 `verify/table.rs` 的 `caches_match` 查
            "cacheSource" => {
                let ws = q.get("worksheetSource").ok_or(Error::VerifyFailed)?;
                if attrs_but(p, &[]) != attrs_but(q, &[]) || q.kids.len() != 1 {
                    return fail();
                }
                if let Some(s) = x.src {
                    let got = (ws.attr("ref"), ws.attr("sheet"), ws.attr("name"));
                    let ok = match (&s.ws, got) {
                        ((Some(r), Some(s), None), (Some(r2), Some(s2), None)) => {
                            r == r2 && s == s2
                        }
                        ((None, s, Some(n)), (None, s2, Some(n2))) => {
                            same(n, n2) && s.as_deref() == s2
                        }
                        _ => false,
                    };
                    if !ok {
                        return fail();
                    }
                }
            }
            "extLst" if x.split => {
                let bare = |n: &N| {
                    let mut n = n.clone();
                    for e in &mut n.kids {
                        for d in &mut e.kids {
                            d.attrs.retain(|(k, _)| k != "pivotCacheId");
                        }
                    }
                    n
                };
                if !alike(&bare(p), &bare(q), &[]) {
                    return fail();
                }
            }
            _ => {
                if !alike(p, q, &[]) {
                    return fail();
                }
            }
        }
    }
    // 分组的 par、base 换成新的字段号
    for (i, f) in b.cache.iter().enumerate() {
        let Some(old) = a.at(&b.names[i]) else {
            if !matches!(f.kids.as_slice(), [s] if s.tag == "sharedItems") {
                return fail();
            }
            continue;
        };
        let was = a.cache[old];
        let named = |d: &Def<'_>, n: &N, k: &str| -> Option<String> {
            n.get("fieldGroup")
                .and_then(|g| int(g, k))
                .and_then(|i| d.name(i))
                .map(str::to_lowercase)
        };
        for k in ["par", "base"] {
            let want = named(a, was, k).filter(|n| b.at(n).is_some());
            if named(b, f, k) != want {
                return fail();
            }
        }
        if attrs_but(was, &["name"]) != attrs_but(f, &["name"]) || was.kids.len() != f.kids.len() {
            return fail();
        }
        for (p, q) in was.kids.iter().zip(&f.kids) {
            let but: &[&str] = match p.tag.as_str() {
                "sharedItems" => continue,
                "fieldGroup" => &["par", "base"],
                _ => &[],
            };
            if !alike(p, q, but) {
                return fail();
            }
        }
    }
    Ok(())
}

/// 第 `i` 个字段：轴、值字段标记、排序、列的项、共享项。交回它的项重新列过没有（号对不上原来的了）。
fn field(
    x: &Ask<'_>,
    a: &Def<'_>,
    b: &Def<'_>,
    i: usize,
    origin: &[Option<usize>],
    cells: &mut dyn FnMut(&str) -> Result<Contents>,
) -> Result<bool> {
    let ask = x.ask;
    let f = b.fields[i];
    let name = &b.names[i];
    let k = i as i64;
    let axis = match b.place(k) {
        Some(('r', _)) => Some("axisRow"),
        Some(('c', _)) => Some("axisCol"),
        Some(_) => Some("axisPage"),
        None => None,
    };
    let measured = b.data.iter().any(|d| int(d, "fld") == Some(k));
    if f.attr("axis") != axis || (yes(f, "dataField") == Some(true)) != measured {
        return fail();
    }
    let old = a.at(name);
    let on_axis = matches!(axis, Some("axisRow" | "axisCol"));

    // 排序
    let scope = f.get("autoSortScope");
    match ask.sort.as_ref().filter(|_| on_axis) {
        Some(list) => match list.iter().find(|s| same(s.field.trim(), name)) {
            None => {
                if f.attr("sortType").is_some() || scope.is_some() {
                    return fail();
                }
            }
            Some(s) => {
                let way = if s.descending {
                    "descending"
                } else {
                    "ascending"
                };
                if f.attr("sortType") != Some(way) {
                    return fail();
                }
                let by = s.by.as_deref().map(str::trim).filter(|b| !b.is_empty());
                let got = match scope {
                    None => None,
                    Some(n) => Some(sorted_by(n).ok_or(Error::VerifyFailed)?),
                };
                let want = match by {
                    None => None,
                    Some(v) => Some(
                        b.data
                            .iter()
                            .position(|d| d.attr("name").is_some_and(|n| same(n, v)))
                            .or_else(|| {
                                b.data.iter().position(|d| {
                                    int(d, "fld")
                                        .and_then(|x| b.name(x))
                                        .is_some_and(|n| same(n, v))
                                })
                            })
                            .ok_or(Error::VerifyFailed)?,
                    ),
                };
                if got != want {
                    return fail();
                }
            }
        },
        None => {
            let was = old.map(|o| a.fields[o]);
            let measure = |j: i64| {
                origin
                    .iter()
                    .position(|o| *o == usize::try_from(j).ok())
                    .map(|i| i as i64)
            };
            let old_scope = was.and_then(|w| w.get("autoSortScope"));
            let want = old_scope.map(|s| renumber(s, &|i, _| Some(i), &measure));
            let (way, want) = match want {
                // 按去掉的值字段排的：排序一起去掉
                Some(None) => (None, None),
                Some(Some(n)) => (was.and_then(|w| w.attr("sortType")), Some(n)),
                None => (was.and_then(|w| w.attr("sortType")), None),
            };
            let ok = match (&want, scope) {
                (Some(p), Some(q)) => alike(p, q, &[]),
                (None, None) => true,
                _ => false,
            };
            if !ok || f.attr("sortType") != way {
                return fail();
            }
        }
    }

    // 没点名的设置
    let own = ["axis", "dataField", "sortType"];
    let said = ask
        .filters
        .iter()
        .flatten()
        .find(|p| same(p.field.trim(), name))
        .and_then(|p| p.value.as_deref())
        .map(str::trim);
    let Some(o) = old else {
        // 新数据源多出来的字段：布局照别的字段
        let plain = ["compact", "outline", "subtotalTop", "defaultSubtotal"];
        let known = attrs_but(f, &own)
            .iter()
            .all(|(k, v)| *k == "showAll" || (plain.contains(k) && a.fields[0].attr(k) == Some(v)));
        if !known {
            return fail();
        }
        items(b, i, axis.is_some(), said, x, cells)?;
        return Ok(true);
    };
    let was = a.fields[o];
    let mut free = own.to_vec();
    let many = "multipleItemSelectionAllowed";
    let hidden = |n: &N| kids(n, "items").iter().any(|i| yes(i, "h") == Some(true));
    let was_page = matches!(a.place(o as i64), Some(('p', _)));
    if said.is_some() {
        if f.attr(many).is_some() || hidden(f) {
            return fail();
        }
        free.push(many);
    } else if axis == Some("axisPage") && !was_page && hidden(was) {
        if yes(f, many) != Some(true) {
            return fail();
        }
        free.push(many);
    }
    let filtered = |d: &Def<'_>, i: i64| {
        kids(d.pt, "filters")
            .iter()
            .any(|f| int(f, "fld") == Some(i))
    };
    if filtered(a, o as i64) && !filtered(b, k) {
        free.push("measureFilter");
        if f.attr("measureFilter").is_some() {
            return fail();
        }
    }
    if attrs_but(was, &free) != attrs_but(f, &free) {
        return fail();
    }
    let rest = |n: &N| -> Vec<N> {
        n.kids
            .iter()
            .filter(|k| k.tag != "items" && k.tag != "autoSortScope")
            .cloned()
            .collect()
    };
    let (p, q) = (rest(was), rest(f));
    if p.len() != q.len() || !p.iter().zip(&q).all(|(x, y)| alike(x, y, &[])) {
        return fail();
    }

    // 项：原来列过的照旧（选了值的都显示出来）
    let (sa, sb) = (a.shared(o), b.shared(i));
    let same_shared = sa.len() == sb.len() && sa.iter().zip(&sb).all(|(x, y)| alike(x, y, &[]));
    let (ia, ib) = (was.get("items"), f.get("items"));
    if let (Some(p), Some(q)) = (ia, ib)
        && same_shared
        && p.kids.len() == q.kids.len()
    {
        let but: &[&str] = if said.is_some() { &["h"] } else { &[] };
        let kept = p.kids.iter().zip(&q.kids).all(|(x, y)| alike(x, y, but));
        // 共享项一样，`sharedItems` 上的标记也要一样
        let marks = match (a.cache[o].get("sharedItems"), b.cache[i].get("sharedItems")) {
            (Some(m), Some(n)) => attrs_but(m, &[]) == attrs_but(n, &[]),
            (None, None) => true,
            _ => false,
        };
        if kept && marks && counted(q) {
            return Ok(false);
        }
    }
    if ia.is_none() && ib.is_none() && axis.is_none() {
        let whole = match (a.cache[o].get("sharedItems"), b.cache[i].get("sharedItems")) {
            (Some(m), Some(n)) => alike(m, n, &[]),
            (None, None) => true,
            _ => false,
        };
        return if whole { Ok(false) } else { fail() };
    }
    // 重新列项的只有两种：原来没列过的上了轴，选了一个缓存里没有的值
    let unknown = said.is_some_and(|v| {
        !v.is_empty()
            && !kids(was, "items").iter().any(|it| {
                int(it, "x")
                    .and_then(|x| sa.get(x as usize).copied())
                    .is_some_and(|n| item_is(n, v))
            })
    });
    if axis.is_none() || (ia.is_some() && !unknown) {
        return fail();
    }
    if b.cache[i].get("fieldGroup").is_some() && !same_shared {
        return fail();
    }
    items(b, i, true, said, x, cells)?;
    Ok(true)
}

/// 重新列的项：一项一个共享项，最后是分类汇总；共享项空着（等刷新）、是分组项，或是数据源那一列不重的值。
fn items(
    b: &Def<'_>,
    i: usize,
    on_axis: bool,
    said: Option<&str>,
    x: &Ask<'_>,
    cells: &mut dyn FnMut(&str) -> Result<Contents>,
) -> Result<()> {
    let f = b.fields[i];
    let shared = b.shared(i);
    if !on_axis {
        return if f.get("items").is_none() && shared.is_empty() {
            Ok(())
        } else {
            fail()
        };
    }
    let mut tails: Vec<&str> = SUBTOTALS
        .iter()
        .filter(|(k, _)| yes(f, k) == Some(true))
        .map(|(_, t)| *t)
        .collect();
    if tails.is_empty() && yes(f, "defaultSubtotal") != Some(false) {
        tails.push("default");
    }
    let list = kids(f, "items");
    if list.len() != shared.len() + tails.len() || f.get("items").is_some_and(|l| !counted(l)) {
        return fail();
    }
    for (n, it) in list.iter().enumerate() {
        let ok = match n.checked_sub(shared.len()) {
            None => attrs_but(it, &[]) == [("x", n.to_string().as_str())],
            Some(t) => attrs_but(it, &[]) == [("t", tails[t])],
        };
        if !ok {
            return fail();
        }
    }
    let grouped = b.cache[i].get("fieldGroup").is_some();
    let base = b.cache.iter().any(|c| {
        c.get("fieldGroup")
            .is_some_and(|g| int(g, "base") == Some(i as i64))
    });
    let Some(_) = said.filter(|v| !v.is_empty()) else {
        return if shared.is_empty() || grouped || base {
            Ok(())
        } else {
            fail()
        };
    };
    // 选了值：共享项就是那一列不重的值
    let ws = x
        .now
        .1
        .at(&["cacheSource", "worksheetSource"])
        .ok_or(Error::VerifyFailed)?;
    let own;
    let src = match x.src {
        Some(s) => s,
        None => {
            own = placed(ws, x.tabs, x.names)?;
            &own
        }
    };
    let data = cells(&src.sheet)?;
    let mut seen: Vec<String> = vec![];
    let mut blank = 0;
    for (_, d) in column(src, i, &data) {
        let key = match d {
            Data::Empty => {
                blank = 1;
                continue;
            }
            Data::String(s) => s.to_lowercase(),
            Data::DateTime(dt) if real_day(dt.as_f64()) => format!("d{}", dt.as_f64()),
            Data::Float(x) => format!("n{x}"),
            Data::Int(i) => format!("n{}", i as f64),
            _ => return fail(),
        };
        if !seen.contains(&key) {
            seen.push(key);
        }
    }
    let si = b.cache[i].get("sharedItems").ok_or(Error::VerifyFailed)?;
    if shared.len() != seen.len() + blank || !counted(si) {
        return fail();
    }
    Ok(())
}

/// 没给数据源时，缓存里写的那一块在哪（查筛选的值用；表头已经在 `heads` 里对过）。
fn placed(ws: &N, tabs: &[Tab], names: &Scoped) -> Result<Src> {
    let of = |sheet: String, a: Area| Src {
        ws: (None, None, None),
        sheet,
        first_col: a.first_col,
        rows: (a.first_row + 1, a.last_row),
        fields: vec![],
    };
    match (ws.attr("name"), ws.attr("sheet"), ws.attr("ref")) {
        (Some(n), _, _) => {
            if let Some(t) = tabs.iter().find(|t| same(&t.name, n)) {
                let mut s = of(t.sheet.clone(), t.area);
                s.rows = (
                    t.area.first_row + t.header as u32,
                    t.area.last_row - t.totals as u32,
                );
                return Ok(s);
            }
            let f = names
                .iter()
                .find(|(x, _, _)| same(x, n))
                .ok_or(Error::VerifyFailed)?;
            let (s, r) = split_ref(&f.2).ok_or(Error::VerifyFailed)?;
            Ok(of(s, req::bounded(&r).ok_or(Error::VerifyFailed)?))
        }
        (None, Some(s), Some(r)) => Ok(of(s.to_string(), req::area(r).ok_or(Error::VerifyFailed)?)),
        _ => fail(),
    }
}

/// 按值排序点的是第几个值字段。
pub(super) fn sorted_by(scope: &N) -> Option<usize> {
    let refs = scope.at(&["pivotArea", "references"])?;
    let [r] = refs.kids.as_slice() else {
        return None;
    };
    let [x] = r.kids.as_slice() else { return None };
    (int(r, "field") == Some(DATA_REF)).then_some(())?;
    int(x, "v").map(|v| v as usize)
}

fn function(v: &PivotValue) -> Result<Option<Option<&'static str>>> {
    let f = v.function.as_deref().map(|f| f.trim().to_lowercase());
    Ok(match f.as_deref() {
        None | Some("") => None,
        Some("sum") => Some(None),
        Some("count") => Some(Some("count")),
        Some("average") => Some(Some("average")),
        Some("max") => Some(Some("max")),
        Some("min") => Some(Some("min")),
        _ => return fail(),
    })
}

fn label(sub: Option<&str>) -> Option<&'static str> {
    Some(match sub {
        None => "求和项",
        Some("count") => "计数项",
        Some("average") => "平均值项",
        Some("max") => "最大值项",
        Some("min") => "最小值项",
        _ => return None,
    })
}

/// 值字段照请求和原来的写法对一遍；交回每个原来是第几个。
fn values(x: &Ask<'_>, a: &Def<'_>, b: &Def<'_>) -> Result<Vec<Option<usize>>> {
    let field_of = |d: &Def<'_>, n: &N| -> Result<String> {
        int(n, "fld")
            .and_then(|i| d.name(i))
            .map(str::to_string)
            .ok_or(Error::VerifyFailed)
    };
    let sub_of = |n: &N| {
        n.attr("subtotal")
            .filter(|s| *s != "sum")
            .map(str::to_string)
    };
    // 显示方式的基准：按字段名比
    let base = |d: &Def<'_>, n: &N| -> Option<String> {
        int(n, "baseField")
            .and_then(|i| d.name(i))
            .map(str::to_lowercase)
    };
    let Some(list) = &x.ask.values else {
        if a.data.len() != b.data.len() {
            return fail();
        }
        for (p, q) in a.data.iter().zip(&b.data) {
            let was = base(a, p);
            if !same(&field_of(a, p)?, &field_of(b, q)?)
                || !alike(p, q, &["fld", "baseField"])
                || (was.as_ref().is_some_and(|n| b.at(n).is_some()) && was != base(b, q))
            {
                return fail();
            }
        }
        return Ok((0..a.data.len()).map(Some).collect());
    };
    if list.len() != b.data.len() {
        return fail();
    }
    // 配原来的哪一个：显示名一样的，再算法一样的，再同一个字段的
    let mut origin: Vec<Option<usize>> = vec![None; list.len()];
    let mut free: Vec<usize> = (0..a.data.len()).collect();
    for rule in ["name", "function", "field"] {
        for (i, v) in list.iter().enumerate() {
            if origin[i].is_some() {
                continue;
            }
            let said = function(v)?;
            let name = v.name.as_deref().map(str::trim).filter(|n| !n.is_empty());
            let mut hit = None;
            for &j in &free {
                let d = a.data[j];
                if !field_of(a, d).is_ok_and(|n| same(&n, v.field.trim())) {
                    continue;
                }
                let ok = match rule {
                    "name" => name.is_some_and(|n| d.attr("name").is_some_and(|m| same(m, n))),
                    "function" => said.is_none_or(|s| s == sub_of(d).as_deref()),
                    _ => true,
                };
                if ok {
                    hit = Some(j);
                    break;
                }
            }
            if let Some(j) = hit {
                free.retain(|x| *x != j);
                origin[i] = Some(j);
            }
        }
    }
    let mut shown: Vec<String> = vec![];
    for ((v, d), o) in list.iter().zip(&b.data).zip(&origin) {
        let was = o.map(|j| a.data[j]);
        let field = field_of(b, d)?;
        let said = function(v)?;
        let old_sub = was.and_then(sub_of);
        let sub = match said {
            Some(s) => s.map(str::to_string),
            None => old_sub.clone(),
        };
        if !same(&field, v.field.trim()) || sub_of(d) != sub {
            return fail();
        }
        // 显示名
        let name = d.attr("name").unwrap_or_default().to_string();
        let auto = |n: &str, sub: Option<&str>| {
            label(sub).is_some_and(|l| {
                n.strip_prefix(&format!("{l}:{field}"))
                    .is_some_and(|t| t.is_empty() || t.parse::<u32>().is_ok())
            })
        };
        let asked = v.name.as_deref().map(str::trim).filter(|n| !n.is_empty());
        let old_name = was.and_then(|w| w.attr("name"));
        let turned = was.is_some() && old_sub != sub;
        let ok = match (asked, old_name) {
            (Some(n), _) => name == n,
            (None, None) => auto(&name, sub.as_deref()),
            (None, Some(n)) if !turned => name == n,
            (None, Some(n)) if auto(n, old_sub.as_deref()) => auto(&name, sub.as_deref()),
            (None, Some(n)) => name == n || auto(&name, sub.as_deref()),
        };
        if !ok || b.names.iter().any(|f| same(f, &name)) || shown.iter().any(|s| same(s, &name)) {
            return fail();
        }
        shown.push(name);
        // 占比
        let old_as = was.and_then(|w| w.attr("showDataAs")).unwrap_or("normal");
        let pct = v
            .percent_of
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty());
        let want_as = match pct {
            None => old_as,
            Some("none") => "normal",
            Some("total") => "percentOfTotal",
            Some("row") => "percentOfRow",
            Some("column") => "percentOfCol",
            _ => return fail(),
        };
        if d.attr("showDataAs").unwrap_or("normal") != want_as {
            return fail();
        }
        // 数字格式
        let id = |n: &N| n.attr("numFmtId").and_then(|x| x.parse::<u32>().ok());
        let old_id = was.and_then(id);
        let got = id(d);
        let ok = match v.number_format.as_deref().map(str::trim) {
            Some("") => was.is_none() || matches!(got, None | Some(0)),
            Some(c) => match got {
                Some(i) => {
                    x.styles
                        .get(&i)
                        .map(String::as_str)
                        .or_else(|| super::format::builtin(i))
                        == Some(c)
                }
                None => c == "General",
            },
            None => match pct {
                Some("none") if matches!(old_id, Some(9 | 10)) => got.is_none(),
                Some("none") | None => got == old_id,
                Some(_) if old_as.starts_with("percent") => got == old_id,
                Some(_) => got == Some(10),
            },
        };
        if !ok {
            return fail();
        }
        // 别的属性、扩展
        let own = [
            "name",
            "fld",
            "subtotal",
            "showDataAs",
            "numFmtId",
            "baseField",
            "baseItem",
        ];
        match was {
            None => {
                if !attrs_but(d, &own).is_empty() || !d.kids.is_empty() {
                    return fail();
                }
            }
            Some(w) if pct.is_none() => {
                let b0 = base(a, w);
                if !alike(w, d, &own)
                    || w.attr("baseItem") != d.attr("baseItem")
                    || (b0.as_ref().is_some_and(|n| b.at(n).is_some()) && b0 != base(b, d))
                {
                    return fail();
                }
            }
            Some(w) => {
                if attrs_but(w, &own) != attrs_but(d, &own) {
                    return fail();
                }
            }
        }
    }
    Ok(origin)
}
