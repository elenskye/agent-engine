//! `word_read`、`word_outline`、`word_find` 的工具外壳：读参数、打开（旧格式也收）、读、找、写结果。

use std::fmt::Write as _;

use engine_core::call::{Ctx, Output, Quote, ToolError};
use engine_core::find::{Match, Query};
use serde_json::{Value, json};

use super::{DATA_NOTE, paper, parts, table_caption, tool_error, tool_error_in, usize_arg};
use crate::Format;
use crate::find::{self, Scope};
use crate::legacy::{self, Opened};
use crate::outline::{Outline, TableInfo};
use crate::read::{Container, ReadOptions, Reading, View};

/// 读文件、认格式、打开。App 交的是字节（`Ctx.files.read`）；文件夹式的 Pages 包读不成字节，
/// 用 App 给的本机路径（`Ctx.files.local_path`）。
fn load(args: &Value, ctx: &Ctx<'_>) -> Result<(Opened, engine_core::cursor::Stamp), ToolError> {
    let file = args["file"].as_str().unwrap_or_default();
    let (opened, stamp) = match ctx.files.read(file) {
        Ok(bytes) => {
            ctx.cancel.check()?;
            let stamp = engine_core::cursor::Stamp::new(args, &bytes)?;
            (legacy::open(&bytes, ctx.cancel).map_err(tool_error)?, stamp)
        }
        Err(e) => {
            let Some(path) = ctx.files.local_path(file).filter(|p| p.is_dir()) else {
                return Err(e);
            };
            // Pages 每次导出的包会带新时间。按原包内的文件内容认版本。
            let digest = pages_digest(&path, ctx.cancel, 1 << 30)?;
            let stamp = engine_core::cursor::Stamp::new(args, &digest)?;
            (
                legacy::open_at(&path, ctx.cancel).map_err(tool_error)?,
                stamp,
            )
        }
    };
    ctx.cancel.check()?;
    Ok((opened, stamp))
}

/// 结果开头的一行：什么文件、能不能改
fn kind_line(opened: &Opened) -> String {
    match opened.format() {
        Format::Pages => "Pages 文稿（借 Pages 导出成 Word 读的；只能读，改不回 Pages）".into(),
        f @ (Format::Doc | Format::Rtf | Format::Odt) => {
            format!(
                "{}：只读得出文字，没有格式标记、表格、脚注；只能读",
                f.label()
            )
        }
        f => f.label().into(),
    }
}

/// 结果里的原文包在 `<file-text>` 里；原文里的结束标记换掉，免得提前收尾。
fn fence(s: &str) -> String {
    s.replace("</file-text", "<\\/file-text")
}

fn table_json(t: &TableInfo, caption: Option<String>) -> Value {
    let mut v = json!({
        "index": t.index,
        "section": t.section,
        "rows": t.rows,
        "cols": t.cols,
        "para": t.paragraph,
        "first_row": t.first_row,
        "bordered": t.bordered,
        "nested": t.nested,
    });
    if let Some(c) = caption {
        v["caption"] = json!(c);
    }
    v
}

fn counts_line(r: &Reading) -> Vec<String> {
    let c = &r.counts;
    [
        ("脚注", c.footnotes, "条"),
        ("尾注", c.endnotes, "条"),
        ("批注", c.comments, "条"),
        ("页眉页脚", c.headers, "个"),
        ("修订", c.revisions, "条"),
    ]
    .into_iter()
    .filter(|(_, n, _)| *n > 0)
    .map(|(k, n, u)| format!("{k} {n} {u}"))
    .collect()
}

