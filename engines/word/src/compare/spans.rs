//! 对比里跨段的域（目录、参考文献表，和别的开头、结尾不在同一段的域）：在一个容器里找出来、两份配成对，
//! 按域的开头和结尾把两边的块切成几截（域前、域里、域后），各截自己对齐，旧稿的段才不会抄到域的另一边去。
//!
//! 域的开头（`begin` 到 `separate`）、结尾（`end`）各在一段里：前面没有字的算这一段的头，这一段归后一截；
//! 后面没有字的算这一段的尾，这一段归前一截；有一份前后都有字的，两份都在那里把段切成两半，各归一截（[`Stretch`]）。
//! 抄来的删除要紧贴着这个位置放时，把那一段在这里切开（[`Edge`]）。结果里套着的跨段的域一样，在外层那一截里再切。

use std::collections::HashMap;
use std::ops::Range;

use roxmltree::Node;

use super::{pair_by, similarity};
use crate::dom::in_fallback;
use crate::patch::{self, Patch};
use crate::{NS_M, NS_W};

/// 开头和结尾在同一段里也算的域（只有一条的目录、文献表）
pub(super) fn listing(instr: &str) -> bool {
    matches!(patch::field_label(instr), "目录" | "参考文献表")
}

/// 域的一头：在第几块、那一段从哪开始、装着它的 run 从哪到哪、这一段里它的前后有没有字
#[derive(Clone, Copy, Debug)]
struct End {
    block: usize,
    para: usize,
    runs: (usize, usize),
    /// 域结构自己从哪到哪（旧稿的可能和字在同一个 run 里）
    own: (usize, usize),
    before: bool,
    after: bool,
}

impl End {
    fn mid(&self) -> bool {
        self.before && self.after
    }
}

/// 一个跨段的域
#[derive(Clone, Debug)]
pub(super) struct Span {
    pub(super) code: String,
    /// 它自己的 `fldChar`、`instrText`（在部件里的开头）
    pub(super) pieces: Vec<usize>,
    head: End,
    tail: End,
    /// 结构都在段里自己的 run 里（能在它前后把段切开）
    clean: bool,
    /// 结果里套着的
    inner: Vec<Span>,
}

impl Span {
    /// 每样结构（连套着的域的）→ 归哪个域的开头或结尾
    fn owners(&self, out: &mut HashMap<usize, (usize, bool)>) {
        for p in &self.pieces {
            out.insert(*p, (self.head.own.0, *p == self.tail.own.0));
        }
        self.inner.iter().for_each(|s| s.owners(out));
    }
}

/// 一截的两头正好在段的中间：（那一段的开头，在哪个字节切）
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Edge {
    /// 这一截从这一段的这里开始（前面是域的结构，没有字）
    pub(super) head: Option<(usize, usize)>,
    /// 这一截到这一段的这里为止（后面是域的结构，没有字）
    pub(super) tail: Option<(usize, usize)>,
}

/// 一份里连着的几块；`from`、`to` 有的时候，第一块只算这个字节以后的，最后一块只算这个字节以前的
#[derive(Clone, Debug)]
pub(super) struct Stretch {
    pub(super) blocks: Range<usize>,
    pub(super) from: Option<usize>,
    pub(super) to: Option<usize>,
}

/// 两边对着的一截
#[derive(Clone, Debug)]
pub(super) struct Zone {
    pub(super) old: Stretch,
    pub(super) new: Stretch,
    pub(super) edge: Edge,
}

/// 占位置、看得见的东西
fn content(n: &Node) -> bool {
    match n.tag_name().namespace() {
        Some(NS_W) => match n.tag_name().name() {
            "t" => n.text().is_some_and(|t| !t.is_empty()),
            "tab" | "br" | "cr" | "noBreakHyphen" | "sym" | "drawing" | "pict" | "object"
            | "footnoteReference" | "endnoteReference" => true,
            _ => false,
        },
        Some(NS_M) => n.tag_name().name() == "oMath",
        _ => false,
    }
}

/// 一段自己的域结构和看得见的东西，按先后（不进文本框、段落属性、公式、修订拿掉的字）
fn walk<'a, 'i>(n: Node<'a, 'i>, out: &mut Vec<Node<'a, 'i>>) {
    for c in n.children().filter(|c| c.is_element()) {
        if patch::is(&c, "fldChar") || patch::is(&c, "instrText") || content(&c) {
            out.push(c);
        } else if !["pPr", "rPr", "del", "moveFrom", "txbxContent"]
            .iter()
            .any(|x| patch::is(&c, x))
            && !in_fallback(c)
        {
            walk(c, out);
        }
    }
}

fn kind<'a>(n: &Node<'a, '_>) -> Option<&'a str> {
    n.attribute((NS_W, "fldCharType"))
}

