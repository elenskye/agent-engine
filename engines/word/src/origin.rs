//! 逐段对照的每一条属于请求里的哪一项（`docs/decisions.md`「写工具共用的规矩」）：写工具交回的 `data.items`
//! 每条带 `op`（那一项的 op；没有 op 的工具用固定的词）和 `index`（那一项在请求数组里的下标，从 0 起，和 Excel 一样），
//! App 的确认卡片据此逐项去勾、从原文件重放。
//!
//! - 每个工具把请求的每一项说成改之前的文档里的几处 [`Place`]，说到它真正动的地方：改的段、删的段（[`Place::Body`]、
//!   [`Place::Existing`]）、加在哪一段后面（[`Place::After`]）、某条脚注批注（[`Place::Group`]）。表格改格子说到格子的段、
//!   加删行说到行，列操作是整张表。位置都按改之前的文档（一批里的几项都按改之前的说，引擎也是这样做的）。
//! - 对照的每一条有它在改之前的文档里的位置（[`Spot`]）：改了、删了的段是它自己；加的段是它夹在哪两段之间
//!   （前面对上的那段到中间删掉的最后一段：删了又加的分不清是谁加的，两边都算）；配成「改了」的段另记它所在没对上的一截，
//!   旁边有项「加在这里」也算点着它（位置配错的「改了」其实是删了又加）。
//! - [`attribute`] 先按组（这条脚注、这条批注、这种页眉；加的回复算它回的那条）对，对不上再按正文的段；点着的项**都**算。
//!   只有一项点着：`op`、`index` 就是它。几项点着同一条（同一段同一处，对照里只有一条，分不开）：`op`、`index` 填其中
//!   第一项，`shared` 列这几项，去勾要一起去。没做的项（结果的 `rejected`）不算。
//! - 谁都没点着的（引擎重算了别处的题注编号、交叉引用这类跟着变的）标 `follow: true`，挂在文档里前一条点名的那条上
//!   （连它的 `shared`；前面没有就挂后一条的）：不能单独勾，跟着那一项走。
//! - 整次一项的工具（新建、排版、改样式、清稿、照模板填、借 Word 更新）每条都是同一项（`index` 0）。

use serde_json::Value;

use crate::focus::place_of;
use crate::read::{Container, HeaderKind, Para, Reading};
use crate::{
    Document,
    preview::{Item, Share},
};

/// 请求里的一项点着改之前的文档的哪里
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// 整份
    All,
    /// 正文第 a–b 段（两头都含；表格、文本框里的段也是正文编号）改了、删了，或在这几段里、紧跟在后面加了段；
    /// 脚注、批注这类按它们在正文里的哪一段
    Body(usize, usize),
    /// 只改、删正文第 a–b 段，不加段（删行）
    Existing(usize, usize),
    /// 表格的一格（第 a–b 段）：改、删这几段；加的段在格子里面（或格子里删掉的段换成了加的）才算；
    /// `grow`：新的字段数比原来多，紧跟在格子后面加的也算
    Cell(usize, usize, bool),
    /// 在第 p 段后面加段（0 是最前面），自己不改 p
    After(usize),
    /// 正文以外的一组里的位置：里面写的段号是那一组自己的（脚注 2 的第 1 段），别的和正文的几种一样
    In(String, Box<Place>),
    /// 对照里的一组（`footnote 3`、`comment 7` 这类，见 `preview::group_of`）
    Group(String),
    /// 在正文第 `at` 段加的批注、脚注尾注（新的一组，组名事先不知道）：认它的字，加的段的字是 `text` 的一行才算
    /// （同一段加了几条，各认各的；认不出的按 [`Place::Body`] 落到那一段上的几项）
    New { at: usize, text: String },
    /// 加的回复：回的那一串（最上面那条批注的组名；引擎把回复挂在最上面那条下）里、字是 `text` 的一行
    Reply { root: String, text: String },
    /// 加在那一串里的回复（认不出字时用）
    Thread(String),
    /// 页眉或页脚的某一种（哪一节不分）
    Header { footer: bool, kind: HeaderKind },
}

/// 请求里的一项
#[derive(Clone, Debug)]
pub(crate) struct Origin {
    pub op: String,
    pub index: usize,
    /// 结果的 `rejected` 里怎么指它（`op`、`edit` 是下标，`word_revise` 是修订编号）；整次一项的不会被拒
    pub key: usize,
    pub places: Vec<Place>,
    /// 这一项只动了看不见的地方（字没变）时，补的那一条的 `note`（「换了图片 3」「加了书签「x」」）；空的用默认的说法
    pub note: String,
}

impl Origin {
    pub fn new(op: impl Into<String>, index: usize, places: Vec<Place>) -> Origin {
        Origin {
            op: op.into(),
            index,
            key: index,
            places,
            note: String::new(),
        }
    }

