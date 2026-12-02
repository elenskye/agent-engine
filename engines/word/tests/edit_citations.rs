//! 润色写回 Phase 5（设计稿 §5，`decisions/0006`、`0008`）：带引文的段改引文前后的字，Zotero 的域、Pith 的引文控件
//! 逐字节不变；改到引文里面的那一处不改、说得清；脚注、尾注、页眉页脚也能改；参考文献表、页码照旧不能改。

#![cfg(feature = "samples")]

use std::io::Write;

use engine_word::Document;
use engine_word::edit::{self, Edit, Edited, In};
use engine_word::package::Package;
use engine_word::read::{HeaderKind, Parts, ReadOptions, View};
use engine_word::samples;

mod fields;
use fields::fields_and_controls;

fn polish() -> Vec<u8> {
    samples::build_polish().write().unwrap()
}

fn all(bytes: &[u8]) -> engine_word::Reading {
    Document::open(bytes)
        .unwrap()
        .read(&ReadOptions {
            parts: Parts::ALL,
            view: View::Marked,
            ..ReadOptions::ALL
        })
        .unwrap()
}

fn apply(bytes: &[u8], edits: &[Edit]) -> Edited {
    edit::apply(&Document::open(bytes).unwrap(), edits).unwrap()
}

fn part(bytes: &[u8], name: &str) -> String {
    Package::read(bytes).unwrap().get_str(name).unwrap()
}

