//! 图片的规划（拒绝、预览、提醒）和写出：先删、再替换、最后插入，编号都按改之前的。删走 `drawing::Batch::remove`
//! （组合的规矩同删图表）；替换只改那张图的 `a:blip`（新关系、新部件，去掉裁剪和原来的 SVG 扩展），`ratio` 时改锚点的
//! 高；插入写新锚点（像素大小 `oneCellAnchor`，列行数 `twoCellAnchor editAs="oneCell"`）。图片文件先过
//! `engine_image::office::prepare`：转格式、转正，SVG 交回 PNG 后备加矢量（两个部件、两条关系）。一批里同一个文件
//! 只处理一次、只放一份数据，同一个 drawing 里共用关系。
use super::model::{self, EMU, OnSheet, SVG_EXT};
use super::{AddImage, BIG_PX, COL_PX, ImageRequest, MAX_IMAGE, ROW_PX, ReplaceImage};
use crate::addr::{MAX_COL, MAX_ROW, cell_name, parse_cell};
use crate::cancel::check;
use crate::drawing::{Batch, Drawing, IMAGE_TYPE, Target, anchor_of, rel_ids_in};
use crate::edit::{EditResult, Item, Kind, Report};
use crate::pkg::{A_NS, NewPart, Package, REL_NS, SheetKind, damaged, rels_of};
use crate::xml::patch::El;
use crate::xml::{esc_attr, set_attr};
use crate::{Cancel, Error, Open, Result};
use engine_image::office::{OfficeLimits, prepare};
use engine_image::sniff::{self, Kind as Known};
use quick_xml::events::Event;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

type Plain<T> = std::result::Result<T, String>;

/// 1 磅 = 12700 EMU。
const PT: f64 = 12700.0;

/// SVG 的矢量在 `a:blip` 里的命名空间。
const ASVG_NS: &str = "http://schemas.microsoft.com/office/drawing/2016/SVG/main";

/// 处理好、能写进去的一个图片文件。
struct File {
    path: String,
    /// 原文件的格式（`JPEG`、`HEIC`、`SVG`……）。
    kind: &'static str,
    /// 位图：扩展名、内容类型、字节。原图是 SVG 时是给不认 SVG 的软件看的后备。
    ext: &'static str,
    mime: &'static str,
    bytes: Vec<u8>,
    /// 清洗过的矢量。
    svg: Option<Vec<u8>>,
    /// 按 96 DPI 显示的像素：转正后、没为上限缩过的；SVG 按它自己的宽高。
    w: u32,
    h: u32,
    /// 算比例用的宽高：SVG 用位图后备的（它自己的宽高可能只有几像素，取整后比例不准），别的同 `w`、`h`。
    ratio: (u32, u32),
    /// 转了什么、为什么没留矢量。
    note: Option<String>,
}

fn short(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

impl File {
    fn short(&self) -> &str {
        short(&self.path)
    }

    fn label(&self) -> String {
        format!("{} {}×{} 像素", self.kind, self.w, self.h)
    }
}

/// 请求里 `path` 的字节处理成能写进去的样子：读不了、太大、格式不认、坏了的都拒绝。
fn file(req: &ImageRequest, path: &str, cancel: &Cancel) -> Result<Plain<File>> {
    let bytes = match req.files.get(path) {
        Some(Ok(b)) => b.as_slice(),
        Some(Err(why)) if !why.trim().is_empty() => {
            return Ok(Err(format!("图片 {path} 读不了：{}", why.trim())));
        }
        _ => return Ok(Err(format!("图片 {path} 读不了：文件读不了。"))),
    };
    if bytes.len() as u64 > MAX_IMAGE {
        let mb = bytes.len() as f64 / (1024.0 * 1024.0);
        return Ok(Err(format!("图片 {path} 有 {mb:.1} MB，一张最大 20 MB")));
    }
    let known = sniff::recognize(bytes);
    if let Some(k @ (Known::Emf | Known::Wmf | Known::Wdp | Known::Pdf)) = known {
        return Ok(Err(format!(
            "图片 {path} 是 {}，插不了：请先转成 PNG 再插入",
            k.label()
        )));
    }
    // 像素数不另设上限（原来就没有）：20 MB 以内、方向正的 PNG、JPEG、GIF 原字节照插（只去掉拍摄位置）
    let limits = OfficeLimits {
        max_input_bytes: MAX_IMAGE,
        max_bytes: MAX_IMAGE as usize,
        max_pixels: u64::MAX,
        ..OfficeLimits::default()
    };
    let done = match prepare(bytes, path, &limits, cancel) {
        Ok(p) => p,
        Err(engine_image::Error::Cancelled) => return Err(Error::Cancelled),
        Err(engine_image::Error::NotImage) => {
            return Ok(Err(format!(
                "图片 {path} 不是能插的图片（PNG、JPEG、GIF、HEIC、AVIF、TIFF、WebP、BMP、SVG）"
            )));
        }
        Err(e @ engine_image::Error::TooLarge(_)) => {
            return Ok(Err(format!("图片 {path} 插不了：{e}。{}", e.hint())));
        }
        Err(e) => return Ok(Err(format!("图片 {path} 插不了：{e}"))),
    };
    let raster = (done.raster.width, done.raster.height);
    let ((w, h), ratio) = match known {
        // SVG（开头太长、压缩过的 `recognize` 认不出，`prepare` 认得）
        None | Some(Known::Image(sniff::Format::Svg)) => {
            let px = |inches: f64| (inches * 96.0).round().max(1.0) as u32;
            let (w, h) = done.natural_inches;
            ((px(w), px(h)), raster)
        }
        _ => {
            let size = sniff::probe(bytes)
                .ok()
                .and_then(|p| p.size())
                .unwrap_or(raster);
            (size, size)
        }
    };
    let notes = done.notes.concat();
    let name = short(path);
    Ok(Ok(File {
        path: path.to_string(),
        kind: known.map_or("SVG", Known::label),
        ext: done.raster.extension(),
        mime: done.raster.mime(),
        svg: done.svg.map(|s| s.into_bytes()),
        bytes: done.raster.bytes,
        w,
        h,
        ratio,
        note: (!notes.is_empty()).then(|| {
            let text = notes.trim_end_matches('。');
            if text.starts_with(name) {
                text.to_string()
            } else {
                format!("图片 {name}：{text}")
            }
        }),
    }))
}

/// 一批里处理过的文件：同一个只处理一次。
struct Files<'r> {
    req: &'r ImageRequest,
    cancel: Cancel,
    done: HashMap<String, Plain<Rc<File>>>,
}

