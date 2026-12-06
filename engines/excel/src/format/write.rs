//! 设格式的写入（`excel_format`）：在格子原来的样式上叠加、改列宽行高、冻结窗格。和 `edit::ooxml` 分开写：
//! 只动样式号、`<cols>`、行的属性和 `sheetView`，值和公式的 XML 一个字不碰。各部分（小元素树用 `crate::xml::tree`）：
//! `styles` 样式表（加条目、去重），`sheet` 一张表（格子、行、列、冻结）。

mod sheet;
mod styles;

use crate::addr::{Area, cell_name, col_name, parse_cell};
use crate::edit::EditResult;
use crate::format::{
    CellFormat, FormatRequest, MAX_CELLS, Target, argb, code_of, code_problem, parse_cols,
    parse_rows, span,
};
use crate::xml::attr;
use crate::{Cancel, Error, Open};
use quick_xml::Reader;
use quick_xml::events::Event;
use sheet::SheetDoc;
use std::collections::HashMap;
use std::io::{Read, Write};
use styles::StyleSheet;

pub(super) const SIDE_LEFT: u8 = 1;
pub(super) const SIDE_RIGHT: u8 = 2;
pub(super) const SIDE_TOP: u8 = 4;
pub(super) const SIDE_BOTTOM: u8 = 8;

const STYLES_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles";
const STYLES_CT: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml";

/// 内部的失败：拒绝原因（一句给模型看的话），或引擎错误（取消、太大、坏了）。
#[derive(Debug)]
pub(super) enum Fail {
    Reject(String),
    Engine(Error),
}

