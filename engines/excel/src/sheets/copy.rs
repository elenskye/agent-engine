//! 复制表带上表上的对象（`docs/decisions.md`「复制表和别的程序写的文件」）：drawing（连图表和它的样式、颜色、用户形状
//! 部件）、备注（comments + VML）、表格对象、打印设置各复制一份、取没用过的部件名；图片、背景图和原表共用一份
//! 数据（新关系指着同一个部件）。关系号照抄原表的（每个部件自己的关系里不冲突）。
//! - 图表：`c:f` 里指着原表的换成新表（照 `refs.rs` 的扫描，表名照 `formula::quote_sheet` 写），别的表不动；缓存照抄。
//! - 表格对象：`id` 取整份没用过的；名字照 Excel 在后面加数字（[`fresh_table_name`]）；新表上的格子公式、条件格式、
//!   数据验证和表格对象自己的计算列、汇总行里点到原名字的换成新名字。
//! - VML：`o:idmap` 取整份 VML 都没用过的块，图形编号（`_x0000_s…`）照新块重编。
//!
//! 哪些拒绝（透视表、新式批注、控件……）由 `write.rs` 的 `copy_problems` 先查过；这里遇到清单外的关系报坏了。

use super::refs;
use super::scan::{self, Kind};
use crate::pkg::{
    DECL, Graph, NewPart, PKG_REL_NS as PKG_REL, Package, Rel, dir_of, relative, rels_of,
};
use crate::structured::rename_table;
use crate::xml::{attr, esc_attr, set_attr};
use crate::{Error, Result};
use quick_xml::Reader;
use quick_xml::events::Event;
use std::collections::{BTreeSet, HashMap, HashSet};

/// 和原表共用数据的关系（不复制字节）。
pub(super) const SHARED: &[&str] = &["image", "hdphoto", "media", "video", "audio"];
/// 跟着复制一份的关系。
pub(super) const COPIED: &[&str] = &[
    "drawing",
    "chart",
    "chartEx",
    "chartStyle",
    "chartColorStyle",
    "chartUserShapes",
    "comments",
    "vmlDrawing",
    "table",
    "printerSettings",
];

fn damaged() -> Error {
    Error::Damaged { part: "工作表" }
}

fn key(s: &str) -> String {
    s.to_lowercase()
}

/// 像格子地址或 R1C1 的名字（表格对象不能叫这个）。
fn cellish(name: &str) -> bool {
    if crate::addr::parse_cell(name).is_some() {
        return true;
    }
    let up = name.to_ascii_uppercase();
    let rest = up.strip_prefix('R').map_or(up.as_str(), |r| {
        r.trim_start_matches(|c: char| c.is_ascii_digit())
    });
    let rest = rest
        .strip_prefix('C')
        .map_or(rest, |r| r.trim_start_matches(|c: char| c.is_ascii_digit()));
    rest.is_empty()
}

/// 复制出来的表格对象叫什么：原名后面加最小的数字（从 2 起），和别的表格对象、定义的名称都不重（不分大小写）；
/// 加了数字像格子地址的（`AB` → `AB2`）改加 `_` 和数字（`AB_2`）。
pub(super) fn fresh_table_name(base: &str, taken: &HashSet<String>) -> String {
    let mut k = 2u32;
    loop {
        let plain = format!("{base}{k}");
        let name = if cellish(&plain) {
            format!("{base}_{k}")
        } else {
            plain
        };
        if !taken.contains(&key(&name)) && !cellish(&name) {
            return name;
        }
        k += 1;
    }
}

/// VML 里 `o:idmap` 写的块（`data="1,2"`）。
fn idmap_blocks(xml: &str) -> Vec<u32> {
    let mut out = vec![];
    let mut r = Reader::from_str(xml);
    r.config_mut().check_end_names = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == "idmap" => {
                if let Some(d) = attr(&e, "data") {
                    out.extend(d.split(',').filter_map(|x| x.trim().parse::<u32>().ok()));
                }
            }
            Ok(Event::Eof) | Err(_) => return out,
            _ => {}
        }
    }
}

/// VML 里图形的编号（`_x0000_s1025` 的 1025）。
fn shape_ids(xml: &str) -> Vec<u32> {
    let mut out = vec![];
    let mut i = 0;
    while let Some(k) = xml[i..].find("_x0000_s") {
        let at = i + k + 8;
        let n = xml[at..]
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(xml.len() - at);
        if let Ok(v) = xml[at..at + n].parse::<u32>() {
            out.push(v);
        }
        i = at;
    }
    out
}

