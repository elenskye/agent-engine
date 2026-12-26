//! 表格对象（ListObject）和透视表：从部件里认出名字、范围、列、表头和汇总行、计算列，透视表的位置和数据源。
//! `excel_outline` 列出它们，`excel_read` 的 `table` 按名字读它们占的那块格子；写入器（`edit/ooxml/tables.rs`）
//! 也用这里的解析。独立核对（`verify/tables.rs`）自己另解析一遍。

use crate::addr::{Area, col_name};
use crate::book::Book;
use crate::error::{Error, Result};
use crate::xml::attr;
use quick_xml::Reader;
use quick_xml::events::Event;
use serde::Serialize;

/// 一个表格对象（Excel「插入 › 表格」建的那种）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TableInfo {
    /// 名字（公式里 `表1[金额]` 用的就是它，即部件的 `displayName`）。
    pub name: String,
    pub display_name: String,
    /// 在哪张表上。
    pub sheet: String,
    /// 占的范围，含表头行和汇总行。
    #[serde(serialize_with = "area_text")]
    pub area: Area,
    /// 列名，从左到右。
    pub columns: Vec<String>,
    pub header_row: bool,
    pub totals_row: bool,
    /// 计算列（整列一个公式）的列名。
    pub calculated: Vec<String>,
    /// 表格样式名；没有样式时没有。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
}

/// 范围在结果里写成 `A1:D5`。
fn area_text<S: serde::Serializer>(area: &Area, s: S) -> std::result::Result<S::Ok, S::Error> {
    s.serialize_str(&area.to_string())
}

impl TableInfo {
    /// 表头在第几行。
    pub fn header_at(&self) -> Option<u32> {
        self.header_row.then_some(self.area.first_row)
    }

    /// 汇总行在第几行。
    pub fn totals_at(&self) -> Option<u32> {
        self.totals_row.then_some(self.area.last_row)
    }

    /// 列名和列字母：(列号, 列名)。
    pub fn header(&self) -> Vec<(u32, String)> {
        self.columns
            .iter()
            .enumerate()
            .map(|(i, n)| (self.area.first_col + i as u32, n.clone()))
            .collect()
    }

    /// 概况里的一句：「表格对象「表1」A1:D6（表头第 1 行、汇总行第 6 行；列 A 品名 · … ；计算列 小计）」。
    fn text(&self) -> String {
        let mut parts = vec![];
        match self.header_at() {
            Some(h) => parts.push(format!("表头第 {h} 行")),
            None => parts.push("没有表头行".into()),
        }
        if let Some(t) = self.totals_at() {
            parts.push(format!("汇总行第 {t} 行"));
        }
        let mut more = vec![format!(
            "列 {}",
            self.header()
                .iter()
                .map(|(c, n)| format!("{} {n}", col_name(*c)))
                .collect::<Vec<_>>()
                .join(" · ")
        )];
        if !self.calculated.is_empty() {
            more.push(format!("计算列 {}", self.calculated.join("、")));
        }
        if let Some(style) = &self.style {
            more.push(format!("样式 {style}"));
        }
        format!(
            "表格对象「{}」{}（{}；{}）",
            self.name,
            self.area,
            parts.join("、"),
            more.join("；")
        )
    }
}

/// 一个透视表：放在哪、数据从哪来、行列值筛选字段。格子里是上次刷新时存的值（设成打开时刷新的是空的或旧的）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PivotInfo {
    pub name: String,
    /// 放在哪张表上。
    pub sheet: String,
    /// 在表上占的那块（不含上面的筛选字段）；没刷新过的是一格。
    #[serde(serialize_with = "area_text")]
    pub area: Area,
    pub source: PivotSource,
    /// 行字段、列字段、值字段的显示名、报表筛选字段（分组出来的「年」「季度」照缓存字段名）。
    pub rows: Vec<String>,
    pub columns: Vec<String>,
    pub values: Vec<String>,
    pub filters: Vec<String>,
    /// 值字段各是哪个字段、怎么算（和 `values` 一一对应）；读不出字段的不给。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub value_fields: Vec<PivotValueInfo>,
    /// 总计：`right` 只有右边的总计列、`bottom` 只有最下面的总计行、`none`；两样都有时不给。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grand_totals: Option<&'static str>,
    /// 设了排序的行、列字段。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sort: Vec<PivotSortInfo>,
    /// 缓存设成 Excel 打开时刷新（`refreshOnLoad`）：格子是空的或旧的。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub refresh_on_open: bool,
    /// 上面筛选字段占几行（`rowPageCount`）。
    #[serde(skip)]
    pub(crate) pages: u32,
    /// 连着切片器、日程表或数据透视图：它和数据源那张表不能增删行列。
    #[serde(skip)]
    pub(crate) linked: bool,
    /// 缓存定义部件。
    #[serde(skip)]
    pub(crate) cache: Option<String>,
}

