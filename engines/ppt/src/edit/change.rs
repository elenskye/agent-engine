//! ppt_object：认原稿里的编号，按字段合并一批改动，再给 Session 原文字节补丁。
pub(super) mod fields;
mod position_check;
mod tables;

use super::{
    A, EditItem, Edited, P, Problems, R, Reason, Refused,
    create::Media,
    esc, expect,
    object::{Board, Canvas, Object, Stack},
    package::{Ids, Rel},
    patch::{kid, patch, set_attr, tag},
    picture::upright,
    session::{Session, Touch, find, node, parse},
};
use crate::{
    Limits,
    model::{Element, ElementId, Frame, Kind, Page},
};
use engine_core::Cancel;
use roxmltree::Node;
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObjectEdits {
    pub edits: Vec<ObjectEdit>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObjectEdit {
    pub action: ObjectAction,
    pub page: usize,
    pub id: Option<String>,
    pub expect: Option<String>,
    // 必须区分没给 merge 和给了空数组。
    pub object: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectAction {
    Add,
    Edit,
    SetData,
    Replace,
    Delete,
}

pub(super) fn bad(why: impl Into<String>) -> Reason {
    Reason::new("bad_args", why)
}
pub(super) fn refused(why: impl Into<String>) -> Reason {
    Reason::new("refused", why)
}
pub(super) fn missing() -> Reason {
    refused("认不准元素里的 XML，改不了。")
}

pub(super) fn located(page: usize, id: Option<&str>, why: Reason) -> Reason {
    let at = format!("第 {page} 页");
    if why.detail.contains(&at) {
        return why;
    }
    let id = id.filter(|id| !id.is_empty()).map(|id| format!("[{id}]"));
    let at = match id {
        Some(id) if !why.detail.contains(&id) => format!("{at} {id}"),
        _ => at,
    };
    Reason::new(why.kind, format!("{at}：{}", why.detail))
}

#[derive(Default)]
pub(super) struct Change {
    id: Option<ElementId>,
    action: Option<ObjectAction>,
    fields: Map<String, Value>,
    owners: BTreeMap<String, usize>,
    edits: Vec<usize>,
}

fn field_names(map: &Map<String, Value>) -> Vec<String> {
    map.iter()
        .flat_map(|(key, value)| {
            if matches!(key.as_str(), "table" | "picture")
                && let Some(sub) = value.as_object()
            {
                return sub.keys().map(|k| format!("{key}.{k}")).collect::<Vec<_>>();
            }
            vec![if matches!(key.as_str(), "area" | "grid" | "box") {
                "位置".into()
            } else {
                key.clone()
            }]
        })
        .collect()
}

fn merge(map: &mut Map<String, Value>, new: &Map<String, Value>) {
    for (k, v) in new {
        if matches!(k.as_str(), "table" | "picture")
            && let Some(sub) = v.as_object()
        {
            let dst = map.entry(k).or_insert_with(|| Value::Object(Map::new()));
            if let Some(dst) = dst.as_object_mut() {
                dst.extend(sub.clone());
            }
        } else {
            map.insert(k.clone(), v.clone());
        }
    }
}

pub fn change(
    bytes: &[u8],
    spec: &ObjectEdits,
    images: &dyn Fn(&str) -> Result<Vec<u8>, String>,
    limits: Limits,
    cancel: &Cancel,
) -> Result<Edited, Refused> {
    if spec.edits.is_empty() || spec.edits.len() > 200 {
        return Err(Refused::one("bad_args", "edits 要有 1 到 200 条。"));
    }
    let mut s = Session::open(bytes, limits, cancel)?;
    let source = s.source.clone();
    let mut plans: BTreeMap<usize, Vec<Change>> = BTreeMap::new();
    for (i, e) in spec.edits.iter().enumerate() {
        cancel.check()?;
        let result = (|| -> Result<(), Reason> {
            let page = s.page(e.page)?;
            let id = if e.action == ObjectAction::Add {
                if e.id.is_some() || e.expect.is_some() {
                    return Err(bad("add 不收 id、expect"));
                }
                None
            } else {
                let id = target(
                    source.deck(),
                    page,
                    e.id.as_deref(),
                    e.expect.as_deref(),
                    false,
                )?
                .id
                .clone();
                Some(id)
            };
            let empty = Map::new();
            if id.as_ref().is_some_and(|id| id.0.len() > 1)
                && e.object.as_ref().is_some_and(|o| o.get("area").is_some())
            {
                return Err(bad("组合里的元素放不进占位符，位置请写 grid 或 box"));
            }
            let map = match (&e.object, e.action) {
                (None, ObjectAction::Delete) => &empty,
                (Some(_), ObjectAction::Delete) => return Err(bad("delete 不收 object")),
                (Some(v), _) => v.as_object().ok_or_else(|| bad("object 要是一组字段"))?,
                _ => return Err(bad("缺 object")),
            };
            let _: Object = serde_json::from_value(Value::Object(map.clone()))
                .map_err(|e| bad(format!("object 写法不对：{e}")))?;
            if map.values().any(|v| {
                v.is_null()
                    || v.as_object()
                        .is_some_and(|m| m.values().any(Value::is_null))
            }) {
                return Err(bad("object 字段不能写 null，请省略不用的字段"));
            }
            let keys = field_names(map);
            if e.action != ObjectAction::Delete && keys.is_empty() {
                return Err(bad("object 至少写一样"));
            }
            if e.action == ObjectAction::SetData && keys != ["table.rows"] {
                return Err(bad("set_data 只收 table.rows"));
            }
            if e.action == ObjectAction::Edit && keys.iter().any(|k| k == "table.rows") {
                return Err(bad("edit 不收 table.rows，换数据用 set_data"));
            }
            if keys.iter().collect::<BTreeSet<_>>().len() != keys.len() {
                return Err(bad("位置写了两种，请只留一种"));
            }
            let list = plans.entry(page).or_default();
            let plan = match id
                .as_ref()
                .and_then(|id| list.iter_mut().find(|p| p.id.as_ref() == Some(id)))
            {
                Some(plan) => plan,
                None => {
                    list.push(Change {
                        id: id.clone(),
                        ..Default::default()
                    });
                    list.last_mut().unwrap()
                }
            };
            if let Some(before) = plan.action {
                let partial = |a| matches!(a, ObjectAction::Edit | ObjectAction::SetData);
                if !partial(before) || !partial(e.action) {
                    return Err(refused(format!(
                        "和第 {} 条改同一元素 [{:?}]，请分两次改",
                        plan.edits[0] + 1,
                        e.id
                    )));
                }
            }
            for key in &keys {
                if let Some(other) = plan.owners.get(key) {
                    return Err(refused(format!(
                        "和第 {} 条改的是同一字段 {key}，请合成一条",
                        other + 1
                    )));
                }
            }
            plan.action = Some(if plan.action == Some(ObjectAction::SetData) {
                ObjectAction::SetData
            } else {
                e.action
            });
            for key in keys {
                plan.owners.insert(key, i);
            }
            plan.edits.push(i);
            merge(&mut plan.fields, map);
            Ok(())
        })();
        if let Err(why) = result {
            s.refuse(i, located(e.page, e.id.as_deref(), why));
        }
    }
    let needs_media = plans
        .values()
        .flatten()
        .any(|p| p.fields.get("picture").and_then(|v| v.get("src")).is_some());
    let mut media = Media::for_edit(images, limits, cancel, needs_media.then_some(bytes));
    for (page, plans) in plans {
        cancel.check()?;
        let part = &source.deck().pages[page].part;
        let result = apply(&mut s, page, &plans, &mut media);
        if let Err(why) = result {
            s.refuse(plans[0].edits[0], located(page + 1, None, why));
        }
        s.prune_object_rels(part);
    }
    // 图处理到一半取消的，不当成图有毛病。
    cancel.check()?;
    s.object_images = media.used();
    s.object_pictures = media.placed();
    s.warnings.append(&mut media.notes);
    s.finish()
}

fn describe(e: &Element) -> String {
    format!(
        "{}（{}）",
        e.name,
        e.text.as_ref().map_or_else(
            || kind_name(e).into(),
            |t| crate::template::clip(&t.plain(), 80)
        )
    )
}
fn kind_name(e: &Element) -> &'static str {
    match e.kind {
        Kind::TextBox => "文本框",
        Kind::Shape { .. } => "形状",
        Kind::Picture(_) => "图片",
        Kind::Table(_) => "表格",
        Kind::Connector { .. } => "连接线",
        Kind::Group(_) => "组合",
        Kind::Chart(_) => "图表",
        Kind::SmartArt(_) => "SmartArt",
        _ => "其他元素",
    }
}
pub(super) fn meta<'a, 'i>(n: Node<'a, 'i>) -> Result<Node<'a, 'i>, Reason> {
    n.children()
        .find_map(|c| kid(c, P, "cNvPr"))
        .ok_or_else(missing)
}

// 新 XML 自己声明前缀，原来的节点仍照自己的命名空间。
pub(super) fn declared(xml: &str) -> String {
    let at = xml.find([' ', '>', '/']).unwrap_or(xml.len());
    format!(
        "{} xmlns:p=\"{P}\" xmlns:a=\"{A}\" xmlns:r=\"{R}\"{}",
        &xml[..at],
        &xml[at..]
    )
}
pub(super) fn close(text: &str, n: Node<'_, '_>) -> usize {
    n.range().start + text[n.range()].rfind("</").unwrap_or_default()
}
fn relation(s: &mut Session, part: &str, image: &str) -> Result<String, Reason> {
    let part = s.package.actual(part);
    let mut rels = s.package.rels(&part)?;
    if let Some(r) = rels
        .iter()
        .find(|r| r.kind() == "image" && r.part.as_deref() == Some(image))
    {
        return Ok(r.id.clone());
    }
    let id = Ids::new(&rels).next();
    rels.push(Rel::to(&part, id.clone(), format!("{R}/image"), image));
    s.package.set_rels(&part, rels);
    Ok(id)
}

pub(super) fn target<'d>(
    deck: &'d crate::model::Deck,
    page: usize,
    id: Option<&str>,
    exp: Option<&str>,
    chart_title: bool,
) -> Result<&'d Element, Reason> {
    let given = id.ok_or_else(|| bad("缺 id"))?;
    let id = ElementId(
        given
            .split('/')
            .map(str::parse)
            .collect::<Result<Vec<u32>, _>>()
            .map_err(|_| bad("id 要照 ppt_read 的编号"))?,
    );
    let old = super::session::find_target(deck, page, &id, chart_title)?;
    let exp = exp.ok_or_else(|| bad("缺 expect"))?;
    let title_agrees = || {
        chart_title
            && matches!(&old.kind, Kind::Chart(c) if c.title.as_deref().is_some_and(|t| expect::plain_prefix(exp, t)))
    };
    if (old.text.is_none() && matches!(exp.trim(), "" | "（空）"))
        || !(expect::agrees(exp, Some(&old.name), old.text.as_ref()) || title_agrees())
    {
        return Err(Reason::new(
            "mismatch",
            format!("[{id}] 和 expect 对不上，请重新 ppt_read"),
        ));
    }
    Ok(old)
}

