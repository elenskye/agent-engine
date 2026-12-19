//! 换版式：占位符照种类接到新版式上，接不上的留着原样。照 PowerPoint 自己换版式的写法（`docs/design.md` §4.3）。
use super::{SPACES, Sheet, filled, one, tell};
use crate::{
    edit::{
        A, P, Problems, R, Reason, SlotText,
        object::{Board, Canvas, Element as New, MARKS, xfrm},
        package::Rel,
        patch::{Patch, declare, inside, kid, kids, set_attr},
        picture::{Probe, fit},
        place::{Rect, turn},
        readback::differs,
        revise::Edit,
        session::{Session, Touch, node, parse, tree},
    },
    model::{
        Anchor, Deck, Element, ElementId, Frame, Kind, Layer, Layout, Page, SlotKind, TextBody,
    },
    template::{clip, layout_key, slot_key},
};
use roxmltree::Node;
use std::collections::BTreeSet;

/// 接不上的占位符的 `idx`：PowerPoint 用它表示版式上没有对应的。
const NOWHERE: u32 = u32::MAX;

/// 页上的一个占位符，和它在新版式里的去处。
struct Old<'a, 'x> {
    e: &'a Element,
    node: Node<'x, 'x>,
    /// 一个字都没有的空占位符。
    empty: bool,
    /// 新版式上第几个。
    to: Option<usize>,
}

/// 改完以后它该是什么样。
struct Want {
    id: ElementId,
    slot: (u32, SlotKind),
    frame: Option<Frame>,
}

