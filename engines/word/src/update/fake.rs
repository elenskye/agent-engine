//! 假 Word（feature `samples`）：清单的例子和 `tests/update.rs` 用，不开真的 Word。
//!
//! [`fake_save`] 模拟 Word 更新、另存：引擎能算的域照 `fields::refresh` 算；页码类的写固定的数（PAGE 1、PAGEREF 1、
//! NUMPAGES 和 SECTIONPAGES 写总页数）、日期写「2026/12/9」；目录照标题（`\c` 的照开头是那个标签的段）重写成 Word 的样子
//! （「目录 N」样式、超链接、`_Toc` 书签、PAGEREF）。顺便像 Word 一样改写别处：样式 id 按名字换成英文的（toc 1 → TOC1），
//! 没有的目录样式补上，`fldSimple` 改成复杂域，域代码拆成两个 run，书签 id 重编，正文根上声明 w14 并标成可忽略，
//! 没属性的段加 rsid。页数：1 + 分页符 + 段前分页 + 分节。

use std::collections::{BTreeMap, HashMap};

use super::scan::{self, Kind, word_of};
use super::{Job, Saved, Word};
use crate::document::Document;
use crate::patch::{Patch, Rels, splice};
use crate::read::{Parts, ReadOptions, View};
use crate::{Cancel, Error, NS_W, Result};

/// 假 Word
pub struct FakeWord;

impl Word for FakeWord {
    fn update(&self, copy: &[u8], ext: &str, job: &Job, cancel: &Cancel) -> Result<Saved> {
        cancel.check()?;
        if ext != "docx" {
            return Err(Error::Unsupported("假 Word 只会 .docx".into()));
        }
        let pages = pages_of(copy)?;
        let mut saved = Saved {
            pages,
            section_ends: vec![pages],
            words: Some(0),
            ..Saved::default()
        };
        if job.save {
            saved.updated = Some(fake_save(copy, job.toc, job.fields)?);
        }
        Ok(saved)
    }
}

const W14: &str = "http://schemas.microsoft.com/office/word/2010/wordml";
const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";

/// 页数：1 + 分页符 + 段前分页 + 分节
pub fn pages_of(bytes: &[u8]) -> Result<usize> {
    let doc = Document::open(bytes)?;
    let src = doc.package().get_str(doc.main_part())?;
    let n = src.matches("w:type=\"page\"").count()
        + src.matches("<w:pageBreakBefore/>").count()
        + src.matches("<w:sectPr").count().saturating_sub(1);
    Ok(1 + n)
}

