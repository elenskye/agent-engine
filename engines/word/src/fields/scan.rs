//! 认域：正文（含表格、文本框）、脚注尾注、页眉页脚里的复杂域（`fldChar` + `instrText`，可跨 run、跨段、套着）、
//! 简单域（`w:fldSimple`）、书签、脚注尾注引用，按文档顺序收起来，交给 `calc` 算、`mod.rs` 换结果。
//!
//! - **顺序**：正文按文件里的先后；脚注、尾注的内容在正文里引用它的地方走（SEQ 按引用的位置数）；没被引用的脚注、
//!   页眉页脚最后走。`mc:AlternateContent` 先走 `Choice`，`Fallback`（兼容副本）照 `Choice` 之前的状态再走一遍，
//!   走完回到 `Choice` 之后（`Ev::Alt*`）。
//! - **字**：每个部件一串看得见的字（`w:t`、制表符、换行；不间断连字符记成 `NBH`；公式、图片、脚注引用记成 `OBJ`；
//!   段落结尾记成 `PARA`）。域代码、删除的字不在里面。域的结果、书签都按这串字的位置记。
//! - **结果那一段能不能换**（`Region`）：`separate` 和 `end` 在同一层（同一段里的兄弟 run）、中间只有普通的 run
//!   （字、制表符、换行、不间断连字符）和书签、批注范围这类记号；在同一个 run 里也行。别的（套着域、图片、修订、
//!   跨段）交原因，不换。

use std::collections::{HashMap, HashSet};

use roxmltree::{Document as Tree, Node, NodeId};

use crate::patch::{child, is};
use crate::{NS_M, NS_W};

/// 不间断连字符（`w:noBreakHyphen`）在字串里的记号
pub(crate) const NBH: char = '\u{E011}';
/// 公式、图片、脚注尾注引用
pub(crate) const OBJ: char = '\u{FFFC}';
/// 段落结尾
pub(crate) const PARA: char = '\u{2029}';

use crate::dom::NS_MC;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum StoryKind {
    Body,
    Footnotes,
    Endnotes,
    HeaderFooter,
}

/// 一个部件
pub(crate) struct Story {
    pub(crate) name: String,
    pub(crate) kind: StoryKind,
    pub(crate) src: String,
    /// WordprocessingML 的前缀（默认命名空间时是空的）
    pub(crate) w: String,
}

/// 结果那一段：换成新的字时怎么写
#[derive(Clone, Debug)]
pub(crate) struct Region {
    pub math: Option<String>,
    /// 部件原文里要换掉的字节
    pub(crate) range: (usize, usize),
    /// 换掉的那段里要留着的记号：开头类的（书签开头……）放在新 run 前面，结尾类的放后面
    pub(crate) before: String,
    pub(crate) after: String,
    /// 新 run 的格式（结果第一个 run 的 `w:rPr` 原文，没有结果时用域开头那个 run 的）
    pub(crate) rpr: String,
    /// `separate`、`end` 在同一个 run 里：只写 `w:t` 这些，不包 run
    pub(crate) inside: bool,
    /// 自闭合的 `w:fldSimple`：换成「开始标签 + 结果 + 结束标签」
    pub(crate) open: Option<String>,
}

/// 一个域
pub(crate) struct Fld {
    pub(crate) story: usize,
    /// 所在段（部件里按文件先后从 1 编；正文和「读」的编号一样）
    pub(crate) para: usize,
    /// 在哪条脚注、尾注里
    pub(crate) note: Option<i64>,
    /// 域开头在部件里的字节位置（部件里按它排先后）
    pub(crate) begin: usize,
    pub(crate) instr: String,
    /// 在兼容副本（`mc:Fallback`）里
    pub(crate) copy: bool,
    /// 套在别的域的代码里
    pub(crate) in_code: bool,
    /// 自己的代码里套着域
    pub(crate) code_nested: bool,
    pub(crate) region: Result<Region, &'static str>,
    /// 结果在字串里的位置（含头不含尾）
    pub(crate) res: (usize, usize),
    /// 域开头在字串里的位置
    pub(crate) at: usize,
}

