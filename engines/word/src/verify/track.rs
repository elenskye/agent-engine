//! 写成修订的独立核对（设计稿 §5「写成修订」）：只用 roxmltree 读新旧部件，不调写入的代码。
//!
//! - **两种看法**：「全部接受」`w:ins`、`w:moveTo` 里的字算，`w:del`、`w:moveFrom` 里的不算，段落标记标删除的段并进
//!   下一段（属性用下一段的）；「全部拒绝」反过来，`w:delText` 算字，段落标记标插入的段并进下一段（属性用下一段
//!   的），`w:rPrChange`、`w:pPrChange` 用旧属性。`w:del` 里只能有 `w:delText`，外面不能有。
//! - **改了的段**：「全部接受」每个字和粗斜下划线是要改成的；「全部拒绝」的字、粗斜下划线、段落属性（不算段落标记
//!   的格式、分节、`pPrChange`）和原来那一段一样；加段、删段标在段落标记上，标得对才并得回去。
//! - **没改的**：部件里改了的段以外逐字节一样（别的段也一样）；域代码、公式、书签、各种 id、元素个数照旧，修订元素
//!   只多出说好的那几个；新写的修订 `w:id` 全文不重，作者、时间是给的。

use std::collections::{BTreeMap, BTreeSet};

use roxmltree::Node;

use crate::dom::{child, is};
use crate::edit::{Revisions, Track};
use crate::package::Package;
use crate::patch::Flags;
use crate::verify;
use crate::{NS_M, NS_W};

/// 一组段在部件里是哪些
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    /// 正文（`w:body` 下所有的段，表格里的也算）
    Body,
    /// 某一条脚注、尾注
    Note { endnote: bool, id: String },
    /// 整个部件（页眉页脚）
    Part,
}

/// 说好的一段
#[derive(Clone, Debug)]
pub(crate) struct Want {
    pub(crate) scope: Scope,
    /// 这一组里的第几段（从 0 起，改之前的）
    pub(crate) index: usize,
    /// 整段删（段落标记标删除）
    pub(crate) deleted: bool,
    /// 「全部接受」这一段的字和格式
    pub(crate) chars: Vec<(char, Flags)>,
    /// 后面加的段：「全部接受」每段的字和格式
    pub(crate) added: Vec<Vec<(char, Flags)>>,
    /// 段落属性可以变（正文；格子、脚注、页眉页脚不行）
    pub(crate) props: bool,
    /// 「全部接受」这一段的行内公式：（前面有几个字，LaTeX 的记号）
    pub(crate) math: Vec<(usize, Vec<String>)>,
}

/// 一个改了的部件
#[derive(Clone, Debug)]
pub(crate) struct PartWant {
    pub(crate) part: String,
    pub(crate) wants: Vec<Want>,
}

