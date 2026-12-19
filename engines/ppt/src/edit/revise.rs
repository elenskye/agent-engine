//! `ppt_edit`：查参数，把每一条改动认到具体的框，再交给 [`retext`]、[`pages`]、[`Session`]。
use super::{
    EditItem, Edited, Problems, Reason, Refused, SlotText, expect, kept, pages,
    retext::{Ask, Hit, Style, Want, retext},
    session::{Origin, Session, Touch, find, parse, text_node},
};
use crate::{
    Limits,
    model::{Deck, Element, ElementId, Kind, Page, SlotKind, TextBody},
    read::render::{self, cell_address},
    template::clip,
};
use engine_core::Cancel;
use serde::Deserialize;

/// 一次最多几条。
const MAX_EDITS: usize = 200;
/// 说明里前后的字最多列多少。
const SHOWN: usize = 120;

/// 一批改动，字段同清单 `ppt_edit`。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditSpec {
    pub edits: Vec<Edit>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub action: Action,
    pub page: Option<usize>,
    pub to: Option<usize>,
    pub layout: Option<String>,
    pub fill: Option<Vec<SlotText>>,
    pub id: Option<String>,
    pub para: Option<usize>,
    pub cell: Option<String>,
    pub expect: Option<String>,
    pub text: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    AddPage,
    DeletePage,
    MovePage,
    CopyPage,
    SetLayout,
    HidePage,
    ShowPage,
    SetText,
    ReplaceText,
    SetNotes,
}
impl Action {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::AddPage => "add_page",
            Self::DeletePage => "delete_page",
            Self::MovePage => "move_page",
            Self::CopyPage => "copy_page",
            Self::SetLayout => "set_layout",
            Self::HidePage => "hide_page",
            Self::ShowPage => "show_page",
            Self::SetText => "set_text",
            Self::ReplaceText => "replace_text",
            Self::SetNotes => "set_notes",
        }
    }
    fn on_text(self) -> bool {
        matches!(self, Self::SetText | Self::ReplaceText | Self::SetNotes)
    }
    /// 必须有的、可以有的字段（`docs/design.md` §11），和写错时的提示。
    fn fields(
        self,
    ) -> (
        &'static [&'static str],
        &'static [&'static str],
        &'static str,
    ) {
        match self {
            Self::AddPage => (
                &["layout"],
                &["to", "fill"],
                "加页用 to 写放到第几页后面，不用 page",
            ),
            Self::DeletePage | Self::HidePage | Self::ShowPage => (&["page"], &[], "只要写 page"),
            Self::MovePage => (&["page", "to"], &[], "to 写放到第几页后面，0 是最前面"),
            Self::CopyPage => (&["page"], &["to"], "to 写放到第几页后面，不写放在原页后面"),
            Self::SetLayout => (&["page", "layout"], &["fill"], "字用 fill 按占位符写"),
            Self::SetText => (
                &["page", "id", "expect", "text"],
                &["para", "cell"],
                "先 ppt_read 那一页，照抄编号和开头的字",
            ),
            Self::ReplaceText => (
                &["expect", "text"],
                &["page", "id"],
                "expect 写要换掉的原话，page、id 缩小范围",
            ),
            Self::SetNotes => (
                &["page", "text"],
                &["expect"],
                "备注只要写 page 和 text，原来有备注的加上 expect",
            ),
        }
    }
}

impl Edit {
    fn given(&self) -> Vec<&'static str> {
        [
            ("page", self.page.is_some()),
            ("to", self.to.is_some()),
            ("layout", self.layout.is_some()),
            ("fill", self.fill.is_some()),
            ("id", self.id.is_some()),
            ("para", self.para.is_some()),
            ("cell", self.cell.is_some()),
            ("expect", self.expect.is_some()),
            ("text", self.text.is_some()),
        ]
        .into_iter()
        .filter(|(_, given)| *given)
        .map(|(name, _)| name)
        .collect()
    }

    /// 参数合不合这个动作；不看文件。
    fn check(&self) -> Result<(), String> {
        let (must, may, hint) = self.action.fields();
        let name = self.action.name();
        let given = self.given();
        if let Some(lack) = must.iter().find(|f| !given.contains(f)) {
            return Err(format!("{name} 缺 {lack}：{hint}。"));
        }
        let extra = given.iter().find(|f| !must.contains(f) && !may.contains(f));
        if let Some(extra) = extra {
            return Err(format!("{name} 不收 {extra}：{hint}。"));
        }
        if self.action == Action::ReplaceText {
            let (old, new) = (self.old(), self.new_text());
            if old.is_empty() {
                return Err("expect 要写要换掉的原话，不能空着。".into());
            }
            if [old, new].iter().any(|s| s.contains(['\n', '\r', '\u{b}'])) {
                return Err(
                    "replace_text 一次只在一行里换，expect 和 text 都不能有换行；要分段用 set_text。"
                        .into(),
                );
            }
            if old == new {
                return Err("expect 和 text 一样，没有要换的。".into());
            }
            if self.id.is_some() && self.page.is_none() {
                return Err("写了 id 就要写 page：编号只在一页里有效。".into());
            }
        }
        Ok(())
    }
    fn old(&self) -> &str {
        self.expect.as_deref().unwrap_or_default()
    }
    fn new_text(&self) -> &str {
        self.text.as_deref().unwrap_or_default()
    }
}