/// 一个表格部件的 (`id`, 名字们)。
fn table_head(xml: &str) -> Option<(u32, Vec<String>)> {
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == "table" => {
                let id = attr(&e, "id").and_then(|v| v.parse().ok()).unwrap_or(0);
                let names = [attr(&e, "name"), attr(&e, "displayName")]
                    .into_iter()
                    .flatten()
                    .collect();
                return Some((id, names));
            }
            Ok(Event::Eof) | Err(_) => return None,
            _ => {}
        }
    }
}

/// 复制一张表得到的：新表的 XML、它的关系部件的内容、新部件、新内容类型、表格对象的改名、改指新表的图。
#[derive(Default)]
pub(super) struct Copied {
    pub xml: String,
    pub chart_names: Vec<(String, String)>,
    pub rels: String,
    pub parts: Vec<(String, NewPart)>,
    pub types: Vec<(String, String)>,
    /// (原名, 新名)。
    pub tables: Vec<(String, String)>,
    /// 改指新表的图（这张表上第几张，从 1 数）。
    pub charts: Vec<usize>,
}

/// 整份里已经用了的：表格对象的 `id` 和名字、定义的名称、VML 的块；一批里复制几张时接着往下取。
pub(super) struct Copier<'a, 'p> {
    pkg: &'a Package<'p>,
    graph: &'a Graph,
    overrides: &'a HashMap<String, String>,
    patched: &'a HashMap<String, String>,
    table_id: u32,
    taken: HashSet<String>,
    blocks: BTreeSet<u32>,
    pub(super) chart_refs: HashMap<String, String>,
    next_chart: usize,
}

/// 复制一张表时的上下文：新部件取名、这张表的旧名和新名。
struct Job<'j> {
    new_name: &'j mut dyn FnMut(&str, &str, &str) -> String,
    from: &'j str,
    to: &'j str,
    out: Copied,
    /// 复制过的图表里有几张改指了新表。
    pointed: usize,
}

/// `xl/charts/chart3.xml` → (`chart`, `xml`)。
fn stem_of(path: &str) -> (String, String) {
    let file = path.rsplit('/').next().unwrap_or(path);
    let (stem, ext) = file.rsplit_once('.').unwrap_or((file, "bin"));
    (
        stem.trim_end_matches(|c: char| c.is_ascii_digit())
            .to_string(),
        ext.to_string(),
    )
}

fn rel_xml(rel: &Rel, target: &str) -> String {
    if rel.external {
        format!(
            "<Relationship Id=\"{}\" Type=\"{}\" Target=\"{}\" TargetMode=\"External\"/>",
            esc_attr(&rel.id),
            esc_attr(&rel.ty),
            esc_attr(target)
        )
    } else {
        format!(
            "<Relationship Id=\"{}\" Type=\"{}\" Target=\"{}\"/>",
            esc_attr(&rel.id),
            esc_attr(&rel.ty),
            esc_attr(target)
        )
    }
}

impl<'a, 'p> Copier<'a, 'p> {
    /// `names` 是工作簿里定义的名称（表格对象不能和它们重名）。
    pub(super) fn new(
        pkg: &'a Package<'p>,
        graph: &'a Graph,
        overrides: &'a HashMap<String, String>,
        patched: &'a HashMap<String, String>,
        names: &[String],
    ) -> Result<Copier<'a, 'p>> {
        let mut table_id = 0;
        let mut taken: HashSet<String> = names.iter().map(|n| key(n)).collect();
        let mut blocks = BTreeSet::new();
        for (part, kind) in graph.kinds() {
            match kind.as_str() {
                "table" => {
                    if let Some(xml) = pkg.read(&part)?
                        && let Some((id, names)) = table_head(&xml)
                    {
                        table_id = table_id.max(id);
                        taken.extend(names.iter().map(|n| key(n)));
                    }
                }
                "vmlDrawing" => {
                    if let Some(xml) = pkg.read(&part)? {
                        blocks.extend(idmap_blocks(&xml));
                        blocks.extend(shape_ids(&xml).into_iter().map(|n| n / 1024));
                    }
                }
                _ => {}
            }
        }
        Ok(Copier {
            pkg,
            graph,
            overrides,
            patched,
            table_id,
            taken,
            blocks,
            chart_refs: HashMap::new(),
            next_chart: 0,
        })
    }

