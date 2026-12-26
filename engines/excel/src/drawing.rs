//! 表上的 drawing（图表、图片共用）：读锚点和里面的图、图片；找空的部件号、关系号、`cNvPr id`；在锚点里去掉成员
//! （组合的规矩：组合空了去掉组合，锚点空了去掉锚点，`grpSpPr` 不动）；删光去掉整个 drawing；关系文件加删；
//! 内容类型加 `Override`、`Default`；没人再指着的部件连带去掉。`chart`、`image` 各自只管自己的部件，一批改动
//! 攒在 [`Batch`] 里一起写出。独立核对另写一份（`verify/`），不用这里的函数。
use crate::pkg::{
    A_NS, CONTENT_TYPES, DRAWING_CT, NewPart, PKG_REL_NS, Package, REL_NS, Rel, Repack, SheetKind,
    SheetPart, XDR_NS, damaged, dir_of, parse_rels, relative, rels_of, repack, root_of,
};
use crate::xml::esc_attr;
use crate::xml::patch::{El, Patches, parse};
use crate::{Cancel, Error, Result};
use std::collections::{BTreeMap, HashMap, HashSet};

type Plain<T> = std::result::Result<T, String>;

pub(crate) const DRAWING_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing";
pub(crate) const CHART_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart";
pub(crate) const IMAGE_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";

/// 锚点里的一端：列、行（从 0 数）和偏移（EMU）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pos {
    pub col: u32,
    pub col_off: i64,
    pub row: u32,
    pub row_off: i64,
}

fn pos_of(e: &El, xml: &str) -> Option<Pos> {
    let num = |l: &str| e.child(l).map(|c| c.text(xml).trim().to_string());
    Some(Pos {
        col: num("col")?.parse().ok()?,
        col_off: num("colOff")?.parse().ok()?,
        row: num("row")?.parse().ok()?,
        row_off: num("rowOff")?.parse().ok()?,
    })
}

/// 锚点里的一张图（`graphicFrame` 里的 `c:chart`、`cx:chart`）。
#[derive(Debug, Clone)]
pub(crate) struct ChartRef {
    /// 关系编号（`r:id`）。
    pub rid: String,
    /// 在组合（`grpSp`）里。
    pub grouped: bool,
    /// 从东西（`wsDr` 的子元素）往下到 `graphicFrame` 的子元素下标。
    pub path: Vec<usize>,
}

/// 锚点里的一张图片（`xdr:pic`）。
#[derive(Debug, Clone)]
pub(crate) struct PicRef {
    /// `a:blip` 的 `r:embed`、`r:link`。
    pub embed: Option<String>,
    pub link: Option<String>,
    pub grouped: bool,
    /// 从东西往下到 `pic` 的子元素下标。
    pub path: Vec<usize>,
}

/// drawing 里的一个东西（`wsDr` 下的一个子元素：锚点，或包着锚点的 `mc:AlternateContent`）。
#[derive(Debug, Clone)]
pub(crate) struct Obj {
    /// 锚点的种类（`twoCellAnchor`、`oneCellAnchor`、`absoluteAnchor`；认不出是空串）。
    pub anchor: String,
    pub edit_as: Option<String>,
    pub from: Option<Pos>,
    pub to: Option<Pos>,
    /// 里面的图、图片，照先后（`mc:AlternateContent` 只看 `Choice`）。
    pub charts: Vec<ChartRef>,
    pub pics: Vec<PicRef>,
}

impl Obj {
    /// 盖住的格子范围（左上、右下，都从 1 数）。
    pub fn cells(&self) -> Option<(u32, u32, u32, u32)> {
        let f = self.from?;
        let (c2, r2) = match self.to {
            Some(t) => (
                (t.col + u32::from(t.col_off > 0)).max(f.col + 1),
                (t.row + u32::from(t.row_off > 0)).max(f.row + 1),
            ),
            None => (f.col + 1, f.row + 1),
        };
        Some((f.col + 1, f.row + 1, c2, r2))
    }

