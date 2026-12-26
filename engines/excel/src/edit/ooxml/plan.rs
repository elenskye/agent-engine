//! 规划：打开要改的工作簿，把每处改动换成预览和待执行的操作（改格子、增删行、增删列），写不了的在这里拒绝。
use super::*;

/// 数组公式的范围（首列、首行、末列、末行）和它所在的格子。
pub(super) type ArrayRange = ((u32, u32, u32, u32), String);

/// 用改前的物理位置表示一次操作。
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Op {
    Cell {
        sheet: String,
        cell: String,
        value: String,
    },
    AddRows {
        sheet: String,
        after: u32,
        rows: Vec<Vec<String>>,
    },
    DeleteRow {
        sheet: String,
        row: u32,
    },
    AddCols {
        sheet: String,
        after: u32,
        from_row: u32,
        cols: Vec<Vec<String>>,
    },
    DeleteCol {
        sheet: String,
        col: u32,
    },
    /// 照写好的值写一格（查找替换、超链接顺便写的显示字）：文字照原样，不再按样子认。
    Put {
        sheet: String,
        cell: String,
        value: Typed,
    },
    /// 把 (首列, 首行, 末列, 末行) 的第一行（`right` 时第一列）抄满整块。
    Fill {
        sheet: String,
        area: (u32, u32, u32, u32),
        right: bool,
    },
    /// 排序：`cols` 这几列、从 `first` 行起的几行，第 k 行换成原来的 `order[k]` 行。
    Sort {
        sheet: String,
        cols: (u32, u32),
        first: u32,
        order: Vec<u32>,
    },
    /// 备注：`text` 为空删掉；`threaded` 是新式批注（连同对话一起删）。
    Note {
        sheet: String,
        col: u32,
        row: u32,
        text: String,
        author: Option<String>,
        threaded: bool,
    },
    /// 超链接：`None` 删掉。
    Link {
        sheet: String,
        col: u32,
        row: u32,
        link: Option<NewLink>,
    },
}

/// 一个新的超链接：外部网址（`url`）或文件里的位置（`location`），二选一。
#[derive(Debug, Clone, PartialEq)]
pub(super) struct NewLink {
    pub(super) url: Option<String>,
    pub(super) location: Option<String>,
    pub(super) tip: Option<String>,
    pub(super) display: Option<String>,
}

/// 预览中的改动和待执行操作。
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Planned {
    pub(super) label: String,
    pub(super) before: String,
    pub(super) after: String,
    pub(super) op: Op,
}

#[derive(Debug, Clone)]
pub(super) struct Workbook {
    pub(super) sheets: Vec<Sheet>,
    pub(super) strings: Vec<String>,
    pub(super) styles: Styles,
    pub(super) has_styles: bool,
    pub(super) date1904: bool,
    /// 图表部件里的 `c:f`：引用到哪张表，那张表就不能增删行。
    pub(super) chart_formulas: Vec<String>,
    /// 透视表和它们的缓存（`pivots.rs`）。
    pub(super) pivots: Pivots,
    /// 表格对象（`tables.rs`）。
    pub(super) tables: Vec<Table>,
    pub(super) cancel: Option<Cancel>,
    /// 删行（列）的检查和行号（列号）无关，每张表每个方向算一次。
    pub(super) delete_checked: RefCell<HashMap<(usize, Axis), Result<(), String>>>,
    /// 工作簿、它的关系、样式、共享字符串在包里的位置。
    pub(super) paths: Paths,
    /// 定义的名称（名字）：小写的 `foo:bar` 和它们同名时不当整列（`formula::with_names`）。
    pub(super) names: Vec<String>,
    /// 加在表格对象里的列的列名：(表格部件, 在第几列后) → 列名（`columns::table_columns` 定）。
    pub(super) table_cols: HashMap<(String, u32), Vec<String>>,
}

/// 新行、新列、新表里的一个值：是公式就查写法，再查它是不是用到了自己。`at` 是这个值写进去后的
/// (列, 行)，按「只做完这一条」的号算；`sheet` 是它所在的表（不带表名的引用指它）。
pub(crate) fn new_formula_ok(
    value: &str,
    sheet: &str,
    (col, row): (u32, u32),
) -> Result<(), String> {
    let Some(f) = value.trim().strip_prefix('=') else {
        return Ok(());
    };
    let f =
        formula_for_file(f.trim()).map_err(|e| format!("{e}（写进 {}）", cell_name(col, row)))?;
    if names_itself(&f, sheet, col, row) {
        let addr = cell_name(col, row);
        return Err(format!("写进 {addr} 的{}", self_loop(&addr)));
    }
    Ok(())
}

/// 表上第一个输入格合 `hit`（列, 行）的模拟运算表：(它的范围, 输入格)。
fn data_table_input(s: &Sheet, hit: impl Fn(u32, u32) -> bool) -> Option<(String, String)> {
    s.rows.iter().flat_map(|r| &r.cells).find_map(|c| {
        let f = c.f.as_ref()?;
        let (_, col, row) = f.inputs().into_iter().find(|(_, c, r)| hit(*c, *r))?;
        Some((f.reference.clone().unwrap_or_default(), cell_name(col, row)))
    })
}

