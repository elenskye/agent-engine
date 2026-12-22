//! 填占位、区块和内容控件（`values`）。在可编辑的 XML 树上做：没动的元素按原字节写回。
//!
//! - **一层块容器**（正文、格子、文本框、页眉页脚、一条脚注，或表格的行）：先把每一项（段、表格、行、块级内容控件）
//!   里的区块标记按先后配对。同一段（同一格）里配上的留给下一层；跨了几项的是这一层的区块：标记要在那一段（那一行）
//!   的开头或结尾，在开头的那段算区块里面、在结尾的算外面（`{{/x}}` 反过来）；标记去掉以后什么都没有的段（行）去掉。
//!   同一行的不同格子里配上的，整行是一个区块。
//! - **一层行内容器**（段、超链接……）：标记按字切开 run，`{{key}}` 换成值（格式照标记的第一个字），
//!   `{{#key}}…{{/key}}` 把中间的节点按值重复。
//! - **值**：在区块里先找这一项的，再往外找（Mustache 的规矩）；`{{.}}` 是这一项本身。

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde_json::{Map, Value};

use super::tokens::{
    Tok, droppable, find_tokens, has_things, is, is_inline_box, own_chars, qn, run_like, split_at,
};
use super::{Block, Filled, Missing, Rejected, Tally, place_of, text_of};
use crate::document::Document;
use crate::package::relationships;
use crate::patch::{Ids, rels_path, resolve_target};
use crate::xml::{self, El, Node};
use crate::{Cancel, Error, NS_W, Result};

pub(super) const NS_W14: &str = "http://schemas.microsoft.com/office/word/2010/wordml";
pub(super) const NS_W15: &str = "http://schemas.microsoft.com/office/word/2012/wordml";

/// 区块里的一层：值和它的名字（拼「区块.key」用）
#[derive(Clone)]
pub(super) struct Scope<'v> {
    frames: Vec<(&'v Value, String)>,
}

impl<'v> Scope<'v> {
    pub(super) fn push(&self, v: &'v Value, name: &str) -> Scope<'v> {
        let mut s = self.clone();
        s.frames.push((v, name.to_string()));
        s
    }
}

/// 块容器的一层：一项是段、表格、块级内容控件（`Body`），还是表格的行（`Table`）
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Level {
    Body,
    Table,
}

/// 一项里的一个标记：在哪一段（从这一项往下的路径）、段里哪一层行内容器（从段往下的路径）、第几个字起止
#[derive(Clone, Debug)]
struct ITok {
    tok: Tok,
    /// 表格的行：第几个格子（`tr` 的第几个子节点）；别的都是 0
    unit: usize,
    para: Vec<usize>,
    owner: Vec<usize>,
    s: usize,
    e: usize,
}

/// 一项的样子：标记和标记之间有没有字
#[derive(Clone, Debug)]
enum Piece {
    Tok(usize),
    Text(bool),
}

/// 这一层的区块树
enum BSeg {
    Item {
        idx: usize,
        strip: Vec<usize>,
        /// 标记都去掉时整项去掉
        drop: bool,
    },
    Block {
        key: String,
        inv: bool,
        /// 两头的标记：（第几项，项里第几个标记）
        ends: [(usize, usize); 2],
        body: Vec<BSeg>,
    },
}

/// 行内的一截
enum ISeg {
    Node(Node),
    Var {
        key: String,
        nodes: Vec<Node>,
    },
    Block {
        key: String,
        inv: bool,
        open: Vec<Node>,
        body: Vec<ISeg>,
        close: Vec<Node>,
    },
}

/// 内容控件填了什么（核对用）
#[derive(Clone, Debug)]
pub(crate) struct ControlFill {
    pub(crate) part: String,
    /// 对上的是 tag 还是标题，和它的值
    pub(crate) by_tag: bool,
    pub(crate) name: String,
    /// 读回来应该是这些字（复选框是那个符号）
    pub(crate) text: Option<String>,
    pub(crate) checked: Option<bool>,
    /// 重复区：几项
    pub(crate) items: Option<usize>,
}

/// 填的过程
pub(super) struct Run<'v> {
    pub(super) w: String,
    pub(super) w14: Option<String>,
    pub(super) w15: Option<String>,
    pub(super) missing: Missing,
    pub(super) part: String,
    pub(super) place: &'static str,
    pub(super) ids: Ids,
    pub(super) ph_style: Option<String>,
    pub(super) filled: Tally,
    pub(super) unfilled: Tally,
    blanked: BTreeSet<String>,
    used: BTreeSet<String>,
    blocks: BTreeMap<(String, bool), (usize, usize)>,
    block_order: Vec<(String, bool)>,
    pub(super) rejected: Vec<Rejected>,
    pub(super) warnings: Vec<String>,
    /// 写进去的值 → 写了几次（核对数次数）
    pub(super) written: BTreeMap<String, usize>,
    pub(super) controls: Vec<ControlFill>,
    /// 外层原样留着的区块（它们的标记到了里层配不上，当字）
    kept: Vec<String>,
    /// 在原样留着的区块里面（>0）：里面的占位、区块、内容控件都不动
    pub(super) frozen: usize,
    /// 原样留着的区块里面的 key（核对时允许剩下）
    pub(super) left: BTreeSet<String>,
    cancel: &'v Cancel,
}

