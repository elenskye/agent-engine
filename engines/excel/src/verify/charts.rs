//! 图表的独立核对。自己解包、自己解析 drawing 和 chart 部件，预期自己从请求算，不调用 `chart` 模块和
//! `ooxml_edit` 的函数。
//!
//! - [`charts`]：`excel_chart` 写出后，calamine 重读新旧两份，格子一格不变；每张表上的东西（图、图片、形状）
//!   的个数、先后、锚点，每张图的类型、标题、每个系列的引用照请求算出来对得上；没点名的部件逐字节一样。
//! - [`follows`]：`excel_edit` 增删行列后，所有图的 `f` 引用按行列去向换算、表上的锚点按行列去向挪。

use super::{Workbook, check_contents, worksheet};
use crate::chart::{ChartRequest, DEFAULT_COLS, DEFAULT_ROWS};
use crate::error::{Error, Result};
use crate::xlsx::{Limited, is_too_large};
use crate::{Cancel, Open};
use calamine::{Reader, SheetType};
use quick_xml::events::Event;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};

fn fail<T>() -> Result<T> {
    Err(Error::VerifyFailed)
}

// ---------- 小解析 ----------

#[derive(Debug, Clone, Default)]
struct N {
    tag: String,
    attrs: Vec<(String, String)>,
    kids: Vec<N>,
    text: String,
}

fn local(name: &str) -> String {
    name.rsplit(':').next().unwrap_or(name).to_string()
}

fn node(e: &quick_xml::events::BytesStart) -> N {
    N {
        tag: local(e.name().as_ref()),
        attrs: e
            .attributes()
            .flatten()
            .filter(|a| !AsRef::<str>::as_ref(&a.key).starts_with("xmlns"))
            .map(|a| {
                let v = quick_xml::escape::unescape(&a.value)
                    .map_or_else(|_| a.value.to_string(), |c| c.into_owned());
                (local(a.key.as_ref()), v)
            })
            .collect(),
        ..N::default()
    }
}

fn dom(xml: &str) -> Option<N> {
    let mut r = quick_xml::Reader::from_str(xml);
    let mut stack: Vec<N> = vec![];
    loop {
        match r.read_event().ok()? {
            Event::Start(e) => stack.push(node(&e)),
            Event::Empty(e) => {
                let n = node(&e);
                match stack.last_mut() {
                    Some(p) => p.kids.push(n),
                    None => return Some(n),
                }
            }
            // 字先按原样（转义着）连起来，元素结束时一起反转义。
            Event::Text(t) => {
                if let Some(p) = stack.last_mut() {
                    p.text.push_str(&t);
                }
            }
            Event::GeneralRef(r) => {
                if let Some(p) = stack.last_mut() {
                    p.text.push('&');
                    p.text.push_str(&r);
                    p.text.push(';');
                }
            }
            Event::CData(t) => {
                if let Some(p) = stack.last_mut() {
                    p.text
                        .push_str(&t.replace('&', "&amp;").replace('<', "&lt;"));
                }
            }
            Event::End(_) => {
                let mut n = stack.pop()?;
                if n.text.contains('&') {
                    n.text = quick_xml::escape::unescape(&n.text)
                        .map_or_else(|_| n.text.clone(), |c| c.into_owned());
                }
                match stack.last_mut() {
                    Some(p) => p.kids.push(n),
                    None => return Some(n),
                }
            }
            Event::Eof => return None,
            _ => {}
        }
    }
}

impl N {
    fn get(&self, tag: &str) -> Option<&N> {
        self.kids.iter().find(|k| k.tag == tag)
    }

    fn at(&self, path: &[&str]) -> Option<&N> {
        path.iter().try_fold(self, |n, t| n.get(t))
    }

    fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    fn every<'a>(&'a self, tag: &str, out: &mut Vec<&'a N>) {
        for k in &self.kids {
            if k.tag == tag {
                out.push(k);
            }
            k.every(tag, out);
        }
    }

    /// 所有后代的字连起来。
    fn all_text(&self) -> String {
        let mut s = self.text.clone();
        for k in &self.kids {
            s.push_str(&k.all_text());
        }
        s
    }
}

// ---------- 包 ----------

struct Zip<'a> {
    zip: RefCell<zip::ZipArchive<Cursor<&'a [u8]>>>,
    names: Vec<String>,
    max: u64,
}

