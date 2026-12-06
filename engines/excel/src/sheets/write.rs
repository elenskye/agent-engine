//! 写出：读工作簿的表清单 → 排出改完以后的样子（`layout`）→ 查删表、跨表引用、复制的限制 → 改名换掉各处的表名
//! → 重写 workbook.xml、它的关系、内容类型、docProps/app.xml，加新表、复制的表，删掉删的表和它独有的部件。
//! 没动的部件按原压缩字节复制；去掉 calcChain、要求全量重算。

use super::SheetEdit;
use super::layout::{self, Layout, Origin, State};
use super::package::{Package, Rel, dir_of, relative, rels_of};
use super::refs;
use super::scan::{self, Kind, Site, set_attr};
use crate::edit::EditResult;
use crate::edit::ooxml::{NewCells, recalc};
use crate::xml::{attr, esc, esc_attr};
use crate::{Error, Open, Result};
use quick_xml::Reader;
use quick_xml::events::Event;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Cursor, Write};

const DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PKG_REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const WS_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet";
const WS_CT: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml";
/// 删表时可以跟着删的、表上的东西。别的（透视表、切片器……）拒绝。
const DELETABLE: &[&str] = &[
    "drawing",
    "vmlDrawing",
    "comments",
    "threadedComment",
    "printerSettings",
    "table",
    "image",
    "ctrlProp",
    "oleObject",
    "package",
    "hyperlink",
];

fn damaged() -> Error {
    Error::Damaged { part: "工作簿" }
}

/// `<sheets>` 里的一张表。
struct Entry {
    name: String,
    sheet_id: u32,
    state: State,
    rid: String,
    /// 原来的 `<sheet …/>`。
    raw: String,
    /// 关系的类型（`worksheet`、`chartsheet`…）。
    kind: String,
    part: Option<String>,
}

impl Entry {
    fn is_chart(&self) -> bool {
        self.kind == "chartsheet"
    }
    fn has_cells(&self) -> bool {
        matches!(
            self.kind.as_str(),
            "worksheet" | "xlMacrosheet" | "xlIntlMacrosheet" | "macrosheet" | "dialogsheet"
        )
    }
    fn label(&self) -> String {
        if self.is_chart() {
            format!("图表页「{}」", self.name)
        } else {
            format!("表「{}」", self.name)
        }
    }
}

/// 一个定义的名称。
struct NameEl {
    /// 整个元素。
    start: usize,
    end: usize,
    name: String,
    local: Option<usize>,
    /// 里面的公式文字（没反转义）。
    text: Option<(usize, usize)>,
}

#[derive(Default)]
struct Wb {
    entries: Vec<Entry>,
    sheets_inner: (usize, usize),
    views: Vec<(usize, usize)>,
    names: Vec<NameEl>,
    names_el: Option<(usize, usize)>,
    lock: bool,
    date1904: bool,
    sheet_tag: String,
    rid_key: String,
    main_ns: String,
    rel_ns: String,
}

