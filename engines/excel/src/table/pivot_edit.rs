//! 改已有的透视表（`excel_table` 的 `edit_pivots`）：在原来的定义上只换请求里写了的几样，别的（样式、布局、字段的
//! 手动格式、扩展）原样；上次刷新占的格子清掉，缓存设成打开时刷新、记录清空，由 Excel 重新算（同新建）。
//! - 和别的透视表共用缓存的，另写一份自己的缓存，别的透视表一个字节不动；
//! - 数据源的表头和缓存里的字段对不上（换了数据源、加过列）时照现在的表头重排字段，定义里指着字段号的地方跟着换；
//! - 点着去掉了的字段的格式、筛选条件跟着去掉（进提醒）；会断掉又补不上的在动手前拒绝。
//!
//! 写出在 `pivot::write`，核对在 `verify/pivot_edit.rs`（不调这里）。

use super::apply::{State, item, parse_range};
use super::names::SameText;
use super::pivot::{
    self, Source, TableGeom, getpivotdata_users, grand_totals, in_the_way, percent, percent_text,
    sort_scope, sort_text, subtotal, totals_text,
};
use super::{EditPivot, TableRequest};
use crate::addr::{Area, MAX_ROW, cell_name};
use crate::cancel::check;
use crate::edit::Report;
use crate::edit::ooxml::Put;
use crate::error::{Error, Result};
use crate::value::Value;
use crate::xml::patch::parse;
use crate::xml::tree::{Kid, Node};
use crate::xml::{esc_attr, ooxml_unescape, unescape_raw};
use std::collections::HashMap;

const DEF_ORDER: &[&str] = &[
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
    "pivotHierarchies",
    "pivotTableStyleInfo",
    "filters",
    "rowHierarchiesUsage",
    "colHierarchiesUsage",
    "extLst",
];
const FIELD_ORDER: &[&str] = &["items", "autoSortScope", "extLst"];
/// 分组字段里指着别的字段的属性：(属性, 那个字段重排后的位置)。
type Pointer = (&'static str, Option<usize>);

/// 「数值」在 `reference field` 里的写法（-2）。
const DATA_REF: &str = "4294967294";
/// `dataField` 的 x14 扩展（占父级这类显示方式写在里面）。
const DATA_FIELD_EXT: &str = "E15A36E0-9728-4E99-A89B-3F7291B0FE68";

/// 自定义分类汇总：`pivotField` 的属性 → `item t`。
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

/// 这一批别的改动做完以后的样子，找数据源用。
pub(super) struct After<'a> {
    pub tables: &'a [TableGeom],
    pub headers: &'a HashMap<(usize, u32, u32), String>,
    /// 缓存部件 → 这一批里数据源要改的属性（表格对象改名、变回普通区域）。
    pub sources: &'a HashMap<String, Vec<(&'static str, Option<String>)>>,
    pub gone: &'a [usize],
}

/// 规划好的一处改动。
pub(super) struct Edited {
    /// 透视表部件、原来的缓存部件。
    pub part: String,
    pub cache: String,
    /// 原来和别的透视表共用缓存，要另写一份。
    pub split: bool,
    /// 要刷新：清空缓存记录；只改名字的不用。
    pub refresh: bool,
    /// 新的 `worksheetSource`。
    pub source: Option<String>,
    /// 新的 `cacheFields`。
    pub fields: Option<String>,
    prolog: String,
    def: Node,
    /// 要登记的数字格式：(第几个值字段, 格式码)。
    codes: Vec<(usize, String)>,
}

impl Edited {
    pub(super) fn codes(&self) -> impl Iterator<Item = String> + '_ {
        self.codes.iter().map(|c| c.1.clone())
    }

    pub(super) fn set_formats(&mut self, ids: &mut dyn Iterator<Item = u32>) {
        for (i, _) in &self.codes {
            let Some(id) = ids.next() else { return };
            if let Some(d) =
                kid_mut(&mut self.def, "dataFields").and_then(|l| els_mut(l, "dataField").nth(*i))
            {
                if id == 0 {
                    d.unset("numFmtId");
                } else {
                    d.set("numFmtId", &id.to_string());
                }
            }
        }
    }

    /// 透视表部件的全文；`cache_id` 是另写的缓存的号。
    pub(super) fn xml(mut self, cache_id: Option<u32>) -> String {
        if let Some(id) = cache_id {
            self.def.set("cacheId", &id.to_string());
        }
        prefixed(&mut self.def);
        format!("{}{}", self.prolog, self.def.xml())
    }

    /// 缓存定义：打开时刷新，数据源、字段换成新的。`records` 是有没有记录部件（里面清空），`copy` 是另写的一份。
    pub(super) fn cache_xml(&self, xml: &str, records: bool, copy: bool) -> Option<String> {
        let mut root = Node::parse(xml)?;
        root.set("refreshOnLoad", "1");
        if records {
            root.set("recordCount", "0");
        }
        if copy {
            root.unset("uid");
            if records {
                root.set("id", "rId1");
            }
            // 切片器认的号，两份不能一样
            if let Some(ext) = kid_mut(&mut root, "extLst") {
                for e in els_mut(ext, "ext") {
                    for d in els_mut(e, "pivotCacheDefinition") {
                        d.unset("pivotCacheId");
                    }
                }
            }
        }
        let mut swap = |parent: Option<&str>, xml: &Option<String>| -> Option<()> {
            let Some(new) = xml.as_deref() else {
                return Some(());
            };
            let new = Node::parse(new)?;
            let at = match parent {
                Some(p) => kid_mut(&mut root, p)?,
                None => &mut root,
            };
            let name = new.local().to_string();
            let old = kid_mut(at, &name)?;
            *old = new;
            Some(())
        };
        swap(Some("cacheSource"), &self.source)?;
        swap(None, &self.fields)?;
        prefixed(&mut root);
        let start = parse(xml)?.start;
        Some(format!("{}{}", &xml[..start], root.xml()))
    }
}

/// 根元素带前缀的（`x:pivotTableDefinition`），新加的元素也带上。
fn prefixed(root: &mut Node) {
    fn walk(n: &mut Node, pfx: &str) {
        if n.attrs.iter().any(|(k, _)| k == "xmlns") {
            return;
        }
        if !n.name.contains(':') {
            n.name = format!("{pfx}{}", n.name);
        }
        for k in &mut n.kids {
            if let Kid::El(x) = k {
                walk(x, pfx);
            }
        }
    }
    let pfx = root.prefix().to_string();
    if !pfx.is_empty() {
        walk(root, &pfx);
    }
}

/// 做不了的原因，或引擎自己的错误。
enum Stop {
    Why(String),
    Engine(Error),
}

impl From<String> for Stop {
    fn from(s: String) -> Stop {
        Stop::Why(s)
    }
}

impl From<Error> for Stop {
    fn from(e: Error) -> Stop {
        Stop::Engine(e)
    }
}

macro_rules! stop {
    ($($t:tt)*) => { return Err(Stop::Why(format!($($t)*))) };
}

// ---------- 小树 ----------

fn els<'a>(n: &'a Node, name: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
    n.kids.iter().filter_map(move |k| match k {
        Kid::El(x) if x.local() == name => Some(x),
        _ => None,
    })
}

fn els_mut<'a>(n: &'a mut Node, name: &'a str) -> impl Iterator<Item = &'a mut Node> + 'a {
    n.kids.iter_mut().filter_map(move |k| match k {
        Kid::El(x) if x.local() == name => Some(x),
        _ => None,
    })
}

fn kid_mut<'a>(n: &'a mut Node, name: &'a str) -> Option<&'a mut Node> {
    els_mut(n, name).next()
}

fn flag(n: &Node, key: &str) -> Option<bool> {
    n.get(key).map(|v| matches!(v, "1" | "true"))
}

fn num(n: &Node, key: &str) -> Option<i64> {
    n.get(key).and_then(|v| v.parse().ok())
}

fn text(n: &Node, key: &str) -> String {
    unescape_raw(n.get(key).unwrap_or_default())
}

/// 树里（含自己）有没有叫 `name` 的元素。
fn has_inside(n: &Node, name: &str) -> bool {
    n.local() == name
        || n.kids
            .iter()
            .any(|k| matches!(k, Kid::El(x) if has_inside(x, name)))
}

