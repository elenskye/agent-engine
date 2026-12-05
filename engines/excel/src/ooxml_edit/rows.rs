//! 一张表上的写入：改格子、插行删行、平移表内的范围和公式，写回工作表 XML。
use super::*;

impl Sheet {
    /// 新格子优先继承行样式，其次继承列样式。
    pub(super) fn new_cell_style(&self, row: &Row, col: u32) -> Option<u32> {
        if row.attrs.contains("customFormat=\"1\"")
            && let Some(s) = row
                .attrs
                .split(" s=\"")
                .nth(1)
                .and_then(|x| x.split('"').next())
                .and_then(|v| v.parse().ok())
        {
            return Some(s);
        }
        self.cols
            .iter()
            .find(|(a, b, _)| col >= *a && col <= *b)
            .map(|x| x.2)
    }

    pub(super) fn expand_shared(&mut self, only: Option<u32>) {
        let mut masters: HashMap<u32, (u32, u32, String)> = HashMap::new();
        for r in &self.rows {
            for c in &r.cells {
                if let Some(f) = &c.f
                    && f.kind == FKind::Shared
                    && !f.text.is_empty()
                    && let Some(si) = f.si
                {
                    masters.insert(si, (c.col, r.r, f.text.clone()));
                }
            }
        }
        for r in &mut self.rows {
            let row = r.r;
            for c in &mut r.cells {
                let Some(f) = c.f.as_mut() else { continue };
                if f.kind != FKind::Shared || only.is_some_and(|o| f.si != Some(o)) {
                    continue;
                }
                if let Some((mc, mr, text)) = f.si.and_then(|si| masters.get(&si)) {
                    f.text = translate(text, c.col as i64 - *mc as i64, row as i64 - *mr as i64);
                    f.kind = FKind::Normal;
                    f.si = None;
                    f.reference = None;
                    c.raw = None;
                }
            }
        }
    }

    pub(super) fn set(
        &mut self,
        styles: &mut Styles,
        has_styles: bool,
        date1904: bool,
        strings: &[String],
        (col, row): (u32, u32),
        value: &str,
    ) -> Result<(), String> {
        // 改掉共享公式主格之前先展开子格。
        let master_si = self
            .rows
            .iter()
            .find(|r| r.r == row)
            .and_then(|r| r.cells.iter().find(|c| c.col == col))
            .and_then(|c| c.f.as_ref())
            .filter(|f| f.kind == FKind::Shared && !f.text.is_empty())
            .and_then(|f| f.si);
        if let Some(si) = master_si {
            self.expand_shared(Some(si));
        }
        let at = match self.rows.binary_search_by_key(&row, |r| r.r) {
            Ok(i) => i,
            Err(i) => {
                self.rows.insert(
                    i,
                    Row {
                        r: row,
                        ..Row::default()
                    },
                );
                i
            }
        };
        let style = self.new_cell_style(&self.rows[at], col);
        let pfx = self.pfx.clone();
        let r = &mut self.rows[at];
        let ci = match r.cells.binary_search_by_key(&col, |c| c.col) {
            Ok(i) => i,
            Err(i) => {
                r.cells.insert(
                    i,
                    Cell {
                        col,
                        s: style,
                        t: None,
                        other: String::new(),
                        f: None,
                        v: None,
                        is_raw: None,
                        rest: String::new(),
                        raw: None,
                    },
                );
                i
            }
        };
        let c = &mut r.cells[ci];
        let was_text = matches!(c.t.as_deref(), Some("s" | "inlineStr" | "str"));
        let old = match c.t.as_deref() {
            Some("s") => {
                c.v.as_deref()
                    .and_then(|v| v.trim().parse::<usize>().ok())
                    .and_then(|i| strings.get(i))
                    .cloned()
            }
            Some("inlineStr") => c.is_raw.as_deref().map(t_text),
            _ => None,
        };
        let v = typed(
            value,
            old.as_deref(),
            was_text,
            styles.is_date(c.s),
            date1904,
        )?;
        fill(c, styles, has_styles, v, &pfx);
        self.changed = true;
        Ok(())
    }

