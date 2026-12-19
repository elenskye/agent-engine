//! 改一份已有稿子的公共底座：打开、按编号找到原文里的节点、收集各条改动的补丁、统一收尾。
//!
//! 一批改动的走法：[`Session::open`] → 各条改动各自查、各自加补丁（[`Session::patch`]）并说明动了哪里
//! （[`Session::touch`]），做不了的 [`Session::refuse`] → [`Session::finish`]：有一条做不了就整批不交；套补丁、
//! 写包、独立核对、读回来和原来比，没说动过的地方有一处不一样也不交。
//!
//! 页码、编号都按改之前的文件。页在代码里一律用下标（从 0 起），报给人的是页码。
use super::{
    A, CT, P, Problems, R, Reason, Refused, Seed,
    anchors::{self, Place},
    kept,
    notes::{add_master, note_lines, notes_rels, notes_xml},
    package::{Ids, Package, Rel},
    patch::{Patch, kid, kids, patch, qualify},
    retext::{Retext, Want},
};
use crate::{
    Document, Error, Format, Limits, Open, check,
    model::{Anchor, Deck, Element, ElementId, Kind},
    read::render::cell_address,
    verify,
};
use engine_core::Cancel;
use roxmltree::Node;
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    rc::Rc,
    sync::Arc,
};

/// 改好的文件和说明。
#[derive(Debug, Clone)]
pub struct Edited {
    pub bytes: Vec<u8>,
    pub items: Vec<EditItem>,
    /// 动到的页的体检。
    pub checks: Vec<check::Finding>,
    pub warnings: Vec<String>,
    pub pages_total: usize,
}

/// 改了一处。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EditItem {
    /// 第几条改动，从 0 起。
    pub index: usize,
    /// 改之前的页码。
    pub page: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cell: Option<String>,
    pub before: String,
    pub after: String,
    pub status: &'static str,
}

/// 改完的一页从哪来。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Origin {
    /// 原来的第几页（下标）。
    Kept(usize),
    /// 新加的、复制出来的：加它的那条改动自己核对。
    #[allow(dead_code, reason = "页的动作要用，还没做")]
    New,
}

/// 一页里动了哪里：读回来比的时候，只有这些地方可以和原来不一样。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Touch {
    /// 一个框或一格的字。
    Text {
        id: ElementId,
        cell: Option<(usize, usize)>,
    },
    Notes,
    /// 整个元素：改了样子、新加的、删掉的、挪了上下的。
    #[allow(dead_code, reason = "ppt_object 要用，还没做")]
    Element(ElementId),
    /// 除了备注、批注和身份号，都可能变（换版式）。
    #[allow(dead_code, reason = "页的动作要用，还没做")]
    Page,
    #[allow(dead_code, reason = "页的动作要用，还没做")]
    Hidden,
}

/// 读回来以后再核对一件事：拿到新的稿子，和旧的第几页现在是第几页（下标）；不对的交回一句哪里不对。
type Check = Box<dyn FnOnce(&Deck, &dyn Fn(usize) -> Option<usize>) -> Result<(), String>>;

/// 把一截原样挪到别处（里面照样可以打补丁）。
struct Move {
    edit: usize,
    range: Range<usize>,
    to: usize,
}

pub(super) struct Session {
    /// 改之前的稿子。要一边看它一边改 `Session` 时先 `clone` 出来。
    pub source: Rc<Document>,
    /// 新部件、关系直接写在这里；已有部件里改几处用 [`Session::patch`]。
    pub package: Package,
    /// 主部件（`ppt/presentation.xml`）的条目名。
    pub main: String,
    /// 改完以后的各页，照先后。不动页的不用管。
    pub pages: Vec<Origin>,
    pub items: Vec<EditItem>,
    pub warnings: Vec<String>,
    bytes: Arc<[u8]>,
    limits: Limits,
    pub cancel: Cancel,
    problems: Problems,
    texts: BTreeMap<String, Rc<str>>,
    patches: BTreeMap<String, Vec<(usize, Patch)>>,
    moves: BTreeMap<String, Vec<Move>>,
    touched: Vec<Vec<Touch>>,
    wants: Vec<(usize, Touch, Vec<Want>)>,
    checks: Vec<Check>,
    last_ids: BTreeMap<usize, u32>,
    notes_master: Option<String>,
}