/// 「3」或「3–5」。
fn span_text(a: u32, b: u32, name: &dyn Fn(u32) -> String) -> String {
    if a == b {
        name(a)
    } else {
        format!("{}–{}", name(a), name(b))
    }
}

/// 公式用到自己时的拒绝原因；`addr` 是这一格写进去后的位置。
pub(crate) fn self_loop(addr: &str) -> String {
    format!("公式用到了 {addr} 自己（循环引用）")
}

/// 一段 XML 里所有叫 `local` 的元素的文字。
pub(super) fn texts_of(xml: &str, local: &str) -> Result<Vec<String>, String> {
    let root = crate::xml::patch::parse(xml).ok_or_else(bad)?;
    let mut nodes = vec![];
    root.all(local, &mut nodes);
    Ok(nodes.iter().map(|n| n.text(xml)).collect())
}

/// 只改格子的一批：每张表要改的格 (列, 行)。改到表格对象的表头（改列名，整份的公式要跟着改）时交 `None`，都整张读。
fn cells_by_sheet(
    request: &Edit,
    refs: &[(String, String)],
    tables: &[Table],
) -> Option<Vec<Vec<(u32, u32)>>> {
    let mut out = vec![vec![]; refs.len()];
    for c in &request.changes {
        let want = c.sheet.trim();
        let i = match want.is_empty() {
            true => (refs.len() == 1).then_some(0),
            false => crate::book::pick_sheet(refs.iter().map(|r| r.0.as_str()), want),
        };
        // 表名、位置认不出的，规划时拒绝
        let (Some(i), Some((col, row))) = (i, parse_addr(&c.cell)) else {
            continue;
        };
        if tables
            .iter()
            .any(|t| t.sheet == i && t.now.header > 0 && row == t.now.area.first_row)
        {
            return None;
        }
        out[i].push((col, row));
    }
    Some(out)
}

impl Workbook {
    /// 打开要改的工作簿。每个部件按真解压的字节卡 `max_part`。`only` 是只改格子的请求：大表只读用得着的行（`cut.rs`）。
    pub(super) fn read(
        data: &[u8],
        max_part: u64,
        only: Option<&Edit>,
        cancel: Option<&Cancel>,
    ) -> crate::Result<Workbook> {
        Workbook::load(data, max_part, only, cancel).map_err(|fail| match fail {
            Fail::Engine(e) => e,
            Fail::Reject(_) if cancel.is_some_and(Cancel::is_cancelled) => Error::Cancelled,
            Fail::Reject(_) => Error::Damaged { part: "工作簿" },
        })
    }

    #[cfg(test)]
    pub(super) fn open(data: &[u8], cancel: Option<&Cancel>) -> crate::Result<Workbook> {
        Workbook::read(data, Limits::default().max_part, None, cancel)
    }