#[test]
fn field_extractor_sees_fields_with_run_formatting() {
    let xml = r#"<w:p><w:r w:rsidRPr="1"><w:rPr><w:b/></w:rPr><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> ADDIN ZOTERO_ITEM {} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>[1]</w:t></w:r><w:r w:rsidR="2"><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t>后文</w:t></w:r><w:fldSimple w:instr=" PAGE "><w:r><w:t>3</w:t></w:r></w:fldSimple><w:sdt><w:sdtPr/><w:sdtContent><w:r><w:t>（张三，2020）</w:t></w:r></w:sdtContent></w:sdt></w:p>"#;
    let found = fields_and_controls(xml);
    assert_eq!(found.len(), 3, "{found:?}");
    assert!(found[0].starts_with(r#"<w:r w:rsidRPr="1">"#) && found[0].ends_with("</w:r>"));
    assert!(!found[0].contains("后文"));
}

fn note(place: In, note: usize, para: usize, starts: &str, text: &str) -> Edit {
    Edit {
        place,
        note: Some(note),
        ..Edit::body(para, starts, text)
    }
}

fn header(
    place: In,
    section: usize,
    kind: HeaderKind,
    para: usize,
    starts: &str,
    text: &str,
) -> Edit {
    Edit {
        place,
        section: Some(section),
        kind: Some(kind),
        ..Edit::body(para, starts, text)
    }
}

#[test]
fn words_around_citations_change_and_citations_stay_byte_for_byte() {
    let b = polish();
    let before = part(&b, "word/document.xml");
    let out = apply(
        &b,
        &[
            Edit::body(
                2,
                "政治效能感",
                "政治效能感是公民参与政治的重要前提（Campbell 等，1954）。后来的研究进一步区分了内在效能感与外在效能感（Niemi 等，1991）。",
            ),
            Edit::body(
                3,
                "国内研究",
                "国内已有研究（张三，2020）大多以问卷为主，**缺少追踪数据**。",
            ),
            Edit::body(6, "如表", "如表1所示，样本覆盖了三个城市。"),
            Edit::body(11, "表 1", "表 1 三个城市的样本分布"),
        ],
    );
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    assert_eq!(out.changed.len(), 4);
    assert_eq!(out.parts, ["word/document.xml"]);
    let r = all(&out.bytes);
    assert_eq!(
        r.paras[1].plain,
        "政治效能感是公民参与政治的重要前提（Campbell 等，1954）。后来的研究进一步区分了内在效能感与外在效能感（Niemi 等，1991）。"
    );
    assert_eq!(
        r.paras[2].text,
        "国内已有研究（张三，2020）大多以问卷为主，**缺少追踪数据**。"
    );
    assert_eq!(r.paras[5].plain, "如表1所示，样本覆盖了三个城市。");
    assert_eq!(r.paras[10].plain, "表 1 三个城市的样本分布");
    // Zotero 的域（域代码拆在两个 run 里的那个也算）、Pith 的引文控件、交叉引用、题注编号：原文一字节不差
    let after = part(&out.bytes, "word/document.xml");
    let old = fields_and_controls(&before);
    assert!(old.len() >= 6, "{}", old.len());
    assert_eq!(fields_and_controls(&after), old);
    // 后面的段一字不差
    let a = all(&b);
    for i in [0, 3, 6, 7, 8, 9, 11, 17, 18, 19, 20, 21, 22] {
        assert_eq!(r.paras[i].plain, a.paras[i].plain, "第 {} 段", i + 1);
    }
}

#[test]
fn touching_a_citation_leaves_that_spot_and_changes_the_rest() {
    let b = polish();
    let out = apply(
        &b,
        &[
            // 引文改成英文：这一处不改；前面「是」→「乃」照改
            Edit::body(
                2,
                "政治效能感",
                "政治效能感乃公民参与的重要前提（Campbell et al., 1954）。后续研究进一步区分了内在效能感与外在效能感（Niemi 等，1991）。",
            ),
            // 删掉引文：不改
            Edit::body(3, "国内研究", "国内研究多以问卷为主，**缺少追踪数据**。"),
        ],
    );
    let whys: Vec<&str> = out.rejected.iter().map(|r| r.why.as_str()).collect();
    assert_eq!(whys.len(), 2, "{whys:?}");
    assert!(
        whys[0].contains("改到了引文「（Campbell 等，1954）」"),
        "{}",
        whys[0]
    );
    assert!(
        whys[1].contains("改到了引文「（张三，2020）」"),
        "{}",
        whys[1]
    );
    assert_eq!(out.changed.len(), 1);
    assert!(out.changed[0].partial);
    let r = all(&out.bytes);
    assert_eq!(
        r.paras[1].plain,
        "政治效能感乃公民参与的重要前提（Campbell 等，1954）。后续研究进一步区分了内在效能感与外在效能感（Niemi 等，1991）。"
    );
    assert_eq!(
        r.paras[2].plain,
        "国内研究（张三，2020）多以问卷为主，缺少追踪数据。"
    );
    // 整段删不了
    let out = apply(&b, &[Edit::body(3, "国内", "")]);
    assert!(out.changed.is_empty());
    assert!(
        out.rejected[0].why.contains("里有引文，不能整段删"),
        "{:?}",
        out.rejected
    );
}

#[test]
fn bibliography_page_numbers_and_comments_stay_locked() {
    let b = polish();
    let out = apply(
        &b,
        &[
            Edit::body(20, "[1]", "[1] 改了"),
            header(In::Footer, 1, HeaderKind::Default, 1, "", "第 3 页"),
        ],
    );
    assert!(out.changed.is_empty());
    assert_eq!(
        out.rejected
            .iter()
            .map(|r| r.why.as_str())
            .collect::<Vec<_>>(),
        [
            "第 20 段不能改：域（参考文献表）",
            "第 1 节页脚不能改：域（页码）"
        ]
    );
}

/// 一段里开头、末尾是引文时，前后新加的字另写一个 run，放在域的外面
#[test]
fn new_words_next_to_a_field_go_outside_it() {
    let field = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> ADDIN ZOTERO_ITEM CSL_CITATION {} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:t>[1]</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
    let doc = tiny(&format!(
        r#"<w:p>{field}<w:r><w:rPr><w:b/></w:rPr><w:t>后文</w:t></w:r></w:p><w:p><w:r><w:t>前文</w:t></w:r>{field}</w:p>"#
    ));
    let out = apply(
        &doc,
        &[
            Edit::body(1, "[1]", "前面[1]**后文**"),
            Edit::body(2, "前文", "前文[1]。"),
        ],
    );
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    let xml = part(&out.bytes, "word/document.xml");
    assert!(
        xml.contains(&format!(
            r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">前面</w:t></w:r>{field}"#
        )) || xml.contains(&format!(
            r#"<w:p><w:r><w:t xml:space="preserve">前面</w:t></w:r>{field}"#
        )),
        "{xml}"
    );
    assert!(
        xml.contains(&format!(
            r#"{field}<w:r><w:t xml:space="preserve">。</w:t></w:r></w:p>"#
        )),
        "{xml}"
    );
    let r = all(&out.bytes);
    assert_eq!(r.paras[0].text, "前面[1]**后文**");
    assert_eq!(r.paras[1].text, "前文[1]。");
}

#[test]
fn footnotes_endnotes_and_headers_change_too() {
    let b = polish();
    let out = apply(
        &b,
        &[
            note(In::Footnote, 1, 2, "这一脚注", "这一脚注的第二段，含英文。"),
            note(
                In::Footnote,
                1,
                1,
                "效能感",
                " 效能感的定义见Campbell 等（1954）第 187 页。",
            ),
            note(In::Endnote, 1, 1, "三个城市", " 三个城市均为虚构。"),
            header(
                In::Header,
                1,
                HeaderKind::Even,
                1,
                "示例大学",
                "示例大学硕士论文",
            ),
            header(
                In::Header,
                1,
                HeaderKind::Default,
                1,
                "政治效能感",
                "政治效能感研究",
            ),
        ],
    );
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    assert_eq!(out.changed.len(), 5);
    let mut parts = out.parts.clone();
    parts.sort();
    assert_eq!(parts.len(), 4, "{parts:?}");
    assert_eq!(&parts[..2], ["word/endnotes.xml", "word/footnotes.xml"]);
    assert!(parts[2..].iter().all(|p| p.starts_with("word/header")));
    let r = all(&out.bytes);
    let notes: Vec<&str> = r.notes.iter().map(|p| p.plain.as_str()).collect();
    assert_eq!(
        notes,
        [
            " 效能感的定义见Campbell 等（1954）第 187 页。",
            "这一脚注的第二段，含英文。",
            " 三个城市均为虚构。"
        ]
    );
    let heads: Vec<&str> = r.headers.iter().map(|p| p.plain.as_str()).collect();
    assert_eq!(heads[0], "示例大学硕士论文");
    assert_eq!(heads[1], "政治效能感研究");
    // 脚注里的引文域原样
    let (a, b2) = (
        part(&b, "word/footnotes.xml"),
        part(&out.bytes, "word/footnotes.xml"),
    );
    assert_eq!(fields_and_controls(&a), fields_and_controls(&b2));
    // 正文、别的部件逐字节不变
    let (p0, p1) = (
        Package::read(&b).unwrap(),
        Package::read(&out.bytes).unwrap(),
    );
    for e in &p0.entries {
        if !out.parts.contains(&e.name) {
            assert_eq!(p1.get(&e.name), Some(e.data.as_slice()), "{}", e.name);
        }
    }
}

#[test]
fn notes_and_headers_change_only_their_words() {
    let b = polish();
    let out = apply(
        &b,
        &[
            note(In::Footnote, 1, 2, "", "第二段\n\n第三段"),
            note(In::Footnote, 1, 2, "", "# 标题"),
            note(In::Footnote, 2, 1, "", "x"),
            note(In::Endnote, 1, 3, "", "x"),
            header(In::Header, 2, HeaderKind::Default, 1, "", "x"),
            header(In::Header, 1, HeaderKind::Default, 1, "不对", "x"),
        ],
    );
    assert!(out.changed.is_empty());
    let got: Vec<(&str, &str)> = out
        .rejected
        .iter()
        .map(|r| (r.kind, r.why.as_str()))
        .collect();
    assert_eq!(got[0].0, "not_editable");
    assert!(got[0].1.contains("不能加段"), "{}", got[0].1);
    assert!(got[1].1.contains("给了两处改动"), "{}", got[1].1);
    assert_eq!(got[2], ("bad_range", "没有脚注 2：正文里一共引用了 1 条"));
    assert_eq!(got[3], ("bad_range", "尾注 1没有第 3 段：一共 1 段"));
    assert_eq!(got[4], ("bad_range", "没有第 2 节：一共 1 节"));
    assert_eq!(got[5].0, "para_mismatch");
    // 清空一段脚注：字删光，段留着
    let out = apply(&b, &[note(In::Footnote, 1, 2, "这一", "")]);
    assert_eq!(out.changed.len(), 1);
    assert_eq!(all(&out.bytes).notes[1].plain, "");
}

#[test]
fn edits_can_be_made_from_what_reading_gave() {
    let b = polish();
    let r = all(&b);
    // 照「读」给的每一段（正文、脚注、页眉页脚）原样写回：一处都不改
    let edits: Vec<Edit> = r
        .paras
        .iter()
        .chain(&r.notes)
        .chain(&r.headers)
        .filter(|p| p.fixed.is_none_or(|f| f == "空段"))
        .map(|p| Edit::for_para(p, p.text.clone()))
        .collect();
    assert!(edits.len() > 20);
    let out = apply(&b, &edits);
    assert!(out.changed.is_empty() && out.rejected.is_empty());
    // 用 id 改脚注
    let first_note = &r.notes[1];
    let out = apply(&b, &[Edit::for_para(first_note, "改过的第二段")]);
    assert_eq!(out.changed[0].label, "脚注 1 第 2 段");
    assert_eq!(all(&out.bytes).notes[1].plain, "改过的第二段");
}

const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;

fn tiny(body: &str) -> Vec<u8> {
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {W}><w:body>{body}<w:sectPr/></w:body></w:document>"#
    );
    let ct = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
    let rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, text) in [
        ("[Content_Types].xml", ct),
        ("_rels/.rels", rels),
        ("word/document.xml", document.as_str()),
    ] {
        w.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        w.write_all(text.as_bytes()).unwrap();
    }
    w.finish().unwrap().into_inner()
}

