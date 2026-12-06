//! 给 `excel_sheet` 新建的表写格子：值的认法、日期和百分比的样式同改格子；第一行不加粗。
use super::*;

/// 一份工作簿里新表的格子，几张新表共用一份样式表。
pub(crate) struct NewCells {
    styles: Styles,
    has_styles: bool,
    date1904: bool,
}

impl NewCells {
    pub(crate) fn new(styles_xml: Option<&str>, date1904: bool) -> Result<NewCells, String> {
        let (styles, has_styles) = match styles_xml {
            Some(xml) => (Styles::parse(xml)?, true),
            None => (Styles::default(), false),
        };
        Ok(NewCells {
            styles,
            has_styles,
            date1904,
        })
    }

    /// `rows` 写成 `<row>` 们（不带 `sheetData`）。拒绝的原因带格子地址。
    pub(crate) fn rows(
        &mut self,
        sheet: &str,
        rows: &[Vec<String>],
        cancel: Option<&Cancel>,
    ) -> Result<String, String> {
        if rows.len() > MAX_ROW as usize {
            return Err("超出了 Excel 的行数".into());
        }
        let mut body = String::new();
        for (ri, row) in rows.iter().enumerate() {
            check_cancel(cancel)?;
            if row.len() > MAX_COL as usize {
                return Err("超出了 Excel 的列数".into());
            }
            let n = ri as u32 + 1;
            let mut cells = String::new();
            for (ci, value) in row.iter().enumerate() {
                let col = ci as u32 + 1;
                let v = typed(value, None, false, false, self.date1904)
                    .map_err(|e| format!("{}{n}：{e}", col_name(col)))?;
                if let Typed::Formula(f) = &v
                    && names_itself(f, sheet, col, n)
                {
                    let addr = cell_name(col, n);
                    return Err(format!("{addr}：{}", self_loop(&addr)));
                }
                if v == Typed::Empty {
                    continue;
                }
                let mut c = Cell {
                    col,
                    s: None,
                    t: None,
                    other: String::new(),
                    f: None,
                    v: None,
                    is_raw: None,
                    rest: String::new(),
                    raw: None,
                };
                fill(&mut c, &mut self.styles, self.has_styles, v, "");
                cells.push_str(&cell_xml("", n, &c));
            }
            if !cells.is_empty() {
                body.push_str(&format!("<row r=\"{n}\">{cells}</row>"));
            }
        }
        Ok(body)
    }

    /// 加了日期、百分比样式时，新的 styles.xml。
    pub(crate) fn styles(&self, original: &str) -> Option<String> {
        (self.styles.xfs.len() > self.styles.read).then(|| with_new_xfs(original, &self.styles))
    }
}

/// 要求 Excel 打开时全量重算（同改格子）。
pub(crate) fn recalc(workbook: &str) -> String {
    with_recalc(workbook)
}
