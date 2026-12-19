//! 表格对象（`xl/tables/tableN.xml`）跟着增删行列走：表格范围、它的筛选和排序的范围；在表格里面加的行扩进表格，
//! 新行里没给值的计算列照计算列的公式填上。表格里面（含紧挨着最后一列右边）加的列扩进表格、加 `tableColumn`，
//! 删的列去掉 `tableColumn`，筛选的 `colId`、排序条件跟着改（列名、删列的检查在 `columns.rs`）。删表头行、
//! 汇总行、删光数据行或列，连着外部数据的表格对象，都拒绝。透视表的数据源写成表格对象名、定义的名称时，认出它
//! 在哪张表上（那张表照旧不能增删行列）。解析部件用 `crate::tables`。
use super::*;
use crate::pkg::resolve;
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
    let base = dir_of(target);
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

    /// 表格里一段列（首、末列）在这一步加列以后的样子：表格、筛选、排序停在表格最后一列、又正好加在它右边的，
    /// 扩进新列；别的照常平移。
    fn moved_cols(&self, local: &str, a: u32, b: u32, m: Shift) -> Option<(u32, u32)> {
        match m {
            Shift::InsertCols { after, count }
                if self.now.kind == "worksheet"
                    && after == self.now.area.last_col
                    && b == after
                    && local != "sortCondition" =>
            {
                Some((a, b + count))
            }
            _ => m.span(a, b),
        }
    }

    /// 这一步增删列以后的 `tableColumns`、筛选的 `colId`、排序条件；不动列的交 `None`。`names` 是加在表格里的
    /// 列的列名（`Workbook::table_cols`）。
    fn columns_moved(
        &self,
        m: Shift,
        names: &HashMap<(String, u32), Vec<String>>,
        sheet: &str,
    ) -> Result<Option<String>, String> {
        use crate::table::objects;
        let (c1, c2) = (self.now.area.first_col, self.now.area.last_col);
        match m {
            Shift::InsertCols { after, count } if c1 <= after && after <= c2 => {
                if self.now.kind != "worksheet" {
                    return Ok(None);
                }
                let new = names.get(&(self.part.clone(), after)).ok_or_else(bad)?;
                if new.len() != count as usize {
                    return Err(bad());
                }
                let at = (after + 1 - c1) as usize;
                let mut cols = objects::column_xmls(&self.xml).ok_or_else(bad)?;
                let prefix = objects::prefix_of(&self.xml);
                let mut id = objects::max_column_id(&self.xml);
                if id.checked_add(count).is_none() {
                    return Err("表格对象的列编号已用完".into());
                }
                let fresh: Vec<String> = new
                    .iter()
                    .map(|n| {
                        id += 1;
                        objects::new_column(&prefix, id, n)
                    })
                    .collect();
                cols.splice(at..at, fresh);
                let xml = objects::with_columns(&self.xml, &cols).ok_or_else(bad)?;
                let map = |k: u32| Some(if k as usize >= at { k + count } else { k });
                Ok(Some(
                    objects::with_columns_moved(&xml, &map, &[]).ok_or_else(bad)?,
                ))
            }
            Shift::DeleteCols(gone) => {
                let inside: Vec<u32> = gone
                    .iter()
                    .copied()
                    .filter(|c| (c1..=c2).contains(c))
                    .collect();
                if inside.is_empty() {
                    return Ok(None);
                }
                let mut cols = objects::column_xmls(&self.xml).ok_or_else(bad)?;
                if inside.len() >= cols.len() {
                    return Err(format!(
                        "这一批删光了表「{sheet}」的表格对象「{}」（{}）的列：要整个去掉用 excel_table 的 delete_tables",
                        self.now.name, self.now.area
                    ));
                }
                let ks: Vec<usize> = inside.iter().map(|c| (c - c1) as usize).collect();
                for k in ks.iter().rev() {
                    cols.remove(*k);
                }
                let xml = objects::with_columns(&self.xml, &cols).ok_or_else(bad)?;
                let map = |k: u32| {
                    (!ks.contains(&(k as usize)))
                        .then(|| k - ks.iter().filter(|x| **x < k as usize).count() as u32)
                };
                Ok(Some(
                    objects::with_columns_moved(&xml, &map, &inside).ok_or_else(bad)?,
                ))
            }
            _ => Ok(None),
        }
    }

    /// 这一步增删以后的部件（`xml` 是这一刻的原文）。挪出上限、删光了范围的拒绝。
    fn shifted(&self, xml: &str, m: Shift, sheet: &str) -> Result<String, String> {
        let mut patches: Vec<(usize, usize, String)> = vec![];
        let mut r = Reader::from_str(xml);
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
                        Axis::Col => self
                            .moved_cols(&local, c1, c2, m)
                            .map(|(x, y)| (x, r1, y, r2)),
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
                        if let Some((a, b)) = value_span(&xml[at..end], "ref") {
                            patches.push((at + a, at + b, esc_attr(&new)));
                        }
                    }
                }
                Ok(Event::Eof) => break,
                Err(_) => return Err(bad()),
                _ => {}
            }
        }
        let mut out = xml.to_string();
        for (a, b, t) in patches.into_iter().rev() {
            out.replace_range(a..b, &t);
        }
        Ok(out)
    }

    /// 这一步碰不碰得了这个表格对象：删表头行、汇总行、删光数据行或列都不行。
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
            Shift::DeleteCols(gone) if (c1..=c2).all(|c| gone.binary_search(&c).is_ok()) => {
                return Err(format!(
                    "这一批删光了表格对象「{name}」（{range}）的列：要整个去掉用 excel_table 的 delete_tables"
                ));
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
        rename: bool,
    ) -> Result<(), String> {
        for t in self.tables_on(i) {
            let a = t.now.area;
            if !(a.first_col..=a.last_col).contains(&col) {
                continue;
            }
            let column = &t.now.columns[(col - a.first_col) as usize];
            if t.now.header > 0 && row == a.first_row {
                let name = crate::xml::ooxml_unescape(&column.name);
                if rename && t.now.kind == "worksheet" {
                    // 改列名：新列名在 `columns.rs` 定，公式、错误值不行
                    if matches!(written, Some(Typed::Formula(_)) | None) {
                        return Err(format!(
                            "{} 是表格对象「{}」的列名「{name}」，表头不能写公式：列名要是字",
                            cell_name(col, row),
                            t.now.name
                        ));
                    }
                } else if !matches!(written, Some(Typed::Text(x)) if *x == name) {
                    return Err(format!(
                        "{} 是表格对象「{}」的列名「{name}」，表头格子的字要和列名一模一样，改了 Excel 打开要修复：改列名请用 changes 单独改这一格",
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
        let names = &self.table_cols;
        for t in self.tables.iter_mut().filter(|t| t.sheet == i) {
            t.allows(m, &sheet)?;
            let cols = t.columns_moved(m, names, &sheet)?;
            let xml = t.shifted(cols.as_deref().unwrap_or(&t.xml), m, &sheet)?;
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
            .shifted(&t.xml, Shift::Insert { after: 4, count: 2 }, "s")
            .unwrap();
        assert_eq!(refs(&grown), ["A1:C6", "A1:C6"]);
        // 表头下面加的行也在表格里。
        let top = t
            .shifted(&t.xml, Shift::Insert { after: 1, count: 1 }, "s")
            .unwrap();
        assert_eq!(refs(&top), ["A1:C5", "A1:C5"]);
        // 表格上面加行整个往下挪，下面隔一行加的不动。
        let above = t
            .shifted(&t.xml, Shift::Insert { after: 0, count: 1 }, "s")
            .unwrap();
        assert_eq!(refs(&above), ["A2:C5", "A2:C5"]);
        assert_eq!(
            t.shifted(&t.xml, Shift::Insert { after: 5, count: 1 }, "s")
                .unwrap(),
            t.xml
        );
        // 有汇总行（第 5 行）：最后一行数据下面加的进表格，汇总行下面加的不进。
        let s = table("A1:C5", 1);
        let inside = s
            .shifted(&s.xml, Shift::Insert { after: 4, count: 1 }, "s")
            .unwrap();
        assert_eq!(refs(&inside), ["A1:C6", "A1:C5"]);
        assert_eq!(
            s.shifted(&s.xml, Shift::Insert { after: 5, count: 1 }, "s")
                .unwrap(),
            s.xml
        );
        // 删行缩小。
        let fewer = s.shifted(&s.xml, Shift::Delete(&[2, 3]), "s").unwrap();
        assert_eq!(refs(&fewer), ["A1:C3", "A1:C2"]);
    }

    #[test]
    fn header_totals_last_data_row_and_all_columns_are_refused() {
        let t = table("A1:C5", 1);
        let why = |m| t.allows(m, "s").unwrap_err();
        assert!(why(Shift::Delete(&[1])).contains("表头行"));
        assert!(why(Shift::Delete(&[5])).contains("汇总行"));
        assert!(why(Shift::Delete(&[2, 3, 4])).contains("删光"));
        assert!(t.allows(Shift::Delete(&[2, 3]), "s").is_ok());
        // 表格里增删列放行（`docs/decisions.md`「表格对象和透视表」），删光列拒绝。
        assert!(
            t.allows(Shift::InsertCols { after: 1, count: 1 }, "s")
                .is_ok()
        );
        assert!(t.allows(Shift::DeleteCols(&[3]), "s").is_ok());
        assert!(why(Shift::DeleteCols(&[1, 2, 3])).contains("删光"));
        let moved = t
            .shifted(&t.xml, Shift::InsertCols { after: 0, count: 2 }, "s")
            .unwrap();
        assert_eq!(refs(&moved), ["C1:E5", "C1:E4"]);
    }

    #[test]
    fn columns_inside_follow_names_filters_and_sorting() {
        let xml = "<table xmlns=\"x\" id=\"1\" name=\"明细\" displayName=\"明细\" ref=\"A1:C4\"><autoFilter ref=\"A1:C4\"><filterColumn colId=\"1\"/><filterColumn colId=\"2\"/></autoFilter><sortState ref=\"A2:C4\"><sortCondition ref=\"B2:B4\"/></sortState><tableColumns count=\"3\"><tableColumn id=\"1\" name=\"品名\"/><tableColumn id=\"2\" name=\"金额\"/><tableColumn id=\"3\" name=\"备注\"/></tableColumns></table>".to_string();
        let t = Table {
            part: "xl/tables/table1.xml".into(),
            sheet: 0,
            now: parse_table(&xml).unwrap(),
            xml,
            changed: false,
        };
        let mut names = HashMap::new();
        names.insert((t.part.clone(), 1), vec!["单价".to_string()]);
        names.insert((t.part.clone(), 3), vec!["列1".to_string()]);
        // 加在 A 列后：新列在第 2 列，后面的筛选 colId 加一
        let m = Shift::InsertCols { after: 1, count: 1 };
        let cols = t.columns_moved(m, &names, "s").unwrap().unwrap();
        let out = t.shifted(&cols, m, "s").unwrap();
        let now = parse_table(&out).unwrap();
        let got: Vec<&str> = now.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(got, ["品名", "单价", "金额", "备注"]);
        assert_eq!(refs(&out), ["A1:D4", "A1:D4", "A2:D4", "C2:C4"]);
        assert!(
            out.contains("colId=\"2\"")
                && out.contains("colId=\"3\"")
                && out.contains("id=\"4\" name=\"单价\"")
        );
        // 紧挨着最后一列右边加的扩进表格，排序条件不扩
        let m = Shift::InsertCols { after: 3, count: 1 };
        let cols = t.columns_moved(m, &names, "s").unwrap().unwrap();
        let out = t.shifted(&cols, m, "s").unwrap();
        assert_eq!(refs(&out), ["A1:D4", "A1:D4", "A2:D4", "B2:B4"]);
        // 删 B 列：它上面的筛选、唯一的排序条件连 sortState 去掉，后面的 colId 减一
        let m = Shift::DeleteCols(&[2]);
        let cols = t.columns_moved(m, &names, "s").unwrap().unwrap();
        let out = t.shifted(&cols, m, "s").unwrap();
        assert_eq!(refs(&out), ["A1:B4", "A1:B4"]);
        assert!(
            out.contains("colId=\"1\"")
                && !out.contains("colId=\"2\"")
                && !out.contains("sortState")
        );
        assert!(
            t.columns_moved(Shift::DeleteCols(&[1, 2, 3]), &names, "s")
                .is_err()
        );
    }

    #[test]
    fn only_structured_formulas_are_filled_as_is() {
        assert!(fills_as_is("明细[[#This Row],[金额]]*2", false));
        assert!(fills_as_is("Sales[[#This Row],[Q1]]+1", false));
        assert!(!fills_as_is("B2*2", false));
        assert!(!fills_as_is("明细[[#This Row],[金额]]*2", true));
    }
}