/// 一处要换字的地方，和要换它的几条。
struct Target<'s> {
    page: usize,
    spot: Touch,
    asks: Vec<(usize, Ask<'s>)>,
}

/// 改一份 .pptx；有一条做不了就整批不改。
pub fn edit(
    bytes: &[u8],
    spec: &EditSpec,
    limits: Limits,
    cancel: &Cancel,
) -> Result<Edited, Refused> {
    let count = spec.edits.len();
    if count == 0 || count > MAX_EDITS {
        return Err(Refused::one(
            "bad_args",
            format!("edits 要有 1 到 {MAX_EDITS} 条，现在 {count} 条。"),
        ));
    }
    let mut bad = Problems::default();
    for (i, edit) in spec.edits.iter().enumerate() {
        if let Err(why) = edit.check() {
            bad.add("bad_args", format!("第 {} 条：{why}", i + 1));
        }
    }
    bad.finish()?;

    let mut s = Session::open(bytes, limits, cancel)?;
    let all = || spec.edits.iter().enumerate();
    let on_pages: Vec<_> = all().filter(|(_, e)| !e.action.on_text()).collect();
    if !on_pages.is_empty() {
        pages::apply(&mut s, &on_pages);
    }
    let mut targets: Vec<Target<'_>> = Vec::new();
    // 有了结果的（换成了，或报过为什么不行）；`replace_text` 到最后还没有的，就是一处都没找到。
    let mut told = vec![false; count];
    for (i, edit) in all() {
        let gone = all().find(|(_, e)| e.action == Action::DeletePage && e.page == edit.page);
        if let Some((other, _)) = gone.filter(|_| edit.action.on_text()) {
            let (other, page) = (other + 1, edit.page.unwrap_or_default());
            let why = format!("和第 {other} 条打架：第 {page} 页又要删又要改，只留一条。");
            s.refuse(i, Reason::new("refused", why));
            told[i] = true;
            continue;
        }
        let done = match edit.action {
            Action::SetText => set_text(&s, i, edit, &mut targets),
            Action::ReplaceText => replace_text(&mut s, i, edit, &mut targets),
            Action::SetNotes => set_notes(&mut s, i, edit, &mut targets),
            _ => Ok(()),
        };
        if let Err(why) = done {
            s.refuse(i, why);
            told[i] = true;
        }
    }
    for target in &targets {
        cancel.check()?;
        retext_one(&mut s, target, &mut told);
    }
    for (i, edit) in all() {
        if edit.action == Action::ReplaceText && !told[i] {
            let place = match (edit.page, &edit.id) {
                (Some(page), Some(id)) => format!("第 {page} 页 [{id}] 里"),
                (Some(page), None) => format!("第 {page} 页"),
                _ => "全稿".into(),
            };
            let why = format!(
                "{place}没有原话「{}」。大小写、标点、空格要和文件里一样，先用 ppt_find 找到原文再照抄。",
                clip(edit.old(), SHOWN)
            );
            s.refuse(i, Reason::new("mismatch", why));
        }
    }
    s.finish()
}

fn add<'s>(targets: &mut Vec<Target<'s>>, page: usize, spot: Touch, edit: usize, ask: Ask<'s>) {
    let found = targets
        .iter_mut()
        .find(|t| t.page == page && t.spot == spot);
    match found {
        Some(target) => target.asks.push((edit, ask)),
        None => targets.push(Target {
            page,
            spot,
            asks: vec![(edit, ask)],
        }),
    }
}

