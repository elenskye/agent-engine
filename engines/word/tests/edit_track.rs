//! `word_edit` 写成 Word 的修订（`track`）。每组都用这里自己写的「全部接受」「全部拒绝」看法
//! （第三条路，只用 roxmltree）核对：全部接受 = 不带 track 直接改的结果，全部拒绝 = 原文。

#![cfg(feature = "samples")]

use std::collections::BTreeMap;

use engine_word::Document;
use engine_word::edit::{self, Edit, Edited, In, Options, Track};
use engine_word::package::Package;
use engine_word::read::{ListKind, Parts, ReadOptions, View};
use engine_word::samples;
use roxmltree::Node;

mod common;
use common::part;

const NS_W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const DATE: &str = "2026-12-08T03:04:05Z";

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

fn track(author: &str) -> Options {
    Options {
        track: Some(Track {
            author: author.into(),
            date: DATE.into(),
        }),
    }
}

fn direct(bytes: &[u8], edits: &[Edit]) -> Edited {
    edit::apply(&Document::open(bytes).unwrap(), edits).unwrap()
}

fn tracked(bytes: &[u8], edits: &[Edit]) -> Edited {
    edit::apply_with(&Document::open(bytes).unwrap(), edits, &track("Agent")).unwrap()
}

// ---------- 两种看法（这个文件自己的，和引擎的核对各写各的） ----------

fn w<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| {
        c.is_element() && c.tag_name().name() == name && c.tag_name().namespace() == Some(NS_W)
    })
}

fn fmt(rpr: Option<Node>) -> String {
    let mut s = String::new();
    for k in ["b", "i", "u"] {
        if rpr
            .and_then(|r| w(r, k))
            .is_some_and(|x| !matches!(x.attribute((NS_W, "val")), Some("0" | "false" | "none")))
        {
            s.push_str(k);
        }
    }
    s
}

/// 一段的字：格式不是普通的写成「[字:biu]」
fn text_of(n: Node, accept: bool, f: &str, hidden: bool, out: &mut String) {
    for c in n.children().filter(|c| c.is_element()) {
        let name = c.tag_name().name();
        if c.tag_name().namespace() != Some(NS_W) {
            if c.tag_name().name() != "AlternateContent"
                && c.tag_name().namespace()
                    != Some("http://schemas.openxmlformats.org/officeDocument/2006/math")
            {
                text_of(c, accept, f, hidden, out);
            }
            continue;
        }
        match name {
            "t" | "delText" if !hidden => {
                for ch in c.text().unwrap_or("").chars() {
                    if f.is_empty() {
                        out.push(ch);
                    } else {
                        out.push_str(&format!("[{ch}:{f}]"));
                    }
                }
            }
            "tab" if !hidden => out.push('\t'),
            "br" | "cr" if !hidden => out.push('\n'),
            "del" | "moveFrom" => text_of(c, accept, f, hidden || accept, out),
            "ins" | "moveTo" => text_of(c, accept, f, hidden || !accept, out),
            "pPr" | "rPr" | "drawing" | "pict" | "object" | "txbxContent" => {}
            "r" => {
                let rpr = w(c, "rPr");
                let f = match rpr.and_then(|r| w(r, "rPrChange")) {
                    Some(ch) if !accept => fmt(w(ch, "rPr")),
                    _ => fmt(rpr),
                };
                text_of(c, accept, &f, hidden, out);
            }
            _ => text_of(c, accept, f, hidden, out),
        }
    }
}

/// 一个部件里每段的字（全部接受或全部拒绝以后）：标删除（接受）、标插入（拒绝）的段落标记并进下一段
fn view(xml: &str, accept: bool) -> Vec<String> {
    let doc = roxmltree::Document::parse(xml).unwrap();
    let mut out = Vec::new();
    let mut carry = String::new();
    for p in doc.descendants().filter(|n| {
        n.is_element() && n.tag_name().name() == "p" && n.tag_name().namespace() == Some(NS_W)
    }) {
        let mut t = std::mem::take(&mut carry);
        text_of(p, accept, "", false, &mut t);
        let mark = w(p, "pPr").and_then(|pp| w(pp, "rPr"));
        let merged = mark.is_some_and(|m| w(m, if accept { "del" } else { "ins" }).is_some());
        if merged {
            carry = t;
        } else {
            out.push(t);
        }
    }
    if !carry.is_empty() {
        out.push(carry);
    }
    out
}

