//! 搬完以后的独立核对（roxmltree，和搬的那条 quick-xml 的路分开写）：没动的部件逐字节一样、没多没少；
//! 动过的部件解析得了，除了说好的目录段，每段去掉域结果以后的字一字不差，域代码一个不少，顶层域的结果
//! 只在说好的几处变、变成说好的字；书签一个没少，多的只是说好加的；补的样式只加在 styles.xml 末尾。

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use roxmltree::{Document as Tree, Node, NodeId};

use crate::NS_W;

/// 一个部件里说好的改动（顶层域按先后从 0 数，和搬的那边一样）
#[derive(Clone, Debug, Default)]
pub(crate) struct PartExpect {
    /// 整段换掉的跨段域（目录）
    pub blocks: Vec<usize>,
    /// 换了结果的域和新结果的字
    pub results: Vec<(usize, String)>,
    /// 加的书签
    pub bookmarks: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Expect {
    /// 动过的部件（样式部件另算）
    pub changed: BTreeSet<String>,
    pub parts: BTreeMap<String, PartExpect>,
    /// 补样式：(部件, 插在第几个字节, 插了多长)
    pub styles: Option<(String, usize, usize)>,
}

/// 核对；不过交回哪里不对
pub(crate) fn verify(old: &[u8], new: &[u8], ex: &Expect) -> Result<(), String> {
    let a = crate::verify::pkg::read(old).map_err(|e| format!("原件读不出来：{e}"))?;
    let b = crate::verify::pkg::read(new).map_err(|e| format!("新文件读不出来：{e}"))?;
    let names_a: BTreeSet<&str> = a.names().into_iter().collect();
    let names_b: BTreeSet<&str> = b.names().into_iter().collect();
    if names_a != names_b {
        return Err("部件多了或少了".into());
    }
    for name in &names_a {
        let (x, y) = (
            a.get(name).unwrap_or_default(),
            b.get(name).unwrap_or_default(),
        );
        let styles = ex.styles.as_ref().filter(|s| s.0 == *name);
        if let Some((_, at, len)) = styles {
            if y.len() != x.len() + len || y[..*at] != x[..*at] || y[at + len..] != x[*at..] {
                return Err(format!("{name}：除了补的样式还有别的变化"));
            }
            let added = std::str::from_utf8(&y[*at..at + len]).map_err(|_| "补的样式不是 UTF-8")?;
            let text = std::str::from_utf8(x).map_err(|_| "styles.xml 不是 UTF-8")?;
            let doc = Tree::parse(text).map_err(|e| format!("{name} 解析不了：{e}"))?;
            let decls = decls(&doc);
            let wrapped = format!("<x{decls}>{added}</x>");
            let t = Tree::parse(&wrapped).map_err(|e| format!("补的样式解析不了：{e}"))?;
            if t.root_element()
                .children()
                .any(|n| !n.is_element() || !n.has_tag_name((NS_W, "style")))
            {
                return Err("补的不全是样式".into());
            }
            continue;
        }
        if !ex.changed.contains(*name) {
            if x != y {
                return Err(format!("{name}：没说要动，却变了"));
            }
            continue;
        }
        let xs = std::str::from_utf8(x).map_err(|_| format!("{name} 不是 UTF-8"))?;
        let ys = std::str::from_utf8(y).map_err(|_| format!("{name} 不是 UTF-8"))?;
        let tx = Tree::parse(xs).map_err(|e| format!("原件的 {name} 解析不了：{e}"))?;
        let ty = Tree::parse(ys).map_err(|e| format!("新的 {name} 解析不了：{e}"))?;
        let pe = ex.parts.get(*name).cloned().unwrap_or_default();
        part(name, &model(&tx), &model(&ty), &pe)?;
    }
    Ok(())
}

fn decls(doc: &Tree) -> String {
    doc.root_element()
        .namespaces()
        .map(|ns| match ns.name() {
            Some(p) => format!(" xmlns:{p}=\"{}\"", crate::xml::escape_attr(ns.uri())),
            None => format!(" xmlns=\"{}\"", crate::xml::escape_attr(ns.uri())),
        })
        .collect()
}

#[derive(Default, Debug)]
struct Top {
    code: String,
    shown: String,
    first: Option<usize>,
    last: Option<usize>,
}

#[derive(Default, Debug)]
struct Model {
    keys: Vec<String>,
    /// 每段（连同套在里面的文本框的段）最后一段的下标
    ends: Vec<usize>,
    /// 每个域（含套着的）：(代码, 开头在第几段, 属于第几个顶层域)
    codes: Vec<(String, Option<usize>, usize)>,
    tops: Vec<Top>,
    bookmarks: Vec<(String, Option<usize>)>,
}

fn w<'a>(n: &Node<'a, '_>, name: &str) -> bool {
    n.is_element() && n.has_tag_name((NS_W, name))
}