fn set_text<'s>(
    s: &Session,
    i: usize,
    edit: &'s Edit,
    targets: &mut Vec<Target<'s>>,
) -> Result<(), Reason> {
    let page = s.page(edit.page.unwrap_or_default())?;
    let id = element_id(edit.id.as_deref().unwrap_or_default())?;
    let deck = s.source.deck();
    let element = find(deck, page, &id)?;
    let at = format!("第 {} 页 [{id}]", page + 1);
    let cell = match (&element.kind, &edit.cell) {
        (Kind::Table(_), None) => {
            let why = format!("{at} 是表格：写 cell 说换哪一格，如 B2；增减行列用 ppt_object。");
            return Err(Reason::new("bad_args", why));
        }
        (Kind::Table(table), Some(cell)) => Some(cell_at(table, cell, &at)?),
        (_, Some(_)) => {
            let why = format!("{at} 不是表格，不要写 cell。");
            return Err(Reason::new("bad_args", why));
        }
        _ => None,
    };
    let spot = Touch::Text { id, cell };
    let body = kept::body(&deck.pages[page], &spot);
    let body = body.ok_or_else(|| Reason::new("refused", format!("{at} {}", no_text(element))))?;
    let ask = match edit.para {
        None => {
            agree(&at, edit.old(), body)?;
            Ask::All(edit.new_text())
        }
        Some(n) => {
            let count = body.paras.len();
            let Some(para) = n.checked_sub(1).and_then(|n| body.paras.get(n)) else {
                let why = format!("{at} 没有第 {n} 段，一共 {count} 段（段里手动换的行不另算）。");
                return Err(Reason::new("mismatch", why));
            };
            let one = TextBody {
                paras: vec![para.clone()],
                ..body.clone()
            };
            agree(&format!("{at} 第 {n} 段"), edit.old(), &one)?;
            Ask::Para(n - 1, edit.new_text())
        }
    };
    add(targets, page, spot, i, ask);
    Ok(())
}

fn agree(at: &str, given: &str, body: &TextBody) -> Result<(), Reason> {
    if expect::agrees(given, None, Some(body)) {
        return Ok(());
    }
    let now = clip(&render::body(body), SHOWN);
    let now = if now.is_empty() {
        "现在没有字".into()
    } else {
        format!("现在是「{now}」")
    };
    let given = if given.trim().is_empty() {
        "expect 是空的".into()
    } else {
        format!("和 expect「{}」对不上", clip(given, SHOWN))
    };
    Err(Reason::new("mismatch", format!("{at} {now}，{given}。")))
}

fn element_id(id: &str) -> Result<ElementId, Reason> {
    id.trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse()
        .map_err(|_| {
            let why = format!("id「{id}」不是元素编号：照 ppt_read 写，如 3、6/4。");
            Reason::new("bad_args", why)
        })
}

fn cell_at(table: &crate::model::Table, cell: &str, at: &str) -> Result<(usize, usize), Reason> {
    let cell = cell.trim().to_ascii_uppercase();
    let found = table.rows.iter().enumerate().find_map(|(r, row)| {
        let cols = 0..row.cells.len();
        cols.map(|c| (r, c))
            .find(|&(r, c)| cell_address(r + 1, c) == cell)
    });
    let Some((row, col)) = found else {
        let last = cell_address(table.rows.len(), table.columns.len().saturating_sub(1));
        let why = format!("{at} 没有格子 {cell}，这张表是 A1 到 {last}。");
        return Err(Reason::new("mismatch", why));
    };
    if table.rows[row].cells[col].covered {
        // 盖住它的是左上方离得最近、跨得到这里的那一格。
        let owner = (0..=row)
            .rev()
            .flat_map(|r| (0..=col).rev().map(move |c| (r, c)))
            .find(|&(r, c)| {
                let cell = &table.rows[r].cells[c];
                !cell.covered
                    && r + cell.row_span as usize > row
                    && c + cell.col_span as usize > col
            });
        let owner = owner.map_or(String::new(), |(r, c)| {
            format!("，字在 {}", cell_address(r + 1, c))
        });
        let why = format!("{at} 的 {cell} 被合并的格子盖住了{owner}。");
        return Err(Reason::new("refused", why));
    }
    Ok((row, col))
}