pub(super) fn apply(
    doc: &Document,
    values: &Map<String, Value>,
    missing: Missing,
    cancel: &Cancel,
) -> Result<Filled> {
    let root = Value::Object(values.clone());
    let pkg = doc.package();
    let main = doc.main_part().to_string();
    let mut parts = vec![main.clone()];
    for (_, ty, target, mode) in relationships(pkg, &rels_path(&main)) {
        let kind = ty.rsplit('/').next().unwrap_or("");
        if mode != "External" && matches!(kind, "header" | "footer" | "footnotes" | "endnotes") {
            let name = resolve_target(&main, &target);
            if pkg.get(&name).is_some() && !parts.contains(&name) {
                parts.push(name);
            }
        }
    }
    let mut run = Run {
        w: String::new(),
        w14: None,
        w15: None,
        missing,
        part: String::new(),
        place: "正文",
        ids: Ids::of(pkg),
        ph_style: placeholder_style(doc),
        filled: Tally::default(),
        unfilled: Tally::default(),
        blanked: BTreeSet::new(),
        used: BTreeSet::new(),
        blocks: BTreeMap::new(),
        block_order: Vec::new(),
        rejected: Vec::new(),
        warnings: Vec::new(),
        written: BTreeMap::new(),
        controls: Vec::new(),
        kept: Vec::new(),
        frozen: 0,
        left: BTreeSet::new(),
        cancel,
    };
    let scope = Scope {
        frames: vec![(&root, String::new())],
    };
    let mut new_pkg = pkg.clone();
    let mut changed = Vec::new();
    for name in &parts {
        cancel.check()?;
        let src = pkg.get_str(name)?;
        if !src.contains("{{") && !src.contains(":sdt>") && !src.contains(":sdt ") {
            continue;
        }
        let mut tree = xml::parse(&src).map_err(|e| e.in_part(name))?;
        let Some(w) = tree.prefix_of(NS_W) else {
            continue;
        };
        run.w = w;
        run.w14 = tree.prefix_of(NS_W14);
        run.w15 = tree.prefix_of(NS_W15);
        run.part = name.clone();
        run.place = place_of(name, &main);
        run.fill_part(&mut tree.root, &scope)?;
        let out = tree.to_xml();
        if out != src {
            new_pkg.set(name, out.into_bytes());
            changed.push(name.clone());
        }
    }
    let nothing = run.filled.is_empty()
        && run.blocks.is_empty()
        && run.blanked.is_empty()
        && run.controls.is_empty();
    if changed.is_empty() || nothing {
        let unused: Vec<&String> = values.keys().filter(|k| !run.used.contains(*k)).collect();
        let why = if !run.rejected.is_empty() {
            format!(
                "一处都没填进去：{}",
                run.rejected
                    .iter()
                    .map(|r| r.why.as_str())
                    .take(5)
                    .collect::<Vec<_>>()
                    .join("；")
            )
        } else if run.unfilled.is_empty() {
            "模板里没有能填的：没找到 {{…}} 占位、区块，也没有对得上 tag 或标题的内容控件"
                .to_string()
        } else {
            format!(
                "一处都没填进去：模板里要的是 {}，给的 key 是 {}",
                run.unfilled
                    .hits()
                    .iter()
                    .map(|h| h.key.as_str())
                    .take(10)
                    .collect::<Vec<_>>()
                    .join("、"),
                unused
                    .iter()
                    .map(|s| s.as_str())
                    .take(10)
                    .collect::<Vec<_>>()
                    .join("、")
            )
        };
        return Err(Error::NotEditable(why));
    }
    cancel.check()?;
    #[cfg(test)]
    if let Some(f) = super::TAMPER.with(std::cell::Cell::get) {
        f(&mut new_pkg);
    }
    let bytes = new_pkg.write()?;
    let blocks: Vec<Block> = run
        .block_order
        .iter()
        .map(|k| {
            let (times, copies) = run.blocks[k];
            Block {
                key: k.0.clone(),
                inverted: k.1,
                times,
                copies,
            }
        })
        .collect();
    let unfilled = run.unfilled.hits();
    let filled = Filled {
        bytes,
        mode: "values",
        filled: run.filled.hits(),
        unused: values
            .keys()
            .filter(|k| !run.used.contains(*k))
            .cloned()
            .collect(),
        blocks,
        blanked: run.blanked.iter().cloned().collect(),
        rejected: run.rejected,
        lines: None,
        replaced: None,
        shifts: Vec::new(),
        parts: changed,
        warnings: run.warnings,
        unfilled,
        fields: Vec::new(),
    };
    let allowed: BTreeSet<String> = filled
        .unfilled
        .iter()
        .map(|h| h.key.rsplit('.').next().unwrap_or(&h.key).to_string())
        .chain(filled.unfilled.iter().map(|h| h.key.clone()))
        .chain(run.left.iter().cloned())
        .collect();
    super::check::values(
        doc,
        &filled.bytes,
        &filled.parts,
        &allowed,
        &run.written,
        &run.controls,
    )
    .map_err(Error::VerifyFailed)?;
    Ok(filled)
}

/// 「占位符文本」样式的 ID（填了内容控件以后去掉它）
fn placeholder_style(doc: &Document) -> Option<String> {
    let src = doc.package().get_str("word/styles.xml").ok()?;
    let tree = roxmltree::Document::parse(&src).ok()?;
    tree.descendants()
        .filter(|n| n.has_tag_name((NS_W, "style")))
        .find(|n| {
            n.children()
                .find(|c| c.has_tag_name((NS_W, "name")))
                .and_then(|c| c.attribute((NS_W, "val")))
                == Some("Placeholder Text")
        })
        .and_then(|n| n.attribute((NS_W, "styleId")))
        .map(str::to_string)
}

impl<'v> Run<'v> {
    // ---------- 值 ----------

