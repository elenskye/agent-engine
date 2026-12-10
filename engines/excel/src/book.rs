//! 一份表格：打开、每张表的信息、一行一行读（.xlsx 流式）、整张表、表头的猜法、概况（`outline`）。

use crate::addr::{Area, col_name};
use crate::cancel::Cancel;
use crate::csv::{Csv, CsvInfo};
use crate::error::{Error, Result};
use crate::flow::{Flow, Scanned};
use crate::sniff::{Format, sniff};
use crate::value::Cell;
use crate::xlsx::Xlsx;
use serde::Serialize;
use std::sync::OnceLock;

/// 打开的选项。
#[derive(Debug, Clone, Copy)]
pub struct Open<'a> {
    /// 文件名（认 CSV、给 CSV 的表起名用；不读这个路径）。
    pub name: &'a str,
    /// CSV 的编码（`gbk`、`big5`…），不给就猜。
    pub encoding: Option<&'a str>,
    pub limits: Limits,
    pub cancel: Option<&'a Cancel>,
}

impl<'a> Open<'a> {
    pub fn new(name: &'a str) -> Open<'a> {
        Open {
            name,
            encoding: None,
            limits: Limits::default(),
            cancel: None,
        }
    }
}

/// 上限：文件大小，和每个部件解压后的大小（防压缩炸弹）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    pub max_file: u64,
    pub max_part: u64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            max_file: 50 * 1024 * 1024,
            max_part: 500 * 1024 * 1024,
        }
    }
}

/// 表的种类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SheetKind {
    Worksheet,
    /// 图表页：没有格子。
    Chart,
    /// 宏表（Excel 4 的 XLM）。
    Macro,
    /// 对话框表（Excel 5）。
    Dialog,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    Visible,
    Hidden,
    /// 只能在 VBA 里取消隐藏的。
    VeryHidden,
}

/// 表里有它，就只能改格子、不能增删行（设计稿 §3、§7）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fixed {
    /// 图表和图片跟着增删行列移，读的时候不再给出；留着这一项只为旧调用方能编译。
    Drawing,
    /// 新式批注（threadedComments）。备注（旧式批注）跟着增删行列走，不算。
    Comments,
    /// 表格对象不挡增删行，不再列在这里（见 `Outline` 的 `tables`）。
    Table,
    /// 只有连着切片器、日程表、数据透视图的透视表（和它的数据源那张表）算。
    Pivot,
    Extension,
    /// 旧式绘图（VML）里的表单控件（复选框、按钮、下拉框……）：它们钉在格子上，增删行列时不跟着挪。
    FormControl,
    /// 读不懂的备注（comments 部件或表上 `legacyDrawing` 指着的 VML 不是规整的 XML、格子写坏了；没有备注、
    /// 只有这份 VML 时也算）：增删行列、写备注都被拒。
    OddNotes,
}

impl Fixed {
    pub fn label(self) -> &'static str {
        match self {
            Fixed::Drawing => "图表或图片",
            Fixed::Comments => "新式批注",
            Fixed::Table => "表格对象",
            Fixed::Pivot => "连着切片器、日程表或数据透视图的数据透视表",
            Fixed::Extension => "扩展的条件格式等扩展内容",
            Fixed::FormControl => "表单控件",
            Fixed::OddNotes => "读不懂的备注",
        }
    }
}

/// 一行：物理行号（从 1 起）、是不是隐藏的、有内容的格子（按列排好）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Row {
    pub row: u32,
    pub hidden: bool,
    pub cells: Vec<Cell>,
}

impl Row {
    pub fn cell(&self, col: u32) -> Option<&Cell> {
        self.cells
            .binary_search_by_key(&col, |c| c.col)
            .ok()
            .map(|i| &self.cells[i])
    }
}

/// 一张表的名字、种类、隐藏（打开时就知道的，不用读格子）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SheetInfo {
    pub name: String,
    pub kind: SheetKind,
    pub visibility: Visibility,
}

/// 表头表尾的信息（不在格子里的）：保护、合并的格子、隐藏的列、不能增删行的原因。
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Frame {
    pub protected: bool,
    pub merged: Vec<Area>,
    /// (第一列, 最后一列)。
    pub hidden_cols: Vec<(u32, u32)>,
    pub fixed: Vec<Fixed>,
    /// 表上 `legacyDrawing` 的关系编号（备注的 VML，也可能是表单控件的）。
    pub legacy: Option<String>,
    /// 表尾的条件格式、数据验证、超链接、筛选（只有 .xlsx 这类有）。
    pub objects: crate::objects::SheetObjects,
}

impl Row {
    /// `cells` 视图的一行：`3：A=房租 | B=3000`，空格子不写、格子里的换行换成空格，隐藏的行标出来。
    pub fn line(&self) -> String {
        let cells: Vec<String> = self
            .cells
            .iter()
            .filter(|c| !c.is_blank())
            .map(|c| format!("{}={}", col_name(c.col), flat(&c.text())))
            .collect();
        format!(
            "{}{}：{}",
            self.row,
            if self.hidden {
                "（隐藏的行）"
            } else {
                ""
            },
            cells.join(" | ")
        )
    }

    /// 这一行的行名：最左边的文字格。
    pub fn label(&self) -> Option<String> {
        self.cells
            .iter()
            .find(|c| c.formula.is_none() && c.value.is_text())
            .map(|c| name(&c.display()))
    }

    /// 当表头行时每列的字：(列号, 列名)。
    pub fn header(&self) -> Vec<(u32, String)> {
        self.cells
            .iter()
            .map(|c| (c.col, name(&c.display())))
            .filter(|(_, t)| !t.is_empty())
            .collect()
    }

