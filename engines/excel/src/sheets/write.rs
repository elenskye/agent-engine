//! 写出：读工作簿的表清单 → 排出改完以后的样子（`layout`）→ 查删表、跨表引用、复制的限制 → 改名换掉各处的表名
//! → 重写 workbook.xml、它的关系、内容类型、docProps/app.xml，加新表、复制的表，删掉删的表和它独有的部件。
//! 没动的部件按原压缩字节复制；去掉 calcChain、要求全量重算。

use super::SheetEdit;
use super::copy::Copier;
use super::layout::{self, Layout, Origin, State};
use super::names::{self, NamePlan};
use super::refs::{self, NameRef, Scope};
use super::scan::{self, Kind, Site};
use crate::cancel::check;
use crate::edit::ooxml::{NewCells, recalc};
use crate::edit::{EditResult, Item, Kind as ItemKind, Report};
use crate::pkg::{Graph, NewPart, Package, Rel, Repack, dir_of, relative, rels_of, repack};
use crate::xml::{attr, esc, esc_attr, set_attr, value_span};
use crate::{Cancel, Error, Open, Result};
use quick_xml::Reader;
use quick_xml::events::Event;
use std::collections::{BTreeMap, HashMap, HashSet};

/// 参数的组照清单的先后（`items` 照它排）。
const GROUPS: [&str; 8] = [
    "add", "delete", "rename", "move", "hide", "show", "copy", "names",
];

use crate::pkg::{DECL, PKG_REL_NS as PKG_REL, REL_NS, damaged};
use crate::xmlns::MAIN;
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

/// 公式里的这个词是哪个原有的名称（见 [`Collector::name_of`]）。
fn name_of(
    old: &HashMap<String, usize>,
    name_index: &HashMap<(String, Option<usize>), usize>,
    r: &NameRef,
    ctx: Option<usize>,
) -> Option<usize> {
    let sheet = match &r.scope {
        Scope::Book => None,
        Scope::Sheet(s) => Some(*old.get(&key(s))?),
        Scope::Bare => ctx,
    };
    let k = names::key(&r.name);
    if let Some(i) = sheet
        && let Some(&n) = name_index.get(&(k.clone(), Some(i)))
    {
        return Some(n);
    }
    name_index.get(&(k, None)).copied()
}

/// 扫各处表名时攒下的：删表被谁用到、跨几张表的引用、INDIRECT、改名换了几处；名称改名、删除时一样。
struct Collector<'a> {
    old: &'a HashMap<String, usize>,
    /// 原有的名称：(小写名字, 局部的第几张表) → 第几个（内置的不算）。
    name_index: &'a HashMap<(String, Option<usize>), usize>,
    /// 原有名称的名字，照序号。
    name_list: &'a [String],
    plan: &'a NamePlan,
    /// 要删的名称被谁用到：(第几个名称, 哪一处)。
    used_names: Vec<(usize, String)>,
    /// 字符串里写着要改名、要删的名称：(第几个名称, 哪一处)。
    name_strings: Vec<(usize, String)>,
    /// 名称跟着改的：(在哪张表上，原来的第几张；没有是整份的, 第几个名称)。
    names_changed: Vec<(Option<usize>, usize)>,
    deleted: &'a HashSet<usize>,
    renamed: &'a HashMap<usize, String>,
    /// 要删的表上的表格对象：小写名字 → 哪张表。
    tables: &'a HashMap<String, usize>,
    used: Vec<(usize, String)>,
    three_d: Vec<(usize, usize, String)>,
    indirect: usize,
    /// 字符串里写着要删、要改名的表名（`HYPERLINK("#表!A1")`）：(哪张表, 哪一处)。
    in_strings: Vec<(usize, String)>,
    /// 表名跟着改的：(在哪张表上, 改名的是原来的第几张)。
    changed: Vec<(Option<usize>, usize)>,
}

impl Collector<'_> {
    fn find(&self, name: &str) -> Option<usize> {
        self.old.get(&key(name)).copied()
    }

    fn map(&self, name: &str) -> Option<String> {
        self.find(name).and_then(|i| self.renamed.get(&i).cloned())
    }

    /// 公式里的这个词是哪个原有的名称：写了表名的先找那张表的局部名称，`[0]!` 的只找整份的，没写的先找
    /// 所在表（`ctx`）的局部名称，再找整份的。
    fn name_of(&self, r: &NameRef, ctx: Option<usize>) -> Option<usize> {
        name_of(self.old, self.name_index, r, ctx)
    }

    /// 名称改名、删除：记下要删的被谁用到、字符串里写着的，换掉改名的。
    fn rename_names(&mut self, label: &str, text: &str, ctx: Option<usize>) -> Option<String> {
        if !self.plan.touches_formulas() {
            return None;
        }
        for r in refs::name_refs(text, self.name_list) {
            if let Some(n) = self.name_of(&r, ctx)
                && self.plan.deleted.contains(&n)
            {
                self.used_names.push((n, label.to_string()));
            }
        }
        for st in refs::scan(text).strings {
            let st = st.to_lowercase();
            for (k, name) in self.name_list.iter().enumerate() {
                if (self.plan.deleted.contains(&k) || self.plan.renamed.contains_key(&k))
                    && st.contains(&names::key(name))
                    && !self.name_strings.iter().any(|(j, l)| *j == k && l == label)
                {
                    self.name_strings.push((k, label.to_string()));
                }
            }
        }
        let this = &*self;
        let mut first = None;
        let out = refs::names_renamed(text, this.name_list, &mut |r| {
            let n = this.name_of(r, ctx)?;
            let new = this.plan.renamed.get(&n).cloned();
            if new.is_some() && first.is_none() {
                first = Some(n);
            }
            new
        });
        if out.is_some()
            && let Some(n) = first
        {
            self.names_changed.push((ctx, n));
        }
        out
    }

    /// 一处公式：`ctx` 是它在哪张表上（原来的第几张；定义的名称是它局部的那张）。先换名称，再换表名。
    fn formula(&mut self, label: &str, text: &str, ctx: Option<usize>) -> Option<String> {
        let named = self.rename_names(label, text, ctx);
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
            return named;
        }
        let out = refs::renamed(named.as_deref().unwrap_or(text), &|n| self.map(n));
        if out.is_some() {
            // 记到这一处点到的第一张改名的表上
            let hit = s
                .prefixes
                .iter()
                .flat_map(|p| p.names.iter())
                .filter_map(|n| self.find(n))
                .find(|i| self.renamed.contains_key(i))
                .or_else(|| self.renamed.keys().min().copied());
            if let Some(i) = hit {
                self.changed.push((ctx, i));
            }
        }
        out.or(named)
    }

    fn site(&mut self, host: &str, ctx: Option<usize>, site: &Site, text: &str) -> Option<String> {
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
                    self.changed.push((ctx, i));
                }
                new
            }
            Site::PivotName => {
                if let Some(&i) = self.tables.get(&key(text)) {
                    self.used
                        .push((i, format!("{label}（表格对象「{text}」）")));
                }
                // 数据源是定义的名称（整份的）时跟着改名、删除
                let r = NameRef {
                    start: 0,
                    end: text.len(),
                    name: text.to_string(),
                    scope: Scope::Book,
                };
                let n = self.name_of(&r, None)?;
                if self.plan.deleted.contains(&n) {
                    self.used_names.push((n, label));
                }
                let new = self.plan.renamed.get(&n).cloned();
                if new.is_some() {
                    self.names_changed.push((ctx, n));
                }
                new
            }
            _ => self.formula(&label, text, ctx),
        }
    }
}

