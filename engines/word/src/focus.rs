//! 正文以外的容器（脚注、尾注、页眉页脚、文本框）怎么改（`docs/design.md` §12.1「几个容器一起改」）。
//!
//! 写工具只认「正文」。要改别的容器时，把那个容器的内容原样放进一份临时文档的 `w:body`（[`project`]），照常
//! 定位、改、逐段核对，再把 `w:body` 里的字节放回原处（[`Projection::graft`]），所以每种工具在每个容器里走的是同一套
//! 写法和同一套核对。临时文档：
//!
//! - 部件还叫原来的名字、用原来的关系；样式、编号、批注这些只有正文关系里有的，另补几条关系，放回时拿掉
//!   （新加的批注部件记回正文的关系）。
//! - 命名空间声明和容器那里能看见的一样，新写的元素放回去照样认得。
//! - 文本框前面垫空段，段号就是它在原来容器里的编号；末尾的 `w:sectPr` 给出能用的宽。
//! - 原来的部件另存一份在包里，新 id 避得开。
//!
//! [`run`] 是一批改动怎么走：按容器分组，都按改之前的文档定位；一个容器改完放回去，再改下一个；全部改完才重算域。
//! 文本框有兼容副本（`mc:Fallback`）时两份一起改，对不上就不改这一处。
//!
//! 放回去以后另核对一遍（[`check`]，roxmltree 重新找容器）：容器以外逐字节一样，没说要动的部件一样，书签成对、名字
//! 全包不重，关系指得到，脚注自己的编号还在，最后一块还是段落。

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use engine_core::Cancel;
use roxmltree::{Document as Tree, Node};

use crate::dom::{NS_MC, in_fallback, is_ns};
use crate::fields::Bookmark;
use crate::package::{Package, relationships};
use crate::patch::{self, CONTENT_TYPES, Refused, Rels, Shift, child, is};
use crate::place::{self, Place};
use crate::read::{Container, Reading};
use crate::xml::escape_attr;
use crate::{Document, Error, NS_A, NS_V, NS_W, Result, outline, verify};

const NS_WPS: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape";
/// 临时文档里存着原来那个部件的名字
pub(crate) const OUTER: &str = "word/engine-outer.xml";
/// 补进来的关系的 id 开头
const LENT: &str = "engineLent";
/// 只有正文关系里有、每个容器都用得到的部件
const SHARED: &[&str] = &[
    "styles",
    "stylesWithEffects",
    "numbering",
    "settings",
    "webSettings",
    "theme",
    "fontTable",
    "comments",
    "commentsExtended",
    "commentsIds",
    "commentsExtensible",
    "people",
];

/// 写工具拿到的是一批里的一步：不自己重算域（[`run`] 最后算），看得到容器外面
#[derive(Clone, Default)]
pub(crate) struct Focus {
    /// 能用的宽认不出来（文本框）：新表格、新图要写宽
    pub(crate) no_width: bool,
    pub(crate) outer: Option<Arc<Outer>>,
}

/// 容器外面：改之前的整份文档
pub(crate) struct Outer {
    pub(crate) doc: Document,
    pub(crate) reading: Reading,
    /// 这个容器在正文第几段（脚注是引用它的段；页眉页脚算在最后）
    pub(crate) at: usize,
    pub(crate) marks: Vec<Bookmark>,
    pub(crate) spot: Spot,
}

/// 一串连着编号的内容
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Story {
    Main,
    Note { endnote: bool, id: String },
    Part(String),
}

/// 一个容器
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Spot {
    pub(crate) story: Story,
    pub(crate) part: String,
    /// 文本框：框里第一段在 `story` 里的编号（改之前）
    pub(crate) boxed: Option<usize>,
    /// 它的兼容副本里第一段的编号
    twin: Option<usize>,
    /// 「读」给的容器；正文是 None
    pub(crate) container: Option<Container>,
    /// 「脚注 2」「第 1 节页眉」；正文是空的
    pub(crate) label: String,
    /// 用这个页眉页脚的各节
    shared: Vec<usize>,
}

impl Spot {
    fn main(main: &str) -> Spot {
        Spot {
            story: Story::Main,
            part: main.to_string(),
            boxed: None,
            twin: None,
            container: None,
            label: String::new(),
            shared: Vec::new(),
        }
    }

    /// 正文里不在文本框里的
    pub(crate) fn is_main(&self) -> bool {
        self.story == Story::Main && self.boxed.is_none()
    }

    /// 分组前查原容器，放进临时正文以后就分不出来了。
    pub(crate) fn check_caption(self) -> std::result::Result<Self, Reject> {
        if self.story != Story::Main {
            return Err((
                "not_editable",
                format!(
                    "{}里 Word 更新题注编号（SEQ 域）会报错。请用 word_edit 写普通文字，或把图表移到正文再加题注",
                    self.label
                ),
            ));
        }
        Ok(self)
    }
}

/// 一段在哪
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct At {
    pub(crate) spot: Spot,
    /// 在 [`Spot::story`] 里的第几段
    pub(crate) para: usize,
    /// 「读」给它的标签（「脚注 2」「文本框里（第 9 段）」）
    pub(crate) label: String,
}

/// 一处不行：（错误种类，原因）
pub(crate) type Reject = (&'static str, String);

fn root_of<'a, 'i>(tree: &'a Tree<'i>, story: &Story) -> Option<Node<'a, 'i>> {
    match story {
        Story::Main => tree.root_element().children().find(|n| is(n, "body")),
        Story::Note { endnote, id } => {
            let tag = if *endnote { "endnote" } else { "footnote" };
            tree.root_element()
                .children()
                .find(|n| is(n, tag) && n.attribute((NS_W, "id")) == Some(id.as_str()))
        }
        Story::Part(_) => Some(tree.root_element()),
    }
}

fn paras<'a, 'i>(n: Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    n.descendants().filter(|p| is(p, "p"))
}

fn box_of<'a, 'i>(n: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    n.ancestors().find(|a| is(a, "txbxContent"))
}

/// 元素里面（开始标签之后、结束标签之前）的字节
fn inside(src: &str, n: Node) -> (usize, usize) {
    let r = n.range();
    let start = patch::start_tag_end(src, n);
    if src[r.start..start].ends_with("/>") {
        return (r.end, r.end);
    }
    let end = src[r.clone()].rfind("</").map_or(r.end, |i| r.start + i);
    (start, end)
}

/// 文本框的兼容副本：同一个 `mc:AlternateContent` 里两边按先后对。没有副本是 None，数目不一样是 Err
fn twin_of<'a, 'i>(b: Node<'a, 'i>) -> std::result::Result<Option<Node<'a, 'i>>, ()> {
    let Some(choice) = b.ancestors().find(|a| is_ns(a, NS_MC, "Choice")) else {
        return Ok(None);
    };
    let Some(fallback) = choice
        .parent()
        .and_then(|ac| ac.children().find(|c| is_ns(c, NS_MC, "Fallback")))
    else {
        return Ok(None);
    };
    let list = |n: Node<'a, 'i>| -> Vec<Node<'a, 'i>> {
        n.descendants().filter(|x| is(x, "txbxContent")).collect()
    };
    let (a, f) = (list(choice), list(fallback));
    if f.is_empty() {
        return Ok(None);
    }
    if a.len() != f.len() {
        return Err(());
    }
    Ok(a.iter()
        .position(|x| x.id() == b.id())
        .and_then(|k| f.get(k).copied()))
}

/// 文本框里的一段在兼容副本里对应的那一段：不在框里、没有副本是 None，两份的段数对不上是 Err
pub(crate) fn twin_para<'a, 'i>(p: Node<'a, 'i>) -> std::result::Result<Option<Node<'a, 'i>>, ()> {
    let Some(b) = box_of(p) else {
        return Ok(None);
    };
    // 框外面还套着一层带副本的：外层的副本里也有这个框，改不全
    let copied = p
        .ancestors()
        .filter(|a| is_ns(a, NS_MC, "AlternateContent"))
        .filter(|a| {
            a.children()
                .filter(|c| is_ns(c, NS_MC, "Fallback"))
                .any(|c| c.descendants().any(|x| is(&x, "txbxContent")))
        })
        .count();
    if copied > 1 {
        return Err(());
    }
    let Some(t) = twin_of(b)? else {
        return Ok(None);
    };
    let (mine, theirs): (Vec<_>, Vec<_>) = (paras(b).collect(), paras(t).collect());
    if mine.len() != theirs.len() {
        return Err(());
    }
    let k = mine.iter().position(|x| x.id() == p.id()).ok_or(())?;
    Ok(Some(theirs[k]))
}

fn copy_why(label: &str) -> String {
    format!("{label}在兼容副本里（Word 给旧版本留的同一份内容），改它的正本")
}

// ---------- 找容器 ----------

/// 有字的部件（名字、原文），按 `revisions::story_order`
pub(crate) struct Texts(Vec<(String, String)>);

impl Texts {
    pub(crate) fn iter(&self) -> impl Iterator<Item = &(String, String)> {
        self.0.iter()
    }

    pub(crate) fn of(doc: &Document) -> Texts {
        Texts(
            crate::revisions::story_order(doc.package(), doc.main_part())
                .into_iter()
                .filter_map(|p| doc.package().get_str(&p).ok().map(|x| (p, x)))
                .collect(),
        )
    }
}

/// 改之前的文档：各部件的树、「读」的结果，用来把位置对到容器
pub(crate) struct Stories<'d> {
    pub(crate) doc: &'d Document,
    pub(crate) reading: Reading,
    main: String,
    rels: Rels,
    parts: Vec<(&'d str, &'d str, Tree<'d>)>,
    /// [`What`] 的三种，用到才列
    lists: [std::cell::OnceCell<Vec<(String, usize)>>; 3],
}

/// 一种全文连着编号的东西（表格、图片、超链接）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum What {
    Table,
    Image,
    Link,
}