impl<'a> Zip<'a> {
    fn open(data: &'a [u8], max: u64) -> Result<Zip<'a>> {
        let zip = zip::ZipArchive::new(Cursor::new(data)).map_err(|_| Error::VerifyFailed)?;
        let names = zip
            .file_names()
            .filter_map(|n| n.ok().map(|n| n.into_owned()))
            .collect();
        Ok(Zip {
            zip: RefCell::new(zip),
            names,
            max,
        })
    }

    fn name(&self, want: &str) -> Option<&str> {
        self.names
            .iter()
            .find(|n| n.eq_ignore_ascii_case(want))
            .map(String::as_str)
    }

    fn bytes(&self, want: &str) -> Result<Option<Vec<u8>>> {
        let Some(name) = self.name(want).map(String::from) else {
            return Ok(None);
        };
        let mut zip = self.zip.borrow_mut();
        let f = zip.by_name(&name).map_err(|_| Error::VerifyFailed)?;
        let mut out = vec![];
        Limited {
            inner: f,
            left: self.max,
        }
        .read_to_end(&mut out)
        .map_err(|e| {
            if is_too_large(&e) {
                Error::TooLarge {
                    limit_mb: self.max / (1024 * 1024),
                }
            } else {
                Error::VerifyFailed
            }
        })?;
        Ok(Some(out))
    }

    fn text(&self, name: &str) -> Result<Option<String>> {
        match self.bytes(name)? {
            Some(b) => String::from_utf8(b)
                .map(Some)
                .map_err(|_| Error::VerifyFailed),
            None => Ok(None),
        }
    }

    /// 部件的关系：(Id, 类型的最后一段, 包里的路径)；外部的不要。
    fn rels(&self, part: &str) -> Result<Vec<(String, String, String)>> {
        let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
        let rels = if dir.is_empty() {
            format!("_rels/{file}.rels")
        } else {
            format!("{dir}/_rels/{file}.rels")
        };
        let Some(xml) = self.text(&rels)? else {
            return Ok(vec![]);
        };
        let root = dom(&xml).ok_or(Error::VerifyFailed)?;
        let base = if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        };
        Ok(root
            .kids
            .iter()
            .filter(|r| r.tag == "Relationship" && r.attr("TargetMode") != Some("External"))
            .filter_map(|r| {
                Some((
                    r.attr("Id")?.to_string(),
                    r.attr("Type")?.rsplit('/').next()?.to_string(),
                    join(&base, r.attr("Target")?),
                ))
            })
            .collect())
    }
}

fn join(base: &str, target: &str) -> String {
    let path = match target.strip_prefix('/') {
        Some(p) => p.to_string(),
        None => format!("{base}{target}"),
    };
    let mut out: Vec<&str> = vec![];
    for p in path.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            p => out.push(p),
        }
    }
    out.join("/")
}

fn rels_name(part: &str) -> String {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    format!("{dir}/_rels/{file}.rels")
}

// ---------- 表上的东西和图 ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct P {
    col: u32,
    col_off: i64,
    row: u32,
    row_off: i64,
}

fn p_of(n: Option<&N>) -> Option<P> {
    let n = n?;
    let v = |t: &str| n.get(t).map(|x| x.text.trim().to_string());
    Some(P {
        col: v("col")?.parse().ok()?,
        col_off: v("colOff")?.parse().ok()?,
        row: v("row")?.parse().ok()?,
        row_off: v("rowOff")?.parse().ok()?,
    })
}

/// 一个锚点：种类、editAs、两端。
#[derive(Debug, Clone, PartialEq)]
struct Anchor {
    tag: String,
    edit_as: Option<String>,
    from: Option<P>,
    to: Option<P>,
}

fn anchors_in(n: &N, out: &mut Vec<Anchor>) {
    if n.tag.ends_with("Anchor") {
        out.push(Anchor {
            tag: n.tag.clone(),
            edit_as: n.attr("editAs").map(String::from),
            from: p_of(n.get("from")),
            to: p_of(n.get("to")),
        });
    } else {
        for k in &n.kids {
            anchors_in(k, out);
        }
    }
}

/// 一个系列统一写法后的 (名字, 分类, 值) 引用。
type Refs = (Option<String>, Option<String>, Option<String>);

#[derive(Debug, Clone, PartialEq)]
struct Doc {
    kind: String,
    title: Option<String>,
    /// (名字、分类、值) 的引用，写法统一过。
    series: Vec<Refs>,
}