    /// 找值：先在最里层找，再往外；在最外层（`values`）找到的 key 记作用上了
    pub(super) fn lookup(&mut self, scope: &Scope<'v>, key: &str) -> Option<&'v Value> {
        if key == "." {
            return scope.frames.last().map(|f| f.0);
        }
        let mut segs = key.split('.');
        let first = segs.next()?;
        let mut found = None;
        for (k, (v, _)) in scope.frames.iter().enumerate().rev() {
            if let Some(x) = v.as_object().and_then(|o| o.get(first)) {
                if k == 0 {
                    self.used.insert(first.to_string());
                }
                found = Some(x);
                break;
            }
        }
        let mut v = found?;
        for s in segs {
            v = v.as_object()?.get(s)?;
        }
        Some(v)
    }

    /// 给人看的 key：区块里的写成「区块.key」
    pub(super) fn shown(&self, scope: &Scope<'v>, key: &str) -> String {
        let path: Vec<&str> = scope
            .frames
            .iter()
            .skip(1)
            .map(|f| f.1.as_str())
            .filter(|s| !s.is_empty())
            .collect();
        if key == "." {
            if path.is_empty() {
                ".".to_string()
            } else {
                path.join(".")
            }
        } else if path.is_empty() {
            key.to_string()
        } else {
            format!("{}.{key}", path.join("."))
        }
    }

    /// 区块出几份：每份往里推的值（`None` 不推）；没给值、`missing: keep` 是 `None`（原样留着）
    fn eval(&mut self, scope: &Scope<'v>, key: &str, inv: bool) -> Option<Vec<Option<&'v Value>>> {
        if self.frozen > 0 {
            self.left.insert(key.to_string());
            return None;
        }
        let shown = self.shown(scope, key);
        let v = self.lookup(scope, key);
        if v.is_none() && self.missing == Missing::Keep {
            self.unfilled.add(&shown, "block", self.place, 1);
            return None;
        }
        if v.is_none() {
            self.blanked.insert(shown.clone());
        }
        let truthy = match v {
            None | Some(Value::Null) | Some(Value::Bool(false)) => false,
            Some(Value::Array(a)) => !a.is_empty(),
            Some(Value::Object(o)) => !o.is_empty(),
            Some(Value::String(s)) => !s.is_empty(),
            Some(_) => true,
        };
        let copies: Vec<Option<&'v Value>> = if inv {
            if truthy { vec![] } else { vec![None] }
        } else if !truthy {
            vec![]
        } else {
            match v {
                Some(Value::Array(a)) => a.iter().map(Some).collect(),
                Some(x @ (Value::Object(_) | Value::String(_) | Value::Number(_))) => {
                    vec![Some(x)]
                }
                _ => vec![None],
            }
        };
        let k = (shown, inv);
        if !self.blocks.contains_key(&k) {
            self.block_order.push(k.clone());
        }
        let e = self.blocks.entry(k).or_default();
        e.0 += 1;
        e.1 += copies.len();
        Some(copies)
    }

    // ---------- 部件 ----------

    fn fill_part(&mut self, root: &mut El, scope: &Scope<'v>) -> Result<()> {
        let w = self.w.clone();
        match root.local() {
            "document" => {
                if let Some(body) = root.els_mut().find(|e| is(e, &w, "body")) {
                    self.container(body, Level::Body, scope)?;
                }
            }
            "hdr" | "ftr" => self.container(root, Level::Body, scope)?,
            "footnotes" | "endnotes" => {
                for note in root.els_mut() {
                    if is(note, &w, "footnote") || is(note, &w, "endnote") {
                        self.container(note, Level::Body, scope)?;
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// 一个块容器（正文、格子、文本框……）：照这一层填好，末尾原来是段的还要是段
    pub(super) fn container(&mut self, el: &mut El, level: Level, scope: &Scope<'v>) -> Result<()> {
        let w = self.w.clone();
        let ends_with_p = last_block(&el.children, &w).is_some_and(|e| is(e, &w, "p"));
        let kids = std::mem::take(&mut el.children);
        el.children = self.blocks(kids, level, scope)?;
        if level == Level::Body
            && ends_with_p
            && !last_block(&el.children, &w).is_some_and(|e| is(e, &w, "p"))
        {
            // 格子、正文最后要是段：补一个空段（在 sectPr 前面）
            let at = el
                .children
                .iter()
                .rposition(|n| matches!(n, Node::El(e) if is(e, &w, "sectPr")))
                .unwrap_or(el.children.len());
            el.children.insert(at, Node::El(El::new(qn(&w, "p"))));
        }
        Ok(())
    }

    // ---------- 一层块容器 ----------

    pub(super) fn blocks(
        &mut self,
        items: Vec<Node>,
        level: Level,
        scope: &Scope<'v>,
    ) -> Result<Vec<Node>> {
        self.cancel.check()?;
        let w = self.w.clone();
        let mut toks: Vec<Vec<ITok>> = items
            .iter()
            .map(|n| match n {
                Node::El(e) => item_tokens(e, &w, level),
                Node::Raw(_) => Vec::new(),
            })
            .collect();
        // 外层原样留着的区块，这一层只有一头：当字
        for key in &self.kept {
            let (mut opens, mut closes) = (0, 0);
            for t in toks.iter().flatten() {
                match &t.tok {
                    Tok::Open(k) | Tok::Inv(k) if k == key => opens += 1,
                    Tok::Close(k) if k == key => closes += 1,
                    _ => {}
                }
            }
            if opens != closes {
                for list in &mut toks {
                    list.retain(|t| matches!(t.tok, Tok::Var(_)) || t.tok.key() != key.as_str());
                }
            }
        }
        if toks.iter().all(|t| t.is_empty()) {
            // 没有标记：每项照样往下填（内容控件、文本框、格子里的）
            let mut out = Vec::with_capacity(items.len());
            for n in items {
                out.extend(self.item(n, level, scope)?);
            }
            return Ok(out);
        }
        // 配对
        let mut stack: Vec<(usize, usize)> = Vec::new();
        let mut pairs: Vec<[(usize, usize); 2]> = Vec::new();
        for (i, list) in toks.iter().enumerate() {
            for (k, t) in list.iter().enumerate() {
                match &t.tok {
                    Tok::Var(_) => {}
                    Tok::Open(_) | Tok::Inv(_) => stack.push((i, k)),
                    Tok::Close(key) => {
                        let Some((oi, ok)) = stack.pop() else {
                            return Err(bad(format!("{} 前面没有对应的开头", t.tok.shown())));
                        };
                        let open = &toks[oi][ok].tok;
                        if open.key() != key {
                            return Err(bad(format!(
                                "{} 和 {} 配不上（区块要一层套一层）",
                                open.shown(),
                                t.tok.shown()
                            )));
                        }
                        pairs.push([(oi, ok), (i, k)]);
                    }
                }
            }
        }
        if let Some(&(i, k)) = stack.last() {
            return Err(bad(format!("{} 没有对应的结尾", toks[i][k].tok.shown())));
        }
        // 这一层的区块
        let mut structural: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); items.len()];
        for [(oi, ok), (ci, ck)] in &pairs {
            let (o, c) = (&toks[*oi][*ok], &toks[*ci][*ck]);
            if oi == ci && o.unit == c.unit {
                // 同一段（同一格）里的留给下一层；同一段里要在同一层行内容器
                if o.para == c.para && o.owner != c.owner {
                    return Err(bad(format!(
                        "{} 和 {} 一个在超链接这类里面、一个在外面：放在同一层",
                        o.tok.shown(),
                        c.tok.shown()
                    )));
                }
                continue;
            }
            let kind_ok = |i: usize| match &items[i] {
                Node::El(e) => match level {
                    Level::Body => is(e, &w, "p"),
                    Level::Table => is(e, &w, "tr"),
                },
                Node::Raw(_) => false,
            };
            if !kind_ok(*oi) || !kind_ok(*ci) {
                return Err(bad(format!(
                    "{} 到 {} 一头在表格或内容控件里、一头在外面：跨段的区块两头都要是正文里的段，按行重复的两头都要在同一张表格里",
                    o.tok.shown(),
                    c.tok.shown()
                )));
            }
            structural[*oi].insert(*ok);
            structural[*ci].insert(*ck);
        }
        // 一项一项排进区块树
        let mut frames: BFrames = vec![(None, Vec::new())];
        let close_frame = |frames: &mut BFrames, end: (usize, usize)| {
            let (head, body) = frames.pop().expect("配过对");
            let (key, inv, open) = head.expect("配过对");
            frames.last_mut().expect("最外层").1.push(BSeg::Block {
                key,
                inv,
                ends: [open, end],
                body,
            });
        };
        for (i, item) in items.iter().enumerate() {
            let s = &structural[i];
            if s.is_empty() {
                frames.last_mut().expect("最外层").1.push(BSeg::Item {
                    idx: i,
                    strip: Vec::new(),
                    drop: false,
                });
                continue;
            }
            let Node::El(el) = item else { continue };
            let pieces = item_pieces(el, &w, level, &toks[i]);
            let lead: Vec<usize> = pieces
                .iter()
                .take_while(|p| !matches!(p, Piece::Text(true)))
                .filter_map(|p| match p {
                    Piece::Tok(k) if s.contains(k) => Some(*k),
                    _ => None,
                })
                .collect();
            let has_text = pieces.iter().any(|p| matches!(p, Piece::Text(true)))
                || pieces
                    .iter()
                    .any(|p| matches!(p, Piece::Tok(k) if !s.contains(k)));
            let mut trail: Vec<usize> = if has_text {
                let mut t = Vec::new();
                for p in pieces.iter().rev() {
                    match p {
                        Piece::Tok(k) if s.contains(k) => t.push(*k),
                        Piece::Text(false) => {}
                        _ => break,
                    }
                }
                t.reverse();
                t
            } else {
                Vec::new()
            };
            let mut lead: Vec<usize> = if has_text {
                // 有字的：开头那串里不是标记的（行内的标记）停下
                let mut l = Vec::new();
                for p in &pieces {
                    match p {
                        Piece::Tok(k) if s.contains(k) => l.push(*k),
                        Piece::Text(false) => {}
                        _ => break,
                    }
                }
                l
            } else {
                lead
            };
            if !has_text {
                // 只有标记的：末尾那串结尾标记算在项后面，这一项留在区块里面（原样留着时跟着区块）
                let n = lead
                    .iter()
                    .rev()
                    .take_while(|k| matches!(toks[i][**k].tok, Tok::Close(_)))
                    .count();
                trail = lead.split_off(lead.len() - n);
            }
            if let Some(k) = s.iter().find(|k| !lead.contains(k) && !trail.contains(k)) {
                return Err(bad(format!(
                    "{} 在一段（一行）字的中间：跨段的区块标记要放在一段的开头或结尾，最好单独一段",
                    toks[i][*k].tok.shown()
                )));
            }
            let content = has_text || has_things(el, &w);
            for k in &lead {
                self_step(&mut frames, &toks[i][*k].tok, (i, *k), &close_frame);
            }
            // 标记去掉以后什么都没有的（标记独占一段）：区块照做时整段去掉，原样留着时还在
            frames.last_mut().expect("最外层").1.push(BSeg::Item {
                idx: i,
                strip: s.iter().copied().collect(),
                drop: !content && droppable(el, &w),
            });
            for k in &trail {
                self_step(&mut frames, &toks[i][*k].tok, (i, *k), &close_frame);
            }
        }
        let (_, segs) = frames.pop().expect("最外层");
        let items: Vec<Option<Node>> = items.into_iter().map(Some).collect();
        let mut cells = Items { items, toks };
        self.render(&segs, &mut cells, level, scope, &HashSet::new())
    }

    /// 排好的区块树写出来。`keep` 是这一层没给值、原样留着的区块的标记（不去掉）
    fn render(
        &mut self,
        segs: &[BSeg],
        items: &mut Items,
        level: Level,
        scope: &Scope<'v>,
        keep: &HashSet<(usize, usize)>,
    ) -> Result<Vec<Node>> {
        let mut keep = keep.clone();
        for s in segs {
            if let BSeg::Block { key, ends, .. } = s
                && self.missing == Missing::Keep
                && self.peek(scope, key).is_none()
            {
                keep.extend(ends.iter().copied());
            }
        }
        let mut out = Vec::new();
        for s in segs {
            match s {
                BSeg::Item { idx, strip, drop } => {
                    let Some(mut node) = items.items[*idx].clone() else {
                        continue;
                    };
                    let all = strip.len();
                    let strip: Vec<&ITok> = strip
                        .iter()
                        .filter(|k| !keep.contains(&(*idx, **k)))
                        .map(|k| &items.toks[*idx][*k])
                        .collect();
                    if *drop && strip.len() == all {
                        continue;
                    }
                    if let Node::El(e) = &mut node {
                        strip_tokens(e, &self.w, &strip);
                    }
                    out.extend(self.item(node, level, scope)?);
                }
                BSeg::Block { key, inv, body, .. } => match self.eval(scope, key, *inv) {
                    None => {
                        self.kept.push(key.clone());
                        self.frozen += 1;
                        let r = self.render(body, items, level, scope, &keep);
                        self.frozen -= 1;
                        self.kept.pop();
                        out.extend(r?);
                    }
                    Some(copies) => {
                        for (n, v) in copies.into_iter().enumerate() {
                            self.cancel.check()?;
                            let inner = match v {
                                Some(v) => scope.push(v, key),
                                None => scope.clone(),
                            };
                            let mut nodes = self.render(body, items, level, &inner, &keep)?;
                            if n > 0 {
                                self.fresh(&mut nodes)?;
                            }
                            out.extend(nodes);
                        }
                    }
                },
            }
        }
        Ok(out)
    }

    /// 只看有没有值，不记账
    fn peek(&self, scope: &Scope<'v>, key: &str) -> Option<&'v Value> {
        if key == "." {
            return scope.frames.last().map(|f| f.0);
        }
        let mut segs = key.split('.');
        let first = segs.next()?;
        let mut v = scope
            .frames
            .iter()
            .rev()
            .find_map(|(v, _)| v.as_object().and_then(|o| o.get(first)))?;
        for s in segs {
            v = v.as_object()?.get(s)?;
        }
        Some(v)
    }

    /// 一项照它的种类往下填
    fn item(&mut self, node: Node, level: Level, scope: &Scope<'v>) -> Result<Vec<Node>> {
        let Node::El(mut el) = node else {
            return Ok(vec![node]);
        };
        let w = self.w.clone();
        if is(&el, &w, "p") {
            return Ok(self.para(el, scope)?.into_iter().map(Node::El).collect());
        }
        if is(&el, &w, "tbl") {
            self.container(&mut el, Level::Table, scope)?;
            if !el.els().any(|e| is(e, &w, "tr")) {
                self.warnings
                    .push("一张表格的行都去掉了，整张表格也去掉了".to_string());
                return Ok(Vec::new());
            }
            return Ok(vec![Node::El(el)]);
        }
        if is(&el, &w, "tr") {
            self.row(&mut el, scope)?;
            return Ok(vec![Node::El(el)]);
        }
        if is(&el, &w, "sdt") {
            let lvl = match level {
                Level::Body => super::controls::Where::Block,
                Level::Table => super::controls::Where::Row,
            };
            return self.sdt(el, lvl, scope);
        }
        self.nested(&mut el, scope)?;
        Ok(vec![Node::El(el)])
    }

    /// 表格的一行：每个格子是一层块容器
    fn row(&mut self, tr: &mut El, scope: &Scope<'v>) -> Result<()> {
        let w = self.w.clone();
        let kids = std::mem::take(&mut tr.children);
        let mut out = Vec::with_capacity(kids.len());
        for n in kids {
            match n {
                Node::El(mut e) if is(&e, &w, "tc") => {
                    self.container(&mut e, Level::Body, scope)?;
                    out.push(Node::El(e));
                }
                Node::El(e) if is(&e, &w, "sdt") => {
                    out.extend(self.sdt(e, super::controls::Where::Cell, scope)?);
                }
                n => out.push(n),
            }
        }
        tr.children = out;
        Ok(())
    }

    /// 一段：行内填好；段里只有区块、区块都去掉了的段去掉（`None`）
    pub(super) fn para(&mut self, mut p: El, scope: &Scope<'v>) -> Result<Option<El>> {
        let w = self.w.clone();
        let st = self.inline(&mut p, scope)?;
        if st.blocks && !st.outside && !st.copied && droppable(&p, &w) && !has_things(&p, &w) {
            return Ok(None);
        }
        Ok(Some(p))
    }

    // ---------- 一层行内容器 ----------

    /// 段、超链接这类：换占位、重复行内的区块；套着的行内容器、内容控件、文本框往下填
    pub(super) fn inline(&mut self, el: &mut El, scope: &Scope<'v>) -> Result<Stats> {
        let w = self.w.clone();
        let (text, _) = own_chars(el, &w);
        let toks = find_tokens(&text);
        let mut st = Stats::default();
        if toks.is_empty() {
            let kids = std::mem::take(&mut el.children);
            let mut out = Vec::with_capacity(kids.len());
            for n in kids {
                out.extend(self.inline_node(n, scope, &mut st)?);
            }
            el.children = out;
            if text.chars().any(|c| !c.is_whitespace()) {
                st.outside = true;
            }
            return Ok(st);
        }
        // 区块在这一层配对；配不上的（这一层原样留着的跨段标记）当字
        let mut partner: Vec<Option<usize>> = vec![None; toks.len()];
        let mut stack: Vec<usize> = Vec::new();
        for (k, t) in toks.iter().enumerate() {
            match &t.2 {
                Tok::Open(_) | Tok::Inv(_) => stack.push(k),
                Tok::Close(key) => {
                    if let Some(pos) = stack.iter().rposition(|o| toks[*o].2.key() == key) {
                        let o = stack[pos];
                        stack.truncate(pos);
                        partner[o] = Some(k);
                        partner[k] = Some(o);
                    }
                }
                Tok::Var(_) => {}
            }
        }
        // 切开 run，让每个标记正好占几个整的 run
        let mut kids = std::mem::take(&mut el.children);
        for t in &toks {
            split_at(&mut kids, &w, t.0);
            split_at(&mut kids, &w, t.1);
        }
        let mut holder = el.clone();
        holder.children = kids;
        let (_, at) = own_chars(&holder, &w);
        let kids = std::mem::take(&mut holder.children);
        // 排成一截一截
        let total = kids.len();
        let mut kids: Vec<Option<Node>> = kids.into_iter().map(Some).collect();
        let mut take =
            |a: usize, b: usize| -> Vec<Node> { (a..b).filter_map(|i| kids[i].take()).collect() };
        let mut frames: IFrames = vec![(None, Vec::new())];
        let mut pos = 0;
        for (k, t) in toks.iter().enumerate() {
            let (a, b) = (at[t.0], at[t.1 - 1] + 1);
            for n in take(pos, a) {
                frames.last_mut().expect("最外层").1.push(ISeg::Node(n));
            }
            let nodes = take(a, b);
            pos = b;
            match (&t.2, partner[k]) {
                (Tok::Var(key), _) => frames.last_mut().expect("最外层").1.push(ISeg::Var {
                    key: key.clone(),
                    nodes,
                }),
                (Tok::Open(key), Some(_)) | (Tok::Inv(key), Some(_)) => frames.push((
                    Some((key.clone(), matches!(t.2, Tok::Inv(_)), nodes)),
                    Vec::new(),
                )),
                (Tok::Close(_), Some(_)) => {
                    let (head, body) = frames.pop().expect("配过对");
                    let (key, inv, open) = head.expect("配过对");
                    frames.last_mut().expect("最外层").1.push(ISeg::Block {
                        key,
                        inv,
                        open,
                        body,
                        close: nodes,
                    });
                }
                _ => {
                    for n in nodes {
                        frames.last_mut().expect("最外层").1.push(ISeg::Node(n));
                    }
                }
            }
        }
        let rest: Vec<Node> = take(pos, total);
        for nd in rest {
            frames.last_mut().expect("最外层").1.push(ISeg::Node(nd));
        }
        let (_, segs) = frames.pop().expect("最外层");
        // 区块外面有没有字（只有区块的段，区块都去掉了就整段去掉）
        for s in &segs {
            match s {
                ISeg::Block { .. } => st.blocks = true,
                ISeg::Var { .. } => st.outside = true,
                ISeg::Node(Node::El(e)) => {
                    if super::tokens::run_text(e, &w)
                        .chars()
                        .any(|c| !c.is_whitespace())
                        || is_inline_box(e, &w)
                        || is(e, &w, "sdt")
                    {
                        st.outside = true;
                    }
                }
                ISeg::Node(_) => {}
            }
        }
        el.children = self.inline_segs(segs, scope, &mut st)?;
        Ok(st)
    }

    fn inline_segs(
        &mut self,
        segs: Vec<ISeg>,
        scope: &Scope<'v>,
        st: &mut Stats,
    ) -> Result<Vec<Node>> {
        let mut out = Vec::new();
        for s in segs {
            match s {
                ISeg::Node(n) => out.extend(self.inline_node(n, scope, st)?),
                ISeg::Var { key, nodes } => out.extend(self.var(&key, nodes, scope)?),
                ISeg::Block {
                    key,
                    inv,
                    open,
                    body,
                    close,
                } => match self.eval(scope, &key, inv) {
                    None => {
                        // 原样留着：段也留着
                        st.copied = true;
                        out.extend(open);
                        self.frozen += 1;
                        let r = self.inline_segs(body, scope, st);
                        self.frozen -= 1;
                        out.extend(r?);
                        out.extend(close);
                    }
                    Some(copies) => {
                        out.extend(open.into_iter().filter(|n| !is_run(n, &self.w)));
                        for (k, v) in copies.into_iter().enumerate() {
                            let inner = match v {
                                Some(v) => scope.push(v, &key),
                                None => scope.clone(),
                            };
                            let body = clone_segs(&body);
                            let mut nodes = self.inline_segs(body, &inner, st)?;
                            if k > 0 {
                                self.fresh(&mut nodes)?;
                            }
                            st.copied = true;
                            out.extend(nodes);
                        }
                        out.extend(close.into_iter().filter(|n| !is_run(n, &self.w)));
                    }
                },
            }
        }
        Ok(out)
    }

    /// 行内一个不是标记的节点：套着的行内容器、内容控件往下填，run 里的文本框也填
    fn inline_node(&mut self, n: Node, scope: &Scope<'v>, st: &mut Stats) -> Result<Vec<Node>> {
        let Node::El(mut e) = n else {
            return Ok(vec![n]);
        };
        let w = self.w.clone();
        if is_inline_box(&e, &w) {
            let inner = self.inline(&mut e, scope)?;
            st.copied |= inner.copied;
            return Ok(vec![Node::El(e)]);
        }
        if is(&e, &w, "sdt") {
            return self.sdt(e, super::controls::Where::Inline, scope);
        }
        if is(&e, &w, "r") || e.prefix() != w {
            self.nested(&mut e, scope)?;
        }
        Ok(vec![Node::El(e)])
    }

    /// 元素里套着的文本框（`w:txbxContent`，连兼容副本）：每个是一层块容器
    pub(super) fn nested(&mut self, el: &mut El, scope: &Scope<'v>) -> Result<()> {
        let w = self.w.clone();
        if !el.has_descendant(&|e: &El| is(e, &w, "txbxContent")) {
            return Ok(());
        }
        for c in el.els_mut() {
            if is(c, &w, "txbxContent") {
                self.container(c, Level::Body, scope)?;
            } else {
                self.nested(c, scope)?;
            }
        }
        Ok(())
    }

    /// `{{key}}` 换成值：run 的格式照标记的第一个 run，标记里不是 run 的（书签、拼写标记）留着
    fn var(&mut self, key: &str, nodes: Vec<Node>, scope: &Scope<'v>) -> Result<Vec<Node>> {
        if self.frozen > 0 {
            self.left.insert(key.to_string());
            return Ok(nodes);
        }
        let shown = self.shown(scope, key);
        let text = match self.lookup(scope, key) {
            Some(v) => match text_of(v) {
                Some(t) => t,
                // 列表的项不是字：每一项都填不了，留着标记也没有意义，写之前就说清楚
                None if key == "." => return Err(self.not_text_item(scope, &shown, v)),
                None => {
                    if !self.rejected.iter().any(|r| r.key == shown) {
                        self.rejected.push(Rejected {
                            key: shown.clone(),
                            kind: "bad_args",
                            why: format!(
                                "{{{{{key}}}}} 要的是字，给的是{}：一组用区块 {{{{#{key}}}}}…{{{{/{key}}}}}，对象里的写 {{{{{key}.名字}}}}",
                                if v.is_array() { "数组" } else { "对象" }
                            ),
                        });
                    }
                    self.unfilled.add(&shown, "placeholder", self.place, 1);
                    return Ok(nodes);
                }
            },
            None if self.missing == Missing::Keep => {
                self.unfilled.add(&shown, "placeholder", self.place, 1);
                return Ok(nodes);
            }
            None => {
                self.blanked.insert(shown);
                return Ok(nodes.into_iter().filter(|n| !is_run(n, &self.w)).collect());
            }
        };
        self.filled.add(&shown, "placeholder", self.place, 1);
        if !text.is_empty() {
            *self.written.entry(text.clone()).or_default() += 1;
        }
        let mut out = Vec::new();
        let mut put = false;
        for n in nodes {
            match &n {
                Node::El(e) if is(e, &self.w, "r") => {
                    if !put {
                        put = true;
                        if !text.is_empty() {
                            out.push(Node::El(run_like(e, &self.w, &text)));
                        }
                    }
                }
                _ => out.push(n),
            }
        }
        Ok(out)
    }

    /// `{{.}}` 碰到对象或数组：哪个键的第几项、模板或值该怎么写
    fn not_text_item(&self, scope: &Scope<'v>, shown: &str, v: &'v Value) -> Error {
        let name = scope.frames.last().map_or("", |f| f.1.as_str());
        let outer = Scope {
            frames: scope.frames[..scope.frames.len().saturating_sub(1)].to_vec(),
        };
        let nth = self
            .peek(&outer, name)
            .and_then(Value::as_array)
            .and_then(|a| a.iter().position(|x| std::ptr::eq(x, v)))
            .map(|i| format!("的第 {} 项", i + 1))
            .unwrap_or_default();
        let (kind, how) = match v.as_object() {
            Some(o) => {
                let keys: Vec<String> = o.keys().take(6).map(|k| format!("{{{{{k}}}}}")).collect();
                let keys = if keys.is_empty() {
                    "{{名字}}".to_string()
                } else {
                    keys.join("、")
                };
                ("对象", format!("模板里改写它的键：{keys}"))
            }
            None => ("数组", "模板里再套一层 {{#.}}{{.}}{{/.}}".to_string()),
        };
        Error::BadArgs(format!(
            "values 里 {shown}{nth}是{kind}，模板在区块 {{{{#{name}}}}} 里写的是 {{{{.}}}}，要的是字：{how}；或者把这个列表的每一项都给成字"
        ))
    }

    // ---------- 重复出来的几份：id 不重 ----------

    /// 第二份起：书签去掉，`w14:paraId` 这类、图的 `docPr id`、修订的 `w:id` 换新的，内容控件的 `w:id` 去掉；
    /// 有脚注、尾注、批注的重复不了
    pub(super) fn fresh(&mut self, nodes: &mut Vec<Node>) -> Result<()> {
        let w = self.w.clone();
        let mut bad_ref = None;
        nodes.retain(
            |n| !matches!(n, Node::El(e) if is(e, &w, "bookmarkStart") || is(e, &w, "bookmarkEnd")),
        );
        for n in nodes.iter_mut() {
            if let Node::El(e) = n {
                self.fresh_el(e, &mut bad_ref);
            }
        }
        if let Some(what) = bad_ref {
            return Err(bad(format!(
                "要重复的区块里有{what}，复制出来会重号：先把它挪到区块外面，或请用户在 Word 里加"
            )));
        }
        Ok(())
    }

    fn fresh_el(&mut self, e: &mut El, bad_ref: &mut Option<&'static str>) {
        let w = self.w.clone();
        if e.prefix() == w {
            match e.local() {
                "footnoteReference" => *bad_ref = Some("脚注"),
                "endnoteReference" => *bad_ref = Some("尾注"),
                "commentReference" | "commentRangeStart" => *bad_ref = Some("批注"),
                _ => {}
            }
        }
        let names: Vec<String> = e
            .attrs
            .iter()
            .map(|(k, _)| k.clone())
            .filter(|k| {
                let local = k.rsplit(':').next().unwrap_or(k);
                matches!(local, "paraId" | "textId")
            })
            .collect();
        for k in names {
            let v = self.ids.hex();
            e.set_attr(&k, &v);
        }
        if e.local() == "docPr" && e.attr("id").is_some() {
            let v = self.ids.doc_pr().to_string();
            e.set_attr("id", &v);
        }
        if e.prefix() == w
            && e.attr(&qn(&w, "id")).is_some()
            && matches!(
                e.local(),
                "ins"
                    | "del"
                    | "moveTo"
                    | "moveFrom"
                    | "rPrChange"
                    | "pPrChange"
                    | "tblPrChange"
                    | "trPrChange"
                    | "tcPrChange"
                    | "sectPrChange"
                    | "numberingChange"
                    | "cellIns"
                    | "cellDel"
            )
        {
            let v = self.ids.revision().to_string();
            e.set_attr(&qn(&w, "id"), &v);
        }
        if is(e, &w, "sdtPr") {
            e.children
                .retain(|n| !matches!(n, Node::El(x) if is(x, &w, "id")));
        }
        e.children.retain(|n| {
            !matches!(n, Node::El(x) if is(x, &w, "bookmarkStart") || is(x, &w, "bookmarkEnd") || is(x, &w, "permStart") || is(x, &w, "permEnd"))
        });
        for c in e.els_mut() {
            self.fresh_el(c, bad_ref);
        }
    }
}

/// 区块那一层排树：开头压一层、结尾收一层
#[allow(clippy::type_complexity)]
fn self_step(
    frames: &mut BFrames,
    tok: &Tok,
    at: (usize, usize),
    close: &dyn Fn(&mut BFrames, (usize, usize)),
) {
    match tok {
        Tok::Open(k) => frames.push((Some((k.clone(), false, at)), Vec::new())),
        Tok::Inv(k) => frames.push((Some((k.clone(), true, at)), Vec::new())),
        Tok::Close(_) => close(frames, at),
        Tok::Var(_) => {}
    }
}

/// 块级区块树排到一半：每层（开头标记，已排好的）
type BFrames = Vec<(Option<(String, bool, (usize, usize))>, Vec<BSeg>)>;
/// 行内区块树排到一半：每层（开头标记的 run，已排好的）
type IFrames = Vec<(Option<(String, bool, Vec<Node>)>, Vec<ISeg>)>;

/// 这一层的各项（写的时候按需克隆）和它们的标记
struct Items {
    items: Vec<Option<Node>>,
    toks: Vec<Vec<ITok>>,
}

/// 一段行内填完的情况
#[derive(Default, Clone, Copy)]
pub(super) struct Stats {
    /// 这一层有配上的区块
    blocks: bool,
    /// 区块外面有字
    outside: bool,
    /// 有区块出了至少一份
    copied: bool,
}

fn is_run(n: &Node, w: &str) -> bool {
    matches!(n, Node::El(e) if is(e, w, "r"))
}

fn clone_segs(segs: &[ISeg]) -> Vec<ISeg> {
    segs.iter()
        .map(|s| match s {
            ISeg::Node(n) => ISeg::Node(n.clone()),
            ISeg::Var { key, nodes } => ISeg::Var {
                key: key.clone(),
                nodes: nodes.clone(),
            },
            ISeg::Block {
                key,
                inv,
                open,
                body,
                close,
            } => ISeg::Block {
                key: key.clone(),
                inv: *inv,
                open: open.clone(),
                body: clone_segs(body),
                close: close.clone(),
            },
        })
        .collect()
}

pub(super) fn bad(why: String) -> Error {
    Error::NotEditable(format!("模板的区块写法不对：{why}"))
}

/// 容器里最后一个块级元素（段、表格、内容控件）
fn last_block<'a>(kids: &'a [Node], w: &str) -> Option<&'a El> {
    kids.iter().rev().find_map(|n| match n {
        Node::El(e) if is(e, w, "p") || is(e, w, "tbl") || is(e, w, "sdt") => Some(e),
        _ => None,
    })
}

// ---------- 标记在哪 ----------

/// 一段里的标记（按文档顺序，套着的行内容器也算）和段的样子
fn para_flat(p: &El, w: &str, owner: &mut Vec<usize>, out: &mut Vec<(Vec<usize>, Flat)>) {
    let (text, at) = own_chars(p, w);
    let chars: Vec<char> = text.chars().collect();
    let toks = find_tokens(&text);
    // 每个字在第几个标记里
    let mut in_tok: Vec<Option<usize>> = vec![None; chars.len()];
    for (k, t) in toks.iter().enumerate() {
        for slot in in_tok.iter_mut().take(t.1).skip(t.0) {
            *slot = Some(k);
        }
    }
    let mut ci = 0;
    for (i, c) in p.children.iter().enumerate() {
        // 这个子节点里的字
        let mut buf = String::new();
        while ci < chars.len() && at[ci] == i {
            match in_tok[ci] {
                Some(k) => {
                    if toks[k].0 == ci {
                        if !buf.is_empty() {
                            out.push((owner.clone(), Flat::Text(std::mem::take(&mut buf))));
                        }
                        out.push((
                            owner.clone(),
                            Flat::Tok(toks[k].0, toks[k].1, toks[k].2.clone()),
                        ));
                    }
                }
                None => buf.push(chars[ci]),
            }
            ci += 1;
        }
        if !buf.is_empty() {
            out.push((owner.clone(), Flat::Text(buf)));
        }
        if let Node::El(e) = c {
            if is_inline_box(e, w) {
                owner.push(i);
                para_flat(e, w, owner, out);
                owner.pop();
            } else if is(e, w, "sdt")
                && let Some(j) = e
                    .children
                    .iter()
                    .position(|n| matches!(n, Node::El(x) if is(x, w, "sdtContent")))
                && let Node::El(content) = &e.children[j]
            {
                owner.push(i);
                owner.push(j);
                para_flat(content, w, owner, out);
                owner.pop();
                owner.pop();
            }
        }
    }
    // 标记跨到下一个子节点的：上面按开头那个字算过了，剩下的字跳过
}

#[derive(Clone, Debug)]
enum Flat {
    Text(String),
    Tok(usize, usize, Tok),
}

/// 一项里的段（从这一项往下的路径），文本框里的不算；`unit` 是行里第几个子节点
fn paras_in(
    el: &El,
    w: &str,
    path: &mut Vec<usize>,
    unit: usize,
    out: &mut Vec<(Vec<usize>, usize)>,
) {
    for (i, c) in el.children.iter().enumerate() {
        let Node::El(e) = c else { continue };
        let u = if path.is_empty() && is(el, w, "tr") {
            i
        } else {
            unit
        };
        path.push(i);
        if is(e, w, "p") {
            out.push((path.clone(), u));
        } else if !is(e, w, "txbxContent") {
            paras_in(e, w, path, u, out);
        }
        path.pop();
    }
}

fn item_paras(el: &El, w: &str) -> Vec<(Vec<usize>, usize)> {
    if is(el, w, "p") {
        return vec![(Vec::new(), 0)];
    }
    let mut out = Vec::new();
    paras_in(el, w, &mut Vec::new(), 0, &mut out);
    out
}

fn at_path<'a>(el: &'a El, path: &[usize]) -> Option<&'a El> {
    let mut cur = el;
    for i in path {
        match cur.children.get(*i) {
            Some(Node::El(e)) => cur = e,
            _ => return None,
        }
    }
    Some(cur)
}

fn at_path_mut<'a>(el: &'a mut El, path: &[usize]) -> Option<&'a mut El> {
    let mut cur = el;
    for i in path {
        match cur.children.get_mut(*i) {
            Some(Node::El(e)) => cur = e,
            _ => return None,
        }
    }
    Some(cur)
}