    /// 改名、改指向以前的部件文字（这一批改名换过表名的用换过的）。
    fn text(&self, part: &str) -> Result<String> {
        match self.patched.get(part) {
            Some(x) => Ok(x.clone()),
            None => self.pkg.read(part)?.ok_or_else(damaged),
        }
    }

    /// 复制 `src_part`（原表，改完以后叫 `from`）成新表 `to` 的部件 `part`，`xml` 是新表的 XML（已经去掉代码名、
    /// 换好选中）；`new_name(目录, 名字, 扩展名)` 取没用过的部件名。
    pub(super) fn copy(
        &mut self,
        src_part: &str,
        part: &str,
        from: &str,
        to: &str,
        xml: String,
        new_name: &mut dyn FnMut(&str, &str, &str) -> String,
    ) -> Result<Copied> {
        let mut job = Job {
            new_name,
            from,
            to,
            out: Copied::default(),
            pointed: 0,
        };
        let mut rels = String::new();
        for rel in self.graph.rels.get(src_part).into_iter().flatten() {
            rels.push_str(&self.link(&mut job, part, rel)?);
        }
        let mut xml = xml;
        if !job.out.tables.is_empty() {
            let renames = job.out.tables.clone();
            if let Some(new) = scan::visit(Kind::Worksheet, &xml, &mut |_, text| {
                renamed_tables(text, &renames)
            })
            .map_err(|()| damaged())?
            {
                xml = new;
            }
        }
        job.out.xml = xml;
        job.out.rels = rels;
        Ok(job.out)
    }

    /// 新部件 `owner` 的一条关系：外部的照抄，共用的指着原部件，别的复制一份再指过去。
    fn link(&mut self, job: &mut Job<'_>, owner: &str, rel: &Rel) -> Result<String> {
        if rel.external {
            return Ok(rel_xml(rel, &rel.target));
        }
        // 共用的数据，和图形上跳到工作簿里某处的超链接（`#表!A1`，不是部件）：指着原来的
        if SHARED.contains(&rel.kind.as_str()) || rel.kind == "hyperlink" {
            return Ok(rel_xml(rel, &relative(owner, &rel.target)));
        }
        if !COPIED.contains(&rel.kind.as_str()) {
            return Err(damaged());
        }
        let copy = self.part(job, &rel.target, &rel.kind)?;
        Ok(rel_xml(rel, &relative(owner, &copy)))
    }

    /// 复制一个部件（和它下面的关系），交回新名字。
    fn part(&mut self, job: &mut Job<'_>, src: &str, kind: &str) -> Result<String> {
        let (stem, ext) = stem_of(src);
        let copy = (job.new_name)(dir_of(src), &stem, &ext);
        if let Some(ct) = self.overrides.get(&key(src)) {
            job.out.types.push((copy.clone(), ct.clone()));
        }
        let body = match kind {
            "chart" | "chartEx" => {
                let xml = self.text(src)?;
                let (from, to) = (job.from.to_string(), job.to.to_string());
                let mut missing = false;
                let mut copied = HashMap::new();
                let result = scan::visit(Kind::Chart, &xml, &mut |_, text| {
                    let rename = |n: &str| (key(n) == key(&from)).then(|| to.clone());
                    let id = key(text.trim());
                    if kind == "chartEx" && id.starts_with("_xlchart.") {
                        let Some(formula) = self.chart_refs.get(&id) else {
                            missing = true;
                            return None;
                        };
                        let name = copied.entry(id).or_insert_with(|| {
                            let name = loop {
                                let name = format!("_xlchart.v1.{}", self.next_chart);
                                self.next_chart += 1;
                                if self.taken.insert(key(&name)) {
                                    break name;
                                }
                            };
                            let dest =
                                refs::renamed(formula, &rename).unwrap_or_else(|| formula.clone());
                            job.out.chart_names.push((name.clone(), dest));
                            name
                        });
                        return Some(name.clone());
                    }
                    refs::renamed(text, &rename)
                })
                .map_err(|()| damaged())?;
                if missing {
                    return Err(damaged());
                }
                match result {
                    Some(new) => {
                        job.pointed += 1;
                        NewPart::Text(new)
                    }
                    None => NewPart::Text(xml),
                }
            }
            "drawing" => {
                // 图表在 drawing 里的先后就是这张表上的编号（组合里的也算）
                let xml = self.text(src)?;
                let order = chart_rids(&xml);
                let mut by_rid: HashMap<String, bool> = HashMap::new();
                let mut rels = String::new();
                for rel in self.graph.rels.get(src).into_iter().flatten() {
                    let n = job.pointed;
                    rels.push_str(&self.link(job, &copy, rel)?);
                    if matches!(rel.kind.as_str(), "chart" | "chartEx") {
                        by_rid.insert(rel.id.clone(), job.pointed > n);
                    }
                }
                for (k, rid) in order.iter().enumerate() {
                    if by_rid.get(rid).copied().unwrap_or(false) {
                        job.out.charts.push(k + 1);
                    }
                }
                self.rels_part(job, &copy, rels);
                job.out.parts.push((copy.clone(), NewPart::Text(xml)));
                return Ok(copy);
            }
            "vmlDrawing" => NewPart::Text(self.vml(&self.text(src)?)),
            "table" => NewPart::Text(self.table(job, &self.text(src)?)?),
            _ => NewPart::Raw(src.to_string()),
        };
        let mut rels = String::new();
        for rel in self.graph.rels.get(src).into_iter().flatten() {
            rels.push_str(&self.link(job, &copy, rel)?);
        }
        self.rels_part(job, &copy, rels);
        job.out.parts.push((copy.clone(), body));
        Ok(copy)
    }

