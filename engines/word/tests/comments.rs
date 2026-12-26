//! 批注（设计稿 §12.3）：`comments::apply` 在合成样本上的每种改动，和 `word_read` 读回的线程。
//! 样本：`build_comments`（新式线程：第 1 段「请检查这几个字是否清楚。」上批注 1 和它的两条回复 2、3，第 2 段批注 4
//! 已解决，第 3 段表格格子里批注 5，第 4–5 段跨段的批注 6）、`build_comments_legacy`（只有 comments.xml，第 1 段批注 1），
//! 另在老式样本后面加几段特别的（重复的字、修订、文本框、目录域、段内的交叉引用域、公式、空段）。
//! 每组都断言：正文每段的字没变、结果里没列的部件逐字节一样。
#![cfg(feature = "samples")]

use engine_word::comments::{self, CommentApplied, CommentOp, Stamp};
use engine_word::package::Package;
use engine_word::read::{Container, ReadOptions, Reading};
use engine_word::{Document, Error, samples};

mod common;
use common::doc_part as part;

const DATE: &str = "2026-12-08T03:04:05Z";

fn open(pkg: &Package) -> Document {
    Document::open(&pkg.write().unwrap()).unwrap()
}

fn stamp(author: &str) -> Stamp {
    Stamp {
        author: author.into(),
        date: DATE.into(),
    }
}

fn read(doc: &Document) -> Reading {
    doc.read(&ReadOptions::ALL).unwrap()
}

/// 改，并核对正文的字没变、没列的部件逐字节一样；交回结果和新文档
fn run(doc: &Document, ops: &[CommentOp]) -> (CommentApplied, Document) {
    run_as(doc, ops, "Agent")
}

fn run_as(doc: &Document, ops: &[CommentOp], author: &str) -> (CommentApplied, Document) {
    let out = comments::apply(doc, ops, &stamp(author)).unwrap();
    assert!(!out.changed.is_empty(), "{:#?}", out.rejected);
    let new = Document::open(&out.bytes).unwrap();
    let (a, b) = (read(doc), read(&new));
    let plain = |r: &Reading| r.paras.iter().map(|p| p.plain.clone()).collect::<Vec<_>>();
    assert_eq!(plain(&a), plain(&b), "正文的字变了");
    for name in doc.package().names() {
        if !out.parts.iter().any(|p| p == name) {
            assert_eq!(
                doc.package().get(name),
                new.package().get(name),
                "{name} 不该变"
            );
        }
    }
    (out, new)
}

/// 「批注 k」第一段
fn comment(r: &Reading, k: usize) -> &engine_word::read::Para {
    let label = format!("批注 {k}");
    r.comments
        .iter()
        .find(|c| c.label == label)
        .unwrap_or_else(|| panic!("没有{label}"))
}

fn about(r: &Reading, k: usize) -> String {
    comment(r, k).about.clone().unwrap_or_default()
}

/// 老式样本后面加几段：重复的字、修订、文本框、目录域、段内的交叉引用域、公式、空段
fn special() -> Package {
    let mut pkg = samples::build_comments_legacy();
    let paras = [
        // 2
        r#"<w:p><w:r><w:t>甲乙甲乙丙</w:t></w:r></w:p>"#,
        // 3
        r#"<w:p><w:r><w:t>改前</w:t></w:r><w:ins w:id="90" w:author="X" w:date="2026-01-01T00:00:00Z"><w:r><w:t>插入的</w:t></w:r></w:ins><w:r><w:t>后面</w:t></w:r></w:p>"#,
        // 4、5（框里的段是第 5 段）
        r#"<w:p><w:r><w:t>带框</w:t></w:r><w:r><w:pict><v:shape style="width:100pt;height:40pt"><v:textbox><w:txbxContent><w:p><w:r><w:t>框里的字</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict></w:r></w:p>"#,
        // 6
        r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \o "1-3" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>目录项</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
        // 7
        r#"<w:p><w:r><w:t>见前文</w:t></w:r><w:fldSimple w:instr=" REF _Ref1 \h "><w:r><w:t>图 1</w:t></w:r></w:fldSimple><w:r><w:t>和后文</w:t></w:r></w:p>"#,
        // 8
        r#"<w:p><w:r><w:t>设</w:t></w:r><m:oMath><m:r><m:t>x</m:t></m:r></m:oMath><w:r><w:t>为变量</w:t></w:r></w:p>"#,
        // 9
        r#"<w:p/>"#,
        // 10
        r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>粗的</w:t></w:r><w:r><w:t xml:space="preserve">和 普通的</w:t></w:r></w:p>"#,
    ]
    .concat();
    let doc = pkg.get_str("word/document.xml").unwrap();
    let at = doc.rfind("<w:sectPr").unwrap();
    let doc = format!("{}{paras}{}", &doc[..at], &doc[at..]);
    pkg.set("word/document.xml", doc.into_bytes());
    pkg
}

