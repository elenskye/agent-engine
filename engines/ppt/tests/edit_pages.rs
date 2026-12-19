#![cfg(feature = "samples")]
//! `ppt_edit` 的页动作：先后、节、放映、各部件怎么跟着走，换版式怎么接占位符，做不了的整批不改。

use engine_core::{
    Cancel,
    call::{AttachmentContent, LocalHost},
};
use engine_ppt::{
    Document, Limits, Open,
    edit::{EditSpec, Edited, Refused, edit},
    model::{Deck, Element, ElementId, Kind, Link, SlotKind},
    samples, tools, verify,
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
/// 改一份样本里的几处原文。
fn with(bytes: &[u8], swaps: &[(&str, &str, &str)]) -> Vec<u8> {
    let mut parts = unpack(bytes);
    for (part, from, to) in swaps {
        let s = text(&parts, part);
        assert!(s.contains(from), "{part} 里没有 {from}");
        parts.insert((*part).into(), s.replacen(from, to, 1).into_bytes());
    }
    pack(&parts)
}
fn open(bytes: &[u8]) -> Document {
    Document::open(bytes.to_vec(), &Open::default()).unwrap()
}
fn run(bytes: &[u8], edits: Value) -> Result<Edited, Refused> {
    let spec: EditSpec = serde_json::from_value(json!({ "edits": edits })).unwrap();
    edit(bytes, &spec, Limits::default(), &Cancel::new())
}
/// 改成了，独立核对也没有毛病。
fn good(bytes: &[u8], edits: Value) -> Edited {
    let made = run(bytes, edits).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(verify::package(&made.bytes).unwrap(), []);
    made
}
fn fails(bytes: &[u8], edits: Value) -> (&'static str, String) {
    let e = run(bytes, edits).unwrap_err();
    (e.kind, e.to_string())
}
fn changed(before: &[u8], after: &[u8]) -> Vec<String> {
    let (a, b) = (unpack(before), unpack(after));
    let names: BTreeSet<_> = a.keys().chain(b.keys()).collect();
    let moved = names.into_iter().filter(|n| a.get(*n) != b.get(*n));
    moved.cloned().collect()
}
/// 各页的身份号，样本里第 n 页是 255 + n；换算回原来的页码，新的是 0。
fn order(deck: &Deck, old: usize) -> Vec<usize> {
    let number = |id: u32| id as usize - 255;
    let pages = deck.pages.iter().map(|p| number(p.slide_id));
    pages.map(|n| if n > old { 0 } else { n }).collect()
}
fn sections(deck: &Deck) -> Vec<Vec<usize>> {
    deck.sections.iter().map(|s| s.pages.clone()).collect()
}
fn says(made: &Edited) -> Vec<&str> {
    made.items.iter().map(|i| i.says.as_str()).collect()
}
fn at<'d>(deck: &'d Deck, page: usize, id: &str) -> &'d Element {
    let id: ElementId = id.parse().unwrap();
    let found = deck.pages[page - 1].find(&id);
    found.unwrap_or_else(|| panic!("第 {page} 页没有 [{id}]"))
}
fn plain(e: &Element) -> String {
    e.text.as_ref().unwrap().plain()
}
fn layout_of(deck: &Deck, page: usize) -> &str {
    &deck.page_layout(&deck.pages[page - 1]).unwrap().name
}
/// 盒子：左、上、宽、高。
fn frame(e: &Element) -> [i64; 4] {
    let f = e.frame.as_ref().unwrap().value;
    [f.x, f.y, f.width, f.height]
}

/// 每一套母版的每个版式。
fn layouts(deck: &Deck) -> Vec<String> {
    let names = deck.masters.iter().flat_map(|m| {
        let all = 1..=m.layouts.len();
        all.map(move |n| format!("{}/L{n}", m.reference))
    });
    names.collect()
}

const PRES: &str = "ppt/presentation.xml";

#[test]
fn hiding_changes_one_attribute() {
    let shows = samples::shows();
    let made = good(&shows, json!([{"action": "hide_page", "page": 2}]));
    let slide = "ppt/slides/slide2.xml";
    assert_eq!(changed(&shows, &made.bytes), [slide]);
    assert!(open(&made.bytes).deck().pages[1].hidden);
    assert_eq!(says(&made), ["隐藏第 2 页「目录」"]);
    // 再显示，回到原来的字节。
    let back = good(&made.bytes, json!([{"action": "show_page", "page": 2}]));
    assert_eq!(
        text(&unpack(&back.bytes), slide),
        text(&unpack(&shows), slide)
    );
    let same = good(&shows, json!([{"action": "show_page", "page": 2}]));
    assert_eq!(changed(&shows, &same.bytes), [""; 0]);
    assert_eq!(says(&same), ["第 2 页本来就是显示的，没有变"]);
}

#[test]
fn moving_rewrites_only_the_lists() {
    let shows = samples::shows();
    let made = good(&shows, json!([{"action": "move_page", "page": 8, "to": 1}]));
    assert_eq!(changed(&shows, &made.bytes), [PRES]);
    let doc = open(&made.bytes);
    assert_eq!(order(doc.deck(), 8), [1, 8, 2, 3, 4, 5, 6, 7]);
    // 跟着第 1 页进了第一个节；放映按页指，跟着走；链接也是。
    assert_eq!(sections(doc.deck()), [vec![1, 2, 3, 4, 5, 6], vec![7, 8]]);
    assert_eq!(doc.deck().shows[0].pages, [5, 8]);
    let links: Vec<_> = at(doc.deck(), 3, "3")
        .text
        .as_ref()
        .unwrap()
        .paras
        .iter()
        .flat_map(|p| &p.spans)
        .filter_map(|s| s.link.clone())
        .collect();
    assert_eq!(links, [Link::Page(4), Link::Page(7)]);
    let item = &made.items[0];
    assert_eq!(
        (item.page, item.before.as_str(), item.after.as_str()),
        (8, "第 8 页", "第 2 页")
    );
    assert_eq!(says(&made), ["第 8 页 → 第 2 页"]);
    assert!(made.renumbered && made.checks.is_empty());

    // 放回去，连字节都一样。
    let back = good(
        &made.bytes,
        json!([{"action": "move_page", "page": 2, "to": 8}]),
    );
    assert_eq!(
        text(&unpack(&back.bytes), PRES),
        text(&unpack(&shows), PRES)
    );
    // 原地不动。
    let same = good(&shows, json!([{"action": "move_page", "page": 3, "to": 2}]));
    assert_eq!(changed(&shows, &same.bytes), [""; 0]);
    assert_eq!(says(&same), ["第 3 页还是第 3 页"]);
    // 最前面进第一个节。
    let first = good(&shows, json!([{"action": "move_page", "page": 6, "to": 0}]));
    let doc = open(&first.bytes);
    assert_eq!(order(doc.deck(), 8), [6, 1, 2, 3, 4, 5, 7, 8]);
    assert_eq!(sections(doc.deck())[0], [1, 2, 3, 4, 5, 6]);
}

/// 页码都是改之前的；放在同一页后面的照写的先后排，放在挪走的页后面的跟着那一页。
#[test]
fn places_follow_the_old_numbers() {
    let shows = samples::shows();
    for (edits, want) in [
        (vec![(5, 1), (6, 1), (7, 1)], vec![1, 5, 6, 7, 2, 3, 4, 8]),
        (vec![(5, 0), (6, 0)], vec![5, 6, 1, 2, 3, 4, 7, 8]),
        (vec![(2, 8), (3, 2)], vec![1, 4, 5, 6, 7, 8, 2, 3]),
        (vec![(3, 2), (2, 8)], vec![1, 3, 4, 5, 6, 7, 8, 2]),
        (vec![(5, 1), (3, 5), (7, 1)], vec![1, 5, 3, 7, 2, 4, 6, 8]),
        (
            vec![(5, 1), (3, 5), (6, 1), (4, 1)],
            vec![1, 5, 3, 6, 4, 2, 7, 8],
        ),
        (vec![(3, 5), (5, 3)], vec![1, 2, 4, 3, 5, 6, 7, 8]),
    ] {
        let edits = edits.iter();
        let edits: Vec<_> = edits
            .map(|(page, to)| json!({"action": "move_page", "page": page, "to": to}))
            .collect();
        let made = good(&shows, json!(edits));
        assert_eq!(order(open(&made.bytes).deck(), 8), want, "{}", json!(edits));
    }
}

