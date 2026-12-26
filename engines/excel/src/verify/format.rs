//! 设格式之后的独立核对。不借写入器（`format::write`）的任何函数：样式表、表的格子、行、列、窗格都在这里另读一遍，
//! 每格「看起来的样子」从请求自己算（在原来的样子上一处一处叠加），再和新文件逐格、逐行、逐列比。
//! 值和公式用 calamine 读新旧两份比，一格都不许变；别的部件逐字节比。

mod objects;

use super::pkg::Zip;
use super::req::Span;
use crate::addr::{Area, MAX_COL, cell_name, parse_cell};
use crate::error::{Error, Result};
use crate::format::{
    CellFormat, CellLook, FormatRequest, Layout, argb, code_of, parse_cols, parse_rows,
};
use crate::xml::attr;
use calamine::{Data, Reader as _};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Cursor;

type Map = BTreeMap<String, String>;
/// 一张表的值和公式：(行, 列)（从 0 起）→ (值, 公式)。
type Contents = HashMap<(u32, u32), (Data, Option<String>), super::Fast>;

const L: u8 = 1;
const R: u8 = 2;
const T: u8 = 4;
const B: u8 = 8;

/// 内置数字格式的码（ECMA-376 18.8.30）。
pub(super) fn builtin(id: u32) -> Option<&'static str> {
    Some(match id {
        0 => "General",
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        9 => "0%",
        10 => "0.00%",
        11 => "0.00E+00",
        12 => "# ?/?",
        13 => "# ??/??",
        14 => "mm-dd-yy",
        15 => "d-mmm-yy",
        16 => "d-mmm",
        17 => "mmm-yy",
        18 => "h:mm AM/PM",
        19 => "h:mm:ss AM/PM",
        20 => "h:mm",
        21 => "h:mm:ss",
        22 => "m/d/yy h:mm",
        37 => "#,##0 ;(#,##0)",
        38 => "#,##0 ;[Red](#,##0)",
        39 => "#,##0.00;(#,##0.00)",
        40 => "#,##0.00;[Red](#,##0.00)",
        45 => "mm:ss",
        46 => "[h]:mm:ss",
        47 => "mmss.0",
        48 => "##0.0E+0",
        49 => "@",
        _ => return None,
    })
}

/// 一格看起来的样子（比较用的写法）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
struct Look {
    fmt: String,
    /// 字体：子元素名 → 属性（开关类只记有没有）。
    font: BTreeMap<String, Map>,
    fill: String,
    /// 边框：`left`/`right`/`top`/`bottom`/`diagonal`… → `线型:颜色`；`@属性` → 值。
    border: Map,
    align: Map,
    /// xfId、quotePrefix、保护这些。
    rest: Map,
}

fn attrs(e: &BytesStart) -> Map {
    e.attributes()
        .with_checks(false)
        .flatten()
        .filter(|a| !a.key.as_ref().starts_with("xmlns"))
        .map(|a| {
            let key = a.key.local_name().as_ref().to_string();
            let value = quick_xml::escape::unescape(&a.value)
                .map(|v| v.into_owned())
                .unwrap_or_default();
            (key, value)
        })
        .collect()
}

fn num(v: &str) -> String {
    v.trim()
        .parse::<f64>()
        .map_or_else(|_| v.to_string(), |x| format!("{x}"))
}

/// 颜色：自动（`auto`、索引 64、没写）记成 `auto`，rgb 统一大写。
fn color(a: Option<&Map>) -> String {
    let Some(a) = a else { return "auto".into() };
    if a.is_empty()
        || a.get("auto").is_some_and(|v| v == "1" || v == "true")
        || a.get("indexed").is_some_and(|v| v == "64")
    {
        return "auto".into();
    }
    let mut a = a.clone();
    if let Some(rgb) = a.get_mut("rgb") {
        *rgb = rgb.to_ascii_uppercase();
    }
    format!("{a:?}")
}

// ---------- 样式表 ----------

#[derive(Default)]
struct Styles {
    fmts: HashMap<u32, String>,
    fonts: Vec<BTreeMap<String, Map>>,
    fills: Vec<String>,
    borders: Vec<Map>,
    xfs: Vec<(Map, Map, Map)>,
    /// 各段原文：条目的（numFmts、fonts、fills、borders、cellXfs），别的段整段。
    items: BTreeMap<String, Vec<String>>,
    others: BTreeMap<String, String>,
    /// 各段开始标签上的 `count`（没写是 `None`，写坏的当 `usize::MAX`）。
    counts: BTreeMap<String, Option<usize>>,
}