/// 老式样本去掉 comments.xml 里的 w14（paraId、命名空间声明），像 Word 2007 写的那样
fn bare_legacy() -> Package {
    let mut pkg = special();
    let x = pkg.get_str("word/comments.xml").unwrap();
    let re = regex::Regex::new(r#" w14:paraId="[0-9A-F]+""#).unwrap();
    let x = re
        .replace_all(&x, "")
        .replace(
            r#"xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml" "#,
            "",
        )
        .replace(r#"mc:Ignorable="w14""#, "");
    pkg.set("word/comments.xml", x.into_bytes());
    pkg
}

/// 一份 word_create 生成的、没有任何批注部件的文档
fn created() -> Package {
    let doc = engine_word::neutral::from_markdown("# 标题\n\n第一段的字。\n\n第二段的字。", &[]);
    let out = engine_word::create::docx(&doc, &Default::default()).unwrap();
    Document::open(&out.bytes).unwrap().into_package()
}

// ---------- 读 ----------

#[test]
fn read_shows_threads_dates_and_resolved() {
    let r = read(&open(&samples::build_comments()));
    let order: Vec<&str> = r.comments.iter().map(|c| c.label.as_str()).collect();
    assert_eq!(
        order,
        ["批注 1", "批注 2", "批注 3", "批注 4", "批注 5", "批注 6"]
    );
    assert_eq!(about(&r, 1), "林青，批在第 1 段「这几个字」，2026-11-07");
    assert_eq!(
        about(&r, 2),
        "周岚，批在第 1 段「这几个字」，2026-11-07，回复批注 1"
    );
    assert_eq!(comment(&r, 3).reply_to, Some(1));
    assert!(about(&r, 4).ends_with("2026-11-07，已解决"));
    assert!(comment(&r, 4).resolved);
    assert!(!comment(&r, 1).resolved);
    let text = r.to_text();
    assert!(
        text.contains(
            "[批注 2]（周岚，批在第 1 段「这几个字」，2026-11-07，回复批注 1）已经查阅。"
        ),
        "{text}"
    );
    // JSON 里只有带线程的批注多这两个字段
    let json = serde_json::to_value(&r).unwrap();
    assert_eq!(json["comments"][1]["reply_to"], 1);
    assert_eq!(json["comments"][3]["resolved"], true);
    assert!(json["comments"][0].get("resolved").is_none());
    assert!(json["comments"][0].get("reply_to").is_none());
}

#[test]
fn legacy_comments_read_as_before() {
    let r = read(&open(&samples::build_comments_legacy()));
    assert_eq!(about(&r, 1), "林青，批在第 1 段「这几个字」");
    let json = serde_json::to_value(&r).unwrap();
    assert!(json["comments"][0].get("resolved").is_none());
}

#[test]
fn replies_follow_their_comment_even_when_filed_later() {
    // 把回复挪到 comments.xml 的最后：读的时候照样跟在原批注后面
    let mut pkg = samples::build_comments();
    let x = pkg.get_str("word/comments.xml").unwrap();
    let start = x.find(r#"<w:comment w:id="1""#).unwrap();
    let end = x.find(r#"<w:comment w:id="3""#).unwrap();
    let moved = x[start..end].to_string();
    let x = format!("{}{}", &x[..start], &x[end..])
        .replace("</w:comments>", &format!("{moved}</w:comments>"));
    pkg.set("word/comments.xml", x.into_bytes());
    let r = read(&open(&pkg));
    let order: Vec<&str> = r.comments.iter().map(|c| c.label.as_str()).collect();
    assert_eq!(
        order,
        ["批注 1", "批注 2", "批注 3", "批注 4", "批注 5", "批注 6"]
    );
}

// ---------- 加 ----------

#[test]
fn add_on_a_whole_paragraph() {
    let doc = open(&samples::build_comments());
    let (out, new) = run(&doc, &[CommentOp::add(2, "这项", None, "整段的意见。")]);
    // 新批注的起点在批注 4 的前面：它是批注 4，原来的往后挪
    assert_eq!(out.changed[0].label, "在第 2 段（整段）上加了批注 4");
    assert_eq!(out.changed[0].comment, Some(4));
    let r = read(&new);
    assert_eq!(r.comments.len(), 7);
    assert_eq!(
        about(&r, 4),
        "Agent，批在第 2 段「这项已解决。」，2026-12-08"
    );
    assert_eq!(comment(&r, 4).plain, "整段的意见。");
    assert!(comment(&r, 5).resolved);
    // 已有的 commentsIds、commentsExtensible 各加一行；people 加作者
    assert_eq!(
        part(&new, "word/commentsIds.xml")
            .matches("<w16cid:commentId ")
            .count(),
        7
    );
    assert_eq!(
        part(&new, "word/commentsExtensible.xml")
            .matches("dateUtc=\"2026-12-08T03:04:05Z\"")
            .count(),
        1
    );
    assert!(part(&new, "word/people.xml").contains(r#"w15:author="Agent""#));
    let c = part(&new, "word/comments.xml");
    assert!(c.contains(r#"w:author="Agent" w:date="2026-12-08T03:04:05Z" w:initials="A""#));
    // 样式按名字找到（样本的样式 id 是 ad、ae）
    assert!(c.contains(r#"<w:pStyle w:val="ad"/>"#));
    let d = part(&new, "word/document.xml");
    assert!(d.contains(r#"<w:commentRangeEnd w:id="6"/><w:r><w:rPr><w:rStyle w:val="ae"/></w:rPr><w:commentReference w:id="6"/></w:r></w:p>"#));
}

#[test]
fn add_on_a_few_words_splits_the_run() {
    let doc = open(&samples::build_comments());
    let (out, new) = run(&doc, &[CommentOp::add(5, "第二段", Some("结束"), "这里。")]);
    assert_eq!(out.changed[0].label, "在第 5 段「结束」上加了批注 7");
    let r = read(&new);
    assert_eq!(about(&r, 7), "Agent，批在第 5 段「结束」，2026-12-08");
    assert!(!comment(&r, 7).resolved);
    assert_eq!(comment(&r, 7).reply_to, None);
}

#[test]
fn add_on_the_second_occurrence() {
    let doc = open(&special());
    let (_, new) = run(
        &doc,
        &[CommentOp::add(2, "甲乙", Some("甲乙"), "第二处。").nth(2)],
    );
    let d = part(&new, "word/document.xml");
    assert!(d.contains(r#"<w:t xml:space="preserve">甲乙</w:t></w:r><w:commentRangeStart w:id="1"/><w:r><w:t xml:space="preserve">甲乙</w:t></w:r><w:commentRangeEnd w:id="1"/>"#), "{d}");
    // 第三处没有
    let out = comments::apply(
        &doc,
        &[CommentOp::add(2, "甲乙", Some("甲乙"), "x").nth(3)],
        &stamp("A"),
    )
    .unwrap();
    assert_eq!(out.rejected[0].kind, "para_mismatch");
    assert!(out.rejected[0].why.contains("只有 2 处"));
}

#[test]
fn add_in_a_table_cell() {
    let doc = open(&samples::build_comments());
    let (out, new) = run(&doc, &[CommentOp::add(3, "表格", Some("里的"), "格子。")]);
    assert!(
        out.changed[0].label.contains("表格 1 第 1 行第 1 格"),
        "{}",
        out.changed[0].label
    );
    let r = read(&new);
    let c = r.comments.iter().find(|c| c.plain == "格子。").unwrap();
    assert_eq!(c.at, Some(3));
}

#[test]
fn add_across_runs_keeps_formats() {
    let doc = open(&special());
    let (_, new) = run(
        &doc,
        &[CommentOp::add(10, "粗的", Some("的和 普"), "跨 run。")],
    );
    let d = part(&new, "word/document.xml");
    assert!(d.contains(r#"<w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">粗</w:t></w:r><w:commentRangeStart w:id="1"/><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">的</w:t></w:r>"#), "{d}");
    assert!(
        d.contains(r#"和 普</w:t></w:r><w:commentRangeEnd w:id="1"/>"#),
        "{d}"
    );
    let r = read(&new);
    assert!(about(&r, 2).contains("「的和 普」"), "{}", about(&r, 2));
}

#[test]
fn add_overlapping_an_existing_comment() {
    let doc = open(&samples::build_comments());
    let (_, new) = run(
        &doc,
        &[CommentOp::add(1, "请检查", Some("检查这几"), "重叠。")],
    );
    let r = read(&new);
    // 新批注起点在批注 1 前面：它成了批注 1，原来的往后挪
    assert_eq!(about(&r, 1), "Agent，批在第 1 段「检查这几」，2026-12-08");
    assert_eq!(about(&r, 2), "林青，批在第 1 段「这几个字」，2026-11-07");
    assert_eq!(comment(&r, 3).reply_to, Some(2));
}

/// comments.xml 在默认路径上、可正文的关系和内容类型里都没有它：加批注时补上关系和 Override
#[test]
fn add_links_an_unlinked_comments_part() {
    let mut pkg = samples::build_comments_legacy();
    let rels = pkg.get_str("word/_rels/document.xml.rels").unwrap();
    let re = regex::Regex::new(r#"<Relationship [^>]*relationships/comments"[^>]*/>"#).unwrap();
    assert!(re.is_match(&rels), "{rels}");
    pkg.set(
        "word/_rels/document.xml.rels",
        re.replace(&rels, "").into_owned().into_bytes(),
    );
    let ct = pkg.get_str("[Content_Types].xml").unwrap();
    let re = regex::Regex::new(r#"<Override PartName="/word/comments.xml"[^>]*/>"#).unwrap();
    assert!(re.is_match(&ct), "{ct}");
    pkg.set(
        "[Content_Types].xml",
        re.replace(&ct, "").into_owned().into_bytes(),
    );
    let doc = open(&pkg);
    let (out, new) = run(&doc, &[CommentOp::add(1, "请检查", None, "补上关系。")]);
    for p in ["[Content_Types].xml", "word/_rels/document.xml.rels"] {
        assert!(out.parts.iter().any(|x| x == p), "{p}: {:?}", out.parts);
    }
    assert!(
        part(&new, "word/_rels/document.xml.rels").contains("relationships/comments\""),
        "没补上关系"
    );
    assert!(
        part(&new, "[Content_Types].xml").contains(
            r#"<Override PartName="/word/comments.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml"/>"#
        ),
        "没补上内容类型"
    );
    assert_eq!(read(&new).comments.len(), 2);
}

#[test]
fn add_to_a_document_without_comment_parts() {
    let doc = open(&created());
    assert!(doc.package().get("word/comments.xml").is_none());
    let (out, new) = run(
        &doc,
        &[CommentOp::add(2, "第一段", Some("第一段"), "新的。")],
    );
    for p in [
        "word/comments.xml",
        "word/commentsExtended.xml",
        "[Content_Types].xml",
        "word/_rels/document.xml.rels",
    ] {
        assert!(out.parts.iter().any(|x| x == p), "{p}: {:?}", out.parts);
    }
    assert!(new.package().get("word/commentsIds.xml").is_none());
    let ct = part(&new, "[Content_Types].xml");
    assert!(ct.contains("/word/comments.xml"));
    assert!(ct.contains("/word/commentsExtended.xml"));
    let c = part(&new, "word/comments.xml");
    // 文档里没有批注样式：不写样式引用
    assert!(!c.contains("pStyle") && !c.contains("rStyle"), "{c}");
    let r = read(&new);
    assert_eq!(about(&r, 1), "Agent，批在第 2 段「第一段」，2026-12-08");
}

#[test]
fn add_beside_formulas_fields_and_on_empty_paragraphs() {
    let doc = open(&special());
    let (out, new) = run(
        &doc,
        &[
            CommentOp::add(8, "设", Some("为变量"), "公式段。"),
            CommentOp::add(7, "见前文", Some("图 1"), "正好包住域。"),
            CommentOp::add(9, "", None, "空段。"),
            CommentOp::add(4, "带框", None, "带文本框的段整段。"),
        ],
    );
    // 带文本框的段（「读」标成文本框）整段不能批
    assert_eq!(out.changed.len(), 3, "{:#?}", out.rejected);
    assert_eq!(
        (out.rejected[0].op, out.rejected[0].kind),
        (3, "not_editable")
    );
    // 公式原样
    assert!(part(&new, "word/document.xml").contains("<m:oMath><m:r><m:t>x</m:t></m:r></m:oMath>"));
    let r = read(&new);
    assert_eq!(r.comments.len(), 4);
}

#[test]
fn multi_paragraph_text_and_escaping() {
    let doc = open(&samples::build_comments());
    let (_, new) = run_as(
        &doc,
        &[CommentOp::add(
            2,
            "这项",
            None,
            "第一段 <a> & \"引号\"\n第二段\t制表",
        )],
        "<张&\"三\">",
    );
    let r = read(&new);
    assert_eq!(comment(&r, 4).plain, "第一段 <a> & \"引号\"");
    let second = r
        .comments
        .iter()
        .find(|c| c.label == "批注 4 第 2 段")
        .unwrap();
    assert_eq!(second.plain, "第二段\t制表");
    assert!(about(&r, 4).starts_with("<张&\"三\">，"));
    let c = part(&new, "word/comments.xml");
    assert!(c.contains(r#"w:author="&lt;张&amp;&quot;三&quot;&gt;""#));
    assert!(c.contains(r#"w:initials="&lt;""#));
    assert!(c.contains("第一段 &lt;a&gt; &amp; &quot;引号&quot;"));
    assert!(
        part(&new, "word/people.xml").contains(r#"w15:author="&lt;张&amp;&quot;三&quot;&gt;""#)
    );
}

// ---------- 回复 ----------

#[test]
fn reply_on_a_modern_thread() {
    let doc = open(&samples::build_comments());
    let (out, new) = run_as(
        &doc,
        &[CommentOp::reply(4, "收到。").was("已经完成")],
        "王审",
    );
    assert_eq!(out.changed[0].label, "回复了批注 4，新回复是批注 5");
    let r = read(&new);
    assert_eq!(
        about(&r, 5),
        "王审，批在第 2 段「这项已解决。」，2026-12-08，回复批注 4"
    );
    // 回复的起点紧跟原批注的起点，终点和引用 run 紧跟原批注的引用 run
    let d = part(&new, "word/document.xml");
    assert!(
        d.contains(r#"<w:commentRangeStart w:id="3"/><w:commentRangeStart w:id="6"/>"#),
        "{d}"
    );
    assert!(
        d.contains(r#"<w:commentReference w:id="3"/></w:r><w:commentRangeEnd w:id="6"/>"#),
        "{d}"
    );
    let ext = part(&new, "word/commentsExtended.xml");
    assert!(
        ext.contains(r#"w15:paraIdParent="00000004" w15:done="0"/>"#),
        "{ext}"
    );
}

#[test]
fn reply_to_a_reply_goes_to_the_root() {
    let doc = open(&samples::build_comments());
    let (out, new) = run(&doc, &[CommentOp::reply(3, "也看了。")]);
    assert!(
        out.changed[0]
            .label
            .starts_with("回复了批注 1（批注 3 是它的回复"),
        "{}",
        out.changed[0].label
    );
    let r = read(&new);
    let c = r.comments.iter().find(|c| c.plain == "也看了。").unwrap();
    assert_eq!(c.reply_to, Some(1));
    // 列的时候跟在批注 1 的线程里（原批注后面）
    let pos = r
        .comments
        .iter()
        .position(|x| x.plain == "也看了。")
        .unwrap();
    assert!(pos <= 3, "{pos}");
}

#[test]
fn reply_on_a_legacy_comment_fills_in_the_parts() {
    let doc = open(&bare_legacy());
    assert!(!part(&doc, "word/comments.xml").contains("w14"));
    let (out, new) = run(
        &doc,
        &[CommentOp::reply(1, "已改。"), CommentOp::resolve(1, true)],
    );
    assert_eq!(out.changed.len(), 2);
    let c = part(&new, "word/comments.xml");
    assert!(c.contains(r#"xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml""#));
    assert_eq!(c.matches("w14:paraId=").count(), 2, "{c}");
    let ext = part(&new, "word/commentsExtended.xml");
    assert_eq!(ext.matches("<w15:commentEx ").count(), 2);
    assert!(ext.contains(r#"w15:done="1""#));
    let r = read(&new);
    assert!(comment(&r, 1).resolved);
    assert_eq!(comment(&r, 2).reply_to, Some(1));
    assert!(about(&r, 1).ends_with("已解决"), "{}", about(&r, 1));
    assert!(r.to_text().contains("回复批注 1"));
}

#[test]
fn reply_on_a_legacy_sample_with_para_ids() {
    let doc = open(&samples::build_comments_legacy());
    let (_, new) = run(&doc, &[CommentOp::reply(1, "好。")]);
    let r = read(&new);
    assert_eq!(comment(&r, 2).reply_to, Some(1));
    // 原批注已有 paraId：不再加
    assert_eq!(
        part(&new, "word/comments.xml")
            .matches("w14:paraId=")
            .count(),
        2
    );
}

// ---------- 标解决 ----------

#[test]
fn resolve_and_reopen() {
    let doc = open(&samples::build_comments());
    let (out, new) = run(
        &doc,
        &[CommentOp::resolve(2, true), CommentOp::resolve(4, false)],
    );
    assert!(
        out.changed[0]
            .label
            .starts_with("批注 1 标成已解决（批注 2 是它的回复")
    );
    assert_eq!(out.changed[1].label, "批注 4 重新打开");
    assert!(!out.parts.iter().any(|p| p == "word/document.xml"));
    let r = read(&new);
    assert!(comment(&r, 1).resolved);
    assert!(!comment(&r, 4).resolved);
    assert!(r.to_text().contains("2026-11-07，已解决）请核对表述。"));
    // 本来就是的：不做
    let out = comments::apply(&doc, &[CommentOp::resolve(4, true)], &stamp("A")).unwrap();
    assert_eq!(out.rejected[0].kind, "bad_range");
    assert!(out.bytes.is_empty());
}

// ---------- 删 ----------

#[test]
fn delete_a_single_comment() {
    let doc = open(&samples::build_comments());
    let (out, new) = run(&doc, &[CommentOp::delete(5).was("请核对单元格")]);
    assert_eq!(out.changed[0].label, "删了批注 5");
    let r = read(&new);
    assert_eq!(r.comments.len(), 5);
    assert!(!r.comments.iter().any(|c| c.plain.contains("单元格")));
    let d = part(&new, "word/document.xml");
    assert!(!d.contains(r#"w:id="4""#), "{d}");
    for (p, n) in [
        ("word/commentsIds.xml", "<w16cid:commentId "),
        ("word/commentsExtensible.xml", "<w16cex:commentExtensible "),
        ("word/commentsExtended.xml", "<w15:commentEx "),
    ] {
        assert_eq!(part(&new, p).matches(n).count(), 5, "{p}");
    }
}

#[test]
fn delete_a_comment_with_its_replies() {
    let doc = open(&samples::build_comments());
    let (out, new) = run(&doc, &[CommentOp::delete(1)]);
    assert_eq!(out.changed[0].label, "删了批注 1 和它的 2 条回复");
    let r = read(&new);
    assert_eq!(r.comments.len(), 3);
    let d = part(&new, "word/document.xml");
    assert!(d.contains(r#"<w:t xml:space="preserve">请检查</w:t></w:r><w:r><w:t xml:space="preserve">这几个字</w:t></w:r><w:r><w:t xml:space="preserve">是否清楚。</w:t>"#), "{d}");
    assert!(about(&r, 1).contains("这项已解决"));
}

#[test]
fn delete_a_reply_only_deletes_it() {
    let doc = open(&samples::build_comments());
    let (out, new) = run(&doc, &[CommentOp::delete(2)]);
    assert_eq!(out.changed[0].label, "删了批注 2");
    let r = read(&new);
    assert_eq!(r.comments.len(), 5);
    assert_eq!(comment(&r, 2).reply_to, Some(1));
    assert_eq!(comment(&r, 2).plain, "我也同意。");
}

// ---------- 拒绝 ----------

#[test]
fn refusals_say_why() {
    let doc = open(&special());
    let out = comments::apply(
        &doc,
        &[
            CommentOp::add(1, "不对", None, "x"),
            CommentOp::add(2, "甲乙", Some("没有"), "x"),
            CommentOp::add(3, "改前", Some("插入"), "x"),
            CommentOp::add(5, "框里", None, "x"),
            CommentOp::add(6, "", None, "x"),
            CommentOp::add(7, "见前文", Some("文图"), "x"),
            CommentOp::add(99, "", None, "x"),
            CommentOp::reply(9, "x"),
            CommentOp::reply(1, "x").was("不是这个"),
            CommentOp::add(3, "改前", Some("改前"), "不碰修订的可以批"),
        ],
        &stamp("A"),
    )
    .unwrap();
    let kinds: Vec<(usize, &str)> = out.rejected.iter().map(|r| (r.op, r.kind)).collect();
    assert_eq!(
        kinds,
        [
            (0, "para_mismatch"),
            (1, "para_mismatch"),
            (3, "not_editable"),
            (4, "not_editable"),
            (5, "not_editable"),
            (6, "bad_range"),
            (7, "bad_range"),
            (8, "para_mismatch"),
        ],
        "{:#?}",
        out.rejected
    );
    assert!(out.rejected[1].why.contains("没有这几个字"));
    assert!(out.rejected[2].why.contains("文本框"));
    assert_eq!(out.changed.len(), 2);
    // 全不行报第一处的种类（工具那边）；冲突的整次不做
    let err = comments::apply(
        &doc,
        &[CommentOp::delete(1), CommentOp::reply(1, "x")],
        &stamp("A"),
    )
    .unwrap_err();
    assert!(matches!(err, Error::BadRange(_)), "{err}");
    let doc = open(&samples::build_comments());
    let err = comments::apply(
        &doc,
        &[CommentOp::delete(1), CommentOp::resolve(3, true)],
        &stamp("A"),
    )
    .unwrap_err();
    assert!(matches!(err, Error::BadRange(_)));
    let err = comments::apply(
        &doc,
        &[CommentOp::resolve(1, true), CommentOp::resolve(2, false)],
        &stamp("A"),
    )
    .unwrap_err();
    assert!(matches!(err, Error::BadRange(_)));
    // 删回复和回复原批注不打架
    let (out, _) = run(&doc, &[CommentOp::delete(2), CommentOp::reply(1, "x")]);
    assert_eq!(out.changed.len(), 2);
}

#[test]
fn bad_args_are_caught_before_reading() {
    assert!(comments::check(&[CommentOp::add(1, "", None, "")], "A").is_err());
    assert!(comments::check(&[CommentOp::add(1, "", None, "a\u{0}")], "A").is_err());
    assert!(comments::check(&[CommentOp::reply(1, &"字".repeat(5001))], "A").is_err());
    assert!(comments::check(&[CommentOp::resolve(1, true)], &"长".repeat(61)).is_err());
    let doc = open(&special());
    assert!(matches!(
        comments::apply(&doc, &[], &stamp("A")),
        Err(Error::BadRange(_))
    ));
}

// ---------- 一批几种 ----------

#[test]
fn several_kinds_in_one_batch() {
    let doc = open(&samples::build_comments());
    let (out, new) = run_as(
        &doc,
        &[
            CommentOp::add(1, "请检查", Some("是否清楚"), "一。"),
            CommentOp::add(4, "跨段", Some("第一段"), "二。"),
            CommentOp::reply(6, "三。"),
            CommentOp::resolve(1, true),
            CommentOp::delete(5),
            CommentOp::delete(3),
        ],
        "林青",
    );
    assert_eq!(out.changed.len(), 6, "{:#?}", out.rejected);
    let r = read(&new);
    // 6 - 2 + 3
    assert_eq!(r.comments.len(), 7);
    assert!(comment(&r, 1).resolved);
    let three = r.comments.iter().find(|c| c.plain == "三。").unwrap();
    assert!(three.reply_to.is_some());
    // 作者已在 people.xml 里：不重复加
    assert_eq!(
        part(&new, "word/people.xml")
            .matches(r#"w15:author="林青""#)
            .count(),
        1
    );
    // 几个部件的 id 对得上（verify 里查过，这里再看个数）
    assert_eq!(
        part(&new, "word/commentsIds.xml")
            .matches("<w16cid:commentId ")
            .count(),
        7
    );
    assert!(out.warnings.iter().any(|w| w.contains("重新 word_read")));
    let _ = Container::Body;
}

#[test]
fn date_and_stamp() {
    let s = Stamp::now("某人");
    assert_eq!(s.date.len(), 20);
    assert!(s.date.ends_with('Z'));
}

// ---------- 审核修正 ----------

/// 新式样本里批注 1（w:id 0）的起止和引用从正文去掉：它成了正文里没有引用的批注，回复 2、3 还在正文里
fn orphaned() -> Package {
    let mut pkg = samples::build_comments();
    let d = pkg.get_str("word/document.xml").unwrap();
    let re = regex::Regex::new(
        r#"<w:commentRangeStart w:id="0"/>|<w:commentRangeEnd w:id="0"/><w:r><w:rPr><w:rStyle w:val="[^"]*"/></w:rPr><w:commentReference w:id="0"/></w:r>"#,
    )
    .unwrap();
    let d = re.replace_all(&d, "").into_owned();
    assert!(!d.contains(r#"w:id="0""#));
    pkg.set("word/document.xml", d.into_bytes());
    pkg
}

#[test]
fn comments_not_referenced_in_the_body_get_their_own_numbers() {
    let doc = open(&orphaned());
    let r = read(&doc);
    let labels: Vec<&str> = r.comments.iter().map(|c| c.label.as_str()).collect();
    // 正文里的照出现的先后编 1–5，没引用的接着往后编；不重号
    assert_eq!(
        labels,
        ["批注 1", "批注 2", "批注 3", "批注 4", "批注 5", "批注 6"]
    );
    assert_eq!(comment(&r, 6).plain, "请核对表述。");
    assert_eq!(comment(&r, 1).reply_to, Some(6));
    // 标解决能做；回复拒绝并说原因；删连回复一起删
    let (out, new) = run(&doc, &[CommentOp::resolve(6, true).was("请核对")]);
    assert_eq!(out.changed[0].label, "批注 6 标成已解决");
    assert!(comment(&read(&new), 6).resolved);
    let out = comments::apply(&doc, &[CommentOp::reply(6, "x")], &stamp("A")).unwrap();
    assert_eq!(out.rejected[0].kind, "not_editable");
    assert!(out.rejected[0].why.contains("正文里没有它的引用"));
    let (out, new) = run(&doc, &[CommentOp::delete(6)]);
    assert_eq!(out.changed[0].label, "删了批注 6 和它的 2 条回复");
    assert_eq!(read(&new).comments.len(), 3);
}

#[test]
fn comments_referenced_only_in_a_header_are_numbered_after_the_body() {
    // 批注 1（w:id 0）的起止和引用挪进一个页眉部件
    let mut pkg = orphaned();
    pkg.set(
        "word/header9.xml",
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:commentRangeStart w:id="0"/><w:r><w:t>页眉</w:t></w:r><w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r></w:p></w:hdr>"#
            .as_bytes()
            .to_vec(),
    );
    let doc = open(&pkg);
    let r = read(&doc);
    assert_eq!(comment(&r, 6).plain, "请核对表述。");
    assert_eq!(r.comments.iter().filter(|c| c.label == "批注 1").count(), 1);
    // 删不干净的拒绝；标解决照做
    let out = comments::apply(
        &doc,
        // w:id 3 已解决，在正文里是批注 3
        &[CommentOp::delete(6), CommentOp::resolve(3, false)],
        &stamp("A"),
    )
    .unwrap();
    assert_eq!(out.rejected[0].kind, "not_editable");
    assert!(out.rejected[0].why.contains("脚注、页眉"));
    assert_eq!(out.changed.len(), 1);
}

#[test]
fn quotes_with_inline_formulas_as_word_read_shows_them() {
    let doc = open(&special());
    let r = read(&doc);
    assert_eq!(r.paras[7].locked[0].text, "$x$");
    // 照 word_read 抄（带 $…$）：公式包在范围里
    let (out, new) = run(&doc, &[CommentOp::add(8, "设", Some("设$x$为"), "一。")]);
    assert_eq!(out.changed[0].label, "在第 8 段「设$x$为」上加了批注 2");
    let d = part(&new, "word/document.xml");
    let (s, m, e) = (
        d.find(r#"<w:commentRangeStart w:id="1"/>"#).unwrap(),
        d.find("<m:oMath>").unwrap(),
        d.find(r#"<w:commentRangeEnd w:id="1"/>"#).unwrap(),
    );
    assert!(s < m && m < e, "{d}");
    assert!(about(&read(&new), 2).contains("批在第 8 段「设为」"));
    // 只批公式：起止紧贴公式两边
    let (out, new) = run(&doc, &[CommentOp::add(8, "设", Some("$x$"), "二。")]);
    assert_eq!(out.changed[0].label, "在第 8 段「$x$」上加了批注 2");
    assert!(part(&new, "word/document.xml").contains(r#"<w:commentRangeStart w:id="1"/><m:oMath><m:r><m:t>x</m:t></m:r></m:oMath><w:commentRangeEnd w:id="1"/>"#));
    // 公式开头、结尾的边上
    let (_, new) = run(&doc, &[CommentOp::add(8, "设", Some("$x$为变"), "三。")]);
    assert!(
        part(&new, "word/document.xml").contains(r#"<w:commentRangeStart w:id="1"/><m:oMath>"#)
    );
    let (_, new) = run(&doc, &[CommentOp::add(8, "设", Some("设$x$"), "四。")]);
    assert!(part(&new, "word/document.xml").contains(r#"</m:oMath><w:commentRangeEnd w:id="1"/>"#));
    // 去掉公式的写法照旧能用，label 里写出公式
    let (out, _) = run(&doc, &[CommentOp::add(8, "设", Some("设为"), "五。")]);
    assert_eq!(out.changed[0].label, "在第 8 段「设$x$为」上加了批注 2");
    // 落在公式中间的、找不到的：拒绝，原因提到公式
    let out = comments::apply(
        &doc,
        &[
            CommentOp::add(8, "设", Some("$x"), "x"),
            CommentOp::add(8, "设", Some("设$y$"), "x"),
        ],
        &stamp("A"),
    )
    .unwrap();
    assert_eq!(out.rejected[0].kind, "not_editable");
    assert!(
        out.rejected[0].why.contains("公式中间"),
        "{}",
        out.rejected[0].why
    );
    assert_eq!(out.rejected[1].kind, "para_mismatch");
    assert!(
        out.rejected[1].why.contains("公式"),
        "{}",
        out.rejected[1].why
    );
}

/// 老式样本 + 特别的几段，后面再加独立公式段（第 11 段）、只有图片的段（第 12 段）
fn with_figures() -> Package {
    let mut pkg = special();
    let doc = pkg.get_str("word/document.xml").unwrap();
    let at = doc.rfind("<w:sectPr").unwrap();
    let paras = r#"<w:p><m:oMathPara><m:oMath><m:r><m:t>y</m:t></m:r></m:oMath></m:oMathPara></w:p><w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:drawing/></w:r></w:p>"#;
    let doc = format!("{}{paras}{}", &doc[..at], &doc[at..]);
    pkg.set("word/document.xml", doc.into_bytes());
    pkg
}

#[test]
fn whole_paragraph_comments_wrap_formulas_and_pictures() {
    let doc = open(&with_figures());
    let r = read(&doc);
    assert_eq!(r.paras[10].fixed, Some("公式"));
    assert_eq!(r.paras[11].fixed, Some("只有图片"));
    let (out, new) = run(&doc, &[CommentOp::add(11, "", None, "公式。")]);
    assert_eq!(out.changed[0].label, "在第 11 段（整段）上加了批注 2");
    let d = part(&new, "word/document.xml");
    assert!(
        d.contains(r#"<w:p><w:commentRangeStart w:id="1"/><m:oMathPara>"#),
        "{d}"
    );
    assert!(
        d.contains(r#"</m:oMathPara><w:commentRangeEnd w:id="1"/>"#),
        "{d}"
    );
    let (_, new) = run(&doc, &[CommentOp::add(12, "", None, "图。")]);
    let d = part(&new, "word/document.xml");
    assert!(d.contains(r#"</w:pPr><w:commentRangeStart w:id="1"/><w:r><w:drawing/></w:r><w:commentRangeEnd w:id="1"/>"#), "{d}");
    // 真正的空段照旧放在段首，label 说是空段
    let (out, _) = run(&doc, &[CommentOp::add(9, "", None, "空。")]);
    assert_eq!(out.changed[0].label, "在第 9 段（空段）上加了批注 2");
}

#[test]
fn bad_characters_in_the_author_are_bad_args() {
    for a in ["A\u{FFFE}B", "A\u{FFFF}", "A\tB", "A\nB"] {
        assert!(
            comments::check(&[CommentOp::resolve(1, true)], a).is_err(),
            "{a:?}"
        );
    }
    assert!(comments::check(&[CommentOp::reply(1, "好\u{FFFE}")], "A").is_err());
    // 改的时候也不会走到写文件那一步
    let doc = open(&samples::build_comments());
    let err = comments::apply(
        &doc,
        &[CommentOp::add(2, "这项", None, "x")],
        &stamp("A\u{FFFE}"),
    )
    .unwrap_err();
    assert!(matches!(err, Error::BadRange(_)), "{err}");
}

#[test]
fn comment_parts_with_other_names_are_found_through_the_relationships() {
    let mut pkg = samples::build_comments();
    for (old, new) in [
        ("comments.xml", "notes1.xml"),
        ("commentsExtended.xml", "notesEx1.xml"),
    ] {
        let bytes = pkg.get(&format!("word/{old}")).unwrap().to_vec();
        pkg.remove(&format!("word/{old}"));
        pkg.set(&format!("word/{new}"), bytes);
        let rels = pkg
            .get_str("word/_rels/document.xml.rels")
            .unwrap()
            .replace(&format!(r#"Target="{old}""#), &format!(r#"Target="{new}""#));
        pkg.set("word/_rels/document.xml.rels", rels.into_bytes());
        let ct = pkg
            .get_str("[Content_Types].xml")
            .unwrap()
            .replace(&format!(r#"/word/{old}""#), &format!(r#"/word/{new}""#));
        pkg.set("[Content_Types].xml", ct.into_bytes());
    }
    let doc = open(&pkg);
    let r = read(&doc);
    assert_eq!(r.comments.len(), 6);
    assert_eq!(comment(&r, 2).reply_to, Some(1));
    assert!(comment(&r, 4).resolved);
    let (out, new) = run(
        &doc,
        &[
            CommentOp::add(5, "第二段", Some("结束"), "新的。"),
            CommentOp::resolve(1, true),
        ],
    );
    assert!(out.parts.iter().any(|p| p == "word/notes1.xml"));
    assert!(new.package().get("word/comments.xml").is_none());
    assert!(comment(&read(&new), 1).resolved);
}

#[test]
fn comment_tool_returns_no_file_for_a_partially_valid_batch() {
    use serde_json::json;

    let bytes = special().write().unwrap();
    let mut args = json!({"file": "comments.docx", "name": "批注稿", "ops": [
        {"op": "add", "para": 2, "starts_with": "甲乙", "quote": "甲乙", "text": "第一条"},
        {"op": "add", "para": 2, "starts_with": "甲乙", "quote": "没有", "text": "第二条"}
    ]});
    let err = common::call_docx("word_comment", args.clone(), &bytes).unwrap_err();
    assert_eq!(err.kind, "para_mismatch");
    assert!(err.retry);
    assert!(err.message.contains("第 2 处（add）"), "{}", err.message);
    assert!(
        err.message.contains("另有 1 项本可执行，随整批取消"),
        "{}",
        err.message
    );
    assert!(!err.message.contains("第 1 处"), "{}", err.message);

    let mut preview = args.clone();
    preview["check_only"] = json!(true);
    let preview = common::call_docx("word_comment", preview, &bytes).unwrap();
    assert_eq!(preview.data["check_only"], true);
    assert!(preview.attachments.is_empty());
    assert_eq!(preview.data["changed"], json!([]));
    assert_eq!(preview.data["rejected"][0]["kind"], "para_mismatch");
    assert_eq!(preview.data["rejected"][0]["op"], 1);
    assert_eq!(preview.data["rejected"][1]["kind"], "batch_not_applied");
    assert_eq!(preview.data["rejected"][1]["op"], 0);
    assert!(preview.text.contains("第 2 处（add）"), "{}", preview.text);
    assert!(
        preview.text.contains("另有 1 项本可执行，随整批取消"),
        "{}",
        preview.text
    );

    // 超过 30 条合法项在前时，真失败项依然排在最前，不被截断吞掉
    let mut many_ops: Vec<_> = (0..30)
        .map(|i| json!({"op": "add", "para": 2, "starts_with": "甲乙", "quote": "甲乙", "text": format!("第 {i} 条")}))
        .collect();
    many_ops.push(
        json!({"op": "add", "para": 2, "starts_with": "甲乙", "quote": "没有", "text": "失败项"}),
    );
    let many_err = common::call_docx(
        "word_comment",
        json!({"file": "comments.docx", "ops": many_ops}),
        &bytes,
    )
    .unwrap_err();
    assert_eq!(many_err.kind, "para_mismatch");
    assert!(
        many_err.message.contains("第 31 处（add）"),
        "{}",
        many_err.message
    );
    assert!(
        many_err.message.contains("另有 30 项本可执行，随整批取消"),
        "{}",
        many_err.message
    );
    let many_preview = common::call_docx(
        "word_comment",
        json!({"file": "comments.docx", "ops": many_ops, "check_only": true}),
        &bytes,
    )
    .unwrap();
    assert_eq!(many_preview.data["rejected"][0]["kind"], "para_mismatch");
    assert_eq!(many_preview.data["rejected"][0]["op"], 30);
    assert!(
        many_preview.text.contains("第 31 处（add）")
            && many_preview.text.contains("另有 30 项本可执行，随整批取消"),
        "{}",
        many_preview.text
    );

    args["ops"][1]["quote"] = json!("丙");
    let out = common::call_docx("word_comment", args, &bytes).unwrap();
    assert_eq!(out.attachments[0].filename, "批注稿.docx");
}

#[test]
fn anchors_inside_and_across_tracked_insertions() {
    let mut pkg = special();
    let xml = pkg.get_str("word/document.xml").unwrap().replace(
        "<w:r><w:t>后面</w:t></w:r>",
        r#"<w:del w:id="91" w:author="X"><w:r><w:delText>删除的</w:delText></w:r></w:del><w:r><w:t>后面</w:t></w:r>"#,
    );
    pkg.set("word/document.xml", xml.into_bytes());
    let doc = open(&pkg);
    let (out, new) = run(
        &doc,
        &[
            CommentOp::add(3, "改前", Some("入"), "修订里"),
            CommentOp::add(3, "改前", Some("前插入"), "跨修订"),
            CommentOp::add(3, "改前", Some("的后"), "跨删除修订"),
            CommentOp::add(3, "改前", Some("删除的"), "删除的字"),
        ],
    );
    assert_eq!(out.changed.len(), 3);
    assert_eq!(out.rejected[0].kind, "not_editable");
    assert!(out.rejected[0].why.contains("删除修订"));
    let xml = part(&new, "word/document.xml");
    let tree = roxmltree::Document::parse(&xml).unwrap();
    let ins = tree
        .descendants()
        .find(|n| n.has_tag_name("ins") && n.attribute((engine_word::NS_W, "id")) == Some("90"))
        .unwrap();
    assert_eq!(
        ins.children()
            .filter(|n| n.has_tag_name("commentRangeStart"))
            .count(),
        2
    );
    assert_eq!(
        ins.children()
            .filter(|n| n.has_tag_name("commentRangeEnd"))
            .count(),
        2
    );
    assert!(!ins.descendants().any(|n| {
        n.has_tag_name("r")
            && n.children()
                .any(|x| x.has_tag_name("commentRangeStart") || x.has_tag_name("commentRangeEnd"))
    }));
    assert_eq!(read(&new).revisions.len(), read(&doc).revisions.len());
}

#[test]
fn body_comment_numbers_determine_listing_order() {
    let mut pkg = samples::build_comments();
    let xml = pkg.get_str("word/comments.xml").unwrap();
    let first = xml.find(r#"<w:comment w:id="0""#).unwrap();
    let after_replies = xml.find(r#"<w:comment w:id="3""#).unwrap();
    let close = xml.rfind("</w:comments>").unwrap();
    let shuffled = format!(
        "{}{}{}{}",
        &xml[..first],
        &xml[after_replies..close],
        &xml[first..after_replies],
        &xml[close..]
    );
    pkg.set("word/comments.xml", shuffled.into_bytes());
    let r = read(&open(&pkg));
    let order: Vec<_> = r.comments.iter().map(|c| c.label.as_str()).collect();
    assert_eq!(
        order,
        ["批注 1", "批注 2", "批注 3", "批注 4", "批注 5", "批注 6"]
    );
}

#[test]
fn first_comment_on_a_document_without_main_relationships() {
    let bytes = common::docx_of(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>设计方案</w:t></w:r></w:p></w:body></w:document>"#,
    );
    let doc = Document::open(&bytes).unwrap();
    let (_, new) = run(&doc, &[CommentOp::add(1, "设计", Some("方案"), "请核对")]);
    assert!(about(&read(&new), 1).contains("「方案」"));
    let rels = engine_word::package::relationships(new.package(), "word/_rels/document.xml.rels");
    assert!(rels.iter().any(|r| r.1.ends_with("/comments")));
}