    pub fn at_text(&self) -> Option<String> {
        let (c1, r1, c2, r2) = self.cells()?;
        Some(if self.to.is_some() {
            format!(
                "{}:{}",
                crate::addr::cell_name(c1, r1),
                crate::addr::cell_name(c2, r2)
            )
        } else {
            format!("{} 起", crate::addr::cell_name(c1, r1))
        })
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Drawing {
    pub part: String,
    pub xml: String,
    pub root: El,
    pub objs: Vec<Obj>,
    pub rels: Vec<Rel>,
}

impl Drawing {
    /// 第 `obj` 个东西里，照 `path` 往下的那个元素。
    pub fn at(&self, obj: usize, path: &[usize]) -> Option<&El> {
        path.iter()
            .try_fold(self.root.children.get(obj)?, |e, &i| e.children.get(i))
    }

    /// 下一个没用过的 `cNvPr id`（组合里的、`cNvGrpSpPr` 旁边的都算；Excel 要求一个 drawing 里不重复）。
    pub fn next_id(&self) -> u32 {
        let mut ids = vec![];
        self.root.all("cNvPr", &mut ids);
        ids.iter()
            .filter_map(|e| e.attr("id").and_then(|v| v.parse::<u32>().ok()))
            .max()
            .unwrap_or(1)
            + 1
    }
}

/// 装着这个成员的外壳：成员在 `mc:AlternateContent` 的 `Choice` 里时是整个 `AlternateContent`，不然就是它自己。
pub(crate) fn host_path<'a>(d: &Drawing, obj: usize, path: &'a [usize]) -> &'a [usize] {
    let Some(up) = path.len().checked_sub(2) else {
        return path;
    };
    let is = |p: &[usize], local: &str| d.at(obj, p).is_some_and(|e| e.local() == local);
    if is(&path[..up], "AlternateContent") && is(&path[..up + 1], "Choice") {
        &path[..up]
    } else {
        path
    }
}

pub(crate) fn host<'a>(d: &'a Drawing, obj: usize, path: &[usize]) -> Option<&'a El> {
    d.at(obj, host_path(d, obj, path))
}

/// 锚点里的成员（组合里能放的东西）。
const MEMBERS: &[&str] = &[
    "sp",
    "pic",
    "graphicFrame",
    "grpSp",
    "cxnSp",
    "contentPart",
    "AlternateContent",
];

fn members(e: &El, path: &mut Vec<usize>, grouped: bool, obj: &mut Obj) {
    for (i, c) in e.children.iter().enumerate() {
        path.push(i);
        match c.local() {
            "Fallback" => {}
            "grpSp" => members(c, path, true, obj),
            "graphicFrame" => {
                let mut data = vec![];
                c.all("graphicData", &mut data);
                if let Some(rid) = data
                    .iter()
                    .find_map(|g| g.child("chart").and_then(|x| x.attr("id")))
                {
                    obj.charts.push(ChartRef {
                        rid: rid.to_string(),
                        grouped,
                        path: path.clone(),
                    });
                }
            }
            "pic" => {
                let blip = c.path(&["blipFill", "blip"]);
                let rel = |k: &str| blip.and_then(|b| b.attr(k)).map(String::from);
                obj.pics.push(PicRef {
                    embed: rel("embed"),
                    link: rel("link"),
                    grouped,
                    path: path.clone(),
                });
            }
            _ => members(c, path, grouped, obj),
        }
        path.pop();
    }
}

/// 东西里的锚点元素（`mc:AlternateContent` 取 `Choice` 里的）。
pub(crate) fn anchor_of(e: &El) -> Option<&El> {
    if e.local() == "AlternateContent" {
        e.child("Choice")
            .and_then(|c| c.children.iter().find(|a| a.local().ends_with("Anchor")))
    } else {
        Some(e).filter(|e| e.local().ends_with("Anchor"))
    }
}

fn obj_of(e: &El, xml: &str) -> Obj {
    let mut obj = Obj {
        anchor: String::new(),
        edit_as: None,
        from: None,
        to: None,
        charts: vec![],
        pics: vec![],
    };
    if let Some(a) = anchor_of(e) {
        obj.anchor = a.local().to_string();
        obj.edit_as = a.attr("editAs").map(String::from);
        obj.from = a.child("from").and_then(|f| pos_of(f, xml));
        obj.to = a.child("to").and_then(|f| pos_of(f, xml));
    }
    members(e, &mut vec![], false, &mut obj);
    obj
}

pub(crate) fn read_drawing(pkg: &Package<'_>, part: &str) -> Result<Drawing> {
    let xml = pkg.read(part)?.ok_or_else(damaged)?;
    let root = root_of(&xml)?;
    let objs = root.children.iter().map(|e| obj_of(e, &xml)).collect();
    let rels = pkg.rels(part)?;
    Ok(Drawing {
        part: part.to_string(),
        xml,
        root,
        objs,
        rels,
    })
}

/// 一张表（工作表或图表页）和它的 drawing 里的图表或图片（`T`）。
#[derive(Debug, Clone)]
pub(crate) struct OnSheet<T> {
    pub sheet: SheetPart,
    pub drawing: Option<Drawing>,
    pub items: Vec<T>,
}

impl<T> OnSheet<T> {
    pub fn is_work(&self) -> bool {
        self.sheet.kind == SheetKind::Work && self.sheet.part.is_some()
    }
}

