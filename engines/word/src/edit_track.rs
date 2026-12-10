//! 润色写成 Word 的修订（设计稿 §5「写成修订」，`docs/decisions.md`「修订」）。求差、映射到字和 run 照直接改的
//! （`retext`），写法照 Word 自己写的：
//!
//! - 改了字的 run 整个重写：没改的字留在原来的开始标签和 run 属性里，删掉的字是
//!   `<w:del><w:r>原 rPr<w:delText>…</w:delText></w:r></w:del>`，插入的字是 `<w:ins><w:r>旁边的格式<w:t>…</w:t></w:r></w:ins>`，
//!   一处替换先 `w:del` 后 `w:ins`；粗斜下划线变了的字另起 run，`w:rPr` 最后加 `w:rPrChange`（旧属性）。没改的 run 不动。
//! - 改标题、列表：`w:pPr` 最后加 `w:pPrChange`（旧属性，不含段落标记的格式、分节）。
//! - 加段：在第 N 段后面加 k 段，等于 N 和前 k − 1 个新段的段落标记是插入的，最后一个新段带着 N 原来的段落标记
//!   （属性有变就记 `pPrChange`，旧的是 N 原来的）。全部拒绝时插入的段落标记并回去，回到原来的段数和字。
//!   段末带分节符的不加段（分节符跟着段落标记走，拒绝以后会挪位置）。
//! - 删段：每个 run 包进 `w:del`（`w:t` 改成 `w:delText`），段落标记标删除；全部接受以后并进下一段。后面不是段落
//!   （表格前、文档末尾）的不删：Word 删不掉那里的段落标记。
//! - `w:id` 全文不重（`patch::Ids::revision`）。

use std::collections::BTreeSet;

use roxmltree::Node;

use super::{
    Ctx, NewPara, Outcome, Planned, Revisions, Track, check_added_math, check_dollars, formulas_of,
    math_delete_why, math_outcome, near_numpr, para_kids, parse_new, place_formulas, retext_with,
};
use crate::package::Package;
use crate::patch::{
    Analyzed, Flags, Ids, NO_RUN, PPR_ORDER, Patch, Slot, esc, is, new_run, props, run_props,
    runs_for, start_tag_end,
};
use crate::read::{ListKind, Para};

/// 写修订用的作者、时间和不重的 id
pub(super) struct Writer {
    w: String,
    author: String,
    date: String,
    ids: Ids,
}

impl Writer {
    pub(super) fn new(pkg: &Package, w: &str, t: &Track) -> Writer {
        Writer {
            w: w.to_string(),
            author: esc(&t.author),
            date: esc(&t.date),
            ids: Ids::of(pkg),
        }
    }

    /// 一个修订元素的属性：`w:id`、`w:author`、`w:date`
    fn attrs(&mut self) -> String {
        let w = &self.w;
        format!(
            r#"{w}:id="{}" {w}:author="{}" {w}:date="{}""#,
            self.ids.revision(),
            self.author,
            self.date
        )
    }
}

/// 重写一个 run 时的一截
enum Group {
    /// 没改的：原来的元素（`Raw`）和留下的字（第几个 `w:t`、字）
    Normal(Vec<Seg>),
    Del(String),
    Ins(Flags, String),
    /// 只改了粗斜下划线
    Fmt(Flags, String),
}

enum Seg {
    Raw(String),
    Text(usize, String),
}

/// 往一串里加一个字：和前一截同一种就并进去
fn add(groups: &mut Vec<Group>, g: Group) {
    match (groups.last_mut(), g) {
        (Some(Group::Del(s)), Group::Del(t)) => s.push_str(&t),
        (Some(Group::Ins(f, s)), Group::Ins(g, t)) if *f == g => s.push_str(&t),
        (Some(Group::Fmt(f, s)), Group::Fmt(g, t)) if *f == g => s.push_str(&t),
        (Some(Group::Normal(segs)), Group::Normal(more)) => {
            for m in more {
                match (segs.last_mut(), m) {
                    (Some(Seg::Text(n, s)), Seg::Text(k, t)) if *n == k => s.push_str(&t),
                    (_, m) => segs.push(m),
                }
            }
        }
        (_, g) => groups.push(g),
    }
}

/// 开始标签的限定名（`w:t`）
fn qname(tag: &str) -> &str {
    let s = tag.trim_start_matches('<');
    &s[..s.find([' ', '\t', '\r', '\n', '>', '/']).unwrap_or(s.len())]
}