    pub(super) fn load(
        data: &[u8],
        max: u64,
        only: Option<&Edit>,
        cancel: Option<&Cancel>,
    ) -> Result<Workbook, Fail> {
        let pkg = Package::open(data, max)?;
        let paths = Paths::find(&pkg)?;
        let part = |name: &str| pkg.read(name);
        let workbook = part(&paths.workbook)?.ok_or_else(bad)?;
        let rels = part(&paths.workbook_rels)?.ok_or_else(bad)?;
        let targets: HashMap<String, String> = pkg
            .parse_rels(&rels, dir_of(&paths.workbook))
            .into_iter()
            .filter(|r| r.is("worksheet") && !r.external)
            .map(|r| (r.id, r.target))
            .collect();
        let (mut refs, mut date1904, mut names) = (vec![], false, vec![]);
        let mut r = Reader::from_str(workbook.as_str());
        let mut closed = false;
        loop {
            match r.read_event() {
                Ok(Event::Empty(e) | Event::Start(e)) => match e.local_name().as_ref() {
                    "workbookPr" => {
                        date1904 = matches!(attr(&e, "date1904").as_deref(), Some("1" | "true"))
                    }
                    "definedName" => names.extend(attr(&e, "name")),
                    "sheet" => {
                        // attr 按局部名读取 r:id。
                        if let (Some(name), Some(target)) = (
                            attr(&e, "name"),
                            attr(&e, "id").and_then(|id| targets.get(&id).cloned()),
                        ) {
                            refs.push((name, target));
                        }
                    }
                    _ => {}
                },
                Ok(Event::End(end)) if end.local_name().as_ref() == "workbook" => closed = true,
                Ok(Event::Eof) => break,
                Err(_) => return Err(bad().into()),
                _ => {}
            }
        }
        if !closed || refs.is_empty() {
            return Err(bad().into());
        }
        let mut tables: Vec<Table> = vec![];
        // 每张表的关系部件，和表格对象读不读得懂
        let mut around = vec![];
        for (i, (_, target)) in refs.iter().enumerate() {
            let rels = part(&crate::pkg::rels_of(target))?;
            let odd = match read_tables(&part, i, target, rels.as_deref()) {
                Ok(found) => {
                    tables.extend(found);
                    false
                }
                Err(Fail::Engine(e)) => return Err(e.into()),
                Err(Fail::Reject(_)) => true,
            };
            around.push((rels, odd));
        }
        let mut wanted = only.and_then(|e| cells_by_sheet(e, &refs, &tables));
        let mut sheets = vec![];
        for (i, ((name, target), (rels, odd))) in refs.into_iter().zip(&around).enumerate() {
            check_cancel(cancel)?;
            let cells = wanted.as_mut().map(|w| std::mem::take(&mut w[i]));
            let big = pkg.size(&target) >= crate::edit::big_sheet() as u64;
            if big && cells.as_ref().is_some_and(Vec::is_empty) {
                sheets.push(unread(name, target));
                continue;
            }
            let xml = part(&target)?.ok_or_else(bad)?;
            let rels = rels.as_deref();
            let mut sheet = match cells {
                Some(cells) => parse_some(name, target, xml, rels, &cells, cancel)?,
                None => parse_sheet(name, target, &xml, rels, cancel)?,
            };
            inspect_notes(&pkg, rels, &mut sheet)?;
            if *odd {
                sheet.fixed.push("表格对象");
            }
            sheets.push(sheet);
        }
        let strings = match paths.strings.as_deref().map(part).transpose()?.flatten() {
            Some(xml) => {
                let mut out = vec![];
                let mut r = Reader::from_str(xml.as_str());
                loop {
                    match r.read_event() {
                        Ok(Event::Start(e)) if e.local_name().as_ref() == "si" => {
                            let end = e.to_end().into_owned();
                            let span = r.read_to_end(end.name()).map_err(|_| bad())?;
                            out.push(t_text(&xml[span.start as usize..span.end as usize]));
                        }
                        Ok(Event::Empty(e)) if e.local_name().as_ref() == "si" => {
                            out.push(String::new())
                        }
                        Ok(Event::Eof) => break,
                        Err(_) => return Err(bad().into()),
                        _ => {}
                    }
                }
                out
            }
            None => vec![],
        };
        let styles_xml = paths.styles.as_deref().map(part).transpose()?.flatten();
        let styles = styles_xml
            .as_deref()
            .map(Styles::parse)
            .transpose()?
            .unwrap_or_default();
        let mut chart_formulas = vec![];
        for (name, _) in chart_and_pivot_parts(&pkg)?.into_iter().filter(|(_, p)| !p) {
            check_cancel(cancel)?;
            chart_formulas.extend(texts_of(&part(&name)?.unwrap_or_default(), "f")?);
        }
        let pivots = read_pivots(&pkg, &workbook, &sheets, &tables, cancel)?;
        if wanted.is_some() {
            // 透视表数据源的表头那一行，写出时要比改没改
            for (i, area) in pivots.caches.iter().filter_map(|c| c.place()) {
                if sheets[i].head.is_empty() {
                    let (name, target) = (sheets[i].name.clone(), sheets[i].part.clone());
                    let xml = part(&target)?.ok_or_else(bad)?;
                    let rels = around[i].0.as_deref();
                    sheets[i] = parse_some(name, target, xml, rels, &[], cancel)?;
                }
                sheets[i].take_row(area.first_row)?;
            }
        }
        let mut book = Workbook {
            tables,
            sheets,
            strings,
            styles,
            has_styles: styles_xml.is_some(),
            date1904,
            chart_formulas,
            pivots,
            cancel: cancel.cloned(),
            delete_checked: RefCell::default(),
            paths,
            names,
            table_cols: HashMap::new(),
        };
        book.read_heads();
        Ok(book)
    }

    pub(super) fn sheet_index(&self, want: &str) -> Result<usize, String> {
        let want = want.trim();
        if want.is_empty() {
            return if self.sheets.len() == 1 {
                Ok(0)
            } else {
                Err(format!("sheet 写表名（有：{}）", self.sheet_names()))
            };
        }
        crate::book::pick_sheet(self.sheets.iter().map(|s| s.name.as_str()), want)
            .ok_or_else(|| format!("没有叫「{want}」的表（有：{}）", self.sheet_names()))
    }

    /// 拒绝原因前面带上是哪一处：`表「数据」B2：…`、`表「汇总」第 1 行后加的行：…`。原因已经从表名或这一处
    /// 说起的不重复；表名认不出时只带这一处。
    pub(super) fn located(&self, sheet: &str, what: &str, reason: String) -> String {
        if reason.starts_with("表「") {
            return reason;
        }
        let name = self.sheet_index(sheet).ok().map(|i| &self.sheets[i].name);
        match (name, what.is_empty()) {
            (Some(n), true) => format!("表「{n}」：{reason}"),
            (Some(n), false) if reason.starts_with(what) => format!("表「{n}」{reason}"),
            (Some(n), false) => format!("表「{n}」{what}：{reason}"),
            (None, true) => reason,
            (None, false) => format!("{what}：{reason}"),
        }
    }

