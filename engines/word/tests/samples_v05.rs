#![cfg(feature = "samples")]

use std::collections::HashSet;

use engine_word::{
    Document, edit,
    read::{Container, ReadOptions},
    samples, verify,
};

fn has(para: &engine_word::read::Para, marker: &str) -> bool {
    para.has.iter().any(|s| s == marker)
}

#[test]
fn packages_open_read_validate_and_roundtrip() {
    for (name, pkg) in samples::v05() {
        let bytes = pkg.write().unwrap();
        let doc = Document::open(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        let reading = doc.read(&ReadOptions::ALL).unwrap();
        assert!(reading.next.is_none(), "{name}");
        let outline = doc.outline().unwrap();
        assert_eq!(reading.total, outline.paragraphs.len(), "{name}");
        let snap = verify::snapshot(doc.package()).unwrap();
        assert_eq!(
            snap.stories["word/document.xml"],
            verify::story_of(&pkg.get_str("word/document.xml").unwrap()).unwrap()
        );
        assert_eq!(edit::apply(&doc, &[]).unwrap().bytes, bytes, "{name}");
        let ct = pkg.get_str("[Content_Types].xml").unwrap();
        let types = roxmltree::Document::parse(&ct).unwrap();
        for entry in &pkg.entries {
            if entry.name.ends_with(".xml") || entry.name.ends_with(".rels") {
                let xml = std::str::from_utf8(&entry.data).unwrap();
                roxmltree::Document::parse(xml)
                    .unwrap_or_else(|e| panic!("{name} {}: {e}", entry.name));
            }
            if entry.name == "[Content_Types].xml" {
                continue;
            }
            let extension = entry.name.rsplit('.').next().unwrap();
            let part = format!("/{}", entry.name);
            assert!(
                types.descendants().any(|n| n.is_element()
                    && ((n.tag_name().name() == "Default"
                        && n.attribute("Extension") == Some(extension))
                        || (n.tag_name().name() == "Override"
                            && n.attribute("PartName") == Some(part.as_str())))),
                "{name}: {} 没有内容类型",
                entry.name
            );
            if entry.name.ends_with(".rels") {
                let rels_xml = std::str::from_utf8(&entry.data).unwrap();
                let rels = roxmltree::Document::parse(rels_xml).unwrap();
                let base = entry.name.split_once("_rels/").unwrap().0;
                let mut rel_ids = HashSet::new();
                for rel in rels
                    .descendants()
                    .filter(|n| n.tag_name().name() == "Relationship")
                {
                    assert!(rel_ids.insert(rel.attribute("Id").unwrap()));
                    if rel.attribute("TargetMode") != Some("External") {
                        let target = rel.attribute("Target").unwrap();
                        assert!(
                            pkg.get(&format!("{base}{target}")).is_some(),
                            "{name}: 关系目标 {target} 不存在"
                        );
                    }
                }
                if entry.name != "_rels/.rels" {
                    let source_name = entry
                        .name
                        .replace("_rels/", "")
                        .trim_end_matches(".rels")
                        .to_string();
                    let source = pkg.get_str(&source_name).unwrap();
                    let source_tree = roxmltree::Document::parse(&source).unwrap();
                    for attr in source_tree
                        .descendants()
                        .filter(|n| n.is_element())
                        .flat_map(|n| n.attributes())
                    {
                        if attr.namespace()
                            == Some(
                                "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
                            )
                        {
                            assert!(
                                rel_ids.contains(attr.value()),
                                "{name}: {source_name} 缺少关系 {}",
                                attr.value()
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn comments_and_anchors() {
    let legacy = samples::build_comments_legacy();
    assert!(legacy.get("word/commentsExtended.xml").is_none());
    let doc = Document::open(&legacy.write().unwrap()).unwrap();
    let read = doc.read(&ReadOptions::ALL).unwrap();
    assert_eq!(read.comments.len(), 1);
    assert!(read.comments[0].about.as_deref().unwrap().contains("林青"));
    assert!(
        read.comments[0]
            .about
            .as_deref()
            .unwrap()
            .contains("这几个字")
    );
    let pkg = samples::build_comments();
    let doc = Document::open(&pkg.write().unwrap()).unwrap();
    let read = doc.read(&ReadOptions::ALL).unwrap();
    assert_eq!(read.comments.len(), 6);
    for c in &read.comments[..3] {
        assert_eq!(c.at, Some(1));
        assert!(c.about.as_deref().unwrap().contains("这几个字"));
    }
    assert!(read.comments[3].about.as_deref().unwrap().contains("林青"));
    let table = &read.comments[4];
    let table_para = read
        .paras
        .iter()
        .find(|p| Some(p.para) == table.at)
        .unwrap();
    assert!(matches!(table_para.container, Container::Table { .. }));
    assert!(table.about.as_deref().unwrap().contains("表格里的字"));
    assert!(
        read.comments[5]
            .about
            .as_deref()
            .unwrap()
            .contains("第一段第二段")
    );
    let ext = pkg.get_str("word/commentsExtended.xml").unwrap();
    assert_eq!(ext.matches("paraIdParent=").count(), 2);
    assert_eq!(ext.matches("done=\"1\"").count(), 1);
    for part in ["commentsIds.xml", "commentsExtensible.xml", "people.xml"] {
        assert!(pkg.get(&format!("word/{part}")).is_some());
    }
    let comments = pkg.get_str("word/comments.xml").unwrap();
    let ids = pkg.get_str("word/commentsIds.xml").unwrap();
    let extensible = pkg.get_str("word/commentsExtensible.xml").unwrap();
    for i in 1..=6 {
        let para_id = format!("{i:08X}");
        let durable_id = format!("{:08X}", 100 + i);
        assert!(comments.contains(&format!("w14:paraId=\"{para_id}\"")));
        assert!(ext.contains(&format!("w15:paraId=\"{para_id}\"")));
        assert!(ids.contains(&format!("w16cid:paraId=\"{para_id}\"")));
        assert!(ids.contains(&format!("w16cid:durableId=\"{durable_id}\"")));
        assert!(extensible.contains(&format!("w16cex:durableId=\"{durable_id}\"")));
    }
}

#[test]
fn table_merges_styles_and_nested() {
    let pkg = samples::build_tables();
    let doc = Document::open(&pkg.write().unwrap()).unwrap();
    let reading = doc.read(&ReadOptions::ALL).unwrap();
    assert_eq!(reading.tables.len(), 6);
    let table = &reading.tables[0];
    assert_eq!((table.rows, table.cols), (3, 2));
    assert!(table.first_row.contains("横向合并"));
    assert!(reading.tables.iter().any(|t| t.nested));
    assert!(
        reading
            .paras
            .iter()
            .any(|p| p.fixed == Some("和上面的格子合并了"))
    );
    assert!(
        reading
            .paras
            .iter()
            .any(|p| p.fixed == Some("表格里的表格"))
    );
    let xml = pkg.get_str("word/document.xml").unwrap();
    for key in ["gridSpan", "vMerge", "tcBorders", "tblHeader", "ThreeLine"] {
        assert!(xml.contains(key), "{key}");
    }
    assert!(pkg.get_str("word/styles.xml").unwrap().contains("firstRow"));
}

#[test]
fn pictures_and_formula_markers() {
    let pkg = samples::build_images();
    let doc = Document::open(&pkg.write().unwrap()).unwrap();
    let reading = doc.read(&ReadOptions::ALL).unwrap();
    assert_eq!(reading.paras.iter().filter(|p| has(p, "图片")).count(), 7);
    assert!(
        pkg.get("word/media/image3.jpeg")
            .is_some_and(|b| b.starts_with(&[0xFF, 0xD8]))
    );
    assert!(
        reading
            .paras
            .iter()
            .any(|p| matches!(p.container, Container::Table { .. }) && has(p, "图片"))
    );
    assert!(reading.headers.iter().any(|p| has(p, "图片")));
    let xml = pkg.get_str("word/document.xml").unwrap();
    assert!(xml.contains("<wp:anchor"));
    assert!(xml.contains("r:link="));
    let header = pkg.get_str("word/header1.xml").unwrap();
    let mut ids = HashSet::new();
    for content in [&xml, &header] {
        let tree = roxmltree::Document::parse(content).unwrap();
        for node in tree
            .descendants()
            .filter(|n| n.tag_name().name() == "docPr")
        {
            assert!(ids.insert(node.attribute("id").unwrap().to_owned()));
        }
    }
    assert_eq!(ids.len(), 8);
    let rels = pkg.get_str("word/_rels/document.xml.rels").unwrap();
    assert_eq!(rels.matches("Target=\"media/image1.png\"").count(), 2);
    assert!(rels.contains("TargetMode=\"External\""));
    assert!(
        pkg.get_str("word/_rels/header1.xml.rels")
            .unwrap()
            .contains("media/image1.png")
    );
    let pkg = samples::build_math();
    let doc = Document::open(&pkg.write().unwrap()).unwrap();
    let reading = doc.read(&ReadOptions::ALL).unwrap();
    assert_eq!(
        reading.paras.iter().filter(|p| has(p, "公式")).count(),
        samples::math_cases().len()
    );
    let ole = reading
        .paras
        .iter()
        .find(|p| p.plain.starts_with("MathType："))
        .unwrap();
    // v0.5 Phase 2 起 read 认得出公式的嵌入对象：不算图片
    assert!(ole.has.iter().any(|h| h == "公式（MathType 对象，读不出）"));
    assert!(!ole.has.iter().any(|h| h == "图片"));
}

#[test]
fn unique_parseable_math_cases() {
    let mut names = HashSet::new();
    let cases = samples::math_cases();
    assert!(cases.len() >= 35);
    for (name, xml, expected) in cases {
        assert!(names.insert(name), "重复公式 {name}");
        assert!(!expected.is_empty(), "{name}");
        let wrapped = format!(
            r#"<root xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math" xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{xml}</root>"#
        );
        let tree = roxmltree::Document::parse(&wrapped).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            tree.root_element()
                .first_element_child()
                .unwrap()
                .tag_name()
                .name(),
            "oMath"
        );
    }
}