impl Session {
    pub fn open(bytes: &[u8], limits: Limits, cancel: &Cancel) -> Result<Self, Refused> {
        let bytes: Arc<[u8]> = bytes.into();
        let options = Open {
            limits,
            cancel: Some(cancel.clone()),
            name: None,
        };
        let source = Document::open(bytes.clone(), &options).map_err(|e| match e {
            Error::OldFormat(_) | Error::NotPptx => {
                Refused::one("not_editable_format", format!("只能改 .pptx：{e}。"))
            }
            e => e.into(),
        })?;
        let format = source.format();
        if format != Format::Pptx || source.deck().strict {
            let what = if source.deck().strict {
                "Strict Open XML".into()
            } else {
                format.label().to_owned()
            };
            let why = format!("只能改普通的 .pptx，这份是 {what}。");
            return Err(Refused::one("not_editable_format", why));
        }
        let mut package = Package::open(bytes.clone(), limits)?;
        let main = package
            .rels("")?
            .into_iter()
            .find(|r| r.kind() == "officeDocument")
            .and_then(|r| r.part)
            .ok_or_else(|| Refused::one("damaged", "缺少主部件。"))?;
        let count = source.deck().pages.len();
        Ok(Self {
            source: Rc::new(source),
            package,
            main,
            pages: (0..count).map(Origin::Kept).collect(),
            items: vec![],
            warnings: vec![],
            bytes,
            limits,
            cancel: cancel.clone(),
            problems: Problems::default(),
            texts: BTreeMap::new(),
            patches: BTreeMap::new(),
            moves: BTreeMap::new(),
            touched: vec![vec![]; count],
            wants: vec![],
            checks: vec![],
            last_ids: BTreeMap::new(),
            notes_master: None,
        })
    }

    /// 第几条（从 0 起）做不了：查完整批再一起报。
    pub fn refuse(&mut self, edit: usize, why: Reason) {
        let detail = format!("第 {} 条：{}", edit + 1, why.detail);
        self.problems.add(why.kind, detail);
    }

    /// 页码换成下标。
    pub fn page(&self, number: usize) -> Result<usize, Reason> {
        let total = self.source.deck().pages.len();
        number.checked_sub(1).filter(|i| *i < total).ok_or_else(|| {
            Reason::new("bad_page", format!("没有第 {number} 页，一共 {total} 页。"))
        })
    }

    /// 源包里一个部件的原文。
    pub fn text(&mut self, part: &str) -> Result<Rc<str>, Reason> {
        let part = self.package.actual(part);
        if let Some(text) = self.texts.get(&part) {
            return Ok(text.clone());
        }
        let text: Rc<str> = String::from_utf8(self.package.bytes(&part)?)
            .map_err(|_| {
                let why =
                    "这一处的文件内容不是 UTF-8 编码，改不了，请用户在 PowerPoint 里另存一份。";
                Reason::new("refused", why)
            })?
            .into();
        self.texts.insert(part, text.clone());
        Ok(text)
    }

    /// 在一个部件的原文（[`Session::text`]）上打补丁。几条改动打在同一处的，收尾时拒绝。
    pub fn patch(&mut self, part: &str, edit: usize, patches: impl IntoIterator<Item = Patch>) {
        let part = self.package.actual(part);
        let patches = patches.into_iter().map(|p| (edit, p));
        self.patches.entry(part).or_default().extend(patches);
    }

    /// 把一截挪到 `to` 前面：要在同一层，命名空间的前缀才还管用。
    #[allow(dead_code, reason = "换版式、改上下次序要用，还没做")]
    pub fn move_node(&mut self, part: &str, edit: usize, range: Range<usize>, to: usize) {
        let part = self.package.actual(part);
        let moves = self.moves.entry(part).or_default();
        moves.push(Move { edit, range, to });
    }

