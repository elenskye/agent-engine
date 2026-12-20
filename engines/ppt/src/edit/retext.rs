//! 换字：只动不同的那几个字，前后的粗体、颜色、链接留着。输入一个 `txBody` 的原文和新的字，交回字节补丁、
//! 字的改动表（给批注锚点用）和改完应该读成什么样。不碰文件，也不碰模型以外的东西。
//!
//! 三步：新旧按行对齐（软换行在 `ppt_read` 里也显示成一行）→ 对上的行里求字的差异 → 照差异打补丁。
use super::{
    A, allowed, esc,
    patch::{Patch, copy, kid, kids, qualify, set_attr, tag},
    text::{bold, east_asian},
};
use crate::{
    model::{Para, SpanKind, TextBody},
    read::render,
};
use engine_core::find::combining;
use roxmltree::Node;
use std::{collections::BTreeMap, ops::Range};

/// 要怎么换；文字照清单里的写法。
#[derive(Debug, Clone, Copy)]
pub(super) enum Ask<'s> {
    /// 整个框。
    All(&'s str),
    /// 只换第几段（下标）；新字多出来的行成为新段。
    Para(usize, &'s str),
    /// 一句原话，有几处换几处。
    Phrase { find: &'s str, with: &'s str },
}

/// 这个框的字在 `ppt_read` 里怎么显示，照抄回来时要还原。
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Style {
    /// 表格的格子：换行写成 `<br>`，`|` 前面有 `\`。
    pub cell: bool,
    /// 行首的缩进当级别；标题、格子不当。
    pub levels: bool,
    /// 在几层组合里，显示时每行多缩了这么多格。
    pub indent: usize,
}

#[derive(Debug, Default)]
pub(super) struct Retext {
    pub patches: Vec<Patch>,
    pub edits: Vec<TextEdit>,
    /// 改完的各段。
    pub want: Vec<Want>,
    /// 随着字去掉的链接，照 `ppt_read` 的写法。
    pub lost: Vec<String>,
    /// [`Ask::Phrase`] 换在哪。
    pub hits: Vec<Hit>,
}

/// 锚点数字用的那一串里，从 `at` 起的 `old` 个 UTF-16 单元换成了 `new` 个。照先后，位置都按改之前的算。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TextEdit {
    pub at: usize,
    pub old: usize,
    pub new: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Want {
    pub level: u8,
    /// 软换行是 `\u{b}`。
    pub text: String,
    /// 写了 `**` 的字，第几个。
    pub bold: Vec<usize>,
    /// 一点没动的是原来的第几段。
    pub same: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Hit {
    /// 第几条改动。
    pub edit: usize,
    pub para: usize,
    /// 带前后几个字。
    pub before: String,
    pub after: String,
}

/// 做不了的：第几条改动、为什么。
pub(super) type Refusals = Vec<(usize, String)>;

/// 对齐、求差异时最多比这么多格，再多就只认一样的开头和结尾。
const MAX_CELLS: usize = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PieceKind {
    Text,
    Break,
    /// 自动填的字、公式：整个留着，里面不能改。
    Fixed,
    /// 不认识的：所在的段都不能改。
    Unknown,
}

struct Piece<'a, 'i> {
    node: Node<'a, 'i>,
    kind: PieceKind,
    units: Range<usize>,
    /// 文件里存的字。自动填的字显示出来的是占位写法，和它不一样。
    stored: String,
    bold: bool,
    link: Option<String>,
}
impl<'a, 'i> Piece<'a, 'i> {
    fn look(&self) -> Option<Node<'a, 'i>> {
        kid(self.node, A, "rPr")
    }
    fn raised(&self) -> Option<&'a str> {
        self.look()?.attribute("baseline").filter(|v| *v != "0")
    }
}

/// 一行：照 `ppt_read` 的显示，不带缩进和链接的后缀。
struct Line {
    units: Range<usize>,
    shown: String,
    stored: String,
}

/// 原来的一段。
struct Old<'a, 'i> {
    node: Node<'a, 'i>,
    level: u8,
    pieces: Vec<Piece<'a, 'i>>,
    /// 显示出来的每个字：软换行是 `\n`。
    units: Vec<char>,
    /// 每个字属于哪一截。
    of: Vec<usize>,
    lines: Vec<Line>,
}

impl<'a, 'i> Old<'a, 'i> {
    fn new(node: Node<'a, 'i>, para: &Para) -> Self {
        // 粗不粗、有没有链接看求值后的：照字数对上原文的每一截。
        let mut spans = para.spans.iter().filter(|s| s.what == SpanKind::Text);
        let mut formulas = para.spans.iter().filter(|s| s.what == SpanKind::Math);
        let mut left = 0;
        let mut now = None;
        let (mut units, mut of) = (Vec::new(), Vec::new());
        let mut pieces: Vec<Piece<'a, 'i>> = Vec::new();
        for child in node.children().filter(|n| n.is_element()) {
            let is = |name| child.has_tag_name((A, name));
            let raw = || -> String {
                let t = kid(child, A, "t");
                let texts = t.iter().flat_map(|t| t.children());
                texts
                    .filter(|t| t.is_text())
                    .filter_map(|t| t.text())
                    .collect()
            };
            // 种类、存着的字、显示出来的字。
            let (kind, stored, shown) = if is("pPr") || is("endParaRPr") {
                continue;
            } else if is("r") {
                let raw = raw();
                let shown = raw.replace('\r', "\n");
                (PieceKind::Text, raw, shown)
            } else if is("br") {
                (PieceKind::Break, "\u{b}".into(), "\n".into())
            } else if is("fld") {
                let field = render::field(child.attribute("type").unwrap_or_default());
                (PieceKind::Fixed, raw(), field.into())
            } else if let Some(span) = is_formula(child).then(|| formulas.next()).flatten() {
                (PieceKind::Fixed, span.text.clone(), span.text.clone())
            } else {
                (PieceKind::Unknown, String::new(), String::new())
            };
            let start = units.len();
            units.extend(shown.chars());
            of.resize(units.len(), pieces.len());
            if kind == PieceKind::Text {
                while left == 0
                    && units.len() > start
                    && let Some(span) = spans.next()
                {
                    left = span.text.chars().count();
                    now = Some(span);
                }
            }
            let count = units.len() - start;
            let span = now.filter(|_| kind == PieceKind::Text && count > 0);
            if kind == PieceKind::Text {
                // 一截不会跨两个 span：格式不同才分开，而一截只有一种格式。
                left = left.saturating_sub(count);
            }
            pieces.push(Piece {
                node: child,
                kind,
                units: start..units.len(),
                stored,
                bold: span.is_some_and(|s| s.props.bold.value),
                link: span.and_then(|s| s.link.as_ref()).map(render::link),
            });
        }
        let mut old = Self {
            node,
            level: para.level,
            pieces,
            units,
            of,
            lines: vec![],
        };
        let mut start = 0;
        for end in 0..=old.units.len() {
            if end == old.units.len() || old.units[end] == '\n' {
                old.lines.push(Line {
                    units: start..end,
                    shown: old.units[start..end].iter().collect(),
                    stored: old.stored(start..end),
                });
                start = end + 1;
            }
        }
        old
    }

    /// 留着的这个字写了 `**`，原来不粗。
    fn thin(&self, unit: usize) -> bool {
        let piece = &self.pieces[self.of[unit]];
        piece.kind == PieceKind::Text && !piece.bold
    }
    fn frozen(&self) -> bool {
        self.pieces.iter().any(|p| p.kind == PieceKind::Unknown)
    }
    /// 这处改动动到了哪个整个留着的东西。
    fn hit_fixed(&self, at: &Range<usize>) -> Option<&Piece<'a, 'i>> {
        self.pieces.iter().find(|p| {
            p.kind == PieceKind::Fixed && at.start < p.units.end && at.end > p.units.start
        })
    }
    /// 这几个字在文件里存的样子；自动填的字只在它的第一个字上给一次。
    fn stored(&self, range: Range<usize>) -> String {
        let mut out = String::new();
        for unit in range {
            let piece = &self.pieces[self.of[unit]];
            match piece.kind {
                PieceKind::Text => out.push(self.units[unit]),
                _ if piece.units.start == unit => out.push_str(&piece.stored),
                _ => {}
            }
        }
        out
    }
    /// 第几个字前面，在锚点数字用的那一串里是第几个单元（从这一段的开头数）。
    fn offset(&self, unit: usize) -> usize {
        self.stored(0..unit).encode_utf16().count()
    }
    fn end_look(&self) -> Option<Node<'a, 'i>> {
        kid(self.node, A, "endParaRPr")
    }
    /// 字最多的那一截：新加的段照它的格式。
    fn main_piece(&self) -> Option<&Piece<'a, 'i>> {
        let text = self.pieces.iter().filter(|p| p.kind == PieceKind::Text);
        // 一样多的取前面的。
        text.rev().max_by_key(|p| p.units.len())
    }
}

/// 一段里的一处改动：这几个字换成新的几个（字、要不要粗）。
struct Edit {
    at: Range<usize>,
    new: Vec<(char, bool)>,
}

/// 原来的一段怎么办。
#[derive(Default)]
struct Plan {
    gone: bool,
    script: Vec<Edit>,
    /// 留着的字里，新写了 `**` 的。
    marks: Vec<usize>,
    level: Option<u8>,
    /// 排在它前面、接在它后面的新段。
    before: Vec<NewPara>,
    after: Vec<NewPara>,
}

impl Plan {
    /// 这几个字改成 `chars`：只记不同的那几处。
    fn change(&mut self, para: &Old<'_, '_>, range: Range<usize>, chars: &[(char, bool)]) {
        let old = &para.units[range.clone()];
        let new: Vec<char> = chars.iter().map(|c| c.0).collect();
        let mut kept = (0, 0);
        let end = (old.len()..old.len(), new.len()..new.len());
        for (at, with) in diff(old, &new).into_iter().chain([end]) {
            let marks = (kept.0..at.start).zip(kept.1..with.start);
            self.marks.extend(
                marks
                    .filter(|(i, j)| chars[*j].1 && para.thin(range.start + i))
                    .map(|(i, _)| range.start + i),
            );
            kept = (at.end, with.end);
            if !at.is_empty() || !with.is_empty() {
                self.script.push(Edit {
                    at: range.start + at.start..range.start + at.end,
                    new: chars[with].to_vec(),
                });
            }
        }
    }
}

struct NewPara {
    /// 照哪一段的格式。
    like: usize,
    level: Option<u8>,
    chars: Vec<(char, bool)>,
}

/// 一截字要在原来的格式上再改什么。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Mods {
    bold: bool,
    /// 去掉链接。
    unlink: bool,
    /// 去掉上下标。
    flat: bool,
    /// 中文写进了标着英文的一截：另标语言，主题的中文字体才认得到。
    chinese: bool,
}