/// 照这批请求生成新文件；拒绝的原因进结果的 `rejected`。各步见下面的函数，按先后：删表的限制 → 复制的限制 →
/// 各处的表名 → 新表的格子 → 活动的表 → 新部件 → 原来的表选中哪张 → workbook.xml → 关系和内容类型 →
/// app.xml → 写包 → 预览和提醒。
pub(super) fn apply(bytes: &[u8], req: &SheetEdit, open: &Open<'_>) -> Result<EditResult> {
    let cancel = open.cancel;
    let pkg = Package::open(bytes, open.limits.max_part)?;
    let root = pkg.rels("")?;
    let wb_path = root
        .iter()
        .find(|r| r.kind == "officeDocument" && !r.external)
        .map_or_else(|| "xl/workbook.xml".to_string(), |r| r.target.clone());
    let wb_xml = pkg.read(&wb_path)?.ok_or_else(damaged)?;
    let mut wb = parse_workbook(&wb_xml)?;
    if wb.lock {
        let mut report = Report::default();
        report.reject_all(
            "工作簿设了结构保护，不能增删、改名、挪动、隐藏工作表；请用户在 Excel 里取消「保护工作簿」再试",
        );
        return Ok(report.into_result());
    }
    let graph = pkg.graph()?;
    check(cancel)?;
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
    let mut layout = match layout::plan(&old, req) {
        Ok(l) => l,
        Err(rejected) => return Ok(rejected.ordered_result(&GROUPS)),
    };
    let mut report = std::mem::take(&mut layout.report);
    let old_index: HashMap<String, usize> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| (key(&e.name), i))
        .collect();

    // 定义的名称
    let existing: Vec<names::Existing> = wb
        .names
        .iter()
        .map(|n| names::Existing {
            name: n.name.clone(),
            local: n.local,
        })
        .collect();
    let name_plan = if req.names.is_empty() {
        NamePlan::default()
    } else {
        if !req.delete.is_empty() || !req.copy.is_empty() {
            report.reject_all(
                "names 不能和删表（delete）、复制表（copy）同一批：局部名称会跟着表删、跟着表复制，请分两批提交",
            );
            return Ok(report.ordered_result(&GROUPS));
        }
        let sheet_names: Vec<String> = entries.iter().map(|e| e.name.clone()).collect();
        let mut plan = names::plan(&existing, &sheet_names, &req.names, &layout);
        report.append(std::mem::take(&mut plan.report));
        if report.is_rejected() {
            return Ok(report.ordered_result(&GROUPS));
        }
        plan
    };
    let mut name_index: HashMap<(String, Option<usize>), usize> = HashMap::new();
    for (k, n) in wb.names.iter().enumerate() {
        if !(n.name.len() > 6
            && n.name
                .get(..6)
                .is_some_and(|p| p.eq_ignore_ascii_case("_xlnm.")))
        {
            name_index
                .entry((names::key(&n.name), n.local))
                .or_insert(k);
        }
    }
    let name_list: Vec<String> = wb.names.iter().map(|n| n.name.clone()).collect();

    let gone = removals(
        &pkg,
        &graph,
        entries,
        &layout,
        &wb_path,
        &wb_rels,
        &mut report,
    )?;
    copy_problems(&pkg, req, entries, &layout, &graph, &mut report)?;
    if report.is_rejected() {
        return Ok(report.ordered_result(&GROUPS));
    }

    // 各处的表名：查删表被谁用到、跨几张表的引用，改名时换掉
    let mut patched: HashMap<String, String> = HashMap::new();
    let mut name_formulas: Vec<Option<String>> = vec![None; wb.names.len()];
    let mut col = Collector {
        old: &old_index,
        name_index: &name_index,
        name_list: &name_list,
        plan: &name_plan,
        used_names: vec![],
        name_strings: vec![],
        names_changed: vec![],
        deleted: &layout.deleted,
        renamed: &layout.renamed,
        tables: &gone.tables,
        used: vec![],
        three_d: vec![],
        indirect: 0,
        in_strings: vec![],
        changed: vec![],
    };
    let reorders = !req.rename.is_empty()
        || !req.delete.is_empty()
        || !req.moves.is_empty()
        || !req.add.is_empty()
        || !req.copy.is_empty()
        || name_plan.touches_formulas();
    if reorders {
        let sites = Sites {
            pkg: &pkg,
            graph: &graph,
            entries,
            removed: &gone.parts,
            cancel,
        };
        sites.rename(&mut col, &mut patched)?;
        for (k, n) in wb.names.iter().enumerate() {
            if n.local.is_some_and(|i| layout.deleted.contains(&i))
                || name_plan.deleted.contains(&k)
                || name_plan.refers.contains_key(&k)
            {
                continue;
            }
            let Some((a, b)) = n.text else { continue };
            let text = quick_xml::escape::unescape(&wb_xml[a..b]).map_err(|_| damaged())?;
            name_formulas[k] = col.formula(&format!("定义的名称「{}」", n.name), &text, n.local);
        }
    }
    // 新的指向：里面的表名、名称也写改之前的，一起换
    let mut refers: HashMap<usize, String> = HashMap::new();
    for (&k, text) in &name_plan.refers {
        let label = format!("定义的名称「{}」", wb.names[k].name);
        let new = col.formula(&label, text, wb.names[k].local);
        refers.insert(k, new.unwrap_or_else(|| text.clone()));
    }
    let mut added_texts: Vec<String> = vec![];
    for a in &name_plan.added {
        let label = format!("定义的名称「{}」", a.name);
        let new = col.formula(&label, &a.text, a.local);
        added_texts.push(new.unwrap_or_else(|| a.text.clone()));
    }
    let Collector {
        used,
        three_d,
        indirect,
        in_strings,
        changed,
        used_names,
        name_strings,
        names_changed,
        ..
    } = col;
    refuse_used(&gone.list, &used, entries, &layout, &mut report);
    refuse_used_names(&name_plan, &used_names, &name_list, &mut report);
    refuse_spans(&three_d, &layout, entries, &mut report);

    // 新表的格子
    let styles_rel = wb_rels.iter().find(|r| r.kind == "styles" && !r.external);
    let styles_xml = match styles_rel {
        Some(r) => pkg.read(&r.target)?,
        None => None,
    };
    let mut cells = match NewCells::new(styles_xml.as_deref(), wb.date1904) {
        Ok(c) => c,
        Err(why) => {
            report.reject_all(format!("样式表读不懂（{why}），加不了新表"));
            return Ok(report.ordered_result(&GROUPS));
        }
    };
    let new_names = NewNames {
        index: &name_index,
        list: &name_list,
        plan: &name_plan,
    };
    let new_rows = new_sheet_rows(
        req,
        &old_index,
        &layout,
        &new_names,
        &mut cells,
        cancel,
        &mut report,
    )?;
    check(cancel)?;
    if report.is_rejected() {
        report.dedup_rejected();
        return Ok(report.ordered_result(&GROUPS));
    }

    let view_tags: Vec<&str> = wb.views.iter().map(|&(a, b)| &wb_xml[a..b]).collect();
    let tabs = Tabs::new(&layout, entries.len());
    let active = tabs.active(&view_tags, entries, &mut report);
    let added = Added::build(
        &pkg, &graph, &wb, &wb_path, &wb_rels, &layout, &new_rows, &patched, active, cancel,
    )?;
    select_active(&pkg, entries, &layout, active, &mut patched, cancel)?;
    let workbook = workbook_xml(
        &wb,
        &wb_xml,
        &view_tags,
        &tabs,
        &layout,
        &added,
        &name_formulas,
        req,
        &old_index,
        &NameOut {
            plan: &name_plan,
            refers: &refers,
            added: &added_texts,
        },
    )?;

    // 工作簿的关系、内容类型
    let mut gone_ids: HashSet<String> = layout
        .deleted
        .iter()
        .map(|&i| entries[i].rid.clone())
        .collect();
    gone_ids.extend(gone.calc_chain.iter().map(|r| r.id.clone()));
    let wb_rels_path = pkg.actual(&rels_of(&wb_path)).ok_or_else(damaged)?;
    let wb_rels_xml = pkg.read(&wb_rels_path)?.ok_or_else(damaged)?;
    let wb_rels_xml = edit_list(
        &wb_rels_xml,
        "Relationship",
        "Id",
        &|id| gone_ids.contains(id),
        &added.rels.concat(),
    );
    let mut removed_names: HashSet<String> = HashSet::new();
    for p in &gone.parts {
        removed_names.insert(key(p));
        removed_names.insert(key(&rels_of(p)));
    }
    let types_add: String = added
        .types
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
        &added.types_xml,
        "Override",
        "PartName",
        &|p| removed_names.contains(&key(p.trim_start_matches('/'))),
        &types_add,
    );

    // docProps/app.xml
    let app_path = root
        .iter()
        .find(|r| r.kind == "extended-properties" && !r.external)
        .map(|r| r.target.clone())
        .filter(|p| pkg.has(p));
    let mut replaced: HashMap<String, String> = patched;
    if let Some(app) = &app_path
        && let Some(xml) = pkg.read(app)?
        && let Some(new) = app_xml(&xml, entries, &layout, &existing, &name_plan)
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

    let out = repack(
        bytes,
        Repack {
            replaced,
            removed: removed_names,
            created: added.parts,
        },
        cancel,
    )?;

    let macros = pkg
        .rels(&wb_path)?
        .iter()
        .any(|r| !r.external && r.kind == "vbaProject");
    preview(
        req,
        entries,
        &layout,
        &changed,
        &added.copies,
        macros,
        &mut report,
    );
    name_follows(&name_plan, &name_list, entries, &names_changed, &mut report);
    report.order(&GROUPS);
    let order: Vec<String> = layout
        .sheets
        .iter()
        .map(|s| match s.state {
            State::Visible => s.name.clone(),
            _ => format!("{}（隐藏）", s.name),
        })
        .collect();
    report.summary(format!("改完以后表的顺序：{}", order.join("、")));
    warn_strings(req, entries, &layout, indirect, &in_strings, &mut report);
    warn_names(&name_plan, &name_list, indirect, &name_strings, &mut report);
    report.bytes = Some(out);
    Ok(report.into_result())
}

