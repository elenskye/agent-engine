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
    /// 名字（公式里 `表1[金额]` 用的就是它）。
    pub name: String,
    pub display_name: String,
    /// 在哪张表上。
    pub sheet: String,
    /// 占的范围，含表头行和汇总行。
    pub area: Area,
    /// 列名，从左到右。
    pub columns: Vec<String>,
    pub header_row: bool,
    pub totals_row: bool,
    /// 计算列（整列一个公式）的列名。
    pub calculated: Vec<String>,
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
        format!(
            "表格对象「{}」{}（{}；{}）",
            self.name,
            self.area,
            parts.join("、"),
            more.join("；")
        )
    }
}

/// 一个透视表：放在哪、数据从哪来。格子里是上次刷新时存的值。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PivotInfo {
    pub name: String,
    /// 放在哪张表上。
    pub sheet: String,
    /// 在表上占的那块（不含上面的筛选字段）。
    pub area: Area,
    pub source: PivotSource,
}

/// 透视表的数据源：表名加范围，或表格对象名、定义的名称；都没有的是外部数据。
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PivotSource {
    pub sheet: Option<String>,
    pub range: Option<String>,
    /// 表格对象名或定义的名称。
    pub name: Option<String>,
}

impl PivotSource {
    pub fn text(&self) -> String {
        match (&self.sheet, &self.range, &self.name) {
            (_, _, Some(name)) => format!("「{name}」"),
            (Some(sheet), Some(range), None) => format!("表「{sheet}」{range}"),
            (Some(sheet), None, None) => format!("表「{sheet}」"),
            _ => "外部数据".into(),
        }
    }
}

impl PivotInfo {
    fn text(&self) -> String {
        format!(
            "透视表「{}」{}（数据源 {}；格子是上次刷新时存的值；这张表和数据源那张表都不能增删行列）",
            self.name,
            self.area,
            self.source.text()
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
            out.push_str(&format!(
                "；{}，能加行删行，不能在它的列中间增删列",
                t.text()
            ));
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
    pub name: String,
    pub display_name: String,
    pub area: Area,
    /// 表头占几行（0 是没有表头行）、汇总行占几行。
    pub header: u32,
    pub totals: u32,
    pub columns: Vec<TableColumn>,
    /// `tableType`：`worksheet`（普通的）、`queryTable`（连着外部数据）、`xml`。
    pub kind: String,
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
                let name = attr(&e, "name").or_else(|| attr(&e, "displayName"))?;
                table = Some(TableXml {
                    display_name: attr(&e, "displayName").unwrap_or_else(|| name.clone()),
                    name,
                    area: Area::parse(&attr(&e, "ref")?)?,
                    header: num("headerRowCount", 1)?,
                    totals: num("totalsRowCount", 0)?,
                    columns: vec![],
                    kind: attr(&e, "tableType").unwrap_or_else(|| "worksheet".into()),
                });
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

/// 透视表定义部件的名字和位置（`location ref`）。
pub(crate) fn parse_pivot(xml: &str) -> Option<(String, Area)> {
    let mut r = Reader::from_str(xml);
    let mut name = None;
    loop {
        match r.read_event().ok()? {
            Event::Start(e) | Event::Empty(e) => match e.local_name().as_ref() {
                "pivotTableDefinition" => name = attr(&e, "name"),
                "location" => return Some((name?, Area::parse(&attr(&e, "ref")?)?)),
                _ => {}
            },
            Event::Eof => return None,
            _ => {}
        }
    }
}

/// 透视缓存定义里的数据源（`worksheetSource`）。
pub(crate) fn parse_cache_source(xml: &str) -> PivotSource {
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(Event::Start(e) | Event::Empty(e))
                if e.local_name().as_ref() == "worksheetSource" =>
            {
                return PivotSource {
                    sheet: attr(&e, "sheet"),
                    range: attr(&e, "ref"),
                    name: attr(&e, "name"),
                };
            }
            Ok(Event::Eof) | Err(_) => return PivotSource::default(),
            _ => {}
        }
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
                let Some((name, area)) = text(target).as_deref().and_then(parse_pivot) else {
                    continue;
                };
                let source = rels_of(target)
                    .into_iter()
                    .find(|(k, _)| k == "pivotCacheDefinition")
                    .and_then(|(_, cache)| text(&cache))
                    .map(|x| parse_cache_source(&x))
                    .unwrap_or_default();
                pivots.push(PivotInfo {
                    name,
                    sheet: sheet.to_string(),
                    area,
                    source,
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
                    "表「{}」上的透视表「{}」{}（数据源 {}）：下面是透视表上次刷新时存在格子里的值，引擎不重算；源数据改过而没刷新的，这里还是旧的。",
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
        assert_eq!(
            parse_pivot(pivot),
            Some(("透视1".into(), Area::parse("A3:B7").unwrap()))
        );
        let cache = r#"<pivotCacheDefinition xmlns="x"><cacheSource type="worksheet"><worksheetSource ref="A1:C9" sheet="数据"/></cacheSource></pivotCacheDefinition>"#;
        assert_eq!(parse_cache_source(cache).text(), "表「数据」A1:C9");
        let named = r#"<pivotCacheDefinition><cacheSource type="worksheet"><worksheetSource name="明细"/></cacheSource></pivotCacheDefinition>"#;
        assert_eq!(parse_cache_source(named).text(), "「明细」");
    }
}
