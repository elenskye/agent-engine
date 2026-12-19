//! 一份图表部件加内嵌工作簿（`crate::chart::part`、engine-ppt）的核对：系列的引用、缓存和工作簿里的格子是同一份
//! 数据；结构没有 PowerPoint 会修复的写法；换数据时工作簿里别的东西一样没动。自己读一遍，不用写的那边的代码。
use super::chart_doc::{
    axis_sound, cached_name, flat, full, markers_match, prefixes_declared, refs_of, sound,
};
use super::charts::{N, dom};
use super::pkg::Zip;
use super::{Contents, Workbook, close, fail, worksheet};
use crate::Cancel;
use crate::addr::{Area, cell_name};
use crate::error::{Error, Result};
use calamine::{Data, Reader};
use std::collections::{HashMap, HashSet};
use std::io::Cursor;

/// 内嵌工作簿一个部件最多这么大。
const MAX_PART: u64 = 500 * 1024 * 1024;

/// 一份图表部件的结构：轴号成对、系列编号不重、标签位置合图型、前缀都声明了（和 `excel_chart` 同一份规矩）。
/// `ordered` 时再查绘图元素的先后。
pub(crate) fn chart_xml(xml: &str, ordered: bool) -> Result<()> {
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
    for (k, (a, b)) in old.series.iter().zip(&new.series).enumerate() {
        if data(a.n) != data(b.n)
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
        if !markers_match(
            a.n,
            old.plots[a.plot].kind,
            b.n,
            new.plots[b.plot].kind,
            false,
        ) {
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
    formatted: Option<HashSet<(u32, u32)>>,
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
            let formatted = super::format::non_general_cells(self.bytes, &name).ok();
            self.read.insert(
                name.clone(),
                SheetCells {
                    contents: got,
                    formatted,
                },
            );
        }
        Ok(&self.read[&name])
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
    let text = cache.map(|c| c.trim()).filter(|c| !c.is_empty());
    match (text, cell) {
        (None, Data::Empty) => true,
        // 值那一列里的字，Excel 当 0 或缺值画。
        (None, Data::String(_)) if numeric => true,
        (Some(t), Data::String(_)) if numeric => t.parse::<f64>().is_ok_and(|x| x == 0.0),
        // 出错的格子缓存里是 `#N/A` 这类。
        (None, Data::Error(_)) => true,
        (Some(t), Data::Error(e)) => {
            t == e.to_string()
                || (numeric && (t == "#N/A" || t.parse::<f64>().is_ok_and(|x| x == 0.0)))
        }
        (None, _) | (_, Data::Empty) => cache.is_some_and(|c| *c == shown(cell)),
        (Some(t), _) => match (number, t.parse::<f64>()) {
            // 数当文字存时是照格式显示的：常规格式只留十来位，长的写成 `1.23457E+12`。
            (Some(x), Ok(y)) => {
                close(x, y) || !numeric && (formatted || (x - y).abs() <= x.abs() * 1e-5)
            }
            // 数当文字缓存时是显示的样子（`2024年`），照格式排的，这里不排。
            (Some(_), Err(_)) => {
                !numeric && (formatted || matches!(cell, Data::DateTime(_) | Data::Bool(_)))
            }
            (None, _) => cache.is_some_and(|c| c.trim() == shown(cell).trim()),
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
            sheet.formatted.as_ref().is_none_or(|f| f.contains(&at)),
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
    parts(xml, workbook, true, true)
}

/// 同 [`chart_part`]，不管坐标轴的编号。读别人的文件时用：编号是负数的图在 PowerPoint 里照样好好的，不能说成数对不上。
pub fn chart_data(xml: &str, workbook: Option<&[u8]>) -> std::result::Result<(), String> {
    parts(xml, workbook, true, false)
}

/// 同 [`chart_part`]，不看跟着格子走的标题：换数据不碰那一块以外的格子，标题原来就旧了的不怪这次改动。
pub(crate) fn chart_series(xml: &str, workbook: Option<&[u8]>) -> std::result::Result<(), String> {
    parts(xml, workbook, false, true)
}

fn parts(
    xml: &str,
    workbook: Option<&[u8]>,
    with_titles: bool,
    with_axes: bool,
) -> std::result::Result<(), String> {
    let root = dom(xml).ok_or("图表的 XML 读不懂")?;
    let got = full(&root).map_err(|_| "图表的 XML 读不懂")?;
    if with_axes {
        axis_sound(&got).map_err(|_| "图表的坐标轴编号超范围、重复或配对不正确")?;
    }
    let mut book = match workbook {
        None => None,
        Some(bytes) => Some(Cells {
            book: Workbook::new(Cursor::new(bytes)).map_err(|_| "内嵌工作簿读不出来")?,
            read: HashMap::new(),
            bytes,
        }),
    };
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
    let mut wb = Workbook::new(Cursor::new(after)).map_err(|_| Error::VerifyFailed)?;
    let cells = worksheet(&mut wb, sheet, cancel)?;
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