#[derive(Debug, Clone)]
struct Obj {
    anchors: Vec<Anchor>,
    /// 指向的 chart 部件。
    chart: Option<String>,
}

#[derive(Debug, Clone)]
struct Sheet {
    name: String,
    kind: String,
    part: Option<String>,
    drawing: Option<String>,
    objs: Vec<Obj>,
}

/// `表!$A$1:$B$2` 统一成小写表名、不带 `$` 的大写区域，单格不写成区域。
fn canon(r: &str) -> String {
    let r = r.trim();
    let (sheet, range) = match r.rsplit_once('!') {
        Some((s, x)) => (s, x),
        None => ("", r),
    };
    let sheet = match sheet.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        Some(q) => q.replace("''", "'"),
        None => sheet.to_string(),
    };
    let range = range.replace('$', "").to_uppercase();
    let range = match range.split_once(':') {
        Some((a, b)) if a == b => a.to_string(),
        _ => range,
    };
    format!("{}!{range}", sheet.to_lowercase())
}

fn doc_of(xml: &str, ex: bool) -> Result<Doc> {
    if ex {
        return Ok(Doc {
            kind: "ex".into(),
            title: None,
            series: vec![],
        });
    }
    let root = dom(xml).ok_or(Error::VerifyFailed)?;
    let chart = root.get("chart").ok_or(Error::VerifyFailed)?;
    let plot_area = chart.get("plotArea").ok_or(Error::VerifyFailed)?;
    let mut kinds = vec![];
    let mut series = vec![];
    for p in &plot_area.kids {
        let dir = p.at(&["barDir"]).and_then(|d| d.attr("val"));
        let kind = match (p.tag.as_str(), dir) {
            ("barChart", Some("bar")) => "bar",
            ("barChart", _) => "column",
            ("lineChart", _) => "line",
            ("pieChart", _) => "pie",
            (t, _) if t.ends_with("Chart") => "other",
            _ => continue,
        };
        kinds.push(kind);
        for s in p.kids.iter().filter(|k| k.tag == "ser") {
            let f = |n: Option<&N>| {
                let n = n?;
                ["numRef", "strRef", "multiLvlStrRef"]
                    .iter()
                    .find_map(|r| n.at(&[r, "f"]))
                    .map(|f| canon(&f.text))
            };
            series.push((
                s.at(&["tx", "strRef", "f"]).map(|f| canon(&f.text)),
                f(s.get("cat").or_else(|| s.get("xVal"))),
                f(s.get("val").or_else(|| s.get("yVal"))),
            ));
        }
    }
    let title = chart.at(&["title", "tx", "rich"]).map(|rich| {
        rich.kids
            .iter()
            .filter(|p| p.tag == "p")
            .map(|p| {
                let mut ts = vec![];
                p.every("t", &mut ts);
                ts.iter().map(|t| t.all_text()).collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    });
    let title = title.or_else(|| {
        chart
            .at(&["title", "tx", "strRef", "f"])
            .map(|f| format!("= {}", f.text))
    });
    Ok(Doc {
        kind: match kinds.as_slice() {
            [one] => one.to_string(),
            _ => "other".into(),
        },
        title,
        series,
    })
}

fn sheets_of(z: &Zip<'_>) -> Result<Vec<Sheet>> {
    let root_rels = z.rels("")?;
    let wb = root_rels
        .iter()
        .find(|r| r.1 == "officeDocument")
        .map_or("xl/workbook.xml".to_string(), |r| r.2.clone());
    let xml = z.text(&wb)?.ok_or(Error::VerifyFailed)?;
    let root = dom(&xml).ok_or(Error::VerifyFailed)?;
    let rels = z.rels(&wb)?;
    let mut list = vec![];
    root.every("sheet", &mut list);
    let mut out = vec![];
    for s in list {
        let name = s.attr("name").ok_or(Error::VerifyFailed)?.to_string();
        let rel = s.attr("id").and_then(|id| rels.iter().find(|r| r.0 == id));
        let (kind, part) = match rel {
            Some((_, k, t)) => (k.clone(), Some(t.clone())),
            None => (String::new(), None),
        };
        let mut sheet = Sheet {
            name,
            kind,
            part: part.clone(),
            drawing: None,
            objs: vec![],
        };
        if let Some(part) = part.filter(|p| z.name(p).is_some()) {
            let drawing = z
                .rels(&part)?
                .into_iter()
                .find(|r| r.1 == "drawing" && z.name(&r.2).is_some());
            if let Some((_, _, d)) = drawing {
                let dx = z.text(&d)?.ok_or(Error::VerifyFailed)?;
                let droot = dom(&dx).ok_or(Error::VerifyFailed)?;
                let drels = z.rels(&d)?;
                for k in &droot.kids {
                    let mut anchors = vec![];
                    anchors_in(k, &mut anchors);
                    let mut frames = vec![];
                    k.every("graphicData", &mut frames);
                    let rid = frames
                        .iter()
                        .find_map(|g| g.get("chart").and_then(|c| c.attr("id")));
                    let chart = rid
                        .and_then(|id| drels.iter().find(|r| r.0 == id))
                        .filter(|r| r.1 == "chart" || r.1 == "chartEx")
                        .map(|r| format!("{}{}", if r.1 == "chartEx" { "ex:" } else { "" }, r.2));
                    out_push(&mut sheet.objs, anchors, chart);
                }
                sheet.drawing = Some(d);
            }
        }
        out.push(sheet);
    }
    Ok(out)
}

fn out_push(objs: &mut Vec<Obj>, anchors: Vec<Anchor>, chart: Option<String>) {
    objs.push(Obj { anchors, chart });
}

fn doc_at(z: &Zip<'_>, chart: &str) -> Result<Doc> {
    let (ex, part) = match chart.strip_prefix("ex:") {
        Some(p) => (true, p),
        None => (false, chart),
    };
    let xml = z.text(part)?.ok_or(Error::VerifyFailed)?;
    doc_of(&xml, ex)
}

fn part_of(chart: &str) -> &str {
    chart.strip_prefix("ex:").unwrap_or(chart)
}

/// 盖住的格子：[列起, 列止) × [行起, 行止)，从 0 数。
fn rect(a: &Anchor) -> Option<(u32, u32, u32, u32)> {
    let f = a.from?;
    let (c2, r2) = match a.to {
        Some(t) => (
            (t.col + u32::from(t.col_off > 0)).max(f.col + 1),
            (t.row + u32::from(t.row_off > 0)).max(f.row + 1),
        ),
        None => (f.col + 1, f.row + 1),
    };
    Some((f.col, c2, f.row, r2))
}

// ---------- excel_chart ----------

fn find_sheet(sheets: &[Sheet], want: &str) -> Result<usize> {
    sheets
        .iter()
        .position(|s| s.name == want)
        .or_else(|| {
            sheets
                .iter()
                .position(|s| s.name.to_lowercase() == want.to_lowercase())
        })
        .ok_or(Error::VerifyFailed)
}

fn charts_on(s: &Sheet) -> Vec<usize> {
    (0..s.objs.len())
        .filter(|&i| s.objs[i].chart.is_some())
        .collect()
}

/// 请求里的表名（空的照规矩补）。`with_charts` 是改、删：只有一张表上有图时可以省略。
fn sheet_for(sheets: &[Sheet], want: &str, with_charts: bool) -> Result<usize> {
    let want = want.trim();
    if !want.is_empty() {
        return find_sheet(sheets, want);
    }
    let pick: Vec<usize> = (0..sheets.len())
        .filter(|&i| {
            if with_charts {
                !charts_on(&sheets[i]).is_empty()
            } else {
                sheets[i].kind == "worksheet"
            }
        })
        .collect();
    match pick.as_slice() {
        [one] => Ok(*one),
        _ => fail(),
    }
}

fn col_letters(s: &str) -> Option<u32> {
    if s.is_empty() || s.len() > 3 || !s.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    Some(s.chars().fold(0, |n, c| {
        n * 26 + (c.to_ascii_uppercase() as u32 - 'A' as u32 + 1)
    }))
}

/// `B12` → (2, 12)。
fn cell(s: &str) -> Option<(u32, u32)> {
    let s = s.trim().replace('$', "");
    let i = s.find(|c: char| c.is_ascii_digit())?;
    let (c, r) = s.split_at(i);
    Some((col_letters(c)?, r.parse().ok().filter(|r| *r >= 1)?))
}

/// 照 data 自己排出系列的引用：(名字, 分类, 值)。
fn expected_series(
    sheets: &[Sheet],
    home: usize,
    data: &str,
    series_in: Option<&str>,
) -> Result<Vec<Refs>> {
    let (sheet, range) = match data.trim().rsplit_once('!') {
        Some((s, r)) => {
            let s = s.trim();
            let s = match s.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')) {
                Some(q) => q.replace("''", "'"),
                None => s.to_string(),
            };
            (sheets[find_sheet(sheets, &s)?].name.clone(), r)
        }
        None => (sheets[home].name.clone(), data.trim()),
    };
    let (a, b) = range.split_once(':').ok_or(Error::VerifyFailed)?;
    let (c1, r1) = cell(a).ok_or(Error::VerifyFailed)?;
    let (c2, r2) = cell(b).ok_or(Error::VerifyFailed)?;
    let (c1, c2, r1, r2) = (c1.min(c2), c1.max(c2), r1.min(r2), r1.max(r2));
    let name = |c: u32, r: u32| {
        canon(&format!(
            "'{}'!{}{r}",
            sheet.replace('\'', "''"),
            letters(c)
        ))
    };
    let span = |ca: u32, ra: u32, cb: u32, rb: u32| {
        canon(&format!(
            "'{}'!{}{ra}:{}{rb}",
            sheet.replace('\'', "''"),
            letters(ca),
            letters(cb)
        ))
    };
    let mut out = vec![];
    if series_in == Some("rows") {
        for r in r1 + 1..=r2 {
            out.push((
                Some(name(c1, r)),
                Some(span(c1 + 1, r1, c2, r1)),
                Some(span(c1 + 1, r, c2, r)),
            ));
        }
    } else {
        for c in c1 + 1..=c2 {
            out.push((
                Some(name(c, r1)),
                Some(span(c1, r1 + 1, c1, r2)),
                Some(span(c, r1 + 1, c, r2)),
            ));
        }
    }
    Ok(out)
}

fn letters(mut c: u32) -> String {
    let mut s = vec![];
    while c > 0 {
        let m = (c - 1) % 26;
        s.push((b'A' + m as u8) as char);
        c = (c - 1) / 26;
    }
    s.iter().rev().collect()
}

/// 改完以后一张表上的一个东西：锚点和图（预期）。
#[derive(Debug, Clone)]
enum Want {
    Old { obj: usize, doc: Option<Doc> },
    New { from: P, to: P, doc: Doc },
}

fn data_sheet(sheets: &[Sheet], home: usize, data: &str) -> Result<usize> {
    match data.trim().rsplit_once('!') {
        Some((s, _)) => {
            let s = s.trim();
            let s = match s.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')) {
                Some(q) => q.replace("''", "'"),
                None => s.to_string(),
            };
            find_sheet(sheets, &s)
        }
        None => Ok(home),
    }
}

