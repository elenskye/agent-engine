//! 页的动作：加、删、挪、复制、换版式、隐藏和显示。
//!
//! 先把整批的先后排成一张清单（[`Row`]），再逐条写各自的部件，最后一次改主部件：页清单、节、自定义放映、放映范围。
pub(super) mod copy;
mod layout;

use super::{
    CT, P, Problems, R, Reason, SlotText,
    create::{about_footers, first_number, numbered, slide_xml},
    object::{Board, Canvas, missing},
    package::{Ids, Package, Rel},
    patch::{Patch, declare, inside, kid, kids, set_attr},
    readback::differs,
    revise::{Action, Edit},
    session::{EditItem, Origin, Session, Touch, parse},
};
use crate::{
    model::{Deck, Element, Kind, LayoutRef, Link, Page, TextBody},
    template::{clip, find_layout, layout_key},
};
use roxmltree::Node;
use std::collections::{BTreeMap, BTreeSet};

const P14: &str = "http://schemas.microsoft.com/office/powerpoint/2010/main";
/// 我们写的 XML 用的前缀。
const SPACES: [(&str, &str); 3] = [("p", P), ("a", super::A), ("r", R)];
/// 页编号的范围（规范）。
const SLIDE_IDS: std::ops::Range<u32> = 256..0x8000_0000;

/// 认过页码的一条。页都是改之前的下标。
struct Step<'e> {
    /// 第几条，从 0 起。
    edit: usize,
    /// `add_page` 没有。
    page: Option<usize>,
    /// 放在哪一页后面；`Some(None)` 是最前面，`None` 是没写。
    to: Option<Option<usize>>,
    spec: &'e Edit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Who {
    Old(usize),
    /// 第几条加的、复制出来的。
    New(usize),
}

/// 正在排的清单里的一页。
struct Row {
    who: Who,
    /// 在第几个节；没有节的是 `None`。
    section: Option<usize>,
    /// 这一批里放到了哪一页后面（同 [`Step::to`]）；没挪过是 `None`。
    after: Option<Option<usize>>,
}

/// 加的、复制出来的页：第几条 → 部件。
type Made = BTreeMap<usize, String>;

/// 一批里页的动作，连同是第几条；比换字先做。改 `s.pages`，做不了的 `s.refuse`。
pub(super) fn apply(s: &mut Session, edits: &[(usize, &Edit)]) {
    let source = s.source.clone();
    let deck = source.deck();
    let steps = steps(s, edits);
    let deleted: BTreeMap<usize, usize> = steps
        .iter()
        .filter(|step| step.spec.action == Action::DeletePage)
        .filter_map(|step| Some((step.page?, step.edit)))
        .collect();
    let first = steps.first().map_or(0, |step| step.edit);
    let mut sections = match Sections::read(s, deck) {
        Ok(sections) => sections,
        Err(why) => return s.refuse(first, why),
    };
    let rows = arrange(&steps, &deleted, &sections);
    if rows.is_empty() && !deleted.is_empty() {
        let last = deleted.values().max().copied().unwrap_or_default();
        let why = "这样一页都不剩了，至少要留一页。";
        return s.refuse(last, Reason::new("refused", why));
    }
    s.pages = rows
        .iter()
        .map(|row| match row.who {
            Who::Old(page) => Origin::Kept(page),
            Who::New(_) => Origin::New,
        })
        .collect();
    let number = |who: Who| rows.iter().position(|row| row.who == who).unwrap_or(0) + 1;

    let mut made = Made::new();
    let mut footers = BTreeSet::new();
    // 复制的是改之前的样子，赶在换版式动关系之前。
    let copies = |step: &&Step<'_>| step.spec.action == Action::CopyPage;
    let rest = steps.iter().filter(|step| !copies(step));
    for step in steps.iter().filter(copies).chain(rest) {
        let edit = step.edit;
        let new = number(Who::New(edit));
        // 页码变了的说一声现在是第几页。
        let now = step.page.map(|page| (page + 1, number(Who::Old(page))));
        let now = now.filter(|(was, now)| was != now);
        let now = now.map_or(String::new(), |(_, now)| format!("，现在是第 {now} 页"));
        if let Some(page) = step.page
            && matches!(step.spec.action, Action::CopyPage | Action::DeletePage)
            && source.format() == crate::Format::Pptm
        {
            match s.package.xml(&deck.pages[page].part) {
                Ok(xml)
                    if xml.descendants().any(|n| {
                        n.attr("action")
                            .is_some_and(|v| v.to_ascii_lowercase().starts_with("ppaction://macro"))
                            || n.name == "p:control"
                    }) =>
                {
                    let effect = if step.spec.action == Action::CopyPage {
                        "复制的按钮仍指向原宏，VBA 事件代码沿用原工程"
                    } else {
                        "删页会删掉按钮，VBA 模块仍保留"
                    };
                    s.warnings
                        .push(format!("第 {} 页有宏按钮或控件，{effect}。", page + 1));
                }
                Err(e) => return s.refuse(edit, e.into()),
                _ => {}
            }
        }
        let done = match (step.spec.action, step.page) {
            (Action::HidePage, Some(page)) => hide(s, edit, page, true, &now).map_err(one),
            (Action::ShowPage, Some(page)) => hide(s, edit, page, false, &now).map_err(one),
            (Action::SetLayout, Some(page)) => layout::set(s, edit, page, step.spec, &now),
            (Action::CopyPage, Some(page)) => copy::copy(s, edit, page, new).map(|part| {
                made.insert(edit, part);
            }),
            (Action::AddPage, _) => add(s, edit, new, step.spec, &mut footers).map(|part| {
                made.insert(edit, part);
            }),
            (Action::MovePage, Some(page)) => {
                moved(s, edit, page, number(Who::Old(page)));
                Ok(())
            }
            (Action::DeletePage, Some(page)) => {
                let title = quoted(&deck.pages[page]);
                let says = format!("删掉第 {} 页{title}", page + 1);
                tell(
                    s,
                    edit,
                    page + 1,
                    &format!("第 {} 页{title}", page + 1),
                    "",
                    says,
                );
                Ok(())
            }
            _ => Ok(()),
        };
        for why in done.err().unwrap_or_default() {
            s.refuse(edit, why);
        }
    }
    let notes: Vec<String> = about_footers(&footers).collect();
    s.warnings.extend(notes);
    let order = |step: &Step<'_>| {
        use Action::{AddPage, CopyPage, DeletePage, MovePage};
        matches!(step.spec.action, AddPage | CopyPage | DeletePage | MovePage)
    };
    if let Some(step) = steps.iter().find(|step| order(step)) {
        s.relisted = true;
        // 做不了的多半是删页惹的。
        let edit = deleted.values().min().copied().unwrap_or(step.edit);
        if let Err(why) = relist(s, edit, &rows, &deleted, &made, &mut sections) {
            s.refuse(edit, why);
        }
    }
}