struct Open {
    /// codes 里的下标
    code: usize,
    top: usize,
    result: bool,
}

fn model(t: &Tree) -> Model {
    let mut m = Model::default();
    let mut para_of: HashMap<NodeId, usize> = HashMap::new();
    for (i, p) in t.descendants().filter(|n| w(n, "p")).enumerate() {
        para_of.insert(p.id(), i);
    }
    m.keys = vec![String::new(); para_of.len()];
    m.ends = (0..para_of.len()).collect();
    for p in t.descendants().filter(|n| w(n, "p")) {
        let i = para_of[&p.id()];
        if let Some(last) = p
            .descendants()
            .filter(|n| w(n, "p"))
            .filter_map(|n| para_of.get(&n.id()))
            .max()
        {
            m.ends[i] = *last;
        }
    }
    let para = |n: &Node| {
        n.ancestors()
            .find(|a| w(a, "p"))
            .and_then(|p| para_of.get(&p.id()).copied())
    };
    let mut stack: Vec<Open> = Vec::new();
    // fldSimple：节点 → (codes 下标, 顶层下标)
    let mut simple: HashMap<NodeId, (usize, usize)> = HashMap::new();
    for n in t.descendants() {
        if !n.is_element() {
            continue;
        }
        let in_simple = n
            .ancestors()
            .skip(1)
            .filter(|a| w(a, "fldSimple"))
            .last()
            .and_then(|a| simple.get(&a.id()).copied());
        let open_top =
            |stack: &[Open]| -> Option<(usize, bool)> { stack.first().map(|o| (o.top, o.result)) };
        if w(&n, "fldChar") {
            match n.attribute((NS_W, "fldCharType")).unwrap_or("") {
                "begin" => {
                    let p = para(&n);
                    let top = match (stack.first(), in_simple) {
                        (Some(o), _) => o.top,
                        (None, Some((_, t))) => t,
                        (None, None) => {
                            m.tops.push(Top {
                                first: p,
                                last: p,
                                ..Top::default()
                            });
                            m.tops.len() - 1
                        }
                    };
                    m.codes.push((String::new(), p, top));
                    stack.push(Open {
                        code: m.codes.len() - 1,
                        top,
                        result: false,
                    });
                }
                "separate" => {
                    if let Some(o) = stack.last_mut() {
                        o.result = true;
                    }
                }
                "end" => {
                    if let Some(o) = stack.pop()
                        && stack.is_empty()
                        && in_simple.is_none()
                    {
                        m.tops[o.top].last = para(&n);
                    }
                }
                _ => {}
            }
            continue;
        }
        if w(&n, "fldSimple") {
            let p = para(&n);
            let top = match (stack.first(), in_simple) {
                (Some(o), _) => o.top,
                (None, Some((_, t))) => t,
                (None, None) => {
                    m.tops.push(Top {
                        first: p,
                        last: p,
                        ..Top::default()
                    });
                    m.tops.len() - 1
                }
            };
            m.codes.push((
                n.attribute((NS_W, "instr")).unwrap_or("").to_string(),
                p,
                top,
            ));
            simple.insert(n.id(), (m.codes.len() - 1, top));
            continue;
        }
        if w(&n, "bookmarkStart") {
            m.bookmarks.push((
                n.attribute((NS_W, "name")).unwrap_or("").to_string(),
                para(&n),
            ));
            continue;
        }
        if w(&n, "instrText") || crate::math::instruction(n) {
            if let Some(o) = stack.last()
                && !o.result
            {
                let s: String = n.children().filter_map(|c| c.text()).collect();
                m.codes[o.code].0.push_str(&s);
            }
            continue;
        }
        let piece = if w(&n, "t") || n.has_tag_name((crate::NS_M, "t")) {
            n.children().filter_map(|c| c.text()).collect::<String>()
        } else if (w(&n, "tab") || w(&n, "br") || w(&n, "cr"))
            && n.parent().is_some_and(|p| w(&p, "r"))
        {
            if w(&n, "tab") { "\t" } else { "\n" }.to_string()
        } else {
            continue;
        };
        if w(&n, "t") && !n.parent().is_some_and(|p| w(&p, "r")) {
            continue;
        }
        let in_result = stack.iter().any(|o| o.result) || in_simple.is_some();
        if in_result {
            // 顶层域在结果那一截里才算它显示的字
            let top = match (open_top(&stack), in_simple) {
                (Some((t, true)), _) => Some(t),
                (Some((_, false)), _) => None,
                (None, Some((_, t))) => Some(t),
                (None, None) => None,
            };
            if let Some(t) = top {
                m.tops[t].shown.push_str(&piece);
            }
        } else if let Some(p) = para(&n) {
            m.keys[p].push_str(&piece);
        }
    }
    for c in &mut m.codes {
        c.0 = super::scan::norm(&c.0);
    }
    for t in &mut m.tops {
        t.code = String::new();
    }
    let mut seen = HashSet::new();
    for (code, _, top) in &m.codes {
        if seen.insert(*top) {
            m.tops[*top].code = code.clone();
        }
    }
    m
}