/// 一个容器里跨段的域（套着的在 [`Span::inner`]）；`blocks` 是它的块。表格、内容控件里有半截的域时一个都不认
pub(super) fn find(blocks: &[Node]) -> Vec<Span> {
    struct Open<'a, 'i> {
        block: usize,
        begin: Node<'a, 'i>,
        code: String,
        pieces: Vec<Node<'a, 'i>>,
        separate: Option<(usize, Node<'a, 'i>)>,
        inner: Vec<Span>,
    }
    let mut out = Vec::new();
    let mut open: Vec<Open> = Vec::new();
    // 域代码里套着几层域（算外面那个域的结构）
    let mut in_code = 0usize;
    for (b, p) in blocks.iter().enumerate() {
        if !patch::is(p, "p") {
            let mut d = 0i64;
            for n in p.descendants().filter(|n| patch::is(n, "fldChar")) {
                d += match kind(&n) {
                    Some("begin") => 1,
                    Some("end") => -1,
                    _ => 0,
                };
                if d < 0 {
                    return Vec::new();
                }
            }
            if d != 0 {
                return Vec::new();
            }
            continue;
        }
        let mut items = Vec::new();
        walk(*p, &mut items);
        for n in items.iter().filter(|n| !content(n)) {
            if kind(n) == Some("begin") {
                if open.last().is_some_and(|o| o.separate.is_none()) {
                    in_code += 1;
                } else {
                    open.push(Open {
                        block: b,
                        begin: *n,
                        code: String::new(),
                        pieces: Vec::new(),
                        separate: None,
                        inner: Vec::new(),
                    });
                }
            }
            let Some(o) = open.last_mut() else {
                // 没有开头的结尾
                return Vec::new();
            };
            o.pieces.push(*n);
            if in_code > 0 {
                in_code -= (kind(n) == Some("end")) as usize;
                continue;
            }
            if patch::is(n, "instrText") && o.separate.is_none() {
                o.code.push_str(n.text().unwrap_or(""));
            }
            if kind(n) == Some("separate") {
                o.separate = Some((b, *n));
            }
            if kind(n) != Some("end") {
                continue;
            }
            let Some(o) = open.pop() else { continue };
            let list = open.last_mut().map_or(&mut out, |o| &mut o.inner);
            let sep = o
                .separate
                .filter(|(sb, _)| *sb == o.block && (b != *sb || listing(&o.code)));
            let Some((_, sep)) = sep else {
                list.extend(o.inner);
                continue;
            };
            let end_of = |block: usize, first: Node, last: Node| -> End {
                let mut here = Vec::new();
                walk(blocks[block], &mut here);
                let run = |n: Node| n.parent().map_or(n.range(), |r| r.range());
                End {
                    block,
                    para: blocks[block].range().start,
                    runs: (run(first).start, run(last).end),
                    own: (first.range().start, last.range().end),
                    before: here
                        .iter()
                        .any(|c| content(c) && c.range().start < first.range().start),
                    after: here
                        .iter()
                        .any(|c| content(c) && c.range().start > last.range().start),
                }
            };
            let clean = o.pieces.iter().all(|n| {
                n.parent().is_some_and(|r| {
                    patch::is(&r, "r")
                        && !r.children().any(|c| content(&c))
                        && r.parent().is_some_and(|p| patch::is(&p, "p"))
                })
            });
            list.push(Span {
                head: end_of(o.block, o.begin, sep),
                tail: end_of(b, *n, *n),
                code: o.code,
                pieces: o.pieces.iter().map(|n| n.range().start).collect(),
                clean,
                inner: o.inner,
            });
        }
    }
    out
}

/// 和字、和别的域写在同一个 run 里的域结构（`<w:r><w:fldChar/><w:t>…</w:t></w:r>`）各切成单独的 run：交回要做的替换
pub(super) fn split_runs(src: &str, blocks: &[Node], spans: &[Span]) -> Vec<Patch> {
    let mut owners = HashMap::new();
    spans.iter().for_each(|s| s.owners(&mut owners));
    let mut out = Vec::new();
    for r in blocks
        .iter()
        .filter(|b| patch::is(b, "p"))
        .flat_map(|p| p.children().filter(|c| patch::is(c, "r")))
    {
        let mut parts: Vec<(Option<&(usize, bool)>, usize)> = Vec::new();
        for c in r
            .children()
            .filter(|c| c.is_element() && !patch::is(c, "rPr"))
        {
            let own = owners.get(&c.range().start);
            if parts.last().is_none_or(|p| p.0 != own) {
                parts.push((own, c.range().start));
            }
        }
        if parts.len() < 2 {
            continue;
        }
        let mut head = src[r.range().start..patch::start_tag_end(src, r)].to_string();
        let name = crate::dom::qname(src, r);
        if let Some(pr) = patch::child(r, "rPr") {
            head.push_str(&src[pr.range()]);
        }
        for (k, (_, at)) in parts.iter().enumerate().skip(1) {
            out.push(Patch {
                range: (*at, *at),
                text: format!("</{name}>{head}"),
                seq: k,
            });
        }
    }
    out
}