    /// 整次一项
    pub fn whole(op: &str) -> Vec<Origin> {
        let mut o = Origin::new(op, 0, vec![Place::All]);
        o.key = usize::MAX;
        vec![o]
    }
}

/// 交给 `preview::deliver` 的：拿改之前的文档和读好的整份（新建是 `None`），说出请求的每一项
pub(crate) type Resolve<'a> = Box<dyn FnOnce(Option<(&Document, &Reading)>) -> Vec<Origin> + 'a>;

/// 整次一项的工具用
pub(crate) fn whole(op: &'static str) -> Resolve<'static> {
    Box::new(move |_| Origin::whole(op))
}

/// 对照的一条在改之前的文档里的位置（`preview` 填）
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Spot {
    /// 对照里的组名
    pub group: String,
    /// 正文的段号（正文是它自己的、加的段是它前面那一段；脚注、批注这类是它们在正文里的哪一段），改之前的编号
    pub body: Option<usize>,
    /// 加的段
    pub added: bool,
    /// 加的段：夹在改之前的第 lo 段之后、第 hi 段（中间删掉的最后一段）之前或替掉了其中的段；
    /// 配成「改了」的段：它所在没对上的一截（只给 [`Place::After`] 用）
    pub range: Option<(usize, usize)>,
    /// 在自己那一组里的旧段号（加的段没有）；[`Spot::range`] 在自己那一组里的样子
    pub own: Option<usize>,
    pub own_range: Option<(usize, usize)>,
    /// 批在脚注、尾注里的批注：批在哪一组的第几段
    pub anchor: Option<(String, usize)>,
    /// 加的批注回的是哪一条（组名）
    pub parent: Option<String>,
    /// 加的段的字（去掉头尾空白）
    pub text: String,
    /// 配成「改了」的段只多了、少了批注或脚注尾注的标记（字、样式、公式、修订都没变）
    pub marks: bool,
}

impl Place {
    /// 先按哪一层对：0 点名一组的、认字的；1 一串回复；2 按正文的段、整份
    fn tier(&self) -> u8 {
        match self {
            Place::Group(_)
            | Place::In(..)
            | Place::New { .. }
            | Place::Reply { .. }
            | Place::Header { .. } => 0,
            Place::Thread(_) => 1,
            _ => 2,
        }
    }

    fn hits(&self, s: &Spot) -> bool {
        let at = |a: usize, b: usize| s.body.is_some_and(|p| a <= p && p <= b);
        let meets = |a: usize, b: usize| s.range.is_some_and(|(lo, hi)| lo <= b && a <= hi);
        match self {
            Place::All => true,
            Place::Body(a, b) => {
                if s.added {
                    meets(*a, *b)
                } else {
                    at(*a, *b)
                }
            }
            Place::Existing(a, b) => !s.added && at(*a, *b),
            Place::Cell(a, b, grow) => {
                let (a, b) = (*a, *b);
                if !s.added {
                    return at(a, b);
                }
                s.range.is_some_and(|(lo, hi)| {
                    // 夹在格子的段中间；替掉了格子里删掉的段；字多了，紧跟在格子后面
                    (a <= lo && lo < b)
                        || (lo < hi && lo < b && a <= hi)
                        || (*grow && lo <= b && b <= hi)
                })
            }
            Place::After(p) => s.range.is_some_and(|(lo, hi)| lo <= *p && *p <= hi),
            Place::Group(g) => &s.group == g,
            Place::In(g, place) => {
                if let Place::New { at, text } = &**place {
                    return s.added
                        && s.parent.is_none()
                        && s.anchor.as_ref().is_some_and(|(a, p)| a == g && p == at)
                        && line_of(text, &s.text);
                }
                &s.group == g
                    && place.hits(&Spot {
                        body: s.own,
                        range: s.own_range,
                        ..s.clone()
                    })
            }
            Place::New { at, text } => {
                s.added
                    && s.parent.is_none()
                    && s.group != "body"
                    && s.range.is_some_and(|(lo, hi)| lo <= *at && *at <= hi)
                    && line_of(text, &s.text)
            }
            Place::Reply { root, text } => {
                s.added && s.parent.as_deref() == Some(root.as_str()) && line_of(text, &s.text)
            }
            Place::Thread(root) => s.added && s.parent.as_deref() == Some(root.as_str()),
            Place::Header { footer, kind } => {
                let head = if *footer { "footer " } else { "header " };
                s.group.starts_with(head) && s.group.ends_with(&format!(" {kind:?}"))
            }
        }
    }
}

/// `got`（加的一段的字）正好是 `text` 的一行
fn line_of(text: &str, got: &str) -> bool {
    text.split('\n').any(|l| l.trim() == got)
}

/// 结果的 `rejected` 里没做的项（`op`、`edit` 下标或 `word_revise` 的修订编号）
pub(crate) fn skipped(data: &Value) -> Vec<usize> {
    data["rejected"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|r| {
                    ["op", "edit", "revision"]
                        .iter()
                        .find_map(|k| r[*k].as_u64())
                        .map(|n| n as usize)
                })
                .collect()
        })
        .unwrap_or_default()
}

