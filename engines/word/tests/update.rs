//! `word_update`（`src/update/`，`docs/decisions.md`「借本机 Word 和 Pages」）：Word 换成假的（`update::fake`，照 Word 的样子
//! 改写样式 id、拆域代码、重编书签），测搬回去的那一步：搬目录、搬域结果、对不上的跳过、页眉页脚、`skip`、
//! `what: []`、`check_only`、核对拦下写坏的、转格式的分支。真 Word 的在 `word_app.rs`，真实副本的在 `real.rs`。

#![cfg(feature = "samples")]

use engine_core::Cancel;
use engine_core::call::{LocalHost, Output, ToolError};
use engine_word::package::Package;
use engine_word::update::fake::{FakeWord, fake_save};
use engine_word::update::{self, Job, Options, Outcome, Saved, Word};
use engine_word::{Document, Error, Result, samples};
use serde_json::{Value, json};

mod common;
use common::part;

fn fields_doc() -> Vec<u8> {
    samples::build_fields().write().unwrap()
}

fn run(bytes: &[u8], opts: &Options, word: &dyn Word) -> Result<Outcome> {
    update::run(bytes, opts, word, &Cancel::new())
}

/// 每段的字（正文和脚注一起）
fn texts(bytes: &[u8]) -> Vec<String> {
    let doc = Document::open(bytes).unwrap();
    engine_word::preview::read_all(&doc)
        .unwrap()
        .paras
        .into_iter()
        .map(|p| p.text)
        .collect()
}

/// 改一个部件
fn edit(bytes: &[u8], name: &str, f: impl Fn(&str) -> String) -> Vec<u8> {
    let mut pkg = Package::read(bytes).unwrap();
    let xml = pkg.get_str(name).unwrap();
    let new = f(&xml);
    assert_ne!(new, xml, "{name} 没改到");
    pkg.set(name, new.into_bytes());
    pkg.write().unwrap()
}

/// 除了 `except`，两份的部件逐字节一样
fn same_parts_except(a: &[u8], b: &[u8], except: &[&str]) {
    let (a, b) = (Package::read(a).unwrap(), Package::read(b).unwrap());
    assert_eq!(a.names(), b.names());
    for n in a.names() {
        if !except.contains(&n) {
            assert_eq!(a.get(n), b.get(n), "{n} 变了");
        }
    }
}

/// 交给 Word 之前先动一下副本，再交给假 Word（模拟 Word 改了域代码这类）
struct Tweak<F: Fn(Vec<u8>) -> Vec<u8>>(F);

impl<F: Fn(Vec<u8>) -> Vec<u8>> Word for Tweak<F> {
    fn update(&self, copy: &[u8], ext: &str, job: &Job, cancel: &Cancel) -> Result<Saved> {
        FakeWord.update(&(self.0)(copy.to_vec()), ext, job, cancel)
    }
}

