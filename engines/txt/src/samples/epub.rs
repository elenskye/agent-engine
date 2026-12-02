//! EPUB 的生成样本（v0.3.0 Phase 1）：现拼，不放二进制。
//!
//! - 前三份照搬 Pith concept-engine 的 `fixture.rs`（v0.3.0 Phase 3 和 Pith 逐字对照用）：
//!   英文《国富论》第一篇第 1–3 章（Project Gutenberg #3300，公有领域，见 `samples/wealth/README.md`），
//!   EPUB 3（nav 目录 + page-list + `epub:type="pagebreak"`）和 EPUB 2（ncx + `page-map.xml`，页码表写拆分之前的文件名，
//!   正文拆成 `book1_split_00N.html`，和 calibre 拆过的企鹅版一样）两种拼法；中文是合成的片段（EPUB 2，ncx），带导读、旁注、注释。
//! - 其余是本仓库写的小书：ncx 的 pageList、正文里的分页锚点、EPUB 3 的脚注和各种块、混淆字体、加密正文、坏文件。
//! - 版权保护（v0.3.0 Phase 6）：照几种 DRM 在 `META-INF/` 里留下的样子拼（Adobe ADEPT、Readium LCP、Apple FairPlay、
//!   Kobo 这类不写 `encryption.xml` 的），密文是假的；外加只加密了图片的、Apple 的 META-INF 杂项加混淆字体的两份对照。

use std::io::Write;

use super::{Expect, Sample};
use crate::{Format, PageSource};

pub const EN_SOURCE: &str = include_str!("../../samples/wealth/en-book1-ch1-3.txt");
pub const ZH_SOURCE: &str = include_str!("../../samples/wealth/zh-synthetic.txt");

/// 英文样本每多少字放一个假分页点。
pub const PAGE_EVERY: usize = 1500;
/// 英文样本第一篇的标题在第几页。
pub const FIRST_PAGE: u32 = 101;

/// 英文样本的两种拼法。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flavor {
    Epub3,
    Epub2Split,
}

/// 全部 EPUB 样本。
pub(super) fn samples() -> Vec<Sample> {
    let ok = |name, bytes, page_source| Sample {
        name,
        bytes,
        expect: Expect {
            format: Some(Format::Epub),
            page_source,
            ..Expect::default()
        },
    };
    let err = |name, bytes, kind| Sample {
        name,
        bytes,
        expect: Expect {
            error: Some(kind),
            ..Expect::default()
        },
    };
    vec![
        ok(
            "wealth-en-epub3.epub",
            english_epub(Flavor::Epub3),
            Some(PageSource::Nav),
        ),
        ok(
            "wealth-en-epub2-split.epub",
            english_epub(Flavor::Epub2Split),
            Some(PageSource::PageMap),
        ),
        ok("wealth-zh-epub2.epub", chinese_epub(), None),
        ok("ncx-pagelist.epub", ncx_pagelist(), Some(PageSource::Ncx)),
        ok("anchors.epub", anchors(), Some(PageSource::Anchors)),
        ok("font-obfuscation.epub", font_obfuscation(), None),
        ok("apple-fonts.epub", apple_fonts(), None),
        ok("encrypted-images.epub", encrypted_images(), None),
        // 扩展名不对，看开头认出来
        ok(
            "sniff-epub",
            english_epub(Flavor::Epub3),
            Some(PageSource::Nav),
        ),
        err("encrypted.epub", encrypted(), "drm"),
        err("drm-readium-lcp.epub", readium_lcp(), "drm"),
        err("drm-apple-fairplay.epub", fairplay(), "drm"),
        err("drm-kobo.epub", kobo(), "drm"),
        err("broken.epub", broken(), "damaged"),
        err("no-container.epub", no_container(), "damaged"),
        err("empty-spine.epub", empty_spine(), "damaged"),
    ]
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// 罗马数字（大写）。
pub fn roman(n: u32) -> String {
    let table = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut n = n;
    let mut out = String::new();
    for (v, s) in table {
        while n >= v {
            out.push_str(s);
            n -= v;
        }
    }
    out
}

/// 拼压缩包：第一项是不压缩的 `mimetype`（EPUB 的规矩），其余 deflate。
struct Zip {
    w: zip::ZipWriter<std::io::Cursor<Vec<u8>>>,
}

impl Zip {
    fn new() -> Zip {
        let mut z = Zip::bare();
        z.stored("mimetype", b"application/epub+zip");
        z
    }

    /// 没有 `mimetype` 的压缩包。
    fn bare() -> Zip {
        Zip {
            w: zip::ZipWriter::new(std::io::Cursor::new(Vec::new())),
        }
    }

    fn stored(&mut self, name: &str, body: &[u8]) {
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        self.w.start_file(name, opts).expect("zip");
        self.w.write_all(body).expect("zip");
    }

    fn add(&mut self, name: &str, body: &str) {
        self.add_bytes(name, body.as_bytes());
    }

    fn add_bytes(&mut self, name: &str, body: &[u8]) {
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        self.w.start_file(name, opts).expect("zip");
        self.w.write_all(body).expect("zip");
    }

    fn finish(self) -> Vec<u8> {
        self.w.finish().expect("zip").into_inner()
    }
}

const CONTAINER: &str = r#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;

fn xhtml(title: &str, lang: &str, body: &str) -> String {
    format!(
        "<?xml version='1.0' encoding='utf-8'?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" xml:lang=\"{lang}\"><head><title>{}</title><link href=\"style.css\" rel=\"stylesheet\" type=\"text/css\"/></head>\n<body class=\"calibre\">\n{body}\n</body></html>",
        esc(title)
    )
}

// ---------- 照搬 Pith concept-engine `fixture.rs` 的三份 ----------

/// 英文样本的一章。
pub struct EnChapter {
    pub number: u32,
    pub title: String,
    pub paragraphs: Vec<String>,
}

/// 英文样本的篇名和三章（按 Glasgow 版分段：11 / 5 / 8 段）。
pub fn en_chapters() -> (String, Vec<EnChapter>) {
    let mut book_title = String::new();
    let mut chapters: Vec<EnChapter> = Vec::new();
    let mut section: Option<&str> = None;
    let mut pending_title = false;
    for block in EN_SOURCE.split("\n\n") {
        for line in block.lines().filter(|l| !l.trim().is_empty()) {
            if let Some(h) = line.strip_prefix("# ") {
                section = Some(if h.starts_with("BOOK") {
                    "book"
                } else {
                    "chapter"
                });
                if h.starts_with("CHAPTER") {
                    let n = match h.trim_start_matches("CHAPTER ").trim() {
                        "I" => 1,
                        "II" => 2,
                        _ => 3,
                    };
                    chapters.push(EnChapter {
                        number: n,
                        title: String::new(),
                        paragraphs: Vec::new(),
                    });
                }
                pending_title = true;
                continue;
            }
            match (section, pending_title) {
                (Some("book"), true) => {
                    book_title = line.trim().to_string();
                    pending_title = false;
                }
                (Some("chapter"), true) => {
                    if let Some(c) = chapters.last_mut() {
                        c.title = line.trim().to_string();
                    }
                    pending_title = false;
                }
                (Some("chapter"), false) => {
                    if let Some(c) = chapters.last_mut() {
                        c.paragraphs.push(line.trim().to_string());
                    }
                }
                _ => {}
            }
        }
    }
    (book_title, chapters)
}

/// 段落里插假分页点：返回 XHTML 片段。`budget` 是到下一个分页点还剩几个字，`page` 是现在的页。
fn with_breaks(text: &str, budget: &mut usize, page: &mut u32, flavor: Flavor) -> String {
    let mut out = String::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if *budget == 0 && chars[i] == ' ' {
            *page += 1;
            *budget = PAGE_EVERY;
            out.push(' ');
            out.push_str(&anchor(*page, flavor));
            i += 1;
            continue;
        }
        let c = chars[i];
        out.push_str(&esc(&c.to_string()));
        *budget = budget.saturating_sub(1);
        i += 1;
    }
    out
}