/// 透视表的一个值字段。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PivotValueInfo {
    pub name: String,
    pub field: String,
    /// `sum`、`count`、`average`……（文件里的写法）。
    pub function: String,
    /// 显示成占比：`total`、`row`、`column`；别的显示方式照文件里的写法。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent_of: Option<String>,
}

/// 行、列字段的排序；`by` 是按哪个值字段（显示名），没有是按字段自己的项。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PivotSortInfo {
    pub field: String,
    pub descending: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

/// 透视表的数据源：表名加范围，或表格对象名、定义的名称；都没有的是外部数据。
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PivotSource {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sheet: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<String>,
    /// 表格对象名或定义的名称。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `range` 表加范围、`table` 表格对象、`defined_name` 定义的名称、`external` 外部数据。
    pub kind: String,
    /// 定义的名称指向哪（是名称才有）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refers_to: Option<String>,
}

impl PivotSource {
    pub fn text(&self) -> String {
        match (&self.sheet, &self.range, &self.name) {
            (_, _, Some(name)) => match (self.kind.as_str(), &self.refers_to) {
                ("table", _) => format!("「{name}」（表格对象）"),
                ("defined_name", Some(to)) => format!("「{name}」（定义的名称 = {to}）"),
                _ => format!("「{name}」"),
            },
            (Some(sheet), Some(range), None) => format!("表「{sheet}」{range}"),
            (Some(sheet), None, None) => format!("表「{sheet}」"),
            _ => "外部数据".into(),
        }
    }
}

impl PivotInfo {
    pub(crate) fn text(&self) -> String {
        let mut parts = vec![format!("数据源 {}", self.source.text())];
        for (label, list, sep) in [
            ("行", &self.rows, " › "),
            ("列", &self.columns, " › "),
            ("值", &self.values, "、"),
            ("筛选", &self.filters, "、"),
        ] {
            if !list.is_empty() {
                parts.push(format!("{label} {}", list.join(sep)));
            }
        }
        // 显示名看不出是哪个字段的、显示成占比的，另说一句
        let plain: Vec<String> = self
            .value_fields
            .iter()
            .filter(|v| !v.name.contains(&v.field) || v.percent_of.is_some())
            .map(|v| {
                let as_text = match v.percent_of.as_deref() {
                    None => "",
                    Some("total") => " 占总计",
                    Some("row") => " 占行",
                    Some("column") => " 占列",
                    Some(_) => " 别的显示方式",
                };
                format!("{} = {} {}{as_text}", v.name, v.field, v.function)
            })
            .collect();
        if !plain.is_empty() {
            parts.push(format!("其中 {}", plain.join("、")));
        }
        match self.grand_totals {
            Some("right") => parts.push("只有右边的总计列".into()),
            Some("bottom") => parts.push("只有最下面的总计行".into()),
            Some(_) => parts.push("没有总计".into()),
            None => {}
        }
        if !self.sort.is_empty() {
            let list: Vec<String> = self
                .sort
                .iter()
                .map(|s| {
                    let way = if s.descending {
                        "从大到小"
                    } else {
                        "从小到大"
                    };
                    match &s.by {
                        Some(b) => format!("{} 按 {b} {way}", s.field),
                        None => format!("{} {way}", s.field),
                    }
                })
                .collect();
            parts.push(format!("排序 {}", list.join("、")));
        }
        parts.push(if self.refresh_on_open {
            "Excel 打开时刷新，格子是空的或旧的".into()
        } else {
            "格子是上次刷新时存的值".into()
        });
        if self.linked {
            parts.push("连着切片器、日程表或数据透视图，这张表和数据源那张表都不能增删行列".into());
        }
        format!(
            "透视表「{}」{}（{}）",
            self.name,
            self.area,
            parts.join("；")
        )
    }
}

/// 概况里一张表的表格对象、透视表，接在那张表的一行后面。`locked` 是这张表整个不能增删行列（有透视表、
/// 是透视表的数据源、有批注这类）。
pub(crate) fn outline_text(tables: &[TableInfo], pivots: &[PivotInfo], locked: bool) -> String {
    let mut out = String::new();
    for t in tables {
        if locked {
            out.push_str(&format!("；{}，这张表只能改格子、不能增删行列", t.text()));
        } else {
            out.push_str(&format!("；{}", t.text()));
        }
    }
    for p in pivots {
        out.push_str(&format!("；{}", p.text()));
    }
    out
}