    fn rels_part(&self, job: &mut Job<'_>, part: &str, rels: String) {
        if !rels.is_empty() {
            job.out.parts.push((
                rels_of(part),
                NewPart::Text(format!(
                    "{DECL}<Relationships xmlns=\"{PKG_REL}\">{rels}</Relationships>"
                )),
            ));
        }
    }

    /// VML：每个用到的块换成整份没用过的块，`o:idmap` 和图形编号跟着换。
    fn vml(&mut self, xml: &str) -> String {
        let mut old: BTreeSet<u32> = idmap_blocks(xml).into_iter().collect();
        old.extend(shape_ids(xml).into_iter().map(|n| n / 1024));
        let mut map: HashMap<u32, u32> = HashMap::new();
        for b in old {
            let mut n = 1;
            while self.blocks.contains(&n) {
                n += 1;
            }
            self.blocks.insert(n);
            map.insert(b, n);
        }
        // 图形编号
        let mut out = String::with_capacity(xml.len());
        let mut i = 0;
        while let Some(k) = xml[i..].find("_x0000_s") {
            let at = i + k + 8;
            out.push_str(&xml[i..at]);
            let n = xml[at..]
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(xml.len() - at);
            match xml[at..at + n].parse::<u32>() {
                Ok(v) => {
                    let b = map.get(&(v / 1024)).copied().unwrap_or(v / 1024);
                    out.push_str(&(b * 1024 + v % 1024).to_string());
                }
                Err(_) => out.push_str(&xml[at..at + n]),
            }
            i = at + n;
        }
        out.push_str(&xml[i..]);
        // o:idmap 的 data
        let xml = out;
        let mut r = Reader::from_str(&xml);
        r.config_mut().check_end_names = false;
        let mut patches: Vec<(usize, usize, String)> = vec![];
        loop {
            let at = r.buffer_position() as usize;
            match r.read_event() {
                Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == "idmap" => {
                    let end = r.buffer_position() as usize;
                    if let Some(d) = attr(&e, "data") {
                        let new: Vec<String> = d
                            .split(',')
                            .filter_map(|x| x.trim().parse::<u32>().ok())
                            .map(|b| map.get(&b).copied().unwrap_or(b).to_string())
                            .collect();
                        let tag = &xml[at..end];
                        patches.push((at, end, set_attr(tag, "data", Some(&new.join(",")))));
                    }
                }
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
        let mut out = String::with_capacity(xml.len());
        let mut last = 0;
        for (a, b, t) in patches {
            out.push_str(&xml[last..a]);
            out.push_str(&t);
            last = b;
        }
        out.push_str(&xml[last..]);
        out
    }

    /// 表格对象：新的 `id`、名字，计算列、汇总行里点到原名字的换掉。
    fn table(&mut self, job: &mut Job<'_>, xml: &str) -> Result<String> {
        let (_, names) = table_head(xml).ok_or_else(damaged)?;
        let old = names.last().cloned().ok_or_else(damaged)?;
        let new = fresh_table_name(&old, &self.taken);
        self.taken.insert(key(&new));
        self.table_id += 1;
        let id = self.table_id.to_string();
        let mut r = Reader::from_str(xml);
        let mut out = None;
        loop {
            let at = r.buffer_position() as usize;
            match r.read_event() {
                Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == "table" => {
                    let end = r.buffer_position() as usize;
                    let mut tag = set_attr(&xml[at..end], "id", Some(&id));
                    for a in ["name", "displayName"] {
                        if attr(&e, a).is_some() {
                            tag = set_attr(&tag, a, Some(&new));
                        }
                    }
                    out = Some(format!("{}{tag}{}", &xml[..at], &xml[end..]));
                    break;
                }
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
        let out = out.ok_or_else(damaged)?;
        let renames = vec![(old.clone(), new.clone())];
        let out = scan::visit(Kind::Table, &out, &mut |_, text| {
            renamed_tables(text, &renames)
        })
        .map_err(|()| damaged())?
        .unwrap_or(out);
        job.out.tables.push((old, new));
        Ok(out)
    }
}

/// 一段公式里点到这几个表格对象的换成新名字。
fn renamed_tables(text: &str, renames: &[(String, String)]) -> Option<String> {
    let mut now = text.to_string();
    let mut changed = false;
    for (old, new) in renames {
        if let Some(t) = rename_table(&now, old, new) {
            now = t;
            changed = true;
        }
    }
    changed.then_some(now)
}

/// drawing 里图表的关系号，照出现的先后（组合里的也算）。
fn chart_rids(xml: &str) -> Vec<String> {
    let mut out = vec![];
    let mut r = Reader::from_str(xml);
    r.config_mut().check_end_names = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == "chart" => {
                if let Some(id) = attr(&e, "id") {
                    out.push(id);
                }
            }
            Ok(Event::Eof) | Err(_) => return out,
            _ => {}
        }
    }
}

/// 复制会遇到的问题：(哪一种, 拒绝的话里的名字)。`None` 是能复制。
pub(super) fn problem(pkg: &Package<'_>, kind: &str, target: &str) -> Result<Option<String>> {
    let why = match kind {
        "pivotTable" => "数据透视表".to_string(),
        "threadedComment" => "新式批注".to_string(),
        "ctrlProp" => "控件".to_string(),
        "slicer" | "slicerCache" => "切片器".to_string(),
        "timeline" | "timelineCache" => "日程表".to_string(),
        "oleObject" | "package" => "嵌入的对象".to_string(),
        "chart" => {
            let xml = pkg.read(target)?.unwrap_or_default();
            if xml.contains("pivotSource>") || xml.contains("pivotSource ") {
                "数据透视图".to_string()
            } else {
                return Ok(None);
            }
        }
        "chartEx" => return Ok(None),
        "vmlDrawing" => {
            let xml = pkg.read(target)?.unwrap_or_default();
            if client_data_kinds(&xml).iter().any(|k| k != "Note") {
                "控件".to_string()
            } else {
                return Ok(None);
            }
        }
        k if COPIED.contains(&k) || SHARED.contains(&k) || k == "hyperlink" => return Ok(None),
        other => format!("Excel 的「{other}」对象"),
    };
    Ok(Some(why))
}

/// VML 里每个 `x:ClientData` 的 `ObjectType`。
fn client_data_kinds(xml: &str) -> Vec<String> {
    let mut out = vec![];
    let mut r = Reader::from_str(xml);
    r.config_mut().check_end_names = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == "ClientData" => {
                out.push(attr(&e, "ObjectType").unwrap_or_default());
            }
            Ok(Event::Eof) | Err(_) => return out,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stems_drop_the_number() {
        assert_eq!(
            stem_of("xl/printerSettings/printerSettings12.bin"),
            ("printerSettings".into(), "bin".into())
        );
    }

    #[test]
    fn table_names_get_the_smallest_free_number() {
        let taken: HashSet<String> = ["明细", "明细2", "sales2"].iter().map(|s| key(s)).collect();
        assert_eq!(fresh_table_name("明细", &taken), "明细3");
        assert_eq!(fresh_table_name("Sales", &taken), "Sales3");
        assert_eq!(fresh_table_name("表1", &taken), "表12");
        // 加了数字像格子地址的改加 `_`
        assert_eq!(fresh_table_name("AB", &taken), "AB_2");
        assert_eq!(fresh_table_name("R", &taken), "R_2");
    }

    #[test]
    fn vml_blocks_and_shape_ids_move_to_a_free_block() {
        let xml = r#"<xml><o:shapelayout v:ext="edit"><o:idmap v:ext="edit" data="1"/></o:shapelayout><v:shape id="_x0000_s1025" o:spid="_x0000_s1025"/><v:shape id="_x0000_s1026"/></xml>"#;
        assert_eq!(idmap_blocks(xml), vec![1]);
        assert_eq!(shape_ids(xml), vec![1025, 1025, 1026]);
    }
}
