//! 一份图表部件加内嵌工作簿（`crate::chart::part`、engine-ppt）的核对：系列的引用、缓存和工作簿里的格子是同一份
//! 数据；结构没有 PowerPoint 会修复的写法；换数据时工作簿里别的东西一样没动。自己读一遍，不用写的那边的代码。
use super::chart_doc::{
    axis_sound, cached_name, flat, full, markers_match, prefixes_declared, refs_of, series_paint,
    sound,
};
use super::chart_ex;
use super::charts::{N, dom};
use super::pkg::Zip;
use super::{Contents, Workbook, fail, worksheet};
use crate::Cancel;
use crate::addr::{Area, cell_name};
use crate::error::{Error, Result};
use calamine::{Data, Reader};
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};

/// 内嵌工作簿一个部件最多这么大。
const MAX_PART: u64 = 500 * 1024 * 1024;

/// 一份图表部件的结构：轴号成对、系列编号不重、标签位置合图型、前缀都声明了（和 `excel_chart` 同一份规矩）。
/// `ordered` 时再查绘图元素的先后。
pub(crate) fn chart_xml(xml: &str, ordered: bool) -> Result<()> {
    if chart_ex::is_extended(xml) {
        return chart_ex::sound(xml);
    }
    let root = dom(xml).ok_or(Error::VerifyFailed)?;
    let got = full(&root)?;
    if !prefixes_declared(xml) {
        return fail();
    }
    sound(&got, xml, ordered)
}

/// 即使旧图有别的结构毛病，写出的轴号也要能用。
pub(crate) fn chart_axes(xml: &str) -> Result<()> {
    let root = dom(xml).ok_or(Error::VerifyFailed)?;
    axis_sound(&full(&root)?)
}

/// 只改样子的改动没碰数据：逐个核对名字、分类、值（引用和缓存），并核对换图型前后的标记。
pub(crate) fn chart_data_kept(before: &str, after: &str, color_names: &[&str]) -> Result<()> {
    let before = dom(before).ok_or(Error::VerifyFailed)?;
    let after = dom(after).ok_or(Error::VerifyFailed)?;
    let old = full(&before)?;
    let new = full(&after)?;
    if old.series.len() != new.series.len() || old.hidden.len() != new.hidden.len() {
        return fail();
    }
    let rest = |n: &N| {
        n.kids
            .iter()
            .filter(|k| k.tag != "chart")
            .map(flat)
            .collect::<Vec<_>>()
    };
    if rest(&before) != rest(&after) {
        return fail();
    }
    for (a, b) in [
        (old.chart, new.chart),
        (
            old.chart.get("plotArea").ok_or(Error::VerifyFailed)?,
            new.chart.get("plotArea").ok_or(Error::VerifyFailed)?,
        ),
    ] {
        let extensions = |n: &N| {
            n.kids
                .iter()
                .filter(|k| k.tag == "extLst" || k.tag.ends_with('}'))
                .map(flat)
                .collect::<Vec<_>>()
        };
        if extensions(a) != extensions(b) {
            return fail();
        }
    }
    // 按原始请求的点名认出明确要求换色的系列；它的标记颜色也可以跟着改。
    let names: Vec<_> = old.series.iter().map(|s| cached_name(s.n)).collect();
    let mut recolored = HashSet::new();
    for name in color_names {
        let name = name.trim();
        let mut hits = names
            .iter()
            .enumerate()
            .filter(|(_, n)| !name.is_empty() && n.trim() == name);
        let k = if let Some((k, _)) = hits.next() {
            if hits.next().is_some() {
                return fail();
            }
            k
        } else {
            name.strip_prefix('#')
                .and_then(|n| n.trim().parse::<usize>().ok())
                .filter(|n| (1..=names.len()).contains(n))
                .ok_or(Error::VerifyFailed)?
                - 1
        };
        recolored.insert(k);
    }
    let data = |s: &N| {
        ["idx", "order", "tx", "cat", "val", "xVal", "yVal"]
            .iter()
            .filter_map(|t| s.get(t))
            .map(flat)
            .collect::<Vec<_>>()
    };
    let color_kept = |a: &N, from: &str, b: &N, to: &str| {
        to == "pie"
            || (from == "line") == (to == "line")
            || series_paint(a, from) == series_paint(b, to)
    };
    for (k, (a, b)) in old.series.iter().zip(&new.series).enumerate() {
        if data(a.n) != data(b.n)
            || (!recolored.contains(&k)
                && !color_kept(a.n, old.plots[a.plot].kind, b.n, new.plots[b.plot].kind))
            || !markers_match(
                a.n,
                old.plots[a.plot].kind,
                b.n,
                new.plots[b.plot].kind,
                recolored.contains(&k),
            )
        {
            return fail();
        }
    }
    for a in &old.hidden {
        let b = new
            .hidden
            .iter()
            .find(|b| {
                a.n.get("idx").map(flat) == b.n.get("idx").map(flat) && refs_of(a.n) == refs_of(b.n)
            })
            .ok_or(Error::VerifyFailed)?;
        if !color_kept(a.n, old.plots[a.plot].kind, b.n, new.plots[b.plot].kind)
            || !markers_match(
                a.n,
                old.plots[a.plot].kind,
                b.n,
                new.plots[b.plot].kind,
                false,
            )
        {
            return fail();
        }
    }
    Ok(())
}