/// 一个书签
pub(crate) struct Bm {
    pub math: bool,
    pub(crate) story: usize,
    pub(crate) name: String,
    pub(crate) id: String,
    pub(crate) start: usize,
    pub(crate) end: Option<usize>,
    pub(crate) para: usize,
    pub(crate) end_para: usize,
    pub(crate) note: Option<i64>,
}

/// 正文里的一个脚注、尾注引用
pub(crate) struct NoteRef {
    pub(crate) story: usize,
    pub(crate) pos: usize,
    /// `Footnotes` 或 `Endnotes`
    pub(crate) kind: StoryKind,
    pub(crate) id: i64,
    /// 自定义标记（`customMarkFollows`）
    pub(crate) custom: bool,
    /// 第几节（从 0 起）
    pub(crate) sect: usize,
    pub(crate) copy: bool,
}

/// 按文档顺序的事件：标题段（`\s` 重新数）、域、兼容副本的开头和结尾
#[derive(Clone, Copy, Debug)]
pub(crate) enum Ev {
    Heading(u8),
    Field(usize),
    /// 进了 `mc:AlternateContent`（记下 `Choice` 之前的状态）
    AltOpen,
    /// 到了 `Fallback`（记下 `Choice` 之后的，回到之前的）
    Fallback,
    /// 出了 `mc:AlternateContent`（回到 `Choice` 之后的）
    AltClose,
}

/// 脚注、尾注的编号格式（`w:footnotePr`、`w:endnotePr`）
#[derive(Clone, Debug, Default)]
pub(crate) struct NotePr {
    pub(crate) fmt: Option<String>,
    pub(crate) start: Option<i64>,
    pub(crate) restart: Option<String>,
}

pub(crate) struct Model {
    pub(crate) stories: Vec<Story>,
    pub(crate) fields: Vec<Fld>,
    /// 每个部件的字
    pub(crate) chars: Vec<Vec<char>>,
    /// 每个部件每段在字串里的位置（下标是段号 - 1；没走到的段是 None）
    pub(crate) paras: Vec<Vec<Option<(usize, usize)>>>,
    pub(crate) bookmarks: Vec<Bm>,
    pub(crate) notes: Vec<NoteRef>,
    pub(crate) events: Vec<Ev>,
    /// 每一节的脚注、尾注编号格式（节的先后）；`settings.xml` 的另放
    pub(crate) sections: Vec<(NotePr, NotePr)>,
    pub(crate) settings: (NotePr, NotePr),
}

impl Model {
    /// 部件里第几个域（按开头的先后，从 0 起）：核对用
    pub(crate) fn rank(&self) -> Vec<usize> {
        let mut out = vec![0; self.fields.len()];
        for s in 0..self.stories.len() {
            let mut list: Vec<usize> = (0..self.fields.len())
                .filter(|i| self.fields[*i].story == s)
                .collect();
            list.sort_by_key(|i| self.fields[*i].begin);
            for (k, i) in list.into_iter().enumerate() {
                out[i] = k;
            }
        }
        out
    }
}

/// 打开着的复杂域
struct Open {
    fid: usize,
    /// 还在代码里（没到 `separate`）
    code: bool,
    sep: Option<NodeId>,
    /// 域开头那个 run 的格式
    rpr: String,
}

struct Walker<'t, 'i> {
    trees: &'t [Tree<'i>],
    stories: &'t [Story],
    /// 正文每段的标题级别（下标是段号 - 1）
    heads: &'t [u8],
    cur: usize,
    stacks: Vec<Vec<Open>>,
    para_no: Vec<HashMap<NodeId, usize>>,
    cur_para: Vec<usize>,
    cur_note: Option<i64>,
    copy: usize,
    notes_of: HashMap<(StoryKind, i64), (usize, NodeId)>,
    walked: HashSet<(usize, i64)>,
    open_bms: HashMap<(usize, String), usize>,
    sect: usize,
    m: Model,
}

