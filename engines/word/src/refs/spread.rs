//! 一批里有正文以外的（脚注、尾注、页眉页脚、文本框），或者引用、链接指着别的容器里的东西：按容器分开做
//! （`focus::run`）。
//!
//! 引用跨容器时分两步：先在目标那边包好隐藏书签（字和编号都不变，别处的定位照旧），再到引用那边插域。这一批刚加的
//! 书签、题注也能跨容器引用：题注先试加一遍，看它排第几，再定好书签名让两边一起用。引用没插成的，它要的书签也不留。
//!
//! 全部做完、重算域以后再核对一遍（[`prove`]，照新文件从头读）：引用指着的书签在、显示的字等于书签里的字，题注的号等于
//! 照文档先后（脚注排在引用它的地方）自己数的号，链接的书签在。

use std::collections::{BTreeMap, BTreeSet, HashMap};

use engine_core::Cancel;

use super::check;
use super::plan::named;
use super::{Away, CaptionRef, OpKind, RefApplied, RefDone, RefOp, Show, Shown, same_name};
use crate::caption::{self, Seen};
use crate::document::Document;
use crate::edit::In;
use crate::focus::{self, At, Item, Reject, Spot, Stories, Story, Texts, What, place_of};
use crate::notes::NoteKind;
use crate::patch::Refused;
use crate::place::Place;
use crate::{Error, Result, fields, outline};

/// 一处引用、链接指着的东西在哪
enum Goal {
    /// 同一个容器里（或没有）：照原来的做
    Here,
    /// 别的容器里已有的书签
    Mark(Away),
    /// 要先在那个容器里包书签：题注在第几段（脚注是 None）、怎么说它
    Wrap(Spot, Option<usize>, String),
    /// 第几处改动加的书签
    Born(usize, Away),
    /// 第几处改动加的题注
    Fresh(usize, Away),
}

impl Item for RefDone {
    fn op(&mut self) -> Option<&mut usize> {
        Some(&mut self.op)
    }

    fn rename(&mut self, names: &focus::Names) {
        names.text(&mut self.label, false);
    }

    fn moved(&mut self, m: &focus::Moved) {
        if let Some(p) = &mut self.para {
            m.para(p);
        }
    }
}

fn spot_of(st: &Stories, o: &RefOp) -> Result<std::result::Result<Spot, Reject>> {
    match (o.op, o.table, o.image, o.link) {
        (Some(OpKind::Caption), Some(n), ..) => st.numbered(What::Table, n),
        (Some(OpKind::Caption), _, Some(n), _) => st.numbered(What::Image, n),
        (Some(OpKind::EditLink | OpKind::DeleteLink), _, _, Some(n)) => st.numbered(What::Link, n),
        (Some(OpKind::DeleteBookmark), ..) => {
            match st.bookmark(o.bookmark.as_deref().unwrap_or("").trim()) {
                Some(s) => Ok(Ok(s)),
                None => st.spot(&Place::default(), 0),
            }
        }
        _ => st.spot(&place_of!(o), o.para.unwrap_or(0)),
    }
}

/// 同一处：正文里的引用照旧看得到正文部件里的文本框
fn near(from: &Spot, to: &Spot) -> bool {
    same(from, to) || (from.is_main() && to.story == Story::Main)
}

fn same(a: &Spot, b: &Spot) -> bool {
    a.story == b.story && a.boxed == b.boxed
}

/// 找目标：题注、这一批加的题注都只在用到时才列一遍
struct Finder<'s, 'd> {
    st: &'s Stories<'d>,
    ops: &'s [RefOp],
    spots: &'s [std::result::Result<Spot, Reject>],
    marks: Vec<fields::Bookmark>,
    main: Option<Vec<Seen>>,
    other: Option<Vec<(At, Seen)>>,
    fresh: Option<Vec<(usize, String)>>,
    cancel: &'s Cancel,
}

type Got = Result<std::result::Result<Goal, Reject>>;

fn bad(why: impl Into<String>) -> Got {
    Ok(Err(("bad_range", why.into())))
}