/// 每条对给请求里的项（见模块说明）；`skip`：没做的项（[`skipped`]）
pub(crate) fn attribute(items: &mut [Item], origins: &[Origin], skip: &[usize]) {
    let live: Vec<&Origin> = origins.iter().filter(|o| !skip.contains(&o.key)).collect();
    let live = if live.is_empty() {
        origins.iter().collect()
    } else {
        live
    };
    let Some(first) = live.first().copied() else {
        return;
    };
    let mut owner: Vec<Vec<usize>> = items
        .iter()
        .map(|it| {
            // 先按组（这条脚注、这条批注、这种页眉、认字的新批注），再按一串回复，最后按正文的段
            let by = |tier: u8| -> Vec<usize> {
                (0..live.len())
                    .filter(|&k| {
                        live[k]
                            .places
                            .iter()
                            .any(|p| p.tier() == tier && p.hits(&it.spot))
                    })
                    .collect()
            };
            (0..3).map(by).find(|f| !f.is_empty()).unwrap_or_default()
        })
        .collect();
    // 只多了、少了几项各自的批注、脚注标记的段（几项的批注、脚注各有自己的条）：不算分不开，跟着第一项
    let mut named: Vec<bool> = owner.iter().map(|o| !o.is_empty()).collect();
    let mut tagged: Vec<bool> = vec![false; items.len()];
    for ((it, o), tag) in items.iter().zip(owner.iter_mut()).zip(tagged.iter_mut()) {
        if it.spot.marks && o.len() > 1 {
            o.truncate(1);
            *tag = true;
        }
    }
    // 跟着变的：挂在前一条点名的那条上，前面没有挂后一条的
    let mut last: Vec<usize> = Vec::new();
    for o in owner.iter_mut() {
        if o.is_empty() {
            o.clone_from(&last);
        } else {
            last.clone_from(o);
        }
    }
    let mut next: Vec<usize> = Vec::new();
    for o in owner.iter_mut().rev() {
        if o.is_empty() {
            o.clone_from(&next);
        } else {
            next.clone_from(o);
        }
    }
    for (k, tag) in tagged.into_iter().enumerate() {
        if tag {
            named[k] = false;
        }
    }
    for ((it, o), named) in items.iter_mut().zip(owner).zip(named) {
        let origin = o.first().map_or(first, |&k| live[k]);
        it.op = origin.op.clone();
        it.index = origin.index;
        it.follow = !named;
        it.shared = if o.len() > 1 {
            o.iter()
                .map(|&k| Share {
                    op: live[k].op.clone(),
                    index: live[k].index,
                })
                .collect()
        } else {
            Vec::new()
        };
    }
}

