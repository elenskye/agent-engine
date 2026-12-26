//! 原生图表：图表部件与工作簿由 Excel 引擎写，PPT 管位置和包关系。
use super::{
    EditItem, Edited, P, R, Reason, Refused,
    change::{
        bad, close, declared, empty_slot, insert_at, located, meta, missing, refused, target,
    },
    object::{Board, Canvas, Object, metadata, numbered, slot_marker, xfrm},
    package::{Ids, Rel},
    patch::{kid, patch, set_attr},
    session::{Session, Touch, node, parse, tree},
};
use crate::{
    Limits,
    model::{ElementId, Frame, Kind, SlotKind, chart::shown},
};
use engine_core::Cancel;
use engine_excel::chart::part::{self, Data, Look, Part, Stop, Style};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

const C: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
const CX: &str = "http://schemas.microsoft.com/office/drawing/2014/chartex";
const CHART_TYPE: &str = "application/vnd.openxmlformats-officedocument.drawingml.chart+xml";
const CHART_EX_TYPE: &str = "application/vnd.ms-office.chartex+xml";
const CHART_EX_REL: &str = "http://schemas.microsoft.com/office/2014/relationships/chartEx";
const BOOK_TYPE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChartEdits {
    pub edits: Vec<ChartEdit>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChartEdit {
    pub action: ChartAction,
    pub page: usize,
    pub id: Option<String>,
    pub expect: Option<String>,
    pub name: Option<String>,
    pub area: Option<String>,
    pub grid: Option<Vec<i64>>,
    #[serde(rename = "box")]
    pub box_: Option<Vec<f64>>,
    pub chart: Map<String, Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartAction {
    Add,
    Edit,
    SetData,
    Replace,
}

struct Plan {
    indices: Vec<usize>,
    edit: ChartEdit,
    id: Option<ElementId>,
    owners: BTreeMap<String, usize>,
}

pub fn chart(
    bytes: &[u8],
    spec: &ChartEdits,
    limits: Limits,
    cancel: &Cancel,
) -> Result<Edited, Refused> {
    if spec.edits.is_empty() || spec.edits.len() > 50 {
        return Err(Refused::one("bad_args", "edits 要有 1 到 50 条。"));
    }
    let mut s = Session::open(bytes, limits, cancel)?;
    let source = s.source.clone();
    let deck = source.deck();
    let mut plans: Vec<Plan> = vec![];
    for (i, edit) in spec.edits.iter().enumerate() {
        cancel.check()?;
        let result = (|| {
            let page = s.page(edit.page)?;
            let positions = [
                edit.area.is_some(),
                edit.grid.is_some(),
                edit.box_.is_some(),
            ]
            .into_iter()
            .filter(|v| *v)
            .count();
            if positions > 1 {
                return Err(bad("位置写了两种，请只留一种"));
            }
            let kind = edit.chart.contains_key("type");
            let data = edit.chart.contains_key("data");
            let add = edit.action == ChartAction::Add;
            let id = if add {
                if edit.id.is_some() || edit.expect.is_some() {
                    return Err(bad("add 不收 id、expect"));
                }
                if positions != 1 {
                    return Err(bad("add 要写位置：area、grid、box 选一种"));
                }
                None
            } else {
                let e = target(deck, page, edit.id.as_deref(), edit.expect.as_deref(), true)?;
                if !matches!(e.kind, Kind::Chart(_)) {
                    return Err(bad("这个元素不是图表"));
                }
                Some(e.id.clone())
            };
            match edit.action {
                ChartAction::Add | ChartAction::Replace if !kind || !data => {
                    return Err(bad(format!(
                        "新建和整张换图表要有 type 和 data，缺 {}",
                        if !kind { "type" } else { "data" }
                    )));
                }
                ChartAction::Edit if data => {
                    return Err(bad("edit 只改样子；换数据用 set_data，整张换用 replace"));
                }
                ChartAction::Edit
                    if edit.chart.is_empty() && positions == 0 && edit.name.is_none() =>
                {
                    return Err(bad("edit 至少写一样要改的字段"));
                }
                ChartAction::SetData
                    if !data || edit.chart.len() != 1 || positions != 0 || edit.name.is_some() =>
                {
                    return Err(bad("set_data 只收 chart.data，样子另写一条 edit"));
                }
                _ => {}
            }
            read_fields(&edit.chart)?;
            let mut keys: Vec<String> = edit
                .chart
                .iter()
                .flat_map(|(key, value)| {
                    if matches!(key.as_str(), "series" | "axes" | "labels")
                        && let Some(items) = value.as_array()
                    {
                        let selector = match key.as_str() {
                            "axes" => "axis",
                            "series" => "name",
                            _ => "series",
                        };
                        return items
                            .iter()
                            .map(|v| {
                                format!("{key}.{}", v[selector].as_str().unwrap_or("整张图").trim())
                            })
                            .collect::<Vec<_>>();
                    }
                    vec![key.clone()]
                })
                .collect();
            if positions != 0 {
                keys.push("位置".into());
            }
            if edit.name.is_some() {
                keys.push("名字".into());
            }
            if let Some(plan) = plans
                .iter_mut()
                .find(|p| id.is_some() && p.id == id && p.edit.page == edit.page)
            {
                if matches!(plan.edit.action, ChartAction::Replace)
                    || edit.action == ChartAction::Replace
                {
                    return Err(refused(format!(
                        "和第 {} 条改同一图表，请分两次改",
                        plan.indices[0] + 1
                    )));
                }
                for key in &keys {
                    if let Some(other) = plan.owners.get(key) {
                        return Err(refused(format!(
                            "和第 {} 条改同一字段 {key}，请合成一条",
                            other + 1
                        )));
                    }
                }
                plan.indices.push(i);
                plan.owners.extend(keys.into_iter().map(|k| (k, i)));
                for (key, value) in &edit.chart {
                    if matches!(key.as_str(), "series" | "axes" | "labels")
                        && let Some(Value::Array(old)) = plan.edit.chart.get_mut(key)
                        && let Some(items) = value.as_array()
                    {
                        old.extend(items.clone());
                    } else {
                        plan.edit.chart.insert(key.clone(), value.clone());
                    }
                }
                if edit.name.is_some() {
                    plan.edit.name.clone_from(&edit.name);
                }
                if positions != 0 {
                    plan.edit.area.clone_from(&edit.area);
                    plan.edit.grid.clone_from(&edit.grid);
                    plan.edit.box_.clone_from(&edit.box_);
                }
                if edit.action == ChartAction::SetData {
                    plan.edit.action = ChartAction::SetData;
                }
            } else {
                plans.push(Plan {
                    indices: vec![i],
                    edit: edit.clone(),
                    id,
                    owners: keys.into_iter().map(|k| (k, i)).collect(),
                });
            }
            Ok(())
        })();
        if let Err(why) = result {
            s.refuse(i, located(edit.page, edit.id.as_deref(), why));
        }
    }
    // 关系可能从版式、母版或多个页指向同一部件。
    let mut inbound = BTreeMap::<String, usize>::new();
    for owner in s.package.reachable()? {
        for rel in s.package.rels(&owner)? {
            if let Some(part) = rel.part {
                *inbound.entry(part).or_default() += 1;
            }
        }
    }
    let mut names = BTreeMap::<usize, Vec<String>>::new();
    let mut claimed = BTreeSet::new();
    let mut moved = BTreeMap::<usize, BTreeMap<ElementId, (Frame, String)>>::new();
    for plan in &plans {
        cancel.check()?;
        let page = plan.edit.page - 1;
        let names = names
            .entry(page)
            .or_insert_with(|| deck.pages[page].walk().map(|e| e.name.clone()).collect());
        let reserved: Vec<_> = plans
            .iter()
            .filter(|p| p.edit.page == page + 1)
            .filter_map(|p| p.edit.name.as_deref().map(str::trim).map(str::to_owned))
            .collect();
        match apply(&mut s, plan, names, &reserved, &mut claimed, &inbound) {
            Ok(Some((id, frame))) => {
                moved
                    .entry(page)
                    .or_default()
                    .insert(id, (frame, "rect".into()));
            }
            Ok(None) => {}
            Err(why) => {
                s.refuse(
                    plan.indices[0],
                    located(plan.edit.page, plan.edit.id.as_deref(), why),
                );
            }
        }
    }
    for (page, moved) in moved {
        let i = plans
            .iter()
            .find(|p| p.edit.page == page + 1)
            .unwrap()
            .indices[0];
        let result = (|| {
            let text = s.text(&deck.pages[page].part)?;
            let doc = parse(&text)?;
            super::change::fields::connections(
                &mut s,
                page,
                &doc,
                &text,
                &BTreeSet::new(),
                &moved,
                (&[], i),
            )
        })();
        if let Err(why) = result {
            s.refuse(i, located(page + 1, None, why));
        }
    }
    s.finish()
}

struct Fields {
    kind: Option<String>,
    rows: Option<Vec<Vec<String>>>,
    look: Look,
}

fn read_fields(fields: &Map<String, Value>) -> Result<Fields, Reason> {
    if fields.values().any(Value::is_null) {
        return Err(bad("chart 字段不能写 null，请省略不用的字段"));
    }
    let mut fields = fields.clone();
    let kind = fields
        .remove("type")
        .map(serde_json::from_value::<String>)
        .transpose()
        .map_err(|_| bad("type 要写图型名"))?;
    let data = fields
        .remove("data")
        .map(serde_json::from_value::<Vec<Vec<String>>>)
        .transpose()
        .map_err(|_| bad("data 要写成字符串的二维数组"))?;
    let look = serde_json::from_value(Value::Object(fields))
        .map_err(|e| bad(format!("chart 写法不对：{e}")))?;
    Ok(Fields {
        kind,
        rows: data,
        look,
    })
}

fn stop(e: Stop, new: bool) -> Reason {
    match e {
        Stop::Engine(e) => Reason::new(e.kind(), e.to_string()),
        Stop::Refused(v) => Reason::new(if new { "bad_args" } else { "refused" }, v.join("；")),
    }
}

fn apply(
    s: &mut Session,
    plan: &Plan,
    names: &mut Vec<String>,
    reserved: &[String],
    claimed: &mut BTreeSet<(usize, u32)>,
    inbound: &BTreeMap<String, usize>,
) -> Result<Option<(ElementId, Frame)>, Reason> {
    let e = &plan.edit;
    let i = plan.indices[0];
    let page = e.page - 1;
    let source = s.source.clone();
    let deck = source.deck();
    let old = &deck.pages[page];
    let slide = &old.part;
    let text = s.text(slide)?;
    let doc = parse(&text)?;
    let Fields { kind, rows, look } = read_fields(&e.chart)?;
    let target = plan.id.as_ref().and_then(|id| old.find(id));
    let node_before = plan
        .id
        .as_ref()
        .map(|id| super::session::locate(&doc, id, true))
        .transpose()?;
    let mut frame = target
        .and_then(|e| e.frame.as_ref().map(|f| f.value))
        .unwrap_or_default();
    let mut occupied = None;
    let positioned = e.area.is_some() || e.grid.is_some() || e.box_.is_some();
    let mut ph = None;
    let mut want_slot = target.and_then(|t| t.slot.as_ref().map(|slot| (slot.idx, slot.kind)));
    if positioned {
        let master = deck.masters.get(old.layout.master).ok_or_else(missing)?;
        let layout = master.layouts.get(old.layout.layout).ok_or_else(missing)?;
        let canvas = Canvas::new(
            deck,
            old.layout,
            &s.package.xml(&master.part)?,
            &s.package.xml(&layout.part)?,
        );
        let mut board = Board::new(&canvas, e.page);
        let pos = board
            .place(
                &Object {
                    area: e.area.clone(),
                    grid: e.grid.clone(),
                    box_: e.box_.clone(),
                    ..Default::default()
                },
                false,
            )
            .map_err(|(k, w)| Reason::new(k, w))?;
        let mut placed = pos.rect.frame(pos.rotation);
        if target.is_some() && pos.slot.is_none() {
            placed.rotation = frame.rotation;
            placed.flip_h = frame.flip_h;
            placed.flip_v = frame.flip_v;
        }
        frame = placed;
        if let Some(at) = pos.slot {
            let slot = &canvas.slots[at];
            if !matches!(
                slot.kind,
                SlotKind::Chart | SlotKind::Object | SlotKind::Picture
            ) {
                return Err(bad("图表只能放进图表、内容或图片占位符"));
            }
            if target.is_some_and(|t| t.id.0.len() > 1) {
                return Err(bad("组合里的图表放不进占位符，位置请写 grid 或 box"));
            }
            if !claimed.insert((page, slot.idx)) {
                return Err(bad(format!("占位符 #{} 放了两次", slot.idx)));
            }
            if let Some(found) = old.walk().find(|x| {
                x.slot.as_ref().is_some_and(|sl| sl.idx == slot.idx)
                    && target.is_none_or(|t| t.id != x.id)
            }) {
                empty_slot(found, target.is_some(), false, slot.idx)?;
                occupied = Some(found);
            }
            ph = Some(slot_marker(slot));
            want_slot = Some(slot.key());
        }
    }
    if frame.width <= 0 || frame.height <= 0 {
        return Err(bad("图表的位置没有有效宽高，请写 box 或 grid"));
    }
    let used = target.or(occupied);
    let id = match used {
        Some(t) => t.id.clone(),
        None => ElementId(vec![s.next_id(page)?]),
    };
    let name = match &e.name {
        Some(name) => {
            let name = name.trim();
            if name.is_empty() || name.chars().any(|c| c.is_control() || !super::allowed(c)) {
                return Err(bad("name 不能为空或有控制字符"));
            }
            if names.contains(&name.to_string()) && used.is_none_or(|t| t.name != name) {
                return Err(bad(format!("名字「{name}」同一页里不能重")));
            }
            name.to_owned()
        }
        None => target.map(|t| t.name.clone()).unwrap_or_else(|| {
            numbered(
                &names.iter().chain(reserved).cloned().collect::<Vec<_>>(),
                "图表",
                1,
            )
        }),
    };
    if let Some(t) = used
        && let Some(at) = names.iter().position(|n| n == &t.name)
    {
        names.remove(at);
    }
    names.push(name.clone());
    let create = matches!(e.action, ChartAction::Add | ChartAction::Replace);
    let was_ex = target.is_some_and(
        |t| matches!(&t.kind,Kind::Chart(c) if c.types.iter().any(|t|t.starts_with("cx:"))),
    );
    let extended = if create {
        kind.as_deref().is_some_and(|k| part::is_extended(k.trim()))
    } else {
        was_ex
    };
    let wrapper = node_before
        .and_then(|n| n.parent_element())
        .filter(|n| n.tag_name().name() == "Choice")
        .and_then(|n| n.parent_element());
    if target.is_some_and(|t| t.alternate)
        && (!was_ex
            || wrapper.is_none_or(|w| {
                w.children()
                    .filter(|n| n.tag_name().name() == "Choice")
                    .count()
                    != 1
            }))
    {
        return Err(refused("兼容分支里的图表无法唯一定位"));
    }
    let mut old_info = None;
    let mut old_xml = None;
    let mut old_chart = None;
    let mut old_ref = None;
    let mut chart_rels = vec![];
    let mut workbook = None;
    let mut book_rid = None;
    if let Some(t) = target {
        let Kind::Chart(c) = &t.kind else {
            unreachable!()
        };
        if c.external {
            return Err(refused("外链数据只能看，不能改"));
        }
        let part = c.part.as_deref().ok_or_else(missing)?;
        let xml = s.text(part)?;
        let cd = parse(&xml)?;
        chart_rels = s.package.rels(part)?;
        if let Some(ext) = cd
            .descendants()
            .find(|n| n.has_tag_name((if was_ex { CX } else { C }, "externalData")))
        {
            let rel = ext
                .attribute((R, "id"))
                .and_then(|rid| chart_rels.iter().find(|r| r.id == rid));
            if let Some(rel) = rel {
                if rel.external {
                    return Err(refused("外链数据的图表只能看，不能改"));
                }
                book_rid = Some(rel.id.clone());
                workbook = rel.part.clone();
            } else if !create {
                return Err(refused("图表缺内嵌工作簿关系，请用 replace"));
            }
        }
        let info = part::read(&xml).map_err(refused)?;
        if !info.editable {
            return Err(refused(
                info.why.unwrap_or_else(|| "这种图表只能看，不能改".into()),
            ));
        }
        old_info = Some(info);
        old_xml = Some(xml);
        old_chart = Some(part.to_owned());
        old_ref = node_before
            .unwrap()
            .descendants()
            .find(|n| n.has_tag_name((if was_ex { CX } else { C }, "chart")))
            .and_then(|n| n.attribute((R, "id")).map(|rid| (n, rid.to_owned())));
        if old_ref.is_none() {
            return Err(missing());
        }
    }
    let book_bytes = if !create {
        workbook
            .as_deref()
            .map(|p| s.package.bytes(p))
            .transpose()?
    } else {
        None
    };
    let data = rows
        .as_ref()
        .map(|rows| {
            Data::parse(
                rows,
                if create {
                    kind.as_deref().unwrap()
                } else {
                    &old_info.as_ref().unwrap().kind
                },
            )
            .map_err(|v| bad(v.join("；")))
        })
        .transpose()?;
    let mut made = if create {
        let kind = kind.as_deref().unwrap();
        let size = if frame.width > deck.size.width / 2 {
            1400
        } else if frame.width >= deck.size.width / 3 {
            1200
        } else {
            1050
        };
        part::create(
            kind,
            data.as_ref().unwrap(),
            &look,
            &Style { size },
            Some(&s.cancel),
        )
        .map_err(|e| stop(e, true))?
    } else if let Some(data) = &data {
        let mut made = part::set_data_with_subtotals(
            old_xml.as_deref().unwrap(),
            book_bytes.as_deref(),
            data,
            look.subtotals.as_deref(),
            Some(&s.cancel),
        )
        .map_err(|e| stop(e, false))?;
        if kind.is_some() || look != Look::default() {
            let styled = part::edit_with_workbook(
                &made.xml,
                made.workbook.as_deref(),
                kind.as_deref(),
                &look,
                Some(&s.cancel),
            )
            .map_err(|e| stop(e, true))?;
            made.xml = styled.xml;
            made.workbook = styled.workbook.or(made.workbook);
            made.notes.extend(styled.notes);
        }
        made
    } else if e.chart.is_empty() {
        Part {
            xml: old_xml.as_deref().unwrap().to_owned(),
            workbook: None,
            notes: vec![],
        }
    } else {
        part::edit_with_workbook(
            old_xml.as_deref().unwrap(),
            book_bytes.as_deref(),
            kind.as_deref(),
            &look,
            Some(&s.cancel),
        )
        .map_err(|e| stop(e, true))?
    };
    let shared = old_chart.as_ref().is_some_and(|p| {
        inbound.get(p).copied().unwrap_or(0) > 1
            || deck
                .pages
                .iter()
                .flat_map(|p| p.walk())
                .filter(|e| matches!(&e.kind,Kind::Chart(c) if c.part.as_ref()==Some(p)))
                .count()
                > 1
    });
    let copied = !create && shared && !e.chart.is_empty();
    let new_chart = create || copied;
    let chart_part = if copied {
        let part = super::pages::copy::chart(s, old_chart.as_deref().unwrap())?;
        chart_rels = s.package.rels(&part)?;
        workbook = book_rid
            .as_ref()
            .and_then(|rid| chart_rels.iter().find(|r| &r.id == rid))
            .and_then(|r| r.part.clone());
        part
    } else if create {
        let stem = if extended { "chartEx" } else { "chart" };
        s.package.free(&format!("ppt/charts/{stem}"), "xml")
    } else {
        old_chart.clone().unwrap()
    };
    if create {
        chart_rels.clear();
        book_rid = None;
        workbook = None;
    }
    let changes_book = made.workbook.is_some();
    if let Some(book) = made.workbook.take() {
        let own = workbook
            .clone()
            .filter(|p| inbound.get(p).copied().unwrap_or(0) <= 1);
        let book_name = match own {
            Some(part) if !copied => {
                s.package.rewrite(&part, book.clone());
                part
            }
            own => {
                let part = own.unwrap_or_else(|| {
                    s.package
                        .free("ppt/embeddings/Microsoft_Excel_Sheet", "xlsx")
                });
                s.package.put(&part, BOOK_TYPE, book.clone());
                part
            }
        };
        let rid = book_rid
            .clone()
            .unwrap_or_else(|| Ids::new(&chart_rels).next());
        chart_rels.retain(|r| r.id != rid);
        chart_rels.push(Rel::to(
            &chart_part,
            rid.clone(),
            format!("{R}/package"),
            &book_name,
        ));
        let cd = parse(&made.xml)?;
        if extended
            && let Some(external) = cd
                .descendants()
                .find(|n| n.has_tag_name((CX, "externalData")))
        {
            let attr = external.attribute_node((R, "id")).ok_or_else(missing)?;
            if attr.value() != rid {
                made.xml = patch(&made.xml, vec![(attr.range_value(), rid)]);
            }
        } else if extended {
            let data = kid(cd.root_element(), CX, "chartData").ok_or_else(missing)?;
            made.xml = patch(
                &made.xml,
                vec![super::patch::inside(
                    &made.xml,
                    data,
                    true,
                    format!(
                        r#"<cx:externalData xmlns:cx="{CX}" xmlns:r="{R}" r:id="{rid}" cx:autoUpdate="0"/>"#
                    ),
                )],
            );
        } else if let Some(external) = kid(cd.root_element(), C, "externalData") {
            let updates = if let Some(auto) = kid(external, C, "autoUpdate") {
                set_attr(&made.xml, auto, "val", Some("0"))
                    .into_iter()
                    .collect()
            } else {
                vec![super::patch::inside(
                    &made.xml,
                    external,
                    false,
                    format!(r#"<c:autoUpdate xmlns:c="{C}" val="0"/>"#),
                )]
            };
            made.xml = patch(&made.xml, updates);
        } else {
            // externalData 位于 spPr/txPr 之后、printSettings/userShapes/extLst 之前。
            let root = cd.root_element();
            let at = root
                .children()
                .find(|n| {
                    n.tag_name().namespace() == Some(C)
                        && matches!(
                            n.tag_name().name(),
                            "printSettings" | "userShapes" | "extLst"
                        )
                })
                .map_or_else(|| close(&made.xml, root), |n| n.range().start);
            made.xml = patch(
                &made.xml,
                vec![(
                    at..at,
                    format!(
                        r#"<c:externalData xmlns:c="{C}" xmlns:r="{R}" r:id="{rid}"><c:autoUpdate val="0"/></c:externalData>"#
                    ),
                )],
            );
        }
        engine_excel::verify::chart_part_with_cancel(&made.xml, Some(&book), &s.cancel).map_err(
            |w| {
                if s.cancel.check().is_err() {
                    Reason::new("cancelled", "已取消")
                } else {
                    Reason::new("verify_failed", w)
                }
            },
        )?;
    } else if old_xml.as_deref() != Some(&made.xml) {
        let verified = engine_excel::verify::chart_part_with_cancel(
            &made.xml,
            book_bytes.as_deref(),
            &s.cancel,
        );
        s.cancel.check().map_err(crate::Error::from)?;
        // 只改样子不碰数：原来数就对不上的，留给 set_data。
        if let Err(why) = verified
            && old_xml
                .as_deref()
                .is_none_or(|x| engine_excel::verify::chart_data(x, book_bytes.as_deref()).is_ok())
        {
            return Err(Reason::new("verify_failed", why));
        }
    }
    s.cancel.check().map_err(crate::Error::from)?;
    let info = part::read(&made.xml).map_err(|w| Reason::new("verify_failed", w))?;
    if data
        .as_ref()
        .is_some_and(|data| !data.matches_series(&info))
    {
        return Err(Reason::new(
            "verify_failed",
            "图表的系列名字、数值或分类个数和所给数据不一致",
        ));
    }
    check_axis_look(&made.xml, &look)?;
    check_look(
        &info,
        &look,
        kind.as_deref(),
        old_info.as_ref().filter(|_| !create),
        data.is_some(),
    )?;
    if extended && create {
        // 样式、配色少一个，PowerPoint 就打不开整份文稿。
        let (style, colors) = part::extended_style();
        for (stem, ty, xml) in [("style", "Style", style), ("colors", "ColorStyle", colors)] {
            let side = s.package.free(&format!("ppt/charts/{stem}"), "xml");
            s.package.put(
                &side,
                &format!("application/vnd.ms-office.chart{}+xml", ty.to_lowercase()),
                xml.into_bytes(),
            );
            let rid = Ids::new(&chart_rels).next();
            chart_rels.push(Rel::to(
                &chart_part,
                rid,
                format!("http://schemas.microsoft.com/office/2011/relationships/chart{ty}"),
                &side,
            ));
        }
    }
    if new_chart {
        let ty = if extended { CHART_EX_TYPE } else { CHART_TYPE };
        s.package.put(&chart_part, ty, made.xml.into_bytes());
    } else if old_xml.as_deref() != Some(&made.xml) {
        s.package.rewrite(&chart_part, made.xml.into_bytes());
    }
    if new_chart || changes_book {
        s.package.set_rels(&chart_part, chart_rels);
    }
    let mut patches = vec![];
    if new_chart {
        let mut rels = s.package.rels(slide)?;
        let rid = Ids::new(&rels).next();
        rels.push(Rel::to(
            slide,
            rid.clone(),
            if extended {
                CHART_EX_REL.into()
            } else {
                format!("{R}/chart")
            },
            &chart_part,
        ));
        // 老版本看到的替身：一块浅灰的底。
        let stand_in = extended.then(|| {
            let part = s.package.free("ppt/media/image", "png");
            let grey = crate::build::png([1, 1], [8, 2], &[], &[0, 0xf2, 0xf2, 0xf2]);
            s.package.put(&part, "image/png", grey);
            let rid = Ids::new(&rels).next();
            rels.push(Rel::to(slide, rid.clone(), format!("{R}/image"), &part));
            rid
        });
        s.package.set_rels(slide, rels);
        if let Some((n, _)) = old_ref.filter(|_| !create || !extended && !was_ex) {
            let tag = n
                .attributes()
                .find(|a| a.namespace() == Some(R) && a.name() == "id")
                .ok_or_else(missing)?;
            patches.push((tag.range_value(), rid));
        } else {
            let destination = tree(&doc).ok_or_else(missing)?;
            let seed = s.seed(i).with(&name);
            let meta = if let Some(n) = node_before {
                let m = meta(n)?;
                let edits = set_attr(&text, m, "name", Some(&name))
                    .into_iter()
                    .collect();
                super::patch::copy(&text, m, destination, None, edits)
            } else {
                metadata(*id.0.last().unwrap(), &name, "", &seed)
            };
            let ph = ph
                .as_ref()
                .map_or_else(|| "<p:nvPr/>".into(), |ph| format!("<p:nvPr>{ph}</p:nvPr>"));
            let ph = if !positioned {
                node_before
                    .and_then(|n| kid(n, P, "nvGraphicFramePr"))
                    .and_then(|n| kid(n, P, "nvPr"))
                    .map_or(ph, |n| {
                        super::patch::copy(&text, n, destination, None, vec![])
                    })
            } else {
                ph
            };
            let transform = xfrm(
                "p",
                &super::change::fields::local_frame(old, &doc, &id, frame)?,
            );
            let xml = if let Some(image) = stand_in {
                host(
                    kind.as_deref().unwrap().trim(),
                    &meta,
                    &ph,
                    &transform,
                    &rid,
                    &image,
                )
            } else {
                declared(&format!(
                    r#"<p:graphicFrame><p:nvGraphicFramePr>{meta}<p:cNvGraphicFramePr/>{ph}</p:nvGraphicFramePr>{transform}<a:graphic><a:graphicData uri="{C}"><c:chart xmlns:c="{C}" r:id="{rid}"/></a:graphicData></a:graphic></p:graphicFrame>"#
                ))
            };
            if let Some(n) = node_before {
                patches.push((wrapper.unwrap_or(n).range(), xml));
            } else if occupied.is_some() {
                let n = node(&doc, &id)?;
                patches.push((n.range(), xml));
                super::change::warn_comments(s, old, &id)?;
            } else {
                let at = insert_at(&text, destination, None);
                patches.push((at..at, xml));
            }
        }
    }
    if let Some(n) = node_before.filter(|_| !(create && (extended || was_ex))) {
        let preview = wrapper
            .and_then(|w| w.children().find(|c| c.tag_name().name() == "Fallback"))
            .and_then(|f| kid(f, P, "pic"));
        if e.name.is_some() {
            patches.extend(set_attr(&text, meta(n)?, "name", Some(&name)));
            if let Some(pic) = preview {
                patches.extend(set_attr(&text, meta(pic)?, "name", Some(&name)));
            }
        }
        if positioned {
            let local = super::change::fields::local_frame(old, &doc, &id, frame)?;
            let mut edit_xml = super::change::fields::Xml::new(&text);
            super::change::fields::frame_patch(&mut edit_xml, n, local, false)?;
            if let Some(pic) = preview {
                super::change::fields::frame_patch(&mut edit_xml, pic, local, false)?;
            }
            patches.extend(edit_xml.finish());
            if let Some(ph) = ph {
                let nv = kid(n, P, "nvGraphicFramePr")
                    .and_then(|n| kid(n, P, "nvPr"))
                    .ok_or_else(missing)?;
                let marker = declared(&ph);
                let mut edit_xml = super::change::fields::Xml::new(&text);
                if let Some(old_ph) = kid(nv, P, "ph") {
                    edit_xml.replace(old_ph, marker);
                } else {
                    edit_xml.child(nv, nv.children().find(|c| c.is_element()), marker);
                }
                patches.extend(edit_xml.finish());
            }
        }
        if let Some(before) = &old_info
            && rows_present(e)
        {
            let points = |info: &part::Info| {
                info.series
                    .iter()
                    .map(|s| (s.categories.len(), s.values.len()))
                    .collect::<Vec<_>>()
            };
            if points(before) != points(&info)
                && doc.descendants().any(|n| {
                    n.tag_name().namespace() == Some(P)
                        && matches!(n.tag_name().name(), "bldGraphic" | "graphicEl")
                        && n.ancestors().any(|a| {
                            a.attribute("spid").and_then(|v| v.parse::<u32>().ok())
                                == id.0.last().copied()
                        })
                })
            {
                s.warnings.push(format!("第 {} 页 [{id}] 的系列或分类个数变了，请在 PowerPoint 的动画窗格检查图表动画。",e.page));
            }
        }
    }
    if wrapper.is_some() && was_ex && !create && !e.chart.is_empty() {
        s.warnings.push(format!(
            "第 {} 页 [{id}]：旧版 PowerPoint 的兼容预览还是改前的画面。",
            e.page
        ));
    }
    s.patch(slide, i, patches);
    s.prune_object_rels(slide);
    s.touch(page, Touch::Element(id.clone()));
    for note in made.notes {
        s.warnings.push(format!("第 {} 页 [{id}]：{note}", e.page));
    }
    let before = old_info
        .as_ref()
        .map(|info| format!("「{}」：{}", target.unwrap().name, summary(info)))
        .unwrap_or_default();
    let action = match e.action {
        ChartAction::Add => "新建图表",
        ChartAction::Edit => "修改图表",
        ChartAction::SetData => "更新图表数据",
        ChartAction::Replace => "整张换图表",
    };
    let after = format!("{action}「{name}」：{}", summary(&info));
    for &index in &plan.indices {
        s.items.push(EditItem {
            index,
            page: e.page,
            id: Some(id.to_string()),
            cell: None,
            before: before.clone(),
            after: after.clone(),
            status: "ok",
            says: String::new(),
        });
    }

    let previous = target.cloned();
    let moved = (positioned && used.is_some()).then(|| (id.clone(), frame));
    s.check(Box::new(move |deck, place| {
        let e = deck.pages[place(page).unwrap()]
            .find(&id)
            .ok_or_else(|| format!("[{id}] 不见了"))?;
        let Kind::Chart(c) = &e.kind else {
            return Err(format!("[{id}] 不是图表"));
        };
        if e.name != name
            || e.frame.as_ref().is_none_or(|f| f.value != frame)
            || e.slot.as_ref().map(|s| (s.idx, s.kind)) != want_slot
            || c.part.as_ref() != Some(&chart_part)
        {
            return Err(format!("[{id}] 的名字、位置或图表关系不对"));
        }
        if changes_book && (c.workbook.is_none() || c.data_warning.is_some()) {
            return Err(format!("[{id}] 的工作簿和缓存核对不过"));
        }
        if let Some(previous) = previous {
            let mut before = serde_json::to_value(&previous).unwrap();
            let mut after = serde_json::to_value(e).unwrap();
            for value in [&mut before, &mut after] {
                for key in ["kind", "name", "frame", "own_frame", "slot", "alternate"] {
                    value[key] = Value::Null;
                }
            }
            if before != after {
                return Err(format!("[{id}] 未指定的元素属性变了"));
            }
        }
        if c.title != info.title
            || c.legend.as_deref() != Some(info.legend.as_str())
            || c.axes != info.axes
            // 新式图表的模型里还有隐藏的系列、排列图的累计线。
            || (!info.chart_ex && c.series.len() != info.series.len())
        {
            return Err(format!("[{id}] 的标题、图例、坐标轴或系列个数不对"));
        }
        let mut series = c.series.iter().collect::<Vec<_>>();
        for expected in &info.series {
            let index = series.iter().position(|s| {
                s.name == expected.name
                    && (s.kind == expected.kind
                        || info.chart_ex && s.kind == layout(&expected.kind))
                    && s.secondary == expected.secondary
                    && s.color == expected.color
                    && s.shaded == expected.shaded
                    && s.labels.as_ref() == Some(&expected.labels)
                    && s.grouping == expected.grouping
                    && s.values
                        .iter()
                        .map(|v| v.as_deref().and_then(|v| v.trim().parse::<f64>().ok()))
                        .take(expected.values.len())
                        .eq(expected.values.iter().map(|v| v.map(shown)))
                    && (!info.complete || s.values.len() == expected.values.len())
            });
            let Some(index) = index else {
                return Err(format!(
                    "[{id}] 的系列「{}」的数据或样子不对",
                    expected.name
                ));
            };
            series.remove(index);
        }
        Ok(())
    }));
    Ok(moved)
}

/// 图型在 ChartEx 里的写法，模型照它记。
fn layout(kind: &str) -> String {
    let id = match kind {
        "histogram" | "pareto" => "clusteredColumn",
        "box_whisker" => "boxWhisker",
        k => k,
    };
    format!("cx:{id}")
}

/// 新式图表在页上的外壳：新版本画图，老版本看替身。两支是同一个元素，编号、名字、占位符一样。
fn host(kind: &str, meta: &str, ph: &str, transform: &str, rid: &str, image: &str) -> String {
    // 漏斗图比另外几种晚一版。
    let (need, date) = if kind == "funnel" {
        ("cx2", "2015/10/21")
    } else {
        ("cx1", "2015/9/8")
    };
    let place = transform
        .replace("<p:xfrm", "<a:xfrm")
        .replace("</p:xfrm>", "</a:xfrm>");
    declared(&format!(
        r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice xmlns:{need}="http://schemas.microsoft.com/office/drawing/{date}/chartex" Requires="{need}"><p:graphicFrame><p:nvGraphicFramePr>{meta}<p:cNvGraphicFramePr/>{ph}</p:nvGraphicFramePr>{transform}<a:graphic><a:graphicData uri="{CX}"><cx:chart xmlns:cx="{CX}" r:id="{rid}"/></a:graphicData></a:graphic></p:graphicFrame></mc:Choice><mc:Fallback><p:pic><p:nvPicPr>{meta}<p:cNvPicPr><a:picLocks noGrp="1" noRot="1" noChangeAspect="1" noMove="1" noResize="1" noEditPoints="1" noAdjustHandles="1" noChangeArrowheads="1" noChangeShapeType="1"/></p:cNvPicPr>{ph}</p:nvPicPr><p:blipFill><a:blip r:embed="{image}"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr>{place}<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic></mc:Fallback></mc:AlternateContent>"#
    ))
}

fn rows_present(e: &ChartEdit) -> bool {
    e.chart.contains_key("data")
}

fn summary(info: &part::Info) -> String {
    let mut out = format!(
        "{}，{} 个系列，{} 个分类",
        info.label,
        info.series.len(),
        info.series
            .iter()
            .map(|s| s.values.len())
            .max()
            .unwrap_or(0)
    );
    if let Some(title) = &info.title {
        out.push_str(&format!("，标题「{title}」"));
    }
    out.push_str(&format!(
        "，图例{}",
        match info.legend.as_str() {
            "none" => "关闭",
            "left" => "在左边",
            "right" => "在右边",
            "top" => "在上方",
            "bottom" => "在下方",
            _ => "在右上方",
        }
    ));
    for axis in &info.axes {
        let label = match axis.axis.as_str() {
            "value" => "数值轴",
            "secondary" => "次坐标轴",
            _ => "分类轴",
        };
        if let Some(title) = &axis.title {
            out.push_str(&format!("，{label}标题「{title}」"));
        }
        if let Some(format) = &axis.number_format {
            out.push_str(&format!("，{label}格式「{format}」"));
        }
    }
    for series in &info.series {
        out.push_str(&format!("，系列「{}」", series.name));
        if series.secondary {
            out.push_str("用次坐标轴");
        }
        if let Some(color) = &series.color {
            out.push_str(&format!("，颜色 {color}"));
        }
        if !series.labels.show.is_empty() {
            let labels = series
                .labels
                .show
                .iter()
                .map(|s| match s.as_str() {
                    "value" => "数值",
                    "category" => "分类",
                    "series_name" => "系列名",
                    "percent" => "百分比",
                    _ => s,
                })
                .collect::<Vec<_>>();
            out.push_str(&format!("，标签显示{}", labels.join("、")));
        }
    }
    out
}

/// 独立按坐标轴声明及交叉关系核对实际写入的轴，避免读写共用一份主次轴映射。
fn check_axis_look(xml: &str, look: &Look) -> Result<(), Reason> {
    if !look
        .axes
        .iter()
        .any(|a| a.title.is_some() || a.number_format.is_some())
    {
        return Ok(());
    }
    // 新式图表的轴由 engine-excel 的独立核对逐根查过。
    if part::read(xml).is_ok_and(|i| i.chart_ex) {
        return Ok(());
    }
    let fail = || {
        Reason::new(
            "verify_failed",
            "图表的实际坐标轴标题或数字格式和请求不一致",
        )
    };
    let doc = parse(xml)?;
    let area = doc
        .descendants()
        .find(|n| n.has_tag_name((C, "plotArea")))
        .ok_or_else(fail)?;
    let value = |n, tag| kid(n, C, tag).and_then(|k| k.attribute("val"));
    let axes: Vec<_> = area
        .children()
        .filter(|n| n.tag_name().namespace() == Some(C) && n.tag_name().name().ends_with("Ax"))
        .collect();
    let groups: BTreeSet<_> = area
        .children()
        .filter(|n| n.tag_name().namespace() == Some(C) && n.tag_name().name().ends_with("Chart"))
        .filter_map(|n| {
            let ids: Vec<u32> = super::patch::kids(n, C, "axId")
                .filter_map(|k| k.attribute("val")?.parse().ok())
                .collect();
            match ids.as_slice() {
                [a, b, ..] => {
                    let axis = |id| {
                        axes.iter().find(|axis| {
                            value(**axis, "axId").and_then(|v| v.parse::<u32>().ok()) == Some(id)
                        })
                    };
                    let swap = match (axis(*a), axis(*b)) {
                        (Some(x), Some(y)) => {
                            x.tag_name().name() == "valAx"
                                && (matches!(y.tag_name().name(), "catAx" | "dateAx")
                                    || (n.has_tag_name((C, "scatterChart"))
                                        && matches!(value(*x, "axPos"), Some("l" | "r"))
                                        && matches!(value(*y, "axPos"), Some("b" | "t"))))
                        }
                        _ => false,
                    };
                    Some(if swap { (*b, *a) } else { (*a, *b) })
                }
                _ => None,
            }
        })
        .collect();
    let mut ordered: Vec<_> = groups.into_iter().collect();
    ordered.sort_by_key(|(a, b)| {
        let mut score = (0, 0, 0, usize::MAX);
        for (index, axis) in axes.iter().enumerate() {
            if value(*axis, "axId")
                .and_then(|v| v.parse::<u32>().ok())
                .is_some_and(|id| id == *a || id == *b)
            {
                score.0 += usize::from(value(*axis, "crosses") == Some("max"));
                score.1 += usize::from(matches!(value(*axis, "axPos"), Some("t" | "r")));
                score.2 += usize::from(
                    kid(*axis, C, "delete").is_some()
                        && !matches!(value(*axis, "delete"), Some("0" | "false")),
                );
                score.3 = score.3.min(index);
            }
        }
        score
    });
    for want in &look.axes {
        if want.title.is_none() && want.number_format.is_none() {
            continue;
        }
        let id = match want.axis.trim() {
            "category" => ordered.first().map(|p| p.0),
            "value" => ordered.first().map(|p| p.1),
            "secondary" => ordered.get(1).map(|p| p.1),
            _ => None,
        }
        .ok_or_else(fail)?;
        let axis = axes
            .iter()
            .find(|n| value(**n, "axId").and_then(|v| v.parse::<u32>().ok()) == Some(id))
            .ok_or_else(fail)?;
        if let Some(title) = &want.title {
            let got = kid(*axis, C, "title")
                .map(|t| {
                    t.descendants()
                        .filter(|n| n.has_tag_name((super::A, "p")))
                        .map(|p| {
                            p.descendants()
                                .filter(|n| n.has_tag_name((super::A, "t")))
                                .filter_map(|n| n.text())
                                .collect::<String>()
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_default();
            if got != title.trim() {
                return Err(fail());
            }
        }
        if let Some(format) = &want.number_format {
            let got = kid(*axis, C, "numFmt")
                .filter(|n| !matches!(n.attribute("sourceLinked"), Some("1" | "true")))
                .and_then(|n| n.attribute("formatCode"))
                .unwrap_or_default();
            if got != format.trim() {
                return Err(fail());
            }
        }
    }
    Ok(())
}

/// 读回写入器交回的部件，逐项对照明确要求的样子。
fn check_look(
    info: &part::Info,
    look: &Look,
    kind: Option<&str>,
    old: Option<&part::Info>,
    data_changed: bool,
) -> Result<(), Reason> {
    let fail = |what: &str| Reason::new("verify_failed", format!("图表的{what}和请求不一致"));
    let text_agrees = |want: &Option<String>, got: Option<&str>| {
        want.as_deref().is_none_or(|w| {
            let w = w.trim();
            if w.is_empty() {
                got.is_none_or(str::is_empty)
            } else {
                got == Some(w)
            }
        })
    };
    if !text_agrees(&look.title, info.title.as_deref())
        || !text_agrees(&look.legend, Some(&info.legend))
    {
        return Err(fail("标题或图例"));
    }
    if let Some(old) = old {
        if (look.title.is_none() && old.title != info.title)
            || (look.legend.is_none() && old.legend != info.legend)
        {
            return Err(fail("未指定的标题或图例"));
        }
        // 换图型、次轴和分类类型可能使坐标轴重建；其余情形未指定的轴属性应原样保留。
        if kind.is_none()
            && !data_changed
            && look
                .series
                .iter()
                .all(|s| s.kind.is_none() && s.secondary.is_none())
        {
            for axis in &old.axes {
                let mut want = axis.clone();
                let got = info
                    .axes
                    .iter()
                    .find(|a| a.axis == axis.axis)
                    .ok_or_else(|| fail("未指定的坐标轴"))?;
                if let Some(change) = look.axes.iter().find(|a| a.axis.trim() == axis.axis) {
                    if change.title.is_some() {
                        want.title = got.title.clone();
                    }
                    if change.number_format.is_some() {
                        want.number_format = got.number_format.clone();
                    }
                }
                if want != *got {
                    return Err(fail("未指定的坐标轴属性"));
                }
            }
        }
    }
    for axis in &look.axes {
        // 单写轴名等于没改东西。
        if axis.title.is_none() && axis.number_format.is_none() {
            continue;
        }
        let got = info
            .axes
            .iter()
            .find(|a| a.axis == axis.axis.trim())
            .ok_or_else(|| fail("坐标轴"))?;
        if !text_agrees(&axis.title, got.title.as_deref())
            || !text_agrees(&axis.number_format, got.number_format.as_deref())
        {
            return Err(fail("坐标轴标题或数字格式"));
        }
    }
    let index = |name: &str| {
        let name = name.trim();
        info.series
            .iter()
            .position(|s| s.name.trim() == name)
            .or_else(|| {
                name.strip_prefix('#')?
                    .trim()
                    .parse::<usize>()
                    .ok()?
                    .checked_sub(1)
            })
    };
    for (k, series) in info.series.iter().enumerate() {
        let own = look.series.iter().find(|s| index(&s.name) == Some(k));
        let previous = old
            .and_then(|old| {
                if !data_changed {
                    old.series.get(k)
                } else {
                    let mut found = old.series.iter().filter(|s| s.name == series.name);
                    let first = found.next()?;
                    found.next().is_none().then_some(first)
                }
            })
            .filter(|s| s.kind == series.kind);
        if let Some(before) = previous
            && own.is_none_or(|s| s.color.is_none())
            && (before.color != series.color || before.shaded != series.shaded)
        {
            return Err(fail("未指定的系列颜色"));
        }
        let want_kind = own.and_then(|s| s.kind.as_deref()).or(kind);
        if want_kind.is_some_and(|t| t.trim() != series.kind)
            || own
                .and_then(|s| s.secondary)
                .is_some_and(|s| s != series.secondary)
            || own.and_then(|s| s.color.as_deref()).is_some_and(|c| {
                let c = c.trim();
                if c.is_empty() {
                    series.color.is_some()
                } else {
                    series
                        .color
                        .as_deref()
                        .is_none_or(|got| !got.eq_ignore_ascii_case(c))
                }
            })
        {
            return Err(fail("系列图型、次坐标轴或颜色"));
        }
        let whole = look.labels.iter().find(|l| l.series.is_none());
        let own = look
            .labels
            .iter()
            .find(|l| l.series.as_deref().is_some_and(|s| index(s) == Some(k)));
        let show = own
            .and_then(|l| l.show.as_ref())
            .or_else(|| whole.and_then(|l| l.show.as_ref()));
        let position = own
            .and_then(|l| l.position.as_ref())
            .or_else(|| whole.and_then(|l| l.position.as_ref()))
            .cloned();
        let format = own
            .and_then(|l| l.number_format.as_ref())
            .or_else(|| whole.and_then(|l| l.number_format.as_ref()))
            .cloned();
        if let Some(before) = previous
            && whole.is_none()
            && own.is_none()
        {
            let mut labels = before.labels.clone();
            if data_changed {
                labels.points = series.labels.points;
            }
            if labels != series.labels {
                return Err(fail("未指定的数据标签"));
            }
        }
        if show.is_some_and(|show| {
            show.iter().map(|s| s.trim()).collect::<BTreeSet<_>>()
                != series.labels.show.iter().map(String::as_str).collect()
        }) || (!series.labels.show.is_empty()
            && (!text_agrees(&position, series.labels.position.as_deref())
                || !text_agrees(&format, series.labels.number_format.as_deref())))
        {
            return Err(fail("数据标签"));
        }
    }
    Ok(())
}