impl Finder<'_, '_> {
    fn goal(&mut self, k: usize) -> Got {
        let o = &self.ops[k];
        let Ok(from) = &self.spots[k] else {
            return Ok(Ok(Goal::Here));
        };
        let from = from.clone();
        let show = o.show.unwrap_or_default();
        match o.op {
            Some(OpKind::Link | OpKind::EditLink) => match &o.bookmark {
                Some(b) => self.bookmark(b, &from, None),
                None => Ok(Ok(Goal::Here)),
            },
            Some(OpKind::CrossRef) => {
                let to = o.to.clone().unwrap_or_default();
                if let Some(b) = &to.bookmark {
                    return self.bookmark(b, &from, Some(show));
                }
                if let Some(c) = &to.caption {
                    return self.caption(k, c, &to.place(), &from, show);
                }
                if from.story == Story::Main && from.boxed.is_none() {
                    return Ok(Ok(Goal::Here));
                }
                let main = self.st.spot(&Place::default(), 0)?;
                Ok(main.map(|m| Goal::Wrap(m, None, String::new())))
            }
            _ => Ok(Ok(Goal::Here)),
        }
    }

    fn bookmark(&mut self, name: &str, from: &Spot, show: Option<Show>) -> Got {
        let name = name.trim();
        let target = format!("书签「{name}」");
        let away = |name: &str, text: String| Away {
            name: name.to_string(),
            shown: Shown::Text(text),
            target: target.clone(),
        };
        if let Some(to) = self.st.bookmark(name) {
            if near(from, &to) {
                return Ok(Ok(Goal::Here));
            }
            let Some(m) = self.marks.iter().find(|m| same_name(&m.name, name)) else {
                return Ok(Ok(Goal::Here));
            };
            let mut a = away(&m.name, m.text.clone());
            match show {
                Some(Show::LabelNumber | Show::Text) if m.spans => {
                    return bad(format!("书签「{name}」跨段，引用取不了字：改用 show: page"));
                }
                Some(Show::Number) => match self.number(m.para) {
                    Some(n) => a.shown = Shown::Number(n),
                    None => return bad(format!("书签「{name}」所在段没有自动编号")),
                },
                _ => {}
            }
            return Ok(Ok(Goal::Mark(a)));
        }
        let born = self.ops.iter().position(|o| {
            o.op == Some(OpKind::Bookmark)
                && o.bookmark.as_deref().is_some_and(|b| same_name(b, name))
        });
        let Some(j) = born else {
            return Ok(Ok(Goal::Here));
        };
        let Ok(to) = &self.spots[j] else {
            return bad(format!("书签「{name}」这一次没加成，引用不了"));
        };
        if near(from, to) {
            return Ok(Ok(Goal::Here));
        }
        let o = &self.ops[j];
        let mut a = away(
            o.bookmark.as_deref().unwrap_or(name),
            o.quote.clone().unwrap_or_else(|| "?".into()),
        );
        if show == Some(Show::Number) {
            let para = (to.story == Story::Main).then_some(o.para).flatten();
            match self.number(para) {
                Some(n) => a.shown = Shown::Number(n),
                None => return bad(format!("书签「{name}」所在段没有自动编号")),
            }
        }
        Ok(Ok(Goal::Born(j, a)))
    }

    /// 正文第几段的自动编号
    fn number(&self, para: Option<usize>) -> Option<String> {
        let all = crate::wordcount::numbers(self.st.doc.package()).unwrap_or_default();
        let label = all.get(&para?)?.label.trim();
        Some(label.trim_end_matches(['.', '．', '。']).trim().to_string())
    }

    fn main_captions(&mut self) -> Result<&[Seen]> {
        if self.main.is_none() {
            let paras = &self.st.reading.paras;
            let field = |s: &Seen| paras[s.para - 1].fixed.is_some_and(|f| f.starts_with("域"));
            let all = caption::scan(self.st.doc)?;
            self.main = Some(all.into_iter().filter(|s| !field(s)).collect());
        }
        Ok(self.main.as_deref().unwrap_or_default())
    }

