//! 借本机 Word 更新目录、页码和域（`word_update`，`docs/decisions.md`「借本机 Word 和 Pages」）。
//!
//! 副本放进 core 的槽位（`engine_core::office`），Word 打开、更新、数页数、存回；引擎只把**结果**搬回原件的字节
//! （`graft`：目录整段、别的域的结果 run），别的部件、段落、run 逐字节不动；对不上的不搬、列出来。搬完用另一条路
//! 核对（`check`），不过报 `verify_failed`。.doc、.rtf、.odt 没有原件可搬：Word 先原样另存一份 .docx 当底，
//! 更新后再存一份，照样搬（交的是 Word 存的整份）。
//!
//! ```ignore
//! let out = update::run(&bytes, &update::Options::default(), &update::LocalWord, &cancel)?;
//! out.bytes;      // 新文件（Some），what 为空时 None
//! out.pages;      // Word 数的总页数
//! ```
//!
//! Word 这一步是 [`Word`]：本机的是 [`LocalWord`]，测试用 `fake::FakeWord`（feature `samples`）。

mod check;
#[cfg(feature = "samples")]
pub mod fake;
mod frag;
mod graft;
mod scan;
mod word;

use engine_core::Cancel;
use serde::Serialize;

use crate::document::Document;
use crate::error::Format;
use crate::package::Package;
use crate::{Error, Result};

pub use graft::{FieldChange, Skipped, TocChange, VOLATILE};
pub use word::LocalWord;

/// 更新什么
#[derive(Clone, Debug)]
pub struct Options {
    /// 目录（含图表目录）
    pub toc: bool,
    /// 别的域（页码、交叉引用、题注编号……）
    pub fields: bool,
    /// 不搬的域种类（大写，如 DATE）；默认 [`VOLATILE`]
    pub skip: Vec<String>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            toc: true,
            fields: true,
            skip: VOLATILE.iter().map(|s| s.to_string()).collect(),
        }
    }
}

/// 交给 Word 做的
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Job {
    pub toc: bool,
    pub fields: bool,
    /// 存一份更新后的 .docx
    pub save: bool,
    /// 转格式：更新之前先原样另存一份 .docx（搬的底）
    pub base: bool,
}

/// Word 交回的
#[derive(Clone, Debug, Default)]
pub struct Saved {
    /// 更新后存的 .docx
    pub updated: Option<Vec<u8>>,
    /// 转格式时更新之前存的 .docx
    pub base: Option<Vec<u8>>,
    pub pages: usize,
    /// 每节最后一页的页码
    pub section_ends: Vec<usize>,
    /// Word 数的字数
    pub words: Option<usize>,
}

/// 借 Word 的那一步（测试换成假的）
pub trait Word {
    /// `copy` 是交给 Word 的副本（`ext` 是它的扩展名：docx、doc、rtf、odt）
    fn update(&self, copy: &[u8], ext: &str, job: &Job, cancel: &Cancel) -> Result<Saved>;
}

/// 一节
#[derive(Clone, Debug, Serialize)]
pub struct Section {
    pub section: usize,
    /// 这一节几页（按最后一页的页码算：和上一节同一页开始的会重算那一页）
    pub pages: usize,
    pub last_page: usize,
}

/// 结果
#[derive(Debug, Default, Serialize)]
pub struct Outcome {
    /// 新文件；`what` 为空时没有
    #[serde(skip)]
    pub bytes: Option<Vec<u8>>,
    /// 搬的底（原件，或转格式时 Word 没更新就存的那份），给逐段对照用
    #[serde(skip)]
    pub base: Option<Vec<u8>>,
    pub pages: usize,
    pub sections: Vec<Section>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub words: Option<usize>,
    pub tocs: Vec<TocChange>,
    pub fields: Vec<FieldChange>,
    pub skipped: Vec<Skipped>,
    /// 前后一样、不用搬的
    pub same: usize,
    /// 按 `skip` 没搬的
    pub kept: usize,
    /// 页眉页脚里每页不同、没搬的（Word 显示时自己算）
    pub per_page: usize,
    /// 给目录加的标题书签
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub bookmarks: Vec<String>,
    /// 补进原件的样式
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub styles: Vec<String>,
    /// 从什么格式转成 .docx 的
    #[serde(skip_serializing_if = "Option::is_none")]
    pub converted: Option<Format>,
    pub warnings: Vec<String>,
}