// ---------- 解析部件 ----------

/// 表格对象的一列。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TableColumn {
    pub name: String,
    /// 计算列的公式（`calculatedColumnFormula`）。
    pub formula: Option<String>,
    /// 计算列是数组公式。
    pub array: bool,
    /// 汇总行这一格有汇总函数（`totalsRowFunction` 不是 `none`），格子由表格对象管。
    pub totals_function: bool,
}

/// 一个表格对象部件（`xl/tables/tableN.xml`）里读写要用的东西。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TableXml {
    /// 公式里用的名字：`displayName`（没有时用 `name` 属性）。改名时两个属性一起改。
    pub name: String,
    pub display_name: String,
    pub area: Area,
    /// 表头占几行（0 是没有表头行）、汇总行占几行。
    pub header: u32,
    pub totals: u32,
    pub columns: Vec<TableColumn>,
    /// `tableType`：`worksheet`（普通的）、`queryTable`（连着外部数据）、`xml`。
    pub kind: String,
    /// `tableStyleInfo` 的样式名。
    pub style: Option<String>,
}

impl TableXml {
    pub(crate) fn info(&self, sheet: &str) -> TableInfo {
        TableInfo {
            name: self.name.clone(),
            display_name: self.display_name.clone(),
            sheet: sheet.to_string(),
            area: self.area,
            columns: self.columns.iter().map(|c| c.name.clone()).collect(),
            header_row: self.header > 0,
            totals_row: self.totals > 0,
            calculated: self
                .columns
                .iter()
                .filter(|c| c.formula.is_some())
                .map(|c| c.name.clone())
                .collect(),
            style: self.style.clone(),
        }
    }
}

/// 解析表格对象部件；不是表格对象、范围写错的交 `None`。
pub(crate) fn parse_table(xml: &str) -> Option<TableXml> {
    let mut r = Reader::from_str(xml);
    let mut table: Option<TableXml> = None;
    loop {
        match r.read_event().ok()? {
            // 只认根上的 table：extLst 里的 x14:table 也叫 table。
            Event::Start(e) | Event::Empty(e)
                if table.is_none() && e.local_name().as_ref() == "table" =>
            {
                let num = |k: &str, default: u32| {
                    attr(&e, k).map_or(Some(default), |v| v.trim().parse::<u32>().ok())
                };
                // 公式里用的是 displayName；`name` 属性只在没有 displayName 时顶上
                let display = attr(&e, "displayName").or_else(|| attr(&e, "name"))?;
                table = Some(TableXml {
                    name: display.clone(),
                    display_name: display,
                    area: Area::parse(&attr(&e, "ref")?)?,
                    header: num("headerRowCount", 1)?,
                    totals: num("totalsRowCount", 0)?,
                    columns: vec![],
                    kind: attr(&e, "tableType").unwrap_or_else(|| "worksheet".into()),
                    style: None,
                });
            }
            Event::Empty(e) | Event::Start(e) if e.local_name().as_ref() == "tableStyleInfo" => {
                if let Some(t) = table.as_mut() {
                    t.style = attr(&e, "name").filter(|n| !n.is_empty());
                }
            }
            Event::Empty(e) | Event::Start(e) if e.local_name().as_ref() == "tableColumn" => {
                table.as_mut()?.columns.push(TableColumn {
                    name: attr(&e, "name").unwrap_or_default(),
                    formula: None,
                    array: false,
                    totals_function: attr(&e, "totalsRowFunction")
                        .is_some_and(|f| f.trim() != "none"),
                });
            }
            Event::Start(e) if e.local_name().as_ref() == "calculatedColumnFormula" => {
                let array = matches!(attr(&e, "array").as_deref(), Some("1" | "true"));
                let end = e.to_end().into_owned();
                let span = r.read_to_end(end.name()).ok()?;
                let text = crate::xml::unescape_raw(&xml[span.start as usize..span.end as usize]);
                let column = table.as_mut()?.columns.last_mut()?;
                column.formula = Some(text);
                column.array = array;
            }
            Event::Eof => break,
            _ => {}
        }
    }
    table.filter(|t| {
        t.columns.len() as u32 == t.area.last_col - t.area.first_col + 1
            && t.area.last_row >= t.area.first_row + t.header + t.totals
    })
}