/// 模拟 Word 更新后另存（见模块开头）
pub fn fake_save(bytes: &[u8], toc: bool, fields: bool) -> Result<Vec<u8>> {
    let pages = pages_of(bytes)?;
    let mut doc = Document::open(bytes)?;
    if fields {
        let r = crate::fields::refresh(&doc)?;
        if !r.bytes.is_empty() {
            doc = Document::open(&r.bytes)?;
        }
    }
    let main = doc.main_part().to_string();
    let src = doc.package().get_str(&main)?;
    let s = scan::scan(&src)?;
    let reading = doc.read(&ReadOptions {
        from: 1,
        limit: usize::MAX,
        max_chars: usize::MAX,
        parts: Parts::BODY,
        view: View::Plain,
    })?;
    let mut patches: Vec<Patch> = Vec::new();
    let mut marks: BTreeMap<usize, String> = BTreeMap::new();
    let mut seq = 0usize;
    for (i, f) in s.fields.iter().enumerate() {
        if f.parent.is_some() || !matches!(f.kind, Kind::Complex) {
            continue;
        }
        let word = word_of(&f.code);
        let (Some(sep), Some(end)) = (&f.sep, &f.end) else {
            continue;
        };
        if word == "TOC" && toc {
            let (Some(a), Some(b)) = (f.begin_para(), f.end_para()) else {
                continue;
            };
            let (pa, pb) = (&s.paras[a], &s.paras[b]);
            if pa.parent != pb.parent {
                continue;
            }
            let entries = toc_entries(&f.code, &reading);
            // 最后一段带着的分节属性照留（Word 也留着，属性的写法会变）
            let tail = &src[pb.start..pb.end];
            let sect = tail.find("<w:sectPr").and_then(|i| {
                tail[i..].find("</w:sectPr>").map(|j| {
                    tail[i..i + j + 11].replacen("<w:sectPr", "<w:sectPr w:rsidR=\"00FA4E01\"", 1)
                })
            });
            let mut x = String::new();
            let n = entries.len().max(1);
            for k in 0..n {
                let first = k == 0;
                let last = k + 1 == n;
                let (level, text, para) = entries.get(k).cloned().unwrap_or((
                    1,
                    "未找到目录项。".to_string(),
                    usize::MAX,
                ));
                let name = format!("_Toc9{:08}", 10_000 + seq);
                seq += 1;
                x.push_str(&format!(
                    "<w:p w14:paraId=\"7A{:06X}\"><w:pPr><w:pStyle w:val=\"TOC{level}\"/><w:tabs><w:tab w:val=\"right\" w:leader=\"dot\" w:pos=\"8296\"/></w:tabs><w:rPr><w14:ligatures w14:val=\"standardContextual\"/></w:rPr>{}</w:pPr>",
                    seq,
                    if last { sect.as_deref().unwrap_or("") } else { "" }
                ));
                if first {
                    x.push_str(&format!(
                        "<w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText xml:space=\"preserve\">{}</w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r>",
                        crate::xml::escape_text(&f.code)
                    ));
                }
                if para == usize::MAX {
                    x.push_str(&format!(
                        "<w:r><w:t>{}</w:t></w:r>",
                        crate::xml::escape_text(&text)
                    ));
                } else {
                    marks.insert(para, name.clone());
                    x.push_str(&format!(
                        "<w:hyperlink w:anchor=\"{name}\" w:history=\"1\"><w:r><w:rPr><w:rStyle w:val=\"Hyperlink\"/><w:noProof/></w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r><w:r><w:rPr><w:noProof/></w:rPr><w:tab/></w:r><w:r><w:rPr><w:noProof/></w:rPr><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:rPr><w:noProof/></w:rPr><w:instrText xml:space=\"preserve\"> PAGEREF {name} \\h </w:instrText></w:r><w:r><w:rPr><w:noProof/></w:rPr><w:fldChar w:fldCharType=\"separate\"/></w:r><w:r><w:rPr><w:noProof/></w:rPr><w:t>1</w:t></w:r><w:r><w:rPr><w:noProof/></w:rPr><w:fldChar w:fldCharType=\"end\"/></w:r></w:hyperlink>",
                        crate::xml::escape_text(&text)
                    ));
                }
                if last {
                    x.push_str("<w:r><w:fldChar w:fldCharType=\"end\"/></w:r>");
                }
                x.push_str("</w:p>");
            }
            patches.push(Patch {
                range: (pa.start, pb.end),
                text: x,
                seq: i,
            });
            continue;
        }
        if !fields || word == "TOC" {
            continue;
        }
        let value = match word.as_str() {
            "PAGE" | "PAGEREF" => "1".to_string(),
            "NUMPAGES" | "SECTIONPAGES" => pages.to_string(),
            "DATE" | "TIME" | "PRINTDATE" | "SAVEDATE" | "CREATEDATE" => "2026/12/9".to_string(),
            _ => continue,
        };
        if !sep.alone || !end.alone || sep.para != end.para || sep.parent != end.parent {
            continue;
        }
        patches.push(Patch {
            range: (sep.run.1, end.run.0),
            text: format!("<w:r><w:t>{value}</w:t></w:r>"),
            seq: i,
        });
    }
    // 标题段加 _Toc 书签
    let mut id = 900_000;
    for (p, name) in &marks {
        let Some(para) = s.paras.get(p - 1) else {
            continue;
        };
        if patches
            .iter()
            .any(|x| x.range.0 <= para.start && para.end <= x.range.1)
        {
            continue;
        }
        let close = if para.close > para.start {
            para.close
        } else {
            para.end
        };
        patches.push(Patch {
            range: (para.content, para.content),
            text: format!("<w:bookmarkStart w:id=\"{id}\" w:name=\"{name}\"/>"),
            seq: usize::MAX - 1,
        });
        patches.push(Patch {
            range: (close, close),
            text: format!("<w:bookmarkEnd w:id=\"{id}\"/>"),
            seq: usize::MAX,
        });
        id += 1;
    }
    let mut pkg = doc.package().clone();
    let mut main_xml = splice(&src, patches);
    main_xml = declare_w14(&main_xml);
    pkg.set(&main, main_xml.into_bytes());
    // 样式 id 换成英文的，补目录样式
    let styles = Rels::of(&doc, &main).by_type("styles").map(str::to_string);
    let mut renames: HashMap<String, String> = HashMap::new();
    if let Some(sp) = &styles {
        let xml = pkg.get_str(sp)?;
        let (fixed, map) = rename_styles(&xml);
        renames = map;
        pkg.set(sp, add_toc_styles(&fixed).into_bytes());
    }
    let names: Vec<String> = pkg.names().iter().map(|n| n.to_string()).collect();
    for name in names {
        if !name.ends_with(".xml") || !name.starts_with("word/") {
            continue;
        }
        let xml = pkg.get_str(&name)?;
        let mut x = rewrite_refs(&xml, &renames);
        x = simple_to_complex(&x);
        x = split_instr(&x);
        x = renumber_bookmarks(&x);
        x = x.replace("<w:p>", "<w:p w:rsidR=\"00FA4E01\">");
        if x != xml {
            pkg.set(&name, x.into_bytes());
        }
    }
    pkg.write()
}