impl Styles {
    fn parse(xml: &str) -> Option<Styles> {
        let mut s = Styles::default();
        let mut r = Reader::from_str(xml);
        let mut path: Vec<String> = vec![];
        let (mut font, mut fill_attrs, mut fill_kids) = (BTreeMap::new(), Map::new(), vec![]);
        let (mut border, mut side): (Map, Option<(String, String, Option<Map>)>) =
            (Map::new(), None);
        let (mut xf, mut align, mut prot) = (Map::new(), Map::new(), Map::new());
        let mut item_start = 0usize;
        let mut section_start = 0usize;
        loop {
            let at = r.buffer_position() as usize;
            let ev = r.read_event().ok()?;
            let (e, empty) = match &ev {
                Event::Start(e) => (Some(e.clone()), false),
                Event::Empty(e) => (Some(e.clone()), true),
                Event::End(_) => (None, false),
                Event::Eof => break,
                _ => continue,
            };
            if let Some(e) = e {
                let name = e.local_name().as_ref().to_string();
                let a = attrs(&e);
                let p: Vec<&str> = path.iter().map(String::as_str).collect();
                match (p.as_slice(), name.as_str()) {
                    ([_], _) => {
                        section_start = at;
                        s.counts.insert(
                            name.clone(),
                            a.get("count")
                                .map(|v| v.trim().parse().unwrap_or(usize::MAX)),
                        );
                    }
                    ([_, "numFmts"], "numFmt") => {
                        item_start = at;
                        if let (Some(id), Some(code)) = (
                            attr(&e, "numFmtId").and_then(|v| v.parse().ok()),
                            attr(&e, "formatCode"),
                        ) {
                            s.fmts.insert(id, code);
                        }
                    }
                    ([_, "dxfs"], "dxf") => item_start = at,
                    ([_, "fonts"], "font") => {
                        item_start = at;
                        font = BTreeMap::new();
                    }
                    ([_, "fonts", "font"], n) => {
                        let off = matches!(a.get("val").map(String::as_str), Some("0" | "false"));
                        match n {
                            "b" | "i" | "strike" | "outline" | "shadow" | "condense" | "extend" => {
                                if !off {
                                    font.insert(n.to_string(), Map::new());
                                }
                            }
                            "u" => {
                                let v = a.get("val").cloned().unwrap_or("single".into());
                                if v != "none" {
                                    font.insert("u".into(), Map::from([("val".into(), v)]));
                                }
                            }
                            "sz" => {
                                let v = num(a.get("val").map_or("", String::as_str));
                                font.insert("sz".into(), Map::from([("val".into(), v)]));
                            }
                            "color" => {
                                font.insert(
                                    "color".into(),
                                    Map::from([("c".into(), color(Some(&a)))]),
                                );
                            }
                            _ => {
                                font.insert(n.to_string(), a.clone());
                            }
                        }
                    }
                    ([_, "fills"], "fill") => {
                        item_start = at;
                        fill_attrs = Map::new();
                        fill_kids = vec![];
                    }
                    ([_, "fills", "fill"], n) => {
                        fill_attrs = a.clone();
                        fill_attrs.insert("@kind".into(), n.to_string());
                    }
                    ([_, "fills", "fill", _, ..], n) => fill_kids.push(format!("{n}{a:?}")),
                    ([_, "borders"], "border") => {
                        item_start = at;
                        border = a
                            .iter()
                            .map(|(k, v)| (format!("@{k}"), v.clone()))
                            .collect();
                    }
                    ([_, "borders", "border"], n) => {
                        let n = match n {
                            "start" => "left",
                            "end" => "right",
                            n => n,
                        };
                        let style = a.get("style").cloned().unwrap_or_default();
                        side = Some((n.to_string(), style, None));
                        if empty {
                            finish_side(&mut border, side.take());
                        }
                    }
                    ([_, "borders", "border", _], "color") => {
                        if let Some(sd) = side.as_mut() {
                            sd.2 = Some(a.clone());
                        }
                    }
                    ([_, "cellXfs"], "xf") => {
                        item_start = at;
                        xf = a.clone();
                        align = Map::new();
                        prot = Map::new();
                    }
                    ([_, "cellXfs", "xf"], "alignment") => {
                        align = a.clone();
                        if let Some(w) = align.remove("wrapText")
                            && (w == "1" || w == "true")
                        {
                            align.insert("wrapText".into(), "1".into());
                        }
                    }
                    ([_, "cellXfs", "xf"], "protection") => prot = a.clone(),
                    _ => {}
                }
                if !empty {
                    path.push(name);
                    continue;
                }
                // 自闭合的条目当场收尾
                let p: Vec<&str> = path.iter().map(String::as_str).collect();
                let end = r.buffer_position() as usize;
                s.close(
                    &p,
                    &name,
                    &xml[item_start..end],
                    (&mut font, &mut fill_attrs, &mut fill_kids),
                    &mut border,
                    (&mut xf, &mut align, &mut prot),
                );
                if p.len() == 1 {
                    s.section(&name, &xml[section_start..end]);
                }
            } else {
                let name = path.pop()?;
                let p: Vec<&str> = path.iter().map(String::as_str).collect();
                let end = r.buffer_position() as usize;
                if p.len() == 1 {
                    s.section(&name, &xml[section_start..end]);
                }
                if p.len() == 3 && p[1] == "borders" {
                    finish_side(&mut border, side.take());
                }
                s.close(
                    &p,
                    &name,
                    &xml[item_start..end],
                    (&mut font, &mut fill_attrs, &mut fill_kids),
                    &mut border,
                    (&mut xf, &mut align, &mut prot),
                );
            }
        }
        Some(s)
    }

    fn close(
        &mut self,
        p: &[&str],
        name: &str,
        raw: &str,
        (font, fill_attrs, fill_kids): (&mut BTreeMap<String, Map>, &mut Map, &mut Vec<String>),
        border: &mut Map,
        (xf, align, prot): (&mut Map, &mut Map, &mut Map),
    ) {
        if p.len() != 2 {
            return;
        }
        let item = match (p[1], name) {
            ("numFmts", "numFmt") => true,
            ("fonts", "font") => {
                self.fonts.push(std::mem::take(font));
                true
            }
            ("fills", "fill") => {
                let kind = fill_attrs.get("@kind").cloned().unwrap_or_default();
                let pattern = fill_attrs
                    .get("patternType")
                    .cloned()
                    .unwrap_or("none".into());
                let canon = if kind == "patternFill" && pattern == "none" {
                    "none".to_string()
                } else if kind == "patternFill" && pattern == "solid" {
                    let fg = fill_kids
                        .iter()
                        .find(|k| k.starts_with("fgColor"))
                        .cloned()
                        .unwrap_or_default();
                    format!("solid {}", fg.to_ascii_uppercase())
                } else {
                    format!("{fill_attrs:?}{fill_kids:?}")
                };
                self.fills.push(canon);
                true
            }
            ("borders", "border") => {
                self.borders.push(std::mem::take(border));
                true
            }
            ("dxfs", "dxf") => true,
            ("cellXfs", "xf") => {
                let mut rest = Map::new();
                for k in ["xfId", "quotePrefix", "pivotButton"] {
                    if let Some(v) = xf.get(k) {
                        rest.insert(k.into(), v.clone());
                    }
                }
                for (k, v) in prot.iter() {
                    rest.insert(format!("protection.{k}"), v.clone());
                }
                let ids: Map = ["numFmtId", "fontId", "fillId", "borderId"]
                    .iter()
                    .map(|k| (k.to_string(), xf.get(*k).cloned().unwrap_or("0".into())))
                    .collect();
                self.xfs.push((ids, std::mem::take(align), rest));
                true
            }
            _ => false,
        };
        if item {
            self.items
                .entry(p[1].to_string())
                .or_default()
                .push(raw.to_string());
        }
    }

    fn section(&mut self, name: &str, raw: &str) {
        if !matches!(
            name,
            "numFmts" | "fonts" | "fills" | "borders" | "cellXfs" | "dxfs"
        ) {
            self.others.insert(name.to_string(), raw.to_string());
        }
    }

    /// 第 `s` 个格子样式看起来的样子；越界的照 0 号（Excel 也这样）。
    fn look(&self, s: u32) -> Option<Look> {
        let (ids, align, rest) = self.xfs.get(s as usize).or_else(|| self.xfs.first())?;
        let id = |k: &str| {
            ids.get(k)
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(0)
        };
        let fmt_id = id("numFmtId") as u32;
        let fmt = self
            .fmts
            .get(&fmt_id)
            .cloned()
            .or_else(|| builtin(fmt_id).map(String::from))
            .unwrap_or_else(|| format!("#{fmt_id}"));
        Some(Look {
            fmt,
            font: self.fonts.get(id("fontId"))?.clone(),
            fill: self.fills.get(id("fillId"))?.clone(),
            border: self.borders.get(id("borderId"))?.clone(),
            align: align.clone(),
            rest: rest.clone(),
        })
    }
}

fn finish_side(border: &mut Map, side: Option<(String, String, Option<Map>)>) {
    if let Some((name, style, c)) = side
        && !style.is_empty()
        && style != "none"
    {
        border.insert(name, format!("{style}:{}", color(c.as_ref())));
    }
}

// ---------- 表 ----------

#[derive(Debug, Clone, PartialEq, Default)]
struct RowInfo {
    style: Option<u32>,
    ht: Option<f64>,
    custom_height: bool,
    other: Map,
}

#[derive(Debug, Clone)]
struct ColInfo {
    min: u32,
    max: u32,
    style: u32,
    width: Option<f64>,
    custom_width: bool,
    other: Map,
}

#[derive(Debug, Clone, PartialEq, Default)]
struct View {
    attrs: Map,
    pane: Option<Map>,
    selections: Vec<Map>,
}

