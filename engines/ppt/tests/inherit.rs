use engine_ppt::{
    Document, Open,
    model::{Element, Kind, Span},
};
use serde_json::Value;

fn span(e: &Element) -> &Span {
    if let Kind::Table(t) = &e.kind {
        &t.rows[0].cells[0].text.paras[0].spans[0]
    } else {
        &e.text.as_ref().unwrap().paras[0].spans[0]
    }
}
#[test]
fn inherit_powerpoint() {
    let deck = Document::open(
        &include_bytes!("fixtures/inherit.pptx")[..],
        &Open::default(),
    )
    .unwrap();
    let expected: Vec<Value> = serde_json::from_str(include_str!("fixtures/inherit.json")).unwrap();
    assert_eq!(deck.deck().pages.len(), expected.len());
    assert_eq!(deck.deck().pages[0].title().as_deref(), Some("x"));
    for (page, case) in deck.deck().pages.iter().zip(&expected) {
        let label = case["case"].as_str().unwrap();
        let element = &page.elements[0];
        let coords = case["box_pt"].as_array().unwrap();
        if coords.iter().all(|n| n.as_f64() == Some(0.0)) {
            assert!(element.frame.is_none(), "{label}");
        } else {
            let f = element.frame.as_ref().unwrap().value;
            for (actual, expected) in [f.x, f.y, f.width, f.height].into_iter().zip(coords) {
                assert!(
                    (actual as f64 / 12700.0 - expected.as_f64().unwrap()).abs() <= 0.01,
                    "{label}: {actual} != {expected}"
                );
            }
        }
        let props = &span(element).props;
        assert_eq!(
            f64::from(props.size.value) / 100.0,
            case["size_pt"].as_f64().unwrap(),
            "{label}"
        );
        assert_eq!(
            props.latin.value.name,
            case["font"].as_str().unwrap(),
            "{label}"
        );
        assert_eq!(
            props
                .color
                .value
                .as_ref()
                .unwrap()
                .rgb
                .to_string()
                .trim_start_matches('#'),
            case["rgb"].as_str().unwrap(),
            "{label}"
        );
    }
}

/// 该说的那一层没说时 PowerPoint 用什么（`local/ppt/checks/t12_missing_rules.py` 测的）：
/// 标题和正文不落到演示文稿默认；`defPPr` 不看；那层在、没写的是 18 磅、Arial、黑；那层整个没有的才用主题。
#[test]
fn holes() {
    use std::io::{Cursor, Read, Write};
    const FULL: &str = r#"<p:defaultTextStyle><a:lvl1pPr algn="r"><a:defRPr sz="1300" b="1" i="1"><a:solidFill><a:schemeClr val="accent2"/></a:solidFill><a:latin typeface="Courier New"/></a:defRPr></a:lvl1pPr></p:defaultTextStyle>"#;
    let cut = |xml: &str, tag: &str, new: &str| {
        let (a, b) = (format!("<{tag}>"), format!("</{tag}>"));
        let (i, j) = (xml.find(&a).unwrap(), xml.find(&b).unwrap() + b.len());
        format!("{}{new}{}", &xml[..i], &xml[j..])
    };
    let open = |defaults: &str, bare_master: bool| {
        let mut zip =
            zip::ZipArchive::new(Cursor::new(&include_bytes!("fixtures/inherit.pptx")[..]))
                .unwrap();
        let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for i in 0..zip.len() {
            let mut file = zip.by_index(i).unwrap();
            let name = file.name().unwrap().into_owned();
            let mut data = Vec::new();
            file.read_to_end(&mut data).unwrap();
            if name == "ppt/presentation.xml" {
                let xml = String::from_utf8(data).unwrap();
                data = cut(&xml, "p:defaultTextStyle", defaults).into_bytes();
            } else if bare_master && name == "ppt/slideMasters/slideMaster1.xml" {
                let mut xml = String::from_utf8(data).unwrap();
                for tag in ["p:titleStyle", "p:bodyStyle"] {
                    xml = cut(
                        &xml,
                        tag,
                        &format!(
                            r#"<{tag}><a:defPPr><a:defRPr sz="2700" i="1"/></a:defPPr></{tag}>"#
                        ),
                    );
                }
                data = xml.into_bytes();
            }
            out.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            out.write_all(&data).unwrap();
        }
        Document::open(out.finish().unwrap().into_inner(), &Open::default()).unwrap()
    };
    // 1 标题、2 版式写了字号的正文、7 配不上的正文、11 页码、19 文本框、20 形状
    let check = |doc: &Document, page: usize, want: (u32, &str, &str, bool, &str)| {
        let para = &doc.deck().pages[page - 1].elements[0]
            .text
            .as_ref()
            .unwrap()
            .paras[0];
        let p = &para.spans[0].props;
        let color = p.color.value.as_ref().unwrap().rgb.to_string();
        assert_eq!(
            (
                p.size.value,
                p.latin.value.name.as_str(),
                color.as_str(),
                p.italic.value,
                para.align.value.as_str()
            ),
            want,
            "第 {page} 页"
        );
    };
    let deck = open(FULL, true);
    for (page, size) in [(1, 1800), (2, 1950), (7, 1800)] {
        check(&deck, page, (size, "Arial", "#000000", false, "l"));
    }
    for page in [11, 19, 20] {
        check(&deck, page, (1300, "Courier New", "#AA3606", true, "r"));
    }
    let by_key = FULL.replace("lvl1pPr", "defPPr");
    for defaults in ["<p:defaultTextStyle/>", &by_key] {
        let deck = open(defaults, false);
        check(&deck, 7, (2000, "Helvetica Neue", "#353534", false, "l"));
        for page in [11, 19, 20] {
            check(&deck, page, (1800, "Arial", "#000000", false, "l"));
        }
    }
    let deck = open("", false);
    for page in [11, 19, 20] {
        check(&deck, page, (1800, "Helvetica Neue", "#353534", false, "l"));
    }
}