/// 没有字的元素，该用哪件工具。
fn no_text(e: &Element) -> &'static str {
    match e.kind {
        Kind::Group(_) => "是组合，没有自己的字：写里面那个元素的编号，如 6/4。",
        Kind::Picture(_) => "是图片，没有字：换图、改替代文字用 ppt_object。",
        Kind::Chart(_) => "是图表：改标题、数据用 ppt_chart。",
        Kind::Connector { .. } => "是连接线，没有字：旁边另加文本框用 ppt_object。",
        Kind::SmartArt(_) => "是 SmartArt，引擎只保留、不改，请用户在 PowerPoint 里改。",
        Kind::TextBox | Kind::Shape { .. } => {
            "没有写字的地方：用 ppt_object 换成带字的形状，或请用户在 PowerPoint 里加。"
        }
        _ => "不是写字的元素，引擎只保留、不改，请用户在 PowerPoint 里改。",
    }
}

fn replace_text<'s>(
    s: &mut Session,
    i: usize,
    edit: &'s Edit,
    targets: &mut Vec<Target<'s>>,
) -> Result<(), Reason> {
    let source = s.source.clone();
    let deck = source.deck();
    let only = edit.page.map(|n| s.page(n)).transpose()?;
    let inside = edit.id.as_deref().map(element_id).transpose()?;
    if let (Some(page), Some(id)) = (only, &inside) {
        find(deck, page, id)?;
    }
    let (find_text, with) = (edit.old(), edit.new_text());
    let has = |body: &TextBody| body.paras.iter().any(|p| p.plain().contains(find_text));
    let mut elsewhere = Vec::new();
    for (n, page) in deck.pages.iter().enumerate() {
        // 这一批里删掉的页不用换。
        if only.is_some_and(|o| o != n) || !s.pages.contains(&Origin::Kept(n)) {
            continue;
        }
        for e in page.walk() {
            if inside.as_ref().is_some_and(|id| !e.id.0.starts_with(&id.0)) {
                continue;
            }
            let spots: Vec<Touch> = spots(e)
                .filter(|(_, body)| has(body))
                .map(|(spot, _)| spot)
                .collect();
            if spots.is_empty() || e.alternate {
                if !spots.is_empty() || other_text(e, find_text) {
                    elsewhere.push(format!("第 {} 页 [{}]", n + 1, e.id));
                }
                continue;
            }
            find(deck, n, &e.id)?;
            for spot in spots {
                let ask = Ask::Phrase {
                    find: find_text,
                    with,
                };
                add(targets, n, spot, i, ask);
            }
        }
        if inside.is_none() && page.notes.as_ref().is_some_and(|notes| has(&notes.text)) {
            let ask = Ask::Phrase {
                find: find_text,
                with,
            };
            add(targets, n, Touch::Notes, i, ask);
        }
        if inside.is_none() && commented(page, find_text) {
            elsewhere.push(format!("第 {} 页的批注", n + 1));
        }
    }
    if only.is_none() {
        elsewhere.extend(in_layouts(deck, find_text));
    }
    if !elsewhere.is_empty() {
        let more = elsewhere.len().saturating_sub(10);
        elsewhere.truncate(10);
        let more = if more > 0 {
            format!("，另有 {more} 处")
        } else {
            String::new()
        };
        s.warnings.push(format!(
            "「{}」在这些地方也有，replace_text 换不到：{}{more}。",
            clip(find_text, 30),
            elsewhere.join("、")
        ));
    }
    Ok(())
}

/// 一个元素里写字的地方；被盖住的格子看不见，不算。
fn spots(e: &Element) -> impl Iterator<Item = (Touch, &TextBody)> {
    let own = e.text.iter().map(|body| {
        let spot = Touch::Text {
            id: e.id.clone(),
            cell: None,
        };
        (spot, body)
    });
    let rows = match &e.kind {
        Kind::Table(table) => table.rows.as_slice(),
        _ => &[],
    };
    let cells = rows.iter().enumerate().flat_map(move |(r, row)| {
        let cells = row.cells.iter().enumerate().filter(|(_, c)| !c.covered);
        cells.map(move |(c, cell)| {
            let spot = Touch::Text {
                id: e.id.clone(),
                cell: Some((r, c)),
            };
            (spot, &cell.text)
        })
    });
    own.chain(cells)
}

/// 图表、SmartArt 里的字：有，但不归这里换。
fn other_text(e: &Element, find: &str) -> bool {
    let has = |s: &String| s.contains(find);
    match &e.kind {
        Kind::SmartArt(nodes) => nodes.iter().any(has),
        Kind::Chart(chart) => {
            chart.title.iter().any(has)
                || chart.categories.iter().any(has)
                || chart.series.iter().any(|s| has(&s.name))
        }
        _ => false,
    }
}

