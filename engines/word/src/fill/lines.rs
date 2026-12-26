//! 照第 N 段的样子写一串行（`lines`）：把正文里一段范围（`replace`，默认整个正文）换成新写的段，每行照模板第 `like`
//! 段写——段落属性照抄；字按制表符分列，每列用模板那一列第一个字的格式；`**粗**` 用模板里粗体字的格式；模板段开头的
//! 项目符号（•、- 这类加空格）照抄到每行开头。照 Pomelo `resume_from_template` 的 `look` / `styled` 的规矩，按引擎的
//! 「一段拆开」（`patch::Analyzed`）重写。
//!
//! 被换的范围里有表格、图片、文本框、公式、域、内容控件、脚注尾注、批注、修订、中间的分节符的拒绝（`not_editable`）；
//! 范围最后一段带的分节属性留在新写的最后一段上。核对走 `patch::verify_change`，另用 roxmltree 看新段的样式和分节。

use roxmltree::Node;

use super::{Filled, Line, Span};
use crate::document::Document;
use crate::patch::{
    self, Analyzed, Expect, Flags, PPR_ORDER, RPR_ORDER, Shift, Slot, body_paras, esc, props,
    start_tag_end,
};
use crate::{Cancel, Error, NS_M, NS_W, Result, outline, verify};

type Kids = Vec<(String, String)>;

#[derive(Clone, Default)]
struct Column {
    first: Kids,
    first_flags: Flags,
    started: bool,
    plain: Option<Kids>,
    bold: Option<Kids>,
}

/// 模板一段的样子
struct Look {
    ppr: Kids,
    style: Option<String>,
    prefix: Option<(String, Kids)>,
    cols: Vec<Column>,
    bold: Option<Kids>,
    mark: Kids,
}

const BULLETS: &[char] = &[
    '•', '●', '▪', '◦', '·', '‣', '-', '–', '○', '■', '◆', '★', '►', '✓',
];

fn look(a: &Analyzed) -> Look {
    let run_of = |k: usize| -> Option<usize> {
        match a.slots.get(k)? {
            Slot::Text(n, _) => Some(a.nodes[*n].run).filter(|r| *r != patch::NO_RUN),
            Slot::Fixed { .. } => None,
        }
    };
    let rpr_of = |run: usize| -> (Kids, Flags) {
        a.runs
            .get(run)
            .map_or((Vec::new(), Flags::default()), |r| (r.rpr.clone(), r.flags))
    };
    let chars = &a.plain;
    let mut i = chars
        .iter()
        .take_while(|c| c.is_whitespace() && **c != '\t')
        .count();
    let mut prefix = None;
    if let Some(c) = chars.get(i)
        && BULLETS.contains(c)
        && let Some(run) = run_of(i)
    {
        let n = chars[i + 1..]
            .iter()
            .take_while(|c| matches!(c, ' ' | '\u{3000}' | '\t'))
            .count();
        if n > 0 {
            let text: String = chars[i..=i + n]
                .iter()
                .collect::<String>()
                .replace('\t', " ");
            prefix = Some((text, rpr_of(run).0));
            i += n + 1;
        }
    }
    let mut cols = vec![Column::default()];
    let mut bold = None;
    for (k, &c) in chars.iter().enumerate().skip(i) {
        if c == '\t' {
            cols.push(Column::default());
            continue;
        }
        let Some(run) = run_of(k) else { continue };
        if c.is_whitespace() {
            continue;
        }
        let (rpr, f) = rpr_of(run);
        let col = cols.last_mut().expect("至少一列");
        if !col.started {
            col.first = rpr.clone();
            col.first_flags = f;
            col.started = true;
        }
        if f.b {
            col.bold.get_or_insert_with(|| rpr.clone());
            bold.get_or_insert(rpr);
        } else {
            col.plain.get_or_insert(rpr);
        }
    }
    let ppr = a
        .ppr_kids
        .iter()
        .filter(|(n, _)| n != "sectPr" && n != "pPrChange")
        .cloned()
        .collect();
    Look {
        ppr,
        style: a.pstyle.clone(),
        prefix,
        cols,
        bold,
        mark: a.mark.clone(),
    }
}