pub(super) fn set(
    s: &mut Session,
    edit: usize,
    page: usize,
    spec: &Edit,
    now: &str,
) -> Result<(), Vec<Reason>> {
    let source = s.source.clone();
    let deck = source.deck();
    let this = &deck.pages[page];
    let at = format!("第 {} 页", page + 1);
    let fill = spec.fill.as_deref().unwrap_or_default();
    let key = spec.layout.as_deref().unwrap_or_default();
    let sheet = Sheet::find(&mut s.package, deck, key).map_err(one)?;
    let name = format!("版式「{}」", layout_key(deck, sheet.at));
    let same = sheet.at == this.layout;
    if same && fill.is_empty() {
        let says = format!("{at}本来就用{name}，没有变");
        tell(s, edit, page + 1, &name, &name, says + now);
        return Ok(());
    }
    let canvas = sheet.canvas(deck);
    let text = s.text(&this.part).map_err(one)?;
    let doc = parse(&text).map_err(one)?;
    let mut olds = placeholders(this, &doc)?;
    if same {
        for old in &mut olds {
            let idx = old.e.slot.as_ref().map(|slot| slot.idx);
            let slots = canvas.slots.iter();
            old.to = slots
                .enumerate()
                .find(|(_, slot)| slot.reachable && Some(slot.idx) == idx)
                .map(|(i, _)| i);
        }
    } else {
        pair(&mut olds, &canvas);
    }

    // 新填的字：放进没有内容的占位符；原来那个空框换成新写的。
    let pinned = pinned(this, &doc);
    let mut problems = Problems::default();
    let mut board = Board::new(&canvas, page + 1);
    let mut removed: Vec<ElementId> = Vec::new();
    let mut told = BTreeSet::new();
    for SlotText { slot, text } in fill {
        if let Ok(to) = canvas.slot(slot) {
            told.insert(to);
            if let Some(old) = olds.iter().find(|old| old.to == Some(to)) {
                let id = &old.e.id;
                let why = if !old.empty {
                    Some(format!(
                        "已经有原来的内容（[{id}]「{}」），改它用 set_text",
                        clip(&words(old.e), 30)
                    ))
                } else if pinned.contains(id) {
                    Some(format!(
                        "是原来的空框 [{id}]，有动画、连线或批注指着它，请改用 set_text 写字"
                    ))
                } else {
                    None
                };
                if let Some(why) = why {
                    problems.add("refused", format!("{at}的占位符「{slot}」{why}。"));
                    continue;
                }
                if !text.trim().is_empty() && !removed.contains(id) {
                    removed.push(id.clone());
                }
            }
        }
        board.fill(slot, text, &mut problems);
    }
    board.settle(&mut problems);
    if !problems.list.is_empty() {
        return Err(problems.list);
    }

    let mut wants: Vec<Want> = Vec::new();
    let mut loose: Vec<ElementId> = Vec::new();
    if !same {
        let mut notes = Notes::default();
        let was = deck.page_layout(this);
        for old in &olds {
            let id = &old.e.id;
            if removed.contains(id) {
                continue;
            }
            let patches = match old.to {
                Some(to) => {
                    let (patches, want) = join(&text, old, was, &canvas, to, &mut notes);
                    wants.push(want);
                    patches
                }
                None if !pinned.contains(id) && leaves(old, was, &mut notes) => {
                    removed.push(id.clone());
                    continue;
                }
                None => {
                    notes.loose.push(label(old.e));
                    loose.push(id.clone());
                    let (patches, want) = detach(&text, old, was);
                    wants.push(want);
                    patches
                }
            };
            s.patch(&this.part, edit, patches);
        }
        relink(s, deck, this, sheet.at).map_err(one)?;
        s.touch(page, Touch::Page);
        notes.tell(s, &at);
        empties(s, &at, &canvas, &olds, &told);
    }
    for old in olds.iter().filter(|old| removed.contains(&old.e.id)) {
        s.patch(&this.part, edit, [(old.node.range(), String::new())]);
        s.touch(page, Touch::Element(old.e.id.clone()));
    }
    for e in &mut board.elements {
        e.id = s.next_id(page).map_err(one)?;
        if this.walk().any(|old| old.name == e.name) {
            e.name = format!("{} {}", e.name, e.id);
        }
        s.touch(page, Touch::Element(ElementId(vec![e.id])));
    }
    let seed = s.seed(edit);
    let tree = tree(&doc).ok_or_else(|| one(Reason::new("refused", format!("{at}读不准。"))))?;
    let top = top(&olds, &loose, tree);
    let added: String = (board.elements.iter())
        .map(|e| declare(tree, &SPACES, &board.xml(e, &seed, &mut |_| String::new())))
        .collect();
    if !added.is_empty() {
        s.patch(&this.part, edit, [(top..top, added)]);
    }
    for old in olds.iter().filter(|old| loose.contains(&old.e.id)) {
        if old.node.range().start < top {
            s.move_node(&this.part, edit, old.node.range(), top);
        }
    }

    let was = format!("版式「{}」", layout_name(deck, this));
    let says = if same {
        format!("{at}本来就用{name}，版式没有变")
    } else {
        format!("{at}换成{name}（原来是{was}）")
    };
    tell(s, edit, page + 1, &was, &name, says + now);
    for e in &board.elements {
        filled(s, edit, page + 1, e.id, e.summary());
    }

    let mut order: Vec<ElementId> = (this.elements.iter().map(|e| e.id.clone()))
        .filter(|id| !removed.contains(id) && !loose.contains(id))
        .collect();
    order.extend(board.elements.iter().map(|e| ElementId(vec![e.id])));
    order.extend(loose);
    let slots: Vec<_> = canvas.slots.iter().map(|slot| slot.key()).collect();
    let fresh: Vec<New> = board.elements;
    let (to, number) = (sheet.at, page + 1);
    s.check(Box::new(move |new, place| {
        let Some(now) = place(page).map(|i| &new.pages[i]) else {
            return Ok(());
        };
        let bad = |what: String| Err(format!("第 {number} 页换版式以后{what}不对"));
        if now.layout != to {
            return bad("用的版式".into());
        }
        if !now.elements.iter().map(|e| &e.id).eq(&order) {
            return bad("元素的个数、先后".into());
        }
        for want in &wants {
            let got = now.find(&want.id);
            let right = got.is_some_and(|e| {
                let slot = e.slot.as_ref();
                slot.is_some_and(|slot| {
                    (slot.idx, slot.kind) == want.slot
                        && slot.layout_name.is_some() == (slot.idx != NOWHERE)
                }) && e.frame.as_ref().map(|f| f.value) == want.frame
            });
            if !right {
                return bad(format!(" [{}] 的占位符、位置", want.id));
            }
        }
        for want in &fresh {
            let got = now.find(&ElementId(vec![want.id]));
            let slot = want.slot.map(|i| slots[i]);
            if let Some(what) = got.map_or(Some("元素"), |got| differs(want, got, slot, false)) {
                return bad(format!("填进「{}」的{what}", want.name));
            }
        }
        Ok(())
    }));
    Ok(())
}