fn ends_pr(name: &str) -> bool {
    name.ends_with("Pr") || name.ends_with("PrEx") || name.ends_with("PrChange")
}

impl<'t, 'i> Walker<'t, 'i> {
    fn visible(&self) -> bool {
        self.stacks[self.cur].last().is_none_or(|o| !o.code)
    }

    fn push(&mut self, c: char) {
        if self.visible() {
            self.m.chars[self.cur].push(c);
        }
    }

    fn len(&self) -> usize {
        self.m.chars[self.cur].len()
    }

    fn walk(&mut self, n: Node<'t, 'i>) {
        for c in n.children().filter(|c| c.is_element()) {
            let name = c.tag_name().name();
            match c.tag_name().namespace() {
                Some(NS_W) => self.element(c, name),
                Some(NS_M) => {
                    if name == "oMath" && self.stacks[self.cur].is_empty() {
                        self.push(OBJ);
                    }
                    if name == "d"
                        && (!self.open_bms.is_empty() || !self.stacks[self.cur].is_empty())
                    {
                        let pr = c.children().find(|n| n.has_tag_name((NS_M, "dPr")));
                        let mut args = c
                            .children()
                            .filter(|n| n.has_tag_name((NS_M, "e")))
                            .peekable();
                        let delim = |name| {
                            pr.and_then(|p| p.children().find(|x| x.has_tag_name((NS_M, name))))
                                .map(|x| x.attribute((NS_M, "val")).unwrap_or_default())
                        };
                        for ch in delim("begChr").unwrap_or("(").chars() {
                            self.push(ch);
                        }
                        while let Some(arg) = args.next() {
                            self.walk(arg);
                            if args.peek().is_some() {
                                for ch in delim("sepChr").unwrap_or("|").chars() {
                                    self.push(ch);
                                }
                            }
                        }
                        let end = delim("endChr").unwrap_or(")");
                        for ch in end.chars() {
                            self.push(ch);
                        }
                    } else if name == "t" && self.stacks[self.cur].last().is_some_and(|f| f.code) {
                        self.element(c, "instrText");
                    } else if name == "t"
                        && (!self.stacks[self.cur].is_empty() || !self.open_bms.is_empty())
                    {
                        self.element(c, "t");
                    } else {
                        self.walk(c);
                    }
                }
                Some(NS_MC) if name == "AlternateContent" => self.alternate(c),
                _ => self.walk(c),
            }
        }
    }

    fn alternate(&mut self, n: Node<'t, 'i>) {
        let choice = n
            .children()
            .find(|c| c.tag_name().namespace() == Some(NS_MC) && c.tag_name().name() == "Choice");
        let fallback = n
            .children()
            .find(|c| c.tag_name().namespace() == Some(NS_MC) && c.tag_name().name() == "Fallback");
        match (choice, fallback) {
            (Some(c), Some(f)) => {
                self.m.events.push(Ev::AltOpen);
                self.walk(c);
                self.m.events.push(Ev::Fallback);
                self.copy += 1;
                self.walk(f);
                self.copy -= 1;
                self.m.events.push(Ev::AltClose);
            }
            (Some(c), None) => self.walk(c),
            (None, Some(f)) => self.walk(f),
            (None, None) => {}
        }
    }