/// 每张表和上面的图表（图片）：`pick` 从 drawing 里挑。drawing 从表的关系里找（一张表最多一个），不读表的格子。
pub(crate) fn read_all<T>(
    pkg: &Package<'_>,
    cancel: Option<&Cancel>,
    pick: impl Fn(&Drawing) -> Result<Vec<T>>,
) -> Result<Vec<OnSheet<T>>> {
    let mut out = vec![];
    for sheet in pkg.sheets(cancel)? {
        if let Some(c) = cancel {
            c.check()?;
        }
        let (mut drawing, mut items) = (None, vec![]);
        if let (Some(part), SheetKind::Work | SheetKind::Chart) = (&sheet.part, sheet.kind) {
            let rels = pkg.rels(part)?;
            let rel = rels
                .iter()
                .find(|r| !r.external && r.is("drawing") && pkg.has(&r.target));
            if let Some(rel) = rel {
                let d = read_drawing(pkg, &rel.target)?;
                items = pick(&d)?;
                drawing = Some(d);
            }
        }
        out.push(OnSheet {
            sheet,
            drawing,
            items,
        });
    }
    Ok(out)
}

/// 列出时只要哪张表（第几张）；没写是全部。
pub(crate) fn only<T>(all: &[OnSheet<T>], want: &str) -> Result<Option<usize>> {
    let want = want.trim();
    if want.is_empty() {
        return Ok(None);
    }
    let names = all.iter().map(|s| s.sheet.name.as_str());
    match crate::book::pick_sheet(names.clone(), want) {
        Some(i) => Ok(Some(i)),
        None => Err(Error::NoSheet {
            name: want.to_string(),
            have: names.map(String::from).collect(),
        }),
    }
}

/// 规划时的工作簿：每张表和上面的图表（图片）。
pub(crate) struct Plan<'a, T> {
    pub all: Vec<OnSheet<T>>,
    pub pkg: &'a Package<'a>,
}

impl<T> Plan<'_, T> {
    fn names(&self, pick: impl Fn(&OnSheet<T>) -> bool) -> String {
        self.all
            .iter()
            .filter(|s| pick(s))
            .map(|s| s.sheet.name.as_str())
            .collect::<Vec<_>>()
            .join("、")
    }

    pub fn by_name(&self, want: &str) -> Plain<usize> {
        crate::book::pick_sheet(self.all.iter().map(|s| s.sheet.name.as_str()), want)
            .ok_or_else(|| format!("没有叫「{want}」的表（有：{}）", self.names(|_| true)))
    }

    /// 照名字找；没写时取 `pick` 认的唯一一张，不是正好一张时拿它们的名字（没有是空串）问 `ask` 怎么说。
    fn find(
        &self,
        want: &str,
        pick: impl Fn(&OnSheet<T>) -> bool,
        ask: impl Fn(&str) -> String,
    ) -> Plain<usize> {
        if !want.trim().is_empty() {
            return self.by_name(want.trim());
        }
        let mut hits = (0..self.all.len()).filter(|&i| pick(&self.all[i]));
        match (hits.next(), hits.next()) {
            (Some(one), None) => Ok(one),
            _ => Err(ask(&self.names(&pick))),
        }
    }

    /// 新加的放在哪张表；写了名字的可能不是工作表，由调用处查。
    pub fn target(&self, want: &str) -> Plain<usize> {
        self.find(want, OnSheet::is_work, |have| {
            format!("sheet 写表名（有：{have}）")
        })
    }

    /// 改、删的第 `n` 个（从 1 数）→ (哪张表, 下标)。`words` 是报错里的叫法：没有哪样、哪样所在的表、「只有」前面的字。
    pub fn numbered(&self, want: &str, n: u32, words: [&str; 3]) -> Plain<(usize, usize)> {
        let [what, short, on] = words;
        let i = self.find(
            want,
            |s| !s.items.is_empty(),
            |have| match have {
                "" => format!("这份表格里没有{what}"),
                _ => format!("sheet 写{short}所在的表（有{short}的：{have}）"),
            },
        )?;
        let (name, count) = (&self.all[i].sheet.name, self.all[i].items.len());
        if count == 0 {
            return Err(format!("表「{name}」上没有{what}"));
        }
        if n == 0 || n as usize > count {
            return Err(format!(
                "表「{name}」{on}只有 {count} 张{short}，没有第 {n} 张（先用 excel_outline 列出编号）"
            ));
        }
        Ok((i, n as usize - 1))
    }
}

/// 去掉第 `obj` 个东西里照 `paths` 找到的成员：所在的组合里没别的成员了就连组合去掉，往上一层层看（组合的
/// `grpSpPr` 不动）；锚点里一个成员不剩就去掉整个东西（`mc:AlternateContent` 一起）。
pub(crate) enum Cut<'a> {
    /// 整个东西去掉。
    Whole,
    /// 去掉这几段（最外面的；组合、成员）。
    Parts(Vec<&'a El>),
}