/// `excel_chart` 写出后的核对。
pub fn charts(before: &[u8], after: &[u8], request: &ChartRequest, open: &Open<'_>) -> Result<()> {
    let cancel = open.cancel;
    let check = || cancel.map_or(Ok(()), Cancel::check);
    let max = open.limits.max_part;
    let (old, new) = (Zip::open(before, max)?, Zip::open(after, max)?);
    let (os, ns) = (sheets_of(&old)?, sheets_of(&new)?);
    if os.len() != ns.len()
        || os
            .iter()
            .zip(&ns)
            .any(|(a, b)| a.name != b.name || a.kind != b.kind || a.part != b.part)
    {
        return fail();
    }

    // 格子一格不变（calamine 读新旧两份）。
    let mut ob = Workbook::new(Cursor::new(before)).map_err(|_| Error::VerifyFailed)?;
    let mut nb = Workbook::new(Cursor::new(after)).map_err(|_| Error::VerifyFailed)?;
    if ob.sheets_metadata() != nb.sheets_metadata() {
        return fail();
    }
    let mut used_cols: HashMap<String, u32> = HashMap::new();
    for s in ob.sheets_metadata().to_vec() {
        check()?;
        if s.typ != SheetType::WorkSheet {
            continue;
        }
        let a = worksheet(&mut ob, &s.name, cancel)?;
        used_cols.insert(s.name.clone(), a.keys().map(|(_, c)| *c).max().unwrap_or(0));
        check_contents(a, worksheet(&mut nb, &s.name, cancel)?)?;
    }

    // 每张表改完以后的东西。
    let mut wants: Vec<Vec<Want>> = os
        .iter()
        .map(|s| {
            (0..s.objs.len())
                .map(|i| Want::Old { obj: i, doc: None })
                .collect()
        })
        .collect();
    let mut deleted: Vec<(usize, usize)> = vec![];
    let mut edited_parts: HashSet<String> = HashSet::new();
    for d in &request.delete {
        let i = sheet_for(&os, &d.sheet, true)?;
        let obj = *charts_on(&os[i])
            .get((d.chart as usize).wrapping_sub(1))
            .ok_or(Error::VerifyFailed)?;
        deleted.push((i, obj));
    }
    for e in &request.edit {
        check()?;
        let i = sheet_for(&os, &e.sheet, true)?;
        let obj = *charts_on(&os[i])
            .get((e.chart as usize).wrapping_sub(1))
            .ok_or(Error::VerifyFailed)?;
        let chart = os[i].objs[obj].chart.clone().ok_or(Error::VerifyFailed)?;
        let mut doc = doc_at(&old, &chart)?;
        if let Some(t) = &e.title {
            let t = t.trim();
            doc.title = (!t.is_empty()).then(|| t.to_string());
        }
        if let Some(k) = &e.kind {
            doc.kind = k.trim().to_string();
        }
        if let Some(data) = &e.data {
            doc.series = expected_series(&os, i, data, e.series_in.as_deref().map(str::trim))?;
        }
        if doc.kind == "pie" {
            doc.series.truncate(1);
        }
        edited_parts.insert(part_of(&chart).to_lowercase());
        wants[i][obj] = Want::Old {
            obj,
            doc: Some(doc),
        };
    }
    for (i, obj) in &deleted {
        wants[*i].retain(|w| !matches!(w, Want::Old { obj: o, .. } if o == obj));
    }
    let mut taken: HashMap<usize, Vec<(u32, u32, u32, u32)>> = HashMap::new();
    let mut added_on: HashSet<usize> = HashSet::new();
    for a in &request.add {
        check()?;
        let i = sheet_for(&os, &a.sheet, false)?;
        added_on.insert(i);
        let mut series = expected_series(&os, i, &a.data, a.series_in.as_deref().map(str::trim))?;
        let kind = a.kind.trim().to_string();
        if kind == "pie" {
            series.truncate(1);
        }
        let (cols, rows) = a
            .size
            .map_or((DEFAULT_COLS, DEFAULT_ROWS), |s| (s.cols, s.rows));
        let rects = taken.entry(i).or_insert_with(|| {
            os[i]
                .objs
                .iter()
                .filter_map(|o| o.anchors.first().and_then(rect))
                .collect()
        });
        let (c0, r0) = match a.at.as_deref().map(str::trim).filter(|x| !x.is_empty()) {
            Some(at) => {
                let (c, r) = cell(at).ok_or(Error::VerifyFailed)?;
                (c - 1, r - 1)
            }
            None => {
                let d = data_sheet(&os, i, &a.data)?;
                let data_end = if d == i {
                    let (_, range) = a
                        .data
                        .trim()
                        .rsplit_once('!')
                        .unwrap_or(("", a.data.trim()));
                    range
                        .split(':')
                        .filter_map(cell)
                        .map(|(c, _)| c)
                        .max()
                        .unwrap_or(0)
                } else {
                    0
                };
                let used = used_cols.get(&os[i].name).copied().unwrap_or(0);
                let c0 = used.max(data_end) + 2;
                let free = |r: u32| {
                    !rects.iter().any(|&(a1, a2, b1, b2)| {
                        c0 < a2 && a1 < c0 + cols && r < b2 && b1 < r + rows
                    })
                };
                let mut tries: Vec<u32> = rects.iter().map(|x| x.3 + 1).collect();
                tries.push(0);
                tries.sort_unstable();
                let r0 = tries.into_iter().find(|&r| free(r)).unwrap_or(0);
                (c0, r0)
            }
        };
        rects.push((c0, c0 + cols, r0, r0 + rows));
        let p = |col: u32, row: u32| P {
            col,
            col_off: 0,
            row,
            row_off: 0,
        };
        let title = a
            .title
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(String::from);
        wants[i].push(Want::New {
            from: p(c0, r0),
            to: p(c0 + cols, r0 + rows),
            doc: Doc {
                kind,
                title,
                series,
            },
        });
    }

    // 逐张表比：东西的个数、先后、锚点、图。
    for (i, list) in wants.iter().enumerate() {
        check()?;
        let got = &ns[i].objs;
        if got.len() != list.len() {
            return fail();
        }
        for (w, g) in list.iter().zip(got) {
            match w {
                Want::Old { obj, doc } => {
                    let o = &os[i].objs[*obj];
                    if o.anchors != g.anchors {
                        return fail();
                    }
                    match (&o.chart, &g.chart) {
                        (None, None) => {}
                        (Some(oc), Some(gc)) => {
                            if part_of(oc) != part_of(gc) {
                                return fail();
                            }
                            let want = match doc {
                                Some(d) => d.clone(),
                                None => doc_at(&old, oc)?,
                            };
                            if doc_at(&new, gc)? != want {
                                return fail();
                            }
                        }
                        _ => return fail(),
                    }
                }
                Want::New { from, to, doc } => {
                    let [a] = g.anchors.as_slice() else {
                        return fail();
                    };
                    if a.tag != "twoCellAnchor" || a.from != Some(*from) || a.to != Some(*to) {
                        return fail();
                    }
                    let Some(gc) = &g.chart else {
                        return fail();
                    };
                    if old.name(part_of(gc)).is_some() || doc_at(&new, gc)? != *doc {
                        return fail();
                    }
                }
            }
        }
    }

    // 部件：没点名的逐字节一样；删掉的只能是删了的图和它独有的部件；新的只能是图、drawing 和关系。
    let mut may_change: HashSet<String> = HashSet::new();
    may_change.insert("[content_types].xml".into());
    may_change.extend(edited_parts);
    let mut may_go: HashSet<String> = HashSet::new();
    for &(i, obj) in &deleted {
        let d = os[i].drawing.clone().ok_or(Error::VerifyFailed)?;
        may_change.insert(d.to_lowercase());
        may_change.insert(rels_name(&d).to_lowercase());
        let mut queue = vec![part_of(os[i].objs[obj].chart.as_deref().unwrap_or("")).to_string()];
        while let Some(p) = queue.pop() {
            if !may_go.insert(p.to_lowercase()) {
                continue;
            }
            may_go.insert(rels_name(&p).to_lowercase());
            queue.extend(old.rels(&p)?.into_iter().map(|r| r.2));
        }
    }
    for &i in &added_on {
        let part = os[i].part.clone().ok_or(Error::VerifyFailed)?;
        may_change.insert(part.to_lowercase());
        may_change.insert(rels_name(&part).to_lowercase());
        if let Some(d) = &os[i].drawing {
            may_change.insert(d.to_lowercase());
            may_change.insert(rels_name(d).to_lowercase());
        } else {
            // 新 drawing：表 XML 只多了一个 <drawing r:id/>。
            let (a, b) = (old.text(&part)?, new.text(&part)?);
            if strip_drawing(&b.ok_or(Error::VerifyFailed)?) != a.ok_or(Error::VerifyFailed)? {
                return fail();
            }
        }
    }
    for name in &old.names {
        check()?;
        let low = name.to_lowercase();
        match new.name(name) {
            None => {
                if !may_go.contains(&low) {
                    return fail();
                }
            }
            Some(_) if may_change.contains(&low) => {}
            Some(_) => {
                if old.bytes(name)? != new.bytes(name)? {
                    return fail();
                }
            }
        }
    }
    for name in &new.names {
        let low = name.to_lowercase();
        if old.name(name).is_none()
            && !(low.ends_with(".rels")
                || low.starts_with("xl/charts/")
                || low.starts_with("xl/drawings/"))
        {
            return fail();
        }
    }
    Ok(())
}