pub(super) fn word_read(
    _: &(),
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let (opened, stamp) = load(args, ctx)?;
    let opts = ReadOptions {
        from: usize_arg(args, "from", 1),
        limit: usize_arg(args, "limit", 200),
        max_chars: usize_arg(args, "max_chars", 20_000),
        parts: parts(args),
        view: if args["view"] == "plain" {
            View::Plain
        } else {
            View::Marked
        },
    };
    let r = opened
        .read(&opts)
        .map_err(|e| tool_error_in("word_read", e))?;
    ctx.cancel.check()?;
    let mut head = vec![kind_line(&opened), format!("正文 {} 段", r.total)];
    head.extend(counts_line(&r));
    let mut text = format!(
        "〔{}〕\n{DATA_NOTE}\n<file-text>\n{}\n</file-text>",
        head.join(" · "),
        fence(r.content().trim_end())
    );
    if let Some(rest) = r.rest() {
        let _ = write!(text, "\n{rest}（要读就把它们加进 parts。）");
    }
    let position = r.next.map(|n| json!({"from":n}));
    let next = position.as_ref().map(|n| stamp.bind(n.clone()));
    if let Some(n) = &next {
        let _ = write!(text, "\n没读完。接着读：word_read 加参数 {n}");
    }
    let mut data = json!({
        "format": opened.format(),
        "view": r.view,
        "total": r.total,
        "more": next.is_some(),
        "paras": r.paras,
        "notes": r.notes,
        "headers": r.headers,
        "comments": r.comments,
        "tables": r.tables.iter().map(|t| table_json(t, table_caption(&r, t))).collect::<Vec<_>>(),
        "counts": r.counts,
    });
    if let Some(position) = position {
        data["next"] = position;
    }
    if !r.revisions.is_empty() {
        data["revisions"] = json!(r.revisions);
    }
    Ok(Output {
        text,
        data,
        next,
        ..Output::default()
    })
}

/// 脚注、尾注在第几节被引用；正文里没有引用是 0
fn section_of(r: &Reading, o: &Outline, at: &crate::focus::At) -> usize {
    r.notes
        .iter()
        .find(|p| Some(&p.container) == at.spot.container.as_ref())
        .and_then(|p| o.paragraphs.get(p.at?.checked_sub(1)?))
        .map_or(0, |p| p.section)
}

fn snippet(s: &str, max: usize) -> String {
    let s = s.trim().replace(['\n', '\t'], " ");
    let mut out: String = s.chars().take(max).collect();
    if s.chars().count() > max {
        out.push('…');
    }
    out
}