fn parse_workbook(xml: &str) -> Result<Wb> {
    let mut wb = Wb {
        sheet_tag: "sheet".into(),
        rid_key: "r:id".into(),
        main_ns: MAIN.into(),
        rel_ns: REL_NS.into(),
        ..Wb::default()
    };
    let mut r = Reader::from_str(xml);
    let mut names_start = None;
    loop {
        let at = r.buffer_position() as usize;
        let event = r.read_event().map_err(|_| damaged())?;
        match &event {
            Event::Start(e) | Event::Empty(e) => {
                let pos = r.buffer_position() as usize;
                let empty = matches!(event, Event::Empty(_));
                match e.local_name().as_ref() {
                    "workbook" => {
                        let pfx = e
                            .name()
                            .as_ref()
                            .strip_suffix("workbook")
                            .unwrap_or("")
                            .to_string();
                        for a in e.attributes().flatten() {
                            let key = a.key.as_ref().to_string();
                            let value = a.value.to_string();
                            let own = if pfx.is_empty() {
                                "xmlns".to_string()
                            } else {
                                format!("xmlns:{}", &pfx[..pfx.len() - 1])
                            };
                            if key == own {
                                wb.main_ns = value;
                            } else if key.starts_with("xmlns:") && value.ends_with("/relationships")
                            {
                                wb.rel_ns = value;
                            }
                        }
                    }
                    "sheets" if !empty => wb.sheets_inner.0 = pos,
                    "sheet" => {
                        let raw_end = if empty {
                            pos
                        } else {
                            r.read_to_end(e.to_end().name()).map_err(|_| damaged())?;
                            r.buffer_position() as usize
                        };
                        let (Some(name), Some(rid)) = (attr(e, "name"), attr(e, "id")) else {
                            return Err(damaged());
                        };
                        wb.sheet_tag = e.name().as_ref().to_string();
                        if let Some(k) = e
                            .attributes()
                            .flatten()
                            .find(|a| a.key.local_name().as_ref() == "id")
                        {
                            wb.rid_key = k.key.as_ref().to_string();
                        }
                        let state = match attr(e, "state").as_deref() {
                            Some("hidden") => State::Hidden,
                            Some("veryHidden") => State::VeryHidden,
                            _ => State::Visible,
                        };
                        wb.entries.push(Entry {
                            name,
                            sheet_id: attr(e, "sheetId").and_then(|v| v.parse().ok()).unwrap_or(0),
                            state,
                            rid,
                            raw: xml[at..raw_end].to_string(),
                            kind: String::new(),
                            part: None,
                        });
                    }
                    "workbookView" => wb.views.push((at, pos)),
                    "definedNames" if empty => wb.names_el = Some((at, pos)),
                    "definedNames" => names_start = Some(at),
                    "definedName" => {
                        let name = attr(e, "name").unwrap_or_default();
                        let local = attr(e, "localSheetId").and_then(|v| v.parse().ok());
                        if empty {
                            wb.names.push(NameEl {
                                start: at,
                                end: pos,
                                name,
                                local,
                                text: None,
                            });
                        } else {
                            let span = r.read_to_end(e.to_end().name()).map_err(|_| damaged())?;
                            wb.names.push(NameEl {
                                start: at,
                                end: r.buffer_position() as usize,
                                name,
                                local,
                                text: Some((span.start as usize, span.end as usize)),
                            });
                        }
                    }
                    "workbookProtection" => {
                        wb.lock = matches!(attr(e, "lockStructure").as_deref(), Some("1" | "true"))
                    }
                    "workbookPr" => {
                        wb.date1904 = matches!(attr(e, "date1904").as_deref(), Some("1" | "true"))
                    }
                    _ => {}
                }
            }
            Event::End(e) => match e.local_name().as_ref() {
                "sheets" => wb.sheets_inner.1 = at,
                "definedNames" => {
                    if let Some(s) = names_start {
                        wb.names_el = Some((s, r.buffer_position() as usize));
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    if wb.entries.is_empty() || wb.sheets_inner.1 < wb.sheets_inner.0 {
        return Err(damaged());
    }
    Ok(wb)
}

fn key(name: &str) -> String {
    name.to_lowercase()
}

/// 扫各处表名时攒下的：删表被谁用到、跨几张表的引用、INDIRECT、改名换了几处。
struct Collector<'a> {
    old: &'a HashMap<String, usize>,
    deleted: &'a HashSet<usize>,
    renamed: &'a HashMap<usize, String>,
    /// 要删的表上的表格对象：小写名字 → 哪张表。
    tables: &'a HashMap<String, usize>,
    used: Vec<(usize, String)>,
    three_d: Vec<(usize, usize, String)>,
    indirect: usize,
    /// 字符串里写着要删、要改名的表名（`HYPERLINK("#表!A1")`）：(哪张表, 哪一处)。
    in_strings: Vec<(usize, String)>,
    changed: usize,
}

impl Collector<'_> {
    fn find(&self, name: &str) -> Option<usize> {
        self.old.get(&key(name)).copied()
    }

    fn map(&self, name: &str) -> Option<String> {
        self.find(name).and_then(|i| self.renamed.get(&i).cloned())
    }

    fn formula(&mut self, label: &str, text: &str) -> Option<String> {
        let s = refs::scan(text);
        if s.indirect {
            self.indirect += 1;
        }
        for name in &s.quoted {
            if let Some(i) = self.find(name)
                && (self.deleted.contains(&i) || self.renamed.contains_key(&i))
                && !self.in_strings.iter().any(|(j, l)| *j == i && l == label)
            {
                self.in_strings.push((i, label.to_string()));
            }
        }
        for p in &s.prefixes {
            let ids: Vec<Option<usize>> = p.names.iter().map(|n| self.find(n)).collect();
            if let [Some(a), Some(b)] = ids[..] {
                self.three_d.push((a, b, label.to_string()));
            }
            for i in ids.into_iter().flatten() {
                if self.deleted.contains(&i) {
                    self.used.push((i, label.to_string()));
                }
            }
        }
        for t in &s.tables {
            if let Some(&i) = self.tables.get(&key(t)) {
                self.used.push((i, format!("{label}（表格对象「{t}」）")));
            }
        }
        if self.renamed.is_empty() {
            return None;
        }
        let out = refs::renamed(text, &|n| self.map(n));
        if out.is_some() {
            self.changed += 1;
        }
        out
    }

    fn site(&mut self, host: &str, site: &Site, text: &str) -> Option<String> {
        let label = match site {
            Site::Cell(at) => format!("{host}{at} 的公式"),
            Site::Rule => format!("{host}的条件格式或数据验证"),
            Site::Link => format!("{host}的超链接"),
            Site::Chart => host.to_string(),
            Site::PivotSheet | Site::PivotName => host.to_string(),
            Site::TableFormula => format!("{host}的计算列"),
            Site::Shape => format!("{host}的图形或控件"),
        };
        match site {
            Site::PivotSheet => {
                let i = self.find(text)?;
                if self.deleted.contains(&i) {
                    self.used.push((i, label));
                }
                let new = self.renamed.get(&i).cloned();
                if new.is_some() {
                    self.changed += 1;
                }
                new
            }
            Site::PivotName => {
                if let Some(&i) = self.tables.get(&key(text)) {
                    self.used
                        .push((i, format!("{label}（表格对象「{text}」）")));
                }
                None
            }
            _ => self.formula(&label, text),
        }
    }
}

/// 新部件：写的文字，或照搬原包里某个部件的压缩字节。
enum NewPart {
    Text(String),
    Raw(String),
}

/// 照这批请求生成新文件；拒绝的原因进结果的 `rejected`。
pub(super) fn apply(bytes: &[u8], req: &SheetEdit, open: &Open<'_>) -> Result<EditResult> {
    let cancel = || -> Result<()> {
        if let Some(c) = open.cancel {
            c.check()?;
        }
        Ok(())
    };
    let pkg = Package::open(bytes, open.limits.max_part)?;
    let root = pkg.rels("")?;
    let wb_path = root
        .iter()
        .find(|r| r.kind == "officeDocument" && !r.external)
        .map_or_else(|| "xl/workbook.xml".to_string(), |r| r.target.clone());
    let wb_xml = pkg.read(&wb_path)?.ok_or_else(damaged)?;
    let mut wb = parse_workbook(&wb_xml)?;
    let mut report = EditResult::default();
    if wb.lock {
        report.rejected.push(
            "工作簿设了结构保护，不能增删、改名、挪动、隐藏工作表；请用户在 Excel 里取消「保护工作簿」再试".into(),
        );
        return Ok(report);
    }
    let graph = pkg.graph()?;
    cancel()?;
    let wb_rels: Vec<Rel> = graph.rels.get(&wb_path).cloned().unwrap_or_default();
    for e in &mut wb.entries {
        if let Some(rel) = wb_rels.iter().find(|r| r.id == e.rid) {
            e.kind = rel.kind.clone();
            if !rel.external && pkg.has(&rel.target) {
                e.part = Some(rel.target.clone());
            }
        }
        if e.kind.is_empty() {
            return Err(damaged());
        }
    }
    let entries = &wb.entries;
    let old: Vec<(String, State)> = entries.iter().map(|e| (e.name.clone(), e.state)).collect();
    let layout = match layout::plan(&old, req) {
        Ok(l) => l,
        Err(rejected) => {
            report.rejected = rejected;
            return Ok(report);
        }
    };
    let old_index: HashMap<String, usize> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| (key(&e.name), i))
        .collect();

    // ---- 删：表上的东西、它独有的部件 ----
    let deleted_parts: HashSet<String> = layout
        .deleted
        .iter()
        .filter_map(|&i| entries[i].part.clone())
        .collect();
    let kinds = graph.kinds();
    let mut deleted_tables: HashMap<String, usize> = HashMap::new();
    let mut deleted_list: Vec<usize> = layout.deleted.iter().copied().collect();
    deleted_list.sort_unstable();
    for &i in &deleted_list {
        let Some(part) = &entries[i].part else {
            continue;
        };
        for rel in graph.rels.get(part).into_iter().flatten() {
            if rel.external {
                continue;
            }
            if rel.kind == "pivotTable" {
                report.rejected.push(format!(
                    "{}上有数据透视表，删不了；请用户在 Excel 里删",
                    entries[i].label()
                ));
            } else if !DELETABLE.contains(&rel.kind.as_str()) {
                report.rejected.push(format!(
                    "{}上有 Excel 的「{}」对象，删不了；请用户在 Excel 里删",
                    entries[i].label(),
                    rel.kind
                ));
            } else if rel.kind == "table"
                && let Some(xml) = pkg.read(&rel.target)?
                && let Some(name) = table_name(&xml)
            {
                deleted_tables.insert(key(&name), i);
            }
        }
    }
    let calc_chain: Vec<&Rel> = wb_rels.iter().filter(|r| r.kind == "calcChain").collect();
    let mut removed: HashSet<String> = HashSet::new();
    if !deleted_parts.is_empty() {
        let after = graph.reach(&[""], &|from, rel| {
            from == wb_path && deleted_parts.contains(&rel.target)
        });
        let from: Vec<&str> = deleted_parts.iter().map(String::as_str).collect();
        let mut gone = graph.reach(&from, &|_, _| false);
        gone.extend(deleted_parts.iter().cloned());
        removed.extend(gone.into_iter().filter(|p| !after.contains(p)));
    }
    for rel in &calc_chain {
        removed.insert(rel.target.clone());
    }

    // ---- 复制：只复制普通工作表，表上不能有图表、批注、表格对象这些 ----
    for (k, c) in req.copy.iter().enumerate() {
        let e = &entries[layout.copy_source[k]];
        if !e.has_cells() || e.part.is_none() {
            report
                .rejected
                .push(format!("{}不是普通工作表，复制不了", e.label()));
            continue;
        }
        let mut why: Vec<String> = vec![];
        for rel in graph
            .rels
            .get(e.part.as_deref().unwrap_or(""))
            .into_iter()
            .flatten()
        {
            if rel.external || rel.kind == "printerSettings" {
                continue;
            }
            let reason = match rel.kind.as_str() {
                "drawing" => "图表或图片".to_string(),
                "vmlDrawing" | "comments" | "threadedComment" | "ctrlProp" => {
                    "批注或控件".to_string()
                }
                "table" => "表格对象".to_string(),
                "pivotTable" => "数据透视表".to_string(),
                "image" => "背景图".to_string(),
                "oleObject" | "package" => "嵌入的对象".to_string(),
                other => format!("Excel 的「{other}」对象"),
            };
            if !why.contains(&reason) {
                why.push(reason);
            }
        }
        if !why.is_empty() {
            report.rejected.push(format!(
                "{}有{}，复制不了（这一版不复制它们）；复制出来的「{}」请用户在 Excel 里做",
                e.label(),
                why.join("、"),
                c.name
            ));
        }
    }
    if !report.rejected.is_empty() {
        return Ok(report);
    }

    // ---- 各处的表名：查删表被谁用到、跨几张表的引用，改名时换掉 ----
    let mut patched: HashMap<String, String> = HashMap::new();
    let mut name_formulas: Vec<Option<String>> = vec![None; wb.names.len()];
    let mut col = Collector {
        old: &old_index,
        deleted: &layout.deleted,
        renamed: &layout.renamed,
        tables: &deleted_tables,
        used: vec![],
        three_d: vec![],
        indirect: 0,
        in_strings: vec![],
        changed: 0,
    };
    let reorders = !req.rename.is_empty()
        || !req.delete.is_empty()
        || !req.moves.is_empty()
        || !req.add.is_empty()
        || !req.copy.is_empty();
    if reorders {
        // 部件 → 哪类、在谁上面
        let mut targets: Vec<(String, Kind, String)> = vec![];
        let mut owner: HashMap<String, String> = HashMap::new();
        for e in entries.iter() {
            let Some(part) = &e.part else { continue };
            if removed.contains(part) {
                continue;
            }
            if e.has_cells() {
                targets.push((part.clone(), Kind::Worksheet, e.label()));
            }
            for p in graph.reach(&[part], &|_, _| false) {
                owner.entry(p).or_insert_with(|| e.label());
            }
        }
        let mut others: Vec<(&String, Kind)> = kinds
            .iter()
            .filter(|(p, _)| !removed.contains(*p) && pkg.has(p))
            .filter_map(|(p, k)| Kind::of_rel(k).map(|k| (p, k)))
            .collect();
        others.sort_by(|a, b| a.0.cmp(b.0));
        for (part, kind) in others {
            let on = owner.get(part);
            let host = match (kind, on) {
                (Kind::Chart, Some(o)) => format!("{o}上的图表"),
                (Kind::Chart, None) => "一个图表".into(),
                (Kind::PivotCache, Some(o)) => format!("{o}上数据透视表的数据源"),
                (Kind::PivotCache, None) => "数据透视表的数据源".into(),
                (Kind::Table, Some(o)) => format!("{o}上的表格对象"),
                (Kind::Table, None) => "表格对象".into(),
                (_, Some(o)) => o.clone(),
                (_, None) => "图形".into(),
            };
            targets.push((part.clone(), kind, host));
        }
        for (part, kind, host) in &targets {
            cancel()?;
            let Some(xml) = pkg.read(part)? else { continue };
            let out = scan::visit(*kind, &xml, &mut |site, text| col.site(host, site, text))
                .map_err(|()| Error::Damaged { part: "工作表" })?;
            if let Some(out) = out {
                patched.insert(part.clone(), out);
            }
        }
        for (k, n) in wb.names.iter().enumerate() {
            if n.local.is_some_and(|i| layout.deleted.contains(&i)) {
                continue;
            }
            let Some((a, b)) = n.text else { continue };
            let text = quick_xml::escape::unescape(&wb_xml[a..b]).map_err(|_| damaged())?;
            name_formulas[k] = col.formula(&format!("定义的名称「{}」", n.name), &text);
        }
    }
    let Collector {
        used,
        three_d,
        indirect,
        in_strings,
        changed,
        ..
    } = col;
    for &i in &deleted_list {
        let mut places: Vec<&str> = used
            .iter()
            .filter(|(j, _)| *j == i)
            .map(|(_, l)| l.as_str())
            .collect();
        let mut seen = HashSet::new();
        places.retain(|l| seen.insert(*l));
        if places.is_empty() {
            continue;
        }
        let total = places.len();
        let shown = places
            .iter()
            .take(5)
            .copied()
            .collect::<Vec<_>>()
            .join("、");
        let more = if total > 5 {
            format!("……共 {total} 处")
        } else {
            String::new()
        };
        report.rejected.push(format!(
            "{}被别处用到，删不了：{shown}{more}；先改掉这些引用再删",
            entries[i].label()
        ));
    }
    let mut seen_3d = HashSet::new();
    for (a, b, label) in &three_d {
        let (lo, hi) = ((*a).min(*b), (*a).max(*b));
        let span: Vec<Origin> = (lo..=hi).map(Origin::Old).collect();
        let (pa, pb) = (
            layout.position(Origin::Old(*a)),
            layout.position(Origin::Old(*b)),
        );
        let same = match (pa, pb) {
            (Some(x), Some(y)) => {
                let (x, y) = (x.min(y), x.max(y));
                let now: Vec<Origin> = layout.sheets[x..=y].iter().map(|s| s.origin).collect();
                now.len() == span.len() && now.iter().all(|o| span.contains(o))
            }
            _ => true, // 端点被删的已在上面拒绝
        };
        if !same && seen_3d.insert(label.clone()) {
            report.rejected.push(format!(
                "{label}跨几张表引用（「{}」到「{}」），这批改动会改变它包含哪些表；请先改掉这个引用",
                entries[*a].name, entries[*b].name
            ));
        }
    }

    // ---- 新表的格子 ----
    let final_names: HashSet<String> = layout.sheets.iter().map(|s| key(&s.name)).collect();
    let styles_rel = wb_rels.iter().find(|r| r.kind == "styles" && !r.external);
    let styles_xml = match styles_rel {
        Some(r) => pkg.read(&r.target)?,
        None => None,
    };
    let mut cells = match NewCells::new(styles_xml.as_deref(), wb.date1904) {
        Ok(c) => c,
        Err(why) => {
            report
                .rejected
                .push(format!("样式表读不懂（{why}），加不了新表"));
            return Ok(report);
        }
    };
    let mut new_rows: Vec<String> = vec![];
    for a in &req.add {
        cancel()?;
        let mut rows = a.rows.clone();
        let mut ok = true;
        for value in rows.iter_mut().flatten() {
            if !value.trim_start().starts_with('=') {
                continue;
            }
            for p in refs::scan(value).prefixes {
                for n in &p.names {
                    match old_index.get(&key(n)) {
                        Some(i) if layout.deleted.contains(i) => {
                            report
                                .rejected
                                .push(format!("新表「{}」的公式用到要删的表「{n}」", a.name));
                            ok = false;
                        }
                        Some(_) => {}
                        None if final_names.contains(&key(n)) => {}
                        None => {
                            report.rejected.push(format!(
                                "新表「{}」的公式里没有叫「{n}」的表（写改之前的表名）",
                                a.name
                            ));
                            ok = false;
                        }
                    }
                }
            }
            if let Some(new) = refs::renamed(value, &|n| {
                old_index
                    .get(&key(n))
                    .and_then(|i| layout.renamed.get(i).cloned())
            }) {
                *value = new;
            }
        }
        if !ok {
            continue;
        }
        match cells.rows(&a.name, &rows, open.cancel) {
            Ok(xml) => new_rows.push(xml),
            Err(why) => report.rejected.push(format!("新表「{}」{why}", a.name)),
        }
    }
    cancel()?;
    if !report.rejected.is_empty() {
        report.rejected.dedup();
        return Ok(report);
    }

    // ---- 活动的表 ----
    let view_tags: Vec<&str> = wb.views.iter().map(|&(a, b)| &wb_xml[a..b]).collect();
    let tab_of = |tag: &str, k: &str| {
        scan::value_span(tag, k)
            .and_then(|(a, b)| tag[a..b].parse::<usize>().ok())
            .unwrap_or(0)
    };
    let first_visible = layout
        .sheets
        .iter()
        .position(|s| s.state == State::Visible)
        .unwrap_or(0);
    let new_tab = |old_tab: usize| -> usize {
        match layout.position(Origin::Old(old_tab.min(entries.len() - 1))) {
            Some(p) if layout.sheets[p].state == State::Visible => p,
            _ => first_visible,
        }
    };
    let old_active = view_tags
        .first()
        .map_or(0, |t| tab_of(t, "activeTab"))
        .min(entries.len() - 1);
    let active = new_tab(old_active);
    if layout.position(Origin::Old(old_active)) != Some(active) {
        let why = if layout.deleted.contains(&old_active) {
            "要删"
        } else if layout.position(Origin::Old(old_active)).is_some() {
            "被隐藏"
        } else {
            "变了"
        };
        if why != "变了" {
            report.warnings.push(format!(
                "打开时显示的表「{}」{why}，改成显示「{}」",
                entries[old_active].name, layout.sheets[active].name
            ));
        }
    }

    // ---- 部件的名字、关系号、sheetId ----
    let mut taken: HashSet<String> = pkg.names.iter().map(|n| key(n)).collect();
    let ws_dir = entries
        .iter()
        .find(|e| e.kind == "worksheet")
        .and_then(|e| e.part.as_deref())
        .map_or_else(
            || format!("{}worksheets/", dir_of(&wb_path)),
            |p| dir_of(p).to_string(),
        );
    let mut new_name = |dir: &str, stem: &str, ext: &str| -> String {
        let mut k = 1;
        loop {
            let name = format!("{dir}{stem}{k}.{ext}");
            if taken.insert(key(&name)) {
                return name;
            }
            k += 1;
        }
    };
    let mut rid_n = wb_rels
        .iter()
        .filter_map(|r| r.id.strip_prefix("rId").and_then(|n| n.parse::<u32>().ok()))
        .max()
        .unwrap_or(0);
    let rids: HashSet<String> = wb_rels.iter().map(|r| r.id.clone()).collect();
    let mut next_rid = || loop {
        rid_n += 1;
        let id = format!("rId{rid_n}");
        if !rids.contains(&id) {
            return id;
        }
    };
    let mut sheet_id = entries.iter().map(|e| e.sheet_id).max().unwrap_or(0);
    let ws_type = wb_rels
        .iter()
        .find(|r| r.kind == "worksheet")
        .map_or(WS_TYPE.to_string(), |r| r.ty.clone());
    let types_xml = pkg.read("[Content_Types].xml")?.ok_or_else(damaged)?;
    let overrides = parse_overrides(&types_xml);

    let mut new_parts: Vec<(String, NewPart)> = vec![];
    let mut new_types: Vec<(String, String)> = vec![];
    let mut new_rels: Vec<String> = vec![];
    // 每张新表、复制的表：(Origin, 新部件, 关系号, sheetId)
    let mut fresh: HashMap<Origin, (String, String, u32)> = HashMap::new();
    for (pos, s) in layout.sheets.iter().enumerate() {
        let (part, xml) = match s.origin {
            Origin::Old(_) => continue,
            Origin::Add(k) => {
                let part = new_name(&ws_dir, "sheet", "xml");
                let tab = if pos == active {
                    " tabSelected=\"1\""
                } else {
                    ""
                };
                let rows = &new_rows[k];
                let xml = format!(
                    "{DECL}<worksheet xmlns=\"{}\" xmlns:r=\"{}\"><sheetViews><sheetView{tab} workbookViewId=\"0\"/></sheetViews><sheetFormatPr defaultRowHeight=\"15\"/><sheetData>{rows}</sheetData><pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/></worksheet>",
                    esc_attr(&wb.main_ns),
                    esc_attr(&wb.rel_ns)
                );
                (part, xml)
            }
            Origin::Copy(k) => {
                cancel()?;
                let src = &entries[layout.copy_source[k]];
                let src_part = src.part.as_deref().unwrap_or_default();
                let xml = match patched.get(src_part) {
                    Some(x) => x.clone(),
                    None => pkg.read(src_part)?.ok_or_else(damaged)?,
                };
                let xml = without_code_name(&xml);
                let xml = scan::with_tab(&xml, pos == active).unwrap_or(xml);
                let part = new_name(&ws_dir, "sheet", "xml");
                // 复制表自己的关系：外部的照抄，打印设置另存一份
                let mut rels = String::new();
                for rel in graph.rels.get(src_part).into_iter().flatten() {
                    if rel.external {
                        rels.push_str(&format!(
                            "<Relationship Id=\"{}\" Type=\"{}\" Target=\"{}\" TargetMode=\"External\"/>",
                            esc_attr(&rel.id),
                            esc_attr(&rel.ty),
                            esc_attr(&rel.target)
                        ));
                    } else {
                        let (stem, ext) = file_stem(&rel.target);
                        let copy = new_name(dir_of(&rel.target), &stem, &ext);
                        if let Some(ct) = overrides.get(&key(&rel.target)) {
                            new_types.push((copy.clone(), ct.clone()));
                        }
                        rels.push_str(&format!(
                            "<Relationship Id=\"{}\" Type=\"{}\" Target=\"{}\"/>",
                            esc_attr(&rel.id),
                            esc_attr(&rel.ty),
                            esc_attr(&relative(&part, &copy))
                        ));
                        new_parts.push((copy, NewPart::Raw(rel.target.clone())));
                    }
                }
                if !rels.is_empty() {
                    new_parts.push((
                        rels_of(&part),
                        NewPart::Text(format!(
                            "{DECL}<Relationships xmlns=\"{PKG_REL}\">{rels}</Relationships>"
                        )),
                    ));
                }
                (part, xml)
            }
        };
        let rid = next_rid();
        sheet_id += 1;
        new_rels.push(format!(
            "<Relationship Id=\"{rid}\" Type=\"{}\" Target=\"{}\"/>",
            esc_attr(&ws_type),
            esc_attr(&relative(&wb_path, &part))
        ));
        new_types.push((part.clone(), WS_CT.to_string()));
        fresh.insert(s.origin, (part.clone(), rid, sheet_id));
        new_parts.push((part, NewPart::Text(xml)));
    }

    // ---- 原来的表：选中的那张 ----
    for (pos, s) in layout.sheets.iter().enumerate() {
        let Origin::Old(i) = s.origin else { continue };
        let Some(part) = &entries[i].part else {
            continue;
        };
        let want = pos == active;
        let now = match patched.get(part) {
            Some(x) => scan::tab_selected(x),
            None => scan::tab_selected(&pkg.head(part, "sheetData")?.unwrap_or_default()),
        };
        if now == want {
            continue;
        }
        cancel()?;
        let xml = match patched.get(part) {
            Some(x) => x.clone(),
            None => pkg.read(part)?.ok_or_else(damaged)?,
        };
        if let Some(x) = scan::with_tab(&xml, want) {
            patched.insert(part.clone(), x);
        }
    }

    // ---- workbook.xml ----
    let mut sheets_xml = String::new();
    for s in &layout.sheets {
        let tag = match s.origin {
            Origin::Old(i) => {
                let e = &entries[i];
                let mut tag = e.raw.clone();
                if layout.renamed.contains_key(&i) {
                    tag = set_attr(&tag, "name", Some(&s.name));
                }
                if s.state != e.state {
                    let state = match s.state {
                        State::Visible => None,
                        State::Hidden => Some("hidden"),
                        State::VeryHidden => Some("veryHidden"),
                    };
                    tag = set_attr(&tag, "state", state);
                }
                tag
            }
            origin => {
                let (_, rid, id) = &fresh[&origin];
                format!(
                    "<{} name=\"{}\" sheetId=\"{id}\" {}=\"{rid}\"/>",
                    wb.sheet_tag,
                    esc_attr(&s.name),
                    wb.rid_key
                )
            }
        };
        sheets_xml.push_str(&tag);
    }
    let mut patches: Vec<(usize, usize, String)> =
        vec![(wb.sheets_inner.0, wb.sheets_inner.1, sheets_xml)];
    for (k, &(a, b)) in wb.views.iter().enumerate() {
        let tag = view_tags[k];
        let mut new = tag.to_string();
        let old_tab = tab_of(tag, "activeTab").min(entries.len() - 1);
        let tab = new_tab(old_tab);
        if tab != old_tab || scan::value_span(tag, "activeTab").is_some() {
            new = set_attr(
                &new,
                "activeTab",
                (tab != 0).then(|| tab.to_string()).as_deref(),
            );
        }
        if scan::value_span(tag, "firstSheet").is_some() {
            let first = tab_of(tag, "firstSheet").min(entries.len() - 1);
            let first = layout.position(Origin::Old(first)).map(|p| p.min(tab));
            new = set_attr(
                &new,
                "firstSheet",
                first.filter(|p| *p != 0).map(|p| p.to_string()).as_deref(),
            );
        }
        if new != tag {
            patches.push((a, b, new));
        }
    }
    if let Some((a, b)) = wb.names_el {
        let mut inner = String::new();
        let mut any = false;
        let mut dirty = false;
        for (k, n) in wb.names.iter().enumerate() {
            if n.local.is_some_and(|i| layout.deleted.contains(&i)) {
                dirty = true;
                continue;
            }
            let raw = &wb_xml[n.start..n.end];
            let local_pos = n.local.and_then(|i| layout.position(Origin::Old(i)));
            // 换掉里面的公式（开头的标签另改）
            let with_text = |f: &str| match n.text {
                Some((ta, tb)) => {
                    format!("{}{}{}", &wb_xml[n.start..ta], esc(f), &wb_xml[tb..n.end])
                }
                None => raw.to_string(),
            };
            let mut el = match &name_formulas[k] {
                Some(f) => with_text(f),
                None => raw.to_string(),
            };
            if let (Some(i), Some(p)) = (n.local, local_pos)
                && i != p
            {
                el = with_start_tag(&el, |t| set_attr(t, "localSheetId", Some(&p.to_string())));
            }
            dirty |= el != raw;
            inner.push_str(&el);
            any = true;
            // 复制的表带上原表的局部名称（打印区域、筛选……），指向原表的换成指向复制的表
            if let Some(i) = n.local {
                for (c, &src) in layout.copy_source.iter().enumerate() {
                    if src != i {
                        continue;
                    }
                    let Some(p) = layout.position(Origin::Copy(c)) else {
                        continue;
                    };
                    let el = match n.text {
                        Some((ta, tb)) => {
                            let text = quick_xml::escape::unescape(&wb_xml[ta..tb])
                                .map_err(|_| damaged())?;
                            let copy_name = &req.copy[c].name;
                            let f = refs::renamed(&text, &|name| match old_index.get(&key(name)) {
                                Some(&j) if j == src => Some(copy_name.clone()),
                                Some(j) => layout.renamed.get(j).cloned(),
                                None => None,
                            })
                            .unwrap_or_else(|| text.to_string());
                            with_text(&f)
                        }
                        None => raw.to_string(),
                    };
                    let el =
                        with_start_tag(&el, |t| set_attr(t, "localSheetId", Some(&p.to_string())));
                    inner.push_str(&el);
                    dirty = true;
                }
            }
        }
        if dirty {
            if any {
                let open_end = wb_xml[a..b].find('>').map_or(a, |i| a + i + 1);
                let close = wb_xml[a..b].rfind("</").map_or(b, |i| a + i);
                patches.push((open_end, close, inner));
            } else {
                patches.push((a, b, String::new()));
            }
        }
    }
    patches.sort_by_key(|p| p.0);
    let mut workbook = String::with_capacity(wb_xml.len() + 256);
    let mut last = 0;
    for (a, b, t) in &patches {
        workbook.push_str(&wb_xml[last..*a]);
        workbook.push_str(t);
        last = *b;
    }
    workbook.push_str(&wb_xml[last..]);
    let workbook = recalc(&workbook);

    // ---- 工作簿的关系、内容类型 ----
    let mut gone_ids: HashSet<String> = layout
        .deleted
        .iter()
        .map(|&i| entries[i].rid.clone())
        .collect();
    gone_ids.extend(calc_chain.iter().map(|r| r.id.clone()));
    let wb_rels_path = pkg.actual(&rels_of(&wb_path)).ok_or_else(damaged)?;
    let wb_rels_xml = pkg.read(&wb_rels_path)?.ok_or_else(damaged)?;
    let wb_rels_xml = edit_list(
        &wb_rels_xml,
        "Relationship",
        "Id",
        &|id| gone_ids.contains(id),
        &new_rels.concat(),
    );
    let mut removed_names: HashSet<String> = HashSet::new();
    for p in &removed {
        removed_names.insert(key(p));
        removed_names.insert(key(&rels_of(p)));
    }
    let types_add: String = new_types
        .iter()
        .map(|(p, ct)| {
            format!(
                "<Override PartName=\"/{}\" ContentType=\"{}\"/>",
                esc_attr(p),
                esc_attr(ct)
            )
        })
        .collect();
    let types_xml = edit_list(
        &types_xml,
        "Override",
        "PartName",
        &|p| removed_names.contains(&key(p.trim_start_matches('/'))),
        &types_add,
    );

    // ---- docProps/app.xml ----
    let app_path = root
        .iter()
        .find(|r| r.kind == "extended-properties" && !r.external)
        .map(|r| r.target.clone())
        .filter(|p| pkg.has(p));
    let mut replaced: HashMap<String, String> = patched;
    if let Some(app) = &app_path
        && let Some(xml) = pkg.read(app)?
        && let Some(new) = app_xml(&xml, entries, &layout)
    {
        replaced.insert(app.clone(), new);
    }
    if let (Some(r), Some(xml)) = (styles_rel, &styles_xml)
        && let Some(new) = cells.styles(xml)
    {
        replaced.insert(r.target.clone(), new);
    }
    replaced.insert(wb_path.clone(), workbook);
    replaced.insert(wb_rels_path, wb_rels_xml);
    replaced.insert(
        pkg.actual("[Content_Types].xml").unwrap_or_default(),
        types_xml,
    );

    // ---- 写包 ----
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| damaged())?;
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let fail = |_| Error::Damaged { part: "新文件" };
    for i in 0..zip.len() {
        cancel()?;
        let name = pkg.names[i].clone();
        if removed_names.contains(&key(&name)) {
            continue;
        }
        match replaced.get(&name) {
            Some(text) => {
                w.start_file(name, opts).map_err(fail)?;
                w.write_all(text.as_bytes()).map_err(|_| damaged())?;
            }
            None => {
                let f = zip.by_index_raw(i).map_err(|_| damaged())?;
                w.raw_copy_file(f).map_err(fail)?;
            }
        }
    }
    for (name, part) in new_parts {
        cancel()?;
        match part {
            NewPart::Text(text) => {
                w.start_file(name, opts).map_err(fail)?;
                w.write_all(text.as_bytes()).map_err(|_| damaged())?;
            }
            NewPart::Raw(src) => {
                let index = zip.index_for_name(&src).ok_or_else(damaged)?;
                let f = zip.by_index_raw(index).map_err(|_| damaged())?;
                w.raw_copy_file_rename(f, name).map_err(fail)?;
            }
        }
    }
    let out = w.finish().map_err(fail)?.into_inner();

    // ---- 预览 ----
    report.preview = preview(req, entries, &layout, changed);
    if indirect > 0 && !req.rename.is_empty() {
        report.warnings.push(format!(
            "有 {indirect} 处公式用了 INDIRECT：写在字符串里的表名没跟着改，请用户核对"
        ));
    }
    if indirect > 0 && !req.delete.is_empty() {
        report.warnings.push(format!(
            "有 {indirect} 处公式用了 INDIRECT：字符串里拼的表名认不出，要是点到删掉的表会变成 #REF!，请用户核对"
        ));
    }
    let mut hit: Vec<usize> = in_strings.iter().map(|(i, _)| *i).collect();
    hit.sort_unstable();
    hit.dedup();
    for i in hit {
        let places: Vec<&str> = in_strings
            .iter()
            .filter(|(j, _)| *j == i)
            .map(|(_, l)| l.as_str())
            .collect();
        let first = places[0];
        let count = places.len();
        let what = match layout.renamed.get(&i) {
            Some(new) if !layout.deleted.contains(&i) => format!("没跟着改成「{new}」"),
            _ => "表删掉后会失效".into(),
        };
        report.warnings.push(format!(
            "有 {count} 处字符串里写着表名「{}」（如{first}）：{what}，请用户核对",
            entries[i].name
        ));
    }
    report.warnings.extend(layout.warnings.iter().cloned());
    report.bytes = Some(out);
    Ok(report)
}

fn preview(req: &SheetEdit, entries: &[Entry], layout: &Layout, changed: usize) -> Vec<String> {
    let name = |s: &str| {
        let k = key(s);
        entries
            .iter()
            .find(|e| e.name == s)
            .or_else(|| entries.iter().find(|e| key(&e.name) == k))
            .map_or_else(|| s.to_string(), |e| e.name.clone())
    };
    let mut out = vec![];
    for d in &req.delete {
        out.push(format!("删除表「{}」", name(d)));
    }
    for r in &req.rename {
        out.push(format!("表「{}」改名为「{}」", name(&r.sheet), r.to));
    }
    if changed > 0 {
        out.push(format!(
            "公式、定义的名称、图表等 {changed} 处里的表名跟着改了"
        ));
    }
    for (k, c) in req.copy.iter().enumerate() {
        let pos = layout.position(Origin::Copy(k)).map_or(0, |p| p + 1);
        out.push(format!(
            "复制表「{}」为「{}」，放在第 {pos} 个",
            name(&c.sheet),
            c.name
        ));
    }
    for (k, a) in req.add.iter().enumerate() {
        let pos = layout.position(Origin::Add(k)).map_or(0, |p| p + 1);
        let rows = if a.rows.is_empty() {
            "空表".to_string()
        } else {
            format!("{} 行", a.rows.len())
        };
        out.push(format!("新建表「{}」（{rows}），放在第 {pos} 个", a.name));
    }
    for m in &req.moves {
        out.push(format!("表「{}」挪到第 {} 个", name(&m.sheet), m.to));
    }
    for h in &req.hide {
        out.push(format!("隐藏表「{}」", name(h)));
    }
    for s in &req.show {
        out.push(format!("取消隐藏表「{}」", name(s)));
    }
    let order: Vec<String> = layout
        .sheets
        .iter()
        .map(|s| match s.state {
            State::Visible => s.name.clone(),
            _ => format!("{}（隐藏）", s.name),
        })
        .collect();
    out.push(format!("改完以后表的顺序：{}", order.join("、")));
    out
}

/// 表格对象部件里的名字（`displayName`，没有就 `name`）。
fn table_name(xml: &str) -> Option<String> {
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == "table" => {
                return attr(&e, "displayName").or_else(|| attr(&e, "name"));
            }
            Ok(Event::Eof) | Err(_) => return None,
            _ => {}
        }
    }
}