#[test]
fn adding_fills_the_layout() {
    let shows = samples::shows();
    let edits = json!([
        {"action": "add_page", "layout": "标题和内容", "to": 5,
         "fill": [{"slot": "标题", "text": "取样"}, {"slot": "内容", "text": "砂\n  细砂"}]},
        {"action": "add_page", "layout": "空白"},
    ]);
    let made = good(&shows, edits.clone());
    let doc = open(&made.bytes);
    let deck = doc.deck();
    assert_eq!(order(deck, 8), [1, 2, 3, 4, 5, 0, 6, 7, 8, 0]);
    assert_eq!((deck.pages[5].slide_id, deck.pages[9].slide_id), (264, 265));
    // 放在第 5 页后面，进它的节。
    assert_eq!(sections(deck), [vec![1, 2, 3, 4, 5, 6], vec![7, 8, 9, 10]]);
    assert_eq!(
        (layout_of(deck, 6), layout_of(deck, 10)),
        ("标题和内容", "空白")
    );
    assert_eq!(deck.pages[5].title().as_deref(), Some("取样"));
    assert!(
        deck.pages[5]
            .elements
            .iter()
            .all(|e| e.creation_id.is_some())
    );
    let items: Vec<_> = made
        .items
        .iter()
        .map(|i| (i.index, i.page, i.id.as_deref(), i.after.as_str()))
        .collect();
    assert_eq!(items[0], (0, 6, None, "版式「标题和内容」"));
    assert_eq!(items[1], (0, 6, Some("2"), "取样"));
    assert_eq!(items[3], (1, 10, None, "版式「空白」"));
    assert_eq!(says(&made)[3], "加了第 10 页，版式「空白」");
    assert_eq!(run(&shows, edits).unwrap().bytes, made.bytes);

    // 没动的部件一个字节不变。
    let touched = changed(&shows, &made.bytes);
    let allowed = [
        "[Content_Types].xml",
        PRES,
        "ppt/_rels/presentation.xml.rels",
    ];
    let more = touched.iter().filter(|n| !allowed.contains(&n.as_str()));
    assert!(
        more.clone()
            .all(|n| n.contains("slide9.") || n.contains("slide10.")),
        "{touched:?}"
    );
    assert_eq!(more.count(), 4);
}

#[test]
fn every_layout_takes_a_page() {
    for (name, bytes) in samples::all() {
        let doc = open(&bytes);
        let deck = doc.deck();
        if !name.ends_with(".pptx") || deck.strict || deck.masters.is_empty() {
            continue;
        }
        let edits: Vec<_> = layouts(deck)
            .iter()
            .map(|key| json!({"action": "add_page", "layout": key, "to": 0}))
            .collect();
        let made = good(&bytes, json!(edits));
        assert_eq!(made.pages_total, deck.pages.len() + edits.len(), "{name}");
    }
}

/// 页码跟 `ppt_create` 一样的规矩：别的页有，新页也有，数字是它改完以后的。
#[test]
fn an_added_page_is_numbered_like_the_rest() {
    let report = samples::report();
    let made = good(
        &report,
        json!([{"action": "add_page", "layout": "空白", "to": 2}]),
    );
    let doc = open(&made.bytes);
    let page = &doc.deck().pages[2];
    let number = page
        .elements
        .iter()
        .find(|e| e.slot.as_ref().is_some_and(|s| s.kind == SlotKind::Number));
    assert_eq!(number.map(plain).as_deref(), Some("3"));
}

#[test]
fn deleting_takes_everything_of_the_page() {
    let shows = samples::shows();
    let made = good(&shows, json!([{"action": "delete_page", "page": 4}]));
    let (old, new) = (unpack(&shows), unpack(&made.bytes));
    let gone: Vec<_> = old.keys().filter(|n| !new.contains_key(*n)).collect();
    assert!(
        gone.iter().any(|n| n.ends_with("slides/slide4.xml")),
        "{gone:?}"
    );
    for word in ["slide4.xml.rels", "charts/", ".xlsx"] {
        assert!(gone.iter().any(|n| n.contains(word)), "{word} {gone:?}");
    }
    assert!(new.contains_key("ppt/media/tidal.png"));
    let doc = open(&made.bytes);
    assert_eq!(order(doc.deck(), 8), [1, 2, 3, 5, 6, 7, 8]);
    assert_eq!(sections(doc.deck()), [vec![1, 2, 3, 4], vec![5, 6, 7]]);
    assert_eq!(doc.deck().shows[0].pages, [6]);
    assert_eq!(made.pages_total, 7);
    assert_eq!(says(&made), ["删掉第 4 页「潮位与盐度」"]);
    assert_eq!(made.warnings, [""; 0]);

    // 批注、备注跟着走。
    let report = samples::report();
    let made = good(&report, json!([{"action": "delete_page", "page": 3}]));
    let (old, new) = (unpack(&report), unpack(&made.bytes));
    let gone: Vec<_> = old.keys().filter(|n| !new.contains_key(*n)).collect();
    for word in ["comments/", "notesSlides/"] {
        assert!(gone.iter().any(|n| n.contains(word)), "{word} {gone:?}");
    }

    // 节空了照留，放映空了去掉、说一声。
    let edits = [4, 7].map(|page| json!({"action": "delete_page", "page": page}));
    let made = good(&shows, json!(edits));
    assert!(
        made.warnings[0].contains("自定义放映「短版」里的页都删掉了"),
        "{:?}",
        made.warnings
    );
    assert!(!text(&unpack(&made.bytes), PRES).contains("custShow"));
    let edits = [6, 7, 8, 2].map(|page| json!({"action": "delete_page", "page": page}));
    let made = good(&shows, json!(edits));
    let doc = open(&made.bytes);
    assert_eq!(sections(doc.deck()), [vec![1, 2, 3, 4], vec![]]);
}

#[test]
fn a_linked_page_stays() {
    let shows = samples::shows();
    let (kind, why) = fails(&shows, json!([{"action": "delete_page", "page": 3}]));
    assert_eq!(kind, "refused");
    assert!(
        why.contains("第 1 条：第 3 页不能删：第 2 页 [3]有跳到它的链接"),
        "{why}"
    );
    // 两处一次说全。
    let edits = [3, 6].map(|page| json!({"action": "delete_page", "page": page}));
    let (_, why) = fails(&shows, json!(edits));
    assert!(
        why.contains("第 3 页不能删") && why.contains("第 6 页不能删"),
        "{why}"
    );
    // 指着它的页也在这一批里删掉的不算；自己指自己的也不算。
    let edits = [2, 3, 6, 7].map(|page| json!({"action": "delete_page", "page": page}));
    assert_eq!(good(&shows, json!(edits)).pages_total, 4);
    // 复制出来的页也指着它。
    let edits = json!([
        {"action": "copy_page", "page": 2},
        {"action": "delete_page", "page": 2}, {"action": "delete_page", "page": 3},
    ]);
    let edits_to = json!([
        {"action": "copy_page", "page": 2, "to": 1},
        {"action": "delete_page", "page": 2}, {"action": "delete_page", "page": 6},
        {"action": "delete_page", "page": 3},
    ]);
    assert!(fails(&shows, edits).1.contains("请在 to 里写留下的页"));
    let (_, why) = fails(&shows, edits_to);
    assert!(why.contains("第 1 条复制出来的页"), "{why}");

    // 版式上的链接。
    let rel = r#"<Relationship Id="jump" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="../slides/slide5.xml"/></Relationships>"#;
    let linked = with(
        &shows,
        &[(
            "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
            "</Relationships>",
            rel,
        )],
    );
    let (_, why) = fails(&linked, json!([{"action": "delete_page", "page": 5}]));
    assert!(
        why.contains("版式「") && why.contains("有跳到它的链接"),
        "{why}"
    );
}

#[test]
fn a_played_show_keeps_its_pages() {
    let jump = r#"r:id="profile" action="ppaction://hlinksldjump""#;
    let play = r#"r:id="" action="ppaction://customshow?id=0&amp;return=true""#;
    let shows = with(&samples::shows(), &[("ppt/slides/slide2.xml", jump, play)]);
    let edits = [4, 7].map(|page| json!({"action": "delete_page", "page": page}));
    let (kind, why) = fails(&shows, json!(edits));
    assert_eq!(kind, "refused");
    assert!(
        why.contains("「短版」就空了，可第 2 页 [3]有播放它的链接"),
        "{why}"
    );
    good(&shows, json!([{"action": "delete_page", "page": 4}]));
}