/// 跟着改的按在哪张表上并成一条：(在哪张表上, 几处)，整份的放最后。
fn by_host(hits: impl Iterator<Item = Option<usize>>) -> Vec<(Option<usize>, u64)> {
    let mut count: BTreeMap<(bool, usize), u64> = BTreeMap::new();
    for h in hits {
        *count.entry((h.is_none(), h.unwrap_or(0))).or_default() += 1;
    }
    count
        .into_iter()
        .map(|((none, i), n)| ((!none).then_some(i), n))
        .collect()
}

/// 「表「汇总」里 3 处」；整份的（定义的名称、没在哪张表上的图表这类）写「工作簿里」。
fn host_text(entries: &[Entry], host: Option<usize>, n: u64) -> (String, String) {
    match host {
        Some(i) => (
            entries[i].name.clone(),
            format!("表「{}」里 {n} 处", entries[i].name),
        ),
        None => (
            String::new(),
            format!("工作簿里 {n} 处（定义的名称、图表这类）"),
        ),
    }
}

/// 名称改名后公式里跟着改的：一张表一条，挂在那一项名称上。
fn name_follows(
    plan: &NamePlan,
    name_list: &[String],
    entries: &[Entry],
    changed: &[(Option<usize>, usize)],
    report: &mut Report,
) {
    let mut ks: Vec<usize> = changed.iter().map(|c| c.1).collect();
    ks.sort_unstable();
    ks.dedup();
    for k in ks {
        let (Some(&j), Some(new)) = (plan.ops.get(&k), plan.renamed.get(&k)) else {
            continue;
        };
        let old = &name_list[k];
        for (host, n) in by_host(changed.iter().filter(|c| c.1 == k).map(|c| c.0)) {
            let (at, place) = host_text(entries, host, n);
            report.follow(
                layout::item("names", j, &at)
                    .before(old.clone())
                    .after(new.clone())
                    .many(n),
                format!("{place}的名称「{old}」跟着改成「{new}」"),
            );
        }
    }
}

