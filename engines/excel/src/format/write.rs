//! 设格式的写入（`excel_format`）：在格子原来的样式上叠加、改列宽行高、冻结窗格。和 `edit::ooxml` 分开写：
//! 只动样式号、`<cols>`、行的属性和 `sheetView`，值和公式的 XML 一个字不碰。各部分（小元素树用 `crate::xml::tree`）：
//! `styles` 样式表（加条目、去重），`sheet` 一张表（格子、行、列、冻结）。

mod objects;
mod sheet;
mod styles;

use crate::addr::{Area, cell_name, col_name, parse_cell};
use crate::edit::{EditResult, Fail};
use crate::format::{
    CellFormat, FormatRequest, MAX_CELLS, Target, argb, code_of, code_problem, parse_cols,
    parse_rows, span,
};
use crate::pkg::{
    CONTENT_TYPES, NewPart, Package, Repack, damaged, dir_of, parse_rels, rels_of, repack,
};
use crate::xml::attr;
use crate::{Cancel, Error, Open};
use quick_xml::Reader;
use quick_xml::events::Event;
use sheet::SheetDoc;
use std::collections::HashMap;
use styles::StyleSheet;

pub(super) const SIDE_LEFT: u8 = 1;
pub(super) const SIDE_RIGHT: u8 = 2;
pub(super) const SIDE_TOP: u8 = 4;
pub(super) const SIDE_BOTTOM: u8 = 8;

const STYLES_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles";
const STYLES_CT: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml";

/// 透视表值字段的数字格式：格式码 → numFmtId，自定义的登记进样式表。交回 (每个码的编号, 改过的样式表 XML)；
/// 没有样式表却要登记自定义格式、样式表读不懂时交 `None`。
pub(crate) fn number_formats(
    styles: Option<&str>,
    codes: &[String],
) -> Option<(Vec<u32>, Option<String>)> {
    let mut sheet = StyleSheet::parse(styles.map(str::to_string)).ok()?;
    let ids = codes.iter().map(|c| sheet.number_format(c)).collect();
    match (sheet.added_formats(), styles) {
        (false, _) => Some((ids, None)),
        (true, Some(_)) => Some((ids, Some(sheet.xml()))),
        (true, None) => None,
    }
}