/// 一串同名的子元素，带 `count`；空的交 `None`。
fn list(name: &str, kids: Vec<Node>) -> Option<Node> {
    if kids.is_empty() {
        return None;
    }
    let mut n = Node::new(name);
    n.set("count", &kids.len().to_string());
    n.kids = kids.into_iter().map(Kid::El).collect();
    Some(n)
}

fn put_list(def: &mut Node, name: &str, kids: Vec<Node>) {
    match list(name, kids) {
        Some(n) => def.put(n, DEF_ORDER),
        None => def.remove(name),
    }
}

// ---------- 字段 ----------

/// 缓存里的一个字段和透视表里对应的那个。
#[derive(Clone)]
struct Field {
    /// 原来是第几个；新数据源多出来的没有。
    old: Option<usize>,
    name: String,
    cache: Node,
    pivot: Node,
}

impl Field {
    /// 不是数据源的列（分组加出来的、计算字段）。
    fn extra(&self) -> bool {
        flag(&self.cache, "databaseField") == Some(false)
    }

    fn calculated(&self) -> bool {
        self.cache.get("formula").is_some()
    }

    fn group(&self) -> Option<&Node> {
        self.cache.kid("fieldGroup")
    }

    fn base(&self) -> Option<usize> {
        self.group()
            .and_then(|g| num(g, "base"))
            .map(|b| b as usize)
    }