    fn has_content(&self) -> bool {
        self.cells.iter().any(|c| !c.is_blank())
    }
}

/// 表头猜的时候看前几行有内容的。
pub(crate) const HEADER_LOOK: usize = 10;

/// 猜表头行：前 10 行有内容的里，跳过只有一格的标题行，取第一行大半是文字的。这几行都只有 A 列时，第一行是文字
/// 就是它。
pub(crate) fn guess_header<'a>(rows: impl IntoIterator<Item = &'a Row>) -> Option<u32> {
    let head: Vec<&Row> = rows
        .into_iter()
        .filter(|r| r.has_content())
        .take(HEADER_LOOK)
        .collect();
    let one_col = head
        .iter()
        .all(|r| r.cells.iter().filter(|c| !c.is_blank()).all(|c| c.col <= 1));
    for r in head {
        let filled: Vec<&Cell> = r.cells.iter().filter(|c| !c.is_blank()).collect();
        let text = filled
            .iter()
            .filter(|c| c.formula.is_none() && c.value.is_text())
            .count();
        if one_col {
            return (text == 1).then_some(r.row);
        }
        if filled.len() < 2 {
            continue;
        }
        if text * 2 > filled.len() {
            return Some(r.row);
        }
    }
    None
}

/// 一张表整张读进来的样子（`Book::sheet`）：核对、整表的文字用。只按行号要几行时用 `Book::read`，不用读整张。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Sheet {
    pub name: String,
    pub kind: SheetKind,
    pub visibility: Visibility,
    pub protected: bool,
    /// 有内容的行，照文件里的顺序（Excel 写的是从上到下）。
    pub rows: Vec<Row>,
    pub merged: Vec<Area>,
    /// 数组公式占的范围。
    pub arrays: Vec<Area>,
    /// 隐藏的列：(第一列, 最后一列)。
    pub hidden_cols: Vec<(u32, u32)>,
    pub fixed: Vec<Fixed>,
}

impl Sheet {
    pub fn row(&self, row: u32) -> Option<&Row> {
        self.rows.iter().find(|r| r.row == row)
    }

    pub fn cell(&self, col: u32, row: u32) -> Option<&Cell> {
        self.row(row)?.cell(col)
    }

    /// 最后一行有内容的行号（空表是 0）。
    pub fn last_row(&self) -> u32 {
        self.rows.iter().map(|r| r.row).max().unwrap_or(0)
    }

    /// 最右一列有内容的列号（空表是 0）。
    pub fn last_col(&self) -> u32 {
        self.rows
            .iter()
            .filter_map(|r| r.cells.last().map(|c| c.col))
            .max()
            .unwrap_or(0)
    }

    pub fn col_hidden(&self, col: u32) -> bool {
        self.hidden_cols
            .iter()
            .any(|(a, b)| (*a..=*b).contains(&col))
    }

    /// 合并在别的格子里（不是左上角那格）时，交回它所在的合并范围。
    pub fn merged_into(&self, col: u32, row: u32) -> Option<Area> {
        self.merged
            .iter()
            .copied()
            .find(|m| m.contains(col, row) && (m.first_col, m.first_row) != (col, row))
    }

    /// 猜的表头行（见 [`guess_header`] 的规矩）。
    pub fn header_row(&self) -> Option<u32> {
        guess_header(&self.rows)
    }

    /// 表头行里每列的字：(列号, 列名)。
    pub fn header(&self, header_row: u32) -> Vec<(u32, String)> {
        self.row(header_row).map_or(vec![], Row::header)
    }

    /// 有内容的行数。
    pub fn rows_with_content(&self) -> usize {
        self.rows.iter().filter(|r| r.has_content()).count()
    }
}

/// 列名、行名：去掉前后空白，中间连着的空白（含换行）并成一个空格。
pub(crate) fn name(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 换行、制表符换成空格。
pub(crate) fn flat(s: &str) -> String {
    s.replace("\r\n", " ").replace(['\n', '\r', '\t'], " ")
}

/// 格子从哪来。
enum Source {
    /// .xlsx、.xlsm、Numbers 导出的 .xlsx：要用时流式读。
    Xlsx(Xlsx),
    /// CSV：解好的文字留着，要用时一条一条解析。
    Csv(Csv),
    /// 读好放在内存里的：.xls、.xlsb、.ods（calamine）、Excel 2003 XML。
    Loaded(Vec<Sheet>),
}

/// 一份表格。打开时只读工作簿和每张表的名字；格子要用时再读：按行号、按条件查用 [`Book::read`]（读到要的那行就
/// 停），整张表用 [`Book::sheet`]，概况用 [`Book::outline`]。
pub struct Book {
    pub format: Format,
    /// 每张表的名字、种类、隐藏，照工作簿里的顺序。
    pub sheets: Vec<SheetInfo>,
    /// 日期从 1904 年算（值已经换算成 1900 年起算的序号）。
    pub date1904: bool,
    /// 整份要 Excel 打开时全量重算：公式的结果都待重算。
    pub recalc: bool,
    /// CSV 的编码、分隔符（别的格式是 `None`）。
    pub csv: Option<CsvInfo>,
    source: Source,
    /// 每张表的表头表尾信息，读到过一次就记着。
    frames: Vec<OnceLock<Frame>>,
    cancel: Option<Cancel>,
}

impl std::fmt::Debug for Book {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Book")
            .field("format", &self.format)
            .field("sheets", &self.sheets)
            .field("date1904", &self.date1904)
            .field("recalc", &self.recalc)
            .finish_non_exhaustive()
    }
}