    /// 要加行的表各自的表头行（表格对象的除外），照 `book::guess_header` 猜，和概况说的一样；下面一行没有内容的不算。
    /// 要在共享字符串拿走之前算。
    pub(super) fn guessed_headers(&self, ops: &[Op]) -> HashMap<usize, u32> {
        let mut out = HashMap::new();
        for op in ops {
            let Op::AddRows { sheet, .. } = op else {
                continue;
            };
            let Ok(i) = self.sheet_index(sheet) else {
                continue;
            };
            let looks = |r: &Row| self.looks(r);
            let rows = &self.sheets[i].rows;
            let filled = |r: &crate::book::Row| r.cells.iter().any(|c| !c.is_blank());
            let head: Vec<crate::book::Row> = rows
                .iter()
                .map(looks)
                .filter(filled)
                .take(crate::book::HEADER_LOOK)
                .collect();
            if let Some(h) = crate::book::guess_header(&head)
                && rows.iter().any(|r| r.r == h + 1 && filled(&looks(r)))
            {
                out.insert(i, h);
            }
        }
        out
    }

    /// 猜表头用的一行：只分得出公式、文字、别的值、空的。
    fn looks(&self, r: &Row) -> crate::book::Row {
        let cells = r
            .cells
            .iter()
            .map(|c| {
                let text = self.value_text(c);
                crate::Cell {
                    col: c.col,
                    value: match c.t.as_deref() {
                        _ if text.is_empty() => crate::Value::Empty,
                        Some("s" | "inlineStr" | "str") => crate::Value::Text(text),
                        _ => crate::Value::Number(0.0),
                    },
                    formula: c.f.as_ref().map(|f| f.text.clone()),
                    stale: false,
                }
            })
            .collect();
        crate::book::Row {
            row: r.r,
            hidden: false,
            cells,
        }
    }

    /// 第 `after` 行后加的行照哪一行的样式：平常就是 `after`；它是表头（表格对象的，或猜的 `guessed`）时照下面那行，
    /// 不把表头的粗体、底色抄进数据。
    pub(super) fn styled_like(&self, i: usize, after: u32, guessed: Option<u32>) -> u32 {
        let in_table = self.tables_on(i).find(|t| {
            let a = t.now.area;
            (a.first_row..=a.last_row).contains(&after)
        });
        let header = match in_table {
            Some(t) => t.now.header > 0 && after == t.now.area.first_row,
            None => guessed == Some(after),
        };
        if header { after + 1 } else { after }
    }

    pub(super) fn sheet_names(&self) -> String {
        self.sheets
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>()
            .join("、")
    }

    /// 展开该格的共享公式。
    pub(super) fn formula_text(&self, s: &Sheet, row: u32, c: &Cell) -> Option<String> {
        let f = c.f.as_ref()?;
        if f.kind == FKind::Shared && f.text.is_empty() {
            let si = f.si?;
            for r in &s.rows {
                for m in &r.cells {
                    if let Some(mf) = &m.f
                        && mf.kind == FKind::Shared
                        && mf.si == Some(si)
                        && !mf.text.is_empty()
                    {
                        return Some(translate(
                            &mf.text,
                            c.col as i64 - m.col as i64,
                            row as i64 - r.r as i64,
                        ));
                    }
                }
            }
            return None;
        }
        Some(f.text.clone())
    }

    /// 原有值的展示文字。
    pub(super) fn value_text(&self, c: &Cell) -> String {
        let v = c.v.as_deref().unwrap_or("");
        match c.t.as_deref() {
            Some("s") => v
                .trim()
                .parse::<usize>()
                .ok()
                .and_then(|i| self.strings.get(i))
                .cloned()
                .unwrap_or_default(),
            Some("inlineStr") => c.is_raw.as_deref().map(t_text).unwrap_or_default(),
            Some("str") | Some("e") => unescape_raw(v),
            Some("b") => {
                if v.trim() == "1" {
                    "TRUE".into()
                } else {
                    "FALSE".into()
                }
            }
            _ if v.is_empty() => String::new(),
            // 别的程序会在数的前后留空白（`<v> 42 </v>`），读的路径照数认
            _ => match v.trim().parse::<f64>() {
                Ok(x) if self.styles.is_date(c.s) => serial_text(x, self.date1904),
                Ok(x) if self.styles.is_percent(c.s) => format!("{}%", ((x * 1e8).round() / 1e6)),
                Ok(x) => crate::value::number_text(x),
                Err(_) => v.to_string(),
            },
        }
    }

    pub(super) fn cell_text(&self, s: &Sheet, row: u32, c: &Cell) -> String {
        match self.formula_text(s, row, c) {
            Some(f) => {
                let v = self.value_text(c);
                let f = no_prefix(&f);
                if v.is_empty() {
                    format!("={f}")
                } else {
                    format!("={f}（结果 {v}）")
                }
            }
            None => self.value_text(c),
        }
    }

    #[cfg(test)]
    pub(super) fn read_rows(
        &self,
        sheet: &str,
        from: u32,
        to: u32,
    ) -> Result<(String, String, Option<u32>), String> {
        let sheet = &self.sheets[self.sheet_index(sheet)?];
        let text = sheet
            .rows
            .iter()
            .filter(|r| (from..=to).contains(&r.r))
            .map(|r| {
                self.row_text(sheet, r)
                    .into_iter()
                    .map(|(col, text)| format!("{}={text}", col_name(col)))
                    .collect::<Vec<_>>()
                    .join(" | ")
            })
            .collect::<Vec<_>>()
            .join("\n");
        Ok((sheet.name.clone(), text, None))
    }