fn layout_name(deck: &Deck, page: &Page) -> String {
    match deck.page_layout(page) {
        Some(_) => layout_key(deck, page.layout),
        None => "没有版式".into(),
    }
}

/// 页上最外层的占位符，连同它在原文里的节点。
fn placeholders<'a, 'x>(
    page: &'a Page,
    doc: &'x roxmltree::Document<'x>,
) -> Result<Vec<Old<'a, 'x>>, Vec<Reason>> {
    let found = page.elements.iter().filter(|e| e.slot.is_some()).map(|e| {
        let node = node(doc, &e.id).ok().filter(|n| mark(*n).is_some());
        let node = node.ok_or_else(|| {
            let why = format!(
                "第 {} 页的占位符 [{}] 是两种写法并存的新式内容，或编号和别的元素重了，引擎接不准，请用户在 PowerPoint 里换版式。",
                page.number, e.id
            );
            one(Reason::new("refused", why))
        })?;
        Ok(Old {
            e,
            node,
            empty: empty(e),
            to: None,
        })
    });
    found.collect()
}

/// 元素的 `p:ph`。
fn mark<'a, 'i>(node: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    let props = node
        .children()
        .filter(|n| n.tag_name().namespace() == Some(P))
        .find_map(|n| kid(n, P, "nvPr"))?;
    kid(props, P, "ph")
}

/// 看不见的空占位符：没有字，也没有自己的填充、链接。
fn empty(e: &Element) -> bool {
    let blank = |body: &TextBody| body.plain().trim().is_empty();
    matches!(e.kind, Kind::Shape { .. } | Kind::TextBox)
        && e.text.as_ref().is_none_or(blank)
        && e.link.is_none()
        && e.fill.as_ref().is_none_or(|f| f.from != Layer::Direct)
}

/// 元素里的字；没有字的说是哪种。
fn words(e: &Element) -> String {
    let text = e.text.as_ref().map(TextBody::plain).unwrap_or_default();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let kind = match &e.kind {
        _ if !text.is_empty() => return text,
        Kind::Picture(_) => "图片",
        Kind::Table(_) => "表格",
        Kind::Chart(_) => "图表",
        Kind::SmartArt(_) => "SmartArt",
        Kind::Shape { .. } | Kind::TextBox => "空",
        _ => "对象",
    };
    kind.into()
}
fn label(e: &Element) -> String {
    format!("[{}]「{}」", e.id, clip(&words(e), 20))
}

/// 这个元素能不能接到这种占位符上。看它是什么，不只看原来的占位符：图表、图片不进文字框，
/// 图表、表格能进图片框（真 PowerPoint 上量的，t23_layout_match.py）。
fn fits(old: &Old<'_, '_>, from: SlotKind, to: SlotKind) -> bool {
    use SlotKind::{Body, Object, Picture, Subtitle};
    let words = |k| matches!(k, Body | Subtitle | Object);
    let shown = matches!(
        old.e.kind,
        Kind::Picture(_) | Kind::Table(_) | Kind::Chart(_) | Kind::SmartArt(_) | Kind::Embedded(_)
    );
    alike(from, to) && !(shown && matches!(to, Body | Subtitle))
        || shown && matches!(to, Object | Picture)
        || !shown && words(from) && words(to)
}
/// 同一种占位符；标题不分居中不居中。
fn alike(a: SlotKind, b: SlotKind) -> bool {
    use SlotKind::{CenterTitle, Title};
    let title = |k| matches!(k, Title | CenterTitle);
    a == b || title(a) && title(b)
}