/// `w:t` 的开始标签留空格（字开头、结尾可能是空格）
fn preserve(tag: &str) -> String {
    if tag.contains(r#"xml:space="preserve""#) || tag.contains("xml:space='preserve'") {
        return tag.to_string();
    }
    let tag = tag
        .replace(r#" xml:space="default""#, "")
        .replace(" xml:space='default'", "");
    let name = qname(&tag).to_string();
    tag.replacen(
        &format!("<{name}"),
        &format!(r#"<{name} xml:space="preserve""#),
        1,
    )
}

/// 段落属性：段落标记的格式里放上修订记号（插入、删除），别的照旧
fn with_mark(
    w: &str,
    mut kids: Vec<(String, String)>,
    a: &Analyzed,
    marker: &str,
) -> Vec<(String, String)> {
    kids.retain(|(n, _)| n != "rPr");
    let mark: String = a.mark.iter().map(|k| k.1.as_str()).collect();
    kids.push(("rPr".into(), format!("<{w}:rPr>{marker}{mark}</{w}:rPr>")));
    kids
}

/// `w:pPrChange`：这一段原来的段落属性（不含段落标记的格式、分节）
fn ppr_change(w: &str, a: &Analyzed, attrs: String) -> (String, String) {
    let old: String = a
        .ppr_kids
        .iter()
        .filter(|(n, _)| !matches!(n.as_str(), "rPr" | "sectPr" | "pPrChange"))
        .map(|k| k.1.as_str())
        .collect();
    (
        "pPrChange".into(),
        format!("<{w}:pPrChange {attrs}><{w}:pPr>{old}</{w}:pPr></{w}:pPrChange>"),
    )
}

/// 一段改成 `new`，写成修订：要做的替换，和改完以后「全部接受」应该是什么。整段不行交 `Err(原因)`
pub(super) fn plan(
    ctx: &Ctx,
    p: Node,
    info: &Para,
    new: &str,
    wr: &mut Writer,
) -> std::result::Result<Planned, String> {
    let w = ctx.w;
    let src = ctx.src;
    let a = Analyzed::of(src, p);
    let label = &info.label;
    if a.broken {
        return Err(format!("{label}在一个跨段的域里，不能改"));
    }
    let plain_old: String = a.plain.iter().collect();
    if plain_old != info.plain {
        return Err(format!("{label}的结构认不出，没改"));
    }
    let mut out = Planned {
        patches: Vec::new(),
        skipped: Vec::new(),
        outcome: Outcome::default(),
        revs: Revisions::default(),
    };
    let mut seq = 0;
    let mut push = |patches: &mut Vec<Patch>, range: (usize, usize), text: String| {
        seq += 1;
        patches.push(Patch { range, text, seq });
    };
    let tag = &src[a.open.0..a.open.1];
    let self_closing = a.open.1 == a.range.1 && tag.ends_with("/>");
    let rewrite = |ppr: &str, inner: &str| {
        format!("{}>{ppr}{inner}</{w}:p>", tag[..tag.len() - 2].trim_end())
    };
    if a.nodes.iter().any(|n| n.run == NO_RUN) {
        return Err(format!(
            "{label}的写法少见（字不在 run 里），写成修订时改不了"
        ));
    }

    // 删段：每个 run 包进 w:del，段落标记标删除
    if new.trim().is_empty() && !ctx.text_only {
        if let Some(why) = info.keep {
            return Err(format!("{label}有{why}，不能整段删"));
        }
        if let Some(r) = a.regions.first() {
            return Err(format!("{label}里有{}，不能整段删", r.kind));
        }
        if !formulas_of(p).is_empty() {
            return Err(math_delete_why(label));
        }
        let next = p.next_siblings().skip(1).find(|n| n.is_element());
        if !next.is_some_and(|n| is(&n, "p")) {
            return Err(format!(
                "{label}后面是表格或文档末尾，写成修订时不能整段删（Word 删不掉这里的段落标记）"
            ));
        }
        // 不在字里的 w:t：直接在 run 里的空 <w:t/> 一并改名；别的（Word 给旧版本留的副本 mc:AlternateContent 里的、
        // 不在 run 里的）删不准，整处不改
        let mut empty: Vec<(usize, usize, String)> = Vec::new();
        for t in p.descendants().filter(|d| is(d, "t")) {
            let r = t.range();
            if a.nodes.iter().any(|n| n.tag.0 == r.start) {
                continue;
            }
            let in_run = t
                .parent()
                .is_some_and(|x| a.runs.iter().any(|run| run.range.0 == x.range().start));
            if !in_run || t.text().is_some_and(|x| !x.is_empty()) {
                return Err(format!(
                    "{label}有几个字在 Word 给旧版本留的副本这类结构里，写成修订时不能整段删"
                ));
            }
            let name = qname(&src[r.clone()]);
            let prefix = name
                .rsplit_once(':')
                .map_or(String::new(), |x| format!("{}:", x.0));
            empty.push((r.start, r.end, format!("<{prefix}delText/>")));
        }
        for (s, e, x) in empty {
            push(&mut out.patches, (s, e), x);
        }
        // 段落属性先放：和第一个 run 前面的 w:del 在同一处时要在它前面
        let marker = format!("<{w}:del {}/>", wr.attrs());
        let ppr = props(
            w,
            "pPr",
            with_mark(w, a.ppr_kids.clone(), &a, &marker),
            PPR_ORDER,
        );
        match a.ppr {
            _ if self_closing => push(&mut out.patches, a.range, rewrite(&ppr, "")),
            Some(r) => push(&mut out.patches, r, ppr),
            None => push(&mut out.patches, (a.open.1, a.open.1), ppr),
        }
        for (i, run) in a.runs.iter().enumerate() {
            push(
                &mut out.patches,
                (run.range.0, run.range.0),
                format!("<{w}:del {}>", wr.attrs()),
            );
            for node in a.nodes.iter().filter(|n| n.run == i) {
                let open = &src[node.tag.0..node.tag.1];
                let name = qname(open);
                let prefix = name
                    .rsplit_once(':')
                    .map_or(String::new(), |x| format!("{}:", x.0));
                push(
                    &mut out.patches,
                    node.tag,
                    open.replacen(name, &format!("{prefix}delText"), 1),
                );
                push(
                    &mut out.patches,
                    (node.content.1, node.end),
                    format!("</{prefix}delText>"),
                );
            }
            push(
                &mut out.patches,
                (run.range.1, run.range.1),
                format!("</{w}:del>"),
            );
            out.revs.deleted += 1;
        }
        out.revs.paras_deleted = 1;
        out.outcome.deleted = true;
        return Ok(out);
    }

    if ctx.text_only && new.trim_matches('\n').contains("\n\n") {
        return Err(format!(
            "{label}不能加段（表格格子、脚注、页眉页脚里只改字）"
        ));
    }
    let fs = formulas_of(p);
    check_dollars(label, &fs, new)?;
    let paras = parse_new(&a.plain, new, !ctx.text_only, !fs.is_empty());
    let paras = if paras.is_empty() {
        vec![NewPara {
            heading: info.heading,
            list: info.list,
            chars: Vec::new(),
        }]
    } else {
        paras
    };
    let mut first = paras[0].clone();
    if first.heading > 0 && first.heading == info.heading && first.list.is_none() {
        first.list = info.list;
    }
    if ctx.text_only {
        if (first.heading, first.list) != (info.heading, info.list) {
            return Err(format!(
                "{label}只能改字和加粗、斜体、下划线（表格格子、脚注、页眉页脚里不改标题、列表）"
            ));
        }
        if paras.len() > 1 {
            return Err(format!(
                "{label}不能加段（表格格子、脚注、页眉页脚里只改字）"
            ));
        }
    }
    if paras.len() > 1 && a.ppr_kids.iter().any(|(n, _)| n == "sectPr") {
        return Err(format!(
            "{label}末尾有分节符，写成修订时不在它后面加段（拒绝以后分节符会挪位置）"
        ));
    }

    let mut whole = (String::new(), String::new());
    // 标题级别、列表（pPrChange），加段时段落标记是插入的。先放：段首新写的字也插在同一处，要在它后面
    let numpr = |kind: ListKind| -> Option<String> { near_numpr(ctx, info, kind, &a) };
    let was = (info.heading, info.list);
    let mut kids: Option<Vec<(String, String)>> = None;
    if (first.heading, first.list) != was {
        let mut k = para_kids(ctx, &a, was, &first, &numpr, true)?;
        k.push(ppr_change(w, &a, wr.attrs()));
        out.revs.format += 1;
        kids = Some(k);
        out.outcome.heading = Some(first.heading);
        out.outcome.list = Some(first.list);
    }
    if paras.len() > 1 {
        let k = kids.take().unwrap_or_else(|| a.ppr_kids.clone());
        let marker = format!("<{w}:ins {}/>", wr.attrs());
        kids = Some(with_mark(w, k, &a, &marker));
    }
    if let Some(k) = kids {
        let ppr = props(w, "pPr", k, PPR_ORDER);
        match a.ppr {
            _ if self_closing => whole.0 = ppr,
            Some(r) => push(&mut out.patches, r, ppr),
            None => push(&mut out.patches, (a.open.1, a.open.1), ppr),
        }
    }
    // 这一段自己的字：改了的 run 整个重写（行内公式不动，当成不占字的记号）
    check_added_math(label, &fs, &paras)?;
    let rt = retext_with(&a, &place_formulas(&a.plain, &fs, &first.chars), &fs);
    out.outcome.math = math_outcome(&fs, &rt);
    out.skipped = rt.skipped.clone();
    let mut touched: BTreeSet<usize> = BTreeSet::new();
    for (n, node) in a.nodes.iter().enumerate() {
        let rf = a.node_flags(n);
        if rt.inserts[n].is_empty() && rt.kept[n].iter().all(|k| *k == Some(rf)) {
            continue;
        }
        let direct = a
            .slots
            .iter()
            .zip(&a.direct)
            .filter(|(s, _)| matches!(s, Slot::Text(m, _) if *m == n))
            .all(|(_, d)| *d);
        let run = &a.runs[node.run];
        if !direct || src[run.range.0..run.body].contains("xmlns") {
            return Err(format!(
                "{label}有几个字在注音这类套着的结构里，写成修订时改不了"
            ));
        }
        touched.insert(node.run);
    }
    for ri in touched {
        let run = &a.runs[ri];
        let Some(rnode) = p
            .descendants()
            .find(|d| is(d, "r") && d.range().start == run.range.0)
        else {
            return Err(format!("{label}的结构认不出，没改"));
        };
        let mut groups: Vec<Group> = Vec::new();
        for c in rnode.children().filter(|c| c.is_element() && !is(c, "rPr")) {
            let Some(n) = a
                .nodes
                .iter()
                .position(|x| x.run == ri && x.tag.0 == c.range().start)
            else {
                add(
                    &mut groups,
                    Group::Normal(vec![Seg::Raw(src[c.range()].to_string())]),
                );
                continue;
            };
            let chars: Vec<char> = a.nodes[n].text.chars().collect();
            for k in 0..=chars.len() {
                for x in rt.inserts[n].iter().filter(|x| x.0 == k) {
                    add(&mut groups, Group::Ins(x.2, x.1.to_string()));
                }
                if k == chars.len() {
                    break;
                }
                let ch = chars[k].to_string();
                add(
                    &mut groups,
                    match rt.kept[n][k] {
                        None => Group::Del(ch),
                        Some(f) if f == run.flags => Group::Normal(vec![Seg::Text(n, ch)]),
                        Some(f) => Group::Fmt(f, ch),
                    },
                );
            }
        }
        // 一处替换先删后插
        let mut i = 1;
        while i < groups.len() {
            if matches!(groups[i - 1], Group::Ins(..)) && matches!(groups[i], Group::Del(_)) {
                groups.swap(i - 1, i);
                i = i.saturating_sub(1).max(1);
            } else {
                i += 1;
            }
        }
        let mut merged: Vec<Group> = Vec::new();
        for g in groups {
            add(&mut merged, g);
        }
        let mut xml = String::new();
        let mut open = Some(&src[run.range.0..start_tag_end(src, rnode)]);
        for g in merged {
            match g {
                Group::Normal(segs) => {
                    match open.take() {
                        Some(o) => xml.push_str(o),
                        None => xml.push_str(&format!("<{w}:r>")),
                    }
                    xml.push_str(&run.rpr_src);
                    for s in segs {
                        match s {
                            Seg::Raw(x) => xml.push_str(&x),
                            Seg::Text(n, t) => {
                                let tag = preserve(&src[a.nodes[n].tag.0..a.nodes[n].tag.1]);
                                let name = qname(&tag).to_string();
                                xml.push_str(&format!("{tag}{}</{name}>", esc(&t)));
                            }
                        }
                    }
                    xml.push_str(&format!("</{w}:r>"));
                }
                Group::Del(t) => {
                    out.revs.deleted += 1;
                    xml.push_str(&format!(
                        r#"<{w}:del {}><{w}:r>{}<{w}:delText xml:space="preserve">{}</{w}:delText></{w}:r></{w}:del>"#,
                        wr.attrs(),
                        run.rpr_src,
                        esc(&t)
                    ));
                }
                Group::Ins(f, t) => {
                    out.revs.inserted += 1;
                    let chars: Vec<char> = t.chars().collect();
                    xml.push_str(&format!(
                        "<{w}:ins {}>{}</{w}:ins>",
                        wr.attrs(),
                        new_run(w, &run_props(w, &run.rpr, run.flags, f), &chars)
                    ));
                }
                Group::Fmt(f, t) => {
                    out.revs.format += 1;
                    let base = run_props(w, &run.rpr, run.flags, f);
                    let old: String = run.rpr.iter().map(|k| k.1.as_str()).collect();
                    let change = format!(
                        "<{w}:rPrChange {}><{w}:rPr>{old}</{w}:rPr></{w}:rPrChange>",
                        wr.attrs()
                    );
                    let close = format!("</{w}:rPr>");
                    let rpr = match base.strip_suffix(&close) {
                        Some(head) => format!("{head}{change}{close}"),
                        None => format!("<{w}:rPr>{change}{close}"),
                    };
                    let chars: Vec<char> = t.chars().collect();
                    xml.push_str(&new_run(w, &rpr, &chars));
                }
            }
        }
        push(&mut out.patches, run.range, xml);
    }

    // 放不进已有 run 的字：新写 run 包进 w:ins，格式照最近的一个能改的 run（同直接改）
    let free: Vec<&crate::patch::Run> = a
        .nodes
        .iter()
        .filter_map(|n| a.runs.get(n.run))
        .filter(|r| {
            !a.regions
                .iter()
                .any(|g| r.range.0 >= g.start && r.range.1 <= g.end)
        })
        .collect();
    for (pos, chars) in &rt.loose {
        let base = free
            .iter()
            .rev()
            .find(|r| r.range.1 <= *pos)
            .or_else(|| free.iter().find(|r| r.range.0 >= *pos));
        let (rpr, was) = match base {
            Some(r) => (r.rpr.clone(), r.flags),
            None => (a.mark.clone(), a.mark_flags),
        };
        out.revs.inserted += 1;
        let runs = format!(
            "<{w}:ins {}>{}</{w}:ins>",
            wr.attrs(),
            runs_for(w, &rpr, was, chars)
        );
        if self_closing {
            whole.1.push_str(&runs);
        } else {
            push(&mut out.patches, (*pos, *pos), runs);
        }
    }
    out.outcome.plain = rt.plain.clone();
    out.outcome.chars = rt.plain.chars().zip(rt.flags.iter().copied()).collect();

    if self_closing && !(whole.0.is_empty() && whole.1.is_empty()) {
        push(&mut out.patches, a.range, rewrite(&whole.0, &whole.1));
    }

    // 后面加的段：最后一段带着原来的段落标记，前面的段落标记是插入的；字都包进 w:ins
    if paras.len() > 1 {
        let base = a.nodes.first().and_then(|n| a.runs.get(n.run));
        let (rpr, flags) =
            base.map_or((Vec::new(), Flags::default()), |r| (r.rpr.clone(), r.flags));
        let mut added = String::new();
        let last = paras.len() - 1;
        for (i, para) in paras.iter().enumerate().skip(1) {
            let mut k = para_kids(ctx, &a, was, para, &numpr, false)?;
            if i < last {
                let marker = format!("<{w}:ins {}/>", wr.attrs());
                k = with_mark(w, k, &a, &marker);
            } else if (para.heading, para.list) != was {
                k.push(ppr_change(w, &a, wr.attrs()));
                out.revs.format += 1;
            }
            let ppr = props(w, "pPr", k, PPR_ORDER);
            let content = if para.chars.is_empty() {
                String::new()
            } else {
                out.revs.inserted += 1;
                format!(
                    "<{w}:ins {}>{}</{w}:ins>",
                    wr.attrs(),
                    runs_for(w, &rpr, flags, &para.chars)
                )
            };
            added.push_str(&format!("<{w}:p>{ppr}{content}</{w}:p>"));
            let heading = if para.heading != was.0 {
                para.heading
            } else {
                info.heading
            };
            let list = if para.list != was.1 {
                para.list
            } else {
                info.list
            };
            out.outcome
                .added
                .push((para.chars.iter().map(|c| c.0).collect(), heading, list));
            out.outcome.added_chars.push(para.chars.clone());
        }
        out.revs.paras_added = last;
        push(&mut out.patches, (a.range.1, a.range.1), added);
    }
    Ok(out)
}