/// 原文、直接改、写成修订：每个改了的部件全部接受 = 直接改，全部拒绝 = 原文；改了的段落、没改的几处两边一样
fn both(bytes: &[u8], edits: &[Edit]) -> (Edited, Edited) {
    let d = direct(bytes, edits);
    let t = tracked(bytes, edits);
    let key = |e: &Edited| {
        (
            e.changed
                .iter()
                .map(|c| (c.edit, c.added, c.deleted, c.partial))
                .collect::<Vec<_>>(),
            e.rejected
                .iter()
                .map(|r| (r.edit, r.kind))
                .collect::<Vec<_>>(),
            e.parts.clone(),
        )
    };
    assert_eq!(key(&d), key(&t));
    assert!(t.tracked && t.revisions.is_some());
    assert!(!d.tracked && d.revisions.is_none());
    for name in &t.parts {
        let (o, dx, tx) = (
            part(bytes, name),
            part(&d.bytes, name),
            part(&t.bytes, name),
        );
        assert_eq!(view(&tx, true), view(&dx, true), "{name} 全部接受");
        assert_eq!(view(&tx, false), view(&o, true), "{name} 全部拒绝");
        assert_eq!(view(&o, false), view(&o, true));
    }
    // 没改的部件逐字节一样
    let (a, b) = (
        Package::read(bytes).unwrap(),
        Package::read(&t.bytes).unwrap(),
    );
    for n in a.names() {
        if !t.parts.iter().any(|p| p == n) {
            assert_eq!(a.get(n), b.get(n), "{n}");
        }
    }
    (d, t)
}

fn count(xml: &str, tag: &str) -> usize {
    xml.matches(&format!("<w:{tag} ")).count() + xml.matches(&format!("<w:{tag}>")).count()
}