    fn element(&mut self, c: Node<'t, 'i>, name: &str) {
        match name {
            "p" => self.para(c),
            "del" | "moveFrom" => {}
            n if ends_pr(n) && n != "fldSimple" => {}
            "t" => {
                if self.visible() {
                    let text = c.text().unwrap_or("");
                    self.m.chars[self.cur].extend(text.chars());
                }
            }
            "tab" => self.push('\t'),
            "br" | "cr" => self.push('\n'),
            "noBreakHyphen" => self.push(NBH),
            "instrText" => {
                if let Some(o) = self.stacks[self.cur].last()
                    && o.code
                {
                    let fid = o.fid;
                    self.m.fields[fid].instr.push_str(c.text().unwrap_or(""));
                }
            }
            "fldChar" => self.fld_char(c),
            "fldSimple" => self.fld_simple(c),
            "footnoteReference" | "endnoteReference" => self.note_ref(c, name),
            "bookmarkStart" => {
                let (Some(id), Some(bm)) = (c.attribute((NS_W, "id")), c.attribute((NS_W, "name")))
                else {
                    return;
                };
                let k = self.m.bookmarks.len();
                self.m.bookmarks.push(Bm {
                    math: c.ancestors().any(|x| x.has_tag_name((NS_M, "oMath"))),
                    story: self.cur,
                    name: bm.to_string(),
                    id: id.to_string(),
                    start: self.len(),
                    end: None,
                    para: self.cur_para[self.cur],
                    end_para: 0,
                    note: self.cur_note,
                });
                self.open_bms.insert((self.cur, id.to_string()), k);
            }
            "bookmarkEnd" => {
                if let Some(id) = c.attribute((NS_W, "id"))
                    && let Some(k) = self.open_bms.remove(&(self.cur, id.to_string()))
                {
                    self.m.bookmarks[k].end = Some(self.len());
                    self.m.bookmarks[k].end_para = self.cur_para[self.cur];
                }
            }
            "drawing" | "pict" | "object" => {
                self.push(OBJ);
                self.walk(c);
            }
            _ => self.walk(c),
        }
    }

    fn para(&mut self, p: Node<'t, 'i>) {
        let no = self.para_no[self.cur].get(&p.id()).copied().unwrap_or(0);
        let prev = self.cur_para[self.cur];
        self.cur_para[self.cur] = no;
        let start = self.len();
        if self.stories[self.cur].kind == StoryKind::Body
            && self.copy == 0
            && let Some(&h) = no.checked_sub(1).and_then(|i| self.heads.get(i))
            && h > 0
        {
            self.m.events.push(Ev::Heading(h));
        }
        self.walk(p);
        self.m.chars[self.cur].push(PARA);
        let end = self.len();
        let cur = self.cur;
        if let Some(slot) = no.checked_sub(1).and_then(|i| self.m.paras[cur].get_mut(i)) {
            *slot = Some((start, end));
        }
        self.cur_para[self.cur] = prev;
        // 一节到这一段为止（正文里最外层的段）
        if self.stories[self.cur].kind == StoryKind::Body
            && self.copy == 0
            && p.parent().is_some_and(|b| is(&b, "body"))
            && child(p, "pPr").and_then(|pp| child(pp, "sectPr")).is_some()
        {
            self.sect += 1;
        }
    }

    fn new_field(&mut self, begin: usize, instr: String) -> usize {
        let in_code = match self.stacks[self.cur].last() {
            Some(o) if o.code => {
                let fid = o.fid;
                self.m.fields[fid].code_nested = true;
                true
            }
            _ => false,
        };
        let fid = self.m.fields.len();
        let at = self.len();
        self.m.fields.push(Fld {
            story: self.cur,
            para: self.cur_para[self.cur],
            note: self.cur_note,
            begin,
            instr,
            copy: self.copy > 0,
            in_code,
            code_nested: false,
            region: Err("没有结果"),
            res: (at, at),
            at,
        });
        self.m.events.push(Ev::Field(fid));
        fid
    }