/// 去掉工作表 XML 里的 `<drawing …/>`（任何前缀）。
fn strip_drawing(xml: &str) -> String {
    let mut i = 0;
    while let Some(at) = xml[i..].find('<').map(|k| k + i) {
        let rest = &xml[at + 1..];
        let name_end = rest
            .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
            .unwrap_or(rest.len());
        let name = &rest[..name_end];
        if name.rsplit(':').next() == Some("drawing")
            && let Some(close) = rest.find("/>")
        {
            return format!("{}{}", &xml[..at], &xml[at + 1 + close + 2..]);
        }
        i = at + 1;
    }
    xml.to_string()
}

// ---------- 增删行列时图跟着移 ----------

/// 一个号（从 1 数）改完以后在哪、原来那一行（列）是不是删了；挪不出来交 `None`。
pub(super) type Place<'a> = &'a dyn Fn(&str, bool, u32) -> Option<(u32, bool)>;

/// `excel_edit` 增删行列后的核对：每个 chart 部件里的 `f` 照 `shift` 换算（`shift` 交回统一过写法的公式，
/// `norm` 把新文件里的写法统一），每张表 drawing 里的锚点照 `place` 挪。
pub(super) fn follows(
    before: &[u8],
    after: &[u8],
    shift: &dyn Fn(&str) -> String,
    norm: &dyn Fn(&str) -> String,
    place: Place<'_>,
    open: &Open<'_>,
) -> Result<()> {
    let check = || open.cancel.map_or(Ok(()), Cancel::check);
    let max = open.limits.max_part;
    let (old, new) = (Zip::open(before, max)?, Zip::open(after, max)?);
    for name in &old.names {
        check()?;
        let low = name.to_lowercase();
        if !(low.starts_with("xl/charts/") && low.ends_with(".xml")) {
            continue;
        }
        let (Some(a), Some(b)) = (old.text(name)?, new.text(name)?) else {
            return fail();
        };
        let (Some(a), Some(b)) = (dom(&a), dom(&b)) else {
            return fail();
        };
        let (mut fa, mut fb) = (vec![], vec![]);
        a.every("f", &mut fa);
        b.every("f", &mut fb);
        if fa.len() != fb.len()
            || fa
                .iter()
                .zip(&fb)
                .any(|(x, y)| shift(&x.text) != norm(&y.text))
        {
            return fail();
        }
    }
    let (os, ns) = (sheets_of(&old)?, sheets_of(&new)?);
    if os.len() != ns.len() {
        return fail();
    }
    for (o, n) in os.iter().zip(&ns) {
        check()?;
        if o.drawing != n.drawing || o.objs.len() != n.objs.len() {
            return fail();
        }
        for (oo, no) in o.objs.iter().zip(&n.objs) {
            if oo.anchors.len() != no.anchors.len() {
                return fail();
            }
            for (a, b) in oo.anchors.iter().zip(&no.anchors) {
                if moved_anchor(a, &o.name, place).as_ref() != Some(b) {
                    return fail();
                }
            }
        }
    }
    Ok(())
}

