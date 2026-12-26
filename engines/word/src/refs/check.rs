//! `word_ref` 写出、重算以后的独立核对（另一条路：`walk.rs` 直接读新旧两份正文，不经「读」、不经 `patch`）：
//!
//! - 去掉域以后每段的字：没说要动的段和改之前一字不差，加的段在说好的位置，删的段没了；
//! - 书签：成对、id 不重、名字不重（原来就有的毛病不算），新书签在、包着说好的字，删的少了一个；
//! - 新的交叉引用：在说好的段里，指着在的书签，结果等于书签里的字、照段落先后的「上方 / 下方」或自己数的脚注号；
//! - 新题注的 `SEQ`：结果等于自己数的号（只有简单开关时）；
//! - 超链接：字、目标对；网址的关系在、是外部的；正文里每个 `r:id` 都有关系（原来就断的不算）；
//! - 说好的部件以外逐字节一样。

use std::collections::{BTreeMap, BTreeSet, HashMap};

use roxmltree::Node;

use super::walk::{self, Walk};
use crate::document::Document;
use crate::dom::is;
use crate::notes::NoteKind;
use crate::package::{Package, relationships};
use crate::verify::pkg::{read, rels_path};
use crate::{NS_R, NS_W};

/// 交叉引用的结果怎么核对
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Expect {
    /// 等于书签里的字
    MarkText,
    Formula(usize, super::Show),
    /// 照段落先后的上方、下方
    Direction,
    /// 自己数的脚注、尾注号
    Note(NoteKind),
    /// 不核对结果（页码、段落编号），只核对书签在
    Free,
    /// 书签在别的容器里：全部做完以后再核对（`refs::spread`）
    Far,
}

/// 说好的一处
#[derive(Clone, Debug)]
pub(crate) enum Want {
    Caption {
        field: bool,
    },
    DeleteCaption,
    /// 只包了书签，别的容器里的引用要用
    Nothing,
    Bookmark {
        para: usize,
        name: String,
        text: String,
    },
    DeleteBookmark {
        name: String,
    },
    CrossRef {
        para: usize,
        code: String,
        target: String,
        look: Expect,
    },
    Link {
        para: usize,
        text: String,
        url: Option<String>,
        anchor: Option<String>,
        /// 目标书签在别的容器里（最后再核对）
        far: bool,
        tooltip: Option<String>,
    },
    EditLink {
        para: usize,
        text: String,
        url: Option<String>,
        anchor: Option<String>,
        /// 目标书签在别的容器里（最后再核对）
        far: bool,
    },
    DeleteLink {
        para: usize,
        before: usize,
        keep: bool,
    },
}

/// 段落怎么变
#[derive(Default)]
pub(crate) struct Layout {
    /// 插在改之前第几段后面的段：（第几处，XML）
    pub(crate) added: BTreeMap<usize, Vec<(usize, String)>>,
    pub(crate) deleted: BTreeSet<usize>,
    /// 整段换成的字（去掉域的）
    pub(crate) text: BTreeMap<usize, String>,
    /// 超链接（按开头的字节）读成这些字
    pub(crate) over: HashMap<usize, String>,
}

/// 读回来的：第几处 → 显示的字、新的段落编号
#[derive(Default)]
pub(crate) struct Found {
    pub(crate) shown: BTreeMap<usize, String>,
    pub(crate) para: BTreeMap<usize, usize>,
}

pub(super) fn norm(code: &str) -> String {
    code.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_uppercase()
}

/// 书签的毛病（兼容副本里的不算）
fn mark_problems(w: &Walk) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut ids: HashMap<&str, usize> = HashMap::new();
    let mut names: HashMap<String, usize> = HashMap::new();
    for m in w.marks.iter().filter(|m| !m.copy) {
        if m.end_para.is_none() {
            out.insert(format!("书签「{}」没有结尾", m.name));
        }
        *ids.entry(m.id.as_str()).or_default() += 1;
        *names.entry(m.name.to_lowercase()).or_default() += 1;
    }
    for (id, n) in ids {
        if n > 1 {
            out.insert(format!("书签 id {id} 重了"));
        }
    }
    for (name, n) in names {
        if n > 1 {
            out.insert(format!("书签名「{name}」重了"));
        }
    }
    out
}