/// 借 Word 更新（见模块开头）
pub fn run(bytes: &[u8], opts: &Options, word: &dyn Word, cancel: &Cancel) -> Result<Outcome> {
    run_tampered(bytes, opts, word, cancel, |_| {})
}

/// `tamper` 在核对之前动一下搬好的字节（测试核对用，不是给调用方的）
#[doc(hidden)]
pub fn run_tampered(
    bytes: &[u8],
    opts: &Options,
    word: &dyn Word,
    cancel: &Cancel,
    tamper: impl Fn(&mut Vec<u8>),
) -> Result<Outcome> {
    let format = crate::sniff(bytes);
    let mut converted_directly = None;
    let (ext, copy, converted) = match format {
        Format::Docx => {
            let doc = Document::open(bytes)?;
            if (opts.toc || opts.fields) && doc.package().is_strict() {
                if doc.package().strict_error.as_deref() == Some("") {
                    let regular = doc.package().write()?;
                    crate::verify::strict::check(bytes, &regular)?;
                    let copy = for_word(&regular)?;
                    converted_directly = Some(regular);
                    ("docx", copy, None)
                } else {
                    ("docx", for_word(bytes)?, Some(format))
                }
            } else {
                ("docx", for_word(bytes)?, None)
            }
        }
        Format::Doc => {
            if doc_macros(bytes) {
                return Err(Error::Unsupported(
                    "这份 .doc 带宏，不交给 Word 打开：请用户在 Word 里另存成不带宏的 .docx 再给你"
                        .into(),
                ));
            }
            ("doc", bytes.to_vec(), Some(format))
        }
        Format::Rtf => ("rtf", bytes.to_vec(), Some(format)),
        Format::Odt => ("odt", bytes.to_vec(), Some(format)),
        Format::Encrypted => return Err(Error::Locked),
        Format::Pages => {
            return Err(Error::Unsupported(
                "Pages 文稿请用户先在 Pages 里导出成 Word（.docx）再更新".into(),
            ));
        }
        found => return Err(Error::NotDocx { found }),
    };
    cancel.check()?;
    let save = opts.toc || opts.fields;
    let job = Job {
        toc: opts.toc,
        fields: opts.fields,
        save,
        base: save && converted.is_some(),
    };
    let saved = word.update(&copy, ext, &job, cancel)?;
    cancel.check()?;
    let mut out = Outcome {
        pages: saved.pages,
        sections: sections(&saved.section_ends),
        words: saved.words,
        converted,
        ..Outcome::default()
    };
    if !save {
        return Ok(out);
    }
    let updated = saved
        .updated
        .ok_or_else(|| Error::Internal("Word 没交回存好的文件".into()))?;
    let base_bytes = match converted {
        None => converted_directly.unwrap_or_else(|| bytes.to_vec()),
        Some(_) => saved
            .base
            .ok_or_else(|| Error::Internal("Word 没交回转好的文件".into()))?,
    };
    let base = Document::open(&base_bytes)?;
    if converted == Some(Format::Docx)
        && (base.package().is_strict() || base.text()? != Document::open(bytes)?.text()?)
    {
        return Err(Error::VerifyFailed("Word 另存 Strict 后正文不符".into()));
    }
    let new = Document::open(&updated)?;
    let g = graft::graft(
        &base,
        &new,
        &graft::Opts {
            toc: opts.toc,
            fields: opts.fields,
            skip: opts
                .skip
                .iter()
                .map(|s| s.trim().to_ascii_uppercase())
                .collect(),
        },
    )?;
    cancel.check()?;
    // 什么都没搬：交回原件的字节（不重新打包）
    let mut result = if g.expect.changed.is_empty() && g.expect.styles.is_none() {
        base_bytes.clone()
    } else {
        g.bytes
    };
    tamper(&mut result);
    check::verify(&base_bytes, &result, &g.expect).map_err(Error::VerifyFailed)?;
    if converted.is_some() {
        let doc = Document::open(&result)?;
        if crate::preview::read_all(&doc)?.paras.is_empty() {
            return Err(Error::VerifyFailed("转出来的文件读不出段落".into()));
        }
    }
    if opts.fields {
        out.warnings
            .extend(compare_with_engine(&base, &g.fields, &g.skipped));
    }
    out.tocs = g.tocs;
    out.fields = g.fields;
    out.skipped = g.skipped;
    out.same = g.same;
    out.kept = g.kept;
    out.per_page = g.per_page;
    out.bookmarks = g.bookmarks;
    out.styles = g.styles;
    out.bytes = Some(result);
    out.base = Some(base_bytes);
    Ok(out)
}