#[derive(Default)]
struct SheetXml {
    cells: HashMap<(u32, u32), u32, super::Fast>,
    rows: BTreeMap<u32, RowInfo>,
    cols: Vec<ColInfo>,
    views: Vec<View>,
    default_width: Option<f64>,
    base_width: Option<u32>,
    merged: Vec<Area>,
    /// 去掉 dimension、sheetViews、cols、sheetData 和表上的对象（`TAIL`）之后的原文。
    rest: String,
    /// 表上的对象：元素名 → 原文（同名的几个连起来）。
    tail: BTreeMap<String, String>,
    /// 根下面一层的元素，照文件里的先后。
    tops: Vec<String>,
}

/// 设格式会改的表尾元素（另读另比，见 `format/objects.rs`）。
const TAIL: &[&str] = &[
    "sheetPr",
    "autoFilter",
    "mergeCells",
    "conditionalFormatting",
    "dataValidations",
    "extLst",
];

fn cut_out(name: &str) -> bool {
    matches!(name, "dimension" | "sheetViews" | "cols" | "sheetData") || TAIL.contains(&name)
}

fn truthy(v: Option<&String>) -> bool {
    v.is_some_and(|v| v == "1" || v == "true")
}

impl SheetXml {
    fn parse(xml: &str) -> Option<SheetXml> {
        let mut s = SheetXml::default();
        let mut r = Reader::from_str(xml);
        let mut path: Vec<String> = vec![];
        let (mut row, mut col) = (0u32, 0u32);
        let mut cut: Vec<(usize, usize)> = vec![];
        let mut top_start = 0usize;
        loop {
            let at = r.buffer_position() as usize;
            let ev = r.read_event().ok()?;
            let (e, empty) = match ev {
                Event::Start(e) => (Some(e), false),
                Event::Empty(e) => (Some(e), true),
                Event::End(_) => (None, false),
                Event::Eof => break,
                _ => continue,
            };
            // 格子和格子里面（大表的大头）：只取格子的 `r`、`s`，不建属性表。路径上记空名字，结束时照常弹出。
            if let Some(e) = &e
                && (path.len() >= 4 || (path.len() == 3 && path[1] == "sheetData"))
            {
                if path.len() == 3 && path[2] == "row" && e.local_name().as_ref() == "c" {
                    let (mut r_at, mut style) = (None, 0u32);
                    for a in e.attributes().with_checks(false).flatten() {
                        if a.key.as_ref().starts_with("xmlns") {
                            continue;
                        }
                        match a.key.local_name().as_ref() {
                            "r" => r_at = Some(a.value),
                            "s" => {
                                style = quick_xml::escape::unescape(&a.value)
                                    .ok()
                                    .and_then(|v| v.parse().ok())
                                    .unwrap_or(0)
                            }
                            _ => {}
                        }
                    }
                    col = match r_at {
                        Some(v) => parse_cell(&quick_xml::escape::unescape(&v).ok()?)?.0,
                        None => col + 1,
                    };
                    s.cells.insert((row, col), style);
                }
                if !empty {
                    path.push(String::new());
                }
                continue;
            }
            let Some(e) = e else {
                let name = path.pop()?;
                if path.len() == 1 && cut_out(&name) {
                    let end = r.buffer_position() as usize;
                    cut.push((top_start, end));
                    if TAIL.contains(&name.as_str()) {
                        s.tail
                            .entry(name)
                            .or_default()
                            .push_str(&xml[top_start..end]);
                    }
                }
                continue;
            };
            let name = e.local_name().as_ref().to_string();
            let a = attrs(&e);
            let p: Vec<&str> = path.iter().map(String::as_str).collect();
            match (p.as_slice(), name.as_str()) {
                ([_], n) => {
                    top_start = at;
                    s.tops.push(n.to_string());
                    if empty && cut_out(n) {
                        let end = r.buffer_position() as usize;
                        cut.push((at, end));
                        if TAIL.contains(&n) {
                            s.tail
                                .entry(n.to_string())
                                .or_default()
                                .push_str(&xml[at..end]);
                        }
                    }
                    if n == "sheetFormatPr" {
                        s.default_width = a.get("defaultColWidth").and_then(|v| v.parse().ok());
                        s.base_width = a.get("baseColWidth").and_then(|v| v.parse().ok());
                    }
                }
                ([_, "sheetViews"], "sheetView") => s.views.push(View {
                    attrs: a,
                    ..View::default()
                }),
                ([_, "sheetViews", "sheetView"], "pane") => {
                    s.views.last_mut()?.pane = Some(a);
                }
                ([_, "sheetViews", "sheetView"], "selection") => {
                    s.views.last_mut()?.selections.push(a);
                }
                ([_, "cols"], "col") => {
                    let n = |k: &str| a.get(k).and_then(|v| v.parse::<u32>().ok());
                    let mut other = a.clone();
                    for k in ["min", "max", "style", "width", "customWidth"] {
                        other.remove(k);
                    }
                    s.cols.push(ColInfo {
                        min: n("min")?,
                        max: n("max")?,
                        style: n("style").unwrap_or(0),
                        width: a.get("width").and_then(|v| v.parse().ok()),
                        custom_width: truthy(a.get("customWidth")),
                        other,
                    });
                }
                ([_, "sheetData"], "row") => {
                    row = match a.get("r") {
                        Some(v) => v.parse().ok()?,
                        None => row + 1,
                    };
                    col = 0;
                    let mut other = a.clone();
                    for k in ["r", "spans", "s", "customFormat", "ht", "customHeight"] {
                        other.remove(k);
                    }
                    s.rows.insert(
                        row,
                        RowInfo {
                            style: truthy(a.get("customFormat"))
                                .then(|| a.get("s").and_then(|v| v.parse().ok()).unwrap_or(0)),
                            ht: a.get("ht").and_then(|v| v.parse().ok()),
                            custom_height: truthy(a.get("customHeight")),
                            other,
                        },
                    );
                }
                ([_, "sheetData", "row"], "c") => {
                    col = match a.get("r") {
                        Some(v) => parse_cell(v)?.0,
                        None => col + 1,
                    };
                    let style = a.get("s").and_then(|v| v.parse().ok()).unwrap_or(0);
                    s.cells.insert((row, col), style);
                }
                (_, "mergeCell") => s.merged.extend(a.get("ref").and_then(|v| Area::parse(v))),
                _ => {}
            }
            if !empty {
                path.push(name);
            }
        }
        cut.sort_unstable();
        let mut at = 0;
        for (start, end) in cut {
            s.rest.push_str(&xml[at..start]);
            at = end;
        }
        s.rest.push_str(&xml[at..]);
        Some(s)
    }

    fn col_at(&self, c: u32) -> Option<&ColInfo> {
        self.cols.iter().find(|x| x.min <= c && c <= x.max)
    }
}

// ---------- 包 ----------

/// 一份工作簿：包（部件用时才解压）、每张表、样式表在哪。
struct Book<'a> {
    zip: Zip<'a>,
    /// (表名, 部件, 是不是工作表)。
    sheets: Vec<(String, Option<String>, bool)>,
    styles: Option<String>,
}

