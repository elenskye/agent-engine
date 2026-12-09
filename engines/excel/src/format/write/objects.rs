//! 表上的对象（`excel_format` 的 `merge`、`unmerge`、`conditional`、`validation`、`filter`）：合并格、条件格式
//! （样子写进样式表的 `dxfs`）、数据验证、筛选（按存的值算出要藏的行）。只重写动过的表尾元素；新元素照
//! CT_Worksheet 的先后插（`xml::WORKSHEET_ORDER`，不照就会弹修复框），别的字节不动。
//!
//! 条件格式的编号照概况（`objects.rs`）：先各个 `conditionalFormatting` 里的每条 `cfRule`，再接 `extLst` 里
//! x14 的（只能看）。新加的规则排在最前、优先级最高（一批里照请求的先后 1、2……），原有的（连 x14 的）
//! 优先级都往后挪新加的条数。

use super::styles::{FONT_ORDER, StyleSheet};
use super::{Fail, Said};
use crate::addr::{Area, MAX_COL, col_name};
use crate::format::{
    Conditional, Filter, FilterWhere, Validation, areas_of, argb, filter_area, filter_tests,
    op_name, sqref_of,
};
use crate::objects::{CfRule, DataCheck, Dxf, SheetObjects};
use crate::xml::el::El;
use crate::xml::patch::{self, Patches};
use crate::xml::tree::{Kid, Node};
use crate::xml::{WORKBOOK_ORDER, WORKSHEET_ORDER, esc, esc_attr};
use crate::{Op, Row};
use std::collections::{BTreeSet, HashMap};

fn bad() -> Fail {
    Fail::Reject("的表尾有读不懂的 XML，不能改".into())
}

/// 自己拼的 XML（拼错是写入器的毛病）。
fn node(xml: &str) -> Node {
    Node::parse(xml).expect("自己拼的 XML")
}

/// 文件里 `sqref` 的几块（空格分开，整列 `D:D`、整行 `3:3` 也认）；有一块认不出交 `None`，不悄悄丢掉。
fn pieces(sqref: &str) -> Option<Vec<Area>> {
    sqref
        .split_whitespace()
        .map(|p| crate::format::Target::parse(p).map(|t| t.area()))
        .collect()
}

fn overlaps(a: &Area, b: &Area) -> bool {
    a.first_col <= b.last_col
        && b.first_col <= a.last_col
        && a.first_row <= b.last_row
        && b.first_row <= a.last_row
}

/// `a` 去掉 `cut` 剩下的几块（最多四块：上、下、左、右）。
pub(super) fn minus(a: Area, cut: &Area) -> Vec<Area> {
    if !overlaps(&a, cut) {
        return vec![a];
    }
    let mut out = vec![];
    if a.first_row < cut.first_row {
        out.push(Area {
            last_row: cut.first_row - 1,
            ..a
        });
    }
    if a.last_row > cut.last_row {
        out.push(Area {
            first_row: cut.last_row + 1,
            ..a
        });
    }
    let (top, bottom) = (a.first_row.max(cut.first_row), a.last_row.min(cut.last_row));
    if a.first_col < cut.first_col {
        out.push(Area {
            first_row: top,
            last_row: bottom,
            last_col: cut.first_col - 1,
            ..a
        });
    }
    if a.last_col > cut.last_col {
        out.push(Area {
            first_row: top,
            last_row: bottom,
            first_col: cut.last_col + 1,
            ..a
        });
    }
    out
}

/// 开始标签改一个属性（`None` 去掉）。`tag` 是原文里的开始标签（空元素是整段）。
pub(super) fn retag(tag: &str, key: &str, value: Option<&str>) -> Option<String> {
    let empty = tag.trim_end().ends_with("/>");
    let open = if empty {
        tag.to_string()
    } else {
        format!("{}/>", tag.trim_end().strip_suffix('>')?)
    };
    let mut n = Node::parse(&open)?;
    match value {
        Some(v) => n.set(key, v),
        None => n.unset(key),
    }
    let out = n.xml();
    Some(if empty {
        out
    } else {
        format!("{}>", out.strip_suffix("/>")?)
    })
}

// ---------- 原来的表尾 ----------

/// 一张表原来的表尾对象：条件格式的几块、数据验证、筛选（写回用的树），和概况的读法（编号、扩展、描述用）。
pub(super) struct Existing {
    cf_blocks: Vec<Node>,
    dv: Option<Node>,
    filter: Option<Node>,
    /// 扩展里每条 x14 规则的 `id` → 它那个 `x14:conditionalFormatting` 里一共几条规则。
    ext_groups: HashMap<String, usize>,
    pub(super) objects: SheetObjects,
}

impl Existing {
    pub(super) fn read(xml: &str) -> Result<Existing, Fail> {
        let root = patch::shallow(xml).ok_or_else(bad)?;
        let mut ex = Existing {
            cf_blocks: vec![],
            dv: None,
            filter: None,
            ext_groups: HashMap::new(),
            objects: SheetObjects::default(),
        };
        for c in &root.children {
            let local = c.local();
            if !matches!(
                local,
                "conditionalFormatting" | "dataValidations" | "autoFilter" | "extLst"
            ) {
                continue;
            }
            let raw = c.raw(xml);
            let el = El::parse(raw).ok_or_else(bad)?;
            if local == "extLst" {
                for cf in el
                    .all("ext")
                    .flat_map(|e| e.all("conditionalFormattings"))
                    .flat_map(|g| g.all("conditionalFormatting"))
                {
                    let n = cf.all("cfRule").count();
                    for r in cf.all("cfRule") {
                        if let Some(id) = r.attr("id") {
                            ex.ext_groups.insert(id.trim().to_string(), n);
                        }
                    }
                }
            }
            ex.objects.take(&el);
            match local {
                "conditionalFormatting" => ex.cf_blocks.push(Node::parse(raw).ok_or_else(bad)?),
                "dataValidations" => ex.dv = Some(Node::parse(raw).ok_or_else(bad)?),
                "autoFilter" => ex.filter = Some(Node::parse(raw).ok_or_else(bad)?),
                _ => {}
            }
        }
        Ok(ex)
    }

    pub(super) fn filter_area(&self) -> Option<Area> {
        self.objects
            .filter
            .as_ref()
            .and_then(|f| Area::parse(&f.range))
    }
}

// ---------- 写回 ----------

/// 条件格式的改法：(主命名空间的几块, x14 规则的优先级往后挪几位, 配对的 x14 规则：`id` → `None` 删掉、
/// `Some(sqref)` 换范围)。
pub(super) type CfPlan = (Vec<Node>, u32, Vec<(String, Option<String>)>);

/// 一张表的表尾要换成什么（`None` 是不动）。
#[derive(Default)]
pub(super) struct TailPlan {
    pub(super) merges: Option<Vec<Area>>,
    /// 条件格式：主命名空间的几块、x14 规则的优先级要往后挪几位、和主规则配对的 x14 规则怎么动。
    pub(super) cf: Option<CfPlan>,
    /// 数据验证（`None` 去掉整个元素）。
    pub(super) dv: Option<Option<Node>>,
    /// 筛选（`None` 去掉）。
    pub(super) filter: Option<Option<Node>>,
    /// `sheetPr` 的 `filterMode`。
    pub(super) filter_mode: Option<bool>,
}

impl TailPlan {
    pub(super) fn is_empty(&self) -> bool {
        self.merges.is_none()
            && self.cf.is_none()
            && self.dv.is_none()
            && self.filter.is_none()
            && self.filter_mode.is_none()
    }
}

/// 把 `local` 这种直属元素（一个或连着几个）换成 `text`；原来没有就照先后插进去。
fn swap(root: &patch::El, p: &mut Patches, local: &str, text: Option<String>) {
    let old: Vec<&patch::El> = root.kids(local).collect();
    match (old.first(), old.last()) {
        (Some(first), Some(last)) => p.put(first.start, last.end, text.unwrap_or_default()),
        _ => {
            if let Some(t) = text {
                let at = root.place(local, WORKSHEET_ORDER);
                p.put(at, at, t);
            }
        }
    }
}

/// 照计划改表尾（`xml` 是格子那部分已经写好的表）。
pub(super) fn apply(xml: &str, plan: &TailPlan) -> Result<String, Fail> {
    if plan.is_empty() {
        return Ok(xml.to_string());
    }
    let root = patch::shallow(xml).ok_or_else(bad)?;
    let pfx = root.prefix().to_string();
    let mut p = Patches::default();
    // 照 CT_Worksheet 的先后放：同一处插几个时先放的在前。
    if let Some(on) = plan.filter_mode {
        match root.child("sheetPr") {
            Some(c) => {
                let tag = c.tag(xml);
                let now = retag(tag, "filterMode", on.then_some("1")).ok_or_else(bad)?;
                if now != tag {
                    p.put(c.start, c.start + tag.len(), now);
                }
            }
            None if on => {
                let at = root.place("sheetPr", WORKSHEET_ORDER);
                p.put(at, at, format!("<{pfx}sheetPr filterMode=\"1\"/>"));
            }
            None => {}
        }
    }
    if let Some(f) = &plan.filter {
        swap(&root, &mut p, "autoFilter", f.as_ref().map(Node::xml));
    }
    if let Some(m) = &plan.merges {
        let text = (!m.is_empty()).then(|| {
            let cells: String = m
                .iter()
                .map(|a| format!("<{pfx}mergeCell ref=\"{a}\"/>"))
                .collect();
            format!(
                "<{pfx}mergeCells count=\"{}\">{cells}</{pfx}mergeCells>",
                m.len()
            )
        });
        swap(&root, &mut p, "mergeCells", text);
    }
    if let Some((blocks, shift, pairs)) = &plan.cf {
        let text: String = blocks.iter().map(Node::xml).collect();
        swap(
            &root,
            &mut p,
            "conditionalFormatting",
            (!text.is_empty()).then_some(text),
        );
        if (*shift > 0 || !pairs.is_empty())
            && let Some(ext) = root.child("extLst")
        {
            ext_patches(xml, ext, *shift, pairs, &mut p)?;
        }
    }
    if let Some(dv) = &plan.dv {
        swap(&root, &mut p, "dataValidations", dv.as_ref().map(Node::xml));
    }
    p.apply(xml).ok_or_else(bad)
}