/// `表!区域`（引号、`$` 都认）。
fn target(text: &str) -> Option<(String, Area)> {
    let (sheet, range) = text.trim().rsplit_once('!')?;
    let sheet = match sheet.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        Some(q) => q.replace("''", "'"),
        None => sheet.to_string(),
    };
    Some((sheet, Area::parse(&range.replace('$', ""))?))
}

/// 一份缓存：几个点、有哪几个。
fn cached(holder: &N) -> std::result::Result<(usize, HashMap<usize, String>), String> {
    let count = holder
        .get("ptCount")
        .and_then(|c| c.attr("val")?.trim().parse::<usize>().ok())
        .ok_or("缓存没写有几个点")?;
    let mut pts = HashMap::new();
    for p in holder.kids.iter().filter(|k| k.tag == "pt") {
        let i = p
            .attr("idx")
            .and_then(|i| i.trim().parse::<usize>().ok())
            .filter(|i| *i < count)
            .ok_or("缓存里点的编号超出了点数")?;
        let v = p.get("v").map_or(String::new(), |v| v.text.clone());
        if pts.insert(i, v).is_some() {
            return Err("缓存里有两个编号一样的点".into());
        }
    }
    Ok((count, pts))
}

struct SheetCells {
    contents: Contents,
    date1904: bool,
    formatted: Option<HashMap<(u32, u32), crate::value::NumKind>>,
}

struct Cells<'a> {
    book: Workbook<'a>,
    read: HashMap<String, SheetCells>,
    bytes: &'a [u8],
}

impl Cells<'_> {
    fn sheet(&mut self, want: &str) -> std::result::Result<&SheetCells, String> {
        let name = self
            .book
            .sheet_names()
            .into_iter()
            .find(|n| n.to_lowercase() == want.to_lowercase())
            .ok_or_else(|| format!("工作簿里没有表「{want}」"))?;
        if !self.read.contains_key(&name) {
            let got =
                worksheet(&mut self.book, &name, None).map_err(|_| "工作簿读不出来".to_string())?;
            // 未能读取格式时，保守地接受 Office 的显示文字。
            let formatted = super::format::chart_formats(self.bytes, &name).ok();
            self.read.insert(
                name.clone(),
                SheetCells {
                    contents: got,
                    date1904: self.book.has_1904_epoch(),
                    formatted,
                },
            );
        }
        Ok(&self.read[&name])
    }
}

/// 分类和表头用显示文字，数值缓存仍对底层数字。
pub(super) fn category_text(
    cell: &Data,
    kind: Option<&crate::value::NumKind>,
    date1904: bool,
) -> String {
    use crate::value::NumKind;
    let n = match cell {
        Data::Float(x) => *x,
        Data::Int(i) => *i as f64,
        Data::DateTime(d) => d.as_f64(),
        Data::Bool(b) => return b.to_string().to_uppercase(),
        Data::Empty => return String::new(),
        _ => return cell.to_string(),
    };
    match kind {
        Some(NumKind::Percent) => {
            format!("{}%", crate::value::number_text((n * 1e8).round() / 1e6))
        }
        Some(NumKind::Date { time_only }) => {
            let serial = if date1904 { n + crate::OFFSET_1904 } else { n };
            super::req::chart_date(serial, *time_only).unwrap_or_else(|| crate::number_text(serial))
        }
        _ => crate::value::number_text(n),
    }
}

fn shown(d: &Data) -> String {
    match d {
        Data::Empty => "空的".into(),
        Data::DateTime(x) => x.as_f64().to_string(),
        other => other.to_string(),
    }
}