fn commented(page: &Page, find: &str) -> bool {
    let mut comments = page.comments.iter();
    comments.any(|c| c.text.contains(find) || c.replies.iter().any(|r| r.text.contains(find)))
}

fn in_layouts(deck: &Deck, find: &str) -> Vec<String> {
    // 空着的占位符上的提示语页上看不见，只算真的画出来的字。
    let has = |elements: &[Element]| {
        elements
            .iter()
            .any(|e| e.slot.is_none() && e.text.as_ref().is_some_and(|t| t.plain().contains(find)))
    };
    let mut out = Vec::new();
    for master in &deck.masters {
        if has(&master.elements) {
            out.push(format!("母版 {}", master.reference));
        }
        let layouts = master.layouts.iter().filter(|l| has(&l.elements));
        out.extend(layouts.map(|l| format!("版式「{}」", l.name)));
    }
    out
}

fn set_notes<'s>(
    s: &mut Session,
    i: usize,
    edit: &'s Edit,
    targets: &mut Vec<Target<'s>>,
) -> Result<(), Reason> {
    let page = s.page(edit.page.unwrap_or_default())?;
    let source = s.source.clone();
    let at = format!("第 {} 页的备注", page + 1);
    let notes = source.deck().pages[page].notes.as_ref();
    let empty = notes.is_none_or(|n| n.text.paras.iter().all(|p| p.plain().trim().is_empty()));
    let Some(notes) = notes.filter(|_| !empty) else {
        if edit
            .expect
            .as_ref()
            .is_some_and(|e| !expect::agrees(e, None, None))
        {
            let why = format!("{at}是空的，和 expect 对不上。");
            return Err(Reason::new("mismatch", why));
        }
        if notes.is_some() {
            add(targets, page, Touch::Notes, i, Ask::All(edit.new_text()));
            return Ok(());
        }
        if let Some(other) = s
            .items
            .iter()
            .find(|x| x.page == page + 1 && x.id.is_none() && x.says.is_empty())
        {
            let why = format!(
                "和第 {} 条写的是同一页的备注，请合成一条。",
                other.index + 1
            );
            return Err(Reason::new("refused", why));
        }
        if !edit.new_text().trim().is_empty() {
            s.add_notes(i, page, edit.new_text())?;
        }
        s.items.push(EditItem {
            index: i,
            page: page + 1,
            id: None,
            cell: None,
            before: String::new(),
            after: clip(edit.new_text().trim(), SHOWN),
            status: "ok",
            says: String::new(),
        });
        return Ok(());
    };
    let Some(expect) = &edit.expect else {
        let why = format!("第 {} 页已经有备注：把开头抄进 expect。", page + 1);
        return Err(Reason::new("bad_args", why));
    };
    agree(&at, expect, &notes.text)?;
    add(targets, page, Touch::Notes, i, Ask::All(edit.new_text()));
    Ok(())
}

/// 一个框上的几条一起换。
fn retext_one(s: &mut Session, target: &Target<'_>, told: &mut [bool]) {
    let count = s.items.len();
    match change(s, target) {
        Ok(()) => {
            for item in &s.items[count..] {
                told[item.index] = true;
            }
        }
        Err(list) => {
            for (edit, why) in list {
                s.refuse(edit, why);
            }
            // 一条里一处不行，别的框里找没找到就不用再说了。
            target.asks.iter().for_each(|(i, _)| told[*i] = true);
        }
    }
}