/// 页上的占位符和新版式的一对一接上，和 PowerPoint 一样：先接同一种的，再接相容的；
/// 两边都照 `idx` 从小到大，`idx` 一样不一样不算。有内容的先接，空的用剩下的。
fn pair(olds: &mut [Old<'_, '_>], canvas: &Canvas<'_>) {
    let idx = |old: &Old<'_, '_>| old.e.slot.as_ref().map(|s| s.idx);
    let mut order: Vec<usize> = (0..olds.len()).collect();
    order.sort_by_key(|&i| idx(&olds[i]));
    let mut slots: Vec<usize> = (0..canvas.slots.len())
        .filter(|&i| canvas.slots[i].reachable)
        .collect();
    slots.sort_by_key(|&i| canvas.slots[i].idx);
    for empty in [false, true] {
        for same in [true, false] {
            for &at in &order {
                let old = &olds[at];
                let Some(from) = old.e.slot.as_ref().map(|s| s.kind) else {
                    continue;
                };
                if old.empty != empty || old.to.is_some() {
                    continue;
                }
                let found = slots.iter().position(|&i| {
                    let to = canvas.slots[i].kind;
                    fits(old, from, to) && (!same || alike(from, to))
                });
                if let Some(i) = found {
                    olds[at].to = Some(slots.remove(i));
                }
            }
        }
    }
}

/// 有连线、动画、批注指着的元素：去掉它，那些就断了。
fn pinned(page: &Page, doc: &roxmltree::Document<'_>) -> BTreeSet<ElementId> {
    let by_id = doc.descendants().filter_map(|n| {
        let line = n.has_tag_name((A, "stCxn")) || n.has_tag_name((A, "endCxn"));
        let id = n.attribute(if line { "id" } else { "spid" })?;
        Some(ElementId(vec![id.parse().ok()?]))
    });
    let by_comment = page.comments.iter().filter_map(|c| match &c.anchor {
        Anchor::Element(id) | Anchor::Text { id, .. } | Anchor::Lost(id) => Some(id.clone()),
        _ => None,
    });
    by_id.chain(by_comment).collect()
}

/// 要告诉用户的事，攒齐了一次说。
#[derive(Default)]
struct Notes {
    /// 接不上、留着的。
    loose: Vec<String>,
    /// 位置是手调的。
    placed: Vec<String>,
    /// 新版式没有，去掉了的页码、日期、页脚。
    gone: Vec<&'static str>,
}
impl Notes {
    fn tell(self, s: &mut Session, at: &str) {
        if !self.loose.is_empty() {
            s.warnings.push(format!(
                "{at}的 {}在新版式里没有能接的占位符，留在原来的位置、盖在最上面，请看一眼要不要挪或删。",
                self.loose.join("、")
            ));
        }
        if !self.placed.is_empty() {
            s.warnings.push(format!(
                "{at}的 {}位置是以前手调的，没跟新版式走。",
                self.placed.join("、")
            ));
        }
        if !self.gone.is_empty() {
            s.warnings.push(format!(
                "新版式没有{}，{at}的已去掉。",
                self.gone.join("、")
            ));
        }
    }
}