    fn fld_char(&mut self, c: Node<'t, 'i>) {
        match c.attribute((NS_W, "fldCharType")) {
            Some("begin") => {
                let rpr = c
                    .parent()
                    .filter(|r| is(r, "r"))
                    .and_then(|r| child(r, "rPr"))
                    .map(|x| self.stories[self.cur].src[x.range()].to_string())
                    .unwrap_or_default();
                let fid = self.new_field(c.range().start, String::new());
                self.stacks[self.cur].push(Open {
                    fid,
                    code: true,
                    sep: None,
                    rpr,
                });
            }
            Some("separate") => {
                let len = self.len();
                if let Some(o) = self.stacks[self.cur].last_mut()
                    && o.code
                {
                    o.code = false;
                    o.sep = Some(c.id());
                    self.m.fields[o.fid].res.0 = len;
                }
            }
            Some("end") => {
                let len = self.len();
                let Some(o) = self.stacks[self.cur].pop() else {
                    return;
                };
                let f = &mut self.m.fields[o.fid];
                match o.sep {
                    Some(sep) => {
                        f.res.1 = len;
                        let tree = &self.trees[self.cur];
                        let src = &self.stories[self.cur].src;
                        f.region = match tree.get_node(sep) {
                            Some(s) => complex_region(src, s, c, &o.rpr),
                            None => Err("找不到结果的开头"),
                        };
                    }
                    None => {
                        f.res = (len, len);
                        f.region = Err("域没有结果那一段");
                    }
                }
            }
            _ => {}
        }
    }

    fn fld_simple(&mut self, c: Node<'t, 'i>) {
        let instr = c.attribute((NS_W, "instr")).unwrap_or("").to_string();
        let fid = self.new_field(c.range().start, instr);
        let rpr = String::new();
        self.stacks[self.cur].push(Open {
            fid,
            code: false,
            sep: None,
            rpr,
        });
        let start = self.len();
        self.walk(c);
        self.stacks[self.cur].pop();
        let end = self.len();
        let src = &self.stories[self.cur].src;
        let f = &mut self.m.fields[fid];
        f.res = (start, end);
        f.region = simple_region(src, c);
    }

    fn note_ref(&mut self, c: Node<'t, 'i>, name: &str) {
        if !self.visible() {
            return;
        }
        let kind = if name == "footnoteReference" {
            StoryKind::Footnotes
        } else {
            StoryKind::Endnotes
        };
        let Some(id) = c
            .attribute((NS_W, "id"))
            .and_then(|v| v.trim().parse::<i64>().ok())
        else {
            return;
        };
        self.push(OBJ);
        let custom = matches!(
            c.attribute((NS_W, "customMarkFollows")),
            Some("1" | "true" | "on")
        );
        self.m.notes.push(NoteRef {
            story: self.cur,
            pos: self.len() - 1,
            kind,
            id,
            custom,
            sect: self.sect,
            copy: self.copy > 0,
        });
        if self.stories[self.cur].kind == StoryKind::Body && self.copy == 0 {
            self.walk_note(kind, id);
        }
    }

    fn walk_note(&mut self, kind: StoryKind, id: i64) {
        let Some(&(story, node)) = self.notes_of.get(&(kind, id)) else {
            return;
        };
        if !self.walked.insert((story, id)) {
            return;
        }
        let Some(n) = self.trees[story].get_node(node) else {
            return;
        };
        let (cur, note) = (self.cur, self.cur_note);
        self.cur = story;
        self.cur_note = Some(id);
        self.walk(n);
        self.cur = cur;
        self.cur_note = note;
    }

    /// 部件走完：没收尾的域
    fn finish_story(&mut self, s: usize) {
        let len = self.m.chars[s].len();
        while let Some(o) = self.stacks[s].pop() {
            let f = &mut self.m.fields[o.fid];
            f.res.1 = len;
            f.region = Err("域没有结尾");
        }
    }
}

/// 结果里的 run 能不能整个换掉：只有格式和字、制表符、换行这类
fn plain_run(r: Node) -> Result<(), &'static str> {
    for k in r.children().filter(|k| k.is_element()) {
        if k.tag_name().namespace() != Some(NS_W) && !matches!(k.tag_name().name(), "rPr" | "t") {
            return Err("结果里有图片、公式这类东西");
        }
        match k.tag_name().name() {
            "rPr"
            | "t"
            | "tab"
            | "br"
            | "cr"
            | "noBreakHyphen"
            | "softHyphen"
            | "lastRenderedPageBreak" => {}
            "fldChar" | "instrText" => return Err("结果里套着别的域"),
            _ => return Err("结果里有图片、脚注引用这类东西"),
        }
    }
    Ok(())
}