/// 按表名找第几张：先精确、再不分大小写。读、改、设格式、图表、工作表都照这一份；表名不写时怎么办、
/// 找不到怎么说，各处自己定。
pub(crate) fn pick_sheet<'a>(
    names: impl Iterator<Item = &'a str> + Clone,
    want: &str,
) -> Option<usize> {
    names.clone().position(|n| n == want).or_else(|| {
        let low = want.to_lowercase();
        names.map(str::to_lowercase).position(|n| n == low)
    })
}

impl Book {
    /// 按内容认格式，读工作簿和每张表的名字（不读格子）。`open.cancel` 之后这份表格的读、查都认它。
    pub fn open(bytes: &[u8], open: &Open) -> Result<Book> {
        if bytes.len() as u64 > open.limits.max_file {
            return Err(Error::too_large(open.limits.max_file));
        }
        let xlsx = |f: Format, bytes: &[u8]| {
            let x = Xlsx::open(bytes, open.limits.max_part, open.cancel)?;
            let sheets = x.sheets.iter().map(|s| s.info.clone()).collect();
            Ok(Book::new(
                f,
                sheets,
                x.date1904,
                x.recalc,
                Source::Xlsx(x),
                open,
            ))
        };
        match sniff(bytes, open.name)? {
            f @ (Format::Xlsx | Format::Xlsm) => xlsx(f, bytes),
            f @ (Format::Xls | Format::Xlsb | Format::Ods) => {
                let sheets = crate::old::read(bytes, open.cancel)?;
                let infos = crate::old::infos(&sheets);
                Ok(Book::new(
                    f,
                    infos,
                    false,
                    false,
                    Source::Loaded(sheets),
                    open,
                ))
            }
            Format::Xml2003 => {
                let (sheets, date1904) = crate::xml2003::read(bytes, open.cancel)?;
                let infos = crate::old::infos(&sheets);
                Ok(Book::new(
                    Format::Xml2003,
                    infos,
                    date1904,
                    false,
                    Source::Loaded(sheets),
                    open,
                ))
            }
            Format::Csv => {
                let c = Csv::open(bytes, open.name, open.encoding)?;
                let info = SheetInfo {
                    name: crate::csv::sheet_name(open.name),
                    kind: SheetKind::Worksheet,
                    visibility: Visibility::Visible,
                };
                let csv = c.info.clone();
                let mut book =
                    Book::new(Format::Csv, vec![info], false, false, Source::Csv(c), open);
                book.csv = Some(csv);
                Ok(book)
            }
            Format::Numbers => {
                let exported = crate::numbers::to_xlsx(bytes, open.cancel)?;
                xlsx(Format::Numbers, &exported)
            }
        }
    }

    fn new(
        format: Format,
        sheets: Vec<SheetInfo>,
        date1904: bool,
        recalc: bool,
        source: Source,
        open: &Open,
    ) -> Book {
        let frames = sheets.iter().map(|_| OnceLock::new()).collect();
        Book {
            format,
            sheets,
            date1904,
            recalc,
            csv: None,
            source,
            frames,
            cancel: open.cancel.cloned(),
        }
    }

    pub(crate) fn check(&self) -> Result<()> {
        match &self.cancel {
            Some(c) => Ok(c.check()?),
            None => Ok(()),
        }
    }

    pub fn names(&self) -> Vec<String> {
        self.sheets.iter().map(|s| s.name.clone()).collect()
    }

    /// 按表名找第几张：先精确、再不分大小写；只有一张表时可以不写。
    pub fn index(&self, name: &str) -> Result<usize> {
        let want = name.trim();
        let found = if want.is_empty() {
            (self.sheets.len() == 1).then_some(0)
        } else {
            pick_sheet(self.sheets.iter().map(|s| s.name.as_str()), want)
        };
        found.ok_or_else(|| Error::NoSheet {
            name: want.to_string(),
            have: self.names(),
        })
    }

    /// 整份的定义的名称（只有 .xlsx、.xlsm 的）。
    pub(crate) fn defined_names(&self) -> &[crate::objects::DefinedName] {
        match &self.source {
            Source::Xlsx(x) => &x.names,
            _ => &[],
        }
    }

    /// 第 `idx` 张表上的表格对象、透视表（只有 .xlsx、.xlsm、Numbers 导出的才认得出）。
    pub(crate) fn objects(
        &self,
        idx: usize,
    ) -> (&[crate::tables::TableInfo], &[crate::tables::PivotInfo]) {
        match &self.source {
            Source::Xlsx(x) => (&x.sheets[idx].tables, &x.sheets[idx].pivots),
            _ => (&[], &[]),
        }
    }