    fn caption(&mut self, k: usize, c: &CaptionRef, at: &Place, from: &Spot, show: Show) -> Got {
        let name = match c {
            CaptionRef::Name(s) => match s.trim().parse() {
                Ok(n) => Err(n),
                Err(_) => Ok(s.trim().to_string()),
            },
            CaptionRef::Para(n) => Err(*n),
        };
        // 说了在哪个容器，或给的是正文的段号
        let inside = if at.place != In::Body || name.is_err() {
            let para = name.as_ref().err().copied().unwrap_or(1);
            match self.st.spot(at, para)? {
                Ok(s) => Some(s),
                Err(r) => return Ok(Err(r)),
            }
        } else {
            None
        };
        if inside.as_ref().is_some_and(Spot::is_main) && from.is_main() {
            return Ok(Ok(Goal::Here));
        }
        let in_main: Vec<Seen> = if inside.as_ref().is_none_or(Spot::is_main) {
            let all = self.main_captions()?;
            match &name {
                Ok(s) => match named(s, all) {
                    Ok(v) => v.into_iter().cloned().collect(),
                    Err(why) => return bad(why),
                },
                Err(n) => all.iter().filter(|x| x.para == *n).cloned().collect(),
            }
        } else {
            Vec::new()
        };
        if from.is_main() && !in_main.is_empty() {
            return Ok(Ok(Goal::Here));
        }
        let mut hits: Vec<(Spot, String, Seen)> = Vec::new();
        if in_main.is_empty() {
            if self.other.is_none() {
                self.other = Some(self.st.captions());
            }
            let all = self.other.as_deref().unwrap_or_default();
            let fits = |at: &At, s: &Seen| {
                inside.as_ref().is_none_or(|i| i.story == at.spot.story)
                    && match &name {
                        Ok(n) => named(n, std::slice::from_ref(s)).is_ok_and(|v| !v.is_empty()),
                        Err(n) => s.para == *n,
                    }
            };
            hits.extend(
                all.iter()
                    .filter(|(at, s)| fits(at, s))
                    .map(|(at, s)| (at.spot.clone(), at.label.clone(), s.clone())),
            );
        } else {
            let main = match self.st.spot(&Place::default(), 0)? {
                Ok(m) => m,
                Err(r) => return Ok(Err(r)),
            };
            hits.extend(
                in_main
                    .into_iter()
                    .map(|s| (main.clone(), format!("第 {} 段", s.para), s)),
            );
        }
        let said = match &name {
            Ok(s) => format!("「{s}」"),
            Err(n) => format!("第 {n} 段的题注"),
        };
        match hits.as_slice() {
            [(spot, label, s)] if same(spot, from) => {
                let _ = label;
                Ok(Ok(Goal::Wrap(spot.clone(), Some(s.para), String::new())))
            }
            [(spot, label, s)] => Ok(Ok(Goal::Wrap(
                spot.clone(),
                Some(s.para),
                format!("「{} {}」（{label}）", s.label, s.number),
            ))),
            [] => match &name {
                Ok(s) => self.fresh(k, s, from, show),
                Err(n) => bad(format!(
                    "{}第 {n} 段不是题注（认的是「表 2」「图 3-1」这类开头的短段）",
                    inside.map_or(String::new(), |i| i.label)
                )),
            },
            many => bad(format!(
                "{said}有 {} 个（{}）：to 里写上在哪个容器（in、note……），caption 写段号",
                many.len(),
                many.iter()
                    .map(|x| x.1.clone())
                    .collect::<Vec<_>>()
                    .join("、")
            )),
        }
    }