fn change(s: &mut Session, target: &Target<'_>) -> Result<(), Vec<(usize, Reason)>> {
    let source = s.source.clone();
    let page = &source.deck().pages[target.page];
    let first = target.asks[0].0;
    let (id, cell) = match &target.spot {
        Touch::Text { id, cell } => (Some(id), cell.map(|(row, col)| cell_address(row + 1, col))),
        _ => (None, None),
    };
    let at = match (id, &cell) {
        (Some(id), Some(cell)) => format!("第 {} 页 [{id}] {cell}", page.number),
        (Some(id), None) => format!("第 {} 页 [{id}]", page.number),
        _ => format!("第 {} 页的备注", page.number),
    };
    if let Some((a, b)) = quarrel(&target.asks) {
        let why = format!("和第 {} 条改的是同一处（{at}），请合成一条。", a + 1);
        return Err(vec![(b, Reason::new("refused", why))]);
    }
    let fail = |why: Reason| vec![(first, why)];
    if let Some(id) = id {
        s.anchors_hold(target.page, id).map_err(fail)?;
    }
    let body = kept::body(page, &target.spot)
        .ok_or_else(|| fail(Reason::new("refused", format!("{at} 没有字。"))))?;
    let style = Style {
        cell: cell.is_some(),
        levels: cell.is_none() && !id.and_then(|id| page.find(id)).is_some_and(is_title),
        indent: id.map_or(0, |id| 2 * (id.0.len() - 1)),
    };
    let part = match &target.spot {
        Touch::Notes => page.notes.as_ref().map_or(&page.part, |n| &n.part),
        _ => &page.part,
    };
    let located = |why: Reason| fail(Reason::new(why.kind, format!("{at}：{}", why.detail)));
    let text = s.text(part).map_err(located)?;
    let doc = parse(&text).map_err(located)?;
    let node = text_node(&doc, &target.spot).map_err(located)?;
    let new = retext(&text, node, body, style, &target.asks).map_err(|list| {
        let list = list.into_iter();
        list.map(|(edit, why)| (edit, Reason::new("refused", format!("{at} {why}。"))))
            .collect::<Vec<_>>()
    })?;
    for (edit, before, after) in described(&target.asks, body, &new.want, &new.hits) {
        s.items.push(EditItem {
            index: edit,
            page: page.number,
            id: id.map(ToString::to_string),
            cell: cell.clone(),
            before,
            after,
            status: "ok",
            says: String::new(),
        });
    }
    for link in &new.lost {
        s.warnings.push(format!("{at} 的链接{link}随着字去掉了。"));
    }
    if new.patches.is_empty() {
        return Ok(());
    }
    s.put_text(first, target.page, target.spot.clone(), new)
        .map_err(fail)
}

fn is_title(e: &Element) -> bool {
    let kind = e.slot.as_ref().map(|s| s.kind);
    matches!(kind, Some(SlotKind::Title | SlotKind::CenterTitle))
}

/// 换整个框的只能有一条；换段的不能是同一段，也不和 `replace_text` 混。
fn quarrel(asks: &[(usize, Ask<'_>)]) -> Option<(usize, usize)> {
    asks.iter().enumerate().find_map(|(n, (b, y))| {
        let clash = |x: &Ask<'_>| match (x, y) {
            (Ask::Phrase { .. }, Ask::Phrase { .. }) => false,
            (Ask::Para(p, _), Ask::Para(q, _)) => p == q,
            _ => true,
        };
        let before = asks[..n].iter().find(|(_, x)| clash(x));
        before.map(|(a, _)| (*a, *b))
    })
}

/// 每一处改动：第几条、前后的字。
fn described(
    asks: &[(usize, Ask<'_>)],
    body: &TextBody,
    want: &[Want],
    hits: &[Hit],
) -> Vec<(usize, String, String)> {
    let mut out: Vec<_> = hits
        .iter()
        .map(|hit| (hit.edit, hit.before.clone(), hit.after.clone()))
        .collect();
    // 字一样，只改了粗体、级别。
    let restyled = want.iter().any(|w| w.same.is_none());
    for (edit, ask) in asks {
        let (before, mut after) = match ask {
            Ask::All(_) => {
                let after: Vec<_> = want.iter().map(|w| w.text.as_str()).collect();
                (body.plain(), after.join("\n"))
            }
            Ask::Para(n, new) => {
                let before = body.paras.get(*n).map(|p| p.plain()).unwrap_or_default();
                (before, (*new).to_owned())
            }
            Ask::Phrase { .. } => continue,
        };
        if restyled && before == after && !after.is_empty() {
            after.push_str("（字一样，改了粗体或级别）");
        }
        let (before, after) = around(&before, &after);
        out.push((*edit, before, after));
    }
    out
}

/// 太长的从不一样的地方前面一点列起。
fn around(before: &str, after: &str) -> (String, String) {
    let same = before
        .chars()
        .zip(after.chars())
        .take_while(|(a, b)| a == b)
        .count();
    let skip = if before.chars().count().max(after.chars().count()) > SHOWN {
        same.saturating_sub(SHOWN / 4)
    } else {
        0
    };
    let cut = |s: &str| {
        let rest: String = s.chars().skip(skip).collect();
        let dots = if skip > 0 { "…" } else { "" };
        format!("{dots}{}", clip(&rest.replace('\u{b}', "\n"), SHOWN))
    };
    (cut(before), cut(after))
}