/// 一项里的标记（文档顺序）
fn item_tokens(el: &El, w: &str, level: Level) -> Vec<ITok> {
    let _ = level;
    if !el.has_descendant(&|e: &El| is(e, w, "t")) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (path, unit) in item_paras(el, w) {
        let Some(p) = at_path(el, &path) else {
            continue;
        };
        let mut flat = Vec::new();
        para_flat(p, w, &mut Vec::new(), &mut flat);
        for (owner, f) in flat {
            if let Flat::Tok(s, e, tok) = f {
                out.push(ITok {
                    tok,
                    unit,
                    para: path.clone(),
                    owner,
                    s,
                    e,
                });
            }
        }
    }
    out
}

/// 一项的样子：按文档顺序，标记（这一项里第几个）和中间的字有没有不是空白的
fn item_pieces(el: &El, w: &str, _level: Level, toks: &[ITok]) -> Vec<Piece> {
    let mut out = Vec::new();
    for (path, _) in item_paras(el, w) {
        let Some(p) = at_path(el, &path) else {
            continue;
        };
        let mut flat = Vec::new();
        para_flat(p, w, &mut Vec::new(), &mut flat);
        for (owner, f) in flat {
            match f {
                Flat::Text(t) => out.push(Piece::Text(t.chars().any(|c| !c.is_whitespace()))),
                Flat::Tok(s, _, _) => {
                    if let Some(k) = toks
                        .iter()
                        .position(|t| t.para == path && t.owner == owner && t.s == s)
                    {
                        out.push(Piece::Tok(k));
                    }
                }
            }
        }
    }
    out
}