fn anchor(page: u32, flavor: Flavor) -> String {
    match flavor {
        Flavor::Epub3 => {
            format!("<span epub:type=\"pagebreak\" id=\"page_{page}\" title=\"{page}\"/>")
        }
        Flavor::Epub2Split => format!("<a id=\"page_{page}\"></a>"),
    }
}

/// 英文样本：书名页、目录、编者导言（合成）、第一篇第 1–3 章、注释（合成）。
pub fn english_epub(flavor: Flavor) -> Vec<u8> {
    let (book_title, chapters) = en_chapters();
    let mut z = Zip::new();
    z.add("META-INF/container.xml", CONTAINER);
    z.add("OEBPS/style.css", "p { text-indent: 1em; }");
    let mut files: Vec<(String, String, String)> = Vec::new(); // (文件名, 标题, 内容)
    let mut page = FIRST_PAGE;
    let mut budget = PAGE_EVERY;
    let mut pages: Vec<(u32, String, String)> = Vec::new(); // (页, 文件, id)
    let name = |base: &str, i: usize| match flavor {
        Flavor::Epub3 => format!("{base}{i}.xhtml"),
        Flavor::Epub2Split => format!("{base}_split_{i:03}.html"),
    };
    files.push((
        name("front", 0),
        "Contents".into(),
        "<h1>Contents</h1>\n<p class=\"toc\">Editor’s Introduction</p>\n<p class=\"toc\">Book I</p>\n<p class=\"toc\">Notes</p>".into(),
    ));
    files.push((
        name("front", 1),
        "Editor’s Introduction".into(),
        "<h1>Editor’s Introduction</h1>\n<p class=\"x1\">This synthetic introduction stands in for an editor’s essay. Smith regarded the division of labour as the great cause of improvement.</p>\n<p class=\"x1\">It is not part of Smith’s text and must never be quoted as the original.</p>".into(),
    ));
    let book_file = name("book1", 0);
    pages.push((page, book_file.clone(), format!("page_{page}")));
    files.push((
        book_file,
        "Book I".into(),
        format!(
            "<h2>{}BOOK I</h2>\n<h4><em>{}</em></h4>",
            anchor(page, flavor),
            esc(book_title.trim_start_matches("BOOK I. "))
        ),
    ));
    for c in &chapters {
        let file = name("book1", c.number as usize);
        let mut body = format!(
            "<h2><a id=\"ch{:02}\"></a>CHAPTER {}</h2>\n<h3><small>{}</small></h3>\n",
            c.number,
            roman(c.number),
            esc(&c.title)
        );
        for (i, p) in c.paragraphs.iter().enumerate() {
            let before = page;
            let html = with_breaks(p, &mut budget, &mut page, flavor);
            for n in before + 1..=page {
                pages.push((n, file.clone(), format!("page_{n}")));
            }
            // 第一段段首是小型大写（和企鹅版一样）
            let html = if i == 0 {
                let mut words = html.splitn(2, ' ');
                let first = words.next().unwrap_or("");
                let rest = words.next().unwrap_or("");
                let mut cs = first.chars();
                let head: String = cs.next().map(|c| c.to_string()).unwrap_or_default();
                let tail: String = cs.collect();
                format!(
                    "{head}<small class=\"sc\">{}</small> {rest}",
                    tail.to_uppercase()
                )
            } else {
                html
            };
            body.push_str(&format!(
                "<p class=\"{}\">{html}</p>\n",
                if i == 0 { "authorbio" } else { "subtitle" }
            ));
        }
        files.push((file, format!("CHAPTER {}", roman(c.number)), body));
    }
    files.push((
        name("notes", 0),
        "Notes".into(),
        "<h1>Notes</h1>\n<p>1. A synthetic editor’s note on the pin factory, for tests only.</p>\n<p>2. Another synthetic note on the extent of the market.</p>".into(),
    ));

    let ids: Vec<String> = (0..files.len()).map(|i| format!("f{i}")).collect();
    for (f, title, body) in &files {
        z.add(&format!("OEBPS/{f}"), &xhtml(title, "en-GB", body));
    }
    let manifest: String = files
        .iter()
        .zip(&ids)
        .map(|((f, _, _), id)| {
            format!("<item id=\"{id}\" href=\"{f}\" media-type=\"application/xhtml+xml\"/>")
        })
        .collect();
    let spine: String = ids
        .iter()
        .map(|id| format!("<itemref idref=\"{id}\"/>"))
        .collect();
    let chapter_file = |n: usize| files[2 + n].0.clone();
    match flavor {
        Flavor::Epub3 => {
            let mut nav = String::from("<nav epub:type=\"toc\"><ol>");
            nav.push_str(&format!(
                "<li><a href=\"{}\">Contents</a></li><li><a href=\"{}\">Editor’s Introduction</a></li>",
                files[0].0, files[1].0
            ));
            nav.push_str(&format!("<li><a href=\"{}\">Book One</a><ol>", files[2].0));
            for c in &chapters {
                nav.push_str(&format!(
                    "<li><a href=\"{}#ch{:02}\">CHAPTER {}</a></li>",
                    chapter_file(c.number as usize),
                    c.number,
                    roman(c.number)
                ));
            }
            nav.push_str(&format!(
                "</ol></li><li><a href=\"{}\">Notes</a></li></ol></nav>",
                files.last().map(|f| f.0.as_str()).unwrap_or("")
            ));
            nav.push_str("<nav epub:type=\"page-list\" hidden=\"\"><ol>");
            for (n, f, id) in &pages {
                nav.push_str(&format!("<li><a href=\"{f}#{id}\">{n}</a></li>"));
            }
            nav.push_str("</ol></nav>");
            z.add("OEBPS/nav.xhtml", &xhtml("Contents", "en", &nav));
            z.add(
                "OEBPS/content.opf",
                &format!(
                    "<?xml version='1.0' encoding='utf-8'?><package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"id\"><metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>The Wealth of Nations (test fixture)</dc:title><dc:creator>Adam Smith</dc:creator><dc:language>en</dc:language><dc:identifier id=\"id\">urn:pith:fixture:en</dc:identifier></metadata><manifest><item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/><item id=\"css\" href=\"style.css\" media-type=\"text/css\"/>{manifest}</manifest><spine>{spine}</spine></package>"
                ),
            );
        }
        Flavor::Epub2Split => {
            let mut np = String::new();
            let mut order = 1;
            let mut point = |label: &str, src: &str, inner: &str| {
                let s = format!(
                    "<navPoint id=\"n{order}\" playOrder=\"{order}\"><navLabel><text>{}</text></navLabel><content src=\"{src}\"/>{inner}</navPoint>",
                    esc(label)
                );
                order += 1;
                s
            };
            np.push_str(&point("Contents", &files[0].0, ""));
            np.push_str(&point("Editor’s Introduction", &files[1].0, ""));
            let chapters_np: String = chapters
                .iter()
                .map(|c| {
                    point(
                        &format!("CHAPTER {}", roman(c.number)),
                        &chapter_file(c.number as usize),
                        "",
                    )
                })
                .collect();
            np.push_str(&point("Book One", &files[2].0, &chapters_np));
            np.push_str(&point(
                "Notes",
                &files.last().map(|f| f.0.clone()).unwrap_or_default(),
                "",
            ));
            z.add(
                "OEBPS/toc.ncx",
                &format!(
                    "<?xml version='1.0' encoding='utf-8'?><ncx xmlns=\"http://www.daisy.org/z3986/2005/ncx/\" version=\"2005-1\"><head/><docTitle><text>The Wealth of Nations (test fixture)</text></docTitle><navMap>{np}</navMap></ncx>"
                ),
            );
            // 页码表写拆分之前的文件名（book1.html#page_N），和 calibre 拆过的企鹅版一样
            let pm: String = pages
                .iter()
                .map(|(n, _, id)| format!("<page name=\"{n}\" href=\"book1.html#{id}\"/>"))
                .collect();
            z.add(
                "OEBPS/page-map.xml",
                &format!(
                    "<?xml version='1.0' encoding='utf-8'?><page-map xmlns=\"http://www.idpf.org/2007/opf\">{pm}</page-map>"
                ),
            );
            z.add(
                "OEBPS/content.opf",
                &format!(
                    "<?xml version='1.0' encoding='utf-8'?><package xmlns=\"http://www.idpf.org/2007/opf\" version=\"2.0\" unique-identifier=\"id\"><metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:opf=\"http://www.idpf.org/2007/opf\"><dc:title>The Wealth of Nations (test fixture)</dc:title><dc:creator opf:role=\"aut\">Adam Smith</dc:creator><dc:language>en</dc:language><dc:identifier id=\"id\">urn:pith:fixture:en2</dc:identifier></metadata><manifest><item id=\"ncx\" href=\"toc.ncx\" media-type=\"application/x-dtbncx+xml\"/><item id=\"pm\" href=\"page-map.xml\" media-type=\"application/oebps-page-map+xml\"/>{manifest}</manifest><spine toc=\"ncx\">{spine}</spine></package>"
                ),
            );
        }
    }
    z.finish()
}

