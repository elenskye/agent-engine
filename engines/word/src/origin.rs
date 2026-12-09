//! 逐段对照的每一条属于请求里的哪一项（1.2.0 第 15 期，`docs/decisions/0019` 的补充）：写工具交回的 `data.items`
//! 每条带 `op`（那一项的 op；没有 op 的工具用固定的词）和 `index`（那一项在请求数组里的下标，从 0 起，和 Excel 一样），
//! App 的确认卡片据此逐项去勾、从原文件重放。
//!
//! - 每个工具把请求的每一项说成改之前的文档里的几处 [`Place`]（正文第几段到第几段、某条脚注、某条批注……），
//!   [`attribute`] 把对照的每一条按它在改之前的文档里的位置（加的段算它前面那一段）对给第一个点着它的项。
//! - 谁都没点着的（引擎重算了别处的题注编号、交叉引用这类跟着变的）标 `follow: true`，挂在文档里前一条点名的那项上
//!   （前面没有就挂后一条的）：不能单独勾，跟着那一项走。
//! - 整次一项的工具（新建、排版、改样式、清稿、照模板填、借 Word 更新）每条都是同一项（`index` 0）。

use crate::read::{Container, HeaderKind, Reading};
use crate::{Document, preview::Item};

/// 请求里的一项点着改之前的文档的哪里
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// 整份
    All,
    /// 正文第 a–b 段（两头都含；表格、文本框里的段也是正文编号）。加的段算它前面那一段；
    /// 脚注、批注这类按它们在正文里的哪一段
    Body(usize, usize),
    /// 对照里的一组（`footnote 3`、`comment 7` 这类，见 `preview::group_of`）
    Group(String),
    /// 页眉或页脚的某一种（哪一节不分）
    Header { footer: bool, kind: HeaderKind },
}

/// 请求里的一项
#[derive(Clone, Debug)]
pub(crate) struct Origin {
    pub op: String,
    pub index: usize,
    pub places: Vec<Place>,
}

impl Origin {
    pub fn new(op: impl Into<String>, index: usize, places: Vec<Place>) -> Origin {
        Origin {
            op: op.into(),
            index,
            places,
        }
    }

    /// 整次一项
    pub fn whole(op: &str) -> Vec<Origin> {
        vec![Origin::new(op, 0, vec![Place::All])]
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
}

impl Place {
    /// 点名一组的（不是按正文段号、也不是整份）
    fn exact(&self) -> bool {
        matches!(self, Place::Group(_) | Place::Header { .. })
    }