fn sections(ends: &[usize]) -> Vec<Section> {
    let mut prev = 0;
    ends.iter()
        .enumerate()
        .map(|(i, &e)| {
            let pages = if e >= prev { (e - prev).max(1) } else { 1 };
            let pages = if i == 0 { e.max(1) } else { pages };
            prev = e;
            Section {
                section: i + 1,
                pages,
                last_page: e,
            }
        })
        .collect()
}

/// 记号和它顶着的原地址
type Links = Vec<(String, String)>;

/// 地址里的记号：Word 会把远程模板的 `file:///` 写成 `file:////`，前面的斜杠不比
fn mark_of(url: &str) -> &str {
    url.strip_prefix("file:")
        .unwrap_or(url)
        .trim_start_matches('/')
}

/// 借 Word 另存前去掉的外链改指各不相同的记号，另存后按记号还原：Word 存盘会给关系重编号，照编号对不上。
fn mark_links(original: &Package, copy: &[u8]) -> Result<(Vec<u8>, Links)> {
    let mut quiet = Package::read(copy)?;
    let mut links = Links::new();
    for name in original.names() {
        let low = name.to_ascii_lowercase();
        if low.ends_with("vbaproject.bin") || low.ends_with("vbadata.xml") {
            return Err(Error::VerifyFailed("带宏的 Strict 文档另存会丢宏".into()));
        }
        if !low.ends_with(".rels") || original.get(name) == quiet.get(name) {
            continue;
        }
        let urls: std::collections::HashMap<_, _> = crate::package::relationships(original, name)
            .into_iter()
            .map(|(id, _, url, _)| (id, url))
            .collect();
        let mut xml = quiet.get_str(name)?;
        let tree = crate::outline::parse(&xml)?;
        let mut edits = Vec::new();
        for rel in tree.root_element().children().filter(|n| n.is_element()) {
            let Some(target) = rel
                .attribute_node("Target")
                .filter(|t| t.value() == engine_core::office::NOWHERE)
            else {
                continue;
            };
            let url = rel
                .attribute("Id")
                .and_then(|id| urls.get(id))
                .ok_or_else(|| Error::damaged("外链的关系对不上"))?;
            let mark = format!("{}-{}-end", engine_core::office::NOWHERE, links.len());
            edits.push((target.range_value(), mark.clone()));
            links.push((mark, url.clone()));
        }
        for (range, mark) in edits.into_iter().rev() {
            xml.replace_range(range, &mark);
        }
        quiet.set(name, xml.into_bytes());
    }
    if links.is_empty() {
        return Ok((copy.to_vec(), links));
    }
    Ok((quiet.write()?, links))
}

pub(crate) fn convert_strict(bytes: &[u8], word: &dyn Word, cancel: &Cancel) -> Result<Document> {
    let (copy, links) = mark_links(&Package::read(bytes)?, &for_word(bytes)?)?;
    let saved = word.update(
        &copy,
        "docx",
        &Job {
            fields: false,
            toc: false,
            save: false,
            base: true,
        },
        cancel,
    )?;
    cancel.check()?;
    let base = saved
        .base
        .ok_or_else(|| Error::Internal("Word 没交回常规文件".into()))?;
    if links.is_empty() {
        return Document::open(&base);
    }
    let mut result = Package::read(&base)?;
    let names: Vec<String> = result
        .names()
        .iter()
        .filter(|n| n.ends_with(".rels"))
        .map(|n| n.to_string())
        .collect();
    let mut found = vec![false; links.len()];
    for name in names {
        let mut xml = result.get_str(&name)?;
        let tree = crate::outline::parse(&xml)?;
        let mut edits = Vec::new();
        for rel in tree.root_element().children().filter(|n| n.is_element()) {
            let Some(target) = rel.attribute_node("Target") else {
                continue;
            };
            if let Some(k) = links
                .iter()
                .position(|(m, _)| mark_of(target.value()) == mark_of(m))
            {
                found[k] = true;
                let url = crate::xml::escape_attr(&links[k].1).replace('\'', "&apos;");
                edits.push((target.range_value(), url));
            }
        }
        for (range, url) in edits.into_iter().rev() {
            xml.replace_range(range, &url);
        }
        result.set(&name, xml.into_bytes());
    }
    let out = result.write()?;
    // 另读一遍：每个外链都在，记号一个不剩
    let checked = crate::verify::pkg::read(&out)?;
    let targets: std::collections::HashSet<String> = checked
        .names()
        .iter()
        .filter(|n| n.ends_with(".rels"))
        .flat_map(|n| crate::package::relationships(&checked, n))
        .filter(|r| r.3 == "External")
        .map(|r| r.2)
        .collect();
    if found.contains(&false)
        || links.iter().any(|(_, url)| !targets.contains(url))
        || targets
            .iter()
            .any(|t| mark_of(t).starts_with(mark_of(engine_core::office::NOWHERE)))
    {
        return Err(Error::VerifyFailed("Word 另存后外链对不上".into()));
    }
    Document::open(&out)
}