fn one(why: Reason) -> Vec<Reason> {
    vec![why]
}

/// 记一条给人看的。
fn tell(s: &mut Session, edit: usize, page: usize, before: &str, after: &str, says: String) {
    s.items.push(EditItem {
        index: edit,
        page,
        id: None,
        cell: None,
        before: before.into(),
        after: after.into(),
        status: "ok",
        says,
    });
}

/// 「页的标题」，没有标题是空的。
fn quoted(page: &Page) -> String {
    let title = page.title().filter(|t| !t.is_empty());
    title.map_or(String::new(), |t| format!("「{}」", clip(&t, 30)))
}

/// 认页码、查哪两条打架；有毛病的报掉、不放进来。
fn steps<'e>(s: &mut Session, edits: &[(usize, &'e Edit)]) -> Vec<Step<'e>> {
    let mut steps: Vec<Step<'e>> = Vec::new();
    for &(edit, spec) in edits {
        let page = spec.page.map(|n| s.page(n)).transpose();
        let to = match spec.to {
            None => Ok(None),
            Some(0) => Ok(Some(None)),
            Some(n) => s.page(n).map(|page| Some(Some(page))),
        };
        match (page, to) {
            (Ok(page), Ok(to)) => steps.push(Step {
                edit,
                page,
                to,
                spec,
            }),
            (page, to) => {
                for why in [page.err(), to.err()].into_iter().flatten() {
                    s.refuse(edit, why);
                }
            }
        }
    }
    let mut wrong = Vec::new();
    for (n, step) in steps.iter().enumerate() {
        let action = step.spec.action;
        let mut refuse = |why: String| wrong.push((step.edit, Reason::new("refused", why)));
        if let Some(page) = step.page {
            let earlier = steps[..n].iter().filter(|other| other.page == step.page);
            let clash = earlier
                .filter_map(|other| Some((other.edit, quarrel(other.spec.action, action)?)))
                .next();
            if let Some((other, what)) = clash {
                refuse(format!(
                    "和第 {} 条打架：第 {} 页{what}，只留一条。",
                    other + 1,
                    page + 1
                ));
                continue;
            }
            if action == Action::MovePage && step.to == Some(Some(page)) {
                refuse(format!("第 {} 页不能放在自己后面。", page + 1));
                continue;
            }
        }
        // 复制页不写 to 就是放在原页后面。
        let anchor = match (step.to, action) {
            (None, Action::CopyPage) => step.page,
            (to, _) => to.flatten(),
        };
        let gone = steps
            .iter()
            .find(|other| other.spec.action == Action::DeletePage && other.page == anchor);
        if let (Some(anchor), Some(gone)) = (anchor, gone) {
            refuse(format!(
                "要放在第 {} 页后面，可第 {} 条把那一页删掉了，请在 to 里写留下的页。",
                anchor + 1,
                gone.edit + 1
            ));
        }
    }
    let bad: BTreeSet<usize> = wrong.iter().map(|(edit, _)| *edit).collect();
    for (edit, why) in wrong {
        s.refuse(edit, why);
    }
    steps.retain(|step| !bad.contains(&step.edit));
    steps
}

/// 对同一页的两条能不能一起做；不能的说怎么打架。复制的是改之前的样子，和谁都不打架。
fn quarrel(a: Action, b: Action) -> Option<&'static str> {
    use Action::{CopyPage, DeletePage, HidePage, MovePage, SetLayout, ShowPage};
    match (a, b) {
        (CopyPage, _) | (_, CopyPage) => None,
        (DeletePage, DeletePage) => Some("删了两次"),
        (DeletePage, _) | (_, DeletePage) => Some("又要删又要改"),
        (MovePage, MovePage) => Some("挪了两次"),
        (SetLayout, SetLayout) => Some("换了两次版式"),
        (HidePage, HidePage) | (ShowPage, ShowPage) => Some("写了两次"),
        (HidePage | ShowPage, HidePage | ShowPage) => Some("又要隐藏又要显示"),
        _ => None,
    }
}

