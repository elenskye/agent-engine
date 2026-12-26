#![cfg(feature = "samples")]
//! `ppt_edit` 的文字动作：改成了、没点到的一个字节不变、做不了的整批不改。

use engine_core::{
    Cancel,
    call::{LocalHost, Output, ToolError},
};
use engine_ppt::{
    Document, Limits, Open,
    edit::{EditSpec, Edited, Refused, edit},
    model::{Anchor, ElementId, Kind},
    samples, tools,
    verify::{self, ProblemKind},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Read, Write},
};

type Parts = BTreeMap<String, Vec<u8>>;

fn unpack(bytes: &[u8]) -> Parts {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut parts = Parts::new();
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).unwrap();
        let name = file.name().unwrap().into_owned();
        let mut data = Vec::new();
        file.read_to_end(&mut data).unwrap();
        parts.insert(name, data);
    }
    parts
}
fn pack(parts: &Parts) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in parts {
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file(name, options).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}
fn text(parts: &Parts, part: &str) -> String {
    String::from_utf8(parts[part].clone()).unwrap()
}
fn swap(parts: &mut Parts, part: &str, from: &str, to: &str) {
    let s = text(parts, part);
    assert!(s.contains(from), "{part} 里没有 {from}");
    parts.insert(part.into(), s.replacen(from, to, 1).into_bytes());
}
fn open(bytes: &[u8]) -> Document {
    Document::open(bytes.to_vec(), &Open::default()).unwrap()
}
fn run(bytes: &[u8], edits: Value) -> Result<Edited, Refused> {
    let spec: EditSpec = serde_json::from_value(json!({ "edits": edits })).unwrap();
    edit(bytes, &spec, Limits::default(), &Cancel::new())
}
fn fails(bytes: &[u8], edits: Value) -> (&'static str, String) {
    let e = run(bytes, edits).unwrap_err();
    (e.kind, e.to_string())
}
/// 哪些部件变了、多了、少了。
fn changed(before: &[u8], after: &[u8]) -> Vec<String> {
    let (a, b) = (unpack(before), unpack(after));
    let names: BTreeSet<_> = a.keys().chain(b.keys()).collect();
    let moved = names.into_iter().filter(|n| a.get(*n) != b.get(*n));
    moved.cloned().collect()
}
fn set(page: usize, id: &str, expect: &str, text: &str) -> Value {
    json!({"action": "set_text", "page": page, "id": id, "expect": expect, "text": text})
}
fn plain(bytes: &[u8], page: usize, id: &str) -> String {
    let doc = open(bytes);
    let page = &doc.deck().pages[page - 1];
    let id: ElementId = id.parse().unwrap();
    page.find(&id).unwrap().text.as_ref().unwrap().plain()
}
fn notes(bytes: &[u8], page: usize) -> Option<String> {
    let doc = open(bytes);
    let notes = doc.deck().pages[page - 1].notes.as_ref();
    notes.map(|n| n.text.plain())
}

#[test]
fn one_title_changes_one_part() {
    let report = samples::report();
    let made = run(&report, json!([set(4, "2", "潮滩", "潮滩过程与沉积")])).unwrap();
    assert_eq!(changed(&report, &made.bytes), ["ppt/slides/slide4.xml"]);
    let (old, new) = (unpack(&report), unpack(&made.bytes));
    assert_eq!(
        text(&new, "ppt/slides/slide4.xml"),
        text(&old, "ppt/slides/slide4.xml").replace("潮滩过程</a:t>", "潮滩过程与沉积</a:t>")
    );
    assert!(verify::package(&made.bytes).unwrap().is_empty());
    assert_eq!((made.pages_total, made.items.len()), (12, 1));
    let item = &made.items[0];
    assert_eq!(
        (item.index, item.page, item.id.as_deref()),
        (0, 4, Some("2"))
    );
    assert_eq!(
        (item.before.as_str(), item.after.as_str()),
        ("潮滩过程", "潮滩过程与沉积")
    );
    // 同样的输入，逐字节一样的输出。
    let again = run(&report, json!([set(4, "2", "潮滩", "潮滩过程与沉积")])).unwrap();
    assert_eq!(again.bytes, made.bytes);
}