fn text_run(w: &str, rpr: &Kids, text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    format!(
        r#"<{w}:r>{}<{w}:t xml:space="preserve">{}</{w}:t></{w}:r>"#,
        props(w, "rPr", rpr.clone(), RPR_ORDER),
        esc(text)
    )
}

/// 照 `look` 写一段：制表符、换行照写，每列照那一列的格式，`**粗**` 照粗体字的格式。交回（XML，读回来的纯文字）
fn styled(w: &str, look: &Look, text: &str, sect: Option<&str>) -> (String, String) {
    let mut ppr = look.ppr.clone();
    if let Some(s) = sect {
        ppr.push(("sectPr".into(), s.to_string()));
    }
    let ppr = props(w, "pPr", ppr, PPR_ORDER);
    if text.is_empty() {
        return (format!("<{w}:p>{ppr}</{w}:p>"), String::new());
    }
    let mut runs = String::new();
    let mut plain = String::new();
    if let Some((p, rpr)) = &look.prefix {
        runs.push_str(&text_run(w, rpr, p));
        plain.push_str(p);
    }
    for (l, line) in text.replace("\r\n", "\n").split('\n').enumerate() {
        if l > 0 {
            runs.push_str(&format!("<{w}:r><{w}:br/></{w}:r>"));
            plain.push('\n');
        }
        for (n, part) in line.split('\t').enumerate() {
            if n > 0 {
                runs.push_str(&format!("<{w}:r><{w}:tab/></{w}:r>"));
                plain.push('\t');
            }
            let mut col = look
                .cols
                .get(n)
                .or(look.cols.last())
                .cloned()
                .unwrap_or_default();
            if !col.started {
                col.first = look.mark.clone();
            }
            let f = col.first_flags;
            let plain_rpr = col.plain.clone().unwrap_or_else(|| {
                if f.b {
                    with_bold(w, &col.first, false)
                } else {
                    col.first.clone()
                }
            });
            let bold_rpr = col
                .bold
                .clone()
                .or(look.bold.clone())
                .unwrap_or_else(|| with_bold(w, &col.first, true));
            let marked = part.contains("**");
            for (k, piece) in part.split("**").enumerate() {
                let rpr = match (marked, k % 2 == 1) {
                    (true, true) => &bold_rpr,
                    (true, false) => &plain_rpr,
                    // 没标的：一列都是一个样子的照它；粗细混着的（小标题 + 正文）算正文
                    (false, _) if col.bold.is_some() && col.plain.is_some() => &plain_rpr,
                    (false, _) => &col.first,
                };
                let clean: String = piece.chars().filter(|c| (*c as u32) >= 0x20).collect();
                runs.push_str(&text_run(w, rpr, &clean));
                plain.push_str(&clean);
            }
        }
    }
    (format!("<{w}:p>{ppr}{runs}</{w}:p>"), plain)
}

/// 格式加上或去掉粗体（只动直接写的 `w:b`）
fn with_bold(w: &str, kids: &Kids, on: bool) -> Kids {
    let mut k: Kids = kids.iter().filter(|(n, _)| n != "b").cloned().collect();
    if on {
        k.push(("b".into(), format!("<{w}:b/>")));
    }
    k
}

fn why_not(p: Node, last: bool) -> Option<&'static str> {
    for d in p.descendants().filter(|d| d.is_element()) {
        let ns = d.tag_name().namespace();
        let name = d.tag_name().name();
        if ns == Some(NS_M) && matches!(name, "oMath" | "oMathPara") {
            return Some("公式");
        }
        if ns != Some(NS_W) {
            continue;
        }
        let why = match name {
            "drawing" | "pict" | "object" => "图片或文本框",
            "fldChar" | "fldSimple" => "域",
            "sdt" => "内容控件",
            "footnoteReference" | "endnoteReference" => "脚注或尾注",
            "commentRangeStart" | "commentReference" => "批注",
            "ins" | "del" | "moveFrom" | "moveTo" => "修订",
            "sectPr" if !last => "分节符",
            _ => continue,
        };
        return Some(why);
    }
    None
}