fn alive(e: &El, gone: &HashSet<usize>) -> bool {
    e.children.iter().any(|c| {
        MEMBERS.contains(&c.local())
            && !gone.contains(&c.start)
            && (c.local() != "grpSp" || alive(c, gone))
    })
}

fn groups<'a>(e: &'a El, out: &mut Vec<&'a El>) {
    for c in &e.children {
        if c.local() == "Fallback" {
            continue;
        }
        if c.local() == "grpSp" {
            out.push(c);
        }
        groups(c, out);
    }
}

fn outermost<'a>(e: &'a El, gone: &HashSet<usize>, out: &mut Vec<&'a El>) {
    for c in &e.children {
        if gone.contains(&c.start) {
            out.push(c);
        } else {
            outermost(c, gone, out);
        }
    }
}

pub(crate) fn cut<'a>(d: &'a Drawing, obj: usize, paths: &[&[usize]]) -> Cut<'a> {
    let Some(top) = d.root.children.get(obj) else {
        return Cut::Whole;
    };
    let mut gone: HashSet<usize> = paths
        .iter()
        .filter_map(|p| d.at(obj, p))
        .map(|e| e.start)
        .collect();
    let mut all = vec![];
    groups(top, &mut all);
    loop {
        // 原来有成员、现在空了的组合（原来就空的不动）。
        let more: Vec<usize> = all
            .iter()
            .filter(|g| !gone.contains(&g.start) && alive(g, &HashSet::new()) && !alive(g, &gone))
            .map(|g| g.start)
            .collect();
        if more.is_empty() {
            break;
        }
        gone.extend(more);
    }
    match anchor_of(top) {
        Some(a) if alive(a, &gone) => {
            let mut out = vec![];
            outermost(top, &gone, &mut out);
            Cut::Parts(out)
        }
        _ => Cut::Whole,
    }
}

/// 元素和它里面所有带前缀的属性里，值是 `ids` 里某个关系编号的（`r:id`、`r:embed`、`r:link` 这类）；`skip`
/// 里的元素（按开始位置）整个不看。
pub(crate) fn rel_ids_in(
    e: &El,
    ids: &HashSet<&str>,
    skip: &HashSet<usize>,
    out: &mut HashSet<String>,
) {
    if skip.contains(&e.start) {
        return;
    }
    for (k, v) in &e.attrs {
        if k.contains(':') && !k.starts_with("xmlns") && ids.contains(v.as_str()) {
            out.insert(v.clone());
        }
    }
    for c in &e.children {
        rel_ids_in(c, ids, skip, out);
    }
}

/// 关系文件里加、删几条。
#[derive(Default)]
pub(crate) struct RelEdit {
    pub remove: Vec<String>,
    /// (编号, 类型全文, 目标)。
    pub add: Vec<(String, String, String)>,
}

pub(crate) fn rels_with(old: Option<&str>, edit: &RelEdit) -> std::result::Result<String, String> {
    let bad = || "关系文件认不出，不能改".to_string();
    let added: String = edit
        .add
        .iter()
        .map(|(id, ty, target)| {
            format!(
                "<Relationship Id=\"{}\" Type=\"{ty}\" Target=\"{}\"/>",
                esc_attr(id),
                esc_attr(target)
            )
        })
        .collect();
    match old {
        None => Ok(format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"{PKG_REL_NS}\">{added}</Relationships>"
        )),
        Some(xml) => {
            let root = parse(xml).ok_or_else(bad)?;
            let mut p = Patches::default();
            for r in root.kids("Relationship") {
                if r.attr("Id")
                    .is_some_and(|id| edit.remove.iter().any(|x| x == id))
                {
                    p.put(r.start, r.end, "");
                }
            }
            if !added.is_empty() {
                if root.empty {
                    let open = &xml[root.start..root.end];
                    let open = open.trim_end_matches("/>").trim_end();
                    p.put(
                        root.start,
                        root.end,
                        format!("{open}>{added}</{}>", root.name),
                    );
                } else {
                    p.put(root.inner_end, root.inner_end, added);
                }
            }
            p.apply(xml).ok_or_else(bad)
        }
    }
}

pub(crate) fn free_id(ids: &HashSet<String>) -> String {
    (1..)
        .map(|n| format!("rId{n}"))
        .find(|id| !ids.contains(id))
        .unwrap()
}