#[test]
fn a_few_words() {
    let b = polish();
    let (_, t) = both(&b, &[Edit::body(4, "详见", "详见国家统计局门户的数据。")]);
    let r = t.revisions.unwrap();
    assert_eq!((r.inserted, r.deleted, r.format), (1, 1, 0));
    let x = part(&t.bytes, "word/document.xml");
    // 一处替换先删后插
    let del = x.find("<w:del ").unwrap();
    assert!(del < x.find("<w:ins ").unwrap());
    assert!(x.contains(r#"<w:delText xml:space="preserve">网站</w:delText>"#));
    assert!(x.contains(r#"w:author="Agent" w:date="2026-12-08T03:04:05Z""#));
    // 读回：这一段带了修订，下次改不了
    let after = all(&t.bytes);
    assert_eq!(after.paras[3].plain, "详见国家统计局门户的数据。");
    assert_eq!(after.paras[3].fixed, Some("修订"));
    assert!(t.warnings.iter().any(|w| w.contains("改不了")));
    let again = direct(&t.bytes, &[Edit::body(4, "详见", "详见。")]);
    assert!(again.changed.is_empty());
    assert!(
        again.rejected[0].why.contains("word_revise"),
        "{}",
        again.rejected[0].why
    );
}

/// 已有的 `xml:space="default"`（各种写法）换成 `preserve`，直接改和写成修订一样
#[test]
fn a_default_space_attribute_is_switched_to_preserve() {
    for attr in [
        r#"xml:space="default""#,
        "xml:space='default'",
        r#"xml:space = "default""#,
        "xml:space\n=\t'default'",
    ] {
        let b = common::docx_of(&format!(
            r#"<w:document xmlns:w="{NS_W}"><w:body><w:p><w:r><w:t {attr}>甲</w:t></w:r></w:p></w:body></w:document>"#
        ));
        let (d, t) = both(&b, &[Edit::body(1, "甲", " 甲乙 丙 ")]);
        for e in [&d, &t] {
            let x = part(&e.bytes, "word/document.xml");
            assert!(!x.contains("default"), "{attr}：{x}");
        }
        assert_eq!(all(&d.bytes).paras[0].plain, " 甲乙 丙 ");
    }
}

#[test]
fn a_whole_sentence_and_several_spots_in_one_paragraph() {
    let b = polish();
    both(
        &b,
        &[Edit::body(4, "详见", "完全换掉的一句话，**带粗体**。")],
    );
    // 同一段里几处（引文两边都改）
    let (_, t) = both(
        &b,
        &[Edit::body(
            2,
            "政治效能感",
            "政治效能感是公民参与政治的关键前提（Campbell 等，1954）。后来的研究更进一步区分了内在效能感与外在效能感（Niemi 等，1991）。",
        )],
    );
    assert!(t.revisions.unwrap().inserted >= 3);
    assert!(t.rejected.is_empty());
}

#[test]
fn only_formatting() {
    let b = polish();
    let (_, t) = both(
        &b,
        &[Edit::body(
            3,
            "国内研究",
            "国内研究（张三，2020）多以*问卷*为主，缺少追踪数据。",
        )],
    );
    let r = t.revisions.unwrap();
    assert_eq!((r.inserted, r.deleted), (0, 0));
    assert_eq!(r.format, 2);
    let x = part(&t.bytes, "word/document.xml");
    assert_eq!(count(&x, "rPrChange"), 2);
    // rPrChange 是 w:rPr 的最后一个子元素
    let doc = roxmltree::Document::parse(&x).unwrap();
    for ch in doc
        .descendants()
        .filter(|n| n.tag_name().name() == "rPrChange")
    {
        assert!(ch.next_sibling_element().is_none());
        assert_eq!(ch.parent_element().unwrap().tag_name().name(), "rPr");
    }
}

#[test]
fn add_and_delete_paragraphs() {
    let b = polish();
    let (_, t) = both(
        &b,
        &[Edit::body(
            4,
            "详见",
            "详见国家统计局网站的数据。\n\n新加的第一段。\n\n新加的第二段。",
        )],
    );
    let r = t.revisions.unwrap();
    assert_eq!(r.paras_added, 2);
    assert_eq!(all(&t.bytes).total, 25);
    let x = part(&t.bytes, "word/document.xml");
    // 第 4 段和第一个新段的段落标记是插入的，最后一个新段带着原来的
    let doc = roxmltree::Document::parse(&x).unwrap();
    let ps: Vec<Node> = doc
        .descendants()
        .filter(|n| n.tag_name().name() == "p")
        .collect();
    let ins_mark = |p: &Node| {
        w(*p, "pPr")
            .and_then(|pp| w(pp, "rPr"))
            .and_then(|r| w(r, "ins"))
            .is_some()
    };
    assert!(ins_mark(&ps[3]) && ins_mark(&ps[4]) && !ins_mark(&ps[5]));

    // 删段：段还在（编号不变），接受以后才没
    let (d, t) = both(&b, &[Edit::body(4, "详见", "")]);
    assert_eq!(all(&d.bytes).total, 22);
    assert_eq!(all(&t.bytes).total, 23);
    let r = t.revisions.unwrap();
    assert_eq!((r.paras_deleted, r.inserted), (1, 0));
    assert!(t.changed[0].deleted);
    let x = part(&t.bytes, "word/document.xml");
    assert!(x.contains(r#"<w:delText xml:space="preserve">"#) || x.contains("<w:delText>"));

    // 文档末尾的段写成修订时不整段删（直接改照删）
    let t = edit::apply_with(
        &Document::open(&b).unwrap(),
        &[
            Edit::body(23, "（本章完）", ""),
            Edit::body(4, "详见", "详见。"),
        ],
        &track("Agent"),
    )
    .unwrap();
    assert_eq!(t.changed.len(), 1);
    assert!(
        t.rejected[0].why.contains("文档末尾"),
        "{}",
        t.rejected[0].why
    );
}

#[test]
fn heading_and_list() {
    let b = polish();
    let (d, t) = both(&b, &[Edit::body(4, "详见", "# 详见国家统计局网站的数据。")]);
    assert_eq!(all(&t.bytes).paras[3].heading, 1);
    assert_eq!(all(&d.bytes).paras[3].heading, 1);
    let x = part(&t.bytes, "word/document.xml");
    assert_eq!(count(&x, "pPrChange"), 1);
    assert_eq!(t.revisions.unwrap().format, 1);
    // pPrChange 在 w:pPr 的最后，里面是原来的属性
    let doc = roxmltree::Document::parse(&x).unwrap();
    let ch = doc
        .descendants()
        .find(|n| n.tag_name().name() == "pPrChange")
        .unwrap();
    assert!(ch.next_sibling_element().is_none());
    assert!(w(w(ch, "pPr").unwrap(), "pStyle").is_none());

    // 列表里加一项：新的一项照着列表，原来那一段的段落标记是插入的
    let (_, t) = both(
        &b,
        &[Edit::body(
            10,
            "效能感和",
            "1. 效能感和投票意愿的关系。\n\n1. 效能感和社区参与的关系。",
        )],
    );
    let after = all(&t.bytes);
    assert_eq!(after.paras[10].list, Some(ListKind::Number));
    assert_eq!(after.paras[10].plain, "效能感和社区参与的关系。");
    assert_eq!(t.revisions.unwrap().paras_added, 1);
}

#[test]
fn table_cell_footnote_and_header() {
    let b = polish();
    let (_, t) = both(&b, &[Edit::body(14, "甲市", "丙市")]);
    assert_eq!(t.revisions.unwrap().inserted, 1);
    let note = Edit {
        place: In::Footnote,
        note: Some(1),
        ..Edit::body(2, "这一脚注", "这一脚注的第二段，含 **English** text。")
    };
    let head = Edit {
        place: In::Header,
        section: Some(1),
        kind: Some(engine_word::read::HeaderKind::Even),
        ..Edit::body(1, "示例大学", "示例大学博士学位论文")
    };
    let (_, t) = both(&b, &[note, head]);
    assert_eq!(t.parts.len(), 2);
    assert!(t.parts.iter().any(|p| p.contains("footnotes")));
}

#[test]
fn touching_a_citation_leaves_that_spot_and_changes_the_rest() {
    let b = polish();
    let (_, t) = both(
        &b,
        &[Edit::body(
            3,
            "国内研究",
            "国内已有研究（Zhang, 2020）大多以问卷为主，**缺少追踪数据**。",
        )],
    );
    assert_eq!(t.changed.len(), 1);
    assert!(t.changed[0].partial);
    assert!(t.rejected[0].why.contains("引文"));
    let x = part(&t.bytes, "word/document.xml");
    let fields = |s: &str| s.matches("ADDIN").count();
    assert_eq!(fields(&x), fields(&part(&b, "word/document.xml")));
}

// ---------- 小文档 ----------

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;

fn tiny(body: &str, settings: Option<&str>) -> Vec<u8> {
    let mut pkg = Package::new();
    let ct = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/></Types>"#;
    pkg.set("[Content_Types].xml", ct.as_bytes().to_vec());
    pkg.set("_rels/.rels", common::MIN_RELS.as_bytes().to_vec());
    pkg.set(
        "word/document.xml",
        format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {NS}><w:body>{body}<w:sectPr/></w:body></w:document>"#).into_bytes(),
    );
    if let Some(s) = settings {
        pkg.set("word/_rels/document.xml.rels", br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId9" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings" Target="settings.xml"/></Relationships>"#.to_vec());
        pkg.set(
            "word/settings.xml",
            format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:settings {NS}>{s}</w:settings>"#).into_bytes(),
        );
    }
    pkg.write().unwrap()
}

#[test]
fn paragraphs_with_revisions_are_refused_and_ids_do_not_clash() {
    let body = r#"<w:p><w:bookmarkStart w:id="40" w:name="b"/><w:r><w:t>第一段原来的字。</w:t></w:r><w:bookmarkEnd w:id="40"/></w:p><w:p><w:r><w:t>第二段</w:t></w:r><w:ins w:id="57" w:author="X" w:date="2020-01-01T00:00:00Z"><w:r><w:t>带修订</w:t></w:r></w:ins></w:p><w:p><w:r><w:t>第三段。</w:t></w:r></w:p>"#;
    let b = tiny(body, None);
    let t = edit::apply_with(
        &Document::open(&b).unwrap(),
        &[
            Edit::body(1, "第一段", "第一段改过的字。"),
            Edit::body(2, "第二段", "第二段改了"),
            Edit::body(3, "第三段", "第三段，**加粗**。"),
        ],
        &track("Agent"),
    )
    .unwrap();
    assert_eq!(t.changed.len(), 2);
    assert_eq!(t.rejected.len(), 1);
    assert!(t.rejected[0].why.contains("先用 word_revise 接受或拒绝"));
    let x = part(&t.bytes, "word/document.xml");
    let doc = roxmltree::Document::parse(&x).unwrap();
    let mut ids: BTreeMap<String, usize> = BTreeMap::new();
    for n in doc.descendants().filter(|n| {
        n.is_element()
            && (matches!(n.tag_name().name(), "ins" | "del")
                || n.tag_name().name().ends_with("Change"))
    }) {
        *ids.entry(n.attribute((NS_W, "id")).unwrap().to_string())
            .or_default() += 1;
    }
    assert!(ids.values().all(|n| *n == 1), "{ids:?}");
    // 新的都比已有的修订、书签大
    for id in ids.keys().filter(|i| *i != "57") {
        assert!(id.parse::<i64>().unwrap() > 57, "{id}");
    }
    assert_eq!(view(&x, false)[0], "第一段原来的字。");
    assert_eq!(view(&x, true)[2], "第三段，[加:b][粗:b]。");
}

#[test]
fn tracking_on_without_track_warns() {
    let body =
        r#"<w:p><w:r><w:t>一段字。</w:t></w:r></w:p><w:p><w:r><w:t>二段字。</w:t></w:r></w:p>"#;
    let b = tiny(body, Some("<w:trackRevisions/>"));
    let d = direct(&b, &[Edit::body(1, "一段", "一段新字。")]);
    assert!(
        d.warnings.iter().any(|w| w.contains("开着修订")),
        "{:?}",
        d.warnings
    );
    let json = serde_json::to_value(&d).unwrap();
    assert!(json.get("warnings").is_some() && json.get("tracked").is_none());
    // 关着的不提醒；没开的文档 data 和以前一样（没有新字段）
    let off = tiny(body, Some(r#"<w:trackRevisions w:val="false"/>"#));
    assert!(
        direct(&off, &[Edit::body(1, "一段", "一段新字。")])
            .warnings
            .is_empty()
    );
    let plain = serde_json::to_value(direct(
        &tiny(body, None),
        &[Edit::body(1, "一段", "一段新字。")],
    ))
    .unwrap();
    let keys: Vec<&String> = plain.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["changed", "parts", "rejected"]);
    // 写成修订的不提醒「开着修订」
    let t = tracked(&b, &[Edit::body(1, "一段", "一段新字。")]);
    assert!(!t.warnings.iter().any(|w| w.contains("开着修订")));
}

#[test]
fn author_is_escaped_and_checked() {
    let body =
        r#"<w:p><w:r><w:t>一段字。</w:t></w:r></w:p><w:p><w:r><w:t>二段字。</w:t></w:r></w:p>"#;
    let b = tiny(body, None);
    let t = edit::apply_with(
        &Document::open(&b).unwrap(),
        &[Edit::body(1, "一段", "一段新字。")],
        &track(r#"A<&"B'"#),
    )
    .unwrap();
    let x = part(&t.bytes, "word/document.xml");
    assert!(x.contains(r#"w:author="A&lt;&amp;&quot;B'""#), "{x}");
    let doc = roxmltree::Document::parse(&x).unwrap();
    let ins = doc
        .descendants()
        .find(|n| n.tag_name().name() == "ins")
        .unwrap();
    assert_eq!(ins.attribute((NS_W, "author")), Some(r#"A<&"B'"#));
    for bad in ["", "a\u{1}b", &"长".repeat(61)] {
        let e = edit::apply_with(
            &Document::open(&b).unwrap(),
            &[Edit::body(1, "一段", "x")],
            &track(bad),
        )
        .unwrap_err();
        assert_eq!(e.kind(), "bad_args", "{bad}");
    }
    let bad_date = Options {
        track: Some(Track {
            author: "A".into(),
            date: "2026-12-08".into(),
        }),
    };
    assert!(
        edit::apply_with(
            &Document::open(&b).unwrap(),
            &[Edit::body(1, "一段", "x")],
            &bad_date
        )
        .is_err()
    );
}

#[test]
fn author_with_tabs_and_out_of_range_dates_are_bad_args() {
    let body =
        r#"<w:p><w:r><w:t>一段字。</w:t></w:r></w:p><w:p><w:r><w:t>二段字。</w:t></w:r></w:p>"#;
    let b = tiny(body, None);
    let run = |author: &str, date: &str| {
        edit::apply_with(
            &Document::open(&b).unwrap(),
            &[Edit::body(1, "一段", "一段新字。")],
            &Options {
                track: Some(Track {
                    author: author.into(),
                    date: date.into(),
                }),
            },
        )
    };
    for a in ["A\tB", "A\nB", "A\rB"] {
        assert_eq!(run(a, DATE).unwrap_err().kind(), "bad_args", "{a:?}");
    }
    for d in [
        "2026-99-99T99:99:99Z",
        "2026-13-01T00:00:00Z",
        "2026-00-10T00:00:00Z",
        "2026-02-29T00:00:00Z",
        "2026-04-31T00:00:00Z",
        "2026-12-08T24:00:00Z",
        "2026-12-08T03:60:00Z",
        "2026-12-08T03:04:60Z",
    ] {
        assert_eq!(run("A", d).unwrap_err().kind(), "bad_args", "{d}");
    }
    for d in ["2024-02-29T23:59:59Z", "2000-02-29T00:00:00Z", DATE] {
        assert!(run("A", d).is_ok(), "{d}");
    }
}

#[test]
fn deleting_a_paragraph_with_empty_text_elements() {
    // 空的 <w:t/>（别的工具会写）一并改名，同一批别的改动照做
    let body = r#"<w:p><w:r><w:t/></w:r><w:r><w:t>del me</w:t></w:r></w:p><w:p><w:r><w:t>keep me</w:t></w:r></w:p><w:p><w:r><w:t>end</w:t></w:r></w:p>"#;
    let b = tiny(body, None);
    let edits = [Edit::body(1, "del", ""), Edit::body(2, "keep", "kept")];
    let (_, t) = both(&b, &edits);
    assert_eq!(t.changed.len(), 2);
    let x = part(&t.bytes, "word/document.xml");
    assert!(!x.contains("<w:t/>"), "{x}");
    assert!(x.contains("<w:delText/>"));
    assert_eq!(view(&x, true), ["kept", "end"]);

    // Word 给旧版本留的副本里的字：删不准，整处不改（在计划时拒绝，不让整次核对失败）
    let body = r#"<w:p><w:r><w:t>del me</w:t><mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice Requires="w14"><w:t>x</w:t></mc:Choice><mc:Fallback><w:t>x</w:t></mc:Fallback></mc:AlternateContent></w:r></w:p><w:p><w:r><w:t>keep me</w:t></w:r></w:p><w:p><w:r><w:t>end</w:t></w:r></w:p>"#;
    let b = tiny(body, None);
    let t = tracked(&b, &edits);
    assert_eq!(t.changed.len(), 1, "{:?}", t.rejected);
    assert_eq!(t.changed[0].edit, 1);
    assert!(
        t.rejected[0].why.contains("不能整段删"),
        "{}",
        t.rejected[0].why
    );
}

#[test]
fn new_ids_avoid_every_element_with_an_id() {
    let body = r#"<w:p><w:r><w:t>第一段。</w:t></w:r></w:p><w:p><w:customXmlInsRangeStart w:id="900" w:author="X"/><w:r><w:t>第二段。</w:t></w:r><w:customXmlInsRangeEnd w:id="900"/></w:p>"#;
    let b = tiny(body, None);
    let t = tracked(&b, &[Edit::body(1, "第一段", "第一段改了。")]);
    assert_eq!(t.changed.len(), 1);
    let x = part(&t.bytes, "word/document.xml");
    let doc = roxmltree::Document::parse(&x).unwrap();
    let ids: Vec<i64> = doc
        .descendants()
        .filter(|n| matches!(n.tag_name().name(), "ins" | "del"))
        .map(|n| n.attribute((NS_W, "id")).unwrap().parse().unwrap())
        .collect();
    assert!(!ids.is_empty());
    assert!(ids.iter().all(|i| *i > 900), "{ids:?}");
}

#[test]
fn headings_from_a_direct_outline_level() {
    // 样式是正文、大纲级别直接写在段落属性里的标题：改成正文直接改和写成修订都改得对，同一批别的改动照做
    let body = r#"<w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>标题</w:t></w:r></w:p><w:p><w:r><w:t>正文一段。</w:t></w:r></w:p><w:p><w:r><w:t>末段。</w:t></w:r></w:p>"#;
    let b = tiny(body, None);
    let r = all(&b);
    assert_eq!(
        (r.paras[0].heading, r.paras[0].text.as_str()),
        (1, "# 标题")
    );
    let edits = [
        Edit::body(1, "标题", "标题改成正文"),
        Edit::body(2, "正文", "正文改了一段。"),
    ];
    let (d, t) = both(&b, &edits);
    for out in [&d, &t] {
        assert_eq!(out.changed.len(), 2, "{:?}", out.rejected);
        let after = all(&out.bytes);
        assert_eq!(after.paras[0].heading, 0);
        assert_eq!(after.paras[0].plain, "标题改成正文");
        assert_eq!(after.paras[1].plain, "正文改了一段。");
    }
    // 写成修订：pPrChange 里留着原来的大纲级别（全部拒绝回到标题）
    let x = part(&t.bytes, "word/document.xml");
    let doc = roxmltree::Document::parse(&x).unwrap();
    let ch = doc
        .descendants()
        .find(|n| n.tag_name().name() == "pPrChange")
        .unwrap();
    assert!(w(w(ch, "pPr").unwrap(), "outlineLvl").is_some());
    // 后面加的正文段也不再是标题
    let (d, _) = both(&b, &[Edit::body(1, "标题", "# 标题\n\n新加的正文。")]);
    let after = all(&d.bytes);
    assert_eq!((after.paras[0].heading, after.paras[1].heading), (1, 0));
    // 换级别：文档里没有标题样式，在计划时拒绝（不让整次核对失败），别的照做
    for out in [
        direct(&b, &[Edit::body(1, "标题", "## 标题"), edits[1].clone()]),
        tracked(&b, &[Edit::body(1, "标题", "## 标题"), edits[1].clone()]),
    ] {
        assert_eq!(out.changed.len(), 1);
        assert!(
            out.rejected[0].why.contains("标题 2"),
            "{}",
            out.rejected[0].why
        );
    }
}

#[test]
fn whole_sample_round_trips_both_ways() {
    // 样本里每段能改的都改一个字：全部接受 = 直接改，全部拒绝 = 原文
    let b = polish();
    let r = all(&b);
    let edits: Vec<Edit> = r
        .paras
        .iter()
        .chain(&r.notes)
        .chain(&r.headers)
        .filter(|p| p.fixed.is_none() && !p.plain.is_empty())
        .map(|p| Edit::for_para(p, format!("{}改", p.text)))
        .collect();
    assert!(edits.len() > 15);
    let (d, t) = both(&b, &edits);
    assert_eq!(d.changed.len(), t.changed.len());
}

#[test]
fn one_contiguous_insertion_does_not_borrow_an_existing_space() {
    let b = common::docx_of(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>A B</w:t></w:r></w:p></w:body></w:document>"#,
    );
    let (_, t) = both(&b, &[Edit::body(1, "A", "A word with spaces B")]);
    let xml = part(&t.bytes, "word/document.xml");
    let tree = roxmltree::Document::parse(&xml).unwrap();
    let ins: Vec<_> = tree
        .descendants()
        .filter(|n| w(*n, "r").is_some() && n.has_tag_name("ins"))
        .collect();
    assert_eq!(ins.len(), 1);
    assert_eq!(
        ins[0]
            .descendants()
            .find(|n| n.has_tag_name("t"))
            .unwrap()
            .text(),
        Some("word with spaces ")
    );
    assert!(!tree.descendants().any(|n| n.has_tag_name("del")));
}

#[test]
fn tracked_insertion_keeps_the_original_space_at_the_edge() {
    let b = tiny("<w:p><w:r><w:t>A B</w:t></w:r></w:p>", None);
    let (_, t) = both(&b, &[Edit::body(1, "A", "Anew word B!")]);
    let xml = part(&t.bytes, "word/document.xml");
    let tree = roxmltree::Document::parse(&xml).unwrap();
    let insertions: Vec<_> = tree
        .descendants()
        .filter(|n| n.has_tag_name("ins"))
        .map(|n| {
            n.descendants()
                .find(|n| n.has_tag_name("t"))
                .unwrap()
                .text()
                .unwrap()
        })
        .collect();
    assert_eq!(insertions, ["new word", "!"]);
    assert!(!tree.descendants().any(|n| n.has_tag_name("del")));

    // 连续借用两处原文空格时应链式合并为一条插入
    let b2 = tiny("<w:p><w:r><w:t>A  B</w:t></w:r></w:p>", None);
    let (_, t2) = both(&b2, &[Edit::body(1, "A", "A foo bar baz B")]);
    let xml2 = part(&t2.bytes, "word/document.xml");
    let tree2 = roxmltree::Document::parse(&xml2).unwrap();
    let insertions2: Vec<_> = tree2
        .descendants()
        .filter(|n| n.has_tag_name("ins"))
        .map(|n| {
            n.descendants()
                .find(|n| n.has_tag_name("t"))
                .unwrap()
                .text()
                .unwrap()
        })
        .collect();
    assert_eq!(insertions2, ["foo bar baz"]);
    assert!(!tree2.descendants().any(|n| n.has_tag_name("del")));
}

#[test]
fn one_insertion_can_contain_several_formats() {
    let b = tiny("<w:p><w:r><w:t>A B</w:t></w:r></w:p>", None);
    let (_, t) = both(&b, &[Edit::body(1, "A", "A **new** word B")]);
    let xml = part(&t.bytes, "word/document.xml");
    let tree = roxmltree::Document::parse(&xml).unwrap();
    let insertions: Vec<_> = tree
        .descendants()
        .filter(|n| n.has_tag_name("ins"))
        .collect();
    assert_eq!(insertions.len(), 1);
    assert_eq!(
        insertions[0]
            .children()
            .filter(|n| n.has_tag_name("r"))
            .count(),
        2
    );
}