pub(super) fn apply(
    doc: &Document,
    lines: &[Line],
    replace: Option<Span>,
    cancel: &Cancel,
) -> Result<Filled> {
    if lines.is_empty() {
        return Err(Error::BadArgs("lines 是空的：至少给一行".into()));
    }
    let main = doc.main_part().to_string();
    let src = doc.package().get_str(&main)?;
    let tree = outline::parse(&src).map_err(|e| e.in_part(&main))?;
    let root = tree.root_element();
    let w = root.lookup_prefix(NS_W).unwrap_or("w").to_string();
    let paras = body_paras(&tree);
    let total = paras.len();
    let span = replace.unwrap_or(Span { from: 1, to: total });
    if total == 0 {
        return Err(Error::BadRange("正文里没有段".into()));
    }
    if span.from == 0 || span.from > span.to || span.to > total {
        return Err(Error::BadRange(format!(
            "replace 要写 1 ≤ from ≤ to ≤ {total}，给的是 {}–{}",
            span.from, span.to
        )));
    }
    let body = tree
        .descendants()
        .find(|n| patch::is(n, "body"))
        .ok_or_else(|| Error::BadDoc("正文部件里没有 body".into()))?;
    let (first, last) = (paras[span.from - 1], paras[span.to - 1]);
    for (k, p) in [(span.from, first), (span.to, last)] {
        if p.parent() != Some(body) {
            return Err(Error::NotEditable(format!(
                "第 {k} 段在表格或文本框里：照段落写只换正文里的段，表格用 word_table 改"
            )));
        }
    }
    // 范围里只能是段（和书签、拼写标记这类）
    let mut warn_lost = false;
    let mut in_range = false;
    let mut k = span.from;
    for c in body.children().filter(|c| c.is_element()) {
        if c == first {
            in_range = true;
        }
        if !in_range {
            continue;
        }
        let name = c.tag_name().name();
        if patch::is(&c, "p") {
            if let Some(why) = why_not(c, c == last) {
                return Err(Error::NotEditable(format!(
                    "要换掉的第 {k} 段里有{why}：照段落写只换只有字的段，请缩小 replace 的范围（from、to），或换一份只用段落排版的模板"
                )));
            }
            if c.descendants()
                .any(|d| patch::is(&d, "bookmarkStart") || patch::is(&d, "hyperlink"))
            {
                warn_lost = true;
            }
            k += 1;
        } else if c.tag_name().namespace() == Some(NS_W)
            && matches!(
                name,
                "bookmarkStart" | "bookmarkEnd" | "proofErr" | "permStart" | "permEnd"
            )
        {
            warn_lost |= name == "bookmarkStart";
        } else {
            let what = match name {
                "tbl" => "表格",
                "sdt" => "内容控件",
                "commentRangeStart" | "commentRangeEnd" => "批注",
                _ => "别的内容",
            };
            return Err(Error::NotEditable(format!(
                "要换掉的范围里（第 {k} 段前后）有{what}：照段落写只换只有字的段，请缩小 replace 的范围，或换一份只用段落排版的模板"
            )));
        }
        if c == last {
            break;
        }
    }
    // 范围最后一段的分节属性
    let sect = last
        .children()
        .find(|c| patch::is(c, "pPr"))
        .and_then(|pp| pp.children().find(|c| patch::is(c, "sectPr")))
        .map(|s| src[s.range()].to_string());
    // 新写的段
    let mut xml = String::new();
    let mut plains = Vec::new();
    let mut likes = Vec::new();
    for (n, line) in lines.iter().enumerate() {
        cancel.check()?;
        if line.like == 0 || line.like > total {
            return Err(Error::BadRange(format!(
                "第 {} 行的 like 是 {}：模板正文一共 {total} 段",
                n + 1,
                line.like
            )));
        }
        let a = Analyzed::of(&src, paras[line.like - 1]);
        let lk = look(&a);
        let is_last = n + 1 == lines.len();
        let (p, plain) = styled(
            &w,
            &lk,
            &line.text,
            if is_last { sect.as_deref() } else { None },
        );
        xml.push_str(&p);
        plains.push(plain);
        likes.push(lk.style.clone());
    }
    let (start, end) = (first.range().start, last.range().end);
    let mut out = String::with_capacity(src.len() + xml.len());
    out.push_str(&src[..start]);
    out.push_str(&xml);
    out.push_str(&src[end..]);
    let mut pkg = doc.package().clone();
    pkg.set(&main, out.into_bytes());
    #[cfg(test)]
    if let Some(f) = super::TAMPER.with(std::cell::Cell::get) {
        f(&mut pkg);
    }
    let bytes = pkg.write()?;
    cancel.check()?;

    // 核对：说好的段换掉、别的段一字不差，元素个数的增减正好是换下、写进的
    let before = patch::read_all(doc)?;
    let mut ex = Expect::default();
    ex.part(&main);
    for k in span.from..=span.to {
        ex.text.insert(k, None);
    }
    ex.added.insert(span.from - 1, plains.clone());
    let open = &src[root.range().start..start_tag_end(&src, root)];
    let qname = open[1..]
        .split(|c: char| c.is_whitespace() || c == '>' || c == '/')
        .next()
        .unwrap_or("w:document");
    let wrap = |frag: &str| format!("{open}<{w}:body>{frag}</{w}:body></{qname}>");
    let gone =
        verify::story_of(&wrap(&src[start..end])).map_err(|e| Error::Internal(e.to_string()))?;
    let came = verify::story_of(&wrap(&xml)).map_err(|e| Error::Internal(e.to_string()))?;
    let keys: std::collections::BTreeSet<&String> =
        gone.counts.keys().chain(came.counts.keys()).collect();
    for k in keys {
        let d = *came.counts.get(k).unwrap_or(&0) as i64 - *gone.counts.get(k).unwrap_or(&0) as i64;
        if d != 0 {
            ex.count(&main, k, d);
        }
    }
    for k in gone.ids.keys().chain(came.ids.keys()) {
        ex.ids.insert(k.clone());
    }
    patch::verify_change(doc, &before, &bytes, &ex).map_err(Error::VerifyFailed)?;
    check_new(&bytes, &main, span.from, &likes, sect.as_deref()).map_err(Error::VerifyFailed)?;

    let old_n = span.to - span.from + 1;
    let by = lines.len() as i64 - old_n as i64;
    let mut warnings = Vec::new();
    if warn_lost {
        warnings.push("换掉的段里有书签或超链接，新写的段里没有了".to_string());
    }
    Ok(Filled {
        bytes,
        mode: "lines",
        lines: Some(lines.len()),
        replaced: Some(span),
        shifts: if by == 0 {
            Vec::new()
        } else {
            vec![Shift { after: span.to, by }]
        },
        parts: vec![main],
        warnings,
        ..Filled::default()
    })
}