/// 新部件的名字：`{stem}{N}{ext}`，N 取整份（不分大小写、不管扩展名）`{stem}{数字}.` 里没用过的。
pub(crate) fn free_part(
    pkg: &Package<'_>,
    used: &HashSet<String>,
    stem: &str,
    ext: &str,
) -> String {
    let low = stem.to_lowercase();
    let max = pkg
        .names
        .iter()
        .chain(used.iter())
        .filter_map(|n| {
            let l = n.to_lowercase();
            let rest = l.strip_prefix(&low)?;
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            rest[digits.len()..]
                .starts_with('.')
                .then(|| digits.parse::<u32>().ok())?
        })
        .max()
        .unwrap_or(0);
    (max + 1..)
        .map(|k| format!("{stem}{k}{ext}"))
        .find(|n| !pkg.has(n) && !used.contains(n))
        .unwrap()
}

/// 工作表 XML 里放 `<drawing r:id>` 的位置：这些元素前面（schema 的先后），都没有就在末尾。
const AFTER_DRAWING: &[&str] = &[
    "legacyDrawing",
    "legacyDrawingHF",
    "drawingHF",
    "picture",
    "oleObjects",
    "controls",
    "webPublishItems",
    "tableParts",
    "extLst",
    "AlternateContent",
];

pub(crate) fn with_drawing(xml: &str, rid: &str) -> std::result::Result<String, String> {
    let bad = || "工作表的 XML 认不出，不能加图".to_string();
    let root = crate::xml::patch::shallow(xml).ok_or_else(bad)?;
    let pfx = root.prefix();
    let (rp, decl) = match root.prefix_for(REL_NS) {
        Some(p) if !p.is_empty() => (p, String::new()),
        _ => ("r:".to_string(), format!(" xmlns:r=\"{REL_NS}\"")),
    };
    let el = format!("<{pfx}drawing{decl} {rp}id=\"{}\"/>", esc_attr(rid));
    let at = root
        .children
        .iter()
        .find(|c| AFTER_DRAWING.contains(&c.local()))
        .map_or(root.inner_end, |c| c.start);
    let mut p = Patches::default();
    p.put(at, at, el);
    p.apply(xml).ok_or_else(bad)
}

/// 去掉工作表 XML 里指着 `rids` 的 `<drawing r:id>`。
pub(crate) fn without_drawing(xml: &str, rids: &[String]) -> std::result::Result<String, String> {
    let bad = || "工作表的 XML 认不出，不能删图".to_string();
    let root = crate::xml::patch::shallow(xml).ok_or_else(bad)?;
    let mut p = Patches::default();
    for c in root.kids("drawing") {
        if c.attr("id").is_some_and(|id| rids.iter().any(|r| r == id)) {
            p.put(c.start, c.end, "");
        }
    }
    p.apply(xml).ok_or_else(bad)
}

/// 内容类型：去掉删了的部件的 Override，加上新部件的 Override 和缺的扩展名的 Default（已有的不分大小写跳过）。
pub(crate) fn content_types(
    xml: &str,
    removed: &HashSet<String>,
    added: &[(String, &str)],
    defaults: &[(String, String)],
) -> std::result::Result<String, String> {
    let bad = || "内容类型认不出，不能改".to_string();
    let root = parse(xml).ok_or_else(bad)?;
    let mut p = Patches::default();
    let gone: HashSet<String> = removed
        .iter()
        .map(|r| format!("/{}", r.to_lowercase()))
        .collect();
    for o in root.kids("Override") {
        if o.attr("PartName")
            .is_some_and(|n| gone.contains(&n.to_lowercase()))
        {
            p.put(o.start, o.end, "");
        }
    }
    let have: HashSet<String> = root
        .kids("Default")
        .filter_map(|d| d.attr("Extension").map(str::to_lowercase))
        .collect();
    let mut seen = HashSet::new();
    let mut new: String = defaults
        .iter()
        .filter(|(ext, _)| {
            let l = ext.to_lowercase();
            !have.contains(&l) && seen.insert(l)
        })
        .map(|(ext, ct)| {
            format!(
                "<Default Extension=\"{}\" ContentType=\"{}\"/>",
                esc_attr(ext),
                esc_attr(ct)
            )
        })
        .collect();
    new.extend(added.iter().map(|(part, ct)| {
        format!(
            "<Override PartName=\"/{}\" ContentType=\"{ct}\"/>",
            esc_attr(part)
        )
    }));
    if !new.is_empty() {
        p.put(root.inner_end, root.inner_end, new);
    }
    p.apply(xml).ok_or_else(bad)
}