/// 只动了看不见的地方的项（换图、加删书签、只改链接地址这类，对照里一条都没分到）：补一条 `changed`，段是它点着的
/// 第一段（改之前的），`before` = `after` = 那段的字，`note` 照 [`Origin::note`]；按文档顺序插进去。
/// 没做的项、整次一项的工具、只点着整条脚注批注的项不补
pub(crate) fn unseen(
    items: &mut Vec<Item>,
    origins: &[Origin],
    skip: &[usize],
    old: &Reading,
    new: &Reading,
) {
    use crate::preview::Kind;
    let has = |items: &[Item], o: &Origin| {
        items.iter().any(|it| {
            (it.op == o.op && it.index == o.index)
                || it.shared.iter().any(|s| s.op == o.op && s.index == o.index)
        })
    };
    fn first(place: &Place) -> Option<(&str, usize)> {
        match place {
            Place::Body(a, _) | Place::Existing(a, _) | Place::Cell(a, _, _) => Some(("body", *a)),
            Place::After(p) if *p > 0 => Some(("body", *p)),
            Place::In(g, inner) => first(inner).map(|(_, p)| (g.as_str(), p)),
            _ => None,
        }
    }
    let find = |r: &'_ Reading, group: &str, n: usize| -> Option<Para> {
        everywhere(r)
            .find(|x| x.para == n && !x.copy && crate::preview::group_of(&x.container) == group)
            .cloned()
    };
    for o in origins {
        if skip.contains(&o.key) || o.places.contains(&Place::All) || has(items, o) {
            continue;
        }
        let Some((group, p)) = o.places.iter().find_map(first) else {
            continue;
        };
        let Some(was) = find(old, group, p) else {
            continue;
        };
        // 新文件里的段号：前面加了几段、删了几段
        let mut at = p as i64;
        for it in items.iter().filter(|it| it.spot.group == group) {
            match it.kind {
                Kind::Added => {
                    if it.spot.own_range.is_some_and(|(lo, _)| lo < p) {
                        at += 1;
                    }
                }
                Kind::Deleted => {
                    if it.old_para.is_some_and(|q| q < p) {
                        at -= 1;
                    }
                }
                Kind::Changed => {}
            }
        }
        let now = usize::try_from(at)
            .ok()
            .and_then(|n| find(new, group, n))
            .filter(|n| n.text == was.text);
        let shown = now.as_ref().unwrap_or(&was);
        let text = crate::preview::clip(&was.text, crate::preview::MAX_CHARS);
        let item = Item {
            op: o.op.clone(),
            index: o.index,
            follow: false,
            shared: Vec::new(),
            kind: Kind::Changed,
            para: shown.para,
            old_para: Some(p),
            container: crate::preview::container_of(shown),
            label: shown.label.clone(),
            before: Some(text.clone()),
            after: Some(text),
            note: if o.note.is_empty() {
                "改了看不见的地方，字一样".into()
            } else {
                o.note.clone()
            },
            spot: Spot {
                group: group.into(),
                body: if group == "body" { Some(p) } else { was.at },
                own: Some(p),
                ..Spot::default()
            },
        };
        // 按文档顺序：插在改之前排在它后面的第一条前面；别的组排在正文后面、批注前面
        let after = |it: &Item| match it.kind {
            Kind::Added => it.spot.own_range.is_some_and(|(lo, _)| lo >= p),
            _ => it.old_para.is_some_and(|q| q > p),
        };
        let mine = |it: &Item| it.spot.group == group;
        let pos = items
            .iter()
            .position(|it| mine(it) && after(it))
            .or_else(|| items.iter().rposition(mine).map(|k| k + 1))
            .or_else(|| {
                items.iter().position(|it| {
                    if group == "body" {
                        it.spot.group != "body"
                    } else {
                        it.spot.group.starts_with("comment ")
                    }
                })
            })
            .unwrap_or(items.len());
        items.insert(pos, item);
    }
}

// ---------- 把「X N」说成位置（都按改之前的文档） ----------

/// 正文第 `para` 段
pub(crate) fn para(para: usize) -> Place {
    Place::Body(para, para)
}

/// 每一段：正文、脚注尾注、页眉页脚、批注
fn everywhere(r: &Reading) -> impl Iterator<Item = &Para> {
    r.paras
        .iter()
        .chain(&r.notes)
        .chain(&r.headers)
        .chain(&r.comments)
}

/// 组里的一处；正文就是它自己
fn within(group: &str, place: Place) -> Place {
    if group == "body" {
        place
    } else {
        Place::In(group.to_string(), Box::new(place))
    }
}

/// 写了 `in` 的一处在对照的哪一组；找不到按正文
fn group(doc: &Document, r: &Reading, at: &crate::place::Place, para: usize) -> String {
    let find = || {
        let main = doc.main_part();
        let src = doc.package().get_str(main).ok()?;
        let tree = crate::outline::parse(&src).ok()?;
        let rels = crate::patch::Rels::of(doc, main);
        let f = crate::place::resolve(at, para, r, &tree, main, &rels).ok()?;
        Some(crate::preview::group_of(&f.info.container))
    };
    if at.place == crate::edit::In::Body {
        return "body".into();
    }
    find().unwrap_or_else(|| "body".into())
}

/// 段落在哪个表格的哪一格（正文的写在容器里，别的写在 `cell` 里）
fn cell_of(p: &Para) -> Option<(usize, usize, usize)> {
    match p.container {
        Container::Table { table, row, col } => Some((table, row, col)),
        _ => p.cell.map(|c| (c.table, c.row, c.col)),
    }
}

/// 「表格 N」里满足条件（第几行、第几格）的格子的段：（组，第一段，最后一段）；格子里套的表格夹在中间，也算
fn cells(
    r: &Reading,
    t: usize,
    keep: impl Fn(usize, usize) -> bool,
) -> Option<(String, usize, usize)> {
    let mut out: Option<(String, usize, usize)> = None;
    for p in everywhere(r).filter(|p| !p.copy) {
        let Some((table, row, col)) = cell_of(p) else {
            continue;
        };
        if table != t || !keep(row, col) {
            continue;
        }
        let g = crate::preview::group_of(&p.container);
        out = match out {
            None => Some((g, p.para, p.para)),
            Some((had, a, b)) if had == g => Some((had, a.min(p.para), b.max(p.para))),
            had => had,
        };
    }
    out
}