/// 给站主在 Word 里点 Zotero「Refresh」用的副本（本机、默认不跑）：真实论文副本里每段带引文的段，在引文后面
/// 加一个「（改）」，写到 `local/word/zotero-check/`
///
///   ENGINE_WORD_REAL=local cargo test --features samples --test edit_citations -- --ignored --nocapture
#[test]
#[ignore = "真实副本只在本机：ENGINE_WORD_REAL=<目录>"]
fn zotero_check_copy() {
    let dir = std::path::PathBuf::from(
        std::env::var_os("ENGINE_WORD_REAL").expect("设 ENGINE_WORD_REAL"),
    );
    let src = dir.join("real-thesis/src/毕业论文_终稿.docx");
    let bytes = std::fs::read(&src).unwrap();
    let r = all(&bytes);
    let mut edits = Vec::new();
    for p in r.paras.iter().filter(|p| p.fixed.is_none() && !p.copy) {
        let Some(cite) = p
            .locked
            .iter()
            .find(|l| l.kind == "引文" && !l.text.is_empty())
        else {
            continue;
        };
        let Some(at) = p.text.find(&cite.text) else {
            continue;
        };
        let end = at + cite.text.len();
        let new = format!("{}（改）{}", &p.text[..end], &p.text[end..]);
        edits.push(Edit::for_para(p, new));
    }
    let out = apply(&bytes, &edits);
    println!(
        "带引文的段 {} 段：改了 {}，没改 {}",
        edits.len(),
        out.changed.len(),
        out.rejected.len()
    );
    for x in &out.rejected {
        println!("  {}：{}", x.label, x.why);
    }
    assert!(!out.changed.is_empty());
    let before = part(&bytes, "word/document.xml");
    let after = part(&out.bytes, "word/document.xml");
    let old = fields_and_controls(&before);
    let zotero = old.iter().filter(|f| f.contains("ADDIN ZOTERO_")).count();
    println!(
        "域和控件 {} 个，其中 Zotero 的 {zotero} 个，原文逐字节比",
        old.len()
    );
    assert!(zotero >= 64, "{zotero}");
    assert_eq!(fields_and_controls(&after), old);
    let out_dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/word/zotero-check");
    std::fs::create_dir_all(&out_dir).unwrap();
    let path = out_dir.join("毕业论文_终稿-引文旁加了（改）.docx");
    std::fs::write(&path, &out.bytes).unwrap();
    println!("{}", path.display());
}