impl<'a> Book<'a> {
    fn open(bytes: &'a [u8], max: u64) -> Result<Book<'a>> {
        let zip = Zip::open(bytes, max)?;
        let sheets = zip
            .sheets()?
            .into_iter()
            .map(|(name, rel)| {
                let work = rel.as_ref().is_some_and(|r| r.kind == "worksheet");
                (name, rel.map(|r| r.target), work)
            })
            .collect();
        let styles = zip
            .rels(&zip.workbook()?)?
            .into_iter()
            .find(|r| r.kind == "styles")
            .and_then(|r| zip.name(&r.target).map(String::from));
        Ok(Book {
            zip,
            sheets,
            styles,
        })
    }

    /// 部件的文字（不是 UTF-8 的字照替换符读）；没有这个部件交 `None`。
    fn text(&self, part: &str) -> Result<Option<String>> {
        Ok(self
            .zip
            .bytes(part)?
            .map(|b| String::from_utf8_lossy(&b).into_owned()))
    }

    fn styles(&self) -> Result<Option<Styles>> {
        match &self.styles {
            Some(p) => Styles::parse(&self.text(p)?.ok_or(Error::VerifyFailed)?)
                .map(Some)
                .ok_or(Error::VerifyFailed),
            None => Ok(None),
        }
    }

    /// 表名 → 第几张（只有一张工作表时可以不写，大小写不同也认）。
    fn find(&self, want: &str) -> Option<usize> {
        let want = want.trim();
        if want.is_empty() {
            let work: Vec<usize> = (0..self.sheets.len())
                .filter(|&i| self.sheets[i].2)
                .collect();
            return (work.len() == 1).then(|| work[0]);
        }
        self.sheets
            .iter()
            .position(|s| s.0 == want)
            .or_else(|| {
                self.sheets
                    .iter()
                    .position(|s| s.0.to_lowercase() == want.to_lowercase())
            })
            .filter(|&i| self.sheets[i].2)
    }

    fn sheet(&self, i: usize) -> Result<SheetXml> {
        let part = self.sheets[i].1.as_deref().ok_or(Error::VerifyFailed)?;
        SheetXml::parse(&self.text(part)?.ok_or(Error::VerifyFailed)?).ok_or(Error::VerifyFailed)
    }
}

// ---------- 期望的样子 ----------

/// 把样子编成号，比较只比号。
#[derive(Default)]
struct Looks {
    list: Vec<Look>,
    ids: HashMap<Look, u32>,
}

impl Looks {
    fn id(&mut self, look: Look) -> u32 {
        if let Some(&i) = self.ids.get(&look) {
            return i;
        }
        self.list.push(look.clone());
        let i = self.list.len() as u32 - 1;
        self.ids.insert(look, i);
        i
    }
}

/// 一张表上每格、每行、每列看起来的样子（编号）。
#[derive(Clone, PartialEq, Debug)]
struct State {
    cells: HashMap<(u32, u32), u32, super::Fast>,
    rows: BTreeMap<u32, Option<u32>>,
    cols: Vec<u32>,
}

impl State {
    fn of(s: &SheetXml, styles: &dyn Fn(u32) -> Result<u32>) -> Result<State> {
        let mut cols = vec![styles(0)?; MAX_COL as usize + 1];
        for c in &s.cols {
            let id = styles(c.style)?;
            for x in c.min..=c.max.min(MAX_COL) {
                cols[x as usize] = id;
            }
        }
        let mut cells = HashMap::with_capacity_and_hasher(s.cells.len(), super::Fast::default());
        for (&p, &st) in &s.cells {
            cells.insert(p, styles(st)?);
        }
        let mut rows = BTreeMap::new();
        for (&r, info) in &s.rows {
            rows.insert(r, info.style.map(styles).transpose()?);
        }
        Ok(State { cells, rows, cols })
    }

    fn effective(&self, row: u32, col: u32) -> u32 {
        self.cells
            .get(&(row, col))
            .copied()
            .or_else(|| self.rows.get(&row).copied().flatten())
            .unwrap_or(self.cols[col as usize])
    }
}

/// 没写 `defaultColWidth` 时的默认列宽，自己用整数像素算：`baseColWidth` 个 7 像素的数字加 5 像素，向上取到
/// 8 像素的整倍数，再换成 1/256 字符。
fn base_width(base: u32) -> f64 {
    let px = (base * 7 + 5).div_ceil(8) * 8;
    (px * 256 / 7) as f64 / 256.0
}

/// 在样子上叠加一处请求（`sides` 是这一格要画的边）。
fn overlay(look: &Look, c: &CellFormat, sides: u8) -> Look {
    let mut l = look.clone();
    if let Some(code) = &c.number_format {
        l.fmt = code_of(code);
    }
    for (flag, name) in [(c.bold, "b"), (c.italic, "i")] {
        match flag {
            Some(true) => {
                l.font.insert(name.into(), Map::new());
            }
            Some(false) => {
                l.font.remove(name);
            }
            None => {}
        }
    }
    match c.underline {
        Some(true) => {
            l.font
                .entry("u".into())
                .or_insert_with(|| Map::from([("val".into(), "single".into())]));
        }
        Some(false) => {
            l.font.remove("u");
        }
        None => {}
    }
    if let Some(size) = c.font_size {
        l.font.insert(
            "sz".into(),
            Map::from([("val".into(), num(&size.to_string()))]),
        );
    }
    match c.font_color.as_deref().and_then(argb).as_deref() {
        Some("") => {
            l.font.remove("color");
        }
        Some(rgb) => {
            let a = Map::from([("rgb".into(), rgb.to_string())]);
            l.font
                .insert("color".into(), Map::from([("c".into(), color(Some(&a)))]));
        }
        None => {}
    }
    match c.fill.as_deref().and_then(argb).as_deref() {
        Some("") => l.fill = "none".into(),
        Some(rgb) => {
            let a = Map::from([("rgb".to_string(), rgb.to_string())]);
            l.fill = format!("solid {}", format!("fgColor{a:?}").to_ascii_uppercase());
        }
        None => {}
    }
    if c.border.as_deref() == Some("none") {
        l.border.clear();
    }
    for (bit, side) in [(L, "left"), (R, "right"), (T, "top"), (B, "bottom")] {
        if sides & bit != 0 {
            l.border.insert(side.into(), "thin:auto".into());
        }
    }
    if let Some(h) = &c.align {
        l.align.insert("horizontal".into(), h.trim().into());
    }
    if let Some(v) = &c.valign {
        l.align.insert("vertical".into(), v.trim().into());
    }
    match c.wrap {
        Some(true) => {
            l.align.insert("wrapText".into(), "1".into());
        }
        Some(false) => {
            l.align.remove("wrapText");
        }
        None => {}
    }
    l
}

/// 一格要画哪几条边：`all` 四条，`bottom` 下边，`outline` 看它在范围的哪条边上。
fn sides_of(c: &CellFormat, area: Option<&Area>, col: u32, row: u32) -> u8 {
    match (c.border.as_deref(), area) {
        (Some("all"), _) => L | R | T | B,
        (Some("bottom"), _) => B,
        (Some("outline"), Some(a)) => {
            (if col == a.first_col { L } else { 0 })
                | (if col == a.last_col { R } else { 0 })
                | (if row == a.first_row { T } else { 0 })
                | (if row == a.last_row { B } else { 0 })
        }
        _ => 0,
    }
}

/// 有界范围碰到合并格就扩，扩到不再变。
fn grow(mut a: Area, merged: &[Area]) -> Area {
    let mut again = true;
    while again {
        again = false;
        for m in merged {
            if m.first_col <= a.last_col
                && m.last_col >= a.first_col
                && m.first_row <= a.last_row
                && m.last_row >= a.first_row
                && !(a.first_col <= m.first_col
                    && a.last_col >= m.last_col
                    && a.first_row <= m.first_row
                    && a.last_row >= m.last_row)
            {
                a = Area {
                    first_col: a.first_col.min(m.first_col),
                    first_row: a.first_row.min(m.first_row),
                    last_col: a.last_col.max(m.last_col),
                    last_row: a.last_row.max(m.last_row),
                };
                again = true;
            }
        }
    }
    a
}

/// calamine 读一张表的值和公式（日期统一成数：改数字格式会让 calamine 把数读成日期）。
fn contents(
    wb: &mut calamine::Xlsx<Cursor<&[u8]>>,
    sheet: &str,
    cancel: Option<&crate::Cancel>,
) -> Result<Contents> {
    let mut out = Contents::default();
    let mut reader = wb
        .worksheet_cells_reader(sheet)
        .map_err(|_| Error::VerifyFailed)?;
    while let Some(c) = reader
        .next_cell_with_formula()
        .map_err(|_| Error::VerifyFailed)?
    {
        if let Some(cancel) = cancel {
            cancel.check()?;
        }
        let value = match Data::from(c.value) {
            Data::Int(i) => Data::Float(i as f64),
            Data::DateTime(d) => Data::Float(d.as_f64()),
            Data::String(s) if s.is_empty() => Data::Empty,
            other => other,
        };
        let formula = c.formula.filter(|s| !s.is_empty());
        if value != Data::Empty || formula.is_some() {
            out.insert((c.pos.0, c.pos.1), (value, formula));
        }
    }
    Ok(out)
}

fn same_width(a: Option<f64>, b: Option<f64>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => (x - y).abs() < 1e-6,
        (None, None) => true,
        _ => false,
    }
}