/// 「表格 N」：整张表的段和它的表题（紧挨在上面的一段；`above`：没有表题也带上上面一段）
pub(crate) fn table(r: &Reading, t: usize, above: bool) -> Vec<Place> {
    let Some((g, a, b)) = cells(r, t, |_, _| true) else {
        return Vec::new();
    };
    let titled = above
        || crate::tools::caption_above(
            everywhere(r).filter(|p| crate::preview::group_of(&p.container) == g),
            a,
        )
        .is_some();
    let a = a - usize::from(titled && a > 1);
    vec![within(&g, Place::Body(a, b))]
}

/// 插在第 `para` 段后面的新表格：`para` 在表格里时放在那张（最外层）表格后面
pub(crate) fn after_para_or_table(r: &Reading, group: &str, para: usize) -> Vec<Place> {
    let in_table = |n: usize| {
        everywhere(r)
            .find(|p| p.para == n && !p.copy && crate::preview::group_of(&p.container) == group)
            .is_some_and(|p| cell_of(p).is_some())
    };
    let mut end = para;
    if in_table(para) {
        while in_table(end + 1) {
            end += 1;
        }
    }
    vec![within(group, Place::After(end))]
}

/// 「批注 N」在改之前的文档里的组和批在正文的哪一段
fn comment_at(r: &Reading, n: usize) -> Option<(i64, Option<Place>)> {
    let head = format!("批注 {n}");
    let p = r.comments.iter().find(|p| p.label == head)?;
    match p.container {
        Container::Comment { id } => {
            let at = match (&p.at, &p.anchor) {
                (Some(at), _) => Some(Place::Existing(*at, *at)),
                (None, Some(a)) => Some(within(
                    &crate::preview::group_of(&a.container),
                    Place::Existing(a.para, a.para),
                )),
                _ => None,
            };
            Some((id, at))
        }
        _ => None,
    }
}

/// 「批注 N」：这条批注（`replies`：连回复它的，删批注连回复一起删；`anchor`：连它批在的正文段，加删回复、删批注
/// 动那一段里的标记）
pub(crate) fn comment(r: &Reading, n: usize, replies: bool, anchor: bool) -> Vec<Place> {
    let Some((id, at)) = comment_at(r, n) else {
        return Vec::new();
    };
    let mut out = vec![Place::Group(format!("comment {id}"))];
    for c in r
        .comments
        .iter()
        .filter(|c| replies && c.reply_to == Some(n))
    {
        if let Container::Comment { id } = c.container {
            out.push(Place::Group(format!("comment {id}")));
        }
    }
    out.extend(at.filter(|_| anchor));
    out
}

/// 回复「批注 N」：加在那一串里、字是 `text` 的回复，和批在的正文段（加了回复的标记）
fn reply(r: &Reading, n: usize, text: &str) -> Vec<Place> {
    // 回复挂在最上面那条下
    let mut top = n;
    for _ in 0..r.comments.len() {
        let head = format!("批注 {top}");
        match r
            .comments
            .iter()
            .find(|p| p.label == head)
            .and_then(|p| p.reply_to)
        {
            Some(up) if up != top => top = up,
            _ => break,
        }
    }
    let mut out = Vec::new();
    for k in [top, n] {
        if let Some((id, _)) = comment_at(r, k) {
            let root = format!("comment {id}");
            out.push(Place::Reply {
                root: root.clone(),
                text: text.to_string(),
            });
            out.push(Place::Thread(root));
        }
    }
    out.extend(comment_at(r, n).and_then(|c| c.1));
    out
}

/// 「脚注 N」「尾注 N」：这一条（`anchor`：连引用它的正文段，删脚注动那一段）
pub(crate) fn note(r: &Reading, endnote: bool, n: usize, anchor: bool) -> Vec<Place> {
    let name = if endnote { "尾注" } else { "脚注" };
    let head = format!("{name} {n}");
    let Some(p) = r
        .notes
        .iter()
        .find(|p| p.label == head || p.label.starts_with(&format!("{head} 第 ")))
    else {
        return Vec::new();
    };
    let group = match p.container {
        Container::Footnote { id } => format!("footnote {id}"),
        Container::Endnote { id } => format!("endnote {id}"),
        _ => return Vec::new(),
    };
    let mut out = vec![Place::Group(group)];
    if let (true, Some(at)) = (anchor, p.at) {
        out.push(Place::Existing(at, at));
    }
    out
}

/// 脚注、尾注按 `w:id`
pub(crate) fn note_id(endnote: bool, id: i64) -> Vec<Place> {
    vec![Place::Group(if endnote {
        format!("endnote {id}")
    } else {
        format!("footnote {id}")
    })]
}

