//! 改文件的新工具共用的局部改动（设计稿 §12.1，v0.5 Phase 1）。`word_comment`、`word_table`、`word_image`、
//! `word_math` 都用这里的，不各写一份；`edit`（润色写回）的一段拆开、写 run 也挪到了这里。
//!
//! - **定位**：段落编号 + 开头几个字（`locate`，和 `word_edit` 一样对不上报 `para_mismatch`）。
//! - **一段拆开**（`Analyzed`）：每个字在部件原文里的字节位置、所在的 run、不能动的几处；`put_at` 在段内第几个字处
//!   放一段 XML（批注起止、行内公式），落在 run 中间就把 run 切开，两半照抄 run 属性，字一个不变。
//! - **几处改动一起写**（`Batch`）：都按改之前的文档定位，按部件收替换，最后一起改；不同的几处改到同一块字节报冲突。
//! - **部件、关系、内容类型**：加部件（`add_part`）、加关系（`add_rel`）、删没人用的图片部件（`prune_media`）。
//! - **不重的新 id**（`Ids`）：批注 `w:id`、`docPr id`、书签、`w14:paraId`、`w16cid:durableId`。
//! - **结果**（`Applied`、`Done`、`Refused`）：一处不行别的照做；全不行报第一处的错误种类（`none_done`）。
//! - **写出前核对**（`verify_change`）：用「读」读回，只有说好的段变、加、删，别的段一字不差；说好的部件以外逐字节
//!   一样；改到的部件里域代码、修订、公式、书签这些没少，各种元素的个数正好是说好的增减。

use std::collections::{BTreeMap, BTreeSet, HashSet};

use roxmltree::{Document as Tree, Node};
use serde::Serialize;

use crate::document::Document;
use crate::outline;
use crate::package::{Package, relationships};
use crate::read::{Para, Parts, ReadOptions, Reading, View};
use crate::verify;
use crate::xml::escape_attr;
use crate::{Error, NS_M, NS_R, NS_W, Result};

// ---------- 一段拆开（从 edit.rs 挪来，v0.3 的做法不变） ----------

/// 正文部件的关系：类型 → 包里的部件名
pub(crate) struct Rels {
    /// (Id, 类型的最后一段, 部件名)
    pub(crate) list: Vec<(String, String, String)>,
}

impl Rels {
    pub(crate) fn of(doc: &Document, main: &str) -> Rels {
        let list = relationships(doc.package(), &rels_path(main))
            .into_iter()
            .filter(|r| r.3 != "External")
            .map(|(id, ty, target, _)| {
                (
                    id,
                    ty.rsplit('/').next().unwrap_or("").to_string(),
                    resolve_target(main, &target),
                )
            })
            .collect();
        Rels { list }
    }

    pub(crate) fn by_type(&self, ty: &str) -> Option<&str> {
        self.list.iter().find(|r| r.1 == ty).map(|r| r.2.as_str())
    }

    pub(crate) fn by_id(&self, id: &str) -> Option<&str> {
        self.list.iter().find(|r| r.0 == id).map(|r| r.2.as_str())
    }
}

/// 开头对得上：带格式标记的写法或纯文字的开头（前后空白不算）
pub(crate) fn starts_ok(info: &Para, starts: &str) -> bool {
    let s = starts.trim();
    if s.is_empty() {
        return true;
    }
    let plain_of = crate::edit::plain_of_marked;
    let shown = info.text.trim_start();
    let plain = info.plain.trim_start();
    shown.starts_with(s)
        || plain.starts_with(s)
        || plain.starts_with(plain_of(s).trim())
        || shown.starts_with(plain_of(s).trim())
}

// ---------- 一段 ----------

pub(crate) fn is(n: &Node, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name && n.tag_name().namespace() == Some(NS_W)
}

pub(crate) fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| is(c, name))
}

pub(crate) fn wval<'a>(n: Node<'a, '_>) -> Option<&'a str> {
    n.attribute((NS_W, "val"))
}

pub(crate) fn on(n: Node) -> bool {
    !matches!(wval(n), Some("0" | "false" | "off" | "none"))
}

/// 直接设在 run 上、模型看得见改得了的格式
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Flags {
    pub(crate) b: bool,
    pub(crate) i: bool,
    pub(crate) u: bool,
}

pub(crate) fn flags_of(rpr: Option<Node>) -> Flags {
    let mut f = Flags::default();
    if let Some(rpr) = rpr {
        f.b = child(rpr, "b").is_some_and(on);
        f.i = child(rpr, "i").is_some_and(on);
        f.u = child(rpr, "u").is_some_and(on);
    }
    f
}

/// 一个元素的子元素：（本地名，原文）
pub(crate) fn kids(src: &str, n: Node) -> Vec<(String, String)> {
    n.children()
        .filter(|c| c.is_element())
        .map(|c| (c.tag_name().name().to_string(), src[c.range()].to_string()))
        .collect()
}