    /// 在指定位置后插行，照抄上一行的行高和每格样式（不抄隐藏、分级）。
    /// `adjust` 把新行里写的公式（第几行新行）换到这一刻的行号，见 `new_row_formula`。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn insert_rows(
        &mut self,
        styles: &mut Styles,
        has_styles: bool,
        date1904: bool,
        after: u32,
        rows: &[Vec<String>],
        adjust: &dyn Fn(String, u32) -> Result<String, String>,
        cancel: Option<&Cancel>,
    ) -> Result<(), String> {
        let count = rows.len() as u32;
        if self
            .rows
            .last()
            .is_some_and(|row| row.r > after && row.r > MAX_ROW - count)
        {
            return Err("新增行会把现有数据移出 Excel 的行数上限".into());
        }
        let model = self.rows.iter().find(|r| r.r == after).cloned();
        self.move_rows(Shift::Insert { after, count }, cancel)?;
        let at = self.rows.partition_point(|r| r.r <= after);
        let attrs = model
            .as_ref()
            .map(|m| without_keys(&m.attrs, &["hidden", "outlineLevel", "collapsed"]))
            .unwrap_or_default();
        for (k, values) in rows.iter().enumerate() {
            check_cancel(cancel)?;
            let number = after + k as u32 + 1;
            let mut row = Row {
                r: number,
                attrs: attrs.clone(),
                cells: vec![],
            };
            let width = values.len() as u32;
            for col in 1..=width.max(
                model
                    .as_ref()
                    .and_then(|m| m.cells.last().map(|c| c.col))
                    .unwrap_or(0),
            ) {
                let value = values.get(col as usize - 1).map_or("", |v| v.as_str());
                let s = model
                    .as_ref()
                    .and_then(|m| m.cells.iter().find(|c| c.col == col))
                    .and_then(|c| c.s);
                if s.is_none() && value.trim().is_empty() {
                    continue;
                }
                let mut c = Cell {
                    col,
                    s,
                    t: None,
                    other: String::new(),
                    f: None,
                    v: None,
                    is_raw: None,
                    rest: String::new(),
                    raw: None,
                };
                let v = match typed(value, None, false, styles.is_date(s), date1904)? {
                    Typed::Formula(f) => Typed::Formula(adjust(f, number)?),
                    v => v,
                };
                fill(&mut c, styles, has_styles, v, &self.pfx.clone());
                row.cells.push(c);
            }
            self.rows.insert(at + k, row);
        }
        self.changed = true;
        Ok(())
    }

    /// 平移行号以及工作表内与行绑定的范围。
    pub(super) fn move_rows(&mut self, m: Shift, cancel: Option<&Cancel>) -> Result<(), String> {
        self.expand_shared(None);
        if let Shift::Delete(gone) = m {
            self.rows.retain(|r| gone.binary_search(&r.r).is_err());
        }
        let name = self.name.clone();
        for r in &mut self.rows {
            check_cancel(cancel)?;
            if let Some(n) = m.one(r.r)
                && n != r.r
            {
                r.r = n;
                for c in &mut r.cells {
                    c.raw = None;
                }
            }
            for c in &mut r.cells {
                if let Some(f) =
                    c.f.as_mut()
                        .filter(|f| f.kind == FKind::Array || f.kind == FKind::Table)
                    && let Some(reference) = &f.reference
                {
                    check_range_bounds(reference, m, &name)?;
                    if let Some(moved) = moved_sqref(reference, m) {
                        f.reference = Some(moved);
                        c.raw = None;
                    }
                }
            }
        }
        if self.merged.iter().any(|(_, first, _, last)| {
            m.span(*first, *last)
                .is_some_and(|(x, y)| x > MAX_ROW || y > MAX_ROW)
        }) {
            return Err("新增行会把合并范围移出 Excel 的行数上限".into());
        }
        self.merged = self
            .merged
            .iter()
            .filter_map(|(a, b, c, d)| m.span(*b, *d).map(|(x, y)| (*a, x, *c, y)))
            .collect();
        self.tail = moved_tail(&self.tail, &self.name, m)?;
        self.changed = true;
        Ok(())
    }

    pub(super) fn formulas_moved(
        &mut self,
        sheet: &str,
        m: Shift,
        cancel: Option<&Cancel>,
    ) -> Result<(), String> {
        let needs_expanding = self.name == sheet
            || self.rows.iter().any(|r| {
                r.cells.iter().any(|c| {
                    c.f.as_ref().is_some_and(|f| {
                        f.kind == FKind::Shared
                            && (f.text.contains(sheet) || refers_to(&f.text, sheet))
                    })
                })
            });
        if needs_expanding {
            self.expand_shared(None);
        }
        let here = self.name.clone();
        let insert = match m {
            Shift::Insert { after, count } => Some((after, count)),
            Shift::Delete(_) => None,
        };
        for r in &mut self.rows {
            check_cancel(cancel)?;
            for c in &mut r.cells {
                let Some(f) = c.f.as_mut() else { continue };
                if f.text.is_empty() {
                    continue;
                }
                let mut new = shift_formula(&f.text, &here, sheet, m)?;
                if let Some((after, count)) =
                    insert.filter(|(after, _)| grows_into(&f.text, &here, sheet, r.r, *after))
                {
                    new = grown_into(&new, &here, sheet, r.r, after, count);
                }
                if new != f.text {
                    f.text = new;
                    c.raw = None;
                    self.changed = true;
                }
            }
        }
        // 别的表上的条件格式、数据验证公式点到这张表的，也跟着移。
        if self.name != sheet
            && let Some(tail) = moved_rule_formulas(&self.tail, &here, sheet, m)?
        {
            self.tail = tail;
            self.changed = true;
        }
        Ok(())
    }

    pub(super) fn xml(&self) -> String {
        let p = &self.pfx;
        let mut out =
            String::with_capacity(self.head.len() + self.tail.len() + self.rows.len() * 64);
        let (mut first, mut last_col, mut last_row, mut first_row) = (MAX_COL, 0, 0, 0);
        let mut body = String::new();
        for r in &self.rows {
            if !r.cells.is_empty() {
                first_row = if first_row == 0 { r.r } else { first_row };
                last_row = r.r;
                first = first.min(r.cells[0].col);
                last_col = last_col.max(r.cells[r.cells.len() - 1].col);
            }
            body.push_str(&format!("<{p}row r=\"{}\"{}", r.r, r.attrs));
            if r.cells.is_empty() {
                body.push_str("/>");
                continue;
            }
            body.push('>');
            for c in &r.cells {
                match &c.raw {
                    Some(raw) => body.push_str(raw),
                    None => body.push_str(&cell_xml(p, r.r, c)),
                }
            }
            body.push_str(&format!("</{p}row>"));
        }
        // 已使用范围。
        let head = if first_row > 0 {
            with_dimension(
                &self.head,
                &format!(
                    "{}{first_row}:{}{last_row}",
                    col_name(first),
                    col_name(last_col)
                ),
            )
        } else {
            self.head.clone()
        };
        out.push_str(&head);
        out.push_str(&body);
        out.push_str(&self.tail);
        out
    }
}

