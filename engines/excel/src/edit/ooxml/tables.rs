//! 表格对象（`xl/tables/tableN.xml`）跟着增删行列走：表格范围、它的筛选和排序的范围；在表格里面加的行扩进表格，
//! 新行里没给值的计算列照计算列的公式填上。删表头行、汇总行、删光数据行，在表格的列中间增删列，连着外部数据的
//! 表格对象，都拒绝。透视表的数据源写成表格对象名、定义的名称时，认出它在哪张表上（那张表照旧不能增删行列）。
//! 解析部件用 `crate::tables`。
use super::*;
use crate::tables::{TableXml, parse_table};

/// 一个表格对象部件：在哪、原文，和这一刻的样子（每一步增删以后跟着改）。
#[derive(Debug, Clone)]
pub(super) struct Table {
    pub(super) part: String,
    /// 在第几张表上。
    pub(super) sheet: usize,
    pub(super) xml: String,
    pub(super) now: TableXml,
    pub(super) changed: bool,
}

/// 表格里带范围的元素：表格自己、筛选、排序。
const RANGED: &[&str] = &["table", "autoFilter", "sortState", "sortCondition"];

/// 关系里的 Target 相对 `base`（部件所在目录）换成包里的路径。
fn resolve(base: &str, target: &str) -> String {
    let joined = match target.strip_prefix('/') {
        Some(abs) => abs.to_string(),
        None => format!("{base}/{target}"),
    };
    let mut parts: Vec<&str> = vec![];
    for p in joined.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

/// 第 `sheet` 张表（部件 `target`，关系 `rels`）上的表格对象。有指着表格对象的关系、却读不懂那个部件时
/// 交 `Reject`：这张表照旧只能改格子。
pub(super) fn read_tables(
    part: &dyn Fn(&str) -> crate::Result<Option<String>>,
    sheet: usize,
    target: &str,
    rels: Option<&str>,
) -> Result<Vec<Table>, Fail> {
    let Some(rels) = rels else {
        return Ok(vec![]);
    };
    let base = target.rsplit_once('/').map_or("", |(dir, _)| dir);
    let mut out = vec![];
    let mut r = Reader::from_str(rels);
    loop {
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) if e.local_name().as_ref() == "Relationship" => {
                if !attr(&e, "Type").is_some_and(|t| t.ends_with("/table"))
                    || attr(&e, "TargetMode").as_deref() == Some("External")
                {
                    continue;
                }
                let path = resolve(base, &attr(&e, "Target").ok_or_else(bad)?);
                let xml = part(&path)?.ok_or_else(bad)?;
                let now = parse_table(&xml).ok_or_else(bad)?;
                out.push(Table {
                    part: path,
                    sheet,
                    xml,
                    now,
                    changed: false,
                });
            }
            Ok(Event::Eof) => return Ok(out),
            Err(_) => return Err(bad().into()),
            _ => {}
        }
    }
}

/// 透视缓存的数据源写成名字（表格对象名或定义的名称）时，它在哪几张表上。
pub(super) fn named_sources(
    workbook: &str,
    names: &[String],
    tables: &[Table],
    sheets: &[Sheet],
) -> Vec<String> {
    let mut out = vec![];
    for name in names {
        if let Some(t) = tables
            .iter()
            .find(|t| t.now.name.eq_ignore_ascii_case(name))
        {
            out.push(sheets[t.sheet].name.clone());
            continue;
        }
        let Ok(defined) = defined_name(workbook, name) else {
            continue;
        };
        for formula in defined {
            out.extend(
                sheets
                    .iter()
                    .filter(|s| refers_to(&formula, &s.name))
                    .map(|s| s.name.clone()),
            );
        }
    }
    out
}