    /// 从头一行一行读第 `idx` 张表（有内容的行才交给 `visit`；`from` 前面的行略过）。读到的表头表尾信息记下来。
    pub(crate) fn scan(
        &self,
        idx: usize,
        want_frame: bool,
        from: u32,
        visit: &mut dyn FnMut(Row) -> Flow,
    ) -> Result<Scanned> {
        let want_frame = want_frame && self.frames[idx].get().is_none();
        let mut out = match &self.source {
            Source::Xlsx(x) => x.scan(idx, self.cancel.as_ref(), want_frame, from, visit)?,
            Source::Csv(c) => c.scan(from, self.cancel.as_ref(), visit)?,
            Source::Loaded(sheets) => {
                let s = &sheets[idx];
                let mut complete = true;
                let mut last_row = s
                    .rows
                    .iter()
                    .filter(|r| r.row < from)
                    .map(|r| r.row)
                    .max()
                    .unwrap_or(0);
                for r in s.rows.iter().filter(|r| r.row >= from) {
                    last_row = last_row.max(r.row);
                    self.check()?;
                    if visit(r.clone()) == Flow::Stop {
                        complete = false;
                        break;
                    }
                }
                Scanned {
                    frame: Some(Frame {
                        protected: s.protected,
                        merged: s.merged.clone(),
                        hidden_cols: s.hidden_cols.clone(),
                        fixed: s.fixed.clone(),
                        legacy: None,
                        objects: Default::default(),
                    }),
                    arrays: s.arrays.clone(),
                    complete,
                    last_row,
                }
            }
        };
        match out.frame.take() {
            Some(f) => {
                let _ = self.frames[idx].set(f.clone());
                out.frame = Some(f);
            }
            None => out.frame = self.frames[idx].get().cloned(),
        }
        Ok(out)
    }

    /// 整张表读进来（按表名，规矩同 [`Book::index`]）。
    pub fn sheet(&self, name: &str) -> Result<Sheet> {
        self.sheet_at(self.index(name)?)
    }

    /// 第 `idx` 张表整张读进来。
    pub fn sheet_at(&self, idx: usize) -> Result<Sheet> {
        let mut rows = vec![];
        let out = self.scan(idx, true, 1, &mut |r| {
            rows.push(r);
            Flow::Go
        })?;
        let info = &self.sheets[idx];
        let frame = out.frame.unwrap_or_default();
        Ok(Sheet {
            name: info.name.clone(),
            kind: info.kind,
            visibility: info.visibility,
            protected: frame.protected,
            rows,
            merged: frame.merged,
            arrays: out.arrays,
            hidden_cols: frame.hidden_cols,
            fixed: frame.fixed,
        })
    }

    /// 概况：每张表的大小、表头、合并、不能改的地方，.xlsx、.xlsm 另有每张图。每张表从头读到尾，但不留格子。
    pub fn outline(&self) -> Result<Outline> {
        self.outline_of(None)
    }

    /// 只看一张表（或图表页）的概况：它上面的图全部写出来。表名照 `index` 认。
    pub fn outline_sheet(&self, name: &str) -> Result<Outline> {
        self.outline_of(Some(self.index(name)?))
    }

    fn outline_of(&self, only: Option<usize>) -> Result<Outline> {
        let mut sheets = vec![];
        for (idx, info) in self.sheets.iter().enumerate() {
            if only.is_some_and(|o| o != idx) {
                // 跨表的判断（透视表的数据源）仍要它的表格对象，但不读它的格子。
                continue;
            }
            let (mut rows, mut last_row, mut last_col, mut hidden_rows) = (0usize, 0u32, 0u32, 0);
            let mut head: Vec<Row> = vec![];
            let mut hidden_at: Vec<u32> = vec![];
            let out = self.scan(idx, true, 1, &mut |r| {
                if r.has_content() {
                    rows += 1;
                }
                last_row = last_row.max(r.row);
                last_col = last_col.max(r.cells.last().map_or(0, |c| c.col));
                if r.hidden {
                    hidden_rows += 1;
                    hidden_at.push(r.row);
                }
                if head.len() < HEADER_LOOK && r.has_content() {
                    head.push(r);
                }
                Flow::Go
            })?;
            let mut frame = out.frame.unwrap_or_default();
            let (tables, pivots) = self.objects(idx);
            let header_row = guess_header(&head);
            let header = header_row
                .and_then(|h| head.iter().find(|r| r.row == h))
                .map_or(vec![], Row::header);
            let listed = self.listed(idx, &mut frame, &head, &hidden_at, only.is_some())?;
            sheets.push(SheetOutline {
                name: info.name.clone(),
                kind: info.kind,
                visibility: info.visibility,
                protected: frame.protected,
                rows,
                last_row,
                last_col,
                hidden_rows,
                hidden_cols: frame.hidden_cols,
                merged: frame.merged,
                arrays: out.arrays,
                header_row,
                header,
                fixed: frame.fixed,
                tables: tables.to_vec(),
                pivots: pivots.to_vec(),
                pivot_sources: vec![],
                counts: listed.counts,
                filter: listed.filter,
                conditional: listed.conditional,
                validations: listed.validations,
                notes: listed.notes,
                links: listed.links,
            });
        }
        // 透视表的数据源在哪张表：写了表名的照表名，写名字的看是不是某张表上的表格对象（按整份算），
        // 定义的名称看它指向的表。
        let names: Vec<&str> = self.sheets.iter().map(|s| s.name.as_str()).collect();
        let by_name = |sheet: &str| {
            names
                .iter()
                .position(|n| *n == sheet)
                .or_else(|| names.iter().position(|n| n.eq_ignore_ascii_case(sheet)))
        };
        for p in self.pivots() {
            let on = match (&p.source.sheet, &p.source.name) {
                (_, Some(_)) if p.source.refers_to.is_some() => {
                    let to = p.source.refers_to.as_deref().unwrap_or_default();
                    to.trim_start_matches('=')
                        .rsplit_once('!')
                        .map(|(s, _)| s.trim_matches('\'').replace("''", "'"))
                        .and_then(|s| by_name(&s))
                }
                (_, Some(name)) => (0..self.sheets.len()).find(|&i| {
                    self.objects(i).0.iter().any(|t| {
                        t.name.eq_ignore_ascii_case(name)
                            || t.display_name.eq_ignore_ascii_case(name)
                    })
                }),
                (Some(sheet), None) => by_name(sheet),
                _ => None,
            };
            let Some(on) = on.map(|i| self.sheets[i].name.as_str()) else {
                continue;
            };
            if let Some(s) = sheets.iter_mut().find(|s| s.name == on) {
                if !s.pivot_sources.contains(&p.name) {
                    s.pivot_sources.push(p.name.clone());
                }
                if p.linked && !s.fixed.contains(&Fixed::Pivot) {
                    s.fixed.push(Fixed::Pivot);
                }
            }
        }
        let (mut charts, mut charts_broken) = (vec![], false);
        if let (Source::Xlsx(x), Format::Xlsx | Format::Xlsm) = (&self.source, self.format) {
            match crate::chart::in_package(x.bytes(), x.max_part(), self.cancel.as_ref()) {
                Ok(all) => charts = all,
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(_) => charts_broken = true,
            }
        }
        let (mut images, mut images_broken) = (vec![], false);
        if let (Source::Xlsx(x), Format::Xlsx | Format::Xlsm) = (&self.source, self.format) {
            match crate::image::in_package(x.bytes(), x.max_part(), self.cancel.as_ref()) {
                Ok(all) => images = all,
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(_) => images_broken = true,
            }
        }
        if let Some(o) = only {
            charts.retain(|c| c.sheet == self.sheets[o].name);
            images.retain(|c| c.sheet == self.sheets[o].name);
        }
        let names = match (&self.source, self.format) {
            (Source::Xlsx(x), Format::Xlsx | Format::Xlsm) => x.names.clone(),
            _ => vec![],
        };
        Ok(Outline {
            names,
            format: self.format,
            recalc: self.recalc,
            csv: self.csv.clone(),
            sheets,
            charts,
            images,
            all_charts: only.is_none(),
            charts_broken,
            images_broken,
            sheet_count: self.sheets.len(),
        })
    }
}