    fn hits(&self, s: &Spot) -> bool {
        match self {
            Place::All => true,
            Place::Body(a, b) => s.body.is_some_and(|p| *a <= p && p <= *b),
            Place::Group(g) => &s.group == g,
            Place::Header { footer, kind } => {
                let head = if *footer { "footer " } else { "header " };
                s.group.starts_with(head) && s.group.ends_with(&format!(" {kind:?}"))
            }
        }
    }
}

/// 每条对给请求里的一项（见模块说明）
pub(crate) fn attribute(items: &mut [Item], origins: &[Origin]) {
    let Some(first) = origins.first() else {
        return;
    };
    let mut owner: Vec<Option<usize>> = items
        .iter()
        .map(|it| {
            // 先按组（这条脚注、这条批注、这种页眉）对，对不上再按正文的段
            let by = |exact: bool| {
                origins.iter().position(|o| {
                    o.places
                        .iter()
                        .any(|p| p.exact() == exact && p.hits(&it.spot))
                })
            };
            by(true).or_else(|| by(false))
        })
        .collect();
    let named: Vec<bool> = owner.iter().map(Option::is_some).collect();
    // 跟着变的：挂在前一条点名的那项上，前面没有挂后一条的
    let mut last = None;
    for o in owner.iter_mut() {
        match o {
            Some(k) => last = Some(*k),
            None => *o = last,
        }
    }
    let mut next = None;
    for o in owner.iter_mut().rev() {
        match o {
            Some(k) => next = Some(*k),
            None => *o = next,
        }
    }
    for ((it, o), named) in items.iter_mut().zip(owner).zip(named) {
        let origin = o.map_or(first, |k| &origins[k]);
        it.op = origin.op.clone();
        it.index = origin.index;
        it.follow = !named;
    }
}

// ---------- 把「X N」说成位置（都按改之前的文档） ----------

/// 正文第 `para` 段
pub(crate) fn para(para: usize) -> Place {
    Place::Body(para, para)
}

/// 「表格 N」：整张表的段和它的表题（紧挨在上面的一段；`above`：没有表题也带上上面一段，补表题加在那后面）
pub(crate) fn table(r: &Reading, t: usize, above: bool) -> Vec<Place> {
    let paras: Vec<usize> = r
        .paras
        .iter()
        .filter(|p| matches!(p.container, Container::Table { table, .. } if table == t))
        .map(|p| p.para)
        .collect();
    let titled = r
        .tables
        .iter()
        .find(|x| x.index == t)
        .is_some_and(|x| above || crate::tools::table_caption(r, x).is_some());
    match (paras.iter().min(), paras.iter().max()) {
        (Some(a), Some(b)) => vec![Place::Body(a - usize::from(titled && *a > 1), *b)],
        _ => Vec::new(),
    }
}

/// 插在第 `para` 段后面的新表格：`para` 在表格里时放在那张（最外层）表格后面
pub(crate) fn after_para_or_table(r: &Reading, para: usize) -> Vec<Place> {
    let in_table = |n: usize| {
        r.paras
            .iter()
            .find(|p| p.para == n && !p.copy)
            .is_some_and(|p| matches!(p.container, Container::Table { .. }))
    };
    let mut end = para;
    if in_table(para) {
        while in_table(end + 1) {
            end += 1;
        }
    }
    vec![Place::Body(para, end)]
}

/// 「批注 N」：这条批注和它批在正文的哪一段（`replies`：连回复它的，删批注连回复一起删）
pub(crate) fn comment(r: &Reading, n: usize, replies: bool) -> Vec<Place> {
    let head = format!("批注 {n}");
    let Some(p) = r.comments.iter().find(|p| p.label == head) else {
        return Vec::new();
    };
    let Container::Comment { id } = p.container else {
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
    if let Some(at) = p.at {
        out.push(para(at));
    }
    out
}

/// 「脚注 N」「尾注 N」：这一条和引用它的正文段
pub(crate) fn note(r: &Reading, endnote: bool, n: usize) -> Vec<Place> {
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
    if let Some(at) = p.at {
        out.push(para(at));
    }
    out
}

/// 脚注、尾注按 `w:id`
pub(crate) fn note_id(r: &Reading, endnote: bool, id: i64) -> Vec<Place> {
    let group = if endnote {
        format!("endnote {id}")
    } else {
        format!("footnote {id}")
    };
    let mut out = vec![Place::Group(group.clone())];
    if let Some(at) = r
        .notes
        .iter()
        .find(|p| crate::preview::group_of(&p.container) == group)
        .and_then(|p| p.at)
    {
        out.push(para(at));
    }
    out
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

/// 「图片 N」在哪一段（`below`：再带上后面一段，删图连图题；`above`：再带上前面一段，补在上面的图题）
pub(crate) fn image(doc: &Document, r: &Reading, n: usize, above: bool, below: bool) -> Vec<Place> {
    let Ok((list, _)) = crate::images::list_with(doc, r) else {
        return Vec::new();
    };
    let Some(i) = list.images.iter().find(|i| i.index == n) else {
        return Vec::new();
    };
    match &i.container {
        Container::Body | Container::Table { .. } | Container::TextBox => {
            let a = if above {
                i.para.saturating_sub(1)
            } else {
                i.para
            };
            let b = if below { i.para + 1 } else { i.para };
            vec![Place::Body(a, b)]
        }
        Container::Header { kind, .. } => vec![Place::Header {
            footer: false,
            kind: *kind,
        }],
        Container::Footer { kind, .. } => vec![Place::Header {
            footer: true,
            kind: *kind,
        }],
        c => vec![Place::Group(crate::preview::group_of(c))],
    }
}

/// 「超链接 N」在哪一段
pub(crate) fn link(doc: &Document, n: usize) -> Vec<Place> {
    let Ok(src) = doc.package().get_str(doc.main_part()) else {
        return Vec::new();
    };
    crate::refs::walk::plain(&src)
        .ok()
        .and_then(|w| {
            w.numbered_links()
                .get(n.wrapping_sub(1))
                .map(|l| para(l.para))
        })
        .into_iter()
        .collect()
}

/// 书签在哪几段
pub(crate) fn bookmark(doc: &Document, name: &str) -> Vec<Place> {
    let name = name.trim();
    crate::fields::bookmarks(doc)
        .ok()
        .and_then(|l| {
            l.into_iter()
                .find(|b| b.name.eq_ignore_ascii_case(name))
                .and_then(|b| b.para)
                .map(|p| vec![para(p)])
        })
        .unwrap_or_default()
}

// ---------- 各写工具：请求的每一项 ----------

/// 有改之前的文档才说得出位置；说不出的项没有位置（它的条都算跟着变的）
fn each<'a, T: 'a>(
    list: &'a [T],
    f: impl Fn(&T, &Document, &Reading) -> (String, Vec<Place>) + 'a,
) -> Resolve<'a> {
    Box::new(move |old| {
        list.iter()
            .enumerate()
            .map(|(k, o)| match old {
                Some((doc, r)) => {
                    let (op, places) = f(o, doc, r);
                    Origin::new(op, k, places)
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

/// `word_edit`：每处是 `edit`
pub(crate) fn edits(list: &[crate::edit::Edit]) -> Resolve<'_> {
    use crate::edit::In;
    each(list, |e, _, r| {
        let places = match e.place {
            In::Body => vec![para(e.para)],
            In::Footnote | In::Endnote => {
                let end = e.place == In::Endnote;
                match (e.note, e.id) {
                    (Some(n), _) => note(r, end, n),
                    (None, Some(id)) => note_id(r, end, id),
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

/// `word_comment`
pub(crate) fn comments(list: &[crate::comments::CommentOp]) -> Resolve<'_> {
    use crate::comments::OpKind;
    each(list, |o, _, r| {
        let places = match o.op {
            OpKind::Add => o.para.map(para).into_iter().collect(),
            OpKind::Delete => o.comment.map(|n| comment(r, n, true)).unwrap_or_default(),
            _ => o.comment.map(|n| comment(r, n, false)).unwrap_or_default(),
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

/// `word_table`
pub(crate) fn tables(list: &[crate::table_edit::TableOp]) -> Resolve<'_> {
    use crate::table_edit::TableOp;
    each(list, |o, _, r| {
        let places = match (o, o.table()) {
            (TableOp::Create { para, .. }, _) => after_para_or_table(r, *para),
            (_, Some(t)) => table(r, t, false),
            _ => Vec::new(),
        };
        (o.name().into(), places)
    })
}

/// `word_image`
pub(crate) fn images(list: &[crate::images::ImageOp]) -> Resolve<'_> {
    use crate::images::OpKind;
    each(list, |o, doc, r| {
        let kind = o.op.unwrap_or(OpKind::Delete);
        let places = match (kind, o.index) {
            (OpKind::Insert, _) => o.para.map(para).into_iter().collect(),
            (OpKind::Replace, Some(n)) => image(doc, r, n, false, false),
            (OpKind::Delete, Some(n)) => image(doc, r, n, false, o.with_caption != Some(false)),
            _ => Vec::new(),
        };
        (kind.name().into(), places)
    })
}

/// `word_note`
pub(crate) fn notes(list: &[crate::notes::NoteOp]) -> Resolve<'_> {
    use crate::notes::{NoteKind, OpKind};
    each(list, |o, _, r| {
        let kind = o.op.unwrap_or(OpKind::Add);
        let end = o.kind == Some(NoteKind::Endnote);
        let places = match kind {
            OpKind::Add => o.para.map(para).into_iter().collect(),
            _ => o.note.map(|n| note(r, end, n)).unwrap_or_default(),
        };
        (kind.name().into(), places)
    })
}

/// `word_ref`
pub(crate) fn refs(list: &[crate::refs::RefOp]) -> Resolve<'_> {
    use crate::refs::OpKind;
    each(list, |o, doc, r| {
        let kind = o.op.unwrap_or(OpKind::Caption);
        let places = match kind {
            OpKind::Caption => match (o.table, o.image) {
                (Some(t), _) => table(r, t, true),
                (None, Some(n)) => image(doc, r, n, true, true),
                _ => Vec::new(),
            },
            OpKind::DeleteBookmark => o
                .bookmark
                .as_deref()
                .map(|b| bookmark(doc, b))
                .unwrap_or_default(),
            OpKind::EditLink | OpKind::DeleteLink => {
                o.link.map(|n| link(doc, n)).unwrap_or_default()
            }
            _ => o.para.map(para).into_iter().collect(),
        };
        (kind.name().into(), places)
    })
}

/// `word_revise`：`accept`、`reject` 每个编号一项，`all` 一项（`index` 0）
pub(crate) fn revise(ops: &crate::revise::ReviseOps) -> Resolve<'_> {
    Box::new(move |old| {
        let mut out = Vec::new();
        for (op, list) in [("accept", &ops.accept), ("reject", &ops.reject)] {
            for (k, n) in list.iter().enumerate() {
                let places = old.map(|(_, r)| revision(r, *n)).unwrap_or_default();
                out.push(Origin::new(op, k, places));
            }
        }
        if ops.all.is_some() {
            let places = match &ops.paras {
                Some(list) => ranges(list),
                None => vec![Place::All],
            };
            out.push(Origin::new("all", 0, places));
        }
        out
    })
}