#[test]
fn toc_and_field_results_move_back() {
    let bytes = fields_doc();
    let out = run(&bytes, &Options::default(), &FakeWord).unwrap();
    let new = out.bytes.clone().unwrap();
    assert_eq!(out.pages, 1);
    assert!(out.skipped.is_empty(), "{:?}", out.skipped);
    // 目录：两段换成三段，条目是三个标题
    assert_eq!(out.tocs.len(), 1);
    let t = &out.tocs[0];
    assert_eq!((t.para, t.paras_before, t.paras_after), (Some(14), 2, 3));
    assert_eq!(t.entries, ["绪论 1", "背景 1", "方法 1"]);
    // 域：正文和脚注里的都搬了
    let has = |part: &str, code: &str, after: &str| {
        out.fields
            .iter()
            .any(|f| f.part == part && f.code == code && f.after == after)
    };
    assert!(has("word/document.xml", "REF _Ref100000001 \\h", "图 1-1"));
    assert!(has("word/document.xml", "SEQ 表 \\* ROMAN", "II"));
    assert!(has("word/document.xml", "PAGEREF _Ref100000001 \\h", "1"));
    assert!(has("word/footnotes.xml", "REF _Ref100000001 \\h", "图 1-1"));
    // 搬好以后每段的字和 Word 存的一样
    let word = fake_save(&bytes, true, true).unwrap();
    assert_eq!(texts(&new), texts(&word));
    // 只有正文和脚注变了；样式 id 被 Word 换成英文的，搬回来的还是原件的 id
    same_parts_except(&bytes, &new, &["word/document.xml", "word/footnotes.xml"]);
    let doc = part(&new, "word/document.xml");
    assert!(
        doc.contains(r#"<w:pStyle w:val="11"/>"#),
        "目录段用原件的样式 id"
    );
    assert!(!doc.contains(r#"w:val="TOC1""#));
    // 目录指向的书签都在
    assert_eq!(out.bookmarks.len(), 3);
    for b in &out.bookmarks {
        assert!(doc.contains(&format!(r#"w:anchor="{b}""#)), "{b}");
        assert!(doc.contains(&format!(r#"w:name="{b}""#)), "{b}");
    }
    // 再更新一次什么都不变
    let again = run(&new, &Options::default(), &FakeWord).unwrap();
    assert!(
        again.tocs.is_empty() && again.fields.is_empty(),
        "{:?}",
        again.fields
    );
    assert!(again.bookmarks.is_empty());
}

#[test]
fn missing_toc_styles_are_added_from_word() {
    let bytes = edit(&fields_doc(), "word/styles.xml", |x| {
        let re = regex::Regex::new(r#"<w:style [^>]*w:styleId="(11|21)".*?</w:style>"#).unwrap();
        re.replace_all(x, "").into_owned()
    });
    let out = run(&bytes, &Options::default(), &FakeWord).unwrap();
    assert_eq!(out.styles, ["TOC1", "TOC2"]);
    let new = out.bytes.unwrap();
    let styles = part(&new, "word/styles.xml");
    assert!(styles.contains(r#"w:name w:val="toc 1""#));
    same_parts_except(
        &bytes,
        &new,
        &["word/document.xml", "word/footnotes.xml", "word/styles.xml"],
    );
}

#[test]
fn fields_word_rewrote_are_skipped() {
    // Word 那边的域代码变了：对不上，原件那一处照旧
    let tweak = Tweak(|b: Vec<u8>| {
        edit(&b, "word/document.xml", |x| {
            x.replacen("SEQ 表 \\* ROMAN", "SEQ 表 \\* ROMAN \\* MERGEFORMAT", 1)
        })
    });
    let bytes = fields_doc();
    let out = run(&bytes, &Options::default(), &tweak).unwrap();
    assert_eq!(out.skipped.len(), 1, "{:?}", out.skipped);
    let s = &out.skipped[0];
    assert_eq!(
        (s.part.as_str(), s.para, s.code.as_str()),
        ("word/document.xml", Some(17), "SEQ 表 \\* ROMAN")
    );
    assert!(!s.why.is_empty());
    assert!(!out.fields.iter().any(|f| f.para == Some(17)));
    // 别的照搬
    assert!(out.fields.iter().any(|f| f.code == "REF _Ref400000001 \\h"));
    let new = texts(&out.bytes.unwrap());
    assert!(
        new.iter().any(|t| t.contains("表 IV")),
        "没搬的保留原来的结果"
    );
}

#[test]
fn header_and_footer_fields() {
    let base = with_header_footer(&fields_doc());
    let out = run(&base, &Options::default(), &FakeWord).unwrap();
    // 每页不同的（PAGE、NUMPAGES、STYLEREF）不搬
    assert_eq!(out.per_page, 3);
    let new = out.bytes.unwrap();
    assert_eq!(
        part(&new, "word/header1.xml"),
        part(&base, "word/header1.xml")
    );
    let footer = part(&new, "word/footer1.xml");
    assert!(footer.contains(">9<"), "PAGE 照旧");
    // 页脚里不是每页不同的（REF）照搬
    let moved: Vec<_> = out
        .fields
        .iter()
        .filter(|f| f.part == "word/footer1.xml")
        .map(|f| (f.code.as_str(), f.before.as_str(), f.after.as_str()))
        .collect();
    assert_eq!(moved, [("REF _Ref100000001 \\h", "旧", "图 1-1")]);
    assert!(footer.contains(">图 1-1<"));
}

#[test]
fn section_break_at_the_end_of_the_toc_stays_the_originals() {
    // 目录最后一段带着分节符（真实论文常见）：Word 存的那段换成 Word 的，分节属性照原件的
    let sect = r#"<w:sectPr><w:headerReference w:type="default" r:id="rIdH1"/><w:pgSz w:w="11906" w:h="16838"/></w:sectPr>"#;
    let bytes = edit(
        &with_header_footer(&fields_doc()),
        "word/document.xml",
        |x| {
            let toc = x.find("TOC \\o").unwrap();
            let first_end = toc + x[toc..].find("</w:p>").unwrap();
            let start = first_end + x[first_end..].find("<w:p").unwrap();
            let end = start + x[start..].find("</w:p>").unwrap();
            let para = &x[start..end];
            let para = match para.find("</w:pPr>") {
                Some(i) => format!("{}{sect}{}", &para[..i], &para[i..]),
                None => {
                    let gt = para.find('>').unwrap() + 1;
                    format!("{}<w:pPr>{sect}</w:pPr>{}", &para[..gt], &para[gt..])
                }
            };
            format!("{}{para}{}", &x[..start], &x[end..])
        },
    );
    let word = part(&fake_save(&bytes, true, true).unwrap(), "word/document.xml");
    assert!(
        word.contains(r#"<w:sectPr w:rsidR="00FA4E01"><w:headerReference"#),
        "Word 那边写法变了的分节属性在目录里"
    );
    let out = run(&bytes, &Options::default(), &FakeWord).unwrap();
    assert_eq!(out.tocs.len(), 1, "{:?}", out.skipped);
    let doc = part(&out.bytes.unwrap(), "word/document.xml");
    assert_eq!(doc.matches(sect).count(), 1);
    assert!(!doc.contains("00FA4E01"));
}

/// 加一个页眉（STYLEREF）和一个页脚（PAGE、NUMPAGES、REF）
fn with_header_footer(bytes: &[u8]) -> Vec<u8> {
    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let fld = |code: &str, shown: &str| samples::compare_field(code, shown);
    let mut pkg = Package::read(bytes).unwrap();
    pkg.set(
        "word/header1.xml",
        format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:hdr xmlns:w="{W}"><w:p>{}</w:p></w:hdr>"#, fld("STYLEREF 1", "旧章"))
            .into_bytes(),
    );
    pkg.set(
        "word/footer1.xml",
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:ftr xmlns:w="{W}"><w:p>{}<w:r><w:t>/</w:t></w:r>{}</w:p><w:p>{}</w:p></w:ftr>"#,
            fld("PAGE", "9"),
            fld("NUMPAGES", "9"),
            fld("REF _Ref100000001 \\h", "旧")
        )
        .into_bytes(),
    );
    let ct = pkg.get_str("[Content_Types].xml").unwrap().replace(
        "</Types>",
        r#"<Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/><Override PartName="/word/footer1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml"/></Types>"#,
    );
    pkg.set("[Content_Types].xml", ct.into_bytes());
    let rels = pkg.get_str("word/_rels/document.xml.rels").unwrap().replace(
        "</Relationships>",
        &format!(
            r#"<Relationship Id="rIdH1" Type="{REL}/header" Target="header1.xml"/><Relationship Id="rIdF1" Type="{REL}/footer" Target="footer1.xml"/></Relationships>"#
        ),
    );
    pkg.set("word/_rels/document.xml.rels", rels.into_bytes());
    let doc = pkg.get_str("word/document.xml").unwrap();
    let at = doc.rfind("<w:sectPr").unwrap();
    let close = at + doc[at..].find('>').unwrap() + 1;
    let doc = format!(
        r#"{}<w:headerReference w:type="default" r:id="rIdH1"/><w:footerReference w:type="default" r:id="rIdF1"/>{}"#,
        &doc[..close],
        &doc[close..]
    );
    pkg.set("word/document.xml", doc.into_bytes());
    pkg.write().unwrap()
}

/// 一段日期、一段题注编号
fn dated() -> Vec<u8> {
    let body = [
        samples::compare_para(
            "",
            &format!(
                "{}{}",
                samples::compare_run("日期："),
                samples::compare_field("DATE \\@ \"yyyy/M/d\"", "2020/1/1")
            ),
        ),
        samples::compare_para(
            "",
            &format!(
                "{}{}",
                samples::compare_run("图 "),
                samples::compare_field("SEQ 图 \\* ARABIC", "9")
            ),
        ),
    ]
    .concat();
    samples::compare_doc(&body, &[]).write().unwrap()
}

#[test]
fn skip_keeps_dates_by_default() {
    let bytes = dated();
    let out = run(&bytes, &Options::default(), &FakeWord).unwrap();
    assert_eq!(out.kept, 1);
    let codes: Vec<_> = out
        .fields
        .iter()
        .map(|f| (f.code.as_str(), f.after.as_str()))
        .collect();
    assert_eq!(codes, [("SEQ 图 \\* ARABIC", "1")]);
    let t = texts(&out.bytes.unwrap());
    assert_eq!(t[0], "日期：2020/1/1");
    assert_eq!(t[1], "图 1");

    // skip 写 [] 都搬
    let all = Options {
        skip: Vec::new(),
        ..Options::default()
    };
    let out = run(&bytes, &all, &FakeWord).unwrap();
    assert_eq!(out.kept, 0);
    assert_eq!(texts(&out.bytes.unwrap())[0], "日期：2026/12/9");

    // 写别的种类：只跳过那几种
    let seq = Options {
        skip: vec!["seq".into()],
        ..Options::default()
    };
    let out = run(&bytes, &seq, &FakeWord).unwrap();
    assert_eq!(out.kept, 1);
    assert_eq!(texts(&out.bytes.unwrap()), ["日期：2026/12/9", "图 9"]);
}

#[test]
fn only_toc_or_only_fields() {
    let bytes = fields_doc();
    let toc = Options {
        fields: false,
        ..Options::default()
    };
    let out = run(&bytes, &toc, &FakeWord).unwrap();
    assert_eq!((out.tocs.len(), out.fields.len()), (1, 0));
    let fields = Options {
        toc: false,
        ..Options::default()
    };
    let out = run(&bytes, &fields, &FakeWord).unwrap();
    assert!(out.tocs.is_empty() && !out.fields.is_empty());
    assert!(out.bookmarks.is_empty());
    let t = texts(&out.bytes.unwrap());
    assert_eq!(t, texts(&fake_save(&bytes, false, true).unwrap()));
}

#[test]
fn counting_pages_only_returns_no_file() {
    let bytes = edit(&fields_doc(), "word/document.xml", |x| {
        x.replacen(
            "<w:p>",
            r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p><w:p>"#,
            1,
        )
    });
    let none = Options {
        toc: false,
        fields: false,
        ..Options::default()
    };
    let out = run(&bytes, &none, &FakeWord).unwrap();
    assert!(out.bytes.is_none() && out.base.is_none());
    assert_eq!(out.pages, 2);
    assert_eq!(out.sections.len(), 1);
    assert!(out.tocs.is_empty() && out.fields.is_empty());
}

/// 把 Word 存的文件改坏的一种办法
type Tamper = fn(&mut Vec<u8>);

#[test]
fn verify_stops_bad_output() {
    let bytes = fields_doc();
    let tampers: [(&str, Tamper); 4] = [
        ("域外的字", |b| {
            *b = edit(b, "word/document.xml", |x| {
                x.replacen("本章引言", "本章引子", 1)
            })
        }),
        ("域代码", |b| {
            *b = edit(b, "word/document.xml", |x| {
                x.replacen("SEQ 表 \\* ROMAN", "SEQ 表 \\* ARABIC", 1)
            })
        }),
        ("没动的部件", |b| {
            *b = edit(b, "word/styles.xml", |x| {
                x.replacen("</w:styles>", "<w:style w:styleId=\"x\"/></w:styles>", 1)
            })
        }),
        ("书签", |b| {
            *b = edit(b, "word/document.xml", |x| {
                let re =
                    regex::Regex::new(r#"<w:bookmarkStart [^>]*w:name="_Ref100000001"[^>]*/>"#)
                        .unwrap();
                re.replace(x, "").into_owned()
            })
        }),
    ];
    for (what, t) in tampers {
        let r = update::run_tampered(&bytes, &Options::default(), &FakeWord, &Cancel::new(), t);
        assert!(matches!(r, Err(Error::VerifyFailed(_))), "{what}：{r:?}");
    }
    // 不动就过
    update::run_tampered(
        &bytes,
        &Options::default(),
        &FakeWord,
        &Cancel::new(),
        |_| {},
    )
    .unwrap();
}

/// 转格式：Word 先原样另存一份 .docx（底），更新后再存一份
struct Converter;

impl Word for Converter {
    fn update(&self, copy: &[u8], ext: &str, job: &Job, _: &Cancel) -> Result<Saved> {
        assert_eq!(ext, "rtf");
        assert!(copy.starts_with(b"{\\rtf"));
        assert!(job.base && job.save);
        let base = fields_doc();
        Ok(Saved {
            updated: Some(fake_save(&base, job.toc, job.fields)?),
            base: Some(base),
            pages: 3,
            section_ends: vec![1, 3],
            words: Some(42),
        })
    }
}

#[test]
fn converted_files_are_grafted_onto_words_own_copy() {
    let rtf = b"{\\rtf1\\ansi \\pard hello\\par}".to_vec();
    let out = run(&rtf, &Options::default(), &Converter).unwrap();
    assert_eq!(out.converted, Some(engine_word::Format::Rtf));
    assert_eq!((out.pages, out.words), (3, Some(42)));
    let p: Vec<_> = out
        .sections
        .iter()
        .map(|s| (s.pages, s.last_page))
        .collect();
    assert_eq!(p, [(1, 1), (2, 3)]);
    assert_eq!(out.tocs.len(), 1);
    assert_eq!(out.base.as_deref(), Some(fields_doc().as_slice()));
    assert!(!texts(&out.bytes.unwrap()).is_empty());
    // 只数页数不要底
    let none = Options {
        toc: false,
        fields: false,
        ..Options::default()
    };
    struct Count;
    impl Word for Count {
        fn update(&self, _: &[u8], ext: &str, job: &Job, _: &Cancel) -> Result<Saved> {
            assert_eq!(ext, "rtf");
            assert!(!job.base && !job.save);
            Ok(Saved {
                pages: 5,
                section_ends: vec![5],
                ..Saved::default()
            })
        }
    }
    let out = run(&rtf, &none, &Count).unwrap();
    assert_eq!((out.pages, out.bytes.is_none()), (5, true));
}

#[test]
fn refused_inputs() {
    // 带宏的 .doc 不交给 Word
    let mut doc = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    doc.resize(512, 0);
    for n in ["WordDocument", "Macros"] {
        doc.extend(n.encode_utf16().flat_map(u16::to_le_bytes));
    }
    let r = run(&doc, &Options::default(), &FakeWord);
    assert!(matches!(r, Err(Error::Unsupported(_))), "{r:?}");
    // 不是 Word 文件
    let r = run(b"%PDF-1.7", &Options::default(), &FakeWord);
    assert!(matches!(r, Err(Error::NotDocx { .. })), "{r:?}");
}

#[test]
fn macro_documents_reach_word_without_macros() {
    // .docm：交给 Word 的副本去掉宏，搬回去的是原件，宏还在
    let mut pkg = Package::read(&fields_doc()).unwrap();
    pkg.set("word/vbaProject.bin", b"fake vba".to_vec());
    let ct = pkg
        .get_str("[Content_Types].xml")
        .unwrap()
        .replace(
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
            "application/vnd.ms-word.document.macroEnabled.main+xml",
        )
        .replace("</Types>", r#"<Default Extension="bin" ContentType="application/vnd.ms-office.vbaProject"/></Types>"#);
    pkg.set("[Content_Types].xml", ct.into_bytes());
    let rels = pkg.get_str("word/_rels/document.xml.rels").unwrap().replace(
        "</Relationships>",
        r#"<Relationship Id="rIdVba" Type="http://schemas.microsoft.com/office/2006/relationships/vbaProject" Target="vbaProject.bin"/></Relationships>"#,
    );
    pkg.set("word/_rels/document.xml.rels", rels.into_bytes());
    let docm = pkg.write().unwrap();
    let seen = std::cell::Cell::new(false);
    struct Check<'a>(&'a std::cell::Cell<bool>);
    impl Word for Check<'_> {
        fn update(&self, copy: &[u8], ext: &str, job: &Job, cancel: &Cancel) -> Result<Saved> {
            let p = Package::read(copy)?;
            assert!(p.get("word/vbaProject.bin").is_none());
            assert!(!p.get_str("[Content_Types].xml")?.contains("macroEnabled"));
            assert!(
                !p.get_str("word/_rels/document.xml.rels")?
                    .contains("vbaProject")
            );
            self.0.set(true);
            FakeWord.update(copy, ext, job, cancel)
        }
    }
    let out = run(&docm, &Options::default(), &Check(&seen)).unwrap();
    assert!(seen.get());
    let new = Package::read(&out.bytes.unwrap()).unwrap();
    assert_eq!(new.get("word/vbaProject.bin"), Some(&b"fake vba"[..]));
    assert!(
        new.get_str("[Content_Types].xml")
            .unwrap()
            .contains("macroEnabled")
    );
}

// ---- 工具包（`tools::call`，假 Word） ----

fn call(args: Value) -> std::result::Result<Output, ToolError> {
    update::use_fake_word(true);
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    engine_word::tools::call("word_update", &args, &host.ctx(&cancel))
}

fn sample_file(name: &str, bytes: &[u8]) -> String {
    let dir = std::env::temp_dir().join(format!("engine-word-update-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path.to_string_lossy().into_owned()
}

#[test]
fn tool_delivers_previews_and_counts() {
    let file = sample_file("论文.docx", &fields_doc());
    let out = call(json!({ "file": file })).unwrap();
    assert_eq!(out.attachments.len(), 1, "{}", out.text);
    assert_eq!(out.data["name"], json!("论文.docx"));
    assert!(
        out.text
            .starts_with("改好了「论文.docx」：借 Word 更新了 1 个目录、"),
        "{}",
        out.text
    );
    assert!(out.text.contains("一共 1 页（Word 数的）"));
    assert_eq!(out.data["tocs"][0]["paras_after"], json!(3));
    assert!(out.data["items"].as_array().is_some_and(|a| !a.is_empty()));

    let only = call(json!({ "file": file, "check_only": true })).unwrap();
    assert!(only.attachments.is_empty());
    assert_eq!(only.data["check_only"], json!(true));
    assert!(only.data.get("bytes").is_none());
    assert_eq!(only.data["items"], out.data["items"]);

    let count = call(json!({ "file": file, "what": [] })).unwrap();
    assert!(count.attachments.is_empty());
    assert_eq!(count.data["pages"], json!(1));
    assert!(count.text.contains("这次只数页数"), "{}", count.text);

    let bad = call(json!({ "file": file, "what": ["pages"] })).unwrap_err();
    assert_eq!(bad.kind, "bad_args");
    let bad = call(json!({ "file": file, "skip": ["DATE;"] })).unwrap_err();
    assert_eq!(bad.kind, "bad_args");
}

/// 目录第二段（最后一段）的位置：(段开头, `</w:p>` 的位置)
fn toc_last_para(x: &str) -> (usize, usize) {
    let toc = x.find("TOC \\o").unwrap();
    let first_end = toc + x[toc..].find("</w:p>").unwrap();
    let start = first_end + x[first_end..].find("<w:p").unwrap();
    let end = start + x[start..].find("</w:p>").unwrap();
    (start, end)
}

#[test]
fn toc_with_a_drawing_inside_is_left_alone() {
    // 目录里夹着图（模板的批注框这类）：Word 更新目录会删掉，不搬
    let bytes = edit(&fields_doc(), "word/document.xml", |x| {
        let (_, end) = toc_last_para(x);
        format!("{}<w:r><w:drawing/></w:r>{}", &x[..end], &x[end..])
    });
    let out = run(&bytes, &Options::default(), &FakeWord).unwrap();
    assert!(out.tocs.is_empty());
    assert_eq!(out.skipped.len(), 1, "{:?}", out.skipped);
    assert!(
        out.skipped[0].why.contains("图片或文本框"),
        "{:?}",
        out.skipped
    );
    assert!(part(&out.bytes.unwrap(), "word/document.xml").contains("<w:drawing/>"));
}

#[test]
fn bookmarks_crossing_the_toc_edge_are_kept() {
    // 一个书签从目录中间开头、在目录后面结尾，一个空书签在目录中间：都留着，目录照换
    let bytes = edit(&fields_doc(), "word/document.xml", |x| {
        let (start, end) = toc_last_para(x);
        let gt = start + x[start..].find('>').unwrap() + 1;
        let after = end + 6;
        let next_end = after + x[after..].find("</w:p>").unwrap();
        format!(
            r#"{}<w:bookmarkStart w:id="777" w:name="cross"/><w:bookmarkStart w:id="778" w:name="empty"/><w:bookmarkEnd w:id="778"/>{}<w:bookmarkEnd w:id="777"/>{}"#,
            &x[..gt],
            &x[gt..next_end],
            &x[next_end..]
        )
    });
    let out = run(&bytes, &Options::default(), &FakeWord).unwrap();
    assert_eq!(out.tocs.len(), 1, "{:?}", out.skipped);
    let doc = part(&out.bytes.unwrap(), "word/document.xml");
    for name in ["cross", "empty"] {
        assert!(doc.contains(&format!(r#"w:name="{name}""#)), "{name}");
    }
    // 书签里夹着目录的字的，不搬
    let bytes = edit(&fields_doc(), "word/document.xml", |x| {
        let (start, end) = toc_last_para(x);
        let gt = start + x[start..].find('>').unwrap() + 1;
        format!(
            r#"{}<w:bookmarkStart w:id="779" w:name="wrap"/>{}<w:bookmarkEnd w:id="779"/>{}"#,
            &x[..gt],
            &x[gt..end],
            &x[end..]
        )
    });
    let out = run(&bytes, &Options::default(), &FakeWord).unwrap();
    assert!(out.tocs.is_empty());
    assert!(out.skipped[0].why.contains("「wrap」"), "{:?}", out.skipped);
}

#[test]
#[ignore = "ENGINE_WORD_EQ 指向 Word 另存的三份样例目录"]
fn saved_math_fields() {
    let dir = std::path::PathBuf::from(std::env::var_os("ENGINE_WORD_EQ").unwrap());
    let get = |file: &str| std::fs::read(dir.join(file)).unwrap();
    let original = get("eq.docx");
    for file in ["eq.docx", "re.docx", "re2.docx"] {
        let bytes = get(file);
        let d = Document::open(&bytes).unwrap();
        let fs = engine_word::math::list(&d).unwrap();
        assert!(fs.iter().all(|x| !x.latex.contains("SEQ")), "{file}");
        assert!(
            fs.iter().filter(|x| x.number.is_some()).count() >= 2,
            "{file}"
        );
        assert!(
            fs.iter().filter(|x| x.number_mode == Some("seq")).count() >= 2,
            "{file}"
        );
        let fresh = engine_word::fields::refresh(&d).unwrap();
        if file == "re2.docx" {
            assert!(!fresh.pending.iter().any(|v| v.code.contains("SEQ")));
        }
        let xml = d.package().get_str(d.main_part()).unwrap();
        let tree = roxmltree::Document::parse(&xml).unwrap();
        let native: Vec<_> = tree
            .descendants()
            .filter(|n| n.has_tag_name((engine_word::NS_M, "oMathPara")))
            .collect();
        assert!(
            native
                .iter()
                .filter_map(|n| n.parent())
                .filter_map(engine_word::equation_numbers::native_number)
                .count()
                >= 2,
            "{file}"
        );
    }
    struct Resaved(Vec<u8>);
    impl Word for Resaved {
        fn update(&self, _: &[u8], _: &str, _: &Job, _: &Cancel) -> Result<Saved> {
            Ok(Saved {
                updated: Some(self.0.clone()),
                pages: 1,
                ..Saved::default()
            })
        }
    }
    let out = run(
        &original,
        &Options {
            toc: false,
            ..Default::default()
        },
        &Resaved(get("re2.docx")),
    )
    .unwrap();
    assert!(
        out.fields.iter().any(|x| x.code.contains("SEQ")),
        "{:?}",
        out.skipped
    );
}