pub(super) fn word_outline(
    _: &(),
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let (opened, _) = load(args, ctx)?;
    let depth = usize_arg(args, "depth", 3).clamp(1, 9) as u8;
    let Some(doc) = opened.document() else {
        let r = opened.read(&ReadOptions::ALL).map_err(tool_error)?;
        let chars: usize = r.paras.iter().map(|p| p.plain.chars().count()).sum();
        let text = format!(
            "〔{} · 一共 {} 段 · {chars} 字〕\n旧格式只读得出文字，没有标题、分节、表格这些结构。读用 word_read，找用 word_find。",
            kind_line(&opened),
            r.total
        );
        let data = json!({
            "format": opened.format(),
            "paragraphs": r.total,
            "chars": chars,
            "headings": [],
            "headings_total": 0,
            "sections": [],
            "tables": [],
            "styles": [],
            "figures": 0,
            "math": 0,
            "footnotes": 0,
            "endnotes": 0,
            "comments": 0,
            "headers": 0,
            "revisions": 0,
            "pages_hint": null,
        });
        return Ok(Output {
            text,
            data,
            ..Output::default()
        });
    };
    let o: Outline = doc.outline().map_err(tool_error)?;
    ctx.cancel.check()?;
    let texts = crate::focus::Texts::of(doc);
    let st = crate::focus::Stories::of(doc, &texts).map_err(tool_error)?;
    let r = &st.reading;
    ctx.cancel.check()?;
    let chars: usize = o.paragraphs.iter().map(|p| p.text.chars().count()).sum();

    // 标题：正文里（不算表格、文本框）样式名是「heading N」或设了大纲级别的段落
    let all_headings: Vec<_> = r
        .paras
        .iter()
        .filter(|p| p.heading > 0 && !p.copy && p.container == Container::Body)
        .collect();
    let headings: Vec<_> = all_headings.iter().filter(|p| p.heading <= depth).collect();
    const MAX_HEADINGS: usize = 300;

    // 分节：每节第几段到第几段
    let mut span: Vec<(usize, usize)> = vec![(0, 0); o.sections.len()];
    for p in &o.paragraphs {
        if let Some(s) = span.get_mut(p.section.wrapping_sub(1)) {
            if s.0 == 0 {
                s.0 = p.index;
            }
            s.1 = p.index;
        }
    }
    let mut styles: Vec<_> = o.styles.iter().filter(|s| s.count > 0).collect();
    styles.sort_by_key(|s| std::cmp::Reverse(s.count));
    let math = o.paragraphs.iter().filter(|p| p.math).count();
    let c = &r.counts;
    // 图片：没有图片的文档，文字和 data 都和以前一样
    let (pics, _) = crate::images::list_with(doc, r).map_err(tool_error)?;
    ctx.cancel.check()?;

    let mut head = vec![
        kind_line(&opened),
        format!("正文 {} 段", o.paragraphs.len()),
        format!("{chars} 字"),
        format!("{} 节", o.sections.len()),
    ];
    if let Some(p) = o.pages_hint {
        head.push(format!("Word 上次存盘时记的页数 {p}"));
    }
    let mut text = format!("〔{}〕\n", head.join(" · "));
    if all_headings.is_empty() {
        text.push_str("没有认出标题（段落样式不是「heading N」，也没设大纲级别）。\n");
    } else {
        let _ = writeln!(
            text,
            "标题（{} 个{}）：",
            all_headings.len(),
            if headings.len() < all_headings.len() {
                format!("，这里列到 {depth} 级的 {} 个", headings.len())
            } else {
                String::new()
            }
        );
        for p in headings.iter().take(MAX_HEADINGS) {
            let _ = writeln!(
                text,
                "{}- [{}] {}",
                "  ".repeat(p.heading as usize - 1),
                p.para,
                snippet(&p.plain, 60)
            );
        }
        if headings.len() > MAX_HEADINGS {
            let _ = writeln!(
                text,
                "……还有 {} 个没列（depth 调小只看大标题）。",
                headings.len() - MAX_HEADINGS
            );
        }
    }
    let _ = writeln!(text, "\n分节（{} 节）：", o.sections.len());
    for (s, (a, b)) in o.sections.iter().zip(&span) {
        let range = match (a, b) {
            (0, _) => "没有段落".to_string(),
            (a, b) if a == b => format!("第 {a} 段"),
            (a, b) => format!("第 {a}–{b} 段"),
        };
        let _ = writeln!(
            text,
            "- 第 {} 节：{range}，{}",
            s.index,
            paper(s.width_twips, s.height_twips)
        );
    }
    // 表格：正文的，再接着列脚注、尾注、页眉页脚里的
    let others = st.tables_elsewhere().map_err(tool_error)?;
    let all_tables: Vec<(&TableInfo, Option<&crate::focus::At>)> = o
        .table_list
        .iter()
        .map(|t| (t, None))
        .chain(others.iter().map(|(t, at)| (t, Some(at))))
        .collect();
    let caption_of = |t: &TableInfo, at: Option<&crate::focus::At>| match at {
        None => table_caption(r, t),
        Some(at) => super::caption_above(
            r.notes
                .iter()
                .chain(&r.headers)
                .filter(|p| Some(&p.container) == at.spot.container.as_ref()),
            t.paragraph,
        ),
    };
    if !all_tables.is_empty() {
        let _ = writeln!(text, "\n表格（{} 个）：", all_tables.len());
        for (t, at) in all_tables.iter().take(50) {
            let caption = caption_of(t, *at)
                .map(|c| format!("，表题「{}」", snippet(&c, 40)))
                .unwrap_or_default();
            let _ = writeln!(
                text,
                "- 表格 {}：{}起，{} 行 {} 列{}{caption}，第一行「{}」",
                t.index,
                at.map_or_else(|| format!("第 {} 段", t.paragraph), |a| a.label.clone()),
                t.rows,
                t.cols,
                if t.nested {
                    "（在别的表格里）"
                } else {
                    ""
                },
                snippet(&t.first_row, 40)
            );
        }
        if all_tables.len() > 50 {
            let _ = writeln!(text, "……还有 {} 个没列。", all_tables.len() - 50);
        }
        text.push_str("用户说的「表 N」是表题里的号，改表时 word_table 的 table 写这里的「表格 N」、was 写表题开头。\n");
    }
    if !pics.images.is_empty() {
        let _ = writeln!(text, "\n图片（{} 张）：", pics.images.len());
        for i in pics.images.iter().take(50) {
            let _ = writeln!(text, "- {}", crate::images::line(i));
        }
        if pics.images.len() > 50 {
            let _ = writeln!(
                text,
                "……还有 {} 张没列（data.images 里全有）。",
                pics.images.len() - 50
            );
        }
        let mut others = Vec::new();
        for (n, what) in [
            (pics.charts, "图表"),
            (pics.smartart, "SmartArt"),
            (pics.objects, "嵌入对象"),
        ] {
            if n > 0 {
                others.push(format!("{what} {n} 个"));
            }
        }
        if !others.is_empty() {
            let _ = writeln!(
                text,
                "另有{}（不算图片，word_image 不改）。",
                others.join("、")
            );
        }
        text.push_str("换、插、删图片用 word_image（image 写「图片 N」的 N，was 写图题开头；用户说的「图 N」是图题里的号）。\n");
    }
    // 题注、书签、交叉引用、超链接：没有的不列
    let (refs_text, refs_data) = crate::refs::outline_sections(&st).map_err(tool_error)?;
    text.push_str(&refs_text);
    let _ = writeln!(
        text,
        "\n别的：图片 {} 处，公式 {math} 段，脚注 {} 条，尾注 {} 条，批注 {} 条，页眉页脚 {} 个。",
        o.figures, c.footnotes, c.endnotes, c.comments, c.headers
    );
    if c.revisions > 0 {
        let _ = writeln!(
            text,
            "有修订 {} 条（还没接受或拒绝）：word_read 的修订一节列出，word_revise 接受或拒绝。",
            c.revisions
        );
    }
    if !styles.is_empty() {
        let _ = writeln!(
            text,
            "\n样式用量（段数最多的 {} 个）：",
            styles.len().min(12)
        );
        for s in styles.iter().take(12) {
            let _ = writeln!(
                text,
                "- {}：{} 段{}",
                s.name,
                s.count,
                if s.in_table > 0 {
                    format!("（表格里 {} 段）", s.in_table)
                } else {
                    String::new()
                }
            );
        }
    }
    text.push_str("\n从某一段读起：word_read 的 from 写段落编号（标题前方括号里的数）。");

    let mut data = json!({
        "format": opened.format(),
        "paragraphs": o.paragraphs.len(),
        "chars": chars,
        "headings": headings.iter().map(|p| json!({
            "para": p.para,
            "level": p.heading,
            "text": p.plain,
            "style": p.style,
        })).collect::<Vec<_>>(),
        "headings_total": all_headings.len(),
        "sections": o.sections.iter().zip(&span).map(|(s, (a, b))| json!({
            "index": s.index,
            "first": a,
            "last": b,
            "paper": paper(s.width_twips, s.height_twips),
            "width_twips": s.width_twips,
            "height_twips": s.height_twips,
            "paragraphs": s.paragraphs,
            "chars": s.chars,
        })).collect::<Vec<_>>(),
        "tables": all_tables.iter().map(|(t, at)| {
            let mut v = table_json(t, caption_of(t, *at));
            if let Some(at) = at {
                v["container"] = json!(at.spot.container);
                v["where"] = json!(at.label);
                if t.section == 0 {
                    // 脚注、尾注：引用它的那一节
                    v["section"] = json!(section_of(r, &o, at));
                }
            }
            v
        }).collect::<Vec<_>>(),
        "styles": styles.iter().map(|s| json!({
            "id": s.id,
            "name": s.name,
            "count": s.count,
            "chars": s.chars,
            "in_table": s.in_table,
        })).collect::<Vec<_>>(),
        "figures": o.figures,
        "math": math,
        "footnotes": c.footnotes,
        "endnotes": c.endnotes,
        "comments": c.comments,
        "headers": c.headers,
        "revisions": c.revisions,
        "pages_hint": o.pages_hint,
    });
    if !pics.images.is_empty() {
        data["images"] = json!(pics.images);
        data["charts"] = json!(pics.charts);
        data["smartart"] = json!(pics.smartart);
        data["objects"] = json!(pics.objects);
    }
    for (k, v) in refs_data {
        data[k] = v;
    }
    Ok(Output {
        text,
        data,
        ..Output::default()
    })
}