/// 照写的先后逐条挪，排出改完以后的清单；要删的最后才拿掉。
fn arrange(steps: &[Step<'_>], deleted: &BTreeMap<usize, usize>, sections: &Sections) -> Vec<Row> {
    let mut rows: Vec<Row> = (0..sections.of.len())
        .map(|page| Row {
            who: Who::Old(page),
            section: sections.of[page],
            after: None,
        })
        .collect();
    for step in steps {
        let (who, to) = match (step.spec.action, step.page) {
            (Action::MovePage, Some(page)) => {
                let at = rows.iter().position(|row| row.who == Who::Old(page));
                let was = at.and_then(|at| rows.remove(at).after);
                // 放在它后面的留在原处，改算跟着它原来跟着的那一页。
                for row in rows.iter_mut().filter(|r| r.after == Some(Some(page))) {
                    row.after = was;
                }
                (Who::Old(page), step.to)
            }
            (Action::CopyPage, page) => (Who::New(step.edit), step.to.or(Some(page))),
            (Action::AddPage, _) => (Who::New(step.edit), step.to),
            _ => continue,
        };
        let (mut at, section) = match to {
            None => (rows.len(), rows.last().and_then(|row| row.section)),
            Some(None) => (0, None),
            Some(Some(page)) => {
                let at = rows.iter().position(|row| row.who == Who::Old(page));
                let at = at.unwrap_or(rows.len() - 1);
                (at + 1, rows[at].section)
            }
        };
        if let Some(to) = to {
            // 几条都放在同一页后面的，照写的先后排。
            let mut group = vec![to];
            while let Some(row) = rows.get(at)
                && row.after.is_some_and(|after| group.contains(&after))
            {
                if let Who::Old(page) = row.who {
                    group.push(Some(page));
                }
                at += 1;
            }
        }
        rows.insert(
            at,
            Row {
                who,
                section: section.or(sections.first()),
                after: to,
            },
        );
    }
    rows.retain(|row| !matches!(row.who, Who::Old(page) if deleted.contains_key(&page)));
    rows
}

/// 主部件里的节：每节列着哪些页编号。
struct Sections {
    lists: Vec<Vec<u32>>,
    /// 每一页在第几个节；没列进去的跟着前一页。
    of: Vec<Option<usize>>,
    /// 没列进任何一节的页。
    unlisted: BTreeSet<usize>,
}
impl Sections {
    fn read(s: &mut Session, deck: &Deck) -> Result<Self, Reason> {
        let main = s.main.clone();
        let text = s.text(&main)?;
        let doc = parse(&text)?;
        let lists: Vec<Vec<u32>> = section_nodes(&doc)
            .map(|section| section_pages(section).filter_map(number_of).collect())
            .collect();
        let mut of = Vec::new();
        let mut unlisted = BTreeSet::new();
        for (i, page) in deck.pages.iter().enumerate() {
            let listed = lists.iter().position(|list| list.contains(&page.slide_id));
            if listed.is_none() {
                unlisted.insert(i);
            }
            let before = of.last().copied().flatten();
            of.push(listed.or(before).or((!lists.is_empty()).then_some(0)));
        }
        Ok(Self {
            lists,
            of,
            unlisted,
        })
    }
    fn first(&self) -> Option<usize> {
        (!self.lists.is_empty()).then_some(0)
    }

    /// 照排好的清单重列每一节；原来就多出来的（指着不存在的页、重复的）留在那一节的最后。
    fn arrange(&mut self, rows: &[Row], old: &[u32], fresh: &BTreeMap<usize, u32>) {
        let mut lists = vec![vec![]; self.lists.len()];
        for row in rows {
            let id = match row.who {
                Who::Old(page) if self.unlisted.contains(&page) && row.after.is_none() => continue,
                Who::Old(page) => Some(old[page]),
                Who::New(edit) => fresh.get(&edit).copied(),
            };
            if let (Some(section), Some(id)) = (row.section, id) {
                lists[section].push(id);
            }
        }
        let kept = |id: &u32| {
            rows.iter()
                .any(|row| matches!(row.who, Who::Old(p) if old[p] == *id))
        };
        let mut seen = BTreeSet::new();
        for (list, new) in self.lists.iter().zip(&mut lists) {
            let mut extra = |id: &u32| match seen.insert(*id) {
                true => !old.contains(id),
                false => kept(id) || !old.contains(id),
            };
            new.extend(list.iter().copied().filter(|id| extra(id)));
        }
        self.lists = lists;
    }
}

fn section_nodes<'a, 'i>(doc: &'a roxmltree::Document<'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    doc.descendants()
        .filter(|n| n.has_tag_name((P14, "section")))
}
fn section_pages<'a, 'i>(section: Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    let list = kid(section, P14, "sldIdLst");
    list.into_iter().flat_map(|list| kids(list, P14, "sldId"))
}
fn number_of(node: Node<'_, '_>) -> Option<u32> {
    node.attribute("id")?.parse().ok()
}

fn hide(s: &mut Session, edit: usize, page: usize, hidden: bool, now: &str) -> Result<(), Reason> {
    let source = s.source.clone();
    let this = &source.deck().pages[page];
    let word = |hidden| if hidden { "隐藏" } else { "显示" };
    let says = if this.hidden == hidden {
        format!("第 {} 页本来就是{}的，没有变", page + 1, word(hidden))
    } else {
        let text = s.text(&this.part)?;
        let doc = parse(&text)?;
        let patch = set_attr(&text, doc.root_element(), "show", hidden.then_some("0"));
        s.patch(&this.part, edit, patch);
        s.touch(page, Touch::Hidden);
        s.check(Box::new(move |new, place| {
            let now = place(page).map(|i| new.pages[i].hidden);
            let right = now.is_none_or(|now| now == hidden);
            right
                .then_some(())
                .ok_or_else(|| format!("第 {} 页没有改成{}", page + 1, word(hidden)))
        }));
        if hidden {
            format!("隐藏第 {} 页{}", page + 1, quoted(this))
        } else {
            format!("第 {} 页{}改成显示", page + 1, quoted(this))
        }
    };
    let (before, after) = (word(this.hidden), word(hidden));
    tell(s, edit, page + 1, before, after, says + now);
    Ok(())
}

fn moved(s: &mut Session, edit: usize, page: usize, now: usize) {
    let was = page + 1;
    let says = if was == now {
        format!("第 {was} 页还是第 {now} 页")
    } else {
        format!("第 {was} 页 → 第 {now} 页")
    };
    let (before, after) = (format!("第 {was} 页"), format!("第 {now} 页"));
    tell(s, edit, was, &before, &after, says);
}

/// 版式的样子：认它、排字要的几样。
struct Sheet {
    at: LayoutRef,
    master: crate::xml::El,
    layout: crate::xml::El,
}
impl Sheet {
    fn find(package: &mut Package, deck: &Deck, key: &str) -> Result<Self, Reason> {
        let at = find_layout(deck, key).map_err(|miss| {
            let why = missing(&miss, &format!("版式「{key}」"), "这份文稿");
            Reason::new("no_layout", format!("{why}。"))
        })?;
        let master = &deck.masters[at.master];
        Ok(Self {
            at,
            master: package.xml(&master.part)?,
            layout: package.xml(&master.layouts[at.layout].part)?,
        })
    }
    fn canvas<'a>(&self, deck: &'a Deck) -> Canvas<'a> {
        Canvas::new(deck, self.at, &self.master, &self.layout)
    }
}

