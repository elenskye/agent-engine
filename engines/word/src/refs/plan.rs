//! 每处改动想好：定位、能不能做、要换哪几块字节、核对要什么。都按改之前的文档。

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use regex::Regex;
use roxmltree::{Document as Tree, Node, NodeId};

use super::check::{Expect as Look, Want};
use super::walk::{self, Walk};
use super::{CaptionRef, NoteRef, OpKind, Position, REL_LINK, RefOp, Show, Shown, same_name};
use crate::caption::{self, Caption, Kind, Seen};
use crate::document::Document;
use crate::dom::{in_fallback, wattr};
use crate::fields::{self, NumberMode};
use crate::focus;
use crate::images::Listing;
use crate::notes::{self, NoteKind};
use crate::package::relationships;
use crate::patch::{self, Analyzed, Expect, Piece, Shift, Side, find_nth, is};
use crate::read::{Container, Para, Reading};
use crate::xml::escape_attr;
use crate::{Error, NS_R, NS_W, Result, outline, verify};

/// 一处不行（错误种类，原因）或整次不行
pub(crate) enum Fail {
    Op(&'static str, String),
    All(Error),
}

type R<T> = std::result::Result<T, Fail>;

fn na(why: impl Into<String>) -> Fail {
    Fail::Op("not_editable", why.into())
}

fn br(why: impl Into<String>) -> Fail {
    Fail::Op("bad_range", why.into())
}

/// 一个部件里的一处替换：（部件，换哪几个字节，换成什么）
pub(crate) type PartPiece = (String, (usize, usize), String);

/// 想好的一处
pub(crate) struct Plan {
    pub(crate) op: usize,
    pub(crate) what: OpKind,
    /// 正文部件里的替换
    pub(crate) pieces: Vec<Piece>,
    /// 别的部件里的替换（部件、范围、新的字）
    pub(crate) other: Vec<(String, (usize, usize), String)>,
    /// 正文部件里元素个数的增减（`verify::story_of` 的种类）
    pub(crate) counts: Vec<(&'static str, i64)>,
    /// 可以变的 id 种类
    pub(crate) ids: Vec<&'static str>,
    /// 域代码变了
    pub(crate) fields: bool,
    /// 去掉、加上的整块 XML：照它们数个数
    pub(crate) tally: Vec<(String, String)>,
    /// 段里插的字（段，第几个字处，字）：交叉引用先写好的结果
    pub(crate) inserts: Vec<(usize, usize, String)>,
    /// 字不变、格式变了的段（套上、去掉链接样式）
    pub(crate) restyled: Option<usize>,
    /// 整段换成的字（改链接的字、连字删链接）
    pub(crate) retext: Option<(usize, String)>,
    /// 加的段：（插在改之前第几段后面，读出来的字，XML）
    pub(crate) added: Option<(usize, String, String)>,
    /// 删的段：（段，换成了空段）
    pub(crate) deleted: Option<(usize, bool)>,
    /// 超链接（开头的字节）改完的字
    pub(crate) over: Option<(usize, String)>,
    pub(crate) shift: Option<Shift>,
    /// 写好以后重算域
    pub(crate) renumber: bool,
    /// 新链接的关系（id、网址）
    pub(crate) rel_add: Option<(String, String)>,
    /// 可能没人用了的关系
    pub(crate) rel_drop: Option<String>,
    /// 用到「超链接」样式
    pub(crate) styled: bool,
    pub(crate) want: Want,
    pub(crate) warnings: Vec<String>,
    /// 用的书签名
    pub(crate) name: Option<String>,
    /// 只包书签的（[`RefOp::mark_only`]）：引用该显示的字
    pub(crate) text: Option<String>,
    pub(crate) base: String,
}

impl Plan {
    fn new(op: usize, what: OpKind, want: Want, base: String) -> Plan {
        Plan {
            op,
            what,
            pieces: Vec::new(),
            other: Vec::new(),
            counts: Vec::new(),
            ids: Vec::new(),
            fields: false,
            tally: Vec::new(),
            inserts: Vec::new(),
            restyled: None,
            retext: None,
            added: None,
            deleted: None,
            over: None,
            shift: None,
            renumber: false,
            rel_add: None,
            rel_drop: None,
            styled: false,
            want,
            warnings: Vec::new(),
            name: None,
            text: None,
            base,
        }
    }
}

/// 一张表格
struct TableAt<'a> {
    node: Node<'a, 'a>,
    first: usize,
    last: usize,
    textbox: bool,
    revised: bool,
}

/// 新书签（这一批里加的）：名字 → （段，包着的字）
struct NewMark {
    para: usize,
    text: String,
}

/// 要补的样式：（样式部件，id，前缀，默认字符样式）
type NewStyle = (String, String, String, Option<String>);

/// 「超链接 N」：节点、所在段、段、拆开的段、字的范围
type LinkAt<'a> = (Node<'a, 'a>, usize, &'a Para, Analyzed, (usize, usize));

pub(crate) struct Cx<'a> {
    pub(crate) doc: &'a Document,
    pub(crate) reading: &'a Reading,
    pub(crate) main: &'a str,
    pub(crate) src: &'a str,
    tree: &'a Tree<'a>,
    w: String,
    r: Option<String>,
    /// 包一段 XML 数个数用的开头、结尾
    wrap: (String, String),
    ps: Vec<Node<'a, 'a>>,
    para_of: HashMap<NodeId, usize>,
    walk: Walk,
    seen: Vec<Seen>,
    /// 加了题注以后的（一批里接着编号）
    seen_now: Vec<Seen>,
    tables: Vec<TableAt<'a>>,
    images: Listing,
    marks: Vec<fields::Bookmark>,
    taken: Vec<String>,
    ids: patch::Ids,
    numbers: Option<BTreeMap<usize, crate::wordcount::Number>>,
    notes: Option<notes::Numbers>,
    /// 文档里「超链接」字符样式的 id
    link_style: Option<String>,
    /// 没有时要补的：（样式部件，id，前缀，默认字符样式）
    new_style: Option<NewStyle>,
    rel_ids: BTreeSet<String>,
    new_marks: HashMap<String, NewMark>,
    formulas: Option<Vec<crate::math::Formula>>,
    math_marks: HashMap<(usize, usize), String>,
    cap_marks: HashMap<(usize, usize, usize), String>,
    note_marks: HashMap<(NoteKind, String), String>,
    deleted_marks: HashSet<String>,
    deleted_caps: BTreeSet<usize>,
    seed: u64,
    /// 这一批前面的 add_caption 加的题注（后面的 add_cross_ref 能引用）
    new_caps: Vec<NewCap>,
    /// 这一批加的题注上要包的书签：第几处 add_caption →（第几个字到第几个字，id，名字）
    cap_wraps: BTreeMap<usize, Vec<(usize, usize, i64, String)>>,
    /// 这一批里有 add_caption（引用找不到题注时提示 add_caption 要写在前面）
    pub(crate) adds_caption: bool,
}

/// 这一批里加的一个题注
#[derive(Clone)]
struct NewCap {
    /// 第几处改动
    op: usize,
    /// 加在改之前第几段后面
    at: usize,
    seen: Seen,
}

/// rPr 原文套上字符样式 `sid`（已有的 rStyle 换掉）
fn styled_rpr(w: &str, rpr: &str, sid: &str) -> String {
    let tag = format!(r#"<{w}:rStyle {w}:val="{}"/>"#, escape_attr(sid));
    if rpr.trim().is_empty() || rpr.trim_end().ends_with("/>") && !rpr.contains("</") {
        return format!("<{w}:rPr>{tag}</{w}:rPr>");
    }
    let re = Regex::new(&format!(r#"<{}:rStyle\b[^>]*/>"#, regex::escape(w))).expect("拼的正则");
    if re.is_match(rpr) {
        return re.replacen(rpr, 1, regex::NoExpand(&tag)).into_owned();
    }
    match rpr.find('>') {
        Some(i) => format!("{}{tag}{}", &rpr[..=i], &rpr[i + 1..]),
        None => rpr.to_string(),
    }
}

/// 题注段里几处的位置（段内第几个字）：标签开头、编号开头、编号结尾、字的结尾
struct Span {
    start: usize,
    num: usize,
    end_num: usize,
    end: usize,
}

fn cap_span(plain: &[char], s: &Seen) -> Option<Span> {
    let blank = |c: char| c.is_whitespace() || c == '\u{3000}' || c == '\u{a0}';
    let start = plain.iter().take_while(|c| blank(**c)).count();
    let label: Vec<char> = s.label.chars().collect();
    if !plain[start..].starts_with(&label) {
        return None;
    }
    let mut j = start + label.len();
    while j < plain.len() && blank(plain[j]) {
        j += 1;
    }
    let number: Vec<char> = s.number.chars().collect();
    let shown: Vec<char> = plain[j..]
        .iter()
        .map(|c| if *c == '\u{2011}' { '-' } else { *c })
        .take(number.len())
        .collect();
    if shown != number {
        return None;
    }
    let mut end = plain.len();
    while end > j + number.len() && blank(plain[end - 1]) {
        end -= 1;
    }
    Some(Span {
        start,
        num: j,
        end_num: j + number.len(),
        end,
    })
}

/// 说法（「图 3」「表 2-1」）对得上的题注
pub(crate) fn named<'s>(s: &str, seen: &'s [Seen]) -> std::result::Result<Vec<&'s Seen>, String> {
    let Some((label, number)) = caption::recognize(s.trim()).or_else(|| {
        // 文档里别的标签（「代码 1」）：按已有题注的标签认
        seen.iter().find_map(|x| {
            let rest = s.trim().strip_prefix(x.label.as_str())?;
            let n = rest.trim();
            (!n.is_empty()).then(|| (x.label.clone(), n.to_string()))
        })
    }) else {
        return Err(format!(
            "「{s}」认不出是哪个题注：写「图 3」「表 2-1」这样的，或写题注所在的段号"
        ));
    };
    let kind = caption::kind_of(&label);
    Ok(seen
        .iter()
        .filter(|x| {
            (match kind {
                Kind::Other => x.label == label,
                k => x.kind == k,
            }) && x.number == number
        })
        .collect())
}

const BLOCK_DELETE: &[&str] = &[
    "commentRangeStart",
    "commentRangeEnd",
    "commentReference",
    "footnoteReference",
    "endnoteReference",
    "drawing",
    "pict",
    "object",
    "sectPr",
];

/// 超链接里只有字（run、字、制表符、换行、校对标记）
fn plain_link(n: Node) -> Option<&'static str> {
    for d in n.descendants().skip(1).filter(|d| d.is_element()) {
        if d.ancestors()
            .take_while(|a| a.id() != n.id())
            .any(|a| is(&a, "rPr"))
        {
            continue;
        }
        if d.tag_name().namespace() == Some(crate::NS_M) {
            return Some("公式");
        }
        if d.tag_name().namespace() != Some(NS_W) {
            return Some("图片或对象");
        }
        let what = match d.tag_name().name() {
            "r"
            | "rPr"
            | "t"
            | "tab"
            | "br"
            | "cr"
            | "proofErr"
            | "lastRenderedPageBreak"
            | "noBreakHyphen"
            | "softHyphen" => continue,
            "fldChar" | "instrText" | "fldSimple" => "域",
            "footnoteReference" | "endnoteReference" => "脚注",
            "commentRangeStart" | "commentRangeEnd" | "commentReference" => "批注",
            "bookmarkStart" | "bookmarkEnd" => "书签",
            "drawing" | "pict" | "object" => "图片或对象",
            "ins" | "del" | "moveFrom" | "moveTo" => "修订",
            _ => "别的东西",
        };
        return Some(what);
    }
    None
}