    /// 说明动了第几页（下标）的哪里。
    pub fn touch(&mut self, page: usize, what: Touch) {
        if !self.touched[page].contains(&what) {
            self.touched[page].push(what);
        }
    }

    /// 读回来以后再核对一件事。
    #[allow(dead_code, reason = "页、对象的改动要用，还没做")]
    pub fn check(&mut self, check: Check) {
        self.checks.push(check);
    }

    /// 这条改动新写的身份号从哪推。
    #[allow(dead_code, reason = "页、对象的改动要用，还没做")]
    pub fn seed(&self, edit: usize) -> Seed {
        Seed::new(self.source.fingerprint_source()).with(&edit.to_string())
    }

    /// 这一页新元素的编号：用过的最大的加一，不补空号。
    #[allow(dead_code, reason = "页、对象的改动要用，还没做")]
    pub fn next_id(&mut self, page: usize) -> Result<u32, Reason> {
        let last = match self.last_ids.get(&page) {
            Some(last) => *last,
            None => {
                let part = self.source.deck().pages[page].part.clone();
                let text = self.text(&part)?;
                let doc = parse(&text)?;
                let ids = doc.descendants().filter(|n| n.has_tag_name((P, "cNvPr")));
                ids.filter_map(|n| n.attribute("id")?.parse::<u32>().ok())
                    .max()
                    .unwrap_or(1)
            }
        };
        let id = last
            .checked_add(1)
            .ok_or_else(|| Reason::new("refused", "这一页的元素编号用完了。"))?;
        self.last_ids.insert(page, id);
        Ok(id)
    }

    /// 换了一个框（一格、备注）的字：打补丁、挪批注、记下读回来该是什么样。`edit` 是报冲突时说的那一条。
    pub fn put_text(
        &mut self,
        edit: usize,
        page: usize,
        spot: Touch,
        new: Retext,
    ) -> Result<(), Reason> {
        let source = self.source.clone();
        let this = &source.deck().pages[page];
        let part = match &spot {
            Touch::Notes => this.notes.as_ref().map_or(&this.part, |n| &n.part),
            _ => &this.part,
        };
        self.patch(part, edit, new.patches);
        if let Touch::Text { id, cell } = &spot {
            let units: Vec<u16> = new
                .want
                .iter()
                .flat_map(|w| w.text.encode_utf16().chain([13]))
                .collect();
            let element = find(source.deck(), page, id)?;
            let (ids, address) = match (&element.kind, cell) {
                (Kind::Table(table), Some((row, col))) => {
                    let row_id = table.rows[*row].id.as_deref();
                    let col_id = table.column_ids.get(*col).and_then(Option::as_deref);
                    (row_id.zip(col_id), Some(cell_address(row + 1, *col)))
                }
                _ => (None, None),
            };
            // 没有行列编号的格子，批注指不到它。
            if !new.edits.is_empty() && (cell.is_none() || ids.is_some()) {
                let place = Place {
                    slide_id: this.slide_id,
                    shape: id.0.last().copied().unwrap_or_default(),
                    cell: ids,
                };
                let parts = self.package.rels(&self.package.actual(&this.part))?;
                let parts = parts.iter().filter(|r| r.kind() == "comments");
                for part in parts.filter_map(|r| r.part.clone()) {
                    let text = self.text(&part)?;
                    let doc = parse(&text)?;
                    let (patches, broken) =
                        anchors::follow(&text, &doc, &place, &new.edits, &units);
                    self.patch(&part, edit, patches);
                    if broken > 0 {
                        let at = address
                            .as_deref()
                            .map_or(String::new(), |a| format!(" {a}"));
                        self.warnings.push(format!(
                            "第 {} 页 [{id}]{at} 有 {broken} 条批注选中的字改掉了，批注改成挂在整个{}上。",
                            page + 1,
                            if cell.is_some() { "格子" } else { "框" }
                        ));
                    }
                }
            }
        }
        self.touch(page, spot.clone());
        self.wants.push((page, spot, new.want));
        Ok(())
    }