pub(super) fn empty_slot(
    occupied: &Element,
    replacing: bool,
    edited: bool,
    idx: u32,
) -> Result<(), Reason> {
    if replacing
        || !matches!(occupied.kind, Kind::Shape { .. } | Kind::TextBox)
        || occupied
            .text
            .as_ref()
            .is_some_and(|t| !t.plain().trim().is_empty())
    {
        return Err(bad(format!(
            "占位符 #{idx} 已有 [{}]，请用 replace 或 edit",
            occupied.id
        )));
    }
    if occupied.alternate || edited {
        return Err(refused(
            "空占位符也在这批改动里或在 AlternateContent，不能占用",
        ));
    }
    Ok(())
}

fn apply(
    s: &mut Session,
    page: usize,
    plans: &[Change],
    media: &mut Media<'_>,
) -> Result<(), Reason> {
    let source = s.source.clone();
    let deck = source.deck();
    let old = &deck.pages[page];
    let part = &old.part;
    let text = s.text(part)?;
    let doc = parse(&text)?;
    let tree = kid(doc.root_element(), P, "cSld")
        .and_then(|n| kid(n, P, "spTree"))
        .ok_or_else(missing)?;
    let master = deck
        .masters
        .get(old.layout.master)
        .ok_or_else(|| refused("这页找不到母版"))?;
    let layout = master
        .layouts
        .get(old.layout.layout)
        .ok_or_else(|| refused("这页找不到版式"))?;
    let canvas = Canvas::new(
        deck,
        old.layout,
        &s.package.xml(&master.part)?,
        &s.package.xml(&layout.part)?,
    );
    let mut board = Board::new(&canvas, page + 1);
    let mut existing: Vec<_> = old.walk().cloned().collect();
    let mut builds = BTreeMap::new();
    let mut local_frames = BTreeMap::new();
    let mut claimed = BTreeSet::new();
    let mut removed = BTreeSet::new();
    let mut moved = BTreeMap::new();
    let mut layer_changes = BTreeMap::new();
    let mut name_changes = BTreeSet::new();
    // 建新的东西之前先认原来的目标、名字和占位符。
    for plan in plans {
        let i = plan.edits[0];
        let action = plan.action.unwrap();
        let result = (|| -> Result<(), Reason> {
            let o: Object = serde_json::from_value(Value::Object(plan.fields.clone()))
                .map_err(|_| bad("object 写法不对"))?;
            let target = plan
                .id
                .as_ref()
                .map(|id| find(deck, page, id))
                .transpose()?;
            if let Some(e) = target
                && plans.iter().any(|p| {
                    p.id.as_ref()
                        .is_some_and(|id| id.0.len() < e.id.0.len() && e.id.0.starts_with(&id.0))
                        && matches!(p.action, Some(ObjectAction::Delete | ObjectAction::Replace))
                })
            {
                return Err(refused("外层组合也要删或换，请分两次改"));
            }
            if let Some(e) = target
                && plan
                    .owners
                    .keys()
                    .any(|k| matches!(k.as_str(), "位置" | "rotate"))
                && plans.iter().any(|other| {
                    other
                        .id
                        .as_ref()
                        .is_some_and(|id| id.0.len() < e.id.0.len() && e.id.0.starts_with(&id.0))
                        && other
                            .owners
                            .keys()
                            .any(|k| matches!(k.as_str(), "位置" | "rotate"))
                })
            {
                return Err(refused("这一批同时改外层组合和里面元素的位置，请分两次改"));
            }
            if let Some(e) = target
                && o.layer.is_some()
                && plans.iter().any(|other| {
                    other
                        .id
                        .as_ref()
                        .is_some_and(|id| id.0.len() < e.id.0.len() && e.id.0.starts_with(&id.0))
                        && other.owners.contains_key("layer")
                })
            {
                return Err(refused("这一批同时挪外层组合和里面元素的层叠，请分两次改"));
            }
            match action {
                ObjectAction::Add | ObjectAction::Replace => {
                    let mut o = o;
                    let mut retained = None;
                    if let Some(e) = target {
                        if matches!(
                            e.kind,
                            Kind::Chart(_)
                                | Kind::SmartArt(_)
                                | Kind::Embedded(_)
                                | Kind::Audio
                                | Kind::Video
                                | Kind::Group(_)
                        ) {
                            return Err(bad(format!("{}只能改共同属性或 delete", kind_name(e))));
                        }
                        if o.name.is_none() {
                            o.name = Some(e.name.clone());
                        }
                        if o.area.is_none()
                            && o.grid.is_none()
                            && o.box_.is_none()
                            && o.link.is_none()
                        {
                            let f = e
                                .frame
                                .as_ref()
                                .ok_or_else(|| refused("原来没有位置，请写 box"))?;
                            let frame = e.own_frame.unwrap_or(f.value);
                            retained = Some(match fields::stored_shape(s, e) {
                                Some(old) => upright(frame, &old),
                                None => frame,
                            });
                            if let Some(slot) = &e.slot {
                                o.area = Some(format!("#{}", slot.idx));
                            }
                            // rotate 仍是页面上的角度，换到原来所在的组合里。
                            if let Some(rotation) = o.rotate
                                && (-360.0..=360.0).contains(&rotation)
                                && e.id.0.len() > 1
                                && o.table.is_none()
                            {
                                let group = ElementId(e.id.0[..e.id.0.len() - 1].to_vec());
                                let g = old
                                    .find(&group)
                                    .and_then(|g| g.frame.as_ref())
                                    .ok_or_else(missing)?
                                    .value;
                                let sign = if g.flip_h ^ g.flip_v { -1. } else { 1. };
                                o.rotate = Some(
                                    (sign * (rotation - g.rotation as f64 / 60000.))
                                        .rem_euclid(360.),
                                );
                            }
                        }
                    }
                    let mut use_old = target;
                    if let Some(area) = &o.area {
                        let at = canvas.slot(area).map_err(|(k, w)| Reason::new(k, w))?;
                        let idx = canvas.slots[at].idx;
                        if !claimed.insert(idx) {
                            return Err(bad(format!("占位符 #{idx} 放了两次")));
                        }
                        if let Some(occupied) = old.walk().find(|e| {
                            e.slot.as_ref().is_some_and(|slot| slot.idx == idx)
                                && target.is_none_or(|t| t.id != e.id)
                        }) {
                            empty_slot(
                                occupied,
                                target.is_some(),
                                plans.iter().any(|p| p.id.as_ref() == Some(&occupied.id)),
                                idx,
                            )?;
                            use_old = Some(occupied);
                        }
                    }
                    let mut problems = Problems::default();
                    let before = board.elements.len();
                    board.object_at(
                        i,
                        &o,
                        retained,
                        &mut |src| media.get(src, &mut s.package),
                        &mut problems,
                    );
                    if let Err(why) = problems.finish() {
                        board.elements.truncate(before);
                        return Err(why.into());
                    }
                    if board.elements.len() == before {
                        return Err(bad("没有放入元素，请写内容"));
                    }
                    let new = board
                        .elements
                        .last_mut()
                        .ok_or_else(|| bad("没有放入元素"))?;
                    new.order.1 = i;
                    if let Some(e) = target
                        && plan.fields.get("area").is_none()
                        && let Some(slot) = &e.slot
                    {
                        use super::object::What;
                        use crate::model::SlotKind;
                        let compatible = match &new.what {
                            What::Text(..) | What::Shape { .. } => matches!(
                                slot.kind,
                                SlotKind::Title
                                    | SlotKind::CenterTitle
                                    | SlotKind::Subtitle
                                    | SlotKind::Body
                                    | SlotKind::Object
                            ),
                            What::Picture { .. } => {
                                matches!(slot.kind, SlotKind::Picture | SlotKind::Object)
                            }
                            What::Table(..) => {
                                matches!(slot.kind, SlotKind::Table | SlotKind::Object)
                            }
                            _ => false,
                        };
                        if compatible {
                            new.slot = canvas.slots.iter().position(|s| s.idx == slot.idx);
                            if plan.fields.contains_key("box") || plan.fields.contains_key("grid") {
                                new.placed = true;
                            }
                        }
                    }
                    new.id = match use_old {
                        Some(e) => *e.id.0.last().unwrap(),
                        None => s.next_id(page)?,
                    };
                    if let Some(e) = use_old {
                        existing.retain(|x| x.id != e.id);
                    }
                    if let (Some(e), Some(frame)) = (target, retained) {
                        // 兼容占位符仍跟着版式；原来写死的框、fit 后的框要写出来。
                        if new.slot.is_some() && !matches!(new.what, super::object::What::Table(..))
                        {
                            new.placed = e.own_frame.is_some()
                                || e.frame
                                    .as_ref()
                                    .is_some_and(|f| f.from == crate::model::Layer::Direct)
                                || new.frame != frame
                                || o.rotate.is_some();
                        }
                        if e.id.0.len() > 1 {
                            local_frames.insert(i, new.frame);
                            let group = ElementId(e.id.0[..e.id.0.len() - 1].to_vec());
                            let g = old
                                .find(&group)
                                .and_then(|g| g.frame.as_ref())
                                .ok_or_else(missing)?
                                .value;
                            new.frame =
                                crate::model::onto_page(new.frame, g, fields::inner(&doc, &group)?);
                        }
                    }
                    builds.insert(i, (use_old.map(|e| e.id.clone()), o.layer));
                }
                ObjectAction::Delete => {
                    let e = target.unwrap();
                    removed.insert(e.id.clone());
                    existing.retain(|x| !x.id.0.starts_with(&e.id.0));
                }
                ObjectAction::Edit | ObjectAction::SetData => {
                    let e = target.unwrap();
                    let n = node(&doc, &e.id)?;
                    let result =
                        fields::apply(s, page, i, e, n, &text, &canvas, &o, &plan.fields, media)?;
                    if let Some(f) = result {
                        moved.insert(
                            e.id.clone(),
                            (
                                f,
                                o.shape.map_or_else(
                                    || fields::geom(e).to_owned(),
                                    |g| g.geometry().into(),
                                ),
                            ),
                        );
                        let positions = fields::group_positions(&doc, e, f)?;
                        let mut wants = Vec::new();
                        for (id, frame, geometry) in positions {
                            moved.insert(id.clone(), (frame, geometry));
                            if let Some(other) = existing.iter_mut().find(|other| other.id == id)
                                && let Some(v) = &mut other.frame
                            {
                                v.value = frame;
                            }
                            if !plans.iter().any(|p| {
                                p.id.as_ref()
                                    .is_some_and(|p| id.0.starts_with(&p.0) && p != &e.id)
                            }) && let Some(child) = old.find(&id)
                                && !matches!(child.kind, Kind::Connector { .. })
                            {
                                let want = child
                                    .own_frame
                                    .map(|local| {
                                        let group_local = fields::local_frame(old, &doc, &e.id, f)?;
                                        position_check::position(
                                            &doc,
                                            &id,
                                            local,
                                            Some((&e.id, group_local)),
                                        )
                                    })
                                    .transpose()?;
                                wants.push((child.clone(), frame, want));
                            }
                        }
                        if !wants.is_empty() {
                            s.check(Box::new(move |deck, place| {
                                let page = &deck.pages[place(page).unwrap()];
                                for (before, frame, checked) in wants {
                                    let Some(after) = page.find(&before.id) else {
                                        return Err(format!("[{}] 不见了", before.id));
                                    };
                                    let mut a = serde_json::to_value(&before).unwrap();
                                    let mut b = serde_json::to_value(after).unwrap();
                                    a["frame"] = Value::Null;
                                    b["frame"] = Value::Null;
                                    if matches!(before.kind, Kind::Group(_)) {
                                        a["kind"] = Value::Null;
                                        b["kind"] = Value::Null;
                                    }
                                    if a != b
                                        || after.frame.as_ref().is_none_or(|v| {
                                            v.value != frame
                                                || checked
                                                    .as_ref()
                                                    .is_some_and(|want| !want.matches(v.value))
                                        })
                                    {
                                        return Err(format!(
                                            "[{}] 的组内属性或位置不对",
                                            before.id
                                        ));
                                    }
                                }
                                Ok(())
                            }));
                        }
                        if let Some(other) = existing.iter_mut().find(|other| other.id == e.id) {
                            other.frame = Some(crate::model::Sourced {
                                value: f,
                                from: crate::model::Layer::Direct,
                            });
                            if e.id.0.len() > 1
                                && (o.box_.is_some() || o.grid.is_some() || o.rotate.is_some())
                            {
                                other.own_frame = Some(fields::local_frame(old, &doc, &e.id, f)?);
                            }
                            if let Some(g) = o.shape
                                && let Kind::Shape { geometry } = &mut other.kind
                            {
                                geometry.value = g.geometry().into();
                            }
                        }
                    }
                    if let Some(layer) = o.layer {
                        stack(s, part, i, &text, n, layer);
                        layer_changes.insert(e.id.clone(), layer);
                    }
                    if o.name.is_some() {
                        name_changes.insert(e.id.clone());
                    }
                    s.touch(page, Touch::Element(e.id.clone()));
                    for &j in &plan.edits {
                        s.items.push(EditItem {
                            index: j,
                            page: page + 1,
                            id: Some(e.id.to_string()),
                            cell: None,
                            before: describe(e),
                            after: format!("修改 {}", field_names(&plan.fields).join("、")),
                            status: "ok",
                            says: String::new(),
                        });
                    }
                }
            }
            Ok(())
        })();
        if let Err(why) = result {
            let id = plan.id.as_ref().map(ToString::to_string);
            s.refuse(i, located(page + 1, id.as_deref(), why));
        }
    }
    board.settle_with(
        &existing.iter().collect::<Vec<_>>(),
        Some(&doc),
        &mut |i, kind, why| s.refuse(i, Reason::new(kind, why)),
    );
    s.warnings.extend(board.warnings.clone());
    for mut e in std::mem::take(&mut board.elements) {
        let i = e.order.1;
        let Some((old_id, layer)) = builds.get(&i) else {
            continue;
        };
        let id = old_id.clone().unwrap_or_else(|| ElementId(vec![e.id]));
        let page_frame = e.frame;
        if let Some(local) = local_frames.remove(&i) {
            e.frame = local;
        } else if id.0.len() > 1 {
            e.frame = fields::local_frame(old, &doc, &id, e.frame)?;
            if let super::object::What::Table(grid, _) = &mut e.what {
                grid.columns = super::table::split(
                    e.frame.width,
                    &grid.columns.iter().map(|w| *w as f64).collect::<Vec<_>>(),
                );
                grid.heights = super::table::split(
                    e.frame.height,
                    &grid.heights.iter().map(|h| *h as f64).collect::<Vec<_>>(),
                );
            }
        }
        let checked = (id.0.len() > 1)
            .then(|| position_check::position(&doc, &id, e.frame, None))
            .transpose()?;
        if checked
            .as_ref()
            .is_some_and(|want| !want.matches_request(page_frame))
        {
            return Err(refused("组内位置换算与指定的页面位置对不上"));
        }
        let seed = s.seed(i);
        let mut error = None;
        let xml = declared(
            &board.xml(&e, &seed, &mut |image| match relation(s, part, image) {
                Ok(id) => id,
                Err(why) => {
                    error = Some(why);
                    String::new()
                }
            }),
        );
        if let Some(why) = error {
            s.refuse(i, why);
            continue;
        }
        let before = if let Some(old_id) = old_id {
            let n = node(&doc, old_id)?;
            s.patch(part, i, [(n.range(), xml)]);
            if let Some(layer) = layer {
                stack(s, part, i, &text, n, *layer);
            }
            moved.insert(id.clone(), (page_frame, e.geometry().into()));
            warn_comments(s, old, old_id)?;
            old.find(old_id).map(describe).unwrap_or_default()
        } else {
            let at = insert_at(&text, tree, *layer);
            s.patch(part, i, [(at..at, xml)]);
            String::new()
        };
        s.touch(page, Touch::Element(id.clone()));
        name_changes.insert(id.clone());
        if let Some(layer) = layer {
            layer_changes.insert(id.clone(), *layer);
        } else if old_id.is_none() {
            layer_changes.insert(id.clone(), Stack::Front);
        }
        let id_check = id.clone();
        let nested = id.0.len() > 1;
        let slot = e.slot.map(|i| (canvas.slots[i].idx, canvas.slots[i].kind));
        s.items.push(EditItem {
            index: i,
            page: page + 1,
            id: Some(id.to_string()),
            cell: None,
            before,
            after: format!("{}（{}）", e.name, e.summary()),
            status: "ok",
            says: String::new(),
        });
        s.check(Box::new(move |deck, place| {
            let made = deck.pages[place(page).unwrap()]
                .find(&id_check)
                .ok_or_else(|| format!("没有新元素 [{id_check}]"))?;
            if checked
                .as_ref()
                .is_some_and(|want| made.frame.as_ref().is_none_or(|v| !want.matches(v.value)))
            {
                return Err(format!("[{id_check}] 的组内位置不对"));
            }
            if let Some(what) = super::readback::differs(&e, made, slot, nested) {
                return Err(format!("[{id_check}] 的{what}不对"));
            }
            Ok(())
        }));
    }
    // 空组合递归拿走。
    for e in old.walk().collect::<Vec<_>>().into_iter().rev() {
        if let Kind::Group(children) = &e.kind
            && !children.is_empty()
            && children.iter().all(|c| removed.contains(&c.id))
        {
            removed.insert(e.id.clone());
        }
    }
    for id in &removed {
        if removed
            .iter()
            .any(|p| p.0.len() < id.0.len() && id.0.starts_with(&p.0))
        {
            continue;
        }
        let i = plans
            .iter()
            .find(|p| p.id.as_ref().is_some_and(|p| p.0.starts_with(&id.0)))
            .map_or(0, |p| p.edits[0]);
        let n = node(&doc, id)?;
        s.patch(part, i, [(n.range(), String::new())]);
        s.touch(page, Touch::Element(id.clone()));
        warn_comments(s, old, id)?;
        let id = id.clone();
        s.check(Box::new(move |deck, place| {
            if deck.pages[place(page).unwrap()].find(&id).is_none() {
                Ok(())
            } else {
                Err(format!("[{id}] 没有删掉"))
            }
        }));
    }
    for plan in plans
        .iter()
        .filter(|p| p.action == Some(ObjectAction::Delete))
    {
        let id = plan.id.as_ref().unwrap();
        s.items.push(EditItem {
            index: plan.edits[0],
            page: page + 1,
            id: Some(id.to_string()),
            cell: None,
            before: old.find(id).map(describe).unwrap_or_default(),
            after: "删除".into(),
            status: "ok",
            says: String::new(),
        });
    }
    s.check(Box::new(move |deck, place| {
        let page = &deck.pages[place(page).unwrap()];
        for id in name_changes {
            let e = page.find(&id).ok_or_else(|| format!("[{id}] 不见了"))?;
            if page.walk().filter(|other| other.name == e.name).count() != 1 {
                return Err(format!("同一页里有重名的元素「{}」", e.name));
            }
        }
        for (id, layer) in &layer_changes {
            let siblings = if id.0.len() == 1 {
                &page.elements
            } else {
                let parent = page
                    .find(&ElementId(id.0[..id.0.len() - 1].to_vec()))
                    .ok_or_else(|| format!("[{id}] 的组合不见了"))?;
                let Kind::Group(children) = &parent.kind else {
                    return Err(format!("[{id}] 的组合不见了"));
                };
                children
            };
            let at = siblings
                .iter()
                .position(|e| e.id == *id)
                .ok_or_else(|| format!("[{id}] 不见了"))?;
            let rest = match layer {
                Stack::Front => &siblings[at + 1..],
                Stack::Back => &siblings[..at],
            };
            if rest.iter().any(|e| layer_changes.get(&e.id) != Some(layer)) {
                return Err(format!("[{id}] 的层叠次序不对"));
            }
        }
        Ok(())
    }));
    let deleted: BTreeSet<_> = old
        .walk()
        .filter(|e| removed.iter().any(|id| e.id.0.starts_with(&id.0)))
        .filter_map(|e| e.id.0.last().copied())
        .collect();
    if !deleted.is_empty() {
        let i = plans
            .iter()
            .find(|p| p.action == Some(ObjectAction::Delete))
            .unwrap()
            .edits[0];
        remove_timing(s, page, i, &doc, &deleted)?;
    }
    fields::connections(
        s,
        page,
        &doc,
        &text,
        &removed,
        &moved,
        (plans, plans[0].edits[0]),
    )?;
    Ok(())
}