/// 缓存里的一个点和格子对不对得上。`numeric` 是数的缓存。
fn same_point(cache: Option<&String>, cell: &Data, numeric: bool, formatted: bool) -> bool {
    let number = match cell {
        Data::Float(x) => Some(*x),
        Data::Int(i) => Some(*i as f64),
        Data::DateTime(x) => Some(x.as_f64()),
        Data::Bool(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    };
    if matches!(cell, Data::Empty) {
        return cache.is_none_or(String::is_empty);
    }
    if let Data::String(value) = cell {
        if numeric {
            return cache.is_none_or(|t| {
                t.trim().is_empty() || t.trim().parse::<f64>().is_ok_and(|x| x == 0.0)
            });
        }
        return cache.map_or(value.is_empty(), |t| t == value);
    }
    let text = cache.map(|c| c.trim()).filter(|c| !c.is_empty());
    match (text, cell) {
        (None, Data::Error(_)) => true,
        (Some(t), Data::Error(e)) => {
            t == e.to_string()
                || (numeric && (t == "#N/A" || t.parse::<f64>().is_ok_and(|x| x == 0.0)))
        }
        (None, _) => false,
        (Some(t), _) => match (number, t.parse::<f64>()) {
            (Some(x), Ok(y)) => {
                // 常规格式的字符串缓存可能是 Office 缩短过的显示文字。
                let mantissa = t.split(['e', 'E']).next().unwrap_or(t);
                let digits = mantissa
                    .chars()
                    .filter(char::is_ascii_digit)
                    .skip_while(|c| *c == '0')
                    .count();
                let shortened = (t.contains(['e', 'E']) && (6..15).contains(&digits))
                    || (t.contains('.') && (10..15).contains(&digits));
                x == y
                    || format!("{x:.14e}") == format!("{y:.14e}")
                    || !numeric
                        && (formatted
                            || (shortened
                                && format!("{x:.precision$e}", precision = digits - 1)
                                    == format!("{y:.precision$e}", precision = digits - 1)))
            }
            (Some(_), Err(_)) => {
                !numeric && (formatted || matches!(cell, Data::DateTime(_) | Data::Bool(_)))
            }
            (None, _) => cache.is_some_and(|c| *c == shown(cell)),
        },
    }
}

/// 一处 `strRef`、`numRef`：引用多大就有多少个点，每个点和格子一样。
fn agrees(
    source: &N,
    what: &str,
    book: &mut Option<Cells<'_>>,
) -> std::result::Result<Option<usize>, String> {
    let (holder, numeric) = match source.tag.as_str() {
        "strRef" => (source.get("strCache"), false),
        "numRef" => (source.get("numCache"), true),
        // 几级的分类、写死的值：没有一格对一格的引用。
        _ => return Ok(None),
    };
    let text = source.get("f").map_or("", |f| f.text.as_str());
    let holder = holder.ok_or_else(|| format!("{what}没有缓存"))?;
    let (count, pts) = cached(holder).map_err(|why| format!("{what}：{why}"))?;
    let Some(book) = book else {
        return Ok(Some(count));
    };
    let (sheet, area) =
        target(text).ok_or_else(|| format!("{what}的引用「{}」认不出", text.trim()))?;
    let rows = area.last_row - area.first_row + 1;
    let cols = area.last_col - area.first_col + 1;
    if (rows > 1 && cols > 1) || rows.max(cols) > 100_000 {
        return Err(format!(
            "{what}的引用 {area} 读不了：只认单行或单列，最多 100000 个点"
        ));
    }
    let len = rows.max(cols) as usize;
    if len != count {
        return Err(format!(
            "{what}：图里有 {count} 个点，工作簿里的 {area} 是 {} 格",
            len
        ));
    }
    let sheet = book.sheet(&sheet)?;
    let cells = (area.first_row..=area.last_row)
        .flat_map(|r| (area.first_col..=area.last_col).map(move |c| (r, c)));
    for (i, at) in cells.enumerate() {
        let cell = sheet.contents.get(&at).map_or(&Data::Empty, |c| &c.0);
        if !same_point(
            pts.get(&i),
            cell,
            numeric,
            sheet.formatted.as_ref().is_none_or(|f| f.contains_key(&at)),
        ) {
            return Err(format!(
                "{what}第 {} 个：图里是 {}，工作簿的 {} 是 {}",
                i + 1,
                pts.get(&i).map_or("空的", |t| t.as_str()),
                cell_name(at.1, at.0),
                shown(cell)
            ));
        }
    }
    Ok(Some(count))
}

/// 图表的引用、缓存和内嵌工作簿是不是同一份数据：PowerPoint 画面照缓存，一点「编辑数据」就照工作簿，对不上图会
/// 当场变样。没给工作簿时只查缓存自己（点数、编号、分类和值一样多）。对不上交一句说哪里的话。
pub fn chart_part(xml: &str, workbook: Option<&[u8]>) -> std::result::Result<(), String> {
    parts(xml, workbook, true, true, None)
}

/// 同 [`chart_part`]，逐部件和系列检查取消。
pub fn chart_part_with_cancel(
    xml: &str,
    workbook: Option<&[u8]>,
    cancel: &Cancel,
) -> std::result::Result<(), String> {
    parts(xml, workbook, true, true, Some(cancel))
}

/// 同 [`chart_part`]，不管坐标轴的编号。
pub fn chart_data(xml: &str, workbook: Option<&[u8]>) -> std::result::Result<(), String> {
    parts(xml, workbook, true, false, None)
}

/// 同 [`chart_part`]，不看跟着格子走的标题：换数据不碰那一块以外的格子，标题原来就旧了的不怪这次改动。
pub(crate) fn chart_series(
    xml: &str,
    workbook: Option<&[u8]>,
    cancel: Option<&Cancel>,
) -> std::result::Result<(), String> {
    parts(xml, workbook, false, true, cancel)
}

/// 内嵌工作簿先检查部件个数、声明和实际解压量，再交给 calamine。
pub(crate) fn check_chart_workbook(bytes: &[u8], cancel: Option<&Cancel>) -> Result<()> {
    const MAX_ENTRIES: usize = 20_000;
    const MAX_TOTAL: u64 = 512 * 1024 * 1024;
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| Error::VerifyFailed)?;
    if zip.has_duplicate_names() {
        return Err(Error::VerifyFailed);
    }
    if zip.len() > MAX_ENTRIES {
        return Err(Error::too_large(MAX_TOTAL));
    }
    let mut left = MAX_TOTAL;
    for i in 0..zip.len() {
        crate::cancel::check(cancel)?;
        let part = zip.by_index(i).map_err(|_| Error::VerifyFailed)?;
        if part.size() > MAX_PART {
            return Err(Error::too_large(MAX_PART));
        }
        if part.size() > left {
            return Err(Error::too_large(MAX_TOTAL));
        }
        let strings = part
            .name()
            .is_ok_and(|n| n.to_ascii_lowercase().ends_with("/sharedstrings.xml"));
        let limit = MAX_PART.min(left);
        // 同核对器自己的包读取一样，声明长度与实际读出的长度都检查。
        let mut r = part.take(limit + 1);
        let consumed = if strings {
            let mut xml = Vec::new();
            r.read_to_end(&mut xml).map_err(|_| Error::VerifyFailed)?;
            if xml.len() as u64 > limit {
                return Err(Error::too_large(limit));
            }
            let mut reader = quick_xml::Reader::from_reader(xml.as_slice());
            loop {
                use quick_xml::events::Event;
                match reader.read_event().map_err(|_| Error::VerifyFailed)? {
                    Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "sst" => {
                        for key in ["count", "uniqueCount"] {
                            if let Some(n) = crate::xml::attr(&e, key)
                                && n.parse::<u64>().ok().is_none_or(|n| n > xml.len() as u64)
                            {
                                return Err(Error::VerifyFailed);
                            }
                        }
                        break;
                    }
                    Event::Eof => break,
                    _ => {}
                }
            }
            xml.len() as u64
        } else {
            std::io::copy(&mut r, &mut std::io::sink()).map_err(|_| Error::VerifyFailed)?
        };
        if consumed > limit {
            return Err(Error::too_large(limit));
        }
        left -= consumed;
    }
    Ok(())
}