/// 三种东西在这个容器前面各有几个
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Base {
    pub(crate) tables: usize,
    pub(crate) images: usize,
    pub(crate) links: usize,
}

/// `b` 里的第一段是 `root` 里的第几段
fn first_para(root: Node, b: Node) -> Option<usize> {
    let p = paras(b).next()?;
    paras(root).position(|x| x.id() == p.id()).map(|i| i + 1)
}

impl<'d> Stories<'d> {
    pub(crate) fn of(doc: &'d Document, texts: &'d Texts) -> Result<Stories<'d>> {
        Self::with(doc, texts, patch::read_all(doc)?)
    }

    /// `reading` 已经读过了
    pub(crate) fn with(
        doc: &'d Document,
        texts: &'d Texts,
        reading: Reading,
    ) -> Result<Stories<'d>> {
        let main = doc.main_part().to_string();
        let mut parts = Vec::new();
        for (p, x) in &texts.0 {
            let tree = outline::parse(x).map_err(|e| e.in_part(p))?;
            parts.push((p.as_str(), x.as_str(), tree));
        }
        Ok(Stories {
            doc,
            reading,
            rels: Rels::of(doc, &main),
            main,
            parts,
            lists: Default::default(),
        })
    }

    fn src(&self, part: &str) -> &str {
        self.parts.iter().find(|p| p.0 == part).map_or("", |p| p.1)
    }

    fn tree(&self, part: &str) -> Result<&Tree<'d>> {
        self.parts
            .iter()
            .find(|p| p.0 == part)
            .map(|p| &p.2)
            .ok_or_else(|| Error::Missing(part.to_string()))
    }

    /// 一处改动在哪个容器。段号不在正文里的照正文算（交给工具自己说）；别的容器里没有的报 `bad_range`
    pub(crate) fn spot(
        &self,
        at: &Place,
        para: usize,
    ) -> Result<std::result::Result<Spot, Reject>> {
        let main_tree = self.tree(&self.main)?;
        if at.place == crate::edit::In::Body {
            let info = para.checked_sub(1).and_then(|i| self.reading.paras.get(i));
            if let Some(p) = info.filter(|p| p.copy) {
                return Ok(Err(("not_editable", copy_why(&p.label))));
            }
            if info.is_none_or(|p| {
                !matches!(p.container, Container::TextBox | Container::Table { .. })
            }) {
                return Ok(Ok(Spot::main(&self.main)));
            }
            let Some(p) = patch::body_paras(main_tree).get(para - 1).copied() else {
                return Ok(Ok(Spot::main(&self.main)));
            };
            return Ok(self.spot_of(main_tree, &self.main, p));
        }
        let found = match place::resolve(at, para, &self.reading, main_tree, &self.main, &self.rels)
        {
            Ok(f) => f,
            Err((_, why)) => return Ok(Err(("bad_range", why))),
        };
        let tree = self.tree(&found.part)?;
        let Some(p) = found.loc.node(tree) else {
            return Ok(Err(("bad_range", format!("找不到{}", found.info.label))));
        };
        if in_fallback(p) {
            return Ok(Err(("not_editable", copy_why(&found.info.label))));
        }
        Ok(self.spot_of(tree, &found.part, p).map(|mut s| {
            if !found.shared.is_empty() {
                s.shared = found.shared;
            }
            s
        }))
    }

    /// 部件里一个节点所在的容器
    fn spot_of(&self, tree: &Tree, part: &str, n: Node) -> std::result::Result<Spot, Reject> {
        let (story, container, label, shared) = if part == self.main {
            (Story::Main, None, String::new(), Vec::new())
        } else if let Some(note) = n
            .ancestors()
            .find(|a| is(a, "footnote") || is(a, "endnote"))
        {
            let endnote = is(&note, "endnote");
            let id = note.attribute((NS_W, "id")).unwrap_or("").to_string();
            let num = id.parse().unwrap_or(0);
            let c = if endnote {
                Container::Endnote { id: num }
            } else {
                Container::Footnote { id: num }
            };
            let label = self.label_of(&c);
            (Story::Note { endnote, id }, Some(c), label, Vec::new())
        } else {
            let main_tree = self
                .tree(&self.main)
                .map_err(|e| ("bad_range", e.to_string()))?;
            let uses = place::header_uses(main_tree, &self.rels);
            let Some(u) = uses.iter().find(|u| u.part == part) else {
                return Err(("bad_range", "这个部件没有节在用".into()));
            };
            let c = if u.footer {
                Container::Footer {
                    section: u.first,
                    kind: u.kind,
                }
            } else {
                Container::Header {
                    section: u.first,
                    kind: u.kind,
                }
            };
            let label = self.label_of(&c);
            let mut secs: Vec<usize> = uses
                .iter()
                .filter(|u| u.part == part)
                .flat_map(|u| u.sections.iter().copied())
                .collect();
            secs.sort_unstable();
            secs.dedup();
            (Story::Part(part.to_string()), Some(c), label, secs)
        };
        let mut boxed = None;
        let mut twin = None;
        if let Some(b) = box_of(n) {
            let Some(root) = root_of(tree, &story) else {
                return Err(("bad_range", format!("找不到{label}")));
            };
            boxed = first_para(root, b);
            if boxed.is_none() {
                return Err(("not_editable", "这个文本框里没有段落".into()));
            }
            twin = match twin_of(b) {
                Ok(t) => t.and_then(|t| first_para(root, t)),
                Err(()) => {
                    return Err((
                        "not_editable",
                        "这个文本框的兼容副本（给旧版 Word 看的那一份）和正本对不上，请用户在 Word 里改"
                            .into(),
                    ));
                }
            };
        }
        Ok(Spot {
            story,
            part: part.to_string(),
            boxed,
            twin,
            container,
            label,
            shared,
        })
    }

    /// 「读」给这个容器的名字（「脚注 2」）
    fn label_of(&self, c: &Container) -> String {
        self.reading
            .notes
            .iter()
            .chain(&self.reading.headers)
            .find(|p| p.container == *c)
            .map(|p| {
                let tail = format!(" 第 {} 段", p.para);
                p.label.strip_suffix(&tail).unwrap_or(&p.label).to_string()
            })
            .unwrap_or_default()
    }

    /// 全文的第几个（部件，开头的字节）：正文先，再按脚注、尾注、页眉页脚
    pub(crate) fn list(&self, what: What) -> Result<&[(String, usize)]> {
        let cell = &self.lists[what as usize];
        if cell.get().is_none() {
            let _ = cell.set(self.find_all(what)?);
        }
        Ok(cell.get().map_or(&[], |v| v.as_slice()))
    }

    fn find_all(&self, what: What) -> Result<Vec<(String, usize)>> {
        let mut out = Vec::new();
        if what == What::Image {
            let (_, spots) = crate::images::list_with(self.doc, &self.reading)?;
            return Ok(spots.into_iter().map(|s| (s.part, s.at)).collect());
        }
        for (part, src, tree) in &self.parts {
            if what == What::Link {
                let w = crate::refs::walk::plain(src).map_err(|e| e.in_part(part))?;
                out.extend(
                    w.numbered_links()
                        .into_iter()
                        .map(|l| (part.to_string(), l.range.0)),
                );
                continue;
            }
            let root = root_of(tree, &Story::Main).unwrap_or(tree.root_element());
            out.extend(
                root.descendants()
                    .filter(|n| is(n, "tbl"))
                    .map(|n| (part.to_string(), n.range().start)),
            );
        }
        Ok(out)
    }

    /// 第 `n` 个（从 1 起）在哪个容器；没有、在兼容副本里的照正文算（交给工具自己说）
    pub(crate) fn numbered(
        &self,
        what: What,
        n: usize,
    ) -> Result<std::result::Result<Spot, Reject>> {
        let list = self.list(what)?;
        let Some((part, at)) = n.checked_sub(1).and_then(|i| list.get(i)) else {
            return Ok(if list.is_empty() || n == 0 {
                Ok(Spot::main(&self.main))
            } else {
                let name = match what {
                    What::Table => "个表格",
                    What::Image => "张图片",
                    What::Link => "个超链接",
                };
                Err((
                    "bad_range",
                    format!(
                        "没有{}：文档里一共 {} {name}（word_outline 列着）",
                        match what {
                            What::Table => format!("表格 {n}"),
                            What::Image => format!("图片 {n}"),
                            What::Link => format!("超链接 {n}"),
                        },
                        list.len()
                    ),
                ))
            });
        };
        let tree = self.tree(part)?;
        let Some(node) = tree
            .descendants()
            .find(|x| x.is_element() && x.range().start == *at)
        else {
            return Ok(Ok(Spot::main(&self.main)));
        };
        if in_fallback(node) {
            return Ok(Err(("not_editable", copy_why("它"))));
        }
        // 表格、图片自己套着文本框时，自己不在框里
        Ok(self.spot_of(tree, part, node))
    }

    /// 符合的节点各在哪个容器（兼容副本里的不算）
    pub(crate) fn find(&self, want: impl Fn(&Node) -> bool) -> Vec<Spot> {
        let mut out = Vec::new();
        for (part, _, tree) in &self.parts {
            for n in tree.descendants().filter(|n| want(n) && !in_fallback(*n)) {
                out.extend(self.spot_of(tree, part, n).ok());
            }
        }
        out
    }

    /// 一段（部件里的 `w:p`）在哪；兼容副本里的是 None
    pub(crate) fn at_of(&self, part: &str, p: Node) -> Option<At> {
        if in_fallback(p) {
            return None;
        }
        let tree = self.tree(part).ok()?;
        let spot = self.spot_of(tree, part, p).ok()?;
        let para = paras(root_of(tree, &spot.story)?).position(|x| x.id() == p.id())? + 1;
        let label = match &spot.container {
            None => self.reading.paras.get(para - 1).map(|i| i.label.clone()),
            Some(c) => self
                .reading
                .notes
                .iter()
                .chain(&self.reading.headers)
                .find(|i| i.container == *c && i.para == para)
                .map(|i| i.label.clone()),
        };
        Some(At {
            label: label.unwrap_or_else(|| format!("{} 第 {para} 段", spot.label)),
            spot,
            para,
        })
    }

    /// 每个部件里 `walk` 读出来的：（部件，读出来的，每段的节点）
    pub(crate) fn walks(&self) -> Result<Vec<(&str, crate::refs::walk::Walk, Vec<Node<'_, 'd>>)>> {
        let mut out = Vec::new();
        for (part, src, tree) in &self.parts {
            let w = crate::refs::walk::plain(src).map_err(|e| e.in_part(part))?;
            let root = root_of(tree, &Story::Main).unwrap_or(tree.root_element());
            out.push((*part, w, paras(root).collect()));
        }
        Ok(out)
    }

    /// 指着这几个书签的交叉引用和超链接（true）各在哪
    pub(crate) fn pointing(&self, names: &[String]) -> Result<Vec<(At, bool)>> {
        let hit = |t: &str| names.iter().any(|n| crate::refs::same_name(n, t));
        let mut out = Vec::new();
        for (part, w, ps) in self.walks()? {
            let refs = w
                .fields
                .iter()
                .filter(|f| !f.copy && f.target().is_some_and(|t| hit(&t)))
                .map(|f| (f.para, false));
            let links = w
                .links
                .iter()
                .filter(|l| !l.copy && l.anchor.as_deref().is_some_and(hit))
                .map(|l| (l.para, true));
            for (para, link) in refs.chain(links) {
                if let Some(at) = ps
                    .get(para.wrapping_sub(1))
                    .and_then(|p| self.at_of(part, *p))
                {
                    out.push((at, link));
                }
            }
        }
        Ok(out)
    }

    /// 正文以外（含文本框里）的题注
    pub(crate) fn captions(&self) -> Vec<(At, crate::caption::Seen)> {
        let mut out = Vec::new();
        for (part, src, tree) in &self.parts {
            let root = root_of(tree, &Story::Main).unwrap_or(tree.root_element());
            for p in paras(root) {
                if in_fallback(p) || (*part == self.main && box_of(p).is_none()) {
                    continue;
                }
                let plain: String = patch::Analyzed::of(src, p).plain.iter().collect();
                if let Some(mut s) = crate::caption::seen_of(src, p, 0, &plain)
                    && let Some(at) = self.at_of(part, p)
                {
                    s.para = at.para;
                    out.push((at, s));
                }
            }
        }
        out
    }

    /// 第 `n` 个（从 1 起）在哪一段：它所在的段；表格是它的第一段
    pub(crate) fn nth(&self, what: What, n: usize) -> Option<At> {
        let (part, at) = self.list(what).ok()?.get(n.checked_sub(1)?)?;
        let node = self
            .tree(part)
            .ok()?
            .descendants()
            .find(|x| x.is_element() && x.range().start == *at)?;
        let p = if what == What::Table {
            paras(node).next()?
        } else {
            node.ancestors().find(|a| is(a, "p"))?
        };
        self.at_of(part, p)
    }

    /// 书签（不分大小写）在哪一段（夹在段之间的算后面那一段），和那一段的字
    pub(crate) fn mark_at(&self, name: &str) -> Option<(At, String)> {
        self.parts.iter().find_map(|(part, src, tree)| {
            let b = tree.descendants().find(|n| {
                is(n, "bookmarkStart")
                    && !in_fallback(*n)
                    && n.attribute((NS_W, "name"))
                        .is_some_and(|x| crate::refs::same_name(x, name))
            })?;
            let p = b
                .ancestors()
                .find(|a| is(a, "p"))
                .or_else(|| b.next_siblings().find_map(|s| paras(s).next()))?;
            let plain = patch::Analyzed::of(src, p).plain.iter().collect();
            Some((self.at_of(part, p)?, plain))
        })
    }

    /// 书签在哪个容器（不分大小写）
    pub(crate) fn bookmark(&self, name: &str) -> Option<Spot> {
        let hit = |n: &Node| {
            is(n, "bookmarkStart")
                && n.attribute((NS_W, "name"))
                    .is_some_and(|x| crate::refs::same_name(x, name))
        };
        self.find(hit).into_iter().next()
    }

    /// 正文以外的表格：概况（编号接着正文往后数）和第一段在哪
    pub(crate) fn tables_elsewhere(&self) -> Result<Vec<(outline::TableInfo, At)>> {
        let styles = self
            .rels
            .by_type("styles")
            .and_then(|p| self.doc.package().get_str(p).ok());
        let styles = styles.as_deref().and_then(|x| outline::parse(x).ok());
        let mut out = Vec::new();
        for (i, (part, start)) in self.list(What::Table)?.iter().enumerate() {
            if *part == self.main {
                continue;
            }
            let Some(tbl) = self
                .tree(part)?
                .descendants()
                .find(|n| is(n, "tbl") && n.range().start == *start)
            else {
                continue;
            };
            let Some(at) = paras(tbl).next().and_then(|p| self.at_of(part, p)) else {
                continue;
            };
            let section = match &at.spot.container {
                Some(Container::Header { section, .. } | Container::Footer { section, .. }) => {
                    *section
                }
                _ => 0,
            };
            out.push((
                outline::table_info(tbl, i + 1, section, at.para, styles.as_ref()),
                at,
            ));
        }
        Ok(out)
    }

    /// 这个容器前面各有几个
    fn base(&self, spot: &Spot, first: Option<usize>, of: &[What]) -> Result<Base> {
        let mut base = Base::default();
        if spot.is_main() {
            return Ok(base);
        }
        let tree = self.tree(&spot.part)?;
        let start = root_of(tree, &spot.story)
            .and_then(|root| match first {
                None => Some(root),
                Some(k) => paras(root).nth(k - 1).and_then(box_of),
            })
            .map_or(0, |n| n.range().start);
        // 批注里的（只有图片列）排在最后
        let order = |p: &str| {
            let at = self.parts.iter().position(|x| x.0 == p);
            at.unwrap_or(usize::MAX)
        };
        let here = order(&spot.part);
        for what in of {
            let n = self
                .list(*what)?
                .iter()
                .filter(|(p, at)| {
                    let o = order(p);
                    o < here || (o == here && *at < start)
                })
                .count();
            match what {
                What::Table => base.tables = n,
                What::Image => base.images = n,
                What::Link => base.links = n,
            }
        }
        Ok(base)
    }

    /// 容器在正文第几段；页眉页脚算在最后
    fn at(&self, spot: &Spot) -> usize {
        match (&spot.story, spot.boxed) {
            (Story::Main, Some(first)) => first,
            (Story::Main, None) => 0,
            (Story::Note { .. }, _) => self
                .reading
                .notes
                .iter()
                .find(|p| Some(&p.container) == spot.container.as_ref())
                .and_then(|p| p.at)
                .unwrap_or(self.reading.total),
            (Story::Part(_), _) => self.reading.total,
        }
    }
}