    /// 这一批别的容器里加的题注：先试加一遍，看各排第几
    fn fresh(&mut self, k: usize, name: &str, from: &Spot, show: Show) -> Got {
        let adds: Vec<usize> = (0..self.ops.len())
            .filter(|i| self.ops[*i].op == Some(OpKind::Caption))
            .collect();
        let none = || {
            bad(format!(
                "文档里没有「{name}」（word_outline 列着有哪些题注）"
            ))
        };
        let here = |i: &usize| self.spots[*i].as_ref().is_ok_and(Spot::is_main);
        if from.is_main() && adds.iter().all(here) {
            return Ok(Ok(Goal::Here));
        }
        if adds.is_empty() {
            return none();
        }
        if self.fresh.is_none() {
            let list: Vec<RefOp> = adds.iter().map(|i| self.ops[*i].clone()).collect();
            let done = super::apply(self.st.doc, &list, self.cancel)?;
            self.fresh = Some(
                done.changed
                    .into_iter()
                    .filter_map(|c| Some((adds[c.op], c.shown?)))
                    .collect(),
            );
        }
        let Some((label, number)) = caption::recognize(name) else {
            return Ok(Ok(Goal::Here));
        };
        let hits: Vec<(usize, String)> = self
            .fresh
            .iter()
            .flatten()
            .filter(|(_, shown)| {
                caption::recognize(shown).is_some_and(|(l, n)| {
                    n == number && caption::kind_of(&l) == caption::kind_of(&label)
                })
            })
            .cloned()
            .collect();
        let [(j, shown)] = hits.as_slice() else {
            return if hits.is_empty() {
                none()
            } else {
                bad(format!(
                    "这一次加了 {} 个「{name}」，引用哪个说不清",
                    hits.len()
                ))
            };
        };
        if self.spots[*j].as_ref().is_ok_and(|s| same(s, from)) {
            return if *j < k {
                Ok(Ok(Goal::Here))
            } else {
                bad(format!(
                    "「{name}」是这一批加的题注：add_caption 要写在引用它的 add_cross_ref 前面"
                ))
            };
        }
        let upto = shown
            .find(&number)
            .map_or(shown.len(), |i| i + number.len());
        let text = match show {
            Show::Number => number.clone(),
            Show::Text => shown.trim().to_string(),
            _ => shown[..upto].trim().to_string(),
        };
        Ok(Ok(Goal::Fresh(
            *j,
            Away {
                name: String::new(),
                shown: Shown::Text(text),
                target: format!("「{name}」（这一次加的）"),
            },
        )))
    }
}

/// 分在几个容器里就互相看不见的打架
fn clashes(
    ops: &[RefOp],
    spots: &[std::result::Result<Spot, Reject>],
    goals: &[Goal],
) -> Result<()> {
    let fight = |a: usize, b: usize, why: String| {
        Err(Error::BadRange(format!(
            "第 {} 处和第 {} 处打架：{why}，分两次改",
            a.min(b) + 1,
            a.max(b) + 1
        )))
    };
    let low = |o: &RefOp| o.bookmark.as_deref().unwrap_or("").trim().to_lowercase();
    let mut born: HashMap<String, usize> = HashMap::new();
    let mut gone: HashMap<String, usize> = HashMap::new();
    for (k, o) in ops.iter().enumerate() {
        let (list, why) = match o.op {
            Some(OpKind::Bookmark) => (&mut born, "加了同名的书签"),
            Some(OpKind::DeleteBookmark) => (&mut gone, "删同一个书签"),
            _ => continue,
        };
        if let Some(a) = list.insert(low(o), k) {
            return fight(a, k, why.into());
        }
    }
    for (name, k) in &born {
        if let Some(a) = gone.get(name) {
            return fight(*a, *k, "删了书签又加同名的".into());
        }
    }
    for (k, o) in ops.iter().enumerate() {
        let to = match o.op {
            Some(OpKind::CrossRef) => o.to.as_ref().and_then(|t| t.bookmark.as_deref()),
            Some(OpKind::Link | OpKind::EditLink) => o.bookmark.as_deref(),
            _ => None,
        };
        if let Some(b) = to
            && let Some(a) = gone.get(&b.trim().to_lowercase())
        {
            return fight(*a, k, format!("删了书签「{}」又用它", b.trim()));
        }
        if let Goal::Wrap(spot, Some(para), _) = &goals[k]
            && let Some(a) = (0..ops.len()).find(|j| {
                ops[*j].op == Some(OpKind::DeleteCaption)
                    && ops[*j].para == Some(*para)
                    && spots[*j].as_ref().is_ok_and(|s| same(s, spot))
            })
        {
            return fight(a, k, "删了题注又引用它".into());
        }
    }
    Ok(())
}