/// 结果那一段里能留着的记号：（开头类的放前面）
fn marker(n: Node) -> Option<bool> {
    if n.tag_name().namespace() != Some(NS_W) {
        return None;
    }
    match n.tag_name().name() {
        "bookmarkStart" | "commentRangeStart" | "permStart" | "moveFromRangeStart"
        | "moveToRangeStart" | "proofErr" => Some(true),
        "bookmarkEnd" | "commentRangeEnd" | "permEnd" | "moveFromRangeEnd" | "moveToRangeEnd" => {
            Some(false)
        }
        _ => None,
    }
}

/// 一串兄弟节点（结果那一段）：每个 run 都能换、记号分前后、第一个 run 的格式
fn collect<'a, 'i: 'a>(
    src: &str,
    nodes: impl Iterator<Item = Node<'a, 'i>>,
) -> Result<(String, String, Option<String>), &'static str> {
    let (mut before, mut after, mut rpr) = (String::new(), String::new(), None);
    for k in nodes {
        if k.is_text() {
            continue;
        }
        if !k.is_element() {
            continue;
        }
        if k.has_tag_name((NS_M, "oMath"))
            && k.descendants().filter(|x| x.is_element()).all(|x| {
                matches!(
                    x.tag_name().name(),
                    "oMath" | "r" | "rPr" | "rFonts" | "t" | "sty" | "nor"
                )
            })
        {
            continue;
        }
        if is(&k, "r") || k.has_tag_name((NS_M, "r")) {
            plain_run(k)?;
            if rpr.is_none() {
                rpr = Some(
                    child(k, "rPr")
                        .map(|x| src[x.range()].to_string())
                        .unwrap_or_default(),
                );
            }
            continue;
        }
        match marker(k) {
            Some(true) => before.push_str(&src[k.range()]),
            Some(false) => after.push_str(&src[k.range()]),
            None => {
                return Err(if is(&k, "ins") || is(&k, "del") {
                    "结果里有修订"
                } else if is(&k, "fldSimple") {
                    "结果里套着别的域"
                } else {
                    "结果的写法少见"
                });
            }
        }
    }
    Ok((before, after, rpr))
}

fn complex_region(
    src: &str,
    sep: Node,
    end: Node,
    begin_rpr: &str,
) -> Result<Region, &'static str> {
    let (Some(sr), Some(er)) = (sep.parent(), end.parent()) else {
        return Err("结果的写法少见");
    };
    if !(is(&sr, "r") && is(&er, "r")
        || sr.has_tag_name((NS_M, "r")) && er.has_tag_name((NS_M, "r")))
    {
        return Err("结果的写法少见");
    }
    if sr.id() == er.id() {
        // separate 和 end 在同一个 run 里
        let mut k = sep.next_sibling();
        while let Some(n) = k {
            if n.id() == end.id() {
                break;
            }
            if n.is_element() {
                if n.tag_name().namespace() != Some(NS_W) {
                    return Err("结果里有图片、公式这类东西");
                }
                match n.tag_name().name() {
                    "t"
                    | "tab"
                    | "br"
                    | "cr"
                    | "noBreakHyphen"
                    | "softHyphen"
                    | "lastRenderedPageBreak" => {}
                    _ => return Err("结果的写法少见"),
                }
            }
            k = n.next_sibling();
        }
        return Ok(Region {
            math: None,
            range: (sep.range().end, end.range().start),
            before: String::new(),
            after: String::new(),
            rpr: String::new(),
            inside: true,
            open: None,
        });
    }
    // separate 是它那个 run 的最后一个元素，end 是它那个 run 的第一个（格式除外）
    if sr.children().rfind(|k| k.is_element()).map(|k| k.id()) != Some(sep.id()) {
        return Err("结果的写法少见");
    }
    if er
        .children()
        .find(|k| k.is_element() && !is(k, "rPr") && !k.has_tag_name((NS_M, "rPr")))
        .map(|k| k.id())
        != Some(end.id())
    {
        return Err("结果的写法少见");
    }
    if sr.parent().map(|p| p.id()) != er.parent().map(|p| p.id()) {
        return Err("结果跨段或不在同一层");
    }
    let mut nodes = Vec::new();
    let mut k = sr.next_sibling();
    while let Some(n) = k {
        if n.id() == er.id() {
            break;
        }
        nodes.push(n);
        k = n.next_sibling();
    }
    if k.is_none() {
        return Err("结果跨段或不在同一层");
    }
    let (before, after, rpr) = collect(src, nodes.into_iter())?;
    Ok(Region {
        math: sr
            .has_tag_name((NS_M, "r"))
            .then(|| sr.lookup_prefix(NS_M).unwrap_or("m").to_string()),
        range: (sr.range().end, er.range().start),
        before,
        after,
        rpr: rpr.unwrap_or_else(|| begin_rpr.to_string()),
        inside: false,
        open: None,
    })
}