/// 「修订 N」碰到的每一段
pub(crate) fn revision(r: &Reading, n: usize) -> Vec<Place> {
    r.paras
        .iter()
        .chain(&r.notes)
        .chain(&r.headers)
        .filter(|p| !p.copy && p.revisions.contains(&n))
        .map(|p| match p.container {
            Container::Body | Container::Table { .. } | Container::TextBox => para(p.para),
            _ => Place::Group(crate::preview::group_of(&p.container)),
        })
        .collect()
}

/// 在 `group` 的第 `at` 段加一条批注、脚注：那一段，和新的那条（认字）
fn added(group: &str, at: Option<usize>, text: Option<&str>) -> Vec<Place> {
    let Some(at) = at else {
        return Vec::new();
    };
    let new = Place::New {
        at,
        text: text.unwrap_or_default().to_string(),
    };
    vec![within(group, para(at)), within(group, new)]
}

/// 正文段号的几段：`[(from, to)]`
pub(crate) fn ranges(list: &[(usize, usize)]) -> Vec<Place> {
    list.iter().map(|(a, b)| Place::Body(*a, *b)).collect()
}

/// 「公式 N」在哪一段
pub(crate) fn math(doc: &Document, n: usize) -> Vec<Place> {
    crate::math::list(doc)
        .ok()
        .and_then(|l| l.into_iter().find(|f| f.index == n))
        .map(|f| vec![para(f.para)])
        .unwrap_or_default()
}

/// 「图片 N」在哪一段（`caption`：删图连紧跟的图题，照 `images::edit` 认图题：下一段、同一容器、像图题、
/// 里面没有图）
pub(crate) fn image(doc: &Document, r: &Reading, n: usize, caption: bool) -> Vec<Place> {
    let Some(i) = image_info(doc, r, n) else {
        return Vec::new();
    };
    if matches!(i.container, Container::Comment { .. }) {
        return vec![Place::Group(crate::preview::group_of(&i.container))];
    }
    let g = crate::preview::group_of(&i.container);
    let here = |n: usize| {
        everywhere(r).find(|p| p.para == n && crate::preview::group_of(&p.container) == g)
    };
    let cell = |p: &Para| (p.container.clone(), p.cell);
    let next = here(i.para + 1).filter(|p| {
        caption
            && here(i.para).is_some_and(|h| cell(h) == cell(p))
            && crate::images::caption_text(p).is_some()
            && !p.has.iter().any(|h| h == "图片")
    });
    vec![within(
        &g,
        Place::Existing(i.para, i.para + usize::from(next.is_some())),
    )]
}

fn image_info(doc: &Document, r: &Reading, n: usize) -> Option<crate::images::Image> {
    let (list, _) = crate::images::list_with(doc, r).ok()?;
    list.images.into_iter().find(|i| i.index == n)
}

/// 「超链接 N」在哪一段
pub(crate) fn link(doc: &Document, r: &Reading, n: usize) -> Vec<Place> {
    seek(doc, r, |st| st.nth(crate::focus::What::Link, n))
}

/// 书签在哪一段
pub(crate) fn bookmark(doc: &Document, r: &Reading, name: &str) -> Vec<Place> {
    seek(doc, r, |st| st.mark_at(name.trim()).map(|x| x.0))
}

fn seek(
    doc: &Document,
    r: &Reading,
    f: impl Fn(&crate::focus::Stories) -> Option<crate::focus::At>,
) -> Vec<Place> {
    let texts = crate::focus::Texts::of(doc);
    let Some(at) = crate::focus::Stories::with(doc, &texts, r.clone())
        .ok()
        .and_then(|st| f(&st))
    else {
        return Vec::new();
    };
    let g = at
        .spot
        .container
        .as_ref()
        .map_or("body".into(), crate::preview::group_of);
    vec![within(&g, para(at.para))]
}

// ---------- 各写工具：请求的每一项 ----------

/// 有改之前的文档才说得出位置；说不出的项没有位置（它的条都算跟着变的）
fn each<'a, T: 'a>(
    list: &'a [T],
    f: impl Fn(&T, &Document, &Reading) -> (String, Vec<Place>) + 'a,
) -> Resolve<'a> {
    each_noted(list, move |o, doc, r| {
        let (op, places) = f(o, doc, r);
        (op, places, String::new())
    })
}

/// 同 [`each`]，另说这一项只动看不见的地方时怎么写（[`Origin::note`]）
fn each_noted<'a, T: 'a>(
    list: &'a [T],
    f: impl Fn(&T, &Document, &Reading) -> (String, Vec<Place>, String) + 'a,
) -> Resolve<'a> {
    Box::new(move |old| {
        list.iter()
            .enumerate()
            .map(|(k, o)| match old {
                Some((doc, r)) => {
                    let (op, places, note) = f(o, doc, r);
                    let mut origin = Origin::new(op, k, places);
                    origin.note = note;
                    origin
                }
                None => Origin::new(f_name_only(), k, vec![Place::All]),
            })
            .collect()
    })
}