/// 一个容器里的几处：编号减掉前面的
fn localize(o: &RefOp, base: focus::Base) -> RefOp {
    let mut o = o.clone();
    o.table = o.table.map(|n| n - base.tables);
    o.image = o.image.map(|n| n - base.images);
    o.link = o.link.map(|n| n - base.links);
    o
}

/// 全在正文里、指着的也在正文里：交回 None，照原来的做
pub(super) fn apply(doc: &Document, ops: &[RefOp], cancel: &Cancel) -> Result<Option<RefApplied>> {
    let texts = Texts::of(doc);
    let st = Stories::of(doc, &texts)?;
    let mut spots = Vec::new();
    for o in ops {
        let mut spot = spot_of(&st, o)?;
        if o.op == Some(OpKind::Caption) {
            spot = spot.and_then(Spot::check_caption);
        }
        spots.push(spot);
    }
    let mut lost: BTreeMap<usize, Reject> = BTreeMap::new();
    let mut goals = Vec::new();
    {
        let mut finder = Finder {
            st: &st,
            ops,
            spots: &spots,
            marks: fields::bookmarks(doc)?,
            main: None,
            other: None,
            fresh: None,
            cancel,
        };
        for k in 0..ops.len() {
            goals.push(match finder.goal(k)? {
                Ok(g) => g,
                Err(r) => {
                    lost.insert(k, r);
                    Goal::Here
                }
            });
        }
    }
    for (k, s) in spots.iter().enumerate() {
        if let Err(r) = s {
            lost.insert(k, r.clone());
        }
    }
    if lost.is_empty()
        && spots.iter().flatten().all(Spot::is_main)
        && goals.iter().all(|g| matches!(g, Goal::Here))
    {
        return Ok(None);
    }
    clashes(ops, &spots, &goals)?;
    // 引用没插成的，书签也不留：去掉那几处重来
    for _ in 0..=ops.len() {
        let out = attempt(&st, ops, &spots, &goals, &lost, cancel)?;
        let failed: BTreeSet<usize> = out.rejected.iter().map(|r| r.op).collect();
        let mut again = false;
        for (k, g) in goals.iter().enumerate() {
            if lost.contains_key(&k) {
                continue;
            }
            let on = match g {
                Goal::Born(j, _) | Goal::Fresh(j, _) => Some(*j),
                _ => None,
            };
            if let Some(j) = on.filter(|j| failed.contains(j) || lost.contains_key(j)) {
                let why = format!("它指着的东西要靠第 {} 处来加，那一处没做成", j + 1);
                lost.insert(k, ("bad_range", why));
                again = true;
            } else if matches!(g, Goal::Wrap(..) | Goal::Fresh(..))
                && let Some(r) = out.rejected.iter().find(|r| r.op == k)
            {
                lost.insert(k, (r.kind, r.why.clone()));
                again = true;
            }
        }
        if !again {
            return Ok(Some(out));
        }
    }
    Err(Error::VerifyFailed("引用和它指着的东西配不上".into()))
}