fn parts(
    xml: &str,
    workbook: Option<&[u8]>,
    with_titles: bool,
    with_axes: bool,
    cancel: Option<&Cancel>,
) -> std::result::Result<(), String> {
    if let Some(bytes) = workbook {
        check_chart_workbook(bytes, cancel).map_err(|e| match e {
            Error::TooLarge { .. } | Error::Cancelled => e.to_string(),
            _ => "内嵌工作簿读不出来".to_string(),
        })?;
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        parts_impl(xml, workbook, with_titles, with_axes, cancel)
    }))
    .unwrap_or_else(|_| Err("内嵌工作簿读不出来".into()))
}

/// 换数据前，分类没有缓存时按原引用独立读内嵌表。
pub(crate) fn old_categories(bytes: &[u8], reference: &str, rows: bool) -> Result<Vec<String>> {
    let (name, area) = target(reference).ok_or(Error::VerifyFailed)?;
    let width = area
        .last_col
        .checked_sub(area.first_col)
        .ok_or(Error::VerifyFailed)?;
    let height = area
        .last_row
        .checked_sub(area.first_row)
        .ok_or(Error::VerifyFailed)?;
    if (u64::from(width) + 1) * (u64::from(height) + 1) > 200_000 {
        return Err(Error::VerifyFailed);
    }
    let (width, height) = (width + 1, height + 1);
    let mut book = cells_of(Some(bytes))
        .map_err(|_| Error::VerifyFailed)?
        .ok_or(Error::VerifyFailed)?;
    let sheet = book.sheet(&name).map_err(|_| Error::VerifyFailed)?;
    let (levels, count) = if rows {
        (height, width)
    } else {
        (width, height)
    };
    super::chart_ex::category_keys((0..count).map(|i| {
        (0..levels)
            .map(|k| {
                let at = if rows {
                    (area.first_row + k, area.first_col + i)
                } else {
                    (area.first_row + i, area.first_col + k)
                };
                sheet.contents.get(&at).map_or_else(String::new, |v| {
                    category_text(
                        &v.0,
                        sheet.formatted.as_ref().and_then(|f| f.get(&at)),
                        sheet.date1904,
                    )
                })
            })
            .collect()
    }))
}