    pub(super) fn row_text(&self, sheet: &Sheet, row: &Row) -> Vec<(u32, String)> {
        row.cells
            .iter()
            .map(|cell| (cell.col, self.cell_text(sheet, row.r, cell)))
            .filter(|(_, text)| !text.is_empty())
            .collect()
    }

    /// 一格能不能照 `changes` 的规则写：保护、合并格（左上角以外）、数组公式、表格对象的表头和汇总行。
    /// `arrays` 是这张表的数组公式范围（`array_ranges`，一张表算一次）；`written` 是要写成的值。
    pub(super) fn writable(
        &self,
        i: usize,
        (col, row): (u32, u32),
        arrays: &[ArrayRange],
        written: Option<&Typed>,
    ) -> Result<(), String> {
        let s = &self.sheets[i];
        if s.protected {
            return Err(format!("表「{}」设了保护，不能改", s.name));
        }
        let addr = cell_name(col, row);
        if let Some((a, b, _, _)) = s.merged.iter().find(|(a, b, c, d)| {
            col >= *a && col <= *c && row >= *b && row <= *d && (col, row) != (*a, *b)
        }) {
            return Err(format!(
                "{addr} 合并在别的格子里：改左上角的 {}{b}",
                col_name(*a)
            ));
        }
        let own = s
            .rows
            .binary_search_by_key(&row, |r| r.r)
            .ok()
            .and_then(|k| s.rows[k].cells.iter().find(|c| c.col == col));
        if own
            .and_then(|c| c.f.as_ref())
            .is_some_and(|f| f.kind == FKind::Array || f.kind == FKind::Table)
        {
            return Err(format!("{addr} 是数组公式，不能改"));
        }
        if let Some((_, at)) = arrays
            .iter()
            .find(|((a, b, c, d), _)| col >= *a && col <= *c && row >= *b && row <= *d)
        {
            return Err(if *at == addr {
                format!("{addr} 是数组公式，不能改")
            } else {
                format!("{addr} 在数组公式 {at} 的范围里，不能改")
            });
        }
        self.check_table_cell(i, (col, row), written, false)
    }

    pub(super) fn plan_cell(
        &self,
        sheet: &str,
        cell: &str,
        value: &str,
    ) -> Result<Planned, String> {
        let i = self.sheet_index(sheet)?;
        let s = &self.sheets[i];
        if s.protected {
            return Err(format!("表「{}」设了保护，不能改", s.name));
        }
        let (col, row) =
            parse_addr(cell).ok_or_else(|| format!("「{cell}」不是格子的位置（写 B3 这样的）"))?;
        let addr = format!("{}{row}", col_name(col));
        if let Some((a, b, _, _)) = s.merged.iter().find(|(a, b, c, d)| {
            col >= *a && col <= *c && row >= *b && row <= *d && (col, row) != (*a, *b)
        }) {
            return Err(format!(
                "{addr} 合并在别的格子里：改左上角的 {}{b}",
                col_name(*a)
            ));
        }
        let old = s
            .rows
            .binary_search_by_key(&row, |r| r.r)
            .ok()
            .and_then(|k| {
                let cells = &s.rows[k].cells;
                Some(&cells[cells.binary_search_by_key(&col, |c| c.col).ok()?])
            });
        if let Some(f) = old.and_then(|c| c.f.as_ref())
            && (f.kind == FKind::Array || f.kind == FKind::Table)
        {
            return Err(format!("{addr} 是数组公式，不能改"));
        }
        // 该格是否落在别的格子的数组公式范围内。
        for r in &s.rows {
            check_cancel(self.cancel.as_ref())?;
            for c in &r.cells {
                if let Some((a, b, e, d)) =
                    c.f.as_ref()
                        .filter(|f| f.kind == FKind::Array || f.kind == FKind::Table)
                        .and_then(|f| f.reference.as_deref())
                        .and_then(Area::parse)
                        .map(|a| a.bounds())
                    && col >= a
                    && col <= e
                    && row >= b
                    && row <= d
                {
                    return Err(format!(
                        "{addr} 在数组公式 {}{} 的范围里，不能改",
                        col_name(c.col),
                        r.r
                    ));
                }
            }
        }
        // 照写入时的规则算出这一格会写成什么（`set_cell` 也这样认），表格对象的表头、汇总行拿它来比。
        let was_text =
            old.is_some_and(|c| matches!(c.t.as_deref(), Some("s" | "inlineStr" | "str")));
        let old_text = old
            .filter(|c| matches!(c.t.as_deref(), Some("s" | "inlineStr")))
            .map(|c| self.value_text(c));
        let written = typed(
            value,
            old_text.as_deref(),
            was_text,
            old.is_some_and(|c| self.styles.is_date(c.s)),
            self.date1904,
        )
        .ok();
        self.check_table_cell(i, (col, row), written.as_ref(), true)?;
        if let Some(f) = value.trim().strip_prefix('=') {
            let f = formula_for_file(f)?;
            if names_itself(&f, &s.name, col, row) {
                return Err(format!(
                    "公式用到了 {addr} 自己（循环引用）：行号照现在读到的写；加在合计这类范围最后一行后面的行，写入时范围会自己扩进来，不用改公式"
                ));
            }
        }
        let before = old.map(|c| self.cell_text(s, row, c)).unwrap_or_default();
        let after = value.trim_end().to_string();
        let label = format!("表「{}」{addr}", s.name);
        Ok(Planned {
            label,
            before,
            after: after.clone(),
            op: Op::Cell {
                sheet: s.name.clone(),
                cell: addr,
                value: after,
            },
        })
    }