    /// 这个框上的批注原来就对不上的，改了字更不知道指哪里。
    pub fn anchors_hold(&self, page: usize, id: &ElementId) -> Result<(), Reason> {
        let page = &self.source.deck().pages[page];
        let lost = |a: &Anchor| matches!(a, Anchor::Lost(at) if at == id);
        if page.comments.iter().any(|c| lost(&c.anchor)) {
            return Err(Reason::new(
                "refused",
                format!(
                    "第 {} 页 [{id}] 上有批注和它选中的字已经对不上，改了字会更乱。请用户先在 PowerPoint 里处理那条批注。",
                    page.number
                ),
            ));
        }
        Ok(())
    }

    /// 给没有备注页的一页新建备注。
    pub fn add_notes(&mut self, edit: usize, page: usize, text: &str) -> Result<(), Reason> {
        let owner = {
            let part = &self.source.deck().pages[page].part;
            self.package.actual(part)
        };
        let mut rels = self.package.rels(&owner)?;
        if rels.iter().any(|r| r.kind() == "notesSlide") {
            return Err(Reason::new(
                "refused",
                format!(
                    "第 {} 页的备注页里没有写字的框，请用户在 PowerPoint 里补上。",
                    page + 1
                ),
            ));
        }
        let master = self.notes_master(edit)?;
        let part = self.package.free("ppt/notesSlides/notesSlide", "xml");
        self.package.put(
            &part,
            &format!("{CT}.presentationml.notesSlide+xml"),
            notes_xml(text),
        );
        let own = notes_rels(&part, &master, &owner);
        self.package.set_rels(&part, own);
        let id = Ids::new(&rels).next();
        rels.push(Rel::to(&owner, id, format!("{R}/notesSlide"), &part));
        self.package.set_rels(&owner, rels);
        let want = note_lines(text).into_iter().map(|line| {
            let chars = line
                .runs
                .iter()
                .flat_map(|(s, bold)| s.chars().map(|_| *bold));
            Want {
                level: line.level,
                bold: chars.enumerate().filter(|c| c.1).map(|c| c.0).collect(),
                text: line.runs.iter().map(|(s, _)| s.as_str()).collect(),
                same: None,
            }
        });
        self.wants.push((page, Touch::Notes, want.collect()));
        self.touch(page, Touch::Notes);
        Ok(())
    }

    /// 备注母版；没有就建一个。
    fn notes_master(&mut self, edit: usize) -> Result<String, Reason> {
        if let Some(part) = &self.notes_master {
            return Ok(part.clone());
        }
        let main = self.main.clone();
        let mut rels = self.package.rels(&main)?;
        let old = rels.iter().find(|r| r.kind() == "notesMaster");
        let part = if let Some(part) = old.and_then(|r| r.part.clone()) {
            part
        } else {
            let text = self.text(&main)?;
            let doc = parse(&text)?;
            let root = doc.root_element();
            let after = kid(root, P, "sldMasterIdLst")
                .filter(|_| kid(root, P, "notesMasterIdLst").is_none())
                .ok_or_else(|| Reason::new("refused", "这份文稿的备注母版坏了，写不进备注。"))?;
            let source = self.source.clone();
            let part = add_master(&mut self.package, source.deck()).map_err(Reason::from)?;
            let id = Ids::new(&rels).next();
            rels.push(Rel::to(
                &main,
                id.clone(),
                format!("{R}/notesMaster"),
                &part,
            ));
            self.package.set_rels(&main, rels);
            let ((p, p_decl), (r, r_decl)) = (qualify(root, P, "p"), qualify(root, R, "r"));
            let xml = format!(
                r#"<{p}notesMasterIdLst{p_decl}{r_decl}><{p}notesMasterId {r}id="{id}"/></{p}notesMasterIdLst>"#
            );
            let at = after.range().end;
            self.patch(&main, edit, [(at..at, xml)]);
            part
        };
        self.notes_master = Some(part.clone());
        Ok(part)
    }