/// 核对一批格式改动：值和公式一格不变；每格、每行、每列看起来的样子是请求叠加出来的；列宽、行高、冻结对；
/// 原有的样式条目、别的部件一字不变。
pub fn compare(
    before: &[u8],
    after: &[u8],
    request: &FormatRequest,
    open: &crate::Open<'_>,
) -> Result<()> {
    let step = crate::steps::step("核对：改写的部件读得通");
    super::pkg::rewritten_parts_sound(before, after, open.limits.max_part)?;
    drop(step);
    let fail = || Error::VerifyFailed;
    let check = || -> Result<()> {
        if let Some(c) = open.cancel {
            c.check()?;
        }
        Ok(())
    };
    let max = open.limits.max_part;
    let old = Book::open(before, max)?;
    let new = Book::open(after, max)?;
    if old.sheets != new.sheets {
        return Err(fail());
    }
    let old_styles = old.styles()?;
    let new_styles = new.styles()?.ok_or_else(fail)?;
    let plain = styles_kept(old_styles.as_ref(), &new_styles)?;
    let mut looks = Looks::default();
    let new_look = |s: u32, looks: &mut Looks| -> Result<u32> {
        Ok(looks.id(new_styles.look(s).ok_or_else(fail)?))
    };

    // 请求按表分开
    let mut touched: HashSet<usize> = HashSet::new();
    let sheet_of = |name: &str| new.find(name).ok_or_else(fail);
    for name in request.sheets() {
        touched.insert(sheet_of(name)?);
    }
    // 值和公式：只读点到的表。别的表下面 `others_kept` 查部件一字不变、`styles_kept` 查原有的样式条目不变，
    // calamine 读出来一定一样（`docs/design.md` §9「没动的跳过」）。
    let step = crate::steps::step("核对：calamine 比值");
    same_contents(before, after, &old, &touched, open.cancel)?;
    drop(step);
    let workbook = (!request.filter.is_empty())
        .then(|| old.zip.workbook())
        .transpose()?
        .map(|w| old.zip.name(&w).unwrap_or(&w).to_string());
    let step = crate::steps::step("核对：别的部件不变");
    others_kept(
        &old,
        &new,
        &touched,
        old_styles.is_some(),
        workbook.as_deref(),
        open.cancel,
    )?;
    drop(step);
    let mut objs = objects::Ctx::new(before, open, &old_styles, &new_styles)?;

    let mut order: Vec<usize> = touched.into_iter().collect();
    order.sort_unstable();
    for i in order {
        check()?;
        let step = crate::steps::step("核对：解析表（新旧）");
        let a = old.sheet(i)?;
        let b = new.sheet(i)?;
        drop(step);
        let _step = crate::steps::step("核对：叠加、比样子");
        if a.rest != b.rest || !in_order(&b.tops) {
            return Err(fail());
        }
        let on_this = |sheet: &str| new.find(sheet) == Some(i);
        let hidden = objs.sheet(&old.sheets[i].0, i, &a, &b, request, &on_this)?;
        let old_look = |s: u32, looks: &mut Looks| -> Result<u32> {
            let l = match &old_styles {
                Some(st) => st.look(s).ok_or_else(fail)?,
                None => plain.clone(),
            };
            Ok(looks.id(l))
        };
        // 每个用到的样式号先编好号，再按样式号建出原来的样子
        let mut want = {
            let mut ids: HashMap<u32, u32> = HashMap::new();
            let mut need: HashSet<u32> = a.cells.values().copied().collect();
            need.extend(a.cols.iter().map(|c| c.style));
            need.extend(a.rows.values().filter_map(|r| r.style));
            need.insert(0);
            for s in need {
                ids.insert(s, old_look(s, &mut looks)?);
            }
            State::of(&a, &|s| ids.get(&s).copied().ok_or_else(fail))?
        };
        let base0 = old_look(0, &mut looks)?;
        // 一处一处叠加
        let mut memo: HashMap<(u32, usize, u8), u32, super::Fast> = HashMap::default();
        let mut apply = |id: u32, op: usize, c: &CellFormat, sides: u8, looks: &mut Looks| {
            *memo.entry((id, op, sides)).or_insert_with(|| {
                let l = overlay(&looks.list[id as usize], c, sides);
                looks.id(l)
            })
        };
        for (op, c) in request.cells.iter().enumerate() {
            if sheet_of(&c.sheet)? != i {
                continue;
            }
            check()?;
            match Span::parse(&c.range).ok_or_else(fail)? {
                Span::Area(area) => {
                    let area = grow(area, &a.merged);
                    for r in area.first_row..=area.last_row {
                        for col in area.first_col..=area.last_col {
                            let base = want.effective(r, col);
                            let sides = sides_of(c, Some(&area), col, r);
                            let id = apply(base, op, c, sides, &mut looks);
                            want.cells.insert((r, col), id);
                        }
                    }
                }
                Span::Cols(x, y) => {
                    let sides = sides_of(c, None, 0, 0);
                    for col in x..=y {
                        want.cols[col as usize] =
                            apply(want.cols[col as usize], op, c, sides, &mut looks);
                    }
                    for (&(_, col), id) in want.cells.iter_mut() {
                        if (x..=y).contains(&col) {
                            *id = apply(*id, op, c, sides, &mut looks);
                        }
                    }
                    let custom: Vec<(u32, u32)> = want
                        .rows
                        .iter()
                        .filter_map(|(&r, s)| s.map(|s| (r, s)))
                        .collect();
                    for (r, s) in custom {
                        for col in x..=y {
                            if let std::collections::hash_map::Entry::Vacant(e) =
                                want.cells.entry((r, col))
                            {
                                e.insert(apply(s, op, c, sides, &mut looks));
                            }
                        }
                    }
                }
                Span::Rows(x, y) => {
                    let sides = sides_of(c, None, 0, 0);
                    // 原来没有行样式的行：设了列样式的列上要有格子，以列样式为底（行样式会盖住列样式）。
                    let styled: Vec<u32> = (1..=MAX_COL)
                        .filter(|&col| want.cols[col as usize] != base0)
                        .collect();
                    let mut new_cells: Vec<((u32, u32), u32)> = vec![];
                    for r in x..=y {
                        if want.rows.get(&r).copied().flatten().is_some() {
                            continue;
                        }
                        for &col in &styled {
                            if !want.cells.contains_key(&(r, col)) {
                                let id = apply(want.cols[col as usize], op, c, sides, &mut looks);
                                new_cells.push(((r, col), id));
                            }
                        }
                    }
                    for r in x..=y {
                        let base = want.rows.get(&r).copied().flatten().unwrap_or(base0);
                        let id = apply(base, op, c, sides, &mut looks);
                        want.rows.insert(r, Some(id));
                    }
                    for (&(r, _), id) in want.cells.iter_mut() {
                        if (x..=y).contains(&r) {
                            *id = apply(*id, op, c, sides, &mut looks);
                        }
                    }
                    want.cells.extend(new_cells);
                }
            }
        }
        let got = {
            let mut ids: HashMap<u32, u32> = HashMap::new();
            let mut need: HashSet<u32> = b.cells.values().copied().collect();
            need.extend(b.cols.iter().map(|c| c.style));
            need.extend(b.rows.values().filter_map(|r| r.style));
            need.insert(0);
            for s in need {
                ids.insert(s, new_look(s, &mut looks)?);
            }
            State::of(&b, &|s| ids.get(&s).copied().ok_or_else(fail))?
        };
        // 新文件里没有、原来有的格子不行（格子只加不删）
        if a.cells.keys().any(|p| !b.cells.contains_key(p)) {
            return Err(fail());
        }
        for p in want.cells.keys().chain(got.cells.keys()) {
            if want.effective(p.0, p.1) != got.effective(p.0, p.1) {
                return Err(fail());
            }
        }
        if want.cols != got.cols {
            return Err(fail());
        }
        rows_ok(&a, &b, &want, &got, request, &on_this, &hidden)?;
        cols_ok(&a, &b, request, &on_this)?;
        freeze_ok(&a, &b, request, &on_this)?;
    }
    if let Some(wb) = workbook {
        objs.names(
            &old.text(&wb)?.ok_or_else(fail)?,
            &new.text(&wb)?.ok_or_else(fail)?,
            &old.sheets.iter().map(|s| s.0.clone()).collect::<Vec<_>>(),
        )?;
    }
    Ok(())
}