/// 另一条路看新写的段：段落样式照 `like` 的，范围最后一段的分节属性在新的最后一段上
fn check_new(
    bytes: &[u8],
    main: &str,
    from: usize,
    likes: &[Option<String>],
    sect: Option<&str>,
) -> std::result::Result<(), String> {
    let new = crate::verify::pkg::open(bytes).map_err(|e| format!("新文件打不开：{e}"))?;
    let src = new.package().get_str(main).map_err(|e| e.to_string())?;
    let tree = roxmltree::Document::parse(&src).map_err(|e| format!("{main} 解析不了：{e}"))?;
    let ps: Vec<Node> = tree
        .descendants()
        .filter(|n| patch::is(n, "body"))
        .flat_map(|b| {
            b.descendants()
                .filter(|n| patch::is(n, "p"))
                .collect::<Vec<_>>()
        })
        .collect();
    for (k, want) in likes.iter().enumerate() {
        let Some(p) = ps.get(from - 1 + k) else {
            return Err(format!("新写的第 {} 行不见了", k + 1));
        };
        let got = p
            .children()
            .find(|c| patch::is(c, "pPr"))
            .and_then(|pp| pp.children().find(|c| patch::is(c, "pStyle")))
            .and_then(|s| s.attribute((NS_W, "val")))
            .map(str::to_string);
        if got != *want {
            return Err(format!("新写的第 {} 行段落样式不对", k + 1));
        }
    }
    if let Some(s) = sect {
        let last = ps
            .get(from - 1 + likes.len() - 1)
            .ok_or("新写的最后一行不见了")?;
        let got = last
            .children()
            .find(|c| patch::is(c, "pPr"))
            .and_then(|pp| pp.children().find(|c| patch::is(c, "sectPr")))
            .map(|x| src[x.range()].to_string());
        if got.as_deref() != Some(s) {
            return Err("范围最后一段的分节属性没留在新的最后一段上".into());
        }
    }
    Ok(())
}