/// 目录的条目：(级别, 字, 段落编号)
fn toc_entries(code: &str, reading: &crate::read::Reading) -> Vec<(u8, String, usize)> {
    let toks: Vec<&str> = code.split_whitespace().collect();
    let label = toks
        .iter()
        .position(|t| t.eq_ignore_ascii_case("\\c"))
        .and_then(|i| toks.get(i + 1))
        .map(|t| t.trim_matches('"').to_string());
    let max = toks
        .iter()
        .position(|t| t.eq_ignore_ascii_case("\\o"))
        .and_then(|i| toks.get(i + 1))
        .and_then(|t| t.trim_matches('"').split('-').nth(1)?.parse::<u8>().ok())
        .unwrap_or(3);
    reading
        .paras
        .iter()
        .filter(|p| !p.copy)
        .filter(|p| match &label {
            Some(l) => p.plain.starts_with(l.as_str()) && !p.plain.contains("TOC"),
            None => p.heading > 0 && p.heading <= max,
        })
        .map(|p| (p.heading.max(1), p.plain.clone(), p.para))
        .collect()
}

/// 正文根上声明 w14、mc 并把 w14 标成可忽略（Word 存的都有）
fn declare_w14(xml: &str) -> String {
    let Some(at) = xml.find("<w:document") else {
        return xml.to_string();
    };
    let end = at + xml[at..].find('>').unwrap_or(0);
    let tag = &xml[at..end];
    let mut add = String::new();
    if !tag.contains("xmlns:w14=") {
        add.push_str(&format!(" xmlns:w14=\"{W14}\""));
    }
    if !tag.contains("xmlns:mc=") {
        add.push_str(&format!(" xmlns:mc=\"{MC}\""));
    }
    if !tag.contains("mc:Ignorable=") {
        add.push_str(" mc:Ignorable=\"w14\"");
    }
    let mut out = xml.to_string();
    out.insert_str(end, &add);
    out
}

/// Word 的写法：名字的每个词首字母大写、去掉空格（toc → TOC）；名字里有非 ASCII 的不换
fn english_id(name: &str) -> Option<String> {
    if !name.is_ascii() || name.trim().is_empty() {
        return None;
    }
    Some(
        name.split_whitespace()
            .map(|w| {
                if w.eq_ignore_ascii_case("toc") {
                    "TOC".to_string()
                } else {
                    let mut c = w.chars();
                    c.next()
                        .map(|f| f.to_ascii_uppercase().to_string() + c.as_str())
                        .unwrap_or_default()
                }
            })
            .collect(),
    )
}

/// 样式 id 换成英文的：交回新的 styles.xml 和 旧 id → 新 id
fn rename_styles(xml: &str) -> (String, HashMap<String, String>) {
    let mut map = HashMap::new();
    let Ok(doc) = roxmltree::Document::parse(xml) else {
        return (xml.to_string(), map);
    };
    let mut taken: Vec<String> = Vec::new();
    for n in doc
        .descendants()
        .filter(|n| n.has_tag_name((NS_W, "style")))
    {
        let id = n.attribute((NS_W, "styleId")).unwrap_or("").to_string();
        let name = n
            .children()
            .find(|c| c.has_tag_name((NS_W, "name")))
            .and_then(|c| c.attribute((NS_W, "val")))
            .unwrap_or("");
        let mut new = english_id(name).unwrap_or_else(|| id.clone());
        let base = new.clone();
        let mut k = 1;
        while taken.iter().any(|t| t.eq_ignore_ascii_case(&new)) {
            new = format!("{base}{k}");
            k += 1;
        }
        taken.push(new.clone());
        if new != id {
            map.insert(id, new);
        }
    }
    (rewrite_refs(xml, &map), map)
}