fn cells_of(workbook: Option<&[u8]>) -> std::result::Result<Option<Cells<'_>>, String> {
    workbook
        .map(|bytes| {
            Ok(Cells {
                book: Workbook::new(Cursor::new(bytes)).map_err(|_| "内嵌工作簿读不出来")?,
                read: HashMap::new(),
                bytes,
            })
        })
        .transpose()
}

/// 新式图表：每一级缓存和引用里对应的那一列（横着数时是一行）一格对一格。
fn extended(
    xml: &str,
    workbook: Option<&[u8]>,
    cancel: Option<&Cancel>,
) -> std::result::Result<(), String> {
    let root = chart_ex::tree(xml).ok_or("图表的 XML 读不懂")?;
    let dims = chart_ex::dims(&root)?;
    let mut book = cells_of(workbook)?;
    for d in dims {
        crate::cancel::check(cancel).map_err(|e| e.to_string())?;
        let Some(book) = book.as_mut() else {
            continue;
        };
        let what = &d.what;
        let (sheet, area) =
            target(&d.reference).ok_or_else(|| format!("{what}的引用「{}」认不出", d.reference))?;
        let sheet = book.sheet(&sheet)?;
        let (rows, cols) = (
            area.last_row - area.first_row + 1,
            area.last_col - area.first_col + 1,
        );
        let (lines, count) = if d.by_rows {
            (rows, cols)
        } else {
            (cols, rows)
        };
        if d.levels.is_empty() {
            return Err(format!("{what}没有缓存"));
        }
        if lines as usize != d.levels.len() {
            return Err(format!(
                "{what}：图里有 {} 级，工作簿里的 {area} 是 {lines} 级",
                d.levels.len()
            ));
        }
        for (l, (points, cache)) in d.levels.iter().enumerate() {
            if *points != count as usize {
                return Err(format!(
                    "{what}：图里有 {points} 个点，工作簿里的 {area} 是 {count} 格"
                ));
            }
            for i in 0..count {
                let l = l as u32;
                let at = if d.by_rows {
                    (area.first_row + l, area.first_col + i)
                } else {
                    (area.first_row + i, area.first_col + l)
                };
                let cell = sheet.contents.get(&at).map_or(&Data::Empty, |c| &c.0);
                let formatted = sheet.formatted.as_ref().is_none_or(|f| f.contains_key(&at));
                let point = cache.get(&(i as usize));
                if !same_point(point, cell, d.numeric, formatted) {
                    return Err(format!(
                        "{what}第 {} 个：图里是 {}，工作簿的 {} 是 {}",
                        i + 1,
                        point.map_or("空的", |t| t.as_str()),
                        cell_name(at.1, at.0),
                        shown(cell)
                    ));
                }
            }
        }
    }
    Ok(())
}