    /// 这张表能不能增删行（列，看 `m`）：保护、新式批注、表单控件、扩展条件格式，别处的图表、扩展规则点到它，
    /// 或者有公式挪不了。表格对象、透视表另查（`check_tables`、`check_pivots`）。
    pub(super) fn check_row_ops(&self, i: usize, m: Shift) -> Result<(), String> {
        let s = &self.sheets[i];
        let verb = m.axis().verb();
        if s.protected {
            return Err(format!("表「{}」设了保护，不能改", s.name));
        }
        if !s.fixed.is_empty() {
            return Err(format!(
                "表「{}」有{}，{verb}会错位：只能改格子",
                s.name,
                s.fixed.join("、")
            ));
        }
        for f in self.chart_formulas.iter().filter(|f| refers_to(f, &s.name)) {
            match shift_formula(f, "", &s.name, m) {
                Ok(new) if new.contains("#REF!") && !f.contains("#REF!") => {
                    let unit = m.axis().unit();
                    return Err(format!(
                        "要删的{unit}盖住了图表用到的整段数据（{f}）：先用 excel_chart 改这张图的数据范围或删图，再删{unit}"
                    ));
                }
                Ok(_) => {}
                Err(e) => return Err(format!("图表的数据范围 {f}：{e}")),
            }
        }
        if let Some(other) = self
            .sheets
            .iter()
            .find(|o| o.name != s.name && o.ext_formulas.iter().any(|f| refers_to(f, &s.name)))
        {
            return Err(format!(
                "表「{}」的扩展条件格式或数据验证引用了表「{}」，{verb}会错位：只能改格子",
                other.name, s.name
            ));
        }
        // 检查引用该表的公式能否平移。
        for other in &self.sheets {
            for r in &other.rows {
                check_cancel(self.cancel.as_ref())?;
                for c in &r.cells {
                    if let Some(text) =
                        c.f.as_ref()
                            .map(|f| f.text.as_str())
                            .filter(|t| !t.is_empty())
                    {
                        shift_formula(text, &other.name, &s.name, m).map_err(|e| {
                            format!(
                                "表「{}」{}{}：{e}，{verb}算不对",
                                other.name,
                                col_name(c.col),
                                r.r
                            )
                        })?;
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn plan_add(
        &self,
        sheet: &str,
        after: u32,
        rows: &[Vec<String>],
    ) -> Result<Planned, String> {
        let i = self.sheet_index(sheet)?;
        let s = &self.sheets[i];
        if rows.is_empty() || rows.iter().all(|r| r.iter().all(|v| v.trim().is_empty())) {
            return Err("要加的行是空的".into());
        }
        if rows.len() > MAX_ROW as usize || after > MAX_ROW - rows.len() as u32 {
            return Err("超出了 Excel 的行数".into());
        }
        if rows.iter().any(|row| row.len() > MAX_COL as usize) {
            return Err("超出了 Excel 的列数".into());
        }
        let shift = Shift::Insert {
            after,
            count: rows.len() as u32,
        };
        self.check_row_ops(i, shift)?;
        self.check_tables(i, shift)?;
        self.check_pivots(i, shift)?;
        if let Some((a, b, c, d)) = s
            .merged
            .iter()
            .find(|(_, b, _, d)| after >= *b && after < *d)
        {
            return Err(format!(
                "第 {after} 行在合并的 {}{b}:{}{d} 中间，不能在这里加行",
                col_name(*a),
                col_name(*c)
            ));
        }
        for (k, row) in rows.iter().enumerate() {
            for (j, v) in row.iter().enumerate() {
                let at = (j as u32 + 1, after + 1 + k as u32);
                new_formula_ok(v, &s.name, at).map_err(|e| match e.starts_with("写进") {
                    true => format!(
                        "{e}：新行按「只做完这一条」占第 {} 行，原来第 {after} 行下面的行往下挪；合计这类范围写入时会自己扩进新行",
                        span_text(after + 1, after + rows.len() as u32, &|n| n.to_string())
                    ),
                    false => e,
                })?;
            }
        }
        let text = rows
            .iter()
            .map(|r| r.iter().map(|v| v.trim()).collect::<Vec<_>>().join(" | "))
            .collect::<Vec<_>>()
            .join("\n");
        let label = format!("表「{}」第 {after} 行后加 {} 行", s.name, rows.len());
        Ok(Planned {
            label,
            before: String::new(),
            after: text,
            op: Op::AddRows {
                sheet: s.name.clone(),
                after,
                rows: rows.to_vec(),
            },
        })
    }

    /// 在 `sheet` 的第 `n` 行（列）后加 `count` 行（列）时会扩进新行（列）的范围（所有表上的）：
    /// (所在的表, 格子, 原来的公式, 只做完这一条以后的公式)，公式都带 `=`。
    pub(super) fn ranges_ending_at(
        &self,
        axis: Axis,
        sheet: &str,
        n: u32,
        count: u32,
    ) -> Vec<(String, String, String, String)> {
        let Ok(i) = self.sheet_index(sheet) else {
            return vec![];
        };
        let target = &self.sheets[i].name;
        let mut out = vec![];
        for s in &self.sheets {
            for r in &s.rows {
                if check_cancel(self.cancel.as_ref()).is_err() {
                    return out;
                }
                for c in &r.cells {
                    let Some(f) = self.formula_text(s, r.r, c) else {
                        continue;
                    };
                    let pos = match axis {
                        Axis::Row => r.r,
                        Axis::Col => c.col,
                    };
                    if grows_into(axis, &f, &s.name, target, pos, n) {
                        let moved = shift_formula(&f, &s.name, target, axis.insert(n, count))
                            .unwrap_or_else(|_| f.clone());
                        let grown = grown_into(axis, &moved, &s.name, target, pos, n, count);
                        out.push((
                            s.name.clone(),
                            cell_name(c.col, r.r),
                            format!("={}", no_prefix(&f)),
                            format!("={}", no_prefix(&grown)),
                        ));
                    }
                }
            }
        }
        out
    }

    pub(super) fn plan_delete(&self, sheet: &str, row: u32) -> Result<Planned, String> {
        let i = self.sheet_index(sheet)?;
        let s = &self.sheets[i];
        if !(1..=MAX_ROW).contains(&row) {
            return Err(format!("表「{}」没有第 {row} 行", s.name));
        }
        self.check_once(i, Shift::Delete(&[row]))?;
        self.check_tables(i, Shift::Delete(&[row]))?;
        self.check_pivots(i, Shift::Delete(&[row]))?;
        if let Some((a, b, c, d)) = s.merged.iter().find(|(_, b, _, d)| row >= *b && row <= *d) {
            return Err(format!(
                "第 {row} 行有合并的格子（{}{b}:{}{d}），不能删",
                col_name(*a),
                col_name(*c)
            ));
        }
        if vanishes(&s.tail, Shift::Delete(&[row])) {
            return Err(format!("第 {row} 行盖住了整段筛选或排序的范围，不能删"));
        }
        if let Some((at, input)) = data_table_input(s, |_, r| r == row) {
            return Err(format!(
                "第 {row} 行有模拟运算表 {at} 的输入格 {input}，删了 Excel 会算错：先在 Excel 里改模拟运算表"
            ));
        }
        let before = s
            .rows
            .iter()
            .find(|r| r.r == row)
            .map(|found| {
                self.row_text(s, found)
                    .into_iter()
                    .map(|(c, t)| format!("{}={t}", col_name(c)))
                    .collect::<Vec<_>>()
                    .join(" | ")
            })
            .unwrap_or_default();
        Ok(Planned {
            label: format!("表「{}」删第 {row} 行", s.name),
            before,
            after: String::new(),
            op: Op::DeleteRow {
                sheet: s.name.clone(),
                row,
            },
        })
    }
    /// 删行（列）的检查和号无关：每张表每个方向只做一次。
    fn check_once(&self, i: usize, m: Shift) -> Result<(), String> {
        let key = (i, m.axis());
        let checked = self.delete_checked.borrow().get(&key).cloned();
        checked.unwrap_or_else(|| {
            let result = self.check_row_ops(i, m);
            self.delete_checked.borrow_mut().insert(key, result.clone());
            result
        })
    }

    /// 一列从上到下的字，写成「2=甲 | 3=乙」。
    fn col_text(&self, s: &Sheet, col: u32) -> String {
        s.rows
            .iter()
            .filter_map(|r| {
                let c = r.cells.iter().find(|c| c.col == col)?;
                let text = self.cell_text(s, r.r, c);
                (!text.is_empty()).then(|| format!("{}={text}", r.r))
            })
            .collect::<Vec<_>>()
            .join(" | ")
    }

    /// 数组公式的范围（首列、首行、末列、末行）和它所在的格子。
    pub(super) fn array_ranges(&self, s: &Sheet) -> Vec<ArrayRange> {
        let mut out = vec![];
        for r in &s.rows {
            for c in &r.cells {
                if let Some(area) =
                    c.f.as_ref()
                        .filter(|f| f.kind == FKind::Array || f.kind == FKind::Table)
                        .and_then(|f| f.reference.as_deref())
                        .and_then(Area::parse)
                {
                    out.push((area.bounds(), cell_name(c.col, r.r)));
                }
            }
        }
        out
    }

    pub(super) fn plan_add_cols(
        &self,
        sheet: &str,
        after: &str,
        from_row: u32,
        cols: &[Vec<String>],
    ) -> Result<Planned, String> {
        let i = self.sheet_index(sheet)?;
        let s = &self.sheets[i];
        let after_text = after.trim();
        let after = if after_text.is_empty() {
            0
        } else {
            col_number(&after_text.to_ascii_uppercase()).ok_or_else(|| {
                format!("「{after_text}」不是列字母（写 C 这样的；在 A 列前插入写空字符串）")
            })?
        };
        if cols.is_empty() {
            return Err("要加的列是空的".into());
        }
        if cols.len() > MAX_COL as usize || after > MAX_COL - cols.len() as u32 {
            return Err("超出了 Excel 的列数".into());
        }
        let tallest = cols.iter().map(Vec::len).max().unwrap_or(0);
        if !(1..=MAX_ROW).contains(&from_row) || tallest > (MAX_ROW - from_row + 1) as usize {
            return Err("超出了 Excel 的行数".into());
        }
        let count = cols.len() as u32;
        self.check_row_ops(i, Shift::InsertCols { after, count })?;
        self.check_tables(i, Shift::InsertCols { after, count })?;
        self.check_pivots(i, Shift::InsertCols { after, count })?;
        self.check_pivot_cols(i, after, from_row, cols)?;
        if let Some((a, b, c, d)) = s
            .merged
            .iter()
            .find(|(a, _, c, _)| after >= *a && after < *c)
        {
            return Err(format!(
                "{} 列在合并的 {}{b}:{}{d} 中间，不能在这里加列",
                col_name(after),
                col_name(*a),
                col_name(*c)
            ));
        }
        if let Some((_, at)) = self
            .array_ranges(s)
            .into_iter()
            .find(|((a, _, c, _), _)| after >= *a && after < *c)
        {
            return Err(format!(
                "{} 列在数组公式 {at} 的范围中间，不能在这里加列",
                col_name(after)
            ));
        }
        for (j, col) in cols.iter().enumerate() {
            for (k, v) in col.iter().enumerate() {
                let at = (after + 1 + j as u32, from_row + k as u32);
                new_formula_ok(v, &s.name, at).map_err(|e| match e.starts_with("写进") {
                    true => format!(
                        "{e}：新列按「只做完这一条」占 {} 列，原来的列从 {} 起往右挪",
                        span_text(after + 1, after + count, &col_name),
                        col_name(after + 1)
                    ),
                    false => e,
                })?;
            }
        }
        let text = cols
            .iter()
            .map(|c| c.iter().map(|v| v.trim()).collect::<Vec<_>>().join(" | "))
            .collect::<Vec<_>>()
            .join("\n");
        let place = if after == 0 {
            "A 列前".to_string()
        } else {
            format!("{} 列后", col_name(after))
        };
        let from = if from_row == 1 {
            String::new()
        } else {
            format!("（从第 {from_row} 行起）")
        };
        Ok(Planned {
            label: format!("表「{}」{place}加 {count} 列{from}", s.name),
            before: String::new(),
            after: text,
            op: Op::AddCols {
                sheet: s.name.clone(),
                after,
                from_row,
                cols: cols.to_vec(),
            },
        })
    }

    pub(super) fn plan_delete_col(&self, sheet: &str, col: &str) -> Result<Planned, String> {
        let i = self.sheet_index(sheet)?;
        let s = &self.sheets[i];
        let letters = col.trim();
        let col = col_number(&letters.to_ascii_uppercase())
            .ok_or_else(|| format!("「{letters}」不是列字母（写 D 这样的）"))?;
        let name = col_name(col);
        self.check_once(i, Shift::DeleteCols(&[col]))?;
        self.check_tables(i, Shift::DeleteCols(&[col]))?;
        self.check_pivots(i, Shift::DeleteCols(&[col]))?;
        if let Some((a, b, c, d)) = s.merged.iter().find(|(a, _, c, _)| col >= *a && col <= *c) {
            return Err(format!(
                "第 {name} 列有合并的格子（{}{b}:{}{d}），不能删",
                col_name(*a),
                col_name(*c)
            ));
        }
        if let Some((_, at)) = self
            .array_ranges(s)
            .into_iter()
            .find(|((a, _, c, _), _)| col >= *a && col <= *c && a != c)
        {
            return Err(format!("第 {name} 列有数组公式 {at} 的一部分，不能删"));
        }
        if vanishes(&s.tail, Shift::DeleteCols(&[col])) {
            return Err(format!("第 {name} 列盖住了整段筛选或排序的范围，不能删"));
        }
        if let Some((at, input)) = data_table_input(s, |c, _| c == col) {
            return Err(format!(
                "第 {name} 列有模拟运算表 {at} 的输入格 {input}，删了 Excel 会算错：先在 Excel 里改模拟运算表"
            ));
        }
        Ok(Planned {
            label: format!("表「{}」删 {name} 列", s.name),
            before: self.col_text(s, col),
            after: String::new(),
            op: Op::DeleteCol {
                sheet: s.name.clone(),
                col,
            },
        })
    }
}