/// 概况里一张表的对象：计数和筛选总给（.xlsx、.xlsm），`all` 时再给每条。
#[derive(Default)]
struct Listed {
    counts: Option<Counts>,
    filter: Option<FilterInfo>,
    conditional: Option<Vec<CondItem>>,
    validations: Option<Vec<CheckItem>>,
    notes: Option<Vec<crate::objects::Note>>,
    links: Option<Vec<crate::objects::Link>>,
}

impl Book {
    /// 第 `idx` 张表上的条件格式、数据验证、备注、超链接、筛选（`objects.rs`），整理成概况的样子。只有 .xlsx、.xlsm 的
    /// 工作表有。`head` 是前几行有内容的（找筛选范围的表头），`hidden_at` 是隐藏的行号。
    fn listed(
        &self,
        idx: usize,
        frame: &mut Frame,
        head: &[Row],
        hidden_at: &[u32],
        all: bool,
    ) -> Result<Listed> {
        let (Source::Xlsx(x), Format::Xlsx | Format::Xlsm) = (&self.source, self.format) else {
            return Ok(Listed::default());
        };
        if self.sheets[idx].kind == SheetKind::Chart {
            return Ok(Listed::default());
        }
        let objects = std::mem::take(&mut frame.objects);
        let notes = x.notes(idx)?;
        let filter = match &objects.filter {
            Some(f) => Some(self.filter_info(idx, f, head, hidden_at)?),
            None => None,
        };
        let counts = Counts {
            conditional: objects.conditional.len(),
            validations: objects.validations.len(),
            notes: notes.len(),
            links: objects.links.len(),
        };
        if !all {
            return Ok(Listed {
                counts: Some(counts),
                filter,
                ..Listed::default()
            });
        }
        let dxfs = x.dxfs();
        let conditional = objects
            .conditional
            .iter()
            .enumerate()
            .map(|(i, r)| CondItem {
                rule: i + 1,
                range: crate::objects::sqref_text(&r.sqref),
                kind: r.tool_type(),
                text: r.describe(dxfs),
                priority: r.priority,
                readonly: r.ext,
            })
            .collect();
        let validations = objects
            .validations
            .iter()
            .map(|v| CheckItem {
                range: crate::objects::sqref_text(&v.sqref),
                kind: v.tool_type(),
                text: v.describe(self.date1904),
            })
            .collect();
        let links = objects
            .links
            .into_iter()
            .map(|mut l| {
                l.url = l.rid.as_deref().and_then(|id| x.link_url(idx, id));
                l
            })
            .collect();
        Ok(Listed {
            counts: Some(counts),
            filter,
            conditional: Some(conditional),
            validations: Some(validations),
            notes: Some(notes),
            links: Some(links),
        })
    }

    /// 筛选：每列的条件（列名取范围第一行的字）、范围里藏了几行。
    fn filter_info(
        &self,
        idx: usize,
        f: &crate::objects::AutoFilter,
        head: &[Row],
        hidden_at: &[u32],
    ) -> Result<FilterInfo> {
        let area = Area::parse(&f.range);
        let mut names: Vec<(u32, String)> = vec![];
        if let Some(a) = area
            && !f.columns.is_empty()
        {
            match head.iter().find(|r| r.row == a.first_row) {
                Some(r) => names = r.header(),
                None if !head.iter().any(|r| r.row > a.first_row) => {
                    let mut got = None;
                    self.scan(idx, false, a.first_row, &mut |r| {
                        if r.row == a.first_row {
                            got = Some(r.header());
                        }
                        Flow::Stop
                    })?;
                    names = got.unwrap_or_default();
                }
                None => {}
            }
        }
        let columns = f
            .columns
            .iter()
            .filter_map(|c| {
                let condition = c.cond.text()?;
                let col = area.map_or(c.col_id + 1, |a| a.first_col + c.col_id);
                Some(FilterItem {
                    col: col_name(col),
                    name: names
                        .iter()
                        .find(|(n, _)| *n == col)
                        .map(|(_, t)| t.clone())
                        .filter(|t| !t.is_empty()),
                    condition,
                })
            })
            .collect();
        let hidden = area.map_or(0, |a| {
            hidden_at
                .iter()
                .filter(|&&r| r > a.first_row && r <= a.last_row)
                .count()
        });
        Ok(FilterInfo {
            range: f.range.clone(),
            columns,
            hidden,
        })
    }
}