/// 交给 Word 的副本：去掉「打开时更新域」（`updateFields`、`dirty`，会弹框）、宏（`open -g` 打开的不受「强制禁用宏」管）、
/// 模板的类型（模板会被当成新文档打开，名字对不上）；外链图片、远程模板改指不存在的文件（不然 Word 打开就去取）。原件不动，搬回去的是原件的字节，宏照样留着
fn for_word(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut pkg = Package::read(bytes)?;
    let mut changed = crate::pages::without_dirty(&mut pkg)?;
    changed |= crate::pages::without_remote(&mut pkg)?;
    let names: Vec<String> = pkg.names().iter().map(|s| s.to_string()).collect();
    let re = regex::Regex::new(r"<(?:\w+:)?updateFields\b[^>]*/>").expect("正则");
    for name in &names {
        let low = name.to_ascii_lowercase();
        if low.ends_with("settings.xml") && low.starts_with("word/") {
            let xml = pkg.get_str(name)?;
            let quiet = re.replace_all(&xml, "").into_owned();
            if quiet != xml {
                pkg.set(name, quiet.into_bytes());
                changed = true;
            }
        }
        if low.ends_with("vbaproject.bin") || low.ends_with("vbadata.xml") {
            crate::patch::remove_part(&mut pkg, name)?;
            changed = true;
        }
    }
    let ct = crate::patch::CONTENT_TYPES;
    let types = pkg.get_str(ct)?;
    let plain = "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
    let mut fixed = types.clone();
    for other in [
        "application/vnd.ms-word.document.macroEnabled.main+xml",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml",
        "application/vnd.ms-word.template.macroEnabledTemplate.main+xml",
    ] {
        fixed = fixed.replace(other, plain);
    }
    if fixed != types {
        pkg.set(ct, fixed.into_bytes());
        changed = true;
    }
    if changed {
        // 关系里指着去掉的宏部件的那几条也去掉
        let doc = Document::open(&pkg.write()?)?;
        let main = doc.main_part().to_string();
        let rels = crate::patch::rels_path(&main);
        if let Ok(xml) = pkg.get_str(&rels) {
            let re = regex::Regex::new(
                r#"<Relationship\b[^>]*Type="[^"]*/(?:vbaProject|wordVbaData)"[^>]*/>"#,
            )
            .expect("正则");
            let x = re.replace_all(&xml, "").into_owned();
            if x != xml {
                pkg.set(&rels, x.into_bytes());
            }
        }
        return pkg.write();
    }
    Ok(bytes.to_vec())
}

/// .doc 里有没有宏（OLE 目录里的 Macros 存储、VBA 工程）
fn doc_macros(bytes: &[u8]) -> bool {
    ["Macros", "_VBA_PROJECT"].iter().any(|n| {
        let name: Vec<u8> = n.encode_utf16().flat_map(u16::to_le_bytes).collect();
        bytes.windows(name.len()).any(|w| w == name.as_slice())
    })
}