    pub fn finish(mut self) -> Result<Edited, Refused> {
        self.conflicts();
        std::mem::take(&mut self.problems).finish()?;

        let parts: BTreeSet<String> = self
            .patches
            .keys()
            .chain(self.moves.keys())
            .cloned()
            .collect();
        for part in parts {
            let text = self.texts[&part].clone();
            let mut patches = self.patches.remove(&part).unwrap_or_default();
            for m in self.moves.remove(&part).unwrap_or_default() {
                let inside = |p: &Patch| m.range.start <= p.0.start && p.0.end <= m.range.end;
                let (moved, rest): (Vec<_>, Vec<_>) =
                    patches.into_iter().partition(|(_, p)| inside(p));
                let shift = |(r, new): Patch| (r.start - m.range.start..r.end - m.range.start, new);
                let moved = moved.into_iter().map(|(_, p)| shift(p)).collect();
                let moved = patch(&text[m.range.clone()], moved);
                patches = rest;
                patches.push((m.edit, (m.range, String::new())));
                patches.push((m.edit, (m.to..m.to, moved)));
            }
            let new = patch(&text, patches.into_iter().map(|(_, p)| p).collect());
            if *new != *text {
                self.package.rewrite(&part, new.into_bytes());
            }
        }

        let failed =
            |why: String| Refused::one("verify_failed", format!("改好的文件核对不过：{why}。"));
        let before = verify::package(&self.bytes).map_err(failed)?;
        let (bytes, changed) = self.package.finish_kept(&self.cancel)?;
        let after = verify::package(&bytes).map_err(failed)?;
        self.cancel.check()?;
        // 原来就有的毛病不算，一种都不许多。
        let mut known: BTreeMap<_, usize> = BTreeMap::new();
        for p in &before {
            *known.entry((p.part.as_str(), p.kind)).or_default() += 1;
        }
        for p in &after {
            match known.get_mut(&(p.part.as_str(), p.kind)) {
                Some(left) if *left > 0 => *left -= 1,
                _ => return Err(failed(format!("{}（{}）", p.detail, p.part))),
            }
        }
        verify::same_parts(&self.bytes, &bytes, &changed).map_err(failed)?;

        let options = Open {
            limits: self.limits,
            cancel: Some(self.cancel.clone()),
            name: None,
        };
        let made = Document::open(bytes.clone(), &options).map_err(|e| failed(e.to_string()))?;
        let (old, new) = (self.source.deck(), made.deck());
        kept::compare(old, new, &self.pages, &self.touched).map_err(failed)?;
        let place = |page: usize| self.pages.iter().position(|o| *o == Origin::Kept(page));
        for (page, spot, want) in &self.wants {
            // 改了字又删掉的页不用看。
            if let Some(now) = place(*page) {
                kept::text(&old.pages[*page], &new.pages[now], spot, want)
                    .map_err(|why| failed(format!("第 {} 页{why}", page + 1)))?;
            }
        }
        for check in self.checks {
            check(new, &place).map_err(failed)?;
        }
        let touched: Vec<usize> = self
            .pages
            .iter()
            .zip(1..)
            .filter(|(origin, _)| match origin {
                Origin::Kept(i) => self.touched[*i].iter().any(|t| *t != Touch::Notes),
                Origin::New => true,
            })
            .map(|(_, number)| number)
            .collect();
        let checks = if touched.is_empty() {
            vec![]
        } else {
            check::check(new, Some(&touched), &self.cancel)?
        };
        let mut items = self.items;
        items.sort_by_key(|item| item.index);
        Ok(Edited {
            bytes,
            items,
            checks,
            warnings: self.warnings,
            pages_total: new.pages.len(),
        })
    }