pub(super) fn word_find(
    _: &(),
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let paras = match args["paras"].as_str().map(str::trim) {
        Some(s) if !s.is_empty() => {
            Some(find::paras(s).map_err(|e| tool_error_in("word_find", e))?)
        }
        _ => None,
    };
    let scope = Scope {
        parts: parts(args),
        paras,
    };
    let query: Query =
        serde_json::from_value(args.clone()).map_err(|_| ToolError::of("bad_args"))?;
    let (opened, _) = load(args, ctx)?;
    let found = opened
        .find(&query, &scope, ctx.cancel)
        .map_err(|e| tool_error_in("word_find", e))?;
    let mut text = String::new();
    if opened.format() != Format::Docx {
        let _ = writeln!(text, "〔{}〕", kind_line(&opened));
    }
    text += &match (found.total, found.hits.first().map(|h| h.how)) {
        (0, _) => "没有找到。换个说法、少几个词，或去掉范围再试。".to_string(),
        (total, Some(Match::Words)) => {
            format!("整句没有找到，按词找到 {total} 处（几个词在同一段）：")
        }
        (total, _) => format!("找到 {total} 处："),
    };
    let flat = |s: &str| s.replace(['\n', '\t'], " ");
    for hit in &found.hits {
        let _ = write!(
            text,
            "\n- {}：{}**{}**{}",
            hit.location.label,
            flat(&hit.before),
            flat(&hit.matched),
            flat(&hit.after)
        );
    }
    if found.truncated && !found.hits.is_empty() {
        let _ = write!(
            text,
            "\n\n一共 {} 处，只列了前 {} 处。",
            found.total,
            found.hits.len()
        );
    }
    let revised = opened.document().map_or(0, |d| {
        crate::revisions::scan(d.package(), d.main_part()).map_or(0, |s| s.len())
    });
    if revised > 0 {
        let _ = write!(
            text,
            "\n\n文档里有修订 {revised} 条：找的是全部接受以后的字，删掉的字找不到，要看用 word_read 的修订一节。"
        );
    }
    if found.total > 0 {
        let _ = write!(text, "\n\n{DATA_NOTE}");
    }
    let data = serde_json::to_value(&found).map_err(|_| ToolError::of("internal"))?;
    Ok(Output {
        text,
        data,
        ..Output::default()
    })
}