/// 工作簿里叫 `name` 的定义的名称的公式（几张表各有一个同名的时都交）。
fn defined_name(workbook: &str, name: &str) -> Result<Vec<String>, String> {
    let mut r = Reader::from_str(workbook);
    let mut out = vec![];
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if e.local_name().as_ref() == "definedName" => {
                let hit = attr(&e, "name").is_some_and(|n| n.eq_ignore_ascii_case(name));
                let end = e.to_end().into_owned();
                let span = r.read_to_end(end.name()).map_err(|_| bad())?;
                if hit {
                    out.push(unescape_raw(
                        &workbook[span.start as usize..span.end as usize],
                    ));
                }
            }
            Ok(Event::Eof) => return Ok(out),
            Err(_) => return Err(bad()),
            _ => {}
        }
    }
}

/// 计算列的公式能照原样填进新行吗：不是数组公式，也没有 `A1` 这样的引用（只有 `表1[[#This Row],[单价]]`
/// 这种结构化引用，换了行也不用改）。
fn fills_as_is(formula: &str, array: bool) -> bool {
    let mut plain = false;
    let parsed = rewrite(formula, &mut |_, r| {
        plain = true;
        Ok(r.text())
    });
    !array && parsed.is_ok() && !plain
}

/// 在第 `after` 行后加的行落在表格里面吗（表头行下面到最后一行数据下面，汇总行上面）。
fn takes_rows(t: &TableXml, after: u32) -> bool {
    let (r1, r2) = (t.area.first_row, t.area.last_row);
    r1 <= after && (after < r2 || (t.totals == 0 && after == r2))
}

impl Table {
    /// 表格里一个范围（首、末行）在这一步插行以后的样子：插在它上面一行到它最后一行之间、又在表格里面的，
    /// 范围扩进新行；别的照常平移。
    fn moved_rows(&self, a: u32, b: u32, m: Shift) -> Option<(u32, u32)> {
        match m {
            Shift::Insert { after, count }
                if takes_rows(&self.now, after) && a <= after + 1 && after <= b =>
            {
                Some((a, b + count))
            }
            _ => m.span(a, b),
        }
    }

    /// 这一步增删以后的部件。挪出上限、删光了范围的拒绝。
    fn shifted(&self, m: Shift, sheet: &str) -> Result<String, String> {
        let mut patches: Vec<(usize, usize, String)> = vec![];
        let mut r = Reader::from_str(&self.xml);
        loop {
            let at = r.buffer_position() as usize;
            match r.read_event() {
                Ok(Event::Empty(e) | Event::Start(e)) => {
                    let local = e.local_name().as_ref().to_string();
                    if !RANGED.contains(&local.as_str()) {
                        continue;
                    }
                    let Some(old) = attr(&e, "ref") else { continue };
                    let (c1, r1, c2, r2) = Area::parse(&old).ok_or_else(bad)?.bounds();
                    let moved = match m.axis() {
                        Axis::Row => self.moved_rows(r1, r2, m).map(|(x, y)| (c1, x, c2, y)),
                        Axis::Col => m.span(c1, c2).map(|(x, y)| (x, r1, y, r2)),
                    };
                    let (a, b, c, d) = moved.ok_or_else(|| {
                        format!(
                            "表「{sheet}」要删的{}盖住了表格对象「{}」的整段筛选或排序，不能删",
                            m.axis().unit(),
                            self.now.name
                        )
                    })?;
                    if c > MAX_COL || d > MAX_ROW {
                        return Err(format!(
                            "表「{sheet}」的表格对象「{}」会被挪出 Excel 的{}数上限",
                            self.now.name,
                            m.axis().unit()
                        ));
                    }
                    let new = format!("{}:{}", cell_name(a, b), cell_name(c, d));
                    if new != old {
                        let end = r.buffer_position() as usize;
                        if let Some((a, b)) = attribute_value(&self.xml[at..end], "ref") {
                            patches.push((at + a, at + b, esc_attr(&new)));
                        }
                    }
                }
                Ok(Event::Eof) => break,
                Err(_) => return Err(bad()),
                _ => {}
            }
        }
        let mut out = self.xml.clone();
        for (a, b, t) in patches.into_iter().rev() {
            out.replace_range(a..b, &t);
        }
        Ok(out)
    }