/// 透视表定义部件里概况要的：名字、位置、筛选占几行，行、列、筛选字段（缓存字段的号，`-2` 是「数值」），
/// 值字段的显示名。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PivotXml {
    pub name: String,
    pub area: Area,
    pub pages: u32,
    pub rows: Vec<i64>,
    pub cols: Vec<i64>,
    pub filters: Vec<i64>,
    pub values: Vec<String>,
    /// 值字段：(字段号, 算法, `showDataAs`)，和 `values` 一一对应。
    pub measures: Vec<(i64, String, Option<String>)>,
    /// (右边的总计列, 最下面的总计行)。
    pub totals: (bool, bool),
    /// (字段号, 从大到小, 按第几个值字段)。
    pub sorts: Vec<(i64, bool, Option<usize>)>,
}

/// 解析透视表定义部件；没有名字、位置的交 `None`。
pub(crate) fn parse_pivot(xml: &str) -> Option<PivotXml> {
    let mut r = Reader::from_str(xml);
    let mut out = PivotXml {
        name: String::new(),
        area: Area::parse("A1")?,
        pages: 0,
        rows: vec![],
        cols: vec![],
        filters: vec![],
        values: vec![],
        measures: vec![],
        totals: (true, true),
        sorts: vec![],
    };
    let (mut name, mut area) = (None, None);
    let mut list = "";
    // 正在读的是第几个字段；按值排序（`autoSortScope`）里点的值字段
    let mut field = -1;
    let mut scope = false;
    loop {
        match r.read_event().ok()? {
            Event::Start(e) | Event::Empty(e) => match e.local_name().as_ref() {
                // 只看根元素：扩展里的 `x14:pivotTableDefinition` 本地名一样，没有名字
                "pivotTableDefinition" if name.is_none() => {
                    name = attr(&e, "name");
                    let on = |k: &str| !matches!(attr(&e, k).as_deref(), Some("0" | "false"));
                    out.totals = (on("colGrandTotals"), on("rowGrandTotals"));
                }
                "pivotField" => {
                    field += 1;
                    match attr(&e, "sortType").as_deref() {
                        Some("ascending") => out.sorts.push((field, false, None)),
                        Some("descending") => out.sorts.push((field, true, None)),
                        _ => {}
                    }
                }
                "autoSortScope" => scope = true,
                "x" if scope => {
                    if let Some(s) = out.sorts.last_mut().filter(|s| s.0 == field) {
                        s.2 = attr(&e, "v").and_then(|v| v.parse().ok());
                    }
                }
                "location" => {
                    area = Area::parse(&attr(&e, "ref")?);
                    out.pages = attr(&e, "rowPageCount")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0);
                }
                "rowFields" => list = "rows",
                "colFields" => list = "cols",
                "field" => {
                    let x = attr(&e, "x").and_then(|v| v.parse().ok());
                    match (list, x) {
                        ("rows", Some(x)) => out.rows.push(x),
                        ("cols", Some(x)) => out.cols.push(x),
                        _ => {}
                    }
                }
                "pageField" => {
                    if let Some(x) = attr(&e, "fld").and_then(|v| v.parse().ok()) {
                        out.filters.push(x);
                    }
                }
                "dataField" => {
                    out.values.push(attr(&e, "name").unwrap_or_default());
                    out.measures.push((
                        attr(&e, "fld").and_then(|v| v.parse().ok()).unwrap_or(-1),
                        attr(&e, "subtotal").unwrap_or_else(|| "sum".into()),
                        attr(&e, "showDataAs").filter(|s| s != "normal"),
                    ));
                }
                _ => {}
            },
            Event::End(e) if matches!(e.local_name().as_ref(), "rowFields" | "colFields") => {
                list = ""
            }
            Event::End(e) if e.local_name().as_ref() == "autoSortScope" => scope = false,
            Event::Eof => break,
            _ => {}
        }
    }
    out.name = name?;
    out.area = area?;
    Some(out)
}

/// 透视表占的地方：`location` 加上面的筛选字段那 `pages` 行（筛选和主体之间空一行），筛选 `page_cols` 列并排时
/// 往右到最后一个值。
pub(crate) fn pivot_area(location: Area, pages: u32, page_cols: u32) -> Area {
    let mut a = location;
    if pages > 0 {
        a.first_row = a.first_row.saturating_sub(pages.saturating_add(1)).max(1);
        a.last_col = a
            .last_col
            .max(a.first_col + 3 * page_cols.clamp(1, 5462) - 2);
    }
    a
}