/// 一头切在第几块前面，新稿那边切在段的哪里
fn cut(e: &End, start: bool, last: usize) -> Option<(usize, Edge, Edge)> {
    // 交回（切在哪，前一截的边，后一截的边）
    let prefix = !e.before && e.block >= last;
    let suffix = !e.after && e.block + 1 >= last;
    let none = Edge::default();
    let as_head = Edge {
        head: Some((e.para, e.runs.1)),
        ..none
    };
    let as_tail = Edge {
        tail: Some((e.para, e.runs.0)),
        ..none
    };
    if start && prefix {
        Some((e.block, none, as_head))
    } else if suffix {
        Some((e.block + 1, as_tail, none))
    } else if prefix {
        Some((e.block, none, as_head))
    } else if start && e.block >= last {
        Some((e.block, none, none))
    } else if e.block + 1 >= last {
        Some((e.block + 1, none, none))
    } else {
        None
    }
}

/// 切到了哪：前面的已经分好，下一截从这里开始
#[derive(Clone, Default)]
struct Cuts<'a> {
    old: (usize, Option<usize>),
    new: (usize, Option<usize>),
    edge: Edge,
    zones: Vec<Zone>,
    /// 配上的域
    used: Vec<(&'a Span, &'a Span)>,
}

impl<'a> Cuts<'a> {
    /// 分出一截，到（第几块，这一块的哪个字节）为止
    fn push(&mut self, old: (usize, Option<usize>), new: (usize, Option<usize>), tail: Edge) {
        let stretch = |a: (usize, Option<usize>), b: (usize, Option<usize>)| Stretch {
            blocks: a.0..b.0 + b.1.is_some() as usize,
            from: a.1,
            to: b.1,
        };
        self.zones.push(Zone {
            old: stretch(self.old, old),
            new: stretch(self.new, new),
            edge: Edge {
                tail: tail.tail,
                ..self.edge
            },
        });
    }

    /// 在一对域的开头（`start`）或结尾切一刀；切不开的交 false
    fn end(&mut self, x: &End, y: &End, start: bool) -> bool {
        let shared = |e: &End, at: (usize, Option<usize>)| at.1.is_some() && at.0 == e.block;
        if x.mid() || y.mid() || shared(x, self.old) || shared(y, self.new) {
            if x.block < self.old.0 || y.block < self.new.0 {
                return false;
            }
            let tail = Edge {
                tail: Some((y.para, y.runs.0)),
                ..Edge::default()
            };
            self.push((x.block, Some(x.own.0)), (y.block, Some(y.runs.0)), tail);
            self.old = (x.block, Some(x.own.1));
            self.new = (y.block, Some(y.runs.1));
            self.edge = Edge {
                head: Some((y.para, y.runs.1)),
                ..Edge::default()
            };
            return true;
        }
        // 旧稿的结尾单独占一段、新稿的在后面那段的开头：旧稿那个空段归域后，拒绝以后它的段落标记还在域外
        let mut x = *x;
        x.after |= !start && !x.before && !y.before && y.after;
        let (Some(a), Some((b, before, after))) =
            (cut(&x, start, self.old.0), cut(y, start, self.new.0))
        else {
            return false;
        };
        self.push((a.0, None), (b, None), before);
        (self.old, self.new, self.edge) = ((a.0, None), (b, None), after);
        true
    }

    /// 两份的域配成对（同一种，按先后，域代码越像越好），逐对切；套着的在外面那对里再配
    fn pairs(&mut self, old: &'a [Span], new: &'a [Span]) {
        let pairs = pair_by(old.len(), new.len(), |i, j| {
            let (a, b) = (&old[i].code, &new[j].code);
            (new[j].clean && patch::field_label(a) == patch::field_label(b))
                .then(|| 1.0 + similarity(a, b))
        });
        for (i, j) in pairs {
            let (a, b) = (&old[i], &new[j]);
            let undo = self.clone();
            self.used.push((a, b));
            let mut ok = self.end(&a.head, &b.head, true);
            if ok {
                self.pairs(&a.inner, &b.inner);
                ok = self.end(&a.tail, &b.tail, false);
            }
            // 和前一个域挤在同一段里、切不开的不配
            if !ok {
                *self = undo;
            }
        }
    }
}

/// 按两份配上的域把两边切成几截；另给配上的域
pub(super) fn zones<'a>(
    old: &'a [Span],
    new: &'a [Span],
    old_len: usize,
    new_len: usize,
) -> (Vec<Zone>, Vec<(&'a Span, &'a Span)>) {
    let mut c = Cuts::default();
    c.pairs(old, new);
    c.push((old_len, None), (new_len, None), Edge::default());
    (c.zones, c.used)
}