/// 根下面一层的元素照 CT_Worksheet 的先后（认不出的不管）。
fn in_order(tops: &[String]) -> bool {
    let ranks: Vec<usize> = tops
        .iter()
        .filter_map(|t| crate::xml::WORKSHEET_ORDER.iter().position(|o| o == t))
        .collect();
    ranks.windows(2).all(|w| w[0] <= w[1])
}

/// 值和公式：每张工作表 calamine 读出来的一格不变。
fn same_contents(
    before: &[u8],
    after: &[u8],
    old: &Book,
    touched: &HashSet<usize>,
    cancel: Option<&crate::Cancel>,
) -> Result<()> {
    let fail = || Error::VerifyFailed;
    let mut cal_old = calamine::Xlsx::new(Cursor::new(before)).map_err(|_| Error::VerifyFailed)?;
    let mut cal_new = calamine::Xlsx::new(Cursor::new(after)).map_err(|_| Error::VerifyFailed)?;
    if cal_old.sheet_names() != cal_new.sheet_names() {
        return Err(fail());
    }
    for (i, (name, _, work)) in old.sheets.iter().enumerate() {
        if !touched.contains(&i) {
            continue;
        }
        if *work && contents(&mut cal_old, name, cancel)? != contents(&mut cal_new, name, cancel)? {
            return Err(fail());
        }
    }
    Ok(())
}

/// 样式表：原有的条目和别的段一字不变。交新样式表 0 号的样子；原来没有样式表时原来的格子都是这个样子，
/// 它得是平常的样子。
fn styles_kept(old_styles: Option<&Styles>, new_styles: &Styles) -> Result<Look> {
    let fail = || Error::VerifyFailed;
    if let Some(o) = old_styles {
        for (section, items) in &o.items {
            let got = new_styles.items.get(section).ok_or_else(fail)?;
            if got.len() < items.len() || got[..items.len()] != items[..] {
                return Err(fail());
            }
        }
        if o.others != new_styles.others {
            return Err(fail());
        }
    }
    // 加了条目的段：`count` 写了就要等于实际的条数（写错 Excel 会修复）。
    for (section, items) in &new_styles.items {
        let same = old_styles.is_some_and(|o| o.items.get(section) == Some(items));
        if !same
            && let Some(Some(n)) = new_styles.counts.get(section)
            && *n != items.len()
        {
            return Err(fail());
        }
    }
    let plain = new_styles.look(0).ok_or_else(fail)?;
    if old_styles.is_none()
        && (plain.fmt != "General"
            || plain.fill != "none"
            || !plain.border.is_empty()
            || !plain.align.is_empty()
            || plain
                .font
                .keys()
                .any(|k| ["b", "i", "u", "strike"].contains(&k.as_str())))
    {
        return Err(fail());
    }
    Ok(plain)
}

/// 别的部件：改到的表、样式表（原来没有样式表时还有内容类型和关系）以外一字不变，也不多出部件。
/// 一个一个解压了比，不把整份包留在内存里。
fn others_kept(
    old: &Book,
    new: &Book,
    touched: &HashSet<usize>,
    had_styles: bool,
    workbook: Option<&str>,
    cancel: Option<&crate::Cancel>,
) -> Result<()> {
    let fail = || Error::VerifyFailed;
    let mut allowed: HashSet<String> = touched
        .iter()
        .filter_map(|&i| old.sheets[i].1.clone())
        .collect();
    allowed.extend(new.styles.clone());
    allowed.extend(workbook.map(String::from));
    if !had_styles {
        allowed.insert("[Content_Types].xml".into());
        allowed.extend(
            new.zip
                .names
                .iter()
                .filter(|k| k.ends_with(".rels") && k.contains("_rels/"))
                .cloned(),
        );
    }
    for name in &old.zip.names {
        if let Some(c) = cancel {
            c.check()?;
        }
        if !allowed.contains(name)
            && (!new.zip.names.contains(name)
                || (!new.zip.same_raw(&old.zip, name)
                    && old.zip.bytes(name)? != new.zip.bytes(name)?))
        {
            return Err(fail());
        }
    }
    for name in &new.zip.names {
        if !old.zip.names.contains(name) && Some(name) != new.styles.as_ref() {
            return Err(fail());
        }
    }
    Ok(())
}