/// 一个字的格式。
#[derive(Clone, Copy, PartialEq)]
struct Look {
    /// 格式照哪一截；段里一截都没有的是 `None`。
    like: Option<usize>,
    mods: Mods,
}

/// 排好的一截。
enum Part {
    /// 原来的一截，原样。
    Whole(usize),
    Text(String, Look),
    Break(Look),
}

struct Body<'t, 'a, 'i> {
    text: &'t str,
    node: Node<'a, 'i>,
    paras: Vec<Old<'a, 'i>>,
    style: Style,
    /// 链接在读出来的字后面跟着的写法。
    suffixes: Vec<String>,
}

pub(super) fn retext(
    text: &str,
    node: Node<'_, '_>,
    model: &TextBody,
    style: Style,
    asks: &[(usize, Ask<'_>)],
) -> Result<Retext, Refusals> {
    let nodes: Vec<_> = kids(node, A, "p").collect();
    let first = asks.first().map_or(0, |a| a.0);
    if nodes.is_empty() || nodes.len() != model.paras.len() {
        return Err(vec![(first, "这个框的字读不准，改不了".into())]);
    }
    let paras: Vec<_> = nodes
        .into_iter()
        .zip(&model.paras)
        .map(|(n, p)| Old::new(n, p))
        .collect();
    let mut suffixes: Vec<String> = paras
        .iter()
        .flat_map(|p| p.pieces.iter().filter_map(|p| p.link.clone()))
        .collect();
    suffixes.sort();
    suffixes.dedup();
    suffixes.retain(|s| {
        !paras
            .iter()
            .any(|p| p.lines.iter().any(|l| l.shown.contains(s)))
    });
    let body = Body {
        text,
        node,
        paras,
        style,
        suffixes,
    };
    let mut plans: Vec<Plan> = body.paras.iter().map(|_| Plan::default()).collect();
    let mut owner = vec![first; plans.len()];
    let mut refused = Refusals::new();
    let mut phrases = Vec::new();
    for &(edit, ask) in asks {
        match ask {
            Ask::All(new) => body.plan_all(new, &mut plans),
            Ask::Para(at, new) if at < plans.len() => {
                let indented = new
                    .lines()
                    .any(|l| render::unescape_line(l).starts_with([' ', '\t']));
                let lines = body.read_lines(new, at..at + 1);
                body.align(at..at + 1, &lines, style.levels && indented, &mut plans);
                owner[at] = edit;
            }
            Ask::Para(at, _) => refused.push((
                edit,
                format!("没有第 {} 段，一共 {} 段", at + 1, plans.len()),
            )),
            Ask::Phrase { find, with } => phrases.push((edit, find, with)),
        }
    }
    let hits = body.plan_phrases(&phrases, &mut plans, &mut owner, &mut refused);
    let mut out = Retext {
        hits,
        ..Default::default()
    };
    body.write(&plans, &owner, &mut out, &mut refused);
    if refused.is_empty() {
        Ok(out)
    } else {
        Err(refused)
    }
}

/// 照读出来的样子抄回来的一行，分出级别和字。
fn read_line(
    line: &str,
    old: Option<(&Line, u8)>,
    levels: bool,
) -> (Option<u8>, Vec<(char, bool)>) {
    let body = line.trim_start_matches([' ', '\t']);
    let mut lead = &line[..line.len() - body.len()];
    let mut own = "";
    if let Some((old, _)) = old {
        let shown = old.shown.as_str();
        let space = &shown[..shown.len() - shown.trim_start_matches([' ', '\t']).len()];
        // 原来的字自己就带着行首的空格：那几格不是级别。
        if !space.is_empty()
            && let Some(rest) = lead.strip_suffix(space)
        {
            (lead, own) = (rest, space);
        }
    }
    let tabs = lead.matches('\t').count();
    let level = (tabs + (lead.len() - tabs) / 2).min(8) as u8;
    // 原文里本来就有 `**`：是字，不是记号。
    let literal = old.is_some_and(|(old, _)| old.shown.contains("**"));
    let runs = if literal {
        vec![(body.to_owned(), false)]
    } else {
        bold(body)
    };
    let chars = own
        .chars()
        .map(|c| (c, false))
        .chain(runs.iter().flat_map(|(s, b)| s.chars().map(|c| (c, *b))))
        .collect();
    (levels.then_some(level), chars)
}

impl<'t, 'a, 'i> Body<'t, 'a, 'i> {
    /// 新的字拆成行，去掉 `ppt_read` 显示时加的东西。
    fn read_lines(&self, new: &str, range: Range<usize>) -> Vec<String> {
        let has = |s: &str| {
            let mut lines = self.paras.iter().flat_map(|p| &p.lines);
            lines.any(|l| l.shown.contains(s))
        };
        let mut text = new
            .replace("\r\n", "\n")
            .replace(['\r', '\u{b}'], "\n")
            .replace("<\\/file-text", "</file-text");
        if self.style.cell {
            if !has("<br>") {
                text = text.replace("<br>", "\n");
            }
            if !has("\\|") {
                text = text.replace("\\|", "|");
            }
        }
        let mut lines: Vec<String> = text
            .lines()
            .map(|l| render::unescape_line(l).to_owned())
            .collect();
        if lines.is_empty() {
            lines.push(String::new());
        }
        let pad = " ".repeat(self.style.indent);
        let olds = || {
            let paras = self.paras[range.clone()].iter();
            paras.flat_map(|p| p.lines.iter().enumerate().map(move |(i, l)| (p, i, l)))
        };
        let as_is = lines.len() == olds().count()
            && lines
                .iter()
                .zip(olds())
                .all(|(new, (p, i, l))| self.same(new, l, if i == 0 { p.level } else { 0 }, true));
        if !pad.is_empty() && !as_is && lines.iter().all(|l| l.is_empty() || l.starts_with(&pad)) {
            for line in &mut lines {
                *line = line.strip_prefix(&pad).unwrap_or(line).to_owned();
            }
        }
        for line in &mut lines {
            if line.trim() == "（空段）" && !has("（空段）") {
                line.clear();
            }
            for suffix in &self.suffixes {
                *line = line.replace(suffix, "");
            }
            line.retain(allowed);
        }
        lines
    }

    /// 抄回来的一行和原来的是不是一样。
    fn same(&self, new: &str, old: &Line, level: u8, levels: bool) -> bool {
        let is = |shown: &str| {
            if self.style.cell {
                new.trim() == shown.trim()
            } else if levels {
                new.strip_prefix(&"  ".repeat(level as usize)) == Some(shown)
            } else {
                new == shown || new.trim_start() == shown.trim_start()
            }
        };
        // 空段的级别读不出来，不当成要改。
        is(&old.shown) || is(&old.stored) || (old.shown.is_empty() && new.trim().is_empty())
    }

    fn plan_all(&self, new: &str, plans: &mut [Plan]) {
        let count = self.paras.len();
        let mut lines = self.read_lines(new, 0..count);
        if lines.iter().all(|l| l.trim().is_empty()) {
            let blank = |p: &Old<'_, '_>| p.units.iter().all(|c| c.is_whitespace());
            if self.paras.iter().all(blank) {
                return;
            }
            // 清掉：留第一段，空的。
            plans[0].script.push(Edit {
                at: 0..self.paras[0].units.len(),
                new: vec![],
            });
            for plan in &mut plans[1..] {
                plan.gone = true;
            }
            return;
        }
        // 结尾的空段、空行读不出来：不管新字里写没写，都照原来的留着。
        let hidden = self
            .paras
            .iter()
            .rev()
            .take_while(|p| p.units.is_empty())
            .count();
        let shown = (count - hidden).max(1);
        while lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        let tail = self.paras[shown - 1].lines.iter().rev();
        let blank = tail.take_while(|l| l.shown.is_empty()).count();
        if hidden < count {
            lines.resize(lines.len() + blank, String::new());
        }
        self.align(0..shown, &lines, self.style.levels, plans);
    }

    /// 把这几段和新的几行对齐：一样的原样不动，对上的求差异，对不上的加、删。
    fn align(&self, range: Range<usize>, new: &[String], levels: bool, plans: &mut [Plan]) {
        let old: Vec<(usize, usize)> = range
            .clone()
            .flat_map(|p| (0..self.paras[p].lines.len()).map(move |l| (p, l)))
            .collect();
        let line = |i: usize| {
            let (p, l) = old[i];
            let level = if l == 0 { self.paras[p].level } else { 0 };
            (&self.paras[p].lines[l], level)
        };
        let same = |i: usize, j: usize| {
            let (old, level) = line(i);
            self.same(&new[j], old, level, levels)
        };
        let pairs = pair(old.len(), new.len(), &same, &|i, j| {
            likeness(&line(i).0.shown, &new[j])
        });

        // 一段里对上的几行（第几行、新的第几行）。
        let mut matched: BTreeMap<usize, Vec<(usize, usize)>> = BTreeMap::new();
        for (i, j) in pairs {
            matched.entry(old[i].0).or_default().push((old[i].1, j));
        }
        let mut next = 0;
        let mut last: Option<usize> = None;
        let fresh = |j: usize, like: usize| {
            let (level, chars) = read_line(&new[j], None, levels);
            NewPara { like, level, chars }
        };
        let mut first = 0;
        for p in range {
            let start = first;
            first += self.paras[p].lines.len();
            let Some(found) = matched.get(&p) else {
                plans[p].gone = true;
                continue;
            };
            for j in next..found[0].1 {
                // 照对上的前一段；前面一段都没有的，照后面这段。
                match last {
                    Some(q) => plans[q].after.push(fresh(j, q)),
                    None => plans[p].before.push(fresh(j, p)),
                }
            }
            let same = |l: usize, j: usize| same(start + l, j);
            self.fit(p, found, new, levels, &same, &mut plans[p]);
            next = found[found.len() - 1].1 + 1;
            last = Some(p);
        }
        // 两边都不空，至少对上一行。
        if let Some(q) = last {
            plans[q]
                .after
                .extend((next..new.len()).map(|j| fresh(j, q)));
        }
    }

    /// 一段对上了哪几行，写成这一段的改动。
    fn fit(
        &self,
        p: usize,
        found: &[(usize, usize)],
        new: &[String],
        levels: bool,
        same: &dyn Fn(usize, usize) -> bool,
        plan: &mut Plan,
    ) {
        let para = &self.paras[p];
        let end = para.units.len();
        let mut done = 0;
        for (n, &(l, j)) in found.iter().enumerate() {
            let line = &para.lines[l];
            if n == 0 {
                if line.units.start > 0 {
                    plan.script.push(Edit {
                        at: 0..line.units.start,
                        new: vec![],
                    });
                }
            } else {
                // 两行中间：只留紧挨着后一行的那个软换行。
                let between = (found[n - 1].1 + 1..j)
                    .flat_map(|j| {
                        let (_, chars) = read_line(&new[j], None, false);
                        std::iter::once(('\n', false)).chain(chars)
                    })
                    .collect::<Vec<_>>();
                let gap = done..line.units.start - 1;
                if !gap.is_empty() || !between.is_empty() {
                    plan.script.push(Edit {
                        at: gap,
                        new: between,
                    });
                }
            }
            done = line.units.end;
            if same(l, j) {
                continue;
            }
            let (level, chars) = read_line(&new[j], Some((line, para.level)), levels && l == 0);
            if l == 0 {
                plan.level = level.filter(|l| *l != para.level && !chars.is_empty());
            }
            plan.change(para, line.units.clone(), &chars);
        }
        if done < end {
            plan.script.push(Edit {
                at: done..end,
                new: vec![],
            });
        }
    }

    fn plan_phrases(
        &self,
        phrases: &[(usize, &str, &str)],
        plans: &mut [Plan],
        owner: &mut [usize],
        refused: &mut Refusals,
    ) -> Vec<Hit> {
        let mut hits = Vec::new();
        for (p, para) in self.paras.iter().enumerate() {
            let mut found: Vec<(Range<usize>, usize, &str)> = Vec::new();
            for &(edit, find, with) in phrases {
                let find: Vec<char> = find.chars().collect();
                let mut at = 0;
                while !find.is_empty() && at + find.len() <= para.units.len() {
                    let range = at..at + find.len();
                    let hit = para.units[range.clone()] == find[..]
                        && range
                            .clone()
                            .all(|u| para.pieces[para.of[u]].kind == PieceKind::Text)
                        && boundary(&para.units, range.start)
                        && boundary(&para.units, range.end);
                    if hit {
                        at = range.end;
                        found.push((range, edit, with));
                    } else {
                        at += 1;
                    }
                }
            }
            found.sort_by_key(|(r, _, _)| (r.start, r.end));
            if let Some(w) = found.windows(2).find(|w| w[0].0.end > w[1].0.start) {
                refused.push((
                    w[1].1,
                    format!("和第 {} 条要换的字叠在一起，请合成一条", w[0].1 + 1),
                ));
                continue;
            }
            for (range, edit, with) in found {
                let literal = para.units[range.clone()]
                    .windows(2)
                    .any(|w| w == ['*', '*']);
                let runs = if literal {
                    vec![(with.to_owned(), false)]
                } else {
                    bold(with)
                };
                let chars: Vec<(char, bool)> = runs
                    .iter()
                    .flat_map(|(s, b)| s.chars().filter(|c| allowed(*c)).map(|c| (c, *b)))
                    .collect();
                let fresh: Vec<char> = chars.iter().map(|c| c.0).collect();
                let near = |r: Range<usize>| para.units[r].iter().collect::<String>();
                let (from, to) = (
                    near(range.start.saturating_sub(12)..range.start),
                    near(range.end..(range.end + 12).min(para.units.len())),
                );
                hits.push(Hit {
                    edit,
                    para: p,
                    before: format!("{from}{}{to}", near(range.clone())),
                    after: format!("{from}{}{to}", fresh.iter().collect::<String>()),
                });
                owner[p] = edit;
                plans[p].change(para, range, &chars);
            }
        }
        hits
    }

    fn write(&self, plans: &[Plan], owner: &[usize], out: &mut Retext, refused: &mut Refusals) {
        let mut links: BTreeMap<&str, bool> = BTreeMap::new();
        let mut base = 0;
        let mut changed = false;
        for (p, plan) in plans.iter().enumerate() {
            let para = &self.paras[p];
            let len = para.offset(para.units.len());
            let touched = plan.gone || !plan.script.is_empty() || !plan.marks.is_empty();
            let at = format!("第 {} 段", p + 1);
            let mut refuse = |why: String| refused.push((owner[p], format!("{at}{why}")));
            let hit = if plan.gone {
                para.pieces.iter().find(|p| p.kind == PieceKind::Fixed)
            } else {
                plan.script.iter().find_map(|e| para.hit_fixed(&e.at))
            };
            if touched && para.frozen() {
                refuse("里有引擎不认识的内容，这一段不能换字，请用户在 PowerPoint 里改".into());
            } else if let Some(piece) = hit {
                let shown: String = para.units[piece.units.clone()].iter().collect();
                let what = if is_formula(piece.node) {
                    "公式"
                } else {
                    "自动填的"
                };
                refuse(format!(
                    "里有{what}「{shown}」，新字里要原样留着它；要改它请用户在 PowerPoint 里改"
                ));
            }
            let added = plan.before.iter().chain(&plan.after).map(|n| &n.chars);
            let fields = ["‹页码›", "‹日期›", "‹自动填›"];
            if added
                .chain(plan.script.iter().map(|e| &e.new))
                .map(|chars| chars.iter().map(|c| c.0).collect::<String>())
                .any(|s| fields.iter().any(|f| s.contains(f)))
            {
                refuse("：自动填的页码、日期只能留着原来的，加不了新的".into());
            }
            if !refused.is_empty() {
                continue;
            }
            for piece in &para.pieces {
                if let Some(link) = &piece.link {
                    links.entry(link).or_default();
                }
            }
            changed |= plan.gone
                || !(plan.script.is_empty() && plan.before.is_empty() && plan.after.is_empty());
            for new in &plan.before {
                self.add_para(para.node.range().start, base, new, out);
            }
            if plan.gone {
                out.patches.push((para.node.range(), String::new()));
                out.edits.push(TextEdit {
                    at: base,
                    old: len + 1,
                    new: 0,
                });
            } else {
                self.rewrite(p, plan, base, out, &mut links);
            }
            base += len + 1;
            for new in &plan.after {
                self.add_para(para.node.range().end, base, new, out);
            }
        }
        out.lost = links
            .into_iter()
            .filter(|(_, kept)| !kept)
            .map(|(link, _)| link.to_owned())
            .collect();
        if changed
            && let Some(fit) = kid(self.node, A, "bodyPr").and_then(|b| kid(b, A, "normAutofit"))
        {
            // 字变了，上次排版的比例就过期了。
            for name in ["fontScale", "lnSpcReduction"] {
                out.patches.extend(set_attr(self.text, fit, name, None));
            }
        }
    }

    /// 改一段：没动到的几截原样，动到的重写。
    fn rewrite<'s>(
        &'s self,
        p: usize,
        plan: &Plan,
        base: usize,
        out: &mut Retext,
        links: &mut BTreeMap<&'s str, bool>,
    ) {
        let para = &self.paras[p];
        for edit in &plan.script {
            let start = para.offset(edit.at.start);
            out.edits.push(TextEdit {
                at: base + start,
                old: para.offset(edit.at.end) - start,
                new: edit.new.iter().map(|c| c.0.len_utf16()).sum(),
            });
        }
        let parts = self.parts(p, plan);
        for part in &parts {
            let like = match part {
                Part::Whole(i) => Some(*i),
                Part::Text(_, look) if !look.mods.unlink => look.like,
                _ => None,
            };
            if let Some(link) = like.and_then(|i| para.pieces[i].link.as_deref()) {
                links.insert(link, true);
            }
        }
        let touched = !plan.script.is_empty() || !plan.marks.is_empty();
        let mut text = String::new();
        let mut marked = Vec::new();
        for part in &parts {
            match part {
                Part::Whole(i) => text.push_str(&para.pieces[*i].stored),
                Part::Break(_) => text.push('\u{b}'),
                Part::Text(s, look) => {
                    if look.mods.bold {
                        let from = text.chars().count();
                        marked.extend(from..from + s.chars().count());
                    }
                    text.push_str(s);
                }
            }
        }
        out.want.push(Want {
            level: plan.level.unwrap_or(para.level),
            text,
            bold: marked,
            same: (!touched && plan.level.is_none()).then_some(p),
        });

        // 头尾没动的几截不进补丁。
        let count = para.pieces.len();
        let whole = |(part, i): (&Part, usize)| matches!(part, Part::Whole(j) if *j == i);
        let head = parts.iter().zip(0..count).take_while(|x| whole(*x)).count();
        let tail = parts[head..]
            .iter()
            .rev()
            .zip((head..count).rev())
            .take_while(|x| whole(*x))
            .count();
        let fresh = &parts[head..parts.len() - tail];
        let gone = &para.pieces[head..count - tail];
        let content: String = fresh.iter().map(|part| self.part_xml(p, part)).collect();
        let ppr = kid(para.node, A, "pPr");
        let (a, decl) = qualify(para.node, A, "a");
        let mut patches = Vec::new();
        let mut properties = String::new();
        if let Some(level) = plan.level {
            let value = level.to_string();
            match ppr {
                Some(n) => patches.extend(set_attr(
                    self.text,
                    n,
                    "lvl",
                    (level > 0).then_some(value.as_str()),
                )),
                None => properties = format!(r#"<{a}pPr{decl} lvl="{value}"/>"#),
            }
        }
        // 段删光了，光标的格式要有地方记，否则再打字就变样。
        let mut ending = String::new();
        if parts.is_empty()
            && para.end_look().is_none()
            && let Some(look) = para.pieces.iter().find_map(Piece::look)
        {
            let mods = Mods {
                unlink: true,
                ..Mods::default()
            };
            ending = self.look_xml(look, para.node, "endParaRPr", mods);
        }
        let open = tag(self.text, para.node);
        if open.empty {
            let inside = format!("{properties}{content}{ending}");
            if !inside.is_empty() {
                let name = &self.text[open.name.clone()];
                patches.push((open.end - 2..open.end, format!(">{inside}</{name}>")));
            }
        } else {
            if !properties.is_empty() {
                patches.push((open.end..open.end, properties));
            }
            let content = content + &ending;
            if let (Some(first), Some(last)) = (gone.first(), gone.last()) {
                let range = first.node.range().start..last.node.range().end;
                patches.push((range, content));
            } else if !content.is_empty() {
                let at = match head.checked_sub(1) {
                    Some(i) => para.pieces[i].node.range().end,
                    None => ppr.map_or(open.end, |n| n.range().end),
                };
                patches.push((at..at, content));
            }
        }
        out.patches.extend(patches);
    }

    /// 改完以后一截一截是什么。
    fn parts(&self, p: usize, plan: &Plan) -> Vec<Part> {
        let para = &self.paras[p];
        let mut parts: Vec<Part> = Vec::new();
        let mut script = plan.script.iter().peekable();
        let mut skip = 0;
        let mut insert = |at: usize, skip: &mut usize, parts: &mut Vec<Part>| {
            while let Some(edit) = script.next_if(|e| e.at.start == at) {
                *skip = edit.at.end;
                if edit.new.is_empty() {
                    continue;
                }
                let look = self.look_for(para, edit);
                for &(ch, bold) in &edit.new {
                    let mut look = look;
                    look.mods.bold = bold && !look.like.is_some_and(|i| para.pieces[i].bold);
                    push(parts, ch, ch == '\n', look);
                }
            }
        };
        for (i, piece) in para.pieces.iter().enumerate() {
            let mut raw = piece.stored.chars();
            if piece.units.is_empty() {
                parts.push(Part::Whole(i));
            }
            for unit in piece.units.clone() {
                let ch = raw.next();
                insert(unit, &mut skip, &mut parts);
                if unit < skip {
                    continue;
                }
                if piece.kind != PieceKind::Text {
                    if unit == piece.units.start {
                        parts.push(Part::Whole(i));
                    }
                    continue;
                }
                let mods = Mods {
                    bold: plan.marks.contains(&unit),
                    ..Mods::default()
                };
                let look = Look {
                    like: Some(i),
                    mods,
                };
                push(&mut parts, ch.unwrap_or_default(), false, look);
            }
        }
        insert(para.units.len(), &mut skip, &mut parts);
        // 一截的字一个没少、格式没改的，就是原来那一截。
        for part in &mut parts {
            if let Part::Text(s, look) = part
                && let Some(i) = look.like
                && look.mods == Mods::default()
                && para.pieces[i].kind == PieceKind::Text
                && para.pieces[i].stored == *s
            {
                *part = Part::Whole(i);
            }
        }
        parts
    }

    /// 新写的字照谁的格式：换掉的照被换的，插进来的照前一个字，行首的照后一个字。
    fn look_for(&self, para: &Old<'_, '_>, edit: &Edit) -> Look {
        let is_text = |u: usize| para.pieces[para.of[u]].kind == PieceKind::Text;
        let raised = |u: usize| para.pieces[para.of[u]].raised();
        let near = |u: usize| (is_text(u) && para.units[u] != '\n').then_some(u);
        let link = |u: usize| para.pieces[para.of[u]].link.as_deref();
        let before = edit.at.start.checked_sub(1).and_then(near);
        let after = (edit.at.end < para.units.len())
            .then(|| near(edit.at.end))
            .flatten();
        let replaced: Vec<usize> = edit.at.clone().filter(|u| near(*u).is_some()).collect();
        let mut mods = Mods::default();
        let like = if let Some(&first) = replaced.first() {
            // 上下标和正文一起换掉的照正文。
            let like = replaced.iter().find(|u| raised(**u).is_none());
            mods.unlink = replaced.iter().any(|u| link(*u) != link(first));
            Some(para.of[*like.unwrap_or(&first)])
        } else if let Some(u) = before.or(after) {
            let digit = edit.new.first().is_some_and(|c| c.0.is_ascii_digit());
            mods.flat = raised(u).is_some()
                && !digit
                && !(before.and(after)).is_some_and(|v| raised(v) == raised(u));
            mods.unlink = match (before, after) {
                (Some(a), Some(b)) => link(a) != link(b),
                _ => true,
            };
            Some(para.of[u])
        } else {
            mods.unlink = true;
            let at = edit.at.start;
            let nearest = para.pieces.iter().enumerate();
            nearest
                .filter(|(_, piece)| piece.kind != PieceKind::Unknown && piece.look().is_some())
                .min_by_key(|(_, piece)| {
                    let before = at.saturating_sub(piece.units.end);
                    (before + piece.units.start.saturating_sub(at), before == 0)
                })
                .map(|(i, _)| i)
        };
        mods.unlink &= like.is_some_and(|i| para.pieces[i].link.is_some());
        let new: String = edit.new.iter().map(|c| c.0).collect();
        mods.chinese = east_asian(&new)
            && like.is_some_and(|i| {
                let piece = &para.pieces[i];
                piece.look().is_some_and(foreign) && !east_asian(&piece.stored)
            });
        Look { like, mods }
    }

    fn part_xml(&self, p: usize, part: &Part) -> String {
        let para = &self.paras[p];
        let (a, decl) = qualify(para.node, A, "a");
        match part {
            Part::Whole(i) => self.text[para.pieces[*i].node.range()].into(),
            Part::Text(s, look) => {
                let run = look
                    .like
                    .map(|i| &para.pieces[i])
                    .filter(|piece| piece.kind == PieceKind::Text);
                if let Some(t) = run.and_then(|piece| kid(piece.node, A, "t")) {
                    return self.copy_run(run.map_or(para.node, |r| r.node), t, s, look.mods);
                }
                let rpr = self.rpr(p, look, s);
                format!("<{a}r{decl}>{rpr}<{a}t>{}</{a}t></{a}r>", esc(s))
            }
            Part::Break(look) => {
                let rpr = self.rpr(p, look, "");
                format!("<{a}br{decl}>{rpr}</{a}br>")
            }
        }
    }

    /// 抄一个 `a:r`，换掉里面的字。
    fn copy_run(&self, run: Node<'_, '_>, t: Node<'_, '_>, s: &str, mods: Mods) -> String {
        let open = tag(self.text, t);
        let mut patches = Vec::new();
        if open.empty {
            let name = &self.text[open.name.clone()];
            patches.push((open.end - 2..open.end, format!(">{}</{name}>", esc(s))));
        } else {
            let range = t.range();
            let end = range.start + self.text[range].rfind("</").unwrap_or_default();
            patches.push((open.end..end, esc(s).into()));
        }
        match kid(run, A, "rPr") {
            Some(look) => patches.extend(self.look_patches(look, mods)),
            None if mods.bold => {
                let (a, decl) = qualify(run, A, "a");
                let at = tag(self.text, run).end;
                patches.push((at..at, format!(r#"<{a}rPr{decl} b="1"/>"#)));
            }
            None => {}
        }
        let dest = run.parent().unwrap_or(run);
        copy(self.text, run, dest, None, patches)
    }

    /// 没有现成的 `a:r` 可抄时的 `rPr`。
    fn rpr(&self, p: usize, look: &Look, s: &str) -> String {
        let para = &self.paras[p];
        let node = look.like.and_then(|i| para.pieces[i].look());
        // 空段照它自己记着的光标格式，没有就照相邻的段。
        let node = node.or_else(|| para.end_look()).or_else(|| {
            let mut near: Vec<usize> = (0..self.paras.len()).collect();
            near.sort_by_key(|q| (q.abs_diff(p), *q > p));
            let mut near = near.into_iter().filter_map(|q| self.paras[q].main_piece());
            near.next().and_then(Piece::look)
        });
        let mut mods = look.mods;
        if let Some(node) = node {
            mods.unlink = true;
            mods.chinese |= east_asian(s) && foreign(node);
            return self.look_xml(node, para.node, "rPr", mods);
        }
        let (a, decl) = qualify(para.node, A, "a");
        let lang = if east_asian(s) {
            r#" lang="zh-CN" altLang="en-US""#
        } else {
            ""
        };
        let bold = if mods.bold { r#" b="1""# } else { "" };
        if lang.is_empty() && bold.is_empty() {
            return String::new();
        }
        format!("<{a}rPr{decl}{lang}{bold}/>")
    }

    /// 把一份字的格式抄成另一个名字。
    fn look_xml(&self, look: Node<'_, '_>, dest: Node<'_, '_>, name: &str, mods: Mods) -> String {
        let own = &self.text[tag(self.text, look).name];
        let prefix = own.split_once(':').map_or("", |(p, _)| p);
        let name = if prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{prefix}:{name}")
        };
        copy(
            self.text,
            look,
            dest,
            Some(&name),
            self.look_patches(look, mods),
        )
    }

    fn look_patches(&self, look: Node<'_, '_>, mods: Mods) -> Vec<Patch> {
        let mut patches = Vec::new();
        let mut set = |name, value| patches.extend(set_attr(self.text, look, name, value));
        if mods.bold {
            set("b", Some("1"));
        }
        if mods.flat {
            set("baseline", None);
        }
        if mods.chinese {
            set("lang", Some("zh-CN"));
            set("altLang", look.attribute("lang"));
        }
        if mods.unlink {
            let links = ["hlinkClick", "hlinkMouseOver"];
            let links = links.iter().filter_map(|name| kid(look, A, name));
            patches.extend(links.map(|n| (n.range(), String::new())));
        }
        patches
    }

    /// 加一段：段属性和字的格式照 `new.like` 那一段。
    fn add_para(&self, at: usize, base: usize, new: &NewPara, out: &mut Retext) {
        let like = &self.paras[new.like];
        let (a, decl) = qualify(self.node, A, "a");
        let mut xml = format!("<{a}p{decl}>");
        let level = new.level.unwrap_or(like.level);
        let value = level.to_string();
        let value = (level > 0).then_some(value.as_str());
        match (kid(like.node, A, "pPr"), value) {
            (Some(n), _) => {
                let patches = set_attr(self.text, n, "lvl", value).into_iter().collect();
                xml.push_str(&copy(self.text, n, self.node, None, patches));
            }
            (None, Some(v)) => xml.push_str(&format!(r#"<{a}pPr lvl="{v}"/>"#)),
            (None, None) => {}
        }
        let piece = like.main_piece();
        let source: String = new.chars.iter().map(|c| c.0).collect();
        let mut mods = Mods {
            unlink: true,
            flat: true,
            ..Mods::default()
        };
        mods.chinese = east_asian(&source)
            && piece.is_some_and(|piece| {
                piece.look().is_some_and(foreign) && !east_asian(&piece.stored)
            });
        let index = piece.and_then(|piece| {
            like.pieces
                .iter()
                .position(|other| other.units == piece.units)
        });
        let mut parts = Vec::new();
        for &(ch, bold) in &new.chars {
            let mut look = Look { like: index, mods };
            look.mods.bold = bold && !piece.is_some_and(|piece| piece.bold);
            push(&mut parts, ch, ch == '\n', look);
        }
        for part in &parts {
            xml.push_str(&self.part_xml(new.like, part));
        }
        if let Some(n) = like.end_look() {
            xml.push_str(&copy(self.text, n, self.node, None, vec![]));
        } else if parts.is_empty()
            && let Some(n) = piece.and_then(Piece::look)
        {
            xml.push_str(&self.look_xml(n, self.node, "endParaRPr", mods));
        }
        xml.push_str(&format!("</{a}p>"));
        out.patches.push((at..at, xml));
        out.edits.push(TextEdit {
            at: base,
            old: 0,
            new: source.encode_utf16().count() + 1,
        });
        let marked = new.chars.iter().enumerate();
        out.want.push(Want {
            level,
            text: source.replace('\n', "\u{b}"),
            bold: marked.filter(|(_, c)| c.1).map(|(i, _)| i).collect(),
            same: None,
        });
    }
}

fn is_formula(node: Node<'_, '_>) -> bool {
    const A14: &str = "http://schemas.microsoft.com/office/drawing/2010/main";
    const M: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";
    [(A14, "m"), (M, "oMath"), (M, "oMathPara")]
        .iter()
        .any(|name| node.has_tag_name(*name))
}

/// 标着别的语言，主题的中文字体认不到。
fn foreign(look: Node<'_, '_>) -> bool {
    look.attribute("lang").is_some_and(|lang| {
        !["zh", "ja", "ko"]
            .iter()
            .any(|l| lang.to_ascii_lowercase().starts_with(l))
    })
}

fn push(parts: &mut Vec<Part>, ch: char, line_break: bool, look: Look) {
    if line_break {
        parts.push(Part::Break(look));
    } else if let Some(Part::Text(s, last)) = parts.last_mut()
        && *last == look
    {
        s.push(ch);
    } else {
        parts.push(Part::Text(ch.into(), look));
    }
}

/// 两组行怎么对：先保一样的，再照像不像；两边都不空时至少对上一行。
fn pair(
    old: usize,
    new: usize,
    same: &dyn Fn(usize, usize) -> bool,
    like: &dyn Fn(usize, usize) -> f32,
) -> Vec<(usize, usize)> {
    let mut head = 0;
    let mut tail = 0;
    if old * new > MAX_CELLS / 8 {
        while head < old.min(new) && same(head, head) {
            head += 1;
        }
        while tail < old.min(new) - head && same(old - 1 - tail, new - 1 - tail) {
            tail += 1;
        }
    }
    let (n, m) = (old - head - tail, new - head - tail);
    let mut pairs: Vec<(usize, usize)> = (0..head).map(|i| (i, i)).collect();
    if n * m > MAX_CELLS / 8 {
        pairs.extend((0..n.min(m)).map(|i| (head + i, head + i)));
    } else {
        let width = m + 1;
        let mut best = vec![0f32; (n + 1) * width];
        let mut take = vec![false; (n + 1) * width];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                let here = if same(head + i, head + j) {
                    6.0
                } else {
                    1.0 + 4.0 * like(head + i, head + j)
                };
                let skip = best[(i + 1) * width + j].max(best[i * width + j + 1]);
                let with = here + best[(i + 1) * width + j + 1];
                take[i * width + j] = with >= skip;
                best[i * width + j] = with.max(skip);
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n && j < m {
            if take[i * width + j] {
                pairs.push((head + i, head + j));
                (i, j) = (i + 1, j + 1);
            } else if best[(i + 1) * width + j] >= best[i * width + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    pairs.extend((0..tail).rev().map(|i| (old - 1 - i, new - 1 - i)));
    pairs
}

/// 两行字有多像，0 到 1：相邻两个字的组合有多少一样。
pub(crate) fn likeness(a: &str, b: &str) -> f32 {
    let grams = |s: &str| {
        let chars: Vec<char> = s
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '*')
            .collect();
        let mut grams: Vec<[char; 2]> = chars.windows(2).map(|w| [w[0], w[1]]).collect();
        grams.extend(chars.iter().map(|c| [*c, '\0']));
        grams.sort_unstable();
        grams
    };
    let (a, b) = (grams(a), grams(b));
    if a.is_empty() || b.is_empty() {
        // 空行只和空行像；没有别的可对时也勉强对上。
        return if a.len() == b.len() { 1.0 } else { -0.2 };
    }
    let (mut i, mut j, mut both) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => (i, j, both) = (i + 1, j + 1, both + 1),
        }
    }
    2.0 * both as f32 / (a.len() + b.len()) as f32
}

/// 能不能在第 `at` 个字前面切开：不切在组合符、肤色、ZWJ 表情、国旗中间。
fn boundary(units: &[char], at: usize) -> bool {
    if at == 0 || at >= units.len() {
        return true;
    }
    let joins = |c: char| {
        combining(c)
            || matches!(c, '\u{200d}' | '\u{fe00}'..='\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}'
                | '\u{e0020}'..='\u{e007f}')
    };
    let flag = |c: &char| matches!(c, '\u{1f1e6}'..='\u{1f1ff}');
    let flags = units[..at].iter().rev().take_while(|c| flag(c)).count();
    !joins(units[at]) && units[at - 1] != '\u{200d}' && !(flag(&units[at]) && flags % 2 == 1)
}

/// 比的时候不拆开的一小段：一个英文词、一个数、一处占位的写法，别的是一个字。
fn tokens(units: &[char]) -> Vec<Range<usize>> {
    let word = |c: char| c.is_alphanumeric() && !east_asian(c.encode_utf8(&mut [0; 4]));
    let mut out = Vec::new();
    let mut start = 0;
    while start < units.len() {
        let mut end = start + 1;
        let holder = units[start..].iter().take(6).position(|c| *c == '›');
        if units[start] == '‹'
            && let Some(len) = holder
        {
            end = start + len + 1;
        } else if word(units[start]) {
            while end < units.len() && (word(units[end]) || !boundary(units, end)) {
                end += 1;
            }
        }
        while !boundary(units, end) {
            end += 1;
        }
        out.push(start..end);
        start = end;
    }
    out
}

/// 不同的几处：旧的哪几个字换成新的哪几个，照先后。
pub(crate) fn diff(old: &[char], new: &[char]) -> Vec<(Range<usize>, Range<usize>)> {
    let (a, b) = (tokens(old), tokens(new));
    let (n, m) = (a.len(), b.len());
    let same = |i: usize, j: usize| old[a[i].clone()] == new[b[j].clone()];
    let mut kept: Vec<(usize, usize)> = Vec::new();
    if n * m <= MAX_CELLS {
        // 连着一样的多给一点分：宁可整块留着，不零碎地留几个字。
        let width = m + 1;
        let mut best = vec![0i32; (n + 1) * width];
        let mut run = vec![-1i32; (n + 1) * width];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                let skip = best[(i + 1) * width + j].max(best[i * width + j + 1]);
                if same(i, j) {
                    let next = (i + 1) * width + j + 1;
                    let score = 2 * a[i].len() as i32 + best[next].max(run[next] + 1);
                    run[i * width + j] = score;
                    best[i * width + j] = score.max(skip);
                } else {
                    best[i * width + j] = skip;
                }
            }
        }
        let (mut i, mut j) = (0, 0);
        let mut chained = false;
        while i < n && j < m {
            let here = i * width + j;
            let next = (i + 1) * width + j + 1;
            if run[here] >= 0 && (chained || run[here] == best[here]) {
                kept.push((i, j));
                chained = run[next] + 1 > best[next];
                (i, j) = (i + 1, j + 1);
            } else if best[(i + 1) * width + j] >= best[i * width + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
    } else {
        let head = (0..n.min(m)).take_while(|&i| same(i, i)).count();
        let tail = (0..n.min(m) - head)
            .take_while(|&i| same(n - 1 - i, m - 1 - i))
            .count();
        kept.extend((0..head).map(|i| (i, i)));
        kept.extend((0..tail).rev().map(|i| (n - 1 - i, m - 1 - i)));
    }

    let mut out: Vec<(Range<usize>, Range<usize>)> = Vec::new();
    let mut done = (0, 0);
    let ends = kept.iter().map(|&(i, j)| (a[i].clone(), b[j].clone()));
    for (x, y) in ends.chain([(old.len()..old.len(), new.len()..new.len())]) {
        if x.start > done.0 || y.start > done.1 {
            // 中间只隔着一个碰巧一样的字：并成一处。
            match out.last_mut() {
                Some((p, q)) if done.0 - p.end == 1 && p.start < p.end && x.start > done.0 => {
                    (p.end, q.end) = (x.start, y.start);
                }
                _ => out.push((done.0..x.start, done.1..y.start)),
            }
        }
        done = (x.end, y.end);
    }
    for (x, y) in &mut out {
        while x.start < x.end
            && y.start < y.end
            && old[x.start] == new[y.start]
            && boundary(old, x.start + 1)
            && boundary(new, y.start + 1)
        {
            (x.start, y.start) = (x.start + 1, y.start + 1);
        }
        while x.start < x.end
            && y.start < y.end
            && old[x.end - 1] == new[y.end - 1]
            && boundary(old, x.end - 1)
            && boundary(new, y.end - 1)
        {
            (x.end, y.end) = (x.end - 1, y.end - 1);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::{
            Theme,
            text::{TextContext, TextStyles, body},
        },
        pkg::Rel,
        xml,
    };
    use std::cell::Cell;

    const HEAD: &str = r#"<p:txBody xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">"#;

    fn framed(inner: &str) -> String {
        format!("{HEAD}<a:bodyPr/><a:lstStyle/>{inner}</p:txBody>")
    }
    fn model(text: &str) -> TextBody {
        let root = xml::parse(text.as_bytes(), &mut 1_000_000).unwrap();
        let theme = Theme {
            part: String::new(),
            name: String::new(),
            colors: vec![],
            major: Default::default(),
            minor: Default::default(),
        };
        let rels = [Rel {
            id: "rId9".into(),
            kind: "hyperlink".into(),
            target: "https://example.org/".into(),
            external: true,
        }];
        let ctx = TextContext {
            theme: &theme,
            map: &Default::default(),
            rels: &rels,
            pages: &[],
            budget: &Cell::new(100_000_000),
        };
        let style = TextStyles {
            bodies: vec![],
            lists: vec![],
            font_ref: None,
            table: vec![],
            table_default: None,
        };
        body(&root, &style, &ctx).unwrap()
    }
    fn run(text: &str, style: Style, asks: &[Ask<'_>]) -> Result<(String, Retext), Refusals> {
        let doc = roxmltree::Document::parse(text).unwrap();
        let before = model(text);
        let asks: Vec<_> = asks.iter().copied().enumerate().collect();
        let out = retext(text, doc.root_element(), &before, style, &asks)?;
        let after = super::super::patch::patch(text, out.patches.clone());
        // 每次都核对：读回来的字、级别是要的，字的改动表套在旧的那一串上等于新的。
        let got = model(&after);
        let have: Vec<_> = got.paras.iter().map(|p| (p.level, p.plain())).collect();
        let want: Vec<_> = out.want.iter().map(|w| (w.level, w.text.clone())).collect();
        assert_eq!(have, want, "{after}");
        assert_eq!(shift(&before, &got, &out.edits), units(&got), "{after}");
        // 没换的字，字号、颜色、链接都和原来一样。
        let (old, new) = (looks(&before), looks(&got));
        let (mut i, mut j) = (0, 0);
        for e in out.edits.iter().chain([&TextEdit {
            at: old.len(),
            old: 0,
            new: 0,
        }]) {
            let kept = e.at - i;
            assert_eq!(old[i..e.at], new[j..j + kept], "{after}");
            (i, j) = (e.at + e.old, j + kept + e.new);
        }
        Ok((after, out))
    }
    fn looks(body: &TextBody) -> Vec<String> {
        let mut out = Vec::new();
        for para in &body.paras {
            for s in &para.spans {
                let p = &s.props;
                let look = format!("{:?} {:?} {:?} {:?}", p.size, p.baseline, p.lang, s.link);
                out.resize(out.len() + s.text.encode_utf16().count(), look);
            }
            out.push(String::new());
        }
        out
    }
    fn units(body: &TextBody) -> Vec<u16> {
        crate::model::comments::anchor_units(body)
    }
    fn shift(old: &TextBody, new: &TextBody, edits: &[TextEdit]) -> Vec<u16> {
        let (old, new) = (units(old), units(new));
        let (mut out, mut at) = (Vec::new(), 0);
        for e in edits {
            assert!(e.at >= at, "改动表的先后不对");
            out.extend(&old[at..e.at]);
            out.extend(&new[out.len()..out.len() + e.new]);
            at = e.at + e.old;
        }
        out.extend(&old[at..]);
        out
    }
    const LEVELS: Style = Style {
        cell: false,
        levels: true,
        indent: 0,
    };
    fn all(inner: &str, new: &str) -> String {
        let (after, _) = run(&framed(inner), LEVELS, &[Ask::All(new)]).unwrap();
        let inner = after.strip_prefix(&format!("{HEAD}<a:bodyPr/><a:lstStyle/>"));
        inner.unwrap().strip_suffix("</p:txBody>").unwrap().into()
    }
    fn refused(inner: &str, new: &str) -> String {
        let err = run(&framed(inner), LEVELS, &[Ask::All(new)]).unwrap_err();
        err[0].1.clone()
    }

    const RICH: &str = r#"<a:p><a:pPr algn="ctr"/><a:r><a:rPr lang="zh-CN"/><a:t>全年</a:t></a:r><a:r><a:rPr lang="zh-CN" b="1"/><a:t>增长</a:t></a:r><a:r><a:rPr lang="zh-CN"/><a:t>三成，见附录</a:t></a:r><a:endParaRPr lang="zh-CN"/></a:p>"#;

    #[test]
    fn only_the_changed_words_move() {
        // 头尾各改一处，中间的粗体一个字节不动。
        let after = all(RICH, "半年增长三成，见正文");
        assert_eq!(after, RICH.replace("全年", "半年").replace("附录", "正文"));
        assert_eq!(all(RICH, "全年**增长**三成，见附录"), RICH);
        assert_eq!(all(RICH, "全年增长三成，见附录\n"), RICH);
        // 前面插一段，原来的原样。
        let after = all(RICH, "要点\n全年增长三成，见附录");
        assert!(after.ends_with(RICH), "{after}");
        assert!(after.starts_with(
            r#"<a:p><a:pPr algn="ctr"/><a:r><a:rPr lang="zh-CN"/><a:t>要点</a:t></a:r><a:endParaRPr"#
        ));
    }

    #[test]
    fn new_words_follow_the_one_before() {
        assert!(all(RICH, "全年增长了三成，见附录").contains("<a:t>增长了</a:t>"));
        assert!(all(RICH, "今全年增长三成，见附录").contains("<a:t>今全年</a:t>"));
        assert!(
            all(RICH, "全年增长三成，**见附录**")
                .contains(r#"<a:rPr b="1" lang="zh-CN"/><a:t>见附录</a:t>"#)
        );
        // 整截删掉的去掉它。
        assert!(!all(RICH, "全年三成，见附录").contains("b=\"1\""));
    }

    #[test]
    fn links_do_not_spread() {
        let link = r#"<a:p><a:r><a:t>见</a:t></a:r><a:r><a:rPr lang="en-US"><a:hlinkClick r:id="rId9"/></a:rPr><a:t>site</a:t></a:r></a:p>"#;
        let after = all(link, "见site。");
        assert!(after.contains("<a:t>site</a:t></a:r><a:r>"), "{after}");
        assert_eq!(after.matches("hlinkClick").count(), 1);
        // 字整个换掉，链接还在；照读出来的样子抄回来带着后缀也认得。
        let after = all(link, "见page（→ https://example.org/）");
        assert!(
            after.contains(r#"<a:hlinkClick r:id="rId9"/></a:rPr><a:t>page<"#),
            "{after}"
        );
        let (_, out) = run(&framed(link), LEVELS, &[Ask::All("见")]).unwrap();
        assert_eq!(out.lost, ["（→ https://example.org/）"]);
    }

    #[test]
    fn superscripts_stay_where_they_were() {
        let area = r#"<a:p><a:r><a:rPr lang="zh-CN"/><a:t>5 km</a:t></a:r><a:r><a:rPr lang="zh-CN" baseline="30000"/><a:t>2</a:t></a:r></a:p>"#;
        let after = all(area, "5 km2以上");
        assert!(
            after.contains(r#"<a:r><a:rPr lang="zh-CN"/><a:t>以上</a:t></a:r>"#),
            "{after}"
        );
        assert!(all(area, "5 km3").contains(r#"baseline="30000"/><a:t>3</a:t>"#));
    }

    #[test]
    fn chinese_in_an_english_run_gets_its_own_language() {
        let en = r#"<a:p><a:r><a:rPr lang="en-US" sz="1800"/><a:t>Plan</a:t></a:r></a:p>"#;
        assert!(
            all(en, "Plan 计划")
                .contains(r#"<a:rPr altLang="en-US" lang="zh-CN" sz="1800"/><a:t> 计划</a:t>"#)
        );
    }

    #[test]
    fn breaks_and_empty_paragraphs_round_trip() {
        let text = r#"<a:p><a:r><a:t>上</a:t></a:r><a:br><a:rPr lang="zh-CN"/></a:br><a:r><a:t>下</a:t></a:r></a:p><a:p/><a:p><a:pPr lvl="1"/><a:r><a:t>里层</a:t></a:r></a:p><a:p><a:endParaRPr/></a:p>"#;
        assert_eq!(all(text, "上\n下\n（空段）\n  里层"), text);
        assert_eq!(all(text, "上\n下\n\n  里层"), text);
        assert_eq!(all(text, "上\n下边\n\n  里层"), text.replace("下", "下边"));
        // 级别只改 lvl；空的 `a:p` 里写得进字。
        assert_eq!(all(text, "上\n下\n\n里层"), text.replace(r#" lvl="1""#, ""));
        assert!(all(text, "上\n下\n新\n  里层").contains("<a:p><a:r>"));
        // 同一段的两行中间插一行，还是软换行。
        let after = all(text, "上\n中间\n下\n\n  里层");
        assert_eq!(
            (
                after.matches("<a:br").count(),
                after.matches("<a:p>").count()
            ),
            (2, 3)
        );
    }

    #[test]
    fn clearing_keeps_one_paragraph() {
        assert_eq!(
            all(&format!("{RICH}{RICH}"), ""),
            r#"<a:p><a:pPr algn="ctr"/><a:endParaRPr lang="zh-CN"/></a:p>"#
        );
        // 没有 endParaRPr 的把格式记下来，再写回来还是那个样子。
        let plain = r#"<a:p><a:r><a:rPr lang="zh-CN" sz="2000"/><a:t>字</a:t></a:r></a:p>"#;
        let empty = all(plain, "");
        assert_eq!(
            empty,
            r#"<a:p><a:endParaRPr lang="zh-CN" sz="2000"/></a:p>"#
        );
        assert!(all(&empty, "新字").contains(r#"<a:rPr lang="zh-CN" sz="2000"/><a:t>新字<"#));
        assert_eq!(
            all("<a:p/>", "新字"),
            r#"<a:p><a:r><a:rPr lang="zh-CN" altLang="en-US"/><a:t>新字</a:t></a:r></a:p>"#
        );
    }

    #[test]
    fn fields_and_formulas_are_left_alone() {
        let field = r#"<a:p><a:r><a:t>第 </a:t></a:r><a:fld id="{1}" type="slidenum"><a:rPr/><a:t>7</a:t></a:fld><a:r><a:t> 页</a:t></a:r></a:p>"#;
        assert_eq!(all(field, "第 ‹页码› 页"), field);
        assert_eq!(all(field, "第 7 页"), field);
        assert_eq!(all(field, "共第 ‹页码› 页"), field.replace("第 ", "共第 "));
        assert!(refused(field, "第 8 页").contains("‹页码›"));
        assert!(refused(RICH, "全年‹页码›").contains("加不了"));
        let math = r#"<a:p><a:r><a:t>由 </a:t></a:r><a14:m xmlns:a14="http://schemas.microsoft.com/office/drawing/2010/main"><m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:r><m:t>x=2</m:t></m:r></m:oMath></a14:m><a:r><a:t> 得</a:t></a:r></a:p>"#;
        assert_eq!(all(math, "由 x=2 可得"), math.replace(" 得", " 可得"));
        assert!(refused(math, "由 x=3 得").contains("公式「x=2」"));
        assert!(refused(math, "换掉").contains("公式"));
        // 不认识的：别的段照改，它那段不动。
        let odd =
            r#"<a:p><a:r><a:t>甲</a:t></a:r><a:odd/></a:p><a:p><a:r><a:t>乙</a:t></a:r></a:p>"#;
        assert!(refused(odd, "甲一\n乙").contains("不认识"));
        assert_eq!(all(odd, "甲\n乙二"), odd.replace("乙", "乙二"));
    }

    #[test]
    fn literal_marks_and_escapes_survive() {
        let stars = "<a:p><a:r><a:t>a**b**c</a:t></a:r></a:p>";
        assert_eq!(all(stars, "a**b**c"), stars);
        assert_eq!(all(stars, "a**b**cd"), stars.replace("**c", "**cd"));
        let hash = "<a:p><a:r><a:t># 一</a:t></a:r></a:p>";
        assert_eq!(all(hash, "\\# 一"), hash);
        assert_eq!(all(hash, "\\# 一二"), hash.replace("一", "一二"));
        let cell = Style {
            cell: true,
            ..Style::default()
        };
        let text =
            framed("<a:p><a:r><a:t>甲|乙</a:t></a:r></a:p><a:p><a:r><a:t>丙</a:t></a:r></a:p>");
        let (after, _) = run(&text, cell, &[Ask::All("甲\\|乙<br>丙")]).unwrap();
        assert_eq!(after, text);
        let (after, _) = run(&text, cell, &[Ask::All("甲\\|乙\n丁")]).unwrap();
        assert_eq!(after, text.replace("丙", "丁"));
    }

    #[test]
    fn shrink_ratios_expire_with_the_words() {
        let text = framed(RICH).replace(
            "<a:bodyPr/>",
            r#"<a:bodyPr><a:normAutofit fontScale="62500" lnSpcReduction="20000"/></a:bodyPr>"#,
        );
        let (after, _) = run(&text, LEVELS, &[Ask::All("全年增长三成")]).unwrap();
        assert!(
            after.contains("<a:bodyPr><a:normAutofit/></a:bodyPr>"),
            "{after}"
        );
        let (after, _) = run(&text, LEVELS, &[Ask::All("全年增长三成，见附录")]).unwrap();
        assert_eq!(after, text);
    }

    #[test]
    fn one_paragraph_or_phrase() {
        let text = framed(&format!("{RICH}<a:p><a:r><a:t>尾</a:t></a:r></a:p>"));
        let (after, out) = run(&text, LEVELS, &[Ask::Para(1, "尾一\n尾二")]).unwrap();
        assert!(after.contains(RICH) && after.contains("<a:t>尾一</a:t>"));
        assert_eq!(out.want.len(), 3);
        assert!(
            run(&text, LEVELS, &[Ask::Para(2, "x")]).unwrap_err()[0]
                .1
                .contains("一共 2 段")
        );
        // 一句话跨了两截；一段里有几处换几处。
        let phrase = |find, with| Ask::Phrase { find, with };
        let (after, out) = run(
            &text,
            LEVELS,
            &[phrase("年增长三", "年增加三"), phrase("尾", "")],
        )
        .unwrap();
        assert_eq!(
            after,
            text.replace("增长", "增加")
                .replace("<a:r><a:t>尾</a:t></a:r>", "")
        );
        assert_eq!(out.hits[0].after, "全年增加三成，见附录");
        assert_eq!((out.hits[1].edit, out.hits[1].para), (1, 1));
        let clash = run(&text, LEVELS, &[phrase("全年增", "x"), phrase("增长", "y")]);
        assert!(clash.unwrap_err()[0].1.contains("第 1 条"));
    }

    #[test]
    fn letters_are_never_split() {
        let family = "👩\u{200d}👩\u{200d}👧";
        let text = format!("<a:p><a:r><a:t>e\u{301}{family}🇨🇳</a:t></a:r></a:p>");
        let doc = framed(&text);
        let find = |find| Ask::Phrase { find, with: "x" };
        for part in ["e", "👩", "🇨"] {
            assert_eq!(run(&doc, LEVELS, &[find(part)]).unwrap().0, doc);
        }
        assert!(all(&text, &format!("e{family}🇨🇳")).contains(&format!("<a:t>e{family}🇨🇳<")));
        let chars: Vec<char> = "👩\u{200d}👧".chars().collect();
        let other: Vec<char> = "👩\u{200d}👦".chars().collect();
        assert_eq!(diff(&chars, &other), [(0..3, 0..3)]);
    }

    /// 固定种子的随机数，够测试用。
    struct Dice(u64);
    impl Dice {
        fn roll(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n as u64) as usize
        }
    }

    #[test]
    fn random_rewrites_hold() {
        let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
        let words = [
            "海", "草", "床", " ", "area", "12.5", "😀", "e\u{301}", "，", "|", "&", "的",
        ];
        for round in 0..1500 {
            let mut inner = String::new();
            let mut lines: Vec<String> = Vec::new();
            for _ in 0..1 + dice.roll(4) {
                let level = dice.roll(3);
                inner.push_str(&format!(r#"<a:p><a:pPr lvl="{level}"/>"#));
                let mut line = String::new();
                for k in 0..dice.roll(4) {
                    let text: String = (0..1 + dice.roll(4))
                        .map(|_| words[dice.roll(12)])
                        .collect();
                    // 行首的空格分不清是字还是级别，随机的不试。
                    let text = if k == 0 { format!("字{text}") } else { text };
                    let size = 1000 + 100 * (round % 7 * 10 + k);
                    inner.push_str(&format!(
                        r#"<a:r><a:rPr sz="{size}"/><a:t>{}</a:t></a:r>"#,
                        esc(&text)
                    ));
                    line.push_str(&text);
                    if dice.roll(5) == 0 {
                        inner.push_str("<a:br/>");
                        lines.push(format!("{}{line}", "  ".repeat(level)));
                        line = String::new();
                        inner.push_str("<a:r><a:t>接</a:t></a:r>");
                        line.push('接');
                    }
                }
                inner.push_str("</a:p>");
                lines.push(line);
            }
            let text = framed(&inner);
            let old = model(&text);
            let same = render::body(&old);
            let (after, _) = run(&text, LEVELS, &[Ask::All(&same)]).unwrap();
            assert_eq!(after, text, "抄回来应该一个字节不变：{same}");

            // 随便增、删、改几个字和几行。
            let mut new: Vec<String> = same.split('\n').map(str::to_owned).collect();
            for _ in 0..1 + dice.roll(3) {
                let at = dice.roll(new.len());
                match dice.roll(4) {
                    0 => new.insert(at, "字新的一行".into()),
                    1 if new.len() > 1 => {
                        new.remove(at);
                    }
                    _ => {
                        let mut chars: Vec<char> = new[at].chars().collect();
                        let i = dice.roll(chars.len() + 1);
                        chars.splice(i..i, words[dice.roll(12)].chars());
                        new[at] = chars.into_iter().collect();
                    }
                }
            }
            let new = new.join("\n");
            let (after, out) = run(&text, LEVELS, &[Ask::All(&new)]).unwrap();
            let got = render::body(&model(&after));
            let clean = |s: &str| {
                s.replace("（空段）", "")
                    .lines()
                    .map(|l| l.trim_start().to_owned())
                    .collect::<Vec<_>>()
                    .join("\n")
                    .trim_end()
                    .to_owned()
            };
            assert_eq!(clean(&got), clean(&new));
            for (para, want) in model(&after).paras.iter().zip(&out.want) {
                if let Some(p) = want.same {
                    let json = |p| serde_json::to_string(p).unwrap();
                    assert_eq!(json(para), json(&old.paras[p]));
                }
            }
        }
    }
}