pub(super) fn insert_at(text: &str, parent: Node<'_, '_>, layer: Option<Stack>) -> usize {
    let is_element = |n: Node<'_, '_>| meta(n).is_ok();
    if layer == Some(Stack::Back)
        && let Some(n) = parent.children().find(|n| is_element(*n))
    {
        return n.range().start;
    }
    kid(parent, P, "extLst").map_or_else(|| close(text, parent), |n| n.range().start)
}
fn stack(s: &mut Session, part: &str, i: usize, text: &str, n: Node<'_, '_>, layer: Stack) {
    let at = insert_at(text, n.parent().unwrap(), Some(layer));
    if at != n.range().start && at != n.range().end {
        s.move_node(part, i, n.range(), at);
    }
}
pub(super) fn warn_comments(s: &mut Session, page: &Page, id: &ElementId) -> Result<(), Reason> {
    use crate::model::Anchor;
    let ids: Vec<_> = page
        .comments
        .iter()
        .filter(|c| match &c.anchor {
            Anchor::Element(e) | Anchor::Lost(e) | Anchor::Text { id: e, .. } => {
                e.0.starts_with(&id.0)
            }
            _ => false,
        })
        .map(|c| c.id.clone())
        .collect();
    if !ids.is_empty() {
        s.warnings.push(format!(
            "第 {} 页 [{id}] 上的批注保留，原锚点可能不再有效。",
            page.number
        ));
        s.detached_comments(page.number - 1, &ids)?;
    }
    Ok(())
}