/// 表的 `extLst` 里 x14 条件格式要动的：每条规则的优先级往后挪 `shift`；`pairs` 里删掉的规则去掉（一块里删光了
/// 整块去掉，再往上一层删光了也去掉，`extLst` 空了整个去掉）；换范围的改那块的 `xm:sqref`。别的字节不动。
fn ext_patches(
    xml: &str,
    ext: &patch::El,
    shift: u32,
    pairs: &[(String, Option<String>)],
    p: &mut Patches,
) -> Result<(), Fail> {
    let raw = ext.raw(xml);
    let tree = patch::parse(raw).ok_or_else(bad)?;
    let base = ext.start;
    let fate = |r: &patch::El| {
        let id = r.attr("id").map(str::trim)?;
        pairs.iter().find(|(k, _)| k == id).map(|(_, v)| v)
    };
    let gone = |r: &patch::El| matches!(fate(r), Some(None));
    // 一块 x14:conditionalFormatting 里的规则是不是全删了。
    let cf_gone = |cf: &patch::El| {
        let rules: Vec<&patch::El> = cf.kids("cfRule").collect();
        !rules.is_empty() && rules.iter().all(|r| gone(r))
    };
    let group_gone = |g: &patch::El| {
        let cfs: Vec<&patch::El> = g.kids("conditionalFormatting").collect();
        !cfs.is_empty() && cfs.iter().all(|c| cf_gone(c))
    };
    let ext_gone = |e: &patch::El| {
        !e.children.is_empty()
            && e.children
                .iter()
                .all(|k| k.local() == "conditionalFormattings" && group_gone(k))
    };
    let exts: Vec<&patch::El> = tree.kids("ext").collect();
    if !exts.is_empty() && tree.children.len() == exts.len() && exts.iter().all(|e| ext_gone(e)) {
        p.put(ext.start, ext.end, "");
        return Ok(());
    }
    for e in exts {
        if ext_gone(e) {
            p.put(base + e.start, base + e.end, "");
            continue;
        }
        for g in e.kids("conditionalFormattings") {
            if group_gone(g) {
                p.put(base + g.start, base + g.end, "");
                continue;
            }
            for cf in g.kids("conditionalFormatting") {
                if cf_gone(cf) {
                    p.put(base + cf.start, base + cf.end, "");
                    continue;
                }
                for r in cf.kids("cfRule") {
                    match fate(r) {
                        Some(None) => {
                            p.put(base + r.start, base + r.end, "");
                            continue;
                        }
                        Some(Some(sqref)) => {
                            let sq = cf.child("sqref").ok_or_else(bad)?;
                            if sq.empty {
                                return Err(bad());
                            }
                            p.put(base + sq.inner, base + sq.inner_end, esc(sqref));
                        }
                        None => {}
                    }
                    if shift > 0 {
                        let tag = r.tag(raw);
                        if let Some(old) = r.attr("priority").and_then(|v| v.parse::<u32>().ok()) {
                            let now = retag(tag, "priority", Some(&(old + shift).to_string()))
                                .ok_or_else(bad)?;
                            p.put(base + r.start, base + r.start + tag.len(), now);
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

// ---------- 合并 ----------

/// 合并、拆开之前要知道的：数组公式、表格对象、透视表占的块，和不空的格子。
pub(super) struct Cells<'a> {
    pub(super) rows: HashMap<u32, &'a Row>,
    pub(super) arrays: &'a [Area],
    /// (名字, 范围)：表格对象、透视表。
    pub(super) tables: Vec<(String, Area)>,
    pub(super) pivots: Vec<(String, Area)>,
}

impl Cells<'_> {
    /// 这一块里不空的格子（有值或公式）。
    fn filled(&self, a: &Area) -> Vec<String> {
        let mut out = vec![];
        for r in a.first_row..=a.last_row {
            let Some(row) = self.rows.get(&r) else {
                continue;
            };
            for c in &row.cells {
                if (a.first_col..=a.last_col).contains(&c.col)
                    && (!c.is_blank() || c.formula.is_some())
                {
                    out.push(crate::addr::cell_name(c.col, r));
                }
            }
        }
        out
    }
}

/// 拆开 `range` 里的合并格：完全落在里面的拆开；只交叉一部分的拒绝；没有只提醒。交回拆开的几块。
pub(super) fn unmerge(merged: &mut Vec<Area>, range: &str) -> Result<(Area, Vec<Area>), String> {
    let area = crate::format::Target::parse(range)
        .ok_or_else(|| format!("「{range}」不是范围的写法（写 A1:D10 这样的）"))?
        .area();
    let partial: Vec<String> = merged
        .iter()
        .filter(|m| {
            overlaps(m, &area)
                && !(area.contains(m.first_col, m.first_row)
                    && area.contains(m.last_col, m.last_row))
        })
        .map(Area::to_string)
        .collect();
    if !partial.is_empty() {
        return Err(format!(
            "{area}：合并格 {} 只有一部分在范围里，范围要包住整个合并格",
            partial.join("、")
        ));
    }
    let gone: Vec<Area> = merged
        .iter()
        .copied()
        .filter(|m| overlaps(m, &area))
        .collect();
    merged.retain(|m| !overlaps(m, &area));
    Ok((area, gone))
}

/// 合并一块：至少两格；不和已有的合并格重叠；不碰数组公式、表格对象、透视表；左上角以外都是空的。
pub(super) fn merge(
    merged: &mut Vec<Area>,
    range: &str,
    cells: &Cells<'_>,
) -> Result<Area, String> {
    let area = match crate::format::Target::parse(range) {
        Some(crate::format::Target::Area(a)) => a,
        Some(_) => {
            return Err(format!(
                "「{range}」：合并只能用有界范围（如 A1:D1），不能整行整列"
            ));
        }
        None => return Err(format!("「{range}」不是范围的写法（写 A1:D1 这样的）")),
    };
    if area.first_col == area.last_col && area.first_row == area.last_row {
        return Err(format!("{area}：只有一格，合并至少要两格"));
    }
    if let Some(m) = merged.iter().find(|m| overlaps(m, &area)) {
        return Err(format!(
            "{area}：和合并格 {m} 重叠（要换范围先用 unmerge 拆开）"
        ));
    }
    if let Some(a) = cells.arrays.iter().find(|a| overlaps(a, &area)) {
        return Err(format!("{area}：碰到数组公式 {a}，不能合并"));
    }
    if let Some((n, _)) = cells.tables.iter().find(|(_, t)| overlaps(t, &area)) {
        return Err(format!("{area}：碰到表格对象「{n}」，不能合并"));
    }
    if let Some((n, _)) = cells.pivots.iter().find(|(_, t)| overlaps(t, &area)) {
        return Err(format!("{area}：碰到透视表「{n}」，不能合并"));
    }
    let tl = crate::addr::cell_name(area.first_col, area.first_row);
    let filled: Vec<String> = cells
        .filled(&area)
        .into_iter()
        .filter(|c| *c != tl)
        .collect();
    if !filled.is_empty() {
        let shown = if filled.len() > 5 {
            format!("{} 等 {} 格", filled[..5].join("、"), filled.len())
        } else {
            filled.join("、")
        };
        return Err(format!(
            "{area}：{shown} 不空，先清空或只合并空格子（合并后只留左上角 {tl} 的值）"
        ));
    }
    merged.push(area);
    Ok(area)
}

// ---------- 条件格式 ----------

/// 工具里的种类 → 文件里的 `type`。
fn cf_type(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "cell" => "cellIs",
        "text" => "containsText",
        "formula" => "expression",
        "duplicate" => "duplicateValues",
        "unique" => "uniqueValues",
        "top" | "bottom" => "top10",
        "color_scale" => "colorScale",
        "data_bar" => "dataBar",
        _ => return None,
    })
}

/// 满足时套样子的种类（色阶、数据条、图标集不套）。
fn styled(file_type: &str) -> bool {
    !matches!(file_type, "colorScale" | "dataBar" | "iconSet")
}

/// 公式：去掉开头的 `=`，照 `excel_edit` 的公式规则校验、写法。
fn formula(text: &str) -> Result<String, String> {
    let f = text.trim();
    let f = f.strip_prefix('=').unwrap_or(f).trim();
    let out = crate::edit::ooxml::formula_for_file(f)?;
    if out.chars().count() > 8192 {
        return Err("公式太长".into());
    }
    Ok(out)
}

/// 比的值：`=…` 是公式，像数的写成数，像日期的按工作簿的日期系统写成序号（同数据验证），
/// 别的是带引号的字（要按字比日期样子的字写 `="2026-01-01"`）。
fn cf_value(v: &str, date1904: bool) -> Result<String, String> {
    let t = v.trim();
    if t.is_empty() {
        return Err("value 是空的".into());
    }
    if t.starts_with('=') {
        return formula(t);
    }
    if t.parse::<f64>().is_ok_and(f64::is_finite) {
        return Ok(t.to_string());
    }
    if let Some(x) = crate::value::parse_date(t) {
        let x = if date1904 { x - crate::OFFSET_1904 } else { x };
        if x < 0.0 {
            return Err(format!("日期「{t}」太早"));
        }
        return Ok(crate::value::number_text(x));
    }
    if t.chars().count() > 255 {
        return Err("值超过 255 个字".into());
    }
    crate::xml::text_ok(t).map_err(|e| format!("值{e}"))?;
    Ok(format!("\"{}\"", t.replace('"', "\"\"")))
}

/// 预览里把日期写成的序号换回请求里的日期（`值 < 46023` → `值 < 2026-01-01`），1900、1904 的说法一样。
fn dates_shown(mut line: String, c: &Conditional, date1904: bool) -> String {
    let mut from = 0;
    for v in [&c.value, &c.value2].into_iter().flatten() {
        let t = v.trim();
        if t.starts_with('=') || t.parse::<f64>().is_ok() {
            continue;
        }
        let Ok(serial) = cf_value(t, date1904) else {
            continue;
        };
        if serial.starts_with('"') {
            continue;
        }
        let needle = format!(" {serial}");
        if let Some(i) = line[from..].find(&needle) {
            let at = from + i + 1;
            line.replace_range(at..at + serial.len(), t);
            from = at + t.len();
        }
    }
    line
}

/// 「包含」的公式：`NOT(ISERROR(SEARCH("字",B2)))`，B2 是范围左上角（照 Excel）。
fn contains_formula(text: &str, areas: &[Area]) -> String {
    let tl = areas.first().map_or("A1".into(), Area::top_left);
    format!(
        "NOT(ISERROR(SEARCH(\"{}\",{tl})))",
        text.replace('"', "\"\"")
    )
}

/// 开头是、结尾是、不包含这三种文字规则照左上角那格写的公式（Excel 新建时的样子）。
fn text_rule_formula(kind: &str, text: &str, areas: &[Area]) -> Option<String> {
    let tl = areas.first().map_or("A1".into(), Area::top_left);
    let t = text.replace('"', "\"\"");
    Some(match kind {
        "notContainsText" => format!("ISERROR(SEARCH(\"{t}\",{tl}))"),
        "beginsWith" => format!("LEFT({tl},LEN(\"{t}\"))=\"{t}\""),
        "endsWith" => format!("RIGHT({tl},LEN(\"{t}\"))=\"{t}\""),
        _ => return None,
    })
}

/// 请求里给了哪些字段（核对种类和字段对不对得上用）。
fn given(c: &Conditional) -> Vec<&'static str> {
    let mut out = vec![];
    for (on, name) in [
        (c.operator.is_some(), "operator"),
        (c.value.is_some(), "value"),
        (c.value2.is_some(), "value2"),
        (c.text.is_some(), "text"),
        (c.formula.is_some(), "formula"),
        (c.count.is_some(), "count"),
        (c.percent.is_some(), "percent"),
        (c.colors.is_some(), "colors"),
        (c.color.is_some(), "color"),
        (c.fill.is_some(), "fill"),
        (c.font_color.is_some(), "font_color"),
        (c.bold.is_some(), "bold"),
    ] {
        if on {
            out.push(name);
        }
    }
    out
}

fn has_style(c: &Conditional) -> bool {
    c.fill.is_some() || c.font_color.is_some() || c.bold.is_some()
}

/// 文件里的种类认哪些字段。
fn fields_of(file_type: &str) -> &'static [&'static str] {
    match file_type {
        "cellIs" => &["operator", "value", "value2", "fill", "font_color", "bold"],
        "containsText" => &["text", "fill", "font_color", "bold"],
        "expression" => &["formula", "fill", "font_color", "bold"],
        "top10" => &["count", "percent", "fill", "font_color", "bold"],
        "colorScale" => &["colors"],
        "dataBar" => &["color"],
        "iconSet" => &[],
        _ => &["fill", "font_color", "bold"],
    }
}

/// 差异格式：在 `base`（原来的，没有就是空的）上换掉给了的底色、字色、加粗。
fn dxf_node(base: Option<&Node>, c: &Conditional, pfx: &str) -> Result<Node, String> {
    let mut d = base
        .cloned()
        .unwrap_or_else(|| node(&format!("<{pfx}dxf/>")));
    const DXF_ORDER: &[&str] = &[
        "font",
        "numFmt",
        "fill",
        "alignment",
        "protection",
        "border",
        "extLst",
    ];
    if c.font_color.is_some() || c.bold.is_some() {
        let mut font = d.kid("font").cloned().unwrap_or_else(|| d.child("font"));
        if let Some(b) = c.bold {
            let mut kid = font.child("b");
            if !b {
                kid.set("val", "0");
            }
            font.put(kid, FONT_ORDER);
        }
        if let Some(color) = &c.font_color {
            let rgb = argb(color).ok_or("font_color 写 #RRGGBB（如 #9C0006）")?;
            if rgb.is_empty() {
                font.remove("color");
            } else {
                let mut kid = font.child("color");
                kid.set("rgb", &rgb);
                font.put(kid, FONT_ORDER);
            }
        }
        if font.kids.is_empty() {
            d.remove("font");
        } else {
            d.put(font, DXF_ORDER);
        }
    }
    if let Some(fill) = &c.fill {
        let rgb = argb(fill).ok_or("fill 写 #RRGGBB（如 #FFC7CE）")?;
        if rgb.is_empty() {
            d.remove("fill");
        } else {
            let p = d.prefix().to_string();
            d.put(
                node(&format!(
                    "<{p}fill><{p}patternFill><{p}bgColor rgb=\"{rgb}\"/></{p}patternFill></{p}fill>"
                )),
                DXF_ORDER,
            );
        }
    }
    Ok(d)
}

fn color_scale(colors: &[String], pfx: &str) -> Result<Node, String> {
    if !(2..=3).contains(&colors.len()) {
        return Err("colors 写 2 或 3 个 #RRGGBB（最小、[中间]、最大）".into());
    }
    let mut rgb = vec![];
    for c in colors {
        match argb(c) {
            Some(x) if !x.is_empty() => rgb.push(x),
            _ => return Err(format!("颜色「{c}」写 #RRGGBB")),
        }
    }
    let mid = if rgb.len() == 3 {
        format!("<{pfx}cfvo type=\"percentile\" val=\"50\"/>")
    } else {
        String::new()
    };
    let colors: String = rgb
        .iter()
        .map(|c| format!("<{pfx}color rgb=\"{c}\"/>"))
        .collect();
    Ok(node(&format!(
        "<{pfx}colorScale><{pfx}cfvo type=\"min\"/>{mid}<{pfx}cfvo type=\"max\"/>{colors}</{pfx}colorScale>"
    )))
}

fn data_bar(color: &str, pfx: &str) -> Result<Node, String> {
    let rgb = match argb(color) {
        Some(x) if !x.is_empty() => x,
        _ => return Err("color 写 #RRGGBB（如 #638EC6）".into()),
    };
    Ok(node(&format!(
        "<{pfx}dataBar><{pfx}cfvo type=\"min\"/><{pfx}cfvo type=\"max\"/><{pfx}color rgb=\"{rgb}\"/></{pfx}dataBar>"
    )))
}

/// 照请求新写一条规则（新加，或改时给了 `type`）。`base_dxf` 是改时原来的样子（没给样子就沿用）。
fn new_rule(
    c: &Conditional,
    areas: &[Area],
    priority: u32,
    st: &mut StyleSheet,
    pfx: &str,
    base_dxf: Option<u32>,
    date1904: bool,
) -> Result<Node, String> {
    let kind = c.kind.as_deref().unwrap_or("").trim();
    let ft = cf_type(kind).ok_or_else(|| {
        format!("type「{kind}」认不出（cell、text、formula、duplicate、unique、top、bottom、color_scale、data_bar）")
    })?;
    let allowed = fields_of(ft);
    if let Some(f) = given(c).into_iter().find(|f| !allowed.contains(f)) {
        return Err(format!("type={kind} 不用 {f}"));
    }
    let mut r = node(&format!("<{pfx}cfRule type=\"{ft}\"/>"));
    let mut formulas: Vec<String> = vec![];
    match kind {
        "cell" => {
            let op = c.operator.as_deref().ok_or("type=cell 要写 operator")?;
            let name = op_name(op).ok_or_else(|| format!("operator「{op}」认不出"))?;
            let two = matches!(name, "between" | "notBetween");
            formulas.push(cf_value(
                c.value.as_deref().ok_or("type=cell 要写 value")?,
                date1904,
            )?);
            match (two, &c.value2) {
                (true, Some(v)) => formulas.push(cf_value(v, date1904)?),
                (true, None) => return Err(format!("{op} 要写 value2（另一头）")),
                (false, Some(_)) => return Err(format!("{op} 不用 value2")),
                (false, None) => {}
            }
            r.set("operator", name);
        }
        "text" => {
            let t = c.text.as_deref().ok_or("type=text 要写 text")?;
            if t.is_empty() || t.chars().count() > 255 {
                return Err("text 要写 1 到 255 个字".into());
            }
            crate::xml::text_ok(t).map_err(|e| format!("text {e}"))?;
            r.set("operator", "containsText");
            r.set("text", &esc_attr(t));
            formulas.push(contains_formula(t, areas));
        }
        "formula" => formulas.push(formula(
            c.formula.as_deref().ok_or("type=formula 要写 formula")?,
        )?),
        "top" | "bottom" => {
            r.set("rank", &c.count.unwrap_or(10).to_string());
            if c.percent == Some(true) {
                r.set("percent", "1");
            }
            if kind == "bottom" {
                r.set("bottom", "1");
            }
        }
        _ => {}
    }
    if styled(ft) {
        let dxf = if has_style(c) {
            let base = base_dxf.and_then(|i| st.dxf(i)).cloned();
            Some(st.add_dxf(dxf_node(base.as_ref(), c, st.prefix())?))
        } else {
            base_dxf
        };
        match dxf {
            Some(i) => r.set("dxfId", &i.to_string()),
            None => {
                return Err(format!(
                    "type={kind} 要写满足时的样子：fill、font_color、bold 至少一样"
                ));
            }
        }
    }
    r.set("priority", &priority.to_string());
    if c.stop == Some(true) {
        r.set("stopIfTrue", "1");
    }
    for f in formulas {
        r.kids.push(Kid::El(node(&format!(
            "<{pfx}formula>{}</{pfx}formula>",
            esc(&f)
        ))));
    }
    match kind {
        "color_scale" => r.kids.push(Kid::El(color_scale(
            c.colors.as_deref().ok_or("type=color_scale 要写 colors")?,
            pfx,
        )?)),
        "data_bar" => r.kids.push(Kid::El(data_bar(
            c.color.as_deref().ok_or("type=data_bar 要写 color")?,
            pfx,
        )?)),
        _ => {}
    }
    Ok(r)
}

/// 换掉规则里的公式（`formula` 都在最前面）。
fn set_formulas(r: &mut Node, formulas: &[String]) {
    let pfx = r.prefix().to_string();
    r.remove("formula");
    let mut front: Vec<Kid> = formulas
        .iter()
        .map(|f| Kid::El(node(&format!("<{pfx}formula>{}</{pfx}formula>", esc(f)))))
        .collect();
    front.append(&mut r.kids);
    r.kids = front;
}

/// 改一条（没给 `type`）：只换给了的字段。`old` 是概况的读法，`areas` 是改后的范围。
fn edit_rule(
    r: &mut Node,
    old: &CfRule,
    c: &Conditional,
    areas: &[Area],
    range_changed: bool,
    st: &mut StyleSheet,
    date1904: bool,
) -> Result<(), String> {
    let ft = old.kind.as_str();
    let allowed = fields_of(ft);
    let label = match old.tool_type() {
        "other" => format!("{ft} 规则"),
        t => format!("{t} 规则"),
    };
    if let Some(f) = given(c).into_iter().find(|f| !allowed.contains(f)) {
        return Err(format!("这是{label}，不能改 {f}（要换种类就写 type）"));
    }
    match ft {
        "cellIs" if c.operator.is_some() || c.value.is_some() || c.value2.is_some() => {
            let name: String = match &c.operator {
                Some(op) => op_name(op)
                    .ok_or_else(|| format!("operator「{op}」认不出"))?
                    .to_string(),
                None => old.operator.clone().unwrap_or_else(|| "between".into()),
            };
            let two = matches!(name.as_str(), "between" | "notBetween");
            let mut fs = vec![match &c.value {
                Some(v) => cf_value(v, date1904)?,
                None => old.formulas.first().cloned().ok_or("要写 value")?,
            }];
            if two {
                fs.push(match &c.value2 {
                    Some(v) => cf_value(v, date1904)?,
                    None => old
                        .formulas
                        .get(1)
                        .cloned()
                        .ok_or("between、not_between 要写 value2（另一头）")?,
                });
            } else if c.value2.is_some() {
                return Err("value2 只用在 between、not_between".into());
            }
            r.set("operator", &name);
            set_formulas(r, &fs);
        }
        "containsText"
            if old.operator.as_deref().unwrap_or("containsText") == "containsText"
                && (c.text.is_some() || range_changed) =>
        {
            let t = c
                .text
                .clone()
                .or_else(|| old.text.clone())
                .unwrap_or_default();
            if t.is_empty() || t.chars().count() > 255 {
                return Err("text 要写 1 到 255 个字".into());
            }
            crate::xml::text_ok(&t).map_err(|e| format!("text {e}"))?;
            r.set("text", &esc_attr(&t));
            set_formulas(r, &[contains_formula(&t, areas)]);
        }
        // 只挪了范围：公式里的格子跟着新的左上角。
        "beginsWith" | "endsWith" | "notContainsText" if range_changed => {
            let t = old.text.clone().unwrap_or_default();
            if t.is_empty() {
                return Err("这条文字规则没写 text，挪不了范围：请在 Excel 里改".into());
            }
            let f = text_rule_formula(ft, &t, areas).ok_or("文字规则读不懂")?;
            set_formulas(r, &[f]);
        }
        "expression" if c.formula.is_some() => {
            set_formulas(r, &[formula(c.formula.as_deref().unwrap_or(""))?]);
        }
        "top10" => {
            if let Some(n) = c.count {
                r.set("rank", &n.to_string());
            }
            match c.percent {
                Some(true) => r.set("percent", "1"),
                Some(false) => r.unset("percent"),
                None => {}
            }
        }
        "colorScale" if c.colors.is_some() => {
            let pfx = r.prefix().to_string();
            let colors = c.colors.as_deref().unwrap_or_default();
            let fresh = color_scale(colors, &pfx)?;
            // 颜色个数不变：原来的 cfvo（最小、中间、最大怎么算）照留，只换颜色。
            let kept = r.kid("colorScale").and_then(|old| {
                let n = old
                    .kids
                    .iter()
                    .filter(|k| matches!(k, Kid::El(e) if e.local() == "color"))
                    .count();
                (n == colors.len()).then(|| {
                    let mut scale = old.clone();
                    let mut new_colors = fresh.kids.iter().filter_map(|k| match k {
                        Kid::El(e) if e.local() == "color" => e.get("rgb").map(str::to_string),
                        _ => None,
                    });
                    for k in scale.kids.iter_mut() {
                        if let Kid::El(e) = k
                            && e.local() == "color"
                            && let Some(rgb) = new_colors.next()
                        {
                            for a in ["theme", "tint", "indexed", "auto"] {
                                e.unset(a);
                            }
                            e.set("rgb", &rgb);
                        }
                    }
                    scale
                })
            });
            r.put(
                kept.unwrap_or(fresh),
                &["formula", "colorScale", "dataBar", "iconSet", "extLst"],
            );
        }
        "dataBar" if c.color.is_some() => {
            let rgb = match argb(c.color.as_deref().unwrap_or("")) {
                Some(x) if !x.is_empty() => x,
                _ => return Err("color 写 #RRGGBB（如 #638EC6）".into()),
            };
            let mut bar = r.kid("dataBar").cloned().ok_or("数据条读不懂")?;
            let mut col = bar.child("color");
            col.set("rgb", &rgb);
            bar.put(col, &["cfvo", "color", "extLst"]);
            r.put(
                bar,
                &["formula", "colorScale", "dataBar", "iconSet", "extLst"],
            );
        }
        _ => {}
    }
    if has_style(c) {
        let base = old.dxf.and_then(|i| st.dxf(i)).cloned();
        let i = st.add_dxf(dxf_node(base.as_ref(), c, st.prefix())?);
        r.set("dxfId", &i.to_string());
    }
    match c.stop {
        Some(true) => r.set("stopIfTrue", "1"),
        Some(false) => r.unset("stopIfTrue"),
        None => {}
    }
    Ok(())
}

/// 一条旧规则的改动：（删、改成的规则、新范围）。
type Change = (bool, Option<Node>, Option<Vec<Area>>);

/// 一张表上条件格式的改动：交回新的几块和 x14 要挪的优先级；预览、拒绝的原因记进 `said`（第几处）。
pub(super) fn conditional(
    ops: &[&Conditional],
    ex: &Existing,
    st: &mut StyleSheet,
    pfx: &str,
    at: &str,
    said: &mut Said,
    date1904: bool,
) -> Option<CfPlan> {
    let rules = &ex.objects.conditional;
    // 和扩展里的规则配对的主规则（Excel 2010 起的数据条）：交回配对的编号。
    let paired = |r: &CfRule| -> Option<String> {
        let id = r.ext_id.as_ref()?;
        ex.objects
            .partners
            .iter()
            .any(|p| p.ext_id.as_ref() == Some(id))
            .then(|| id.clone())
    };
    let mut pairs: Vec<(String, Option<String>)> = vec![];
    let total = rules.len();
    let main = rules.iter().filter(|r| !r.ext).count();
    let in_blocks: usize = ex
        .cf_blocks
        .iter()
        .map(|b| {
            b.kids
                .iter()
                .filter(|k| matches!(k, Kid::El(n) if n.local() == "cfRule"))
                .count()
        })
        .sum();
    if in_blocks != main {
        said.refuse_all(format!("{at}的条件格式读不懂，不能改"));
        return None;
    }
    let adds: Vec<&&Conditional> = ops.iter().filter(|c| c.rule.is_none()).collect();
    let k = adds.len() as u32;
    let dxfs_before: Vec<Dxf> = (0..)
        .map_while(|i| {
            st.dxf(i)
                .map(|n| Dxf::from_el(&El::parse(&n.xml()).unwrap_or_default()))
        })
        .collect();
    let describe = |n: &Node, st: &StyleSheet, sqref: &str| -> String {
        let block = format!(
            "<conditionalFormatting sqref=\"{sqref}\">{}</conditionalFormatting>",
            n.xml()
        );
        let mut o = SheetObjects::default();
        if let Some(el) = El::parse(&block) {
            o.take(&el);
        }
        let dxfs: Vec<Dxf> = (0..)
            .map_while(|i| {
                st.dxf(i)
                    .map(|n| Dxf::from_el(&El::parse(&n.xml()).unwrap_or_default()))
            })
            .collect();
        o.conditional
            .first()
            .map_or_else(String::new, |r| r.describe(&dxfs))
    };
    let mut new_blocks: Vec<Node> = vec![];
    let mut changes: HashMap<usize, Change> = HashMap::new();
    let mut next = 1u32;
    let before = said.refused();
    for (j, c) in ops.iter().enumerate() {
        match c.rule {
            None => {
                if c.delete {
                    said.refuse(j, format!("{at}：delete=true 要和 rule（编号）一起写"));
                    continue;
                }
                let Some(range) = c.range.as_deref() else {
                    said.refuse(
                        j,
                        format!("{at}：新加条件格式要写 range 和 type（改、删写 rule）"),
                    );
                    continue;
                };
                let Some(areas) = areas_of(range) else {
                    said.refuse(
                        j,
                        format!("{at}「{range}」不是范围的写法（写 B2:B20、B:B，几块用逗号）"),
                    );
                    continue;
                };
                if c.kind.is_none() {
                    said.refuse(
                        j,
                        format!("{at}{}：新加条件格式要写 type", sqref_of(&areas)),
                    );
                    continue;
                }
                match new_rule(c, &areas, next, st, pfx, None, date1904) {
                    Ok(r) => {
                        next += 1;
                        let sqref = sqref_of(&areas);
                        said.done(
                            j,
                            format!(
                                "{at}新加条件格式：{}",
                                dates_shown(describe(&r, st, &sqref), c, date1904)
                            ),
                        );
                        let mut b =
                            node(&format!("<{pfx}conditionalFormatting sqref=\"{sqref}\"/>"));
                        b.kids.push(Kid::El(r));
                        new_blocks.push(b);
                    }
                    Err(why) => said.refuse(j, format!("{at}{}：{why}", sqref_of(&areas))),
                }
            }
            Some(n) => {
                let n = n as usize;
                if n == 0 || n > total {
                    said.refuse(
                        j,
                        format!(
                            "{at}没有第 {n} 条条件格式（{}；编号看 excel_outline 写 sheet）",
                            if total == 0 {
                                "这张表没有条件格式".to_string()
                            } else {
                                format!("有 {total} 条")
                            }
                        ),
                    );
                    continue;
                }
                if rules[n - 1].ext {
                    said.refuse(
                        j,
                        format!(
                            "{at}第 {n} 条条件格式在扩展里，只能看，不能改、删（请在 Excel 里改）"
                        ),
                    );
                    continue;
                }
                if changes.contains_key(&n) {
                    said.refuse(j, format!("{at}第 {n} 条条件格式一批里改了两次，合成一处"));
                    continue;
                }
                let old = &rules[n - 1];
                if c.delete {
                    if !given(c).is_empty()
                        || c.range.is_some()
                        || c.kind.is_some()
                        || c.stop.is_some()
                    {
                        said.refuse(j, format!(
                            "{at}第 {n} 条：删的时候只写 rule 和 delete（多给的字段删不了也用不上）"
                        ));
                        continue;
                    }
                    said.done(
                        j,
                        format!(
                            "{at}删掉第 {n} 条条件格式（{}）",
                            old.describe(&dxfs_before)
                        ),
                    );
                    if let Some(id) = paired(old) {
                        pairs.push((id, None));
                    }
                    changes.insert(n, (true, None, None));
                    continue;
                }
                let new_areas = match c.range.as_deref() {
                    Some(r) => match areas_of(r) {
                        Some(a) => Some(a),
                        None => {
                            said.refuse(
                                j,
                                format!("{at}「{r}」不是范围的写法（写 B2:B20、B:B，几块用逗号）"),
                            );
                            continue;
                        }
                    },
                    None => None,
                };
                if c.kind.is_none()
                    && given(c).is_empty()
                    && c.stop.is_none()
                    && new_areas.is_none()
                {
                    said.refuse(
                        j,
                        format!("{at}第 {n} 条：没有给要改的（range、type、fill……至少一样）"),
                    );
                    continue;
                }
                let Some(old_areas) = pieces(&old.sqref) else {
                    said.refuse(
                        j,
                        format!(
                            "{at}第 {n} 条的范围「{}」认不出，请在 Excel 里改",
                            old.sqref
                        ),
                    );
                    continue;
                };
                let areas = new_areas.clone().unwrap_or_else(|| old_areas.clone());
                // 配对的：换种类连扩展里的一起去掉；换范围两边一起换；别的（颜色这类）扩展里另有一份，拒绝。
                if let Some(id) = paired(old) {
                    if c.kind.is_some() {
                        pairs.push((id, None));
                    } else if !given(c).is_empty() {
                        said.refuse(j, format!(
                            "{at}第 {n} 条是带扩展样式的数据条（Excel 2010 起的渐变、负值样式另存一份），只能改范围、换 type 或删；改颜色请在 Excel 里改"
                        ));
                        continue;
                    } else if let Some(a) = &new_areas
                        && sqref_of(a) != sqref_of(&old_areas)
                    {
                        if ex.ext_groups.get(&id).copied().unwrap_or(0) != 1 {
                            said.refuse(j, format!(
                                "{at}第 {n} 条的扩展样式和别的规则存在一块里，改范围请在 Excel 里改"
                            ));
                            continue;
                        }
                        pairs.push((id, Some(sqref_of(a))));
                    }
                }
                let old_node = rule_node(ex, n - 1).cloned();
                let Some(mut r) = old_node else {
                    said.refuse(j, format!("{at}的条件格式读不懂，不能改"));
                    continue;
                };
                let priority = old.priority.map(|p| p as u32);
                let result = if c.kind.is_some() {
                    new_rule(
                        c,
                        &areas,
                        priority.unwrap_or(0) + k,
                        st,
                        pfx,
                        old.dxf,
                        date1904,
                    )
                    .map(|mut nr| {
                        if priority.is_none() {
                            nr.unset("priority");
                        }
                        if c.stop.is_none() && old.stop {
                            nr.set("stopIfTrue", "1");
                        }
                        nr
                    })
                } else {
                    let changed = new_areas
                        .as_ref()
                        .is_some_and(|a| sqref_of(a) != sqref_of(&old_areas));
                    edit_rule(&mut r, old, c, &areas, changed, st, date1904).map(|_| r)
                };
                match result {
                    Ok(r) => {
                        said.done(
                            j,
                            format!(
                                "{at}第 {n} 条条件格式改成：{}",
                                dates_shown(describe(&r, st, &sqref_of(&areas)), c, date1904)
                            ),
                        );
                        changes.insert(n, (false, Some(r), new_areas));
                    }
                    Err(why) => said.refuse(j, format!("{at}第 {n} 条：{why}")),
                }
            }
        }
    }
    if said.refused() > before {
        return None;
    }
    // 原有的几块：删的去掉，改的换上，换了范围的单拿出来放在原来那块后面；优先级往后挪 k。
    let mut out = new_blocks;
    let mut number = 0usize;
    for block in &ex.cf_blocks {
        let mut b = block.clone();
        let rule_count = b
            .kids
            .iter()
            .filter(|k| matches!(k, Kid::El(n) if n.local() == "cfRule"))
            .count();
        let mut kids = vec![];
        let mut split = vec![];
        for kid in std::mem::take(&mut b.kids) {
            let Kid::El(mut r) = kid else {
                kids.push(kid);
                continue;
            };
            if r.local() != "cfRule" {
                kids.push(Kid::El(r));
                continue;
            }
            number += 1;
            let mut areas = None;
            if let Some((del, new, a)) = changes.remove(&number) {
                if del {
                    continue;
                }
                if let Some(n) = new {
                    // 改的那条已经按新的写了优先级（新写的照原来的加 k）
                    r = n;
                    areas = a;
                    if let Some(p) = r.get("priority").and_then(|v| v.parse::<u32>().ok())
                        && rules[number - 1].priority.map(|x| x as u32) == Some(p)
                    {
                        r.set("priority", &(p + k).to_string());
                    }
                }
            } else if let Some(p) = r.get("priority").and_then(|v| v.parse::<u32>().ok()) {
                r.set("priority", &(p + k).to_string());
            }
            match areas {
                Some(a) if rule_count > 1 => {
                    let mut nb = b.clone();
                    nb.kids = vec![Kid::El(r)];
                    nb.set("sqref", &sqref_of(&a));
                    nb.remove("extLst");
                    split.push(nb);
                }
                Some(a) => {
                    b.set("sqref", &sqref_of(&a));
                    kids.push(Kid::El(r));
                }
                None => kids.push(Kid::El(r)),
            }
        }
        b.kids = kids;
        if b.kids
            .iter()
            .any(|k| matches!(k, Kid::El(n) if n.local() == "cfRule"))
        {
            out.push(b);
        }
        out.extend(split);
    }
    Some((out, k, pairs))
}

/// 第 `i` 条（从 0 数）主命名空间的规则。
fn rule_node(ex: &Existing, i: usize) -> Option<&Node> {
    ex.cf_blocks
        .iter()
        .flat_map(|b| b.kids.iter())
        .filter_map(|k| match k {
            Kid::El(n) if n.local() == "cfRule" => Some(n),
            _ => None,
        })
        .nth(i)
}

// ---------- 数据验证 ----------

fn dv_value(kind: &str, v: &str, date1904: bool) -> Result<String, String> {
    let t = v.trim();
    if t.is_empty() {
        return Err("value 是空的".into());
    }
    if t.starts_with('=') {
        return formula(t);
    }
    let x = match kind {
        "date" => match crate::value::parse_date(t) {
            Some(x) => {
                let x = if date1904 { x - crate::OFFSET_1904 } else { x };
                if x < 0.0 {
                    return Err(format!("日期「{t}」太早"));
                }
                x
            }
            None => return Err(format!("「{t}」不是日期（写 2026-01-31）")),
        },
        _ => t
            .parse::<f64>()
            .ok()
            .filter(|x| x.is_finite())
            .ok_or_else(|| format!("「{t}」不是数"))?,
    };
    if matches!(kind, "whole" | "text_length") && x.fract() != 0.0 {
        return Err(format!("「{t}」要是整数"));
    }
    if kind == "text_length" && x < 0.0 {
        return Err("字数不能是负数".into());
    }
    Ok(crate::value::number_text(x))
}

/// 照请求写一条 `dataValidation`（`sqref` 另设）。
fn dv_node(v: &Validation, pfx: &str, date1904: bool) -> Result<Node, String> {
    let kind = v
        .kind
        .as_deref()
        .map(str::trim)
        .ok_or("要写 type（或 delete=true 去掉）")?;
    let file_type = match kind {
        "list" => "list",
        "whole" => "whole",
        "decimal" => "decimal",
        "date" => "date",
        "text_length" => "textLength",
        "custom" => "custom",
        _ => {
            return Err(format!(
                "type「{kind}」认不出（list、whole、decimal、date、text_length、custom）"
            ));
        }
    };
    let mut fields = vec![];
    for (on, name) in [
        (v.list.is_some(), "list"),
        (v.source.is_some(), "source"),
        (v.operator.is_some(), "operator"),
        (v.value.is_some(), "value"),
        (v.value2.is_some(), "value2"),
        (v.formula.is_some(), "formula"),
    ] {
        if on {
            fields.push(name);
        }
    }
    let allowed: &[&str] = match kind {
        "list" => &["list", "source"],
        "custom" => &["formula"],
        _ => &["operator", "value", "value2"],
    };
    if let Some(f) = fields.iter().find(|f| !allowed.contains(f)) {
        return Err(format!("type={kind} 不用 {f}"));
    }
    let mut n = node(&format!("<{pfx}dataValidation type=\"{file_type}\"/>"));
    let mut formulas = vec![];
    match kind {
        "list" => match (&v.list, &v.source) {
            (Some(items), None) => {
                if items.is_empty() {
                    return Err("list 至少写一个选项".into());
                }
                for i in items {
                    crate::xml::text_ok(i).map_err(|e| format!("选项「{i}」{e}"))?;
                }
                if let Some(i) = items.iter().find(|i| i.contains(',')) {
                    return Err(format!(
                        "选项「{i}」里有逗号（Excel 认不出），把选项写进格子再用 source"
                    ));
                }
                let joined = items.join(",");
                if joined.chars().count() > 255 {
                    return Err("选项连起来超过 255 个字，把选项写进格子再用 source".into());
                }
                formulas.push(format!("\"{}\"", joined.replace('"', "\"\"")));
            }
            (None, Some(src)) => formulas.push(formula(src)?),
            (Some(_), Some(_)) => return Err("list 和 source 只写一样".into()),
            (None, None) => return Err("type=list 要写 list（选项）或 source（选项在哪块）".into()),
        },
        "custom" => formulas.push(formula(
            v.formula.as_deref().ok_or("type=custom 要写 formula")?,
        )?),
        _ => {
            let op = v.operator.as_deref().unwrap_or("between");
            let name = op_name(op).ok_or_else(|| format!("operator「{op}」认不出"))?;
            let two = matches!(name, "between" | "notBetween");
            formulas.push(dv_value(
                kind,
                v.value.as_deref().ok_or("要写 value")?,
                date1904,
            )?);
            match (two, &v.value2) {
                (true, Some(x)) => formulas.push(dv_value(kind, x, date1904)?),
                (true, None) => return Err(format!("{op} 要写 value2（另一头）")),
                (false, Some(_)) => return Err(format!("{op} 不用 value2")),
                (false, None) => {}
            }
            if name != "between" {
                n.set("operator", name);
            }
        }
    }
    if v.strict == Some(false) {
        n.set("errorStyle", "warning");
    }
    if v.allow_blank != Some(false) {
        n.set("allowBlank", "1");
    }
    n.set("showInputMessage", "1");
    n.set("showErrorMessage", "1");
    if let Some(e) = &v.error {
        if e.chars().count() > 225 {
            return Err("error 最长 225 个字".into());
        }
        crate::xml::text_ok(e).map_err(|x| format!("error {x}"))?;
        n.set("error", &esc_attr(e));
    }
    if let Some(pr) = &v.prompt {
        if pr.chars().count() > 255 {
            return Err("prompt 最长 255 个字".into());
        }
        crate::xml::text_ok(pr).map_err(|x| format!("prompt {x}"))?;
        n.set("prompt", &esc_attr(pr));
    }
    for (i, f) in formulas.iter().enumerate() {
        n.kids.push(Kid::El(node(&format!(
            "<{pfx}formula{k}>{}</{pfx}formula{k}>",
            esc(f),
            k = i + 1
        ))));
    }
    Ok(n)
}

/// 一张表上数据验证的改动（照请求的先后）：交回新的 `dataValidations`（`None` 是去掉）。
#[allow(clippy::too_many_arguments)]
pub(super) fn validation(
    ops: &[&Validation],
    ex: &Existing,
    pfx: &str,
    date1904: bool,
    at: &str,
    said: &mut Said,
) -> Option<Option<Node>> {
    let mut ext: Vec<Area> = vec![];
    for v in ex.objects.validations.iter().filter(|v| v.ext) {
        let Some(p) = pieces(&v.sqref) else {
            said.refuse_all(format!(
                "{at}已有的数据验证范围「{}」认不出，请在 Excel 里改",
                v.sqref
            ));
            return None;
        };
        ext.extend(p);
    }
    let mut list: Vec<(Vec<Area>, Node)> = vec![];
    for n in ex
        .dv
        .iter()
        .flat_map(|d| d.kids.iter())
        .filter_map(|k| match k {
            Kid::El(n) if n.local() == "dataValidation" => Some(n),
            _ => None,
        })
    {
        let sqref = n.get("sqref").unwrap_or("");
        let Some(p) = pieces(sqref) else {
            said.refuse_all(format!(
                "{at}已有的数据验证范围「{sqref}」认不出，请在 Excel 里改"
            ));
            return None;
        };
        list.push((p, n.clone()));
    }
    let before = said.refused();
    for (j, v) in ops.iter().enumerate() {
        let Some(areas) = areas_of(&v.range) else {
            said.refuse(
                j,
                format!(
                    "{at}「{}」不是范围的写法（写 D2:D200、D:D，几块用逗号）",
                    v.range
                ),
            );
            continue;
        };
        let label = format!("{at}{}", sqref_of(&areas).replace(' ', ","));
        if ext.iter().any(|e| areas.iter().any(|a| overlaps(a, e))) {
            said.refuse(
                j,
                format!("{label}：这里有扩展里的数据验证，只能看，请在 Excel 里改"),
            );
            continue;
        }
        let new = if v.delete {
            let extra = [
                (v.kind.is_some(), "type"),
                (v.list.is_some(), "list"),
                (v.source.is_some(), "source"),
                (v.operator.is_some(), "operator"),
                (v.value.is_some(), "value"),
                (v.value2.is_some(), "value2"),
                (v.formula.is_some(), "formula"),
                // allow_blank、strict 的默认值（true）由清单补上，和没写分不出来：只拦写成 false 的。
                (v.allow_blank == Some(false), "allow_blank"),
                (v.prompt.is_some(), "prompt"),
                (v.error.is_some(), "error"),
                (v.strict == Some(false), "strict"),
            ];
            if let Some((_, f)) = extra.iter().find(|(on, _)| *on) {
                said.refuse(
                    j,
                    format!("{label}：去掉时只写 range 和 delete（多给了 {f}）"),
                );
                continue;
            }
            None
        } else {
            match dv_node(v, pfx, date1904) {
                Ok(n) => Some(n),
                Err(why) => {
                    said.refuse(j, format!("{label}：{why}"));
                    continue;
                }
            }
        };
        let mut hit = false;
        for (pcs, n) in list.iter_mut() {
            let mut left = std::mem::take(pcs);
            for a in &areas {
                left = left.into_iter().flat_map(|p| minus(p, a)).collect();
            }
            let old = n
                .get("sqref")
                .and_then(pieces)
                .map(|p| sqref_of(&p))
                .unwrap_or_default();
            if sqref_of(&left) != old {
                hit = true;
                n.set("sqref", &sqref_of(&left));
            }
            *pcs = left;
        }
        list.retain(|(p, _)| !p.is_empty());
        match new {
            Some(mut n) => {
                n.set("sqref", &sqref_of(&areas));
                let mut o = SheetObjects::default();
                if let Some(el) =
                    El::parse(&format!("<dataValidations>{}</dataValidations>", n.xml()))
                {
                    o.take(&el);
                }
                let text = o
                    .validations
                    .first()
                    .map_or_else(String::new, |d: &DataCheck| d.describe(date1904));
                said.done(j, format!("{label} 数据验证：{text}"));
                if hit {
                    said.warn(j, format!("{label}：新的数据验证盖掉了原来的"));
                }
                list.push((areas, n));
            }
            None => {
                if hit {
                    said.done(j, format!("{label}：去掉数据验证"));
                } else {
                    said.warn(j, format!("{label}：这块没有数据验证，不用去掉"));
                }
            }
        }
    }
    if said.refused() > before {
        return None;
    }
    if list.is_empty() {
        return Some(None);
    }
    let mut d = ex
        .dv
        .clone()
        .unwrap_or_else(|| node(&format!("<{pfx}dataValidations/>")));
    d.kids
        .retain(|k| !matches!(k, Kid::El(n) if n.local() == "dataValidation"));
    let count = list.len();
    let mut kids: Vec<Kid> = list.into_iter().map(|(_, n)| Kid::El(n)).collect();
    kids.append(&mut d.kids);
    d.kids = kids;
    d.set("count", &count.to_string());
    Some(Some(d))
}

// ---------- 筛选 ----------

/// 筛选的结果：新的 `autoFilter`（`None` 去掉）、要藏和要显示的行、`filterMode`、`_FilterDatabase` 的范围。
pub(super) struct FilterOut {
    pub(super) node: Option<Node>,
    pub(super) hide: Vec<u32>,
    pub(super) show: Vec<u32>,
    pub(super) mode: bool,
    pub(super) area: Option<Area>,
}

/// 一行要藏起来的行最多这么多（整块藏空行时卡住）。
const MAX_HIDE: usize = 100_000;

/// 筛选条件里的数、百分比、日期写成文件里的数（日期按工作簿的日期系统算序号）；别的交 `None`。
fn filter_number(s: &str, date1904: bool) -> Option<String> {
    let t = s.trim();
    if t.parse::<f64>().is_ok_and(f64::is_finite) {
        return Some(t.to_string());
    }
    if let Some(p) = t.strip_suffix('%')
        && let Ok(x) = p.trim().parse::<f64>()
    {
        return Some(crate::value::number_text(x / 100.0));
    }
    let d = crate::value::parse_date(t)?;
    Some(crate::value::number_text(if date1904 {
        d - crate::OFFSET_1904
    } else {
        d
    }))
}

/// 一列的条件写成 `filterColumn` 里的样子。`=` 的值是文字时写 `filters`（Excel 拿显示的字比）；是数、百分比、
/// 日期时写 `customFilters` 的等于（拿值比，数字格式、日期分组都不碍事），最多两个。
fn column_xml(conds: &[&FilterWhere], pfx: &str, date1904: bool) -> Result<String, String> {
    for c in conds {
        for v in std::iter::once(&c.value).chain(&c.values) {
            crate::xml::text_ok(v).map_err(|e| format!("值「{}」{e}", v.escape_debug()))?;
        }
    }
    let wild = |s: &str| s.replace('~', "~~").replace('*', "~*").replace('?', "~?");
    let val = |s: &str| -> String { filter_number(s, date1904).unwrap_or_else(|| wild(s.trim())) };
    if let [one] = conds {
        match one.op {
            Op::Eq => {
                let values: Vec<String> = if one.values.is_empty() {
                    vec![one.value.trim().to_string()]
                } else {
                    one.values.iter().map(|v| v.trim().to_string()).collect()
                };
                let numbers: Vec<Option<String>> =
                    values.iter().map(|v| filter_number(v, date1904)).collect();
                if numbers.iter().all(Option::is_none) {
                    let items: String = values
                        .iter()
                        .map(|v| format!("<{pfx}filter val=\"{}\"/>", esc_attr(v)))
                        .collect();
                    return Ok(format!("<{pfx}filters>{items}</{pfx}filters>"));
                }
                if numbers.iter().any(Option::is_none) {
                    return Err(
                        "= 的值里数（日期、百分比）和文字混在一起，Excel 存不了：分两列或分两次筛"
                            .into(),
                    );
                }
                if numbers.len() > 2 {
                    return Err("数、日期、百分比的 = 最多两个值（Excel 的自定义筛选只存两个）：改用 >=、<= 圈一段".into());
                }
                let items: String = numbers
                    .iter()
                    .flatten()
                    .map(|v| format!("<{pfx}customFilter val=\"{}\"/>", esc_attr(v)))
                    .collect();
                return Ok(format!("<{pfx}customFilters>{items}</{pfx}customFilters>"));
            }
            Op::Empty => return Ok(format!("<{pfx}filters blank=\"1\"/>")),
            _ => {}
        }
    }
    if conds.len() > 2 {
        return Err("同一列最多两个比较条件".into());
    }
    if conds.iter().any(|c| c.values.len() > 1) {
        return Err("同一列勾了几个值（values）时不能再加别的条件".into());
    }
    let items: String = conds
        .iter()
        .map(|c| {
            let v = if c.values.is_empty() {
                c.value.as_str()
            } else {
                c.values[0].as_str()
            };
            let (op, v) = match c.op {
                Op::Eq => ("equal", val(v)),
                Op::Ne => ("notEqual", val(v)),
                Op::Gt => ("greaterThan", val(v)),
                Op::Ge => ("greaterThanOrEqual", val(v)),
                Op::Lt => ("lessThan", val(v)),
                Op::Le => ("lessThanOrEqual", val(v)),
                Op::Contains => ("equal", format!("*{}*", wild(v.trim()))),
                Op::Empty => ("equal", String::new()),
                Op::NotEmpty => ("notEqual", " ".to_string()),
            };
            if op == "equal" {
                format!("<{pfx}customFilter val=\"{}\"/>", esc_attr(&v))
            } else {
                format!(
                    "<{pfx}customFilter operator=\"{op}\" val=\"{}\"/>",
                    esc_attr(&v)
                )
            }
        })
        .collect();
    let and = if conds.len() == 2 { " and=\"1\"" } else { "" };
    Ok(format!(
        "<{pfx}customFilters{and}>{items}</{pfx}customFilters>"
    ))
}

/// 一个条件给人看的样子：「分数 >= 80」「部门 = 销售、技术」「备注 包含「急」」。
fn cond_text(c: &FilterWhere) -> String {
    let col = c.column.trim();
    match c.op {
        Op::Empty => format!("{col} 是空的"),
        Op::NotEmpty => format!("{col} 不是空的"),
        Op::Contains => format!("{col} 包含「{}」", c.value.trim()),
        op => {
            let v = if c.values.is_empty() {
                c.value.trim().to_string()
            } else {
                c.values.join("、")
            };
            format!("{col} {} {v}", op.symbol())
        }
    }
}

/// 一张表的筛选。`hidden` 是现在隐藏的行；`rows` 是有内容的行（按存的值）。
#[allow(clippy::too_many_arguments)]
pub(super) fn filter(
    f: &Filter,
    ex: &Existing,
    hidden: &BTreeSet<u32>,
    rows: &HashMap<u32, &Row>,
    tables: &[(String, Area)],
    pfx: &str,
    date1904: bool,
    at: &str,
    said: &mut Said,
) -> Result<Option<FilterOut>, String> {
    let old = ex.filter_area();
    // 原来因筛选藏起来的行：在原筛选范围里（表头下面）且隐藏。
    let by_filter: Vec<u32> = old.map_or(vec![], |a| {
        hidden
            .iter()
            .copied()
            .filter(|&r| r > a.first_row && r <= a.last_row)
            .collect()
    });
    if f.range.trim().is_empty() {
        let Some(a) = old else {
            said.warn(0, format!("{at}没有筛选，不用去掉"));
            return Ok(None);
        };
        let mut line = format!("{at}去掉筛选 {a}");
        if !by_filter.is_empty() {
            line.push_str(&format!("，原来筛掉的 {} 行显示出来了", by_filter.len()));
        }
        said.done(0, line);
        return Ok(Some(FilterOut {
            node: None,
            hide: vec![],
            show: by_filter,
            mode: false,
            area: None,
        }));
    }
    let last = |c1: u32, c2: u32| {
        rows.values()
            .filter(|r| {
                r.cells
                    .iter()
                    .any(|c| (c1..=c2).contains(&c.col) && !c.is_blank())
            })
            .map(|r| r.row)
            .max()
            .unwrap_or(0)
    };
    let area = filter_area(&f.range, last).ok_or_else(|| {
        format!(
            "「{}」不是筛选范围的写法（写带表头行的一块，如 A1:F200 或 A1:F）",
            f.range
        )
    })?;
    if let Some((n, t)) = tables.iter().find(|(_, t)| overlaps(t, &area)) {
        return Err(format!(
            "{area} 和表格对象「{n}」（{t}）重叠：表格对象自带筛选，请在 Excel 里点"
        ));
    }
    let header: Vec<(u32, String)> = rows
        .get(&area.first_row)
        .map(|r| r.header())
        .unwrap_or_default()
        .into_iter()
        .filter(|(c, _)| (area.first_col..=area.last_col).contains(c))
        .collect();
    let conds = f.conditions.clone().unwrap_or_default();
    let tests = filter_tests(&conds, &header, area).map_err(|e| format!("{area}：{e}"))?;
    // 每列的条件 → filterColumn
    let mut by_col: std::collections::BTreeMap<u32, Vec<&FilterWhere>> = Default::default();
    for (t, c) in tests.iter().zip(&conds) {
        by_col.entry(t.col).or_default().push(c);
    }
    let mut columns = String::new();
    for (col, cs) in &by_col {
        let inner = column_xml(cs, pfx, date1904)
            .map_err(|e| format!("{area} {} 列：{e}", col_name(*col)))?;
        columns.push_str(&format!(
            "<{pfx}filterColumn colId=\"{}\">{inner}</{pfx}filterColumn>",
            col - area.first_col
        ));
    }
    let mut n = ex
        .filter
        .clone()
        .unwrap_or_else(|| node(&format!("<{pfx}autoFilter/>")));
    let keep_sort = old == Some(area);
    n.kids
        .retain(|k| keep_sort && matches!(k, Kid::El(x) if x.local() == "sortState"));
    n.set("ref", &area.to_string());
    let mut kids: Vec<Kid> = if columns.is_empty() {
        vec![]
    } else {
        node(&format!("<x>{columns}</x>")).kids
    };
    kids.append(&mut n.kids);
    n.kids = kids;
    let was =
        |r: u32| old.is_some_and(|a| r > a.first_row && r <= a.last_row) && hidden.contains(&r);
    let (mut hide, mut show) = (vec![], vec![]);
    if tests.is_empty() {
        show = by_filter.clone();
        let mut line = format!("{at}{area} 放了筛选的下拉箭头，没有条件");
        if !show.is_empty() {
            line.push_str(&format!("；原来筛掉的 {} 行显示出来了", show.len()));
        }
        said.done(0, line);
        return Ok(Some(FilterOut {
            node: Some(n),
            hide,
            show,
            mode: false,
            area: Some(area),
        }));
    }
    let data = area.last_row.saturating_sub(area.first_row) as usize;
    if data > MAX_HIDE * 10 {
        return Err(format!(
            "{area}：筛选范围太大（超过 {} 行），请缩小",
            MAX_HIDE * 10
        ));
    }
    let (mut shown, mut hidden_after) = (0usize, 0usize);
    for r in area.first_row + 1..=area.last_row {
        let empty = Row {
            row: r,
            hidden: false,
            cells: vec![],
        };
        let row = rows.get(&r).copied().unwrap_or(&empty);
        let ok = tests.iter().all(|t| t.row_ok(row));
        let now = hidden.contains(&r);
        let after = !ok || (now && !was(r));
        if after {
            hidden_after += 1;
        } else {
            shown += 1;
        }
        if after && !now {
            hide.push(r);
        } else if !after && now {
            show.push(r);
        }
    }
    for &r in &by_filter {
        if r > area.last_row || r <= area.first_row {
            show.push(r);
        }
    }
    if hide.len() > MAX_HIDE {
        return Err(format!(
            "{area}：要藏的行超过 {MAX_HIDE} 行（多半是范围里空行太多），请把范围缩到有内容的行"
        ));
    }
    let text: Vec<String> = conds.iter().map(cond_text).collect();
    said.done(
        0,
        format!(
            "{at}筛选 {area}：{}，筛出 {shown} 行，藏了 {hidden_after} 行",
            text.join("，且 ")
        ),
    );
    Ok(Some(FilterOut {
        node: Some(n),
        hide,
        show,
        mode: true,
        area: Some(area),
    }))
}

/// 工作簿里的 `_xlnm._FilterDatabase`：照每张表的筛选范围改、加、删（`Some` 是新的指向，`None` 删掉）。
pub(super) fn filter_names(xml: &str, changes: &[(usize, Option<String>)]) -> Result<String, Fail> {
    let bad = || Fail::Reject("工作簿的 XML 读不懂，不能改筛选范围的名称".into());
    let root = patch::shallow(xml).ok_or_else(bad)?;
    let pfx = root.prefix().to_string();
    let names = match root.child("definedNames") {
        Some(c) if !c.empty => {
            let full = patch::parse(c.raw(xml)).ok_or_else(bad)?;
            Some((c, full))
        }
        Some(c) => Some((c, patch::parse(c.raw(xml)).ok_or_else(bad)?)),
        None => None,
    };
    let mut p = Patches::default();
    let mut added = String::new();
    for (id, to) in changes {
        let found = names.as_ref().and_then(|(c, full)| {
            full.kids("definedName")
                .find(|d| {
                    d.attr("name")
                        .is_some_and(|n| n.eq_ignore_ascii_case("_xlnm._FilterDatabase"))
                        && d.attr("localSheetId") == Some(id.to_string().as_str())
                })
                .map(|d| (c.start + d.start, c.start + d.end))
        });
        let text = to.as_ref().map(|t| {
            format!(
                "<{pfx}definedName name=\"_xlnm._FilterDatabase\" localSheetId=\"{id}\" hidden=\"1\">{}</{pfx}definedName>",
                esc(t)
            )
        });
        match (found, text) {
            (Some((s, e)), t) => p.put(s, e, t.unwrap_or_default()),
            (None, Some(t)) => added.push_str(&t),
            (None, None) => {}
        }
    }
    if !added.is_empty() {
        match &names {
            Some((c, _)) if !c.empty => p.put(c.inner_end, c.inner_end, added),
            Some((c, _)) => p.put(
                c.start,
                c.end,
                format!("<{pfx}definedNames>{added}</{pfx}definedNames>"),
            ),
            None => {
                let at = root.place("definedNames", WORKBOOK_ORDER);
                p.put(
                    at,
                    at,
                    format!("<{pfx}definedNames>{added}</{pfx}definedNames>"),
                );
            }
        }
    }
    p.apply(xml).ok_or_else(bad)
}

/// `_xlnm._FilterDatabase` 指向的写法：`名单!$A$1:$D$9`。
pub(super) fn database_ref(sheet: &str, a: &Area) -> String {
    let abs = |c: u32, r: u32| format!("${}${r}", col_name(c));
    format!(
        "{}!{}:{}",
        crate::sheets::refs::prefix_text(&[sheet]),
        abs(a.first_col, a.first_row),
        abs(a.last_col.min(MAX_COL), a.last_row)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangles_subtract_into_at_most_four() {
        let a = Area::parse("B2:F10").unwrap();
        let cut = Area::parse("C4:D6").unwrap();
        let left: Vec<String> = minus(a, &cut).iter().map(Area::to_string).collect();
        assert_eq!(left, ["B2:F3", "B7:F10", "B4:B6", "E4:F6"]);
        assert!(minus(a, &Area::parse("A1:Z99").unwrap()).is_empty());
        assert_eq!(minus(a, &Area::parse("H1").unwrap()), vec![a]);
    }

    #[test]
    fn retag_keeps_the_rest_of_the_tag() {
        assert_eq!(
            retag(r#"<sheetPr codeName="S1">"#, "filterMode", Some("1")).unwrap(),
            r#"<sheetPr codeName="S1" filterMode="1">"#
        );
        assert_eq!(
            retag(r#"<x:sheetPr filterMode="1"/>"#, "filterMode", None).unwrap(),
            "<x:sheetPr/>"
        );
    }

    #[test]
    fn filter_columns_follow_excel() {
        let w = |op: Op, v: &str| FilterWhere {
            column: "A".into(),
            op,
            value: v.into(),
            values: vec![],
        };
        let eq = FilterWhere {
            values: vec!["销售".into(), "技术".into()],
            ..w(Op::Eq, "")
        };
        assert_eq!(
            column_xml(&[&eq], "", false).unwrap(),
            r#"<filters><filter val="销售"/><filter val="技术"/></filters>"#
        );
        assert_eq!(
            column_xml(&[&w(Op::Ge, "80"), &w(Op::Lt, "90")], "", false).unwrap(),
            r#"<customFilters and="1"><customFilter operator="greaterThanOrEqual" val="80"/><customFilter operator="lessThan" val="90"/></customFilters>"#
        );
        assert_eq!(
            column_xml(&[&w(Op::Contains, "a*b")], "", false).unwrap(),
            r#"<customFilters><customFilter val="*a~*b*"/></customFilters>"#
        );
        assert_eq!(
            column_xml(&[&w(Op::NotEmpty, "")], "", false).unwrap(),
            r#"<customFilters><customFilter operator="notEqual" val=" "/></customFilters>"#
        );
        assert!(
            column_xml(
                &[&w(Op::Gt, "1"), &w(Op::Lt, "5"), &w(Op::Ne, "3")],
                "",
                false
            )
            .is_err()
        );
        assert!(column_xml(&[&eq, &w(Op::Gt, "1")], "", false).is_err());
        // 数、百分比、日期的 = 写成自定义筛选的等于（拿值比）；日期按工作簿的日期系统。
        assert_eq!(
            column_xml(&[&w(Op::Eq, "80")], "", false).unwrap(),
            r#"<customFilters><customFilter val="80"/></customFilters>"#
        );
        let two = FilterWhere {
            values: vec!["50%".into(), "2026-10-01".into()],
            ..w(Op::Eq, "")
        };
        assert_eq!(
            column_xml(&[&two], "", false).unwrap(),
            r#"<customFilters><customFilter val="0.5"/><customFilter val="46296"/></customFilters>"#
        );
        assert_eq!(
            column_xml(&[&w(Op::Ge, "2026-10-01")], "", true).unwrap(),
            r#"<customFilters><customFilter operator="greaterThanOrEqual" val="44834"/></customFilters>"#
        );
        let three = FilterWhere {
            values: vec!["1".into(), "2".into(), "3".into()],
            ..w(Op::Eq, "")
        };
        assert!(
            column_xml(&[&three], "", false)
                .unwrap_err()
                .contains("最多两个")
        );
        let mixed = FilterWhere {
            values: vec!["1".into(), "销售".into()],
            ..w(Op::Eq, "")
        };
        assert!(
            column_xml(&[&mixed], "", false)
                .unwrap_err()
                .contains("混在一起")
        );
    }
}