    /// 这一步碰不碰得了这个表格对象：删表头行、汇总行，在它的列中间增删列都不行。
    fn allows(&self, m: Shift, sheet: &str) -> Result<(), String> {
        let t = &self.now;
        let (c1, r1, c2, r2) = t.area.bounds();
        let name = &t.name;
        let range = t.area.to_string();
        if t.kind != "worksheet" {
            let touched = match m.axis() {
                Axis::Row => m.span(r1, r2) != Some((r1, r2)),
                Axis::Col => m.span(c1, c2) != Some((c1, c2)),
            };
            if touched {
                return Err(format!(
                    "表「{sheet}」的表格对象「{name}」连着外部数据，{}会错位：只能改格子",
                    m.axis().verb()
                ));
            }
        }
        match m {
            Shift::Delete(gone) => {
                if t.header > 0 && gone.binary_search(&r1).is_ok() {
                    return Err(format!(
                        "第 {r1} 行是表格对象「{name}」（{range}）的表头行，不能删：要去掉整个表格请在 Excel 里做"
                    ));
                }
                if t.totals > 0 && gone.binary_search(&r2).is_ok() {
                    return Err(format!(
                        "第 {r2} 行是表格对象「{name}」（{range}）的汇总行，不能删：请先在 Excel 里关掉汇总行"
                    ));
                }
                if m.span(r1 + t.header, r2 - t.totals).is_none() {
                    return Err(format!(
                        "这一批删光了表格对象「{name}」（{range}）的数据行，Excel 的表格至少要留一行数据：留一行，或在 Excel 里删整个表格"
                    ));
                }
            }
            Shift::InsertCols { after, .. } if c1 <= after && after < c2 => {
                return Err(format!(
                    "{} 列在表格对象「{name}」（{range}）的列中间，加列会改表格的列：请在 Excel 里给表格加列，或加在表格外面",
                    col_name(after)
                ));
            }
            Shift::DeleteCols(gone) => {
                if let Some(col) = gone.iter().find(|c| (c1..=c2).contains(*c)) {
                    return Err(format!(
                        "第 {} 列在表格对象「{name}」（{range}）里，删了会改表格的列：请在 Excel 里删表格的列",
                        col_name(*col)
                    ));
                }
            }
            _ => {}
        }
        Ok(())
    }
}

impl Workbook {
    fn tables_on(&self, i: usize) -> impl Iterator<Item = &Table> {
        self.tables.iter().filter(move |t| t.sheet == i)
    }

    /// 规划时查这张表上的表格对象挡不挡这一步（删的行、列一处一处查）。
    pub(super) fn check_tables(&self, i: usize, m: Shift) -> Result<(), String> {
        let sheet = &self.sheets[i].name;
        match m {
            // 删光数据行要看整批，写出时再查。
            Shift::Delete(gone) => {
                for t in self.tables_on(i) {
                    let (r1, r2) = (t.now.area.first_row, t.now.area.last_row);
                    if gone.iter().any(|g| *g == r1 || *g == r2) {
                        t.allows(m, sheet)?;
                    }
                    if t.now.kind != "worksheet" {
                        t.allows(m, sheet)?;
                    }
                }
                Ok(())
            }
            _ => self.tables_on(i).try_for_each(|t| t.allows(m, sheet)),
        }
    }

    /// 改的是表格对象表头里的列名吗：表头格子的字必须和 `tableColumn` 的名字逐字一样，不然 Excel 打开要修复
    /// （列名记在表格对象里），拒绝；`written` 是这一格照写入规则会写成的值（`None` 是写不了）。写成和原来
    /// 一样的字放行。汇总行里那一列有汇总函数（`totalsRowFunction`）的格子由表格对象管着，也拒绝。
    pub(super) fn check_table_cell(
        &self,
        i: usize,
        (col, row): (u32, u32),
        written: Option<&Typed>,
    ) -> Result<(), String> {
        for t in self.tables_on(i) {
            let a = t.now.area;
            if !(a.first_col..=a.last_col).contains(&col) {
                continue;
            }
            let column = &t.now.columns[(col - a.first_col) as usize];
            if t.now.header > 0 && row == a.first_row {
                let name = crate::xml::ooxml_unescape(&column.name);
                if !matches!(written, Some(Typed::Text(x)) if *x == name) {
                    return Err(format!(
                        "{} 是表格对象「{}」的列名「{name}」，表头格子的字要和列名一模一样（前面多空格、写成数或公式都不行；尾部的空格会去掉），改了 Excel 打开要修复：列名请在 Excel 里改",
                        cell_name(col, row),
                        t.now.name
                    ));
                }
            }
            if t.now.totals > 0 && row == a.last_row && column.totals_function {
                return Err(format!(
                    "{} 在表格对象「{}」的汇总行里，这一列（{}）的汇总由表格对象管理，请在 Excel 里改",
                    cell_name(col, row),
                    t.now.name,
                    crate::xml::ooxml_unescape(&column.name)
                ));
            }
        }
        Ok(())
    }