/// 去掉一项里的几个标记（跨段区块的标记）：深的、后面的先去，前面的位置不变
fn strip_tokens(el: &mut El, w: &str, toks: &[&ITok]) {
    let mut list: Vec<&&ITok> = toks.iter().collect();
    list.sort_by(|a, b| (&b.para, &b.owner, b.s).cmp(&(&a.para, &a.owner, a.s)));
    for t in list {
        let mut path = t.para.clone();
        path.extend(t.owner.iter().copied());
        let Some(owner) = at_path_mut(el, &path) else {
            continue;
        };
        remove_span(owner, w, t.s, t.e);
    }
}

/// 去掉一层行内容器里第 s 到 e 个字（整的 run 去掉，不是 run 的留着）
fn remove_span(owner: &mut El, w: &str, s: usize, e: usize) {
    let mut kids = std::mem::take(&mut owner.children);
    split_at(&mut kids, w, e);
    split_at(&mut kids, w, s);
    owner.children = kids;
    let (_, at) = own_chars(owner, w);
    if e == 0 || e > at.len() {
        return;
    }
    let (a, b) = (at[s], at[e - 1] + 1);
    let mut k = 0;
    owner.children.retain(|n| {
        let i = k;
        k += 1;
        !(i >= a && i < b && matches!(n, Node::El(x) if is(x, w, "r")))
    });
}