impl<'a> Cx<'a> {
    pub(crate) fn new(
        doc: &'a Document,
        reading: &'a Reading,
        main: &'a str,
        src: &'a str,
        tree: &'a Tree<'a>,
    ) -> Result<Cx<'a>> {
        let root = tree.root_element();
        let w = root
            .lookup_prefix(NS_W)
            .filter(|p| !p.is_empty())
            .unwrap_or("w")
            .to_string();
        let r = root
            .lookup_prefix(NS_R)
            .filter(|p| !p.is_empty())
            .map(String::from);
        let open_end = patch::start_tag_end(src, root);
        let qname: String = src[root.range().start + 1..]
            .chars()
            .take_while(|c| !c.is_whitespace() && *c != '/' && *c != '>')
            .collect();
        let head = &src[root.range().start..open_end];
        let head = if head.ends_with("/>") {
            format!("{}>", head.trim_end_matches("/>"))
        } else {
            head.to_string()
        };
        let wrap = (
            format!("{head}<{w}:body>"),
            format!("</{w}:body></{qname}>"),
        );
        let ps = patch::body_paras(tree);
        if ps.len() < reading.paras.len() {
            return Err(Error::BadDoc("正文的段落数对不上，没法定位".into()));
        }
        let para_of: HashMap<NodeId, usize> = ps
            .iter()
            .enumerate()
            .map(|(i, p)| (p.id(), i + 1))
            .collect();
        let walk = walk::plain(src).map_err(|e| e.in_part(main))?;
        let all_seen = caption::scan(doc)?;
        // 目录、图表目录这类域里认出来的「题注」不算
        let seen: Vec<Seen> = all_seen
            .iter()
            .filter(|s| {
                !reading.paras[s.para - 1]
                    .fixed
                    .is_some_and(|f| f.starts_with("域"))
            })
            .cloned()
            .collect();
        let mut tables = Vec::new();
        if let Some(body) = tree.descendants().find(|n| is(n, "body")) {
            for t in body.descendants().filter(|n| is(n, "tbl")) {
                let paras: Vec<usize> = t
                    .descendants()
                    .filter(|p| is(p, "p"))
                    .filter_map(|p| para_of.get(&p.id()).copied())
                    .collect();
                tables.push(TableAt {
                    node: t,
                    first: paras.first().copied().unwrap_or(0),
                    last: paras.last().copied().unwrap_or(0),
                    textbox: t.ancestors().any(|a| is(&a, "txbxContent")),
                    revised: notes::revised(t),
                });
            }
        }
        let (images, _) = crate::images::list_with(doc, reading)?;
        let marks = fields::bookmarks(doc)?;
        let far = doc.focus().and_then(|f| f.outer.as_ref());
        let taken: Vec<String> = marks
            .iter()
            .chain(far.iter().flat_map(|o| &o.marks))
            .map(|b| b.name.clone())
            .collect();
        let pkg = doc.package();
        let rel_ids: BTreeSet<String> = relationships(pkg, &patch::rels_path(main))
            .into_iter()
            .map(|r| r.0)
            .collect();
        let (link_style, new_style) = link_style(doc, main)?;
        let seed = src.len() as u64;
        Ok(Cx {
            doc,
            reading,
            main,
            src,
            tree,
            w,
            r,
            wrap,
            ps,
            para_of,
            walk,
            seen_now: all_seen,
            seen,
            tables,
            images,
            marks,
            taken,
            ids: patch::Ids::of(pkg),
            numbers: None,
            notes: None,
            link_style,
            new_style,
            rel_ids,
            new_marks: HashMap::new(),
            formulas: None,
            math_marks: HashMap::new(),
            cap_marks: HashMap::new(),
            note_marks: HashMap::new(),
            deleted_marks: HashSet::new(),
            deleted_caps: BTreeSet::new(),
            seed,
            new_caps: Vec::new(),
            cap_wraps: BTreeMap::new(),
            adds_caption: false,
        })
    }

    /// 一段 XML 去掉、加上以后正文部件里各种元素个数的变化
    pub(crate) fn tally(&self, ex: &mut Expect, removed: &str, inserted: &str) -> Result<()> {
        let story = |x: &str| verify::story_of(&format!("{}{x}{}", self.wrap.0, self.wrap.1));
        let (a, b) = (story(inserted)?, story(removed)?);
        let keys: BTreeSet<&String> = a.counts.keys().chain(b.counts.keys()).collect();
        for key in keys {
            let d =
                *a.counts.get(key).unwrap_or(&0) as i64 - *b.counts.get(key).unwrap_or(&0) as i64;
            ex.count(self.main, key, d);
        }
        for key in a.ids.keys().chain(b.ids.keys()) {
            ex.ids.insert(key.clone());
        }
        ex.fields |= !a.field_codes.is_empty() || !b.field_codes.is_empty();
        ex.math |= !a.math.is_empty() || !b.math.is_empty();
        Ok(())
    }

    // ---------- 打架 ----------

    /// 几处改动互相打架的：整次 `bad_range`
    pub(crate) fn conflicts(&mut self, ops: &[RefOp]) -> Result<()> {
        let fight = |a: usize, b: usize, why: &str| {
            Err(Error::BadRange(format!(
                "第 {} 处和第 {} 处打架：{why}，分两次改",
                a + 1,
                b + 1
            )))
        };
        let mut caps: BTreeMap<usize, usize> = BTreeMap::new();
        let mut gone: HashMap<String, usize> = HashMap::new();
        let mut born: HashMap<String, usize> = HashMap::new();
        let mut links: BTreeMap<usize, usize> = BTreeMap::new();
        let mut targets: BTreeMap<(bool, usize), usize> = BTreeMap::new();
        for (k, o) in ops.iter().enumerate() {
            match o.op {
                Some(OpKind::DeleteCaption) => {
                    if let Some(p) = o.para
                        && let Some(a) = caps.insert(p, k)
                    {
                        return fight(a, k, &format!("都在删第 {p} 段的题注"));
                    }
                }
                Some(OpKind::DeleteBookmark) => {
                    let n = o.bookmark.as_deref().unwrap_or("").trim().to_lowercase();
                    if let Some(a) = gone.insert(n, k) {
                        return fight(a, k, "删同一个书签");
                    }
                }
                Some(OpKind::Bookmark) => {
                    let n = o.bookmark.as_deref().unwrap_or("").to_lowercase();
                    if let Some(a) = born.insert(n, k) {
                        return fight(a, k, "加了同名的书签");
                    }
                }
                Some(OpKind::EditLink | OpKind::DeleteLink) => {
                    if let Some(l) = o.link
                        && let Some(a) = links.insert(l, k)
                    {
                        return fight(a, k, &format!("都在改超链接 {l}"));
                    }
                }
                Some(OpKind::Caption) => {
                    let key = (o.table.is_some(), o.table.or(o.image).unwrap_or(0));
                    if let Some(a) = targets.insert(key, k) {
                        return fight(a, k, "给同一张表或图加了两次题注");
                    }
                }
                _ => {}
            }
        }
        for (k, o) in ops.iter().enumerate() {
            let in_gone = |name: &str| gone.get(&name.trim().to_lowercase()).copied();
            if let Some(p) = o.para
                && matches!(
                    o.op,
                    Some(OpKind::Bookmark | OpKind::CrossRef | OpKind::Link)
                )
                && let Some(&a) = caps.get(&p)
            {
                return fight(a, k, &format!("第 {p} 段的题注删了，又在那一段里改"));
            }
            match o.op {
                Some(OpKind::Bookmark) => {
                    if let Some(a) = in_gone(o.bookmark.as_deref().unwrap_or("")) {
                        return fight(a, k, "删了书签又加同名的");
                    }
                }
                Some(OpKind::CrossRef) => {
                    let to = o.to.clone().unwrap_or_default();
                    if let Some(b) = &to.bookmark
                        && let Some(a) = in_gone(b)
                    {
                        return fight(a, k, &format!("删了书签「{b}」又引用它"));
                    }
                    if let Some(c) = &to.caption
                        && let Ok(s) = self.find_caption(c)
                        && let Some(&a) = caps.get(&s.para)
                    {
                        return fight(a, k, &format!("删了第 {} 段的题注又引用它", s.para));
                    }
                }
                Some(OpKind::Link | OpKind::EditLink) => {
                    if let Some(b) = &o.bookmark
                        && let Some(a) = in_gone(b)
                    {
                        return fight(a, k, &format!("删了书签「{b}」又链接到它"));
                    }
                    if let Some(l) = o.link
                        && let Some(link) = self.walk.numbered_links().get(l.wrapping_sub(1))
                        && let Some(&a) = caps.get(&link.para)
                    {
                        return fight(
                            a,
                            k,
                            &format!("删了第 {} 段的题注又改里面的超链接", link.para),
                        );
                    }
                }
                _ => {}
            }
        }
        self.deleted_marks = gone.into_keys().collect();
        self.deleted_caps = caps.into_keys().collect();
        Ok(())
    }

    // ---------- 定位 ----------

    /// 能改的正文、表格里的段
    fn editable(&self, info: &Para, p: Node) -> R<()> {
        match info.container {
            Container::Body | Container::Table { .. } => {}
            Container::TextBox => {
                return Err(na(format!("{}：文本框里的不改", info.label)));
            }
            _ => return Err(na(format!("{}不在正文或表格里", info.label))),
        }
        match info.closed() {
            None | Some("空段" | "只有图片" | "只有公式对象" | "表格里的表格") => {
            }
            Some("修订") => {
                return Err(na(format!(
                    "{}里有修订，请先用 word_revise 接受或拒绝修订",
                    info.label
                )));
            }
            Some(why) => return Err(na(format!("{}是{why}，这里不改；换一段", info.label))),
        }
        if let Some(why) = p.ancestors().skip(1).find_map(|a| {
            if is(&a, "txbxContent") {
                Some("文本框")
            } else if is(&a, "sdtContent") {
                Some("内容控件")
            } else if ["ins", "del", "moveFrom", "moveTo"]
                .iter()
                .any(|r| is(&a, r))
            {
                Some("修订")
            } else {
                None
            }
        }) {
            return Err(na(format!("{}在{why}里，不改", info.label)));
        }
        if notes::revised(p) {
            return Err(na(format!(
                "{}里有修订，请先用 word_revise 接受或拒绝修订",
                info.label
            )));
        }
        if info.copy || in_fallback(p) {
            return Err(na(format!("{}是兼容副本，改它的正本", info.label)));
        }
        Ok(())
    }

    /// 段落编号 + 开头定位、能改、拆开
    fn para(&self, para: usize, starts: &str) -> R<(&'a Para, Node<'a, 'a>, Analyzed)> {
        let info = patch::locate(self.reading, para, starts).map_err(|(k, w)| Fail::Op(k, w))?;
        let p = self.ps[para - 1];
        self.editable(info, p)?;
        let a = Analyzed::of(self.src, p);
        if a.plain.iter().collect::<String>() != info.plain {
            return Err(na(format!("{}的字和读出来的对不上，没法定位", info.label)));
        }
        Ok((info, p, a))
    }

    fn spot(a: &Analyzed, info: &Para, text: &str, nth: usize) -> R<usize> {
        find_nth(&a.plain, text, nth).map_err(|seen| {
            br(if seen == 0 {
                format!(
                    "{}里没有「{text}」：照 word_read 读出的字原样抄（不带 ** 这类格式标记）",
                    info.label
                )
            } else {
                format!("{}里「{text}」只有 {seen} 处", info.label)
            })
        })
    }

    fn new_name(&mut self) -> String {
        self.seed = self.seed.wrapping_add(1);
        let name = fields::ref_name(&self.taken, self.seed);
        self.taken.push(name.clone());
        name
    }

    fn mark_xml(&self, id: i64, name: &str) -> (String, String) {
        let w = &self.w;
        (
            format!(
                r#"<{w}:bookmarkStart {w}:id="{id}" {w}:name="{}"/>"#,
                escape_attr(name)
            ),
            format!(r#"<{w}:bookmarkEnd {w}:id="{id}"/>"#),
        )
    }

    fn taken(&self, name: &str) -> bool {
        self.taken.iter().any(|t| same_name(t, name))
    }

    fn gone(&self, name: &str) -> bool {
        self.deleted_marks.contains(&name.trim().to_lowercase())
    }

    /// 题注：说法（「图 3」）或段号
    pub(crate) fn find_caption(&self, c: &CaptionRef) -> std::result::Result<Seen, String> {
        match c {
            CaptionRef::Para(n) => {
                self.seen
                    .iter()
                    .find(|s| s.para == *n)
                    .cloned()
                    .ok_or_else(|| {
                        format!("第 {n} 段不是题注（认的是「表 2」「图 3-1」这类开头的短段）")
                    })
            }
            CaptionRef::Name(s) if s.trim().parse::<usize>().is_ok() => {
                self.find_caption(&CaptionRef::Para(s.trim().parse().unwrap_or(0)))
            }
            CaptionRef::Name(s) => {
                let hits = named(s, &self.seen)?;
                match hits.as_slice() {
                    [one] => Ok((*one).clone()),
                    [] if self.adds_caption => Err(format!(
                        "文档里没有「{s}」：这一批加的题注，add_caption 要写在引用它的 add_cross_ref 前面"
                    )),
                    [] => {
                        let have: Vec<String> = self
                            .seen
                            .iter()
                            .take(8)
                            .map(|x| format!("{} {}（第 {} 段）", x.label, x.number, x.para))
                            .collect();
                        Err(if have.is_empty() {
                            format!("文档里没有「{s}」：一个题注都没认出来")
                        } else {
                            format!("文档里没有「{s}」：有的是 {}", have.join("、"))
                        })
                    }
                    many => Err(format!(
                        "「{s}」有 {} 个（第 {} 段）：写段号",
                        many.len(),
                        many.iter()
                            .map(|x| x.para.to_string())
                            .collect::<Vec<_>>()
                            .join("、")
                    )),
                }
            }
        }
    }

    /// 这一批前面的 add_caption 加的题注（只认说法「图 3」）：没有是 `None`
    fn new_caption(&self, c: &CaptionRef) -> Option<std::result::Result<NewCap, String>> {
        let CaptionRef::Name(s) = c else {
            return None;
        };
        let s = s.trim();
        let (label, number) = caption::recognize(s).or_else(|| {
            self.new_caps.iter().find_map(|x| {
                let n = s.strip_prefix(x.seen.label.as_str())?.trim();
                (!n.is_empty()).then(|| (x.seen.label.clone(), n.to_string()))
            })
        })?;
        let kind = caption::kind_of(&label);
        let hits: Vec<&NewCap> = self
            .new_caps
            .iter()
            .filter(|x| {
                (match kind {
                    Kind::Other => x.seen.label == label,
                    k => x.seen.kind == k,
                }) && x.seen.number == number
            })
            .collect();
        match hits.as_slice() {
            [] => None,
            [one] => Some(Ok((*one).clone())),
            many => Some(Err(format!(
                "这一次加了 {} 个「{s}」，引用哪个说不清",
                many.len()
            ))),
        }
    }

    /// 引用这一批加的题注：在要插的题注里包书签（写的时候补，见 [`Cx::wrap_new_captions`]）。
    /// 交回（书签名字，引用的字）；`name` 是别的容器里的引用已经定好的名字
    fn wrap_new(&mut self, n: &NewCap, show: Show, name: Option<&str>) -> R<(String, String)> {
        let plain: Vec<char> = n.seen.plain.chars().collect();
        let span = cap_span(&plain, &n.seen).ok_or_else(|| {
            na(format!(
                "这一次加的题注「{}」认不出标签和编号在哪，请用户在 Word 里插交叉引用",
                outline::snippet(&n.seen.plain, 20)
            ))
        })?;
        let (from, to) = match show {
            Show::Number => (span.num, span.end_num),
            Show::Text => (span.start, span.end),
            _ => (span.start, span.end_num),
        };
        let text: String = plain[from..to].iter().collect();
        let have = self
            .cap_wraps
            .get(&n.op)
            .and_then(|l| l.iter().find(|x| x.0 == from && x.1 == to))
            .map(|x| x.3.clone())
            .filter(|_| name.is_none());
        let name = match have {
            Some(name) => name,
            None => {
                let name = name.map_or_else(|| self.new_name(), String::from);
                let id = self.ids.bookmark();
                self.cap_wraps
                    .entry(n.op)
                    .or_default()
                    .push((from, to, id, name.clone()));
                name
            }
        };
        Ok((name, text))
    }

    /// 引用文档里已有的题注：标签和编号外包隐藏书签（已有就用）。交回（书签名字，引用的字，题注在引用的上方，说明）
    fn mark_caption(
        &mut self,
        s: Seen,
        show: Show,
        para: usize,
        plan: &mut Plan,
    ) -> R<(String, String, bool, String)> {
        if s.para == para && show == Show::AboveBelow {
            return Err(br("引用和题注在同一段，上方下方说不清"));
        }
        let cp = self.ps[s.para - 1];
        let cinfo = &self.reading.paras[s.para - 1];
        let ca = Analyzed::of(self.src, cp);
        let span = cap_span(&ca.plain, &s).ok_or_else(|| {
            na(format!(
                "题注「{}」认不出标签和编号在哪，请用户在 Word 里插交叉引用",
                outline::snippet(&s.plain, 20)
            ))
        })?;
        let (from, to_) = match show {
            Show::Number => (span.num, span.end_num),
            Show::Text => (span.start, span.end),
            _ => (span.start, span.end_num),
        };
        let text: String = ca.plain[from..to_].iter().collect();
        let have = self
            .marks
            .iter()
            .filter(|b| b.part == self.main && b.para == Some(s.para) && !b.spans && b.text == text)
            .min_by_key(|b| !b.hidden)
            .map(|b| b.name.clone());
        let name = match have.or_else(|| self.cap_marks.get(&(s.para, from, to_)).cloned()) {
            Some(n) => n,
            None => {
                self.editable(cinfo, cp)?;
                if ca.plain.iter().collect::<String>() != cinfo.plain {
                    return Err(na(format!(
                        "题注{}的字和读出来的对不上，没法包书签",
                        cinfo.label
                    )));
                }
                let name = self.new_name();
                let id = self.ids.bookmark();
                let pieces = fields::wrap_bookmark(&ca, self.src, &self.w, from, to_, id, &name)
                    .map_err(na)?;
                plan.pieces.extend(pieces);
                plan.counts.push(("书签", 1));
                plan.ids.push("书签");
                self.cap_marks.insert((s.para, from, to_), name.clone());
                name
            }
        };
        if self.gone(&name) {
            return Err(Fail::All(Error::BadRange(format!(
                "题注「{}」的书签「{name}」这一次删了，又引用它：分两次改",
                outline::snippet(&s.plain, 20)
            ))));
        }
        let target = format!("「{} {}」（第 {} 段）", s.label, s.number, s.para);
        Ok((name, text, s.para < para, target))
    }

    /// 这一批加的题注上补后面的交叉引用要的书签：改 add_caption 要插的 XML（个数照新的 XML 数）
    pub(crate) fn wrap_new_captions(&self, plans: &mut [Plan]) -> Result<()> {
        for p in plans.iter_mut().filter(|p| p.what == OpKind::Caption) {
            let (Some(list), Some(added)) = (self.cap_wraps.get(&p.op), p.added.as_mut()) else {
                continue;
            };
            let mut xml = added.2.clone();
            for (from, to, id, name) in list {
                xml = self.wrap_in(&xml, *from, *to, *id, name)?;
            }
            added.2 = xml.clone();
            if let Some(piece) = p.pieces.first_mut() {
                piece.text = xml.clone();
            }
            if let Some(t) = p.tally.first_mut() {
                t.1 = xml;
            }
        }
        Ok(())
    }

    /// 一段新写的题注 XML 里第 `from` 到第 `to` 个字外包书签
    fn wrap_in(&self, xml: &str, from: usize, to: usize, id: i64, name: &str) -> Result<String> {
        let (head, tail) = &self.wrap;
        let wrapped = format!("{head}{xml}{tail}");
        let tree = outline::parse(&wrapped)?;
        let fail = || Error::BadRange("这一次加的题注没法包书签，引用它请分两次调".into());
        let p = tree.descendants().find(|n| is(n, "p")).ok_or_else(fail)?;
        let a = Analyzed::of(&wrapped, p);
        let pieces =
            fields::wrap_bookmark(&a, &wrapped, &self.w, from, to, id, name).map_err(|_| fail())?;
        let mut pkg = crate::package::Package::new();
        pkg.set("x", wrapped.clone().into_bytes());
        let mut batch = patch::Batch::default();
        batch.extend("x", 0, pieces);
        let out = batch.write(&pkg)?.pop().map(|x| x.1).ok_or_else(fail)?;
        out.strip_prefix(head.as_str())
            .and_then(|x| x.strip_suffix(tail.as_str()))
            .map(String::from)
            .ok_or_else(fail)
    }

    // ---------- 每处 ----------

    pub(crate) fn plan(&mut self, k: usize, o: &RefOp) -> R<Plan> {
        match o.op.unwrap_or(OpKind::DeleteLink) {
            OpKind::Caption => self.caption(k, o),
            OpKind::DeleteCaption => self.delete_caption(k, o),
            OpKind::Bookmark => self.bookmark(k, o),
            OpKind::DeleteBookmark => self.delete_bookmark(k, o),
            OpKind::CrossRef => self.cross_ref(k, o),
            OpKind::Link => self.link(k, o),
            OpKind::EditLink => self.edit_link(k, o),
            OpKind::DeleteLink => self.delete_link(k, o),
        }
    }

    /// 紧挨在表格上面、下面的题注
    fn table_caption(&self, t: &TableAt) -> Option<&Seen> {
        let at = |n: Option<Node>, below: bool| {
            let n = n.filter(|n| is(n, "p"))?;
            let para = *self.para_of.get(&n.id())?;
            self.seen.iter().find(|s| s.para == para).filter(|s| {
                if below {
                    s.kind == Kind::Table
                } else {
                    s.kind != Kind::Figure
                }
            })
        };
        at(t.node.prev_sibling_element(), false).or_else(|| at(t.node.next_sibling_element(), true))
    }

    fn caption(&mut self, k: usize, o: &RefOp) -> R<Plan> {
        let (default_label, at, byte, what, pos) = if let Some(n) = o.table {
            let Some(t) = self.tables.get(n - 1) else {
                return Err(br(format!(
                    "没有表格 {n}：文档里一共 {} 个表格",
                    self.tables.len()
                )));
            };
            if t.textbox {
                return Err(na(format!("表格 {n} 在文本框里，文本框里的不加题注")));
            }
            if t.revised {
                return Err(na(format!(
                    "表格 {n} 里有修订，请先用 word_revise 接受或拒绝修订"
                )));
            }
            if in_fallback(t.node) || t.first == 0 {
                return Err(na(format!("表格 {n} 写法少见，请用户在 Word 里加题注")));
            }
            if let Some(s) = self.table_caption(t) {
                return Err(br(format!(
                    "表格 {n} 已经有题注了：第 {} 段「{}」",
                    s.para,
                    outline::snippet(&s.plain, 30)
                )));
            }
            let pos = o.position.unwrap_or(Position::Above);
            let r = t.node.range();
            match pos {
                Position::Above => ("表", t.first - 1, r.start, format!("表格 {n}"), pos),
                Position::Below => ("表", t.last, r.end, format!("表格 {n}"), pos),
            }
        } else {
            let n = o.image.unwrap_or(0);
            let Some(img) = self.images.images.get(n - 1) else {
                return Err(br(format!(
                    "没有图片 {n}：文档里一共 {} 张图片（word_outline 列着）",
                    self.images.images.len()
                )));
            };
            if !matches!(img.container, Container::Body | Container::Table { .. }) {
                return Err(na(format!(
                    "图片 {n} 在{}，只给正文和表格里的图片补题注",
                    img.label
                )));
            }
            if let Some(why) = img.fixed {
                return Err(na(format!("图片 {n} {why}，不补题注")));
            }
            if img.kind != "inline" {
                return Err(na(format!(
                    "图片 {n} 是浮动的（环绕文字），Word 给它的题注放在文本框里，这里不补；请用户在 Word 里加"
                )));
            }
            if let Some(c) = &img.caption {
                return Err(br(format!(
                    "图片 {n} 已经有图题了：「{}」",
                    outline::snippet(c, 30)
                )));
            }
            let p = self.ps[img.para - 1];
            let info = &self.reading.paras[img.para - 1];
            if info.copy || in_fallback(p) || notes::revised(p) {
                return Err(na(format!(
                    "图片 {n} 所在的段有修订或是兼容副本，请先接受或拒绝修订"
                )));
            }
            if p.ancestors().skip(1).any(|a| is(&a, "txbxContent")) {
                return Err(na(format!("图片 {n} 在文本框里，不补题注")));
            }
            let pos = o.position.unwrap_or(Position::Below);
            let r = p.range();
            match pos {
                Position::Below => ("图", img.para, r.end, format!("图片 {n}"), pos),
                Position::Above => ("图", img.para - 1, r.start, format!("图片 {n}"), pos),
            }
        };
        let cap = Caption {
            label: o
                .label
                .clone()
                .filter(|l| !l.trim().is_empty())
                .unwrap_or_else(|| default_label.to_string()),
            title: o.title.clone().unwrap_or_default(),
            style: o.caption_style.clone(),
        };
        let built = caption::build_in(self.doc, self.reading, &self.seen_now, &self.w, at, &cap)
            .map_err(|e| match e {
                Error::BadRange(w) => br(w),
                e => Fail::All(e),
            })?;
        if let Some(seen) = caption::push_built(&mut self.seen_now, &built, at, &self.w) {
            let new = NewCap { op: k, at, seen };
            for (show, name) in &o.wraps {
                self.wrap_new(&new, *show, Some(name))?;
            }
            self.new_caps.push(new);
        }
        let side = if pos == Position::Above {
            "上方"
        } else {
            "下方"
        };
        let mut p = Plan::new(
            k,
            OpKind::Caption,
            Want::Caption { field: built.field },
            format!("在{what} {side}加了题注"),
        );
        p.pieces.push(Piece::plain((byte, byte), built.xml.clone()));
        p.tally.push((String::new(), built.xml.clone()));
        p.added = Some((at, built.plain.clone(), built.xml.clone()));
        p.shift = Some(Shift { after: at, by: 1 });
        p.renumber = built.field;
        p.warnings = built.warnings;
        Ok(p)
    }

    fn delete_caption(&mut self, k: usize, o: &RefOp) -> R<Plan> {
        let para = o.para.unwrap_or(0);
        let was = o.starts_with.as_deref().unwrap_or("");
        let info = patch::locate(self.reading, para, was).map_err(|(k, w)| Fail::Op(k, w))?;
        let p = self.ps[para - 1];
        let Some(s) = self.seen.iter().find(|s| s.para == para).cloned() else {
            return Err(br(format!(
                "{}「{}」不是题注（认的是「表 2」「图 3-1」这类开头的短段）",
                info.label,
                outline::snippet(&info.plain, 20)
            )));
        };
        self.editable(info, p)?;
        if let Some(d) = p
            .descendants()
            .find(|d| BLOCK_DELETE.iter().any(|b| is(d, b)))
        {
            let what = match d.tag_name().name() {
                "sectPr" => "分节符",
                "drawing" | "pict" | "object" => "图片或对象",
                "footnoteReference" | "endnoteReference" => "脚注",
                _ => "批注",
            };
            return Err(na(format!(
                "{}里有{what}，整段删了会丢：请用户在 Word 里删",
                info.label
            )));
        }
        // 书签两头都要在这一段里
        let mut starts: BTreeMap<&str, &str> = BTreeMap::new();
        let mut ends: BTreeSet<&str> = BTreeSet::new();
        for d in p.descendants() {
            if is(&d, "bookmarkStart") {
                starts.insert(wattr(d, "id").unwrap_or(""), wattr(d, "name").unwrap_or(""));
            } else if is(&d, "bookmarkEnd") {
                ends.insert(wattr(d, "id").unwrap_or(""));
            }
        }
        if starts.keys().copied().collect::<BTreeSet<_>>() != ends {
            return Err(na(format!(
                "{}里有书签一头在这一段、一头在别处，删了会坏：请用户在 Word 里删",
                info.label
            )));
        }
        let names: Vec<String> = starts.values().map(|n| n.to_lowercase()).collect();
        let refs: Vec<usize> = self
            .walk
            .fields
            .iter()
            .filter(|f| !f.copy && f.para != para)
            .filter(|f| {
                f.target()
                    .is_some_and(|t| names.contains(&t.to_lowercase()))
            })
            .map(|f| f.para)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        // 留一个空段：表格后面、格子里最后一段
        let prev = p.prev_sibling_element();
        let next = p.next_sibling_element();
        let in_cell = p.parent().is_some_and(|x| is(&x, "tc"));
        let filler = if in_cell {
            next.is_none() && !prev.is_some_and(|x| is(&x, "p"))
        } else {
            prev.is_some_and(|x| is(&x, "tbl"))
                && next.is_none_or(|x| is(&x, "tbl") || is(&x, "sectPr"))
        };
        let new = if filler {
            format!("<{}:p/>", self.w)
        } else {
            String::new()
        };
        let r = p.range();
        let mut plan = Plan::new(
            k,
            OpKind::DeleteCaption,
            Want::DeleteCaption,
            format!(
                "删了{}的题注「{}」",
                info.label,
                outline::snippet(&info.plain, 30)
            ),
        );
        plan.pieces
            .push(Piece::plain((r.start, r.end), new.clone()));
        plan.tally.push((self.src[r.clone()].to_string(), new));
        plan.deleted = Some((para, filler));
        if !filler {
            plan.shift = Some(Shift {
                after: para,
                by: -1,
            });
        }
        let refs = self.pointing(&refs, &names).map_err(Fail::All)?;
        plan.renumber = s.seq_field.is_some() || !refs.0.is_empty();
        if !refs.0.is_empty() {
            plan.warnings.push(format!(
                "删了题注「{}」：{}的交叉引用指着它，现在显示「错误!未定义书签。」，用 word_edit 改掉或删掉",
                outline::snippet(&s.plain, 20),
                refs.0
            ));
        }
        if s.seq_field.is_none()
            && self
                .seen
                .iter()
                .any(|x| x.para > para && x.kind == s.kind && x.label == s.label)
        {
            plan.warnings.push(format!(
                "删了题注「{}」：后面同类题注的编号是手写的，没顺延，要用 word_edit 逐个改",
                outline::snippet(&s.plain, 20)
            ));
        }
        Ok(plan)
    }

    fn bookmark(&mut self, k: usize, o: &RefOp) -> R<Plan> {
        let name = o.bookmark.clone().unwrap_or_default();
        if self.taken(&name) {
            return Err(br(format!(
                "已经有叫「{name}」的书签了（不分大小写）：换个名字"
            )));
        }
        let para = o.para.unwrap_or(0);
        let (info, _, a) = self.para(para, o.starts_with.as_deref().unwrap_or(""))?;
        let (from, to) = match &o.quote {
            Some(t) => {
                let i = Self::spot(&a, info, t, o.occurrence.unwrap_or(1))?;
                (i, i + t.chars().count())
            }
            None => (0, a.plain.len()),
        };
        let id = self.ids.bookmark();
        let pieces =
            fields::wrap_bookmark(&a, self.src, &self.w, from, to, id, &name).map_err(na)?;
        self.taken.push(name.clone());
        let text: String = a.plain[from..to].iter().collect();
        self.new_marks.insert(
            name.to_lowercase(),
            NewMark {
                para,
                text: text.clone(),
            },
        );
        let what = match &o.quote {
            Some(_) => format!("「{}」", outline::snippet(&text, 20)),
            None => "整段的字".to_string(),
        };
        let mut p = Plan::new(
            k,
            OpKind::Bookmark,
            Want::Bookmark {
                para,
                name: name.clone(),
                text,
            },
            format!("在{}给{what}加了书签「{name}」", info.label),
        );
        p.pieces = pieces;
        p.counts.push(("书签", 1));
        p.ids.push("书签");
        p.name = Some(name);
        Ok(p)
    }

    fn delete_bookmark(&mut self, k: usize, o: &RefOp) -> R<Plan> {
        let name = o.bookmark.clone().unwrap_or_default().trim().to_string();
        let starts: Vec<Node> = self
            .tree
            .descendants()
            .filter(|n| {
                is(n, "bookmarkStart")
                    && wattr(*n, "name").is_some_and(|x| same_name(x, &name))
                    && !in_fallback(*n)
            })
            .collect();
        let Some(&s) = starts.first() else {
            return Err(if self.marks.iter().any(|b| same_name(&b.name, &name)) {
                na(format!(
                    "书签「{name}」在脚注、尾注或页眉页脚里，这里只删正文里的"
                ))
            } else {
                br(format!("没有叫「{name}」的书签（word_outline 列着有哪些）"))
            });
        };
        let id = wattr(s, "id").unwrap_or("");
        let end = self.tree.descendants().find(|n| {
            is(n, "bookmarkEnd") && wattr(*n, "id") == Some(id) && n.range().start > s.range().start
        });
        let mut p = Plan::new(
            k,
            OpKind::DeleteBookmark,
            Want::DeleteBookmark { name: name.clone() },
            String::new(),
        );
        p.pieces.push(Piece::plain(
            (s.range().start, s.range().end),
            String::new(),
        ));
        if let Some(e) = end {
            p.pieces.push(Piece::plain(
                (e.range().start, e.range().end),
                String::new(),
            ));
        }
        p.counts.push(("书签", -1));
        p.ids.push("书签");
        let at = self
            .walk
            .mark(&name)
            .map_or(String::new(), |m| format!("，在第 {} 段", m.para));
        p.base = format!("删了书签「{name}」{at}（字没动）");
        let refs: Vec<usize> = self
            .walk
            .fields
            .iter()
            .filter(|f| !f.copy && f.target().is_some_and(|t| same_name(&t, &name)))
            .map(|f| f.para)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let (refs, far_links) = self
            .pointing(&refs, std::slice::from_ref(&name))
            .map_err(Fail::All)?;
        if !refs.is_empty() {
            p.renumber = true;
            p.warnings.push(format!(
                "删了书签「{name}」：{refs}的交叉引用指着它，现在显示「错误!未定义书签。」，用 word_edit 改掉或删掉"
            ));
        }
        if !far_links.is_empty() {
            p.warnings.push(format!(
                "删了书签「{name}」：{far_links}有超链接指着它，点了不再跳，用 edit_link 改目标或 delete_link 去掉"
            ));
        }
        let links: Vec<String> = self
            .walk
            .numbered_links()
            .iter()
            .enumerate()
            .filter(|(_, l)| l.anchor.as_deref().is_some_and(|a| same_name(a, &name)))
            .map(|(i, _)| (i + 1).to_string())
            .collect();
        if !links.is_empty() {
            p.warnings.push(format!(
                "删了书签「{name}」：超链接 {} 指着它，点了不再跳，用 edit_link 改目标或 delete_link 去掉",
                links.join("、")
            ));
        }
        if starts.len() > 1 {
            p.warnings.push(format!(
                "叫「{name}」的书签有 {} 个，只删了第一个",
                starts.len()
            ));
        }
        p.name = Some(name);
        Ok(p)
    }

    /// 还有哪些引用、超链接指着这几个书签（给人看的位置）：`here` 是这里的引用在第几段，别的容器里的另找
    fn pointing(&self, here: &[usize], names: &[String]) -> Result<(String, String)> {
        let mut refs = Vec::new();
        if !here.is_empty() {
            let list: Vec<String> = here.iter().map(|p| p.to_string()).collect();
            refs.push(format!("第 {} 段", list.join("、")));
        }
        let mut links = Vec::new();
        let outer = self.doc.focus().and_then(|f| f.outer.as_ref());
        let doc = outer.map_or(self.doc, |o| &o.doc);
        let texts = focus::Texts::of(doc);
        let st = focus::Stories::of(doc, &texts)?;
        for (at, link) in st.pointing(names)? {
            let own = match outer {
                Some(o) => at.spot == o.spot,
                None => at.spot.story == focus::Story::Main,
            };
            let list = if link { &mut links } else { &mut refs };
            if !own && !list.contains(&at.label) {
                list.push(at.label);
            }
        }
        Ok((refs.join("、"), links.join("、")))
    }

    fn here_word(here: &[char], above: bool) -> &'static str {
        match (fields::cjk(here), above) {
            (true, true) => "上方",
            (true, false) => "下方",
            (false, true) => "above",
            (false, false) => "below",
        }
    }

    /// 引用脚注、尾注：给它在正文里的引用包隐藏书签（已有就用）。交回（种类，第几个，书签名，引用在第几段，显示的号）
    fn mark_note(
        &mut self,
        note: NoteRef,
        plan: &mut Plan,
    ) -> R<(NoteKind, usize, String, usize, String)> {
        let (kind, n) = match note {
            NoteRef::No(n) => (NoteKind::Footnote, n),
            NoteRef::Name(s) => {
                let re = Regex::new(r"(?i)^\s*(脚注|尾注|footnote|endnote)?\s*(\d+)\s*$")
                    .expect("固定的正则");
                let Some(c) = re.captures(&s) else {
                    return Err(br(format!("note「{s}」写「脚注 2」「尾注 1」或号")));
                };
                let kind = match c
                    .get(1)
                    .map_or(String::new(), |m| m.as_str().to_lowercase())
                    .as_str()
                {
                    "尾注" | "endnote" => NoteKind::Endnote,
                    _ => NoteKind::Footnote,
                };
                (kind, c[2].parse().unwrap_or(0))
            }
        };
        let spots = notes::ref_spots(self.tree, kind);
        let order = notes::order(&spots);
        let Some(id) = order.get(n.wrapping_sub(1)).cloned() else {
            return Err(br(format!(
                "没有{} {n}：文档里一共 {} 条（word_read 的「{} N」）",
                kind.name(),
                order.len(),
                kind.name()
            )));
        };
        let spot = spots
            .iter()
            .find(|s| s.id == id)
            .copied()
            .ok_or_else(|| br("找不到这条脚注的引用"))?;
        if spot.custom {
            return Err(na(format!(
                "{} {n} 用的是自定义标记，Word 不给它编号，引用不了",
                kind.name()
            )));
        }
        if spot.gone || spot.in_rev || spot.in_box {
            return Err(na(format!(
                "{} {n} 的引用在修订或文本框里，引用不了",
                kind.name()
            )));
        }
        let Some(run) = spot.node.parent().filter(|r| is(r, "r")) else {
            return Err(na(format!("{} {n} 的引用写法少见，引用不了", kind.name())));
        };
        let have = {
            let prev = run
                .prev_sibling_element()
                .filter(|x| is(x, "bookmarkStart"));
            let next = run.next_sibling_element().filter(|x| is(x, "bookmarkEnd"));
            match (prev, next) {
                (Some(s), Some(e)) if wattr(s, "id") == wattr(e, "id") => {
                    wattr(s, "name").map(String::from)
                }
                _ => None,
            }
        };
        let name = match have.or_else(|| self.note_marks.get(&(kind, id.clone())).cloned()) {
            Some(n) => n,
            None => {
                let name = self.new_name();
                let bid = self.ids.bookmark();
                let (s, e) = self.mark_xml(bid, &name);
                let r = run.range();
                plan.pieces.push(Piece::plain((r.start, r.start), s));
                plan.pieces.push(Piece::plain((r.end, r.end), e));
                plan.counts.push(("书签", 1));
                plan.ids.push("书签");
                self.note_marks.insert((kind, id.clone()), name.clone());
                name
            }
        };
        if self.gone(&name) {
            return Err(Fail::All(Error::BadRange(format!(
                "{} {n} 的书签「{name}」这一次删了，又引用它：分两次改",
                kind.name()
            ))));
        }
        let npara = run
            .ancestors()
            .find(|x| is(x, "p"))
            .and_then(|x| self.para_of.get(&x.id()).copied())
            .unwrap_or(0);
        let shown = {
            let numbers = self.notes.get_or_insert_with(|| {
                let rels = patch::Rels::of(self.doc, self.main);
                let parts: BTreeMap<NoteKind, String> = [
                    (
                        NoteKind::Footnote,
                        rels.by_type("footnotes")
                            .unwrap_or("word/footnotes.xml")
                            .to_string(),
                    ),
                    (
                        NoteKind::Endnote,
                        rels.by_type("endnotes")
                            .unwrap_or("word/endnotes.xml")
                            .to_string(),
                    ),
                ]
                .into_iter()
                .collect();
                notes::numbers(self.doc.package(), self.main, &parts).unwrap_or_default()
            });
            numbers.of(kind).shown(&id).unwrap_or("?").to_string()
        };
        Ok((kind, n, name, npara, shown))
    }

    /// 只在目标那边包书签：引用插在别的容器里
    fn mark_only(&mut self, k: usize, o: &RefOp) -> R<Plan> {
        let mut plan = Plan::new(k, OpKind::CrossRef, Want::Nothing, String::new());
        let to = o.to.clone().unwrap_or_default();
        let (name, text) = if let Some(c) = &to.caption {
            let seen = self.find_caption(c).map_err(br)?;
            let (name, text, ..) =
                self.mark_caption(seen, o.show.unwrap_or_default(), 0, &mut plan)?;
            (name, text)
        } else if let Some(index) = to.math {
            let (name, text, _) = self.mark_math(index, o.show.unwrap_or_default(), &mut plan)?;
            (name, text)
        } else {
            let got = self.mark_note(to.note.unwrap_or(NoteRef::No(0)), &mut plan)?;
            (got.2, got.4)
        };
        plan.name = Some(name);
        plan.text = Some(text);
        Ok(plan)
    }

    fn mark_math(
        &mut self,
        index: usize,
        show: Show,
        plan: &mut Plan,
    ) -> R<(String, String, usize)> {
        if self.formulas.is_none() {
            self.formulas = Some(crate::math::list(self.doc).map_err(Fail::All)?);
        }
        let formulas = self.formulas.as_deref().unwrap_or_default();
        let f = formulas
            .get(index.checked_sub(1).ok_or_else(|| br("公式从 1 开始"))?)
            .ok_or_else(|| br(format!("没有公式 {index}")))?
            .clone();
        let number = f.number.as_deref().ok_or_else(|| na("公式还没有编号"))?;
        let p = self.ps[f.para - 1];
        let node = p.descendants().find(|x| {
            x.has_tag_name((crate::NS_M, "oMath"))
                && crate::math::tag_of(&crate::math::latex_of(*x).0).as_deref() == Some(number)
        });
        let inner = if show == Show::Number {
            number
                .strip_prefix('(')
                .and_then(|s| s.strip_suffix(')'))
                .or_else(|| number.strip_prefix('（').and_then(|s| s.strip_suffix('）')))
        } else {
            None
        };
        let shown = inner.unwrap_or(number);
        let Some(node) = node else {
            let q = self.ps[f.number_para.unwrap_or(f.para) - 1];
            if q.descendants()
                .any(|c| is(&c, "ins") || is(&c, "del") || is(&c, "commentRangeStart"))
            {
                return Err(na("编号段带修订或批注"));
            }
            let a = Analyzed::of(self.src, q);
            let txt: String = a.plain.iter().collect();
            let start = txt.rfind(number).ok_or_else(|| na("段落里找不到编号"))?;
            let from = txt[..start].chars().count()
                + number
                    .find(shown)
                    .map_or(0, |x| number[..x].chars().count());
            let to = from + shown.chars().count();
            let key = (q.range().start + from, q.range().start + to);
            if let Some(n) = self.math_marks.get(&key) {
                return Ok((n.clone(), shown.to_string(), f.para));
            }
            let name = self.new_name();
            let id = self.ids.bookmark();
            plan.pieces.extend(
                fields::wrap_bookmark(&a, self.src, &self.w, from, to, id, &name).map_err(na)?,
            );
            plan.counts.push(("书签", 1));
            plan.ids.push("书签");
            self.math_marks.insert(key, name.clone());
            return Ok((name, shown.to_string(), f.para));
        };
        if node.descendants().any(|x| {
            is(&x, "ins")
                || is(&x, "del")
                || is(&x, "commentRangeStart")
                || is(&x, "commentRangeEnd")
                || is(&x, "moveFrom")
                || is(&x, "moveTo")
        }) {
            return Err(na("编号里有修订或批注"));
        }
        let hash = node
            .descendants()
            .find(|x| {
                x.has_tag_name((crate::NS_M, "t")) && x.text().is_some_and(|v| v.ends_with('#'))
            })
            .and_then(|x| x.parent())
            .ok_or_else(|| na("先用 word_math_edit 的 number_mode:seq 把字编号转成域"))?;
        let runs: Vec<_> = hash
            .next_siblings()
            .skip(1)
            .filter(|x| x.is_element() && matches!(x.tag_name().name(), "r" | "d"))
            .collect();
        let mut first = runs.first().ok_or_else(|| na("找不到编号"))?.range().start;
        let mut end = runs.last().ok_or_else(|| na("找不到编号"))?.range().end;
        let mut start_split = ("", "");
        let mut end_split = ("", "");
        if inner.is_some() && runs.len() == 1 && runs[0].tag_name().name() == "d" {
            let e = runs[0]
                .children()
                .find(|c| c.has_tag_name((crate::NS_M, "e")))
                .ok_or_else(|| na("括号里没有编号"))?;
            first = patch::start_tag_end(self.src, e);
            end = e
                .last_child()
                .ok_or_else(|| na("括号里没有编号"))?
                .range()
                .end;
        } else if inner.is_some() {
            // 只在边界落在 run 内时拆开，复制 run 的格式，域代码和中间各段原样留下。
            for left in [true, false] {
                let mut texts = runs.iter().flat_map(|r| r.children()).filter(|x| {
                    (x.has_tag_name((crate::NS_M, "t")) || is(x, "t"))
                        && x.text().is_some_and(|s| !s.is_empty())
                });
                let t = if left {
                    texts.next()
                } else {
                    texts.next_back()
                }
                .ok_or_else(|| na("找不到编号括号"))?;
                let run = t.parent().ok_or_else(|| na("找不到编号"))?;
                if run
                    .children()
                    .filter(|x| x.is_element() && !x.tag_name().name().ends_with("Pr"))
                    .count()
                    != 1
                {
                    return Err(na("编号范围不明"));
                }
                let text = t.first_child().ok_or_else(|| na("编号内容为空"))?.range();
                let raw = &self.src[text.clone()];
                let (at, split, bracket) = if left {
                    (&mut first, &mut start_split, number.chars().next())
                } else {
                    (&mut end, &mut end_split, number.chars().next_back())
                };
                let bracket = bracket.ok_or_else(|| na("编号为空"))?;
                if raw.len() == bracket.len_utf8() && raw.starts_with(bracket) {
                    *at = if left {
                        run.range().end
                    } else {
                        run.range().start
                    };
                } else {
                    *at = if left {
                        raw.strip_prefix(bracket).map(|s| text.end - s.len())
                    } else {
                        raw.strip_suffix(bracket).map(|s| text.start + s.len())
                    }
                    .ok_or_else(|| na("编号括号范围不明"))?;
                    let r = run.range();
                    let prefix = &self.src[r.start..text.start];
                    let suffix = &self.src[text.end..r.end];
                    *split = (suffix, prefix);
                }
            }
        }
        let key = (first, end);
        let name = if let Some(name) = self.math_marks.get(&key) {
            name.clone()
        } else {
            let name = self.new_name();
            let bid = self.ids.bookmark();
            let (a, b) = self.mark_xml(bid, &name);
            for (at, (before, after), mark) in [(first, start_split, a), (end, end_split, b)] {
                plan.pieces
                    .push(Piece::plain((at, at), format!("{before}{mark}{after}")));
            }
            plan.counts.push(("书签", 1));
            plan.ids.push("书签");
            self.math_marks.insert(key, name.clone());
            name
        };
        Ok((name, shown.to_string(), f.para))
    }

    fn cross_ref(&mut self, k: usize, o: &RefOp) -> R<Plan> {
        if o.mark_only {
            return self.mark_only(k, o);
        }
        let para = o.para.unwrap_or(0);
        let (info, _, a) = self.para(para, o.starts_with.as_deref().unwrap_or(""))?;
        let nth = o.occurrence.unwrap_or(1);
        let (at, side, where_) = match (o.after.as_deref(), o.before.as_deref()) {
            (Some(t), _) => (
                Self::spot(&a, info, t, nth)? + t.chars().count(),
                Side::After,
                format!("「{}」后面", outline::snippet(t, 12)),
            ),
            (None, Some(t)) => (
                Self::spot(&a, info, t, nth)?,
                Side::Before,
                format!("「{}」前面", outline::snippet(t, 12)),
            ),
            (None, None) => (a.plain.len(), Side::Before, "末尾".to_string()),
        };
        let show = o.show.unwrap_or_default();
        let link = o.hyperlink.unwrap_or(true);
        let to = o.to.clone().unwrap_or_default();
        let page = |name: &str| format!(" PAGEREF {name}{} ", if link { " \\h" } else { "" });
        let mut plan = Plan::new(k, OpKind::CrossRef, Want::DeleteCaption, String::new());
        let (name, code, prefill, look, target) = if let Some(far) = &o.away {
            let name = far.name.clone();
            let (code, prefill) = match (show, &far.shown) {
                (Show::Page, _) => (page(&name), "?".to_string()),
                (Show::AboveBelow, _) => {
                    plan.warnings.push("引用和它指着的不在同一处（正文、脚注……），上方下方要排版才知道，先写了「?」：用 word_update 借 Word 更新（没装 Word 时在 Word 里全选按 F9）".into());
                    (fields::ref_code(&name, None, true, link), "?".to_string())
                }
                (_, Shown::Note(s)) => (fields::noteref_code(&name, false, false, link), s.clone()),
                (_, Shown::Number(s)) => (
                    fields::ref_code(&name, Some(NumberMode::NoContext), false, link),
                    s.clone(),
                ),
                (_, Shown::Text(s)) => (fields::ref_code(&name, None, false, link), s.clone()),
            };
            (name, code, prefill, Look::Far, far.target.clone())
        } else if let Some(index) = to.math {
            let (name, shown, target_para) = self.mark_math(index, show, &mut plan)?;
            let (code, text, look) = match show {
                Show::Page => (page(&name), "?".to_string(), Look::Free),
                Show::AboveBelow => (
                    fields::ref_code(&name, None, true, link),
                    Self::here_word(&a.plain, target_para < para).to_string(),
                    Look::Direction,
                ),
                _ => (
                    fields::ref_code(&name, None, false, link),
                    shown,
                    Look::MarkText,
                ),
            };
            (name, code, text, look, format!("公式 {index}"))
        } else if let Some(c) = &to.caption {
            let found = self.find_caption(c);
            let fresh = match &found {
                Ok(_) => None,
                Err(_) => self.new_caption(c),
            };
            let (name, text, above, target) = match fresh {
                Some(n) => {
                    let n = n.map_err(br)?;
                    let (name, text) = self.wrap_new(&n, show, None)?;
                    let above = n.at < para;
                    plan.ids.push("书签");
                    let target = format!("「{} {}」（这一次加的）", n.seen.label, n.seen.number);
                    (name, text, above, target)
                }
                None => self.mark_caption(found.map_err(br)?, show, para, &mut plan)?,
            };
            let (code, prefill, look) = match show {
                Show::Page => (page(&name), "?".to_string(), Look::Free),
                Show::AboveBelow => (
                    fields::ref_code(&name, None, true, link),
                    Self::here_word(&a.plain, above).to_string(),
                    Look::Direction,
                ),
                _ => (
                    fields::ref_code(&name, None, false, link),
                    text,
                    Look::MarkText,
                ),
            };
            (name, code, prefill, look, target)
        } else if let Some(b) = &to.bookmark {
            let b = b.trim().to_string();
            if self.gone(&b) {
                return Err(Fail::All(Error::BadRange(format!(
                    "书签「{b}」这一次删了，又引用它：分两次改"
                ))));
            }
            let (bpara, btext, spans, body, name) =
                match self.marks.iter().find(|m| same_name(&m.name, &b)) {
                    Some(m) => (
                        m.para,
                        m.text.clone(),
                        m.spans,
                        m.part == self.main,
                        m.name.clone(),
                    ),
                    None => match self.new_marks.get(&b.to_lowercase()) {
                        Some(n) => (Some(n.para), n.text.clone(), false, true, b.clone()),
                        None => {
                            return Err(br(format!(
                                "没有叫「{b}」的书签（word_outline 列着有哪些；这一次前面加的也算）"
                            )));
                        }
                    },
                };
            let (code, prefill, look) = match show {
                Show::LabelNumber | Show::Text => {
                    if spans {
                        return Err(br(format!(
                            "书签「{name}」跨段，引用取不了字：改用 show: page 或 above_below"
                        )));
                    }
                    (
                        fields::ref_code(&name, None, false, link),
                        btext,
                        Look::MarkText,
                    )
                }
                Show::Number => {
                    let Some(n) = bpara.filter(|_| body).and_then(|bp| {
                        self.numbers
                            .get_or_insert_with(|| {
                                crate::wordcount::numbers(self.doc.package()).unwrap_or_default()
                            })
                            .get(&bp)
                            .cloned()
                    }) else {
                        return Err(br(format!("书签「{name}」所在段没有自动编号")));
                    };
                    let label = n
                        .label
                        .trim()
                        .trim_end_matches(['.', '．', '。'])
                        .trim()
                        .to_string();
                    (
                        fields::ref_code(&name, Some(NumberMode::NoContext), false, link),
                        label,
                        Look::Free,
                    )
                }
                Show::AboveBelow => {
                    let Some(bp) = bpara.filter(|_| body) else {
                        return Err(br(format!("书签「{name}」不在正文里，上方下方说不清")));
                    };
                    if bp == para {
                        return Err(br("引用和书签在同一段，上方下方说不清"));
                    }
                    (
                        fields::ref_code(&name, None, true, link),
                        Self::here_word(&a.plain, bp < para).to_string(),
                        Look::Direction,
                    )
                }
                Show::Page => (page(&name), "?".to_string(), Look::Free),
            };
            (name.clone(), code, prefill, look, format!("书签「{name}」"))
        } else {
            let (kind, n, name, npara, shown) =
                self.mark_note(to.note.clone().unwrap_or(NoteRef::No(0)), &mut plan)?;
            let (code, prefill, look) = match show {
                Show::Page => (page(&name), "?".to_string(), Look::Free),
                Show::AboveBelow => {
                    if npara == para {
                        return Err(br("引用和脚注在同一段，上方下方说不清"));
                    }
                    (
                        fields::ref_code(&name, None, true, link),
                        Self::here_word(&a.plain, npara < para).to_string(),
                        Look::Direction,
                    )
                }
                _ => (
                    fields::noteref_code(&name, false, false, link),
                    shown,
                    Look::Note(kind),
                ),
            };
            (name, code, prefill, look, format!("{} {n}", kind.name()))
        };
        let formula = to.math.filter(|_| matches!(look, Look::MarkText));
        let math = formula.is_some();
        let xml = fields::field_with_cache(&self.w, a.rpr_at(at), &code, &prefill, math);
        if math {
            plan.counts.push(("公式", 1));
        }
        let pieces = a.put_at(self.src, &self.w, at, side, &xml).map_err(na)?;
        plan.pieces.extend(pieces);
        if !math {
            plan.inserts.push((para, at, prefill.clone()));
        }
        plan.counts.push(("复杂域", 1));
        plan.fields = true;
        plan.renumber = true;
        plan.want = Want::CrossRef {
            para,
            code: code.clone(),
            target: name.clone(),
            look: if let Some(index) = formula {
                Look::Formula(index, show)
            } else {
                look
            },
        };
        if show == Show::Page {
            plan.warnings
                .push("页码（PAGEREF）要排版才知道，先写了「?」：用 word_update 借 Word 更新（没装 Word 时在 Word 里全选按 F9）".into());
        }
        plan.base = format!(
            "在{}{where_}插了交叉引用，指向{target}（{}）",
            info.label,
            show.name()
        );
        plan.name = Some(name);
        Ok(plan)
    }

    // ---------- 超链接 ----------

    fn link_style_id(&self) -> Option<String> {
        self.link_style
            .clone()
            .or_else(|| self.new_style.as_ref().map(|s| s.1.clone()))
    }

    fn alloc_rel(&mut self) -> String {
        let id = (1..)
            .map(|n| format!("rId{n}"))
            .find(|id| !self.rel_ids.contains(id))
            .unwrap_or_default();
        self.rel_ids.insert(id.clone());
        id
    }

    /// 链接的目标：（`r:id` 或 `w:anchor` 的属性，网址，书签）
    fn link_target(&mut self, o: &RefOp) -> R<(String, Option<(String, String)>)> {
        if let Some(url) = &o.url {
            let Some(r) = self.r.clone() else {
                return Err(na("这份文档的正文没有声明关系的命名空间，加不了网址链接"));
            };
            let id = self.alloc_rel();
            Ok((
                format!(r#" {r}:id="{id}""#),
                Some((id, url.trim().to_string())),
            ))
        } else {
            let b = o.bookmark.clone().unwrap_or_default().trim().to_string();
            if self.gone(&b) {
                return Err(Fail::All(Error::BadRange(format!(
                    "书签「{b}」这一次删了，又链接到它：分两次改"
                ))));
            }
            let name = match self.marks.iter().find(|m| same_name(&m.name, &b)) {
                Some(m) => m.name.clone(),
                None if self.new_marks.contains_key(&b.to_lowercase()) => b.clone(),
                None if o.away.is_some() => o.away.as_ref().map_or(b, |a| a.name.clone()),
                None => {
                    return Err(br(format!(
                        "没有叫「{b}」的书签（word_outline 列着有哪些；这一次前面加的也算）"
                    )));
                }
            };
            Ok((
                format!(r#" {}:anchor="{}""#, self.w, escape_attr(&name)),
                None,
            ))
        }
    }

    fn tooltip_attr(&self, o: &RefOp) -> String {
        o.tooltip
            .as_deref()
            .map(|t| format!(r#" {}:tooltip="{}""#, self.w, escape_attr(t)))
            .unwrap_or_default()
    }

    fn link(&mut self, k: usize, o: &RefOp) -> R<Plan> {
        let para = o.para.unwrap_or(0);
        let (info, p, a) = self.para(para, o.starts_with.as_deref().unwrap_or(""))?;
        let t = o.quote.clone().unwrap_or_default();
        let from = Self::spot(&a, info, &t, o.occurrence.unwrap_or(1))?;
        let to = from + t.chars().count();
        for i in from..to {
            if a.guard[i].is_some() {
                return Err(na(format!(
                    "「{}」里有域或内容控件（引文、交叉引用这类），不能整个变成链接",
                    outline::snippet(&t, 20)
                )));
            }
            if !a.direct[i] {
                return Err(na(format!(
                    "「{}」在注音这类套着的结构里，不能变成链接",
                    outline::snippet(&t, 20)
                )));
            }
        }
        let (r_first, r_last) = (a.run_of(from), a.run_of(to - 1));
        let run_nodes: HashMap<usize, Node> = p
            .descendants()
            .filter(|n| is(n, "r"))
            .map(|n| (n.range().start, n))
            .collect();
        for ri in r_first..=r_last {
            let ok = a
                .runs
                .get(ri)
                .and_then(|r| run_nodes.get(&r.range.0))
                .and_then(|n| n.parent())
                .is_some_and(|x| x.id() == p.id());
            if !ok {
                return Err(na(format!(
                    "「{}」在别的超链接、域或内容控件里，不能再套链接",
                    outline::snippet(&t, 20)
                )));
            }
        }
        let (attr, rel) = self.link_target(o)?;
        let tip = self.tooltip_attr(o);
        let w = self.w.clone();
        let open_tag = format!(r#"<{w}:hyperlink{attr}{tip} {w}:history="1">"#);
        let mut open = a
            .put_at(self.src, &w, from, Side::Before, &open_tag)
            .map_err(na)?;
        let close = a
            .put_at(self.src, &w, to, Side::After, &format!("</{w}:hyperlink>"))
            .map_err(na)?;
        let mut pieces = Vec::new();
        let style = self.link_style_id();
        if let Some(sid) = &style {
            let first = &a.runs[r_first];
            let first_inside = open
                .first()
                .is_some_and(|x| x.wrap.is_none() && x.range.0 == first.range.0);
            let old = format!("<{w}:r>{}", first.rpr_src);
            let new = format!("<{w}:r>{}", styled_rpr(&w, &first.rpr_src, sid));
            for piece in open.iter_mut() {
                if let Some((_, after)) = &mut piece.wrap
                    && after.starts_with(&old)
                {
                    *after = after.replacen(&old, &new, 1);
                }
            }
            let lo = if first_inside { r_first } else { r_first + 1 };
            for ri in lo..=r_last {
                let run = &a.runs[ri];
                if run.rpr_src.is_empty() {
                    pieces.push(Piece::plain((run.body, run.body), styled_rpr(&w, "", sid)));
                } else {
                    let start = run.body - run.rpr_src.len();
                    pieces.push(Piece::plain(
                        (start, run.body),
                        styled_rpr(&w, &run.rpr_src, sid),
                    ));
                }
            }
        }
        pieces.extend(open);
        pieces.extend(close);
        let target = match &rel {
            Some((_, url)) => url.clone(),
            None => format!("书签「{}」", o.bookmark.as_deref().unwrap_or("").trim()),
        };
        let mut plan = Plan::new(
            k,
            OpKind::Link,
            Want::Link {
                para,
                text: t.clone(),
                url: rel.as_ref().map(|r| r.1.clone()),
                anchor: o.bookmark.as_ref().map(|b| b.trim().to_string()),
                far: o.away.is_some(),
                tooltip: o.tooltip.clone(),
            },
            format!(
                "{}的「{}」变成了链接 → {target}",
                info.label,
                outline::snippet(&t, 20)
            ),
        );
        plan.pieces = pieces;
        plan.restyled = Some(para);
        plan.counts.push(("超链接", 1));
        plan.ids.push("超链接");
        plan.rel_add = rel;
        plan.styled = style.is_some();
        if style.is_none() {
            plan.warnings.push(
                "文档里没有样式部件，链接的字没套「超链接」样式（看起来和别的字一样）".into(),
            );
        }
        Ok(plan)
    }

    /// 「超链接 N」：节点、所在段、字的范围（段内第几个字）
    fn link_at(&self, n: usize) -> R<LinkAt<'a>> {
        let links = self.walk.numbered_links();
        let Some(l) = links.get(n.wrapping_sub(1)) else {
            return Err(br(format!(
                "没有超链接 {n}：文档里一共 {} 个（word_outline 列着）",
                links.len()
            )));
        };
        let Some(node) = self
            .tree
            .descendants()
            .find(|d| is(d, "hyperlink") && d.range().start == l.range.0)
        else {
            return Err(br(format!("找不到超链接 {n}")));
        };
        let para = l.para;
        let info = &self.reading.paras[para - 1];
        let p = self.ps[para - 1];
        self.editable(info, p)?;
        let a = Analyzed::of(self.src, p);
        if a.plain.iter().collect::<String>() != info.plain {
            return Err(na(format!("{}的字和读出来的对不上，没法定位", info.label)));
        }
        let r = node.range();
        let from = (0..a.plain.len())
            .filter(|k| a.start_of(*k) < r.start)
            .count();
        let to = (0..a.plain.len())
            .filter(|k| a.start_of(*k) < r.end)
            .count();
        Ok((node, para, info, a, (from, to)))
    }

    /// 关系 id 在正文部件里被几处用
    fn rel_uses(&self, rid: &str) -> usize {
        self.tree
            .descendants()
            .flat_map(|n| n.attributes())
            .filter(|at| at.namespace() == Some(NS_R) && at.value() == rid)
            .count()
    }

    fn edit_link(&mut self, k: usize, o: &RefOp) -> R<Plan> {
        let n = o.link.unwrap_or(0);
        let (node, para, info, a, (from, to)) = self.link_at(n)?;
        let old_rid = node.attribute((NS_R, "id")).map(String::from);
        let old_anchor = wattr(node, "anchor").map(String::from);
        let r = node.range();
        let tag_end = patch::start_tag_end(self.src, node);
        let old_tag = &self.src[r.start..tag_end];
        let self_closing = old_tag.ends_with("/>");
        let retarget = o.url.is_some() || o.bookmark.is_some();
        let mut tag = old_tag
            .trim_end_matches("/>")
            .trim_end_matches('>')
            .to_string();
        let drop_attr = |tag: &str, q: &str| {
            let re = Regex::new(&format!(
                r#"\s{}\s*=\s*("[^"]*"|'[^']*')"#,
                regex::escape(q)
            ))
            .expect("拼的正则");
            re.replace_all(tag, "").into_owned()
        };
        let mut rel = None;
        if retarget {
            if let Some(rp) = &self.r {
                tag = drop_attr(&tag, &format!("{rp}:id"));
            }
            tag = drop_attr(&tag, &format!("{}:anchor", self.w));
            let (attr, r) = self.link_target(o)?;
            tag.push_str(&attr);
            rel = r;
        }
        if o.tooltip.is_some() {
            tag = drop_attr(&tag, &format!("{}:tooltip", self.w));
            tag.push_str(&self.tooltip_attr(o));
        }
        let w = self.w.clone();
        let mut plan = Plan::new(k, OpKind::EditLink, Want::DeleteCaption, String::new());
        let old_text: String = a.plain[from..to].iter().collect();
        let text = o.text.clone().unwrap_or_else(|| old_text.clone());
        if let Some(t) = &o.text {
            if let Some(what) = plain_link(node) {
                return Err(na(format!(
                    "超链接 {n} 里有{what}，不整个换字：改几个字用 word_edit"
                )));
            }
            let first_rpr = node
                .children()
                .find(|c| is(c, "r"))
                .and_then(|r| patch::child(r, "rPr"))
                .map(|x| self.src[x.range()].to_string())
                .or_else(|| self.link_style_id().map(|s| styled_rpr(&w, "", &s)))
                .unwrap_or_default();
            let chars: Vec<char> = t.chars().collect();
            let body = patch::new_run(&w, &first_rpr, &chars);
            plan.pieces.push(Piece::plain(
                (r.start, r.end),
                format!("{tag}>{body}</{w}:hyperlink>"),
            ));
            let mut s: String = a.plain[..from].iter().collect();
            s.push_str(t);
            s.extend(&a.plain[to..]);
            plan.retext = Some((para, s));
            plan.over = Some((r.start, t.clone()));
        } else {
            let new_tag = if self_closing {
                format!("{tag}/>")
            } else {
                format!("{tag}>")
            };
            plan.pieces.push(Piece::plain((r.start, tag_end), new_tag));
        }
        if retarget {
            plan.ids.push("超链接");
            if let Some(rid) = &old_rid {
                plan.rel_drop = Some(rid.clone());
            }
        }
        plan.rel_add = rel.clone();
        let mut what = Vec::new();
        if let Some((_, url)) = &rel {
            what.push(format!("目标改成 {url}"));
        } else if let Some(b) = &o.bookmark {
            what.push(format!("目标改成书签「{}」", b.trim()));
        }
        if let Some(t) = &o.text {
            what.push(format!("字改成「{}」", outline::snippet(t, 20)));
        }
        if o.tooltip.is_some() {
            what.push("提示改了".into());
        }
        plan.base = format!("超链接 {n}（{}）{}", info.label, what.join("，"));
        plan.want = Want::EditLink {
            para,
            text,
            url: rel.map(|r| r.1),
            anchor: o
                .bookmark
                .as_ref()
                .map(|b| b.trim().to_string())
                .or(if retarget { None } else { old_anchor }),
            far: o.away.is_some() || !retarget,
        };
        let _ = old_rid;
        Ok(plan)
    }

    fn delete_link(&mut self, k: usize, o: &RefOp) -> R<Plan> {
        let n = o.link.unwrap_or(0);
        let (node, para, info, a, (from, to)) = self.link_at(n)?;
        let keep = o.keep_text.unwrap_or(true);
        let r = node.range();
        let tag_end = patch::start_tag_end(self.src, node);
        let w = self.w.clone();
        let text: String = a.plain[from..to].iter().collect();
        let before = self
            .walk
            .links
            .iter()
            .filter(|l| !l.copy && l.para == para)
            .count();
        let mut plan = Plan::new(
            k,
            OpKind::DeleteLink,
            Want::DeleteLink { para, before, keep },
            String::new(),
        );
        if !keep {
            if let Some(what) = plain_link(node) {
                return Err(na(format!(
                    "超链接 {n} 里有{what}，连字删会丢：只去掉链接用 keep_text: true"
                )));
            }
            plan.pieces
                .push(Piece::plain((r.start, r.end), String::new()));
            let mut s: String = a.plain[..from].iter().collect();
            s.extend(&a.plain[to..]);
            plan.retext = Some((para, s));
            plan.over = Some((r.start, String::new()));
            plan.base = format!(
                "删了超链接 {n}（{}「{}」）连字",
                info.label,
                outline::snippet(&text, 20)
            );
        } else if tag_end == r.end {
            plan.pieces
                .push(Piece::plain((r.start, r.end), String::new()));
            plan.base = format!("删了超链接 {n}（{}，没有字）", info.label);
        } else {
            let close = r.start + self.src[r.clone()].rfind("</").unwrap_or(r.end - r.start);
            plan.pieces
                .push(Piece::plain((r.start, tag_end), String::new()));
            plan.pieces
                .push(Piece::plain((close, r.end), String::new()));
            // 去掉「超链接」样式
            let styles: Vec<String> = self.link_style.iter().cloned().collect();
            for run in node.children().filter(|c| is(c, "r")) {
                let Some(rpr) = patch::child(run, "rPr") else {
                    continue;
                };
                let kids: Vec<Node> = rpr.children().filter(|c| c.is_element()).collect();
                let Some(st) = kids.iter().find(|c| {
                    is(c, "rStyle")
                        && wattr(**c, "val").is_some_and(|v| styles.iter().any(|s| s == v))
                }) else {
                    continue;
                };
                if kids.len() == 1 {
                    plan.pieces.push(Piece::plain(
                        (rpr.range().start, rpr.range().end),
                        String::new(),
                    ));
                } else {
                    plan.pieces.push(Piece::plain(
                        (st.range().start, st.range().end),
                        String::new(),
                    ));
                }
            }
            plan.restyled = Some(para);
            plan.base = format!(
                "去掉了超链接 {n}（{}「{}」），字留着",
                info.label,
                outline::snippet(&text, 20)
            );
        }
        let _ = &w;
        plan.counts.push(("超链接", -1));
        plan.ids.push("超链接");
        plan.rel_drop = node.attribute((NS_R, "id")).map(String::from);
        Ok(plan)
    }

    // ---------- 样式、关系 ----------

    /// 要补的「超链接」样式
    pub(crate) fn style_piece(&self, plans: &[Plan]) -> Result<Option<PartPiece>> {
        let Some((part, id, w, based)) = &self.new_style else {
            return Ok(None);
        };
        if self.link_style.is_some() || !plans.iter().any(|p| p.styled) {
            return Ok(None);
        }
        let x = self.doc.package().get_str(part)?;
        let t = verify::parse(&x).map_err(|e| e.in_part(part))?;
        let based = based
            .as_deref()
            .map(|b| format!(r#"<{w}:basedOn {w}:val="{}"/>"#, escape_attr(b)))
            .unwrap_or_default();
        let style = format!(
            r#"<{w}:style {w}:type="character" {w}:styleId="{id}"><{w}:name {w}:val="Hyperlink"/>{based}<{w}:uiPriority {w}:val="99"/><{w}:unhideWhenUsed/><{w}:rPr><{w}:color {w}:val="0563C1" {w}:themeColor="hyperlink"/><{w}:u {w}:val="single"/></{w}:rPr></{w}:style>"#
        );
        let (range, text) = patch::append_piece(&x, t.root_element(), &style);
        Ok(Some((part.clone(), range, text)))
    }

    /// 改完的关系部件（和要是新建了关系部件时的内容类型）：加新链接的、去掉没人用了的
    pub(crate) fn rels_after(&self, plans: &[Plan]) -> Result<Vec<(String, Vec<u8>)>> {
        let adds: Vec<&(String, String)> =
            plans.iter().filter_map(|p| p.rel_add.as_ref()).collect();
        let mut drop_n: BTreeMap<&str, usize> = BTreeMap::new();
        for p in plans {
            if let Some(r) = &p.rel_drop {
                *drop_n.entry(r.as_str()).or_default() += 1;
            }
        }
        let drops: Vec<&str> = drop_n
            .iter()
            .filter(|(rid, n)| self.rel_uses(rid) <= **n)
            .map(|(rid, _)| *rid)
            .collect();
        if adds.is_empty() && drops.is_empty() {
            return Ok(Vec::new());
        }
        let pkg = self.doc.package();
        let path = patch::rels_path(self.main);
        let mut out = Vec::new();
        let mut xml = match pkg.get_str(&path) {
            Ok(x) => x,
            Err(_) => {
                let mut scratch = pkg.clone();
                patch::ensure_default(
                    &mut scratch,
                    "rels",
                    "application/vnd.openxmlformats-package.relationships+xml",
                )?;
                if scratch.get(patch::CONTENT_TYPES) != pkg.get(patch::CONTENT_TYPES)
                    && let Some(b) = scratch.get(patch::CONTENT_TYPES)
                {
                    out.push((patch::CONTENT_TYPES.to_string(), b.to_vec()));
                }
                format!(
                    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>{}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"></Relationships>"#,
                    "\r\n"
                )
            }
        };
        if !drops.is_empty() {
            let t = verify::parse(&xml).map_err(|e| e.in_part(&path))?;
            let mut cuts: Vec<(usize, usize)> = t
                .root_element()
                .children()
                .filter(|c| {
                    c.is_element() && c.attribute("Id").is_some_and(|id| drops.contains(&id))
                })
                .map(|c| (c.range().start, c.range().end))
                .collect();
            cuts.sort_by(|a, b| b.cmp(a));
            for (s, e) in cuts {
                xml.replace_range(s..e, "");
            }
        }
        if !adds.is_empty() {
            let new: String = adds
                .iter()
                .map(|(id, url)| {
                    format!(
                        r#"<Relationship Id="{id}" Type="{REL_LINK}" Target="{}" TargetMode="External"/>"#,
                        escape_attr(url)
                    )
                })
                .collect();
            xml = patch::append_child(&xml, &new).map_err(|e| e.in_part(&path))?;
        }
        out.push((path, xml.into_bytes()));
        Ok(out)
    }
}

/// 文档的「超链接」字符样式：（已有的 id，没有时要补的（部件，id，前缀，默认字符样式））
fn link_style(doc: &Document, main: &str) -> Result<(Option<String>, Option<NewStyle>)> {
    let rels = patch::Rels::of(doc, main);
    let part = rels
        .by_type("styles")
        .map(String::from)
        .unwrap_or_else(|| "word/styles.xml".to_string());
    let Ok(x) = doc.package().get_str(&part) else {
        return Ok((None, None));
    };
    let t = verify::parse(&x).map_err(|e| e.in_part(&part))?;
    let root = t.root_element();
    let w = root
        .lookup_prefix(NS_W)
        .filter(|p| !p.is_empty())
        .unwrap_or("w")
        .to_string();
    let styles: Vec<Node> = root.children().filter(|c| is(c, "style")).collect();
    let chars = || {
        styles
            .iter()
            .filter(|s| wattr(**s, "type") == Some("character"))
    };
    let name = |s: &Node| {
        patch::child(*s, "name")
            .and_then(patch::wval)
            .unwrap_or("")
            .to_string()
    };
    if let Some(s) = chars()
        .find(|s| {
            let n = name(s);
            n.eq_ignore_ascii_case("hyperlink") || n == "超链接"
        })
        .or_else(|| chars().find(|s| wattr(**s, "styleId") == Some("Hyperlink")))
    {
        return Ok((wattr(*s, "styleId").map(String::from), None));
    }
    let ids: BTreeSet<&str> = styles.iter().filter_map(|s| wattr(*s, "styleId")).collect();
    let id = std::iter::once("Hyperlink".to_string())
        .chain((1..).map(|n| format!("Hyperlink{n}")))
        .find(|id| !ids.contains(id.as_str()))
        .unwrap_or_default();
    let based = chars()
        .find(|s| matches!(wattr(**s, "default"), Some("1" | "true" | "on")))
        .and_then(|s| wattr(*s, "styleId"))
        .map(String::from);
    Ok((None, Some((part, id, w, based))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_go_first_in_rpr() {
        assert_eq!(
            styled_rpr("w", "", "H"),
            r#"<w:rPr><w:rStyle w:val="H"/></w:rPr>"#
        );
        assert_eq!(
            styled_rpr("w", "<w:rPr><w:b/></w:rPr>", "H"),
            r#"<w:rPr><w:rStyle w:val="H"/><w:b/></w:rPr>"#
        );
        assert_eq!(
            styled_rpr("w", r#"<w:rPr><w:rStyle w:val="x"/><w:b/></w:rPr>"#, "H"),
            r#"<w:rPr><w:rStyle w:val="H"/><w:b/></w:rPr>"#
        );
        assert_eq!(
            styled_rpr("w", "<w:rPr/>", "H"),
            r#"<w:rPr><w:rStyle w:val="H"/></w:rPr>"#
        );
    }
}