/// 照版式加一页；`number` 是它改完以后的页码。
fn add(
    s: &mut Session,
    edit: usize,
    number: usize,
    spec: &Edit,
    footers: &mut BTreeSet<(String, String)>,
) -> Result<String, Vec<Reason>> {
    let source = s.source.clone();
    let deck = source.deck();
    let key = spec.layout.as_deref().unwrap_or_default();
    let sheet = Sheet::find(&mut s.package, deck, key).map_err(one)?;
    let canvas = sheet.canvas(deck);
    let mut problems = Problems::default();
    let mut board = Board::new(&canvas, number);
    for SlotText { slot, text } in spec.fill.iter().flatten() {
        board.fill(slot, text, &mut problems);
    }
    let main = s.main.clone();
    let first = first_number(&s.text(&main).map_err(one)?);
    let shown = (first + number as i64 - 1).to_string();
    board.finish_slots(numbered(deck, sheet.at).then_some(shown));
    board.settle(&mut problems);
    if !problems.list.is_empty() {
        return Err(problems.list);
    }
    s.warnings.append(&mut board.warnings);
    footers.extend(board.footers.drain(..));

    let part = s.package.free("ppt/slides/slide", "xml");
    let layout = &deck.masters[sheet.at.master].layouts[sheet.at.layout];
    let to = s.package.actual(&layout.part);
    let mut rels = vec![Rel::to(
        &part,
        "rId1".into(),
        format!("{R}/slideLayout"),
        &to,
    )];
    let xml = slide_xml(&board, &part, &s.seed(edit), &mut rels);
    s.package
        .put(&part, &format!("{CT}.presentationml.slide+xml"), xml);
    s.package.set_rels(&part, rels);

    let name = layout_key(deck, sheet.at);
    let says = format!("加了第 {number} 页，版式「{name}」");
    tell(s, edit, number, "", &format!("版式「{name}」"), says);
    for e in board.elements.iter().filter(|e| e.given) {
        filled(s, edit, number, e.id, e.summary());
    }
    let at = sheet.at;
    let slots: Vec<_> = canvas.slots.iter().map(|slot| slot.key()).collect();
    let elements = board.elements;
    s.check(Box::new(move |new, _| {
        let page = &new.pages[number - 1];
        let wrong = if page.layout != at || page.hidden || page.elements.len() != elements.len() {
            Some("版式或元素")
        } else {
            let mut pairs = elements.iter().zip(&page.elements);
            pairs.find_map(|(want, got)| differs(want, got, want.slot.map(|i| slots[i]), false))
        };
        wrong.map_or(Ok(()), |what| {
            Err(format!("加的第 {number} 页的{what}读回来不一样"))
        })
    }));
    Ok(part)
}

/// 往占位符里填了字：一处一条。
fn filled(s: &mut Session, edit: usize, page: usize, id: u32, after: String) {
    s.items.push(EditItem {
        index: edit,
        page,
        id: Some(id.to_string()),
        cell: None,
        before: String::new(),
        after,
        status: "ok",
        says: String::new(),
    });
}

