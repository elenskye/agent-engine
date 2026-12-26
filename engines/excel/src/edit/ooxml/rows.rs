//! 一张表上的写入：改格子、插行删行、插列删列、平移表内的范围和公式，写回工作表 XML。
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

    /// 去掉一块里的格子（值和样式），行留着（行高照旧）。块里有共享公式的主格先展开它的子格。交回去掉了几格。
    pub(super) fn clear(&mut self, (c1, r1, c2, r2): (u32, u32, u32, u32)) -> usize {
        let inside = |c: u32, r: u32| (c1..=c2).contains(&c) && (r1..=r2).contains(&r);
        let masters: Vec<u32> = self
            .rows
            .iter()
            .flat_map(|r| r.cells.iter().map(move |c| (r.r, c)))
            .filter(|(r, c)| inside(c.col, *r))
            .filter_map(|(_, c)| c.f.as_ref())
            .filter(|f| f.kind == FKind::Shared && !f.text.is_empty())
            .filter_map(|f| f.si)
            .collect();
        for si in masters {
            self.expand_shared(Some(si));
        }
        let mut n = 0;
        for r in self.rows.iter_mut().filter(|r| (r1..=r2).contains(&r.r)) {
            let before = r.cells.len();
            r.cells.retain(|c| !(c1..=c2).contains(&c.col));
            n += before - r.cells.len();
        }
        if n > 0 {
            self.changed = true;
        }
        n
    }

    /// 照写好的值写一格（不再按样子认）：查找替换、超链接的显示字用。
    pub(super) fn put(
        &mut self,
        styles: &mut Styles,
        has_styles: bool,
        (col, row): (u32, u32),
        value: Typed,
    ) {
        let (at, ci) = self.slot((col, row));
        let pfx = self.pfx.clone();
        fill(
            &mut self.rows[at].cells[ci],
            styles,
            has_styles,
            value,
            &pfx,
        );
        self.changed = true;
    }

    /// 换一格的样式号（这一格已经在）。
    pub(super) fn restyle(&mut self, (col, row): (u32, u32), style: Option<u32>) {
        let (at, ci) = self.slot((col, row));
        self.rows[at].cells[ci].s = style;
    }

    /// 要写的那一格的位置（行、格的下标）：没有就建（新格子照行、列的样式）；共享公式的主格先展开子格。
    fn slot(&mut self, (col, row): (u32, u32)) -> (usize, usize) {
        let master_si = self
            .rows
            .binary_search_by_key(&row, |r| r.r)
            .ok()
            .map(|i| &self.rows[i].cells)
            .and_then(|cells| {
                let j = cells.binary_search_by_key(&col, |c| c.col).ok()?;
                Some(&cells[j])
            })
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
        (at, ci)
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
            .binary_search_by_key(&row, |r| r.r)
            .ok()
            .map(|i| &self.rows[i].cells)
            .and_then(|cells| {
                let j = cells.binary_search_by_key(&col, |c| c.col).ok()?;
                Some(&cells[j])
            })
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

    /// 在第 `after` 行后插行，照抄 `like` 那行（改之前的号，`Workbook::styled_like`）的行高和每格样式（不抄隐藏、分级）。
    /// `adjust` 把新行里写的公式（所在的列、第几行新行）换到这一刻的号，见 `new_line_formula`。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn insert_rows(
        &mut self,
        styles: &mut Styles,
        has_styles: bool,
        date1904: bool,
        (after, like): (u32, u32),
        rows: &[Vec<String>],
        adjust: &dyn Fn(String, u32, u32) -> Result<String, String>,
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
        let model = self.rows.iter().find(|r| r.r == like).cloned();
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
                    Typed::Formula(f) => Typed::Formula(adjust(f, col, number)?),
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
                    if moved_inputs(f, m)? {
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
        self.head = moved_views(&self.head, m);
        self.changed = true;
        Ok(())
    }

    /// 在第 `after` 列后插列（0 是 A 列前）：照抄左边那列（A 列前插时抄右边那列）的列宽和每格样式。
    /// `cols[k]` 是第 k 个新列从 `from_row` 行往下的值；`adjust` 把新列里写的公式（第几列新列）换到
    /// 这一刻的列号，见 `new_line_formula`。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn insert_cols(
        &mut self,
        styles: &mut Styles,
        has_styles: bool,
        date1904: bool,
        (after, from_row): (u32, u32),
        cols: &[Vec<String>],
        adjust: &dyn Fn(String, u32, u32) -> Result<String, String>,
        cancel: Option<&Cancel>,
    ) -> Result<(), String> {
        let count = cols.len() as u32;
        let model = after.max(1);
        // 每行照着抄的那格的样式（改列号之前取）。
        let mut looks: HashMap<u32, u32> = HashMap::new();
        for r in &self.rows {
            if let Some(s) = r.cells.iter().find(|c| c.col == model).and_then(|c| c.s) {
                looks.insert(r.r, s);
            }
        }
        self.move_cols(Shift::InsertCols { after, count }, cancel)?;
        let mut wanted: Vec<u32> = looks.keys().copied().collect();
        for column in cols {
            for (k, value) in column.iter().enumerate() {
                if !value.trim().is_empty() {
                    wanted.push(from_row + k as u32);
                }
            }
        }
        wanted.sort_unstable();
        wanted.dedup();
        let pfx = self.pfx.clone();
        for number in wanted {
            check_cancel(cancel)?;
            let at = match self.rows.binary_search_by_key(&number, |r| r.r) {
                Ok(i) => i,
                Err(i) => {
                    self.rows.insert(
                        i,
                        Row {
                            r: number,
                            ..Row::default()
                        },
                    );
                    i
                }
            };
            let s = looks.get(&number).copied();
            let mut new_cells = vec![];
            for (k, column) in cols.iter().enumerate() {
                let col = after + k as u32 + 1;
                let value = number
                    .checked_sub(from_row)
                    .and_then(|i| column.get(i as usize))
                    .map_or("", |v| v.as_str());
                if s.is_none() && value.trim().is_empty() {
                    continue;
                }
                let s = s.or_else(|| self.new_cell_style(&self.rows[at], col));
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
                    Typed::Formula(f) => Typed::Formula(adjust(f, col, number)?),
                    v => v,
                };
                fill(&mut c, styles, has_styles, v, &pfx);
                new_cells.push(c);
            }
            let row = &mut self.rows[at];
            let i = row.cells.partition_point(|c| c.col <= after);
            row.cells.splice(i..i, new_cells);
        }
        self.changed = true;
        Ok(())
    }

    /// 平移列号以及工作表内与列绑定的东西：格子、数组公式的范围、合并格、尾部的范围、`<cols>` 的列宽和样式。
    pub(super) fn move_cols(&mut self, m: Shift, cancel: Option<&Cancel>) -> Result<(), String> {
        self.expand_shared(None);
        let name = self.name.clone();
        for r in &mut self.rows {
            check_cancel(cancel)?;
            if let Shift::DeleteCols(gone) = m {
                r.cells.retain(|c| gone.binary_search(&c.col).is_err());
            }
            for c in &mut r.cells {
                let n = m.one(c.col).ok_or_else(bad)?;
                if n > MAX_COL {
                    return Err("新增列会把现有数据移出 Excel 的列数上限".into());
                }
                if n != c.col {
                    c.col = n;
                    c.raw = None;
                }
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
                    if moved_inputs(f, m)? {
                        c.raw = None;
                    }
                }
            }
        }
        if self.merged.iter().any(|(first, _, last, _)| {
            m.span(*first, *last)
                .is_some_and(|(x, y)| x > MAX_COL || y > MAX_COL)
        }) {
            return Err("新增列会把合并范围移出 Excel 的列数上限".into());
        }
        self.merged = self
            .merged
            .iter()
            .filter_map(|(a, b, c, d)| m.span(*a, *c).map(|(x, y)| (x, *b, y, *d)))
            .collect();
        self.tail = moved_tail(&self.tail, &self.name, m)?;
        self.head = moved_col_widths(&self.head, m)?;
        self.head = moved_views(&self.head, m);
        self.cols = self
            .cols
            .iter()
            .filter_map(|&(a, b, style)| col_range(a, b, m).map(|(x, y)| (x, y, style)))
            .collect();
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
        let axis = m.axis();
        for r in &mut self.rows {
            check_cancel(cancel)?;
            for c in &mut r.cells {
                let Some(f) = c.f.as_mut() else { continue };
                if f.text.is_empty() {
                    continue;
                }
                let pos = match axis {
                    Axis::Row => r.r,
                    Axis::Col => c.col,
                };
                let mut new = shift_formula(&f.text, &here, sheet, m)?;
                if let Some((after, count)) = m
                    .inserted()
                    .filter(|(after, _)| grows_into(axis, &f.text, &here, sheet, pos, *after))
                {
                    new = grown_into(axis, &new, &here, sheet, pos, after, count);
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
        let kept = self.cut.as_ref().map_or(0, Cut::len);
        let mut out =
            String::with_capacity(self.head.len() + self.tail.len() + self.rows.len() * 64 + kept);
        let (mut first, mut last_col, mut last_row, mut first_row) = (MAX_COL, 0, 0, 0);
        for r in &self.rows {
            if !r.cells.is_empty() {
                first_row = if first_row == 0 { r.r } else { first_row };
                last_row = r.r;
                first = first.min(r.cells[0].col);
                last_col = last_col.max(r.cells[r.cells.len() - 1].col);
            }
        }
        if let Some((c1, r1, c2, r2)) = self.cut.as_ref().and_then(Cut::used) {
            first_row = if first_row == 0 {
                r1
            } else {
                first_row.min(r1)
            };
            last_row = last_row.max(r2);
            first = first.min(c1);
            last_col = last_col.max(c2);
        }
        let write = |r: &Row, body: &mut String| {
            body.push_str(&format!("<{p}row r=\"{}\"{}", r.r, r.attrs));
            if r.cells.is_empty() {
                body.push_str("/>");
                return;
            }
            body.push('>');
            for c in &r.cells {
                match &c.raw {
                    Some(raw) => body.push_str(raw),
                    None => body.push_str(&cell_xml(p, r.r, c)),
                }
            }
            body.push_str(&format!("</{p}row>"));
        };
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
        match &self.cut {
            Some(cut) => cut.write(&self.rows, &mut out, &write),
            None => self.rows.iter().for_each(|r| write(r, &mut out)),
        }
        out.push_str(&self.tail);
        out
    }
}

/// 模拟运算表的输入格跟着同一步挪（不挪的话 Excel 重算时拿别的格子当输入，静默算错）。有挪的交 `true`；
/// 输入格被删掉、挪出上限的交 `Err`（规划时已拒绝删输入格，这里兜底）。
fn moved_inputs(f: &mut Formula, m: Shift) -> Result<bool, String> {
    let axis = m.axis();
    let mut changed = false;
    for (key, col, row) in f.inputs() {
        let n = match axis {
            Axis::Row => row,
            Axis::Col => col,
        };
        let moved = m.one(n).filter(|x| *x <= axis.max()).ok_or_else(|| {
            format!(
                "模拟运算表的输入格 {} 被删掉或挪出了上限",
                cell_name(col, row)
            )
        })?;
        if moved != n {
            let (c, r) = match axis {
                Axis::Row => (col, moved),
                Axis::Col => (moved, row),
            };
            f.set_input(key, c, r);
            changed = true;
        }
    }
    Ok(changed)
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

/// `<col min max>` 这一段列增删以后的样子；整段删光交 `None`。插入时，盖住左边那列（在 A 列前插时是
/// 第一列）的那段扩进新列，右边的整段右移；超出 XFD 的截掉，停在 XFD 的末端不动。
pub(super) fn col_range(min: u32, max: u32, m: Shift) -> Option<(u32, u32)> {
    match m.inserted() {
        None => m.span(min, max),
        Some((after, count)) => {
            let end = |n: u32| {
                if max == MAX_COL {
                    MAX_COL
                } else {
                    n.min(MAX_COL)
                }
            };
            let anchor = after.max(1);
            if min <= anchor && anchor <= max {
                Some((min, end(max + count)))
            } else if min > after {
                (min + count <= MAX_COL).then(|| (min + count, end(max + count)))
            } else {
                Some((min, max))
            }
        }
    }
}

/// 改写表头里 `<cols>` 的每一段：列宽、样式跟着列走；一段都不剩时整个 `<cols>` 去掉（Excel 不认空的）。
pub(super) fn moved_col_widths(head: &str, m: Shift) -> Result<String, String> {
    let mut r = Reader::from_str(head);
    let mut patches: Vec<(usize, usize, String)> = vec![];
    let (mut start, mut close, mut kept, mut seen) = (None, None, 0, false);
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event() {
            Ok(Event::Start(e)) if e.local_name().as_ref() == "cols" => start = Some(at),
            Ok(Event::End(e)) if e.local_name().as_ref() == "cols" => {
                close = Some(r.buffer_position() as usize)
            }
            Ok(Event::Empty(e)) if e.local_name().as_ref() == "col" => {
                seen = true;
                let end = r.buffer_position() as usize;
                let num = |k: &str| attr(&e, k).and_then(|v| v.parse::<u32>().ok());
                let (Some(min), Some(max)) = (num("min"), num("max")) else {
                    return Err(bad());
                };
                match col_range(min, max, m) {
                    None => patches.push((at, end, String::new())),
                    Some((x, y)) => {
                        kept += 1;
                        let raw = &head[at..end];
                        for (key, old, new) in [("min", min, x), ("max", max, y)] {
                            if old != new
                                && let Some((a, b)) = value_span(raw, key)
                            {
                                patches.push((at + a, at + b, new.to_string()));
                            }
                        }
                    }
                }
            }
            Ok(Event::Start(e)) if e.local_name().as_ref() == "sheetData" => break,
            Ok(Event::Eof) => break,
            Err(_) => return Err(bad()),
            _ => {}
        }
    }
    let mut out = head.to_string();
    if seen
        && kept == 0
        && let (Some(a), Some(b)) = (start, close)
    {
        out.replace_range(a..b, "");
        return Ok(out);
    }
    patches.sort_by_key(|p| std::cmp::Reverse(p.0));
    for (a, b, t) in patches {
        out.replace_range(a..b, &t);
    }
    Ok(out)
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

/// 一格（`D3`）增删行列以后的位置：被删的落到下一行（列）还在的那格（照 Excel 挪选中的格子）。
fn moved_cell(cell: &str, m: Shift) -> Option<String> {
    let (col, row) = parse_addr(cell)?;
    let axis = m.axis();
    let n = match axis {
        Axis::Row => row,
        Axis::Col => col,
    };
    let to = m
        .span(n, axis.max())
        .map_or(n, |(x, _)| x)
        .clamp(1, axis.max());
    Some(match axis {
        Axis::Row => cell_name(col, to),
        Axis::Col => cell_name(to, row),
    })
}

/// 冻结窗格和选中的格子跟着行（列）走：在冻结线上面（左边）增删时冻结线跟着移，冻住的行（列）删光时取消
/// 这个方向的冻结（照 Excel）；选中的 `activeCell`、`sqref` 照增删换算。滚到哪（`sheetView` 的
/// `topLeftCell`）和拆分窗格（不冻结，按像素记）不动；冻结窗格的 `topLeftCell` 紧挨冻结线的照旧紧挨。
pub(super) fn moved_views(head: &str, m: Shift) -> String {
    let axis = m.axis();
    let (key, other) = match axis {
        Axis::Row => ("ySplit", "xSplit"),
        Axis::Col => ("xSplit", "ySplit"),
    };
    let mut r = Reader::from_str(head);
    let mut patches: Vec<(usize, usize, String)> = vec![];
    // 当前 sheetView 里还留着的窗格（取消冻结后只剩这几个，别的选中去掉）。
    let mut panes: Option<Vec<&str>> = None;
    loop {
        let at = r.buffer_position() as usize;
        let (e, empty) = match r.read_event() {
            Ok(Event::Start(e)) => (e, false),
            Ok(Event::Empty(e)) => (e, true),
            Ok(Event::Eof) | Err(_) => break,
            _ => continue,
        };
        let local = e.local_name().as_ref().to_string();
        if local == "sheetData" {
            break;
        }
        let mut end = r.buffer_position() as usize;
        let tag = head[at..end].to_string();
        let set = |patches: &mut Vec<(usize, usize, String)>, k: &str, v: String| {
            if let Some((a, b)) = value_span(&tag, k) {
                patches.push((at + a, at + b, esc_attr(&v)));
            }
        };
        match local.as_str() {
            "sheetView" => panes = None,
            "pane" => {
                let frozen = matches!(attr(&e, "state").as_deref(), Some("frozen" | "frozenSplit"));
                let split = attr(&e, key)
                    .and_then(|v| v.parse::<f64>().ok())
                    .map(|v| v as u32);
                let (Some(n), true) = (split.filter(|n| *n > 0), frozen) else {
                    continue;
                };
                let new_n = match m {
                    Shift::Insert { after, count } | Shift::InsertCols { after, count }
                        if after < n =>
                    {
                        n + count
                    }
                    Shift::Delete(gone) | Shift::DeleteCols(gone) => {
                        n - gone.partition_point(|&d| d <= n) as u32
                    }
                    _ => n,
                };
                let other_split = attr(&e, other)
                    .and_then(|v| v.parse::<f64>().ok())
                    .is_some_and(|v| v > 0.0);
                if new_n == 0 && !other_split {
                    // 冻住的都删光了：取消冻结。
                    if !empty {
                        let _ = r.read_to_end(e.name());
                        end = r.buffer_position() as usize;
                    }
                    patches.push((at, end, String::new()));
                    panes = Some(vec!["topLeft"]);
                    continue;
                }
                if new_n == 0 {
                    if let Some((ws, _, b)) = attr_span(&tag, key) {
                        patches.push((at + ws, at + b + 1, String::new()));
                    }
                    let active = match axis {
                        Axis::Row => "topRight",
                        Axis::Col => "bottomLeft",
                    };
                    set(&mut patches, "activePane", active.into());
                    panes = Some(vec!["topLeft", active]);
                } else if new_n != n {
                    set(&mut patches, key, new_n.to_string());
                }
                // 没滚动过（左上角紧挨冻结线）的照旧紧挨冻结线，别的照增删换算。
                if let Some(old) = attr(&e, "topLeftCell")
                    && let Some((c, row)) = parse_addr(&old)
                {
                    let t = match axis {
                        Axis::Row => row,
                        Axis::Col => c,
                    };
                    let new = if t == n + 1 {
                        match axis {
                            Axis::Row => cell_name(c, new_n + 1),
                            Axis::Col => cell_name(new_n + 1, row),
                        }
                    } else {
                        moved_cell(&old, m).unwrap_or(old.clone())
                    };
                    if new != old {
                        set(&mut patches, "topLeftCell", new);
                    }
                }
            }
            "selection" => {
                if let Some(keep) = &panes
                    && !keep.contains(&attr(&e, "pane").as_deref().unwrap_or("topLeft"))
                {
                    if !empty {
                        let _ = r.read_to_end(e.name());
                        end = r.buffer_position() as usize;
                    }
                    patches.push((at, end, String::new()));
                    continue;
                }
                let active = attr(&e, "activeCell");
                let new_active = active.as_deref().and_then(|a| moved_cell(a, m));
                if let (Some(old), Some(new)) = (&active, &new_active)
                    && old != new
                {
                    set(&mut patches, "activeCell", new.clone());
                }
                if let Some(old) = attr(&e, "sqref") {
                    let new = kept_sqref(&old, m)
                        .or(new_active)
                        .unwrap_or_else(|| old.clone());
                    if new != old {
                        set(&mut patches, "sqref", new);
                    }
                }
            }
            _ => {}
        }
    }
    if patches.is_empty() {
        return head.to_string();
    }
    patches.sort_by_key(|p| std::cmp::Reverse(p.0));
    let mut out = head.to_string();
    for (a, b, t) in patches {
        out.replace_range(a..b, &t);
    }
    out
}