/// 透视缓存定义里概况要的：数据源（`worksheetSource`）、字段名、是不是打开时刷新。
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct CacheXml {
    pub source: PivotSource,
    pub fields: Vec<String>,
    pub refresh: bool,
}

pub(crate) fn parse_cache(xml: &str) -> CacheXml {
    let mut r = Reader::from_str(xml);
    let mut out = CacheXml::default();
    let mut found = false;
    let mut root = true;
    loop {
        match r.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) => match e.local_name().as_ref() {
                // 只看根元素：扩展里的 `x14:pivotCacheDefinition` 本地名一样
                "pivotCacheDefinition" if root => {
                    root = false;
                    out.refresh = matches!(attr(&e, "refreshOnLoad").as_deref(), Some("1" | "true"))
                }
                "worksheetSource" if !found => {
                    found = true;
                    let external = e
                        .attributes()
                        .flatten()
                        .any(|a| a.key.local_name().as_ref() == "id");
                    out.source = PivotSource {
                        sheet: attr(&e, "sheet"),
                        range: attr(&e, "ref"),
                        name: attr(&e, "name"),
                        kind: if external { "external" } else { "range" }.into(),
                        refers_to: None,
                    };
                    if external {
                        out.source.sheet = None;
                        out.source.range = None;
                        out.source.name = None;
                    }
                }
                "cacheField" => out.fields.push(attr(&e, "name").unwrap_or_default()),
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    if !found {
        out.source.kind = "external".into();
    }
    out
}

/// 连着数据透视图（图表的 `c:pivotSource` 写着 `[文件]表!透视表名`）、切片器、日程表（缓存里的
/// `pivotTable name`）的透视表名字。`names` 是包里的部件名，`text` 读一个部件。
pub(crate) fn linked_pivots(
    names: &[String],
    text: &dyn Fn(&str) -> Option<String>,
) -> Vec<String> {
    let mut out = vec![];
    for n in names {
        let low = n.to_lowercase();
        if low.contains("_rels") || !low.ends_with(".xml") {
            continue;
        }
        let chart = low.starts_with("xl/charts/chart");
        let cache = low.starts_with("xl/slicercaches/") || low.starts_with("xl/timelinecaches/");
        if !chart && !cache {
            continue;
        }
        let Some(xml) = text(n) else { continue };
        if chart && !xml.contains("pivotSource") {
            continue;
        }
        let mut r = Reader::from_str(&xml);
        let mut in_source = false;
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) if e.local_name().as_ref() == "pivotSource" => in_source = true,
                Ok(Event::End(e)) if e.local_name().as_ref() == "pivotSource" => in_source = false,
                Ok(Event::Start(e)) if in_source && e.local_name().as_ref() == "name" => {
                    let end = e.to_end().into_owned();
                    if let Ok(t) = r.read_text(end.name()) {
                        let t = crate::xml::unescape_text(&t);
                        out.push(t.rsplit('!').next().unwrap_or(&t).to_string());
                    }
                }
                Ok(Event::Start(e) | Event::Empty(e))
                    if cache && e.local_name().as_ref() == "pivotTable" =>
                {
                    out.extend(attr(&e, "name"));
                }
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
    }
    out
}