/// 一张表上的条数（只有 .xlsx、.xlsm 有）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Counts {
    /// 条件格式规则（含扩展里的）。
    pub conditional: usize,
    pub validations: usize,
    /// 备注和新式批注（一串算一条）。
    pub notes: usize,
    pub links: usize,
}

/// 概况里的一条条件格式。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CondItem {
    /// 编号：这张表上按文件里的先后从 1 数，excel_format 的 conditional 里 `rule` 写它。
    pub rule: usize,
    pub range: String,
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<i64>,
    /// 扩展里的规则，只能看。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub readonly: bool,
}

/// 概况里的一条数据验证。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CheckItem {
    pub range: String,
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub text: String,
}

/// 概况里的筛选。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FilterInfo {
    pub range: String,
    /// 有条件的列。
    pub columns: Vec<FilterItem>,
    /// 范围里（表头下面）隐藏的行数。
    pub hidden: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FilterItem {
    pub col: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub condition: String,
}

impl FilterInfo {
    /// 「筛选 A1:D9：部门 = 销售（藏了 5 行）」。
    fn line(&self) -> String {
        let conds: Vec<String> = self
            .columns
            .iter()
            .map(|c| match &c.name {
                Some(n) => format!("{n} {}", c.condition),
                None => format!("{} 列 {}", c.col, c.condition),
            })
            .collect();
        let mut out = format!("筛选 {}：", self.range);
        if conds.is_empty() {
            out.push_str("只有下拉箭头，没有条件");
        } else {
            out.push_str(&conds.join("；"));
        }
        if self.hidden > 0 {
            out.push_str(&format!("（藏了 {} 行）", self.hidden));
        }
        out
    }
}

/// `excel_outline` 的结果。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Outline {
    pub format: Format,
    pub recalc: bool,
    /// CSV 的编码、分隔符。
    pub csv: Option<CsvInfo>,
    pub sheets: Vec<SheetOutline>,
    /// 每张图（只有 .xlsx、.xlsm；只看一张表时只有它上面的），照表的先后、表上的编号。
    pub charts: Vec<crate::chart::ChartInfo>,
    /// 每张图片（同 `charts`：只有 .xlsx、.xlsm，照表的先后、表上的编号）。
    pub images: Vec<crate::image::ImageInfo>,
    /// 看的是整份（文字里图多时只写前几张）；只看一张表时为假，图全写。
    #[serde(skip)]
    pub all_charts: bool,
    /// 图表部件坏了，列不出图。
    #[serde(skip)]
    pub charts_broken: bool,
    /// 图片部件坏了，列不出图片。
    #[serde(skip)]
    pub images_broken: bool,
    /// 整份有几张表（只看一张表时 `sheets` 只有它）。
    #[serde(skip)]
    pub sheet_count: usize,
    /// 整份的定义的名称（只有 .xlsx、.xlsm；含隐藏的），不受只看一张表影响。
    pub names: Vec<crate::objects::DefinedName>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SheetOutline {
    pub name: String,
    pub kind: SheetKind,
    pub visibility: Visibility,
    pub protected: bool,
    /// 有内容的行数。
    pub rows: usize,
    /// 用到第几行、第几列（有内容的；空表是 0）。
    pub last_row: u32,
    pub last_col: u32,
    pub hidden_rows: usize,
    pub hidden_cols: Vec<(u32, u32)>,
    pub merged: Vec<Area>,
    pub arrays: Vec<Area>,
    /// 猜的表头行，和这一行每列的字。
    pub header_row: Option<u32>,
    pub header: Vec<(u32, String)>,
    pub fixed: Vec<Fixed>,
    /// 表格对象、透视表（`tables.rs`）。
    pub tables: Vec<crate::tables::TableInfo>,
    pub pivots: Vec<crate::tables::PivotInfo>,
    /// 数据源在这张表上的透视表（数据源写表名、或写这张表上的表格对象名的）。能增删行列，
    /// 透视表跟着（连着切片器、日程表、数据透视图的除外，记在 `fixed`）。
    pub pivot_sources: Vec<String>,
    /// 条件格式、数据验证、备注、超链接的条数（只有 .xlsx、.xlsm 的工作表有）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counts: Option<Counts>,
    /// 这张表的筛选（表格对象的不算）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter: Option<FilterInfo>,
    /// 只看一张表时才有：条件格式（按编号）、数据验证、备注、超链接。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conditional: Option<Vec<CondItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub validations: Option<Vec<CheckItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<Vec<crate::objects::Note>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub links: Option<Vec<crate::objects::Link>>,
}