/// 只改元素开头的标签（属性值里的 `>` 不算结尾）。
fn with_start_tag(el: &str, f: impl Fn(&str) -> String) -> String {
    let mut quote: Option<char> = None;
    for (i, c) in el.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '>') => return format!("{}{}", f(&el[..=i]), &el[i + 1..]),
            _ => {}
        }
    }
    el.to_string()
}

/// 复制的表去掉 VBA 的代码名（`sheetPr codeName`），免得和原表同名。
fn without_code_name(xml: &str) -> String {
    let mut r = Reader::from_str(xml);
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == "sheetPr" => {
                let end = r.buffer_position() as usize;
                let tag = &xml[at..end];
                let new = set_attr(tag, "codeName", None);
                return format!("{}{new}{}", &xml[..at], &xml[end..]);
            }
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == "sheetData" => {
                return xml.to_string();
            }
            Ok(Event::Eof) | Err(_) => return xml.to_string(),
            _ => {}
        }
    }
}

/// `xl/printerSettings/printerSettings1.bin` → (`printerSettings`, `bin`)。
fn file_stem(path: &str) -> (String, String) {
    let file = path.rsplit('/').next().unwrap_or(path);
    let (stem, ext) = file.rsplit_once('.').unwrap_or((file, "bin"));
    (
        stem.trim_end_matches(|c: char| c.is_ascii_digit())
            .to_string(),
        ext.to_string(),
    )
}