fn remove_timing(
    s: &mut Session,
    page: usize,
    i: usize,
    doc: &roxmltree::Document<'_>,
    deleted: &BTreeSet<u32>,
) -> Result<(), Reason> {
    let Some(timing) = kid(doc.root_element(), P, "timing") else {
        return Ok(());
    };
    let target = |n: Node<'_, '_>| {
        n.attribute("spid")
            .and_then(|v| v.trim().parse::<u32>().ok())
    };
    if timing
        .descendants()
        .any(|n| n.tag_name().name() == "AlternateContent")
        && timing
            .descendants()
            .any(|n| target(n).is_some_and(|v| deleted.contains(&v)))
    {
        return Err(refused(format!(
            "第 {} 页的动画有兼容分支，请用户在 PowerPoint 里删动画",
            page + 1
        )));
    }
    let targets: Vec<_> = timing
        .descendants()
        .filter(|n| target(*n).is_some())
        .collect();
    if !targets
        .iter()
        .any(|n| deleted.contains(&target(*n).unwrap()))
    {
        return Ok(());
    }
    let effects = [
        "anim",
        "animEffect",
        "animMotion",
        "animRot",
        "animScale",
        "animClr",
        "set",
        "cmd",
        "audio",
        "video",
    ];
    let is_effect = |n: Node<'_, '_>| {
        n.tag_name().namespace() == Some(P) && effects.contains(&n.tag_name().name())
    };
    let cannot = || {
        refused(format!(
            "第 {} 页的动画无法单独去掉，请用户在 PowerPoint 里删动画",
            page + 1
        ))
    };
    let mut cut = BTreeSet::new();
    for n in targets
        .iter()
        .filter(|n| deleted.contains(&target(**n).unwrap()))
    {
        let effect = n
            .ancestors()
            .find(|a| is_effect(*a) || a.parent().is_some_and(|p| p.has_tag_name((P, "bldLst"))))
            .filter(|a| {
                a.descendants()
                    .filter_map(target)
                    .all(|id| deleted.contains(&id))
            })
            .ok_or_else(cannot)?;
        cut.insert(effect.range().start);
    }

    // PowerPoint 给每个效果、每次单击和主序列都套了时间节点。
    // 只剪掉本次变空的列表及外壳；原来就空的列表留给验包。
    let is_list = |n: Node<'_, '_>| {
        n.tag_name().namespace() == Some(P)
            && matches!(
                n.tag_name().name(),
                "childTnLst" | "subTnLst" | "tnLst" | "bldLst"
            )
    };
    let inside = |n: Node<'_, '_>, cut: &BTreeSet<usize>| {
        n.ancestors().any(|a| cut.contains(&a.range().start))
    };
    let mut empty_main = false;
    let nodes: Vec<_> = timing.descendants().filter(|n| n.is_element()).collect();
    for &n in nodes.iter().rev() {
        if !is_list(n) || inside(n, &cut) {
            continue;
        }
        let mut children = n.children().filter(|c| c.is_element()).peekable();
        if children.peek().is_none() || !children.all(|c| cut.contains(&c.range().start)) {
            continue;
        }
        cut.insert(n.range().start);
        if n.has_tag_name((P, "tnLst")) {
            empty_main = true;
        } else if let Some(ctn) = n.parent().filter(|p| p.has_tag_name((P, "cTn")))
            && !ctn
                .children()
                .any(|c| is_list(c) && !cut.contains(&c.range().start))
        {
            let shell = ctn
                .parent()
                .filter(|p| {
                    p.tag_name().namespace() == Some(P)
                        && matches!(p.tag_name().name(), "par" | "seq" | "excl")
                })
                .ok_or_else(cannot)?;
            empty_main |= ctn.attribute("nodeType") == Some("mainSeq");
            cut.insert(shell.range().start);
        }
    }
    if empty_main {
        // 主序列删空时不能顺手扔掉其他触发器的效果。
        if nodes.iter().any(|n| is_effect(*n) && !inside(*n, &cut)) {
            return Err(cannot());
        }
        cut.insert(timing.range().start);
    } else if timing
        .children()
        .filter(|n| n.is_element())
        .all(|n| cut.contains(&n.range().start))
    {
        cut.insert(timing.range().start);
    }
    let removed_ids: BTreeSet<_> = nodes
        .iter()
        .filter(|n| n.has_tag_name((P, "cTn")) && inside(**n, &cut))
        .filter_map(|n| n.attribute("id")?.trim().parse::<u32>().ok())
        .collect();
    if doc.descendants().any(|n| {
        n.has_tag_name((P, "tn"))
            && n.attribute("val")
                .and_then(|v| v.trim().parse::<u32>().ok())
                .is_some_and(|v| removed_ids.contains(&v))
            && !inside(n, &cut)
    }) {
        return Err(refused(format!(
            "第 {} 页的其他动画依赖被删效果，请用户在 PowerPoint 里删动画",
            page + 1
        )));
    }
    let roots: Vec<_> = nodes
        .iter()
        .copied()
        .filter(|n| {
            cut.contains(&n.range().start)
                && !n
                    .ancestors()
                    .skip(1)
                    .any(|a| cut.contains(&a.range().start))
        })
        .collect();
    let part = s.source.deck().pages[page].part.clone();
    s.patch(&part, i, roots.iter().map(|n| (n.range(), String::new())));
    s.touch(page, Touch::Timing);
    s.warnings
        .push(format!("第 {} 页，被删元素的动画效果已去掉。", page + 1));
    Ok(())
}