/// 一端按行、列去向挪：落在删掉的行（列）上的挪到下面第一行（列）的开头。
fn moved_end(p: P, sheet: &str, place: Place<'_>) -> Option<P> {
    let (row, row_gone) = place(sheet, true, p.row + 1)?;
    let (col, col_gone) = place(sheet, false, p.col + 1)?;
    Some(P {
        col: col - 1,
        col_off: if col_gone { 0 } else { p.col_off },
        row: row - 1,
        row_off: if row_gone { 0 } else { p.row_off },
    })
}

fn moved_anchor(a: &Anchor, sheet: &str, place: Place<'_>) -> Option<Anchor> {
    let mut out = a.clone();
    let fixed = a.tag == "absoluteAnchor" || a.edit_as.as_deref() == Some("absolute");
    if fixed {
        return Some(out);
    }
    if let Some(f) = a.from {
        let nf = moved_end(f, sheet, place)?;
        out.from = Some(nf);
        if let Some(t) = a.to {
            out.to = Some(if a.edit_as.as_deref() == Some("oneCell") {
                P {
                    col: (t.col as i64 + nf.col as i64 - f.col as i64).max(0) as u32,
                    row: (t.row as i64 + nf.row as i64 - f.row as i64).max(0) as u32,
                    ..t
                }
            } else {
                moved_end(t, sheet, place)?
            });
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refs_are_compared_in_one_spelling() {
        assert_eq!(canon("'销售'!$B$2:$B$13"), canon("销售!B2:B13"));
        assert_eq!(canon("Sheet1!$B$2:$B$2"), canon("'sheet1'!B2"));
        assert_ne!(canon("'销售'!$B$2:$B$13"), canon("'销售'!$B$2:$B$14"));
        assert_eq!(
            strip_drawing("<worksheet><x:drawing r:id=\"rId9\"/></worksheet>"),
            "<worksheet></worksheet>"
        );
    }
}