/// 还有没有别的关系指着这个部件（改过的关系按改后的算，删掉的不算）。
pub(crate) fn referenced(
    pkg: &Package<'_>,
    part: &str,
    modified: &HashMap<String, String>,
    removed: &HashSet<String>,
) -> Result<bool> {
    for name in &pkg.names {
        if !name.ends_with(".rels") || removed.contains(name) {
            continue;
        }
        let owner = crate::pkg::owner_of(name).unwrap_or_default();
        if removed.contains(&owner) {
            continue;
        }
        let xml = match modified.get(name) {
            Some(x) => x.clone(),
            None => pkg.read(name)?.unwrap_or_default(),
        };
        if parse_rels(&xml, dir_of(&owner))
            .iter()
            .any(|r| !r.external && r.target.eq_ignore_ascii_case(part))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// 一份新的 drawing。
pub(crate) fn drawing_xml(anchors: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<xdr:wsDr xmlns:xdr=\"{XDR_NS}\" xmlns:a=\"{A_NS}\">{anchors}</xdr:wsDr>"
    )
}

/// 往一张表的 drawing 里加东西时的去处：drawing 部件（没有就新起一个名字）、它的前缀、下一个 `cNvPr id`、
/// 用过的关系号。
pub(crate) struct Target {
    pub part: String,
    pub xp: String,
    pub next_id: u32,
    pub rel_ids: HashSet<String>,
    existing: bool,
}

/// 一批图表、图片的改动：改过的部件、新部件、关系、内容类型，最后一起写出。
#[derive(Default)]
pub(crate) struct Batch {
    pub modified: HashMap<String, String>,
    pub created: Vec<(String, NewPart)>,
    /// 新部件的 Override。
    pub types: Vec<(String, &'static str)>,
    /// 新扩展名的 Default：(扩展名, 内容类型)。
    pub defaults: Vec<(String, String)>,
    pub rels: BTreeMap<String, RelEdit>,
    /// drawing 部件 → (原 XML, 改动)。
    patches: HashMap<String, (String, Patches)>,
    /// 关系删掉了的部件（没人再指着时连带去掉）。
    pub dropped: Vec<String>,
    /// 这一批新起的部件名。
    pub used: HashSet<String>,
    /// drawing 部件 → `remove` 去掉的元素（开始位置）。
    pub gone: HashMap<String, Vec<usize>>,
}

pub(crate) type Written = std::result::Result<Vec<u8>, String>;

impl Batch {
    /// 这份 drawing 的改动（按原文位置；和 `remove`、`place` 的改动合在一起写出）。
    pub fn patches(&mut self, d: &Drawing) -> &mut Patches {
        &mut self
            .patches
            .entry(d.part.clone())
            .or_insert_with(|| (d.xml.clone(), Patches::default()))
            .1
    }

    /// 新部件的名字（`stem` 如 `xl/charts/chart`，`ext` 如 `.xml`），记作这一批用过的。
    pub fn new_part(&mut self, pkg: &Package<'_>, stem: &str, ext: &str) -> String {
        let part = free_part(pkg, &self.used, stem, ext);
        self.used.insert(part.clone());
        part
    }

    /// 去掉一张表 drawing 里的成员：`cuts` 是 (第几个东西, 里面成员的路径)。一张表上的东西删光了、又
    /// 不在这张表上新加（`adding`）时，整个 drawing 去掉：表 XML 里的 `<drawing r:id>`、表的这条关系一起去掉。
    /// 去掉的东西用的关系没有留下的东西再用时去掉，指着的部件进待删的队列。
    pub fn remove(
        &mut self,
        pkg: &Package<'_>,
        sheet_part: &str,
        d: &Drawing,
        cuts: &[(usize, Vec<usize>)],
        adding: bool,
    ) -> Result<std::result::Result<(), String>> {
        let mut by_obj: BTreeMap<usize, Vec<&[usize]>> = BTreeMap::new();
        for (obj, path) in cuts {
            by_obj.entry(*obj).or_default().push(path);
        }
        let mut gone: Vec<&El> = vec![];
        let mut whole = 0;
        for (&obj, paths) in &by_obj {
            match cut(d, obj, paths) {
                Cut::Whole => {
                    whole += 1;
                    gone.push(&d.root.children[obj]);
                }
                Cut::Parts(parts) => gone.extend(parts),
            }
        }
        if whole == d.objs.len() && !adding {
            let gone_ids: Vec<String> = pkg
                .rels(sheet_part)?
                .into_iter()
                .filter(|r| {
                    !r.external && r.is("drawing") && r.target.eq_ignore_ascii_case(&d.part)
                })
                .map(|r| r.id)
                .collect();
            let xml = match self.modified.get(sheet_part) {
                Some(x) => x.clone(),
                None => pkg.read(sheet_part)?.ok_or_else(damaged)?,
            };
            match without_drawing(&xml, &gone_ids) {
                Ok(x) => {
                    self.modified.insert(sheet_part.to_string(), x);
                }
                Err(why) => return Ok(Err(why)),
            }
            self.rels
                .entry(rels_of(sheet_part))
                .or_default()
                .remove
                .extend(gone_ids);
            self.dropped.push(d.part.clone());
            return Ok(Ok(()));
        }
        let ids: HashSet<&str> = d.rels.iter().map(|r| r.id.as_str()).collect();
        let skip: HashSet<usize> = gone.iter().map(|e| e.start).collect();
        self.gone
            .entry(d.part.clone())
            .or_default()
            .extend(skip.iter().copied());
        let mut keep = HashSet::new();
        rel_ids_in(&d.root, &ids, &skip, &mut keep);
        let mut dropped = HashSet::new();
        for e in &gone {
            rel_ids_in(e, &ids, &HashSet::new(), &mut dropped);
        }
        let patches = self.patches(d);
        for e in &gone {
            patches.put(e.start, e.end, "");
        }
        for r in d
            .rels
            .iter()
            .filter(|r| dropped.contains(&r.id) && !keep.contains(&r.id))
        {
            self.rels
                .entry(rels_of(&d.part))
                .or_default()
                .remove
                .push(r.id.clone());
            if !r.external {
                self.dropped.push(r.target.clone());
            }
        }
        Ok(Ok(()))
    }

    /// drawing 里的 `gone` 已经换成别的：它用的关系没有别处再用时去掉，指着的部件进待删的队列。
    pub fn unlink(&mut self, d: &Drawing, gone: &El) {
        let ids: HashSet<&str> = d.rels.iter().map(|r| r.id.as_str()).collect();
        let skip = self.gone.entry(d.part.clone()).or_default();
        skip.push(gone.start);
        let skip: HashSet<usize> = skip.iter().copied().collect();
        let (mut keep, mut used) = (HashSet::new(), HashSet::new());
        rel_ids_in(&d.root, &ids, &skip, &mut keep);
        rel_ids_in(gone, &ids, &HashSet::new(), &mut used);
        for r in d
            .rels
            .iter()
            .filter(|r| used.contains(&r.id) && !keep.contains(&r.id))
        {
            let edit = self.rels.entry(rels_of(&d.part)).or_default();
            if !edit.remove.contains(&r.id) {
                edit.remove.push(r.id.clone());
            }
            if !r.external {
                self.dropped.push(r.target.clone());
            }
        }
    }

    /// 往一张表上加东西的去处（没有 drawing 就起一个新名字，`place` 时再建）。
    pub fn target(&mut self, pkg: &Package<'_>, d: Option<&Drawing>) -> Target {
        match d {
            Some(d) => Target {
                part: d.part.clone(),
                xp: d.root.prefix().to_string(),
                next_id: d.next_id(),
                rel_ids: d.rels.iter().map(|r| r.id.clone()).collect(),
                existing: true,
            },
            None => Target {
                part: self.new_part(pkg, "xl/drawings/drawing", ".xml"),
                xp: "xdr:".into(),
                next_id: 2,
                rel_ids: HashSet::new(),
                existing: false,
            },
        }
    }

    /// drawing 里加一条指着 `to` 的关系（类型 `ty`），交回关系号。
    pub fn link(&mut self, t: &mut Target, ty: &str, to: &str) -> String {
        let rid = free_id(&t.rel_ids);
        t.rel_ids.insert(rid.clone());
        self.rels.entry(rels_of(&t.part)).or_default().add.push((
            rid.clone(),
            ty.into(),
            relative(&t.part, to),
        ));
        rid
    }

    /// 把写好的锚点接在 drawing 最后；没有 drawing 时新建一份，登记进表的关系和表 XML（`<drawing r:id>`）。
    pub fn place(
        &mut self,
        pkg: &Package<'_>,
        sheet_part: &str,
        t: &Target,
        d: Option<&Drawing>,
        anchors: String,
    ) -> Result<std::result::Result<(), String>> {
        if let (true, Some(d)) = (t.existing, d) {
            let root = &d.root;
            let open = d.xml[root.start..root.end]
                .trim_end_matches("/>")
                .trim_end()
                .to_string();
            let (empty, start, end, inner_end, name) = (
                root.empty,
                root.start,
                root.end,
                root.inner_end,
                root.name.clone(),
            );
            let patches = self.patches(d);
            if empty {
                patches.put(start, end, format!("{open}>{anchors}</{name}>"));
            } else {
                patches.put(inner_end, inner_end, anchors);
            }
            return Ok(Ok(()));
        }
        self.created
            .push((t.part.clone(), NewPart::Text(drawing_xml(&anchors))));
        self.types.push((t.part.clone(), DRAWING_CT));
        let ids: HashSet<String> = pkg.rels(sheet_part)?.into_iter().map(|r| r.id).collect();
        let rid = free_id(&ids);
        self.rels.entry(rels_of(sheet_part)).or_default().add.push((
            rid.clone(),
            DRAWING_TYPE.into(),
            relative(sheet_part, &t.part),
        ));
        let xml = match self.modified.get(sheet_part) {
            Some(x) => x.clone(),
            None => pkg.read(sheet_part)?.ok_or_else(damaged)?,
        };
        match with_drawing(&xml, &rid) {
            Ok(x) => {
                self.modified.insert(sheet_part.to_string(), x);
                Ok(Ok(()))
            }
            Err(why) => Ok(Err(why)),
        }
    }

    /// 写出新包：drawing 的改动、关系、没人指着的部件（连同它独有的部件）去掉、内容类型；没动的部件按原压缩
    /// 字节复制，新部件在最后。
    pub fn finish(
        mut self,
        pkg: &Package<'_>,
        bytes: &[u8],
        cancel: Option<&Cancel>,
    ) -> Result<Written> {
        let check = || -> Result<()> {
            if let Some(c) = cancel {
                c.check()?;
            }
            Ok(())
        };
        for (part, (xml, patches)) in std::mem::take(&mut self.patches) {
            match patches.apply(&xml) {
                Some(x) => {
                    self.modified.insert(part, x);
                }
                None => return Ok(Err("drawing 认不出，不能改".into())),
            }
        }
        for (rels, edit) in &self.rels {
            let old = pkg.read(rels)?;
            match rels_with(old.as_deref(), edit) {
                Ok(x) => {
                    if old.is_some() {
                        self.modified.insert(rels.clone(), x);
                    } else {
                        self.created.push((rels.clone(), NewPart::Text(x)));
                    }
                }
                Err(why) => return Ok(Err(why)),
            }
        }
        let mut removed: HashSet<String> = HashSet::new();
        let mut queue = std::mem::take(&mut self.dropped);
        while let Some(part) = queue.pop() {
            check()?;
            if removed.contains(&part) || !pkg.has(&part) {
                continue;
            }
            if referenced(pkg, &part, &self.modified, &removed)? {
                continue;
            }
            removed.insert(part.clone());
            let rels = rels_of(&part);
            if pkg.has(&rels) {
                for r in pkg.rels(&part)? {
                    if !r.external {
                        queue.push(r.target);
                    }
                }
                removed.insert(rels);
            }
        }
        for part in &removed {
            self.modified.remove(part);
        }
        if !removed.is_empty() || !self.types.is_empty() || !self.defaults.is_empty() {
            let types = pkg.content_types()?;
            match content_types(&types, &removed, &self.types, &self.defaults) {
                Ok(x) => {
                    self.modified.insert(CONTENT_TYPES.into(), x);
                }
                Err(why) => return Ok(Err(why)),
            }
        }
        let out = repack(
            bytes,
            Repack {
                replaced: self.modified,
                removed,
                created: self.created,
            },
            cancel,
        )?;
        Ok(Ok(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawing(xml: &str) -> Drawing {
        let root = parse(xml).unwrap();
        let objs = root.children.iter().map(|e| obj_of(e, xml)).collect();
        Drawing {
            part: "xl/drawings/drawing1.xml".into(),
            xml: xml.into(),
            root,
            objs,
            rels: vec![],
        }
    }

    const FRAME: &str = "<xdr:graphicFrame><a:graphic><a:graphicData><c:chart r:id=\"rId1\"/></a:graphicData></a:graphic></xdr:graphicFrame>";

    #[test]
    fn cutting_members_prunes_empty_groups_only() {
        let xml = format!(
            "<xdr:wsDr><xdr:twoCellAnchor><xdr:from/><xdr:grpSp><xdr:grpSpPr/>{FRAME}<xdr:grpSp><xdr:grpSpPr/><xdr:pic><xdr:blipFill><a:blip r:embed=\"rId2\"/></xdr:blipFill></xdr:pic></xdr:grpSp></xdr:grpSp><xdr:clientData/></xdr:twoCellAnchor></xdr:wsDr>"
        );
        let d = drawing(&xml);
        let o = &d.objs[0];
        assert_eq!(o.charts.len(), 1);
        assert_eq!(o.pics.len(), 1);
        assert!(o.charts[0].grouped && o.pics[0].grouped);
        assert_eq!(o.pics[0].embed.as_deref(), Some("rId2"));
        // 只删图：组合留着（里面还有一个组合）。
        let Cut::Parts(p) = cut(&d, 0, &[&o.charts[0].path]) else {
            panic!()
        };
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].local(), "graphicFrame");
        // 删图片：里面那个组合空了，一起去掉。
        let Cut::Parts(p) = cut(&d, 0, &[&o.pics[0].path]) else {
            panic!()
        };
        assert_eq!((p.len(), p[0].local()), (1, "grpSp"));
        assert!(p[0].children.iter().any(|c| c.local() == "pic"));
        // 都删：整个锚点。
        assert!(matches!(
            cut(&d, 0, &[&o.pics[0].path, &o.charts[0].path]),
            Cut::Whole
        ));
    }
}