/// 没有改之前的文档（写工具都有，到不了）
fn f_name_only() -> &'static str {
    "op"
}

/// `word_edit`：每处是 `edit`；脚注、尾注里的只动那一条（正文里的引用不变）
pub(crate) fn edits(list: &[crate::edit::Edit]) -> Resolve<'_> {
    use crate::edit::In;
    each(list, |e, _, r| {
        let places = match e.place {
            In::Body => vec![para(e.para)],
            In::Footnote | In::Endnote => {
                let end = e.place == In::Endnote;
                match (e.note, e.id) {
                    (Some(n), _) => note(r, end, n, false),
                    (None, Some(id)) => note_id(end, id),
                    _ => Vec::new(),
                }
            }
            In::Header | In::Footer => vec![Place::Header {
                footer: e.place == In::Footer,
                kind: e.kind.unwrap_or_default(),
            }],
        };
        ("edit".into(), places)
    })
}

/// `word_comment`：加批注是那一段（批注本身算在那一段上）；回复是回的那条（新回复算它回的那条）和批在的段；
/// 标已解决只是那一条；删批注连回复和批在的段
pub(crate) fn comments(list: &[crate::comments::CommentOp]) -> Resolve<'_> {
    use crate::comments::OpKind;
    each(list, |o, doc, r| {
        let places = match o.op {
            OpKind::Add => {
                let g = group(doc, r, &place_of!(o), o.para.unwrap_or(0));
                added(&g, o.para, o.text.as_deref())
            }
            OpKind::Reply => o
                .comment
                .map(|n| reply(r, n, o.text.as_deref().unwrap_or_default()))
                .unwrap_or_default(),
            OpKind::Resolve => o
                .comment
                .map(|n| comment(r, n, false, false))
                .unwrap_or_default(),
            OpKind::Delete => o
                .comment
                .map(|n| comment(r, n, true, true))
                .unwrap_or_default(),
        };
        (o.op.name().into(), places)
    })
}

/// `word_math_edit`
pub(crate) fn maths(list: &[crate::math::edit::MathOp]) -> Resolve<'_> {
    use crate::math::edit::OpKind;
    each(list, |o, doc, _| {
        let places = match o.op {
            OpKind::Insert => o.para.map(para).into_iter().collect(),
            _ => o.index.map(|n| math(doc, n)).unwrap_or_default(),
        };
        (o.op.name().into(), places)
    })
}

/// `word_table`：改格子是那几格的段，加行是加在哪一行后面，删行是那几行，加删列、删整张表是整张表
pub(crate) fn tables(list: &[crate::table_edit::TableOp]) -> Resolve<'_> {
    use crate::table_edit::TableOp;
    each(list, |o, doc, r| {
        let places = match o {
            TableOp::Create { para, .. } => {
                after_para_or_table(r, &group(doc, r, &o.place(), *para), *para)
            }
            TableOp::InsertRows {
                table: t, after, ..
            } => {
                let at = if *after == 0 {
                    cells(r, *t, |_, _| true).map(|(g, a, _)| (g, a - 1))
                } else {
                    cells(r, *t, |row, _| row == *after).map(|(g, _, b)| (g, b))
                };
                at.map(|(g, p)| within(&g, Place::After(p)))
                    .into_iter()
                    .collect()
            }
            TableOp::DeleteRows { table: t, rows, .. } => rows
                .iter()
                .filter_map(|x| cells(r, *t, |row, _| row == *x))
                .map(|(g, a, b)| within(&g, Place::Existing(a, b)))
                .collect(),
            TableOp::SetCells {
                table: t,
                cells: list,
                ..
            } => list
                .iter()
                .filter_map(|c| {
                    let (g, a, b) = cells(r, *t, |row, col| row == c.row && col == c.col)?;
                    let had = everywhere(r)
                        .filter(|p| {
                            !p.copy
                                && cell_of(p) == Some((*t, c.row, c.col))
                                && crate::preview::group_of(&p.container) == g
                        })
                        .count();
                    let grow = c.text.split('\n').count() > had;
                    Some(within(&g, Place::Cell(a, b, grow)))
                })
                .collect(),
            TableOp::InsertColumns { table: t, .. } | TableOp::DeleteColumns { table: t, .. } => {
                table(r, *t, true)
            }
            TableOp::Delete { table: t, .. } => table(r, *t, false),
        };
        (o.name().into(), places)
    })
}