/// 一张表的行：样式、行高（请求里的和原来的）、别的属性。`on_this` 认请求里点到这张表的。
fn rows_ok(
    a: &SheetXml,
    b: &SheetXml,
    want: &State,
    got: &State,
    request: &FormatRequest,
    on_this: &dyn Fn(&str) -> bool,
    hidden: &BTreeSet<u32>,
) -> Result<()> {
    let fail = || Error::VerifyFailed;
    let mut heights: BTreeMap<u32, f64> = BTreeMap::new();
    for h in request.rows.iter().filter(|h| on_this(&h.sheet)) {
        let (x, y) = parse_rows(&h.rows).ok_or_else(fail)?;
        for r in x..=y {
            heights.insert(r, h.height);
        }
    }
    let rows: HashSet<u32> = want
        .rows
        .keys()
        .chain(got.rows.keys())
        .chain(heights.keys())
        .chain(hidden.iter())
        .copied()
        .collect();
    for r in rows {
        if want.rows.get(&r).copied().flatten() != got.rows.get(&r).copied().flatten() {
            return Err(fail());
        }
        let mut before = a.rows.get(&r).cloned().unwrap_or_default();
        let mut after = b.rows.get(&r).cloned().unwrap_or_default();
        let shut = |x: &mut RowInfo| {
            x.other
                .remove("hidden")
                .is_some_and(|v| v == "1" || v == "true")
        };
        shut(&mut before);
        if shut(&mut after) != hidden.contains(&r) {
            return Err(fail());
        }
        let (ht, custom) = match heights.get(&r) {
            Some(&h) => (Some(h), true),
            None => (before.ht, before.custom_height),
        };
        if !same_width(ht, after.ht) || custom != after.custom_height || before.other != after.other
        {
            return Err(fail());
        }
    }
    Ok(())
}

/// 一张表的列：宽度（请求里的、原来的、默认的）和别的属性。
fn cols_ok(
    a: &SheetXml,
    b: &SheetXml,
    request: &FormatRequest,
    on_this: &dyn Fn(&str) -> bool,
) -> Result<()> {
    let fail = || Error::VerifyFailed;
    let mut widths: HashMap<u32, f64> = HashMap::new();
    for w in request.columns.iter().filter(|w| on_this(&w.sheet)) {
        let (x, y) = parse_cols(&w.cols).ok_or_else(fail)?;
        for c in x..=y {
            widths.insert(c, w.width);
        }
    }
    let default = a
        .default_width
        .unwrap_or_else(|| base_width(a.base_width.unwrap_or(8)));
    for c in 1..=MAX_COL {
        let (x, y) = (a.col_at(c), b.col_at(c));
        let other = |z: Option<&ColInfo>| z.map(|z| z.other.clone()).unwrap_or_default();
        if other(x) != other(y) {
            return Err(fail());
        }
        let got_w = y.and_then(|z| z.width);
        let got_custom = y.is_some_and(|z| z.custom_width);
        let ok = match (widths.get(&c), x) {
            (Some(&w), _) => same_width(Some(w), got_w) && got_custom,
            (None, Some(x)) => same_width(x.width, got_w) && x.custom_width == got_custom,
            (None, None) => !got_custom && (y.is_none() || same_width(Some(default), got_w)),
        };
        if !ok {
            return Err(fail());
        }
    }
    Ok(())
}

/// 一张表的冻结：没要求的视图一字不变；要求了的照最后一处，窗格、活动窗格、选区都对。
fn freeze_ok(
    a: &SheetXml,
    b: &SheetXml,
    request: &FormatRequest,
    on_this: &dyn Fn(&str) -> bool,
) -> Result<()> {
    let fail = || Error::VerifyFailed;
    let freeze = request.freeze.iter().rfind(|f| on_this(&f.sheet));
    let Some(cell) = freeze.map(|f| f.cell.trim()) else {
        return if a.views != b.views {
            Err(fail())
        } else {
            Ok(())
        };
    };
    let pos = if cell.is_empty() {
        None
    } else {
        parse_cell(cell).filter(|p| *p != (1, 1))
    };
    if pos.is_some() && a.views.is_empty() {
        if b.views.len() != 1 {
            return Err(fail());
        }
    } else if a.views.len() != b.views.len() {
        return Err(fail());
    }
    for (k, view) in b.views.iter().enumerate() {
        let mut was = a.views.get(k).map(|v| v.attrs.clone()).unwrap_or_default();
        let mut now = view.attrs.clone();
        if pos.is_some() {
            was.remove("topLeftCell");
            now.remove("topLeftCell");
            if a.views.is_empty() {
                was = now.clone();
            }
        }
        if was != now {
            return Err(fail());
        }
        match pos {
            None => {
                if view.pane.is_some() {
                    return Err(fail());
                }
            }
            Some((c, r)) => {
                let pane = view.pane.as_ref().ok_or_else(fail)?;
                let split = |k: &str| {
                    pane.get(k)
                        .and_then(|v| v.parse::<f64>().ok())
                        .unwrap_or(0.0)
                };
                let active = match (c > 1, r > 1) {
                    (true, true) => "bottomRight",
                    (false, true) => "bottomLeft",
                    _ => "topRight",
                };
                if split("xSplit") != f64::from(c - 1)
                    || split("ySplit") != f64::from(r - 1)
                    || pane.get("state").map(String::as_str) != Some("frozen")
                    || pane.get("topLeftCell") != Some(&cell_name(c, r))
                    || pane.get("activePane").map(String::as_str) != Some(active)
                    || !view
                        .selections
                        .iter()
                        .any(|s| s.get("pane").map(String::as_str) == Some(active))
                {
                    return Err(fail());
                }
            }
        }
    }
    Ok(())
}

// ---------- 读回（测试和验收用） ----------

fn open_sheet<'a>(
    bytes: &'a [u8],
    open: &crate::Open<'_>,
    sheet: &str,
) -> Result<(Book<'a>, usize)> {
    let book = Book::open(bytes, open.limits.max_part)
        .map_err(|_| Error::Damaged { part: "工作簿" })?;
    let i = book.find(sheet).ok_or_else(|| Error::NoSheet {
        name: sheet.into(),
        have: book.sheets.iter().map(|s| s.0.clone()).collect(),
    })?;
    Ok((book, i))
}

/// 图表的字符串缓存可能是按格子的数字格式显示的。一次读出有非 General 格式的格子。
pub(super) fn chart_formats(
    bytes: &[u8],
    sheet: &str,
) -> Result<HashMap<(u32, u32), crate::value::NumKind>> {
    let book = Book::open(bytes, 500 * 1024 * 1024)?;
    let i = book
        .sheets
        .iter()
        .position(|(name, _, work)| *work && name == sheet)
        .ok_or(Error::VerifyFailed)?;
    let s = book.sheet(i)?;
    let Some(styles) = book.styles()? else {
        return Ok(HashMap::new());
    };
    Ok(s.cells
        .iter()
        .filter_map(|(&at, &id)| {
            let id = if id == 0 {
                s.rows
                    .get(&at.0)
                    .and_then(|r| r.style)
                    .or_else(|| s.col_at(at.1).map(|c| c.style))
                    .unwrap_or(0)
            } else {
                id
            };
            let (xf, _, _) = styles.xfs.get(id as usize).or_else(|| styles.xfs.first())?;
            let id = xf
                .get("numFmtId")
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(0);
            let general = styles
                .fmts
                .get(&id)
                .map_or(id == 0, |f| f.eq_ignore_ascii_case("General"));
            let kind = styles.fmts.get(&id).map_or_else(
                || crate::value::builtin_kind(id),
                |code| crate::value::code_kind(code),
            );
            (!general).then_some((at, kind))
        })
        .collect())
}