/// 引擎自己算得了的几种（`fields::refresh`）和 Word 算的比：不一样的提醒（供以后查）
fn compare_with_engine(base: &Document, moved: &[FieldChange], skipped: &[Skipped]) -> Vec<String> {
    let Ok(r) = crate::fields::refresh(base) else {
        return Vec::new();
    };
    let main = base.main_part();
    let kinds = ["SEQ", "REF", "NOTEREF", "STYLEREF"];
    let key = |para: Option<usize>, code: &str| (para, scan::norm(code));
    let error = |s: &str| s.starts_with("错误!") || s.starts_with("Error!");
    let mut out = Vec::new();
    let mut used = vec![false; moved.len()];
    for c in r.changes.iter().filter(|c| c.part == main) {
        if !kinds.contains(&scan::word_of(&c.code).as_str()) {
            continue;
        }
        let k = key(c.para, &c.code);
        if skipped
            .iter()
            .any(|s| s.part == main && key(s.para, &s.code) == k)
        {
            continue;
        }
        let word = match moved
            .iter()
            .enumerate()
            .find(|(i, m)| !used[*i] && m.part == main && key(m.para, &m.code) == k)
        {
            Some((i, m)) => {
                used[i] = true;
                m.after.clone()
            }
            None => c.before.clone(),
        };
        if word != c.after && !(error(&word) && error(&c.after)) {
            out.push((c.para, k.1, word, c.after.clone()));
        }
    }
    for (i, m) in moved.iter().enumerate() {
        if used[i] || m.part != main || !kinds.contains(&scan::word_of(&m.code).as_str()) {
            continue;
        }
        let k = key(m.para, &m.code);
        if r.pending
            .iter()
            .any(|p| p.part == main && key(p.para, &p.code) == k)
        {
            continue;
        }
        if !(error(&m.after) && error(&m.before)) {
            out.push((m.para, k.1, m.after.clone(), m.before.clone()));
        }
    }
    let n = out.len();
    let mut lines: Vec<String> = out
        .into_iter()
        .take(10)
        .map(|(p, code, word, engine)| {
            let at = p.map_or_else(String::new, |p| format!("第 {p} 段"));
            format!(
                "{at}「{code}」：Word 算的是「{word}」，引擎自己算是「{engine}」（照 Word 的搬了）"
            )
        })
        .collect();
    if n > 10 {
        lines.push(format!("和引擎自己算的不一样的还有 {} 处没列", n - 10));
    }
    lines
}

/// 转格式时交回的名字：去掉 .doc、.rtf、.odt，换成 .docx
pub(crate) fn docx_name(given: Option<&str>, file: &str) -> String {
    let base = file.rsplit(['/', '\\']).next().unwrap_or("");
    let raw = given
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(base);
    let raw = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let low = raw.to_ascii_lowercase();
    let stem = [".docx", ".doc", ".rtf", ".odt"]
        .iter()
        .find(|e| low.ends_with(*e))
        .map_or(raw, |e| &raw[..raw.len() - e.len()]);
    let stem: String = stem
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let stem = if stem.trim().is_empty() {
        "文档".to_string()
    } else {
        stem
    };
    format!("{stem}.docx")
}

#[cfg(feature = "samples")]
static FAKE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 工具包里的 `word_update` 改用假 Word（清单的例子、测试用，不开真的 Word）
#[cfg(feature = "samples")]
pub fn use_fake_word(on: bool) {
    FAKE.store(on, std::sync::atomic::Ordering::SeqCst);
}