/// 按排序后的相对位置逐文件算 SHA256，再合并各摘要，兼容已有的 Pages 续取标记。
fn pages_digest(
    path: &std::path::Path,
    cancel: &engine_core::Cancel,
    mut left: u64,
) -> Result<[u8; 32], ToolError> {
    use sha2::{Digest, Sha256};
    let mut entries = 0;
    let mut dirs = vec![path.to_owned()];
    let mut files = vec![];
    while let Some(dir) = dirs.pop() {
        cancel.check()?;
        for entry in std::fs::read_dir(dir).map_err(|_| ToolError::of("file"))? {
            cancel.check()?;
            entries += 1;
            if entries > 100_000 {
                return Err(ToolError::of("too_large"));
            }
            let entry = entry.map_err(|_| ToolError::of("file"))?;
            let ty = entry.file_type().map_err(|_| ToolError::of("file"))?;
            if ty.is_dir() {
                dirs.push(entry.path());
            } else if ty.is_file() {
                files.push(entry.path());
            }
        }
    }
    files.sort();
    let mut digest = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    for item in files {
        cancel.check()?;
        let mut file = std::fs::File::open(item).map_err(|_| ToolError::of("file"))?;
        let mut part = Sha256::new();
        loop {
            cancel.check()?;
            let n = std::io::Read::read(&mut file, &mut buf).map_err(|_| ToolError::of("file"))?;
            if n == 0 {
                break;
            }
            left = left
                .checked_sub(n as u64)
                .ok_or_else(|| ToolError::of("too_large"))?;
            part.update(&buf[..n]);
        }
        digest.update(part.finalize());
    }
    Ok(digest.finalize().into())
}
#[test]
fn pages_budget() {
    let dir = std::env::temp_dir().join(format!("engine-pages-{}.pages", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("media"), [0; 1025]).unwrap();
    let cancel = engine_core::Cancel::new();
    let e = pages_digest(&dir, &cancel, 1024).unwrap_err();
    let bytes = std::fs::read(dir.join("media")).unwrap();
    use sha2::{Digest, Sha256};
    assert_eq!(
        &pages_digest(&dir, &cancel, 1025).unwrap()[..],
        &Sha256::digest(Sha256::digest(bytes))[..]
    );
    cancel.cancel();
    assert_eq!(
        pages_digest(&dir, &cancel, 1025).unwrap_err().kind,
        "cancelled"
    );
    std::fs::remove_file(dir.join("media")).unwrap();
    std::fs::remove_dir(dir).unwrap();
    assert_eq!(e.kind, "too_large");
}