fn attempt(
    st: &Stories,
    ops: &[RefOp],
    spots: &[std::result::Result<Spot, Reject>],
    goals: &[Goal],
    lost: &BTreeMap<usize, Reject>,
    cancel: &Cancel,
) -> Result<RefApplied> {
    let name_of = |k: usize| ops[k].op.unwrap_or(OpKind::DeleteLink).name();
    let live = |k: &usize| !lost.contains_key(k);
    let mut rejected: Vec<Refused> = lost
        .iter()
        .map(|(k, (kind, why))| Refused {
            op: *k,
            what: name_of(*k),
            kind,
            why: why.clone(),
        })
        .collect();
    let mut mine: Vec<RefOp> = ops.to_vec();

    // 目标那边先包书签
    let mut marked: Option<Document> = None;
    let mut early: Vec<String> = Vec::new();
    let mut failed: BTreeSet<usize> = BTreeSet::new();
    let wraps: Vec<(usize, Spot)> = goals
        .iter()
        .enumerate()
        .filter(|(k, _)| live(k))
        .filter_map(|(k, g)| match g {
            Goal::Wrap(s, ..) if !spots[k].as_ref().is_ok_and(|f| same(f, s)) => {
                Some((k, s.clone()))
            }
            _ => None,
        })
        .collect();
    if !wraps.is_empty() {
        let out = focus::run(
            st,
            focus::group(wraps),
            &[],
            name_of,
            cancel,
            |doc, g, _| {
                let list: Vec<RefOp> = g
                    .ops
                    .iter()
                    .map(|k| {
                        let mut o = ops[*k].clone();
                        o.mark_only = true;
                        if let (Goal::Wrap(_, Some(p), _), Some(to)) = (&goals[*k], &mut o.to) {
                            *to = super::Target {
                                caption: Some(CaptionRef::Para(*p)),
                                ..Default::default()
                            };
                        }
                        o
                    })
                    .collect();
                ran(super::apply_here(doc, &list, cancel, |_| {})?, g)
            },
        )?;
        for d in &out.changed {
            let note = ops[d.op]
                .to
                .as_ref()
                .is_some_and(|t| t.note.is_some() && !t.placed());
            let text = d.text.clone().unwrap_or_default();
            let target = match &goals[d.op] {
                Goal::Wrap(_, None, _) => match ops[d.op].to.as_ref().and_then(|t| t.math) {
                    Some(index) => format!("公式 {index}"),
                    None => note_name(&ops[d.op]),
                },
                Goal::Wrap(_, _, s) => s.clone(),
                _ => String::new(),
            };
            mine[d.op].away = Some(Away {
                name: d.name.clone().unwrap_or_default(),
                shown: if note {
                    Shown::Note(text)
                } else {
                    Shown::Text(text)
                },
                target,
            });
            mine[d.op].to = None;
        }
        failed.extend(out.rejected.iter().map(|r| r.op));
        rejected.extend(out.rejected);
        if !out.bytes.is_empty() {
            marked = Some(Document::open(&out.bytes)?);
            early = out.parts;
        }
    }
    let start = marked.as_ref().unwrap_or(st.doc);
    let mut taken: Vec<String> = fields::bookmark_names(start)?;
    for (k, g) in goals.iter().enumerate().filter(|(k, _)| live(k)) {
        match g {
            Goal::Here => {}
            Goal::Wrap(s, Some(p), _) if spots[k].as_ref().is_ok_and(|f| same(f, s)) => {
                mine[k].to = Some(super::Target {
                    caption: Some(CaptionRef::Para(*p)),
                    ..Default::default()
                });
            }
            Goal::Wrap(..) => {}
            Goal::Mark(a) | Goal::Born(_, a) => {
                mine[k].away = Some(a.clone());
                mine[k].to = None;
            }
            Goal::Fresh(j, a) => {
                let name = fields::ref_name(&taken, (taken.len() + k) as u64);
                taken.push(name.clone());
                let show = ops[k].show.unwrap_or_default();
                mine[*j].wraps.push((show, name.clone()));
                let mut a = a.clone();
                a.name = name;
                mine[k].away = Some(a);
                mine[k].to = None;
            }
        }
    }

    let texts = Texts::of(start);
    let now = Stories::of(start, &texts)?;
    let list: Vec<(usize, Spot)> = spots
        .iter()
        .enumerate()
        .filter(|(k, _)| live(k) && !failed.contains(k))
        .filter_map(|(k, s)| Some((k, s.as_ref().ok()?.clone())))
        .collect();
    let mut of = Vec::new();
    for (what, used) in [
        (What::Link, ops.iter().any(|o| o.link.is_some())),
        (What::Table, ops.iter().any(|o| o.table.is_some())),
        (What::Image, ops.iter().any(|o| o.image.is_some())),
    ] {
        if used {
            of.push(what);
        }
    }
    let mut out = focus::run(
        &now,
        focus::group(list),
        &of,
        name_of,
        cancel,
        |doc, g, base| {
            let list: Vec<RefOp> = g.ops.iter().map(|k| localize(&mine[*k], base)).collect();
            ran(super::apply_here(doc, &list, cancel, |_| {})?, g)
        },
    )?;
    rejected.append(&mut out.rejected);
    rejected.sort_by_key(|r| r.op);
    out.changed.sort_by_key(|c| c.op);
    let mut done = RefApplied {
        bytes: out.bytes,
        changed: out.changed,
        rejected,
        warnings: out.warnings,
        parts: out.parts,
        shifts: out.shifts,
        container_shifts: out.container_shifts,
        fields: out.fields,
        renumber: false,
    };
    if done.bytes.is_empty() {
        return Ok(done);
    }
    for p in early {
        if !done.parts.contains(&p) {
            done.parts.push(p);
        }
    }
    done.parts.sort();
    let new = Document::open(&done.bytes)?;
    prove(&new, spots, ops, &mut done.changed).map_err(Error::VerifyFailed)?;
    Ok(done)
}

