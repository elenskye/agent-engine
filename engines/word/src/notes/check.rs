//! `word_note` 的独立核对（另一条路：roxmltree 直接读新文件，不经「读」、不经 `patch`）：
//!
//! - 说好的部件以外逐字节一样，新部件只有说好的那几个；
//! - 正文每段的字（引用标记和自定义标记的字不算）和改之前一字不差，段数一样；
//! - 正文里每个 id 的引用个数：加的正好 1 个、删的 0 个、别的和原来一样；
//! - 脚注部件里的条数正好增减说好的，没动的每条原文一字不差，新加的、改的读回来的字就是说好的，id 不重；
//! - 每个引用都有对应的脚注，每条脚注都被引用（原来就有的孤儿不算）；新部件有分隔线、关系和内容类型。

use std::collections::{BTreeMap, BTreeSet};

use roxmltree::{Document as Tree, Node};

use super::{NoteKind, OpKind};
use crate::document::Document;
use crate::package::{Package, relationships};
use crate::patch::{content_type, rels_path, resolve_target};
use crate::{NS_W, verify};

/// 说好的一处
pub(crate) struct Want {
    pub(crate) kind: NoteKind,
    pub(crate) id: String,
    pub(crate) what: OpKind,
    /// 加的、改的：读回来每段该是的字
    pub(crate) text: Option<Vec<String>>,
}

fn is(n: &Node, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name && n.tag_name().namespace() == Some(NS_W)
}

fn id_of<'a>(n: Node<'a, '_>) -> &'a str {
    n.attribute((NS_W, "id")).unwrap_or("")
}

fn custom(n: &Node) -> bool {
    matches!(
        n.attribute((NS_W, "customMarkFollows")),
        Some("1" | "true" | "on")
    )
}

/// 一段的字：删除修订里的不算；引用后面同一个 run 里的自定义标记不算
fn para_text(p: Node) -> String {
    let mut s = String::new();
    for d in p.descendants().filter(|d| d.is_element()) {
        let skip = d
            .ancestors()
            .skip(1)
            .take_while(|a| a.id() != p.id())
            .any(|a| is(&a, "del") || is(&a, "moveFrom"));
        if skip || d.tag_name().namespace() != Some(NS_W) {
            continue;
        }
        match d.tag_name().name() {
            "t" => {
                let marked = d.prev_siblings().any(|x| {
                    (is(&x, "footnoteReference") || is(&x, "endnoteReference")) && custom(&x)
                });
                if !marked {
                    s.push_str(d.text().unwrap_or(""));
                }
            }
            "tab" => s.push('\t'),
            "br" | "cr" => s.push('\n'),
            _ => {}
        }
    }
    s
}

fn body_paras<'a, 'i>(t: &'a Tree<'i>) -> Vec<Node<'a, 'i>> {
    t.descendants()
        .find(|n| is(n, "body"))
        .map(|b| b.descendants().filter(|n| is(n, "p")).collect())
        .unwrap_or_default()
}

/// 正文里每个 id 引用了几次
fn ref_counts(t: &Tree, kind: NoteKind) -> BTreeMap<String, usize> {
    let mut m = BTreeMap::new();
    if let Some(b) = t.descendants().find(|n| is(n, "body")) {
        for r in b.descendants().filter(|n| is(n, kind.reference())) {
            *m.entry(id_of(r).to_string()).or_default() += 1;
        }
    }
    m
}

/// 部件里的一条脚注：每段的字（标记不算字），第一段有没有标记
struct Note {
    src: String,
    paras: Vec<String>,
    marked: bool,
}