// ---------- 能用的宽 ----------

/// 一节的纸宽、左右边距、装订线（twip）
fn page_of(main_tree: &Tree, body: Node, at: Option<Node>, section: Option<usize>) -> [i64; 5] {
    let _ = main_tree;
    let mut sects: Vec<Node> = body
        .children()
        .filter(|c| is(c, "p"))
        .filter_map(|p| child(p, "pPr").and_then(|pp| child(pp, "sectPr")))
        .collect();
    sects.extend(child(body, "sectPr"));
    let sect = match (at, section) {
        (Some(n), _) => sects.iter().find(|s| s.range().end > n.range().start),
        (None, Some(s)) => sects.get(s - 1),
        _ => sects.last(),
    };
    let get = |el: &str, attr: &str, d: i64| {
        sect.and_then(|s| child(*s, el))
            .and_then(|e| e.attribute((NS_W, attr)))
            .and_then(|v| v.trim().parse::<f64>().ok())
            .map_or(d, |v| v as i64)
    };
    [
        get("pgSz", "w", 11906),
        get("pgSz", "h", 16838),
        get("pgMar", "left", 1800),
        get("pgMar", "right", 1800),
        get("pgMar", "gutter", 0),
    ]
}

/// 文本框里面的宽（twip）：图形的宽减左右内边距；认不出是 None
fn box_width(b: Node) -> Option<i64> {
    let emu = |v: Option<&str>| v.and_then(|v| v.trim().parse::<f64>().ok());
    if let Some(shape) = b.ancestors().find(|a| is_ns(a, NS_WPS, "wsp")) {
        let body = shape.children().find(|c| is_ns(c, NS_WPS, "bodyPr"));
        if body.and_then(|p| p.attribute("wrap")) == Some("none")
            || body.is_some_and(|p| p.attribute("vert").is_some_and(|v| v != "horz"))
        {
            return None;
        }
        let ext = shape
            .children()
            .find(|c| is_ns(c, NS_WPS, "spPr"))
            .and_then(|p| p.children().find(|c| is_ns(c, NS_A, "xfrm")))
            .and_then(|x| x.children().find(|c| is_ns(c, NS_A, "ext")))
            .and_then(|e| emu(e.attribute("cx")));
        // 组合里的图形，尺寸是组合自己的坐标
        let grouped = shape
            .parent()
            .is_some_and(|p| p.is_element() && !is_ns(&p, NS_A, "graphicData"));
        let frame = shape
            .ancestors()
            .find_map(|a| {
                a.children()
                    .find(|c| is_ns(c, crate::images::NS_WP, "extent"))
            })
            .and_then(|e| emu(e.attribute("cx")));
        let cx = if grouped { return None } else { frame.or(ext)? };
        let ins = |k: &str| emu(body.and_then(|p| p.attribute(k))).unwrap_or(91_440.0);
        let w = (cx - ins("lIns") - ins("rIns")) / 635.0;
        return (w > 200.0).then_some(w as i64);
    }
    // 旧式 VML：宽写在图形的 style 里
    let shape = b
        .ancestors()
        .skip(1)
        .filter(|a| a.tag_name().namespace() == Some(NS_V))
        .find_map(|a| crate::images::vml_len(a.attribute("style")?, "width"))?;
    let w = (shape - 2.0 * 91_440.0) / 635.0;
    (w > 200.0).then_some(w as i64)
}