pub(crate) fn look(
    bytes: &[u8],
    open: &crate::Open<'_>,
    sheet: &str,
    col: u32,
    row: u32,
) -> Result<CellLook> {
    let damaged = || Error::Damaged { part: "样式" };
    let (book, i) = open_sheet(bytes, open, sheet)?;
    let s = book.sheet(i).map_err(|_| damaged())?;
    let styles = book.styles().map_err(|_| damaged())?;
    let id = s
        .cells
        .get(&(row, col))
        .copied()
        .or_else(|| s.rows.get(&row).and_then(|r| r.style))
        .or_else(|| s.col_at(col).map(|c| c.style))
        .unwrap_or(0);
    let Some(styles) = styles else {
        return Ok(CellLook {
            number_format: "General".into(),
            ..CellLook::default()
        });
    };
    let l = styles.look(id).ok_or_else(damaged)?;
    let rgb = |s: &str| {
        let at = s.find("\"RGB\": \"").or_else(|| s.find("\"rgb\": \""))? + 8;
        let hex = s[at..].split('"').next()?;
        Some(format!("#{}", &hex[hex.len().saturating_sub(6)..]))
    };
    let side = |k: &str| {
        l.border
            .get(k)
            .map(|v| v.split(':').next().unwrap_or("").to_string())
    };
    Ok(CellLook {
        number_format: l.fmt.clone(),
        bold: l.font.contains_key("b"),
        italic: l.font.contains_key("i"),
        underline: l.font.contains_key("u"),
        font_size: l
            .font
            .get("sz")
            .and_then(|m| m.get("val"))
            .and_then(|v| v.parse().ok()),
        font_color: l
            .font
            .get("color")
            .and_then(|m| m.get("c"))
            .and_then(|c| rgb(c)),
        fill: l
            .fill
            .strip_prefix("solid ")
            .or_else(|| l.fill.strip_prefix("SOLID "))
            .and_then(rgb),
        align: l.align.get("horizontal").cloned(),
        valign: l.align.get("vertical").cloned(),
        wrap: l.align.contains_key("wrapText"),
        border: [side("left"), side("right"), side("top"), side("bottom")],
    })
}

pub(crate) fn layout(bytes: &[u8], open: &crate::Open<'_>, sheet: &str) -> Result<Layout> {
    let (book, i) = open_sheet(bytes, open, sheet)?;
    let s = book
        .sheet(i)
        .map_err(|_| Error::Damaged { part: "工作表" })?;
    let frozen = s.views.first().and_then(|v| v.pane.as_ref()).and_then(|p| {
        matches!(
            p.get("state").map(String::as_str),
            Some("frozen" | "frozenSplit")
        )
        .then(|| {
            let n = |k: &str| p.get(k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0) as u32;
            cell_name(n("xSplit") + 1, n("ySplit") + 1)
        })
    });
    Ok(Layout {
        widths: s
            .cols
            .iter()
            .filter_map(|c| c.width.map(|w| (c.min, c.max, w)))
            .collect(),
        heights: s
            .rows
            .iter()
            .filter_map(|(&r, info)| info.ht.map(|h| (r, h)))
            .collect(),
        frozen,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Open;
    use crate::edit::{NewSheet, create};
    use crate::format::{ColumnWidth, Freeze, format};
    use std::io::Read as _;
    use std::io::Write;

    #[test]
    fn default_widths_from_base_width() {
        // Excel 写出的：base 8 → 64 像素、base 10 → 80 像素
        assert_eq!(base_width(8), 9.140625);
        assert_eq!(base_width(10), 11.42578125);
        assert_eq!(base_width(1), 2.28515625);
    }

    fn book() -> Vec<u8> {
        let rows = [["项目", "金额"], ["甲", "3"], ["乙", "=B2*2"]];
        create(
            &[NewSheet {
                name: "表".into(),
                rows: rows
                    .iter()
                    .map(|r| r.iter().map(|s| s.to_string()).collect())
                    .collect(),
            }],
            None,
        )
        .unwrap()
        .bytes
        .unwrap()
    }

    /// 把某个部件里的一段字换掉、重新打包（造写坏的输出）。
    fn tampered(data: &[u8], part: &str, from: &str, to: &str) -> Vec<u8> {
        let mut zip = zip::ZipArchive::new(Cursor::new(data)).unwrap();
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let mut hit = false;
        for i in 0..zip.len() {
            let mut f = zip.by_index(i).unwrap();
            let name = f.name().unwrap().to_string();
            let mut text = vec![];
            f.read_to_end(&mut text).unwrap();
            if name == part {
                let xml = String::from_utf8(text).unwrap();
                hit = xml.contains(from);
                text = xml.replacen(from, to, 1).into_bytes();
            }
            w.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            w.write_all(&text).unwrap();
        }
        assert!(hit, "{part} 里没有 {from}");
        w.finish().unwrap().into_inner()
    }

    #[test]
    fn wrong_outputs_are_caught() {
        let source = book();
        let request = FormatRequest {
            cells: vec![CellFormat {
                range: "B2".into(),
                bold: Some(true),
                ..CellFormat::default()
            }],
            columns: vec![ColumnWidth {
                sheet: String::new(),
                cols: "B".into(),
                width: 20.0,
            }],
            freeze: vec![Freeze {
                sheet: String::new(),
                cell: "A2".into(),
            }],
            ..FormatRequest::default()
        };
        let open = Open::new("t.xlsx");
        let good = format(&source, &open, &request).unwrap().bytes.unwrap();
        assert_eq!(compare(&source, &good, &request, &open), Ok(()));
        let sheet = "xl/worksheets/sheet1.xml";
        let styles = "xl/styles.xml";
        for (part, from, to) in [
            (sheet, "<v>3</v>", "<v>4</v>"),                    // 值变了
            (sheet, "<f>B2*2</f>", "<f>B2*3</f>"),              // 公式变了
            (sheet, r#"<c r="B2" s="1""#, r#"<c r="B2""#), // 点名的格子没设上（加粗的样式原来就有，用 1 号）
            (sheet, r#"<c r="A2""#, r#"<c r="A2" s="1""#), // 没点名的格子也变了
            (sheet, r#"width="20""#, r#"width="21""#),     // 列宽不对
            (sheet, r#"ySplit="1""#, r#"ySplit="2""#),     // 冻结不对
            (styles, r#"<sz val="12"/>"#, r#"<sz val="13"/>"#), // 原有的样式条目变了
        ] {
            let bad = tampered(&good, part, from, to);
            assert_eq!(
                compare(&source, &bad, &request, &open),
                Err(Error::VerifyFailed),
                "{from} → {to}"
            );
        }
        // 什么都没改的输出也不放行
        assert_eq!(
            compare(&source, &source, &request, &open),
            Err(Error::VerifyFailed)
        );
    }
}