/// 中文样本（EPUB 2，ncx）：合成的目录、译者导言、第一编、前三章导读、三章（带旁注、注释、译者按）。
pub fn chinese_epub() -> Vec<u8> {
    type File = (String, String, String, u32); // (文件, 目录文字, 内容, 层级)
    let mut z = Zip::new();
    z.add("META-INF/container.xml", CONTAINER);
    let mut files: Vec<File> = Vec::new();
    let mut current: Option<(String, u32, String)> = None;
    let mut note_no = 0;
    let mut file_no = 0;
    let flush = |cur: &mut Option<(String, u32, String)>, files: &mut Vec<File>| {
        if let Some((label, depth, body)) = cur.take() {
            files.push((
                format!("index_split_{:03}.html", files.len()),
                label,
                body,
                depth,
            ));
        }
    };
    for line in ZH_SOURCE.lines() {
        let line = line.trim_end();
        if line.trim().is_empty() {
            continue;
        }
        if let Some(h) = line.strip_prefix("# ") {
            flush(&mut current, &mut files);
            let (kind, label) = h.split_once(' ').unwrap_or(("OTHER", h));
            let depth = match kind {
                "MATTER" | "BOOK" => 1,
                "GUIDE" if label.contains("前三章") => 2,
                "GUIDE" => 1,
                _ => 2,
            };
            file_no += 1;
            // 章名：粗体、链回目录的 <p>（和中文 EPUB 一样不是 h 标签）
            let title = match kind {
                "CHAPTER" | "BOOK" => {
                    let (a, b) = label.split_once('\u{3000}').unwrap_or((label, ""));
                    format!(
                        "<p id=\"filepos{file_no}00\" class=\"calibre_\"><a href=\"index_split_000.html\"><span class=\"bold\">{}</span></a><br class=\"calibre3\"/><a href=\"index_split_000.html\"><span class=\"bold\">{}</span></a></p>\n",
                        esc(a),
                        esc(b)
                    )
                }
                _ => String::new(),
            };
            current = Some((label.to_string(), depth, title));
            note_no = 0;
            continue;
        }
        let Some((_, _, body)) = current.as_mut() else {
            continue;
        };
        let refs = |s: &str| -> String {
            let mut out = esc(s);
            for n in 1..=9 {
                out = out.replace(
                    &format!("[[{n}]]"),
                    &format!(
                        "<sup class=\"calibre5\"><small id=\"r{file_no}_{n}\"><a href=\"#n{file_no}_{n}\"><span>［{n}］</span></a></small></sup>"
                    ),
                );
            }
            out
        };
        if let Some(t) = line.strip_prefix("P: ") {
            body.push_str(&format!("<p class=\"calibre_10\">{}</p>\n", refs(t)));
        } else if let Some(t) = line.strip_prefix("S: ") {
            body.push_str(&format!(
                "<blockquote class=\"calibre_65\">{}</blockquote>\n",
                esc(t)
            ));
        } else if let Some(t) = line.strip_prefix("N: ") {
            if note_no == 0 {
                body.push_str("<p class=\"calibre_11\"> </p>\n");
            }
            if let Some(rest) = t.strip_prefix('［') {
                let (n, after) = rest.split_once('］').unwrap_or(("0", rest));
                note_no = n.parse().unwrap_or(note_no + 1);
                body.push_str(&format!(
                    "<p id=\"n{file_no}_{note_no}\" class=\"calibre_63\"><a href=\"#r{file_no}_{note_no}\">［{note_no}］</a>{}</p>\n",
                    esc(after)
                ));
            } else {
                note_no = note_no.max(1);
                body.push_str(&format!("<p class=\"calibre_48\">{}</p>\n", esc(t)));
            }
        } else {
            body.push_str(&format!("<p class=\"calibre_1\">{}</p>\n", refs(line)));
        }
    }
    flush(&mut current, &mut files);
    // 每章文件末尾都有 calibre 的分页 div
    for (f, label, body, _) in &files {
        z.add(
            &format!("OEBPS/{f}"),
            &xhtml(
                label,
                "zh",
                &format!(
                    "{body}<div class=\"mbp_pagebreak\" id=\"calibre_pb_{}\"></div>",
                    f.len()
                ),
            ),
        );
    }
    let manifest: String = files
        .iter()
        .enumerate()
        .map(|(i, (f, _, _, _))| {
            format!("<item id=\"id{i}\" href=\"{f}\" media-type=\"application/xhtml+xml\"/>")
        })
        .collect();
    let spine: String = (0..files.len())
        .map(|i| format!("<itemref idref=\"id{i}\"/>"))
        .collect();
    // 目录：第一编下面是导读和三章
    let mut np = String::new();
    let mut i = 0;
    let mut order = 1;
    while i < files.len() {
        let (f, label, _, depth) = &files[i];
        let mut inner = String::new();
        let mut j = i + 1;
        while j < files.len() && files[j].3 > *depth {
            inner.push_str(&format!(
                "<navPoint id=\"p{order}\" playOrder=\"{order}\"><navLabel><text>{}</text></navLabel><content src=\"{}\"/></navPoint>",
                esc(&files[j].1),
                files[j].0
            ));
            order += 1;
            j += 1;
        }
        np.push_str(&format!(
            "<navPoint id=\"p{order}\" playOrder=\"{order}\"><navLabel><text>{}</text></navLabel><content src=\"{f}\"/>{inner}</navPoint>",
            esc(label)
        ));
        order += 1;
        i = j;
    }
    z.add(
        "OEBPS/toc.ncx",
        &format!(
            "<?xml version='1.0' encoding='utf-8'?><ncx xmlns=\"http://www.daisy.org/z3986/2005/ncx/\" version=\"2005-1\"><head/><docTitle><text>国富论（合成夹具）</text></docTitle><navMap>{np}</navMap></ncx>"
        ),
    );
    z.add(
        "OEBPS/content.opf",
        &format!(
            "<?xml version='1.0' encoding='utf-8'?><package xmlns=\"http://www.idpf.org/2007/opf\" version=\"2.0\" unique-identifier=\"id\"><metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>国富论（合成夹具）</dc:title><dc:creator>亚当·斯密</dc:creator><dc:language>zh</dc:language><dc:identifier id=\"id\">urn:pith:fixture:zh</dc:identifier></metadata><manifest><item id=\"ncx\" href=\"toc.ncx\" media-type=\"application/x-dtbncx+xml\"/>{manifest}</manifest><spine toc=\"ncx\">{spine}</spine></package>"
        ),
    );
    z.finish()
}