fn parts_impl(
    xml: &str,
    workbook: Option<&[u8]>,
    with_titles: bool,
    with_axes: bool,
    cancel: Option<&Cancel>,
) -> std::result::Result<(), String> {
    if chart_ex::is_extended(xml) {
        return extended(xml, workbook, cancel);
    }
    let root = dom(xml).ok_or("图表的 XML 读不懂")?;
    let got = full(&root).map_err(|_| "图表的 XML 读不懂")?;
    if with_axes {
        axis_sound(&got).map_err(|_| "图表的坐标轴编号超范围、重复或配对不正确")?;
    }
    let mut book = cells_of(workbook)?;
    let mut titles: Vec<&N> = vec![];
    if with_titles {
        got.root.every("title", &mut titles);
    }
    for t in titles {
        if let Some(r) = t.at(&["tx", "strRef"]) {
            agrees(r, "标题", &mut book)?;
        }
    }
    let mut labels = vec![];
    got.root.every("dLbl", &mut labels);
    got.root.every("dLbls", &mut labels);
    for l in labels {
        if let Some(r) = l.at(&["tx", "strRef"]) {
            agrees(r, "数据标签", &mut book)?;
        }
    }
    for (k, s) in got.series.iter().enumerate() {
        crate::cancel::check(cancel).map_err(|e| e.to_string())?;
        let name = s.n.at(&["tx", "strRef", "strCache", "pt", "v"]);
        let what = match name {
            Some(n) => format!("系列 {}「{}」", k + 1, n.text.trim()),
            None => format!("系列 {}", k + 1),
        };
        if let Some(r) = s.n.at(&["tx", "strRef"]) {
            agrees(r, &format!("{what}的名字"), &mut book)?;
        }
        let mut counts = vec![];
        for (tag, part) in [
            ("cat", "分类"),
            ("xVal", "x 值"),
            ("val", "值"),
            ("yVal", "值"),
        ] {
            if let Some(source) = s.n.get(tag).and_then(|d| {
                ["numRef", "strRef", "multiLvlStrRef", "numLit", "strLit"]
                    .iter()
                    .find_map(|t| d.get(t))
            }) {
                counts.extend(agrees(source, &format!("{what}的{part}"), &mut book)?);
            }
        }
        if let [a, b] = counts.as_slice()
            && a != b
        {
            return Err(format!("{what}：分类有 {a} 个，值有 {b} 个"));
        }
    }
    Ok(())
}

/// 换数据以后的内嵌工作簿：`sheet` 上 `areas` 之外的格子（值、公式、样式）、别的表、别的部件和原来一样；
/// `tables` 里的表格对象可以改，列数、列名要和表头的格子对得上（对不上 Excel 会修复）。
pub(crate) fn chart_workbook(
    before: &[u8],
    after: &[u8],
    sheet: &str,
    areas: &[Area],
    tables: &HashSet<String>,
    cancel: Option<&Cancel>,
) -> Result<()> {
    let (old, new) = (Zip::open(before, MAX_PART)?, Zip::open(after, MAX_PART)?);
    if old.names != new.names {
        return fail();
    }
    let book = old.workbook()?;
    let part = old
        .sheets()?
        .into_iter()
        .find(|(n, _)| n.to_lowercase() == sheet.to_lowercase())
        .and_then(|(_, r)| r)
        .ok_or(Error::VerifyFailed)?
        .target;
    let read = |z: &Zip<'_>, name: &str| -> Result<N> {
        let text = z.text(name)?.ok_or(Error::VerifyFailed)?;
        dom(&text).ok_or(Error::VerifyFailed)
    };
    for name in &old.names {
        if let Some(c) = cancel {
            c.check()?;
        }
        if old.same_raw(&new, name) {
            continue;
        }
        let same = |a: &str| a.to_lowercase() == name.to_lowercase();
        if same(&part) {
            let (a, b) = (read(&old, name)?, read(&new, name)?);
            if outside(&a, areas)? != outside(&b, areas)? {
                return fail();
            }
        } else if same(&book) {
            // 只许让 Excel 打开时重算。
            let rest = |n: &N| -> Vec<String> {
                n.kids
                    .iter()
                    .filter(|k| k.tag != "calcPr")
                    .map(flat)
                    .collect()
            };
            if rest(&read(&old, name)?) != rest(&read(&new, name)?) {
                return fail();
            }
        } else if !tables.iter().any(|t| same(t)) {
            return fail();
        }
    }
    for (path, kind, _) in super::names::parts(&new)? {
        crate::cancel::check(cancel)?;
        if kind != super::names::Part::Chart {
            continue;
        }
        let xml = new.text(&path)?.ok_or(Error::VerifyFailed)?;
        for formula in super::names::formulas(&xml, kind)? {
            let formula = formula.trim().trim_start_matches('=');
            let external = formula
                .rsplit_once('!')
                .is_some_and(|(name, _)| name.trim_start_matches('\'').starts_with('['));
            if external {
                continue;
            }
            let (name, area) = target(formula).ok_or(Error::VerifyFailed)?;
            if name.to_lowercase() == sheet.to_lowercase()
                && areas.iter().any(|a| {
                    a.first_col <= area.last_col
                        && area.first_col <= a.last_col
                        && a.first_row <= area.last_row
                        && area.first_row <= a.last_row
                })
            {
                return fail();
            }
        }
    }
    if tables.is_empty() {
        return Ok(());
    }
    // 复制的工作表、规则和图表也可能引用已改过的列名，不能因为部件字节没变就略过。
    let mut formulas = vec![];
    for (path, kind, _) in super::names::parts(&new)? {
        if let Some(c) = cancel {
            c.check()?;
        }
        if kind != super::names::Part::Pivot {
            formulas.extend(super::names::formulas(
                &new.text(&path)?.ok_or(Error::VerifyFailed)?,
                kind,
            )?);
        }
    }
    if let Some(list) = read(&new, &book)?.get("definedNames") {
        formulas.extend(
            list.kids
                .iter()
                .filter(|k| k.tag == "definedName")
                .map(|k| k.text.clone()),
        );
    }
    check_chart_workbook(after, cancel)?;
    let cells = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut wb = Workbook::new(Cursor::new(after)).map_err(|_| Error::VerifyFailed)?;
        worksheet(&mut wb, sheet, cancel)
    }))
    .map_err(|_| Error::VerifyFailed)??;
    for t in tables {
        let root = read(&new, t)?;
        let table = root
            .attr("displayName")
            .or_else(|| root.attr("name"))
            .ok_or(Error::VerifyFailed)?;
        if formulas
            .iter()
            .any(|f| super::structured::structured_mentions(f, table, None))
        {
            return fail();
        }
        let area = root
            .attr("ref")
            .and_then(Area::parse)
            .ok_or(Error::VerifyFailed)?;
        if root
            .get("autoFilter")
            .is_some_and(|f| f.attr("ref") != root.attr("ref"))
        {
            return fail();
        }
        if cells.iter().any(|(&(r, c), (_, f))| {
            area.contains(c, r)
                && f.as_ref()
                    .is_some_and(|f| super::structured::structured_mentions(f, table, Some(table)))
        }) {
            return fail();
        }
        let cols = root.get("tableColumns").ok_or(Error::VerifyFailed)?;
        let names: Vec<&str> = cols
            .kids
            .iter()
            .filter(|c| c.tag == "tableColumn")
            .filter_map(|c| c.attr("name"))
            .collect();
        let ids: HashSet<&str> = cols.kids.iter().filter_map(|c| c.attr("id")).collect();
        if names.len() as u32 != area.last_col - area.first_col + 1
            || ids.len() != names.len()
            || cols.attr("count") != Some(names.len().to_string().as_str())
        {
            return fail();
        }
        for (k, name) in names.iter().enumerate() {
            let name = crate::xml::ooxml_unescape(name);
            match cells.get(&(area.first_row, area.first_col + k as u32)) {
                Some((Data::String(s), _)) if *s == name => {}
                // 左上角空着的表格，列名是「列1」这类。
                None if k == 0 => {}
                _ => return fail(),
            }
        }
    }
    Ok(())
}