/// 删表要去掉的：要删的表上的表格对象（小写名字 → 哪张表）、要删的表（照号排）、计算链的关系、只有它们用到的部件。
struct Removals {
    tables: HashMap<String, usize>,
    list: Vec<usize>,
    calc_chain: Vec<Rel>,
    parts: HashSet<String>,
}

/// 删：表上的东西删得了吗，它独有的部件（别的表、工作簿都走不到的）跟着删；计算链也去掉。
fn removals(
    pkg: &Package,
    graph: &Graph,
    entries: &[Entry],
    layout: &Layout,
    wb_path: &str,
    wb_rels: &[Rel],
    report: &mut Report,
) -> Result<Removals> {
    let deleted_parts: HashSet<String> = layout
        .deleted
        .iter()
        .filter_map(|&i| entries[i].part.clone())
        .collect();
    let mut tables: HashMap<String, usize> = HashMap::new();
    let mut list: Vec<usize> = layout.deleted.iter().copied().collect();
    list.sort_unstable();
    for &i in &list {
        let Some(part) = &entries[i].part else {
            continue;
        };
        let it = || layout::item("delete", layout.deleted_op[&i], &entries[i].name);
        for rel in graph.rels.get(part).into_iter().flatten() {
            if rel.external {
                continue;
            }
            if rel.kind == "pivotTable" {
                report.reject(
                    it(),
                    format!(
                        "{}上有数据透视表，删不了；请用户在 Excel 里删",
                        entries[i].label()
                    ),
                );
            } else if !DELETABLE.contains(&rel.kind.as_str()) {
                report.reject(
                    it(),
                    format!(
                        "{}上有 Excel 的「{}」对象，删不了；请用户在 Excel 里删",
                        entries[i].label(),
                        rel.kind
                    ),
                );
            } else if rel.kind == "table"
                && let Some(xml) = pkg.read(&rel.target)?
                && let Some(name) = table_name(&xml)
            {
                tables.insert(key(&name), i);
            }
        }
    }
    let calc_chain: Vec<Rel> = wb_rels
        .iter()
        .filter(|r| r.kind == "calcChain")
        .cloned()
        .collect();
    let mut parts: HashSet<String> = HashSet::new();
    if !deleted_parts.is_empty() {
        let after = graph.reach(&[""], &|from, rel| {
            from == wb_path && deleted_parts.contains(&rel.target)
        });
        let from: Vec<&str> = deleted_parts.iter().map(String::as_str).collect();
        let mut gone = graph.reach(&from, &|_, _| false);
        gone.extend(deleted_parts.iter().cloned());
        parts.extend(gone.into_iter().filter(|p| !after.contains(p)));
    }
    for rel in &calc_chain {
        parts.insert(rel.target.clone());
    }
    Ok(Removals {
        tables,
        list,
        calc_chain,
        parts,
    })
}

/// 复制：只复制普通工作表；图表、图片、备注、表格对象跟着复制（`copy.rs`），透视表、新式批注、控件、切片器、
/// 日程表、嵌入对象、数据透视图这些拒绝（顺着关系往下查，共用的图片不往下走）。
fn copy_problems(
    pkg: &Package,
    req: &SheetEdit,
    entries: &[Entry],
    layout: &Layout,
    graph: &Graph,
    report: &mut Report,
) -> Result<()> {
    for (k, c) in req.copy.iter().enumerate() {
        let e = &entries[layout.copy_source[k]];
        let it = || layout::item("copy", k, &e.name).after(c.name.clone());
        if !e.has_cells() || e.part.is_none() {
            report.reject(it(), format!("{}不是普通工作表，复制不了", e.label()));
            continue;
        }
        let mut why: Vec<String> = vec![];
        let mut seen: HashSet<String> = HashSet::new();
        let mut todo: Vec<String> = e.part.iter().cloned().collect();
        while let Some(part) = todo.pop() {
            for rel in graph.rels.get(&part).into_iter().flatten() {
                if rel.external {
                    continue;
                }
                if let Some(reason) = super::copy::problem(pkg, &rel.kind, &rel.target)? {
                    if !why.contains(&reason) {
                        why.push(reason);
                    }
                    continue;
                }
                if !super::copy::SHARED.contains(&rel.kind.as_str())
                    && seen.insert(rel.target.clone())
                {
                    todo.push(rel.target.clone());
                }
            }
        }
        if !why.is_empty() {
            let what = why.join("、");
            // 「有 Excel 的…」：汉字和拉丁字母之间空一格
            let gap = if what.starts_with(|c: char| c.is_ascii_alphanumeric()) {
                " "
            } else {
                ""
            };
            report.reject(
                it(),
                format!(
                    "{}有{gap}{what}，复制不了；复制出来的「{}」请用户在 Excel 里做（在表的标签上右键「移动或复制」）",
                    e.label(),
                    c.name
                ),
            );
        }
    }
    Ok(())
}

/// 包里写着公式的部件：工作表、图表、透视缓存、表格对象、图形……
struct Sites<'a> {
    pkg: &'a Package<'a>,
    graph: &'a Graph,
    entries: &'a [Entry],
    /// 跟着删掉的部件，不用看。
    removed: &'a HashSet<String>,
    cancel: Option<&'a Cancel>,
}