    /// 透视表里列出项指着的那一串：分组的是分组项，别的是共享项。
    fn shared(&self) -> Vec<&Node> {
        let from = match self.group().and_then(|g| g.kid("groupItems")) {
            Some(g) => Some(g),
            None => self.cache.kid("sharedItems"),
        };
        from.map(|s| {
            s.kids
                .iter()
                .filter_map(|k| match k {
                    Kid::El(n) => Some(n),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
    }

    /// 分类汇总那几项。
    fn subtotal_items(&self) -> Vec<Node> {
        let mut out: Vec<Node> = SUBTOTALS
            .iter()
            .filter(|(k, _)| flag(&self.pivot, k) == Some(true))
            .map(|(_, t)| item_node("t", t))
            .collect();
        if out.is_empty() && flag(&self.pivot, "defaultSubtotal") != Some(false) {
            out.push(item_node("t", "default"));
        }
        out
    }

    /// 重新列项：`n` 个共享项，再加分类汇总。
    fn list_items(&mut self, n: usize) {
        let mut items: Vec<Node> = (0..n).map(|i| item_node("x", &i.to_string())).collect();
        items.extend(self.subtotal_items());
        match list("items", items) {
            Some(l) => self.pivot.put(l, FIELD_ORDER),
            None => self.pivot.remove("items"),
        }
    }

    fn set_shared(&mut self, node: Node) {
        self.cache.remove("sharedItems");
        self.cache.kids.insert(0, Kid::El(node));
    }

    /// 项全都显示出来。
    fn show_all(&mut self) {
        self.pivot.unset("multipleItemSelectionAllowed");
        if let Some(items) = kid_mut(&mut self.pivot, "items") {
            els_mut(items, "item").for_each(|i| i.unset("h"));
        }
    }

    fn some_hidden(&self) -> bool {
        self.pivot
            .kid("items")
            .is_some_and(|l| els(l, "item").any(|i| flag(i, "h") == Some(true)))
    }
}

fn item_node(key: &str, value: &str) -> Node {
    let mut n = Node::new("item");
    n.set(key, value);
    n
}

fn is_text(v: &Value) -> bool {
    matches!(v, Value::Text(_))
}

// ---------- 数据源 ----------

/// 没换数据源时，现在的数据源读成什么：表头、数据在哪。认不出是哪一块的（`OFFSET` 的名称、整行、两列同名）交
/// `None`，照缓存里的字段做。`cached` 是缓存里数据源的字段名。
fn current(
    st: &mut State<'_>,
    ws: &[Option<String>; 3],
    after: &After<'_>,
    cached: &[String],
) -> std::result::Result<Option<Source>, Stop> {
    let (si, area, what) = match ws {
        [Some(name), _, _] => {
            if after.tables.iter().any(|t| t.name.same_text(name)) {
                return Ok(Some(pivot::resolve(
                    st,
                    name,
                    after.tables,
                    after.headers,
                )??));
            }
            let named: Vec<String> = st
                .book
                .defined_names()
                .iter()
                .filter(|d| d.name.same_text(name))
                .map(|d| d.refers_to.clone())
                .collect();
            let [refers] = named.as_slice() else {
                return Ok(None);
            };
            let Some((s, r)) = pivot::split_ref(refers) else {
                return Ok(None);
            };
            match (pivot::sheet_of(st, &s), parse_range(&r)) {
                (Some(si), Some(area)) if !pivot::whole_lines(&r) => (si, area, name.clone()),
                _ => return Ok(None),
            }
        }
        [None, Some(r), Some(s)] => {
            let Some(si) = pivot::sheet_of(st, s) else {
                stop!("数据源那张表「{s}」不在这份文件里：写 source 换一个数据源");
            };
            let area = match parse_range(r) {
                Some(a) => a,
                None => {
                    let cols = r.replace('$', "");
                    let whole = cols.split_once(':').and_then(|(a, b)| {
                        let c = |t: &str| crate::addr::col_number(&t.to_ascii_uppercase());
                        Some((c(a)?, c(b)?))
                    });
                    let Some((a, b)) = whole else {
                        return Ok(None);
                    };
                    Area {
                        first_col: a.min(b),
                        last_col: a.max(b),
                        first_row: 1,
                        last_row: st.sheet(si)?.rows.last().map_or(1, |r| r.row),
                    }
                }
            };
            (si, area, format!("表「{s}」{r}"))
        }
        _ => return Ok(None),
    };
    if area.first_row == area.last_row {
        stop!("数据源 {what} 只有一行：第一行是字段名，下面至少要有一行数据");
    }
    let s = st.sheet(si)?;
    let mut fields: Vec<String> = vec![];
    for (i, c) in (area.first_col..=area.last_col).enumerate() {
        let at = (si, c, area.first_row);
        let cell = s.cell(c, area.first_row);
        let shown = match (after.headers.get(&at), cell) {
            (Some(t), _) => t.clone(),
            (None, Some(x)) if is_text(&x.value) => x.display(),
            // 数、日期的表头：缓存里是照格子的格式写的字，沿用
            (None, Some(x)) if !x.is_blank() => {
                cached.get(i).cloned().unwrap_or_else(|| x.display())
            }
            _ => String::new(),
        };
        if shown.trim().is_empty() {
            stop!(
                "数据源第一行的 {} 是空的，Excel 刷新不了：先用 excel_edit 写上字段名",
                cell_name(c, area.first_row)
            );
        }
        if fields.iter().any(|f| f.same_text(&shown)) {
            return Ok(None);
        }
        fields.push(shown);
    }
    Ok(Some(Source {
        sheet: si,
        first_col: area.first_col,
        rows: (area.first_row + 1, area.last_row),
        fields,
        xml: String::new(),
        text: what,
    }))
}

/// 字段照新的表头重排：同名的沿用（带着共享项和透视表里的设置），多出来的新建，分组加出来的、计算字段排在后面。
fn realigned(
    fields: &[Field],
    heads: &[String],
    def: &Node,
) -> std::result::Result<Vec<Field>, String> {
    // 新字段的布局属性：原来各字段都一样的几样照抄（表格形式的透视表每个字段都写着）
    let mut plain = Node::new("pivotField");
    for key in ["compact", "outline", "subtotalTop", "defaultSubtotal"] {
        let mut own = fields
            .iter()
            .filter(|f| !f.calculated())
            .map(|f| f.pivot.get(key));
        let first = own.next().flatten();
        if let Some(v) = first
            && own.all(|v| v == first)
        {
            plain.set(key, v);
        }
    }
    if plain.get("compact").is_none() && fields.is_empty() && flag(def, "compact") == Some(false) {
        plain.set("compact", "0");
    }
    plain.set("showAll", "0");
    let mut out: Vec<Field> = vec![];
    for h in heads {
        match fields.iter().find(|f| !f.extra() && f.name.same_text(h)) {
            Some(f) => out.push(f.clone()),
            None => {
                let mut cache = Node::new("cacheField");
                cache.set("name", &esc_attr(h));
                cache.set("numFmtId", "0");
                cache.kids.push(Kid::El(Node::new("sharedItems")));
                out.push(Field {
                    old: None,
                    name: h.clone(),
                    cache,
                    pivot: plain.clone(),
                });
            }
        }
    }
    let lost: Vec<&str> = fields
        .iter()
        .filter(|f| !f.extra() && !heads.iter().any(|h| h.same_text(&f.name)))
        .map(|f| f.name.as_str())
        .collect();
    for f in fields.iter().filter(|f| f.extra()) {
        if f.calculated() {
            if !lost.is_empty() {
                return Err(format!(
                    "有计算字段「{}」，新的数据源里又没有字段「{}」，它可能算不出来：请用户在 Excel 里先改计算字段",
                    f.name,
                    lost.join("」「")
                ));
            }
        } else if f
            .base()
            .and_then(|b| fields.get(b))
            .is_none_or(|b| lost.contains(&b.name.as_str()))
        {
            continue;
        }
        if out.iter().any(|x| x.name.same_text(&f.name)) {
            return Err(format!(
                "数据源里的字段「{}」和分组、计算加出来的字段同名：先改数据源的字段名",
                f.name
            ));
        }
        out.push(f.clone());
    }
    // 分组的 par、base 是字段号
    let at = |old: usize| out.iter().position(|f| f.old == Some(old));
    let moved: Vec<[Option<Pointer>; 2]> = out
        .iter()
        .map(|f| {
            ["par", "base"].map(|k| {
                let old = f.group().and_then(|g| num(g, k))?;
                Some((k, at(old as usize)))
            })
        })
        .collect();
    for (f, m) in out.iter_mut().zip(moved) {
        let Some(g) = kid_mut(&mut f.cache, "fieldGroup") else {
            continue;
        };
        for (k, now) in m.into_iter().flatten() {
            match now {
                Some(n) => g.set(k, &n.to_string()),
                None => g.unset(k),
            }
        }
    }
    Ok(out)
}

// ---------- 样子 ----------

/// 给人看的样子，前后对照用。
#[derive(PartialEq)]
struct Look {
    rows: String,
    cols: String,
    values: String,
    filters: String,
    totals: (bool, bool),
    sorts: String,
}

fn function_text(f: Option<&str>) -> &str {
    match f {
        None | Some("sum") => "求和",
        Some("count") => "计数",
        Some("average") => "平均值",
        Some("max") => "最大值",
        Some("min") => "最小值",
        Some(x) => x,
    }
}

fn axis_of(def: &Node, name: &str) -> Vec<i64> {
    def.kid(name)
        .map(|l| els(l, "field").filter_map(|f| num(f, "x")).collect())
        .unwrap_or_default()
}

fn data_fields(def: &Node) -> Vec<Node> {
    def.kid("dataFields")
        .map(|l| els(l, "dataField").cloned().collect())
        .unwrap_or_default()
}

fn page_fields(def: &Node) -> Vec<Node> {
    def.kid("pageFields")
        .map(|l| els(l, "pageField").cloned().collect())
        .unwrap_or_default()
}

fn totals_of(def: &Node) -> (bool, bool) {
    let on = |k: &str| flag(def, k) != Some(false);
    (on("colGrandTotals"), on("rowGrandTotals"))
}

/// 按值排序的那个值字段（`autoSortScope` 里点的）。
fn scope_measure(pivot: &Node) -> Option<usize> {
    let area = pivot.kid("autoSortScope")?.kid("pivotArea")?;
    let refs = area.kid("references")?;
    let r = els(refs, "reference").find(|r| r.get("field") == Some(DATA_REF))?;
    num(r.kid("x")?, "v").map(|v| v as usize)
}

fn look(def: &Node, fields: &[Field], codes: &[(usize, String)]) -> Look {
    let name = |x: i64| -> Option<String> {
        usize::try_from(x)
            .ok()
            .and_then(|x| fields.get(x))
            .map(|f| f.name.clone())
    };
    let axis = |list: &str| -> String {
        axis_of(def, list)
            .into_iter()
            .filter_map(name)
            .collect::<Vec<_>>()
            .join(" › ")
    };
    let data = data_fields(def);
    let values: Vec<String> = data
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let mut how = vec![format!(
                "{} {}",
                num(d, "fld").and_then(name).unwrap_or_default(),
                function_text(d.get("subtotal"))
            )];
            let p = percent_text(d.get("showDataAs"));
            if !p.is_empty() {
                how.push(p.into());
            }
            if let Some((_, c)) = codes.iter().find(|c| c.0 == i) {
                how.push(if c.is_empty() {
                    "常规".into()
                } else {
                    c.clone()
                });
            }
            format!("{}（{}）", text(d, "name"), how.join("，"))
        })
        .collect();
    let filters: Vec<String> = page_fields(def)
        .iter()
        .filter_map(|p| {
            let f = fields.get(num(p, "fld")? as usize)?;
            let picked = num(p, "item").and_then(|i| {
                let at = els(f.pivot.kid("items")?, "item").nth(i as usize)?;
                let shared = f.shared();
                let s = shared.get(num(at, "x")? as usize)?;
                Some(item_text(s))
            });
            Some(match picked {
                Some(v) => format!("{} = {v}", f.name),
                None if f.some_hidden() => format!("{}（选了几项）", f.name),
                None => f.name.clone(),
            })
        })
        .collect();
    let sorts: Vec<String> = axis_of(def, "rowFields")
        .into_iter()
        .chain(axis_of(def, "colFields"))
        .filter_map(|x| fields.get(usize::try_from(x).ok()?))
        .filter_map(|f| {
            let desc = match f.pivot.get("sortType") {
                Some("ascending") => false,
                Some("descending") => true,
                _ => return None,
            };
            let by = scope_measure(&f.pivot)
                .and_then(|i| data.get(i))
                .map(|d| text(d, "name"));
            Some(sort_text(&f.name, desc, by.as_deref()))
        })
        .collect();
    Look {
        rows: axis("rowFields"),
        cols: axis("colFields"),
        values: values.join("、"),
        filters: filters.join("、"),
        totals: totals_of(def),
        sorts: sorts.join("、"),
    }
}

/// 共享项给人看的字。
fn item_text(n: &Node) -> String {
    let v = text(n, "v");
    match n.local() {
        "d" => v.split('T').next().unwrap_or_default().to_string(),
        "m" => "（空白）".into(),
        "b" => if v == "1" { "TRUE" } else { "FALSE" }.into(),
        _ => v,
    }
}

/// 两个共享项是不是同一个值（文字不分大小写，数按数比）。
fn same_item(a: &Node, b: &Node) -> bool {
    if a.local() != b.local() {
        return false;
    }
    let (x, y) = (text(a, "v"), text(b, "v"));
    match a.local() {
        "n" => matches!((x.parse::<f64>(), y.parse::<f64>()), (Ok(x), Ok(y)) if x == y),
        _ => x.same_text(&y),
    }
}

/// 前后不一样的几样：（改之前, 改之后, 一行里的写法）。
fn differences(was: &Look, now: &Look) -> (Vec<String>, Vec<String>, Vec<String>) {
    let or = |s: &str| if s.is_empty() { "无" } else { s }.to_string();
    let mut out = (vec![], vec![], vec![]);
    for (label, a, b) in [
        ("行", or(&was.rows), or(&now.rows)),
        ("列", or(&was.cols), or(&now.cols)),
        ("值", or(&was.values), or(&now.values)),
        ("筛选", or(&was.filters), or(&now.filters)),
        (
            "总计",
            totals_text(was.totals).into(),
            totals_text(now.totals).into(),
        ),
        ("排序", or(&was.sorts), or(&now.sorts)),
    ] {
        if a != b {
            out.2.push(format!("{label} {a} → {b}"));
            out.0.push(format!("{label} {a}"));
            out.1.push(format!("{label} {b}"));
        }
    }
    out
}

// ---------- 值字段 ----------

/// 原来的显示名是不是照字段和算法起的（换了算法就要跟着换）。
fn auto_name(name: &str, field: &str, function: Option<&str>) -> bool {
    let tail = |rest: &str| rest.is_empty() || rest.parse::<u32>().is_ok();
    if let Ok((_, label)) = subtotal(function)
        && let Some(rest) = name.strip_prefix(&format!("{label}:{field}"))
    {
        return tail(rest);
    }
    let english = match function {
        None => "Sum of ",
        Some("count") => "Count of ",
        Some("average") => "Average of ",
        Some("max") => "Max of ",
        Some("min") => "Min of ",
        _ => return false,
    };
    name.strip_prefix(english)
        .and_then(|r| r.strip_prefix(field))
        .is_some_and(tail)
}

/// 请求的值字段配原来的哪一个：先显示名一样的，再同一个字段、同一种算法的，再同一个字段的。
fn claims(
    want: &[(usize, Option<&'static str>, bool, Option<&str>)],
    old: &[(Option<usize>, Option<String>, String)],
) -> Vec<Option<usize>> {
    let mut out: Vec<Option<usize>> = vec![None; want.len()];
    for pass in 0..3 {
        for (i, (field, sub, said, name)) in want.iter().enumerate() {
            if out[i].is_some() {
                continue;
            }
            let hit = (0..old.len()).find(|j| {
                let (f, s, n) = &old[*j];
                *f == Some(*field)
                    && !out.contains(&Some(*j))
                    && match pass {
                        0 => name.is_some_and(|x| n.same_text(x)),
                        1 => !said || s.as_deref() == *sub,
                        _ => true,
                    }
            });
            out[i] = hit;
        }
    }
    out
}

// ---------- 规划 ----------

struct Done {
    edited: Edited,
    text: String,
    before: String,
    after: String,
    warnings: Vec<String>,
}

pub(super) fn plan(
    st: &mut State<'_>,
    req: &TableRequest,
    after: &After<'_>,
    report: &mut Report,
    cells: &mut Vec<(String, u32, u32, Put)>,
) -> Result<Vec<Edited>> {
    let mut out: Vec<Edited> = vec![];
    // 这一批改了的、铺开多大不知道的：(表, 名字)
    let mut growing: Vec<(usize, String)> = vec![];
    let names: Vec<String> = st.pivots.iter().map(|p| p.name.clone()).collect();
    let mut touched: Vec<usize> = vec![];
    // 名字一律按改之前的找
    let found: Vec<_> = req
        .edit_pivots
        .iter()
        .map(|e| pivot::locate(st, &e.pivot, &e.sheet))
        .collect();
    for ((j, e), found) in req.edit_pivots.iter().enumerate().zip(found) {
        check(st.cancel)?;
        let k = match found {
            Ok(k) => k,
            Err(why) => {
                report.reject(item("edit_pivots", j, e.sheet.trim(), e.pivot.trim()), why);
                continue;
            }
        };
        let sheet = st.sheets[st.pivots[k].sheet].name.clone();
        let it = item("edit_pivots", j, &sheet, &names[k]);
        if touched.contains(&k) || after.gone.contains(&k) {
            report.reject(it, format!("透视表「{}」在一批里出现了两次", names[k]));
            continue;
        }
        touched.push(k);
        match one(st, k, e, after, &mut growing, cells) {
            Ok(done) => {
                report.done(it.before(done.before).after(done.after), done.text);
                if done.edited.refresh && !req.recalc {
                    report.warn("edit_pivots", j, format!(
                        "透视表「{}」的格子要 Excel 打开时刷新才有数（引擎不汇总）；要现在看结果写 recalc=true",
                        st.pivots[k].name
                    ));
                }
                for w in done.warnings {
                    report.warn("edit_pivots", j, w);
                }
                out.push(done.edited);
            }
            Err(Stop::Why(why)) => report.reject(it, why),
            Err(Stop::Engine(e)) => return Err(e),
        }
    }
    Ok(out)
}

fn unreadable(name: &str) -> String {
    format!("透视表「{name}」的定义读不懂，改不了：请用户在 Excel 里改")
}

fn one(
    st: &mut State<'_>,
    k: usize,
    e: &EditPivot,
    after: &After<'_>,
    growing: &mut Vec<(usize, String)>,
    cells: &mut Vec<(String, u32, u32, Put)>,
) -> std::result::Result<Done, Stop> {
    let (name, si, part) = {
        let p = &st.pivots[k];
        (p.name.clone(), p.sheet, p.part.clone())
    };
    let sheet = st.sheets[si].name.clone();
    if st.pivots[k].linked {
        stop!(
            "透视表「{name}」连着数据透视图、切片器或日程表，改了它们可能对不上：请用户在 Excel 里改，或先删掉它们"
        );
    }
    if st.sheet(si)?.protected {
        stop!("表「{sheet}」设了保护，不能改上面的透视表「{name}」");
    }
    let xml = st.pkg.read(&part)?.ok_or_else(|| unreadable(&name))?;
    let mut def = Node::parse(&xml).ok_or_else(|| unreadable(&name))?;
    let prolog = parse(&xml)
        .map(|r| xml[..r.start].to_string())
        .unwrap_or_default();

    // 名字
    let to = e.to.as_deref().map(str::trim).filter(|t| !t.is_empty());
    if let Some(to) = to {
        if to.chars().count() > 255 {
            stop!("透视表名「{to}」太长：最多 255 个字");
        }
        let taken = st.pivots.iter().enumerate().any(|(i, p)| {
            i != k && p.sheet == si && !after.gone.contains(&i) && p.name.same_text(to)
        });
        if taken {
            stop!("「{sheet}」上已经有叫「{to}」的透视表");
        }
        def.set("name", &esc_attr(to));
    }
    let reshaped = e.source.is_some()
        || e.rows.is_some()
        || e.columns.is_some()
        || e.values.is_some()
        || e.filters.is_some()
        || e.grand_totals.is_some()
        || e.sort.is_some();
    let Some(cache_part) = st.pivots[k].cache.clone() else {
        stop!("{}", unreadable(&name));
    };
    if !reshaped {
        let Some(to) = to.filter(|t| *t != name) else {
            stop!("透视表「{name}」没说改什么：写 name（新名字）或 pivot 里的几样");
        };
        st.pivots[k].name = to.to_string();
        return Ok(Done {
            edited: Edited {
                part,
                cache: cache_part,
                split: false,
                refresh: false,
                source: None,
                fields: None,
                prolog,
                def,
                codes: vec![],
            },
            text: format!("透视表「{name}」改名为「{to}」"),
            before: name,
            after: to.to_string(),
            warnings: vec![],
        });
    }

    // 缓存
    let cxml = st.pkg.read(&cache_part)?.ok_or_else(|| unreadable(&name))?;
    let cache = Node::parse(&cxml).ok_or_else(|| unreadable(&name))?;
    let source = cache.kid("cacheSource");
    let ws = source.and_then(|s| s.kid("worksheetSource"));
    let local = source.is_some_and(|s| matches!(s.get("type"), None | Some("worksheet")))
        && ws.is_some_and(|w| !w.attrs.iter().any(|(k, _)| k.ends_with(":id")))
        && cache.kid("cacheHierarchies").is_none();
    let Some(ws) = ws.filter(|_| local) else {
        stop!(
            "透视表「{name}」的数据来自外部、数据模型或多重合并，引擎改不了：请用户在 Excel 里改"
        );
    };
    if flag(&cache, "enableRefresh") == Some(false) {
        stop!("透视表「{name}」的缓存设了不许刷新，改了出不来数：请用户在 Excel 里改");
    }
    if cache.kid("calculatedItems").is_some() {
        stop!("透视表「{name}」有计算项，引擎改不了：请用户在 Excel 里改，或先删掉计算项");
    }
    let mut at = ["name", "ref", "sheet"].map(|k| ws.get(k).map(unescape_raw));
    for (key, v) in after.sources.get(&cache_part).into_iter().flatten() {
        if let Some(i) = ["name", "ref", "sheet"].iter().position(|x| x == key) {
            at[i] = v.clone();
        }
    }
    let cached: Vec<Node> = cache
        .kid("cacheFields")
        .map(|l| els(l, "cacheField").cloned().collect())
        .unwrap_or_default();
    let shown: Vec<Node> = def
        .kid("pivotFields")
        .map(|l| els(l, "pivotField").cloned().collect())
        .unwrap_or_default();
    if cached.is_empty() || cached.len() != shown.len() {
        stop!("{}", unreadable(&name));
    }
    let old_fields: Vec<Field> = cached
        .into_iter()
        .zip(shown)
        .enumerate()
        .map(|(i, (cache, pivot))| Field {
            old: Some(i),
            name: ooxml_unescape(&text(&cache, "name")),
            cache,
            pivot,
        })
        .collect();
    let db: Vec<String> = old_fields
        .iter()
        .filter(|f| !f.extra())
        .map(|f| f.name.clone())
        .collect();
    let was = look(&def, &old_fields, &[]);
    let old_rows = axis_of(&def, "rowFields");
    let old_cols = axis_of(&def, "colFields");
    let old_pages = page_fields(&def);
    let old_data = data_fields(&def);

    // 数据源和字段
    let given = e.source.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let src = match given {
        Some(t) => Some(pivot::resolve(st, t, after.tables, after.headers)??),
        None => current(st, &at, after, &db)?,
    };
    let same_heads = src.as_ref().is_none_or(|s| {
        s.fields.len() == db.len() && s.fields.iter().zip(&db).all(|(a, b)| a.same_text(b))
    });
    let mut fields = match &src {
        Some(s) if !same_heads => realigned(&old_fields, &s.fields, &def)?,
        _ => old_fields.clone(),
    };
    let mut fields_changed = !same_heads;
    let now_at = |old: i64, fields: &[Field]| -> Option<usize> {
        let old = usize::try_from(old).ok()?;
        fields.iter().position(|f| f.old == Some(old))
    };
    let lost = |old: i64, what: &str| {
        Stop::Why(format!(
            "{what}字段「{}」不在数据源里了：把 {what} 也写上",
            usize::try_from(old)
                .ok()
                .and_then(|x| old_fields.get(x))
                .map_or("", |f| f.name.as_str())
        ))
    };
    let find = |n: &str, fields: &[Field], axis: bool| -> std::result::Result<usize, Stop> {
        let n = n.trim();
        match fields.iter().position(|f| f.name.same_text(n)) {
            Some(i) if axis && fields[i].calculated() => {
                Err(Stop::Why(format!("「{n}」是计算字段，只能放在 values")))
            }
            Some(i) => Ok(i),
            None => Err(Stop::Why(format!(
                "数据源里没有字段「{n}」：有 {}",
                fields
                    .iter()
                    .map(|f| f.name.as_str())
                    .collect::<Vec<_>>()
                    .join("、")
            ))),
        }
    };

    // 行、列
    let axis = |ask: &Option<Vec<String>>,
                old: &[i64],
                what: &str,
                fields: &[Field]|
     -> std::result::Result<Vec<usize>, Stop> {
        match ask {
            Some(list) => list.iter().map(|n| find(n, fields, true)).collect(),
            None => old
                .iter()
                .filter(|x| **x >= 0)
                .map(|x| now_at(*x, fields).ok_or_else(|| lost(*x, what)))
                .collect(),
        }
    };
    let rows = axis(&e.rows, &old_rows, "rows ", &fields)?;
    let cols = axis(&e.columns, &old_cols, "columns ", &fields)?;

    // 筛选
    // (字段, 原来的那一条, 要选的值)
    let mut pages: Vec<(usize, Option<Node>, Option<String>)> = vec![];
    match &e.filters {
        None => {
            for p in &old_pages {
                let x = num(p, "fld").unwrap_or(-1);
                let f = now_at(x, &fields).ok_or_else(|| lost(x, "filters "))?;
                pages.push((f, Some(p.clone()), None));
            }
        }
        Some(list) => {
            for f in list {
                let i = find(&f.field, &fields, true)?;
                let old = old_pages
                    .iter()
                    .find(|p| num(p, "fld").and_then(|x| now_at(x, &fields)) == Some(i))
                    .cloned();
                pages.push((i, old, f.value.as_deref().map(|v| v.trim().to_string())));
            }
        }
    }
    // 同一个字段只能放一处
    let all: Vec<(usize, &str, bool)> = rows
        .iter()
        .map(|f| (*f, "rows", e.rows.is_some()))
        .chain(cols.iter().map(|f| (*f, "columns", e.columns.is_some())))
        .chain(pages.iter().map(|p| (p.0, "filters", e.filters.is_some())))
        .collect();
    for (i, (f, here, said)) in all.iter().enumerate() {
        if let Some((_, there, said2)) = all[..i].iter().find(|x| x.0 == *f) {
            let kept = if !said {
                Some(here)
            } else if !said2 {
                Some(there)
            } else {
                None
            };
            match kept {
                Some(w) => stop!(
                    "字段「{}」现在还在 {w} 里：把 {w} 也写上（去掉它）",
                    fields[*f].name
                ),
                None => stop!("字段「{}」在行、列、筛选里只能放一处", fields[*f].name),
            }
        }
    }

    // 值
    let old_slots: Vec<(Option<usize>, Option<String>, String)> = old_data
        .iter()
        .map(|d| {
            let f = num(d, "fld").and_then(|x| now_at(x, &fields));
            let sub = d.get("subtotal").filter(|s| *s != "sum");
            (f, sub.map(str::to_string), text(d, "name"))
        })
        .collect();
    let mut codes: Vec<(usize, String)> = vec![];
    let mut warnings: Vec<String> = vec![];
    let mut data: Vec<Node> = vec![];
    // 新的第几个值字段是原来的第几个
    let mut from: Vec<Option<usize>> = vec![];
    match &e.values {
        None => {
            for (d, slot) in old_data.iter().zip(&old_slots) {
                let x = num(d, "fld").unwrap_or(-1);
                let f = slot.0.ok_or_else(|| lost(x, "values "))?;
                let mut d = d.clone();
                d.set("fld", &f.to_string());
                data.push(d);
            }
            from = (0..data.len()).map(Some).collect();
        }
        Some(list) => {
            let mut want = vec![];
            for v in list {
                let f = find(&v.field, &fields, false)?;
                let (sub, _) = subtotal(v.function.as_deref())?;
                let said = v.function.as_deref().is_some_and(|x| !x.trim().is_empty());
                if fields[f].calculated() && sub.is_some() {
                    stop!("「{}」是计算字段，function 只能是 sum", fields[f].name);
                }
                let n = v.name.as_deref().map(str::trim).filter(|n| !n.is_empty());
                want.push((f, sub, said, n));
            }
            let claimed = claims(&want, &old_slots);
            let mut names: Vec<Option<String>> = vec![];
            for (i, v) in list.iter().enumerate() {
                let (f, sub, said, n) = want[i];
                let old = claimed[i];
                let mut d = match old {
                    Some(j) => old_data[j].clone(),
                    None => {
                        let mut d = Node::new("dataField");
                        d.set("name", "");
                        d
                    }
                };
                let had: Option<String> = d.get("subtotal").map(str::to_string);
                d.set("fld", &f.to_string());
                let turned = old.is_some() && said && had.as_deref().filter(|h| *h != "sum") != sub;
                if said || old.is_none() {
                    match sub {
                        Some(s) => d.set("subtotal", s),
                        None => d.unset("subtotal"),
                    }
                }
                if old.is_none() {
                    d.set("baseField", "0");
                    d.set("baseItem", "0");
                }
                names.push(match (n, old) {
                    (Some(n), _) => Some(n.to_string()),
                    (None, Some(j)) => {
                        let was = &old_slots[j].2;
                        let auto = auto_name(was, &fields[f].name, old_slots[j].1.as_deref());
                        if turned && auto {
                            None
                        } else {
                            if turned {
                                warnings.push(format!(
                                    "值字段「{was}」换了算法，显示名没改：要改写 name"
                                ));
                            }
                            Some(was.clone())
                        }
                    }
                    (None, None) => None,
                });
                let code = v.number_format.as_deref().map(str::trim);
                if let Some(p) = percent(v.percent_of.as_deref())? {
                    let was = d.get("showDataAs").unwrap_or("normal").to_string();
                    d.set("baseField", "0");
                    d.set("baseItem", "0");
                    if let Some(x) = kid_mut(&mut d, "extLst") {
                        x.kids.retain(|k| {
                            !matches!(k, Kid::El(x) if x.get("uri")
                                .is_some_and(|u| u.to_ascii_uppercase().contains(DATA_FIELD_EXT)))
                        });
                        if x.kids.is_empty() {
                            d.remove("extLst");
                        }
                    }
                    match p {
                        Some(p) => {
                            d.set("showDataAs", p);
                            if code.is_none() && !was.starts_with("percent") {
                                d.set("numFmtId", "10");
                            }
                        }
                        None => {
                            d.unset("showDataAs");
                            if code.is_none() && matches!(d.get("numFmtId"), Some("9" | "10")) {
                                d.unset("numFmtId");
                            }
                        }
                    }
                }
                match code {
                    Some("") => {
                        d.unset("numFmtId");
                        codes.push((i, String::new()));
                    }
                    Some(c) => codes.push((i, c.to_string())),
                    None => {}
                }
                data.push(d);
                from.push(old);
            }
            // 显示名：写了的、沿用的先占，再起默认的
            for i in 0..names.len() {
                let Some(n) = &names[i] else { continue };
                if let Some(f) = fields.iter().find(|f| f.name.same_text(n)) {
                    stop!(
                        "显示名「{n}」和字段「{}」同名：换个名字，如「{}合计」",
                        f.name,
                        f.name
                    );
                }
                if names[..i].iter().flatten().any(|x| x.same_text(n)) {
                    stop!("两个值字段都叫「{n}」：换个名字");
                }
            }
            for i in 0..names.len() {
                if names[i].is_none() {
                    let sub = data[i].get("subtotal").map(str::to_string);
                    let (_, label) = subtotal(sub.as_deref())?;
                    let base = format!("{label}:{}", fields[want[i].0].name);
                    let free = |n: &str| {
                        !names.iter().flatten().any(|x| x.same_text(n))
                            && !fields.iter().any(|f| f.name.same_text(n))
                    };
                    let name = std::iter::once(base.clone())
                        .chain((2..).map(|k| format!("{base}{k}")))
                        .find(|n| free(n));
                    names[i] = name;
                }
                data[i].set("name", &esc_attr(names[i].as_deref().unwrap_or_default()));
            }
        }
    }
    if rows.is_empty() && cols.is_empty() && data.is_empty() {
        stop!("透视表「{name}」的行、列、值至少留一样");
    }
    // 显示方式以哪个字段为准
    for d in &mut data {
        let base = num(d, "baseField").unwrap_or(0);
        match now_at(base, &fields) {
            Some(b) => {
                if !same_heads && d.get("baseField").is_some() {
                    d.set("baseField", &b.to_string());
                }
            }
            None if matches!(
                d.get("showDataAs"),
                Some("difference" | "percent" | "percentDiff" | "runTotal")
            ) =>
            {
                stop!(
                    "值字段「{}」的显示方式以字段「{}」为准，它不在数据源里了：把 values 也写上，percent_of 写 none",
                    text(d, "name"),
                    old_fields
                        .get(base as usize)
                        .map_or("", |f| f.name.as_str())
                );
            }
            None => d.set("baseField", "0"),
        }
    }
    let measure = |old: i64| from.iter().position(|f| *f == usize::try_from(old).ok());

    // 放上来的字段：轴、列项
    let mut reset: Vec<usize> = vec![];
    let discrete: Vec<usize> = fields
        .iter()
        .filter(|f| f.group().is_some_and(|g| g.kid("discretePr").is_some()))
        .filter_map(Field::base)
        .collect();
    for (i, f) in fields.iter_mut().enumerate() {
        let axis = if rows.contains(&i) {
            Some("axisRow")
        } else if cols.contains(&i) {
            Some("axisCol")
        } else if pages.iter().any(|p| p.0 == i) {
            Some("axisPage")
        } else {
            None
        };
        match axis {
            Some(a) => {
                f.pivot.set("axis", a);
                if f.pivot.kid("items").is_none() {
                    if f.group().is_some() || discrete.contains(&i) {
                        let n = f.shared().len();
                        f.list_items(n);
                    } else {
                        // 没列过项的字段：项由 Excel 刷新时列（同新建）
                        if f.cache.kid("sharedItems") != Some(&Node::new("sharedItems")) {
                            f.set_shared(Node::new("sharedItems"));
                            fields_changed = true;
                        }
                        f.list_items(0);
                    }
                }
            }
            None => f.pivot.unset("axis"),
        }
        if data.iter().any(|d| num(d, "fld") == Some(i as i64)) {
            f.pivot.set("dataField", "1");
        } else {
            f.pivot.unset("dataField");
        }
    }
    let mut page_nodes: Vec<Node> = vec![];
    let mut picked = false;
    for (i, old, value) in &pages {
        let mut p = old.clone().unwrap_or_else(|| {
            let mut p = Node::new("pageField");
            p.set("hier", "-1");
            p
        });
        p.set("fld", &i.to_string());
        match value.as_deref() {
            // 照原来选的；从行、列上挪过来的，藏着的项变成「选了几项」
            None => {
                if old.is_none() && fields[*i].some_hidden() {
                    fields[*i].pivot.set("multipleItemSelectionAllowed", "1");
                }
            }
            Some("") => {
                p.unset("item");
                fields[*i].show_all();
                picked = true;
            }
            Some(v) => {
                picked = true;
                let f = &fields[*i];
                if f.group().is_some() {
                    stop!(
                        "「{}」是分了组的字段，不能选值：请用户在 Excel 里选",
                        f.name
                    );
                }
                let Some(s) = src.as_ref().filter(|_| !f.extra()) else {
                    stop!(
                        "数据源认不出是哪一块，查不了「{}」有没有「{v}」：不写 value，或写 source",
                        f.name
                    );
                };
                let col = s
                    .fields
                    .iter()
                    .position(|h| h.same_text(&f.name))
                    .ok_or_else(|| unreadable(&name))?;
                let values = pivot::column(st, s, col)?;
                let (xml, n, hit) = pivot::pick(&f.name, &values, v)?;
                let fresh = Node::parse(&xml).ok_or_else(|| unreadable(&name))?;
                let target = fresh.kids.iter().filter_map(|k| match k {
                    Kid::El(n) => Some(n),
                    _ => None,
                });
                let target = target.into_iter().nth(hit).cloned();
                // 缓存里已经有这个值：沿用它的号，点着别的项的格式不受影响
                let known = target.as_ref().and_then(|t| {
                    let x = f.shared().iter().position(|s| same_item(s, t))?;
                    els(f.pivot.kid("items")?, "item").position(|i| num(i, "x") == Some(x as i64))
                });
                let f = &mut fields[*i];
                let at = match known {
                    Some(at) => at,
                    None if discrete.contains(i) => stop!(
                        "「{}」手动分过组，缓存里还没有「{v}」：请用户在 Excel 里选",
                        f.name
                    ),
                    None => {
                        f.set_shared(fresh);
                        f.list_items(n);
                        fields_changed = true;
                        reset.push(*i);
                        hit
                    }
                };
                f.show_all();
                p.set("item", &at.to_string());
            }
        }
        page_nodes.push(p);
    }

    // 排序
    let axis_fields: Vec<usize> = rows.iter().chain(&cols).copied().collect();
    let names: Vec<String> = fields.iter().map(|f| f.name.clone()).collect();
    match &e.sort {
        Some(list) => {
            let values: Vec<(String, String)> = data
                .iter()
                .map(|d| {
                    let f = num(d, "fld").unwrap_or(0) as usize;
                    (text(d, "name"), names[f].clone())
                })
                .collect();
            let sorts = pivot::plan_sorts(list, &names, &axis_fields, &values)?;
            for &i in &axis_fields {
                fields[i].pivot.unset("sortType");
                fields[i].pivot.remove("autoSortScope");
            }
            for (i, desc, by) in sorts {
                let f = &mut fields[i].pivot;
                f.set("sortType", if desc { "descending" } else { "ascending" });
                if let Some(n) = by.and_then(|b| Node::parse(&sort_scope(b))) {
                    f.put(n, FIELD_ORDER);
                }
            }
            for f in fields
                .iter_mut()
                .filter(|f| scope_measure(&f.pivot).is_some())
            {
                remap_scope(f, &measure);
            }
            // 刚写的几条照新的号写，上面那一遍会当成旧号：重写一次
            let sorts = pivot::plan_sorts(list, &names, &axis_fields, &values)?;
            for (i, desc, by) in sorts {
                if let Some(n) = by.and_then(|b| Node::parse(&sort_scope(b))) {
                    let f = &mut fields[i].pivot;
                    f.set("sortType", if desc { "descending" } else { "ascending" });
                    f.put(n, FIELD_ORDER);
                }
            }
        }
        None => {
            for (i, f) in fields.iter_mut().enumerate() {
                if scope_measure(&f.pivot).is_some()
                    && !remap_scope(f, &measure)
                    && axis_fields.contains(&i)
                {
                    warnings.push(format!(
                        "字段「{}」原来按去掉的值字段排序，这个排序去掉了",
                        names[i]
                    ));
                }
            }
        }
    }

    // 总计
    if let Some((right, bottom)) = grand_totals(e.grand_totals.as_deref())? {
        for (key, on) in [("colGrandTotals", right), ("rowGrandTotals", bottom)] {
            if on {
                def.unset(key);
            } else {
                def.set(key, "0");
            }
        }
    }

    // 「数值」留在原来那条轴上，至少两个值字段才有
    let mut row_x: Vec<i64> = rows.iter().map(|x| *x as i64).collect();
    let mut col_x: Vec<i64> = cols.iter().map(|x| *x as i64).collect();
    let on_rows = old_rows.contains(&-2);
    if data.len() >= 2 {
        // 那条轴没重写就留在原来的位置
        let (new, old, kept) = if on_rows {
            (&mut row_x, &old_rows, e.rows.is_none())
        } else {
            (&mut col_x, &old_cols, e.columns.is_none())
        };
        match old.iter().position(|x| *x == -2).filter(|_| kept) {
            Some(p) => new.insert(p.min(new.len()), -2),
            None => new.push(-2),
        }
        if !(kept && old.contains(&-2)) {
            def.unset("dataPosition");
        }
        if on_rows {
            def.set("dataOnRows", "1");
        } else {
            def.unset("dataOnRows");
        }
    } else {
        def.unset("dataPosition");
        if e.values.is_some() || !on_rows {
            def.unset("dataOnRows");
        }
    }

    // 点着字段号、值字段号的格式和筛选条件
    let place = |x: usize| -> Option<(&str, usize)> {
        let at = |l: &[i64]| l.iter().position(|y| *y == x as i64);
        at(&row_x)
            .map(|p| ("axisRow", p))
            .or_else(|| at(&col_x).map(|p| ("axisCol", p)))
            .or_else(|| pages.iter().position(|p| p.0 == x).map(|p| ("axisPage", p)))
    };
    let old_place = |x: i64| -> Option<(&str, usize)> {
        let at = |l: &[i64]| l.iter().position(|y| *y == x);
        at(&old_rows)
            .map(|p| ("axisRow", p))
            .or_else(|| at(&old_cols).map(|p| ("axisCol", p)))
            .or_else(|| {
                old_pages
                    .iter()
                    .position(|p| num(p, "fld") == Some(x))
                    .map(|p| ("axisPage", p))
            })
    };
    let refs = Refs {
        field: &|old, axis| {
            let new = now_at(old, &fields)?;
            let here = place(new)?;
            (!reset.contains(&new) && (!axis || old_place(old) == Some(here))).then_some(new)
        },
        measure: &measure,
    };
    let mut dropped = 0;
    for (group, one) in [
        ("formats", "format"),
        ("conditionalFormats", "conditionalFormat"),
        ("chartFormats", "chartFormat"),
    ] {
        let Some(l) = def.kid(group) else { continue };
        let all: Vec<Node> = els(l, one).cloned().collect();
        let kept: Vec<Node> = all
            .iter()
            .cloned()
            .filter_map(|mut n| refs.remap(&mut n).then_some(n))
            .collect();
        if kept.len() == all.len() {
            put_list(&mut def, group, kept);
            continue;
        }
        if group == "conditionalFormats" {
            stop!(
                "透视表「{name}」上有跟着字段走的条件格式，这样改会断掉：请用户在 Excel 里先去掉它"
            );
        }
        dropped += all.len() - kept.len();
        put_list(&mut def, group, kept);
    }
    if dropped > 0 {
        warnings.push(format!(
            "透视表「{name}」有 {dropped} 处手动格式设在去掉、挪了地方的字段上，跟着去掉了"
        ));
    }
    if let Some(l) = def.kid("filters") {
        let all: Vec<Node> = els(l, "filter").cloned().collect();
        let mut kept = vec![];
        for mut f in all {
            let old = num(&f, "fld").unwrap_or(-1);
            let now = now_at(old, &fields).filter(|x| axis_fields.contains(x));
            let by = num(&f, "iMeasureFld").map(measure);
            match (now, by) {
                (Some(x), None | Some(Some(_))) if f.get("mpFld").is_none() => {
                    f.set("fld", &x.to_string());
                    if let Some(Some(m)) = by {
                        f.set("iMeasureFld", &m.to_string());
                    }
                    kept.push(f);
                }
                _ => {
                    let label = old_fields.get(old.max(0) as usize).map_or("", |f| &f.name);
                    warnings.push(format!("字段「{label}」上的标签或值筛选条件跟着去掉了"));
                    if let Some(x) = now_at(old, &fields) {
                        fields[x].pivot.unset("measureFilter");
                    }
                }
            }
        }
        put_list(&mut def, "filters", kept);
    }
    if def
        .kid("extLst")
        .is_some_and(|x| has_inside(x, "pivotArea"))
    {
        stop!("透视表「{name}」带着引擎读不懂的扩展设置，改了可能对不上：请用户在 Excel 里改");
    }

    // 位置：主体不动，筛选往上加；上面没地方就从原来的顶往下推
    let p = &st.pivots[k];
    let old_area = p.area();
    let (c0, body0) = (p.location.first_col, p.location.first_row);
    if !p.valid_filters() {
        stop!("筛选字段的数量或位置不对，不能安全清格子");
    }
    let (n_old, page_cols) = (p.pages, p.page_cols);
    let n = page_nodes.len() as u32;
    let count_changed = e.filters.is_some() && page_nodes.len() != old_pages.len();
    if count_changed && page_cols > 1 {
        stop!("透视表「{name}」的筛选字段排成了几列，引擎不能加减：请用户在 Excel 里改");
    }
    let shape_same = row_x == old_rows
        && data.len() == old_data.len()
        && col_x == old_cols
        && !count_changed
        && !picked
        && given.is_none()
        && e.grand_totals.is_none()
        && same_heads;
    let occupied: Vec<_> = p.occupied().collect();
    st.cleared.extend(occupied.iter().map(|a| (si, *a)));
    let top_was = old_area.first_row;
    let (body, top) = if !count_changed {
        (body0, top_was)
    } else if n == 0 {
        (body0, body0)
    } else {
        let up = body0.checked_sub(n + 1).filter(|t| *t >= 1);
        let free = match up {
            Some(t) if t < top_was => {
                let hit = |c: u32, r: u32| (c0..=c0 + 1).contains(&c) && (t..top_was).contains(&r);
                let band = Area {
                    first_col: c0,
                    last_col: c0 + 1,
                    first_row: t,
                    last_row: top_was - 1,
                };
                in_the_way(st, si, after.tables, after.gone, Some(k), &hit, &|a| {
                    a.intersects(&band)
                })?
                .is_empty()
            }
            Some(_) => true,
            None => false,
        };
        match up.filter(|_| free) {
            Some(t) => (body0, t),
            None => (top_was + n + 1, top_was),
        }
    };
    if body >= MAX_ROW {
        stop!("从 {} 往下放不下透视表", cell_name(c0, top));
    }
    if !shape_same {
        let waiting = growing
            .iter()
            .find(|(s, _)| *s == si)
            .map(|(_, n)| n.clone())
            .or_else(|| {
                st.pivots
                    .iter()
                    .enumerate()
                    .find(|(i, p)| *i != k && p.sheet == si && p.refresh && !after.gone.contains(i))
                    .map(|(_, p)| p.name.clone())
            });
        if let Some(w) = waiting {
            stop!(
                "「{sheet}」上还有等 Excel 打开时刷新的透视表「{w}」：刷新出来多大事先不知道，两张会互相压到；先在 Excel 里打开存一次，或分两次改"
            );
        }
        // 主体往右、往下，筛选那几行的两列要空着
        let pages_band = Area {
            first_col: c0,
            last_col: c0 + 1,
            first_row: top,
            last_row: body.max(top + 1) - 1,
        };
        let hit =
            |c: u32, r: u32| (c >= c0 && r >= body) || (top < body && pages_band.contains(c, r));
        let hits = in_the_way(st, si, after.tables, after.gone, Some(k), &hit, &|a| {
            (a.last_col >= c0 && a.last_row >= body) || (top < body && a.intersects(&pages_band))
        })?;
        if !hits.is_empty() {
            stop!(
                "透视表「{name}」从 {} 往右、往下还有别的内容（{}）：改了以后刷新出来多大事先不知道，先挪开它们",
                cell_name(c0, top),
                hits.join("、")
            );
        }
        growing.push((si, name.clone()));
    }

    // 写回定义
    let loc = kid_mut(&mut def, "location").ok_or_else(|| unreadable(&name))?;
    loc.set("ref", &cell_name(c0, body));
    if row_x != old_rows || col_x != old_cols {
        let flat = |x: &i64| match usize::try_from(*x) {
            Ok(x) => {
                let f = &fields[x].pivot;
                flag(f, "compact") == Some(false) || flag(f, "outline") == Some(false)
            }
            Err(_) => false,
        };
        let labels = match row_x.split_last() {
            None => 0,
            Some((_, outer)) => 1 + outer.iter().filter(|x| flat(x)).count(),
        };
        loc.set("firstHeaderRow", "1");
        loc.set("firstDataRow", &(col_x.len() + 1).to_string());
        loc.set("firstDataCol", &labels.to_string());
    }
    if count_changed {
        if n == 0 {
            loc.unset("rowPageCount");
            loc.unset("colPageCount");
        } else {
            loc.set("rowPageCount", &n.to_string());
            loc.set("colPageCount", "1");
        }
    }
    let field_list = |v: &[i64]| -> Vec<Node> {
        v.iter()
            .map(|x| {
                let mut n = Node::new("field");
                n.set("x", &x.to_string());
                n
            })
            .collect()
    };
    put_list(&mut def, "rowFields", field_list(&row_x));
    put_list(&mut def, "colFields", field_list(&col_x));
    def.remove("rowItems");
    def.remove("colItems");
    put_list(&mut def, "pageFields", page_nodes);
    put_list(&mut def, "dataFields", data);
    let now = {
        let pivots: Vec<Node> = fields.iter().map(|f| f.pivot.clone()).collect();
        put_list(&mut def, "pivotFields", pivots);
        look(&def, &fields, &codes)
    };

    // 共用的缓存另写一份
    let users: Vec<String> = st
        .pivots
        .iter()
        .enumerate()
        .filter(|(i, p)| {
            *i != k
                && !after.gone.contains(i)
                && p.cache.as_deref().is_some_and(|c| c.same_text(&cache_part))
        })
        .map(|(_, p)| p.name.clone())
        .collect();
    if !users.is_empty() {
        warnings.push(format!(
            "透视表「{name}」原来和「{}」共用一份数据缓存，改完各用各的",
            users.join("」「")
        ));
    }
    if !shape_same {
        for u in getpivotdata_users(st, &sheet)? {
            warnings.push(format!(
                "{u} 用 GETPIVOTDATA 取透视表的数，它点的字段、值去掉了就会出错（#REF!）"
            ));
        }
    }
    for a in occupied {
        cells.push((
            sheet.clone(),
            a.first_col,
            a.first_row,
            Put::Clear(a.last_col, a.last_row),
        ));
    }

    let (mut before, mut done, mut parts) = differences(&was, &now);
    if let Some(s) = src.as_ref().filter(|_| given.is_some()) {
        let was = match &at {
            [Some(n), _, _] => format!("「{n}」"),
            [_, Some(r), Some(s)] => format!("表「{s}」{r}"),
            _ => "外部数据".into(),
        };
        parts.insert(0, format!("数据源 {was} → {}", s.text));
        before.insert(0, format!("数据源 {was}"));
        done.insert(0, format!("数据源 {}", s.text));
    }
    if let Some(to) = to.filter(|t| *t != name) {
        parts.insert(0, format!("改名为「{to}」"));
        before.insert(0, name.clone());
        done.insert(0, to.to_string());
    }
    if (body, top) != (body0, top_was) {
        parts.push(format!(
            "从 {} 起（筛选在上面，主体从 {} 起）",
            cell_name(c0, top),
            cell_name(c0, body)
        ));
    }
    if parts.is_empty() {
        parts.push("没有不一样的地方，只设成打开时刷新".into());
    }
    let new_fields = fields_changed.then(|| {
        let nodes: Vec<Node> = fields.iter().map(|f| f.cache.clone()).collect();
        list("cacheFields", nodes)
            .map(|n| n.xml())
            .unwrap_or_default()
    });
    let p = &mut st.pivots[k];
    if let Some(to) = to {
        p.name = to.to_string();
    }
    // 形状没变的刷新出来还是那一块，照旧占着
    if !shape_same {
        p.location = Area {
            first_col: c0,
            last_col: c0,
            first_row: body,
            last_row: body,
        };
        p.pages = if count_changed { n } else { n_old };
    }
    p.refresh = p.refresh || !shape_same;
    if !users.is_empty() {
        p.cache = None;
    }
    Ok(Done {
        text: format!("改透视表「{name}」（「{sheet}」）：{}", parts.join("；")),
        before: before.join("；"),
        after: done.join("；"),
        warnings,
        edited: Edited {
            part,
            cache: cache_part,
            split: !users.is_empty(),
            refresh: true,
            source: src.filter(|_| given.is_some()).map(|s| s.xml),
            fields: new_fields,
            prolog,
            def,
            codes,
        },
    })
}

/// 按值排序点的值字段换成新的号；那个值字段没了就把排序去掉，交 `false`。
fn remap_scope(f: &mut Field, measure: &dyn Fn(i64) -> Option<usize>) -> bool {
    let refs = Refs {
        field: &|_, _| None,
        measure,
    };
    let ok = kid_mut(&mut f.pivot, "autoSortScope").is_none_or(|n| refs.remap(n));
    if !ok {
        f.pivot.remove("autoSortScope");
        f.pivot.unset("sortType");
    }
    ok
}

/// 旧的字段号、值字段号 → 新的。
struct Refs<'a> {
    /// (旧字段号, 是不是点着轴上的位置)；去掉了、挪了地方的交 `None`。
    field: &'a dyn Fn(i64, bool) -> Option<usize>,
    measure: &'a dyn Fn(i64) -> Option<usize>,
}

impl Refs<'_> {
    /// 把一段里 `pivotArea field`、`reference field`、「数值」的 `x v` 换成新的号；有换不了的交 `false`。
    fn remap(&self, n: &mut Node) -> bool {
        let real = |v: i64| v >= 0 && v.to_string() != DATA_REF;
        match n.local() {
            "pivotArea" => {
                if let Some(old) = num(n, "field").filter(|v| real(*v)) {
                    let Some(new) = (self.field)(old, n.get("axis").is_some()) else {
                        return false;
                    };
                    n.set("field", &new.to_string());
                }
            }
            "reference" => match num(n, "field") {
                Some(v) if real(v) => {
                    let Some(new) = (self.field)(v, false) else {
                        return false;
                    };
                    n.set("field", &new.to_string());
                }
                Some(_) => {
                    for x in els_mut(n, "x") {
                        let Some(new) = num(x, "v").and_then(self.measure) else {
                            return false;
                        };
                        x.set("v", &new.to_string());
                    }
                }
                None => {}
            },
            _ => {}
        }
        n.kids.iter_mut().all(|k| match k {
            Kid::El(x) => self.remap(x),
            Kid::Raw(_) => true,
        })
    }
}