fn simple_region(src: &str, n: Node) -> Result<Region, &'static str> {
    let r = n.range();
    let raw = &src[r.clone()];
    if n.first_child().is_none() && raw.ends_with("/>") {
        let head = raw[..raw.len() - 2].trim_end();
        return Ok(Region {
            math: None,
            range: (r.start, r.end),
            before: String::new(),
            after: String::new(),
            rpr: String::new(),
            inside: false,
            open: Some(format!("{head}>")),
        });
    }
    let start = crate::patch::start_tag_end(src, n);
    let close = raw.rfind("</").map_or(r.end, |i| r.start + i);
    let (before, after, rpr) = collect(src, n.children())?;
    Ok(Region {
        math: None,
        range: (start, close),
        before,
        after,
        rpr: rpr.unwrap_or_default(),
        inside: false,
        open: None,
    })
}

fn note_pr(n: Option<Node>) -> NotePr {
    let Some(n) = n else {
        return NotePr::default();
    };
    let get = |k: &str| child(n, k).and_then(crate::patch::wval).map(str::to_string);
    NotePr {
        fmt: get("numFmt"),
        start: get("numStart").and_then(|v| v.trim().parse().ok()),
        restart: get("numRestart"),
    }
}

/// 读好的部件：正文、脚注、尾注、页眉页脚；另交 `settings.xml` 的原文
pub(crate) fn stories(doc: &crate::Document) -> (Vec<Story>, Option<String>) {
    let main = doc.main_part().to_string();
    let rels = crate::patch::Rels::of(doc, &main);
    let mut names: Vec<(String, StoryKind)> = vec![(main.clone(), StoryKind::Body)];
    if let Some(f) = rels.by_type("footnotes") {
        names.push((f.to_string(), StoryKind::Footnotes));
    }
    if let Some(e) = rels.by_type("endnotes") {
        names.push((e.to_string(), StoryKind::Endnotes));
    }
    let mut hf: Vec<String> = rels
        .list
        .iter()
        .filter(|r| r.1 == "header" || r.1 == "footer")
        .map(|r| r.2.clone())
        .collect();
    hf.sort();
    hf.dedup();
    names.extend(hf.into_iter().map(|n| (n, StoryKind::HeaderFooter)));
    let mut out = Vec::new();
    for (name, kind) in names {
        let Ok(src) = doc.package().get_str(&name) else {
            continue;
        };
        out.push(Story {
            name,
            kind,
            src,
            w: String::new(),
        });
    }
    let settings = rels
        .by_type("settings")
        .and_then(|s| doc.package().get_str(s).ok());
    (out, settings)
}