    /// 在第 `after` 行后加的行：落在表格里面时，没给值的计算列照计算列的公式填上。
    pub(super) fn filled_rows(
        &self,
        i: usize,
        after: u32,
        rows: &[Vec<String>],
    ) -> Vec<Vec<String>> {
        let mut rows = rows.to_vec();
        for t in self.tables_on(i).filter(|t| takes_rows(&t.now, after)) {
            for (k, column) in t.now.columns.iter().enumerate() {
                let Some(f) = column.formula.as_deref() else {
                    continue;
                };
                if !fills_as_is(f, column.array) {
                    continue;
                }
                let at = (t.now.area.first_col as usize) + k - 1;
                for row in &mut rows {
                    if row.get(at).is_none_or(|v| v.trim().is_empty()) {
                        if row.len() <= at {
                            row.resize(at + 1, String::new());
                        }
                        row[at] = format!("={f}");
                    }
                }
            }
        }
        rows
    }

    /// 预览里的提醒：新行扩进了哪个表格对象、哪几列照计算列填了公式、哪几列要自己写公式。
    pub(super) fn table_warnings(
        &self,
        sheet: &str,
        after: u32,
        rows: &[Vec<String>],
    ) -> Vec<String> {
        let Ok(i) = self.sheet_index(sheet) else {
            return vec![];
        };
        let mut out = vec![];
        for t in self.tables_on(i).filter(|t| takes_rows(&t.now, after)) {
            let name = &t.now.name;
            out.push(format!(
                "第 {after} 行后加的行在表格对象「{name}」（{}）里，表格范围扩进新行",
                t.now.area
            ));
            for (k, column) in t.now.columns.iter().enumerate() {
                let Some(f) = column.formula.as_deref() else {
                    continue;
                };
                let col = t.now.area.first_col + k as u32;
                let empty = rows
                    .iter()
                    .any(|r| r.get(col as usize - 1).is_none_or(|v| v.trim().is_empty()));
                if !empty {
                    continue;
                }
                let letter = col_name(col);
                if fills_as_is(f, column.array) {
                    out.push(format!(
                        "新行的 {letter} 列（{}）没给值，照表格对象「{name}」的计算列填了公式 ={f}",
                        column.name
                    ));
                } else {
                    out.push(format!(
                        "{letter} 列（{}）是表格对象「{name}」的计算列，公式里有普通的格子引用，引擎不替新行填：新行要自己写公式",
                        column.name
                    ));
                }
            }
        }
        out
    }