impl From<Error> for Fail {
    fn from(e: Error) -> Fail {
        Fail::Engine(e)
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
        let rgb = |v: &str| format!("#{}", &v[2..]);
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

struct Package {
    sheets: Vec<SheetRef>,
    /// 工作簿关系部件的路径和内容。
    rels_path: String,
    rels: String,
    /// 样式表的路径；`None` 是没有（要新建）。
    styles: Option<String>,
    workbook_dir: String,
}

fn resolve(base: &str, target: &str) -> String {
    let joined = match target.strip_prefix('/') {
        Some(abs) => abs.to_string(),
        None => format!("{base}{target}"),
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

/// 解压一个部件，按真解压出来的字节卡上限。
fn read_part(data: &[u8], name: &str, max: u64) -> crate::Result<Option<String>> {
    let damaged = Error::Damaged { part: "工作簿" };
    let too_large = || Error::TooLarge {
        limit_mb: max / (1024 * 1024),
    };
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|_| damaged.clone())?;
    let f = match zip.by_name(name) {
        Ok(file) => file,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(_) => return Err(damaged),
    };
    if f.size() > max {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    crate::xlsx::Limited {
        inner: f,
        left: max,
    }
    .read_to_end(&mut bytes)
    .map_err(|e| {
        if crate::xlsx::is_too_large(&e) {
            too_large()
        } else {
            damaged.clone()
        }
    })?;
    String::from_utf8(bytes).map(Some).map_err(|_| damaged)
}

/// 关系：(Id, Type, Target, 外部)。
fn rels_of(xml: &str) -> Vec<(String, String, String, bool)> {
    let mut out = vec![];
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) if e.local_name().as_ref() == "Relationship" => {
                if let (Some(id), Some(ty), Some(target)) =
                    (attr(&e, "Id"), attr(&e, "Type"), attr(&e, "Target"))
                {
                    let external = attr(&e, "TargetMode").as_deref() == Some("External");
                    out.push((id, ty, target, external));
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

impl Package {
    fn read(data: &[u8], max: u64) -> crate::Result<Package> {
        let damaged = || Error::Damaged { part: "工作簿" };
        let root = read_part(data, "_rels/.rels", max)?.unwrap_or_default();
        let wb_path = rels_of(&root)
            .into_iter()
            .find(|r| r.1.ends_with("/officeDocument") && !r.3)
            .map_or_else(|| "xl/workbook.xml".to_string(), |r| resolve("", &r.2));
        let workbook = read_part(data, &wb_path, max)?.ok_or_else(damaged)?;
        let (dir, file) = wb_path.rsplit_once('/').unwrap_or(("", &wb_path));
        let workbook_dir = if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        };
        let rels_path = format!("{workbook_dir}_rels/{file}.rels");
        let rels = read_part(data, &rels_path, max)?.unwrap_or_default();
        let links = rels_of(&rels);
        let mut sheets = vec![];
        let mut r = Reader::from_str(&workbook);
        loop {
            match r.read_event() {
                Ok(Event::Empty(e) | Event::Start(e)) if e.local_name().as_ref() == "sheet" => {
                    let (Some(name), Some(id)) = (attr(&e, "name"), attr(&e, "id")) else {
                        continue;
                    };
                    let link = links.iter().find(|l| l.0 == id && !l.3);
                    let worksheet = link.is_some_and(|l| l.1.ends_with("/worksheet"));
                    sheets.push(SheetRef {
                        name,
                        part: link.map(|l| resolve(&workbook_dir, &l.2)),
                        worksheet,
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
            .find(|l| l.1.ends_with("/styles") && !l.3)
            .map(|l| resolve(&workbook_dir, &l.2));
        Ok(Package {
            sheets,
            rels_path,
            rels,
            styles,
            workbook_dir,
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
            self.sheets
                .iter()
                .position(|s| s.name == want)
                .or_else(|| {
                    self.sheets
                        .iter()
                        .position(|s| s.name.to_lowercase() == want.to_lowercase())
                })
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
    let pkg = Package::read(bytes, max)?;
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
    if !report.rejected.is_empty() {
        return Ok(report);
    }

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
        let xml = read_part(bytes, &part, max)?.ok_or(Error::Damaged { part: "工作表" })?;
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

    // 4. 写。
    let styles_xml = match &pkg.styles {
        Some(p) => read_part(bytes, p, max)?,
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
        changed.insert(pkg.sheets[i].part.clone().expect("工作表"), doc.xml());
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

/// 写出：改过的部件重写，别的按原压缩字节复制；新建样式表时补上关系和内容类型。
fn write(
    data: &[u8],
    pkg: &Package,
    mut changed: HashMap<String, String>,
    new_styles: Option<&String>,
    cancel: Option<&Cancel>,
) -> crate::Result<Vec<u8>> {
    let damaged = || Error::Damaged { part: "工作簿" };
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|_| damaged())?;
    if let Some(path) = new_styles {
        let ids: Vec<String> = rels_of(&pkg.rels).into_iter().map(|r| r.0).collect();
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
        let types = read_part(data, "[Content_Types].xml", u64::MAX)?.ok_or_else(damaged)?;
        let over = format!(r#"<Override PartName="/{path}" ContentType="{STYLES_CT}"/>"#);
        let at = types.rfind("</").ok_or_else(damaged)?;
        changed.insert(
            "[Content_Types].xml".into(),
            format!("{}{over}{}", &types[..at], &types[at..]),
        );
    }
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let failed = |_| Error::Damaged { part: "新文件" };
    for i in 0..zip.len() {
        if let Some(c) = cancel {
            c.check()?;
        }
        let name = zip
            .name_for_index(i)
            .ok_or_else(damaged)?
            .map_err(|_| damaged())?
            .to_string();
        match changed.remove(&name) {
            Some(text) => {
                w.start_file(name, opts).map_err(failed)?;
                w.write_all(text.as_bytes())
                    .map_err(|_| Error::Damaged { part: "新文件" })?;
            }
            None => {
                let f = zip.by_index_raw(i).map_err(|_| damaged())?;
                w.raw_copy_file(f).map_err(failed)?;
            }
        }
    }
    // 新建的部件（样式表、原来没有的关系部件）
    let mut rest: Vec<_> = changed.into_iter().collect();
    rest.sort();
    for (name, text) in rest {
        w.start_file(name, opts).map_err(failed)?;
        w.write_all(text.as_bytes())
            .map_err(|_| Error::Damaged { part: "新文件" })?;
    }
    Ok(w.finish().map_err(failed)?.into_inner())
}

#[cfg(test)]
mod tests;