    /// 两条改动打在同一处的：说出是哪两条。
    fn conflicts(&mut self) {
        let mut found = BTreeSet::new();
        for (part, patches) in &mut self.patches {
            patches.sort_by_key(|(_, (range, _))| (range.start, range.end));
            // 一条改动里同一处删两次，算一次。
            patches.dedup();
            let moves = self.moves.get(part).into_iter().flatten();
            let whole = moves.map(|m| (m.edit, &m.range));
            for (edit, range) in whole {
                // 挪走的那一截，补丁要么整个在里面，要么整个在外面。
                for (other, (r, _)) in patches.iter() {
                    let apart = r.end <= range.start || r.start >= range.end;
                    let inside = range.start <= r.start && r.end <= range.end;
                    if !apart && !inside {
                        found.insert((part.clone(), edit, *other));
                    }
                }
            }
            let mut last: Option<&(usize, Patch)> = None;
            for this in patches.iter() {
                if let Some(before) = last
                    && clash(&before.1, &this.1)
                {
                    found.insert((part.clone(), before.0, this.0));
                }
                if last.is_none_or(|l| l.1.0.end <= this.1.0.end) {
                    last = Some(this);
                }
            }
        }
        for (part, a, b) in found {
            let deck = self.source.deck();
            let at = deck.pages.iter().find(|p| p.part == part);
            let at = at.map_or(String::new(), |p| format!("在第 {} 页", p.number));
            let (a, b) = (a.min(b) + 1, a.max(b) + 1);
            self.problems.add(
                "refused",
                format!("第 {a} 条和第 {b} 条{at}改的是同一处，请合成一条，或分两次改。"),
            );
        }
    }
}

/// 照先后排好的两处：重叠，或在同一个点上加同名的属性。
fn clash(a: &Patch, b: &Patch) -> bool {
    let attribute = |p: &Patch| {
        let name = p.1.strip_prefix(' ')?.split_once('=')?.0;
        p.0.is_empty().then(|| name.to_owned())
    };
    b.0.start < a.0.end || (a.0 == b.0 && attribute(a).is_some() && attribute(a) == attribute(b))
}

/// 按编号找元素；`ppt_read` 看得见、引擎却改不了的（兼容写法里的、编号重复的）拒绝。
pub(super) fn find<'d>(deck: &'d Deck, page: usize, id: &ElementId) -> Result<&'d Element, Reason> {
    let page = &deck.pages[page];
    let at = format!("第 {} 页", page.number);
    let mut found = page.walk().filter(|e| e.id == *id);
    let element = found.next().ok_or_else(|| {
        let ids: Vec<_> = page.walk().take(20).map(|e| e.id.to_string()).collect();
        let why = if ids.is_empty() {
            format!("{at}没有元素。")
        } else {
            format!("{at}没有编号 {id} 的元素，现在有：{}。", ids.join("、"))
        };
        Reason::new("mismatch", why)
    })?;
    if found.next().is_some() {
        return Err(Reason::new(
            "refused",
            format!(
                "{at}有几个元素的编号都是 {id}，分不清是哪个，请用户在 PowerPoint 里另存一份再改。"
            ),
        ));
    }
    if element.alternate {
        return Err(Reason::new(
            "refused",
            format!(
                "{at} [{id}] 是两种写法并存的新式内容，引擎只保留、不改，请用户在 PowerPoint 里改。"
            ),
        ));
    }
    Ok(element)
}

pub(super) fn parse(text: &str) -> Result<roxmltree::Document<'_>, Reason> {
    roxmltree::Document::parse(text)
        .map_err(|_| Reason::new("refused", "这一处的文件内容读不准，改不了。"))
}

/// 一页（或备注页）的原文里，编号是 `id` 的那个元素的节点。
pub(super) fn node<'a, 'i>(
    doc: &'a roxmltree::Document<'i>,
    id: &ElementId,
) -> Result<Node<'a, 'i>, Reason> {
    let mut at = tree(doc);
    for id in &id.0 {
        let mut found = at
            .iter()
            .flat_map(|n| n.children())
            .filter(|n| own_id(*n) == Some(*id));
        let first = found.next();
        at = first.filter(|_| found.next().is_none());
    }
    at.ok_or_else(|| Reason::new("refused", format!("在文件里认不准 [{id}]，改不了。")))
}

fn tree<'a, 'i>(doc: &'a roxmltree::Document<'i>) -> Option<Node<'a, 'i>> {
    kid(doc.root_element(), P, "cSld").and_then(|n| kid(n, P, "spTree"))
}

fn own_id(node: Node<'_, '_>) -> Option<u32> {
    let mut props = node
        .children()
        .filter(|n| n.tag_name().namespace() == Some(P));
    props
        .find_map(|n| kid(n, P, "cNvPr"))?
        .attribute("id")?
        .parse()
        .ok()
}