/// 走一遍：`heads` 是正文每段的标题级别（「读」的 `heading`），`settings` 是 `settings.xml` 的原文
pub(crate) fn scan(
    mut stories: Vec<Story>,
    settings: Option<&str>,
    heads: &[u8],
) -> crate::Result<Model> {
    let mut trees = Vec::new();
    for s in &stories {
        trees.push(crate::outline::parse(&s.src).map_err(|e| e.in_part(&s.name))?);
    }
    let prefixes: Vec<String> = trees
        .iter()
        .map(|t| {
            t.root_element()
                .lookup_prefix(NS_W)
                .unwrap_or("w")
                .to_string()
        })
        .collect();
    let mut para_no = Vec::new();
    let mut paras = Vec::new();
    let mut notes_of = HashMap::new();
    for (k, (s, t)) in stories.iter().zip(&trees).enumerate() {
        let map: HashMap<NodeId, usize> = t
            .descendants()
            .filter(|n| is(n, "p"))
            .enumerate()
            .map(|(i, p)| (p.id(), i + 1))
            .collect();
        paras.push(vec![None; map.len()]);
        para_no.push(map);
        let tag = match s.kind {
            StoryKind::Footnotes => "footnote",
            StoryKind::Endnotes => "endnote",
            _ => continue,
        };
        for n in t.root_element().children().filter(|n| is(n, tag)) {
            if let Some(id) = n
                .attribute((NS_W, "id"))
                .and_then(|v| v.trim().parse::<i64>().ok())
            {
                notes_of.insert((s.kind, id), (k, n.id()));
            }
        }
    }
    // 节：最外层段落里的 sectPr 和正文最后的，按先后
    let mut sections = Vec::new();
    if let Some(body) = trees[0].descendants().find(|n| is(n, "body")) {
        let top_para = |p: Node| {
            is(&p, "pPr")
                && p.parent()
                    .and_then(|x| x.parent())
                    .is_some_and(|b| is(&b, "body"))
        };
        for sp in body.descendants().filter(|n| is(n, "sectPr")) {
            if sp.parent().is_some_and(|p| is(&p, "body") || top_para(p)) {
                sections.push((
                    note_pr(child(sp, "footnotePr")),
                    note_pr(child(sp, "endnotePr")),
                ));
            }
        }
    }
    let settings_pr = match settings.map(crate::outline::parse) {
        Some(Ok(t)) => {
            let root = t.root_element();
            (
                note_pr(child(root, "footnotePr")),
                note_pr(child(root, "endnotePr")),
            )
        }
        _ => (NotePr::default(), NotePr::default()),
    };
    let n = stories.len();
    let mut w = Walker {
        trees: &trees,
        stories: &stories,
        heads,
        cur: 0,
        stacks: (0..n).map(|_| Vec::new()).collect(),
        para_no,
        cur_para: vec![0; n],
        cur_note: None,
        copy: 0,
        notes_of,
        walked: HashSet::new(),
        open_bms: HashMap::new(),
        sect: 0,
        m: Model {
            stories: Vec::new(),
            fields: Vec::new(),
            chars: vec![Vec::new(); n],
            paras,
            bookmarks: Vec::new(),
            notes: Vec::new(),
            events: Vec::new(),
            sections,
            settings: settings_pr,
        },
    };
    w.walk(trees[0].root_element());
    w.finish_story(0);
    // 没被引用的脚注尾注、页眉页脚
    for s in 1..n {
        w.cur = s;
        match stories[s].kind {
            StoryKind::Footnotes | StoryKind::Endnotes => {
                let kind = stories[s].kind;
                let tag = if kind == StoryKind::Footnotes {
                    "footnote"
                } else {
                    "endnote"
                };
                for note in trees[s].root_element().children().filter(|x| is(x, tag)) {
                    let Some(id) = note
                        .attribute((NS_W, "id"))
                        .and_then(|v| v.trim().parse::<i64>().ok())
                    else {
                        continue;
                    };
                    if w.walked.insert((s, id)) {
                        w.cur_note = Some(id);
                        w.walk(note);
                        w.cur_note = None;
                    }
                }
            }
            _ => w.walk(trees[s].root_element()),
        }
        w.finish_story(s);
    }
    let mut m = w.m;
    drop(trees);
    for (s, w) in stories.iter_mut().zip(prefixes) {
        s.w = w;
    }
    m.stories = stories;
    Ok(m)
}