    /// 写出时第 `i` 张表这一步增删以后，它上面的表格对象跟着改。
    pub(super) fn move_tables(&mut self, i: usize, m: Shift) -> Result<(), String> {
        let sheet = self.sheets[i].name.clone();
        for t in self.tables.iter_mut().filter(|t| t.sheet == i) {
            t.allows(m, &sheet)?;
            let xml = t.shifted(m, &sheet)?;
            if xml != t.xml {
                t.now = parse_table(&xml).ok_or_else(bad)?;
                t.xml = xml;
                t.changed = true;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(xml_ref: &str, totals: u32) -> Table {
        let xml = format!(
            "<table xmlns=\"x\" id=\"1\" name=\"明细\" displayName=\"明细\" ref=\"{xml_ref}\" totalsRowCount=\"{totals}\"><autoFilter ref=\"A1:C4\"/><tableColumns count=\"3\"><tableColumn id=\"1\" name=\"品名\"/><tableColumn id=\"2\" name=\"金额\"/><tableColumn id=\"3\" name=\"两倍\"><calculatedColumnFormula>明细[[#This Row],[金额]]*2</calculatedColumnFormula></tableColumn></tableColumns></table>"
        );
        Table {
            part: "xl/tables/table1.xml".into(),
            sheet: 0,
            now: parse_table(&xml).unwrap(),
            xml,
            changed: false,
        }
    }

    fn refs(xml: &str) -> Vec<String> {
        xml.split("ref=\"")
            .skip(1)
            .map(|s| s.split('"').next().unwrap().to_string())
            .collect()
    }

    #[test]
    fn rows_inside_grow_the_table_and_its_filter() {
        // 没有汇总行：加在最后一行数据下面也扩进来。
        let t = table("A1:C4", 0);
        let grown = t
            .shifted(Shift::Insert { after: 4, count: 2 }, "s")
            .unwrap();
        assert_eq!(refs(&grown), ["A1:C6", "A1:C6"]);
        // 表头下面加的行也在表格里。
        let top = t
            .shifted(Shift::Insert { after: 1, count: 1 }, "s")
            .unwrap();
        assert_eq!(refs(&top), ["A1:C5", "A1:C5"]);
        // 表格上面加行整个往下挪，下面隔一行加的不动。
        let above = t
            .shifted(Shift::Insert { after: 0, count: 1 }, "s")
            .unwrap();
        assert_eq!(refs(&above), ["A2:C5", "A2:C5"]);
        assert_eq!(
            t.shifted(Shift::Insert { after: 5, count: 1 }, "s")
                .unwrap(),
            t.xml
        );
        // 有汇总行（第 5 行）：最后一行数据下面加的进表格，汇总行下面加的不进。
        let s = table("A1:C5", 1);
        let inside = s
            .shifted(Shift::Insert { after: 4, count: 1 }, "s")
            .unwrap();
        assert_eq!(refs(&inside), ["A1:C6", "A1:C5"]);
        assert_eq!(
            s.shifted(Shift::Insert { after: 5, count: 1 }, "s")
                .unwrap(),
            s.xml
        );
        // 删行缩小。
        let fewer = s.shifted(Shift::Delete(&[2, 3]), "s").unwrap();
        assert_eq!(refs(&fewer), ["A1:C3", "A1:C2"]);
    }

    #[test]
    fn header_totals_last_data_row_and_columns_inside_are_refused() {
        let t = table("A1:C5", 1);
        let why = |m| t.allows(m, "s").unwrap_err();
        assert!(why(Shift::Delete(&[1])).contains("表头行"));
        assert!(why(Shift::Delete(&[5])).contains("汇总行"));
        assert!(why(Shift::Delete(&[2, 3, 4])).contains("删光"));
        assert!(t.allows(Shift::Delete(&[2, 3]), "s").is_ok());
        assert!(why(Shift::InsertCols { after: 1, count: 1 }).contains("列中间"));
        assert!(
            t.allows(Shift::InsertCols { after: 3, count: 1 }, "s")
                .is_ok()
        );
        assert!(
            t.allows(Shift::InsertCols { after: 0, count: 1 }, "s")
                .is_ok()
        );
        assert!(why(Shift::DeleteCols(&[3])).contains("第 C 列"));
        let moved = t
            .shifted(Shift::InsertCols { after: 0, count: 2 }, "s")
            .unwrap();
        assert_eq!(refs(&moved), ["C1:E5", "C1:E4"]);
    }

    #[test]
    fn only_structured_formulas_are_filled_as_is() {
        assert!(fills_as_is("明细[[#This Row],[金额]]*2", false));
        assert!(fills_as_is("Sales[[#This Row],[Q1]]+1", false));
        assert!(!fills_as_is("B2*2", false));
        assert!(!fills_as_is("明细[[#This Row],[金额]]*2", true));
    }
}