// ---------- 本仓库写的小书 ----------

/// 一本小书的 OPF：`items` 是 (id, 相对 OEBPS 的路径, media-type, properties)，`spine` 是 (idref, linear)。
fn opf(
    version: &str,
    metadata: &str,
    items: &[(&str, &str, &str, &str)],
    spine: &[(&str, bool)],
    toc: Option<&str>,
) -> String {
    let manifest: String = items
        .iter()
        .map(|(id, href, mt, props)| {
            let props = if props.is_empty() {
                String::new()
            } else {
                format!(" properties=\"{props}\"")
            };
            format!("<item id=\"{id}\" href=\"{href}\" media-type=\"{mt}\"{props}/>")
        })
        .collect();
    let refs: String = spine
        .iter()
        .map(|(id, linear)| {
            if *linear {
                format!("<itemref idref=\"{id}\"/>")
            } else {
                format!("<itemref idref=\"{id}\" linear=\"no\"/>")
            }
        })
        .collect();
    let toc = toc.map(|t| format!(" toc=\"{t}\"")).unwrap_or_default();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"{version}\" unique-identifier=\"uid\">\n<metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:opf=\"http://www.idpf.org/2007/opf\">{metadata}</metadata>\n<manifest>{manifest}</manifest>\n<spine{toc}>{refs}</spine>\n</package>"
    )
}