/// 开始标签的结尾（字节位置）
pub(crate) fn start_tag_end(src: &str, n: Node) -> usize {
    let r = n.range();
    if let Some(first) = n.first_child() {
        return first.range().start;
    }
    let s = &src[r.clone()];
    if s.ends_with("/>") {
        r.end
    } else {
        r.start + s.find('>').map_or(s.len(), |i| i + 1)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Run {
    pub(crate) range: (usize, usize),
    /// rPr 的子元素（本地名，原文）
    pub(crate) rpr: Vec<(String, String)>,
    pub(crate) flags: Flags,
    /// 只有 rPr 和一个 `w:t`：格式变了可以整个换掉
    pub(crate) simple: bool,
    /// rPr 的原文（没有是空的）：切开 run 时两半都照抄
    pub(crate) rpr_src: String,
    /// run 里 rPr 后面（没有 rPr 就是开始标签后面）的字节位置
    pub(crate) body: usize,
    /// 结束标签 `</w:r>` 的字节位置
    pub(crate) close: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct TextNode {
    pub(crate) tag: (usize, usize),
    pub(crate) content: (usize, usize),
    pub(crate) text: String,
    pub(crate) run: usize,
    /// `w:t` 元素的结尾（字节位置）
    pub(crate) end: usize,
}

pub(crate) const NO_RUN: usize = usize::MAX;

/// 段落的一个字：在某个 `w:t` 里（第几个节点、第几个字），或者是制表符、换行这类（在哪个 run 里、元素在哪）
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Slot {
    Text(usize, usize),
    Fixed { run: usize, at: (usize, usize) },
}

/// 段里不能动的一处：域（引文、交叉引用……）、内容控件
#[derive(Clone, Debug)]
pub(crate) struct Region {
    pub(crate) kind: &'static str,
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) shown: String,
}

pub(crate) struct Field {
    pub(crate) instr: String,
    pub(crate) region: usize,
}

/// 一段拆开来：字在哪、run、不能动的几处
pub(crate) struct Analyzed {
    pub(crate) range: (usize, usize),
    pub(crate) open: (usize, usize),
    pub(crate) ppr: Option<(usize, usize)>,
    pub(crate) ppr_kids: Vec<(String, String)>,
    pub(crate) pstyle: Option<String>,
    /// 段落标记的格式（`w:pPr/w:rPr`）：空段落里新写的字用它
    pub(crate) mark: Vec<(String, String)>,
    pub(crate) mark_flags: Flags,
    pub(crate) nodes: Vec<TextNode>,
    pub(crate) runs: Vec<Run>,
    pub(crate) slots: Vec<Slot>,
    pub(crate) plain: Vec<char>,
    /// 每个字在哪一处不能动的里面（最外层的）
    pub(crate) guard: Vec<Option<usize>>,
    /// 每个字所在的元素是不是 run 的直接子元素（注音这类套着的不能切开）
    pub(crate) direct: Vec<bool>,
    pub(crate) regions: Vec<Region>,
    /// 段里的域没有在段里收尾（跨段的域）
    pub(crate) broken: bool,
}

/// 域代码 → 给人看的名字（和「读」的种类对应）
pub(crate) fn field_label(instr: &str) -> &'static str {
    match crate::read::field_kind(instr) {
        "域（目录）" => "目录",
        "域（参考文献表）" => "参考文献表",
        "域（引文）" => "引文",
        "域（页码）" => "页码",
        "域（交叉引用）" => "交叉引用",
        "域（题注编号）" => "题注编号",
        "域（超链接）" => "超链接",
        "域（日期）" => "日期",
        "域（插件）" => "插件的域",
        _ => "域",
    }
}

impl Analyzed {
    pub(crate) fn of(src: &str, p: Node) -> Analyzed {
        let r = p.range();
        let open = (r.start, start_tag_end(src, p));
        let ppr_node = child(p, "pPr");
        let mark_node = ppr_node.and_then(|pp| child(pp, "rPr"));
        let mut a = Analyzed {
            range: (r.start, r.end),
            open,
            ppr: ppr_node.map(|n| (n.range().start, n.range().end)),
            ppr_kids: ppr_node.map(|n| kids(src, n)).unwrap_or_default(),
            pstyle: ppr_node
                .and_then(|pp| child(pp, "pStyle"))
                .and_then(wval)
                .map(str::to_string),
            mark: mark_node.map(|n| kids(src, n)).unwrap_or_default(),
            mark_flags: flags_of(mark_node),
            nodes: Vec::new(),
            runs: Vec::new(),
            slots: Vec::new(),
            plain: Vec::new(),
            guard: Vec::new(),
            direct: Vec::new(),
            regions: Vec::new(),
            broken: false,
        };
        let mut fields: Vec<Field> = Vec::new();
        let mut guards: Vec<usize> = Vec::new();
        a.walk(src, p, NO_RUN, &mut fields, &mut guards);
        if !fields.is_empty() {
            a.broken = true;
        }
        a
    }

    fn push(&mut self, c: char, slot: Slot, direct: bool, guards: &[usize]) {
        let g = guards.first().copied();
        if let Some(g) = g {
            self.regions[g].shown.push(c);
        }
        self.plain.push(c);
        self.slots.push(slot);
        self.guard.push(g);
        self.direct.push(direct);
    }

    /// 这个元素是不是第 `run` 个 run 的直接子元素
    fn is_direct(&self, run: usize, el: Node) -> bool {
        self.runs
            .get(run)
            .is_some_and(|r| el.parent().is_some_and(|p| p.range().start == r.range.0))
    }

    fn run_bounds(&self, run: usize, el: Node) -> (usize, usize) {
        match self.runs.get(run) {
            Some(r) => r.range,
            None => (el.range().start, el.range().end),
        }
    }

    /// 和 `read::chars` 取一样的字（`debug_assert` 核对），另记字节位置和不能动的几处
    fn walk(
        &mut self,
        src: &str,
        n: Node,
        run: usize,
        fields: &mut Vec<Field>,
        guards: &mut Vec<usize>,
    ) {
        for c in n.children().filter(|c| c.is_element()) {
            let name = c.tag_name().name();
            let ns = c.tag_name().namespace();
            if ns == Some(NS_W) {
                match name {
                    "t" => {
                        let r = c.range();
                        let (tag, content, text) = match c.first_child() {
                            Some(t) if t.is_text() => (
                                (r.start, t.range().start),
                                (t.range().start, t.range().end),
                                t.text().unwrap_or("").to_string(),
                            ),
                            _ => {
                                let end = start_tag_end(src, c);
                                if src[r.clone()].ends_with("/>") {
                                    // 空的 <w:t/>：Pomelo 不算节点
                                    continue;
                                }
                                ((r.start, end), (end, end), String::new())
                            }
                        };
                        let idx = self.nodes.len();
                        let direct = self.is_direct(run, c);
                        for (k, ch) in text.chars().enumerate() {
                            self.push(ch, Slot::Text(idx, k), direct, guards);
                        }
                        self.nodes.push(TextNode {
                            tag,
                            content,
                            text,
                            run,
                            end: r.end,
                        });
                    }
                    "tab" | "br" | "cr" | "noBreakHyphen" => {
                        let ch = match name {
                            "tab" => '\t',
                            "noBreakHyphen" => '-',
                            _ => '\n',
                        };
                        let r = c.range();
                        self.push(
                            ch,
                            Slot::Fixed {
                                run,
                                at: (r.start, r.end),
                            },
                            self.is_direct(run, c),
                            guards,
                        );
                    }
                    "del" | "moveFrom" | "pPr" | "rPr" | "drawing" | "pict" | "object"
                    | "txbxContent" => {}
                    "r" if run == NO_RUN => {
                        let rpr = child(c, "rPr");
                        let mut texts = 0;
                        let mut others = 0;
                        for k in c.children().filter(|k| k.is_element()) {
                            match (k.tag_name().namespace() == Some(NS_W), k.tag_name().name()) {
                                (true, "t") => texts += 1,
                                (true, "rPr") | (true, "lastRenderedPageBreak") => {}
                                _ => others += 1,
                            }
                        }
                        let idx = self.runs.len();
                        let r = c.range();
                        let close = src[r.clone()].rfind("</").map_or(r.end, |i| r.start + i);
                        self.runs.push(Run {
                            range: (r.start, r.end),
                            rpr: rpr.map(|x| kids(src, x)).unwrap_or_default(),
                            flags: flags_of(rpr),
                            simple: texts == 1 && others == 0,
                            rpr_src: rpr.map(|x| src[x.range()].to_string()).unwrap_or_default(),
                            body: rpr.map_or_else(|| start_tag_end(src, c), |x| x.range().end),
                            close,
                        });
                        self.walk(src, c, idx, fields, guards);
                    }
                    "fldChar" => match c.attribute((NS_W, "fldCharType")) {
                        Some("begin") => {
                            let (start, end) = self.run_bounds(run, c);
                            let region = self.regions.len();
                            self.regions.push(Region {
                                kind: "域",
                                start,
                                end,
                                shown: String::new(),
                            });
                            fields.push(Field {
                                instr: String::new(),
                                region,
                            });
                            guards.push(region);
                        }
                        Some("separate") => {
                            if let Some(f) = fields.last() {
                                self.regions[f.region].kind = field_label(&f.instr);
                            }
                        }
                        Some("end") => match fields.pop() {
                            Some(f) => {
                                let (_, end) = self.run_bounds(run, c);
                                self.regions[f.region].kind = field_label(&f.instr);
                                self.regions[f.region].end = end;
                                if let Some(pos) = guards.iter().rposition(|g| *g == f.region) {
                                    guards.remove(pos);
                                }
                                // 外层的范围包住里层的
                                if let Some(&outer) = guards.first() {
                                    self.regions[outer].end = self.regions[outer].end.max(end);
                                }
                            }
                            None => self.broken = true,
                        },
                        _ => {}
                    },
                    "instrText" => {
                        if let Some(f) = fields.last_mut() {
                            f.instr.push_str(c.text().unwrap_or(""));
                        }
                    }
                    "fldSimple" | "sdt" => {
                        let kind = if name == "fldSimple" {
                            field_label(c.attribute((NS_W, "instr")).unwrap_or(""))
                        } else {
                            let tag = child(c, "sdtPr")
                                .and_then(|pr| child(pr, "tag"))
                                .and_then(wval)
                                .unwrap_or("");
                            if tag.starts_with("rl:cite") {
                                "引文"
                            } else {
                                "内容控件"
                            }
                        };
                        let region = self.regions.len();
                        self.regions.push(Region {
                            kind,
                            start: c.range().start,
                            end: c.range().end,
                            shown: String::new(),
                        });
                        guards.push(region);
                        self.walk(src, c, run, fields, guards);
                        guards.pop();
                    }
                    _ => self.walk(src, c, run, fields, guards),
                }
            } else if ns == Some(NS_M) {
            } else if name != "AlternateContent" {
                self.walk(src, c, run, fields, guards);
            }
        }
    }

    pub(crate) fn node_flags(&self, n: usize) -> Flags {
        self.runs
            .get(self.nodes[n].run)
            .map_or(Flags::default(), |r| r.flags)
    }

    /// 每个字的格式（制表符、换行没有格式）
    pub(crate) fn char_flags(&self) -> Vec<Flags> {
        self.slots
            .iter()
            .map(|s| match s {
                Slot::Text(n, _) => self.node_flags(*n),
                Slot::Fixed { .. } => Flags::default(),
            })
            .collect()
    }
}

/// 段里不能动的几处（「读」列出来给模型看）：最外层的域、内容控件，和它们显示的字
pub(crate) fn locked_of(p: Node) -> Vec<(&'static str, String)> {
    let a = Analyzed::of(p.document().input_text(), p);
    a.regions
        .iter()
        .enumerate()
        .filter(|(i, r)| {
            !a.regions.iter().enumerate().any(|(j, g)| {
                j != *i
                    && g.start <= r.start
                    && r.end <= g.end
                    && (g.start, g.end) != (r.start, r.end)
            })
        })
        .map(|(_, r)| (r.kind, r.shown.clone()))
        .collect()
}

// ---------- 写 XML ----------

/// 段落、run 属性的子元素按 schema 的顺序（顺序不对 Word 会拒绝打开）
pub(crate) const PPR_ORDER: &[&str] = &[
    "pStyle",
    "keepNext",
    "keepLines",
    "pageBreakBefore",
    "framePr",
    "widowControl",
    "numPr",
    "suppressLineNumbers",
    "pBdr",
    "shd",
    "tabs",
    "suppressAutoHyphens",
    "kinsoku",
    "wordWrap",
    "overflowPunct",
    "topLinePunct",
    "autoSpaceDE",
    "autoSpaceDN",
    "bidi",
    "adjustRightInd",
    "snapToGrid",
    "spacing",
    "ind",
    "contextualSpacing",
    "mirrorIndents",
    "suppressOverlap",
    "jc",
    "textDirection",
    "textAlignment",
    "textboxTightWrap",
    "outlineLvl",
    "divId",
    "cnfStyle",
    "rPr",
    "sectPr",
    "pPrChange",
];
pub(crate) const RPR_ORDER: &[&str] = &[
    "rStyle",
    "rFonts",
    "b",
    "bCs",
    "i",
    "iCs",
    "caps",
    "smallCaps",
    "strike",
    "dstrike",
    "outline",
    "shadow",
    "emboss",
    "imprint",
    "noProof",
    "snapToGrid",
    "vanish",
    "webHidden",
    "color",
    "spacing",
    "w",
    "kern",
    "position",
    "sz",
    "szCs",
    "highlight",
    "u",
    "effect",
    "bdr",
    "shd",
    "fitText",
    "vertAlign",
    "rtl",
    "cs",
    "em",
    "lang",
    "eastAsianLayout",
    "specVanish",
    "oMath",
];

pub(crate) fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub(crate) fn props(w: &str, tag: &str, mut kids: Vec<(String, String)>, order: &[&str]) -> String {
    if kids.is_empty() {
        return String::new();
    }
    kids.sort_by_key(|(n, _)| order.iter().position(|o| o == n).unwrap_or(order.len()));
    format!(
        "<{w}:{tag}>{}</{w}:{tag}>",
        kids.into_iter().map(|k| k.1).collect::<String>()
    )
}

/// run 属性：粗、斜、下划线照 `to`（`was` 原来就有的照原样）
pub(crate) fn run_props(w: &str, rpr: &[(String, String)], was: Flags, to: Flags) -> String {
    let mut kids = rpr.to_vec();
    for (on, was, tag, add) in [
        (to.b, was.b, "b", format!("<{w}:b/>")),
        (to.i, was.i, "i", format!("<{w}:i/>")),
        (to.u, was.u, "u", format!(r#"<{w}:u {w}:val="single"/>"#)),
    ] {
        if on == was {
            continue;
        }
        kids.retain(|(n, _)| n != tag);
        if on {
            kids.push((tag.to_string(), add));
        }
    }
    props(w, "rPr", kids, RPR_ORDER)
}

pub(crate) fn new_run(w: &str, rpr: &str, text: &[char]) -> String {
    let mut out = format!("<{w}:r>{rpr}");
    let mut t = String::new();
    let flush = |out: &mut String, t: &mut String| {
        if !t.is_empty() {
            out.push_str(&format!(
                r#"<{w}:t xml:space="preserve">{}</{w}:t>"#,
                esc(t)
            ));
            t.clear();
        }
    };
    for c in text {
        match c {
            '\t' => {
                flush(&mut out, &mut t);
                out.push_str(&format!("<{w}:tab/>"));
            }
            '\n' => {
                flush(&mut out, &mut t);
                out.push_str(&format!("<{w}:br/>"));
            }
            c => t.push(*c),
        }
    }
    flush(&mut out, &mut t);
    out + &format!("</{w}:r>")
}

/// 一串带格式的字写成 run（格式变的地方分开）
pub(crate) fn runs_for(
    w: &str,
    rpr: &[(String, String)],
    was: Flags,
    chars: &[(char, Flags)],
) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let f = chars[i].1;
        let n = chars[i..].iter().take_while(|x| x.1 == f).count();
        let text: Vec<char> = chars[i..i + n].iter().map(|x| x.0).collect();
        out.push_str(&new_run(w, &run_props(w, rpr, was, f), &text));
        i += n;
    }
    out
}

/// 一处替换：字节范围 → 新的字；`seq` 让同一位置的几处插入保持先后
#[derive(Clone, Debug)]
pub(crate) struct Patch {
    pub(crate) range: (usize, usize),
    pub(crate) text: String,
    pub(crate) seq: usize,
}

pub(crate) fn splice(src: &str, mut patches: Vec<Patch>) -> String {
    // 从后往前改，前面的位置不变；同一位置先改的在后面
    patches.sort_by(|a, b| {
        b.range
            .0
            .cmp(&a.range.0)
            .then(b.range.1.cmp(&a.range.1))
            .then(b.seq.cmp(&a.seq))
    });
    let mut out = src.to_string();
    for p in patches {
        out.replace_range(p.range.0..p.range.1, &p.text);
    }
    out
}

// ---------- 读、定位 ----------

/// 整份读（正文、表格、脚注、页眉页脚、批注都读）：改之前定位、写出后核对都用这一份
pub(crate) fn read_all(doc: &Document) -> Result<Reading> {
    doc.read(&ReadOptions {
        from: 1,
        limit: usize::MAX,
        max_chars: usize::MAX,
        parts: Parts::ALL,
        view: View::Marked,
    })
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
/// 正文里所有的段，和「读」的编号一样（第 N 段是下标 N - 1，表格、文本框里的也算）
pub(crate) fn body_paras<'a, 'i>(tree: &'a Tree<'i>) -> Vec<Node<'a, 'i>> {
    tree.descendants()
        .find(|n| is(n, "body"))
        .map(|b| b.descendants().filter(|n| is(n, "p")).collect())
        .unwrap_or_default()
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
/// 按段落编号和开头定位正文的一段（§12.1）；`reading` 要是 `read_all` 读的。不行交（错误种类，原因）
pub(crate) fn locate<'r>(
    reading: &'r Reading,
    para: usize,
    starts_with: &str,
) -> std::result::Result<&'r Para, (&'static str, String)> {
    if para == 0 || para > reading.total || para > reading.paras.len() {
        return Err((
            "bad_range",
            format!("没有第 {para} 段：正文一共 {} 段", reading.total),
        ));
    }
    let info = &reading.paras[para - 1];
    if !starts_ok(info, starts_with) {
        return Err((
            "para_mismatch",
            format!(
                "{}的开头对不上：现在是「{}」，重新读一下再改",
                info.label,
                outline::snippet(&info.text, 20)
            ),
        ));
    }
    if info.copy {
        return Err((
            "not_editable",
            format!(
                "{}是兼容副本（Word 给旧版本留的同一份内容），改它的正本",
                info.label
            ),
        ));
    }
    Ok(info)
}

// ---------- 段内按字切 run ----------

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
/// 在段内第几个字处放东西时贴着哪边
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    /// 贴着第 `at` 个字的前面（批注的起点）
    Before,
    /// 贴着第 `at` 个字之前那个字的后面（批注的终点）
    After,
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
/// 放的地方
enum Spot {
    /// 两个 run 之间（不用切）
    At(usize),
    /// run 里两个元素之间：切开 run
    Between { run: usize, pos: usize },
    /// `w:t` 的字中间：切开 `w:t` 和 run
    InText { node: usize, pos: usize },
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
/// 一处替换：字节范围和新写的字。`wrap` 是切开 run 时套在外面的前后两截：同一位置、同样前后两截的几处
/// （两条批注的起点落在同一个字前面）由 `Batch` 并成一处，只切一刀
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Piece {
    pub(crate) range: (usize, usize),
    pub(crate) text: String,
    pub(crate) wrap: Option<(String, String)>,
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
impl Piece {
    pub(crate) fn plain(range: (usize, usize), text: String) -> Piece {
        Piece {
            range,
            text,
            wrap: None,
        }
    }

    fn wrapped(range: (usize, usize), before: String, text: &str, after: String) -> Piece {
        Piece {
            range,
            text: text.to_string(),
            wrap: Some((before, after)),
        }
    }
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
/// 原文里第 `k` 个字（实体、`\r\n` 算一个字，和解析器读出的一样）的字节位置
fn byte_of_char(raw: &str, k: usize) -> Option<usize> {
    if raw.contains('<') {
        // CDATA 这类：按字节数不准，不切
        return None;
    }
    let b = raw.as_bytes();
    let (mut i, mut n) = (0, 0);
    while n < k {
        if i >= b.len() {
            return None;
        }
        if b[i] == b'&' {
            i += raw[i..].find(';')? + 1;
        } else if b[i] == b'\r' && b.get(i + 1) == Some(&b'\n') {
            i += 2;
        } else {
            i += raw[i..].chars().next()?.len_utf8();
        }
        n += 1;
    }
    (i <= b.len()).then_some(i)
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
impl Analyzed {
    /// 每个字所在 run 的 rPr 原文（不在 run 里的是空的）：`verify_change` 比格式用
    fn formats(&self) -> Vec<&str> {
        self.slots
            .iter()
            .map(|s| {
                let run = match s {
                    Slot::Text(n, _) => self.nodes[*n].run,
                    Slot::Fixed { run, .. } => *run,
                };
                self.runs.get(run).map_or("", |r| r.rpr_src.as_str())
            })
            .collect()
    }

    /// 第 `k` 个字所在的元素（`w:t` 或制表符、换行）和 run；不能切的交原因
    fn owner(&self, src: &str, k: usize) -> std::result::Result<(usize, &Run), String> {
        let run = match self.slots[k] {
            Slot::Text(n, _) => self.nodes[n].run,
            Slot::Fixed { run, .. } => run,
        };
        match self.runs.get(run) {
            // run 上自己声明命名空间的（Word 不这样写）：抄 rPr 到新 run 里前缀会没声明
            Some(r) if src[r.range.0..r.body].contains("xmlns") => {
                Err("这几个字所在的 run 写法少见（自己声明命名空间），没法在这里切开".into())
            }
            Some(r) if self.direct[k] => Ok((run, r)),
            _ => Err("这几个字在注音这类套着的结构里，没法在这里切开".into()),
        }
    }

    /// 第 `k` 个字在不能动的一处（引文、域、内容控件）里：正好是那一处的头（`head`）或尾就放在它外面，
    /// 在中间就交原因；不在里面交 None
    fn guarded(&self, k: usize, head: bool) -> Option<std::result::Result<Spot, String>> {
        let g = self.guard[k]?;
        let r = &self.regions[g];
        let edge = if head {
            k == 0 || self.guard[k - 1] != Some(g)
        } else {
            k + 1 == self.plain.len() || self.guard[k + 1] != Some(g)
        };
        Some(if edge {
            Ok(Spot::At(if head { r.start } else { r.end }))
        } else {
            Err(format!(
                "第 {k} 个字在{}「{}」里面，那里的字要原样留着，不能从中间切开",
                r.kind,
                outline::snippet(&r.shown, 20)
            ))
        })
    }

    /// 紧挨第 `k` 个字前面
    fn before_char(&self, src: &str, k: usize) -> std::result::Result<Spot, String> {
        if let Some(s) = self.guarded(k, true) {
            return s;
        }
        let (run, r) = self.owner(src, k)?;
        let start = match self.slots[k] {
            Slot::Text(n, off) if off > 0 => {
                let node = &self.nodes[n];
                let raw = &src[node.content.0..node.content.1];
                let at = byte_of_char(raw, off).ok_or("这一段的字和原文对不上")?;
                return Ok(Spot::InText {
                    node: n,
                    pos: node.content.0 + at,
                });
            }
            Slot::Text(n, _) => self.nodes[n].tag.0,
            Slot::Fixed { at, .. } => at.0,
        };
        if src[r.body..start].trim().is_empty() {
            Ok(Spot::At(r.range.0))
        } else {
            Ok(Spot::Between { run, pos: start })
        }
    }

    /// 紧挨第 `k` 个字后面
    fn after_char(&self, src: &str, k: usize) -> std::result::Result<Spot, String> {
        if let Some(s) = self.guarded(k, false) {
            return s;
        }
        let (run, r) = self.owner(src, k)?;
        let end = match self.slots[k] {
            Slot::Text(n, off) => {
                let node = &self.nodes[n];
                if off + 1 < node.text.chars().count() {
                    let raw = &src[node.content.0..node.content.1];
                    let at = byte_of_char(raw, off + 1).ok_or("这一段的字和原文对不上")?;
                    return Ok(Spot::InText {
                        node: n,
                        pos: node.content.0 + at,
                    });
                }
                node.end
            }
            Slot::Fixed { at, .. } => at.1,
        };
        if src[end..r.close].trim().is_empty() {
            Ok(Spot::At(r.range.1))
        } else {
            Ok(Spot::Between { run, pos: end })
        }
    }

    /// 段内第 `at` 个字（Unicode 字符，从 0 起；等于字数是段末）处放一段 XML（批注起止、行内公式……）：落在 run
    /// 中间就把 run 切开，两半照抄 run 属性，字一个不变。交回要做的替换（交给 `Batch`，同一段里几处一起放也行）；
    /// 引文、域、内容控件这类不能动的几处不从中间切：放在它们的头尾就放到外面，中间的交原因。
    /// 越界、落在不能切的地方交原因。`w` 是文档里 WordprocessingML 的前缀
    pub(crate) fn put_at(
        &self,
        src: &str,
        w: &str,
        at: usize,
        side: Side,
        xml: &str,
    ) -> std::result::Result<Vec<Piece>, String> {
        let n = self.plain.len();
        if at > n {
            return Err(format!("这一段只有 {n} 个字，没有第 {at} 个字处"));
        }
        if self.broken {
            return Err("这一段在一个跨段的域里，不能在里面放东西".into());
        }
        if n == 0 {
            let tag = &src[self.open.0..self.open.1];
            if self.open.1 == self.range.1 && tag.ends_with("/>") {
                // 自闭合的 <w:p/>：整个换掉
                let head = tag[..tag.len() - 2].trim_end();
                return Ok(vec![Piece::wrapped(
                    self.range,
                    format!("{head}>"),
                    xml,
                    format!("</{w}:p>"),
                )]);
            }
            let pos = self.ppr.map_or(self.open.1, |r| r.1);
            return Ok(vec![Piece::plain((pos, pos), xml.to_string())]);
        }
        let spot = match side {
            Side::Before if at < n => self.before_char(src, at)?,
            Side::Before => self.after_char(src, n - 1)?,
            Side::After if at > 0 => self.after_char(src, at - 1)?,
            Side::After => self.before_char(src, 0)?,
        };
        Ok(match spot {
            Spot::At(pos) => vec![Piece::plain((pos, pos), xml.to_string())],
            Spot::Between { run, pos } => {
                let rpr = &self.runs[run].rpr_src;
                vec![Piece::wrapped(
                    (pos, pos),
                    format!("</{w}:r>"),
                    xml,
                    format!("<{w}:r>{rpr}"),
                )]
            }
            Spot::InText { node, pos } => {
                let nd = &self.nodes[node];
                let rpr = &self.runs[nd.run].rpr_src;
                let mut out = vec![Piece::wrapped(
                    (pos, pos),
                    format!("</{w}:t></{w}:r>"),
                    xml,
                    format!(r#"<{w}:r>{rpr}<{w}:t xml:space="preserve">"#),
                )];
                // 切开以后开头、结尾可能是空格：原来的 w:t 也要留空格
                let tag = &src[nd.tag.0..nd.tag.1];
                if !tag.contains("xml:space") {
                    let (name, rest) = tag.split_at(tag.find([' ', '>', '/']).unwrap_or(tag.len()));
                    out.push(Piece::plain(
                        nd.tag,
                        format!(r#"{name} xml:space="preserve"{rest}"#),
                    ));
                } else if !tag.contains("preserve") {
                    let fixed = tag
                        .replace(r#"xml:space="default""#, r#"xml:space="preserve""#)
                        .replace("xml:space='default'", r#"xml:space="preserve""#);
                    out.push(Piece::plain(nd.tag, fixed));
                }
                out
            }
        })
    }
}

// ---------- 几处改动一起写 ----------

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
/// 一次调用的全部替换：按部件收，记是第几处改动的。几处改动都按改之前的文档定位，最后一起改（§12.1）
#[derive(Clone, Debug, Default)]
pub(crate) struct Batch {
    parts: BTreeMap<String, Vec<(usize, Piece, usize)>>,
    seq: usize,
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
impl Batch {
    /// 第 `op` 处改动要在 `part` 里把 `range` 换成 `text`（同一位置的几处插入按加进来的先后）
    pub(crate) fn push(&mut self, part: &str, op: usize, range: (usize, usize), text: String) {
        self.add(part, op, Piece::plain(range, text));
    }

    pub(crate) fn add(&mut self, part: &str, op: usize, piece: Piece) {
        self.seq += 1;
        self.parts
            .entry(part.to_string())
            .or_default()
            .push((op, piece, self.seq));
    }

    pub(crate) fn extend(&mut self, part: &str, op: usize, pieces: Vec<Piece>) {
        for p in pieces {
            self.add(part, op, p);
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// 要改的部件
    pub(crate) fn parts(&self) -> Vec<String> {
        self.parts.keys().cloned().collect()
    }

    /// 不同的两处改动改到了同一块字节：交回这两处的编号（小的在前）。一模一样的替换（同一个 run 切两刀都要补的
    /// `xml:space`）、同一位置的插入、套同样前后两截的不算
    pub(crate) fn clash(&self) -> Option<(usize, usize)> {
        for list in self.parts.values() {
            for (i, (oa, a, _)) in list.iter().enumerate() {
                for (ob, b, _) in &list[i + 1..] {
                    let same = a.range == b.range
                        && match (&a.wrap, &b.wrap) {
                            (None, None) => a.text == b.text,
                            (x, y) => x == y,
                        };
                    if oa == ob || same {
                        continue;
                    }
                    let (a0, a1) = a.range;
                    let (b0, b1) = b.range;
                    let hit = match (a0 == a1, b0 == b1) {
                        (true, true) => false,
                        (true, false) => b0 < a0 && a0 < b1,
                        (false, true) => a0 < b0 && b0 < a1,
                        (false, false) => a0 < b1 && b0 < a1,
                    };
                    if hit {
                        return Some((*oa.min(ob), *oa.max(ob)));
                    }
                }
            }
        }
        None
    }

    /// 照原文改好每个部件：（部件名，新的 XML）。一模一样的替换（不是插入）只做一次；同一位置套同样前后两截的并成一处
    pub(crate) fn write(&self, pkg: &Package) -> Result<Vec<(String, String)>> {
        let mut out = Vec::new();
        for (part, list) in &self.parts {
            let src = pkg.get_str(part)?;
            let mut plain: HashSet<((usize, usize), &str)> = HashSet::new();
            let mut wrapped: BTreeMap<Wrapped, (usize, String)> = BTreeMap::new();
            let mut patches: Vec<Patch> = Vec::new();
            for (_, p, seq) in list {
                match &p.wrap {
                    None => {
                        // 一模一样的替换（两刀都要补的 `xml:space`）只做一次；插入照样一处一份
                        if p.range.0 == p.range.1 || plain.insert((p.range, p.text.as_str())) {
                            patches.push(Patch {
                                range: p.range,
                                text: p.text.clone(),
                                seq: *seq,
                            });
                        }
                    }
                    Some((a, b)) => {
                        let e = wrapped
                            .entry((p.range, a.as_str(), b.as_str()))
                            .or_insert((*seq, String::new()));
                        e.1.push_str(&p.text);
                    }
                }
            }
            for ((range, a, b), (seq, inner)) in wrapped {
                patches.push(Patch {
                    range,
                    text: format!("{a}{inner}{b}"),
                    seq,
                });
            }
            out.push((part.clone(), splice(&src, patches)));
        }
        Ok(out)
    }
}

/// 套着前后两截的几处的分组：（范围、前一截、后一截）→（第一处的先后，里面的几段）
type Wrapped<'a> = ((usize, usize), &'a str, &'a str);

// ---------- 结果 ----------

/// 照做了的一处
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Done {
    /// 第几处改动（`ops` 里的下标，从 0 起）
    pub op: usize,
    /// 哪一种（`add`、`insert_rows`……）
    pub what: &'static str,
    /// 给人看的位置
    pub label: String,
}

/// 没做的一处
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Refused {
    pub op: usize,
    pub what: &'static str,
    /// 错误种类：`bad_range`、`para_mismatch`、`not_editable`……
    pub kind: &'static str,
    pub why: String,
}

/// 段落编号变了：改之前第 `after` 段以后的（不含它）都加 `by`（可以是负的）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Shift {
    pub after: usize,
    pub by: i64,
}

/// 改文件的新工具的结果（§12.1）
#[derive(Clone, Debug, Serialize)]
pub struct Applied {
    /// 新文件；一处都没做时是空的
    #[serde(skip)]
    pub bytes: Vec<u8>,
    pub changed: Vec<Done>,
    pub rejected: Vec<Refused>,
    /// 改了、加了、删了的部件
    pub parts: Vec<String>,
    /// 段落编号的变化（按改之前的编号）
    pub shifts: Vec<Shift>,
}

impl Applied {
    /// 给模型看的一句：「第 52 段以后的编号 +1、第 80 段以后 +3」；编号没变是 None
    pub fn shift_note(&self) -> Option<String> {
        shift_note(&self.shifts)
    }
}

/// 见 `Applied::shift_note`：几处变化按位置合起来，写累计的
pub fn shift_note(shifts: &[Shift]) -> Option<String> {
    let mut by: BTreeMap<usize, i64> = BTreeMap::new();
    for s in shifts {
        *by.entry(s.after).or_default() += s.by;
    }
    let mut total = 0;
    let mut parts = Vec::new();
    for (after, d) in by {
        if d == 0 {
            continue;
        }
        total += d;
        parts.push(if total >= 0 {
            format!("第 {after} 段以后的编号 +{total}")
        } else {
            format!("第 {after} 段以后的编号 {total}")
        });
    }
    (!parts.is_empty()).then(|| {
        format!(
            "段落编号变了：{}（按改之前的编号）。接着改之前重新读一遍。",
            parts.join("、")
        )
    })
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
/// 错误种类和原因 → `Error`
pub(crate) fn error_of(kind: &str, why: String) -> Error {
    match kind {
        "para_mismatch" => Error::ParaMismatch(why),
        "not_editable" => Error::NotEditable(why),
        "verify_failed" => Error::VerifyFailed(why),
        "bad_doc" => Error::BadDoc(why),
        "unsupported" => Error::Unsupported(why),
        _ => Error::BadRange(why),
    }
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
/// 一处都没做成：报第一处的错误种类（同 `word_edit`）；原因里列出每一处
pub(crate) fn none_done(rejected: &[Refused]) -> Error {
    let Some(first) = rejected.first() else {
        return Error::BadRange("没有要做的改动".into());
    };
    let why = rejected
        .iter()
        .map(|r| format!("第 {} 处（{}）：{}", r.op + 1, r.what, r.why))
        .collect::<Vec<_>>()
        .join("；");
    error_of(first.kind, why)
}

// ---------- 部件、关系、内容类型 ----------

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
pub(crate) const CONTENT_TYPES: &str = "[Content_Types].xml";
#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
pub(crate) const REL_IMAGE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";
#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
const NS_RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
const NS_O: &str = "urn:schemas-microsoft-com:office:office";

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
/// 部件的 .rels 路径：`word/document.xml` → `word/_rels/document.xml.rels`
pub(crate) fn rels_path(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((dir, name)) => format!("{dir}/_rels/{name}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
/// .rels 路径 → 它说的那个部件（包本身的 `_rels/.rels` 是空字符串）
fn source_of_rels(rels: &str) -> Option<String> {
    let (dir, name) = rels.rsplit_once("_rels/")?;
    Some(format!("{dir}{}", name.strip_suffix(".rels")?))
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
/// 关系的 Target → 包里的部件名（相对 `source` 所在的目录；`/` 开头的是包的根）
pub(crate) fn resolve_target(source: &str, target: &str) -> String {
    let dir = source.rsplit_once('/').map_or("", |x| x.0);
    let path = match target.strip_prefix('/') {
        Some(abs) => abs.to_string(),
        None if dir.is_empty() => target.to_string(),
        None => format!("{dir}/{target}"),
    };
    let mut out: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            s => out.push(s),
        }
    }
    out.join("/")
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
/// 部件 `part` 相对 `source` 的 Target（`word/document.xml` 指 `word/media/a.png` 是 `media/a.png`）
pub(crate) fn relative_target(source: &str, part: &str) -> String {
    let from: Vec<&str> = source
        .rsplit_once('/')
        .map_or(Vec::new(), |x| x.0.split('/').collect());
    let to: Vec<&str> = part.split('/').collect();
    let same = from
        .iter()
        .zip(&to)
        .take_while(|(a, b)| a == b)
        .count()
        .min(to.len().saturating_sub(1));
    let mut out: Vec<&str> = vec![".."; from.len() - same];
    out.extend(&to[same..]);
    out.join("/")
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
/// 在根元素最后加一个子元素（原文别处一字不动）
fn append_child(xml: &str, child: &str) -> Result<String> {
    let tree = verify::parse(xml)?;
    let root = tree.root_element();
    let r = root.range();
    let s = &xml[r.clone()];
    if s.ends_with("/>") {
        let qname: String = s[1..]
            .chars()
            .take_while(|c| !c.is_whitespace() && *c != '/' && *c != '>')
            .collect();
        let head = s.strip_suffix("/>").unwrap_or(s).trim_end();
        Ok(format!(
            "{}{head}>{child}</{qname}>{}",
            &xml[..r.start],
            &xml[r.end..]
        ))
    } else {
        let at = r.start + s.rfind("</").unwrap_or(s.len());
        Ok(format!("{}{child}{}", &xml[..at], &xml[at..]))
    }
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
/// 去掉根元素下第一个满足 `pick` 的子元素（原文别处一字不动）；没有交 None
fn remove_child(xml: &str, pick: impl Fn(Node) -> bool) -> Result<Option<String>> {
    let tree = verify::parse(xml)?;
    let Some(n) = tree
        .root_element()
        .children()
        .find(|c| c.is_element() && pick(*c))
    else {
        return Ok(None);
    };
    let r = n.range();
    Ok(Some(format!("{}{}", &xml[..r.start], &xml[r.end..])))
}

/// 已有的部件内容类型不对（缺 Override）时补一条；已经对的不动
pub(crate) fn ensure_override(pkg: &mut Package, name: &str, ctype: &str) -> Result<bool> {
    if content_type(pkg, name).as_deref() == Some(ctype) {
        return Ok(false);
    }
    let ct = pkg.get_str(CONTENT_TYPES)?;
    let want = format!("/{name}");
    let ct = remove_child(&ct, |e| {
        e.tag_name().name() == "Override"
            && e.attribute("PartName")
                .is_some_and(|p| p.eq_ignore_ascii_case(&want))
    })?
    .unwrap_or(ct);
    let new = append_child(
        &ct,
        &format!(
            r#"<Override PartName="/{}" ContentType="{}"/>"#,
            escape_attr(name),
            escape_attr(ctype)
        ),
    )?;
    pkg.set(CONTENT_TYPES, new.into_bytes());
    Ok(true)
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
/// 部件的内容类型（Override，没有就看扩展名的 Default）
pub(crate) fn content_type(pkg: &Package, part: &str) -> Option<String> {
    let xml = pkg.get_str(CONTENT_TYPES).ok()?;
    let tree = verify::parse(&xml).ok()?;
    let want = format!("/{part}");
    let ext = part.rsplit_once('.').map(|x| x.1.to_ascii_lowercase());
    let els: Vec<Node> = tree
        .root_element()
        .children()
        .filter(|c| c.is_element())
        .collect();
    els.iter()
        .find(|e| {
            e.tag_name().name() == "Override"
                && e.attribute("PartName")
                    .is_some_and(|p| p.eq_ignore_ascii_case(&want))
        })
        .or_else(|| {
            els.iter().find(|e| {
                e.tag_name().name() == "Default"
                    && ext.as_deref().is_some_and(|x| {
                        e.attribute("Extension")
                            .is_some_and(|y| y.eq_ignore_ascii_case(x))
                    })
            })
        })
        .and_then(|e| e.attribute("ContentType"))
        .map(str::to_string)
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
/// 加一个新部件（已有同名的报错）；内容类型和扩展名的 Default 一样就不另写 Override
pub(crate) fn add_part(pkg: &mut Package, name: &str, data: Vec<u8>, ctype: &str) -> Result<()> {
    if pkg.get(name).is_some() {
        return Err(Error::Internal(format!("部件 {name} 已经有了")));
    }
    // 部件没了、Override 还留着的（旧文件里有）：先去掉，免得同名两条
    let want = format!("/{name}");
    let ct = pkg.get_str(CONTENT_TYPES)?;
    if let Some(new) = remove_child(&ct, |e| {
        e.tag_name().name() == "Override"
            && e.attribute("PartName")
                .is_some_and(|p| p.eq_ignore_ascii_case(&want))
    })? {
        pkg.set(CONTENT_TYPES, new.into_bytes());
    }
    if content_type(pkg, name).as_deref() != Some(ctype) {
        let ct = pkg.get_str(CONTENT_TYPES)?;
        let new = append_child(
            &ct,
            &format!(
                r#"<Override PartName="/{}" ContentType="{}"/>"#,
                escape_attr(name),
                escape_attr(ctype)
            ),
        )?;
        pkg.set(CONTENT_TYPES, new.into_bytes());
    }
    pkg.set(name, data);
    Ok(())
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
/// 一个扩展名的 Default 内容类型（图片 png、jpeg 这类），没有就加
pub(crate) fn ensure_default(pkg: &mut Package, ext: &str, ctype: &str) -> Result<()> {
    let ct = pkg.get_str(CONTENT_TYPES)?;
    let has = {
        let tree = verify::parse(&ct)?;
        tree.root_element().children().any(|e| {
            e.tag_name().name() == "Default"
                && e.attribute("Extension")
                    .is_some_and(|x| x.eq_ignore_ascii_case(ext))
        })
    };
    if !has {
        let new = append_child(
            &ct,
            &format!(
                r#"<Default Extension="{}" ContentType="{}"/>"#,
                escape_attr(ext),
                escape_attr(ctype)
            ),
        )?;
        pkg.set(CONTENT_TYPES, new.into_bytes());
    }
    Ok(())
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
/// 删一个部件和它的 Override（没有就什么都不做）
pub(crate) fn remove_part(pkg: &mut Package, name: &str) -> Result<bool> {
    if !pkg.remove(name) {
        return Ok(false);
    }
    let ct = pkg.get_str(CONTENT_TYPES)?;
    let want = format!("/{name}");
    if let Some(new) = remove_child(&ct, |e| {
        e.tag_name().name() == "Override"
            && e.attribute("PartName")
                .is_some_and(|p| p.eq_ignore_ascii_case(&want))
    })? {
        pkg.set(CONTENT_TYPES, new.into_bytes());
    }
    Ok(true)
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
/// 包里还没有的部件名：`word/media/image` + 数字 + `.png`
pub(crate) fn free_name(pkg: &Package, stem: &str, ext: &str) -> String {
    let names: HashSet<String> = pkg.names().iter().map(|n| n.to_ascii_lowercase()).collect();
    (1..)
        .map(|n| format!("{stem}{n}.{ext}"))
        .find(|n| !names.contains(&n.to_ascii_lowercase()))
        .unwrap_or_default()
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
/// 给 `source` 加一条关系，交回新的 `rId`（和已有的不重）；.rels 没有就新建
pub(crate) fn add_rel(
    pkg: &mut Package,
    source: &str,
    ty: &str,
    target: &str,
    external: bool,
) -> Result<String> {
    let path = rels_path(source);
    let xml = match pkg.get_str(&path) {
        Ok(x) => x,
        Err(_) => {
            ensure_default(
                pkg,
                "rels",
                "application/vnd.openxmlformats-package.relationships+xml",
            )?;
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>{}<Relationships xmlns="{NS_RELS}"></Relationships>"#,
                "\r\n"
            )
        }
    };
    let used: HashSet<String> = relationships_in(&xml)?.into_iter().map(|r| r.0).collect();
    let id = (1..)
        .map(|n| format!("rId{n}"))
        .find(|id| !used.contains(id))
        .unwrap_or_default();
    let mode = if external {
        r#" TargetMode="External""#
    } else {
        ""
    };
    let new = append_child(
        &xml,
        &format!(
            r#"<Relationship Id="{id}" Type="{}" Target="{}"{mode}/>"#,
            escape_attr(ty),
            escape_attr(target)
        ),
    )?;
    pkg.set(&path, new.into_bytes());
    Ok(id)
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
/// 删 `source` 的一条关系；有没有删到
pub(crate) fn remove_rel(pkg: &mut Package, source: &str, id: &str) -> Result<bool> {
    let path = rels_path(source);
    let Ok(xml) = pkg.get_str(&path) else {
        return Ok(false);
    };
    match remove_child(&xml, |e| e.attribute("Id") == Some(id))? {
        Some(new) => {
            pkg.set(&path, new.into_bytes());
            Ok(true)
        }
        None => Ok(false),
    }
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
fn relationships_in(xml: &str) -> Result<Vec<(String, String, String, String)>> {
    let tree = verify::parse(xml)?;
    Ok(tree
        .descendants()
        .filter(|n| n.tag_name().name() == "Relationship")
        .map(|n| {
            let a = |k: &str| n.attribute(k).unwrap_or("").to_string();
            (a("Id"), a("Type"), a("Target"), a("TargetMode"))
        })
        .collect())
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
/// 部件里用到的关系 Id（`r:` 命名空间的属性，和 VML 的 `o:relid`）
pub(crate) fn rel_ids_used(xml: &str) -> Result<HashSet<String>> {
    let tree = verify::parse(xml)?;
    Ok(tree
        .descendants()
        .filter(|n| n.is_element())
        .flat_map(|n| n.attributes())
        .filter(|a| {
            a.namespace() == Some(NS_R) || (a.namespace() == Some(NS_O) && a.name() == "relid")
        })
        .map(|a| a.value().to_string())
        .collect())
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
/// 改过的 `sources` 里，改之前（`before`）用着、改之后不用了的图片关系删掉；那些关系指的图片部件，别处（任何部件的
/// 任何关系）也不指了就删掉。原来就没人用的关系和图片部件不动。交回删掉的部件
pub(crate) fn prune_media(
    pkg: &mut Package,
    before: &Package,
    sources: &[String],
) -> Result<Vec<String>> {
    let mut candidates: Vec<String> = Vec::new();
    for source in sources {
        let (Ok(xml), Ok(old)) = (pkg.get_str(source), before.get_str(source)) else {
            continue;
        };
        let used = rel_ids_used(&xml)?;
        let was_used = rel_ids_used(&old)?;
        for (id, ty, target, mode) in relationships(pkg, &rels_path(source)) {
            let image = ty == REL_IMAGE || ty.ends_with("/hdphoto");
            if image && mode != "External" && was_used.contains(&id) && !used.contains(&id) {
                remove_rel(pkg, source, &id)?;
                candidates.push(resolve_target(source, &target));
            }
        }
    }
    let mut targeted: HashSet<String> = HashSet::new();
    let rels: Vec<String> = pkg
        .names()
        .into_iter()
        .filter(|n| n.ends_with(".rels"))
        .map(str::to_string)
        .collect();
    for path in rels {
        let Some(source) = source_of_rels(&path) else {
            continue;
        };
        for (_, _, target, mode) in relationships(pkg, &path) {
            if mode != "External" {
                targeted.insert(resolve_target(&source, &target));
            }
        }
    }
    let mut removed = Vec::new();
    candidates.sort();
    candidates.dedup();
    for c in candidates {
        if !targeted.contains(&c) && remove_part(pkg, &c)? {
            removed.push(c);
        }
    }
    Ok(removed)
}

// ---------- 不重的新 id ----------

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
/// 文档里已经用了的 id，新给的不和它们重（§12.1）
#[derive(Clone, Debug, Default)]
pub(crate) struct Ids {
    comment: BTreeSet<i64>,
    doc_pr: BTreeSet<i64>,
    bookmark: BTreeSet<i64>,
    /// 修订（`w:ins`、`w:del`、`*Change`、`moveFrom…`……，1.2.0）和别的带 `w:id` 的元素：新修订的 id 都避开
    revision: BTreeSet<i64>,
    /// `w14:paraId`、`w14:textId`、`durableId` 共用一个池（都是 8 位十六进制，小于 0x80000000）
    hex: HashSet<u32>,
    state: u64,
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
impl Ids {
    /// 看一遍包里每个 XML 部件
    pub(crate) fn of(pkg: &Package) -> Ids {
        let mut ids = Ids {
            state: 0x5EED_0005,
            ..Ids::default()
        };
        for name in pkg.names() {
            if !name.ends_with(".xml") {
                continue;
            }
            let Ok(xml) = pkg.get_str(name) else {
                continue;
            };
            let Ok(tree) = verify::parse(&xml) else {
                continue;
            };
            for n in tree.descendants().filter(|n| n.is_element()) {
                let local = n.tag_name().name();
                let num = |v: Option<&str>| v.and_then(|v| v.trim().parse::<i64>().ok());
                if n.tag_name().namespace() == Some(NS_W) {
                    match local {
                        "comment" | "commentRangeStart" | "commentRangeEnd"
                        | "commentReference" => {
                            ids.comment.extend(num(n.attribute((NS_W, "id"))));
                        }
                        "bookmarkStart" | "bookmarkEnd" => {
                            ids.bookmark.extend(num(n.attribute((NS_W, "id"))));
                        }
                        // 修订用的 id 避开别的每个带 w:id 的元素（修订、customXml…Range 这类、脚注……），
                        // 不靠核对那边的分类，哪种没列到也不会重
                        _ => ids.revision.extend(num(n.attribute((NS_W, "id")))),
                    }
                } else {
                    if local == "docPr" {
                        ids.doc_pr.extend(num(n.attribute("id")));
                    }
                    ids.revision.extend(num(n.attribute((NS_W, "id"))));
                }
                for a in n.attributes() {
                    if matches!(a.name(), "paraId" | "textId" | "durableId")
                        && let Ok(v) = u32::from_str_radix(a.value().trim(), 16)
                    {
                        ids.hex.insert(v);
                    }
                }
            }
        }
        ids
    }

    fn next(set: &mut BTreeSet<i64>, first: i64) -> i64 {
        let v = set.last().map_or(first, |m| (m + 1).max(first));
        set.insert(v);
        v
    }

    /// 新批注的 `w:id`
    pub(crate) fn comment(&mut self) -> i64 {
        Ids::next(&mut self.comment, 0)
    }

    /// 新图的 `wp:docPr id`（从 1 起）
    pub(crate) fn doc_pr(&mut self) -> i64 {
        Ids::next(&mut self.doc_pr, 1)
    }

    /// 新书签的 `w:id`
    pub(crate) fn bookmark(&mut self) -> i64 {
        Ids::next(&mut self.bookmark, 0)
    }

    /// 新修订的 `w:id`（1.2.0）：和已有的修订、批注、书签都不重（Word 各算各的，这里稳妥些）
    pub(crate) fn revision(&mut self) -> i64 {
        let floor = [&self.revision, &self.comment, &self.bookmark]
            .iter()
            .filter_map(|s| s.last())
            .max()
            .map_or(0, |m| m + 1);
        Ids::next(&mut self.revision, floor)
    }

    /// 新的 `w14:paraId`、`w14:textId`、`w16cid:durableId`：8 位十六进制大写，小于 0x80000000，和已有的不重。
    /// 每次调用顺序一样就给一样的（测试好对照）
    pub(crate) fn hex(&mut self) -> String {
        loop {
            self.state = self
                .state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let v = ((self.state >> 33) as u32) & 0x7FFF_FFFF;
            if v != 0 && self.hex.insert(v) {
                return format!("{v:08X}");
            }
        }
    }
}

// ---------- 写出前核对 ----------

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
/// 说好的改动（`verify_change` 照这个核对）。段落编号都是改之前的
#[derive(Clone, Debug, Default)]
pub(crate) struct Expect {
    /// 改之前第 N 段读回来是这些字（None：整段删了）
    pub(crate) text: BTreeMap<usize, Option<String>>,
    /// 改之前第 N 段后面多出来的段（0 是最前面）：每段的纯文字，按先后
    pub(crate) added: BTreeMap<usize, Vec<String>>,
    /// 内容可以变的部件（别的逐字节一样）
    pub(crate) parts: BTreeSet<String>,
    /// 新加的部件
    pub(crate) new_parts: BTreeSet<String>,
    /// 删掉的部件
    pub(crate) removed_parts: BTreeSet<String>,
    /// （部件，元素种类）→ 个数的增减；种类照 `verify::story_of` 的 `counts`（「表格行」「批注引用」……），没写的不变
    pub(crate) counts: BTreeMap<(String, String), i64>,
    /// 可以变的 id 种类（`story_of` 的 `ids`：「书签」「图片」「commentReference」……），没写的照旧一样
    pub(crate) ids: BTreeSet<String>,
    /// 这些部件里的字可以变（批注部件这类）；正文的字照 `text`、`added` 核对
    pub(crate) free_text: BTreeSet<String>,
    /// 域代码可以变
    pub(crate) fields: bool,
    /// 公式可以变
    pub(crate) math: bool,
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
impl Expect {
    /// `part` 里 `kind` 的个数增减 `by`
    pub(crate) fn count(&mut self, part: &str, kind: &str, by: i64) {
        *self
            .counts
            .entry((part.to_string(), kind.to_string()))
            .or_default() += by;
    }

    /// `part` 可以变
    pub(crate) fn part(&mut self, part: &str) {
        self.parts.insert(part.to_string());
    }
}

#[allow(dead_code)] // v0.5 Phase 2–6 的工具接上以后去掉
/// 写出的新文件独立核对（§12.1）：用「读」读回来，只有说好的段变、加、删，其余每段一字不差（标题级别、列表、样式
/// 也一样）；说好的部件以外逐字节一样，部件不多不少；改到的部件另一个解析器解析得了，域代码、修订、公式、各种 id
/// 没变（说好可以变的除外），各种元素的个数正好是说好的增减。不过交回哪里不对（报 `verify_failed`，不交文件）
pub(crate) fn verify_change(
    old: &Document,
    before: &Reading,
    bytes: &[u8],
    ex: &Expect,
) -> std::result::Result<(), String> {
    let new = Document::open(bytes).map_err(|e| format!("新文件打不开：{e}"))?;
    let after = read_all(&new).map_err(|e| format!("新文件读不了：{e}"))?;
    let (op, np) = (old.package(), new.package());

    // 部件：说好的以外逐字节一样，不多不少
    for e in &op.entries {
        let gone = ex.removed_parts.contains(&e.name);
        match np.get(&e.name) {
            None if gone => {}
            None => return Err(format!("部件 {} 不见了", e.name)),
            Some(_) if gone => return Err(format!("部件 {} 应该删掉", e.name)),
            Some(b) if !ex.parts.contains(&e.name) && b != e.data.as_slice() => {
                return Err(format!("部件 {} 不该变", e.name));
            }
            _ => {}
        }
    }
    for e in &np.entries {
        if op.get(&e.name).is_none() && !ex.new_parts.contains(&e.name) {
            return Err(format!("多了部件 {}", e.name));
        }
    }
    for n in &ex.new_parts {
        if np.get(n).is_none() {
            return Err(format!("该加的部件 {n} 没有"));
        }
    }

    // 正文：逐段
    let mut want: Vec<(String, Option<&Para>)> = Vec::new();
    let push_added = |want: &mut Vec<(String, Option<&Para>)>, k: usize| {
        for t in ex.added.get(&k).into_iter().flatten() {
            want.push((t.clone(), None));
        }
    };
    push_added(&mut want, 0);
    for p in &before.paras {
        match ex.text.get(&p.para) {
            Some(None) => {}
            Some(Some(t)) => want.push((t.clone(), None)),
            None => want.push((p.plain.clone(), Some(p))),
        }
        push_added(&mut want, p.para);
    }
    if want.len() != after.paras.len() {
        return Err(format!(
            "正文应该 {} 段，读回来 {} 段",
            want.len(),
            after.paras.len()
        ));
    }
    for (k, ((text, old_p), got)) in want.iter().zip(&after.paras).enumerate() {
        if *text != got.plain {
            return Err(format!(
                "正文第 {} 段：应该是「{}」，读回来是「{}」",
                k + 1,
                outline::snippet(text, 40),
                outline::snippet(&got.plain, 40)
            ));
        }
        if let Some(o) = old_p
            && (o.heading, o.list, &o.style) != (got.heading, got.list, &got.style)
        {
            return Err(format!("正文第 {} 段：样式、标题级别或列表变了", k + 1));
        }
    }
    // 没说要变的段：每个字的格式（所在 run 的 rPr 原文）也一样（切 run 时两半都要带上 rPr）
    let main = old.main_part();
    if ex.parts.contains(main) {
        let (a_src, b_src) = (
            op.get_str(main).map_err(|e| e.to_string())?,
            np.get_str(main).map_err(|e| e.to_string())?,
        );
        let a_tree = outline::parse(&a_src).map_err(|e| e.to_string())?;
        let b_tree = outline::parse(&b_src).map_err(|e| e.to_string())?;
        let (a_ps, b_ps) = (body_paras(&a_tree), body_paras(&b_tree));
        for (k, (_, old_p)) in want.iter().enumerate() {
            let Some(o) = old_p else { continue };
            let (Some(a), Some(b)) = (a_ps.get(o.para - 1), b_ps.get(k)) else {
                return Err(format!("正文第 {} 段找不到", k + 1));
            };
            let fa = Analyzed::of(&a_src, *a);
            let fb = Analyzed::of(&b_src, *b);
            if fa.formats() != fb.formats() {
                return Err(format!("正文第 {} 段：字的格式变了", k + 1));
            }
        }
    }

    // 说了个数增减的部件要在说好会变的里面
    for (part, _) in ex.counts.keys() {
        if !ex.parts.contains(part) && !ex.new_parts.contains(part) {
            return Err(format!("说了 {part} 里的个数要变，可没说这个部件会变"));
        }
    }
    // 改到、加的关系：指的部件都在包里
    for name in ex.parts.iter().chain(&ex.new_parts) {
        let Some(source) = name
            .ends_with(".rels")
            .then(|| source_of_rels(name))
            .flatten()
        else {
            continue;
        };
        for (id, _, target, mode) in relationships(np, name) {
            if mode != "External" && np.get(&resolve_target(&source, &target)).is_none() {
                return Err(format!("{name} 的关系 {id} 指的部件 {target} 不在包里"));
            }
        }
    }

    // 改到、加的部件：另一个解析器解析得了；故事里的东西照说好的变
    for name in ex.parts.iter().chain(&ex.new_parts) {
        let Some(b) = np.get(name) else { continue };
        if !(name.ends_with(".xml") || name.ends_with(".rels")) {
            continue;
        }
        let xml = std::str::from_utf8(b).map_err(|_| format!("{name} 不是 UTF-8"))?;
        let b_story = verify::story_of(xml).map_err(|e| format!("{name} 解析不了：{e}"))?;
        let a_story = match op.get_str(name) {
            Ok(x) => verify::story_of(&x).map_err(|e| format!("{name} 原来就解析不了：{e}"))?,
            Err(_) => verify::Story::default(),
        };
        if a_story.deleted != b_story.deleted {
            return Err(format!("{name}：修订删除的字变了"));
        }
        if !ex.fields && a_story.field_codes != b_story.field_codes {
            return Err(format!("{name}：域代码变了"));
        }
        if !ex.math && a_story.math != b_story.math {
            return Err(format!("{name}：公式变了"));
        }
        if name != old.main_part() && !ex.free_text.contains(name) && a_story.text != b_story.text {
            return Err(format!("{name}：字变了"));
        }
        let keys: BTreeSet<&String> = a_story.ids.keys().chain(b_story.ids.keys()).collect();
        for k in keys {
            if !ex.ids.contains(k.as_str()) && a_story.ids.get(k) != b_story.ids.get(k) {
                return Err(format!("{name}：{k}变了"));
            }
        }
        let keys: BTreeSet<&String> = a_story.counts.keys().chain(b_story.counts.keys()).collect();
        for k in keys {
            let a = *a_story.counts.get(k).unwrap_or(&0) as i64;
            let b = *b_story.counts.get(k).unwrap_or(&0) as i64;
            let d = ex
                .counts
                .get(&(name.clone(), k.clone()))
                .copied()
                .unwrap_or(0);
            if a + d != b {
                return Err(format!("{name}：{k}应该 {} 个，读回来 {b} 个", a + d));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml""#;

    /// 一份小文档：给正文
    fn tiny(body: &str) -> Package {
        let mut pkg = Package::new();
        for (name, text) in [
            (
                CONTENT_TYPES,
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#.to_string(),
            ),
            (
                "_rels/.rels",
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.to_string(),
            ),
            (
                "word/document.xml",
                format!(
                    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {W}><w:body>{body}<w:sectPr/></w:body></w:document>"#
                ),
            ),
        ] {
            pkg.set(name, text.into_bytes());
        }
        pkg
    }

    fn open(pkg: &Package) -> Document {
        Document::open(&pkg.write().unwrap()).unwrap()
    }

    /// 第一段拆开
    fn first_para(xml: &str) -> Analyzed {
        let tree = outline::parse(xml).unwrap();
        let p = body_paras(&tree)[0];
        Analyzed::of(xml, p)
    }

    /// 第一段里的字，标记（`w:bookmarkStart` 的名字）写成「[名字]」，每个 run 是粗体的字写成大写的标记 `^`
    fn shown(xml: &str) -> String {
        let tree = outline::parse(xml).unwrap();
        let p = body_paras(&tree)[0];
        let mut out = String::new();
        for n in p.descendants().filter(|n| n.is_element()) {
            match n.tag_name().name() {
                "t" => {
                    let bold = n
                        .parent()
                        .and_then(|r| child(r, "rPr"))
                        .is_some_and(|rpr| child(rpr, "b").is_some());
                    if bold {
                        out.push('^');
                    }
                    out.push_str(n.text().unwrap_or(""));
                }
                "tab" => out.push('\t'),
                "bookmarkStart" => {
                    out.push_str(&format!("[{}]", n.attribute((NS_W, "name")).unwrap()));
                }
                _ => {}
            }
        }
        out
    }

    fn mark(name: &str) -> String {
        format!(r#"<w:bookmarkStart w:id="9" w:name="{name}"/>"#)
    }

    /// 在 `at` 处放标记，交回改完的 XML
    fn put(xml: &str, list: &[(usize, Side, &str)]) -> String {
        let a = first_para(xml);
        let mut batch = Batch::default();
        let mut pkg = Package::new();
        pkg.set("x.xml", xml.as_bytes().to_vec());
        for (k, (at, side, name)) in list.iter().enumerate() {
            let edits = a.put_at(xml, "w", *at, *side, &mark(name)).unwrap();
            batch.extend("x.xml", k, edits);
        }
        assert_eq!(batch.clash(), None);
        batch.write(&pkg).unwrap().remove(0).1
    }

    const PARA: &str = r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r w:rsidR="00A1"><w:rPr><w:b/></w:rPr><w:t>ab&amp;cd</w:t><w:tab/><w:t xml:space="preserve">ef </w:t></w:r><w:proofErr w:type="spellStart"/><w:r><w:t>gh</w:t></w:r></w:p>"#;

    fn doc_xml(body: &str) -> String {
        format!(r#"<w:document {W}><w:body>{body}</w:body></w:document>"#)
    }

    #[test]
    fn put_at_splits_runs_and_keeps_every_char() {
        let xml = doc_xml(PARA);
        assert_eq!(shown(&xml), "^ab&cd\t^ef gh");
        let cases: &[(usize, Side, &str)] = &[
            (0, Side::Before, "[m]^ab&cd\t^ef gh"),
            (0, Side::After, "[m]^ab&cd\t^ef gh"),
            (2, Side::Before, "^ab[m]^&cd\t^ef gh"),
            (3, Side::After, "^ab&[m]^cd\t^ef gh"),
            (5, Side::Before, "^ab&cd[m]\t^ef gh"),
            (6, Side::After, "^ab&cd\t[m]^ef gh"),
            (9, Side::After, "^ab&cd\t^ef [m]gh"),
            (9, Side::Before, "^ab&cd\t^ef [m]gh"),
            (11, Side::After, "^ab&cd\t^ef gh[m]"),
            (11, Side::Before, "^ab&cd\t^ef gh[m]"),
        ];
        for (at, side, want) in cases {
            let out = put(&xml, &[(*at, *side, "m")]);
            assert_eq!(shown(&out), *want, "第 {at} 个字处 {side:?}");
            // 字一个不变，另一个解析器读得了
            let a = first_para(&out);
            assert_eq!(a.plain.iter().collect::<String>(), "ab&cd\tef gh");
        }
        // 两侧：贴着前一个 run 的尾巴（After）还是后一个 run 的开头（Before），中间隔着 proofErr
        let after = put(&xml, &[(9, Side::After, "m")]);
        assert!(after.contains(r#"</w:r><w:bookmarkStart w:id="9" w:name="m"/><w:proofErr"#));
        let before = put(&xml, &[(9, Side::Before, "m")]);
        assert!(before.contains(r#"<w:proofErr w:type="spellStart"/><w:bookmarkStart"#));
        // 越界
        let a = first_para(&xml);
        assert!(a.put_at(&xml, "w", 12, Side::Before, "<x/>").is_err());
    }

    #[test]
    fn several_cuts_in_one_run() {
        let xml = doc_xml(r#"<w:p><w:r><w:rPr><w:i/></w:rPr><w:t>abcdef</w:t></w:r></w:p>"#);
        let out = put(
            &xml,
            &[
                (1, Side::Before, "s"),
                (4, Side::After, "e"),
                (4, Side::After, "f"),
            ],
        );
        assert_eq!(shown(&out), "a[s]bcd[e][f]ef");
        let a = first_para(&out);
        assert_eq!(a.plain.iter().collect::<String>(), "abcdef");
        assert_eq!(a.runs.len(), 3);
        assert!(a.runs.iter().all(|r| r.rpr_src == "<w:rPr><w:i/></w:rPr>"));
        // 切开的 w:t 都留空格
        assert_eq!(out.matches(r#"xml:space="preserve""#).count(), 3, "{out}");
    }

    #[test]
    fn empty_and_self_closing_paragraphs() {
        let xml = doc_xml(r#"<w:p w14:paraId="00000001"/>"#);
        let out = put(&xml, &[(0, Side::Before, "m"), (0, Side::After, "n")]);
        assert!(out.contains(
            r#"<w:p w14:paraId="00000001"><w:bookmarkStart w:id="9" w:name="m"/><w:bookmarkStart w:id="9" w:name="n"/></w:p>"#
        ), "{out}");
        let xml = doc_xml(r#"<w:p><w:pPr><w:jc w:val="left"/></w:pPr></w:p>"#);
        let out = put(&xml, &[(0, Side::After, "m")]);
        assert!(out.contains(r#"</w:pPr><w:bookmarkStart"#));
    }

    #[test]
    fn same_insertions_are_all_kept() {
        let mut pkg = Package::new();
        pkg.set("x.xml", b"<a>xy</a>".to_vec());
        let mut b = Batch::default();
        b.push("x.xml", 0, (3, 3), "<r/>".into());
        b.push("x.xml", 1, (3, 3), "<r/>".into());
        b.push("x.xml", 1, (3, 3), "<r/>".into());
        b.push("x.xml", 2, (0, 3), "<a q=\"1\">".into());
        b.push("x.xml", 3, (0, 3), "<a q=\"1\">".into());
        assert_eq!(b.clash(), None);
        assert_eq!(b.write(&pkg).unwrap()[0].1, "<a q=\"1\"><r/><r/><r/>xy</a>");
    }

    #[test]
    fn guarded_spots_cdata_and_odd_runs() {
        let xml = doc_xml(
            r#"<w:p><w:r><w:t>见</w:t></w:r><w:sdt><w:sdtPr><w:tag w:val="rl:cite:1"/></w:sdtPr><w:sdtContent><w:r><w:t>(张三, 2020)</w:t></w:r></w:sdtContent></w:sdt><w:r><w:t>。</w:t></w:r></w:p>"#,
        );
        // 引文的头尾：放在内容控件外面
        let out = put(&xml, &[(1, Side::Before, "s"), (11, Side::After, "e")]);
        assert!(
            out.contains(r#"</w:r><w:bookmarkStart w:id="9" w:name="s"/><w:sdt>"#),
            "{out}"
        );
        assert!(
            out.contains(r#"</w:sdt><w:bookmarkStart w:id="9" w:name="e"/>"#),
            "{out}"
        );
        // 引文中间：不切
        let a = first_para(&xml);
        let err = a.put_at(&xml, "w", 3, Side::Before, "<x/>").unwrap_err();
        assert!(err.contains("引文"), "{err}");
        assert!(a.put_at(&xml, "w", 3, Side::After, "<x/>").is_err());
        // CDATA：不切
        let xml = doc_xml(r#"<w:p><w:r><w:t><![CDATA[a<b]]></w:t></w:r></w:p>"#);
        let a = first_para(&xml);
        assert!(a.put_at(&xml, "w", 1, Side::Before, "<x/>").is_err());
        assert!(a.put_at(&xml, "w", 0, Side::Before, "<x/>").is_ok());
        // run 自己声明命名空间：不切
        let xml =
            doc_xml(r#"<w:p><w:r xmlns:x="urn:x"><w:rPr><x:y/></w:rPr><w:t>ab</w:t></w:r></w:p>"#);
        let a = first_para(&xml);
        assert!(a.put_at(&xml, "w", 1, Side::Before, "<x/>").is_err());
    }

    #[test]
    fn clashes_between_ops_are_found() {
        let mut b = Batch::default();
        b.push("x", 0, (10, 20), "a".into());
        b.push("x", 1, (20, 20), "b".into());
        b.push("x", 2, (5, 5), "c".into());
        b.push("x", 3, (10, 20), "a".into());
        assert_eq!(b.clash(), None);
        b.push("x", 4, (15, 15), "d".into());
        assert_eq!(b.clash(), Some((0, 4)));
        let mut b = Batch::default();
        b.push("x", 0, (10, 20), "a".into());
        b.push("x", 1, (19, 30), "b".into());
        assert_eq!(b.clash(), Some((0, 1)));
    }

    #[test]
    fn parts_rels_and_media() {
        let mut pkg = tiny("<w:p/>");
        // 加图片部件和关系
        let name = free_name(&pkg, "word/media/image", "png");
        assert_eq!(name, "word/media/image1.png");
        ensure_default(&mut pkg, "png", "image/png").unwrap();
        ensure_default(&mut pkg, "PNG", "image/png").unwrap();
        add_part(&mut pkg, &name, vec![1, 2, 3], "image/png").unwrap();
        assert!(add_part(&mut pkg, &name, vec![], "image/png").is_err());
        let target = relative_target("word/document.xml", &name);
        assert_eq!(target, "media/image1.png");
        let a = add_rel(&mut pkg, "word/document.xml", REL_IMAGE, &target, false).unwrap();
        let b = add_rel(&mut pkg, "word/document.xml", REL_IMAGE, &target, false).unwrap();
        assert_eq!((a.as_str(), b.as_str()), ("rId1", "rId2"));
        let ct = pkg.get_str(CONTENT_TYPES).unwrap();
        assert_eq!(ct.matches(r#"Extension="png""#).count(), 1);
        assert!(
            !ct.contains("image1.png"),
            "Default 管得了的不另写 Override"
        );
        assert_eq!(
            content_type(&pkg, "word/media/image1.png").as_deref(),
            Some("image/png")
        );
        // 新部件要 Override
        add_part(
            &mut pkg,
            "word/comments.xml",
            b"<x/>".to_vec(),
            "application/c+xml",
        )
        .unwrap();
        assert_eq!(
            content_type(&pkg, "word/comments.xml").as_deref(),
            Some("application/c+xml")
        );
        assert_eq!(
            relative_target("word/document.xml", "customXml/item1.xml"),
            "../customXml/item1.xml"
        );
        assert_eq!(
            resolve_target("word/document.xml", "../customXml/item1.xml"),
            "customXml/item1.xml"
        );
        assert_eq!(
            resolve_target("word/document.xml", "/word/media/a.png"),
            "word/media/a.png"
        );

        // 原来就孤立的一条关系和图片：不动
        add_part(&mut pkg, "word/media/old.png", vec![9], "image/png").unwrap();
        let orphan = add_rel(
            &mut pkg,
            "word/document.xml",
            REL_IMAGE,
            "media/old.png",
            false,
        )
        .unwrap();
        // 正文原来用 rId1、rId2 两处
        let blip = |id: &str| {
            format!(
                r#"<w:r><w:drawing><a:blip xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" r:embed="{id}"/></w:drawing></w:r>"#
            )
        };
        let doc = pkg.get_str("word/document.xml").unwrap();
        let both = doc.replace(
            "<w:p/>",
            &format!("<w:p>{}{}</w:p>", blip("rId1"), blip("rId2")),
        );
        pkg.set("word/document.xml", both.clone().into_bytes());
        // 删了 rId1 那处：rId1 删掉，图片部件还有 rId2 指着，留着
        let before = pkg.clone();
        pkg.set(
            "word/document.xml",
            both.replace(&blip("rId1"), "").into_bytes(),
        );
        let removed = prune_media(&mut pkg, &before, &["word/document.xml".into()]).unwrap();
        assert!(removed.is_empty());
        let rels = pkg.get_str("word/_rels/document.xml.rels").unwrap();
        assert!(!rels.contains(r#"Id="rId1""#) && rels.contains(r#"Id="rId2""#));
        // 再把 rId2 那处删了：关系和部件都删
        let before = pkg.clone();
        pkg.set("word/document.xml", doc.into_bytes());
        let removed = prune_media(&mut pkg, &before, &["word/document.xml".into()]).unwrap();
        assert_eq!(removed, vec!["word/media/image1.png".to_string()]);
        assert!(pkg.get("word/media/image1.png").is_none());
        assert!(!pkg.get_str(CONTENT_TYPES).unwrap().contains("image1.png"));
        // 原来就孤立的照旧
        let rels = pkg.get_str("word/_rels/document.xml.rels").unwrap();
        assert!(rels.contains(&format!(r#"Id="{orphan}""#)));
        assert!(pkg.get("word/media/old.png").is_some());
        // 部件没了、Override 还留着：再加同名部件不会有两条
        pkg.remove("word/comments.xml");
        add_part(
            &mut pkg,
            "word/comments.xml",
            b"<x/>".to_vec(),
            "application/c+xml",
        )
        .unwrap();
        assert_eq!(
            pkg.get_str(CONTENT_TYPES)
                .unwrap()
                .matches("/word/comments.xml")
                .count(),
            1
        );
        // 新包照样打得开
        open(&pkg);
    }

    #[test]
    fn new_ids_do_not_clash() {
        let pkg = tiny(
            r#"<w:p w14:paraId="1A2B3C4D" w14:textId="77777777"><w:commentRangeStart w:id="3"/><w:bookmarkStart w:id="7" w:name="a"/><w:r><w:drawing><wp:inline><wp:docPr id="5" name="x"/></wp:inline></w:drawing></w:r><w:commentRangeEnd w:id="3"/><w:r><w:commentReference w:id="3"/></w:r></w:p>"#,
        );
        let mut ids = Ids::of(&pkg);
        assert_eq!((ids.comment(), ids.comment()), (4, 5));
        assert_eq!(ids.doc_pr(), 6);
        assert_eq!(ids.bookmark(), 8);
        let mut seen = HashSet::new();
        for _ in 0..2000 {
            let h = ids.hex();
            let v = u32::from_str_radix(&h, 16).unwrap();
            assert!(h.len() == 8 && v < 0x8000_0000 && v != 0x1A2B_3C4D && v != 0x7777_7777);
            assert!(seen.insert(h));
        }
        // 一样的文档给一样的
        assert_eq!(Ids::of(&pkg).hex(), Ids::of(&pkg).hex());
        let mut empty = Ids::of(&tiny("<w:p/>"));
        assert_eq!(
            (empty.comment(), empty.doc_pr(), empty.bookmark()),
            (0, 1, 0)
        );
    }

    #[test]
    fn locate_checks_number_start_and_copy() {
        let pkg = tiny(
            r#"<w:p><w:r><w:t>第一段</w:t></w:r></w:p><w:p><w:r><w:t>第二段**</w:t></w:r></w:p>"#,
        );
        let doc = open(&pkg);
        let r = read_all(&doc).unwrap();
        assert_eq!(locate(&r, 2, "第二").unwrap().para, 2);
        assert_eq!(locate(&r, 2, "").unwrap().para, 2);
        assert_eq!(locate(&r, 3, "x").unwrap_err().0, "bad_range");
        assert_eq!(locate(&r, 0, "x").unwrap_err().0, "bad_range");
        assert_eq!(locate(&r, 1, "第二").unwrap_err().0, "para_mismatch");
    }

    /// 在第 1 段第 2 个字处放书签，按说好的核对
    fn marked(extra: &str) -> (Document, Reading, Vec<u8>) {
        let pkg = tiny(&format!(
            r#"<w:p><w:r><w:t>甲乙丙</w:t></w:r></w:p><w:p><w:r><w:t>丁</w:t></w:r></w:p>{extra}"#
        ));
        let doc = open(&pkg);
        let before = read_all(&doc).unwrap();
        let main = doc.main_part().to_string();
        let xml = doc.package().get_str(&main).unwrap();
        let tree = outline::parse(&xml).unwrap();
        let a = Analyzed::of(&xml, body_paras(&tree)[0]);
        let mut batch = Batch::default();
        batch.extend(
            &main,
            0,
            a.put_at(&xml, "w", 2, Side::Before, &mark("m")).unwrap(),
        );
        let mut out = doc.package().clone();
        for (name, x) in batch.write(doc.package()).unwrap() {
            out.set(&name, x.into_bytes());
        }
        let bytes = out.write().unwrap();
        (doc, before, bytes)
    }

    #[test]
    fn verify_change_lets_through_only_what_was_said() {
        let (doc, before, bytes) = marked("");
        let main = doc.main_part().to_string();
        let mut ex = Expect::default();
        ex.part(&main);
        ex.count(&main, "书签", 1);
        ex.ids.insert("书签".into());
        verify_change(&doc, &before, &bytes, &ex).unwrap();

        // 没说多一个书签
        let mut no_count = ex.clone();
        no_count.counts.clear();
        assert!(
            verify_change(&doc, &before, &bytes, &no_count)
                .unwrap_err()
                .contains("书签")
        );
        // 没说书签可以变
        let mut no_ids = ex.clone();
        no_ids.ids.clear();
        assert!(verify_change(&doc, &before, &bytes, &no_ids).is_err());
        // 没说正文会变
        let mut no_part = ex.clone();
        no_part.parts.clear();
        assert!(
            verify_change(&doc, &before, &bytes, &no_part)
                .unwrap_err()
                .contains("不该变")
        );
        // 说了第 2 段要变，读回来没变
        let mut wrong = ex.clone();
        wrong.text.insert(2, Some("戊".into()));
        assert!(
            verify_change(&doc, &before, &bytes, &wrong)
                .unwrap_err()
                .contains("第 2 段")
        );
        // 说了要加一段，读回来没有
        let mut added = ex.clone();
        added.added.insert(1, vec!["新".into()]);
        assert!(
            verify_change(&doc, &before, &bytes, &added)
                .unwrap_err()
                .contains("段")
        );
        // 说了加部件，没加
        let mut new_part = ex;
        new_part.new_parts.insert("word/comments.xml".into());
        assert!(verify_change(&doc, &before, &bytes, &new_part).is_err());
    }

    #[test]
    fn verify_change_catches_changes_outside_the_named_paragraphs() {
        let (doc, before, bytes) = marked("");
        let main = doc.main_part().to_string();
        // 偷偷改了第 2 段的字
        let mut pkg = Package::read(&bytes).unwrap();
        let xml = pkg.get_str(&main).unwrap().replace("丁", "戊");
        pkg.set(&main, xml.into_bytes());
        let bad = pkg.write().unwrap();
        let mut ex = Expect::default();
        ex.part(&main);
        ex.count(&main, "书签", 1);
        ex.ids.insert("书签".into());
        let err = verify_change(&doc, &before, &bad, &ex).unwrap_err();
        assert!(err.contains("第 2 段"), "{err}");
        // 说好了就放行
        ex.text.insert(2, Some("戊".into()));
        verify_change(&doc, &before, &bad, &ex).unwrap();
        // 多出一个部件
        let mut pkg = Package::read(&bad).unwrap();
        pkg.set("word/extra.xml", b"<x/>".to_vec());
        let more = pkg.write().unwrap();
        assert!(
            verify_change(&doc, &before, &more, &ex)
                .unwrap_err()
                .contains("多了部件")
        );
    }

    #[test]
    fn verify_change_catches_lost_formatting_and_dangling_rels() {
        let (doc, before, bytes) =
            marked(r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>戊</w:t></w:r></w:p>"#);
        let main = doc.main_part().to_string();
        let mut ex = Expect::default();
        ex.part(&main);
        ex.count(&main, "书签", 1);
        ex.ids.insert("书签".into());
        verify_change(&doc, &before, &bytes, &ex).unwrap();
        // 第 3 段丢了粗体
        let mut pkg = Package::read(&bytes).unwrap();
        let xml = pkg
            .get_str(&main)
            .unwrap()
            .replace("<w:rPr><w:b/></w:rPr>", "");
        pkg.set(&main, xml.into_bytes());
        let bad = pkg.write().unwrap();
        let err = verify_change(&doc, &before, &bad, &ex).unwrap_err();
        assert!(err.contains("格式"), "{err}");
        // 关系指向不存在的部件
        let mut pkg = Package::read(&bytes).unwrap();
        add_rel(&mut pkg, &main, REL_IMAGE, "media/none.png", false).unwrap();
        let bad = pkg.write().unwrap();
        let mut ex2 = ex.clone();
        ex2.new_parts.insert("word/_rels/document.xml.rels".into());
        ex2.part(CONTENT_TYPES);
        let err = verify_change(&doc, &before, &bad, &ex2).unwrap_err();
        assert!(err.contains("不在包里"), "{err}");
        // 说了个数，没说部件会变
        let mut ex3 = ex;
        ex3.count("word/comments.xml", "批注", 1);
        assert!(verify_change(&doc, &before, &bytes, &ex3).is_err());
    }

    #[test]
    fn shift_notes_add_up() {
        assert_eq!(shift_note(&[]), None);
        let s = shift_note(&[
            Shift { after: 80, by: 2 },
            Shift { after: 52, by: 1 },
            Shift { after: 90, by: -3 },
        ])
        .unwrap();
        assert!(
            s.contains("第 52 段以后的编号 +1、第 80 段以后的编号 +3、第 90 段以后的编号 +0"),
            "{s}"
        );
    }

    #[test]
    fn nobody_done_reports_the_first_kind() {
        let e = none_done(&[
            Refused {
                op: 0,
                what: "add",
                kind: "para_mismatch",
                why: "开头对不上".into(),
            },
            Refused {
                op: 1,
                what: "add",
                kind: "bad_range",
                why: "没有第 9 段".into(),
            },
        ]);
        assert_eq!(e.kind(), "para_mismatch");
    }
}