impl Files<'_> {
    fn get(&mut self, path: &str) -> Result<Plain<Rc<File>>> {
        if let Some(f) = self.done.get(path) {
            return Ok(f.clone());
        }
        let f = file(self.req, path, &self.cancel)?.map(Rc::new);
        self.done.insert(path.to_string(), f.clone());
        Ok(f)
    }
}

/// `w:h` 约成小数字（约不小时写成 `1.33:1`）。
pub(super) fn ratio_text(w: i64, h: i64) -> String {
    fn gcd(a: i64, b: i64) -> i64 {
        if b == 0 { a } else { gcd(b, a % b) }
    }
    let g = gcd(w.abs(), h.abs()).max(1);
    let (a, b) = (w / g, h / g);
    if a <= 20 && b <= 20 {
        format!("{a}:{b}")
    } else {
        let r = format!("{:.2}", w as f64 / h as f64);
        format!("{}:1", r.trim_end_matches('0').trim_end_matches('.'))
    }
}

/// 两个比例差超过 1%。
fn differs(w1: i64, h1: i64, w2: i64, h2: i64) -> bool {
    let (a, b) = (w1 as f64 / h1 as f64, w2 as f64 / h2 as f64);
    ((a / b) - 1.0).abs() > 0.01
}

fn scaled(n: u32, num: u32, den: u32) -> u32 {
    ((f64::from(n) * f64::from(num) / f64::from(den)).round() as u32).max(1)
}

/// 一张新图。
struct NewPic {
    sheet: usize,
    file: Rc<File>,
    /// 左上角（列、行，从 0 数）。
    from: (u32, u32),
    /// 列行数的锚点的右下角（偏移 0）；像素大小的没有。
    to: Option<(u32, u32)>,
    /// 显示的像素（列行数的按一列 64、一行 20 估）。
    px: (u32, u32),
    name: String,
    alt: Option<String>,
}

/// `ratio` 时锚点怎么改。
enum Fix {
    /// `oneCellAnchor`、`absoluteAnchor` 的 `ext cy`。
    Ext(i64),
    /// `twoCellAnchor` 的 `to`（行、行内偏移）和新的高。
    To(u32, i64, i64),
}

struct Swap {
    sheet: usize,
    pic: usize,
    file: Rc<File>,
    fix: Option<Fix>,
}

struct Plan<'a> {
    all: Vec<OnSheet>,
    pkg: &'a Package<'a>,
}

impl Plan<'_> {
    fn names(&self, pick: impl Fn(&OnSheet) -> bool) -> String {
        self.all
            .iter()
            .filter(|s| pick(s))
            .map(|s| s.sheet.name.as_str())
            .collect::<Vec<_>>()
            .join("、")
    }

    fn by_name(&self, want: &str) -> Option<usize> {
        crate::book::pick_sheet(self.all.iter().map(|s| s.sheet.name.as_str()), want)
    }

    /// 插图的工作表。
    fn work_sheet(&self, want: &str) -> Plain<usize> {
        let want = want.trim();
        let is_work = |s: &OnSheet| s.sheet.kind == SheetKind::Work && s.sheet.part.is_some();
        let i = if want.is_empty() {
            let work: Vec<usize> = (0..self.all.len())
                .filter(|&i| is_work(&self.all[i]))
                .collect();
            match work.as_slice() {
                [one] => *one,
                _ => return Err(format!("sheet 写表名（有：{}）", self.names(is_work))),
            }
        } else {
            self.by_name(want)
                .ok_or_else(|| format!("没有叫「{want}」的表（有：{}）", self.names(|_| true)))?
        };
        let s = &self.all[i];
        if s.sheet.kind == SheetKind::Chart {
            return Err(format!("「{}」是图表页，不能插图片", s.sheet.name));
        }
        if !is_work(s) {
            return Err(format!("「{}」不是工作表，不能插图片", s.sheet.name));
        }
        Ok(i)
    }

    /// 有图片的表（换、删用）和图片的下标。
    fn pic_sheet(&self, want: &str, n: u32) -> Plain<(usize, usize)> {
        let want = want.trim();
        let with = |s: &OnSheet| !s.pics.is_empty();
        let i = if want.is_empty() {
            let list: Vec<usize> = (0..self.all.len())
                .filter(|&i| with(&self.all[i]))
                .collect();
            match list.as_slice() {
                [one] => *one,
                [] => return Err("这份表格里没有图片".into()),
                _ => {
                    return Err(format!(
                        "sheet 写图片所在的表（有图片的：{}）",
                        self.names(with)
                    ));
                }
            }
        } else {
            self.by_name(want)
                .ok_or_else(|| format!("没有叫「{want}」的表（有：{}）", self.names(|_| true)))?
        };
        let s = &self.all[i];
        let count = s.pics.len();
        if n == 0 || n as usize > count {
            return Err(if count == 0 {
                format!("表「{}」上没有图片", s.sheet.name)
            } else {
                format!(
                    "表「{}」只有 {count} 张图片，没有第 {n} 张（先用 excel_outline 列出编号）",
                    s.sheet.name
                )
            });
        }
        Ok((i, n as usize - 1))
    }

    /// 「图片 2「logo」」。
    fn label(&self, i: usize, n: usize) -> String {
        let name = &self.all[i].pics[n].name;
        if name.is_empty() {
            format!("图片 {}", n + 1)
        } else {
            format!("图片 {}「{name}」", n + 1)
        }
    }
}