/// 表格对象上的切片器：每个切片器缓存（`xl/slicerCaches/`）里的 `tableSlicerCache` 交 (表格 `id`, 列 `id`)。
/// `names` 是包里的部件名，`text` 读一个部件。
pub(crate) fn table_slicers(
    names: &[String],
    text: &dyn Fn(&str) -> Option<String>,
) -> Vec<(u32, u32)> {
    let mut out = vec![];
    for n in names {
        let low = n.to_lowercase();
        if !low.starts_with("xl/slicercaches/") || low.contains("_rels") || !low.ends_with(".xml") {
            continue;
        }
        let Some(xml) = text(n) else { continue };
        let mut r = Reader::from_str(&xml);
        loop {
            match r.read_event() {
                Ok(Event::Start(e) | Event::Empty(e))
                    if e.local_name().as_ref() == "tableSlicerCache" =>
                {
                    let num = |k: &str| attr(&e, k).and_then(|v| v.trim().parse::<u32>().ok());
                    if let (Some(t), Some(c)) = (num("tableId"), num("column")) {
                        out.push((t, c));
                    }
                }
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
    }
    out
}

/// 写名字的数据源是表格对象还是定义的名称（名称写出指向哪）。
pub(crate) fn source_kind(
    source: &mut PivotSource,
    tables: &[String],
    names: &[crate::objects::DefinedName],
) {
    let Some(name) = &source.name else { return };
    let low = name.to_lowercase();
    if tables.iter().any(|t| t.to_lowercase() == low) {
        source.kind = "table".into();
    } else if let Some(d) = names
        .iter()
        .filter(|d| d.name.to_lowercase() == low)
        .min_by_key(|d| d.sheet.is_some())
    {
        source.kind = "defined_name".into();
        source.refers_to = Some(d.refers_to.clone());
    }
}

/// 一张表的关系里指着的表格对象和透视表。`rels` 是 (关系类型的最后一段, 部件路径)，`text` 读一个部件
/// （读不了、解析不了的略过：概况不因为一个坏了的表格对象读不了），`rels_of` 读一个部件自己的关系。
pub(crate) fn of_sheet(
    sheet: &str,
    rels: &[(String, String)],
    text: &dyn Fn(&str) -> Option<String>,
    rels_of: &dyn Fn(&str) -> Vec<(String, String)>,
) -> (Vec<TableInfo>, Vec<PivotInfo>) {
    let (mut tables, mut pivots) = (vec![], vec![]);
    for (kind, target) in rels {
        match kind.as_str() {
            "table" => {
                if let Some(t) = text(target).as_deref().and_then(parse_table) {
                    tables.push(t.info(sheet));
                }
            }
            "pivotTable" => {
                let Some(p) = text(target).as_deref().and_then(parse_pivot) else {
                    continue;
                };
                let cache_part = rels_of(target)
                    .into_iter()
                    .find(|(k, _)| k == "pivotCacheDefinition")
                    .map(|(_, cache)| cache);
                let cache = cache_part
                    .as_deref()
                    .and_then(text)
                    .map(|x| parse_cache(&x))
                    .unwrap_or_else(|| CacheXml {
                        source: PivotSource {
                            kind: "external".into(),
                            ..PivotSource::default()
                        },
                        ..CacheXml::default()
                    });
                let names = |xs: &[i64]| -> Vec<String> {
                    xs.iter()
                        .filter_map(|&x| usize::try_from(x).ok())
                        .filter_map(|x| cache.fields.get(x).cloned())
                        .collect()
                };
                let one = |x: i64| -> Option<String> { names(&[x]).pop() };
                let value_fields: Vec<PivotValueInfo> = p
                    .values
                    .iter()
                    .zip(&p.measures)
                    .filter_map(|(name, (x, function, shown))| {
                        Some(PivotValueInfo {
                            name: name.clone(),
                            field: one(*x)?,
                            function: function.clone(),
                            percent_of: shown.as_deref().map(|s| {
                                match s {
                                    "percentOfTotal" => "total",
                                    "percentOfRow" => "row",
                                    "percentOfCol" => "column",
                                    other => other,
                                }
                                .to_string()
                            }),
                        })
                    })
                    .collect();
                let sort = p
                    .sorts
                    .iter()
                    .filter(|(x, _, _)| p.rows.contains(x) || p.cols.contains(x))
                    .filter_map(|(x, descending, by)| {
                        Some(PivotSortInfo {
                            field: one(*x)?,
                            descending: *descending,
                            by: by.and_then(|i| p.values.get(i).cloned()),
                        })
                    })
                    .collect();
                pivots.push(PivotInfo {
                    value_fields,
                    grand_totals: match p.totals {
                        (true, true) => None,
                        (true, false) => Some("right"),
                        (false, true) => Some("bottom"),
                        (false, false) => Some("none"),
                    },
                    sort,
                    name: p.name.clone(),
                    sheet: sheet.to_string(),
                    area: p.area,
                    rows: names(&p.rows),
                    columns: names(&p.cols),
                    values: p.values.clone(),
                    filters: names(&p.filters),
                    refresh_on_open: cache.refresh,
                    pages: p.pages,
                    linked: false,
                    source: cache.source.clone(),
                    cache: cache_part,
                });
            }
            _ => {}
        }
    }
    tables.sort_by_key(|t| (t.area.first_row, t.area.first_col));
    (tables, pivots)
}

// ---------- 按名字读 ----------

/// 表头：(表头行, 每列的 (列号, 列名))。
pub(crate) type Header = (Option<u32>, Vec<(u32, String)>);

/// `excel_read` 给了 `table` 时读的范围。
#[derive(Debug, Clone)]
pub(crate) struct Scope {
    pub idx: usize,
    pub name: String,
    pub area: Area,
    /// 表格对象的表头（表头行、列名）；透视表的由读的那一侧从格子里取。
    pub header: Option<Header>,
    /// 表格对象的汇总行。
    pub totals: Option<u32>,
    /// 写在结果最前面的一句。
    pub note: String,
}

impl Book {
    /// 所有表格对象（照表的顺序，同一张表上从上到下）。
    pub fn tables(&self) -> Vec<TableInfo> {
        (0..self.sheets.len())
            .flat_map(|i| self.objects(i).0.to_vec())
            .collect()
    }

    /// 所有透视表。
    pub fn pivots(&self) -> Vec<PivotInfo> {
        (0..self.sheets.len())
            .flat_map(|i| self.objects(i).1.to_vec())
            .collect()
    }

    /// 按名字找表格对象或透视表（不分大小写；表格对象也认显示名）。透视表的名字只在一张表里不重复，
    /// 几张表上有同名的时用 `sheet` 分。
    pub(crate) fn scope(&self, want: &str, sheet: &str) -> Result<Scope> {
        let want = want.trim();
        let low = want.to_lowercase();
        let sheet_given = sheet;
        let sheet = sheet.trim().to_lowercase();
        let on_sheet = |s: &str| sheet.is_empty() || s.to_lowercase() == sheet;
        let idx_of = |s: &str| self.sheets.iter().position(|x| x.name == s).unwrap_or(0);
        let tables = self.tables();
        if let Some(t) = tables.iter().find(|t| {
            (t.name.to_lowercase() == low || t.display_name.to_lowercase() == low)
                && on_sheet(&t.sheet)
        }) {
            let mut note = format!("{}。", t.text());
            note.insert_str(0, &format!("表「{}」上的", t.sheet));
            return Ok(Scope {
                idx: idx_of(&t.sheet),
                name: t.name.clone(),
                area: t.area,
                header: Some((t.header_at(), t.header())),
                totals: t.totals_at(),
                note,
            });
        }
        let pivots = self.pivots();
        let found: Vec<&PivotInfo> = pivots
            .iter()
            .filter(|p| p.name.to_lowercase() == low && on_sheet(&p.sheet))
            .collect();
        if let [p] = found.as_slice() {
            return Ok(Scope {
                idx: idx_of(&p.sheet),
                name: p.name.clone(),
                area: p.area,
                header: None,
                totals: None,
                note: format!(
                    "表「{}」上的透视表「{}」{}（数据源 {}）：下面是透视表上次刷新时存在格子里的值，引擎不重算；源数据改过而没刷新的，这里还是旧的。要看刷新出来的数，在 excel_edit、excel_table 改它的那一次写 recalc=true；本来就等着刷新的，请用户在 Excel 里打开、存一次再读。",
                    p.sheet,
                    p.name,
                    p.area,
                    p.source.text()
                ),
            });
        }
        // 名字对、sheet 写成了别的表：说清它在哪张表上。
        if !sheet.is_empty() {
            let elsewhere: Vec<String> = tables
                .iter()
                .filter(|t| t.name.to_lowercase() == low || t.display_name.to_lowercase() == low)
                .map(|t| format!("表格对象「{}」在表「{}」上", t.name, t.sheet))
                .chain(
                    pivots
                        .iter()
                        .filter(|p| p.name.to_lowercase() == low)
                        .map(|p| format!("透视表「{}」在表「{}」上", p.name, p.sheet)),
                )
                .collect();
            if !elsewhere.is_empty() {
                return Err(Error::TableScope {
                    kind: "no_table",
                    text: format!(
                        "表「{}」上没有叫「{want}」的表格对象或透视表：{}。sheet 写它所在的表，或不写",
                        sheet_given.trim(),
                        elsewhere.join("；")
                    ),
                });
            }
        }
        let have: Vec<String> = if found.len() > 1 {
            found
                .iter()
                .map(|p| format!("{}（表「{}」）", p.name, p.sheet))
                .collect()
        } else {
            tables
                .iter()
                .map(|t| format!("{}（表「{}」）", t.name, t.sheet))
                .chain(
                    pivots
                        .iter()
                        .map(|p| format!("{}（表「{}」，透视表）", p.name, p.sheet)),
                )
                .collect()
        };
        Err(Error::NoTable {
            name: want.to_string(),
            have,
            many: found.len() > 1,
        })
    }
}

impl Scope {
    /// 行号范围限在它的范围里；整段在外面的报 `bad_address`。
    pub(crate) fn rows(&self, from: u32, to: Option<u32>) -> Result<(u32, Option<u32>)> {
        let asked = match to {
            Some(t) if t != from => format!("第 {from}–{t} 行"),
            _ => format!("第 {from} 行"),
        };
        let from = from.max(self.area.first_row);
        let to = to.map_or(self.area.last_row, |t| t.min(self.area.last_row));
        if from > to {
            return Err(Error::TableScope {
                kind: "bad_address",
                text: format!(
                    "「{}」占第 {}–{} 行，rows 写的{asked}在它外面：rows 写它里面的行，或不写 table 按表读",
                    self.name, self.area.first_row, self.area.last_row
                ),
            });
        }
        Ok((from, Some(to)))
    }

    /// 列限在它的范围里；没给就是它的全部列。
    pub(crate) fn columns(&self, cols: Vec<u32>, header: &[(u32, String)]) -> Result<Vec<u32>> {
        let (a, b) = (self.area.first_col, self.area.last_col);
        if cols.is_empty() {
            return Ok((a..=b).collect());
        }
        let kept: Vec<u32> = cols.into_iter().filter(|c| (a..=b).contains(c)).collect();
        if kept.is_empty() {
            let have: Vec<String> = header
                .iter()
                .map(|(c, h)| format!("{} {h}", col_name(*c)))
                .collect();
            let have = if have.is_empty() {
                String::new()
            } else {
                format!("（表头有：{}）", have.join("、"))
            };
            return Err(Error::TableScope {
                kind: "no_column",
                text: format!(
                    "「{}」占 {}–{} 列，columns 写的列都在它外面{have}：columns 写它里面的列，或不写 table 按表读",
                    self.name,
                    col_name(a),
                    col_name(b)
                ),
            });
        }
        Ok(kept)
    }

    /// 只留它那几列的（透视表的表头取它占的那块最上面一行）。
    pub(crate) fn within(&self, header: Vec<(u32, String)>) -> Vec<(u32, String)> {
        header
            .into_iter()
            .filter(|(c, _)| (self.area.first_col..=self.area.last_col).contains(c))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_part_with_header_totals_and_a_calculated_column() {
        let xml = r#"<?xml version="1.0"?><table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" id="1" name="明细" displayName="明细" ref="A1:D6" totalsRowCount="1"><autoFilter ref="A1:D5"/><tableColumns count="4"><tableColumn id="1" name="品名" totalsRowLabel="合计"/><tableColumn id="2" name="单价"/><tableColumn id="3" name="数量"/><tableColumn id="4" name="小计" totalsRowFunction="sum"><calculatedColumnFormula>明细[[#This Row],[单价]]*明细[[#This Row],[数量]]</calculatedColumnFormula></tableColumn></tableColumns></table>"#;
        let t = parse_table(xml).unwrap();
        assert_eq!((t.header, t.totals, t.kind.as_str()), (1, 1, "worksheet"));
        assert_eq!(
            t.columns[3].formula.as_deref(),
            Some("明细[[#This Row],[单价]]*明细[[#This Row],[数量]]")
        );
        let info = t.info("数据");
        assert_eq!((info.header_at(), info.totals_at()), (Some(1), Some(6)));
        assert_eq!(
            info.text(),
            "表格对象「明细」A1:D6（表头第 1 行、汇总行第 6 行；列 A 品名 · B 单价 · C 数量 · D 小计；计算列 小计）"
        );
        // 列数和范围对不上的不认。
        assert!(parse_table(&xml.replace("A1:D6", "A1:C6")).is_none());
    }

    #[test]
    fn a_pivot_and_its_cache_source() {
        let pivot = r#"<pivotTableDefinition xmlns="x" name="透视1" cacheId="1"><location ref="A3:B7" firstHeaderRow="1" firstDataRow="1" firstDataCol="1"/></pivotTableDefinition>"#;
        let p = parse_pivot(pivot).unwrap();
        assert_eq!(
            (p.name.as_str(), p.area),
            ("透视1", Area::parse("A3:B7").unwrap())
        );
        let cache = r#"<pivotCacheDefinition xmlns="x" refreshOnLoad="1"><cacheSource type="worksheet"><worksheetSource ref="A1:C9" sheet="数据"/></cacheSource><cacheFields count="1"><cacheField name="甲"/></cacheFields></pivotCacheDefinition>"#;
        let c = parse_cache(cache);
        assert_eq!(c.source.text(), "表「数据」A1:C9");
        assert!(c.refresh && c.fields == ["甲"] && c.source.kind == "range");
        let named = r#"<pivotCacheDefinition><cacheSource type="worksheet"><worksheetSource name="明细"/></cacheSource></pivotCacheDefinition>"#;
        assert_eq!(parse_cache(named).source.text(), "「明细」");
    }
}