/// 照 `ppt_read` 的输出把每个框的字抄回去：认得出是原来的，什么都不变。
#[test]
fn copying_what_was_read_changes_nothing() {
    for (name, bytes) in samples::all() {
        let doc = open(&bytes);
        if !matches!(name.rsplit('.').next(), Some("pptx" | "pptm")) {
            continue;
        }
        let dir = std::env::temp_dir().join(format!("engine-ppt-copy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, &bytes).unwrap();
        let host = LocalHost { yes: false };
        let cancel = Cancel::new();
        let mut edits = Vec::new();
        for page in &doc.deck().pages {
            let args = json!({"file": path, "pages": page.number.to_string(),
                "parts": ["body", "notes"], "max_chars": 100_000});
            let read = tools::call("ppt_read", &args, &host.ctx(&cancel)).unwrap();
            let body = read.text.split_once("<file-text>\n").unwrap().1;
            let mut now: Option<(String, Vec<&str>)> = None;
            let done = |now: &mut Option<(String, Vec<&str>)>| {
                let (id, lines) = now.take()?;
                let text = lines.join("\n");
                let element = page.find(&id.parse().unwrap()).unwrap();
                let start: String = text.chars().take(30).collect();
                let has = element.text.is_some() && !element.alternate;
                (has && !text.is_empty() && text != "（空）")
                    .then(|| set(page.number, &id, &start, &text))
            };
            for line in body.lines() {
                let head = line
                    .trim_start()
                    .strip_prefix('[')
                    .filter(|_| !line.contains(" · ["));
                if let Some((id, _)) = head.and_then(|h| h.split_once("] ")) {
                    edits.extend(done(&mut now));
                    now = Some((id.into(), vec![]));
                } else if ["备注：", "## ", "</file-text", "[", "|", "合并："]
                    .iter()
                    .any(|p| line.starts_with(p))
                {
                    edits.extend(done(&mut now));
                    if let Some(text) = line.strip_prefix("备注：") {
                        edits.push(json!({"action": "set_notes", "page": page.number,
                            "expect": text, "text": text}));
                    }
                } else if let Some((_, lines)) = &mut now {
                    lines.push(line);
                }
            }
            edits.extend(done(&mut now));
        }
        edits.retain(|e| e["text"].as_str().is_some_and(|t| !t.contains("续读")));
        edits.truncate(200);
        assert!(!edits.is_empty(), "{name}");
        let made = run(&bytes, json!(edits)).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(changed(&bytes, &made.bytes), [""; 0], "{name}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn mixed_formatting_stays_around_the_change() {
    let report = samples::report();
    let body = "沉积物严重缺氧\n氧扩散受限，记录 O2";
    let made = run(&report, json!([set(4, "3", "沉积物", body)])).unwrap();
    let (old, new) = (open(&report), open(&made.bytes));
    let body = |d: &Document| d.deck().pages[3].elements[1].text.clone().unwrap();
    let (a, b) = (body(&old), body(&new));
    assert_eq!(b.plain(), a.plain().replace("缺氧", "严重缺氧"));
    let looks = |t: &engine_ppt::model::TextBody| -> Vec<(i64, bool)> {
        let spans = t.paras.iter().flat_map(|p| &p.spans);
        spans
            .map(|s| (s.props.baseline.value, s.props.bold.value))
            .collect()
    };
    assert_eq!(looks(&a), looks(&b));
}

#[test]
fn links_and_fields() {
    let report = samples::report();
    let made = run(
        &report,
        json!([
            {"action": "replace_text", "expect": "网站", "text": "主页"},
            {"action": "set_text", "page": 12, "id": "3", "expect": "‹页码›", "text": "第 ‹页码› 页"},
        ]),
    )
    .unwrap();
    assert!(plain(&made.bytes, 10, "3").starts_with("调查主页"));
    assert!(made.warnings.is_empty(), "{:?}", made.warnings);
    let gone = run(&report, json!([set(10, "3", "调查网站", "调查网站")])).unwrap();
    assert!(
        gone.warnings[0].contains("（→ 第 8 页）"),
        "{:?}",
        gone.warnings
    );
    let (kind, why) = fails(&report, json!([set(12, "3", "", "12")]));
    assert_eq!(kind, "mismatch");
    assert!(why.contains("‹页码›"));
    let (kind, why) = fails(&report, json!([set(12, "3", "‹页码›", "十二")]));
    assert_eq!(kind, "refused");
    assert!(why.contains("自动填的「‹页码›」"), "{why}");
}

#[test]
fn comments_follow_their_words() {
    let report = samples::report();
    let anchor = |bytes: &[u8]| open(bytes).deck().pages[2].comments[1].anchor.clone();
    let text = "潮汐决定暴露时间\n  水动力改变颗粒分布";
    let made = run(
        &report,
        json!([set(3, "3", "潮汐", &format!("最要紧的是{text}"))]),
    )
    .unwrap();
    assert_eq!(
        changed(&report, &made.bytes),
        [
            "ppt/comments/modernComment_3_0.xml",
            "ppt/slides/slide3.xml"
        ]
    );
    let Anchor::Text {
        start, len, quote, ..
    } = anchor(&made.bytes)
    else {
        panic!()
    };
    assert_eq!((start, len, quote.as_str()), (5, 2, "潮汐"));
    assert!(made.warnings.is_empty());

    let broken = run(
        &report,
        json!([set(3, "3", "潮汐", &text.replace("潮汐", "潮位"))]),
    )
    .unwrap();
    assert_eq!(anchor(&broken.bytes), Anchor::Element(ElementId(vec![3])));
    assert!(broken.warnings[0].contains("批注选中的字改掉了"));
    let xml = unpack(&broken.bytes);
    let xml = String::from_utf8(xml["ppt/comments/modernComment_3_0.xml"].clone()).unwrap();
    assert!(xml.contains(r#"<ac:txMk cp="0"><ac:context"#), "{xml}");
    // 写完的文件另有一套核对：摘要不对它会说。
    for bytes in [&made.bytes, &broken.bytes] {
        assert!(verify::package(bytes).unwrap().is_empty());
    }
    // 本来就对不上的，不改那个框；别的照改。
    let mut parts = unpack(&report);
    swap(
        &mut parts,
        "ppt/comments/modernComment_3_0.xml",
        r#"hash=""#,
        r#"hash="1"#,
    );
    let lost = pack(&parts);
    assert!(
        fails(&lost, json!([set(3, "3", "潮汐", "新")]))
            .1
            .contains("批注")
    );
    run(&lost, json!([set(3, "2", "为什么", "新标题")])).unwrap();
}

/// 在第 8 页的表格、第 7 页的图片上各挂一条批注；表格补上行列编号。
fn marked() -> Vec<u8> {
    let mut parts = unpack(&samples::report());
    const A16: &str = r#"xmlns:a16="http://schemas.microsoft.com/office/drawing/2014/main""#;
    let slide = "ppt/slides/slide8.xml";
    let mut xml = text(&parts, slide);
    for (tag, name, base) in [("gridCol", "colId", 20000), ("tr", "rowId", 10000)] {
        let mut out = String::new();
        let close = format!("</a:{tag}>");
        let mut rest = xml.as_str();
        let mut n = base;
        let ext = |n| {
            format!(
                r#"<a:extLst><a:ext uri="{{1}}"><a16:{name} {A16} val="{n}"/></a:ext></a:extLst>"#
            )
        };
        while let Some(at) = rest.find(&format!("<a:{tag} ")) {
            let open = at + rest[at..].find('>').unwrap() + 1;
            if rest[..open].ends_with("/>") {
                out.push_str(&rest[..open - 2]);
                out.push_str(&format!(">{}{close}", ext(n)));
                rest = &rest[open..];
            } else {
                let end = open + rest[open..].find(&close).unwrap();
                out.push_str(&rest[..end]);
                out.push_str(&ext(n));
                rest = &rest[end..];
            }
            n += 1;
        }
        out.push_str(rest);
        xml = out;
    }
    parts.insert(slide.into(), xml.into_bytes());
    hang(&mut parts, 7, "deMkLst", &mark("picMk", 3));
    let hash = "高潮位\r"
        .encode_utf16()
        .fold(0u32, |h, c| h.wrapping_mul(33).wrapping_add(u32::from(c)));
    let cell = format!(
        r#"{}<ac:tblMk/><ac:tcMk rowId="10002" colId="20000"/><ac:txMk cp="1" len="2"><ac:context len="4" hash="{hash}"/></ac:txMk>"#,
        mark("graphicFrameMk", 3)
    );
    hang(&mut parts, 8, "txMkLst", &cell);
    pack(&parts)
}

fn mark(name: &str, id: u32) -> String {
    format!(r#"<ac:{name} id="{id}" creationId="{{00000000-0000-0000-0000-000000000000}}"/>"#)
}

/// 给一页挂一条新式批注。
fn hang(parts: &mut Parts, page: usize, list: &str, marks: &str) {
    let part = format!("ppt/comments/modernComment_{page}_0.xml");
    let xml = format!(
        r#"<p188:cmLst xmlns:p188="http://schemas.microsoft.com/office/powerpoint/2018/8/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p188:cm id="{{{page}0707070-6060-4060-8060-606060606060}}" authorId="{{10101010-1010-4010-8010-101010101010}}" created="2026-01-02T10:02:00"><ac:{list} xmlns:ac="http://schemas.microsoft.com/office/drawing/2013/main/command"><pc:docMk xmlns:pc="http://schemas.microsoft.com/office/powerpoint/2013/main/command"/><pc:sldMk xmlns:pc="http://schemas.microsoft.com/office/powerpoint/2013/main/command" cId="0" sldId="{}"/>{marks}</ac:{list}><p188:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>看这里</a:t></a:r></a:p></p188:txBody></p188:cm></p188:cmLst>"#,
        255 + page
    );
    parts.insert(part.clone(), xml.into_bytes());
    let rels = format!("ppt/slides/_rels/slide{page}.xml.rels");
    let rel = format!(
        r#"<Relationship Id="rIdC" Type="http://schemas.microsoft.com/office/2018/10/relationships/comments" Target="../comments/modernComment_{page}_0.xml"/></Relationships>"#
    );
    swap(parts, &rels, "</Relationships>", &rel);
    let ty = format!(
        r#"<Override PartName="/{part}" ContentType="application/vnd.ms-powerpoint.comments+xml"/></Types>"#
    );
    swap(parts, "[Content_Types].xml", "</Types>", &ty);
}

#[test]
fn comments_on_cells_and_pictures() {
    let file = marked();
    assert!(
        verify::package(&file).unwrap().is_empty(),
        "{:?}",
        verify::package(&file)
    );
    let anchor = |bytes: &[u8], page: usize| {
        open(bytes).deck().pages[page - 1].comments[0]
            .anchor
            .clone()
    };
    let in_cell = |start, quote: &str| Anchor::Text {
        id: ElementId(vec![3]),
        cell: Some("A3".into()),
        start,
        len: 2,
        quote: quote.into(),
    };
    assert_eq!(anchor(&file, 7), Anchor::Element(ElementId(vec![3])));
    assert_eq!(anchor(&file, 8), in_cell(1, "潮位"));

    let cell = |cell: &str, expect: &str, text: &str| json!([{"action": "set_text", "page": 8, "id": "3", "cell": cell, "expect": expect, "text": text}]);
    let made = run(&file, cell("A3", "高", "最高潮位")).unwrap();
    assert_eq!(anchor(&made.bytes, 8), in_cell(2, "潮位"));
    let made = run(&file, cell("A3", "高", "高水位")).unwrap();
    assert_eq!(
        anchor(&made.bytes, 8),
        Anchor::Text {
            id: ElementId(vec![3]),
            cell: Some("A3".into()),
            start: 0,
            len: 0,
            quote: String::new()
        }
    );
    assert!(made.warnings[0].contains("挂在整个格子上"));
    // 别的格子不影响它；整稿替换也跟着算。
    let made = run(&file, cell("A4", "低", "低平潮位")).unwrap();
    assert_eq!(changed(&file, &made.bytes), ["ppt/slides/slide8.xml"]);
    let all = json!([{"action": "replace_text", "expect": "高潮", "text": "最高潮"}]);
    let made = run(&file, all).unwrap();
    assert_eq!(anchor(&made.bytes, 8), in_cell(2, "潮位"));
    assert!(verify::package(&made.bytes).unwrap().is_empty());

    // 核对认得出格子和图片上的错。
    for (page, from, to) in [
        (8, r#"len="4""#, r#"len="5""#),
        (8, "10002", "10009"),
        (7, r#"<ac:picMk id="3""#, r#"<ac:picMk id="33""#),
    ] {
        let mut parts = unpack(&file);
        let part = format!("ppt/comments/modernComment_{page}_0.xml");
        swap(&mut parts, &part, from, to);
        let found = verify::package(&pack(&parts)).unwrap();
        assert_eq!(found[0].kind, ProblemKind::CommentAnchor, "{from}");
    }
    // 连接线、组合上的也认得出是哪个元素：组合里的外面还套着组合的标记。
    for (bytes, page, marks, id) in [
        (samples::report(), 9, vec![("cxnSpMk", 5)], "5"),
        (samples::groups(), 2, vec![("grpSpMk", 6)], "6"),
        (
            samples::groups(),
            2,
            vec![("grpSpMk", 6), ("spMk", 4)],
            "6/4",
        ),
    ] {
        let mut parts = unpack(&bytes);
        let marks = marks
            .iter()
            .map(|(name, id)| mark(name, *id))
            .collect::<String>();
        hang(&mut parts, page, "deMkLst", &marks);
        let file = pack(&parts);
        assert!(verify::package(&file).unwrap().is_empty(), "{marks}");
        assert_eq!(anchor(&file, page), Anchor::Element(id.parse().unwrap()));
    }
    // 读出来写得清在哪一格。
    let read = engine_ppt::read::ReadOptions {
        scope: engine_ppt::read::Scope {
            pages: Some("8".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    let text = open(&file).read(&read).unwrap().text;
    assert!(text.contains("，[3] A3「潮位」："), "{text}");
    let page = open(&file);
    let Kind::Table(table) = &page.deck().pages[7].elements[1].kind else {
        panic!()
    };
    assert_eq!(table.column_ids[0].as_deref(), Some("20000"));
}

#[test]
fn replacing_everywhere() {
    let report = samples::report();
    let made = run(
        &report,
        json!([{"action": "replace_text", "expect": "潮", "text": "汐"}]),
    )
    .unwrap();
    let deck = open(&made.bytes);
    for page in &deck.deck().pages {
        for e in page.walk() {
            assert!(!e.text.as_ref().is_some_and(|t| t.plain().contains('潮')));
        }
        assert!(
            !page
                .notes
                .as_ref()
                .is_some_and(|n| n.text.plain().contains('潮'))
        );
    }
    assert_eq!(notes(&made.bytes, 3).unwrap(), "现场说明涨落汐时间。");
    // 换不到的地方说一声；碰到批注选中的字，那条批注挂到整个框上。
    let told = made.warnings.join("\n");
    for word in ["第 3 页的批注", "第 5 页 [3]", "批注选中的字改掉了"] {
        assert!(told.contains(word), "{told}");
    }
    // 一段里几处，一处一条。
    let count = plain(&report, 11, "3").matches('潮').count();
    assert!(count > 1);
    assert_eq!(made.items.iter().filter(|i| i.page == 11).count(), count);

    let one = |edit: Value| run(&report, json!([edit])).unwrap().items.len();
    let replace = |more: Value| {
        let mut edit = json!({"action": "replace_text", "expect": "潮", "text": "汐"});
        edit.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        edit
    };
    assert_eq!(one(replace(json!({"page": 3}))), 3);
    assert_eq!(one(replace(json!({"page": 3, "id": "3"}))), 1);
    let (kind, why) = fails(&report, json!([replace(json!({"page": 9}))]));
    assert_eq!(kind, "mismatch");
    assert!(why.contains("ppt_find"));
}

#[test]
fn notes_old_and_new() {
    let report = samples::report();
    let write =
        |page: usize, text: &str| json!({"action": "set_notes", "page": page, "text": text});
    // 有母版、没有备注页的：建一页，别的部件只多一条关系和内容类型。
    let made = run(
        &report,
        json!([write(2, "先问大家\n**去没去过**海边"), write(4, "停一下")]),
    )
    .unwrap();
    assert_eq!(notes(&made.bytes, 2).unwrap(), "先问大家\n去没去过海边");
    assert_eq!(notes(&made.bytes, 4).unwrap(), "停一下");
    assert_eq!(
        changed(&report, &made.bytes),
        [
            "[Content_Types].xml",
            "ppt/notesSlides/_rels/notesSlide2.xml.rels",
            "ppt/notesSlides/_rels/notesSlide4.xml.rels",
            "ppt/notesSlides/notesSlide2.xml",
            "ppt/notesSlides/notesSlide4.xml",
            "ppt/slides/_rels/slide2.xml.rels",
            "ppt/slides/_rels/slide4.xml.rels",
        ]
    );
    // 原来有的：要 expect；清掉以后备注页还在。
    let (kind, why) = fails(&report, json!([write(1, "新的")]));
    assert_eq!(kind, "bad_args");
    assert!(
        why.contains("第 1 页已经有备注：把开头抄进 expect"),
        "{why}"
    );
    let mut clear = write(1, "");
    clear["expect"] = json!("备注：介绍调查");
    let made = run(&report, json!([clear])).unwrap();
    assert_eq!(notes(&made.bytes, 1).unwrap(), "");
    assert_eq!(
        changed(&report, &made.bytes),
        ["ppt/notesSlides/notesSlide1.xml"]
    );
    let made = run(&made.bytes, json!([write(1, "又写上")])).unwrap();
    assert_eq!(notes(&made.bytes, 1).unwrap(), "又写上");

    // 连备注母版都没有的：建一个，几页共用。
    let groups = samples::groups();
    assert!(!unpack(&groups).keys().any(|n| n.contains("notesMaster")));
    let made = run(&groups, json!([write(1, "一"), write(3, "三")])).unwrap();
    assert_eq!(notes(&made.bytes, 3).unwrap(), "三");
    let masters = unpack(&made.bytes);
    let masters = masters
        .keys()
        .filter(|n| n.starts_with("ppt/notesMasters/notesMaster"));
    assert_eq!(masters.count(), 1);
    assert!(verify::package(&made.bytes).unwrap().is_empty());
    let (_, why) = fails(&groups, json!([write(1, "一"), write(1, "二")]));
    assert!(why.contains("第 1 条"), "{why}");
}

#[test]
fn paragraphs_and_cells() {
    let report = samples::report();
    let made = run(
        &report,
        json!([
            {"action": "set_text", "page": 3, "id": "3", "para": 2, "expect": "水动力", "text": "水动力改变粒径"},
            {"action": "set_text", "page": 8, "id": "3", "cell": "B3", "expect": "2.6", "text": "2.7 ± 0.1"},
            {"action": "set_text", "page": 8, "id": "3", "cell": "c4", "expect": "2.1", "text": ""},
        ]),
    )
    .unwrap();
    assert_eq!(
        plain(&made.bytes, 3, "3"),
        "潮汐决定暴露时间\n水动力改变粒径"
    );
    let doc = open(&made.bytes);
    let Kind::Table(table) = &doc.deck().pages[7].elements[1].kind else {
        panic!()
    };
    assert_eq!(table.rows[2].cells[1].text.plain(), "2.7 ± 0.1");
    assert_eq!(table.rows[3].cells[2].text.plain(), "");
    assert_eq!(made.items[1].cell.as_deref(), Some("B3"));
    // 空的占位符写上字，字号颜色都不写。
    let made = run(&report, json!([set(11, "4", "", "新的一栏\n  细节")])).unwrap();
    let xml = text(&unpack(&made.bytes), "ppt/slides/slide11.xml");
    assert!(xml.contains(
        r#"<a:p><a:r><a:rPr lang="zh-CN" altLang="en-US"/><a:t>新的一栏</a:t></a:r></a:p><a:p><a:pPr lvl="1"/>"#
    ), "{xml}");
    // 组合里的。
    let made = run(
        &samples::groups(),
        json!([set(2, "6/7/8", "步骤", "步骤三")]),
    )
    .unwrap();
    assert_eq!(plain(&made.bytes, 2, "6/7/8"), "步骤三");
}

#[test]
fn what_cannot_be_changed_says_why() {
    let report = samples::report();
    for (edit, kind, word) in [
        (set(13, "2", "", "x"), "bad_page", "一共 12 页"),
        (set(4, "9", "", "x"), "mismatch", "现在有：2、3"),
        (set(4, "二", "", "x"), "bad_args", "不是元素编号"),
        (set(4, "2", "别的", "x"), "mismatch", "现在是「潮滩过程」"),
        (set(4, "2", "", "x"), "mismatch", "expect 是空的"),
        (set(4, "2", "标题", "x"), "mismatch", "对不上"),
        (set(5, "3", "", "x"), "refused", "ppt_chart"),
        (set(7, "3", "", "x"), "refused", "ppt_object"),
        (set(9, "5", "", "x"), "refused", "连接线"),
        (set(8, "3", "", "x"), "bad_args", "写 cell"),
        (
            json!({"action": "set_text", "page": 8, "id": "3", "cell": "B1", "expect": "", "text": "x"}),
            "refused",
            "字在 A1",
        ),
        (
            json!({"action": "set_text", "page": 8, "id": "3", "cell": "D1", "expect": "", "text": "x"}),
            "mismatch",
            "A1 到 C4",
        ),
        (
            json!({"action": "set_text", "page": 4, "id": "2", "cell": "B1", "expect": "潮", "text": "x"}),
            "bad_args",
            "不是表格",
        ),
        (
            json!({"action": "set_text", "page": 4, "id": "3", "para": 9, "expect": "", "text": "x"}),
            "mismatch",
            "一共 1 段",
        ),
    ] {
        let (got, why) = fails(&report, json!([edit]));
        assert_eq!(got, kind, "{why}");
        assert!(why.contains(word), "{why}");
        assert!(why.starts_with("第 1 条："), "{why}");
    }
    let (_, why) = fails(&samples::groups(), json!([set(2, "6", "", "x")]));
    assert!(why.contains("组合"), "{why}");
    let (kind, why) = fails(&samples::alternate(), json!([set(1, "3", "p14", "x")]));
    assert_eq!(kind, "refused");
    assert!(why.contains("只保留、不改"), "{why}");
    let (kind, why) = fails(&samples::template(), json!([set(1, "2", "", "x")]));
    assert_eq!(kind, "not_editable_format");
    assert!(why.contains("potx"), "{why}");
}

#[test]
fn every_action_checks_its_fields() {
    let report = samples::report();
    for (edit, word) in [
        (
            json!({"action": "add_page", "layout": "空白", "page": 2}),
            "加页用 to 写放到第几页后面，不用 page",
        ),
        (json!({"action": "add_page"}), "缺 layout"),
        (
            json!({"action": "delete_page", "page": 2, "to": 1}),
            "不收 to",
        ),
        (json!({"action": "move_page", "page": 2}), "缺 to"),
        (
            json!({"action": "copy_page", "page": 2, "text": "x"}),
            "不收 text",
        ),
        (json!({"action": "set_layout", "page": 2}), "缺 layout"),
        (
            json!({"action": "set_text", "page": 2, "id": "2", "text": "x"}),
            "缺 expect：先 ppt_read 那一页",
        ),
        (json!({"action": "replace_text", "text": "x"}), "缺 expect"),
        (
            json!({"action": "replace_text", "expect": "", "text": "x"}),
            "不能空着",
        ),
        (
            json!({"action": "replace_text", "expect": "a\nb", "text": "x"}),
            "不能有换行",
        ),
        (
            json!({"action": "replace_text", "expect": "a", "text": "a"}),
            "没有要换的",
        ),
        (
            json!({"action": "replace_text", "expect": "a", "text": "b", "id": "2"}),
            "就要写 page",
        ),
        (
            json!({"action": "set_notes", "page": 2, "text": "x", "id": "2"}),
            "不收 id",
        ),
    ] {
        let (kind, why) = fails(&report, json!([edit]));
        assert_eq!(kind, "bad_args", "{why}");
        assert!(why.contains(word), "{why}");
    }
    assert_eq!(fails(&report, json!([])).0, "bad_args");
    let many: Vec<_> = (0..201).map(|_| set(1, "2", "", "x")).collect();
    assert_eq!(fails(&report, json!(many)).0, "bad_args");
}

#[test]
fn a_batch_passes_or_fails_together() {
    let report = samples::report();
    let e = run(
        &report,
        json!([
            set(4, "2", "潮滩", "好的一条"),
            set(4, "3", "不对", "x"),
            set(40, "3", "", "x"),
        ]),
    )
    .unwrap_err();
    assert_eq!((e.kind, e.reasons.len()), ("mismatch", 2));
    assert!(e.reasons[0].detail.starts_with("第 2 条："));
    // 同一处改两次：说出是哪两条。
    for edits in [
        json!([set(4, "2", "潮滩", "一"), set(4, "2", "潮滩", "二")]),
        json!([set(4, "2", "潮滩", "一"),
            {"action": "replace_text", "expect": "过程", "text": "机制", "page": 4}]),
        json!([{"action": "replace_text", "expect": "潮滩过", "text": "一"},
            {"action": "replace_text", "expect": "滩过程", "text": "二"}]),
        json!([{"action": "set_text", "page": 4, "id": "3", "para": 1, "expect": "沉", "text": "一"},
            {"action": "set_text", "page": 4, "id": "3", "para": 1, "expect": "沉", "text": "二"}]),
    ] {
        let (kind, why) = fails(&report, edits);
        assert_eq!(kind, "refused");
        assert!(
            why.contains("第 2 条：") && why.contains("第 1 条"),
            "{why}"
        );
    }
    // 不碰在一起的可以并在一批。
    let made = run(
        &report,
        json!([
            {"action": "set_text", "page": 3, "id": "3", "para": 1, "expect": "潮汐", "text": "潮汐说了算"},
            {"action": "set_text", "page": 3, "id": "3", "para": 2, "expect": "水动力", "text": "水流分选颗粒"},
            {"action": "replace_text", "expect": "潮滩", "text": "滩涂"},
        ]),
    )
    .unwrap();
    assert_eq!(plain(&made.bytes, 3, "3"), "潮汐说了算\n水流分选颗粒");
}

#[test]
fn odd_files_are_handled_or_refused() {
    let title = "ppt/slides/slide4.xml";
    let edits = || json!([set(4, "2", "潮滩", "潮滩过程与沉积")]);
    // 前缀不是 p: / a:，开头带 BOM。
    let mut parts = unpack(&samples::report());
    let xml = text(&parts, title)
        .replace("<p:", "<x:")
        .replace("</p:", "</x:")
        .replace("xmlns:p=", "xmlns:x=")
        .replace("<a:", "<y:")
        .replace("</a:", "</y:")
        .replace("xmlns:a=", "xmlns:y=");
    parts.insert(title.into(), format!("\u{feff}{xml}").into_bytes());
    let odd = pack(&parts);
    let made = run(&odd, edits()).unwrap();
    assert_eq!(plain(&made.bytes, 4, "2"), "潮滩过程与沉积");
    assert_eq!(changed(&odd, &made.bytes), [title]);
    let body = "沉积物缺氧\n**插一段**\n氧扩散受限，记录 O2";
    let made = run(&odd, json!([set(4, "3", "沉积", body)])).unwrap();
    assert!(text(&unpack(&made.bytes), title).contains("<y:p>"));
    // UTF-16 的不改，别的页照改。
    let mut parts = unpack(&samples::report());
    let xml = text(&parts, title).replace("UTF-8", "UTF-16");
    let wide = [0xff, 0xfe]
        .into_iter()
        .chain(xml.encode_utf16().flat_map(u16::to_le_bytes));
    parts.insert(title.into(), wide.collect());
    let wide = pack(&parts);
    let (kind, why) = fails(&wide, edits());
    assert_eq!(kind, "refused");
    assert!(why.contains("UTF-8"), "{why}");
    run(&wide, json!([set(3, "2", "为什么", "新标题")])).unwrap();
    // 编号重复，分不清是哪个。
    let mut parts = unpack(&samples::report());
    swap(
        &mut parts,
        title,
        r#"<p:cNvPr id="3""#,
        r#"<p:cNvPr id="2""#,
    );
    let (_, why) = fails(&pack(&parts), edits());
    assert!(why.contains("编号都是 2"), "{why}");
}

/// 原来就没人用的部件、原来就有的毛病都留着，不归我们管。
#[test]
fn step_animations_are_mentioned() {
    let mut parts = unpack(&samples::report());
    let part = "ppt/slides/slide3.xml";
    let slide = text(&parts, part);
    let doc = roxmltree::Document::parse(&slide).unwrap();
    let id = open(&samples::report()).deck().pages[2].elements[1]
        .id
        .to_string();
    assert!(doc.descendants().all(|n| n.tag_name().name() != "timing"));
    let steps = format!(
        r#"<p:timing><p:tnLst><p:par><p:cTn id="1"><p:childTnLst><p:set><p:cBhvr><p:cTn id="2"/><p:tgtEl><p:spTgt spid="{id}"><p:txEl><p:pRg st="0" end="0"/></p:txEl></p:spTgt></p:tgtEl></p:cBhvr><p:to><p:strVal val="visible"/></p:to></p:set></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing></p:sld>"#
    );
    swap(&mut parts, part, "</p:sld>", &steps);
    let bytes = pack(&parts);
    let said = |text: &str| {
        let made = run(&bytes, json!([set(3, &id, &plain(&bytes, 3, &id), text)])).unwrap();
        made.warnings.iter().any(|w| w.contains("逐段播放"))
    };
    let now = plain(&bytes, 3, &id);
    assert!(said("只剩一段"));
    assert!(!said(&now.replacen(char::is_alphabetic, "甲", 1)));
}

#[test]
fn leftovers_stay() {
    let mut parts = unpack(&samples::report());
    parts.insert("ppt/media/unused.bin".into(), vec![1, 2, 3]);
    swap(
        &mut parts,
        "[Content_Types].xml",
        "</Types>",
        r#"<Default Extension="bin" ContentType="application/octet-stream"/></Types>"#,
    );
    let file = pack(&parts);
    let before = verify::package(&file).unwrap();
    assert!(!before.is_empty());
    let made = run(&file, json!([set(4, "2", "潮滩", "新")])).unwrap();
    assert_eq!(changed(&file, &made.bytes), ["ppt/slides/slide4.xml"]);
    assert_eq!(verify::package(&made.bytes).unwrap(), before);
}

fn call(args: Value) -> Result<Output, ToolError> {
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    tools::call("ppt_edit", &args, &host.ctx(&cancel))
}

#[test]
fn the_tool_hands_back_a_file() {
    let dir = std::env::temp_dir().join(format!("engine-ppt-edit-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("汇报.pptx");
    std::fs::write(&path, samples::report()).unwrap();
    let args = json!({"file": path, "edits": [set(4, "2", "潮滩", "潮滩的过程")]});
    let out = call(args.clone()).unwrap();
    assert_eq!(out.attachments[0].filename, "汇报.pptx");
    assert!(
        out.text
            .contains("第 4 页 [2]：「潮滩过程」→「潮滩的过程」"),
        "{}",
        out.text
    );
    assert_eq!(out.data["items"][0]["status"], "ok");
    let mut preview = args.clone();
    preview["check_only"] = json!(true);
    preview["name"] = json!("第二版");
    let out = call(preview).unwrap();
    assert!(out.attachments.is_empty());
    assert_eq!(
        (&out.data["name"], &out.data["check_only"]),
        (&json!("第二版.pptx"), &json!(true))
    );
    let mut wrong = args;
    wrong["edits"][0]["expect"] = json!("别的");
    let e = call(wrong).unwrap_err();
    assert_eq!((e.kind.as_str(), e.retry), ("mismatch", true));
    assert!(e.hint.contains("ppt_read"));
    std::fs::remove_dir_all(dir).unwrap();
}

/// 真实文稿的副本：每个框抄回去一个字节不变，每个框末尾加一个字都过得了核对，再整稿换一个字。
/// `cargo test -p engine-ppt --features samples --test edit -- --ignored --nocapture real_files`
#[test]
#[ignore]
fn real_files() {
    fn visit(path: &std::path::Path, files: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(path).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                visit(&path, files);
            } else if path.extension().is_some_and(|s| s == "pptx") {
                files.push(path);
            }
        }
    }
    let mut files = Vec::new();
    visit(std::path::Path::new("../../local/ppt"), &mut files);
    let (mut tried, mut bad) = (0, 0);
    let mut reasons: BTreeMap<String, usize> = BTreeMap::new();
    for path in files {
        let bytes = std::fs::read(&path).unwrap();
        let Ok(doc) = Document::open(bytes.clone(), &Open::default()) else {
            continue;
        };
        let mut texts = Vec::new();
        for page in &doc.deck().pages {
            for e in page.walk().filter(|e| !e.alternate) {
                let spots: Vec<(Option<String>, _)> = match &e.kind {
                    Kind::Table(t) => vec![("A1".to_owned(), &t.rows[0].cells[0].text)]
                        .into_iter()
                        .map(|(cell, text)| (Some(cell), text))
                        .collect(),
                    _ => e.text.iter().map(|t| (None, t)).collect(),
                };
                for (cell, text) in spots {
                    let lines: Vec<_> = text
                        .paras
                        .iter()
                        .map(|p| {
                            let pad = if cell.is_some() { 0 } else { p.level as usize };
                            format!("{}{}", "  ".repeat(pad), p.plain().replace('\u{b}', "\n"))
                        })
                        .collect();
                    let text = lines.join("\n");
                    let start: String = text.trim().chars().take(20).collect();
                    let mut edit = set(page.number, &e.id.to_string(), &start, &text);
                    if let Some(cell) = cell {
                        edit["cell"] = json!(cell);
                    }
                    texts.push(edit);
                }
            }
        }
        for (step, edits) in [0, 1].into_iter().flat_map(|step| {
            let texts = &texts;
            texts.chunks(200).map(move |c| (step, c.to_vec()))
        }) {
            // 先一批试；不行的再一条一条，看是哪条、为什么。
            let edits: Vec<_> = edits
                .into_iter()
                .map(|mut e| {
                    if step == 1 {
                        e["text"] = json!(format!("{}改", e["text"].as_str().unwrap().trim_end()));
                    }
                    e
                })
                .collect();
            let batches: Vec<Vec<Value>> = match run(&bytes, json!(edits)) {
                Ok(_) => vec![edits],
                Err(_) => edits.into_iter().map(|e| vec![e]).collect(),
            };
            for batch in batches {
                tried += batch.len();
                match run(&bytes, json!(batch)) {
                    Ok(made) if step == 0 && !changed(&bytes, &made.bytes).is_empty() => {
                        bad += 1;
                        println!(
                            "{path:?} 抄回去变了：{:?} {}",
                            changed(&bytes, &made.bytes),
                            json!(batch)
                                .to_string()
                                .chars()
                                .take(300)
                                .collect::<String>()
                        );
                    }
                    Ok(_) => {}
                    Err(e) => {
                        let detail = e.to_string();
                        let why = detail.rsplit(['：', ']']).next().unwrap_or_default();
                        let why: String = why.chars().take(40).collect();
                        *reasons.entry(format!("{} {why}", e.kind)).or_default() += 1;
                        if e.kind == "verify_failed" || e.kind == "mismatch" {
                            bad += 1;
                            println!(
                                "{path:?} {detail} {}",
                                json!(batch)
                                    .to_string()
                                    .chars()
                                    .take(200)
                                    .collect::<String>()
                            );
                        }
                    }
                }
            }
        }
        for (old, new) in [("的", "之"), ("a", "éa")] {
            let edits = json!([{"action": "replace_text", "expect": old, "text": new}]);
            match run(&bytes, edits) {
                Ok(_) => tried += 1,
                Err(e) if e.kind == "verify_failed" => {
                    bad += 1;
                    println!("{path:?} {e}");
                }
                Err(e) => *reasons.entry(format!("replace {}", e.kind)).or_default() += 1,
            }
        }
    }
    println!("试了 {tried} 处，不对 {bad}；拒绝：{reasons:#?}");
    assert_eq!(bad, 0);
}

#[test]
fn p1_hidden_xml_text() {
    let mut parts = unpack(&samples::report());
    swap(
        &mut parts,
        "ppt/slides/slide4.xml",
        "潮滩过程</a:t>",
        "潮<!--内部底价50万--><?hidden text?>滩过程</a:t>",
    );
    let made = run(
        &pack(&parts),
        json!([{"action":"replace_text","expect":"潮","text":"新"}]),
    )
    .unwrap();
    assert_eq!(plain(&made.bytes, 4, "2"), "新滩过程");
}

#[test]
fn p1_repeated_insertions() {
    let made = run(
        &samples::report(),
        json!([set(4, "2", "潮滩", "潮滩过程\n乙\n乙")]),
    )
    .unwrap();
    assert_eq!(plain(&made.bytes, 4, "2"), "潮滩过程\n乙\n乙");
}

#[test]
fn p1_repeated_comment_words_follow_second_occurrence() {
    let mut parts = unpack(&samples::report());
    let slide = "ppt/slides/slide3.xml";
    let text = "潮汐决定潮汐暴露时间";
    swap(
        &mut parts,
        slide,
        "潮汐决定暴露时间</a:t>",
        &format!("{text}</a:t>"),
    );
    let comment = "ppt/comments/modernComment_3_0.xml";
    let xml = self::text(&parts, comment);
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let tx = doc.descendants().find(|n| n.has_tag_name("txMk")).unwrap();
    let context = format!("{text}\r水动力改变颗粒分布\r")
        .encode_utf16()
        .collect::<Vec<_>>();
    let hash = context
        .iter()
        .fold(0u32, |h, &c| h.wrapping_mul(33).wrapping_add(u32::from(c)));
    swap(
        &mut parts,
        comment,
        &xml[tx.range()],
        &format!(
            r#"<ac:txMk cp="4" len="2"><ac:context len="{}" hash="{hash}"/></ac:txMk>"#,
            context.len()
        ),
    );
    let source = pack(&parts);
    assert!(verify::package(&source).unwrap().is_empty());
    let made = run(
        &source,
        json!([{"action":"replace_text","expect":"决定","text":"共同决定"}]),
    )
    .unwrap();
    assert!(
        matches!(&open(&made.bytes).deck().pages[2].comments[1].anchor, Anchor::Text { start: 6, len: 2, quote, .. } if quote == "潮汐")
    );
}

#[test]
fn p1_notes_master_relationship_namespace() {
    let mut parts = unpack(&samples::groups());
    let ns = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let part = "ppt/presentation.xml";
    swap(
        &mut parts,
        part,
        &format!("xmlns:r=\"{ns}\""),
        &format!("xmlns=\"{ns}\""),
    );
    let xml = text(&parts, part).replace(" r:id=", &format!(" xmlns:r=\"{ns}\" r:id="));
    parts.insert(part.into(), xml.into_bytes());
    let made = run(
        &pack(&parts),
        json!([{"action":"set_notes","page":1,"text":"备注"}]),
    )
    .unwrap();
    let parts = unpack(&made.bytes);
    let xml = text(&parts, part);
    let doc = roxmltree::Document::parse(&xml).unwrap();
    assert!(
        doc.descendants()
            .find(|n| n.has_tag_name("notesMasterId"))
            .unwrap()
            .attribute((ns, "id"))
            .is_some()
    );
}

#[test]
fn p1_notes_without_slide_master() {
    let mut parts = unpack(&samples::groups());
    let part = "ppt/presentation.xml";
    let xml = text(&parts, part);
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let list = doc
        .descendants()
        .find(|n| n.has_tag_name("sldMasterIdLst"))
        .unwrap();
    swap(&mut parts, part, &xml[list.range()], "<p:sldMasterIdLst/>");
    let bytes = pack(&parts);
    assert!(open(&bytes).deck().masters.is_empty());
    assert!(
        run(
            &bytes,
            json!([{"action":"set_notes","page":1,"text":"备注"}])
        )
        .is_err()
    );
}

#[test]
fn p1_cell_anchor_without_text_mark() {
    let mut parts = unpack(&marked());
    let path = "ppt/comments/modernComment_8_0.xml";
    let xml = text(&parts, path);
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let tx = doc.descendants().find(|n| n.has_tag_name("txMk")).unwrap();
    swap(&mut parts, path, &xml[tx.range()], "");
    let valid = pack(&parts);
    assert!(verify::package(&valid).unwrap().is_empty());
    assert!(matches!(&open(&valid).deck().pages[7].comments[0].anchor,
        Anchor::Text { cell: Some(c), len: 0, .. } if c == "A3"));
    let made = run(&valid, json!([{"action":"set_text","page":8,"id":"3","cell":"A3","expect":"高","text":"最高潮位"}])).unwrap();
    assert_eq!(
        open(&made.bytes).deck().pages[7].comments[0].anchor,
        open(&valid).deck().pages[7].comments[0].anchor
    );
    // 第三行真的被删时，批注仍保留，和有选中文字的格子一样。
    let spec: engine_ppt::edit::ObjectEdits = serde_json::from_value(json!({"edits":[{"action":"set_data","page":8,"id":"3","expect":"沉积物记录","object":{"table":{"rows":[["采样位置","","浓度"],["潮位","有机碳","含氮量"]]}}}]})).unwrap();
    let made = engine_ppt::edit::change(
        &valid,
        &spec,
        &|_| Err("没有图".into()),
        Limits::default(),
        &Cancel::new(),
    )
    .unwrap();
    assert!(matches!(
        open(&made.bytes).deck().pages[7].comments[0].anchor,
        Anchor::Lost(_)
    ));
    assert!(made.warnings.iter().any(|w| w.contains("被删格子上的批注")));
    swap(&mut parts, path, "10002", "10009");
    let bytes = pack(&parts);
    assert!(
        verify::package(&bytes)
            .unwrap()
            .iter()
            .any(|p| p.kind == ProblemKind::CommentAnchor)
    );
    assert!(matches!(
        open(&bytes).deck().pages[7].comments[0].anchor,
        Anchor::Lost(_)
    ));
}

#[test]
fn p1_notes_and_comment_xml_text_nodes() {
    let mut parts = unpack(&samples::report());
    let slide = "ppt/slides/slide3.xml";
    swap(
        &mut parts,
        slide,
        "潮汐决定暴露时间</a:t>",
        "潮<!--内部字--><?hidden text?>汐决定暴露时间</a:t>",
    );
    let notes_part = "ppt/notesSlides/notesSlide1.xml";
    let before = notes(&pack(&parts), 1).unwrap();
    let first = before.chars().next().unwrap();
    swap(
        &mut parts,
        notes_part,
        &format!("<a:t>{first}"),
        &format!("<a:t>{first}<!--内部备注--><?hidden note?>"),
    );
    let comment = "ppt/comments/modernComment_3_0.xml";
    let old = open(&pack(&parts)).deck().pages[2].comments[1].text.clone();
    let xml = text(&parts, comment);
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let node = doc.descendants().rfind(|n| n.has_tag_name("t")).unwrap();
    let at = node.range().start + xml[node.range()].find('>').unwrap() + 1;
    let mut changed = xml.clone();
    changed.insert_str(at, "<!--内部批注--><?hidden comment?>");
    parts.insert(comment.into(), changed.into_bytes());
    let bytes = pack(&parts);
    assert_eq!(notes(&bytes, 1).unwrap(), before);
    assert_eq!(open(&bytes).deck().pages[2].comments[1].text, old);
    assert!(verify::package(&bytes).unwrap().is_empty());
    let made = run(
        &bytes,
        json!([
            {"action":"set_notes","page":1,"expect":before,"text":"新的备注"},
            set(3, "3", "潮汐", "最最潮汐决定暴露时间\n  水动力改变颗粒分布")
        ]),
    )
    .unwrap();
    assert_eq!(notes(&made.bytes, 1).unwrap(), "新的备注");
    assert_eq!(open(&made.bytes).deck().pages[2].comments[1].text, old);
    assert!(matches!(
        open(&made.bytes).deck().pages[2].comments[1].anchor,
        Anchor::Text { start: 2, .. }
    ));
    assert!(verify::package(&made.bytes).unwrap().is_empty());
}

#[test]
fn f2_delete_cell_with_explicit_zero_length_mark() {
    let mut parts = unpack(&marked());
    let path = "ppt/comments/modernComment_8_0.xml";
    let xml = text(&parts, path);
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let tx = doc.descendants().find(|n| n.has_tag_name("txMk")).unwrap();
    swap(
        &mut parts,
        path,
        &xml[tx.range()],
        r#"<ac:txMk cp="0" len="0"/>"#,
    );
    let file = pack(&parts);
    assert!(
        matches!(&open(&file).deck().pages[7].comments[0].anchor, Anchor::Text { cell: Some(c), len: 0, .. } if c == "A3")
    );
    let spec: engine_ppt::edit::ObjectEdits = serde_json::from_value(json!({"edits":[{"action":"set_data","page":8,"id":"3","expect":"沉积物记录","object":{"table":{"rows":[["采样位置","","浓度"],["潮位","有机碳","含氮量"]]}}}]})).unwrap();
    let made = engine_ppt::edit::change(
        &file,
        &spec,
        &|_| Err("没有图".into()),
        Limits::default(),
        &Cancel::new(),
    )
    .unwrap();
    assert!(matches!(
        open(&made.bytes).deck().pages[7].comments[0].anchor,
        Anchor::Lost(_)
    ));
    assert!(made.warnings.iter().any(|w| w.contains("被删格子上的批注")));
}

#[test]
fn strict_preserves_dialect() {
    let input = samples::strict();
    let made = run(
        &input,
        json!([set(1,"3","沉积物观测","新内容"),{"action":"copy_page","page":2,"to":2}]),
    )
    .unwrap();
    assert!(open(&made.bytes).deck().strict);
    assert_eq!(plain(&made.bytes, 1, "3"), "新内容");
    assert_eq!(plain(&made.bytes, 3, "3"), "沉积物观测");
    for (path, bytes) in unpack(&made.bytes) {
        if path.starts_with("ppt/") && (path.ends_with(".xml") || path.ends_with(".rels")) {
            assert!(
                !String::from_utf8(bytes)
                    .unwrap()
                    .contains("schemas.openxmlformats.org/officeDocument/2006/relationships"),
                "{path}"
            );
        }
    }
}

#[test]
fn macro_parts_and_signature() {
    let mut parts = unpack(&samples::report());
    swap(
        &mut parts,
        "[Content_Types].xml",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml",
        "application/vnd.ms-powerpoint.presentation.macroEnabled.main+xml",
    );
    swap(
        &mut parts,
        "[Content_Types].xml",
        "</Types>",
        r#"<Override PartName="/ppt/vbaProject.bin" ContentType="application/vnd.ms-office.vbaProject"/><Override PartName="/_xmlsignatures/origin.sigs" ContentType="application/vnd.openxmlformats-package.digital-signature-origin"/></Types>"#,
    );
    swap(
        &mut parts,
        "ppt/_rels/presentation.xml.rels",
        "</Relationships>",
        r#"<Relationship Id="vba" Target="vbaProject.bin" Type="http://schemas.microsoft.com/office/2006/relationships/vbaProject"/></Relationships>"#,
    );
    swap(
        &mut parts,
        "_rels/.rels",
        "</Relationships>",
        r#"<Relationship Id="sig" Target="_xmlsignatures/origin.sigs" Type="http://schemas.openxmlformats.org/package/2006/relationships/digital-signature/origin"/></Relationships>"#,
    );
    parts.insert("ppt/vbaProject.bin".into(), vec![12, 13]);
    parts.insert("_xmlsignatures/origin.sigs".into(), vec![]);
    swap(
        &mut parts,
        "ppt/slides/slide4.xml",
        "/><p:cNvSpPr",
        r#"><a:hlinkClick r:id="" action="ppaction://macro?name=Module1.Run"/></p:cNvPr><p:cNvSpPr"#,
    );
    swap(
        &mut parts,
        "[Content_Types].xml",
        "</Types>",
        r#"<Override PartName="/ppt/activeX/activeX1.xml" ContentType="application/vnd.ms-office.activeX+xml"/><Override PartName="/ppt/activeX/activeX1.bin" ContentType="application/vnd.ms-office.activeX"/></Types>"#,
    );
    swap(
        &mut parts,
        "ppt/slides/_rels/slide1.xml.rels",
        "</Relationships>",
        r#"<Relationship Id="control" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/control" Target="../activeX/activeX1.xml"/></Relationships>"#,
    );
    swap(
        &mut parts,
        "ppt/slides/slide1.xml",
        "</p:spTree>",
        r#"</p:spTree><p:controls><p:control name="Click" r:id="control"/></p:controls>"#,
    );
    parts.insert("ppt/activeX/activeX1.xml".into(),br#"<ax:ocx xmlns:ax="http://schemas.microsoft.com/office/2006/activeX" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:id="button"/>"#.to_vec());
    parts.insert("ppt/activeX/activeX1.bin".into(), vec![54, 6]);
    parts.insert("ppt/activeX/_rels/activeX1.xml.rels".into(),br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="button" Type="http://schemas.microsoft.com/office/2006/relationships/activeXControlBinary" Target="activeX1.bin"/></Relationships>"#.to_vec());
    swap(
        &mut parts,
        "[Content_Types].xml",
        "</Types>",
        r#"<Override PartName="/ppt/vbaProjectSignature.bin" ContentType="application/vnd.ms-office.vbaProjectSignature"/><Override PartName="/_xmlsignatures/sig1.xml" ContentType="application/vnd.openxmlformats-package.digital-signature-xmlsignature+xml"/></Types>"#,
    );
    parts.insert("ppt/vbaProjectSignature.bin".into(), vec![0, 1, 2, 3]);
    parts.insert("ppt/_rels/vbaProject.bin.rels".into(),br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="vbaSig" Type="http://schemas.microsoft.com/office/2006/relationships/vbaProjectSignature" Target="vbaProjectSignature.bin"/></Relationships>"#.to_vec());
    parts.insert("_xmlsignatures/sig1.xml".into(), b"<Signature/>".to_vec());
    parts.insert("_xmlsignatures/_rels/origin.sigs.rels".into(),br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="signature" Type="http://schemas.openxmlformats.org/package/2006/relationships/digital-signature/signature" Target="sig1.xml"/></Relationships>"#.to_vec());
    let made = run(&pack(&parts), json!([set(4, "2", "潮滩", "新标题")])).unwrap();
    let out = unpack(&made.bytes);
    assert_eq!(
        out["ppt/activeX/activeX1.bin"],
        parts["ppt/activeX/activeX1.bin"]
    );
    assert_eq!(
        out["ppt/activeX/activeX1.xml"],
        parts["ppt/activeX/activeX1.xml"]
    );
    assert_eq!(out["ppt/vbaProject.bin"], parts["ppt/vbaProject.bin"]);
    assert_eq!(
        out["ppt/vbaProjectSignature.bin"],
        parts["ppt/vbaProjectSignature.bin"]
    );
    assert!(!out.keys().any(|p| p.starts_with("_xmlsignatures/")));
    let controls = run(&pack(&parts), json!([{"action":"copy_page","page":1}])).unwrap();
    let copied = unpack(&controls.bytes);
    assert_eq!(
        copied["ppt/activeX/activeX1.bin"],
        parts["ppt/activeX/activeX1.bin"]
    );
    assert_eq!(
        copied["ppt/activeX/activeX2.bin"],
        parts["ppt/activeX/activeX1.bin"]
    );
    assert_eq!(copied["ppt/vbaProject.bin"], parts["ppt/vbaProject.bin"]);
    let dir = std::env::temp_dir().join(format!("engine-ppt-macro-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("test.pptm");
    std::fs::write(&path, &made.bytes).unwrap();
    let output =
        call(json!({"file":path,"name":"new.pptx","edits":[set(4,"2","新标题","校对")]})).unwrap();
    assert_eq!(output.attachments[0].filename, "new.pptm");
    assert_eq!(
        output.attachments[0].mime_type,
        "application/vnd.ms-powerpoint.presentation.macroEnabled.12"
    );
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(dir).unwrap();
    assert!(!out.contains_key("_xmlsignatures/origin.sigs"));
    assert!(made.warnings.join("").contains("签名"));
    assert_eq!(open(&made.bytes).format().label(), ".pptm");
    let out = engine_ppt::office::prepared(&made.bytes, &Cancel::new()).unwrap();
    assert!(!unpack(&out).contains_key("ppt/vbaProject.bin"));
    let clone = run(&pack(&parts), json!([{"action":"copy_page","page":4}])).unwrap();
    assert_eq!(
        unpack(&clone.bytes)["ppt/vbaProject.bin"],
        parts["ppt/vbaProject.bin"]
    );
    assert!(clone.warnings.iter().any(|v| v.contains("宏按钮")));
    let deleted = run(&pack(&parts), json!([{"action":"delete_page","page":4}])).unwrap();
    assert!(deleted.warnings.iter().any(|v| v.contains("宏按钮")));
    assert_eq!(
        unpack(&deleted.bytes)["ppt/vbaProject.bin"],
        parts["ppt/vbaProject.bin"]
    );
}

#[test]
#[ignore]
fn local_dialects() {
    let root = std::path::Path::new("../../local/ppt");
    let mut paths = vec![root.join("samples"), root.join("readback/orig")];
    let mut num = [0, 0];
    while let Some(path) = paths.pop() {
        if path.is_dir() {
            paths.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
            continue;
        }
        if !path.extension().is_some_and(|s| s == "pptx" || s == "pptm") {
            continue;
        }
        let input = std::fs::read(path).unwrap();
        let Ok(doc) = Document::open(input.clone(), &Open::default()) else {
            continue;
        };
        if !doc.deck().strict && doc.format() != engine_ppt::Format::Pptm {
            continue;
        }
        let made = run(
            &input,
            json!([{"action":"set_notes","page":1,"text":"包内核对"}]),
        )
        .unwrap();
        let after = open(&made.bytes);
        assert_eq!(doc.format(), after.format());
        assert_eq!(doc.deck().strict, after.deck().strict);
        assert_eq!(notes(&made.bytes, 1).as_deref(), Some("包内核对"));
        num[usize::from(doc.deck().strict)] += 1;
    }
    println!("宏文稿 {}，Strict {}", num[0], num[1]);
    assert!(num.iter().all(|n| *n > 0));
}