/// 内容类型里各部件的 Override：小写的部件路径（不带 `/`）→ 类型。
fn parse_overrides(xml: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == "Override" => {
                if let (Some(p), Some(ct)) = (attr(&e, "PartName"), attr(&e, "ContentType")) {
                    out.insert(key(p.trim_start_matches('/')), ct);
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

/// 列表式的部件（关系、内容类型）：去掉 `drop(属性值)` 为真的元素，在根元素末尾加上 `add`。
fn edit_list(
    xml: &str,
    local: &str,
    key_attr: &str,
    drop: &dyn Fn(&str) -> bool,
    add: &str,
) -> String {
    let mut spans: Vec<(usize, usize)> = vec![];
    let mut r = Reader::from_str(xml);
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event() {
            Ok(Event::Start(e)) if e.local_name().as_ref() == local => {
                let hit = attr(&e, key_attr).is_some_and(|v| drop(&v));
                if r.read_to_end(e.to_end().name()).is_err() {
                    break;
                }
                if hit {
                    spans.push((at, r.buffer_position() as usize));
                }
            }
            Ok(Event::Empty(e)) if e.local_name().as_ref() == local => {
                if attr(&e, key_attr).is_some_and(|v| drop(&v)) {
                    spans.push((at, r.buffer_position() as usize));
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    let mut out = xml.to_string();
    if !add.is_empty()
        && let Some(close) = out.rfind("</")
    {
        // 根元素的前缀（`x:Types` 这样写的）照搬给新加的元素
        let root = &out[close + 2..];
        let pfx = root
            .find(':')
            .filter(|i| root.find('>').is_some_and(|j| *i < j));
        let add = match pfx {
            Some(i) => add.replace(&format!("<{local} "), &format!("<{}:{local} ", &root[..i])),
            None => add.to_string(),
        };
        out.insert_str(close, &add);
    }
    for (a, b) in spans.into_iter().rev() {
        out.replace_range(a..b, "");
    }
    out
}

/// docProps/app.xml 里的表名清单跟着改。认不出的结构就把清单整个去掉（它们可有可无，Excel 存的时候会重写）。
/// 没变交 `None`。
fn app_xml(xml: &str, entries: &[Entry], layout: &Layout) -> Option<String> {
    #[derive(Default)]
    struct Spot {
        whole: (usize, usize),
        tag: String,
        values: Vec<String>,
        vt: String,
    }
    let mut heading: Option<Spot> = None;
    let mut titles: Option<Spot> = None;
    let mut r = Reader::from_str(xml);
    let mut current: Option<(bool, Spot)> = None;
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event() {
            Ok(Event::Start(e)) => match e.local_name().as_ref() {
                "HeadingPairs" | "TitlesOfParts" => {
                    let is_heading = e.local_name().as_ref() == "HeadingPairs";
                    current = Some((
                        is_heading,
                        Spot {
                            whole: (at, 0),
                            tag: e.name().as_ref().to_string(),
                            ..Spot::default()
                        },
                    ));
                }
                "vector" => {
                    if let Some((_, s)) = &mut current {
                        let name = e.name().as_ref().to_string();
                        s.vt = name.strip_suffix("vector").unwrap_or("").to_string();
                    }
                }
                "lpstr" | "i4" => {
                    if let Some((_, s)) = &mut current {
                        let Ok(span) = r.read_to_end(e.to_end().name()) else {
                            return None;
                        };
                        let text = quick_xml::escape::unescape(
                            &xml[span.start as usize..span.end as usize],
                        )
                        .map(|c| c.to_string())
                        .unwrap_or_default();
                        s.values.push(text);
                    }
                }
                _ => {}
            },
            Ok(Event::Empty(e)) if matches!(e.local_name().as_ref(), "lpstr" | "i4") => {
                if let Some((_, s)) = &mut current {
                    s.values.push(String::new());
                }
            }
            Ok(Event::End(e))
                if matches!(e.local_name().as_ref(), "HeadingPairs" | "TitlesOfParts") =>
            {
                if let Some((is_heading, mut s)) = current.take() {
                    s.whole.1 = r.buffer_position() as usize;
                    if is_heading {
                        heading = Some(s);
                    } else {
                        titles = Some(s);
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => return None,
            _ => {}
        }
    }
    let (heading, titles) = (heading?, titles?);
    let remove_both = || {
        let mut spans = [heading.whole, titles.whole];
        spans.sort_unstable();
        let mut out = xml.to_string();
        for (a, b) in spans.into_iter().rev() {
            out.replace_range(a..b, "");
        }
        Some(out)
    };
    // (类别名, 几项)
    let mut pairs: Vec<(String, usize)> = vec![];
    for chunk in heading.values.chunks(2) {
        let [label, n] = chunk else {
            return remove_both();
        };
        let Ok(n) = n.parse::<usize>() else {
            return remove_both();
        };
        pairs.push((label.clone(), n));
    }
    if pairs.iter().map(|p| p.1).sum::<usize>() != titles.values.len() {
        return remove_both();
    }
    let work: HashSet<&str> = entries
        .iter()
        .filter(|e| !e.is_chart())
        .map(|e| e.name.as_str())
        .collect();
    let chart: HashSet<&str> = entries
        .iter()
        .filter(|e| e.is_chart())
        .map(|e| e.name.as_str())
        .collect();
    let is_chart = |s: &layout::Final| match s.origin {
        Origin::Old(i) => entries[i].is_chart(),
        _ => false,
    };
    let old_index: HashMap<String, usize> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| (key(&e.name), i))
        .collect();
    let mut new_pairs: Vec<(String, Vec<String>)> = vec![];
    let mut at = 0;
    for (label, n) in &pairs {
        let part = &titles.values[at..at + n];
        at += n;
        let list: Vec<String> =
            if !part.is_empty() && part.iter().all(|t| work.contains(t.as_str())) {
                layout
                    .sheets
                    .iter()
                    .filter(|s| !is_chart(s))
                    .map(|s| s.name.clone())
                    .collect()
            } else if !part.is_empty() && part.iter().all(|t| chart.contains(t.as_str())) {
                layout
                    .sheets
                    .iter()
                    .filter(|s| is_chart(s))
                    .map(|s| s.name.clone())
                    .collect()
            } else {
                // 名称一类：`表!Print_Area`
                part.iter()
                    .filter(|t| {
                        !refs::scan(t).prefixes.iter().any(|p| {
                            p.names.iter().any(|n| {
                                old_index
                                    .get(&key(n))
                                    .is_some_and(|i| layout.deleted.contains(i))
                            })
                        })
                    })
                    .map(|t| {
                        refs::renamed(t, &|n| {
                            old_index
                                .get(&key(n))
                                .and_then(|i| layout.renamed.get(i).cloned())
                        })
                        .unwrap_or_else(|| t.clone())
                    })
                    .collect()
            };
        if !list.is_empty() {
            new_pairs.push((label.clone(), list));
        }
    }
    let new_titles: Vec<&String> = new_pairs.iter().flat_map(|p| &p.1).collect();
    if new_titles.iter().copied().eq(titles.values.iter()) && new_pairs.len() == pairs.len() {
        return None;
    }
    let vt = &heading.vt;
    let h: String = new_pairs
        .iter()
        .map(|(label, list)| {
            format!(
                "<{vt}variant><{vt}lpstr>{}</{vt}lpstr></{vt}variant><{vt}variant><{vt}i4>{}</{vt}i4></{vt}variant>",
                esc(label),
                list.len()
            )
        })
        .collect();
    let t: String = new_titles
        .iter()
        .map(|s| format!("<{vt}lpstr>{}</{vt}lpstr>", esc(s)))
        .collect();
    let mut spans: BTreeMap<usize, (usize, String)> = BTreeMap::new();
    spans.insert(
        heading.whole.0,
        (
            heading.whole.1,
            format!(
                "<{0}><{vt}vector size=\"{1}\" baseType=\"variant\">{h}</{vt}vector></{0}>",
                heading.tag,
                new_pairs.len() * 2
            ),
        ),
    );
    spans.insert(
        titles.whole.0,
        (
            titles.whole.1,
            format!(
                "<{0}><{vt}vector size=\"{1}\" baseType=\"lpstr\">{t}</{vt}vector></{0}>",
                titles.tag,
                new_titles.len()
            ),
        ),
    );
    let mut out = xml.to_string();
    for (a, (b, text)) in spans.into_iter().rev() {
        out.replace_range(a..b, &text);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::super::package::resolve;
    use super::*;

    #[test]
    fn list_parts_drop_and_add() {
        let xml = r#"<Relationships xmlns="x"><Relationship Id="rId1" Target="a"/><Relationship Id="rId2" Target="b"/></Relationships>"#;
        assert_eq!(
            edit_list(
                xml,
                "Relationship",
                "Id",
                &|id| id == "rId1",
                "<Relationship Id=\"rId3\"/>"
            ),
            r#"<Relationships xmlns="x"><Relationship Id="rId2" Target="b"/><Relationship Id="rId3"/></Relationships>"#
        );
        let types = r#"<x:Types xmlns:x="t"><x:Override PartName="/a"/></x:Types>"#;
        assert_eq!(
            edit_list(
                types,
                "Override",
                "PartName",
                &|_| false,
                "<Override PartName=\"/b\"/>"
            ),
            r#"<x:Types xmlns:x="t"><x:Override PartName="/a"/><x:Override PartName="/b"/></x:Types>"#
        );
        assert_eq!(
            file_stem("xl/printerSettings/printerSettings12.bin"),
            ("printerSettings".into(), "bin".into())
        );
        assert_eq!(
            resolve("xl/", "worksheets/sheet1.xml"),
            "xl/worksheets/sheet1.xml"
        );
    }
}