impl Outline {
    /// 写给模型的样子，一张表一段。
    pub fn text(&self) -> String {
        let mut out = match &self.csv {
            Some(c) => format!("CSV（{}），值都是文字。", c.label()),
            None => {
                let names = self.names.iter().filter(|n| !n.hidden).count();
                if names > 0 {
                    format!(
                        "{}，{} 张表；定义的名称 {names} 个。",
                        self.format.label(),
                        self.sheet_count
                    )
                } else {
                    format!("{}，{} 张表。", self.format.label(), self.sheet_count)
                }
            }
        };
        if matches!(self.format, Format::Xls | Format::Xlsb) {
            out.push_str("只读得到公式的结果，读不到公式本身；");
        }
        if matches!(
            self.format,
            Format::Xls | Format::Xlsb | Format::Ods | Format::Numbers | Format::Xml2003
        ) {
            out.push_str("只能读，要改请先另存成 .xlsx。");
        }
        if self.recalc {
            out.push_str("整份要 Excel 打开时重算，公式的结果都待 Excel 重算。");
        }
        if self.charts_broken {
            out.push_str("图表读不出（部件坏了）。");
        }
        if self.images_broken {
            out.push_str("图片读不出（部件坏了）。");
        }
        let (cap, series) = if self.all_charts {
            (CHARTS_SHOWN, Some(SERIES_SHOWN))
        } else {
            (usize::MAX, None)
        };
        let pic_cap = if self.all_charts {
            IMAGES_SHOWN
        } else {
            usize::MAX
        };
        let (mut shown, mut left) = (0usize, 0usize);
        let (mut pics_shown, mut pics_left) = (0usize, 0usize);
        for s in &self.sheets {
            out.push('\n');
            out.push_str(&s.text());
            let mine: Vec<_> = self.charts.iter().filter(|c| c.sheet == s.name).collect();
            let pics: Vec<_> = self.images.iter().filter(|c| c.sheet == s.name).collect();
            match (mine.len(), pics.len()) {
                (0, 0) => {}
                (c, 0) => out.push_str(&format!("；图 {c} 张")),
                (0, p) => out.push_str(&format!("；图片 {p} 张")),
                (c, p) => out.push_str(&format!("；图 {c} 张、图片 {p} 张")),
            }
            if !mine.is_empty() {
                let here = mine.len().min(cap - shown);
                for c in &mine[..here] {
                    out.push_str("\n  ");
                    out.push_str(&c.line(series));
                }
                shown += here;
                left += mine.len() - here;
                if here > 0 && here < mine.len() {
                    out.push_str(&format!("\n  还有 {} 张没列出", mine.len() - here));
                }
            }
            if !pics.is_empty() {
                let here = pics.len().min(pic_cap - pics_shown);
                for p in &pics[..here] {
                    out.push_str("\n  ");
                    out.push_str(&p.line());
                }
                pics_shown += here;
                pics_left += pics.len() - here;
                if here > 0 && here < pics.len() {
                    out.push_str(&format!("\n  还有 {} 张图片没列出", pics.len() - here));
                }
            }
            out.push_str(&s.objects_text());
        }
        if !self.all_charts {
            let shown: Vec<String> = self
                .names
                .iter()
                .filter(|n| !n.hidden)
                .filter(|n| !n.builtin)
                .chain(self.names.iter().filter(|n| !n.hidden && n.builtin))
                .map(|n| n.line())
                .collect();
            if !shown.is_empty() {
                out.push_str(&format!(
                    "\n定义的名称：{}",
                    capped(&shown, LISTED_SHOWN, "个")
                ));
            }
        }
        if left > 0 {
            out.push_str(&format!(
                "\n图多，只列了前 {CHARTS_SHOWN} 张：写 sheet 看某张表上的全部图。"
            ));
        }
        if pics_left > 0 {
            out.push_str(&format!(
                "\n图片多，只列了前 {IMAGES_SHOWN} 张：写 sheet 看某张表上的全部图片。"
            ));
        }
        out
    }
}

/// 看整份时文字里最多写几张图、每张图几个系列（全部在 `charts` 里；只看一张表时全写）。
pub const CHARTS_SHOWN: usize = 30;
pub const SERIES_SHOWN: usize = 3;

/// 看整份时文字里最多写几张图片（全部在 `images` 里；只看一张表时全写）。
pub const IMAGES_SHOWN: usize = 30;

/// 只看一张表时，条件格式、备注这些每样最多列几条；多的只写一共几条（全部在 data 里）。
const LISTED_SHOWN: usize = 50;

/// 用「；」连起来，多的写「等 N 个」。
fn capped(items: &[String], max: usize, unit: &str) -> String {
    let mut out = items
        .iter()
        .take(max)
        .cloned()
        .collect::<Vec<_>>()
        .join("；");
    if items.len() > max {
        out.push_str(&format!(" 等 {} {unit}", items.len()));
    }
    out
}

/// 概况里最多列几块合并格、数组公式；多的只写一共几处（全部在 `merged`、`arrays` 里）。
const AREAS_SHOWN: usize = 20;

fn areas_text(areas: &[Area]) -> String {
    let mut sorted = areas.to_vec();
    sorted.sort_by_key(|a| (a.first_row, a.first_col));
    let shown: Vec<String> = sorted
        .iter()
        .take(AREAS_SHOWN)
        .map(Area::to_string)
        .collect();
    if areas.len() > AREAS_SHOWN {
        format!("{} 等 {} 处", shown.join("、"), areas.len())
    } else {
        shown.join("、")
    }
}