/// 这个元素（或表格里的一格）写字的地方。
pub(super) fn text_node<'a, 'i>(
    doc: &'a roxmltree::Document<'i>,
    spot: &Touch,
) -> Result<Node<'a, 'i>, Reason> {
    let body = match spot {
        Touch::Text { id, cell: None } => kid(node(doc, id)?, P, "txBody"),
        Touch::Text {
            id,
            cell: Some((row, col)),
        } => {
            let table = kid(node(doc, id)?, A, "graphic")
                .and_then(|n| kid(n, A, "graphicData"))
                .and_then(|n| kid(n, A, "tbl"));
            table
                .and_then(|n| kids(n, A, "tr").nth(*row))
                .and_then(|n| kids(n, A, "tc").nth(*col))
                .and_then(|n| kid(n, A, "txBody"))
        }
        // 备注：正文占位符（和读的时候认同一个）。
        _ => tree(doc)
            .iter()
            .flat_map(|n| n.children())
            .find(|n| {
                kid(*n, P, "nvSpPr")
                    .and_then(|n| kid(n, P, "nvPr"))
                    .and_then(|n| kid(n, P, "ph"))
                    .is_some_and(|n| n.attribute("type") == Some("body"))
            })
            .and_then(|n| kid(n, P, "txBody")),
    };
    body.ok_or_else(|| Reason::new("refused", "在文件里认不准写字的地方，改不了。"))
}

#[cfg(all(test, feature = "samples"))]
mod tests {
    use super::*;
    use crate::samples;

    fn open(bytes: &[u8]) -> Session {
        Session::open(bytes, Limits::default(), &Cancel::new()).unwrap()
    }
    fn names(bytes: &[u8]) -> Vec<String> {
        let zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let names = (0..zip.len()).map(|i| zip.name_for_index(i).unwrap().unwrap().into_owned());
        names.collect()
    }

    /// 删一页该怎么写：只它用的部件跟着去掉，别的页的链接、批注照旧比。
    #[test]
    fn a_dropped_page_takes_its_own_parts() {
        let report = samples::report();
        let mut s = open(&report);
        let main = s.main.clone();
        let text = s.text(&main).unwrap();
        let doc = parse(&text).unwrap();
        // 第 5 页：图表和它的工作簿只有它用；不在自定义放映里。
        let slide = doc
            .descendants()
            .filter(|n| n.has_tag_name((P, "sldId")))
            .nth(4)
            .unwrap();
        let rid = slide.attribute((R, "id")).unwrap().to_owned();
        let number = slide.attribute("id").unwrap().to_owned();
        let in_section = doc
            .descendants()
            .filter(|n| n.tag_name().name() == "sldId" && n.tag_name().namespace() != Some(P))
            .find(|n| n.attribute("id") == Some(number.as_str()))
            .unwrap();
        let gone = [slide, in_section].map(|n| (n.range(), String::new()));
        s.patch(&main, 0, gone);
        let mut rels = s.package.rels(&main).unwrap();
        rels.retain(|r| r.id != rid);
        s.package.set_rels(&main, rels);
        s.pages.remove(4);
        let made = s.finish().unwrap();
        assert_eq!(made.pages_total, 11);
        let (before, after) = (names(&report), names(&made.bytes));
        let gone: Vec<_> = before.iter().filter(|n| !after.contains(n)).collect();
        assert!(gone.iter().any(|n| n.ends_with("slide5.xml")), "{gone:?}");
        assert!(gone.iter().any(|n| n.contains("chart")), "{gone:?}");
        assert!(gone.iter().any(|n| n.ends_with(".xlsx")), "{gone:?}");
        assert!(!gone.iter().any(|n| n.contains("slideLayout")), "{gone:?}");
        let kept: Vec<_> = before.iter().filter(|n| after.contains(n)).collect();
        assert_eq!(kept, after.iter().collect::<Vec<_>>());
    }

