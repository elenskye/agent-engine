//! 内容、配对证据和读取完整性分别保存。
use super::{
    check_format, digest,
    extras::{Reader, math_text},
};
use crate::{Document, Result, model::*, pkg::Rel, xml::El};
use engine_core::Cancel;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) type Fields = BTreeMap<String, Value>;
#[derive(Debug, Serialize)]
pub struct Snapshot {
    pub(super) settings: Fields,
    pub(super) masters: Vec<Node>,
    pub(super) pages: Vec<Node>,
    #[serde(skip)]
    pub incomplete: Vec<String>,
    #[serde(skip)]
    pub uncovered: Vec<String>,
}
impl Snapshot {
    pub fn fingerprint(&self) -> String {
        format!(
            "ppt2:{}",
            digest(&serde_json::to_vec(self).expect("规范树可序列化"))
        )
    }
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct Node {
    pub fields: Fields,
    pub children: Vec<Node>,
    #[serde(skip)]
    pub id: String,
    #[serde(skip)]
    pub index: usize,
    #[serde(skip)]
    pub row_ids: Vec<Option<String>>,
    #[serde(skip)]
    pub column_ids: Vec<Option<String>>,
    #[serde(skip)]
    pub anchor_text: BTreeMap<String, Vec<u16>>,
    #[serde(skip)]
    pub creation: Option<String>,
    #[serde(skip)]
    pub local: Value,
    #[serde(skip)]
    pub label: String,
    #[serde(skip)]
    pub title: String,
    #[serde(skip)]
    pub body: String,
}
impl Node {
    pub(super) fn new(id: String, label: String) -> Self {
        Self {
            fields: Fields::new(),
            children: vec![],
            id,
            index: 0,
            row_ids: vec![],
            column_ids: vec![],
            anchor_text: BTreeMap::new(),
            creation: None,
            local: Value::Null,
            label,
            title: String::new(),
            body: String::new(),
        }
    }
    fn set(&mut self, name: &str, value: Value) {
        self.fields.insert(name.into(), value);
    }
    pub fn get(&self, name: &str) -> &Value {
        self.fields.get(name).unwrap_or(&Value::Null)
    }
    pub fn same(&self, other: &Self) -> bool {
        self.fields == other.fields
            && self.children.len() == other.children.len()
            && self
                .children
                .iter()
                .zip(&other.children)
                .all(|(a, b)| a.same(b))
    }
    pub fn content(&self) -> Value {
        json!(self)
    }
}

/// 取某个属性的求值结果，去除来源标签。不会把身份或部件名带进内容。
fn effective(value: Value) -> Value {
    match value {
        Value::Object(mut m) => {
            if m.len() == 2 && m.contains_key("from") && m.contains_key("value") {
                return effective(m.remove("value").unwrap());
            }
            if m.contains_key("shrink") && m.len() == 1 {
                return json!("shrink");
            }
            m.remove("lang");
            Value::Object(m.into_iter().map(|(k, v)| (k, effective(v))).collect())
        }
        Value::Array(v) => Value::Array(v.into_iter().map(effective).collect()),
        v => v,
    }
}

fn text_body(t: &TextBody) -> Value {
    let mut paras = Vec::new();
    for p in &t.paras {
        let mut plain = String::new();
        let mut runs: Vec<Value> = Vec::new();
        for span in &p.spans {
            let text = match &span.what {
                SpanKind::Field(kind) => format!("{{{kind}}}"),
                SpanKind::Math => math_text(&span.text),
                SpanKind::Break => "\u{b}".into(),
                SpanKind::Text => span.text.clone(),
            };
            if text.is_empty() {
                continue;
            }
            let props = if span.what == SpanKind::Math {
                Value::Null
            } else {
                effective(json!(&span.props))
            };
            let style = json!({"kind":span.what,"props":props,"link":span.link});
            let len = text.chars().count();
            if let Some(last) = runs.last_mut()
                && last["style"] == style
            {
                last["len"] = json!(last["len"].as_u64().unwrap_or(0) + len as u64);
            } else {
                runs.push(json!({"len":len,"style":style}));
            }
            plain.push_str(&text);
        }
        paras.push(json!({"text":plain,"runs":runs,"format":effective(json!({"level":p.level,"align":p.align,"margin_left":p.margin_left,"tabs":p.tabs,"default_tab":p.default_tab,"indent":p.indent,"line":p.line,"before":p.before,"after":p.after,"bullet":p.bullet,"end_size":if plain.is_empty(){json!(p.end_size)}else{Value::Null}}))}));
    }
    json!({"paras":paras,"format":effective(json!({"insets":t.insets,"anchor":t.anchor,"vertical":t.vertical,"wrap":t.wrap,"columns":t.columns,"column_gap":t.column_gap,"autofit":t.autofit}))})
}
fn plain(t: &Value) -> String {
    t["paras"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}
fn fill(reader: &mut Reader<'_>, value: Option<&Sourced<Fill>>) -> Result<Value> {
    Ok(match value.map(|v| &v.value) {
        Some(Fill::Picture(Some(part))) => json!({"picture":reader.binary(part)?}),
        Some(Fill::None) | None => Value::Null,
        Some(v) => json!(v),
    })
}
fn background(
    reader: &mut Reader<'_>,
    value: Option<&Sourced<Fill>>,
    theme: &Theme,
    map: &crate::model::color::ColorMap,
) -> Result<Value> {
    if value.is_some() {
        return fill(reader, value);
    }
    Ok(json!(Fill::Solid(crate::model::color::role_color(
        "bg1", theme, map
    ))))
}
fn raw_element<'a>(root: &'a El, e: &Element) -> Option<&'a El> {
    let id = e.id.0.last()?.to_string();
    root.descendants().find(|n| {
        matches!(
            n.name.as_str(),
            "p:sp" | "p:pic" | "p:cxnSp" | "p:grpSp" | "p:graphicFrame"
        ) && n
            .children
            .iter()
            .find_map(|x| x.child("p:cNvPr"))
            .is_some_and(|x| x.attr("id") == Some(&id))
    })
}
fn element(
    reader: &mut Reader<'_>,
    e: &Element,
    root: &El,
    rels: &[Rel],
    refs: &BTreeMap<u32, usize>,
    location: &str,
) -> Result<Node> {
    reader.cancel.check()?;
    let mut n = Node::new(e.id.to_string(), e.name.clone());
    n.creation = e.creation_id.clone();
    n.index =
        e.id.0
            .last()
            .and_then(|id| refs.get(id))
            .copied()
            .unwrap_or(0);
    n.set("name", json!(e.name));
    n.set("alt", json!(e.alt));
    n.set("hidden", json!(e.hidden));
    n.set(
        "slot",
        e.slot.as_ref().map_or(
            Value::Null,
            |s| json!({"kind":s.kind,"idx":s.idx,"levels":effective(json!(s.levels))}),
        ),
    );
    n.set("frame", json!(e.frame.as_ref().map(|v| v.value)));
    n.set("own_frame", json!(e.own_frame));
    n.set("fill", fill(reader, e.fill.as_ref())?);
    n.set("link", json!(e.link));
    if let Some(t) = &e.text {
        n.anchor_text
            .insert(String::new(), crate::model::comments::anchor_units(t));
        let body = text_body(t);
        n.body = plain(&body);
        n.set("text", body);
    }
    let kind = match &e.kind {
        Kind::TextBox => "text_box",
        Kind::Shape { geometry } => {
            n.set("shape", json!(geometry.value));
            "shape"
        }
        Kind::Connector {
            geometry,
            start,
            end,
        } => {
            let joint =
                |j: &Option<Joint>| j.map(|j| json!({"element":refs.get(&j.id),"site":j.site}));
            n.set("shape", json!(geometry.value));
            n.set("connection", json!([joint(start), joint(end)]));
            "connector"
        }
        Kind::Picture(p) => {
            let part = p.svg.as_ref().or(p.part.as_ref());
            n.set(
                "image",
                match part {
                    Some(p) => {
                        let digest = reader.binary(p)?;
                        if let Some(&(width, height)) = reader.image_sizes.get(p) {
                            json!({"digest":digest,"width":width,"height":height})
                        } else {
                            digest
                        }
                    }
                    None => Value::Null,
                },
            );
            n.set("crop", json!(p.crop));
            "picture"
        }
        Kind::Table(t) => {
            n.row_ids = t.rows.iter().map(|r| r.id.clone()).collect();
            n.column_ids = t.column_ids.clone();
            n.set("columns", json!(t.columns));
            n.set("table_style", json!(t.style_id));
            let mut rows = Vec::new();
            for (r, row) in t.rows.iter().enumerate() {
                reader.cancel.check()?;
                let mut cells = Vec::new();
                let min_height = row
                    .cells
                    .iter()
                    .map(|cell| {
                        let size = cell
                            .text
                            .paras
                            .iter()
                            .flat_map(|p| {
                                p.spans
                                    .iter()
                                    .filter(|s| !s.text.is_empty() || s.what != SpanKind::Text)
                                    .map(|s| s.props.size.value)
                                    .chain(
                                        p.spans
                                            .iter()
                                            .all(|s| s.text.is_empty() && s.what == SpanKind::Text)
                                            .then_some(p.end_size.value),
                                    )
                            })
                            .max()
                            .unwrap_or(0);
                        i64::from(size) * 127 + cell.insets[1].value + cell.insets[3].value
                    })
                    .max()
                    .unwrap_or(0);
                for (c, cell) in row.cells.iter().enumerate() {
                    n.anchor_text.insert(
                        crate::read::render::cell_address(r + 1, c),
                        crate::model::comments::anchor_units(&cell.text),
                    );
                    let text = text_body(&cell.text);
                    n.body.push_str(&plain(&text));
                    n.body.push('\n');
                    cells.push(json!({"text":text,"merge":[cell.col_span,cell.row_span, u32::from(cell.covered)],"fill":fill(reader,cell.fill.as_ref())?,"insets":effective(json!(cell.insets)),"anchor":cell.anchor.value}));
                }
                rows.push(
                    json!({"height":if row.height <= min_height {0}else{row.height},"cells":cells}),
                );
            }
            n.set("rows", json!(rows));
            "table"
        }
        Kind::Chart(c) => {
            let mut chart = json!({"types":c.types,"three_d":c.three_d,"title":c.title,"categories":c.categories,"series":c.series,"legend":c.legend,"axes":c.axes.iter().map(|a| { let mut a = a.clone(); if a.number_format.as_deref()==Some("General") {a.number_format=None;} a }).collect::<Vec<_>>(),"external":c.external});
            if let Some(part) = &c.part {
                let extra = reader.part(part, false)?;
                // 只归一数值缓存。字符串类别和自定义标签原样保留。
                if let Ok(root) = reader.pkg.xml(part) {
                    if root.name == "c:chartSpace" {
                        let raw: Vec<_> =
                            root.descendants().filter(|n| n.name == "c:ser").collect();
                        let order = crate::model::chart::series_order(
                            raw.iter()
                                .map(|n| n.child("c:order").and_then(|n| n.val("val"))),
                        );
                        if order.len() == c.series.len() {
                            for (i, j) in order.into_iter().enumerate() {
                                let is_numeric = |name| {
                                    raw[j].child(name).is_some_and(|n| {
                                        n.descendants().any(|v| {
                                            matches!(v.name.as_str(), "c:numCache" | "c:numLit")
                                        })
                                    })
                                };
                                for (field, numeric) in [
                                    ("values", is_numeric("c:val") || is_numeric("c:yVal")),
                                    ("x", is_numeric("c:xVal")),
                                    ("categories", is_numeric("c:cat")),
                                ] {
                                    if numeric {
                                        let values = if field == "categories"
                                            && chart["series"][i][field].is_null()
                                        {
                                            &mut chart["categories"]
                                        } else {
                                            &mut chart["series"][i][field]
                                        };
                                        for v in values.as_array_mut().into_iter().flatten() {
                                            if let Some(text) = v.as_str() {
                                                *v = json!(crate::model::chart::canonical_number(
                                                    text
                                                ));
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        let shared = chart["categories"].clone();
                        for series in chart["series"].as_array_mut().into_iter().flatten() {
                            if series["categories"] == shared {
                                series["categories"] = Value::Null;
                            }
                        }
                    } else if root.name == "cx:chartSpace" {
                        for series in chart["series"].as_array_mut().into_iter().flatten() {
                            for v in series["values"].as_array_mut().into_iter().flatten() {
                                if let Some(text) = v.as_str() {
                                    *v = json!(crate::model::chart::canonical_number(text));
                                }
                            }
                        }
                    }
                }
                n.set("chart_extra", extra);
            }
            n.set("chart", chart);
            if !c.complete {
                reader.incomplete.push(format!("{location} 图表未读全"));
            }
            if let Some(w) = &c.data_warning {
                reader.uncovered.push(format!("{location} 图表：{w}"));
            }
            "chart"
        }
        Kind::Group(children) => {
            for child in children {
                n.children
                    .push(element(reader, child, root, rels, refs, location)?);
            }
            "group"
        }
        Kind::SmartArt(_) => "smart_art",
        Kind::Embedded(p) => {
            n.set("program", json!(p));
            "embedded"
        }
        Kind::Audio => "audio",
        Kind::Video => "video",
        Kind::Ink => "ink",
        Kind::Model3d => "model3d",
        Kind::Unknown => "unknown",
    };
    n.set("kind", json!(kind));
    if let Some(raw) = raw_element(root, e) {
        reader.element_kind = kind.into();
        n.local = reader.node(raw, "", rels, false)?;
        n.set("extra", reader.node(raw, "", rels, true)?);
        if let Some(table) = raw.descendants().find(|e| e.name == "a:tbl") {
            n.set("table_borders", reader.table_borders(table, rels)?);
            let columns = table
                .child("a:tblGrid")
                .into_iter()
                .flat_map(|v| v.kids("a:gridCol"))
                .map(|v| reader.node(v, "a:tblGrid", rels, true))
                .collect::<Result<Vec<_>>>()?;
            n.set("column_extra", json!(columns));
            if let Some(rows) = n.fields.get_mut("rows").and_then(Value::as_array_mut) {
                for (row, raw_row) in rows.iter_mut().zip(table.kids("a:tr")) {
                    row["extra"] = reader.node(raw_row, "", rels, true)?;
                    if let Some(cells) = row["cells"].as_array_mut() {
                        for (cell, raw_cell) in cells.iter_mut().zip(raw_row.kids("a:tc")) {
                            cell["extra"] = reader.node(raw_cell, "a:tr", rels, true)?;
                        }
                    }
                }
            }
        }
        if kind == "smart_art" {
            let mut parts = BTreeMap::new();
            for rel in rels.iter().filter(|r| {
                matches!(
                    r.kind.as_str(),
                    "diagramData" | "diagramLayout" | "diagramQuickStyle" | "diagramColors"
                ) && raw
                    .descendants()
                    .any(|x| x.attrs.values().any(|v| v == &r.id))
            }) {
                parts.insert(rel.kind.clone(), reader.part(&rel.target, false)?);
                if rel.kind == "diagramData" {
                    let data = reader.pkg.xml(&rel.target)?;
                    let id = data
                        .descendants()
                        .find(|v| v.name == "dsp:dataModelExt")
                        .and_then(|v| v.attr("relId"));
                    let mut drawings = rels.iter().filter(|r| r.kind == "diagramDrawing");
                    let only = drawings.next().filter(|_| drawings.next().is_none());
                    if let Some(drawing) = id
                        .and_then(|id| {
                            rels.iter()
                                .find(|r| r.id == id && r.kind == "diagramDrawing")
                        })
                        .or(only)
                    {
                        n.set("diagram_drawing", reader.drawing(&drawing.target)?);
                    }
                }
            }
            n.set("diagram", json!(parts));
        }
        reader.element_kind.clear();
    } else {
        reader
            .incomplete
            .push(format!("{location} 未找到元素原始部件"));
    }
    Ok(n)
}
fn elements(
    reader: &mut Reader<'_>,
    list: &[Element],
    root: &El,
    rels: &[Rel],
    label: &str,
) -> Result<Vec<Node>> {
    let mut refs = BTreeMap::new();
    let mut stack: Vec<_> = list.iter().rev().collect();
    while let Some(e) = stack.pop() {
        if let Some(id) = e.id.0.last() {
            refs.insert(*id, refs.len());
        }
        if let Kind::Group(children) = &e.kind {
            stack.extend(children.iter().rev());
        }
    }
    reader.element_refs = refs.clone();
    list.iter()
        .map(|e| {
            element(
                reader,
                e,
                root,
                rels,
                &refs,
                &format!("{label} 元素 {}", e.id),
            )
        })
        .collect()
}
fn comments(page: &Page) -> Value {
    let ids: BTreeMap<_, _> = page
        .walk()
        .enumerate()
        .map(|(i, e)| (e.id.clone(), i))
        .collect();
    json!(page.comments.iter().map(|c| {
        let anchor=match &c.anchor {
            Anchor::Element(id)=>json!({"element":ids.get(id)}),
            Anchor::Text{id,cell,start,len,quote}=>json!({"element":ids.get(id),"cell":cell,"start":start,"len":len,"quote":quote}),
            _=>json!(c.anchor)
        };
        json!({"author":c.author,"time":c.time,"text":c.text,"resolved":c.resolved.unwrap_or(false),"anchor":anchor,"replies":c.replies.iter().map(|r|json!({"author":r.author,"time":r.time,"text":r.text})).collect::<Vec<_>>()})
    }).collect::<Vec<_>>())
}

// 层级自己的背景、颜色映射及样式声明，与求值后的内容分开。
fn layer_local(reader: &mut Reader<'_>, root: &El, rels: &[Rel]) -> Result<Value> {
    let mut value = serde_json::Map::new();
    for (key, node) in [
        ("background", root.path(&["p:cSld", "p:bg"])),
        (
            "color_map",
            root.child("p:clrMap").or_else(|| root.child("p:clrMapOvr")),
        ),
        ("styles", root.child("p:txStyles")),
    ] {
        if let Some(node) = node {
            value.insert(key.into(), reader.node(node, "", rels, false)?);
        }
    }
    Ok(json!(value))
}
pub fn snapshot(doc: &Document, cancel: &Cancel) -> Result<Snapshot> {
    check_format(doc)?;
    cancel.check()?;
    let deck = doc.deck();
    let mut reader = Reader::new(doc.readback_package()?, deck, cancel);
    let mut settings = Fields::new();
    settings.insert("size".into(), json!(deck.size));
    settings.insert("sections".into(), json!(deck.sections));
    settings.insert("shows".into(), json!(deck.shows));
    let main = reader
        .pkg
        .rels("")?
        .into_iter()
        .find(|r| r.kind == "officeDocument")
        .map(|r| r.target)
        .unwrap_or_default();
    settings.insert("presentation".into(), reader.part(&main, true)?);
    for rel in reader.pkg.rels(&main)? {
        if rel.kind == "tableStyles" {
            settings.insert("table_styles".into(), reader.part(&rel.target, false)?);
        } else if rel.kind == "presProps" {
            settings.insert("show_settings".into(), reader.part(&rel.target, false)?);
        } else if rel.kind == "notesMaster" {
            settings.insert("notes_master".into(), reader.note_part(&rel.target, true)?);
        }
    }
    let mut masters = Vec::new();
    let mut maps = Vec::new();
    for m in &deck.masters {
        cancel.check()?;
        let mut n = Node::new(m.reference.clone(), m.name.clone());
        n.set("name", json!(m.name));
        n.set("theme",json!({"name":m.theme.name,"colors":m.theme.colors,"major":m.theme.major,"minor":m.theme.minor}));
        n.set("theme_extra", reader.part(&m.theme.part, false)?);
        let mut root = reader.pkg.xml(&m.part)?;
        // 母版的页脚、日期、页码：另存会把空白的一级边距写成两个零。
        if let Some(tree) = root
            .children
            .iter_mut()
            .find(|n| n.name == "p:cSld")
            .and_then(|n| n.children.iter_mut().find(|n| n.name == "p:spTree"))
        {
            for shape in tree.children.iter_mut().filter(|n| n.name == "p:sp") {
                if !shape
                    .path(&["p:nvSpPr", "p:nvPr", "p:ph"])
                    .is_some_and(|ph| matches!(ph.attr("type"), Some("ftr" | "dt" | "sldNum")))
                {
                    continue;
                }
                if let Some(levels) = shape
                    .children
                    .iter_mut()
                    .find(|n| n.name == "p:txBody")
                    .and_then(|n| n.children.iter_mut().find(|n| n.name == "a:lstStyle"))
                {
                    levels
                        .children
                        .retain(|n| !n.exact("a:lvl1pPr", &[("marL", "0"), ("indent", "0")], 0));
                }
            }
        }
        let map = crate::model::color::mapping(&Default::default(), &root);
        n.set(
            "background",
            background(&mut reader, m.background.as_ref(), &m.theme, &map)?,
        );
        let mut layout_maps = Vec::new();
        n.set("styles", effective(json!(m.styles)));
        let rels = reader.pkg.rels(&m.part)?;
        n.local = layer_local(&mut reader, &root, &rels)?;
        let relations = reader.implicit(&root, &rels)?;
        if !relations.is_null() {
            n.set("relations", relations);
        }
        n.children = elements(&mut reader, &m.elements, &root, &rels, &m.reference)?;
        n.set("extra", reader.node(&root, "", &rels, true)?);
        for l in &m.layouts {
            let mut node = Node::new(l.reference.clone(), l.name.clone());
            node.set("name", json!(l.name));
            node.set("kind", json!(l.kind));
            node.set("show_master_shapes", json!(l.show_master_shapes));
            let root = reader.pkg.xml(&l.part)?;
            let lm = crate::model::color::mapping(&map, &root);
            node.set(
                "background",
                background(&mut reader, l.background.as_ref(), &m.theme, &lm)?,
            );
            layout_maps.push(lm);
            let rels = reader.pkg.rels(&l.part)?;
            node.local = layer_local(&mut reader, &root, &rels)?;
            let relations = reader.implicit(&root, &rels)?;
            if !relations.is_null() {
                node.set("relations", relations);
            }
            node.children = elements(&mut reader, &l.elements, &root, &rels, &l.reference)?;
            node.set("extra", reader.node(&root, "", &rels, true)?);
            n.children.push(node);
        }
        maps.push(layout_maps);
        masters.push(n);
    }
    let mut pages = Vec::new();
    for p in &deck.pages {
        cancel.check()?;
        let mut n = Node::new(p.slide_id.to_string(), format!("第 {} 页", p.number));
        n.creation = p.creation_id.map(|v| v.to_string());
        n.title = p.title().unwrap_or_default();
        if maps
            .get(p.layout.master)
            .and_then(|m| m.get(p.layout.layout))
            .is_some()
        {
            n.set("layout", json!([p.layout.master, p.layout.layout]));
        } else {
            n.set("layout", Value::Null);
        }
        n.set("hidden", json!(p.hidden));
        n.set("show_master_shapes", json!(p.show_master_shapes));
        let root = reader.pkg.xml(&p.part)?;
        let map = crate::model::color::mapping(
            maps.get(p.layout.master)
                .and_then(|v| v.get(p.layout.layout))
                .unwrap_or(&Default::default()),
            &root,
        );
        n.set(
            "background",
            match deck.masters.get(p.layout.master) {
                Some(m) => background(&mut reader, p.background.as_ref(), &m.theme, &map)?,
                None => fill(&mut reader, p.background.as_ref())?,
            },
        );
        let rels = reader.pkg.rels(&p.part)?;
        n.local = layer_local(&mut reader, &root, &rels)?;
        let relations = reader.implicit(&root, &rels)?;
        if !relations.is_null() {
            n.set("relations", relations);
        }
        n.children = elements(&mut reader, &p.elements, &root, &rels, &n.label)?;
        n.set("extra", reader.node(&root, "", &rels, true)?);
        n.body = n
            .children
            .iter()
            .filter(|e| {
                !matches!(
                    e.get("slot")["kind"].as_str(),
                    Some("title" | "center_title" | "footer" | "number" | "date")
                )
            })
            .map(|e| e.body.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if let Some(notes) = &p.notes {
            n.set("notes", text_body(&notes.text));
        }
        if let Some(rel) = rels.iter().find(|r| r.kind == "notesSlide") {
            n.set("notes_extra", reader.note_part(&rel.target, false)?);
        }
        n.set("comments", comments(p));
        if p.comments
            .iter()
            .any(|c| matches!(c.anchor, Anchor::Lost(_) | Anchor::Gone) || c.author.is_empty())
        {
            reader
                .incomplete
                .push(format!("{} 批注作者或锚点无法确定", n.label));
        }
        for (i, comment) in p.comments.iter().enumerate() {
            for (j, reply) in comment.replies.iter().enumerate() {
                cancel.check()?;
                if reply.author.is_empty() {
                    reader.incomplete.push(format!(
                        "{} 第 {} 条批注的第 {} 条回复作者无法确定",
                        n.label,
                        i + 1,
                        j + 1
                    ));
                }
            }
        }
        pages.push(n);
    }
    let mut incomplete = deck.warnings.clone();
    incomplete.extend(reader.incomplete);
    Ok(Snapshot {
        settings,
        masters,
        pages,
        incomplete,
        uncovered: reader.uncovered,
    })
}