impl SheetOutline {
    pub fn text(&self) -> String {
        let mut notes = vec![];
        match self.visibility {
            Visibility::Visible => {}
            Visibility::Hidden => notes.push("隐藏的表".to_string()),
            Visibility::VeryHidden => notes.push("很隐藏的表，只能在 VBA 里取消隐藏".to_string()),
        }
        if self.protected {
            notes.push("设了保护，不能改".into());
        }
        if !self.pivot_sources.is_empty() {
            notes.push(format!(
                "是透视表「{}」的数据源",
                self.pivot_sources.join("」「")
            ));
        }
        if !self.fixed.is_empty() {
            notes.push(format!(
                "有{}，只能改格子、不能加行删行",
                self.fixed
                    .iter()
                    .map(|f| f.label())
                    .collect::<Vec<_>>()
                    .join("、")
            ));
        }
        let mut notes = if notes.is_empty() {
            String::new()
        } else {
            format!("（{}）", notes.join("，"))
        };
        match self.kind {
            SheetKind::Chart => return format!("- 「{}」图表页，没有格子{notes}", self.name),
            SheetKind::Macro => notes.insert_str(0, "（宏表）"),
            SheetKind::Dialog => notes.insert_str(0, "（对话框表）"),
            SheetKind::Worksheet => {}
        }
        if self.last_row == 0 {
            let mut line = format!("- 「{}」空的{notes}", self.name);
            if !self.merged.is_empty() {
                line.push_str(&format!("；合并的格子 {}", areas_text(&self.merged)));
            }
            return line;
        }
        let mut line = format!(
            "- 「{}」{} 行，到第 {} 行、{} 列{notes}",
            self.name,
            self.rows,
            self.last_row,
            col_name(self.last_col)
        );
        match self.header_row {
            Some(r) => line.push_str(&format!(
                "；表头第 {r} 行：{}",
                self.header
                    .iter()
                    .map(|(c, t)| format!("{} {t}", col_name(*c)))
                    .collect::<Vec<_>>()
                    .join(" · ")
            )),
            None => line.push_str("；猜不出表头"),
        }
        if !self.merged.is_empty() {
            line.push_str(&format!(
                "；合并的格子 {}（只改左上角那格）",
                areas_text(&self.merged)
            ));
        }
        if !self.arrays.is_empty() {
            line.push_str(&format!(
                "；数组公式 {}（不能改）",
                areas_text(&self.arrays)
            ));
        }
        let locked = !self.fixed.is_empty();
        line.push_str(&crate::tables::outline_text(
            &self.tables,
            &self.pivots,
            locked,
        ));
        if self.hidden_rows > 0 {
            line.push_str(&format!("；隐藏的行 {} 行", self.hidden_rows));
        }
        if !self.hidden_cols.is_empty() {
            let cols: Vec<String> = self
                .hidden_cols
                .iter()
                .filter(|(a, _)| *a <= self.last_col.max(1))
                .map(|(a, b)| {
                    if a == b {
                        col_name(*a)
                    } else {
                        format!(
                            "{}:{}",
                            col_name(*a),
                            col_name((*b).min(self.last_col.max(*a)))
                        )
                    }
                })
                .collect();
            if !cols.is_empty() {
                line.push_str(&format!("；隐藏的列 {}", cols.join("、")));
            }
        }
        if self.conditional.is_none() {
            line.push_str(&self.counts_text());
        }
        line
    }

    /// 整份概况里每张表那一行末尾的计数：「；条件格式 3 条、数据验证 2 处、备注 2 条、超链接 2 个、筛选 A1:D9」。
    fn counts_text(&self) -> String {
        let mut parts = vec![];
        if let Some(c) = &self.counts {
            for (n, label, unit) in [
                (c.conditional, "条件格式", "条"),
                (c.validations, "数据验证", "处"),
                (c.notes, "备注", "条"),
                (c.links, "超链接", "个"),
            ] {
                if n > 0 {
                    parts.push(format!("{label} {n} {unit}"));
                }
            }
        }
        if let Some(f) = &self.filter {
            parts.push(format!("筛选 {}", f.range));
        }
        if parts.is_empty() {
            String::new()
        } else {
            format!("；{}", parts.join("、"))
        }
    }

    /// 只看一张表时表下面缩进的几块：条件格式（带编号）、数据验证、备注、超链接、筛选。每块一行起头是「\n  」。
    pub fn objects_text(&self) -> String {
        let mut out = String::new();
        if let Some(rules) = self.conditional.as_ref().filter(|r| !r.is_empty()) {
            out.push_str(&format!("\n  条件格式 {} 条：", rules.len()));
            for r in rules.iter().take(LISTED_SHOWN) {
                out.push_str(&format!("\n    {}. {}", r.rule, r.text));
            }
            if rules.len() > LISTED_SHOWN {
                out.push_str(&format!(
                    "\n    还有 {} 条没列出（在 data 里）",
                    rules.len() - LISTED_SHOWN
                ));
            }
        }
        let block = |out: &mut String, label: &str, items: Vec<String>, unit: &str| {
            if !items.is_empty() {
                out.push_str(&format!(
                    "\n  {label}：{}",
                    capped(&items, LISTED_SHOWN, unit)
                ));
            }
        };
        if let Some(v) = &self.validations {
            let items = v
                .iter()
                .map(|c| format!("{} {}", c.range, c.text))
                .collect();
            block(&mut out, "数据验证", items, "处");
        }
        if let Some(n) = &self.notes {
            block(&mut out, "备注", n.iter().map(|n| n.line()).collect(), "条");
        }
        if let Some(l) = &self.links {
            block(
                &mut out,
                "超链接",
                l.iter().map(|l| l.text()).collect(),
                "个",
            );
        }
        if self.conditional.is_some()
            && let Some(f) = &self.filter
        {
            out.push_str("\n  ");
            out.push_str(&f.line());
        }
        out
    }
}