/// 一张表里 `areas` 之外的东西，每样一行字。
fn outside(root: &N, areas: &[Area]) -> Result<Vec<String>> {
    let mut out = vec![];
    for k in &root.kids {
        match k.tag.as_str() {
            "dimension" => {}
            "sheetData" => {
                for row in &k.kids {
                    let mut seen = false;
                    for c in &row.kids {
                        let at = c
                            .attr("r")
                            .and_then(crate::addr::parse_cell)
                            .ok_or(Error::VerifyFailed)?;
                        if !areas.iter().any(|a| a.contains(at.0, at.1)) {
                            out.push(flat(c));
                            seen = true;
                        }
                    }
                    // `spans` 只是提示，写的时候去掉。
                    let attrs: Vec<_> = row.attrs.iter().filter(|(k, _)| k != "spans").collect();
                    if seen || attrs.len() > 1 {
                        out.push(format!("{attrs:?}"));
                    }
                }
            }
            _ => out.push(flat(k)),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Open;
    use crate::edit::{Change, Edit, NewSheet, create, edit};

    fn book() -> Vec<u8> {
        let rows = |r: &[[&str; 3]]| -> Vec<Vec<String>> {
            r.iter()
                .map(|r| r.iter().map(|c| c.to_string()).collect())
                .collect()
        };
        let sheet = |name: &str| NewSheet {
            name: name.into(),
            rows: rows(&[["", "a", "旁边"], ["x", "1", "2"]]),
        };
        create(&[sheet("Sheet1"), sheet("别的")], None)
            .unwrap()
            .bytes
            .unwrap()
    }

    fn with(bytes: &[u8], sheet: &str, cell: &str, value: &str) -> Vec<u8> {
        let request = Edit {
            changes: vec![Change {
                sheet: sheet.into(),
                cell: cell.into(),
                value: value.into(),
            }],
            ..Edit::default()
        };
        let r = edit(bytes, &Open::new("图.xlsx"), &request).unwrap();
        r.bytes.unwrap_or_else(|| panic!("{:?}", r.rejected))
    }

    #[test]
    fn embedded_formula_result() {
        use std::io::{Read, Write};
        let bytes = book();
        let mut z = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for i in 0..z.len() {
            let mut f = z.by_index(i).unwrap();
            out.start_file(f.name().unwrap(), zip::write::SimpleFileOptions::default())
                .unwrap();
            if f.name().unwrap() == "xl/worksheets/sheet1.xml" {
                let mut xml = String::new();
                f.read_to_string(&mut xml).unwrap();
                out.write_all(xml.replace("<v>1</v>", "<f>40+2</f><v>42</v>").as_bytes())
                    .unwrap();
            } else {
                std::io::copy(&mut f, &mut out).unwrap();
            }
        }
        let bytes = out.finish().unwrap().into_inner();
        assert_eq!(old_categories(&bytes, "Sheet1!B2", false).unwrap(), ["42"]);
    }

    #[test]
    fn embedded_percent() {
        let bytes = create(
            &[NewSheet {
                name: "Sheet1".into(),
                rows: vec![vec!["25%".into()]],
            }],
            None,
        )
        .unwrap()
        .bytes
        .unwrap();
        assert_eq!(
            old_categories(&bytes, "Sheet1!$A$1", false).unwrap(),
            ["25%"]
        );
    }

    #[test]
    fn cache_comparisons_use_office_precision_and_exact_text() {
        for (cell, cache, numeric) in [
            (Data::Float(1e9), "1000000001", true),
            (Data::Float(0.0), "0.0000000001", true),
            (Data::Empty, "空的", false),
            (Data::String("甲".into()), " 甲", false),
        ] {
            assert!(!same_point(Some(&cache.to_string()), &cell, numeric, false));
        }
        assert!(same_point(
            Some(&"2.2000000000000002".into()),
            &Data::Float(2.2),
            true,
            false
        ));
    }

    #[test]
    fn only_the_block_may_change() {
        let before = book();
        let block = [Area::parse("A1:B2").unwrap()];
        let check =
            |after: &[u8]| chart_workbook(&before, after, "Sheet1", &block, &HashSet::new(), None);
        assert!(check(&before).is_ok());
        assert!(check(&with(&before, "Sheet1", "B2", "9")).is_ok());
        assert!(check(&with(&before, "Sheet1", "C2", "9")).is_err());
        assert!(check(&with(&before, "Sheet1", "A5", "多的")).is_err());
        assert!(check(&with(&before, "别的", "B2", "9")).is_err());
        assert!(check(b"junk").is_err());
    }

    #[test]
    fn looks_may_not_touch_the_data() {
        let xml = r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart><c:plotArea><c:barChart><c:ser><c:idx val="0"/><c:order val="0"/><c:spPr/><c:val><c:numRef><c:f>S!$B$2</c:f><c:numCache><c:ptCount val="1"/><c:pt idx="0"><c:v>1</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser></c:barChart></c:plotArea></c:chart></c:chartSpace>"#;
        assert!(chart_data_kept(xml, &xml.replace("<c:spPr/>", ""), &[]).is_ok());
        let ext = r#"<c:extLst><c:ext uri="vendor"><v:axId xmlns:v="urn:vendor" val="3000000000" keep="yes"><v:payload>数据</v:payload></v:axId></c:ext></c:extLst>"#;
        let original = xml.replace("</c:chartSpace>", &format!("{ext}</c:chartSpace>"));
        assert!(
            chart_data_kept(
                &original,
                &original.replace("keep=\"yes\"", "keep=\"no\""),
                &[]
            )
            .is_err()
        );
        let bad_title = xml.replace("<c:chart>", "<c:chart><v:title xmlns:v=\"urn:vendor\"/>");
        assert!(chart_data_kept(xml, &bad_title, &[]).is_err());

        let line = xml.replace("barChart", "lineChart").replace(
            "<c:spPr/>",
            r#"<c:marker><c:symbol val="none"/></c:marker>"#,
        );
        assert!(chart_data_kept(xml, &line, &[]).is_ok());
        for broken in [
            line.replace(r#"<c:marker><c:symbol val="none"/></c:marker>"#, ""),
            line.replace("none", "auto"),
        ] {
            assert!(chart_data_kept(xml, &broken, &[]).is_err());
            assert!(chart_data_kept(&line, &broken, &[]).is_err());
        }
        for (from, to) in [
            ("$B$2", "$B$3"),
            ("<c:v>1<", "<c:v>2<"),
            ("idx val=\"0\"", "idx val=\"1\""),
        ] {
            assert!(
                chart_data_kept(xml, &xml.replace(from, to), &[]).is_err(),
                "{from}"
            );
        }
    }
}