/// 部件里的脚注（不算分隔线）：id → 一条；另交 id 重了的
fn notes(xml: &str, kind: NoteKind) -> Result<(BTreeMap<String, Note>, Vec<String>), String> {
    let t = verify::parse(xml).map_err(|e| format!("{}部件解析不了：{e}", kind.name()))?;
    let mut out = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut dup = Vec::new();
    for n in t.root_element().children().filter(|n| is(n, kind.tag())) {
        let id = id_of(n).to_string();
        if !seen.insert(id.clone()) {
            dup.push(id.clone());
        }
        if n.attribute((NS_W, "type")).is_some_and(|ty| ty != "normal") {
            continue;
        }
        let ps: Vec<Node> = n.descendants().filter(|d| is(d, "p")).collect();
        let marked = ps
            .first()
            .is_some_and(|p| p.descendants().any(|d| is(&d, kind.mark())));
        out.insert(
            id,
            Note {
                src: xml[n.range()].to_string(),
                paras: ps.iter().map(|p| para_text(*p)).collect(),
                marked,
            },
        );
    }
    Ok((out, dup))
}

fn separators(xml: &str, kind: NoteKind) -> bool {
    let Ok(t) = verify::parse(xml) else {
        return false;
    };
    let has = |ty: &str, id: &str| {
        t.root_element().children().any(|n| {
            is(&n, kind.tag()) && n.attribute((NS_W, "type")) == Some(ty) && id_of(n) == id
        })
    };
    has("separator", "-1") && has("continuationSeparator", "0")
}