impl Sites<'_> {
    /// 逐个部件扫表名：交给 `col` 记下、换掉；换过的部件进 `patched`。
    fn rename(&self, col: &mut Collector<'_>, patched: &mut HashMap<String, String>) -> Result<()> {
        // 部件 → 哪类、在谁上面
        let mut targets: Vec<(String, Kind, String, Option<usize>)> = vec![];
        let mut owner: HashMap<String, usize> = HashMap::new();
        for (i, e) in self.entries.iter().enumerate() {
            let Some(part) = &e.part else { continue };
            if self.removed.contains(part) {
                continue;
            }
            if e.has_cells() {
                targets.push((part.clone(), Kind::Worksheet, e.label(), Some(i)));
            }
            for p in self.graph.reach(&[part], &|_, _| false) {
                owner.entry(p).or_insert(i);
            }
        }
        let kinds = self.graph.kinds();
        let mut others: Vec<(&String, Kind)> = kinds
            .iter()
            .filter(|(p, _)| !self.removed.contains(*p) && self.pkg.has(p))
            .filter_map(|(p, k)| Kind::of_rel(k).map(|k| (p, k)))
            .collect();
        others.sort_by(|a, b| a.0.cmp(b.0));
        for (part, kind) in others {
            let at = owner.get(part).copied();
            let label = at.map(|i| self.entries[i].label());
            let on = label.as_ref();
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
            targets.push((part.clone(), kind, host, at));
        }
        for (part, kind, host, at) in &targets {
            check(self.cancel)?;
            let Some(xml) = self.pkg.read(part)? else {
                continue;
            };
            let out = scan::visit(*kind, &xml, &mut |site, text| {
                col.site(host, *at, site, text)
            })
            .map_err(|()| Error::Damaged { part: "工作表" })?;
            if let Some(out) = out {
                patched.insert(part.clone(), out);
            }
        }
        Ok(())
    }
}

/// 要删的表被别处用到：每张列前几处，拒绝。
fn refuse_used(
    deleted: &[usize],
    used: &[(usize, String)],
    entries: &[Entry],
    layout: &Layout,
    report: &mut Report,
) {
    for &i in deleted {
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
        report.reject(
            layout::item("delete", layout.deleted_op[&i], &entries[i].name),
            format!(
                "{}被别处用到，删不了：{shown}{more}；先改掉这些引用再删",
                entries[i].label()
            ),
        );
    }
}

/// 要删的名称被别处用到：每个列前几处，拒绝。
fn refuse_used_names(
    plan: &NamePlan,
    used: &[(usize, String)],
    name_list: &[String],
    report: &mut Report,
) {
    let mut deleted: Vec<usize> = plan.deleted.iter().copied().collect();
    deleted.sort_unstable();
    for k in deleted {
        let mut places: Vec<&str> = used
            .iter()
            .filter(|(j, _)| *j == k)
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
        report.refuse(
            "names",
            plan.ops[&k],
            None,
            format!(
                "定义的名称「{}」被别处用到，删不了：{shown}{more}；先改掉这些引用再删",
                name_list[k]
            ),
        );
    }
}

/// 名称改名、删除时的提醒：INDIRECT、字符串里写着的名称。
fn warn_names(
    plan: &NamePlan,
    name_list: &[String],
    indirect: usize,
    in_strings: &[(usize, String)],
    report: &mut Report,
) {
    if !plan.touches_formulas() {
        return;
    }
    if indirect > 0 {
        report.warn_all(format!(
            "有 {indirect} 处公式用了 INDIRECT：写在字符串里的名称没跟着改，请用户核对"
        ));
    }
    let mut hit: Vec<usize> = in_strings.iter().map(|(k, _)| *k).collect();
    hit.sort_unstable();
    hit.dedup();
    for k in hit {
        let places: Vec<&str> = in_strings
            .iter()
            .filter(|(j, _)| *j == k)
            .map(|(_, l)| l.as_str())
            .collect();
        let what = match plan.renamed.get(&k) {
            Some(new) => format!("没跟着改成「{new}」"),
            None => "名称删掉后会失效".into(),
        };
        report.warn(
            "names",
            plan.ops[&k],
            format!(
                "有 {} 处字符串里写着名称「{}」（如{}）：{what}，请用户核对",
                places.len(),
                name_list[k],
                places[0]
            ),
        );
    }
}

/// 跨几张表的引用（`一月:三月!A1`）：这批改动让它包含的表变了，拒绝。
fn refuse_spans(
    three_d: &[(usize, usize, String)],
    layout: &Layout,
    entries: &[Entry],
    report: &mut Report,
) {
    let mut seen_3d = HashSet::new();
    for (a, b, label) in three_d {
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
            report.reject_all(format!(
                "{label}跨几张表引用（「{}」到「{}」），这批改动会改变它包含哪些表；请先改掉这个引用",
                entries[*a].name, entries[*b].name
            ));
        }
    }
}

/// 新表公式里的名称：原有的名称和这一批的改动。
struct NewNames<'a> {
    index: &'a HashMap<(String, Option<usize>), usize>,
    list: &'a [String],
    plan: &'a NamePlan,
}

/// 新表的格子：公式里的表名查一遍（要删的、没有的拒绝）、照改名换掉，名称也一样（要删的拒绝、改名的换掉），
/// 再写成 `<row>`。
fn new_sheet_rows(
    req: &SheetEdit,
    old_index: &HashMap<String, usize>,
    layout: &Layout,
    names: &NewNames<'_>,
    cells: &mut NewCells,
    cancel: Option<&Cancel>,
    report: &mut Report,
) -> Result<Vec<String>> {
    let final_names: HashSet<String> = layout.sheets.iter().map(|s| key(&s.name)).collect();
    let mut new_rows: Vec<String> = vec![];
    for (k, a) in req.add.iter().enumerate() {
        check(cancel)?;
        let it = || layout::item("add", k, &a.name);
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
                            report.reject(
                                it(),
                                format!("新表「{}」的公式用到要删的表「{n}」", a.name),
                            );
                            ok = false;
                        }
                        Some(_) => {}
                        None if final_names.contains(&key(n)) => {}
                        None => {
                            report.reject(
                                it(),
                                format!(
                                    "新表「{}」的公式里没有叫「{n}」的表（写改之前的表名）",
                                    a.name
                                ),
                            );
                            ok = false;
                        }
                    }
                }
            }
            if names.plan.touches_formulas() {
                for r in refs::name_refs(value, names.list) {
                    if let Some(k) = name_of(old_index, names.index, &r, None)
                        && names.plan.deleted.contains(&k)
                    {
                        report.reject(
                            it(),
                            format!(
                                "新表「{}」的公式用到要删的名称「{}」",
                                a.name, names.list[k]
                            ),
                        );
                        ok = false;
                    }
                }
                if let Some(new) = refs::names_renamed(value, names.list, &mut |r| {
                    name_of(old_index, names.index, r, None)
                        .and_then(|k| names.plan.renamed.get(&k).cloned())
                }) {
                    *value = new;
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
        match cells.rows(&a.name, &rows, cancel) {
            Ok(xml) => new_rows.push(xml),
            Err(why) => report.reject(it(), format!("新表「{}」{why}", a.name)),
        }
    }
    Ok(new_rows)
}