fn part(name: &str, a: &Model, b: &Model, pe: &PartExpect) -> Result<(), String> {
    if a.tops.len() < pe.blocks.len() {
        return Err(format!("{name}：目录对不上"));
    }
    // 两边的顶层域按先后对上；目录占的段（含段里别的顶层域）两边各自跳过
    let inside = |p: Option<usize>, bs: &[(usize, usize)]| {
        p.is_some_and(|p| bs.iter().any(|&(x, y)| x <= p && p <= y))
    };
    let mut blocks_a: Vec<(usize, usize)> = Vec::new();
    let mut blocks_b: Vec<(usize, usize)> = Vec::new();
    let mut matched: Vec<(usize, usize)> = Vec::new();
    let mut j = 0;
    for (i, t) in a.tops.iter().enumerate() {
        if inside(t.first, &blocks_a) {
            continue;
        }
        while j < b.tops.len() && inside(b.tops[j].first, &blocks_b) {
            j += 1;
        }
        let Some(u) = b.tops.get(j) else {
            return Err(format!("{name}：新文件里少了域「{}」", t.code));
        };
        if u.code != t.code {
            return Err(format!("{name}：域「{}」变成了「{}」", t.code, u.code));
        }
        if pe.blocks.contains(&i) {
            let span = |t: &Top| Some((t.first?, t.last?));
            let (Some(x), Some(y)) = (span(t), span(u)) else {
                return Err(format!("{name}：目录「{}」的段找不到", t.code));
            };
            // 目录最后一段里套着的段（文本框）也算目录的
            blocks_a.push((x.0, a.ends.get(x.1).copied().unwrap_or(x.1)));
            blocks_b.push((y.0, b.ends.get(y.1).copied().unwrap_or(y.1)));
        } else {
            matched.push((i, j));
        }
        j += 1;
    }
    while j < b.tops.len() && inside(b.tops[j].first, &blocks_b) {
        j += 1;
    }
    if j != b.tops.len() {
        return Err(format!("{name}：新文件里多了域"));
    }
    // 目录以外的段一字不差（去掉域结果）
    let ka: Vec<&String> = (0..a.keys.len())
        .filter(|&p| !inside(Some(p), &blocks_a))
        .map(|p| &a.keys[p])
        .collect();
    let kb: Vec<&String> = (0..b.keys.len())
        .filter(|&p| !inside(Some(p), &blocks_b))
        .map(|p| &b.keys[p])
        .collect();
    if ka.len() != kb.len() {
        return Err(format!(
            "{name}：目录以外的段数变了（{} → {}）",
            ka.len(),
            kb.len()
        ));
    }
    if let Some(k) = (0..ka.len()).find(|&k| ka[k] != kb[k]) {
        return Err(format!("{name}：目录以外第 {} 段的字变了", k + 1));
    }
    // 域代码一个不少（目录里的除外）
    let codes = |m: &Model, bs: &[(usize, usize)]| -> Vec<String> {
        m.codes
            .iter()
            .filter(|c| !inside(c.1, bs))
            .map(|c| c.0.clone())
            .collect()
    };
    if codes(a, &blocks_a) != codes(b, &blocks_b) {
        return Err(format!("{name}：域代码变了"));
    }
    // 结果只在说好的几处变
    let want: HashMap<usize, &String> = pe.results.iter().map(|(k, s)| (*k, s)).collect();
    for (i, j) in matched {
        let (x, y) = (&a.tops[i].shown, &b.tops[j].shown);
        match want.get(&i) {
            Some(s) if *s != y => {
                return Err(format!(
                    "{name}：域「{}」的结果是「{y}」，说好是「{s}」",
                    a.tops[i].code
                ));
            }
            None if x != y => {
                return Err(format!(
                    "{name}：域「{}」的结果没说要变，却变了",
                    a.tops[i].code
                ));
            }
            _ => {}
        }
    }
    // 书签：一个没少，多的只有说好加的
    let names = |m: &Model| -> BTreeSet<String> {
        m.bookmarks.iter().map(|(n, _)| n.to_lowercase()).collect()
    };
    let (na, nb) = (names(a), names(b));
    if let Some(gone) = na.difference(&nb).next() {
        return Err(format!("{name}：书签「{gone}」没了"));
    }
    let extra: BTreeSet<String> = nb.difference(&na).cloned().collect();
    let planned: BTreeSet<String> = pe.bookmarks.iter().map(|s| s.to_lowercase()).collect();
    if extra != planned {
        return Err(format!("{name}：多出来的书签和说好的不一样"));
    }
    Ok(())
}