/// 没接上的要不要去掉：空框、页码、日期，和照抄旧版式的页脚。
fn leaves(old: &Old<'_, '_>, was: Option<&Layout>, notes: &mut Notes) -> bool {
    let gone = match old.e.slot.as_ref().map(|slot| slot.kind) {
        Some(SlotKind::Number) => "页码",
        Some(SlotKind::Date) => "日期",
        Some(SlotKind::Footer) => {
            let theirs = slot_of(was, old.e).map(words);
            if !old.empty && theirs != Some(words(old.e)) {
                return false;
            }
            "页脚"
        }
        _ => return old.empty,
    };
    if !old.empty {
        notes.gone.push(gone);
    }
    true
}

/// 旧版式上它接着的那个占位符。
fn slot_of<'a>(layout: Option<&'a Layout>, e: &Element) -> Option<&'a Element> {
    let idx = e.slot.as_ref()?.idx;
    let same = |l: &&Element| l.slot.as_ref().is_some_and(|slot| slot.idx == idx);
    layout?.elements.iter().find(same)
}

/// 接上新版式的第 `to` 个占位符：改 `p:ph`；表格、图表、图片的位置写在页上，跟着新的框走。
fn join(
    text: &str,
    old: &Old<'_, '_>,
    was: Option<&Layout>,
    canvas: &Canvas<'_>,
    to: usize,
    notes: &mut Notes,
) -> (Vec<Patch>, Want) {
    let slot = &canvas.slots[to];
    let mut patches = Vec::new();
    if let Some(ph) = mark(old.node) {
        for key in MARKS {
            let new = slot.mark.iter().find(|(k, _)| *k == key);
            let new = new.map(|(_, v)| v.as_str());
            patches.extend(set_attr(text, ph, key, new));
        }
        patches.extend(set_attr(text, ph, "hasCustomPrompt", None));
    }
    let own = old.e.frame.as_ref();
    let own = own.filter(|f| f.from == Layer::Direct).map(|f| f.value);
    let area = slot.element.frame.as_ref().map(|f| f.value);
    let before = slot_of(was, old.e).and_then(|l| Some(l.frame.as_ref()?.value));
    let frame = match (&old.e.kind, area) {
        (Kind::Table(_) | Kind::Chart(_) | Kind::SmartArt(_) | Kind::Embedded(_), Some(area)) => {
            // 表格的高由行决定，比宽和左上角就够。
            let table = matches!(old.e.kind, Kind::Table(_));
            let follows = own
                .zip(before)
                .is_some_and(|(own, before)| near(own, before, !table));
            match own {
                Some(own) if follows => {
                    // 框斜着的也不跟着转：表格、图表转不了。
                    let frame = Frame {
                        x: area.x,
                        y: area.y,
                        width: area.width,
                        height: if table { own.height } else { area.height },
                        ..own
                    };
                    patches.extend(graphic(text, old.node, &frame));
                    Some(frame)
                }
                own => own.or(Some(area)),
            }
        }
        (Kind::Picture(picture), Some(area)) => {
            let shown = own.or(before);
            let follows = own.is_none()
                || own
                    .zip(before)
                    .is_some_and(|(own, before)| centered(own, before));
            let cover = slot.kind == SlotKind::Picture;
            let whole = old
                .e
                .slot
                .as_ref()
                .is_some_and(|s| s.kind == SlotKind::Picture);
            let fitted = shown
                .filter(|_| follows)
                .and_then(|shown| refit(&shown, picture.crop, &area, cover, whole));
            match fitted {
                Some((frame, crop)) => {
                    let rooted = matches!(&slot.element.kind,
                        Kind::Shape { geometry } if geometry.from != Layer::Default);
                    // 图片占位符里没写位置的，照旧跟着版式。
                    if !(cover && rooted && own.is_none() && rect(&frame) == rect(&area)) {
                        let shape = (!rooted).then_some("rect");
                        patches.extend(place(text, old.node, &frame, shape));
                    }
                    patches.extend(cut(old.node, crop));
                    Some(frame)
                }
                None => {
                    // 留在原处：原来没写在页上的写上。
                    if own.is_none()
                        && let Some(frame) = &shown
                    {
                        patches.extend(place(text, old.node, frame, Some("rect")));
                    }
                    shown.or(Some(area))
                }
            }
        }
        // 音视频是图片的写法，没写形状就看不见。
        (_, Some(_)) if own.is_none() && is_picture(old.node) => {
            if let Some(frame) = &before {
                patches.extend(place(text, old.node, frame, Some("rect")));
            }
            before.or(area)
        }
        _ => own.or(area),
    };
    if own.is_some() && frame == own && own != area {
        notes.placed.push(label(old.e));
    }
    let want = Want {
        id: old.e.id.clone(),
        slot: slot.key(),
        frame,
    };
    (patches, want)
}