/// 视图标签里某个号（`activeTab`、`firstSheet`），没写是 0。
fn tab_of(tag: &str, k: &str) -> usize {
    value_span(tag, k)
        .and_then(|(a, b)| tag[a..b].parse::<usize>().ok())
        .unwrap_or(0)
}

/// 打开时显示哪张表：原来那张还在、还看得见就跟着它走，不然显示第一张看得见的。
struct Tabs<'a> {
    layout: &'a Layout,
    last: usize,
    first_visible: usize,
}

impl<'a> Tabs<'a> {
    fn new(layout: &'a Layout, count: usize) -> Tabs<'a> {
        let first_visible = layout
            .sheets
            .iter()
            .position(|s| s.state == State::Visible)
            .unwrap_or(0);
        Tabs {
            layout,
            last: count - 1,
            first_visible,
        }
    }

    fn new_tab(&self, old_tab: usize) -> usize {
        match self.layout.position(Origin::Old(old_tab.min(self.last))) {
            Some(p) if self.layout.sheets[p].state == State::Visible => p,
            _ => self.first_visible,
        }
    }

    /// 改完以后活动的表；原来那张要删、被隐藏时提醒。
    fn active(&self, view_tags: &[&str], entries: &[Entry], report: &mut Report) -> usize {
        let layout = self.layout;
        let old_active = view_tags
            .first()
            .map_or(0, |t| tab_of(t, "activeTab"))
            .min(self.last);
        let active = self.new_tab(old_active);
        if layout.position(Origin::Old(old_active)) != Some(active) {
            let why = if layout.deleted.contains(&old_active) {
                "要删"
            } else if layout.position(Origin::Old(old_active)).is_some() {
                "被隐藏"
            } else {
                "变了"
            };
            if why != "变了" {
                report.warn_all(format!(
                    "打开时显示的表「{}」{why}，改成显示「{}」",
                    entries[old_active].name, layout.sheets[active].name
                ));
            }
        }
        active
    }
}

/// 新表、复制的表要加的：部件、内容类型、工作簿的关系；每张的 (部件, 关系号, sheetId)；原来的内容类型。
struct Added {
    parts: Vec<(String, NewPart)>,
    types: Vec<(String, String)>,
    rels: Vec<String>,
    fresh: HashMap<Origin, (String, String, u32)>,
    types_xml: String,
    /// 复制的第几项带的表格对象改名、改指新表的图（见 `copy.rs`）。
    chart_names: Vec<(String, String)>,
    copies: HashMap<usize, CopiedObjects>,
}

/// 复制一张表时表格对象的 (原名, 新名) 和改指新表的图的编号。
type CopiedObjects = (Vec<(String, String)>, Vec<usize>);

impl Added {
    /// 部件的名字、关系号、sheetId：都取没用过的。复制的表带上它自己的关系（外部的照抄，打印设置另存一份）。
    #[allow(clippy::too_many_arguments)]
    fn build(
        pkg: &Package,
        graph: &Graph,
        wb: &Wb,
        wb_path: &str,
        wb_rels: &[Rel],
        layout: &Layout,
        new_rows: &[String],
        patched: &HashMap<String, String>,
        active: usize,
        cancel: Option<&Cancel>,
    ) -> Result<Added> {
        let entries = &wb.entries;
        let mut taken: HashSet<String> = pkg.names.iter().map(|n| key(n)).collect();
        let ws_dir = entries
            .iter()
            .find(|e| e.kind == "worksheet")
            .and_then(|e| e.part.as_deref())
            .map_or_else(
                || format!("{}worksheets/", dir_of(wb_path)),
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
        let defined: Vec<String> = wb.names.iter().map(|n| n.name.clone()).collect();
        let mut copier = if layout.copy_source.is_empty() {
            None
        } else {
            Some(Copier::new(pkg, graph, &overrides, patched, &defined)?)
        };
        if let Some(c) = &mut copier {
            let xml = pkg.read(wb_path)?.ok_or_else(damaged)?;
            for n in &wb.names {
                if key(&n.name).starts_with("_xlchart.")
                    && let Some((i, j)) = n.text
                {
                    let formula = quick_xml::escape::unescape(&xml[i..j]).map_err(|_| damaged())?;
                    if c.chart_refs
                        .insert(key(&n.name), formula.into_owned())
                        .is_some()
                    {
                        return Err(damaged());
                    }
                }
            }
        }
        let mut chart_names = vec![];
        let mut copies: HashMap<usize, CopiedObjects> = HashMap::new();

        let mut new_parts: Vec<(String, NewPart)> = vec![];
        let mut new_types: Vec<(String, String)> = vec![];
        let mut new_rels: Vec<String> = vec![];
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
                    check(cancel)?;
                    let src = &entries[layout.copy_source[k]];
                    let src_part = src.part.as_deref().unwrap_or_default();
                    let xml = match patched.get(src_part) {
                        Some(x) => x.clone(),
                        None => pkg.read(src_part)?.ok_or_else(damaged)?,
                    };
                    let xml = without_code_name(&xml);
                    let xml = scan::with_tab(&xml, pos == active).unwrap_or(xml);
                    let part = new_name(&ws_dir, "sheet", "xml");
                    // 原表改完以后的名字：图表里换过表名的 `c:f` 写的是它
                    let from = layout
                        .renamed
                        .get(&layout.copy_source[k])
                        .unwrap_or(&src.name);
                    let copied = copier.as_mut().ok_or_else(damaged)?.copy(
                        src_part,
                        &part,
                        from,
                        &layout.sheets[pos].name,
                        xml,
                        &mut new_name,
                    )?;
                    chart_names.extend(copied.chart_names);
                    let rels = copied.rels;
                    let xml = copied.xml;
                    new_parts.extend(copied.parts);
                    new_types.extend(copied.types);
                    copies.insert(k, (copied.tables, copied.charts));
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
                esc_attr(&relative(wb_path, &part))
            ));
            new_types.push((part.clone(), WS_CT.to_string()));
            fresh.insert(s.origin, (part.clone(), rid, sheet_id));
            new_parts.push((part, NewPart::Text(xml)));
        }
        Ok(Added {
            parts: new_parts,
            types: new_types,
            rels: new_rels,
            fresh,
            types_xml,
            copies,
            chart_names,
        })
    }
}