const XHTML: &str = "application/xhtml+xml";

/// EPUB 2，页码来自 ncx 的 `pageList`：一页指到文件开头（没有片段）、一页指到找不到的文件（进提示），
/// 封面只有一张图（只剩分页点的块），一项 `linear="no"`（不读）。两位作者。
fn ncx_pagelist() -> Vec<u8> {
    let mut z = Zip::new();
    z.add("META-INF/container.xml", CONTAINER);
    z.add(
        "OEBPS/content.opf",
        &opf(
            "2.0",
            "<dc:title>河流（样本）</dc:title><dc:creator opf:role=\"aut\">张三</dc:creator><dc:creator opf:role=\"aut\">李四</dc:creator><dc:language>zh-CN</dc:language><dc:publisher>样本出版社</dc:publisher><dc:date>2026-11-28</dc:date><dc:identifier id=\"uid\">urn:engine-txt:ncx-pagelist</dc:identifier>",
            &[
                ("ncx", "toc.ncx", "application/x-dtbncx+xml", ""),
                ("cover", "cover.xhtml", XHTML, ""),
                ("c1", "text/ch1.xhtml", XHTML, ""),
                ("c2", "text/ch2.xhtml", XHTML, ""),
                ("hidden", "text/hidden.xhtml", XHTML, ""),
                ("img", "images/river.jpg", "image/jpeg", ""),
            ],
            &[("cover", true), ("c1", true), ("c2", true), ("hidden", false)],
            Some("ncx"),
        ),
    );
    z.add(
        "OEBPS/cover.xhtml",
        &xhtml(
            "封面",
            "zh",
            "<div class=\"cover\"><img src=\"images/river.jpg\" alt=\"一张河边的照片\"/></div>",
        ),
    );
    z.add(
        "OEBPS/text/ch1.xhtml",
        &xhtml(
            "第一章",
            "zh",
            "<h1>第一章　河水</h1>\n<p>河水在三月里涨起来，<span id=\"p2\"/>岸边的柳树刚冒出新芽。</p>\n<p id=\"p3\">镇上的人说，今年的雨来得早。</p>",
        ),
    );
    z.add(
        "OEBPS/text/ch2.xhtml",
        &xhtml(
            "第二章",
            "zh",
            "<h2 id=\"s2\">第二章　石桥</h2>\n<p>我沿着河堤往北走，路过一座石桥。</p>\n<h3 id=\"s2-1\">一、桥上</h3>\n<p>桥下有人在洗衣服，<a id=\"p4\"></a>老李在桥头卖茶。</p>",
        ),
    );
    z.add(
        "OEBPS/text/hidden.xhtml",
        &xhtml("附页", "zh", "<p>不在书脊里读的一页。</p>"),
    );
    z.add_bytes(
        "OEBPS/images/river.jpg",
        b"\xFF\xD8\xFF\xE0 not really a jpeg",
    );
    z.add(
        "OEBPS/toc.ncx",
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ncx xmlns=\"http://www.daisy.org/z3986/2005/ncx/\" version=\"2005-1\"><head/><docTitle><text>河流（样本）</text></docTitle>\
<navMap><navPoint id=\"n1\" playOrder=\"1\"><navLabel><text>第一章　河水</text></navLabel><content src=\"text/ch1.xhtml\"/></navPoint>\
<navPoint id=\"n2\" playOrder=\"2\"><navLabel><text>第二章　石桥</text></navLabel><content src=\"text/ch2.xhtml#s2\"/>\
<navPoint id=\"n3\" playOrder=\"3\"><navLabel><text>一、桥上</text></navLabel><content src=\"text/ch2.xhtml#s2-1\"/></navPoint></navPoint></navMap>\
<pageList><navLabel><text>页码</text></navLabel>\
<pageTarget id=\"pg1\" type=\"normal\" value=\"1\" playOrder=\"4\"><navLabel><text>1</text></navLabel><content src=\"cover.xhtml\"/></pageTarget>\
<pageTarget id=\"pg2\" type=\"normal\" value=\"2\" playOrder=\"5\"><navLabel><text>2</text></navLabel><content src=\"text/ch1.xhtml#p2\"/></pageTarget>\
<pageTarget id=\"pg3\" type=\"normal\" value=\"3\" playOrder=\"6\"><navLabel><text>3</text></navLabel><content src=\"text/ch1.xhtml#p3\"/></pageTarget>\
<pageTarget id=\"pg4\" type=\"normal\" value=\"4\" playOrder=\"7\"><navLabel><text>4</text></navLabel><content src=\"text/ch2.xhtml#p4\"/></pageTarget>\
<pageTarget id=\"pg5\" type=\"normal\" value=\"5\" playOrder=\"8\"><navLabel><text>5</text></navLabel><content src=\"text/missing.xhtml#p5\"/></pageTarget>\
</pageList></ncx>",
    );
    z.finish()
}