    /// 换版式要的几样：改页的版式关系、改 `p:ph`、把元素挪到最后，同一批里还改着它的字。
    #[test]
    fn a_page_can_change_layout_and_text_at_once() {
        let report = samples::report();
        let mut s = open(&report);
        let source = s.source.clone();
        let deck = source.deck();
        let page = &deck.pages[3];
        let other = &deck.pages[10];
        let layout = s.package.actual(&deck.page_layout(other).unwrap().part);
        let mut rels = s.package.rels(&page.part).unwrap();
        for r in rels.iter_mut().filter(|r| r.kind() == "slideLayout") {
            *r = Rel::to(&page.part, r.id.clone(), r.ty.clone(), &layout);
        }
        s.package.set_rels(&page.part, rels);
        let text = s.text(&page.part).unwrap();
        let doc = parse(&text).unwrap();
        let title = node(&doc, &ElementId(vec![2])).unwrap();
        let body = node(&doc, &ElementId(vec![3])).unwrap();
        let ph = body.descendants().find(|n| n.has_tag_name((P, "ph")));
        s.patch(
            &page.part,
            0,
            super::super::patch::set_attr(&text, ph.unwrap(), "idx", Some("2")),
        );
        s.move_node(&page.part, 0, title.range(), body.range().end);
        s.touch(3, Touch::Page);
        // 第二条改的字在挪走的那一截里。
        let words = title
            .descendants()
            .find(|n| n.has_tag_name((A, "t")))
            .unwrap();
        let inner = words.first_child().unwrap().range();
        s.patch(&page.part, 1, [(inner, "新标题".to_owned())]);
        let want = other.layout;
        s.check(Box::new(move |new, place| {
            let page = &new.pages[place(3).unwrap()];
            let order: Vec<_> = page.elements.iter().map(|e| e.id.to_string()).collect();
            (page.layout == want
                && order == ["3", "2"]
                && page.title().as_deref() == Some("新标题"))
            .then_some(())
            .ok_or_else(|| "没换成".into())
        }));
        let made = s.finish().unwrap();
        assert!(verify::package(&made.bytes).unwrap().is_empty());
    }

    #[test]
    fn what_was_not_announced_is_caught() {
        let report = samples::report();
        let sneak = |announce: Option<Touch>| {
            let mut s = open(&report);
            let part = s.source.deck().pages[3].part.clone();
            let text = s.text(&part).unwrap();
            let at = text.find("潮滩过程").unwrap();
            s.patch(&part, 0, [(at..at + 3, "海".to_owned())]);
            if let Some(touch) = announce {
                s.touch(3, touch);
            }
            s.finish()
        };
        let e = sneak(None).unwrap_err();
        assert_eq!(e.kind, "verify_failed");
        assert!(
            e.to_string()
                .contains("原来的第 4 页没点到的地方变了（[2]）"),
            "{e}"
        );
        assert!(sneak(Some(Touch::Element(ElementId(vec![3])))).is_err());
        sneak(Some(Touch::Element(ElementId(vec![2])))).unwrap();
        // 打在同一处的两条补丁。
        let mut s = open(&report);
        let part = s.source.deck().pages[3].part.clone();
        s.text(&part).unwrap();
        s.patch(&part, 0, [(10..20, String::new())]);
        s.patch(&part, 2, [(15..16, String::new())]);
        let e = s.finish().unwrap_err().to_string();
        assert!(e.contains("第 1 条和第 3 条在第 4 页改的是同一处"), "{e}");
    }

    #[test]
    fn new_ids_follow_the_largest() {
        let mut s = open(&samples::groups());
        // 组合里的也算，不补空号。
        assert_eq!([s.next_id(1).unwrap(), s.next_id(1).unwrap()], [9, 10]);
        assert_eq!(s.seed(1).guid(), s.seed(1).guid());
        assert_ne!(s.seed(1).guid(), s.seed(2).guid());
        assert!(!clash(
            &(3..3, " a=\"1\"".into()),
            &(3..3, " b=\"1\"".into())
        ));
        assert!(clash(
            &(3..3, " a=\"1\"".into()),
            &(3..3, " a=\"2\"".into())
        ));
    }
}