fn flags(rpr: Option<Node>) -> Flags {
    let on = |n: Node| {
        !matches!(
            n.attribute((NS_W, "val")),
            Some("0" | "false" | "off" | "none")
        )
    };
    let mut f = Flags::default();
    if let Some(rpr) = rpr {
        f.b = child(rpr, "b").is_some_and(on);
        f.i = child(rpr, "i").is_some_and(on);
        f.u = child(rpr, "u").is_some_and(on);
    }
    f
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum View {
    Accept,
    Reject,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    Normal,
    Inserted,
    Deleted,
}

/// 一段在一种看法下的字：（字，格式，是不是 `w:t` / `w:delText` 里的字）
type Chars = Vec<(char, Flags, bool)>;

/// 在哪一层修订里
#[derive(Clone, Copy, Default)]
struct In {
    del: bool,
    ins: bool,
}

/// 一段的公式：（前面有几个字，LaTeX 的记号）
type Maths = Vec<(usize, Vec<String>)>;

/// 一段的字（取字的规矩照「读」：制表符、换行、不断行连字符算，图、文本框、公式不算；公式另记在 `math`）
fn chars(
    n: Node,
    view: View,
    f: Flags,
    at: In,
    out: &mut Chars,
    math: &mut Maths,
) -> Result<(), String> {
    let shown = match view {
        View::Accept => !at.del,
        View::Reject => !at.ins,
    };
    for c in n.children().filter(|c| c.is_element()) {
        let name = c.tag_name().name();
        let ns = c.tag_name().namespace();
        if ns == Some(NS_W) {
            match name {
                "t" | "delText" => {
                    if at.del != (name == "delText") {
                        return Err(if at.del {
                            "删除的修订里有 w:t（应该是 w:delText）".into()
                        } else {
                            "删除的修订以外有 w:delText".into()
                        });
                    }
                    if shown {
                        out.extend(c.text().unwrap_or("").chars().map(|ch| (ch, f, true)));
                    }
                }
                "tab" | "br" | "cr" | "noBreakHyphen" => {
                    if shown {
                        let ch = match name {
                            "tab" => '\t',
                            "noBreakHyphen" => '-',
                            _ => '\n',
                        };
                        out.push((ch, f, false));
                    }
                }
                "del" | "moveFrom" => chars(c, view, f, In { del: true, ..at }, out, math)?,
                "ins" | "moveTo" => chars(c, view, f, In { ins: true, ..at }, out, math)?,
                "pPr" | "rPr" | "drawing" | "pict" | "object" | "txbxContent" => {}
                "r" => {
                    let rpr = child(c, "rPr");
                    let change = rpr.and_then(|r| child(r, "rPrChange"));
                    let rf = match (view, change) {
                        (View::Reject, Some(ch)) => flags(child(ch, "rPr")),
                        _ => flags(rpr),
                    };
                    chars(c, view, rf, at, out, math)?;
                }
                _ => chars(c, view, f, at, out, math)?,
            }
        } else if ns == Some(NS_M) {
            let list: Vec<Node> = match name {
                "oMath" => vec![c],
                "oMathPara" => c
                    .children()
                    .filter(|x| x.tag_name().name() == "oMath")
                    .collect(),
                _ => Vec::new(),
            };
            if shown {
                for m in list {
                    let latex = crate::math::latex_of(m).0;
                    math.push((out.len(), crate::math::tokens(&latex)));
                }
            }
        } else if name != "AlternateContent" {
            chars(c, view, f, at, out, math)?;
        }
    }
    Ok(())
}

fn walk(p: Node, view: View) -> Result<(Chars, Maths), String> {
    let (mut out, mut math) = (Vec::new(), Vec::new());
    chars(
        p,
        view,
        Flags::default(),
        In::default(),
        &mut out,
        &mut math,
    )?;
    Ok((out, math))
}

/// 一段的公式（全部接受或全部拒绝以后）：（前面有几个字，LaTeX 的记号）。直接改的核对也用
pub(crate) fn formulas(p: Node, accept: bool) -> Result<Maths, String> {
    Ok(walk(p, if accept { View::Accept } else { View::Reject })?.1)
}

/// 段落标记：插入、删除，还是没标
fn mark(p: Node) -> Result<Mark, String> {
    let Some(rpr) = child(p, "pPr").and_then(|pp| child(pp, "rPr")) else {
        return Ok(Mark::Normal);
    };
    match (child(rpr, "ins").is_some(), child(rpr, "del").is_some()) {
        (false, false) => Ok(Mark::Normal),
        (true, false) => Ok(Mark::Inserted),
        (false, true) => Ok(Mark::Deleted),
        (true, true) => Err("段落标记同时标了插入和删除".into()),
    }
}

/// 段落属性（不算段落标记的格式、分节、`pPrChange`），排好序比；「全部拒绝」时有 `pPrChange` 用它里面的旧属性
fn props(src: &str, p: Node, view: View) -> Vec<String> {
    let Some(ppr) = child(p, "pPr") else {
        return Vec::new();
    };
    let from = match (view, child(ppr, "pPrChange").and_then(|c| child(c, "pPr"))) {
        (View::Reject, Some(old)) => old,
        _ => ppr,
    };
    let mut out: Vec<String> = from
        .children()
        .filter(|c| c.is_element() && !["rPr", "sectPr", "pPrChange"].iter().any(|n| is(c, n)))
        .map(|c| src[c.range()].to_string())
        .collect();
    out.sort();
    out
}

/// 一组里的段
pub(crate) fn scope_paras<'a, 'i>(
    tree: &'a roxmltree::Document<'i>,
    scope: &Scope,
) -> Vec<Node<'a, 'i>> {
    let root = match scope {
        Scope::Body => tree.descendants().find(|n| is(n, "body")),
        Scope::Note { endnote, id } => {
            let tag = if *endnote { "endnote" } else { "footnote" };
            tree.descendants()
                .find(|n| is(n, tag) && n.attribute((NS_W, "id")) == Some(id.as_str()))
        }
        Scope::Part => Some(tree.root()),
    };
    root.map(|r| r.descendants().filter(|n| is(n, "p")).collect())
        .unwrap_or_default()
}

/// 两串字一样：字一样，`w:t` 里的字格式也一样
fn same(got: &Chars, want: &[(char, Flags)], what: &str) -> Result<(), String> {
    let text: String = got.iter().map(|x| x.0).collect();
    let want_text: String = want.iter().map(|x| x.0).collect();
    if text != want_text {
        return Err(format!(
            "{what}：应该是「{}」，读出来是「{}」",
            crate::outline::snippet(&want_text, 40),
            crate::outline::snippet(&text, 40)
        ));
    }
    for (k, (g, w)) in got.iter().zip(want).enumerate() {
        if g.2 && g.1 != w.1 {
            return Err(format!(
                "{what}：第 {} 个字「{}」的粗斜下划线不对",
                k + 1,
                g.0
            ));
        }
    }
    Ok(())
}

/// 修订元素（带 `w:id` 的）
pub(crate) fn is_revision(n: &Node) -> bool {
    if !n.is_element() || n.tag_name().namespace() != Some(NS_W) {
        return false;
    }
    let name = n.tag_name().name();
    matches!(
        name,
        "ins"
            | "del"
            | "moveFrom"
            | "moveTo"
            | "moveFromRangeStart"
            | "moveFromRangeEnd"
            | "moveToRangeStart"
            | "moveToRangeEnd"
            | "cellIns"
            | "cellDel"
            | "cellMerge"
            | "numberingChange"
    ) || name.ends_with("Change")
}

/// 包里各 XML 部件的修订元素的 `w:id` 各用了几次
fn revision_ids(pkg: &Package) -> BTreeMap<String, usize> {
    let mut out: BTreeMap<String, usize> = BTreeMap::new();
    for name in pkg.names() {
        if !name.ends_with(".xml") {
            continue;
        }
        let Ok(xml) = pkg.get_str(name) else { continue };
        let Ok(tree) = verify::parse(&xml) else {
            continue;
        };
        for n in tree.descendants().filter(is_revision) {
            if let Some(id) = n.attribute((NS_W, "id")) {
                *out.entry(id.trim().to_string()).or_default() += 1;
            }
        }
    }
    out
}

/// 核对写成修订的新包（见文件开头）。`old`、`new` 是改前改后的包，`parts` 是改了的部件和说好的段
pub(crate) fn check(
    old: &Package,
    new: &Package,
    parts: &[PartWant],
    revs: &Revisions,
    track: &Track,
) -> Result<(), String> {
    // 别的部件逐字节一样，不多不少
    for e in &old.entries {
        let changed = parts.iter().any(|p| p.part == e.name);
        match new.get(&e.name) {
            None => return Err(format!("部件 {} 不见了", e.name)),
            Some(b) if !changed && b != e.data.as_slice() => {
                return Err(format!("部件 {} 不该变", e.name));
            }
            _ => {}
        }
    }
    if new.entries.len() != old.entries.len() {
        return Err("部件多了".into());
    }

    let (mut ins_marks, mut del_marks) = (0i64, 0i64);
    let (mut new_ins, mut new_del) = (0i64, 0i64);
    for pw in parts {
        let a_src = old.get_str(&pw.part).map_err(|e| e.to_string())?;
        let b_src = new.get_str(&pw.part).map_err(|e| e.to_string())?;
        let a_tree =
            verify::parse(&a_src).map_err(|e| format!("{} 原来就解析不了：{e}", pw.part))?;
        let b_tree = verify::parse(&b_src).map_err(|e| format!("{} 解析不了：{e}", pw.part))?;

        // 一组一组地对：改了的段照说好的，挖掉它们以后部件逐字节一样
        let mut scopes: Vec<&Scope> = Vec::new();
        for w in &pw.wants {
            if !scopes.contains(&&w.scope) {
                scopes.push(&w.scope);
            }
        }
        let mut a_cut: Vec<(usize, usize)> = Vec::new();
        let mut b_cut: Vec<(usize, usize)> = Vec::new();
        for scope in scopes {
            let a_ps = scope_paras(&a_tree, scope);
            let b_ps = scope_paras(&b_tree, scope);
            let mut wants: Vec<&Want> = pw.wants.iter().filter(|w| &w.scope == scope).collect();
            wants.sort_by_key(|w| w.index);
            let extra: usize = wants.iter().map(|w| w.added.len()).sum();
            if b_ps.len() != a_ps.len() + extra {
                return Err(format!(
                    "{}：应该 {} 段，读出来 {} 段",
                    pw.part,
                    a_ps.len() + extra,
                    b_ps.len()
                ));
            }
            let mut shift = 0;
            // 锚着文本框的段改了：框里的段套在它里面，没说要改的一字节不差
            let edited: Vec<usize> = wants.iter().map(|w| w.index).collect();
            for w in wants {
                let what = format!("{} 第 {} 段", pw.part, w.index + 1);
                let a = *a_ps.get(w.index).ok_or_else(|| format!("{what}找不到"))?;
                let j = w.index + shift;
                let group = &b_ps[j..=j + w.added.len()];
                shift += w.added.len();
                a_cut.push((a.range().start, a.range().end));
                b_cut.push((group[0].range().start, group[group.len() - 1].range().end));
                check_group(&a_src, a, &b_src, group, w, &what)?;
                let inner = a.descendants().skip(1).filter(|n| is(n, "p")).count();
                for i in w.index + 1..=w.index + inner {
                    let holds = |k: &usize| *k >= i && a_ps[*k].ancestors().any(|x| x == a_ps[i]);
                    if edited.iter().any(holds) {
                        continue;
                    }
                    let same = b_ps
                        .get(i + shift)
                        .is_some_and(|n| b_src[n.range()] == a_src[a_ps[i].range()]);
                    if !same {
                        return Err(format!("{} 第 {} 段：不该变", pw.part, i + 1));
                    }
                }
                for p in group {
                    match mark(*p)? {
                        Mark::Inserted => ins_marks += 1,
                        Mark::Deleted => del_marks += 1,
                        Mark::Normal => {}
                    }
                }
            }
        }
        let cut = |src: &str, mut list: Vec<(usize, usize)>| {
            list.sort();
            let mut out = String::new();
            let mut at = 0;
            for (s, e) in list {
                // 套在前一段里面的
                if e <= at {
                    continue;
                }
                out.push_str(&src[at..s]);
                out.push('\u{0}');
                at = e;
            }
            out.push_str(&src[at..]);
            out
        };
        if cut(&a_src, a_cut) != cut(&b_src, b_cut) {
            return Err(format!("{}：改了的段以外的地方变了", pw.part));
        }

        // 域代码、公式、书签、id、元素个数（修订元素只多出说好的）
        let a = verify::story_of(&a_src).map_err(|e| e.to_string())?;
        let b = verify::story_of(&b_src).map_err(|e| e.to_string())?;
        if a.field_codes != b.field_codes {
            return Err(format!("{}：域代码变了", pw.part));
        }
        if a.math != b.math {
            return Err(format!("{}：公式变了", pw.part));
        }
        let keys: BTreeSet<&String> = a.ids.keys().chain(b.ids.keys()).collect();
        for k in keys {
            if k != "列表" && a.ids.get(k) != b.ids.get(k) {
                return Err(format!("{}：{k}变了", pw.part));
            }
        }
        let keys: BTreeSet<&String> = a.counts.keys().chain(b.counts.keys()).collect();
        for k in keys {
            let (x, y) = (
                *a.counts.get(k).unwrap_or(&0) as i64,
                *b.counts.get(k).unwrap_or(&0) as i64,
            );
            match k.as_str() {
                "修订：插入" => new_ins += y - x,
                "修订：删除" => new_del += y - x,
                "段落" | "列表编号" => {}
                _ if x != y => {
                    return Err(format!("{}：{k}应该 {x} 个，读出来 {y} 个", pw.part));
                }
                _ => {}
            }
        }
    }
    if ins_marks != revs.paras_added as i64 || del_marks != revs.paras_deleted as i64 {
        return Err("段落标记上的修订和说好的加段、删段对不上".into());
    }
    if new_ins != (revs.inserted + revs.paras_added) as i64
        || new_del != (revs.deleted + revs.paras_deleted) as i64
    {
        return Err(format!(
            "修订元素的个数不对：插入多了 {new_ins} 个、删除多了 {new_del} 个，说好的是 {} 和 {}",
            revs.inserted + revs.paras_added,
            revs.deleted + revs.paras_deleted
        ));
    }

    // 新的修订 id 全文不重；新的修订作者、时间是给的
    let (a_ids, b_ids) = (revision_ids(old), revision_ids(new));
    let mut fresh: BTreeSet<String> = BTreeSet::new();
    for (id, n) in &b_ids {
        let was = a_ids.get(id).copied().unwrap_or(0);
        if *n > was {
            if was > 0 || *n > 1 {
                return Err(format!("修订的 w:id {id} 重了"));
            }
            fresh.insert(id.clone());
        }
    }
    for pw in parts {
        let b_src = new.get_str(&pw.part).map_err(|e| e.to_string())?;
        let tree = verify::parse(&b_src).map_err(|e| e.to_string())?;
        for n in tree.descendants().filter(is_revision) {
            let Some(id) = n.attribute((NS_W, "id")) else {
                return Err("新写的修订没有 w:id".into());
            };
            if fresh.contains(id.trim())
                && (n.attribute((NS_W, "author")) != Some(track.author.as_str())
                    || n.attribute((NS_W, "date")) != Some(track.date.as_str()))
            {
                return Err(format!("修订 {id} 的作者或时间不对"));
            }
        }
    }
    Ok(())
}

/// 改之前的一段 `a` → 改之后的几段 `group`（它自己和后面加的）
fn check_group(
    a_src: &str,
    a: Node,
    b_src: &str,
    group: &[Node],
    w: &Want,
    what: &str,
) -> Result<(), String> {
    if mark(a)? != Mark::Normal {
        return Err(format!("{what}：原来就带修订"));
    }
    let (old, old_math) = walk(a, View::Reject)?;
    let old_props = props(a_src, a, View::Reject);
    let last = group.len() - 1;
    let mut reject: Chars = Vec::new();
    let mut reject_math: Maths = Vec::new();
    for (k, p) in group.iter().enumerate() {
        let want_mark = if w.deleted {
            Mark::Deleted
        } else if k < last {
            Mark::Inserted
        } else {
            Mark::Normal
        };
        if mark(*p)? != want_mark {
            return Err(format!("{what}：段落标记的修订不对"));
        }
        // 全部接受
        let want: &[(char, Flags)] = if w.deleted {
            &[]
        } else if k == 0 {
            &w.chars
        } else {
            &w.added[k - 1]
        };
        let (acc, acc_math) = walk(*p, View::Accept)?;
        same(&acc, want, &format!("{what}（全部接受，第 {} 段）", k + 1))?;
        let want_math: &[(usize, Vec<String>)] = if k == 0 && !w.deleted { &w.math } else { &[] };
        if acc_math != want_math {
            return Err(format!(
                "{what}（全部接受，第 {} 段）：公式或它的位置不对",
                k + 1
            ));
        }
        if !w.props && props(b_src, *p, View::Accept) != old_props {
            return Err(format!("{what}：段落属性不该变"));
        }
        let (rej, rej_math) = walk(*p, View::Reject)?;
        reject_math.extend(rej_math.into_iter().map(|(at, t)| (at + reject.len(), t)));
        reject.extend(rej);
    }
    if reject_math != old_math {
        return Err(format!("{what}（全部拒绝）：公式或它的位置和原来不一样"));
    }
    // 全部拒绝：插入的段落标记并回去，字、格式、段落属性（并出来的用最后一段的）和原来一样
    let want: Vec<(char, Flags)> = old.iter().map(|x| (x.0, x.1)).collect();
    same(&reject, &want, &format!("{what}（全部拒绝）"))?;
    if props(b_src, group[last], View::Reject) != old_props {
        return Err(format!("{what}（全部拒绝）：段落属性和原来不一样"));
    }
    if w.deleted {
        // 删段：接受以后并进下一段，下一段要是段落
        let next = group[last].next_siblings().skip(1).find(|n| n.is_element());
        if !next.is_some_and(|n| is(&n, "p")) {
            return Err(format!("{what}：标了删除的段后面不是段落"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;
    use crate::edit::{self, Edit, Options};

    const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;

    fn tiny(body: &str) -> Package {
        let mut pkg = Package::new();
        pkg.set("[Content_Types].xml", br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#.to_vec());
        pkg.set("_rels/.rels", br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.to_vec());
        pkg.set(
            "word/document.xml",
            format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {W}><w:body>{body}<w:sectPr/></w:body></w:document>"#).into_bytes(),
        );
        pkg
    }

    /// 写成修订的输出照说好的核对得过；改坏一处就查得出
    #[test]
    fn tampered_output_is_caught() {
        let old =
            tiny(r#"<w:p><w:r><w:t>abc def</w:t></w:r></w:p><w:p><w:r><w:t>z</w:t></w:r></w:p>"#);
        let track = Track {
            author: "A".into(),
            date: "2026-12-08T03:04:05Z".into(),
        };
        let doc = Document::open(&old.write().unwrap()).unwrap();
        let out = edit::apply_with(
            &doc,
            &[Edit::body(1, "abc", "abX def!")],
            &Options {
                track: Some(track.clone()),
            },
        )
        .unwrap();
        let revs = out.revisions.unwrap();
        assert_eq!((revs.inserted, revs.deleted), (2, 1));
        let want = vec![PartWant {
            part: "word/document.xml".into(),
            wants: vec![Want {
                scope: Scope::Body,
                index: 0,
                deleted: false,
                chars: "abX def!".chars().map(|c| (c, Flags::default())).collect(),
                added: Vec::new(),
                props: true,
                math: Vec::new(),
            }],
        }];
        let new = Package::read(&out.bytes).unwrap();
        let xml = new.get_str("word/document.xml").unwrap();
        assert_eq!(check(&old, &new, &want, &revs, &track), Ok(()));
        let bad = |x: String| {
            let mut pkg = new.clone();
            pkg.set("word/document.xml", x.into_bytes());
            check(&old, &pkg, &want, &revs, &track)
        };
        // 少包一个字：插入的「!」不在 w:ins 里
        let i = xml.rfind("<w:ins ").unwrap();
        let open_end = i + xml[i..].find('>').unwrap() + 1;
        let close = i + xml[i..].find("</w:ins>").unwrap();
        let unwrapped = format!(
            "{}{}{}",
            &xml[..i],
            &xml[open_end..close],
            &xml[close + 8..]
        );
        assert!(bad(unwrapped).is_err());
        // delText 写成 t
        assert!(
            bad(xml.replace("w:delText", "w:t"))
                .unwrap_err()
                .contains("w:t")
        );
        // id 重了
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let ids: Vec<&str> = doc
            .descendants()
            .filter(is_revision)
            .filter_map(|n| n.attribute((NS_W, "id")))
            .collect();
        assert_eq!(ids.len(), 3);
        let dup = xml.replace(
            &format!(r#"w:id="{}""#, ids[1]),
            &format!(r#"w:id="{}""#, ids[0]),
        );
        assert!(bad(dup).unwrap_err().contains("重了"));
        // 格式丢了、作者不对、别的段动了
        assert!(bad(xml.replace(r#"w:author="A""#, r#"w:author="B""#)).is_err());
        assert!(bad(xml.replace("<w:t>z</w:t>", "<w:t>zz</w:t>")).is_err());
        let bold = xml.replacen("<w:r><w:t", "<w:r><w:rPr><w:b/></w:rPr><w:t", 1);
        assert!(bad(bold).is_err());
    }

    /// 改了锚着文本框的段，框里没说要改的段动了也查得出
    #[test]
    fn a_changed_box_inside_an_edited_paragraph_is_caught() {
        let old = tiny(
            r#"<w:p><w:r><w:t>abc</w:t></w:r><w:r><w:pict><w:txbxContent><w:p><w:r><w:t>in</w:t></w:r></w:p></w:txbxContent></w:pict></w:r></w:p>"#,
        );
        let track = Track {
            author: "A".into(),
            date: "2026-12-08T03:04:05Z".into(),
        };
        let doc = Document::open(&old.write().unwrap()).unwrap();
        let opts = Options {
            track: Some(track.clone()),
        };
        let out = edit::apply_with(&doc, &[Edit::body(1, "abc", "abcd")], &opts).unwrap();
        let want = vec![PartWant {
            part: "word/document.xml".into(),
            wants: vec![Want {
                scope: Scope::Body,
                index: 0,
                deleted: false,
                chars: "abcd".chars().map(|c| (c, Flags::default())).collect(),
                added: Vec::new(),
                props: false,
                math: Vec::new(),
            }],
        }];
        let revs = out.revisions.unwrap();
        let mut new = Package::read(&out.bytes).unwrap();
        assert_eq!(check(&old, &new, &want, &revs, &track), Ok(()));
        let xml = new.get_str("word/document.xml").unwrap();
        let x = xml.replace("<w:t>in</w:t>", "<w:t>out</w:t>");
        assert_ne!(x, xml);
        new.set("word/document.xml", x.into_bytes());
        let why = check(&old, &new, &want, &revs, &track).unwrap_err();
        assert!(why.contains("不该变"), "{why}");
    }
}