/// 换掉样式 id（styleId 和各种引用的 w:val）
fn rewrite_refs(xml: &str, map: &HashMap<String, String>) -> String {
    if map.is_empty() {
        return xml.to_string();
    }
    let re = regex::Regex::new(
        r#"(<w:(?:pStyle|rStyle|tblStyle|basedOn|next|link) w:val=")([^"]*)(")|(w:styleId=")([^"]*)(")"#,
    )
    .expect("正则");
    re.replace_all(xml, |c: &regex::Captures| {
        let (pre, id, post) = match c.get(1) {
            Some(p) => (p.as_str(), &c[2], &c[3]),
            None => (&c[4], &c[5], &c[6]),
        };
        let id = map.get(id).map_or(id, String::as_str);
        format!("{pre}{id}{post}")
    })
    .into_owned()
}

/// 没有的「toc 1」–「toc 3」和「Hyperlink」补上
fn add_toc_styles(xml: &str) -> String {
    let mut add = String::new();
    for n in 1..=3 {
        if !xml.contains(&format!("w:styleId=\"TOC{n}\"")) {
            add.push_str(&format!(
                "<w:style w:type=\"paragraph\" w:styleId=\"TOC{n}\"><w:name w:val=\"toc {n}\"/><w:uiPriority w:val=\"39\"/><w:pPr><w:ind w:left=\"{}\"/></w:pPr></w:style>",
                (n - 1) * 420
            ));
        }
    }
    if !xml.contains("w:styleId=\"Hyperlink\"") {
        add.push_str("<w:style w:type=\"character\" w:styleId=\"Hyperlink\"><w:name w:val=\"Hyperlink\"/><w:rPr><w:color w:val=\"0563C1\"/><w:u w:val=\"single\"/></w:rPr></w:style>");
    }
    match xml.rfind("</w:styles>") {
        Some(at) => {
            let mut out = xml.to_string();
            out.insert_str(at, &add);
            out
        }
        None => xml.to_string(),
    }
}

/// `fldSimple` 改成复杂域（Word 存的时候就这样）
fn simple_to_complex(xml: &str) -> String {
    let open = regex::Regex::new(r#"<w:fldSimple w:instr="([^"]*)"[^>]*?(/?)>"#).expect("正则");
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(c) = open.captures(rest) {
        let m = c.get(0).expect("整个");
        out.push_str(&rest[..m.start()]);
        let begin = format!(
            "<w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText xml:space=\"preserve\">{}</w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r>",
            &c[1]
        );
        let end = "<w:r><w:fldChar w:fldCharType=\"end\"/></w:r>";
        let after = &rest[m.end()..];
        if &c[2] == "/" {
            out.push_str(&begin);
            out.push_str(end);
            rest = after;
            continue;
        }
        // 里面不套 fldSimple 的才改
        match after.find("</w:fldSimple>") {
            Some(e) if !after[..e].contains("<w:fldSimple") => {
                out.push_str(&begin);
                out.push_str(&after[..e]);
                out.push_str(end);
                rest = &after[e + "</w:fldSimple>".len()..];
            }
            _ => {
                out.push_str(m.as_str());
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// 域代码拆成两个 run（Word 常这样存）
fn split_instr(xml: &str) -> String {
    let re = regex::Regex::new(
        r#"<w:r><w:instrText xml:space="preserve">( ?[A-Za-z=]+)( [^<]+)</w:instrText></w:r>"#,
    )
    .expect("正则");
    re.replace_all(xml, |c: &regex::Captures| {
        format!(
            "<w:r><w:instrText xml:space=\"preserve\">{}</w:instrText></w:r><w:r><w:instrText xml:space=\"preserve\">{}</w:instrText></w:r>",
            &c[1], &c[2]
        )
    })
    .into_owned()
}

/// 书签的 w:id 都加 1000（Word 存的时候重编）
fn renumber_bookmarks(xml: &str) -> String {
    let re = regex::Regex::new(r#"(<w:bookmark(?:Start|End) w:id=")(\d+)(")"#).expect("正则");
    re.replace_all(xml, |c: &regex::Captures| {
        let n: u64 = c[2].parse().unwrap_or(0);
        format!("{}{}{}", &c[1], n + 1000, &c[3])
    })
    .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_like_word() {
        assert_eq!(english_id("toc 1").as_deref(), Some("TOC1"));
        assert_eq!(english_id("heading 2").as_deref(), Some("Heading2"));
        assert_eq!(english_id("正文"), None);
        assert_eq!(
            simple_to_complex(
                r#"<w:fldSimple w:instr=" PAGE "><w:r><w:t>3</w:t></w:r></w:fldSimple>"#
            ),
            "<w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText xml:space=\"preserve\"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r><w:r><w:t>3</w:t></w:r><w:r><w:fldChar w:fldCharType=\"end\"/></w:r>"
        );
    }
}