fn note_name(o: &RefOp) -> String {
    use super::NoteRef;
    match o.to.as_ref().and_then(|t| t.note.as_ref()) {
        Some(NoteRef::No(n)) => format!("脚注 {n}"),
        Some(NoteRef::Name(s)) if s.trim().parse::<usize>().is_ok() => format!("脚注 {}", s.trim()),
        Some(NoteRef::Name(s)) => s.trim().to_string(),
        None => String::new(),
    }
}

fn ran(a: RefApplied, g: &focus::Group) -> Result<focus::Ran<RefDone>> {
    let mut changed = a.changed;
    for c in &mut changed {
        c.container = g.spot.container.clone();
    }
    Ok(focus::Ran {
        bytes: a.bytes,
        changed,
        rejected: a.rejected,
        shifts: a.shifts,
        warnings: a.warnings,
        renumber: a.renumber,
    })
}

/// 做完、重算域以后照新文件从头核对，顺手把显示的字写进说明
fn prove(
    new: &Document,
    spots: &[std::result::Result<Spot, Reject>],
    ops: &[RefOp],
    changed: &mut [RefDone],
) -> std::result::Result<(), String> {
    let err = |e: Error| e.to_string();
    let mut formulas = None;
    let texts = Texts::of(new);
    let st = Stories::of(new, &texts).map_err(err)?;
    let walks = st.walks().map_err(err)?;
    let mark = |name: &str| walks.iter().find_map(|(_, w, _)| w.mark(name));
    let main = new.package().get_str(new.main_part()).map_err(err)?;
    let tree = outline::parse(&main).map_err(err)?;
    let counted = check::count_seq(new).map_err(err)?;
    for c in changed {
        let at = format!("第 {} 处", c.op + 1);
        let Ok(spot) = &spots[c.op] else { continue };
        let para = c.para.unwrap_or(0);
        // 这一段：（部件，读出来的，第几段，节点）
        let here = || {
            walks.iter().find_map(|(part, w, ps)| {
                if *part != spot.part {
                    return None;
                }
                let k = ps.iter().position(|p| {
                    st.at_of(part, *p)
                        .is_some_and(|a| a.para == para && a.spot.story == spot.story)
                })?;
                Some((*part, w, k + 1, ps[k]))
            })
        };
        let linked =
            |name: &Option<String>| name.as_deref().is_none_or(|n| mark(n.trim()).is_some());
        match ops[c.op].op {
            Some(OpKind::Caption) => {
                let (part, w, k, p) = here().ok_or_else(|| format!("{at}加的题注段找不到"))?;
                let shown = w.paras[k - 1].shown.clone();
                if let Some((result, n)) = counted.get(&(part.to_string(), p.range().start))
                    && result.trim() != n.to_string()
                {
                    return Err(format!(
                        "{at}加的题注编号是「{}」，自己数是 {n}",
                        result.trim()
                    ));
                }
                c.shown = Some(shown);
            }
            Some(OpKind::CrossRef) => {
                let (_, w, k, _) = here().ok_or_else(|| format!("{at}插了引用的那一段找不到"))?;
                let code = check::norm(c.code.as_deref().unwrap_or(""));
                let name = c.name.clone().unwrap_or_default();
                let hits: Vec<&super::walk::WField> = w
                    .fields
                    .iter()
                    .filter(|f| f.para == k && !f.copy && check::norm(&f.code) == code)
                    .collect();
                let (Some(f), Some(m)) = (hits.last(), mark(&name)) else {
                    return Err(format!("{at}的交叉引用或它指着的书签「{name}」不在"));
                };
                let words: Vec<&str> = code.split(' ').collect();
                if let Some(index) = ops[c.op].to.as_ref().and_then(|t| t.math) {
                    if formulas.is_none() {
                        formulas = Some(crate::math::list(new).map_err(err)?);
                    }
                    if !check::formula_matches(
                        formulas.as_deref().unwrap_or_default(),
                        index,
                        ops[c.op].show.unwrap_or_default(),
                        m,
                    ) {
                        return Err(format!("{at}的公式书签没有包住所选编号"));
                    }
                }
                let want = match words.first() {
                    Some(&"REF") if !words.iter().any(|x| ["\\N", "\\P"].contains(x)) => {
                        Some(m.text.clone())
                    }
                    Some(&"NOTEREF") => [NoteKind::Footnote, NoteKind::Endnote]
                        .into_iter()
                        .find_map(|k| check::note_number(new.package(), &tree, &m.name, k)),
                    _ => None,
                };
                if let Some(want) = want
                    && f.result.trim() != want.trim()
                {
                    return Err(format!(
                        "{at}的交叉引用显示「{}」，它指着的是「{want}」",
                        f.result
                    ));
                }
                c.shown = Some(f.result.clone());
            }
            Some(OpKind::Bookmark) if !linked(&ops[c.op].bookmark) => {
                return Err(format!("{at}加的书签不在"));
            }
            Some(OpKind::Link | OpKind::EditLink) if !linked(&ops[c.op].bookmark) => {
                return Err(format!("{at}的超链接指着的书签不在"));
            }
            _ => {}
        }
        c.finish();
    }
    Ok(())
}

