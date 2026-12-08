//! 题注（1.2.0 第 11 期，`decisions/0020`）：`caption::build` 照文档里已有的题注写新的。
//! 每个例子：写出来、插进文档、用「读」读回（字 = `plain`）、`word_check` 的「图表按章编号」认得出。
#![cfg(feature = "samples")]

use engine_word::caption::{self, Built, Caption};
use engine_word::checks::{self, Kind};
use engine_word::package::Package;
use engine_word::read::ReadOptions;
use engine_word::{Document, samples};

const CAPTION_STYLE: &str = "a5";

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn r(text: &str) -> String {
    format!(
        r#"<w:r><w:t xml:space="preserve">{}</w:t></w:r>"#,
        esc(text)
    )
}

fn p(style: Option<&str>, inner: &str) -> String {
    let ppr = style
        .map(|s| format!(r#"<w:pPr><w:pStyle w:val="{s}"/></w:pPr>"#))
        .unwrap_or_default();
    format!("<w:p>{ppr}{inner}</w:p>")
}

fn text(t: &str) -> String {
    p(None, &r(t))
}

fn h1(t: &str) -> String {
    p(Some("1"), &r(t))
}

/// 普通字的题注
fn cap(t: &str) -> String {
    format!(
        r#"<w:p><w:pPr><w:pStyle w:val="{CAPTION_STYLE}"/><w:jc w:val="center"/></w:pPr><w:r><w:rPr><w:rFonts w:eastAsia="黑体"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
        esc(t)
    )
}

/// 复杂域
fn fld(instr: &str, result: &str) -> String {
    format!(
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve">{instr}</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>{result}</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#
    )
}

/// Word 按章插的题注：「表 」+ STYLEREF + 「-」+ SEQ \s 1 + 题目
fn word_cap(label: &str, chapter: &str, seq: u32, title: &str) -> String {
    format!(
        r#"<w:p><w:pPr><w:pStyle w:val="{CAPTION_STYLE}"/><w:keepNext/><w:jc w:val="center"/></w:pPr>{}{}{}{}{}</w:p>"#,
        r(&format!("{label} ")),
        fld(" STYLEREF 1 \\s ", chapter),
        r("-"),
        fld(&format!(" SEQ {label} \\* ARABIC \\s 1 "), &seq.to_string()),
        r(&format!(" {title}"))
    )
}

/// 一份文档：正文是这些段（样式表来自合成样本：标题 1 的 ID 是 1，题注是 a5）
fn doc(body: &[String]) -> Document {
    open(&pkg(body))
}

fn pkg(body: &[String]) -> Package {
    let mut pkg = samples::build_tables();
    let xml = pkg.get_str("word/document.xml").unwrap();
    let (head, rest) = xml.split_once("<w:body>").unwrap();
    let sect = &rest[rest.find("<w:sectPr").unwrap()..rest.find("</w:body>").unwrap()];
    pkg.set(
        "word/document.xml",
        format!(
            "{head}<w:body>{}{sect}</w:body></w:document>",
            body.concat()
        )
        .into_bytes(),
    );
    pkg
}

fn open(pkg: &Package) -> Document {
    Document::open(&pkg.write().unwrap()).unwrap()
}

/// 写好的题注插在第 `at` 段后面（正文全是段落），读回来
fn insert(body: &[String], at: usize, built: &Built) -> Document {
    let mut b = body.to_vec();
    b.insert(at, built.xml.clone());
    doc(&b)
}

fn plain_at(doc: &Document, para: usize) -> String {
    doc.read(&ReadOptions::ALL).unwrap().paras[para - 1]
        .plain
        .clone()
}

fn by_chapter(doc: &Document) -> checks::Outcome {
    checks::run(&doc.outline().unwrap(), Kind::CaptionByChapter, None, None)
}

fn table(title: &str) -> Caption {
    Caption {
        label: "表".into(),
        title: title.into(),
        style: None,
    }
}

fn figure(title: &str) -> Caption {
    Caption {
        label: "图".into(),
        title: title.into(),
        style: None,
    }
}

#[test]
fn no_captions_yet_writes_a_seq_field() {
    let body = vec![h1("第1章 绪论"), text("正文。")];
    let d = doc(&body);
    let b = caption::build(&d, 2, &table("样本描述")).unwrap();
    assert_eq!(b.number, "1");
    assert_eq!(b.plain, "表 1 样本描述");
    assert!(b.warnings.is_empty(), "{:?}", b.warnings);
    assert!(
        b.xml
            .contains(r#"<w:instrText xml:space="preserve"> SEQ 表 \* ARABIC </w:instrText>"#)
    );
    assert!(b.xml.contains(r#"<w:fldChar w:fldCharType="separate"/>"#));
    assert!(
        b.xml
            .contains(&format!(r#"<w:pStyle w:val="{CAPTION_STYLE}"/>"#))
    );
    let new = insert(&body, 2, &b);
    assert_eq!(plain_at(&new, 3), b.plain);
    let seen = caption::scan(&new).unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].para, 3);
    assert!(seen[0].seq_field.as_deref().unwrap().contains("SEQ 表"));
    let c = by_chapter(&new);
    assert_eq!(c.value, "按章 0 个，不按章 1 个");
    // 读的时候题注编号是锁着的域
    let r = new.read(&ReadOptions::ALL).unwrap();
    assert!(
        r.paras[2].locked.iter().any(|l| l.text == "1"),
        "{:?}",
        r.paras[2].locked
    );
}

#[test]
fn plain_captions_by_chapter_stay_plain() {
    let body = vec![
        h1("第1章 绪论"),
        cap("表 1-1 甲"),
        text("正文。"),
        h1("第2章 方法"),
        text("正文。"),
        cap("表 2-1 乙"),
        text("正文。"),
        cap("表 2-2 丙"),
    ];
    let d = doc(&body);
    // 插在表 2-1 后面：2-2，后面的没顺延
    let b = caption::build(&d, 6, &table("新")).unwrap();
    assert_eq!((b.number.as_str(), b.plain.as_str()), ("2-2", "表 2-2 新"));
    assert!(!b.xml.contains("SEQ"), "{}", b.xml);
    assert!(
        b.xml.contains(r#"<w:rFonts w:eastAsia="黑体"/>"#),
        "照抄字的格式"
    );
    assert!(b.xml.contains(r#"<w:jc w:val="center"/>"#), "照抄段落属性");
    assert_eq!(b.warnings.len(), 1);
    assert!(
        b.warnings[0].contains("后面的 1 个表题编号没顺延"),
        "{:?}",
        b.warnings
    );
    let new = insert(&body, 6, &b);
    assert_eq!(plain_at(&new, 7), b.plain);
    assert_eq!(by_chapter(&new).value, "按章 4 个，不按章 0 个");
    // 这一章还没有图：照表题的写法，章号取这一章的表题
    let f = caption::build(&d, 8, &figure("流程")).unwrap();
    assert_eq!(f.plain, "图 2-1 流程");
    assert!(f.warnings.is_empty(), "{:?}", f.warnings);
    // 第一章末尾：1-2
    let b = caption::build(&d, 3, &table("")).unwrap();
    assert_eq!(b.plain, "表 1-2");
}

#[test]
fn plain_flat_captions_keep_their_gaps() {
    let body = vec![text("正文。"), cap("表1：甲"), text("正文。")];
    let d = doc(&body);
    let b = caption::build(&d, 3, &table("乙")).unwrap();
    assert_eq!(b.plain, "表2：乙");
    assert!(!b.xml.contains("SEQ"));
    let new = insert(&body, 3, &b);
    assert_eq!(plain_at(&new, 4), "表2：乙");
    assert_eq!(by_chapter(&new).value, "按章 0 个，不按章 2 个");
}

#[test]
fn seq_with_styleref_copies_the_switches() {
    let body = vec![
        h1("第1章 绪论"),
        word_cap("表", "1", 1, "甲"),
        text("正文。"),
        h1("第2章 方法"),
        text("正文。"),
    ];
    let d = doc(&body);
    let seen = caption::scan(&d).unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].number, "1-1");
    assert_eq!(seen[0].styleref.as_deref(), Some(" STYLEREF 1 \\s "));
    // 第二章还没有题注：章号取标题里的「第2章」
    let b = caption::build(&d, 5, &table("乙")).unwrap();
    assert_eq!((b.number.as_str(), b.plain.as_str()), ("2-1", "表 2-1 乙"));
    assert!(
        b.xml
            .contains(r#"<w:instrText xml:space="preserve"> STYLEREF 1 \s </w:instrText>"#)
    );
    assert!(
        b.xml
            .contains(r#"<w:instrText xml:space="preserve"> SEQ 表 \* ARABIC \s 1 </w:instrText>"#)
    );
    assert!(b.xml.contains("<w:keepNext/>"), "照抄段落属性");
    let new = insert(&body, 5, &b);
    assert_eq!(plain_at(&new, 6), "表 2-1 乙");
    assert_eq!(by_chapter(&new).value, "按章 2 个，不按章 0 个");
    // 图：照表题（别类）的写法，SEQ 的名字换成「图」
    let f = caption::build(&d, 2, &figure("示意")).unwrap();
    assert_eq!(f.plain, "图 1-1 示意");
    assert!(f.xml.contains(" SEQ 图 \\* ARABIC \\s 1 "));
}

#[test]
fn seq_with_chapter_in_text() {
    // 「表 1-」是普通字，序号是 SEQ \s 1
    let cap1 = format!(
        r#"<w:p><w:pPr><w:pStyle w:val="{CAPTION_STYLE}"/></w:pPr>{}{}{}</w:p>"#,
        r("表 1-"),
        fld(" SEQ 表 \\* ARABIC \\s 1 ", "1"),
        r("　甲")
    );
    let body = vec![h1("1 绪论"), cap1, h1("2 方法"), text("正文。")];
    let d = doc(&body);
    let b = caption::build(&d, 4, &table("乙")).unwrap();
    assert_eq!(b.plain, "表 2-1　乙");
    assert!(!b.xml.contains("STYLEREF"));
    assert!(b.xml.contains(" SEQ 表 \\* ARABIC \\s 1 "));
    let new = insert(&body, 4, &b);
    assert_eq!(plain_at(&new, 5), b.plain);
    assert_eq!(by_chapter(&new).value, "按章 2 个，不按章 0 个");
}

#[test]
fn chapter_number_from_automatic_heading_numbers() {
    let num = r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="7"/></w:numPr>"#;
    let head = |t: &str| {
        format!(
            r#"<w:p><w:pPr><w:pStyle w:val="1"/>{num}</w:pPr>{}</w:p>"#,
            r(t)
        )
    };
    let body = vec![head("绪论"), cap("表 1.1 甲"), head("方法"), text("正文。")];
    let mut pkg = pkg(&body);
    pkg.set("word/numbering.xml", r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:abstractNum w:abstractNumId="3"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="chineseCounting"/><w:lvlText w:val="第%1章"/><w:lvlJc w:val="left"/></w:lvl></w:abstractNum><w:num w:numId="7"><w:abstractNumId w:val="3"/></w:num></w:numbering>"#.as_bytes().to_vec());
    let rels = pkg
        .get_str("word/_rels/document.xml.rels")
        .unwrap()
        .replace("</Relationships>", r#"<Relationship Id="rIdNum" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/></Relationships>"#);
    pkg.set("word/_rels/document.xml.rels", rels.into_bytes());
    let ct = pkg.get_str("[Content_Types].xml").unwrap().replace("</Types>", r#"<Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/></Types>"#);
    pkg.set("[Content_Types].xml", ct.into_bytes());
    let d = open(&pkg);
    let b = caption::build(&d, 4, &table("乙")).unwrap();
    assert_eq!(b.plain, "表 2.1 乙");
    assert!(b.warnings.is_empty(), "{:?}", b.warnings);
}

#[test]
fn chapter_number_guessed_when_the_heading_has_none() {
    let body = vec![h1("绪论"), cap("表 1-1 甲"), h1("方法"), text("正文。")];
    let d = doc(&body);
    let b = caption::build(&d, 4, &table("乙")).unwrap();
    assert_eq!(b.plain, "表 2-1 乙");
    assert!(
        b.warnings.iter().any(|w| w.contains("认不出")),
        "{:?}",
        b.warnings
    );
}

#[test]
fn english_figures() {
    let body = vec![text("Text."), cap("Figure 1. Overview"), text("Text.")];
    let d = doc(&body);
    let b = caption::build(&d, 3, &figure("Results")).unwrap();
    assert_eq!(b.plain, "Figure 2. Results");
    let new = insert(&body, 3, &b);
    assert_eq!(plain_at(&new, 4), b.plain);
    assert_eq!(caption::scan(&new).unwrap().len(), 2);
    // 没有表题、图题是英文的：表题也写英文
    let t = caption::build(&d, 3, &table("Sample")).unwrap();
    assert_eq!(t.plain, "Table 1. Sample");
}

#[test]
fn inserting_in_the_middle_is_renumbered_by_refresh() {
    let seq = |n: u32, t: &str| {
        format!(
            r#"<w:p><w:pPr><w:pStyle w:val="{CAPTION_STYLE}"/></w:pPr>{}<w:fldSimple w:instr=" SEQ 图 \* ARABIC ">{}</w:fldSimple>{}</w:p>"#,
            r("图 "),
            r(&n.to_string()),
            r(&format!(" {t}"))
        )
    };
    let body = vec![text("正文。"), seq(1, "甲"), text("正文。"), seq(2, "乙")];
    let d = doc(&body);
    let b = caption::build(&d, 1, &figure("新")).unwrap();
    assert_eq!(b.plain, "图 1 新");
    assert!(b.xml.contains(" SEQ 图 \\* ARABIC "), "{}", b.xml);
    // 域的不提醒：工具写好以后调 fields::refresh 重算
    assert!(b.field && b.warnings.is_empty(), "{:?}", b.warnings);
    let new = insert(&body, 1, &b);
    assert_eq!(plain_at(&new, 2), b.plain);
    let r = engine_word::fields::refresh(&new).unwrap();
    let new = engine_word::Document::open(&r.bytes).unwrap();
    assert_eq!(plain_at(&new, 3), "图 2 甲");
    assert_eq!(plain_at(&new, 5), "图 3 乙");
}

#[test]
fn style_given_or_missing() {
    let body = vec![text("正文。")];
    let d = doc(&body);
    let b = caption::build(
        &d,
        1,
        &Caption {
            style: Some("Normal".into()),
            ..table("甲")
        },
    )
    .unwrap();
    assert!(b.xml.contains(r#"<w:pStyle w:val="a"/>"#), "{}", b.xml);
    let b = caption::build(
        &d,
        1,
        &Caption {
            style: Some("没有这个".into()),
            ..table("甲")
        },
    )
    .unwrap();
    assert!(b.warnings.iter().any(|w| w.contains("没有样式")));
    assert!(
        b.xml
            .contains(&format!(r#"<w:pStyle w:val="{CAPTION_STYLE}"/>"#))
    );
    // 标签空、题目分段、段落超出
    assert!(caption::build(&d, 1, &table("a\nb")).is_err());
    assert!(caption::build(&d, 9, &table("a")).is_err());
    assert!(
        caption::build(
            &d,
            1,
            &Caption {
                label: " ".into(),
                ..table("a")
            }
        )
        .is_err()
    );
}