/// 没有能接的：不再指着版式，位置写死成换之前的样子。
fn detach(text: &str, old: &Old<'_, '_>, was: Option<&Layout>) -> (Vec<Patch>, Want) {
    let mut patches = Vec::new();
    if let Some(ph) = mark(old.node) {
        patches.extend(set_attr(text, ph, "idx", Some(&NOWHERE.to_string())));
        patches.extend(set_attr(text, ph, "sz", None));
    }
    let geometry = match slot_of(was, old.e).map(|slot| &slot.kind) {
        Some(Kind::Shape { geometry }) if geometry.value != "custom" => geometry.value.as_str(),
        _ => "rect",
    };
    let picture = is_picture(old.node);
    if let Some(frame) = &old.e.frame
        && !matches!(old.node.tag_name().name(), "graphicFrame")
        && (frame.from != Layer::Direct || picture)
    {
        let shape = (picture || geometry != "rect").then_some(geometry);
        patches.extend(place(text, old.node, &frame.value, shape));
    }
    let want = Want {
        id: old.e.id.clone(),
        slot: (
            NOWHERE,
            old.e
                .slot
                .as_ref()
                .map_or(SlotKind::Object, |slot| slot.kind),
        ),
        frame: old.e.frame.as_ref().map(|f| f.value),
    };
    (patches, want)
}

fn is_picture(node: Node<'_, '_>) -> bool {
    node.has_tag_name((P, "pic"))
}

/// 两个框差不多是同一个（差不到百分之一）。
fn near(a: Frame, b: Frame, height: bool) -> bool {
    let close = |x: i64, y: i64| (x - y).abs() <= (b.width.max(b.height) / 100).max(1);
    close(a.x, b.x)
        && close(a.y, b.y)
        && close(a.width, b.width)
        && (!height || close(a.height, b.height))
}

/// 图是自动放进框里的（撑满一边、居中），不是手调的位置。
fn centered(own: Frame, slot: Frame) -> bool {
    let look = |f: Frame| {
        if sideways(f.rotation) {
            turn(rect(&f))
        } else {
            rect(&f)
        }
    };
    let (a, b) = (look(own), look(slot));
    let close = |x: i64, y: i64| (x - y).abs() <= (b.w.max(b.h) / 100).max(1);
    (close(a.w, b.w) || close(a.h, b.h))
        && a.w <= b.w + b.w / 100
        && a.h <= b.h + b.h / 100
        && close(2 * a.x + a.w, 2 * b.x + b.w)
        && close(2 * a.y + a.h, 2 * b.y + b.h)
}

fn rect(f: &Frame) -> Rect {
    Rect {
        x: f.x,
        y: f.y,
        w: f.width,
        h: f.height,
    }
}
fn sideways(rotation: i64) -> bool {
    matches!(rotation, 5_400_000 | 16_200_000)
}