// ---------- 放进临时文档 ----------

/// 一个容器的内容放进 `w:body` 的临时文档，和放回去要的东西
pub(crate) struct Projection {
    pub(crate) doc: Document,
    /// `w:body` 里容器内容前面、后面的原文
    head: String,
    tail: String,
    /// 容器内容在原部件里的字节；兼容副本的
    inner: (usize, usize),
    twin: Option<(usize, usize)>,
    /// 部件自己的关系原文（没有是 None）、补进去的几条
    rels: Option<String>,
    lent: String,
}

/// 把 `spot` 放进临时文档。`first`：文本框第一段现在的编号（前面的改动挪过它）；`old`：框里改之前的原文，对不上说明
/// 这一批别的改动动了它
fn project(
    now: &Document,
    spot: &Spot,
    first: Option<usize>,
    old: Option<&str>,
    outer: Arc<Outer>,
) -> Result<std::result::Result<Projection, Reject>> {
    let main = now.main_part().to_string();
    let pkg = now.package();
    let src = pkg.get_str(&spot.part)?;
    let tree = outline::parse(&src).map_err(|e| e.in_part(&spot.part))?;
    let gone = || {
        Error::BadRange(format!(
            "{}要改的地方，这一次别的改动把它删了：分两次改",
            if spot.label.is_empty() {
                "文本框里"
            } else {
                &spot.label
            }
        ))
    };
    let root = root_of(&tree, &spot.story).ok_or_else(gone)?;
    let node = match first {
        None => root,
        Some(k) => paras(root)
            .nth(k.wrapping_sub(1))
            .and_then(box_of)
            .filter(|b| {
                paras(*b).next().map(|p| p.id())
                    == paras(root).nth(k.wrapping_sub(1)).map(|p| p.id())
            })
            .ok_or_else(gone)?,
    };
    let inner = inside(&src, node);
    if old.is_some_and(|o| o != &src[inner.0..inner.1]) {
        return Err(gone());
    }
    let twin = match first.map(|_| twin_of(node)) {
        Some(Ok(t)) => t.map(|t| inside(&src, t)),
        Some(Err(())) => return Err(gone()),
        None => None,
    };
    let Some(w) = node.lookup_prefix(NS_W).filter(|p| !p.is_empty()) else {
        return Ok(Err((
            "not_editable",
            format!(
                "{}的写法少见（没有 w: 前缀），请用户在 Word 里改",
                spot.label
            ),
        )));
    };

    // 宽
    let main_src = pkg.get_str(&main)?;
    let main_tree = outline::parse(&main_src).map_err(|e| e.in_part(&main))?;
    let main_body = root_of(&main_tree, &Story::Main)
        .ok_or_else(|| Error::Missing(format!("{main} 的 body")))?;
    let mut no_width = false;
    let [pw, ph, left, right, gutter] = if first.is_some() {
        match box_width(node) {
            Some(x) => [x, 16838, 0, 0, 0],
            None => {
                no_width = true;
                [8306, 16838, 0, 0, 0]
            }
        }
    } else {
        let at = match &spot.story {
            Story::Note { endnote, id } => {
                let tag = if *endnote {
                    "endnoteReference"
                } else {
                    "footnoteReference"
                };
                main_body
                    .descendants()
                    .find(|n| is(n, tag) && n.attribute((NS_W, "id")) == Some(id.as_str()))
            }
            _ => None,
        };
        page_of(&main_tree, main_body, at, spot.shared.first().copied())
    };

    // 正文
    let mut attrs = String::new();
    for ns in node.namespaces() {
        match ns.name() {
            Some("xml") => {}
            Some(p) => attrs.push_str(&format!(r#" xmlns:{p}="{}""#, escape_attr(ns.uri()))),
            None => attrs.push_str(&format!(r#" xmlns="{}""#, escape_attr(ns.uri()))),
        }
    }
    let mc = node.lookup_prefix(NS_MC);
    if let (Some(mc), Some(v)) = (mc, tree.root_element().attribute((NS_MC, "Ignorable"))) {
        attrs.push_str(&format!(r#" {mc}:Ignorable="{}""#, escape_attr(v)));
    }
    let head = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><{w}:document{attrs}><{w}:body>{}"#,
        format!("<{w}:p/>").repeat(spot.boxed.map_or(0, |k| k - 1))
    );
    let tail = format!(
        r#"<{w}:sectPr><{w}:pgSz {w}:w="{pw}" {w}:h="{ph}"/><{w}:pgMar {w}:top="1440" {w}:right="{right}" {w}:bottom="1440" {w}:left="{left}" {w}:header="0" {w}:footer="0" {w}:gutter="{gutter}"/></{w}:sectPr></{w}:body></{w}:document>"#
    );
    let mut out = pkg.clone();
    out.set(OUTER, src.clone().into_bytes());
    let body = format!("{head}{}{tail}", &src[inner.0..inner.1]);
    out.set(&spot.part, body.into_bytes());

    // 关系、内容类型、包的入口
    let rels_path = patch::rels_path(&spot.part);
    let rels = pkg.get_str(&rels_path).ok();
    let mut lent = String::new();
    if spot.part != main {
        for (id, ty, target, mode) in relationships(pkg, &patch::rels_path(&main)) {
            let kind = ty.rsplit('/').next().unwrap_or("");
            if mode == "External" || !SHARED.contains(&kind) {
                continue;
            }
            let id = format!("{LENT}{id}");
            lent.push_str(&format!(
                r#"<Relationship Id="{}" Type="{}" Target="/{}"/>"#,
                escape_attr(&id),
                escape_attr(&ty),
                escape_attr(&patch::resolve_target(&main, &target))
            ));
        }
        let base = match &rels {
            Some(x) => x.clone(),
            None => {
                patch::ensure_default(
                    &mut out,
                    "rels",
                    "application/vnd.openxmlformats-package.relationships+xml",
                )?;
                EMPTY_RELS.to_string()
            }
        };
        out.set(&rels_path, patch::append_child(&base, &lent)?.into_bytes());
        let ctype = patch::content_type(pkg, &main).unwrap_or_default();
        patch::ensure_override(&mut out, &spot.part, &ctype)?;
        let entry = pkg.get_str("_rels/.rels")?;
        let new = {
            let t = verify::parse(&entry)?;
            let target = t
                .root_element()
                .children()
                .filter(|c| {
                    c.attribute("Type")
                        .is_some_and(|t| t.ends_with("/officeDocument"))
                })
                .find_map(|c| c.attributes().find(|a| a.name() == "Target"))
                .map(|a| a.range_value());
            let Some(r) = target else {
                return Ok(Err((
                    "not_editable",
                    "这个文件的入口关系写法少见，只能改正文".into(),
                )));
            };
            format!(
                "{}/{}{}",
                &entry[..r.start],
                escape_attr(&spot.part),
                &entry[r.end..]
            )
        };
        out.set("_rels/.rels", new.into_bytes());
    }
    let doc = Document::focused(
        out,
        spot.part.clone(),
        Focus {
            no_width,
            outer: Some(outer),
        },
    );
    Ok(Ok(Projection {
        doc,
        head,
        tail,
        inner,
        twin,
        rels,
        lent,
    }))
}

const EMPTY_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"></Relationships>"#;

/// 一块的原文去掉每次存盘都会变的属性（段 id、修订存盘号），比两份副本是不是同一份
fn bare(xml: &str) -> String {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r#"\s[\w.-]+:(?:paraId|textId|rsid\w*)="[^"]*""#).expect("固定的正则")
    });
    re.replace_all(xml, "").into_owned()
}

/// `w:body` 直接的每一块（`head`、`tail` 之间的一段原文）
fn blocks(open: &str, inner: &str, close: &str) -> Result<Vec<String>> {
    let xml = format!("{open}{inner}{close}");
    let t = verify::parse(&xml)?;
    let Some(body) = root_of(&t, &Story::Main) else {
        return Ok(Vec::new());
    };
    let (a, b) = (open.len(), open.len() + inner.len());
    Ok(body
        .children()
        .filter(|c| c.is_element() && c.range().start >= a && c.range().end <= b)
        .map(|c| xml[c.range()].to_string())
        .collect())
}

impl Projection {
    /// 兼容副本照正本的改动改：两份逐块对，动到的块要本来就一样
    fn twin_xml(&self, src: &str, new: &str) -> Result<Option<String>> {
        let Some(t) = self.twin else {
            return Ok(None);
        };
        let (old, copy) = (&src[self.inner.0..self.inner.1], &src[t.0..t.1]);
        if old == copy {
            return Ok(Some(new.to_string()));
        }
        let cut = |x: &str| blocks(&self.head, x, &self.tail);
        let (a, b, c) = (cut(old)?, cut(new)?, cut(copy)?);
        let pre = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
        let suf = a[pre..]
            .iter()
            .rev()
            .zip(b[pre..].iter().rev())
            .take_while(|(x, y)| x == y)
            .count();
        if a.len() != c.len()
            || a[pre..a.len() - suf]
                .iter()
                .zip(&c[pre..a.len() - suf])
                .any(|(x, y)| bare(x) != bare(y))
        {
            return Ok(None);
        }
        let mut out: String = c[..pre].concat();
        out.push_str(&b[pre..b.len() - suf].concat());
        out.push_str(&c[c.len() - suf..].concat());
        Ok(Some(out))
    }

    /// 改好的临时文档放回 `now`，核对过才交
    fn graft(
        &self,
        now: &Document,
        spot: &Spot,
        first: Option<usize>,
        bytes: &[u8],
    ) -> Result<std::result::Result<Document, Reject>> {
        let odd = |what: &str| Error::VerifyFailed(format!("{}：{what}", spot.label));
        let made = Document::open(bytes)?;
        let (from, to) = (self.doc.package(), made.package());
        let main = now.main_part();
        let body = to.get_str(&spot.part)?;
        let new = body
            .strip_prefix(self.head.as_str())
            .and_then(|x| x.strip_suffix(self.tail.as_str()))
            .ok_or_else(|| odd("容器外面变了"))?;
        let src = now.package().get_str(&spot.part)?;
        let mut cuts = vec![(self.inner, new.to_string())];
        if let Some(t) = self.twin {
            match self.twin_xml(&src, new)? {
                Some(x) => cuts.push((t, x)),
                None => {
                    return Ok(Err((
                        "not_editable",
                        "这个文本框的兼容副本（给旧版 Word 看的那一份）和正本不一样，请用户在 Word 里改"
                            .into(),
                    )));
                }
            }
        }
        cuts.sort_by_key(|c| std::cmp::Reverse(c.0.0));
        let mut part = src.clone();
        for ((a, b), x) in &cuts {
            part.replace_range(*a..*b, x);
        }

        let mut out = now.package().clone();
        let mut touched: BTreeSet<String> = BTreeSet::new();
        out.set(&spot.part, part.into_bytes());
        touched.insert(spot.part.clone());
        let rels_path = patch::rels_path(&spot.part);
        for name in to.names() {
            if name == spot.part || name == rels_path || from.get(name) == to.get(name) {
                continue;
            }
            if name == OUTER || name == "_rels/.rels" {
                return Err(odd("不该动的部件变了"));
            }
            let mut data = to.get(name).unwrap_or_default().to_vec();
            if name == CONTENT_TYPES && spot.part != main {
                // 改回这个部件自己的内容类型
                let ctype = patch::content_type(now.package(), &spot.part).unwrap_or_default();
                let mut scratch = to.clone();
                patch::ensure_override(&mut scratch, &spot.part, &ctype)?;
                data = scratch.get(name).unwrap_or_default().to_vec();
            }
            out.set(name, data);
            touched.insert(name.to_string());
        }
        for name in from.names() {
            if to.get(name).is_none() {
                patch::remove_part(&mut out, name)?;
                touched.insert(name.to_string());
                touched.insert(CONTENT_TYPES.to_string());
            }
        }

        // 关系：借来的拿掉，批注这类新部件记到正文的关系里，别处还在用的留着
        if from.get(&rels_path) != to.get(&rels_path) {
            let mut xml = to.get_str(&rels_path).unwrap_or_default();
            if spot.part != main {
                if !xml.contains(&self.lent) {
                    return Err(odd("借来的关系变了"));
                }
                xml = xml.replacen(&self.lent, "", 1);
            }
            let own: BTreeSet<String> = relationships(from, &rels_path)
                .into_iter()
                .map(|r| r.0)
                .collect();
            let mut moved = Vec::new();
            for (id, ty, target, mode) in relationships(to, &rels_path) {
                let kind = ty.rsplit('/').next().unwrap_or("");
                if spot.part != main
                    && !own.contains(&id)
                    && mode != "External"
                    && SHARED.contains(&kind)
                {
                    moved.push((id, ty.clone(), patch::resolve_target(&spot.part, &target)));
                }
            }
            for (id, ty, target) in moved {
                let mut scratch = Package::new();
                scratch.set(&rels_path, xml.clone().into_bytes());
                patch::remove_rel(&mut scratch, &spot.part, &id)?;
                xml = scratch.get_str(&rels_path)?;
                patch::add_rel(
                    &mut out,
                    main,
                    &ty,
                    &patch::relative_target(main, &target),
                    false,
                )?;
                touched.insert(patch::rels_path(main));
            }
            let used = patch::rel_ids_used(&out.get_str(&spot.part)?)?;
            let kept: BTreeSet<String> = {
                let t = verify::parse(&xml)?;
                t.root_element()
                    .children()
                    .filter_map(|c| c.attribute("Id").map(str::to_string))
                    .collect()
            };
            if let Some(old) = &self.rels {
                let t = verify::parse(old)?;
                for c in t.root_element().children().filter(|c| c.is_element()) {
                    let id = c.attribute("Id").unwrap_or("");
                    if used.contains(id) && !kept.contains(id) {
                        xml = patch::append_child(&xml, &old[c.range()])?;
                        let target =
                            patch::resolve_target(&spot.part, c.attribute("Target").unwrap_or(""));
                        if out.get(&target).is_none()
                            && let Some(b) = now.package().get(&target)
                        {
                            let ctype =
                                patch::content_type(now.package(), &target).unwrap_or_default();
                            patch::add_part(&mut out, &target, b.to_vec(), &ctype)?;
                        }
                    }
                }
            }
            let empty = self.rels.is_none() && {
                let t = verify::parse(&xml)?;
                !t.root_element().children().any(|c| c.is_element())
            };
            if !empty && self.rels.as_deref() != Some(xml.as_str()) {
                if self.rels.is_none() {
                    patch::ensure_default(
                        &mut out,
                        "rels",
                        "application/vnd.openxmlformats-package.relationships+xml",
                    )?;
                    touched.insert(CONTENT_TYPES.to_string());
                }
                out.set(&rels_path, xml.into_bytes());
                touched.insert(rels_path);
            }
        }
        #[cfg(test)]
        TAMPER.with(|t| {
            if let Some(f) = t.get() {
                f(&mut out);
            }
        });
        check(now, &out, spot, first, new, &touched).map_err(|why| odd(&why))?;
        Document::open(&out.write()?).map(Ok)
    }
}

#[cfg(test)]
thread_local! {
    /// 测试用：核对之前改坏放回去的包
    static TAMPER: std::cell::Cell<Option<fn(&mut Package)>> = const { std::cell::Cell::new(None) };
}

// ---------- 核对 ----------

/// 一个容器里每段的字（`w:t`，不算删除的）
fn texts(n: Node) -> Vec<String> {
    paras(n)
        .map(|p| {
            p.descendants()
                .filter(|t| is(t, "t"))
                .filter_map(|t| t.text())
                .collect()
        })
        .collect()
}

/// 放回去以后的包：重新找容器，看见模块开头说的几条
fn check(
    old: &Document,
    new: &Package,
    spot: &Spot,
    first: Option<usize>,
    want: &str,
    touched: &BTreeSet<String>,
) -> std::result::Result<(), String> {
    let was = old.package();
    for name in was.names() {
        match new.get(name) {
            Some(b) if touched.contains(name) || Some(b) == was.get(name) => {}
            None if touched.contains(name) => {}
            None => return Err(format!("部件 {name} 不见了")),
            Some(_) => return Err(format!("部件 {name} 不该变")),
        }
    }
    if let Some(n) = new
        .names()
        .into_iter()
        .find(|n| was.get(n).is_none() && !touched.contains(*n))
    {
        return Err(format!("多了部件 {n}"));
    }
    let err = |e: Error| e.to_string();
    let (a, b) = (
        was.get_str(&spot.part).map_err(err)?,
        new.get_str(&spot.part).map_err(err)?,
    );
    let (ta, tb) = (
        verify::parse(&a).map_err(err)?,
        verify::parse(&b).map_err(err)?,
    );
    let find = |t: &Tree, src: &str| -> Option<Vec<(usize, usize)>> {
        let root = root_of(t, &spot.story)?;
        let Some(k) = first else {
            return Some(vec![inside(src, root)]);
        };
        let b = paras(root).nth(k - 1).and_then(box_of)?;
        let mut out = vec![inside(src, b)];
        if let Ok(Some(t)) = twin_of(b) {
            out.push(inside(src, t));
        }
        Some(out)
    };
    let (Some(ra), Some(rb)) = (find(&ta, &a), find(&tb, &b)) else {
        return Err("改完找不到这个容器".into());
    };
    if ra.len() != rb.len() {
        return Err("兼容副本不见了".into());
    }
    let outside = |src: &str, list: &[(usize, usize)]| -> Vec<String> {
        let mut list = list.to_vec();
        list.sort_unstable();
        let mut out = Vec::new();
        let mut at = 0;
        for (s, e) in list {
            out.push(src[at..s].to_string());
            at = e;
        }
        out.push(src[at..].to_string());
        out
    };
    if outside(&a, &ra) != outside(&b, &rb) {
        return Err("容器外面的内容变了".into());
    }
    if &b[rb[0].0..rb[0].1] != want {
        return Err("放回去的内容和改好的不一样".into());
    }
    let boxes = |t: &Tree, src: &str, r: &[(usize, usize)]| -> Vec<Vec<String>> {
        r.iter()
            .filter_map(|x| {
                let root = root_of(t, &spot.story)?;
                std::iter::once(root)
                    .chain(root.descendants().filter(|n| is(n, "txbxContent")))
                    .find(|n| inside(src, *n) == *x)
                    .map(texts)
            })
            .collect()
    };
    let (xa, xb) = (boxes(&ta, &a, &ra), boxes(&tb, &b, &rb));
    if let ([p, q], [r, s]) = (xa.as_slice(), xb.as_slice())
        && p == q
        && r != s
    {
        return Err("兼容副本和正本的字不一样了".into());
    }
    let root = root_of(&tb, &spot.story).ok_or("改完找不到这个容器")?;
    let here = match first {
        None => root,
        Some(k) => paras(root)
            .nth(k - 1)
            .and_then(box_of)
            .ok_or("改完找不到这个文本框")?,
    };
    if !here
        .children()
        .rfind(|c| c.is_element())
        .is_some_and(|c| is(&c, "p") || is(&c, "sdt"))
        && root_of(&ta, &spot.story).is_some_and(|r| {
            r.children()
                .rfind(|c| c.is_element())
                .is_none_or(|c| is(&c, "p"))
        })
    {
        return Err("最后一块不是段落了".into());
    }
    let count = |n: Node, names: &[&str]| {
        n.descendants()
            .filter(|d| names.iter().any(|x| is(d, x)))
            .count()
    };
    let marks = ["footnoteRef", "endnoteRef"];
    if let Some(r) = root_of(&ta, &spot.story)
        && count(r, &marks) != count(root, &marks)
    {
        return Err("脚注自己的编号不见了".into());
    }

    // 书签：成对，名字全包不重（兼容副本里的不算）
    let ids = |n: Node, tag: &str| -> Vec<String> {
        let mut v: Vec<String> = n
            .descendants()
            .filter(|d| is(d, tag))
            .filter_map(|d| d.attribute((NS_W, "id")).map(str::to_string))
            .collect();
        v.sort();
        v
    };
    for (start, end) in [
        ("bookmarkStart", "bookmarkEnd"),
        ("commentRangeStart", "commentRangeEnd"),
    ] {
        let before = root_of(&ta, &spot.story).is_none_or(|r| ids(r, start) == ids(r, end));
        if before && ids(root, start) != ids(root, end) {
            return Err(format!("{start} 和 {end} 不成对"));
        }
    }
    let names = |pkg: &Package| -> BTreeMap<String, usize> {
        let mut out: BTreeMap<String, usize> = BTreeMap::new();
        for part in crate::revisions::story_order(pkg, old.main_part()) {
            let Ok(x) = pkg.get_str(&part) else { continue };
            let Ok(t) = verify::parse(&x) else { continue };
            for n in t
                .descendants()
                .filter(|n| is(n, "bookmarkStart") && !in_fallback(*n))
            {
                if let Some(v) = n.attribute((NS_W, "name")) {
                    *out.entry(v.to_lowercase()).or_default() += 1;
                }
            }
        }
        out
    };
    let before = names(was);
    for (n, k) in names(new) {
        if k > 1 && k > before.get(&n).copied().unwrap_or(0) {
            return Err(format!("书签「{n}」重名了"));
        }
    }
    // 关系都指得到
    let known: BTreeSet<String> = relationships(new, &patch::rels_path(&spot.part))
        .into_iter()
        .filter(|r| {
            r.3 == "External" || new.get(&patch::resolve_target(&spot.part, &r.2)).is_some()
        })
        .map(|r| r.0)
        .collect();
    let old_used = patch::rel_ids_used(&a).map_err(err)?;
    for id in patch::rel_ids_used(&b).map_err(err)? {
        if !known.contains(&id) && !(old_used.contains(&id) && was.names() == new.names()) {
            return Err(format!("关系 {id} 指不到东西"));
        }
    }
    Ok(())
}

// ---------- 一批改动 ----------

/// 一个容器里的几处（`ops` 里的下标）
pub(crate) struct Group {
    pub(crate) spot: Spot,
    pub(crate) ops: Vec<usize>,
}

/// 按容器分组：正文先，再按部件；同一个容器里文本框在后
pub(crate) fn group(list: Vec<(usize, Spot)>) -> Vec<Group> {
    let mut out: Vec<Group> = Vec::new();
    for (k, spot) in list {
        match out
            .iter_mut()
            .find(|g| g.spot.story == spot.story && g.spot.boxed == spot.boxed)
        {
            Some(g) => g.ops.push(k),
            None => out.push(Group { spot, ops: vec![k] }),
        }
    }
    out.sort_by(|a, b| (&a.spot.story, a.spot.boxed).cmp(&(&b.spot.story, b.spot.boxed)));
    out
}

/// 工具在一个容器里做完的
pub(crate) struct Ran<T> {
    /// 一处都没做是空的
    pub(crate) bytes: Vec<u8>,
    pub(crate) changed: Vec<T>,
    pub(crate) rejected: Vec<Refused>,
    pub(crate) shifts: Vec<Shift>,
    pub(crate) warnings: Vec<String>,
    /// 要重算域
    pub(crate) renumber: bool,
}

/// 结果里的一项：里面的编号换成全文的
pub(crate) trait Item {
    fn op(&mut self) -> Option<&mut usize>;
    /// 换字里的编号
    fn rename(&mut self, names: &Names);
    /// 后面做的一个文本框改动挪了新文件里的编号
    fn moved(&mut self, _: &Moved) {}
}

/// 新文件里的编号怎么挪：`after` 以后的都加 `by`
pub(crate) struct Moved {
    pub(crate) what: Option<What>,
    pub(crate) after: usize,
    pub(crate) by: i64,
    pub(crate) para_after: usize,
    pub(crate) para_by: i64,
}

impl Moved {
    /// 第几个（表格、图片）
    pub(crate) fn number(&self, what: What, n: &mut usize) {
        if self.what == Some(what) && *n > self.after {
            *n = (*n as i64 + self.by).max(1) as usize;
        }
    }
    /// 段号
    pub(crate) fn para(&self, p: &mut usize) {
        if *p > self.para_after {
            *p = (*p as i64 + self.para_by).max(1) as usize;
        }
    }
}

/// 容器里的编号 → 全文的
pub(crate) struct Names<'a> {
    label: &'a str,
    ops: &'a [usize],
    /// 改之前、改之后前面各有几个
    pub(crate) old: Base,
    pub(crate) new: Base,
}

/// `ops` 里共用的几个位置字段（`word_edit` 的那几个）
macro_rules! place_of {
    ($o:expr) => {
        $crate::place::Place {
            place: $o.place,
            note: $o.note,
            id: $o.id,
            section: $o.section,
            kind: $o.kind,
        }
    };
}
pub(crate) use place_of;

impl Names<'_> {
    /// 「第 1 处」「表格 1」「图片 1」「超链接 1」换成全文的编号（引号里的字不动）；`new`：照改之后的数
    fn numbers(&self, s: &str, new: bool) -> String {
        static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let re = RE.get_or_init(|| {
            regex::Regex::new(r"(第 |表格 |图片 |超链接 )(\d+)( 处)?").expect("固定的正则")
        });
        let base = if new { self.new } else { self.old };
        let mut out = String::new();
        let mut depth = 0i32;
        let mut run = String::new();
        let flush = |run: &mut String, out: &mut String| {
            out.push_str(&re.replace_all(run, |c: &regex::Captures| {
                let n: usize = c[2].parse().unwrap_or(0);
                let tail = c.get(3).map_or("", |m| m.as_str());
                let n = match (&c[1], tail) {
                    ("第 ", " 处") => n
                        .checked_sub(1)
                        .and_then(|i| self.ops.get(i))
                        .map_or(n, |k| k + 1),
                    ("表格 ", _) => n + base.tables,
                    ("图片 ", _) => n + base.images,
                    ("超链接 ", _) => n + base.links,
                    _ => n,
                };
                format!("{}{n}{tail}", &c[1])
            }));
            run.clear();
        };
        for c in s.chars() {
            match c {
                '「' => {
                    if depth == 0 {
                        flush(&mut run, &mut out);
                    }
                    depth += 1;
                    out.push(c);
                }
                '」' if depth > 0 => {
                    depth -= 1;
                    out.push(c);
                }
                _ if depth > 0 => out.push(c),
                _ => run.push(c),
            }
        }
        flush(&mut run, &mut out);
        out
    }

    /// 给人看的一句：编号换成全文的，前面写上是哪个容器
    pub(crate) fn text(&self, s: &mut String, new: bool) {
        *s = self.numbers(s, new);
        self.prefix(s);
    }

    /// 只在前面写上是哪个容器
    pub(crate) fn prefix(&self, s: &mut String) {
        if !self.label.is_empty() && !s.starts_with(self.label) {
            *s = format!("{}：{s}", self.label);
        }
    }
}

/// 脚注、页眉页脚里段号的变化
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct ContainerShift {
    pub container: Container,
    /// 「脚注 2」
    #[serde(skip)]
    pub label: String,
    #[serde(flatten)]
    pub shift: Shift,
}

/// 见 [`ContainerShift`]：给模型看的一句；没变是 None
pub(crate) fn container_note(list: &[ContainerShift]) -> Option<String> {
    let mut labels: Vec<&str> = list.iter().map(|s| s.label.as_str()).collect();
    labels.dedup();
    let mut out: Vec<String> = Vec::new();
    for label in labels {
        let shifts: Vec<Shift> = list
            .iter()
            .filter(|s| s.label == label)
            .map(|s| s.shift)
            .collect();
        if let Some(n) = patch::shift_note(&shifts) {
            out.push(format!("{label}：{n}"));
        }
    }
    (!out.is_empty()).then(|| out.join("；"))
}

/// 一批做完的
pub(crate) struct Total<T> {
    /// 一处都没做是空的
    pub(crate) bytes: Vec<u8>,
    pub(crate) changed: Vec<T>,
    pub(crate) rejected: Vec<Refused>,
    pub(crate) shifts: Vec<Shift>,
    pub(crate) container_shifts: Vec<ContainerShift>,
    pub(crate) warnings: Vec<String>,
    pub(crate) parts: Vec<String>,
    pub(crate) fields: Vec<crate::fields::Change>,
}

/// 照做：`names` 是要换编号的几种东西；`refuse` 给一处的 op 名；`f` 在一个容器的临时文档上做这几处（`Base` 是这个
/// 容器前面各有几个，op 里的编号要减掉）。`f` 里的下标照 [`Group::ops`] 的先后从 0 起
pub(crate) fn run<T: Item>(
    st: &Stories,
    groups: Vec<Group>,
    of: &[What],
    refuse: impl Fn(usize) -> &'static str,
    cancel: &Cancel,
    mut f: impl FnMut(&Document, &Group, Base) -> Result<Ran<T>>,
) -> Result<Total<T>> {
    let mut total: Total<T> = Total {
        bytes: Vec::new(),
        changed: Vec::new(),
        rejected: Vec::new(),
        shifts: Vec::new(),
        container_shifts: Vec::new(),
        warnings: Vec::new(),
        parts: Vec::new(),
        fields: Vec::new(),
    };
    let mut now = st.doc.clone();
    let mut done = false;
    let mut renumber = false;
    let marks = if groups.iter().any(|g| !g.spot.is_main()) {
        crate::fields::bookmarks(st.doc)?
    } else {
        Vec::new()
    };
    let mut moved: HashMap<Story, Vec<Shift>> = HashMap::new();
    // 每项是哪个容器里做的
    let mut from: Vec<Story> = Vec::new();
    for g in groups {
        cancel.check()?;
        let spot = &g.spot;
        let old = st.base(spot, spot.boxed, of)?;
        let first = spot.boxed.map(|k| {
            let by: i64 = moved
                .get(&spot.story)
                .into_iter()
                .flatten()
                .filter(|s| s.after < k)
                .map(|s| s.by)
                .sum();
            (k as i64 + by).max(1) as usize
        });
        let names = |new: Base| Names {
            label: &spot.label,
            ops: &g.ops,
            old,
            new,
        };
        let local = |e: Error| match e {
            Error::BadRange(w) => {
                let mut w = w;
                names(old).text(&mut w, false);
                Error::BadRange(w)
            }
            e => e,
        };
        let (mut ran, next, new) = if spot.is_main() {
            let doc = Document::focused(
                now.package().clone(),
                now.main_part().to_string(),
                Focus::default(),
            );
            let ran = f(&doc, &g, old).map_err(local)?;
            let next = if ran.bytes.is_empty() {
                None
            } else {
                Some(Document::open(&ran.bytes)?)
            };
            (ran, next, old)
        } else {
            let inner = match spot.boxed {
                None => None,
                Some(k) => {
                    let tree = st.tree(&spot.part)?;
                    root_of(tree, &spot.story)
                        .and_then(|r| paras(r).nth(k - 1))
                        .and_then(box_of)
                        .map(|b| inside(st.src(&spot.part), b))
                        .map(|(a, b)| st.src(&spot.part)[a..b].to_string())
                }
            };
            let outer = Arc::new(Outer {
                doc: st.doc.clone(),
                reading: st.reading.clone(),
                at: st.at(spot),
                marks: marks.clone(),
                spot: spot.clone(),
            });
            let mut rejected_all = |(kind, mut why): Reject| {
                names(old).text(&mut why, false);
                for k in &g.ops {
                    total.rejected.push(Refused {
                        op: *k,
                        what: refuse(*k),
                        kind,
                        why: why.clone(),
                    });
                }
            };
            let p = match project(&now, spot, first, inner.as_deref(), outer)? {
                Ok(p) => p,
                Err(r) => {
                    rejected_all(r);
                    continue;
                }
            };
            let ran = f(&p.doc, &g, old).map_err(local)?;
            if ran.bytes.is_empty() {
                (ran, None, old)
            } else {
                match p.graft(&now, spot, first, &ran.bytes)? {
                    Ok(next) => {
                        let texts = Texts::of(&next);
                        let new = Stories::of(&next, &texts)?.base(spot, first, of)?;
                        (ran, Some(next), new)
                    }
                    Err(r) => {
                        rejected_all(r);
                        continue;
                    }
                }
            }
        };
        let names = names(new);
        for r in &mut ran.rejected {
            r.op = g.ops.get(r.op).copied().unwrap_or(r.op);
            names.text(&mut r.why, false);
        }
        total.rejected.append(&mut ran.rejected);
        for w in &mut ran.warnings {
            names.text(w, false);
        }
        let Some(next) = next else {
            continue;
        };
        if spot.shared.len() > 1 {
            ran.warnings.push(format!(
                "{}第 {} 节共用，改一次这几节都变",
                spot.label,
                spot.shared
                    .iter()
                    .map(|s| s.to_string())
                    .collect::<Vec<_>>()
                    .join("、")
            ));
        }
        for w in ran.warnings {
            if !total.warnings.contains(&w) {
                total.warnings.push(w);
            }
        }
        // 前面做的、排在这一处后面的，新文件里的编号跟着挪；段号只在同一个容器里挪
        if !spot.is_main() {
            let count = |doc: &Document| -> Result<i64> {
                let texts = Texts::of(doc);
                let s = Stories::of(doc, &texts)?;
                of.first().map_or(Ok(0), |w| Ok(s.list(*w)?.len() as i64))
            };
            let lines: i64 = ran.shifts.iter().map(|s| s.by).sum();
            let mut m = Moved {
                what: of.first().copied(),
                after: match of.first() {
                    Some(What::Table) => new.tables,
                    Some(What::Image) => new.images,
                    _ => new.links,
                },
                by: count(&next)? - count(&now)?,
                para_after: 0,
                para_by: 0,
            };
            for (item, story) in total.changed.iter_mut().zip(&from) {
                (m.para_after, m.para_by) = match first {
                    Some(k) if *story == spot.story => {
                        (k - 1, lines * if spot.twin.is_some() { 2 } else { 1 })
                    }
                    _ => (0, 0),
                };
                item.moved(&m);
            }
        }
        // 这个框自己前面的改动
        let lag = first.zip(spot.boxed).map(|(now, was)| Moved {
            what: None,
            after: 0,
            by: 0,
            para_after: 0,
            para_by: now as i64 - was as i64,
        });
        for mut item in ran.changed {
            if let Some(op) = item.op() {
                *op = g.ops.get(*op).copied().unwrap_or(*op);
            }
            item.rename(&names);
            if let Some(m) = &lag {
                item.moved(m);
            }
            total.changed.push(item);
            from.push(spot.story.clone());
        }
        let mut shifts = ran.shifts;
        if let (Some(k), Some(t)) = (spot.boxed, spot.twin) {
            let copy: Vec<Shift> = shifts
                .iter()
                .map(|s| Shift {
                    after: s.after + t - k,
                    by: s.by,
                })
                .collect();
            shifts.extend(copy);
        }
        moved
            .entry(spot.story.clone())
            .or_default()
            .extend(shifts.iter().copied());
        match &spot.container {
            None => total.shifts.extend(shifts),
            Some(c) => total
                .container_shifts
                .extend(shifts.into_iter().map(|shift| ContainerShift {
                    container: c.clone(),
                    label: spot.label.clone(),
                    shift,
                })),
        }
        renumber |= ran.renumber;
        now = next;
        done = true;
    }
    total.rejected.sort_by_key(|r| r.op);
    if !done {
        return Ok(total);
    }
    let (a, b) = (st.doc.package(), now.package());
    total.parts = a
        .names()
        .into_iter()
        .chain(b.names())
        .filter(|n| a.get(n) != b.get(n))
        .map(str::to_string)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    total.bytes = now.package().write()?;
    if renumber {
        cancel.check()?;
        let (bytes, fields) =
            crate::fields::after_edit(total.bytes, &mut total.parts, &mut total.warnings, cancel)?;
        total.bytes = bytes;
        total.fields = fields;
        total.parts.sort();
        total.parts.dedup();
    }
    Ok(total)
}

#[cfg(all(test, feature = "samples"))]
mod tests {
    use super::*;
    use crate::refs::{self, RefOp};
    use crate::table_edit::{self, TableOp};
    use serde_json::{Value, json};

    fn doc() -> Document {
        Document::open(&crate::samples::build_places(false).write().unwrap()).unwrap()
    }

    fn swap(pkg: &mut Package, part: &str, from: &str, to: &str, nth: usize) {
        let x = pkg.get_str(part).unwrap();
        let (at, _) = x.match_indices(from).nth(nth).unwrap();
        let new = format!("{}{to}{}", &x[..at], &x[at + from.len()..]);
        pkg.set(part, new.into_bytes());
    }

    /// 放回去以后改坏：都要拦下
    fn caught(f: fn(&mut Package), act: impl Fn() -> Result<()>) -> String {
        act().unwrap();
        TAMPER.with(|t| t.set(Some(f)));
        let e = act();
        TAMPER.with(|t| t.set(None));
        let e = e.expect_err("改坏了没拦下");
        assert_eq!(e.kind(), "verify_failed", "{e}");
        format!("{e:?}")
    }

    fn table(ops: Value) -> Result<()> {
        let ops: Vec<TableOp> = serde_json::from_value(ops).unwrap();
        table_edit::apply(&doc(), &ops, &Cancel::new()).map(|a| assert!(a.rejected.is_empty()))
    }

    fn link(ops: Value) -> Result<()> {
        let ops: Vec<RefOp> = serde_json::from_value(ops).unwrap();
        refs::apply(&doc(), &ops, &Cancel::new()).map(|a| assert!(a.rejected.is_empty()))
    }

    #[test]
    fn changes_outside_the_container_are_caught() {
        let note = || {
            table(
                json!([{"op": "set_cells", "table": 4, "cells": [{"row": 1, "col": 1, "text": "新"}]}]),
            )
        };
        // 另一条脚注、别的部件、正在改的这条里没说要改的字
        caught(
            |p| swap(p, "word/footnotes.xml", "第一条的第二段", "第一条的", 0),
            note,
        );
        caught(|p| swap(p, "word/header1.xml", "页眉文字", "页眉", 0), note);
        caught(
            |p| swap(p, "word/footnotes.xml", "第二条收尾", "第二条", 0),
            note,
        );
        // 脚注自己的编号没了
        caught(
            |p| swap(p, "word/footnotes.xml", "<w:footnoteRef/>", "", 1),
            note,
        );
    }

    #[test]
    fn the_copy_of_a_textbox_has_to_match() {
        let boxed = || {
            table(
                json!([{"op": "set_cells", "table": 2, "cells": [{"row": 1, "col": 1, "text": "新"}]}]),
            )
        };
        let why = caught(
            |p| swap(p, "word/document.xml", "框里第一段", "框里", 1),
            boxed,
        );
        assert!(why.contains("副本"), "{why}");
        // 框外面的正文
        caught(
            |p| swap(p, "word/document.xml", "结尾的一段", "结尾", 0),
            boxed,
        );
    }

    #[test]
    fn a_reference_to_the_wrong_target_is_caught() {
        let cite = || {
            link(
                json!([{"op": "add_cross_ref", "in": "footnote", "note": 1, "para": 2, "starts_with": "第一条的", "to": {"caption": "表 1"}}]),
            )
        };
        caught(
            |p| swap(p, "word/footnotes.xml", "REF _Ref500", "REF _Ref501", 0),
            cite,
        );
        // 书签放到了别处：显示的字对不上
        caught(|p| swap(p, "word/footnotes.xml", "表 1", "表 9", 0), cite);
        // 书签重名
        caught(
            |p| {
                swap(
                    p,
                    "word/footnotes.xml",
                    "<w:footnoteRef/></w:r>",
                    r#"<w:footnoteRef/></w:r><w:bookmarkStart w:id="900" w:name="_ref500"/><w:bookmarkEnd w:id="900"/>"#,
                    0,
                )
            },
            cite,
        );
    }
}