/// EPUB 3，没有页码表，页码来自正文里的分页锚点（`page_iv`、`page1`、`page-2`；`filepos1234`、`pagebreak` 不算）；
/// 各种块（标题、列表、引用、代码、数据表格、脚注）和 EPUB 3 的注释引用（`epub:type="noteref"`、`role="doc-noteref"`）。
fn anchors() -> Vec<u8> {
    let mut z = Zip::new();
    z.add("META-INF/container.xml", CONTAINER);
    z.add(
        "OEBPS/content.opf",
        &opf(
            "3.0",
            "<dc:title>编码小书（样本）</dc:title><dc:creator>王五</dc:creator><dc:language>zh</dc:language><dc:identifier id=\"uid\">urn:engine-txt:anchors</dc:identifier>",
            &[
                ("nav", "nav.xhtml", XHTML, "nav"),
                ("front", "front.xhtml", XHTML, ""),
                ("c1", "c1.xhtml", XHTML, ""),
                ("notes", "notes.xhtml", XHTML, ""),
            ],
            &[("front", true), ("c1", true), ("notes", true)],
            None,
        ),
    );
    z.add(
        "OEBPS/nav.xhtml",
        &xhtml(
            "目录",
            "zh",
            "<nav epub:type=\"toc\" id=\"toc\"><h1>目录</h1><ol><li><a href=\"front.xhtml\">前言</a></li><li><a href=\"c1.xhtml#c1\">第一章　编码</a><ol><li><a href=\"c1.xhtml#s1\">一节</a></li></ol></li><li><a href=\"notes.xhtml\">注释</a></li></ol></nav>\n<nav epub:type=\"landmarks\" hidden=\"\"><ol><li><a epub:type=\"bodymatter\" href=\"c1.xhtml\">正文</a></li></ol></nav>",
        ),
    );
    z.add(
        "OEBPS/front.xhtml",
        &xhtml(
            "前言",
            "zh",
            "<section epub:type=\"preface\"><h1><a id=\"page_iv\"/>前言</h1>\n<p>这本小书用来测正文里的分页锚点。</p>\n<p>第二段<span id=\"page_v\"></span>跨到了下一页。</p></section>",
        ),
    );
    z.add(
        "OEBPS/c1.xhtml",
        &xhtml(
            "第一章",
            "zh",
            "<section epub:type=\"chapter\"><h1 id=\"c1\"><span id=\"page1\"/>第一章　编码</h1>\n\
<p>开头一段，有<b>粗体</b>和<i>斜体</i>，还有一个注释<a epub:type=\"noteref\" href=\"notes.xhtml#n1\" id=\"r1\">1</a>，再一个<sup><a role=\"doc-noteref\" href=\"notes.xhtml#n2\" id=\"r2\">2</a></sup>。</p>\n\
<h2 id=\"s1\">一节</h2>\n\
<ul><li>第一项</li><li>第二项<a id=\"page-2\"/>在第 2 页</li></ul>\n\
<blockquote><p>引用的一句话。</p></blockquote>\n\
<pre>fn main() {\n    println!(\"hi\");\n}</pre>\n\
<table><caption>价格表</caption><tr><th>年份</th><th>价格</th></tr><tr><td>1202</td><td>12</td></tr></table>\n\
<p><span id=\"filepos1234\"/>不算页码的锚点；<span id=\"pagebreak\"/>也不算。x<sup>2</sup> 是指数，不是注释。</p>\n\
<aside epub:type=\"footnote\" id=\"fn-inline\"><p>就地的脚注。</p></aside></section>",
        ),
    );
    z.add(
        "OEBPS/notes.xhtml",
        &xhtml(
            "注释",
            "zh",
            "<section epub:type=\"endnotes\"><h1>注释</h1><ol><li id=\"n1\" epub:type=\"endnote\"><p><a href=\"c1.xhtml#r1\">1</a> 第一条注释。</p></li><li id=\"n2\" epub:type=\"endnote\"><p><a href=\"c1.xhtml#r2\">2</a> 第二条注释。</p></li></ol></section>",
        ),
    );
    z.finish()
}

/// 只有一章的 EPUB 3 小书，加 `extra` 里的文件。
fn tiny(title: &str, body: &str, extra: &[(&str, &[u8])]) -> Vec<u8> {
    let mut z = Zip::new();
    z.add("META-INF/container.xml", CONTAINER);
    z.add(
        "OEBPS/content.opf",
        &opf(
            "3.0",
            &format!(
                "<dc:title>{}</dc:title><dc:language>zh</dc:language><dc:identifier id=\"uid\">urn:engine-txt:tiny</dc:identifier>",
                esc(title)
            ),
            &[
                ("nav", "nav.xhtml", XHTML, "nav"),
                ("c1", "c1.xhtml", XHTML, ""),
                ("f1", "fonts/a.otf", "font/otf", ""),
                ("f2", "fonts/b.ttf", "font/ttf", ""),
            ],
            &[("c1", true)],
            None,
        ),
    );
    z.add(
        "OEBPS/nav.xhtml",
        &xhtml(
            "目录",
            "zh",
            "<nav epub:type=\"toc\"><ol><li><a href=\"c1.xhtml\">正文</a></li></ol></nav>",
        ),
    );
    z.add("OEBPS/c1.xhtml", &xhtml(title, "zh", body));
    let font: Vec<u8> = (0..64u32).map(|i| (i * 97 % 251) as u8).collect();
    z.add_bytes("OEBPS/fonts/a.otf", &font);
    z.add_bytes("OEBPS/fonts/b.ttf", &font);
    for (name, bytes) in extra {
        z.add_bytes(name, bytes);
    }
    z.finish()
}

fn encryption_xml(entries: &[(&str, &str)]) -> String {
    let data: String = entries
        .iter()
        .map(|(alg, uri)| {
            format!(
                "<enc:EncryptedData><enc:EncryptionMethod Algorithm=\"{alg}\"/><enc:CipherData><enc:CipherReference URI=\"{uri}\"/></enc:CipherData></enc:EncryptedData>"
            )
        })
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><encryption xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\" xmlns:enc=\"http://www.w3.org/2001/04/xmlenc#\">{data}</encryption>"
    )
}

/// 只混淆了字体（IDPF 和 Adobe 两种）：照常读。
fn font_obfuscation() -> Vec<u8> {
    let enc = encryption_xml(&[
        ("http://www.idpf.org/2008/embedding", "OEBPS/fonts/a.otf"),
        ("http://ns.adobe.com/pdf/enc#RC", "OEBPS/fonts/b.ttf"),
    ]);
    tiny(
        "混淆字体（样本）",
        "<p>混淆了字体的书照样能读。</p>",
        &[("META-INF/encryption.xml", enc.as_bytes())],
    )
}