pub(super) fn cell_xml(p: &str, row: u32, c: &Cell) -> String {
    let mut out = format!("<{p}c r=\"{}{row}\"", col_name(c.col));
    if let Some(s) = c.s {
        out.push_str(&format!(" s=\"{s}\""));
    }
    if let Some(t) = &c.t {
        out.push_str(&format!(" t=\"{t}\""));
    }
    out.push_str(&c.other);
    let mut inner = String::new();
    if let Some(f) = &c.f {
        inner.push_str(&format!("<{p}f"));
        match f.kind {
            FKind::Shared => inner.push_str(" t=\"shared\""),
            FKind::Array => inner.push_str(" t=\"array\""),
            FKind::Table => inner.push_str(" t=\"dataTable\""),
            FKind::Normal => {}
        }
        if let Some(reference) = &f.reference {
            inner.push_str(&format!(" ref=\"{}\"", esc_attr(reference)));
        }
        if let Some(si) = f.si {
            inner.push_str(&format!(" si=\"{si}\""));
        }
        inner.push_str(&f.attrs);
        if f.text.is_empty() {
            inner.push_str("/>");
        } else {
            inner.push_str(&format!(">{}</{p}f>", esc(&f.text)));
        }
    }
    if let Some(v) = &c.v {
        inner.push_str(&format!("<{p}v>{v}</{p}v>"));
    }
    if let Some(is) = &c.is_raw {
        inner.push_str(&format!("<{p}is>{is}</{p}is>"));
    }
    inner.push_str(&c.rest);
    if inner.is_empty() {
        out.push_str("/>");
    } else {
        out.push_str(&format!(">{inner}</{p}c>"));
    }
    out
}

pub(super) fn with_dimension(head: &str, range: &str) -> String {
    let Some(at) = head.find("dimension ") else {
        return head.to_string();
    };
    let Some(open) = head[at..].find("ref=\"").map(|i| at + i + 5) else {
        return head.to_string();
    };
    let Some(close) = head[open..].find('"').map(|i| open + i) else {
        return head.to_string();
    };
    format!("{}{range}{}", &head[..open], &head[close..])
}