#[cfg(all(test, feature = "samples"))]
#[test]
fn a3_short_bookmark_and_matching_cache() {
    use crate::math::edit::{self, MathOp};
    let doc = Document::open(&crate::samples::build_places(false).write().unwrap()).unwrap();
    let op = MathOp::display(1, "第一章", "x", Some("(12)"));
    let doc = Document::open(&edit::apply(&doc, &[op]).unwrap().bytes).unwrap();
    let ops: Vec<RefOp> = serde_json::from_value(serde_json::json!([{
        "op":"add_cross_ref", "in":"header", "para":1, "starts_with":"页眉",
        "to":{"math":1}, "show":"number"
    }]))
    .unwrap();
    let mut out = super::apply(&doc, &ops, &Cancel::new()).unwrap();
    let mut pkg = Document::open(&out.bytes).unwrap().into_package();
    let xml = pkg.get_str("word/document.xml").unwrap();
    let at = xml.find(">12</m:t>").unwrap();
    let begin = xml[..at].rfind("<w:bookmarkStart").unwrap();
    // 把第一位移到书签外，缓存也跟着少一位，编号本身没动。
    let xml = format!(
        "{}<m:r><m:t>1</m:t></m:r>{}",
        &xml[..begin],
        xml[begin..].replacen(">12</m:t>", ">2</m:t>", 1)
    );
    pkg.set("word/document.xml", xml.into_bytes());
    let header = pkg
        .get_str("word/header1.xml")
        .unwrap()
        .replace(">12<", ">2<");
    pkg.set("word/header1.xml", header.into_bytes());
    let bad = Document::open(&pkg.write().unwrap()).unwrap();
    let texts = Texts::of(&bad);
    let stories = Stories::of(&bad, &texts).unwrap();
    let spots = [spot_of(&stories, &ops[0]).unwrap()];
    assert!(
        prove(&bad, &spots, &ops, &mut out.changed)
            .unwrap_err()
            .contains("公式书签")
    );
}