/// 正文加了密（Adobe ADEPT 的样子：`rights.xml` + AES）：报 `drm`。
fn encrypted() -> Vec<u8> {
    let enc = encryption_xml(&[
        ("http://www.idpf.org/2008/embedding", "OEBPS/fonts/a.otf"),
        (
            "http://www.w3.org/2001/04/xmlenc#aes128-cbc",
            "OEBPS/c1.xhtml",
        ),
    ]);
    let rights = "<?xml version=\"1.0\"?><adept:rights xmlns:adept=\"http://ns.adobe.com/adept\"><adept:licenseToken/></adept:rights>";
    let mut z = Zip::new();
    z.add("META-INF/container.xml", CONTAINER);
    z.add("META-INF/encryption.xml", &enc);
    z.add("META-INF/rights.xml", rights);
    z.add(
        "OEBPS/content.opf",
        &opf(
            "2.0",
            "<dc:title>加密的书（样本）</dc:title><dc:language>zh</dc:language><dc:identifier id=\"uid\">urn:engine-txt:drm</dc:identifier>",
            &[("c1", "c1.xhtml", XHTML, "")],
            &[("c1", true)],
            None,
        ),
    );
    // 加了密的正文：看上去是乱码
    let cipher: Vec<u8> = (0..512u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    z.add_bytes("OEBPS/c1.xhtml", &cipher);
    z.finish()
}

/// 假的密文：看上去是乱码（`seed` 不同，内容不同）。
fn cipher(len: u32, seed: u32) -> Vec<u8> {
    (0..len)
        .map(|i| ((i ^ seed).wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect()
}

/// 两章的 EPUB 3（nav 目录），文件名和 `encryption.xml` 由调用方定：`files` 是（OPF 里的 href，压缩包里的文件名，正文）。
fn two_chapters(
    title: &str,
    files: [(&str, &str, Vec<u8>); 2],
    extra: &[(&str, Vec<u8>)],
) -> Vec<u8> {
    let mut z = Zip::new();
    z.add("META-INF/container.xml", CONTAINER);
    for (name, bytes) in extra {
        z.add_bytes(name, bytes);
    }
    z.add(
        "OEBPS/content.opf",
        &opf(
            "3.0",
            &format!(
                "<dc:title>{}</dc:title><dc:language>zh</dc:language><dc:identifier id=\"uid\">urn:engine-txt:{}</dc:identifier>",
                esc(title),
                esc(title)
            ),
            &[
                ("nav", "nav.xhtml", XHTML, "nav"),
                ("c1", files[0].0, XHTML, ""),
                ("c2", files[1].0, XHTML, ""),
                ("img", "images/cover.png", "image/png", ""),
            ],
            &[("c1", true), ("c2", true)],
            None,
        ),
    );
    z.add(
        "OEBPS/nav.xhtml",
        &xhtml(
            "目录",
            "zh",
            &format!(
                "<nav epub:type=\"toc\"><ol><li><a href=\"{}\">第一章</a></li><li><a href=\"{}\">第二章</a></li></ol></nav>",
                files[0].0, files[1].0
            ),
        ),
    );
    for (_, name, body) in &files {
        z.add_bytes(name, body);
    }
    z.add_bytes("OEBPS/images/cover.png", &cipher(256, 7));
    z.finish()
}

/// Readium LCP 的样子：`license.lcpl`（JSON）+ `encryption.xml`（AES-256，先压缩再加密，钥匙在 license 里），
/// 文件名是中文带空格，`encryption.xml` 里写成百分号编码：报 `drm`。
fn readium_lcp() -> Vec<u8> {
    let entry = |uri: &str| {
        format!(
            "<enc:EncryptedData><enc:EncryptionMethod Algorithm=\"http://www.w3.org/2001/04/xmlenc#aes256-cbc\"/>\
<ds:KeyInfo><ds:RetrievalMethod URI=\"license.lcpl#/encryption/content_key\" Type=\"http://readium.org/2014/01/lcp#EncryptedContentKey\"/></ds:KeyInfo>\
<enc:CipherData><enc:CipherReference URI=\"{uri}\"/></enc:CipherData>\
<enc:EncryptionProperties><enc:EncryptionProperty xmlns:ns=\"http://www.idpf.org/2016/encryption#compression\"><ns:Compression Method=\"8\" OriginalLength=\"2048\"/></enc:EncryptionProperty></enc:EncryptionProperties></enc:EncryptedData>"
        )
    };
    let enc = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><encryption xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\" xmlns:enc=\"http://www.w3.org/2001/04/xmlenc#\" xmlns:ds=\"http://www.w3.org/2000/09/xmldsig#\">{}{}{}</encryption>",
        entry("OEBPS/%E7%AC%AC%E4%B8%80%E7%AB%A0%20%E6%B2%B3.xhtml"),
        entry("OEBPS/%E7%AC%AC%E4%BA%8C%E7%AB%A0%20%E5%B1%B1.xhtml"),
        entry("OEBPS/images/cover.png"),
    );
    let license = r#"{"id":"engine-txt-sample","issued":"2026-11-28T00:00:00Z","provider":"https://example.com","encryption":{"profile":"http://readium.org/lcp/basic-profile","content_key":{"algorithm":"http://www.w3.org/2001/04/xmlenc#aes256-cbc","encrypted_value":"AAAA"},"user_key":{"algorithm":"http://www.w3.org/2001/04/xmlenc#sha256","text_hint":"样本","key_check":"AAAA"}},"links":[],"rights":{"print":10,"copy":2000},"signature":{"algorithm":"http://www.w3.org/2001/04/xmldsig-more#ecdsa-sha256","certificate":"AAAA","value":"AAAA"}}"#;
    two_chapters(
        "LCP 的书（样本）",
        [
            (
                "%E7%AC%AC%E4%B8%80%E7%AB%A0%20%E6%B2%B3.xhtml",
                "OEBPS/第一章 河.xhtml",
                cipher(700, 1),
            ),
            (
                "%E7%AC%AC%E4%BA%8C%E7%AB%A0%20%E5%B1%B1.xhtml",
                "OEBPS/第二章 山.xhtml",
                cipher(900, 2),
            ),
        ],
        &[
            ("META-INF/encryption.xml", enc.into_bytes()),
            ("META-INF/license.lcpl", license.as_bytes().to_vec()),
        ],
    )
}

/// Apple FairPlay 的样子：`sinf.xml` + `encryption.xml`（`http://itunes.apple.com/dataenc`），外加 Apple 的显示设置和
/// `iTunesMetadata.plist`：报 `drm`。
fn fairplay() -> Vec<u8> {
    let enc = encryption_xml(&[
        ("http://itunes.apple.com/dataenc", "OEBPS/c1.xhtml"),
        ("http://itunes.apple.com/dataenc", "OEBPS/c2.xhtml"),
    ]);
    let sinf = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><fairplay:sinf xmlns:fairplay=\"http://itunes.apple.com/ns/epub\"><fairplay:sData>AAAA</fairplay:sData></fairplay:sinf>";
    two_chapters(
        "FairPlay 的书（样本）",
        [
            ("c1.xhtml", "OEBPS/c1.xhtml", cipher(800, 3)),
            ("c2.xhtml", "OEBPS/c2.xhtml", cipher(600, 4)),
        ],
        &[
            ("META-INF/encryption.xml", enc.into_bytes()),
            ("META-INF/sinf.xml", sinf.as_bytes().to_vec()),
            (
                "META-INF/com.apple.ibooks.display-options.xml",
                APPLE_OPTIONS.as_bytes().to_vec(),
            ),
            ("iTunesMetadata.plist", ITUNES_PLIST.as_bytes().to_vec()),
        ],
    )
}

/// Kobo 这类的样子：`META-INF/` 里只有 `container.xml`，没有 `encryption.xml`，正文直接是密文（钥匙在阅读器的数据库里）。
/// 看正文的字节认出来：报 `drm`。
fn kobo() -> Vec<u8> {
    two_chapters(
        "Kobo 的书（样本）",
        [
            ("c1.xhtml", "OEBPS/c1.xhtml", cipher(1024, 5)),
            ("c2.xhtml", "OEBPS/c2.xhtml", cipher(1024, 6)),
        ],
        &[],
    )
}

/// 只加密了图片（正文、目录都没加密）：照读，`warnings` 里记一句。
fn encrypted_images() -> Vec<u8> {
    let enc = encryption_xml(&[(
        "http://www.w3.org/2001/04/xmlenc#aes128-cbc",
        "OEBPS/images/cover.png",
    )]);
    two_chapters(
        "只加密了图片（样本）",
        [
            (
                "c1.xhtml",
                "OEBPS/c1.xhtml",
                xhtml("第一章", "zh", "<h1>第一章</h1><p>正文没加密，照读。</p>").into_bytes(),
            ),
            (
                "c2.xhtml",
                "OEBPS/c2.xhtml",
                xhtml("第二章", "zh", "<h1>第二章</h1><p>封面那张图加了密。</p>").into_bytes(),
            ),
        ],
        &[("META-INF/encryption.xml", enc.into_bytes())],
    )
}

/// 对照：Apple Books 导出的书常带的 `META-INF/com.apple.ibooks.display-options.xml`、`iTunesMetadata.plist`、calibre 的书签，
/// 加上只混淆了字体（IDPF）：照读，不报 `drm`。
fn apple_fonts() -> Vec<u8> {
    let enc = encryption_xml(&[("http://www.idpf.org/2008/embedding", "OEBPS/fonts/a.otf")]);
    tiny(
        "Apple 的杂项和混淆字体（样本）",
        "<p>这些文件不是版权保护，照样能读。</p>",
        &[
            ("META-INF/encryption.xml", enc.as_bytes()),
            (
                "META-INF/com.apple.ibooks.display-options.xml",
                APPLE_OPTIONS.as_bytes(),
            ),
            (
                "META-INF/calibre_bookmarks.txt",
                b"encoding=json+base64:\nW10=",
            ),
            ("iTunesMetadata.plist", ITUNES_PLIST.as_bytes()),
        ],
    )
}

const APPLE_OPTIONS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><display_options><platform name=\"*\"><option name=\"specified-fonts\">true</option></platform></display_options>";

const ITUNES_PLIST: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\"><plist version=\"1.0\"><dict><key>itemName</key><string>样本</string></dict></plist>";

/// 截断的压缩包：开头像 EPUB，后面没了。
fn broken() -> Vec<u8> {
    let mut b = english_epub(Flavor::Epub3);
    b.truncate(200);
    b
}

/// 没有 `META-INF/container.xml`。
fn no_container() -> Vec<u8> {
    let mut z = Zip::new();
    z.add("OEBPS/content.opf", "<package/>");
    z.finish()
}

/// 书脊是空的（只有一项 `linear="no"`）。
fn empty_spine() -> Vec<u8> {
    let mut z = Zip::new();
    z.add("META-INF/container.xml", CONTAINER);
    z.add(
        "OEBPS/content.opf",
        &opf(
            "2.0",
            "<dc:title>空书（样本）</dc:title><dc:identifier id=\"uid\">urn:engine-txt:empty</dc:identifier>",
            &[("c1", "c1.xhtml", XHTML, "")],
            &[("c1", false)],
            None,
        ),
    );
    z.add(
        "OEBPS/c1.xhtml",
        &xhtml("附页", "zh", "<p>不读的一页。</p>"),
    );
    z.finish()
}

/// 不带 `mimetype` 的压缩包（测 `Zip::bare`，也给读取测「没有 mimetype 照样读」）。
pub fn without_mimetype() -> Vec<u8> {
    let mut z = Zip::bare();
    z.add("META-INF/container.xml", CONTAINER);
    z.add(
        "OEBPS/content.opf",
        &opf(
            "2.0",
            "<dc:title>没有 mimetype（样本）</dc:title><dc:identifier id=\"uid\">urn:engine-txt:bare</dc:identifier>",
            &[("c1", "c1.xhtml", XHTML, "")],
            &[("c1", true)],
            None,
        ),
    );
    z.add(
        "OEBPS/c1.xhtml",
        &xhtml("正文", "zh", "<p>压缩包里没有 mimetype 也照读。</p>"),
    );
    z.finish()
}