fn roman(mut n: usize) -> String {
    const T: [(usize, &str); 13] = [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    let mut s = String::new();
    for (v, r) in T {
        while n >= v {
            s.push_str(r);
            n -= v;
        }
    }
    s
}

/// 书签 `name` 包着的脚注引用现在显示几号；文档改了编号格式、起始号、重新编号的交回 None（不核对）
pub(super) fn note_number(
    pkg: &Package,
    tree: &roxmltree::Document,
    name: &str,
    kind: NoteKind,
) -> Option<String> {
    // 改了编号格式、起始号、重新编号的不核对
    let pr = format!("{}Pr", kind.tag());
    let fmt = match kind {
        NoteKind::Footnote => "decimal",
        NoteKind::Endnote => "lowerRoman",
    };
    let odd = |t: &roxmltree::Document| {
        t.descendants().filter(|n| is(n, &pr)).any(|n| {
            n.children().any(|c| {
                let v = c.attribute((NS_W, "val")).unwrap_or("");
                (is(&c, "numFmt") && v != fmt)
                    || (is(&c, "numStart") && v != "1")
                    || (is(&c, "numRestart") && v != "continuous")
            })
        })
    };
    let settings = pkg.get_str("word/settings.xml").unwrap_or_default();
    if odd(tree) || roxmltree::Document::parse(&settings).is_ok_and(|t| odd(&t)) {
        return None;
    }
    let tag = format!("{}Reference", kind.tag());
    let start = tree
        .descendants()
        .find(|n| is(n, "bookmarkStart") && n.attribute((NS_W, "name")) == Some(name))?;
    let id = start
        .next_siblings()
        .filter(|n| n.is_element())
        .take_while(|n| !is(n, "bookmarkEnd"))
        .flat_map(|n| n.descendants())
        .find(|n| is(n, &tag))?
        .attribute((NS_W, "id"))?
        .to_string();
    let live = |n: &Node| {
        !n.ancestors().any(|a| {
            is(&a, "del")
                || is(&a, "moveFrom")
                || a.tag_name().name() == "Fallback"
                || is(&a, "txbxContent")
        }) && !matches!(
            n.attribute((NS_W, "customMarkFollows")),
            Some("1" | "true" | "on")
        )
    };
    let body = tree.descendants().find(|n| is(n, "body"))?;
    let mut k = 0;
    for n in body.descendants().filter(|n| is(n, &tag) && live(n)) {
        k += 1;
        if n.attribute((NS_W, "id")) == Some(id.as_str()) {
            return Some(match kind {
                NoteKind::Footnote => k.to_string(),
                NoteKind::Endnote => roman(k),
            });
        }
    }
    None
}

/// 只有简单开关的 `SEQ`：交回序列名
pub(super) fn simple_seq(code: &str) -> Option<String> {
    let mut it = code.split_whitespace();
    if !it.next()?.eq_ignore_ascii_case("SEQ") {
        return None;
    }
    let name = it.next()?.trim_matches('"').to_string();
    let rest: Vec<&str> = it.collect();
    let mut i = 0;
    while i < rest.len() {
        match rest[i].to_uppercase().as_str() {
            "\\*" => {
                let f = rest.get(i + 1)?.to_uppercase();
                if !["ARABIC", "MERGEFORMAT", "CHARFORMAT"].contains(&f.as_str()) {
                    return None;
                }
                i += 2;
            }
            _ => return None,
        }
    }
    Some(name.to_lowercase())
}

/// 数 `SEQ` 时走到哪了
#[derive(Default)]
struct Count {
    n: HashMap<String, usize>,
    /// 用了别的开关（重新数、不加一……）的名字：数不准，不核对
    odd: BTreeSet<String>,
    seen: BTreeSet<(bool, String)>,
    /// （部件，段开头）→（名字，显示的，数的）
    out: Vec<((String, usize), String, String, usize)>,
}

impl Count {
    fn end(&mut self, part: &str, p: usize, code: &str, result: String) {
        let mut it = code.split_whitespace();
        if !it.next().is_some_and(|w| w.eq_ignore_ascii_case("SEQ")) {
            return;
        }
        let Some(name) = simple_seq(code) else {
            self.odd
                .extend(it.next().map(|n| n.trim_matches('"').to_lowercase()));
            return;
        };
        let n = self.n.entry(name.clone()).or_default();
        *n += 1;
        self.out.push(((part.to_string(), p), name, result, *n));
    }

    fn walk(&mut self, part: &str, root: Node, notes: &[(bool, String, &roxmltree::Document)]) {
        // 开着的域：（代码，到结果了没有，结果）
        let mut open: Vec<(String, bool, String)> = Vec::new();
        let skip = |n: &Node| {
            n.ancestors()
                .take_while(|a| a.id() != root.id())
                .any(|a| is(&a, "del") || is(&a, "moveFrom") || a.tag_name().name() == "Fallback")
        };
        for n in root.descendants().filter(|n| n.is_element()) {
            let tag = if crate::math::instruction(n) {
                "instrText"
            } else {
                n.tag_name().name()
            };
            if !(is(&n, tag) || n.has_tag_name((crate::NS_M, "t"))) || skip(&n) {
                continue;
            }
            let p = n
                .ancestors()
                .find(|a| is(a, "p"))
                .map_or(0, |a| a.range().start);
            match tag {
                "fldSimple" => {
                    let code = n.attribute((NS_W, "instr")).unwrap_or("").to_string();
                    let text = n
                        .descendants()
                        .filter(|t| is(t, "t"))
                        .filter_map(|t| t.text())
                        .collect();
                    self.end(part, p, &code, text);
                }
                "fldChar" => match n.attribute((NS_W, "fldCharType")) {
                    Some("begin") => open.push(Default::default()),
                    Some("separate") => {
                        if let Some(top) = open.last_mut() {
                            top.1 = true;
                        }
                    }
                    _ => {
                        if let Some((code, _, result)) = open.pop() {
                            self.end(part, p, &code, result);
                        }
                    }
                },
                "instrText" => {
                    if let Some(top) = open.last_mut().filter(|t| !t.1) {
                        top.0.push_str(n.text().unwrap_or(""));
                    }
                }
                "t" => {
                    for o in open.iter_mut().filter(|o| o.1) {
                        o.2.push_str(n.text().unwrap_or(""));
                    }
                }
                _ => {
                    let foot = tag == "footnoteReference";
                    let id = n.attribute((NS_W, "id")).unwrap_or("");
                    if !self.seen.insert((foot, id.to_string())) {
                        continue;
                    }
                    let Some((_, name, tree)) = notes.iter().find(|x| x.0 == foot) else {
                        continue;
                    };
                    let want = if foot { "footnote" } else { "endnote" };
                    if let Some(note) = tree
                        .root_element()
                        .children()
                        .find(|c| is(c, want) && c.attribute((NS_W, "id")) == Some(id))
                    {
                        self.walk(name, note, notes);
                    }
                }
            }
        }
    }
}

/// 照文档先后（脚注、尾注排在引用它的地方）自己数每个简单的 `SEQ`：（部件，段开头的字节）→（显示的，数的）
pub(super) fn count_seq(
    doc: &Document,
) -> crate::Result<HashMap<(String, usize), (String, usize)>> {
    let pkg = doc.package();
    let main = doc.main_part();
    let mut texts = Vec::new();
    for (_, ty, target, mode) in relationships(pkg, &rels_path(main)) {
        let foot = ty.ends_with("/footnotes");
        if mode != "External" && (foot || ty.ends_with("/endnotes")) {
            let part = crate::verify::pkg::target_of(main, &target);
            texts.push((foot, part.clone(), pkg.get_str(&part)?));
        }
    }
    let mut trees = Vec::new();
    for (foot, part, x) in &texts {
        trees.push((*foot, part.clone(), crate::verify::parse(x)?));
    }
    let notes: Vec<(bool, String, &roxmltree::Document)> =
        trees.iter().map(|(f, p, t)| (*f, p.clone(), t)).collect();
    let src = pkg.get_str(main)?;
    let tree = crate::verify::parse(&src)?;
    let mut c = Count::default();
    c.walk(main, tree.root_element(), &notes);
    let odd = c.odd;
    Ok(c.out
        .into_iter()
        .filter(|x| !odd.contains(&x.1))
        .map(|(at, _, result, n)| (at, (result, n)))
        .collect())
}

/// 正文里第 `index` 个公式（1 起；引用的结果、兼容副本里的不算），自己从头数。
fn nth_formula<'a, 'i>(root: Node<'a, 'i>, index: usize) -> Option<Node<'a, 'i>> {
    let mut fields: Vec<(String, bool)> = Vec::new();
    let copied = |s: &str| s.trim_start().to_ascii_uppercase().starts_with("REF ");
    let mut seen = 0;
    for n in root.descendants().filter(|n| n.is_element()) {
        if is(&n, "fldChar") {
            match n.attribute((NS_W, "fldCharType")) {
                Some("begin") => fields.push(Default::default()),
                Some("separate") => {
                    if let Some(f) = fields.last_mut() {
                        f.1 = true;
                    }
                }
                _ => {
                    fields.pop();
                }
            }
        } else if is(&n, "instrText") {
            if let Some(f) = fields.last_mut().filter(|f| !f.1) {
                f.0.push_str(n.text().unwrap_or(""));
            }
        } else if n.has_tag_name((crate::NS_M, "oMath"))
            || n.tag_name().name() == "OLEObject"
                && n.attribute("ProgID")
                    .is_some_and(|v| crate::math::ole_program(v).is_some())
        {
            let inside = n.ancestors().skip(1).any(|a| {
                a.has_tag_name((crate::NS_M, "oMath"))
                    || a.tag_name().name() == "Fallback"
                    || is(&a, "fldSimple") && copied(a.attribute((NS_W, "instr")).unwrap_or(""))
            });
            if !inside && !fields.iter().any(|(code, result)| *result && copied(code)) {
                seen += 1;
                if seen == index {
                    return Some(n);
                }
            }
        }
    }
    None
}

/// 书签包住的正好是第 `index` 个公式的编号。另放一个记号包住编号所在的整块，用核对那条读法读出来再比，
/// 不拿域缓存、不拿列公式那条路的结果作准。
pub(super) fn formula_matches(
    src: &str,
    index: usize,
    show: super::Show,
    mark: &walk::WMark,
) -> bool {
    formula_number(src, index, &mark.name).is_some_and(|whole| {
        let inner = || {
            whole
                .strip_prefix('(')
                .and_then(|s| s.strip_suffix(')'))
                .or_else(|| whole.strip_prefix('（').and_then(|s| s.strip_suffix('）')))
        };
        let expected = match show {
            super::Show::Number => inner().unwrap_or(&whole),
            _ => &whole,
        };
        mark.end_para == Some(mark.para) && mark.text == expected
    })
}

const SCOPE: &str = "engine-scope";

/// 另放一个记号包住 `from..to`，用核对那条读法读出里面显示的字。
fn text_between(src: &str, w: &str, from: usize, to: usize) -> Option<String> {
    let marked = format!(
        r#"{}<{w}bookmarkStart {w}id="{SCOPE}" {w}name="{SCOPE}"/>{}<{w}bookmarkEnd {w}id="{SCOPE}"/>{}"#,
        &src[..from],
        &src[from..to],
        &src[to..]
    );
    Some(walk::plain(&marked).ok()?.mark(SCOPE)?.text.clone())
}

/// 第 `index` 个公式的字，数字都写成 0：引用只能带来重编的号，别的一个字不许变。
fn formula_shape(src: &str, index: usize) -> Option<String> {
    let tree = crate::outline::parse(src).ok()?;
    let root = tree.root_element();
    let node = nth_formula(root, index)?;
    let w = root
        .lookup_prefix(NS_W)
        .map_or(String::new(), |p| format!("{p}:"));
    let text = text_between(src, &w, node.range().start, node.range().end)?;
    let mut out = String::new();
    for c in text.chars() {
        let c = if c.is_ascii_digit() { '0' } else { c };
        if c != '0' || !out.ends_with('0') {
            out.push(c);
        }
    }
    Some(out)
}

/// 书签 `name` 所在的那块（公式里 `#` 后面，或编号那一段）写着的整个编号；不挨着那个公式的是 None。
fn formula_number(src: &str, index: usize, name: &str) -> Option<String> {
    let tree = crate::outline::parse(src).ok()?;
    let formula = nth_formula(tree.root_element(), index)?;
    let start = tree.descendants().find(|n| {
        is(n, "bookmarkStart")
            && n.attribute((NS_W, "name"))
                .is_some_and(|v| v.eq_ignore_ascii_case(name))
            && !n.ancestors().any(|a| a.tag_name().name() == "Fallback")
    })?;
    let up = |n: Node, tag: &str| n.ancestors().find(|a| is(a, tag)).map(|a| a.id());
    let math = start
        .ancestors()
        .filter(|a| a.has_tag_name((crate::NS_M, "oMath")))
        .last();
    let (from, block) = if let Some(m) = math {
        if m != formula {
            return None;
        }
        let hash = m.descendants().find(|n| {
            n.has_tag_name((crate::NS_M, "t")) && n.text().is_some_and(|t| t.ends_with('#'))
        })?;
        let run = hash.parent()?;
        (run.range().end, run.parent()?)
    } else {
        let p = start.ancestors().find(|a| is(a, "p"))?;
        let own = formula.ancestors().find(|a| is(a, "p"))?;
        let next = own.next_siblings().skip(1).find(|n| n.is_element());
        let row = up(own, "tr");
        if p != own && next != Some(p) && (row.is_none() || row != up(p, "tr")) {
            return None;
        }
        (p.first_child()?.range().start, p)
    };
    let to = block.last_child()?.range().end;
    if !(from..to).contains(&start.range().start) {
        return None;
    }
    let tag = &src[start.range()];
    let w = &tag[1..tag.find("bookmarkStart")?];
    let text = text_between(src, w, from, to)?;
    let text = text.trim();
    let at = if math.is_some() {
        0
    } else if text.ends_with([')', '）']) {
        text.rfind(['(', '（'])?
    } else {
        text.rfind(char::is_whitespace).map_or(0, |i| {
            i + text[i..].chars().next().map_or(0, char::len_utf8)
        })
    };
    Some(text[at..].to_string())
}

pub(crate) fn verify(
    doc: &Document,
    bytes: &[u8],
    layout: &Layout,
    wants: &[(usize, Want)],
    allowed: &BTreeSet<String>,
) -> std::result::Result<Found, String> {
    let old_pkg = doc.package();
    let new_pkg = read(bytes).map_err(|e| format!("新文件打不开：{e}"))?;
    let main = doc.main_part();
    // 说好的部件以外逐字节一样
    let names: BTreeSet<&str> = old_pkg.names().into_iter().chain(new_pkg.names()).collect();
    for n in names {
        if !allowed.contains(n) && old_pkg.get(n) != new_pkg.get(n) {
            return Err(format!("没说要改的部件 {n} 变了"));
        }
    }
    let old_src = old_pkg.get_str(main).map_err(|e| e.to_string())?;
    let new_src = new_pkg.get_str(main).map_err(|e| e.to_string())?;
    let old = walk::read(&old_src, &layout.over).map_err(|e| e.to_string())?;
    let new = walk::plain(&new_src).map_err(|e| e.to_string())?;
    let tree = crate::outline::parse(&new_src).map_err(|e| e.to_string())?;
    let root = tree.root_element();
    let wp = root.lookup_prefix(NS_W).unwrap_or("w");
    let rp = root.lookup_prefix(NS_R);

    // 段：改之前的 → 改完的；加的段（第几处）→ 改完的
    let mut want_text: Vec<String> = Vec::new();
    let mut map: BTreeMap<usize, usize> = BTreeMap::new();
    let mut added_at: BTreeMap<usize, usize> = BTreeMap::new();
    for i in 0..=old.paras.len() {
        if i > 0 && !layout.deleted.contains(&i) {
            want_text.push(
                layout
                    .text
                    .get(&i)
                    .cloned()
                    .unwrap_or_else(|| old.paras[i - 1].plain.clone()),
            );
            map.insert(i, want_text.len());
        }
        if let Some(list) = layout.added.get(&i) {
            let mut list = list.clone();
            list.sort_by_key(|x| x.0);
            for (op, xml) in list {
                let ns_r = rp
                    .map(|r| format!(r#" xmlns:{r}="{NS_R}""#))
                    .unwrap_or_default();
                let one = walk::plain(&format!(
                    r#"<{wp}:document xmlns:{wp}="{NS_W}"{ns_r}><{wp}:body>{xml}</{wp}:body></{wp}:document>"#
                ))
                .map_err(|e| e.to_string())?;
                for p in one.paras {
                    want_text.push(p.plain);
                }
                added_at.insert(op, want_text.len());
            }
        }
    }
    if new.paras.len() != want_text.len() {
        return Err(format!(
            "改完的段数不对：该是 {}，实际 {}",
            want_text.len(),
            new.paras.len()
        ));
    }
    for (k, (a, b)) in want_text.iter().zip(&new.paras).enumerate() {
        if *a != b.plain {
            return Err(format!("改完第 {} 段的字不对（去掉域以后）", k + 1));
        }
    }

    // 书签的毛病不能多
    let before = mark_problems(&old);
    if let Some(p) = mark_problems(&new).difference(&before).next() {
        return Err(format!("改完{p}"));
    }

    // 关系
    let rels: HashMap<String, (String, String, String)> = relationships(&new_pkg, &rels_path(main))
        .into_iter()
        .map(|(id, ty, target, mode)| (id, (ty, target, mode)))
        .collect();
    let old_rels: BTreeSet<String> = relationships(old_pkg, &rels_path(main))
        .into_iter()
        .map(|r| r.0)
        .collect();
    let old_tree = crate::outline::parse(&old_src).map_err(|e| e.to_string())?;
    let broken = |t: &roxmltree::Document, have: &dyn Fn(&str) -> bool| -> BTreeSet<String> {
        t.descendants()
            .flat_map(|n| n.attributes())
            .filter(|a| a.namespace() == Some(NS_R) && !have(a.value()))
            .map(|a| a.value().to_string())
            .collect()
    };
    let was_broken = broken(&old_tree, &|id| old_rels.contains(id));
    if let Some(id) = broken(&tree, &|id| rels.contains_key(id))
        .difference(&was_broken)
        .next()
    {
        return Err(format!("正文用的关系 {id} 不在关系部件里"));
    }
    let link_ok =
        |l: &walk::WLink, url: &Option<String>, anchor: &Option<String>, far: bool| -> bool {
            match (url, anchor) {
                (Some(u), _) => {
                    l.rid
                        .as_ref()
                        .and_then(|r| rels.get(r))
                        .is_some_and(|(ty, t, mode)| {
                            ty.ends_with("/hyperlink") && t == u.trim() && mode == "External"
                        })
                }
                (None, Some(a)) => {
                    l.anchor.as_deref().is_some_and(|x| super::same_name(x, a))
                        && (far || new.mark(a).is_some())
                }
                (None, None) => true,
            }
        };
    let new_para = |old: usize| -> std::result::Result<usize, String> {
        map.get(&old)
            .copied()
            .ok_or_else(|| format!("第 {old} 段改完找不到了"))
    };

    let mut found = Found::default();
    for (op, want) in wants {
        let at = format!("第 {} 处", op + 1);
        match want {
            Want::Caption { field } => {
                let p = *added_at
                    .get(op)
                    .ok_or_else(|| format!("{at}加的题注段找不到"))?;
                found.para.insert(*op, p);
                found.shown.insert(*op, new.paras[p - 1].shown.clone());
                if *field {
                    let Some(fi) = new
                        .fields
                        .iter()
                        .position(|f| f.para == p && !f.copy && f.word() == "SEQ")
                    else {
                        return Err(format!("{at}加的题注里没有 SEQ 域"));
                    };
                    let f = &new.fields[fi];
                    // 一批里的一步：编号最后才重算，那时再数
                    if doc.focus().is_none()
                        && let Some(name) = simple_seq(&f.code)
                    {
                        let seq_of = |g: &walk::WField| {
                            (g.word() == "SEQ")
                                .then(|| g.code.split_whitespace().nth(1))
                                .flatten()
                                .map(|s| s.trim_matches('"').to_lowercase())
                        };
                        let n = new.fields[..=fi]
                            .iter()
                            .filter(|g| !g.copy && seq_of(g).as_deref() == Some(name.as_str()))
                            .count();
                        if f.result.trim() != n.to_string() {
                            return Err(format!(
                                "{at}加的题注编号是「{}」，自己数是 {n}",
                                f.result.trim()
                            ));
                        }
                    }
                }
            }
            Want::DeleteCaption | Want::Nothing => {}
            Want::Bookmark { para, name, text } => {
                let p = new_para(*para)?;
                let Some(m) = new.mark(name) else {
                    return Err(format!("{at}加的书签「{name}」不在"));
                };
                if m.para != p || m.text != *text {
                    return Err(format!("{at}加的书签「{name}」的位置或包着的字不对"));
                }
                found.para.insert(*op, p);
            }
            Want::DeleteBookmark { name } => {
                let count = |w: &Walk| {
                    w.marks
                        .iter()
                        .filter(|m| !m.copy && m.name.eq_ignore_ascii_case(name))
                        .count()
                };
                if count(&new) + 1 != count(&old) {
                    return Err(format!("{at}的书签「{name}」没删掉"));
                }
            }
            Want::CrossRef {
                para,
                code,
                target,
                look,
            } => {
                let p = new_para(*para)?;
                let key = norm(code);
                let olds = old
                    .fields
                    .iter()
                    .filter(|f| f.para == *para && !f.copy && norm(&f.code) == key)
                    .count();
                let hits: Vec<&walk::WField> = new
                    .fields
                    .iter()
                    .filter(|f| f.para == p && !f.copy && norm(&f.code) == key)
                    .collect();
                if hits.len() <= olds {
                    return Err(format!("{at}的交叉引用（{}）不在第 {p} 段", code.trim()));
                }
                let f = hits[hits.len() - 1];
                let result = f.result.clone();
                if *look == Expect::Far {
                    found.para.insert(*op, p);
                    found.shown.insert(*op, result);
                    continue;
                }
                let Some(m) = new.mark(target) else {
                    return Err(format!("{at}的交叉引用指着的书签「{target}」不在"));
                };
                let ok = match look {
                    Expect::Formula(index, show) => {
                        formula_matches(&new_src, *index, *show, m)
                            && formula_shape(&old_src, *index) == formula_shape(&new_src, *index)
                            && hits.iter().all(|h| h.result == m.text)
                    }
                    Expect::MarkText => hits.iter().all(|h| h.result == m.text),
                    Expect::Direction => {
                        let above = m.para < f.para;
                        hits.iter().all(|h| {
                            matches!(
                                (h.result.as_str(), above),
                                ("上方" | "见上方" | "above", true)
                                    | ("下方" | "见下方" | "below", false)
                            )
                        })
                    }
                    Expect::Note(kind) => match note_number(&new_pkg, &tree, &m.name, *kind) {
                        Some(n) => hits.iter().all(|h| h.result.trim() == n),
                        None => true,
                    },
                    Expect::Free | Expect::Far => true,
                };
                if !ok {
                    return Err(format!(
                        "{at}的交叉引用显示「{result}」，和指着的东西对不上"
                    ));
                }
                found.para.insert(*op, p);
                found.shown.insert(*op, result);
            }
            Want::Link {
                para,
                text,
                url,
                anchor,
                far,
                tooltip,
            } => {
                let p = new_para(*para)?;
                let ok = new.links.iter().any(|l| {
                    !l.copy
                        && l.para == p
                        && l.text == *text
                        && link_ok(l, url, anchor, *far)
                        && l.tooltip == *tooltip
                });
                if !ok {
                    return Err(format!("{at}的超链接「{text}」读回来不对"));
                }
                found.para.insert(*op, p);
            }
            Want::EditLink {
                para,
                text,
                url,
                anchor,
                far,
            } => {
                let p = new_para(*para)?;
                let ok = new.links.iter().any(|l| {
                    !l.copy && l.para == p && l.text == *text && link_ok(l, url, anchor, *far)
                });
                if !ok {
                    return Err(format!("{at}改的超链接「{text}」读回来不对"));
                }
                found.para.insert(*op, p);
            }
            Want::DeleteLink { para, before, keep } => {
                let p = new_para(*para)?;
                let now = new.links.iter().filter(|l| !l.copy && l.para == p).count();
                if now + 1 != *before {
                    return Err(format!("{at}的超链接没去掉（第 {p} 段还有 {now} 个）"));
                }
                let _ = keep;
                found.para.insert(*op, p);
            }
        }
    }
    let _ = wp;
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seq_switches() {
        assert_eq!(simple_seq(" SEQ 图 \\* ARABIC ").as_deref(), Some("图"));
        assert_eq!(simple_seq(" SEQ Table \\s 1 "), None);
        assert_eq!(roman(14), "xiv");
    }
}