/// 原来的表：只有活动的那张标「选中」。
fn select_active(
    pkg: &Package,
    entries: &[Entry],
    layout: &Layout,
    active: usize,
    patched: &mut HashMap<String, String>,
    cancel: Option<&Cancel>,
) -> Result<()> {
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
        check(cancel)?;
        let xml = match patched.get(part) {
            Some(x) => x.clone(),
            None => pkg.read(part)?.ok_or_else(damaged)?,
        };
        if let Some(x) = scan::with_tab(&xml, want) {
            patched.insert(part.clone(), x);
        }
    }
    Ok(())
}

/// 名称的改动写进 workbook.xml 时要的：计划、新指向（换过表名、名称的）、新加的各自的指向。
struct NameOut<'a> {
    plan: &'a NamePlan,
    refers: &'a HashMap<usize, String>,
    added: &'a [String],
}

/// 新的 workbook.xml：`<sheets>` 照新的先后重写，视图的活动表、第一张跟着改，定义的名称换公式、换局部的号、
/// 删表的去掉、复制的表带上原表的；最后要求全量重算。
#[allow(clippy::too_many_arguments)]
fn workbook_xml(
    wb: &Wb,
    wb_xml: &str,
    view_tags: &[&str],
    tabs: &Tabs<'_>,
    layout: &Layout,
    added: &Added,
    name_formulas: &[Option<String>],
    req: &SheetEdit,
    old_index: &HashMap<String, usize>,
    names_out: &NameOut<'_>,
) -> Result<String> {
    let entries = &wb.entries;
    let np = names_out.plan;
    let pfx = wb.sheet_tag.strip_suffix("sheet").unwrap_or("");
    // 新加的名称，接在已有的后面
    let fresh = &added.fresh;
    let mut fresh_names = String::new();
    for (name, formula) in &added.chart_names {
        fresh_names.push_str(&format!(
            r#"<{pfx}definedName name="{name}" hidden="1">{}</{pfx}definedName>"#,
            esc(formula)
        ));
    }
    for (a, text) in np.added.iter().zip(names_out.added) {
        let mut attrs = format!(" name=\"{}\"", esc_attr(&a.name));
        if let Some(c) = &a.comment {
            attrs.push_str(&format!(" comment=\"{}\"", esc_attr(c)));
        }
        if let Some(i) = a.local {
            let p = layout.position(Origin::Old(i)).unwrap_or(i);
            attrs.push_str(&format!(" localSheetId=\"{p}\""));
        }
        fresh_names.push_str(&format!(
            "<{pfx}definedName{attrs}>{}</{pfx}definedName>",
            esc(text)
        ));
    }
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
        let tab = tabs.new_tab(old_tab);
        if tab != old_tab || value_span(tag, "activeTab").is_some() {
            new = set_attr(
                &new,
                "activeTab",
                (tab != 0).then(|| tab.to_string()).as_deref(),
            );
        }
        if value_span(tag, "firstSheet").is_some() {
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
            if n.local.is_some_and(|i| layout.deleted.contains(&i)) || np.deleted.contains(&k) {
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
                None => {
                    // `<definedName name="x"/>` 写成有内容的
                    let tag: String = raw[1..]
                        .chars()
                        .take_while(|c| !c.is_whitespace() && *c != '/' && *c != '>')
                        .collect();
                    let open = raw.trim_end_matches("/>").trim_end();
                    format!("{open}>{}</{tag}>", esc(f))
                }
            };
            let mut el = match (names_out.refers.get(&k), &name_formulas[k]) {
                (Some(f), _) | (None, Some(f)) => with_text(f),
                (None, None) => raw.to_string(),
            };
            if let Some(to) = np.renamed.get(&k) {
                el = with_start_tag(&el, |t| set_attr(t, "name", Some(to)));
            }
            if let Some(c) = np.comments.get(&k) {
                el = with_start_tag(&el, |t| set_attr(t, "comment", c.as_deref()));
            }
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
        if !fresh_names.is_empty() {
            inner.push_str(&fresh_names);
            any = true;
            dirty = true;
        }
        if dirty {
            if !any {
                patches.push((a, b, String::new()));
            } else if wb_xml[a..b].trim_end().ends_with("/>") {
                patches.push((
                    a,
                    b,
                    format!("<{pfx}definedNames>{inner}</{pfx}definedNames>"),
                ));
            } else {
                let open_end = wb_xml[a..b].find('>').map_or(a, |i| a + i + 1);
                let close = wb_xml[a..b].rfind("</").map_or(b, |i| a + i);
                patches.push((open_end, close, inner));
            }
        }
    } else if !fresh_names.is_empty() {
        // 原来没有 definedNames：照 CT_Workbook 的先后插进去
        let root = crate::xml::patch::shallow(wb_xml).ok_or_else(damaged)?;
        let at = root.place("definedNames", crate::xml::WORKBOOK_ORDER);
        patches.push((
            at,
            at,
            format!("<{pfx}definedNames>{fresh_names}</{pfx}definedNames>"),
        ));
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
    Ok(recalc(&workbook))
}

/// 预览后面的提醒：INDIRECT、字符串里写着的表名、排表时的提醒。
fn warn_strings(
    req: &SheetEdit,
    entries: &[Entry],
    layout: &Layout,
    indirect: usize,
    in_strings: &[(usize, String)],
    report: &mut Report,
) {
    if indirect > 0 && !req.rename.is_empty() {
        report.warn_all(format!(
            "有 {indirect} 处公式用了 INDIRECT：写在字符串里的表名没跟着改，请用户核对"
        ));
    }
    if indirect > 0 && !req.delete.is_empty() {
        report.warn_all(format!(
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
        let (what, op, k) = match layout.renamed.get(&i) {
            Some(new) if !layout.deleted.contains(&i) => (
                format!("没跟着改成「{new}」"),
                "rename",
                layout.renamed_op.get(&i),
            ),
            _ => ("表删掉后会失效".into(), "delete", layout.deleted_op.get(&i)),
        };
        let line = format!(
            "有 {count} 处字符串里写着表名「{}」（如{first}）：{what}，请用户核对",
            entries[i].name
        );
        match k {
            Some(&k) => report.warn(op, k, line),
            None => report.warn_all(line),
        }
    }
}

/// 每一项的预览（照请求的先后，改名后面跟着各张表里跟着改的）；改完以后表的顺序由调用方最后加。
fn preview(
    req: &SheetEdit,
    entries: &[Entry],
    layout: &Layout,
    changed: &[(Option<usize>, usize)],
    copies: &HashMap<usize, CopiedObjects>,
    macros: bool,
    report: &mut Report,
) {
    let name = |s: &str| {
        let k = key(s);
        entries
            .iter()
            .find(|e| e.name == s)
            .or_else(|| entries.iter().find(|e| key(&e.name) == k))
            .map_or_else(|| s.to_string(), |e| e.name.clone())
    };
    let item = layout::item;
    for (k, a) in req.add.iter().enumerate() {
        let pos = layout.position(Origin::Add(k)).map_or(0, |p| p + 1);
        let rows = if a.rows.is_empty() {
            "空表".to_string()
        } else {
            format!("{} 行", a.rows.len())
        };
        report.done(
            item("add", k, &a.name).after(format!("{rows}，第 {pos} 个")),
            format!("新建表「{}」（{rows}），放在第 {pos} 个", a.name),
        );
    }
    for (k, d) in req.delete.iter().enumerate() {
        let d = name(d);
        report.done(
            item("delete", k, &d).before(d.clone()),
            format!("删除表「{d}」"),
        );
        if macros {
            // 引擎不改 vbaProject.bin（docs/decisions.md「工作表和名称」）
            report.warn(
                "delete",
                k,
                format!("「{d}」的表模块里的宏不跟着删，还留在 VBA 工程里"),
            );
        }
    }
    let mut renamed: Vec<(&usize, &usize)> = layout.renamed_op.iter().collect();
    renamed.sort_by_key(|(_, k)| **k);
    for (&i, &k) in renamed {
        let (old, new) = (&entries[i].name, &layout.renamed[&i]);
        report.done(
            item("rename", k, old)
                .before(old.clone())
                .after(new.clone()),
            format!("表「{old}」改名为「{new}」"),
        );
        for (host, n) in by_host(changed.iter().filter(|c| c.1 == i).map(|c| c.0)) {
            let (at, place) = host_text(entries, host, n);
            report.follow(
                item("rename", k, &at)
                    .before(old.clone())
                    .after(new.clone())
                    .many(n),
                format!("{place}的表名「{old}」跟着改成「{new}」"),
            );
        }
    }
    for (k, m) in req.moves.iter().enumerate() {
        let m_name = name(&m.sheet);
        report.done(
            item("move", k, &m_name).after(format!("第 {} 个", m.to)),
            format!("表「{m_name}」挪到第 {} 个", m.to),
        );
    }
    for (op, list, what) in [
        ("hide", &req.hide, "隐藏表"),
        ("show", &req.show, "取消隐藏表"),
    ] {
        for (k, h) in list.iter().enumerate() {
            // 本来就是那样的已经记过（text 是提醒）
            if !report.has(op, k) {
                let h = name(h);
                report.done(item(op, k, &h), format!("{what}「{h}」"));
            }
        }
    }
    for (k, c) in req.copy.iter().enumerate() {
        let pos = layout.position(Origin::Copy(k)).map_or(0, |p| p + 1);
        let from = name(&c.sheet);
        report.done(
            item("copy", k, &from).after(c.name.clone()),
            format!("复制表「{from}」为「{}」，放在第 {pos} 个", c.name),
        );
        if macros {
            report.warn(
                "copy",
                k,
                format!("「{}」没有「{from}」表模块里的宏（宏不跟着复制）", c.name),
            );
        }
        let Some((tables, charts)) = copies.get(&k) else {
            continue;
        };
        for (old, new) in tables {
            report.follow(
                Item::new("copy", k, ItemKind::Table, &c.name, new.clone())
                    .before(old.clone())
                    .after(new.clone()),
                format!("表格对象「{old}」复制成「{new}」"),
            );
        }
        for n in charts {
            report.follow(
                Item::new("copy", k, ItemKind::Chart, &c.name, n.to_string()),
                format!("图 {n} 的数据改指「{}」", c.name),
            );
        }
    }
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
fn app_xml(
    xml: &str,
    entries: &[Entry],
    layout: &Layout,
    names: &[names::Existing],
    name_plan: &NamePlan,
) -> Option<String> {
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
        let list: Vec<String> = if !part.is_empty()
            && part.iter().all(|t| work.contains(t.as_str()))
        {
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
            // 名称一类：`表!Print_Area`、`汇总!税率`。删了的表、删了的名称去掉；名称改名、表改名跟着换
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
                .filter(|t| {
                    !app_name(t, entries, names).is_some_and(|k| name_plan.deleted.contains(&k))
                })
                .map(|t| {
                    let t =
                        match app_name(t, entries, names).and_then(|k| name_plan.renamed.get(&k)) {
                            Some(new) => {
                                let (head, _) =
                                    t.rsplit_once('!').map_or(("", t.as_str()), |(h, n)| (h, n));
                                let new = new.strip_prefix("_xlnm.").unwrap_or(new);
                                if head.is_empty() {
                                    new.to_string()
                                } else {
                                    format!("{head}!{new}")
                                }
                            }
                            None => t.clone(),
                        };
                    refs::renamed(&t, &|n| {
                        old_index
                            .get(&key(n))
                            .and_then(|i| layout.renamed.get(i).cloned())
                    })
                    .unwrap_or(t)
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

/// app.xml 名称一类里的一项（`'预算 表'!Print_Area`、`汇总!税率`、`合计格`）是第几个定义的名称：名字照工作簿里的
/// （内置的去掉 `_xlnm.` 写），带表名前缀的是那张表的局部名称。认不出交 `None`。
fn app_name(title: &str, entries: &[Entry], names: &[names::Existing]) -> Option<usize> {
    let (sheet, name) = match title.rsplit_once('!') {
        Some((h, n)) => {
            let h = h.trim();
            let h = h
                .strip_prefix('\'')
                .and_then(|x| x.strip_suffix('\''))
                .map_or_else(|| h.to_string(), |x| x.replace("\'\'", "\'"));
            (Some(h), n)
        }
        None => (None, title),
    };
    let want = key(name.trim());
    names.iter().position(|n| {
        let k = key(&n.name);
        let same = k == want || k.strip_prefix("_xlnm.").is_some_and(|b| b == want);
        same && match (&sheet, n.local) {
            (Some(s), Some(i)) => entries.get(i).is_some_and(|e| key(&e.name) == key(s)),
            (None, None) => true,
            _ => false,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pkg::resolve;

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
            resolve("xl/", "worksheets/sheet1.xml"),
            "xl/worksheets/sheet1.xml"
        );
    }
}