pub(super) fn check(cancel: Option<&Cancel>) -> Result<(), Fail> {
    match cancel {
        Some(c) if c.is_cancelled() => Err(Fail::Engine(Error::Cancelled)),
        _ => Ok(()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Border {
    All,
    Outline,
    Bottom,
    None,
}

/// 一处格子格式，已校验、换成文件里的写法（颜色 `FFRRGGBB`、格式码统一过）。
#[derive(Debug, Clone, Default)]
pub(super) struct Overlay {
    pub(super) fmt: Option<String>,
    pub(super) bold: Option<bool>,
    pub(super) italic: Option<bool>,
    pub(super) underline: Option<bool>,
    pub(super) size: Option<f64>,
    pub(super) color: Option<String>,
    pub(super) fill: Option<String>,
    pub(super) align: Option<String>,
    pub(super) valign: Option<String>,
    pub(super) wrap: Option<bool>,
    pub(super) border: Option<Border>,
}

impl Overlay {
    fn of(c: &CellFormat) -> Result<Overlay, String> {
        let fmt = match &c.number_format {
            Some(code) => {
                let code = code_of(code);
                if let Some(why) = code_problem(&code) {
                    return Err(why.into());
                }
                Some(code)
            }
            None => None,
        };
        if let Some(size) = c.font_size
            && !(size.is_finite() && (1.0..=409.0).contains(&size))
        {
            return Err("字号要在 1 到 409 之间".into());
        }
        let color = |v: &Option<String>, what: &str| -> Result<Option<String>, String> {
            v.as_deref()
                .map(|s| argb(s).ok_or_else(|| format!("{what}写 #RRGGBB（如 #FF0000）")))
                .transpose()
        };
        let pick = |v: &Option<String>, allowed: &[&str], what: &str| -> Result<_, String> {
            match v.as_deref().map(str::trim) {
                None => Ok(None),
                Some(x) if allowed.contains(&x) => Ok(Some(x.to_string())),
                Some(_) => Err(format!("{what}只能是 {}", allowed.join("、"))),
            }
        };
        let border =
            match pick(&c.border, &["all", "outline", "bottom", "none"], "border")?.as_deref() {
                Some("all") => Some(Border::All),
                Some("outline") => Some(Border::Outline),
                Some("bottom") => Some(Border::Bottom),
                Some("none") => Some(Border::None),
                _ => None,
            };
        let o = Overlay {
            fmt,
            bold: c.bold,
            italic: c.italic,
            underline: c.underline,
            size: c.font_size,
            color: color(&c.font_color, "font_color ")?,
            fill: color(&c.fill, "fill ")?,
            align: pick(&c.align, &["left", "center", "right"], "align ")?,
            valign: pick(&c.valign, &["top", "center", "bottom"], "valign ")?,
            wrap: c.wrap,
            border,
        };
        if o.describe().is_empty() {
            return Err("没有给要改的样子（number_format、bold、fill、border……至少一样）".into());
        }
        Ok(o)
    }

    pub(super) fn touches_font(&self) -> bool {
        self.bold.is_some()
            || self.italic.is_some()
            || self.underline.is_some()
            || self.size.is_some()
            || self.color.is_some()
    }

    /// 要不要动边框：`Some(true)` 先清空再画，`Some(false)` 在原来的边框上加线。
    pub(super) fn border_clears(&self) -> Option<bool> {
        self.border.map(|b| b == Border::None)
    }

    /// 这一格要画哪几条边。`area` 是有界范围（外框要用）。
    fn sides(&self, area: Option<&Area>, col: u32, row: u32) -> u8 {
        match (self.border, area) {
            (Some(Border::All), _) => SIDE_LEFT | SIDE_RIGHT | SIDE_TOP | SIDE_BOTTOM,
            (Some(Border::Bottom), _) => SIDE_BOTTOM,
            (Some(Border::Outline), Some(a)) => {
                let mut s = 0;
                if col == a.first_col {
                    s |= SIDE_LEFT;
                }
                if col == a.last_col {
                    s |= SIDE_RIGHT;
                }
                if row == a.first_row {
                    s |= SIDE_TOP;
                }
                if row == a.last_row {
                    s |= SIDE_BOTTOM;
                }
                s
            }
            _ => 0,
        }
    }

    fn describe(&self) -> String {
        let mut out: Vec<String> = vec![];
        if let Some(f) = &self.fmt {
            out.push(if f == "General" {
                "数字格式恢复常规".into()
            } else {
                format!("数字格式 {f}")
            });
        }
        let flag = |v: Option<bool>, on: &'static str, off: &'static str| {
            v.map(|b| if b { on } else { off })
        };
        out.extend(flag(self.bold, "加粗", "取消加粗").map(String::from));
        out.extend(flag(self.italic, "斜体", "取消斜体").map(String::from));
        out.extend(flag(self.underline, "下划线", "取消下划线").map(String::from));
        if let Some(s) = self.size {
            out.push(format!("字号 {s}"));
        }
        let rgb = |v: &str| format!("#{}", v.get(2..).unwrap_or(v));
        match self.color.as_deref() {
            Some("") => out.push("字色自动".into()),
            Some(c) => out.push(format!("字色 {}", rgb(c))),
            None => {}
        }
        match self.fill.as_deref() {
            Some("") => out.push("去掉底色".into()),
            Some(c) => out.push(format!("底色 {}", rgb(c))),
            None => {}
        }
        if let Some(a) = &self.align {
            out.push(
                match a.as_str() {
                    "left" => "左对齐",
                    "center" => "居中",
                    _ => "右对齐",
                }
                .into(),
            );
        }
        if let Some(v) = &self.valign {
            out.push(
                match v.as_str() {
                    "top" => "靠上",
                    "center" => "垂直居中",
                    _ => "靠下",
                }
                .into(),
            );
        }
        out.extend(flag(self.wrap, "自动换行", "取消换行").map(String::from));
        if let Some(b) = self.border {
            out.push(
                match b {
                    Border::All => "每格细线框",
                    Border::Outline => "外框",
                    Border::Bottom => "下边线",
                    Border::None => "去掉边框",
                }
                .into(),
            );
        }
        out.join("、")
    }
}

// ---------- 包 ----------

/// 工作簿里的一张表：名字、部件路径、是不是工作表。
struct SheetRef {
    name: String,
    part: Option<String>,
    worksheet: bool,
}

/// 要设格式的工作簿：包、表的清单、工作簿的关系、样式表在哪。
struct Workbook<'a> {
    parts: Package<'a>,
    sheets: Vec<SheetRef>,
    /// 工作簿关系部件的路径和内容。
    rels_path: String,
    rels: String,
    /// 样式表的路径；`None` 是没有（要新建）。
    styles: Option<String>,
    workbook_dir: String,
    workbook_path: String,
    date1904: bool,
}

impl<'a> Workbook<'a> {
    fn read(data: &'a [u8], max: u64) -> crate::Result<Workbook<'a>> {
        let parts = Package::open(data, max)?;
        let wb_path = parts.workbook_path()?;
        let workbook = parts.read(&wb_path)?.ok_or_else(damaged)?;
        let workbook_dir = dir_of(&wb_path).to_string();
        let rels_path = parts
            .actual(&rels_of(&wb_path))
            .unwrap_or_else(|| rels_of(&wb_path));
        let rels = parts.read(&rels_path)?.unwrap_or_default();
        let links = parts.parse_rels(&rels, &workbook_dir);
        let mut sheets = vec![];
        let mut date1904 = false;
        let mut r = Reader::from_str(&workbook);
        loop {
            match r.read_event() {
                Ok(Event::Empty(e) | Event::Start(e))
                    if e.local_name().as_ref() == "workbookPr" =>
                {
                    date1904 = matches!(attr(&e, "date1904").as_deref(), Some("1" | "true"));
                }
                Ok(Event::Empty(e) | Event::Start(e)) if e.local_name().as_ref() == "sheet" => {
                    let (Some(name), Some(id)) = (attr(&e, "name"), attr(&e, "id")) else {
                        continue;
                    };
                    let link = links.iter().find(|l| l.id == id && !l.external);
                    sheets.push(SheetRef {
                        name,
                        part: link.map(|l| l.target.clone()),
                        worksheet: link.is_some_and(|l| l.is("worksheet")),
                    });
                }
                Ok(Event::Eof) => break,
                Err(_) => return Err(damaged()),
                _ => {}
            }
        }
        if sheets.is_empty() {
            return Err(damaged());
        }
        let styles = links
            .iter()
            .find(|l| l.is("styles") && !l.external)
            .map(|l| l.target.clone());
        Ok(Workbook {
            parts,
            sheets,
            rels_path,
            rels,
            styles,
            workbook_dir,
            workbook_path: wb_path,
            date1904,
        })
    }

    /// 表名 → 第几张（照 excel_edit：只有一张工作表时可以不写，大小写不同也认）。
    fn sheet(&self, want: &str) -> Result<usize, String> {
        let names = || {
            self.sheets
                .iter()
                .filter(|s| s.worksheet)
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>()
                .join("、")
        };
        let want = want.trim();
        let i = if want.is_empty() {
            let mut work = self.sheets.iter().enumerate().filter(|(_, s)| s.worksheet);
            match (work.next(), work.next()) {
                (Some((i, _)), None) => i,
                _ => return Err(format!("sheet 写表名（有：{}）", names())),
            }
        } else {
            crate::book::pick_sheet(self.sheets.iter().map(|s| s.name.as_str()), want)
                .ok_or_else(|| format!("没有叫「{want}」的表（有：{}）", names()))?
        };
        if !self.sheets[i].worksheet || self.sheets[i].part.is_none() {
            return Err(format!(
                "「{}」是图表页或宏表，不能设格式",
                self.sheets[i].name
            ));
        }
        Ok(i)
    }
}

// ---------- 规划和写出 ----------

/// 一张表上要做的事（按请求的先后）。
#[derive(Default)]
struct Plan {
    /// (第几处, 点到哪, 样子)。
    cells: Vec<(usize, Target, Overlay)>,
    widths: Vec<(u32, u32, f64)>,
    heights: Vec<(u32, u32, f64)>,
    /// 冻结线右下的第一格；`None` 取消。
    freeze: Option<Option<(u32, u32)>>,
    /// 表上的对象：请求里第几处。
    merge: Vec<usize>,
    unmerge: Vec<usize>,
    conditional: Vec<usize>,
    validation: Vec<usize>,
    filter: Option<usize>,
}

impl Plan {
    fn objects(&self) -> bool {
        !(self.merge.is_empty()
            && self.unmerge.is_empty()
            && self.conditional.is_empty()
            && self.validation.is_empty()
            && self.filter.is_none())
    }
}

fn number(x: f64) -> String {
    let s = format!("{x}");
    s.strip_suffix(".0").map_or(s.clone(), String::from)
}

/// 有界范围碰到合并格就扩到整个合并格（照 Excel 选中的样子），扩到不再变。
fn expanded(mut a: Area, merged: &[Area]) -> Area {
    loop {
        let before = a;
        for m in merged {
            let overlaps = m.first_col <= a.last_col
                && m.last_col >= a.first_col
                && m.first_row <= a.last_row
                && m.last_row >= a.first_row;
            if overlaps {
                a.first_col = a.first_col.min(m.first_col);
                a.first_row = a.first_row.min(m.first_row);
                a.last_col = a.last_col.max(m.last_col);
                a.last_row = a.last_row.max(m.last_row);
            }
        }
        if a == before {
            return a;
        }
    }
}

pub(crate) fn format(
    bytes: &[u8],
    request: &FormatRequest,
    open: &Open<'_>,
) -> crate::Result<EditResult> {
    let cancel = open.cancel;
    let max = open.limits.max_part;
    let pkg = Workbook::read(bytes, max)?;
    let mut report = EditResult::default();
    let mut plans: HashMap<usize, Plan> = HashMap::new();
    let where_ = |i: usize| format!("表「{}」", pkg.sheets[i].name);

    // 1. 读请求：表名、范围、值都在这里校验。
    for (op, c) in request.cells.iter().enumerate() {
        let at = match pkg.sheet(&c.sheet) {
            Ok(i) => i,
            Err(e) => {
                report.rejected.push(e);
                continue;
            }
        };
        let Some(target) = Target::parse(&c.range) else {
            report.rejected.push(format!(
                "{}「{}」不是范围的写法（写 B3、B2:D20、B:D 或 3:5）",
                where_(at),
                c.range
            ));
            continue;
        };
        let overlay = match Overlay::of(c) {
            Ok(o) => o,
            Err(why) => {
                report
                    .rejected
                    .push(format!("{}{}：{why}", where_(at), target.label()));
                continue;
            }
        };
        if overlay.border == Some(Border::Outline) && !matches!(target, Target::Area(_)) {
            report.rejected.push(format!(
                "{}{}：外框只能用在有界范围（如 B2:D20），整列、整行请用 all 或 bottom",
                where_(at),
                target.label()
            ));
            continue;
        }
        if let Target::Rows(a, b) = target
            && u64::from(b - a + 1) > MAX_CELLS
        {
            report.rejected.push(format!(
                "{}{}：一次最多设 {MAX_CELLS} 行，请分几批",
                where_(at),
                target.label()
            ));
            continue;
        }
        plans
            .entry(at)
            .or_default()
            .cells
            .push((op, target, overlay));
    }
    for w in &request.columns {
        let at = match pkg.sheet(&w.sheet) {
            Ok(i) => i,
            Err(e) => {
                report.rejected.push(e);
                continue;
            }
        };
        let Some((a, b)) = parse_cols(&w.cols) else {
            report.rejected.push(format!(
                "{}「{}」不是列的写法（写 B 或 B:D）",
                where_(at),
                w.cols
            ));
            continue;
        };
        if !(w.width.is_finite() && (0.0..=255.0).contains(&w.width)) {
            report
                .rejected
                .push(format!("{}：列宽要在 0 到 255 之间", where_(at)));
            continue;
        }
        plans.entry(at).or_default().widths.push((a, b, w.width));
    }
    for h in &request.rows {
        let at = match pkg.sheet(&h.sheet) {
            Ok(i) => i,
            Err(e) => {
                report.rejected.push(e);
                continue;
            }
        };
        let Some((a, b)) = parse_rows(&h.rows) else {
            report.rejected.push(format!(
                "{}「{}」不是行号的写法（写 1 或 1:3）",
                where_(at),
                h.rows
            ));
            continue;
        };
        if !(h.height.is_finite() && (0.0..=409.0).contains(&h.height)) {
            report
                .rejected
                .push(format!("{}：行高要在 0 到 409 之间", where_(at)));
            continue;
        }
        if u64::from(b - a + 1) > MAX_CELLS {
            report.rejected.push(format!(
                "{}：一次最多改 {MAX_CELLS} 行的行高，请分几批",
                where_(at)
            ));
            continue;
        }
        plans.entry(at).or_default().heights.push((a, b, h.height));
    }
    for f in &request.freeze {
        let at = match pkg.sheet(&f.sheet) {
            Ok(i) => i,
            Err(e) => {
                report.rejected.push(e);
                continue;
            }
        };
        let cell = f.cell.trim();
        let pos = if cell.is_empty() {
            None
        } else {
            match parse_cell(cell) {
                Some((1, 1)) => None,
                Some(p) => Some(p),
                None => {
                    report.rejected.push(format!(
                        "{}「{cell}」不是格子的写法（写 B2 这样的，取消冻结写空字符串）",
                        where_(at)
                    ));
                    continue;
                }
            }
        };
        let plan = plans.entry(at).or_default();
        if plan.freeze.is_some() {
            report
                .rejected
                .push(format!("{} 冻结写了两次，只留一处", where_(at)));
            continue;
        }
        plan.freeze = Some(pos);
    }
    for (k, m) in request.merge.iter().enumerate() {
        match pkg.sheet(&m.sheet) {
            Ok(i) => plans.entry(i).or_default().merge.push(k),
            Err(e) => report.rejected.push(e),
        }
    }
    for (k, m) in request.unmerge.iter().enumerate() {
        match pkg.sheet(&m.sheet) {
            Ok(i) => plans.entry(i).or_default().unmerge.push(k),
            Err(e) => report.rejected.push(e),
        }
    }
    for (k, c) in request.conditional.iter().enumerate() {
        match pkg.sheet(&c.sheet) {
            Ok(i) => plans.entry(i).or_default().conditional.push(k),
            Err(e) => report.rejected.push(e),
        }
    }
    for (k, v) in request.validation.iter().enumerate() {
        match pkg.sheet(&v.sheet) {
            Ok(i) => plans.entry(i).or_default().validation.push(k),
            Err(e) => report.rejected.push(e),
        }
    }
    for (k, f) in request.filter.iter().enumerate() {
        match pkg.sheet(&f.sheet) {
            Ok(i) => {
                let plan = plans.entry(i).or_default();
                if plan.filter.is_some() {
                    report
                        .rejected
                        .push(format!("{}筛选写了两次（每张表一处），只留一处", where_(i)));
                } else {
                    plan.filter = Some(k);
                }
            }
            Err(e) => report.rejected.push(e),
        }
    }
    if !report.rejected.is_empty() {
        return Ok(report);
    }
    let styles_xml = match &pkg.styles {
        Some(p) => pkg.parts.read(p)?,
        None => None,
    };
    let mut styles = match StyleSheet::parse(styles_xml) {
        Ok(s) => s,
        Err(Fail::Reject(why)) => {
            report.rejected.push(why);
            return Ok(report);
        }
        Err(Fail::Engine(e)) => return Err(e),
    };
    // 合并、筛选要看格子里的值（存的值）、数组公式、表格对象、透视表：用读的一侧读原文件。
    let book = if plans
        .values()
        .any(|p| !p.merge.is_empty() || p.filter.is_some())
    {
        Some(crate::Book::open(bytes, open)?)
    } else {
        None
    };
    let mut tails: HashMap<usize, objects::TailPlan> = HashMap::new();
    let mut filters: HashMap<usize, objects::FilterOut> = HashMap::new();
    let mut object_preview: Vec<String> = vec![];

    // 2. 读要改的表：设了保护的拒绝；有界范围碰到合并格就扩；规模卡上限。
    let mut order: Vec<usize> = plans.keys().copied().collect();
    order.sort_unstable();
    let mut docs: Vec<(usize, SheetDoc)> = vec![];
    let mut budget = 0u64;
    for &i in &order {
        if let Some(c) = cancel {
            c.check()?;
        }
        let part = pkg.sheets[i].part.clone().expect("已查过是工作表");
        let xml = pkg
            .parts
            .read(&part)?
            .ok_or(Error::Damaged { part: "工作表" })?;
        let existing = if plans[&i].objects() {
            match objects::Existing::read(&xml) {
                Ok(x) => Some(x),
                Err(Fail::Reject(why)) => {
                    report.rejected.push(format!("{}{why}", where_(i)));
                    continue;
                }
                Err(Fail::Engine(e)) => return Err(e),
            }
        } else {
            None
        };
        let doc = match SheetDoc::parse(xml) {
            Ok(d) => d,
            Err(Fail::Reject(why)) => {
                report.rejected.push(format!("{}{why}", where_(i)));
                continue;
            }
            Err(Fail::Engine(e)) => return Err(e),
        };
        if doc.protected {
            report.rejected.push(format!(
                "{}设了保护，不能设格式（请用户先在 Excel 里取消保护）",
                where_(i)
            ));
            continue;
        }
        if let Some(ex) = &existing {
            let mut warnings = vec![];
            match plan_objects(
                request,
                &plans[&i],
                ex,
                &doc,
                book.as_ref(),
                &pkg.sheets[i].name,
                &mut styles,
                pkg.date1904,
                &where_(i),
                &mut object_preview,
                &mut warnings,
                &mut report.rejected,
            )? {
                Some((tail, filter)) => {
                    tails.insert(i, tail);
                    if let Some(f) = filter {
                        filters.insert(i, f);
                    }
                }
                None => continue,
            }
            report.warnings.extend(warnings);
        }
        let plan = plans.get_mut(&i).expect("有计划");
        for (_, target, _) in plan.cells.iter_mut() {
            if let Target::Area(a) = target {
                let big = expanded(*a, &doc.merged);
                if big != *a {
                    report
                        .warnings
                        .push(format!("{}{a} 碰到合并格，范围扩成 {big}", where_(i)));
                    *a = big;
                }
                budget += u64::from(a.last_col - a.first_col + 1)
                    * u64::from(a.last_row - a.first_row + 1);
            }
        }
        docs.push((i, doc));
    }
    if budget > MAX_CELLS {
        report.rejected.push(format!(
            "有界范围一共 {budget} 格，超过 {MAX_CELLS} 格；整列写 B:D、整行写 3:5，或分几批"
        ));
    }
    if !report.rejected.is_empty() {
        return Ok(report);
    }

    // 3. 预览（照请求的先后）。
    for (op, c) in request.cells.iter().enumerate() {
        let i = pkg.sheet(&c.sheet).expect("已查过");
        let (_, target, overlay) = plans[&i].cells.iter().find(|x| x.0 == op).expect("已规划");
        report.preview.push(format!(
            "{}{}：{}",
            where_(i),
            target.label(),
            overlay.describe()
        ));
    }
    for w in &request.columns {
        let i = pkg.sheet(&w.sheet).expect("已查过");
        let (a, b) = parse_cols(&w.cols).expect("已查过");
        report.preview.push(format!(
            "{}{} 列：列宽 {}",
            where_(i),
            span(a, b, col_name),
            number(w.width)
        ));
    }
    for h in &request.rows {
        let i = pkg.sheet(&h.sheet).expect("已查过");
        let (a, b) = parse_rows(&h.rows).expect("已查过");
        report.preview.push(format!(
            "{}{}：行高 {}",
            where_(i),
            Target::Rows(a, b).label(),
            number(h.height)
        ));
    }
    for f in &request.freeze {
        let i = pkg.sheet(&f.sheet).expect("已查过");
        let line = match plans[&i].freeze.flatten() {
            None => "取消冻结".to_string(),
            Some((c, r)) => {
                let mut parts = vec![];
                if r > 1 {
                    parts.push(if r == 2 {
                        "第 1 行".to_string()
                    } else {
                        format!("第 1–{} 行", r - 1)
                    });
                }
                if c > 1 {
                    parts.push(format!("{} 列", span(1, c - 1, col_name)));
                }
                format!("冻结{}（{}）", parts.join("和 "), cell_name(c, r))
            }
        };
        report.preview.push(format!("{}：{line}", where_(i)));
    }

    report.preview.extend(object_preview);

    // 4. 写。
    let mut changed: HashMap<String, String> = HashMap::new();
    let mut created = 0u64;
    for (i, mut doc) in docs {
        let plan = &plans[&i];
        let result = (|| -> Result<(), Fail> {
            for (op, target, overlay) in &plan.cells {
                check(cancel)?;
                match *target {
                    Target::Area(a) => doc.style_area(&mut styles, *op, overlay, a, cancel)?,
                    Target::Cols(a, b) => {
                        doc.style_cols(&mut styles, *op, overlay, a, b, &mut created, cancel)?
                    }
                    Target::Rows(a, b) => {
                        doc.style_rows(&mut styles, *op, overlay, a, b, &mut created, cancel)?
                    }
                }
            }
            for &(a, b, w) in &plan.widths {
                doc.set_width(a, b, w);
            }
            for &(a, b, h) in &plan.heights {
                check(cancel)?;
                doc.set_height(a, b, h);
            }
            if let Some(pos) = plan.freeze
                && doc.freeze(pos)
            {
                report
                    .warnings
                    .push(format!("{}原来的拆分窗格换成了冻结", where_(i)));
            }
            Ok(())
        })();
        match result {
            Ok(()) => {}
            Err(Fail::Reject(why)) => {
                report.rejected.push(format!("{}{why}", where_(i)));
                return Ok(report);
            }
            Err(Fail::Engine(e)) => return Err(e),
        }
        if let Some(f) = filters.get(&i) {
            for &r in &f.hide {
                doc.set_hidden(r, true);
            }
            for &r in &f.show {
                doc.set_hidden(r, false);
            }
        }
        let mut xml = doc.xml();
        if let Some(tail) = tails.get(&i) {
            xml = match objects::apply(&xml, tail) {
                Ok(x) => x,
                Err(Fail::Reject(why)) => {
                    report.rejected.push(format!("{}{why}", where_(i)));
                    return Ok(report);
                }
                Err(Fail::Engine(e)) => return Err(e),
            };
        }
        changed.insert(pkg.sheets[i].part.clone().expect("工作表"), xml);
    }
    if !filters.is_empty() {
        let mut names: Vec<(usize, Option<String>)> = filters
            .iter()
            .map(|(&i, f)| {
                (
                    i,
                    f.area
                        .map(|a| objects::database_ref(&pkg.sheets[i].name, &a)),
                )
            })
            .collect();
        names.sort_by_key(|n| n.0);
        let wb = pkg.parts.read(&pkg.workbook_path)?.ok_or_else(damaged)?;
        match objects::filter_names(&wb, &names) {
            Ok(x) if x != wb => {
                changed.insert(pkg.workbook_path.clone(), x);
            }
            Ok(_) => {}
            Err(Fail::Reject(why)) => {
                report.rejected.push(why);
                return Ok(report);
            }
            Err(Fail::Engine(e)) => return Err(e),
        }
    }
    if let Some(c) = cancel {
        c.check()?;
    }
    let styles_path = pkg
        .styles
        .clone()
        .unwrap_or_else(|| format!("{}styles.xml", pkg.workbook_dir));
    if styles.changed() {
        changed.insert(styles_path.clone(), styles.xml());
    }
    let new_styles = styles.created && pkg.styles.is_none();
    report.bytes = Some(write(
        bytes,
        &pkg,
        changed,
        new_styles.then_some(&styles_path),
        cancel,
    )?);
    Ok(report)
}

/// 一张表上的对象（合并、条件格式、数据验证、筛选）：校验、预览、算出表尾要换成什么。有拒绝的交 `None`
/// （原因进 `rejected`）。
#[allow(clippy::too_many_arguments)]
fn plan_objects(
    request: &FormatRequest,
    plan: &Plan,
    ex: &objects::Existing,
    doc: &SheetDoc,
    book: Option<&crate::Book>,
    name: &str,
    styles: &mut StyleSheet,
    date1904: bool,
    at: &str,
    preview: &mut Vec<String>,
    warnings: &mut Vec<String>,
    rejected: &mut Vec<String>,
) -> crate::Result<Option<(objects::TailPlan, Option<objects::FilterOut>)>> {
    let before = rejected.len();
    let mut tail = objects::TailPlan::default();
    let mut out_filter = None;
    let pfx = doc.prefix().to_string();
    // 合并、筛选要的格子和表格对象
    let loaded = match book {
        Some(b) if !plan.merge.is_empty() || plan.filter.is_some() => {
            let bi = b.index(name)?;
            let (tables, pivots) = b.objects(bi);
            let tables: Vec<(String, Area)> =
                tables.iter().map(|t| (t.name.clone(), t.area)).collect();
            let pivots: Vec<(String, Area)> =
                pivots.iter().map(|t| (t.name.clone(), t.area)).collect();
            Some((b.sheet_at(bi)?, tables, pivots))
        }
        _ => None,
    };
    if !plan.merge.is_empty() || !plan.unmerge.is_empty() {
        let mut merged = doc.merged.clone();
        for &k in &plan.unmerge {
            match objects::unmerge(&mut merged, &request.unmerge[k].range) {
                Ok((area, gone)) if gone.is_empty() => {
                    warnings.push(format!("{at}{area} 里没有合并格，不用拆"));
                }
                Ok((_, gone)) => {
                    let list: Vec<String> = gone.iter().map(Area::to_string).collect();
                    preview.push(format!("{at}拆开合并格 {}", list.join("、")));
                }
                Err(why) => rejected.push(format!("{at}{why}")),
            }
        }
        if let Some((sheet, tables, pivots)) = &loaded {
            let cells = objects::Cells {
                rows: sheet.rows.iter().map(|r| (r.row, r)).collect(),
                arrays: &sheet.arrays,
                tables: tables.clone(),
                pivots: pivots.clone(),
            };
            for &k in &plan.merge {
                match objects::merge(&mut merged, &request.merge[k].range, &cells) {
                    Ok(a) => preview.push(format!("{at}合并 {a}（只留左上角的值）")),
                    Err(why) => rejected.push(format!("{at}{why}")),
                }
            }
        }
        if merged != doc.merged {
            tail.merges = Some(merged);
        }
    }
    if !plan.conditional.is_empty() {
        let ops: Vec<&crate::format::Conditional> = plan
            .conditional
            .iter()
            .map(|&k| &request.conditional[k])
            .collect();
        if let Some(cf) = objects::conditional(&ops, ex, styles, &pfx, at, preview, rejected) {
            tail.cf = Some(cf);
        }
    }
    if !plan.validation.is_empty() {
        let ops: Vec<&crate::format::Validation> = plan
            .validation
            .iter()
            .map(|&k| &request.validation[k])
            .collect();
        if let Some(dv) =
            objects::validation(&ops, ex, &pfx, date1904, at, preview, warnings, rejected)
        {
            tail.dv = Some(dv);
        }
    }
    if let (Some(k), Some((sheet, tables, _))) = (plan.filter, &loaded) {
        let rows: HashMap<u32, &crate::Row> = sheet.rows.iter().map(|r| (r.row, r)).collect();
        match objects::filter(
            &request.filter[k],
            ex,
            &doc.hidden_rows(),
            &rows,
            tables,
            &pfx,
            date1904,
            at,
            preview,
            warnings,
        ) {
            Ok(Some(f)) => {
                tail.filter = Some(f.node.clone());
                tail.filter_mode = Some(f.mode);
                out_filter = Some(f);
            }
            Ok(None) => {}
            Err(why) => rejected.push(format!("{at}{why}")),
        }
    }
    if rejected.len() > before {
        return Ok(None);
    }
    Ok(Some((tail, out_filter)))
}

/// 写出：改过的部件重写，别的按原压缩字节复制；新建样式表时补上关系和内容类型。
fn write(
    data: &[u8],
    pkg: &Workbook<'_>,
    mut changed: HashMap<String, String>,
    new_styles: Option<&String>,
    cancel: Option<&Cancel>,
) -> crate::Result<Vec<u8>> {
    if let Some(path) = new_styles {
        let ids: Vec<String> = parse_rels(&pkg.rels, "")
            .into_iter()
            .map(|r| r.id)
            .collect();
        let id = (1..)
            .map(|n| format!("rId{n}"))
            .find(|id| !ids.contains(id))
            .expect("总有没用过的编号");
        let target = path
            .strip_prefix(&pkg.workbook_dir)
            .unwrap_or(path)
            .to_string();
        let rel = format!(r#"<Relationship Id="{id}" Type="{STYLES_TYPE}" Target="{target}"/>"#);
        let rels = match pkg.rels.rfind("</") {
            Some(at) if !pkg.rels.is_empty() => {
                format!("{}{rel}{}", &pkg.rels[..at], &pkg.rels[at..])
            }
            _ => format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rel}</Relationships>"#
            ),
        };
        changed.insert(pkg.rels_path.clone(), rels);
        let types = pkg.parts.content_types()?;
        let over = format!(r#"<Override PartName="/{path}" ContentType="{STYLES_CT}"/>"#);
        let at = types.rfind("</").ok_or_else(damaged)?;
        changed.insert(
            CONTENT_TYPES.into(),
            format!("{}{over}{}", &types[..at], &types[at..]),
        );
    }
    // 包里没有的是新建的部件（样式表、原来没有的关系部件），按名字排在最后。
    let mut job = Repack::default();
    let mut created: Vec<(String, String)> = vec![];
    for (name, text) in changed {
        if pkg.parts.has(&name) {
            job.replaced.insert(name, text);
        } else {
            created.push((name, text));
        }
    }
    created.sort();
    job.created = created
        .into_iter()
        .map(|(name, text)| (name, NewPart::Text(text)))
        .collect();
    repack(data, job, cancel)
}

#[cfg(test)]
mod tests;