/// 工具包用的 Word
pub(crate) fn word() -> &'static dyn Word {
    #[cfg(feature = "samples")]
    if FAKE.load(std::sync::atomic::Ordering::SeqCst) {
        return &fake::FakeWord;
    }
    &LocalWord
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_for_converted_files() {
        assert_eq!(docx_name(None, "/a/规范.doc"), "规范.docx");
        assert_eq!(docx_name(Some("新.RTF"), "x.rtf"), "新.docx");
        assert_eq!(docx_name(None, "b.odt"), "b.docx");
    }

    /// 交给 Word 更新的副本：不弹「要不要更新域」，不去取外面的图和模板；超链接照旧
    #[cfg(feature = "samples")]
    #[test]
    fn the_copy_stays_quiet_and_offline() {
        let remote = r#"TargetMode="External""#;
        let (doc, rels) = ("word/document.xml", "word/_rels/document.xml.rels");
        let mut pkg = Package::read(&crate::samples::build_images().write().unwrap()).unwrap();
        let xml = pkg.get_str(doc).unwrap().replacen(
            "<w:body>",
            r#"<w:body><w:p><w:fldSimple w:instr=" PAGE " w:dirty="true"><w:r><w:t>w:dirty="1"</w:t></w:r></w:fldSimple></w:p>"#,
            1,
        );
        pkg.set(doc, xml.into_bytes());
        let with = pkg.get_str(rels).unwrap().replace(
            "</Relationships>",
            &format!(r#"<Relationship Id="rIdWeb" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.org/a" {remote}/></Relationships>"#),
        );
        assert!(with.contains("fictional-image.png"));
        pkg.set(rels, with.into_bytes());
        let bytes = pkg.write().unwrap();
        for copy in [
            for_word(&bytes).unwrap(),
            crate::pages::prepared(&bytes).unwrap().1,
        ] {
            let copy = Package::read(&copy).unwrap();
            let xml = copy.get_str(doc).unwrap();
            assert!(xml.contains(r#"<w:fldSimple w:instr=" PAGE "><w:r><w:t>w:dirty="1"</w:t>"#));
            let after = copy.get_str(rels).unwrap();
            assert!(!after.contains("fictional-image.png"));
            assert!(after.contains(engine_core::office::NOWHERE));
            assert!(after.contains("https://example.org/a"));
        }
    }

    #[test]
    fn section_pages() {
        let s = sections(&[2, 3, 6, 48]);
        let p: Vec<usize> = s.iter().map(|s| s.pages).collect();
        assert_eq!(p, vec![2, 1, 3, 42]);
    }
}

#[cfg(test)]
mod strict_tests {
    use super::*;

    #[test]
    fn strict_restores_external_relationships() {
        struct Stub;
        impl Word for Stub {
            fn update(&self, copy: &[u8], ext: &str, job: &Job, _: &Cancel) -> Result<Saved> {
                assert_eq!(ext, "docx");
                assert!(job.base && !job.toc && !job.fields && !job.save);
                let mut pkg = Package::read(copy)?;
                let src = pkg.get_str("word/document.xml")?;
                assert!(src.contains("purl.oclc.org"));
                pkg.set(
                    "word/document.xml",
                    src.replace(
                        "http://purl.oclc.org/ooxml/wordprocessingml/main",
                        crate::NS_W,
                    )
                    .replace("18qu", "360")
                    .into_bytes(),
                );
                // Word 存盘会重编关系号
                let rels = "word/_rels/document.xml.rels";
                let x = pkg.get_str(rels)?;
                assert!(!x.contains("example.org"));
                let x = x
                    .replace("rId1\"", "rId9\"")
                    .replace("rId2\"", "rId1\"")
                    // 真 Word 会给远程模板多写一条斜杠
                    .replace(
                        "file:///engine-removed-link-1",
                        "file:////engine-removed-link-1",
                    );
                pkg.set(rels, x.into_bytes());
                Ok(Saved {
                    base: Some(pkg.write()?),
                    ..Saved::default()
                })
            }
        }
        let mut pkg = Package::new();
        pkg.set("[Content_Types].xml", b"<Types/>".to_vec());
        let src = r#"<w:document xmlns:w="http://purl.oclc.org/ooxml/wordprocessingml/main"><w:body><w:p><w:r><w:t>正文</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="18qu"/></w:sectPr></w:body></w:document>"#;
        pkg.set("word/document.xml", src.as_bytes().to_vec());
        let rels = "word/_rels/document.xml.rels";
        let image = |id: &str, url: &str| {
            format!(
                r#"<Relationship Id="{id}" Type="http://purl.oclc.org/ooxml/officeDocument/relationships/image" TargetMode="External" Target="{url}"/>"#
            )
        };
        let both = image("rId1", "https://example.org/a.png?x=1&amp;y=2")
            + &image("rId2", "https://example.org/b.png");
        pkg.set(
            rels,
            format!("<Relationships>{both}</Relationships>").into_bytes(),
        );
        let bytes = pkg.write().unwrap();
        let doc = convert_strict(&bytes, &Stub, &Cancel::new()).unwrap();
        assert!(!doc.package().is_strict());
        let got = doc.package().get_str(rels).unwrap();
        assert!(got.contains(&image("rId9", "https://example.org/a.png?x=1&amp;y=2")));
        assert!(got.contains(&image("rId1", "https://example.org/b.png")));
        assert_eq!(doc.text().unwrap().trim(), "正文");
    }

    /// 真 Word 另存以后外链图片、远程模板都还在（站主本机的 Strict 副本，只读）：
    ///   ENGINE_WORD_REAL=<放真实副本的目录> cargo test -p engine-word --features samples --lib strict_links_survive_word -- --ignored --nocapture
    #[test]
    #[ignore]
    fn strict_links_survive_word() {
        const REL: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";
        let (a, b, t) = (
            "https://example.org/a.png?x=1&y=2",
            "https://example.org/b.png",
            "https://example.org/base.dotx",
        );
        let root = std::env::var("ENGINE_WORD_REAL").unwrap();
        let mut done = 0;
        for file in std::fs::read_dir(format!("{root}/strict")).unwrap() {
            let path = file.unwrap().path();
            if path.extension().is_none_or(|e| e != "docx") {
                continue;
            }
            let mut pkg = Package::read(&std::fs::read(path).unwrap()).unwrap();
            let doc = "word/document.xml";
            let rels = "word/_rels/document.xml.rels";
            let picture = |id: &str, n: usize| {
                format!(
                    r#"<w:p><w:r><w:drawing><wp:inline xmlns:wp="http://purl.oclc.org/ooxml/drawingml/wordprocessingDrawing"><wp:extent cx="360000" cy="360000"/><wp:docPr id="{n}" name="p{n}"/><a:graphic xmlns:a="http://purl.oclc.org/ooxml/drawingml/main"><a:graphicData uri="http://purl.oclc.org/ooxml/drawingml/picture"><pic:pic xmlns:pic="http://purl.oclc.org/ooxml/drawingml/picture"><pic:nvPicPr><pic:cNvPr id="{n}" name="p{n}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip xmlns:r="{REL}" r:link="{id}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="360000" cy="360000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
                )
            };
            let xml = pkg.get_str(doc).unwrap();
            let at = xml.find("<w:body>").unwrap() + "<w:body>".len();
            let xml = format!(
                "{}{}{}{}",
                &xml[..at],
                picture("rIdA9", 90001),
                picture("rIdB9", 90002),
                &xml[at..]
            );
            pkg.set(doc, xml.into_bytes());
            let link = |id: &str, kind: &str, url: &str| {
                format!(
                    r#"<Relationship Id="{id}" Type="{REL}/{kind}" Target="{}" TargetMode="External"/>"#,
                    crate::xml::escape_attr(url)
                )
            };
            let xml = pkg.get_str(rels).unwrap().replace(
                "</Relationships>",
                &(link("rIdA9", "image", a) + &link("rIdB9", "image", b) + "</Relationships>"),
            );
            pkg.set(rels, xml.into_bytes());
            let xml = pkg.get_str("word/settings.xml").unwrap();
            let at = ["proofState", "mirrorMargins", "zoom", "settings"]
                .iter()
                .find_map(|k| {
                    let i = xml.find(&format!("<w:{k}"))?;
                    Some(i + xml[i..].find('>')? + 1)
                })
                .unwrap();
            let xml = format!(
                r#"{}<w:attachedTemplate xmlns:r="{REL}" r:id="rIdT9"/>{}"#,
                &xml[..at],
                &xml[at..]
            );
            pkg.set("word/settings.xml", xml.into_bytes());
            pkg.set(
                "word/_rels/settings.xml.rels",
                format!(
                    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{}</Relationships>"#,
                    link("rIdT9", "attachedTemplate", t)
                )
                .into_bytes(),
            );
            let bytes = pkg.write().unwrap();
            let out = convert_strict(&bytes, &LocalWord, &Cancel::new());
            let out = match out {
                Ok(out) => out,
                Err(e) => panic!("第 {} 份：{e} {:?}", done + 1, e.detail()),
            };
            let all: Vec<_> = out
                .package()
                .names()
                .iter()
                .filter(|n| n.ends_with(".rels"))
                .flat_map(|n| crate::package::relationships(out.package(), n))
                .collect();
            for (url, kind) in [(a, "/image"), (b, "/image"), (t, "/attachedTemplate")] {
                assert!(
                    all.iter().any(|r| r.2 == url && r.1.ends_with(kind)),
                    "{url}"
                );
            }
            assert!(!out.package().is_strict());
            let want = Document::open(&bytes).unwrap().text().unwrap();
            assert_eq!(want, out.text().unwrap());
            done += 1;
        }
        assert!(done > 0);
        println!("{done} 份");
    }
}