/// 核对写出的新文件；`parts` 是两种脚注的部件名，`allowed` 是可以变、可以新加的部件
pub(crate) fn verify(
    old: &Document,
    bytes: &[u8],
    parts: &BTreeMap<NoteKind, String>,
    wants: &[Want],
    allowed: &BTreeSet<String>,
) -> Result<(), String> {
    let op = old.package();
    let np = Package::read(bytes).map_err(|e| format!("新文件打不开：{e}"))?;
    // 部件
    for name in op.names() {
        match np.get(name) {
            None => return Err(format!("部件 {name} 不见了")),
            Some(b) if !allowed.contains(name) && op.get(name) != Some(b) => {
                return Err(format!("部件 {name} 不该变"));
            }
            _ => {}
        }
    }
    for name in np.names() {
        if op.get(name).is_none() && !allowed.contains(name) {
            return Err(format!("多了部件 {name}"));
        }
    }

    // 正文：段数、每段的字
    let main = old.main_part();
    let (a_src, b_src) = (
        op.get_str(main).map_err(|e| e.to_string())?,
        np.get_str(main).map_err(|e| e.to_string())?,
    );
    let a = verify::parse(&a_src).map_err(|e| format!("原文件正文解析不了：{e}"))?;
    let b = verify::parse(&b_src).map_err(|e| format!("新文件正文解析不了：{e}"))?;
    let (aps, bps) = (body_paras(&a), body_paras(&b));
    if aps.len() != bps.len() {
        return Err(format!("正文原来 {} 段，现在 {} 段", aps.len(), bps.len()));
    }
    for (k, (x, y)) in aps.iter().zip(&bps).enumerate() {
        let (tx, ty) = (para_text(*x), para_text(*y));
        if tx != ty {
            return Err(format!(
                "正文第 {} 段的字变了：「{}」→「{}」",
                k + 1,
                crate::outline::snippet(&tx, 30),
                crate::outline::snippet(&ty, 30)
            ));
        }
    }

    for kind in NoteKind::BOTH {
        let name = kind.name();
        let ours: Vec<&Want> = wants.iter().filter(|w| w.kind == kind).collect();
        let ids = |what: OpKind| -> BTreeSet<&str> {
            ours.iter()
                .filter(|w| w.what == what)
                .map(|w| w.id.as_str())
                .collect()
        };
        let (added, edited, deleted) = (ids(OpKind::Add), ids(OpKind::Edit), ids(OpKind::Delete));

        // 引用
        let (ra, rb) = (ref_counts(&a, kind), ref_counts(&b, kind));
        let mut expect = ra.clone();
        for d in &deleted {
            expect.remove(*d);
        }
        for id in &added {
            if expect.insert(id.to_string(), 1).is_some() {
                return Err(format!("新{name}的 id {id} 和原有的重了"));
            }
        }
        if expect != rb {
            return Err(format!(
                "正文里{name}的引用不对：该是 {expect:?}，读回来 {rb:?}"
            ));
        }

        // 部件
        let part = &parts[&kind];
        let a_xml = op.get_str(part).ok();
        let b_xml = np.get_str(part).ok();
        let (na, _) = match &a_xml {
            Some(x) => notes(x, kind)?,
            None => (BTreeMap::new(), Vec::new()),
        };
        let (nb, dup) = match &b_xml {
            Some(x) => notes(x, kind)?,
            None if ours.is_empty() => (BTreeMap::new(), Vec::new()),
            None => return Err(format!("{name}部件不见了")),
        };
        if !dup.is_empty() {
            return Err(format!("{name}部件里 id 重了：{dup:?}"));
        }
        if a_xml.is_none()
            && let Some(x) = &b_xml
        {
            if !separators(x, kind) {
                return Err(format!("新建的{name}部件没有分隔线（id -1、0）"));
            }
            let rel = relationships(&np, &rels_path(main)).into_iter().any(|r| {
                r.1.ends_with(&format!("/{}", kind.plural())) && resolve_target(main, &r.2) == *part
            });
            if !rel {
                return Err(format!("正文没有指向新{name}部件的关系"));
            }
            if content_type(&np, part).as_deref() != Some(kind.content_type().as_str()) {
                return Err(format!("新{name}部件的内容类型不对"));
            }
        }
        let want_count =
            na.len() + added.len() - deleted.iter().filter(|d| na.contains_key(**d)).count();
        if nb.len() != want_count {
            return Err(format!(
                "{name}应该 {want_count} 条，读回来 {} 条",
                nb.len()
            ));
        }
        for (id, n) in &na {
            let id = id.as_str();
            if deleted.contains(id) {
                if nb.contains_key(id) {
                    return Err(format!("删的{name}（id {id}）还在"));
                }
                continue;
            }
            let Some(m) = nb.get(id) else {
                return Err(format!("{name}（id {id}）不见了"));
            };
            if !edited.contains(id) && m.src != n.src {
                return Err(format!("没动的{name}（id {id}）变了"));
            }
        }
        for w in &ours {
            let Some(text) = &w.text else { continue };
            let Some(m) = nb.get(&w.id) else {
                return Err(format!("{name}（id {}）没写进去", w.id));
            };
            if &m.paras != text {
                return Err(format!(
                    "{name}（id {}）读回来是「{}」，该是「{}」",
                    w.id,
                    m.paras.join("⏎"),
                    text.join("⏎")
                ));
            }
            if w.what == OpKind::Add && !m.marked {
                return Err(format!("新{name}（id {}）第一段开头没有标记", w.id));
            }
            if w.what == OpKind::Edit && na.get(&w.id).is_some_and(|o| o.marked) && !m.marked {
                return Err(format!("改的{name}（id {}）丢了开头的标记", w.id));
            }
        }

        // 孤儿：引用了没有的、有了没引用的；原来就有的不算
        let orphans = |refs: &BTreeMap<String, usize>, notes: &BTreeMap<String, Note>| {
            let mut o: BTreeSet<String> = refs
                .keys()
                .filter(|id| !notes.contains_key(*id))
                .map(|id| format!("引用 {id}"))
                .collect();
            o.extend(
                notes
                    .keys()
                    .filter(|id| !refs.contains_key(*id))
                    .map(|id| format!("{name} {id}")),
            );
            o
        };
        let (oa, ob) = (orphans(&ra, &na), orphans(&rb, &nb));
        if let Some(x) = ob.difference(&oa).next() {
            return Err(format!("{x} 对不上（引用和{name}要一一对应）"));
        }
    }
    Ok(())
}