/// 图放进新的框：图片占位符撑满、裁掉多的，别的按比例放进去。`shown` 是它现在的框，
/// `whole` 是原来那刀裁切为了撑满图片占位符，重新从整张图算起。不是正着、转直角的不算。
fn refit(
    shown: &Frame,
    crop: [i64; 4],
    area: &Frame,
    cover: bool,
    whole: bool,
) -> Option<(Frame, [i64; 4])> {
    let turned = match shown.rotation {
        0 => 1,
        10_800_000 => 3,
        5_400_000 => 6,
        16_200_000 => 8,
        _ => return None,
    };
    let left = |a: i64, b: i64| (100_000 - a - b) as f64 / 100_000.0;
    let (across, along) = if whole || cover {
        (left(crop[0], crop[2]), left(crop[1], crop[3]))
    } else {
        (1.0, 1.0)
    };
    if shown.width <= 0 || shown.height <= 0 || across <= 0.0 || along <= 0.0 || area.rotation != 0
    {
        return None;
    }
    let size = |len: i64, part: f64| (len as f64 / part).round().clamp(1.0, f64::from(u32::MAX));
    let image = Probe {
        format: "",
        width: size(shown.width, across) as u32,
        height: size(shown.height, along) as u32,
        turn: turned,
    };
    let fitted = fit(&image, rect(area), cover);
    let frame = Frame {
        flip_h: shown.flip_h,
        flip_v: shown.flip_v,
        ..fitted.rect.frame(fitted.rotation)
    };
    let keep = !whole && !cover;
    Some((frame, if keep { crop } else { fitted.crop }))
}