/// `word_image`
pub(crate) fn images(list: &[crate::images::ImageOp]) -> Resolve<'_> {
    use crate::images::OpKind;
    each_noted(list, |o, doc, r| {
        let kind = o.op.unwrap_or(OpKind::Delete);
        let places = match (kind, o.index) {
            (OpKind::Insert, _) => o
                .para
                .map(|p| within(&group(doc, r, &place_of!(o), p), para(p)))
                .into_iter()
                .collect(),
            (OpKind::Replace, Some(n)) => image(doc, r, n, false),
            (OpKind::Delete, Some(n)) => image(doc, r, n, o.with_caption != Some(false)),
            _ => Vec::new(),
        };
        let note = match (kind, o.index) {
            (OpKind::Replace, Some(n)) => format!("换了图片 {n}"),
            (OpKind::Delete, Some(n)) => format!("删了图片 {n}"),
            (OpKind::Insert, _) => "插了图片".into(),
            _ => String::new(),
        };
        (kind.name().into(), places, note)
    })
}

/// `word_note`：加脚注是那一段（新脚注算在那一段上）；改脚注只是那一条；删脚注连引用它的段
pub(crate) fn notes(list: &[crate::notes::NoteOp]) -> Resolve<'_> {
    use crate::notes::{NoteKind, OpKind};
    each(list, |o, _, r| {
        let kind = o.op.unwrap_or(OpKind::Add);
        let end = o.kind == Some(NoteKind::Endnote);
        let places = match kind {
            OpKind::Add => added("body", o.para, o.text.as_deref()),
            OpKind::Edit => o.note.map(|n| note(r, end, n, false)).unwrap_or_default(),
            OpKind::Delete => o.note.map(|n| note(r, end, n, true)).unwrap_or_default(),
        };
        (kind.name().into(), places)
    })
}

/// `word_ref`：补题注是加在表格、图片的上面或下面（照 `refs::plan` 的默认）；别的是那一段
pub(crate) fn refs(list: &[crate::refs::RefOp]) -> Resolve<'_> {
    use crate::refs::{OpKind, Position};
    each_noted(list, |o, doc, r| {
        let kind = o.op.unwrap_or(OpKind::Caption);
        let places = match kind {
            OpKind::Caption => {
                let at = match (o.table, o.image) {
                    (Some(t), _) => cells(r, t, |_, _| true).map(|(g, a, b)| {
                        match o.position.unwrap_or(Position::Above) {
                            Position::Above => (g, a - 1),
                            Position::Below => (g, b),
                        }
                    }),
                    (None, Some(n)) => image_info(doc, r, n).map(|i| {
                        let g = crate::preview::group_of(&i.container);
                        match o.position.unwrap_or(Position::Below) {
                            Position::Below => (g, i.para),
                            Position::Above => (g, i.para - 1),
                        }
                    }),
                    _ => None,
                };
                at.map(|(g, p)| within(&g, Place::After(p)))
                    .into_iter()
                    .collect()
            }
            OpKind::DeleteBookmark => o
                .bookmark
                .as_deref()
                .map(|b| bookmark(doc, r, b))
                .unwrap_or_default(),
            OpKind::EditLink | OpKind::DeleteLink => {
                o.link.map(|n| link(doc, r, n)).unwrap_or_default()
            }
            _ => o
                .para
                .map(|p| within(&group(doc, r, &place_of!(o), p), para(p)))
                .into_iter()
                .collect(),
        };
        let mark = o.bookmark.as_deref().unwrap_or_default();
        let note = match kind {
            OpKind::Bookmark => format!("加了书签「{mark}」"),
            OpKind::DeleteBookmark => format!("去掉了书签「{mark}」"),
            OpKind::EditLink => format!("改了超链接 {}", o.link.unwrap_or_default()),
            OpKind::DeleteLink => format!("去掉了超链接 {}", o.link.unwrap_or_default()),
            OpKind::Link => "加了超链接".into(),
            OpKind::CrossRef => "插了交叉引用".into(),
            OpKind::Caption => "加了题注".into(),
            OpKind::DeleteCaption => "删了题注".into(),
        };
        (kind.name().into(), places, note)
    })
}

/// `word_revise`：`accept`、`reject` 每个编号一项，`all` 一项（`index` 0）
pub(crate) fn revise(ops: &crate::revise::ReviseOps) -> Resolve<'_> {
    Box::new(move |old| {
        let mut out = Vec::new();
        for (op, list) in [("accept", &ops.accept), ("reject", &ops.reject)] {
            for (k, n) in list.iter().enumerate() {
                let places = old.map(|(_, r)| revision(r, *n)).unwrap_or_default();
                let mut o = Origin::new(op, k, places);
                o.key = *n;
                out.push(o);
            }
        }
        if ops.all.is_some() {
            let places = match &ops.paras {
                Some(list) => ranges(list),
                None => vec![Place::All],
            };
            let mut o = Origin::new("all", 0, places);
            o.key = usize::MAX;
            out.push(o);
        }
        out
    })
}
