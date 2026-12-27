//! `word_edit` 改文本框里的字（`docs/design.md` §5）：正本和兼容副本一起改；锚着文本框的段只改它自己的字。
#![cfg(feature = "samples")]

mod common;

use common::docx_of;
use engine_word::Document;
use engine_word::edit::{self, Edit, Edited, Options, Track};
use engine_word::package::Package;
use engine_word::read::{Parts, ReadOptions, Reading, View};
use engine_word::samples::build_places;
use serde_json::{Value, json};

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:v="urn:schemas-microsoft-com:vml" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math""#;

fn p(inner: &str) -> String {
    format!("<w:p>{inner}</w:p>")
}

fn r(text: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

/// 一个文本框的 run；`copy` 是兼容副本里的内容
fn boxed(inner: &str, copy: Option<&str>) -> String {
    let shape = format!(
        r#"<w:drawing><wp:inline><wp:extent cx="3600000" cy="1440000"/><wp:docPr id="7" name="框"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr/><wps:txbx><w:txbxContent>{inner}</w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing>"#
    );
    let old = copy.map_or(String::new(), |c| {
        format!(r#"<mc:Fallback><w:pict><v:shape id="b" style="width:283pt"><v:textbox><w:txbxContent>{c}</w:txbxContent></v:textbox></v:shape></w:pict></mc:Fallback>"#)
    });
    format!(
        r#"<w:r><mc:AlternateContent><mc:Choice Requires="wps">{shape}</mc:Choice>{old}</mc:AlternateContent></w:r>"#
    )
}

fn doc(body: &str) -> Document {
    let xml = format!(r#"<w:document {NS}><w:body>{body}<w:sectPr/></w:body></w:document>"#);
    Document::open(&docx_of(&xml)).unwrap()
}

fn places() -> Document {
    Document::open(&build_places(false).write().unwrap()).unwrap()
}

fn run(doc: &Document, list: Value, track: bool) -> Edited {
    let edits: Vec<Edit> = serde_json::from_value(list).unwrap();
    let opts = Options {
        track: track.then(|| Track::now("Agent")),
    };
    edit::apply_with(doc, &edits, &opts).unwrap()
}

fn read(bytes: &[u8]) -> Reading {
    Document::open(bytes)
        .unwrap()
        .read(&ReadOptions {
            parts: Parts::ALL,
            view: View::Marked,
            ..ReadOptions::ALL
        })
        .unwrap()
}

fn plain(r: &Reading) -> Vec<&str> {
    r.paras.iter().map(|p| p.plain.as_str()).collect()
}

#[test]
fn text_in_a_box_changes_with_its_copy() {
    let doc = places();
    let before = doc.read(&ReadOptions::ALL).unwrap();
    // 「读」不再说改不了
    let host = before
        .paras
        .iter()
        .find(|p| p.plain.starts_with("带文本框"))
        .unwrap();
    let first = before
        .paras
        .iter()
        .find(|p| p.plain == "框里第一段")
        .unwrap();
    assert_eq!((host.fixed, first.fixed), (None, None));
    let (h, k) = (host.para, first.para);
    let out = run(
        &doc,
        json!([
            {"para": k, "starts_with": "框里第一段", "text": "框里**第一**节"},
            // 框里表格的格子
            {"para": k + 1, "starts_with": "丙", "text": "丙丙"},
            // 锚着文本框的段自己的字
            {"para": h, "starts_with": "带文本框", "text": "带着文本框的段。"}
        ]),
        false,
    );
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    assert_eq!(out.changed.len(), 3);
    assert_eq!(out.parts, ["word/document.xml"]);
    let after = read(&out.bytes);
    let mut want: Vec<String> = before.paras.iter().map(|p| p.plain.clone()).collect();
    for w in &mut want {
        *w = match w.as_str() {
            "框里第一段" => "框里第一节".into(),
            "丙" => "丙丙".into(),
            "带文本框的段。" => "带着文本框的段。".into(),
            _ => continue,
        };
    }
    assert_eq!(plain(&after), want);
    let twice = after.paras.iter().filter(|p| p.plain == "框里第一节");
    let copies: Vec<bool> = twice.clone().map(|p| p.copy).collect();
    assert_eq!(copies, [false, true]);
    assert!(twice.clone().all(|p| p.text == "框里**第一**节"));
}

#[test]
fn tracked_edits_in_a_box_show_both_versions() {
    let doc = places();
    let before = doc.read(&ReadOptions::ALL).unwrap();
    let para = |s: &str| {
        before
            .paras
            .iter()
            .find(|p| p.plain.starts_with(s))
            .unwrap()
            .para
    };
    let list = json!([
        {"para": para("框里第一段"), "starts_with": "框里", "text": "框里第一节"},
        {"para": para("带文本框"), "starts_with": "带文本框", "text": "带着文本框的段。"}
    ]);
    let out = run(&doc, list, true);
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    // 报的只算正本
    let revs = out.revisions.unwrap();
    assert_eq!((revs.inserted, revs.deleted), (2, 1), "{revs:?}");
    assert!(
        out.warnings
            .iter()
            .any(|w| w.contains("word_revise 做不了"))
    );
    let after = read(&out.bytes);
    let xml = common::part(&out.bytes, "word/document.xml");
    assert_eq!(xml.matches("<w:delText").count(), 2, "正本、副本各一处");
    assert_eq!(
        after
            .paras
            .iter()
            .filter(|p| p.plain == "框里第一节")
            .count(),
        2
    );
    let now = after
        .paras
        .iter()
        .find(|p| p.plain == "框里第一节")
        .unwrap();
    assert_eq!(now.fixed, Some("修订"));
}

#[test]
fn a_box_only_takes_words() {
    let doc = places();
    let r = doc.read(&ReadOptions::ALL).unwrap();
    let k = r
        .paras
        .iter()
        .find(|p| p.plain == "框里第一段")
        .unwrap()
        .para;
    let copy = r
        .paras
        .iter()
        .find(|p| p.plain == "框里第一段" && p.copy)
        .unwrap()
        .para;
    let h = r
        .paras
        .iter()
        .find(|p| p.plain.starts_with("带文本框"))
        .unwrap()
        .para;
    for (para, starts, text, why) in [
        (k, "框里", "一\n\n二", "不能加段"),
        (k, "框里", "# 标题", "不改标题"),
        (h, "带文本框", "一\n\n二", "不能加段"),
        (copy, "框里", "新", "改它的正本"),
    ] {
        let out = run(
            &doc,
            json!([{"para": para, "starts_with": starts, "text": text}]),
            false,
        );
        assert!(out.changed.is_empty());
        assert!(out.rejected[0].why.contains(why), "{}", out.rejected[0].why);
    }
    // 空文字把字删光，段留着
    let out = run(
        &doc,
        json!([{"para": k, "starts_with": "框里", "text": ""}]),
        false,
    );
    let after = read(&out.bytes);
    assert_eq!(after.paras.len(), r.paras.len());
    assert_eq!(
        (
            after.paras[k - 1].plain.as_str(),
            after.paras[copy - 1].plain.as_str()
        ),
        ("", "")
    );
}

#[test]
fn copies_that_differ_are_refused() {
    let one = [p(&r("甲")), p(&r("乙"))].concat();
    let edit = json!([{"para": 2, "starts_with": "甲", "text": "丙"}]);
    for copy in [
        [p(&r("甲甲")), p(&r("乙"))].concat(),
        p(&r("甲")),
        [p(&r("甲")), p(&r("乙")), p(&r("乙"))].concat(),
    ] {
        let d = doc(&p(&format!("{}{}", r("外面"), boxed(&one, Some(&copy)))));
        for track in [false, true] {
            let out = run(&d, edit.clone(), track);
            assert!(out.changed.is_empty());
            assert!(
                out.rejected[0].why.contains("兼容副本"),
                "{}",
                out.rejected[0].why
            );
        }
    }
    // 别的段不一样不碍事：只要这一段一样
    let copy = [p(&r("甲")), p(&r("乙乙"))].concat();
    let d = doc(&p(&boxed(&one, Some(&copy))));
    let out = run(&d, edit, false);
    assert_eq!(plain(&read(&out.bytes)), ["", "丙", "乙", "丙", "乙乙"]);
}

#[test]
fn boxes_without_a_copy_and_old_boxes() {
    // 没有副本的、只有 VML 的
    let vml = r#"<w:r><w:pict><v:shape id="b" style="width:283pt"><v:textbox><w:txbxContent><w:p><w:r><w:t>老框</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict></w:r>"#;
    let d = doc(&format!("{}{}", p(&boxed(&p(&r("新框")), None)), p(vml)));
    // 只放着文本框、自己没有字的段
    let info = d.read(&ReadOptions::ALL).unwrap();
    assert_eq!(info.paras[0].fixed, Some("只有文本框"));
    for track in [false, true] {
        let out = run(
            &d,
            json!([
                {"para": 2, "starts_with": "新框", "text": "新的框"},
                {"para": 4, "starts_with": "老框", "text": "老的框"},
                {"para": 1, "starts_with": "", "text": "字"}
            ]),
            track,
        );
        assert_eq!(out.changed.len(), 2, "{:?}", out.rejected);
        assert!(out.rejected[0].why.contains("只有文本框"));
        assert_eq!(plain(&read(&out.bytes)), ["", "新的框", "", "老的框"]);
    }
}

#[test]
fn a_box_with_math_or_a_locked_place() {
    let math = "<m:oMath><m:r><m:t>x</m:t></m:r></m:oMath>";
    let one = p(&format!("{}{math}{}", r("设"), r("为数。")));
    let inside = format!(
        "<w:sdt><w:sdtContent>{}</w:sdtContent></w:sdt>",
        p(&r("控件里"))
    );
    let all = [one, inside, p("")].concat();
    let d = doc(&p(&boxed(&all, Some(&all))));
    let info = d.read(&ReadOptions::ALL).unwrap();
    assert_eq!(info.paras[2].fixed, Some("内容控件"));
    let out = run(
        &d,
        json!([
            {"para": 2, "starts_with": "设", "text": "设 $x$ 为整数。"},
            {"para": 3, "starts_with": "控件里", "text": "不行"},
            {"para": 4, "starts_with": "", "text": "空段写字"}
        ]),
        false,
    );
    assert_eq!(out.changed.len(), 2, "{:?}", out.rejected);
    let after = read(&out.bytes);
    assert_eq!(after.paras[1].text, "设 $x$ 为整数。");
    assert_eq!(after.paras[4].text, "设 $x$ 为整数。");
    assert_eq!(
        (after.paras[3].plain.as_str(), after.paras[6].plain.as_str()),
        ("空段写字", "空段写字")
    );
}

#[test]
fn boxes_in_headers_and_notes() {
    let mut pkg: Package = build_places(false);
    for (part, mark) in [
        ("word/header1.xml", "页眉收尾"),
        ("word/footnotes.xml", "第一条的第二段。"),
    ] {
        let x = pkg.get_str(part).unwrap();
        let end = x
            .find(mark)
            .map(|i| i + x[i..].find("</w:p>").unwrap())
            .unwrap();
        let inner = p(&r("小框里的字"));
        let x = format!("{}{}{}", &x[..end], boxed(&inner, Some(&inner)), &x[end..]);
        // 样本的部件没声明全
        let root = x.find("<w:").unwrap();
        let close = root + x[root..].find('>').unwrap();
        let mut decl = String::new();
        for ns in NS
            .split(" xmlns:")
            .map(|s| format!("xmlns:{}", s.trim_start_matches("xmlns:")))
        {
            let name = ns.split('=').next().unwrap();
            if !x[root..close].contains(&format!("{name}=")) {
                decl.push(' ');
                decl.push_str(&ns);
            }
        }
        pkg.set(
            part,
            format!("{}{decl}{}", &x[..close], &x[close..]).into_bytes(),
        );
    }
    let d = Document::open(&pkg.write().unwrap()).unwrap();
    let info = d.read(&ReadOptions::ALL).unwrap();
    let at = |list: &[engine_word::read::Para]| {
        let x = list.iter().find(|p| p.plain == "小框里的字").unwrap();
        assert_eq!(x.fixed, None);
        x.para
    };
    for track in [false, true] {
        let out = run(
            &d,
            json!([
                {"in": "header", "section": 1, "para": at(&info.headers), "starts_with": "小框", "text": "页眉框"},
                {"in": "footnote", "note": 1, "para": at(&info.notes), "starts_with": "小框", "text": "脚注框"}
            ]),
            track,
        );
        assert_eq!(out.changed.len(), 2, "{:?}", out.rejected);
        let after = read(&out.bytes);
        let count =
            |l: &[engine_word::read::Para], s: &str| l.iter().filter(|p| p.plain == s).count();
        assert_eq!(count(&after.headers, "页眉框"), 2);
        assert_eq!(count(&after.notes, "脚注框"), 2);
        assert_eq!(
            count(&after.headers, "小框里的字") + count(&after.notes, "小框里的字"),
            0
        );
    }
}

#[test]
fn a_deleted_box_is_a_revision() {
    let inner = p(&r("框里"));
    let gone = format!(
        r#"<w:del w:id="5" w:author="甲" w:date="2026-01-01T00:00:00Z">{}</w:del>"#,
        boxed(&inner, None)
    );
    let d = doc(&p(&format!("{}{gone}", r("外面"))));
    let info = d.read(&ReadOptions::ALL).unwrap();
    assert_eq!(info.paras[1].fixed, Some("修订"));
}