/// 一张表的行高：`sheetFormatPr defaultRowHeight`（磅，没有 15）和每个 `row` 的 `ht`、`hidden`。
struct Rows {
    default: f64,
    set: HashMap<u32, f64>,
}

impl Rows {
    fn of(xml: &str) -> Rows {
        let mut rows = Rows {
            default: 15.0,
            set: HashMap::new(),
        };
        let mut r = quick_xml::Reader::from_str(xml);
        let attr = |e: &quick_xml::events::BytesStart, k: &str| {
            e.attributes()
                .flatten()
                .find(|a| a.key.local_name().as_ref() == k)
                .map(|a| a.value.to_string())
        };
        loop {
            match r.read_event() {
                Ok(Event::Start(e) | Event::Empty(e)) => match e.local_name().as_ref() {
                    "sheetFormatPr" => {
                        if let Some(h) = attr(&e, "defaultRowHeight").and_then(|v| v.parse().ok()) {
                            rows.default = h;
                        }
                    }
                    "row" => {
                        let Some(n) = attr(&e, "r").and_then(|v| v.parse::<u32>().ok()) else {
                            continue;
                        };
                        let hidden = matches!(attr(&e, "hidden").as_deref(), Some("1" | "true"));
                        let ht = attr(&e, "ht").and_then(|v| v.parse::<f64>().ok());
                        if hidden {
                            rows.set.insert(n - 1, 0.0);
                        } else if let Some(h) = ht {
                            rows.set.insert(n - 1, h);
                        }
                    }
                    _ => {}
                },
                Ok(Event::End(e)) if e.local_name().as_ref() == "sheetData" => break,
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
        rows
    }

    fn emu(&self, row: u32) -> i64 {
        (self.set.get(&row).copied().unwrap_or(self.default) * PT).round() as i64
    }

    /// 从 (`row`, `off`) 往下 `cy` EMU 落在哪：(行, 行内偏移)。藏着的行算 0 高。
    fn down(&self, row: u32, off: i64, cy: i64) -> (u32, i64) {
        let (mut r, mut left) = (row, off + cy);
        while r < MAX_ROW - 1 {
            let h = self.emu(r);
            if h > 0 && left < h {
                break;
            }
            left -= h;
            r += 1;
        }
        (r, left.max(0))
    }
}

fn num(e: &El, k: &str) -> Option<i64> {
    e.attr(k).and_then(|v| v.trim().parse::<i64>().ok())
}

pub(super) fn run(bytes: &[u8], open: &Open<'_>, req: &ImageRequest) -> Result<EditResult> {
    let cancel = open.cancel;
    let pkg = Package::open(bytes, open.limits.max_part)?.cached();
    let plan = Plan {
        all: model::read_all(&pkg, cancel)?,
        pkg: &pkg,
    };
    let mut files = Files {
        req,
        cancel: cancel.cloned().unwrap_or_default(),
        done: HashMap::new(),
    };
    let mut report = Report::default();
    // 请求里一项：位置是图片的编号（从 1 数）
    let item = |op: &str, k: usize, sheet: &str, n: u32| {
        Item::new(op, k, Kind::Image, sheet, n.to_string())
    };
    let mut touched: HashSet<(usize, usize)> = HashSet::new();
    let mut deletes: Vec<(usize, usize)> = vec![];
    let mut swaps: Vec<Swap> = vec![];
    let mut adds: Vec<NewPic> = vec![];
    let protected = |i: usize| -> Result<Option<String>> {
        let on = &plan.all[i];
        Ok(crate::chart::protected(plan.pkg, &on.sheet)?
            .then(|| format!("表「{}」设了保护，不能改图片", on.sheet.name)))
    };
    let mut twice = |i: usize, n: usize, it: &Item, report: &mut Report| {
        if touched.insert((i, n)) {
            return false;
        }
        report.reject(
            it.clone(),
            format!(
                "表「{}」{}在一批里出现了两次",
                plan.all[i].sheet.name,
                plan.label(i, n)
            ),
        );
        true
    };

    for (k, e) in req.delete.iter().enumerate() {
        check(cancel)?;
        let (i, n) = match plan.pic_sheet(&e.sheet, e.image) {
            Ok(x) => x,
            Err(why) => {
                report.reject(item("delete", k, &e.sheet, e.image), why);
                continue;
            }
        };
        let it = item("delete", k, &plan.all[i].sheet.name, e.image);
        if let Some(why) = protected(i)? {
            report.reject(it, why);
            continue;
        }
        if twice(i, n, &it, &mut report) {
            continue;
        }
        let p = &plan.all[i].pics[n];
        report.done(
            it,
            format!(
                "表「{}」删{}{}",
                plan.all[i].sheet.name,
                plan.label(i, n),
                if p.grouped { "（在组合里）" } else { "" }
            ),
        );
        deletes.push((i, n));
    }

    // 同一个文件用几次，转了什么只说一遍
    let mut said: HashSet<String> = HashSet::new();
    for (k, r) in req.replace.iter().enumerate() {
        check(cancel)?;
        let (i, n) = match plan.pic_sheet(&r.sheet, r.image) {
            Ok(x) => x,
            Err(why) => {
                report.reject(item("replace", k, &r.sheet, r.image), why);
                continue;
            }
        };
        let it = item("replace", k, &plan.all[i].sheet.name, r.image);
        if let Some(why) = protected(i)? {
            report.reject(it, why);
            continue;
        }
        if twice(i, n, &it, &mut report) {
            continue;
        }
        match plan_swap(&plan, i, n, r, &mut files)? {
            Ok((s, line, warnings)) => {
                report.done(it, line);
                for w in warnings {
                    if said.insert(w.clone()) {
                        report.warn("replace", k, w);
                    }
                }
                swaps.push(s);
            }
            Err(why) => report.reject(it, why),
        }
    }

    let mut names: HashMap<usize, HashSet<String>> = HashMap::new();
    for (k, a) in req.add.iter().enumerate() {
        check(cancel)?;
        let i = match plan.work_sheet(&a.sheet) {
            Ok(i) => i,
            Err(why) => {
                report.reject(Item::new("add", k, Kind::Image, &a.sheet, ""), why);
                continue;
            }
        };
        // 新图会拿到的编号：这张表上删完剩下的，加上这一批前面新建的
        let gone = deletes.iter().filter(|d| d.0 == i).count();
        let before = adds.iter().filter(|x| x.sheet == i).count();
        let it = item(
            "add",
            k,
            &plan.all[i].sheet.name,
            (plan.all[i].pics.len() - gone + before + 1) as u32,
        );
        if let Some(why) = protected(i)? {
            report.reject(it, why);
            continue;
        }
        let taken = names.entry(i).or_insert_with(|| {
            let mut all = vec![];
            if let Some(d) = &plan.all[i].drawing {
                d.root.all("cNvPr", &mut all);
            }
            all.iter()
                .filter_map(|e| e.attr("name").map(String::from))
                .collect()
        });
        match plan_add(&plan, i, a, &mut files, taken)? {
            Ok((p, line, warnings)) => {
                taken.insert(p.name.clone());
                report.done(it, line);
                for w in warnings {
                    if said.insert(w.clone()) {
                        report.warn("add", k, w);
                    }
                }
                adds.push(p);
            }
            Err(why) => report.reject(it, why),
        }
    }
    // 照请求的先后（清单里是 add、replace、delete）
    report.order(&["add", "replace", "delete"]);
    if report.is_rejected() {
        return Ok(report.into_result());
    }
    for w in shared_warnings(&plan, &deletes, &swaps) {
        report.warn_all(w);
    }
    match write(&plan, bytes, &adds, &swaps, &deletes, cancel)? {
        Ok(out) => report.bytes = Some(out),
        Err(why) => report.reject_all(why),
    }
    Ok(report.into_result())
}

/// 删、换的图和别的图共用图片数据时说一声。
fn shared_warnings(plan: &Plan<'_>, deletes: &[(usize, usize)], swaps: &[Swap]) -> Vec<String> {
    let changed: HashSet<(usize, usize)> = deletes
        .iter()
        .copied()
        .chain(swaps.iter().map(|s| (s.sheet, s.pic)))
        .collect();
    let users = |i: usize, n: usize| -> Vec<(usize, usize)> {
        let Some(part) = plan.all[i].pics[n].part.as_deref() else {
            return vec![];
        };
        plan.all
            .iter()
            .enumerate()
            .flat_map(|(j, s)| (0..s.pics.len()).map(move |m| (j, m)))
            .filter(|&(j, m)| {
                (j, m) != (i, n)
                    && !changed.contains(&(j, m))
                    && plan.all[j].pics[m]
                        .part
                        .as_deref()
                        .is_some_and(|p| p.eq_ignore_ascii_case(part))
            })
            .collect()
    };
    let name = |i: usize, j: usize, m: usize| {
        if i == j {
            format!("图片 {}", m + 1)
        } else {
            format!("表「{}」图片 {}", plan.all[j].sheet.name, m + 1)
        }
    };
    let mut out = vec![];
    for &(i, n) in deletes {
        if let Some(&(j, m)) = users(i, n).first() {
            out.push(format!(
                "表「{}」图片 {} 的图片数据还给{} 用着，留着",
                plan.all[i].sheet.name,
                n + 1,
                name(i, j, m)
            ));
        }
    }
    for s in swaps {
        if let Some(&(j, m)) = users(s.sheet, s.pic).first() {
            out.push(format!(
                "表「{}」图片 {} 和{} 共用图片数据：只换了图片 {}，{} 还是原来的图",
                plan.all[s.sheet].sheet.name,
                s.pic + 1,
                name(s.sheet, j, m),
                s.pic + 1,
                name(s.sheet, j, m)
            ));
        }
    }
    out
}

type Planned<T> = Plain<(T, String, Vec<String>)>;

fn plan_swap(
    plan: &Plan<'_>,
    i: usize,
    n: usize,
    r: &ReplaceImage,
    files: &mut Files<'_>,
) -> Result<Planned<Swap>> {
    let on = &plan.all[i];
    let sheet = &on.sheet.name;
    let label = plan.label(i, n);
    let p = &on.pics[n];
    if p.embed.is_none() {
        return Ok(Err(if p.link.is_some() {
            format!("表「{sheet}」{label}链接到外部文件（不在文件里），只能删、不能替换")
        } else {
            format!("表「{sheet}」{label}没有图片数据，不能替换")
        }));
    }
    let ratio = match r.fit.as_deref().map(str::trim) {
        None | Some("" | "box") => false,
        Some("ratio") => true,
        Some(other) => return Ok(Err(format!("fit 只能写 box 或 ratio（写的是「{other}」）"))),
    };
    let f = match files.get(&r.path)? {
        Ok(f) => f,
        Err(why) => return Ok(Err(why)),
    };
    let d = on.drawing.as_ref().ok_or_else(damaged)?;
    let el = d.at(p.obj, &p.path).ok_or_else(damaged)?;
    let mut warnings: Vec<String> = f.note.iter().cloned().collect();
    let head = format!("表「{sheet}」{label}换成 {}（{}）", f.short(), f.label());
    if el.path(&["blipFill", "srcRect"]).is_some_and(|s| {
        ["l", "t", "r", "b"]
            .iter()
            .any(|k| num(s, k).is_some_and(|v| v != 0))
    }) {
        warnings.push(format!("表「{sheet}」{label}原来的裁剪去掉了（新图不裁）"));
    }
    if p.svg && f.svg.is_none() {
        warnings.push(format!(
            "表「{sheet}」{label}原来带的 SVG 去掉了，换成的图只有 {}",
            f.ext.to_uppercase()
        ));
    }
    let (w, h) = (i64::from(f.ratio.0), i64::from(f.ratio.1));
    if !ratio {
        if let Some((cx, cy)) = model::shown(d, p)
            && cx > 0
            && cy > 0
            && differs(w, h, cx, cy)
        {
            warnings.push(format!(
                "表「{sheet}」{label}新图比例 {}、框 {}，被拉伸：要按新图比例写 fit=ratio",
                ratio_text(w, h),
                ratio_text(cx, cy)
            ));
        }
        let swap = Swap {
            sheet: i,
            pic: n,
            file: f,
            fix: None,
        };
        return Ok(Ok((swap, format!("{head}，位置和框不变"), warnings)));
    }
    if p.grouped {
        return Ok(Err(format!(
            "表「{sheet}」{label}在组合里，按新图比例改大小会挪动组合：用 fit=box"
        )));
    }
    let obj = &d.objs[p.obj];
    let anchor = anchor_of(&d.root.children[p.obj]).ok_or_else(damaged)?;
    let (cx, fix) = match anchor.local() {
        "oneCellAnchor" | "absoluteAnchor" => {
            let Some(cx) = anchor.child("ext").and_then(|e| num(e, "cx")) else {
                return Ok(Err(format!(
                    "表「{sheet}」{label}的锚点没写大小，不能按比例算：用 fit=box"
                )));
            };
            let cy = ((cx * h) as f64 / w as f64).round().max(1.0) as i64;
            (cx, Fix::Ext(cy))
        }
        "twoCellAnchor" => {
            let cx = el.path(&["spPr", "xfrm", "ext"]).and_then(|e| num(e, "cx"));
            let (Some(cx), Some(from), Some(_)) = (cx.filter(|&c| c > 0), obj.from, obj.to) else {
                return Ok(Err(format!(
                    "表「{sheet}」{label}没存宽，不能按新图比例算：用 fit=box"
                )));
            };
            let cy = ((cx * h) as f64 / w as f64).round().max(1.0) as i64;
            let part = on.sheet.part.as_deref().ok_or_else(damaged)?;
            let xml = plan.pkg.read(part)?.ok_or_else(damaged)?;
            let (row, off) = Rows::of(&xml).down(from.row, from.row_off, cy);
            (cx, Fix::To(row, off, cy))
        }
        _ => return Ok(Err(format!("表「{sheet}」{label}的锚点认不出：用 fit=box"))),
    };
    let cy = match fix {
        Fix::Ext(cy) | Fix::To(_, _, cy) => cy,
    };
    let px = |e: i64| (e + EMU / 2) / EMU;
    let line = format!(
        "{head}，按新图比例：宽不变，显示 {}×{} 像素",
        px(cx),
        px(cy)
    );
    let swap = Swap {
        sheet: i,
        pic: n,
        file: f,
        fix: Some(fix),
    };
    Ok(Ok((swap, line, warnings)))
}

fn plan_add(
    plan: &Plan<'_>,
    i: usize,
    a: &AddImage,
    files: &mut Files<'_>,
    taken: &HashSet<String>,
) -> Result<Planned<NewPic>> {
    // 位置、大小先查，都对了才处理图片
    let at = match placed(&plan.all[i].sheet.name, a) {
        Ok(at) => at,
        Err(why) => return Ok(Err(why)),
    };
    Ok(files
        .get(&a.path)?
        .map(|f| add_planned(plan, i, a, f, taken, at)))
}

/// 左上角的格子（从 1 数）。
fn placed(sheet: &str, a: &AddImage) -> Plain<(u32, u32)> {
    let (c, r) =
        parse_cell(&a.at).ok_or_else(|| format!("at 要写一个格子，如 G2（写的是「{}」）", a.at))?;
    let (c0, r0) = (c - 1, r - 1);
    if a.size.is_some() && (a.width.is_some() || a.height.is_some()) {
        return Err(format!(
            "表「{sheet}」插图片：size 和 width、height 只能写一种"
        ));
    }
    if a.width == Some(0) || a.height == Some(0) {
        return Err("width、height 至少是 1".into());
    }
    if let Some(s) = a.size {
        if s.cols == 0 || s.rows == 0 {
            return Err("size 的 cols、rows 至少是 1".into());
        }
        if c0 + s.cols >= MAX_COL || r0 + s.rows >= MAX_ROW {
            return Err(format!(
                "表「{sheet}」插图片：从 {} 起 {} 列 × {} 行超出了表的边",
                cell_name(c, r),
                s.cols,
                s.rows
            ));
        }
    }
    Ok((c, r))
}

fn add_planned(
    plan: &Plan<'_>,
    i: usize,
    a: &AddImage,
    f: Rc<File>,
    taken: &HashSet<String>,
    (c, r): (u32, u32),
) -> (NewPic, String, Vec<String>) {
    let sheet = &plan.all[i].sheet.name;
    let (c0, r0) = (c - 1, r - 1);
    let (rw, rh) = f.ratio;
    let name = match a.name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(n) => n.to_string(),
        None => (1..)
            .map(|k| format!("图片 {k}"))
            .find(|n| !taken.contains(n))
            .unwrap(),
    };
    let alt = a
        .alt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let head = format!("表「{sheet}」插入图片「{name}」：{}", f.label());
    let mut warnings: Vec<String> = f.note.iter().cloned().collect();
    let (to, px, line) = match a.size {
        Some(s) => {
            let end = cell_name(c0 + s.cols, r0 + s.rows);
            (
                Some((c0 + s.cols, r0 + s.rows)),
                (s.cols * COL_PX, s.rows * ROW_PX),
                format!(
                    "{head}，占 {}:{end}（{} 列 × {} 行）",
                    cell_name(c, r),
                    s.cols,
                    s.rows
                ),
            )
        }
        None => {
            let (w, h) = match (a.width, a.height) {
                (Some(w), Some(h)) => {
                    if differs(i64::from(w), i64::from(h), i64::from(rw), i64::from(rh)) {
                        warnings.push(format!(
                            "表「{sheet}」图片「{name}」被拉伸（原图 {}，显示 {}）",
                            ratio_text(i64::from(rw), i64::from(rh)),
                            ratio_text(i64::from(w), i64::from(h))
                        ));
                    }
                    (w, h)
                }
                (Some(w), None) => (w, scaled(w, rh, rw)),
                (None, Some(h)) => (scaled(h, rw, rh), h),
                (None, None) => (f.w, f.h),
            };
            (
                None,
                (w, h),
                format!("{head}，从 {} 起，显示 {w}×{h} 像素", cell_name(c, r)),
            )
        }
    };
    if px.0 > BIG_PX || px.1 > BIG_PX {
        warnings.push(format!(
            "表「{sheet}」图片「{name}」很大（显示 {}×{} 像素）：要小一点写 width",
            px.0, px.1
        ));
    }
    let new = NewPic {
        sheet: i,
        file: f,
        from: (c0, r0),
        to,
        px,
        name,
        alt,
    };
    (new, line, warnings)
}

/// 一批里的图片数据和关系：同一个文件一份部件，同一张表的 drawing 里一份关系。
#[derive(Default)]
struct Media {
    /// 文件 → 位图、矢量的部件。
    parts: HashMap<String, (String, Option<String>)>,
    targets: BTreeMap<usize, Target>,
    rids: HashMap<(usize, String), Rids>,
}

/// 一张图的关系号：位图的、矢量的。
#[derive(Clone)]
struct Rids {
    raster: String,
    svg: Option<String>,
}

impl Media {
    fn rids(&mut self, b: &mut Batch, plan: &Plan<'_>, i: usize, f: &File) -> Rids {
        let pkg = plan.pkg;
        let (raster, svg) = self
            .parts
            .entry(f.path.clone())
            .or_insert_with(|| {
                let mut put = |ext: &str, mime: &str, bytes: &[u8]| {
                    let part = b.new_part(pkg, "xl/media/image", &format!(".{ext}"));
                    b.created
                        .push((part.clone(), NewPart::Bytes(bytes.to_vec())));
                    b.defaults.push((ext.to_string(), mime.to_string()));
                    part
                };
                (
                    put(f.ext, f.mime, &f.bytes),
                    f.svg.as_ref().map(|s| put("svg", "image/svg+xml", s)),
                )
            })
            .clone();
        let t = self
            .targets
            .entry(i)
            .or_insert_with(|| b.target(pkg, plan.all[i].drawing.as_ref()));
        self.rids
            .entry((i, f.path.clone()))
            .or_insert_with(|| Rids {
                raster: b.link(t, IMAGE_TYPE, &raster),
                svg: svg.map(|s| b.link(t, IMAGE_TYPE, &s)),
            })
            .clone()
    }
}

/// `a:blip` 里指着矢量的那个 `a:ext`（照 Office 自己的写法），`ap` 是 `a:` 的前缀。
fn svg_ext(ap: &str, rid: &str) -> String {
    format!(
        "<{ap}ext uri=\"{SVG_EXT}\"><asvg:svgBlip xmlns:asvg=\"{ASVG_NS}\" xmlns:r=\"{REL_NS}\" r:embed=\"{}\"/></{ap}ext>",
        esc_attr(rid)
    )
}

/// 开始标签的那一段（空元素是整个）。
fn tag_end(e: &El) -> usize {
    if e.empty { e.end } else { e.inner }
}

fn is_svg(e: &El) -> bool {
    e.attr("uri") == Some(SVG_EXT) || e.child("svgBlip").is_some()
}

/// `a:blip` 里替换时去掉的东西：SVG 的 `a:ext`；`extLst` 里只剩它们时整个 `extLst`。
fn svg_cuts(blip: &El) -> Vec<&El> {
    let Some(list) = blip.child("extLst") else {
        return vec![];
    };
    let svg: Vec<&El> = list.kids("ext").filter(|e| is_svg(e)).collect();
    if !svg.is_empty() && svg.len() == list.children.len() {
        vec![list]
    } else {
        svg
    }
}

fn set_cy(b: &mut Batch, d: &Drawing, e: &El, cy: i64) {
    let tag = set_attr(e.tag(&d.xml), "cy", Some(&cy.to_string()));
    b.patches(d).put(e.start, tag_end(e), tag);
}

fn set_text(b: &mut Batch, d: &Drawing, e: &El, v: &str) {
    if e.empty {
        b.patches(d)
            .put(e.start, e.end, format!("<{0}>{v}</{0}>", e.name));
    } else {
        b.patches(d).put(e.inner, e.inner_end, v);
    }
}

/// 换一张图：`a:blip` 的 `r:embed` 换成新位图的，去掉原来的 SVG 扩展和裁剪，新图有矢量的写上新的扩展；`ratio` 时改
/// 锚点的高。
fn swap(b: &mut Batch, d: &Drawing, on: &OnSheet, s: &Swap, rids: &Rids) -> Plain<()> {
    let bad = || "drawing 认不出，不能换图".to_string();
    let p = &on.pics[s.pic];
    let el = d.at(p.obj, &p.path).ok_or_else(bad)?;
    let fill = el.child("blipFill").ok_or_else(bad)?;
    let blip = fill.child("blip").ok_or_else(bad)?;
    let key = blip
        .attrs
        .iter()
        .map(|(k, _)| k)
        .find(|k| !k.starts_with("xmlns") && k.rsplit(':').next() == Some("embed"))
        .ok_or_else(bad)?
        .clone();
    let mut tag = set_attr(blip.tag(&d.xml), &key, Some(&rids.raster));
    let ap = blip.prefix();
    let new = rids.svg.as_ref().map(|rid| svg_ext(ap, rid));
    let whole = new
        .as_ref()
        .map(|x| format!("<{ap}extLst>{x}</{ap}extLst>"));
    let cuts = svg_cuts(blip);
    let list = blip.child("extLst");
    if let (true, Some(whole)) = (blip.empty, &whole) {
        let open = tag.trim_end_matches("/>").trim_end().to_string();
        tag = format!("{open}>{whole}</{}>", blip.name);
    }
    b.patches(d).put(blip.start, tag_end(blip), tag);
    // `extLst` 整个去掉的（只有 SVG）、空着的，换成新的整个；还有别的扩展的接在它里面最后
    let replaced = list.filter(|l| l.empty || cuts.iter().any(|c| c.start == l.start));
    match (replaced, list) {
        (Some(l), _) => {
            b.patches(d)
                .put(l.start, l.end, whole.clone().unwrap_or_default());
        }
        (None, Some(l)) => {
            for e in &cuts {
                b.patches(d).put(e.start, e.end, "");
            }
            if let Some(x) = &new {
                b.patches(d).put(l.inner_end, l.inner_end, x.clone());
            }
        }
        (None, None) => {
            if let (false, Some(whole)) = (blip.empty, &whole) {
                b.patches(d)
                    .put(blip.inner_end, blip.inner_end, whole.clone());
            }
        }
    }
    if let Some(src) = fill.child("srcRect") {
        b.patches(d).put(src.start, src.end, "");
    }
    let Some(fix) = &s.fix else { return Ok(()) };
    let anchor = anchor_of(&d.root.children[p.obj]).ok_or_else(bad)?;
    let cy = match *fix {
        Fix::Ext(cy) => {
            let ext = anchor.child("ext").ok_or_else(bad)?;
            set_cy(b, d, ext, cy);
            cy
        }
        Fix::To(row, off, cy) => {
            let to = anchor.child("to").ok_or_else(bad)?;
            set_text(b, d, to.child("row").ok_or_else(bad)?, &row.to_string());
            set_text(b, d, to.child("rowOff").ok_or_else(bad)?, &off.to_string());
            cy
        }
    };
    if let Some(ext) = el.path(&["spPr", "xfrm", "ext"]) {
        set_cy(b, d, ext, cy);
    }
    Ok(())
}

/// 换过图的 drawing 里不再有人用的关系（原来的图片数据、SVG）去掉，指着的部件进待删的队列。
fn drop_unused(b: &mut Batch, d: &Drawing, on: &OnSheet, swaps: &[&Swap]) {
    let ids: HashSet<&str> = d.rels.iter().map(|r| r.id.as_str()).collect();
    let mut skip: HashSet<usize> = b
        .gone
        .get(&d.part)
        .map(|v| v.iter().copied().collect())
        .unwrap_or_default();
    let (mut kept, mut was) = (HashSet::new(), HashSet::new());
    for s in swaps {
        let p = &on.pics[s.pic];
        let Some(blip) = d
            .at(p.obj, &p.path)
            .and_then(|e| e.path(&["blipFill", "blip"]))
        else {
            continue;
        };
        skip.insert(blip.start);
        rel_ids_in(blip, &ids, &HashSet::new(), &mut was);
        // 留下的：`a:blip` 上别的关系属性（`r:link`），没去掉的子元素。
        for (k, v) in &blip.attrs {
            if k.contains(':')
                && !k.starts_with("xmlns")
                && k.rsplit(':').next() != Some("embed")
                && ids.contains(v.as_str())
            {
                kept.insert(v.clone());
            }
        }
        let cut: HashSet<usize> = svg_cuts(blip).iter().map(|e| e.start).collect();
        for c in &blip.children {
            rel_ids_in(c, &ids, &cut, &mut kept);
        }
    }
    rel_ids_in(&d.root, &ids, &skip, &mut kept);
    for r in d
        .rels
        .iter()
        .filter(|r| was.contains(&r.id) && !kept.contains(&r.id))
    {
        b.rels
            .entry(rels_of(&d.part))
            .or_default()
            .remove
            .push(r.id.clone());
        if !r.external {
            b.dropped.push(r.target.clone());
        }
    }
}

/// 新图的锚点。
fn anchor_xml(xp: &str, p: &NewPic, id: u32, rids: &Rids) -> String {
    let pos = |tag: &str, (c, r): (u32, u32)| {
        format!(
            "<{xp}{tag}><{xp}col>{c}</{xp}col><{xp}colOff>0</{xp}colOff><{xp}row>{r}</{xp}row><{xp}rowOff>0</{xp}rowOff></{xp}{tag}>"
        )
    };
    let (cx, cy) = (i64::from(p.px.0) * EMU, i64::from(p.px.1) * EMU);
    let descr = p
        .alt
        .as_deref()
        .map_or(String::new(), |a| format!(" descr=\"{}\"", esc_attr(a)));
    let vector = rids.svg.as_ref().map_or("/>".to_string(), |rid| {
        format!("><a:extLst>{}</a:extLst></a:blip>", svg_ext("a:", rid))
    });
    let pic = format!(
        "<{xp}pic><{xp}nvPicPr><{xp}cNvPr id=\"{id}\" name=\"{}\"{descr}/><{xp}cNvPicPr><a:picLocks noChangeAspect=\"1\"/></{xp}cNvPicPr></{xp}nvPicPr><{xp}blipFill><a:blip xmlns:r=\"{REL_NS}\" r:embed=\"{}\"{vector}<a:stretch><a:fillRect/></a:stretch></{xp}blipFill><{xp}spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></{xp}spPr></{xp}pic><{xp}clientData/>",
        esc_attr(&p.name),
        esc_attr(&rids.raster)
    );
    match p.to {
        Some(to) => format!(
            "<{xp}twoCellAnchor editAs=\"oneCell\" xmlns:a=\"{A_NS}\">{}{}{pic}</{xp}twoCellAnchor>",
            pos("from", p.from),
            pos("to", to)
        ),
        None => format!(
            "<{xp}oneCellAnchor xmlns:a=\"{A_NS}\">{}<{xp}ext cx=\"{cx}\" cy=\"{cy}\"/>{pic}</{xp}oneCellAnchor>",
            pos("from", p.from)
        ),
    }
}

fn write(
    plan: &Plan<'_>,
    bytes: &[u8],
    adds: &[NewPic],
    swaps: &[Swap],
    deletes: &[(usize, usize)],
    cancel: Option<&Cancel>,
) -> Result<Plain<Vec<u8>>> {
    let pkg = plan.pkg;
    let mut b = Batch::default();

    // 删：锚点里只去掉那个 pic（组合的规矩见 `drawing::cut`）。
    let mut by_sheet: BTreeMap<usize, Vec<(usize, Vec<usize>)>> = BTreeMap::new();
    for &(i, n) in deletes {
        let p = &plan.all[i].pics[n];
        by_sheet.entry(i).or_default().push((p.obj, p.path.clone()));
    }
    for (i, cuts) in by_sheet {
        check(cancel)?;
        let on = &plan.all[i];
        let d = on.drawing.as_ref().ok_or_else(damaged)?;
        let sheet_part = on.sheet.part.clone().ok_or_else(damaged)?;
        let adding = adds.iter().any(|a| a.sheet == i);
        if let Err(why) = b.remove(pkg, &sheet_part, d, &cuts, adding)? {
            return Ok(Err(why));
        }
    }

    // 换。
    let mut media = Media::default();
    let mut swapped: BTreeMap<usize, Vec<&Swap>> = BTreeMap::new();
    for s in swaps {
        check(cancel)?;
        let on = &plan.all[s.sheet];
        let d = on.drawing.as_ref().ok_or_else(damaged)?;
        let rids = media.rids(&mut b, plan, s.sheet, &s.file);
        if let Err(why) = swap(&mut b, d, on, s, &rids) {
            return Ok(Err(why));
        }
        swapped.entry(s.sheet).or_default().push(s);
    }
    for (i, list) in swapped {
        let on = &plan.all[i];
        let d = on.drawing.as_ref().ok_or_else(damaged)?;
        drop_unused(&mut b, d, on, &list);
    }

    // 插：接在每张表 drawing 的最后（没有 drawing 就新建）。
    let mut sheets: Vec<usize> = adds.iter().map(|a| a.sheet).collect();
    sheets.sort_unstable();
    sheets.dedup();
    for i in sheets {
        check(cancel)?;
        let on = &plan.all[i];
        let sheet_part = on.sheet.part.clone().ok_or_else(damaged)?;
        let mut anchors = String::new();
        for a in adds.iter().filter(|a| a.sheet == i) {
            let rids = media.rids(&mut b, plan, i, &a.file);
            let t = media.targets.get_mut(&i).ok_or_else(damaged)?;
            anchors.push_str(&anchor_xml(&t.xp, a, t.next_id, &rids));
            t.next_id += 1;
        }
        let t = media.targets.get(&i).ok_or_else(damaged)?;
        if let Err(why) = b.place(pkg, &sheet_part, t, on.drawing.as_ref(), anchors)? {
            return Ok(Err(why));
        }
    }
    b.finish(pkg, bytes, cancel)
}