/// 改主部件：页清单、节、自定义放映、放映范围；删掉的页没有谁还指着它。
fn relist(
    s: &mut Session,
    edit: usize,
    rows: &[Row],
    deleted: &BTreeMap<usize, usize>,
    made: &Made,
    sections: &mut Sections,
) -> Result<(), Reason> {
    let source = s.source.clone();
    let deck = source.deck();
    let main = s.main.clone();
    let text = s.text(&main)?;
    let doc = parse(&text)?;
    let root = doc.root_element();
    let list = kid(root, P, "sldIdLst");
    let slides: Vec<_> = list.into_iter().flat_map(|l| kids(l, P, "sldId")).collect();
    if slides.len() != deck.pages.len() {
        let why = "这份文稿的页清单写法特别，认不准，请用户在 PowerPoint 里另存一份再改。";
        return Err(Reason::new("refused", why));
    }
    let rid = |n: Node<'_, '_>| n.attribute((R, "id")).unwrap_or_default().to_owned();
    let old: Vec<u32> = deck.pages.iter().map(|page| page.slide_id).collect();

    // 新页的编号接着用过的最大的（节里、扩展里写着的也算），部件接进主部件的关系。
    let mut used: BTreeSet<u32> = doc
        .descendants()
        .filter(|n| n.tag_name().name() == "sldId")
        .filter_map(number_of)
        .collect();
    let mut rels = s.package.rels(&main)?;
    let mut ids = Ids::new(&rels);
    let mut fresh = BTreeMap::new();
    let mut new_rids = BTreeMap::new();
    for (edit, part) in made {
        let next = used.last().map_or(SLIDE_IDS.start, |n| n.saturating_add(1));
        let next = if SLIDE_IDS.contains(&next) {
            next
        } else {
            let mut free = SLIDE_IDS.filter(|n| !used.contains(n));
            free.next().unwrap_or(SLIDE_IDS.start)
        };
        used.insert(next);
        let id = ids.next();
        rels.push(Rel::to(&main, id.clone(), format!("{R}/slide"), part));
        new_rids.insert(*edit, id);
        fresh.insert(*edit, next);
    }

    let gone_rids: BTreeSet<String> = {
        let kept: BTreeSet<String> = (slides.iter().enumerate())
            .filter(|(i, _)| !deleted.contains_key(i))
            .map(|(_, n)| rid(*n))
            .collect();
        let gone = deleted.keys().map(|page| rid(slides[*page]));
        gone.filter(|id| !kept.contains(id)).collect()
    };
    rels.retain(|r| !gone_rids.contains(&r.id));
    s.package.set_rels(&main, rels);

    let element = |id: u32, rid: &str| format!(r#"<p:sldId id="{id}" r:id="{rid}"/>"#);
    let wanted = |at: Node<'_, '_>| -> Vec<String> {
        let one = |row: &Row| match row.who {
            Who::Old(page) => Some(text[slides[page].range()].to_owned()),
            Who::New(edit) => {
                let xml = element(*fresh.get(&edit)?, &new_rids[&edit]);
                Some(declare(at, &SPACES, &xml))
            }
        };
        rows.iter().filter_map(one).collect()
    };
    match list {
        Some(list) => s.patch(&main, edit, reorder(&text, list, &slides, &wanted(list))),
        None => {
            // 一页都没有的稿子：页清单放在几种母版的后面。
            let names = ["handoutMasterIdLst", "notesMasterIdLst", "sldMasterIdLst"];
            let before = names.into_iter().find_map(|name| kid(root, P, name));
            let at = before
                .map(|n| n.range().end)
                .ok_or_else(|| Reason::new("refused", "这份文稿缺母版清单，加不了页。"))?;
            let xml = format!("<p:sldIdLst>{}</p:sldIdLst>", wanted(root).concat());
            s.patch(&main, edit, [(at..at, declare(root, &SPACES, &xml))]);
        }
    }

    sections.arrange(rows, &old, &fresh);
    for (section, ids) in section_nodes(&doc).zip(&sections.lists) {
        s.patch(&main, edit, section_patches(&text, section, ids));
    }
    let shows = shows(s, edit, deck, root, deleted, &gone_rids)?;
    elsewhere(s, deck, root, deleted, &gone_rids)?;
    outline(s, edit, deleted)?;
    range(s, edit, deck, rows, &shows.gone)?;
    pointed(s, deck, deleted, made)?;

    let position = |who: Who| rows.iter().position(|row| row.who == who).map(|i| i + 1);
    let want_ids: Vec<u32> = rows
        .iter()
        .filter_map(|row| match row.who {
            Who::Old(page) => Some(old[page]),
            Who::New(edit) => fresh.get(&edit).copied(),
        })
        .collect();
    let want_sections: Vec<(String, Vec<usize>)> = deck
        .sections
        .iter()
        .zip(&sections.lists)
        .map(|(section, ids)| {
            let pages = ids
                .iter()
                .filter_map(|id| want_ids.iter().position(|w| w == id))
                .map(|i| i + 1);
            (section.name.clone(), pages.collect())
        })
        .collect();
    let want_shows: Vec<(String, Vec<usize>)> = deck
        .shows
        .iter()
        .enumerate()
        .filter(|(i, _)| !shows.dropped.contains(i))
        .map(|(_, show)| {
            let pages = show.pages.iter().filter_map(|n| position(Who::Old(n - 1)));
            (show.name.clone(), pages.collect())
        })
        .collect();
    let known: BTreeSet<String> = deck.warnings.iter().map(|w| unnumbered(w)).collect();
    s.check(Box::new(move |new, _| {
        let ids: Vec<u32> = new.pages.iter().map(|page| page.slide_id).collect();
        if ids != want_ids {
            return Err("页的先后不对".into());
        }
        let sections = new
            .sections
            .iter()
            .map(|x| (x.name.clone(), x.pages.clone()));
        if !sections.eq(want_sections) {
            return Err("节里的页不对".into());
        }
        let shows = new.shows.iter().map(|x| (x.name.clone(), x.pages.clone()));
        if !shows.eq(want_shows) {
            return Err("自定义放映里的页不对".into());
        }
        match new
            .warnings
            .iter()
            .find(|w| !known.contains(&unnumbered(w)))
        {
            Some(w) => Err(format!("读回来多了一条提醒：{w}")),
            None => Ok(()),
        }
    }));
    Ok(())
}

/// 提醒里的页码会跟着挪页变，去掉再比。
fn unnumbered(warning: &str) -> String {
    warning.chars().filter(|c| !c.is_ascii_digit()).collect()
}

/// 把 `list` 的孩子 `old` 换成 `new` 的先后：一样的位置不动，多的接在最后，少的去掉。
fn reorder(text: &str, list: Node<'_, '_>, old: &[Node<'_, '_>], new: &[String]) -> Vec<Patch> {
    let mut patches: Vec<Patch> = Vec::new();
    for (i, node) in old.iter().enumerate() {
        let now = new.get(i).map_or("", String::as_str);
        if text[node.range()] != *now {
            patches.push((node.range(), now.into()));
        }
    }
    let more = new.get(old.len()..).unwrap_or_default().concat();
    if !more.is_empty() {
        patches.push(match old.last() {
            Some(last) => (last.range().end..last.range().end, more),
            None => inside(text, list, true, more),
        });
    }
    patches
}

fn section_patches(text: &str, section: Node<'_, '_>, ids: &[u32]) -> Vec<Patch> {
    let old: Vec<_> = section_pages(section).collect();
    let space = [("p14", P14)];
    let wanted = |at: Node<'_, '_>| -> Vec<String> {
        let one = |id: &u32| match old.iter().find(|n| number_of(**n) == Some(*id)) {
            Some(node) => text[node.range()].to_owned(),
            None => declare(at, &space, &format!(r#"<p14:sldId id="{id}"/>"#)),
        };
        ids.iter().map(one).collect()
    };
    match kid(section, P14, "sldIdLst") {
        Some(list) => reorder(text, list, &old, &wanted(list)),
        None if ids.is_empty() => vec![],
        None => {
            let xml = format!("<p14:sldIdLst>{}</p14:sldIdLst>", wanted(section).concat());
            vec![inside(text, section, true, declare(section, &space, &xml))]
        }
    }
}

/// 空了、去掉的自定义放映。
struct Shows {
    /// 第几个。
    dropped: BTreeSet<usize>,
    /// 它们的编号，和名字。
    gone: BTreeMap<String, String>,
}

/// 自定义放映里去掉删掉的页；因此空了的整个去掉。
fn shows(
    s: &mut Session,
    edit: usize,
    deck: &Deck,
    root: Node<'_, '_>,
    deleted: &BTreeMap<usize, usize>,
    gone: &BTreeSet<String>,
) -> Result<Shows, Reason> {
    let mut out = Shows {
        dropped: BTreeSet::new(),
        gone: BTreeMap::new(),
    };
    let main = s.main.clone();
    let Some(list) = kid(root, P, "custShowLst") else {
        return Ok(out);
    };
    let all: Vec<_> = kids(list, P, "custShow").collect();
    let mut patches: Vec<Patch> = Vec::new();
    for (i, show) in all.iter().enumerate() {
        let pages = kid(*show, P, "sldLst");
        let pages: Vec<_> = pages.into_iter().flat_map(|l| kids(l, P, "sld")).collect();
        let dead = |n: &&Node<'_, '_>| n.attribute((R, "id")).is_some_and(|id| gone.contains(id));
        let count = pages.iter().filter(dead).count();
        if count > 0 && count == pages.len() {
            out.dropped.insert(i);
            let name = show.attribute("name").unwrap_or_default();
            let id = show.attribute("id").unwrap_or_default();
            out.gone.insert(id.into(), name.into());
            patches.push((show.range(), String::new()));
        } else {
            let dead = pages.iter().filter(dead);
            patches.extend(dead.map(|n| (n.range(), String::new())));
        }
    }
    if !out.dropped.is_empty() && out.dropped.len() == all.len() {
        patches = vec![(list.range(), String::new())];
    }
    s.patch(&main, edit, patches);
    for (id, name) in &out.gone {
        let plays = |link: &Link| matches!(link, Link::Show(to) if to == id);
        let places = places(deck, deleted, &plays);
        if !places.is_empty() {
            let why = format!(
                "这几页删掉以后自定义放映「{name}」就空了，可{}有播放它的链接，请先改掉链接。",
                places.join("、")
            );
            return Err(Reason::new("refused", why));
        }
        s.warnings.push(format!(
            "自定义放映「{name}」里的页都删掉了，这个放映也去掉了。"
        ));
    }
    Ok(out)
}

/// 主部件里认不得的扩展、留下的页里的缩放链接，按编号指着删掉的页：改不对，拒绝。
fn elsewhere(
    s: &mut Session,
    deck: &Deck,
    root: Node<'_, '_>,
    deleted: &BTreeMap<usize, usize>,
    gone: &BTreeSet<String>,
) -> Result<(), Reason> {
    let page_of = |value: &str| {
        let id = value.trim().parse::<u32>().ok()?;
        deleted
            .keys()
            .copied()
            .find(|p| deck.pages[*p].slide_id == id)
    };
    let known = |n: Node<'_, '_>| {
        n.ancestors().any(|a| {
            [(P, "sldIdLst"), (P, "custShowLst"), (P14, "sectionLst")]
                .iter()
                .any(|name| a.has_tag_name(*name))
        })
    };
    for n in root.descendants().filter(|n| n.is_element() && !known(*n)) {
        let by_rel = n
            .attributes()
            .any(|a| a.namespace() == Some(R) && gone.contains(a.value()));
        let by_id = n.attributes().find_map(|a| {
            let names = a.name() == "sldId" || n.tag_name().name() == "sldId" && a.name() == "id";
            names.then(|| page_of(a.value())).flatten()
        });
        if by_rel || by_id.is_some() {
            let what = by_id.map_or("要删的页".into(), |p| format!("第 {} 页", p + 1));
            let why = format!(
                "文件的扩展内容（{}）里还有一处指着{what}，引擎认不得、改不对，请用户在 PowerPoint 里删。",
                n.tag_name().name()
            );
            return Err(Reason::new("refused", why));
        }
    }
    for (i, page) in deck.pages.iter().enumerate() {
        s.cancel.check().map_err(crate::Error::from)?;
        if deleted.contains_key(&i) {
            continue;
        }
        let bytes = s.package.bytes(&page.part)?;
        let text = crate::xml::decode(&bytes)?;
        let doc = parse(&text)?;
        let target = doc
            .descendants()
            .flat_map(|n| n.attributes())
            .filter(|a| a.name() == "sldId")
            .find_map(|a| page_of(a.value()));
        if let Some(target) = target {
            let why = format!(
                "第 {} 页不能删：第 {} 页里有缩放到它的链接，请用户先在 PowerPoint 里去掉。",
                target + 1,
                i + 1
            );
            return Err(Reason::new("refused", why));
        }
    }
    Ok(())
}

/// 视图设置里记着大纲里折起来的页：删掉的不再记。
fn outline(s: &mut Session, edit: usize, deleted: &BTreeMap<usize, usize>) -> Result<(), Reason> {
    let Some(part) = setting(s, "viewProps")? else {
        return Ok(());
    };
    let parts = parts_of(s, deleted.keys());
    let rels = s.package.rels(&part)?;
    let dead = |r: &Rel| r.part.as_ref().is_some_and(|p| parts.contains(p));
    if !rels.iter().any(dead) {
        return Ok(());
    }
    let text = s.text(&part)?;
    let doc = parse(&text)?;
    let ids: BTreeSet<_> = rels.iter().filter(|r| dead(r)).map(|r| &r.id).collect();
    let gone = doc.descendants().filter(|n| {
        let id = n.attribute((R, "id"));
        n.has_tag_name((P, "sld")) && id.is_some_and(|id| ids.contains(&id.to_owned()))
    });
    let patches: Vec<Patch> = gone.map(|n| (n.range(), String::new())).collect();
    s.patch(&part, edit, patches);
    let rels = rels.iter().filter(|r| !dead(r)).cloned().collect();
    s.package.set_rels(&part, rels);
    Ok(())
}

/// 主部件接着的一种设置部件。
fn setting(s: &mut Session, kind: &str) -> Result<Option<String>, Reason> {
    let main = s.main.clone();
    let rels = s.package.rels(&main)?;
    let found = rels.into_iter().find(|r| r.kind() == kind);
    Ok(found.and_then(|r| r.part))
}

fn parts_of<'a>(s: &Session, pages: impl Iterator<Item = &'a usize>) -> BTreeSet<String> {
    let deck = s.source.deck();
    pages
        .map(|page| s.package.actual(&deck.pages[*page].part))
        .collect()
}

/// 放映设置里的「从第几页到第几页」跟着页走；指着去掉的放映、整段都删了的，改成放全部。
fn range(
    s: &mut Session,
    edit: usize,
    deck: &Deck,
    rows: &[Row],
    gone_shows: &BTreeMap<String, String>,
) -> Result<(), Reason> {
    let Some(part) = setting(s, "presProps")? else {
        return Ok(());
    };
    let text = s.text(&part)?;
    let doc = parse(&text)?;
    let total = deck.pages.len();
    let mut patches: Vec<Patch> = Vec::new();
    for n in doc.descendants() {
        let all = || declare(n, &SPACES, "<p:sldAll/>");
        if n.has_tag_name((P, "custShow"))
            && n.attribute("id")
                .is_some_and(|id| gone_shows.contains_key(id))
        {
            patches.push((n.range(), all()));
            s.warnings
                .push("放映设置里选的就是去掉的那个自定义放映，改成放映全部。".into());
        }
        if !n.has_tag_name((P, "sldRg")) {
            continue;
        }
        let get = |name| n.attribute(name).and_then(|v| v.parse::<usize>().ok());
        let (Some(from), Some(to)) = (get("st"), get("end")) else {
            continue;
        };
        if from < 1 || to < from || to > total {
            continue;
        }
        let within =
            |row: &Row| matches!(row.who, Who::Old(page) if (from..=to).contains(&(page + 1)));
        let now: Vec<usize> = (rows.iter().enumerate())
            .filter(|(_, row)| within(row))
            .map(|(i, _)| i + 1)
            .collect();
        let (Some(first), Some(last)) = (now.first(), now.last()) else {
            patches.push((n.range(), all()));
            s.warnings.push(format!(
                "放映设置里只放第 {from} 到第 {to} 页，这几页都删掉了，改成放映全部。"
            ));
            continue;
        };
        patches.extend(set_attr(&text, n, "st", Some(&first.to_string())));
        patches.extend(set_attr(&text, n, "end", Some(&last.to_string())));
        let others: Vec<_> = rows[first - 1..*last]
            .iter()
            .enumerate()
            .filter(|(_, row)| !within(row))
            .map(|(i, _)| (first + i).to_string())
            .collect();
        if !others.is_empty() {
            s.warnings.push(format!(
                "放映设置里只放第 {from} 到第 {to} 页，调整页序以后不连着了，改成第 {first} 到第 {last} 页，中间多了第 {} 页；不对请用户在「设置幻灯片放映」里改。",
                others.join("、")
            ));
        }
    }
    s.patch(&part, edit, patches);
    Ok(())
}

/// 删掉的页还有谁指着：列出是哪几页的哪个元素。
fn pointed(
    s: &mut Session,
    deck: &Deck,
    deleted: &BTreeMap<usize, usize>,
    made: &Made,
) -> Result<(), Reason> {
    let mut gone: BTreeMap<String, usize> = BTreeMap::new();
    let mut mine = BTreeSet::new();
    for page in deleted.keys() {
        let part = s.package.actual(&deck.pages[*page].part);
        let rels = s.package.rels(&part)?;
        let notes = rels.into_iter().filter(|r| r.kind() == "notesSlide");
        mine.extend(notes.filter_map(|r| r.part));
        gone.insert(part, *page);
    }
    let reach = s.package.reachable()?;
    if !gone.keys().any(|part| reach.contains(part)) {
        return Ok(());
    }
    let mut found: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for owner in &reach {
        if gone.contains_key(owner) || mine.contains(owner) {
            continue;
        }
        let rels = s.package.rels(owner)?;
        let targets: BTreeSet<usize> = rels
            .iter()
            .filter_map(|r| gone.get(r.part.as_ref()?).copied())
            .collect();
        for target in targets {
            let to = |link: &Link| *link == Link::Page(target + 1);
            let place = describe(s, deck, made, owner, &to);
            found.entry(target).or_default().push(place);
        }
    }
    for (page, places) in found {
        let more = places.len().saturating_sub(10);
        let more = if more > 0 {
            format!("等 {} 处", places.len())
        } else {
            String::new()
        };
        let places = places[..places.len().min(10)].join("、");
        let why = format!(
            "第 {} 页不能删：{places}{more}有跳到它的链接。先改掉链接，或者把那些页也放进这一批里删。",
            page + 1
        );
        s.refuse(deleted[&page], Reason::new("refused", why));
    }
    Ok(())
}

/// 一个部件在用户眼里是哪里；是页、版式、母版的，带上有这种链接的元素。
fn describe(
    s: &Session,
    deck: &Deck,
    made: &Made,
    part: &str,
    link: &dyn Fn(&Link) -> bool,
) -> String {
    let is = |p: &str| s.package.actual(p) == part;
    for page in &deck.pages {
        if is(&page.part) {
            return format!("第 {} 页{}", page.number, linked(page.walk(), link));
        }
        if page.notes.as_ref().is_some_and(|notes| is(&notes.part)) {
            return format!("第 {} 页的备注", page.number);
        }
    }
    for master in &deck.masters {
        if is(&master.part) {
            return format!(
                "母版 {}{}",
                master.reference,
                linked(master.elements.iter(), link)
            );
        }
        if let Some(layout) = master.layouts.iter().find(|l| is(&l.part)) {
            let ids = linked(layout.elements.iter(), link);
            return format!("版式「{}」{ids}", layout.name);
        }
    }
    match made.iter().find(|(_, new)| *new == part) {
        Some((edit, _)) => format!("第 {} 条复制出来的页", edit + 1),
        None => format!("文件里的 {part} "),
    }
}

/// 留下的页、版式、母版里有这种链接的地方。
fn places(
    deck: &Deck,
    deleted: &BTreeMap<usize, usize>,
    link: &dyn Fn(&Link) -> bool,
) -> Vec<String> {
    let mut out = Vec::new();
    for (i, page) in deck.pages.iter().enumerate() {
        let ids = linked(page.walk(), link);
        if !deleted.contains_key(&i) && !ids.is_empty() {
            out.push(format!("第 {} 页{ids}", page.number));
        }
    }
    for master in &deck.masters {
        let ids = linked(master.elements.iter(), link);
        if !ids.is_empty() {
            out.push(format!("母版 {}{ids}", master.reference));
        }
        for layout in &master.layouts {
            let ids = linked(layout.elements.iter(), link);
            if !ids.is_empty() {
                out.push(format!("版式「{}」{ids}", layout.name));
            }
        }
    }
    out
}

/// 有这种链接的元素：` [3]、[5]`；一个都认不出来是空的。
fn linked<'e>(elements: impl Iterator<Item = &'e Element>, link: &dyn Fn(&Link) -> bool) -> String {
    let in_text = |body: &TextBody| {
        let mut spans = body.paras.iter().flat_map(|p| &p.spans);
        spans.any(|span| span.link.as_ref().is_some_and(link))
    };
    let has = |e: &&Element| {
        e.link.as_ref().is_some_and(link)
            || e.text.as_ref().is_some_and(in_text)
            || match &e.kind {
                Kind::Table(t) => {
                    let mut cells = t.rows.iter().flat_map(|r| &r.cells);
                    cells.any(|c| in_text(&c.text))
                }
                _ => false,
            }
    };
    let ids: Vec<String> = elements
        .filter(has)
        .map(|e| format!("[{}]", e.id))
        .collect();
    if ids.is_empty() {
        String::new()
    } else {
        format!(" {}", ids.join("、"))
    }
}