/// 位置写在形状、图片自己身上；`shape` 是没写形状时要补的。
fn place(text: &str, node: Node<'_, '_>, frame: &Frame, shape: Option<&str>) -> Vec<Patch> {
    let Some(props) = kid(node, P, "spPr") else {
        return vec![];
    };
    let shaped = kid(props, A, "prstGeom").or_else(|| kid(props, A, "custGeom"));
    let geometry = shape
        .filter(|_| shaped.is_none())
        .map_or(String::new(), |shape| {
            let xml = format!(r#"<a:prstGeom prst="{shape}"><a:avLst/></a:prstGeom>"#);
            declare(props, &SPACES, &xml)
        });
    let new = declare(props, &SPACES, &xfrm("a", frame)) + &geometry;
    vec![match kid(props, A, "xfrm") {
        Some(old) => (old.range(), new),
        None => inside(text, props, true, new),
    }]
}

/// 裁切：都是 0 的不写。
fn cut(node: Node<'_, '_>, crop: [i64; 4]) -> Vec<Patch> {
    let Some(fill) = kid(node, P, "blipFill") else {
        return vec![];
    };
    let keys = ["l", "t", "r", "b"];
    let sides = keys.iter().zip(crop).filter(|(_, v)| *v != 0);
    let sides: String = sides.map(|(key, v)| format!(r#" {key}="{v}""#)).collect();
    let new = if sides.is_empty() {
        String::new()
    } else {
        declare(fill, &SPACES, &format!("<a:srcRect{sides}/>"))
    };
    match (kid(fill, A, "srcRect"), kid(fill, A, "blip")) {
        (Some(old), _) => vec![(old.range(), new)],
        (None, Some(blip)) if !new.is_empty() => {
            let at = blip.range().end;
            vec![(at..at, new)]
        }
        _ => vec![],
    }
}

/// 表格、图表的框；表格的列按比例跟着变宽变窄。
fn graphic(text: &str, node: Node<'_, '_>, frame: &Frame) -> Vec<Patch> {
    let mut patches = Vec::new();
    if let Some(old) = kid(node, P, "xfrm") {
        let mut set = |name, pairs: [(&str, i64); 2]| {
            if let Some(n) = kid(old, A, name) {
                for (key, v) in pairs {
                    patches.extend(set_attr(text, n, key, Some(&v.to_string())));
                }
            }
        };
        set("off", [("x", frame.x), ("y", frame.y)]);
        set("ext", [("cx", frame.width), ("cy", frame.height)]);
    }
    let grid = kid(node, A, "graphic")
        .and_then(|n| kid(n, A, "graphicData"))
        .and_then(|n| kid(n, A, "tbl"))
        .and_then(|n| kid(n, A, "tblGrid"));
    let columns: Vec<_> = grid
        .into_iter()
        .flat_map(|g| kids(g, A, "gridCol"))
        .collect();
    let width = |n: &Node<'_, '_>| n.attribute("w").and_then(|w| w.parse::<i64>().ok());
    let widths: Option<Vec<i64>> = columns.iter().map(width).collect();
    let total: i64 = widths.iter().flatten().sum();
    if let Some(widths) = widths.filter(|_| total > 0) {
        let (mut before, mut edge) = (0, 0);
        for (n, w) in columns.iter().zip(widths) {
            before += w;
            let next = (before as f64 / total as f64 * frame.width as f64).round() as i64;
            patches.extend(set_attr(text, *n, "w", Some(&(next - edge).to_string())));
            edge = next;
        }
    }
    patches
}

/// 页的版式关系指到新的。
fn relink(
    s: &mut Session,
    deck: &Deck,
    page: &Page,
    at: crate::model::LayoutRef,
) -> Result<(), Reason> {
    let owner = s.package.actual(&page.part);
    let layout = &deck.masters[at.master].layouts[at.layout].part;
    let layout = s.package.actual(layout);
    let mut rels = s.package.rels(&owner)?;
    let Some(rel) = rels.iter_mut().find(|r| r.kind() == "slideLayout") else {
        let id = crate::edit::package::Ids::new(&rels).next();
        rels.push(Rel::to(&owner, id, format!("{R}/slideLayout"), &layout));
        s.package.set_rels(&owner, rels);
        return Ok(());
    };
    *rel = Rel::to(&owner, rel.id.clone(), rel.ty.clone(), &layout);
    s.package.set_rels(&owner, rels);
    Ok(())
}

/// 新版式里还空着的：不加空框，说一声。
fn empties(
    s: &mut Session,
    at: &str,
    canvas: &Canvas<'_>,
    olds: &[Old<'_, '_>],
    told: &BTreeSet<usize>,
) {
    use SlotKind::{
        Body, CenterTitle, Date, Footer, Header, Number, Object, SlideImage, Subtitle, Title,
    };
    let mut writable = false;
    let names: Vec<String> = (canvas.slots.iter().enumerate())
        .filter(|(i, slot)| {
            !told.contains(i)
                && slot.reachable
                && !matches!(slot.kind, Date | Footer | Header | Number | SlideImage)
                && olds.iter().all(|old| old.to != Some(*i))
        })
        .map(|(_, slot)| {
            writable |= matches!(slot.kind, Title | CenterTitle | Body | Subtitle | Object);
            format!("「{}」", slot_key(canvas.layout(), slot.element))
        })
        .collect();
    let hint = if writable {
        "；要写字在 fill 里写"
    } else {
        ""
    };
    if !names.is_empty() {
        s.warnings.push(format!(
            "{at}的新版式里{}空着，没加空框{hint}。",
            names.join("、")
        ));
    }
}

/// 新加的、留下的放在哪一处前面：最上层；本来就在最上面的几个留着的不动，放在它们前面。
fn top(olds: &[Old<'_, '_>], loose: &[ElementId], tree: Node<'_, '_>) -> usize {
    let is_loose = |n: Node<'_, '_>| {
        let old = olds.iter().find(|old| old.node.range() == n.range());
        old.is_some_and(|old| loose.contains(&old.e.id))
    };
    let shapes = tree.children().filter(|n| n.is_element());
    let shapes: Vec<_> = shapes.filter(|n| !n.has_tag_name((P, "extLst"))).collect();
    let stay = shapes.iter().rev().take_while(|n| is_loose(**n)).last();
    match (stay, shapes.last()) {
        (Some(first), _) => first.range().start,
        (None, Some(last)) => last.range().end,
        (None, None) => tree.range().end,
    }
}