#[test]
fn unknown_references_stop_a_delete() {
    let shows = samples::shows();
    let ext = r#"<p:ext uri="{00000000-0000-4000-8000-000000000001}"><x:mine xmlns:x="urn:x" sldId="259"/></p:ext></p:extLst>"#;
    let odd = with(&shows, &[(PRES, "</p:extLst>", ext)]);
    let (kind, why) = fails(&odd, json!([{"action": "delete_page", "page": 4}]));
    assert_eq!(kind, "refused");
    assert!(
        why.contains("扩展内容（mine）里还有一处指着第 4 页"),
        "{why}"
    );
    good(&odd, json!([{"action": "delete_page", "page": 5}]));
    let zoom = r#"<p:extLst><p:ext uri="{1}"><x:zoom xmlns:x="urn:x" sldId="259"/></p:ext>"#;
    let odd = with(&shows, &[("ppt/slides/slide1.xml", "<p:extLst>", zoom)]);
    let (_, why) = fails(&odd, json!([{"action": "delete_page", "page": 4}]));
    assert!(why.contains("第 1 页里有缩放到它的链接"), "{why}");
}

/// 放映设置里「从第几页到第几页」和选的放映，跟着页走。
#[test]
fn show_settings_follow() {
    let set = |what: &str| {
        let shows = samples::shows();
        let mut parts = unpack(&shows);
        let name = "ppt/presProps.xml";
        let s = text(&parts, name);
        let at = s.find("<p:presentationPr").unwrap();
        let end = at + s[at..].find('>').unwrap();
        let tag = s[at..end].trim_end_matches('/');
        let new = format!(
            "{}{tag}><p:showPr>{what}</p:showPr></p:presentationPr>",
            &s[..at]
        );
        parts.insert(name.into(), new.into_bytes());
        pack(&parts)
    };
    let del = |pages: &[usize]| {
        let edits = pages
            .iter()
            .map(|p| json!({"action": "delete_page", "page": p}));
        json!(edits.collect::<Vec<_>>())
    };
    let range = |made: &Edited| {
        let s = text(&unpack(&made.bytes), "ppt/presProps.xml");
        s.split_once("<p:showPr>")
            .unwrap()
            .1
            .split_once("</p:showPr>")
            .unwrap()
            .0
            .to_owned()
    };
    let bytes = set(r#"<p:sldRg st="4" end="5"/>"#);
    let made = good(&bytes, del(&[1]));
    assert_eq!(range(&made), r#"<p:sldRg st="3" end="4"/>"#);
    assert_eq!(made.warnings, [""; 0]);
    let made = good(&bytes, del(&[4]));
    assert_eq!(range(&made), r#"<p:sldRg st="4" end="4"/>"#);
    let made = good(&bytes, del(&[4, 5]));
    assert_eq!(range(&made), "<p:sldAll/>");
    assert!(
        made.warnings[0].contains("只放第 4 到第 5 页"),
        "{:?}",
        made.warnings
    );
    let made = good(&bytes, json!([{"action": "move_page", "page": 4, "to": 8}]));
    assert_eq!(range(&made), r#"<p:sldRg st="4" end="8"/>"#);
    assert!(made.warnings[0].contains("不连着了"), "{:?}", made.warnings);
    for what in [
        json!({"action":"copy_page","page":1,"to":4}),
        json!({"action":"add_page","layout":"空白","to":4}),
    ] {
        let made = good(&bytes, json!([what]));
        assert_eq!(range(&made), r#"<p:sldRg st="4" end="6"/>"#);
        assert!(
            made.warnings.iter().any(|w| w.contains("第 5 页")),
            "{:?}",
            made.warnings
        );
    }
    // 只换字的不碰它。
    let made = good(&bytes, json!([{"action": "hide_page", "page": 1}]));
    assert_eq!(changed(&bytes, &made.bytes), ["ppt/slides/slide1.xml"]);

    let bytes = set(r#"<p:custShow id="0"/>"#);
    let made = good(&bytes, del(&[4, 7]));
    assert_eq!(range(&made), "<p:sldAll/>");
    assert!(
        made.warnings.iter().any(|w| w.contains("改成放映全部")),
        "{:?}",
        made.warnings
    );
}

#[test]
fn a_copy_has_its_own_parts() {
    let shows = samples::shows();
    let made = good(&shows, json!([{"action": "copy_page", "page": 4}]));
    let doc = open(&made.bytes);
    let deck = doc.deck();
    assert_eq!(order(deck, 8), [1, 2, 3, 4, 0, 5, 6, 7, 8]);
    assert_eq!(sections(deck)[0], [1, 2, 3, 4, 5, 6]);
    // 放映里没有它。
    assert_eq!(deck.shows[0].pages, [4, 8]);
    assert_eq!(
        says(&made),
        ["复制第 4 页「潮位与盐度」，新的是第 5 页（照改之前的样子）"]
    );
    let (old, new) = (unpack(&shows), unpack(&made.bytes));
    let fresh: Vec<_> = new.keys().filter(|n| !old.contains_key(*n)).collect();
    for word in ["slides/slide9.xml", "charts/", ".xlsx"] {
        assert!(fresh.iter().any(|n| n.contains(word)), "{word} {fresh:?}");
    }
    let chart = |page: usize| {
        let e = deck.pages[page - 1].walk().find_map(|e| match &e.kind {
            Kind::Chart(c) => Some(c.clone()),
            _ => None,
        });
        e.unwrap()
    };
    let parts = [chart(4), chart(5)].map(|c| c.part);
    assert_ne!(parts[0], parts[1]);
    // 改副本的图表，原页的部件不动：各有各的工作簿。
    let rels = parts.map(|p| {
        let p = p.unwrap();
        let (dir, name) = p.rsplit_once('/').unwrap();
        text(&new, &format!("{dir}/_rels/{name}.rels"))
    });
    assert_ne!(rels[0], rels[1]);
    let books: Vec<_> = new.keys().filter(|n| n.ends_with(".xlsx")).collect();
    assert_eq!((books.len(), new[books[0]] == new[books[1]]), (2, true));
    // 身份号都换了，编号、名字照旧。
    let (a, b) = (&deck.pages[3], &deck.pages[4]);
    assert_ne!(a.creation_id, b.creation_id);
    for (x, y) in a.walk().zip(b.walk()) {
        assert_eq!((&x.id, &x.name), (&y.id, &y.name));
        assert!(x.creation_id.is_some() && x.creation_id != y.creation_id);
    }
    assert_eq!(
        run(&shows, json!([{"action": "copy_page", "page": 4}]))
            .unwrap()
            .bytes,
        made.bytes
    );
}

#[test]
fn a_copy_shares_pictures_and_points_at_itself() {
    let shows = samples::shows();
    let edits = json!([
        {"action": "copy_page", "page": 3, "to": 0},
        {"action": "copy_page", "page": 7, "to": 8},
    ]);
    let made = good(&shows, edits);
    let new = unpack(&made.bytes);
    assert_eq!(
        new.keys().filter(|n| n.starts_with("ppt/media/")).count(),
        1
    );
    let doc = open(&made.bytes);
    let deck = doc.deck();
    assert_eq!(order(deck, 8), [0, 1, 2, 3, 4, 5, 6, 7, 8, 0]);
    let self_link = |page| {
        let body = at(deck, page, "6").text.as_ref().unwrap();
        body.paras[0].spans[0].link.clone()
    };
    assert_eq!(
        (self_link(8), self_link(10)),
        (Some(Link::Page(8)), Some(Link::Page(10)))
    );
}

#[test]
fn a_copy_takes_notes_but_not_comments() {
    let report = samples::report();
    let old = open(&report);
    let made = good(&report, json!([{"action": "copy_page", "page": 3}]));
    let doc = open(&made.bytes);
    let (a, b) = (&doc.deck().pages[2], &doc.deck().pages[3]);
    let words = |p: &engine_ppt::model::Page| p.notes.as_ref().unwrap().text.plain();
    assert_eq!(words(a), words(b));
    assert_ne!(
        a.notes.as_ref().unwrap().part,
        b.notes.as_ref().unwrap().part
    );
    let count = old.deck().pages[2].comments.len();
    assert!(count > 0);
    assert_eq!((a.comments.len(), b.comments.len()), (count, 0));
    let want = format!("第 3 页的 {count} 条批注没有带到复制出来的第 4 页。");
    assert!(made.warnings.contains(&want), "{:?}", made.warnings);
    let part = text(&unpack(&made.bytes), b.part.trim_start_matches('/'));
    assert!(!part.contains("commentRel"), "{part}");
    // 旧式批注也不带。
    let legacy = samples::legacy_comments();
    let page = open(&legacy)
        .deck()
        .pages
        .iter()
        .position(|p| !p.comments.is_empty())
        .unwrap()
        + 1;
    let made = good(&legacy, json!([{"action": "copy_page", "page": page}]));
    assert!(open(&made.bytes).deck().pages[page].comments.is_empty());
}

/// 每份样本的每一页都复制一遍、一起复制一遍。
#[test]
fn every_page_can_be_copied() {
    for (name, bytes) in samples::all() {
        let doc = open(&bytes);
        let count = doc.deck().pages.len();
        if !name.ends_with(".pptx") || doc.deck().strict || count == 0 {
            continue;
        }
        let edits: Vec<_> = (1..=count.min(15))
            .map(|page| json!({"action": "copy_page", "page": page}))
            .collect();
        let made = run(&bytes, json!(edits)).unwrap_or_else(|e| panic!("{name}：{e}"));
        assert_eq!(made.pages_total, count + edits.len());
        // SmartArt、嵌入的内容各有一份：删掉原来那些页，副本照样好。
        if count <= 15 {
            let copies: Vec<_> = (0..count)
                .map(|i| json!({"action": "delete_page", "page": 2 * i + 1}))
                .collect();
            match run(&made.bytes, json!(copies)) {
                Ok(left) => assert_eq!(left.pages_total, count, "{name}"),
                // 副本里跳到别的页的链接还指着原来那些页。
                Err(e) => assert!(e.to_string().contains("有跳到它的链接"), "{name}：{e}"),
            }
        }
    }
}

#[test]
fn an_unknown_part_stops_a_copy() {
    let rel = r#"<Relationship Id="odd" Type="urn:example/strange" Target="strange.xml"/></Relationships>"#;
    let mut parts = unpack(&samples::shows());
    let rels = "ppt/slides/_rels/slide4.xml.rels";
    let s = text(&parts, rels).replace("</Relationships>", rel);
    parts.insert(rels.into(), s.into_bytes());
    parts.insert("ppt/slides/strange.xml".into(), b"<x/>".to_vec());
    let types = "[Content_Types].xml";
    let s = text(&parts, types).replace(
        "</Types>",
        r#"<Override PartName="/ppt/slides/strange.xml" ContentType="application/xml"/></Types>"#,
    );
    parts.insert(types.into(), s.into_bytes());
    let (kind, why) = fails(&pack(&parts), json!([{"action": "copy_page", "page": 4}]));
    assert_eq!(kind, "refused");
    assert!(
        why.contains("第 4 页复制不了") && why.contains("strange"),
        "{why}"
    );
}

#[test]
fn a_layout_change_rewires_placeholders() {
    let shows = samples::shows();
    // 两栏 → 标题和内容：第一栏接上，第二栏没有能接的，留在原处、盖在最上面。
    let made = good(
        &shows,
        json!([{"action": "set_layout", "page": 5, "layout": "标题和内容"}]),
    );
    let touched = changed(&shows, &made.bytes);
    assert_eq!(
        touched,
        ["ppt/slides/_rels/slide5.xml.rels", "ppt/slides/slide5.xml"]
    );
    let (old, doc) = (open(&shows), open(&made.bytes));
    let (was, deck) = (old.deck(), doc.deck());
    assert_eq!(
        (layout_of(was, 5), layout_of(deck, 5)),
        ("两栏", "标题和内容")
    );
    let target = deck.page_layout(&deck.pages[4]).unwrap();
    let content = target
        .elements
        .iter()
        .find(|e| e.slot.as_ref().unwrap().idx == 1)
        .unwrap();
    assert_eq!(frame(at(deck, 5, "3")), frame(content));
    assert_eq!(frame(at(deck, 5, "4")), frame(at(was, 5, "4")));
    let loose = at(deck, 5, "4").slot.as_ref().unwrap();
    assert_eq!((loose.idx, loose.layout_name.as_deref()), (u32::MAX, None));
    assert_eq!(plain(at(deck, 5, "4")), "泥质");
    let ids: Vec<_> = deck.pages[4]
        .elements
        .iter()
        .map(|e| e.id.to_string())
        .collect();
    assert_eq!(ids, ["2", "3", "4"]);
    assert_eq!(
        says(&made),
        ["第 5 页换成版式「标题和内容」（原来是版式「两栏」）"]
    );
    assert!(
        made.warnings[0].contains("[4]「泥质」在新版式里没有能接的占位符"),
        "{:?}",
        made.warnings
    );

    // 换回去：留着的那一栏又接得上。
    let back = good(
        &made.bytes,
        json!([{"action": "set_layout", "page": 5, "layout": "两栏"}]),
    );
    let doc = open(&back.bytes);
    assert_eq!(frame(at(doc.deck(), 5, "3")), frame(at(was, 5, "3")));
    let slot = at(doc.deck(), 5, "4").slot.as_ref().unwrap();
    assert_eq!((slot.idx, slot.layout_name.is_some()), (2, true));
    assert_eq!(back.warnings, [""; 0]);

    // 手调过位置的留着、说一声。
    let placed = r#"<p:spPr><a:xfrm><a:off x="900000" y="2000000"/><a:ext cx="3000000" cy="2000000"/></a:xfrm></p:spPr>"#;
    let slide = text(&unpack(&shows), "ppt/slides/slide5.xml");
    let at_body = slide.find("idx=\"1\"").unwrap();
    let (head, tail) = slide.split_at(at_body);
    let moved = head.to_owned() + &tail.replacen("<p:spPr></p:spPr>", placed, 1);
    let moved = with(&shows, &[("ppt/slides/slide5.xml", &slide, &moved)]);
    let edits = json!([{"action": "set_layout", "page": 5, "layout": "标题和内容"}]);
    let made = good(&moved, edits);
    let doc = open(&made.bytes);
    assert_eq!(
        frame(at(doc.deck(), 5, "3")),
        [900_000, 2_000_000, 3_000_000, 2_000_000]
    );
    let said = made.warnings.join("\n");
    assert!(
        said.contains("[3]「砂质」位置是以前手调的，没跟新版式走"),
        "{said}"
    );
}

#[test]
fn a_layout_change_goes_with_other_edits() {
    let shows = samples::shows();
    let edits = json!([
        {"action": "set_text", "page": 5, "id": "4", "expect": "泥质", "text": "粉砂"},
        {"action": "set_layout", "page": 5, "layout": "标题和内容"},
        {"action": "set_text", "page": 5, "id": "2", "expect": "两种", "text": "底质"},
        {"action": "hide_page", "page": 5},
        {"action": "move_page", "page": 5, "to": 0},
        {"action": "copy_page", "page": 5, "to": 8},
        {"action": "replace_text", "expect": "砂质", "text": "细砂"},
    ]);
    let made = good(&shows, edits);
    let doc = open(&made.bytes);
    let deck = doc.deck();
    let words = |page| ["2", "3", "4"].map(|id| plain(at(deck, page, id)));
    assert_eq!(words(1), ["底质", "细砂", "粉砂"]);
    assert_eq!(
        (deck.pages[0].hidden, layout_of(deck, 1)),
        (true, "标题和内容")
    );
    // 副本是改之前的。
    assert_eq!(words(9), ["两种底质", "砂质", "泥质"]);
    assert_eq!((deck.pages[8].hidden, layout_of(deck, 9)), (false, "两栏"));
}

/// 每份样本的每一页换成每一个版式，别的母版的也换：字一个不少。
#[test]
fn every_page_takes_every_layout() {
    for (name, bytes) in samples::all() {
        let doc = open(&bytes);
        let deck = doc.deck();
        if !name.ends_with(".pptx") || deck.strict || deck.pages.len() > 15 {
            continue;
        }
        for layout in layouts(deck) {
            let edits = deck
                .pages
                .iter()
                .map(|page| json!({"action": "set_layout", "page": page.number, "layout": layout}));
            let edits: Vec<_> = edits.collect();
            let made = run(&bytes, json!(edits)).unwrap_or_else(|e| panic!("{name} {layout}：{e}"));
            let words = |deck: &Deck| -> Vec<BTreeSet<String>> {
                let keep = |e: &&Element| {
                    use SlotKind::{Date, Footer, Number};
                    let kind = e.slot.as_ref().map(|s| s.kind);
                    !matches!(kind, Some(Date | Footer | Number))
                };
                let pages = deck.pages.iter();
                pages
                    .map(|p| {
                        let texts = p.walk().filter(keep).filter_map(|e| e.text.as_ref());
                        texts.map(|t| t.plain()).filter(|t| !t.is_empty()).collect()
                    })
                    .collect()
            };
            let doc = open(&made.bytes);
            assert_eq!(words(doc.deck()), words(deck), "{name} {layout}");
        }
    }
}

/// 新填的放在原来的上面，接不上的再盖在它们上面。
#[test]
fn filled_and_left_over_stack_in_order() {
    let slide = "ppt/slides/slide5.xml";
    let ph = r#"<p:ph type="title"/>"#;
    let shows = with(
        &samples::shows(),
        &[(slide, ph, r#"<p:ph type="body" idx="7"/>"#)],
    );
    let made = good(
        &shows,
        json!([{"action": "set_layout", "page": 5, "layout": "标题和内容",
                "fill": [{"slot": "标题", "text": "底质"}]}]),
    );
    let doc = open(&made.bytes);
    let page = &doc.deck().pages[4];
    let ids: Vec<_> = page.elements.iter().map(|e| e.id.to_string()).collect();
    assert_eq!(ids, ["3", "5", "2", "4"]);
    assert_eq!(page.title().as_deref(), Some("底质"));
}

#[test]
fn fill_writes_into_free_placeholders() {
    let shows = samples::shows();
    let made = good(
        &shows,
        json!([{"action": "set_layout", "page": 7, "layout": "两栏",
                "fill": [{"slot": "#2", "text": "夏季\n  大潮"}]}]),
    );
    let doc = open(&made.bytes);
    let deck = doc.deck();
    let page = &deck.pages[6];
    let new = page
        .elements
        .iter()
        .find(|e| e.slot.as_ref().is_some_and(|s| s.idx == 2))
        .unwrap();
    // 编号接着最大的，字照版式。
    assert_eq!(
        (new.id.to_string().as_str(), plain(new).as_str()),
        ("7", "夏季\n大潮")
    );
    assert_eq!(new.text.as_ref().unwrap().paras[1].level, 1);
    assert_eq!(made.items[1].id.as_deref(), Some("7"));
    let empty = format!("{:?}", made.warnings);
    assert!(!empty.contains("空着"), "{empty}");

    // 已经有字的不往上写。
    let (kind, why) = fails(
        &shows,
        json!([{"action": "set_layout", "page": 7, "layout": "两栏",
                "fill": [{"slot": "#1", "text": "x"}]}]),
    );
    assert_eq!(kind, "refused");
    assert!(
        why.contains("已经有原来的内容") && why.contains("set_text"),
        "{why}"
    );
    let (kind, why) = fails(
        &shows,
        json!([{"action": "set_layout", "page": 7, "layout": "两栏",
                "fill": [{"slot": "没有", "text": "x"}]}]),
    );
    assert_eq!(kind, "no_slot", "{why}");

    // 没填的说一声。
    let made = good(
        &shows,
        json!([{"action": "set_layout", "page": 8, "layout": "标题和内容"}]),
    );
    assert!(
        made.warnings[0].contains("空着，没加空框"),
        "{:?}",
        made.warnings
    );
}

#[test]
fn the_same_layout_changes_nothing() {
    let shows = samples::shows();
    let made = good(
        &shows,
        json!([{"action": "set_layout", "page": 5, "layout": "两栏"}]),
    );
    assert_eq!(changed(&shows, &made.bytes), [""; 0]);
    assert_eq!(says(&made), ["第 5 页本来就用版式「两栏」，没有变"]);
    // 报告第 11 页右栏空着：用 fill 写上，空框换成有字的。
    let report = samples::report();
    let made = good(
        &report,
        json!([{"action": "set_layout", "page": 11, "layout": "两栏",
                "fill": [{"slot": "#2", "text": "右边"}]}]),
    );
    assert_eq!(changed(&report, &made.bytes), ["ppt/slides/slide11.xml"]);
    let doc = open(&made.bytes);
    let slots = doc.deck().pages[10].elements.iter();
    let right: Vec<_> = slots
        .filter(|e| e.slot.as_ref().is_some_and(|s| s.idx == 2))
        .collect();
    assert_eq!((right.len(), plain(right[0]).as_str()), (1, "右边"));
}

/// 页码、日期、照抄的页脚，新版式没有就去掉；用户自己写的页脚留着。
#[test]
fn footers_leave_with_their_layout() {
    let shows = samples::shows();
    let slide = "ppt/slides/slide7.xml";
    let layout = |to: &str| {
        // 拿掉「空白」版式上的页脚三样。
        let mut parts = unpack(&shows);
        let name = "ppt/slideLayouts/slideLayout6.xml";
        let s = text(&parts, name);
        let doc = roxmltree::Document::parse(&s).unwrap();
        let mut cut: Vec<_> = doc
            .descendants()
            .filter(|n| n.tag_name().name() == "sp")
            .map(|n| n.range())
            .collect();
        cut.sort_by_key(|r| std::cmp::Reverse(r.start));
        let mut s = s.clone();
        for r in cut {
            s.replace_range(r, "");
        }
        parts.insert(name.into(), s.into_bytes());
        let body = text(&parts, slide).replace("海岸调查组", to);
        parts.insert(slide.into(), body.into_bytes());
        pack(&parts)
    };
    let edits = json!([{"action": "set_layout", "page": 7, "layout": "空白"}]);
    let bytes = layout("海岸调查组");
    let made = good(&bytes, edits.clone());
    let doc = open(&made.bytes);
    let kinds: Vec<_> = doc.deck().pages[6]
        .elements
        .iter()
        .filter_map(|e| e.slot.as_ref().map(|s| s.kind))
        .collect();
    let said = made.warnings.join("\n");
    assert!(!kinds.contains(&SlotKind::Number), "{kinds:?}");
    assert!(said.contains("新版式没有页码"), "{said}");
    // 版式上的页脚是空的，这句是用户自己写的：留着。
    assert!(kinds.contains(&SlotKind::Footer), "{kinds:?}");
    assert!(said.contains("海岸调查组"), "{said}");
}

/// 表格、图表、图片在占位符里：跟着新的框走；手调过位置的不动。
#[test]
fn objects_in_placeholders_follow_the_new_box() {
    let report = samples::report();
    let doc = open(&report);
    let deck = doc.deck();
    let one = deck.masters[0]
        .layouts
        .iter()
        .find(|l| l.name == "标题和内容")
        .unwrap();
    let old = one
        .elements
        .iter()
        .find(|e| e.slot.as_ref().unwrap().idx == 1)
        .unwrap();
    let [x, y, w, h] = frame(old);
    // 第 8 页的表放进内容占位符里。
    let parts = unpack(&report);
    let slide = text(&parts, "ppt/slides/slide8.xml");
    let table = {
        let doc = roxmltree::Document::parse(&slide).unwrap();
        let n = doc
            .descendants()
            .find(|n| n.tag_name().name() == "graphicFrame")
            .unwrap();
        slide[n.range()].to_owned()
    };
    let nv = {
        let at = table.find("<p:nvPr").unwrap();
        let end = at + table[at..].find("/>").map_or(0, |e| e + 2);
        table[at..end].to_owned()
    };
    let xfrm = {
        let at = table.find("<p:xfrm").unwrap();
        let end = at + table[at..].find("</p:xfrm>").unwrap() + "</p:xfrm>".len();
        table[at..end].to_owned()
    };
    let made_with = |frame: [i64; 4]| {
        let [x, y, w, h] = frame;
        let new = table
            .replacen(&nv, r#"<p:nvPr><p:ph idx="1"/></p:nvPr>"#, 1)
            .replacen(
                &xfrm,
                &format!(r#"<p:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></p:xfrm>"#),
                1,
            );
        let rels = "ppt/slides/_rels/slide8.xml.rels";
        let now = text(&parts, rels);
        let at = now.find("slideLayout").map(|_| ()).is_some();
        assert!(at);
        let layout = now
            .split("slideLayouts/")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .to_owned();
        with(
            &report,
            &[
                ("ppt/slides/slide8.xml", &table, &new),
                (rels, &layout, "slideLayout3.xml"),
            ],
        )
    };
    let edits = json!([{"action": "set_layout", "page": 8, "layout": "两栏"}]);
    let follows = good(&made_with([x, y, w, h]), edits.clone());
    let doc = open(&follows.bytes);
    let page = &doc.deck().pages[7];
    let half = doc
        .deck()
        .page_layout(page)
        .unwrap()
        .elements
        .iter()
        .find(|e| e.slot.as_ref().unwrap().idx == 1)
        .unwrap();
    let now = page
        .walk()
        .find(|e| matches!(e.kind, Kind::Table(_)))
        .unwrap();
    assert_eq!(frame(now)[..3], frame(half)[..3]);
    let Kind::Table(t) = &now.kind else {
        unreachable!()
    };
    assert_eq!(t.columns.iter().sum::<i64>(), frame(half)[2]);

    let moved = [x + 400_000, y, w - 900_000, h];
    let stays = good(&made_with(moved), edits);
    let doc = open(&stays.bytes);
    let now = doc.deck().pages[7]
        .walk()
        .find(|e| matches!(e.kind, Kind::Table(_)))
        .unwrap();
    assert_eq!(frame(now), moved);
    assert!(
        stays.warnings.iter().any(|w| w.contains("以前手调的")),
        "{:?}",
        stays.warnings
    );
}

/// 内容占位符里的图：自动摆的按比例放进新的框、居中，手调过的不动。
/// 谁接上谁和 PowerPoint 一样：同种的先接，两边都照编号从小到大，编号一样不一样不算。
#[test]
fn placeholders_pair_like_powerpoint() {
    let report = samples::report();
    let two = "ppt/slideLayouts/slideLayout4.xml";
    let change = json!([{"action": "set_layout", "page": 3, "layout": "两栏"}]);
    let slot = |made: &Edited, page: usize, id: &str| {
        let doc = open(&made.bytes);
        at(doc.deck(), page, id).slot.as_ref().unwrap().idx
    };
    // 排在文件后面、编号小的先接。
    let base = with(
        &report,
        &[
            (two, r#"idx="1""#, r#"idx="21""#),
            (two, r#"idx="2""#, r#"idx="20""#),
        ],
    );
    let made = good(&base, change.clone());
    let body = open(&report).deck().pages[2]
        .elements
        .iter()
        .find(|e| e.slot.as_ref().is_some_and(|s| s.idx == 1))
        .unwrap()
        .id
        .to_string();
    assert_eq!(slot(&made, 3, &body), 20);

    // 图表不进文字框，能进图片框；副标题先让给同种的。
    let slide = text(&unpack(&report), "ppt/slides/slide5.xml");
    let frame = {
        let doc = roxmltree::Document::parse(&slide).unwrap();
        let n = doc
            .descendants()
            .find(|n| n.tag_name().name() == "graphicFrame")
            .unwrap();
        slide[n.range()].to_owned()
    };
    let nv = {
        let at = frame.find("<p:nvPr").unwrap();
        frame[at..at + frame[at..].find("/>").unwrap() + 2].to_owned()
    };
    let held = frame.replacen(&nv, r#"<p:nvPr><p:ph idx="1"/></p:nvPr>"#, 1);
    let chart = |first: &str| {
        with(
            &report,
            &[
                ("ppt/slides/slide5.xml", &frame, &held),
                (
                    "ppt/slides/_rels/slide5.xml.rels",
                    "slideLayout5.xml",
                    "slideLayout3.xml",
                ),
                (
                    two,
                    r#"<p:ph idx="1"/>"#,
                    &format!(r#"<p:ph type="{first}" idx="1"/>"#),
                ),
                (two, r#"<p:ph idx="2"/>"#, r#"<p:ph type="body" idx="2"/>"#),
            ],
        )
    };
    let change = json!([{"action": "set_layout", "page": 5, "layout": "两栏"}]);
    let landed = |first: &str| {
        let made = good(&chart(first), change.clone());
        let doc = open(&made.bytes);
        let chart = doc.deck().pages[4]
            .walk()
            .find(|e| matches!(e.kind, Kind::Chart(_)));
        chart.unwrap().slot.as_ref().unwrap().idx
    };
    assert_eq!(landed("pic"), 1);
    assert_eq!(landed("body"), u32::MAX);
}

#[test]
fn a_picture_fits_the_new_box() {
    let shows = samples::shows();
    let doc = open(&shows);
    let layouts = &doc.deck().masters[0].layouts;
    let area = |name: &str| {
        let layout = layouts.iter().find(|l| l.name == name).unwrap();
        let mut slots = layout.elements.iter();
        frame(slots.find(|e| e.slot.as_ref().unwrap().idx == 1).unwrap())
    };
    let [x, y, w, h] = area("标题和内容");
    let slide = text(&unpack(&shows), "ppt/slides/slide3.xml");
    let pic = slide.find("<p:pic>").unwrap();
    let cut = |from: &str, to: &str| {
        let at = pic + slide[pic..].find(from).unwrap();
        let end = at + slide[at..].find(to).unwrap() + to.len();
        slide[at..end].to_owned()
    };
    let placed = |[x, y, w, h]: [i64; 4]| {
        let new = slide.replace(
            &cut("<a:xfrm", "</a:xfrm>"),
            &format!(r#"<a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></a:xfrm>"#),
        );
        let (head, tail) = new.split_at(pic);
        let new =
            head.to_owned() + &tail.replacen("<p:nvPr/>", r#"<p:nvPr><p:ph idx="1"/></p:nvPr>"#, 1);
        assert!(new.contains(r#"<p:ph idx="1"/>"#));
        let bytes = with(
            &shows,
            &[
                ("ppt/slides/slide3.xml", &slide, &new),
                (
                    "ppt/slides/_rels/slide3.xml.rels",
                    "slideLayout5.xml",
                    "slideLayout3.xml",
                ),
            ],
        );
        let made = good(
            &bytes,
            json!([{"action": "set_layout", "page": 3, "layout": "两栏"}]),
        );
        (
            frame(at(open(&made.bytes).deck(), 3, "3")),
            made.warnings.join("\n"),
        )
    };
    // 两倍宽的图，撑满高、左右居中。
    let (now, said) = placed([x + (w - 2 * h) / 2, y, 2 * h, h]);
    let [x2, y2, w2, h2] = area("两栏");
    assert!((now[2] - 2 * now[3]).abs() <= 2, "{now:?}");
    assert!(now[2] == w2 || now[3] == h2, "{now:?}");
    assert!((2 * now[0] + now[2] - 2 * x2 - w2).abs() <= 2, "{now:?}");
    assert!((2 * now[1] + now[3] - 2 * y2 - h2).abs() <= 2, "{now:?}");
    assert!(!said.contains("手调"), "{said}");
    let own = [x + 10_000, y + 500_000, h, h / 2];
    let (now, said) = placed(own);
    assert_eq!(now, own);
    assert!(said.contains("[3]「图片」位置是以前手调的"), "{said}");
}

#[test]
fn quarrels_name_both() {
    let shows = samples::shows();
    let one = |action: &str, page: usize| json!({"action": action, "page": page});
    let go = |page: usize, to: usize| json!({"action": "move_page", "page": page, "to": to});
    let layout = json!({"action": "set_layout", "page": 8, "layout": "两栏"});
    for (edits, kind, words) in [
        (
            vec![one("delete_page", 8), go(8, 1)],
            "refused",
            vec!["第 2 条：", "和第 1 条打架", "第 8 页又要删又要改"],
        ),
        (
            vec![go(8, 1), one("delete_page", 8)],
            "refused",
            vec!["第 2 条：", "和第 1 条打架"],
        ),
        (
            vec![layout.clone(), one("delete_page", 8)],
            "refused",
            vec!["又要删又要改"],
        ),
        (
            vec![one("hide_page", 8), one("delete_page", 8)],
            "refused",
            vec!["又要删又要改"],
        ),
        (
            vec![one("delete_page", 8), one("delete_page", 8)],
            "refused",
            vec!["删了两次"],
        ),
        (
            vec![go(8, 1), go(8, 2)],
            "refused",
            vec!["和第 1 条打架", "挪了两次"],
        ),
        (
            vec![layout.clone(), layout],
            "refused",
            vec!["换了两次版式"],
        ),
        (
            vec![one("hide_page", 2), one("show_page", 2)],
            "refused",
            vec!["又要隐藏又要显示"],
        ),
        (
            vec![one("hide_page", 2), one("hide_page", 2)],
            "refused",
            vec!["写了两次"],
        ),
        (
            vec![
                json!({"action": "set_text", "page": 8, "id": "2", "expect": "谢谢", "text": "x"}),
                one("delete_page", 8),
            ],
            "refused",
            vec!["第 1 条：", "和第 2 条打架", "又要删又要改"],
        ),
        (
            vec![
                one("delete_page", 8),
                json!({"action": "set_notes", "page": 8, "text": "x"}),
            ],
            "refused",
            vec!["第 2 条：", "和第 1 条打架"],
        ),
        (vec![go(3, 3)], "refused", vec!["第 3 页不能放在自己后面"]),
        (
            vec![one("delete_page", 8), go(4, 8)],
            "refused",
            vec!["第 2 条：", "第 8 页后面", "第 1 条把那一页删掉了"],
        ),
        (
            vec![
                json!({"action": "add_page", "layout": "空白", "to": 8}),
                one("delete_page", 8),
            ],
            "refused",
            vec!["第 1 条：", "第 2 条把那一页删掉了"],
        ),
        (
            vec![one("copy_page", 8), one("delete_page", 8)],
            "refused",
            vec!["第 1 条：", "to 里写留下的页"],
        ),
        (vec![one("delete_page", 9)], "bad_page", vec!["一共 8 页"]),
        (vec![go(1, 9)], "bad_page", vec!["一共 8 页"]),
        (
            vec![json!({"action": "add_page", "layout": "没有这个"})],
            "no_layout",
            vec!["没有这个", "标题和内容"],
        ),
        (
            vec![json!({"action": "set_layout", "page": 1, "layout": "没有这个"})],
            "no_layout",
            vec!["没有这个"],
        ),
        (
            vec![
                json!({"action": "add_page", "layout": "空白", "fill": [{"slot": "标题", "text": "x"}]}),
            ],
            "no_slot",
            vec!["第 1 条："],
        ),
    ] {
        let (got, why) = fails(&shows, json!(edits));
        assert_eq!(got, kind, "{why}");
        for word in words {
            assert!(why.contains(word), "{word}：{why}");
        }
    }
    let all: Vec<_> = (1..=8).map(|page| one("delete_page", page)).collect();
    let (_, why) = fails(&shows, json!(all));
    assert!(why.contains("一页都不剩"), "{why}");
    // 删光原来的、加一页新的可以。
    let mut edits = all;
    edits.push(json!({"action": "add_page", "layout": "空白"}));
    let made = good(&shows, json!(edits));
    assert_eq!(made.pages_total, 1);
    // 几处毛病一次说全。
    let edits = json!([
        one("delete_page", 9),
        go(3, 3),
        one("hide_page", 1),
        one("show_page", 1)
    ]);
    let (_, why) = fails(&shows, edits);
    for n in [1, 2, 4] {
        assert!(why.contains(&format!("第 {n} 条：")), "{why}");
    }
}

#[test]
fn one_batch_of_everything() {
    let shows = samples::shows();
    let edits = json!([
        {"action": "move_page", "page": 8, "to": 0},
        {"action": "delete_page", "page": 4},
        {"action": "add_page", "layout": "仅标题", "to": 1, "fill": [{"slot": "标题", "text": "新页"}]},
        {"action": "copy_page", "page": 5, "to": 1},
        {"action": "set_layout", "page": 5, "layout": "标题和内容"},
        {"action": "set_notes", "page": 1, "text": "开场"},
        {"action": "replace_text", "expect": "剖面", "text": "断面"},
    ]);
    let dir = std::env::temp_dir().join(format!("engine-ppt-pages-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("shows.pptx");
    std::fs::write(&path, &shows).unwrap();
    let host = LocalHost { yes: true };
    let cancel = Cancel::new();
    let call = |check_only: bool| {
        let args = json!({"file": path, "edits": edits, "check_only": check_only});
        tools::call("ppt_edit", &args, &host.ctx(&cancel)).unwrap()
    };
    let (seen, done) = (call(true), call(false));
    assert!(seen.attachments.is_empty());
    assert_eq!(seen.data["items"], done.data["items"]);
    assert_eq!(seen.data["checks"], done.data["checks"]);
    for line in [
        "- 第 8 页 → 第 1 页",
        "- 删掉第 4 页「潮位与盐度」",
        "- 加了第 3 页，版式「仅标题」",
        "- 复制第 5 页「两种底质」，新的是第 4 页（照改之前的样子）",
        "- 第 5 页换成版式「标题和内容」（原来是版式「两栏」），现在是第 7 页",
        "上面没写新页码的，是改之前的页码",
        "现在一共 9 页。",
    ] {
        assert!(
            done.text.contains(line) && seen.text.contains(line),
            "{}",
            done.text
        );
    }
    let AttachmentContent::Bytes(bytes) = &done.attachments[0].content else {
        unreachable!()
    };
    let doc = open(bytes);
    assert_eq!(order(doc.deck(), 8), [8, 1, 0, 0, 2, 3, 5, 6, 7]);
    assert_eq!(doc.deck().pages[5].title().as_deref(), Some("断面"));
    std::fs::remove_dir_all(dir).unwrap();
}

/// 前缀不是 `p:`、`r:`，或者是 UTF-16 的：写对，或者拒绝，不写坏。
#[test]
fn odd_prefixes_are_written_right() {
    let mut parts = unpack(&samples::shows());
    for part in [PRES, "ppt/slides/slide5.xml", "ppt/slides/slide7.xml"] {
        let s = text(&parts, part)
            .replace("<p:", "<q:")
            .replace("</p:", "</q:")
            .replace("xmlns:p=", "xmlns:q=")
            .replace(" r:", " rel:")
            .replace("xmlns:r=", "xmlns:rel=");
        parts.insert(part.into(), s.into_bytes());
    }
    let odd = pack(&parts);
    assert_eq!(verify::package(&odd).unwrap(), []);
    let made = good(
        &odd,
        json!([
            {"action": "add_page", "layout": "空白", "to": 2},
            {"action": "copy_page", "page": 5},
            {"action": "delete_page", "page": 8},
            {"action": "set_layout", "page": 5, "layout": "标题和内容"},
            {"action": "set_layout", "page": 7, "layout": "两栏", "fill": [{"slot": "#2", "text": "夏季"}]},
        ]),
    );
    assert_eq!(made.pages_total, 9);
    let mut parts = unpack(&samples::shows());
    let s = text(&parts, PRES).replace("UTF-8", "UTF-16");
    let wide: Vec<u8> = [0xff, 0xfe]
        .into_iter()
        .chain(s.encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    parts.insert(PRES.into(), wide);
    let wide = pack(&parts);
    match run(&wide, json!([{"action": "delete_page", "page": 8}])) {
        Ok(made) => assert_eq!(verify::package(&made.bytes).unwrap(), []),
        Err(e) => assert_eq!(e.kind, "refused", "{e}"),
    }
}

/// 没有节、没有页的文稿也加得了。
#[test]
fn bare_decks_take_pages() {
    let mut parts = unpack(&samples::shows());
    let s = text(&parts, PRES);
    let doc = roxmltree::Document::parse(&s).unwrap();
    let list = doc
        .descendants()
        .find(|n| n.tag_name().name() == "extLst")
        .unwrap()
        .range();
    let mut s = s.clone();
    s.replace_range(list, "");
    parts.insert(PRES.into(), s.into_bytes());
    let made = good(
        &pack(&parts),
        json!([
            {"action": "add_page", "layout": "空白", "to": 0}, {"action": "delete_page", "page": 8}
        ]),
    );
    let doc = open(&made.bytes);
    assert_eq!(order(doc.deck(), 8), [0, 1, 2, 3, 4, 5, 6, 7]);
    assert!(doc.deck().sections.is_empty());
}

/// 真实文稿的副本：每一页复制、删掉、挪到最前、换成每个版式，各过一遍核对。
/// `cargo test --release -p engine-ppt --features samples --test edit_pages -- --ignored --nocapture real_files`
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
        let deck = doc.deck();
        let mut batches = Vec::new();
        for page in deck.pages.iter().take(30) {
            let n = page.number;
            batches.push(json!([{"action": "copy_page", "page": n, "to": 0}]));
            if deck.pages.len() > 1 {
                batches.push(json!([{"action": "delete_page", "page": n}]));
            }
            batches.push(json!([{"action": "move_page", "page": n, "to": 0}]));
            for layout in layouts(deck) {
                batches.push(json!([{"action": "set_layout", "page": n, "layout": layout}]));
            }
        }
        for layout in layouts(deck) {
            batches.push(json!([{"action": "add_page", "layout": layout}]));
        }
        for batch in batches {
            tried += 1;
            if let Err(e) = run(&bytes, batch.clone()) {
                let detail = e.to_string();
                let why: String = detail
                    .chars()
                    .filter(|c| !c.is_ascii_digit())
                    .take(60)
                    .collect();
                *reasons.entry(format!("{} {why}", e.kind)).or_default() += 1;
                if e.kind == "verify_failed" {
                    bad += 1;
                    println!("{path:?} {batch} {detail}");
                }
            }
        }
    }
    println!("试了 {tried} 批，不对 {bad}；拒绝：{reasons:#?}");
    assert_eq!(bad, 0);
}

/// 第一个节是空的：放到最前面的页进它，连名单都没有的也补得上。
#[test]
fn an_empty_first_section_takes_the_first_page() {
    let gone = [1, 2, 3, 4, 5, 6].map(|page| json!({"action": "delete_page", "page": page}));
    let left = good(&samples::shows(), json!(gone)).bytes;
    let pres = text(&unpack(&left), PRES);
    let at = pres.find("<p14:sldIdLst").unwrap();
    let end = at + pres[at..].find("</p14:section>").unwrap();
    let bare = with(&left, &[(PRES, &pres[at..end], "")]);
    for bytes in [left, bare] {
        let made = good(&bytes, json!([{"action": "move_page", "page": 2, "to": 0}]));
        let doc = open(&made.bytes);
        assert_eq!(order(doc.deck(), 8), [8, 7]);
        assert_eq!(sections(doc.deck()), [vec![1], vec![2]]);
    }
}

/// 页编号用到头了：找一个没用过的。
#[test]
fn page_ids_stay_in_range() {
    let last = i32::MAX.to_string();
    let shows = with(
        &samples::shows(),
        &[
            (
                PRES,
                r#"<p:sldId id="263""#,
                &format!(r#"<p:sldId id="{last}""#),
            ),
            (
                PRES,
                r#"<p14:sldId id="263""#,
                &format!(r#"<p14:sldId id="{last}""#),
            ),
        ],
    );
    let edits = json!([
        {"action": "add_page", "layout": "空白"}, {"action": "copy_page", "page": 1},
    ]);
    let doc = open(&good(&shows, edits).bytes);
    let ids: Vec<_> = doc.deck().pages.iter().map(|p| p.slide_id).collect();
    assert_eq!((ids[9], ids[1]), (263, 264));
}

/// 固定种子的随机数（xorshift）。
struct Dice(u64);
impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

/// 对照用的模型：每一页底下挂着这一批里放到它后面的，照写的先后；读一遍就是改完的先后。
#[derive(Default)]
struct Tree {
    /// 谁底下挂着谁；0 是最前面，`ROOT` 是没动过的。
    under: BTreeMap<usize, Vec<usize>>,
}
const ROOT: usize = usize::MAX;
impl Tree {
    fn take(&mut self, page: usize) {
        let left = self.under.remove(&page).unwrap_or_default();
        for list in self.under.values_mut() {
            if let Some(i) = list.iter().position(|p| *p == page) {
                list.splice(i..=i, left.iter().copied());
            }
        }
    }
    fn put(&mut self, page: usize, after: usize) {
        self.under.entry(after).or_default().push(page);
    }
    fn walk(&self, at: usize, out: &mut Vec<usize>) {
        for page in self.under.get(&at).into_iter().flatten() {
            out.push(*page);
            self.walk(*page, out);
        }
    }
    fn list(&self) -> Vec<usize> {
        let mut out = Vec::new();
        self.walk(0, &mut out);
        self.walk(ROOT, &mut out);
        out
    }
}

#[test]
fn random_batches_match_a_simple_list() {
    let shows = samples::shows();
    let first = open(&shows);
    let layouts = ["标题和内容", "两栏", "仅标题", "空白"];
    let mut dice = Dice(0x5eed_2026_1220);
    let (mut done, mut linked) = (0, 0);
    for round in 0..120 {
        let mut tree = Tree::default();
        (1..=8).for_each(|page| tree.put(page, ROOT));
        let mut section: BTreeMap<usize, usize> =
            (1..=8).map(|p| (p, usize::from(p > 5))).collect();
        let mut hidden = BTreeMap::new();
        let mut layout = BTreeMap::new();
        let mut copied: Vec<(usize, usize)> = Vec::new();
        let gone: BTreeSet<usize> = (0..dice.roll(4)).map(|_| dice.roll(8) + 1).collect();
        let mut edits: Vec<Value> = Vec::new();
        let mut moved = BTreeSet::new();
        for n in 0..dice.roll(8) + 1 {
            let page = dice.roll(8) + 1;
            let to = dice.roll(9);
            let new = 100 + n;
            let bad_place = gone.contains(&to);
            match dice.roll(6) {
                0 | 1
                    if !gone.contains(&page) && !bad_place && to != page && moved.insert(page) =>
                {
                    tree.take(page);
                    tree.put(page, to);
                    section.insert(page, if to == 0 { 0 } else { section[&to] });
                    edits.push(json!({"action": "move_page", "page": page, "to": to}));
                }
                2 if !bad_place => {
                    tree.put(new, to);
                    section.insert(new, if to == 0 { 0 } else { section[&to] });
                    copied.push((page, new));
                    edits.push(json!({"action": "copy_page", "page": page, "to": to}));
                }
                3 => {
                    let last = *tree.list().last().unwrap();
                    section.insert(new, section[&last]);
                    tree.put(new, ROOT);
                    layout.insert(new, "空白");
                    edits.push(json!({"action": "add_page", "layout": "空白"}));
                }
                4 if !gone.contains(&page) && !hidden.contains_key(&page) => {
                    let hide = dice.roll(2) == 0;
                    hidden.insert(page, hide);
                    let action = if hide { "hide_page" } else { "show_page" };
                    edits.push(json!({"action": action, "page": page}));
                }
                5 if !gone.contains(&page) && !layout.contains_key(&page) => {
                    let name = layouts[dice.roll(layouts.len())];
                    layout.insert(page, name);
                    edits.push(json!({"action": "set_layout", "page": page, "layout": name}));
                }
                _ => {}
            }
        }
        for page in &gone {
            // 删的写在哪一条都一样。
            let at = dice.roll(edits.len() + 1);
            edits.insert(at, json!({"action": "delete_page", "page": page}));
        }
        if edits.is_empty() {
            continue;
        }
        let want: Vec<usize> = tree
            .list()
            .into_iter()
            .filter(|p| !gone.contains(p))
            .collect();
        let source = |page: usize| {
            copied
                .iter()
                .find(|(_, new)| *new == page)
                .map_or(page, |c| c.0)
        };
        let batch = json!(edits).to_string();
        // 第 2 页跳到 3、6，第 6 页跳到 2；复制出来的也跳。
        let broken = want.iter().any(|page| match source(*page) {
            2 => gone.contains(&3) || gone.contains(&6),
            6 => gone.contains(&2),
            _ => false,
        });
        let made = match run(&shows, json!(edits)) {
            Err(e) if broken => {
                assert!(
                    e.to_string().contains("有跳到它的链接"),
                    "{round} {batch} {e}"
                );
                linked += 1;
                continue;
            }
            result => result.unwrap_or_else(|e| panic!("{round} {batch} {e}")),
        };
        assert!(!broken, "{round} {batch}");
        assert_eq!(verify::package(&made.bytes).unwrap(), [], "{round} {batch}");
        let doc = open(&made.bytes);
        let deck = doc.deck();
        let olds: Vec<_> = want.iter().map(|p| if *p > 8 { 0 } else { *p }).collect();
        assert_eq!(order(deck, 8), olds, "{round} {batch}");
        let place = |p: usize| want.iter().position(|w| *w == p).unwrap() + 1;
        for (i, page) in want.iter().enumerate() {
            let now = &deck.pages[i];
            let from = source(*page);
            if from > 8 {
                assert_eq!(layout_of(deck, i + 1), "空白");
                continue;
            }
            let was = &first.deck().pages[from - 1];
            assert_eq!(now.title(), was.title(), "{round} {batch}");
            assert_eq!(now.hidden, hidden.get(page).copied().unwrap_or(was.hidden));
            let same = layout_of(first.deck(), from);
            assert_eq!(
                layout_of(deck, i + 1),
                layout.get(page).copied().unwrap_or(same)
            );
        }
        let lists = [0, 1].map(|s| {
            let pages = want.iter().filter(|p| section[p] == s);
            pages.map(|p| place(*p)).collect::<Vec<_>>()
        });
        assert_eq!(sections(deck), lists, "{round} {batch}");
        let show: Vec<_> = [4, 7]
            .iter()
            .filter(|p| !gone.contains(p))
            .map(|p| place(*p))
            .collect();
        let shows: Vec<_> = deck.shows.iter().map(|s| s.pages.clone()).collect();
        assert_eq!(shows, if show.is_empty() { vec![] } else { vec![show] });
        done += 1;
    }
    assert!(done > 60 && linked > 5, "{done} {linked}");
}

#[test]
fn p1_slide_id_with_whitespace_and_utf16() {
    for utf16 in [false, true] {
        let bytes = with(
            &samples::shows(),
            &[(
                "ppt/slides/slide1.xml",
                "<p:extLst>",
                r#"<p:extLst><p:ext uri="{1}"><x:zoom xmlns:x="urn:x" sldId = "259"/></p:ext>"#,
            )],
        );
        let mut parts = unpack(&bytes);
        let part = "ppt/slides/slide1.xml";
        if utf16 {
            let xml = text(&parts, part)
                .replace("UTF-8", "UTF-16")
                .replace("utf-8", "utf-16");
            let data = [0xff, 0xfe]
                .into_iter()
                .chain(xml.encode_utf16().flat_map(u16::to_le_bytes))
                .collect();
            parts.insert(part.into(), data);
        }
        let source = pack(&parts);
        assert!(verify::package(&source).unwrap().is_empty());
        let (_, why) = fails(&source, json!([{"action":"delete_page","page":4}]));
        assert!(why.contains("第 1 页里有缩放到它的链接"), "{why}");
        // 已经悬空的扩展，独立核对也认得到。
        let dangling = with(&bytes, &[(part, "sldId = \"259\"", "sldId = \"999\"")]);
        assert!(
            verify::package(&dangling)
                .unwrap()
                .iter()
                .any(|p| p.kind == verify::ProblemKind::SlideLink && p.part == part)
        );
    }
}
