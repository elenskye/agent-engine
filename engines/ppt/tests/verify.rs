#![cfg(feature = "samples")]

use engine_ppt::{
    samples,
    verify::{self, ProblemKind},
};
use roxmltree::Document;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Read, Write},
};

fn unpack(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut parts = BTreeMap::new();
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).unwrap();
        let name = file.name().unwrap().into_owned();
        let mut data = Vec::new();
        file.read_to_end(&mut data).unwrap();
        parts.insert(name, data);
    }
    parts
}

fn pack(parts: BTreeMap<String, Vec<u8>>) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in parts {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn change(parts: &mut BTreeMap<String, Vec<u8>>, part: &str, from: &str, to: &str) {
    let s = String::from_utf8(parts[part].clone()).unwrap();
    assert!(s.contains(from), "{part}: {from}");
    parts.insert(part.to_owned(), s.replacen(from, to, 1).into_bytes());
}

fn bad(bytes: Vec<u8>, kind: ProblemKind) {
    let problems = verify::package(&bytes).unwrap();
    let kinds: BTreeSet<_> = problems.iter().map(|p| p.kind).collect();
    assert_eq!(kinds, BTreeSet::from([kind]), "{problems:#?}");
}

fn mutate(sample: Vec<u8>, part: &str, from: &str, to: &str, kind: ProblemKind) {
    let mut parts = unpack(&sample);
    change(&mut parts, part, from, to);
    bad(pack(parts), kind);
}

#[test]
fn samples_valid_and_deterministic() {
    let first = samples::all();
    assert_eq!(first.len(), 12);
    assert_eq!(first, samples::all());
    for (name, bytes) in first {
        let problems = verify::package(&bytes).unwrap();
        assert!(problems.is_empty(), "{name}: {problems:#?}");
    }
}

fn xml<'a>(parts: &'a BTreeMap<String, Vec<u8>>, path: &str) -> Document<'a> {
    Document::parse(std::str::from_utf8(&parts[path]).unwrap()).unwrap()
}

fn texts(doc: &Document<'_>) -> Vec<String> {
    doc.descendants()
        .filter(|n| n.has_tag_name(("http://schemas.openxmlformats.org/drawingml/2006/main", "t")))
        .filter_map(|n| n.text().map(str::to_owned))
        .collect()
}

#[test]
fn report_contract() {
    let parts = unpack(&samples::report());
    let pres = xml(&parts, "ppt/presentation.xml");
    assert_eq!(
        pres.descendants()
            .filter(|n| n.has_tag_name((
                "http://schemas.openxmlformats.org/presentationml/2006/main",
                "sldId"
            )))
            .count(),
        12
    );
    let page3 = xml(&parts, "ppt/slides/slide3.xml");
    assert!(texts(&page3).contains(&"为什么潮间带不同".to_owned()));
    assert!(
        page3
            .descendants()
            .any(|n| n.has_tag_name("pPr") && n.attribute("lvl") == Some("1"))
    );
    let layout = xml(&parts, "ppt/slideLayouts/slideLayout3.xml");
    assert!(
        layout
            .descendants()
            .any(|n| n.has_tag_name("cSld") && n.attribute("name") == Some("标题和内容"))
    );
    for (word, page) in [("沉积物缺氧", 4), ("有机碳", 8)] {
        let hits: Vec<_> = parts
            .iter()
            .filter(|(_, b)| std::str::from_utf8(b).is_ok_and(|s| s.contains(word)))
            .map(|(p, _)| p.clone())
            .collect();
        assert_eq!(hits, vec![format!("ppt/slides/slide{page}.xml")]);
        assert_eq!(
            std::str::from_utf8(&parts[&hits[0]])
                .unwrap()
                .matches(word)
                .count(),
            1
        );
    }
    let tbl = xml(&parts, "ppt/slides/slide8.xml");
    assert!(tbl.descendants().filter(|n| n.has_tag_name("tr")).any(|n| {
        n.descendants()
            .filter(|n| n.has_tag_name("t"))
            .filter_map(|n| n.text())
            .eq(["低潮位", "4.2", "2.1"])
    }));
    let notes: Vec<_> = parts
        .iter()
        .filter(|(p, _)| p.starts_with("ppt/notesSlides/notesSlide") && p.ends_with(".xml"))
        .collect();
    assert!(notes.len() >= 3);
    assert!(
        notes
            .iter()
            .all(|(_, data)| !std::str::from_utf8(data).unwrap().contains("示例数据"))
    );
    assert_eq!(
        xml(&parts, "ppt/slides/slide9.xml")
            .root_element()
            .attribute("show"),
        Some("0")
    );
    assert_eq!(
        pres.descendants()
            .filter(|n| n.has_tag_name("section"))
            .count(),
        2
    );
    assert_eq!(
        pres.descendants()
            .filter(|n| n.has_tag_name("custShow"))
            .count(),
        1
    );
    let chart = xml(&parts, "ppt/charts/chart1.xml");
    for tag in ["barChart", "lineChart", "externalData"] {
        assert!(chart.descendants().any(|n| n.has_tag_name(tag)));
    }
    assert_eq!(
        chart
            .descendants()
            .filter(|n| n.has_tag_name("valAx"))
            .count(),
        2
    );
    let comments = xml(&parts, "ppt/comments/modernComment_3_0.xml");
    for tag in ["deMkLst", "txMk", "reply"] {
        assert!(comments.descendants().any(|n| n.has_tag_name(tag)));
    }
    assert!(
        xml(&parts, "ppt/comments/modernComment_4_0.xml")
            .descendants()
            .any(|n| n.attribute("status") == Some("resolved"))
    );
}

#[test]
fn variants_contract() {
    let parts = unpack(&samples::groups());
    let slide = xml(&parts, "ppt/slides/slide2.xml");
    let group = slide
        .descendants()
        .find(|n| {
            n.has_tag_name("grpSp")
                && n.descendants()
                    .any(|n| n.has_tag_name("cNvPr") && n.attribute("id") == Some("6"))
        })
        .unwrap();
    assert!(group.descendants().any(|n| {
        n.has_tag_name("sp")
            && n.descendants()
                .any(|n| n.has_tag_name("cNvPr") && n.attribute("id") == Some("4"))
            && n.descendants()
                .any(|n| n.has_tag_name("t") && n.text() == Some("步骤 1"))
    }));
    let parts = unpack(&samples::masters());
    for i in [3, 9] {
        let doc = xml(&parts, &format!("ppt/slideLayouts/slideLayout{i}.xml"));
        assert!(
            doc.descendants()
                .any(|n| n.has_tag_name("cSld") && n.attribute("name") == Some("标题和内容"))
        );
    }
    let parts = unpack(&samples::long());
    let doc = xml(&parts, "ppt/presentation.xml");
    assert_eq!(
        doc.descendants()
            .filter(|n| n.has_tag_name("sldId"))
            .count(),
        60
    );
    let doc = xml(&parts, "ppt/slides/slide30.xml");
    assert!(texts(&doc).iter().any(|t| t.chars().count() == 20000));
    let doc = xml(&parts, "ppt/slides/slide60.xml");
    assert_eq!(
        doc.descendants().filter(|n| n.has_tag_name("tr")).count(),
        40
    );
    assert_eq!(
        doc.descendants()
            .filter(|n| n.has_tag_name("gridCol"))
            .count(),
        8
    );
    let parts = unpack(&samples::strict());
    assert_eq!(
        xml(&parts, "ppt/presentation.xml")
            .root_element()
            .tag_name()
            .namespace(),
        Some("http://purl.oclc.org/ooxml/presentationml/main")
    );
    let parts = unpack(&samples::template());
    let doc = xml(&parts, "ppt/presentation.xml");
    let size = doc.descendants().find(|n| n.has_tag_name("sldSz")).unwrap();
    assert_eq!(size.attribute("cx"), Some("9144000"));
    assert!(xml(&parts, "[Content_Types].xml").descendants().any(|n| {
        n.attribute("ContentType")
            .is_some_and(|s| s.ends_with("template.main+xml"))
    }));
}

const PRES: &str = "ppt/presentation.xml";
const S1: &str = "ppt/slides/slide1.xml";
const S2: &str = "ppt/slides/slide2.xml";
const SR1: &str = "ppt/slides/_rels/slide1.xml.rels";
const R_PREFIX: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

#[test]
fn duplicate_entry() {
    // ZIP 写入器不收重名，在中央目录和本地头中把同长度的名字改成已有名字。
    let mut bytes = pack(BTreeMap::from([
        ("one".into(), vec![1]),
        ("two".into(), vec![2]),
    ]));
    let offsets: Vec<_> = bytes
        .windows(3)
        .enumerate()
        .filter_map(|(i, w)| (w == b"two").then_some(i))
        .collect();
    for offset in offsets {
        bytes[offset..offset + 3].copy_from_slice(b"one");
    }
    bad(bytes, ProblemKind::DuplicateEntry);
}

#[test]
fn missing_content_type() {
    mutate(
        samples::groups(),
        "[Content_Types].xml",
        r#"PartName="/ppt/slides/slide1.xml""#,
        r#"PartName="/ppt/slides/unused.xml""#,
        ProblemKind::ContentType,
    );
}

#[test]
fn malformed_xml() {
    mutate(
        samples::groups(),
        "docProps/app.xml",
        "</Properties>",
        "</Wrong>",
        ProblemKind::Xml,
    );
}

#[test]
fn dtd() {
    mutate(
        samples::groups(),
        "docProps/app.xml",
        "<Properties",
        "<!DOCTYPE Properties [<!ENTITY x 'x'>]><Properties",
        ProblemKind::Xml,
    );
}

#[test]
fn invalid_relationship() {
    mutate(
        samples::groups(),
        SR1,
        "</Relationships>",
        &format!(
            r#"<Relationship Id="bad" Type="{R_PREFIX}/hyperlink" Target="" TargetMode="External"/></Relationships>"#
        ),
        ProblemKind::Relationship,
    );
}

#[test]
fn duplicate_relationship() {
    mutate(
        samples::groups(),
        SR1,
        "</Relationships>",
        &format!(
            r#"<Relationship Id="rId1" Type="{R_PREFIX}/slideLayout" Target="../slideLayouts/slideLayout5.xml"/></Relationships>"#
        ),
        ProblemKind::DuplicateRelationship,
    );
}

#[test]
fn missing_target() {
    mutate(
        samples::groups(),
        SR1,
        "</Relationships>",
        &format!(
            r#"<Relationship Id="bad" Type="{R_PREFIX}/image" Target="../media/missing.png"/></Relationships>"#
        ),
        ProblemKind::MissingTarget,
    );
}

#[test]
fn relationship_type() {
    mutate(
        samples::groups(),
        SR1,
        "</Relationships>",
        &format!(
            r#"<Relationship Id="bad" Type="{R_PREFIX}/image" Target="../slideLayouts/slideLayout5.xml"/></Relationships>"#
        ),
        ProblemKind::RelationshipType,
    );
}

#[test]
fn orphan() {
    let mut parts = unpack(&samples::groups());
    parts.insert("orphan.xml".to_owned(), b"<orphan/>".to_vec());
    change(
        &mut parts,
        "[Content_Types].xml",
        "</Types>",
        r#"<Override PartName="/orphan.xml" ContentType="application/xml"/></Types>"#,
    );
    bad(pack(parts), ProblemKind::Orphan);
}

#[test]
fn duplicate_shape_id() {
    mutate(
        samples::groups(),
        S2,
        r#"id="4" name="步骤""#,
        r#"id="6" name="步骤""#,
        ProblemKind::ShapeId,
    );
}

#[test]
fn missing_shape_id() {
    mutate(
        samples::groups(),
        S1,
        r#"id="2" name="标题""#,
        r#"name="标题""#,
        ProblemKind::ShapeId,
    );
}

#[test]
fn missing_rel_reference() {
    mutate(
        samples::report(),
        "ppt/slides/slide7.xml",
        r#"r:embed="image""#,
        r#"r:embed="absent""#,
        ProblemKind::RelationshipReference,
    );
}

#[test]
fn connection_reference() {
    mutate(
        samples::report(),
        "ppt/slides/slide9.xml",
        r#"<a:stCxn id="3""#,
        r#"<a:stCxn id="99""#,
        ProblemKind::ShapeReference,
    );
}

#[test]
fn animation_reference() {
    mutate(
        samples::groups(),
        S1,
        "</p:sld>",
        r#"<p:timing><p:tnLst><p:par><p:cTn id="1"><p:childTnLst><p:set><p:cBhvr><p:cTn id="2"/><p:tgtEl><p:spTgt spid="99"/></p:tgtEl></p:cBhvr><p:to><p:strVal val="visible"/></p:to></p:set></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing></p:sld>"#,
        ProblemKind::ShapeReference,
    );
}

#[test]
fn empty_animation_lists() {
    for list in [
        r#"<p:tnLst><p:par><p:cTn id="1"><p:childTnLst></p:childTnLst></p:cTn></p:par></p:tnLst>"#,
        r#"<p:bldLst/>"#,
    ] {
        mutate(
            samples::groups(),
            S1,
            "</p:sld>",
            &format!("<p:timing>{list}</p:timing></p:sld>"),
            ProblemKind::TimingList,
        );
    }
}

#[test]
fn layout_chain() {
    mutate(
        samples::groups(),
        SR1,
        "/slideLayout\"",
        "/unknown\"",
        ProblemKind::LayoutChain,
    );
}

#[test]
fn layout_ids() {
    mutate(
        samples::groups(),
        "ppt/slideMasters/slideMaster1.xml",
        r#"r:id="rId2""#,
        r#"r:id="rId1""#,
        ProblemKind::LayoutIds,
    );
}

#[test]
fn shared_theme() {
    let mut parts = unpack(&samples::report());
    change(
        &mut parts,
        "ppt/notesMasters/_rels/notesMaster1.xml.rels",
        "theme2.xml",
        "theme1.xml",
    );
    parts.remove("ppt/theme/theme2.xml");
    change(
        &mut parts,
        "[Content_Types].xml",
        r#"<Override PartName="/ppt/theme/theme2.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/>"#,
        "",
    );
    bad(pack(parts), ProblemKind::SharedTheme);
}

#[test]
fn slide_id() {
    mutate(
        samples::groups(),
        PRES,
        r#"id="256""#,
        r#"id="255""#,
        ProblemKind::SlideId,
    );
}

#[test]
fn master_id() {
    mutate(
        samples::groups(),
        PRES,
        r#"id="2147483649""#,
        r#"id="255""#,
        ProblemKind::MasterLayoutId,
    );
}

#[test]
fn picture_geometry() {
    let mut parts = unpack(&samples::report());
    let path = "ppt/slides/slide7.xml";
    // 删除图片自身的几何，图片没有占位符。
    change(
        &mut parts,
        path,
        r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>"#,
        "",
    );
    bad(pack(parts), ProblemKind::PictureGeometry);
}

#[test]
fn section_reference() {
    mutate(
        samples::report(),
        PRES,
        r#"<p14:sldId id="256"/>"#,
        r#"<p14:sldId id="999"/>"#,
        ProblemKind::Section,
    );
}

#[test]
fn custom_show_reference() {
    mutate(
        samples::report(),
        PRES,
        r#"<p:sld r:id="s1"/>"#,
        r#"<p:sld r:id="absent"/>"#,
        ProblemKind::CustomShow,
    );
}

#[test]
fn comment_anchor() {
    mutate(
        samples::report(),
        "ppt/comments/modernComment_3_0.xml",
        r#"<ac:spMk id="2""#,
        r#"<ac:spMk id="99""#,
        ProblemKind::CommentAnchor,
    );
}

#[test]
fn table_grid() {
    let mut parts = unpack(&samples::report());
    let path = "ppt/slides/slide8.xml";
    let s = String::from_utf8(parts[path].clone()).unwrap();
    let start = s.find("<a:gridCol").unwrap();
    let end = start + s[start..].find("/>").unwrap() + 2;
    change(&mut parts, path, &s[start..end], "");
    bad(pack(parts), ProblemKind::TableGrid);
}

#[test]
fn table_merge() {
    mutate(
        samples::report(),
        "ppt/slides/slide8.xml",
        r#"hMerge="1""#,
        r#"hMerge="0""#,
        ProblemKind::TableMerge,
    );
}

#[test]
fn chart_workbook() {
    mutate(
        samples::report(),
        "ppt/charts/chart1.xml",
        r#"<c:externalData r:id="rId1""#,
        r#"<c:externalData r:id="absent""#,
        ProblemKind::ChartWorkbook,
    );
}

#[test]
fn chart_style() {
    let mut parts = unpack(&samples::alternate());
    change(
        &mut parts,
        "ppt/charts/_rels/chartEx1.xml.rels",
        r#"<Relationship Id="colors" Type="http://schemas.microsoft.com/office/2011/relationships/chartColorStyle" Target="colors1.xml"/>"#,
        "",
    );
    parts.remove("ppt/charts/colors1.xml");
    change(
        &mut parts,
        "[Content_Types].xml",
        r#"<Override PartName="/ppt/charts/colors1.xml" ContentType="application/vnd.ms-office.chartcolorstyle+xml"/>"#,
        "",
    );
    bad(pack(parts), ProblemKind::ChartStyle);
}

#[test]
fn depth_limit() {
    let mut parts = unpack(&samples::groups());
    parts.insert(
        "docProps/app.xml".into(),
        format!("{}{}", "<x>".repeat(200), "</x>".repeat(200)).into_bytes(),
    );
    bad(pack(parts), ProblemKind::Xml);
}

#[test]
fn malformed_zip() {
    assert!(verify::package(b"not a zip").is_err());
}

#[test]
fn comment_text_anchor() {
    mutate(
        samples::report(),
        "ppt/comments/modernComment_3_0.xml",
        r#"cp="0" len="2""#,
        r#"cp="999" len="2""#,
        ProblemKind::CommentAnchor,
    );
}

#[test]
fn required_structure_and_ownership() {
    let sample = samples::report();
    let original = unpack(&sample);
    for path in [
        S1,
        PRES,
        "ppt/slideLayouts/slideLayout1.xml",
        "ppt/slideMasters/slideMaster1.xml",
        "ppt/notesSlides/notesSlide1.xml",
        "ppt/theme/theme1.xml",
        "ppt/charts/chart1.xml",
        "ppt/comments/modernComment_3_0.xml",
    ] {
        let mut parts = original.clone();
        parts.insert(path.into(), b"<x/>".to_vec());
        assert!(
            verify::package(&pack(parts))
                .unwrap()
                .iter()
                .any(|p| p.kind == ProblemKind::PartRoot && p.part == path)
        );
    }
    let slide = std::str::from_utf8(&original[S1]).unwrap();
    let tree = &slide[slide.find("<p:spTree>").unwrap()
        ..slide.find("</p:spTree>").unwrap() + "</p:spTree>".len()];
    mutate(sample.clone(), S1, tree, "", ProblemKind::ShapeTree);
    mutate(
        sample.clone(),
        PRES,
        "id=\"257\" r:id=\"s2\"",
        "id=\"257\" r:id=\"s1\"",
        ProblemKind::DuplicateSlide,
    );
    mutate(
        sample.clone(),
        PRES,
        " r:id=\"m1\"",
        "",
        ProblemKind::RelationshipReference,
    );
    mutate(
        sample,
        "ppt/notesSlides/_rels/notesSlide1.xml.rels",
        "../slides/slide1.xml",
        "../slides/slide2.xml",
        ProblemKind::NotesOwnership,
    );
}

#[test]
fn selected_compatibility_branch_and_picture_idx() {
    let mut parts = unpack(&samples::report());
    let slide = std::str::from_utf8(&parts[S1]).unwrap();
    let start = slide.rfind("<p:sp>").unwrap();
    let end = slide[start..].find("</p:sp>").unwrap() + start + "</p:sp>".len();
    let shape = slide[start..end].to_owned();
    let alternate = format!(
        r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:a16="http://schemas.microsoft.com/office/drawing/2014/main"><mc:Choice Requires="a16">{}</mc:Choice><mc:Fallback>{shape}</mc:Fallback></mc:AlternateContent>"#,
        shape.replace("id=\"3\"", "id=\"2\"")
    );
    change(&mut parts, S1, &shape, &alternate);
    bad(pack(parts), ProblemKind::ShapeId);

    let mut parts = unpack(&samples::report());
    let path = "ppt/slides/slide7.xml";
    change(
        &mut parts,
        path,
        "</p:cNvPicPr><p:nvPr/>",
        r#"</p:cNvPicPr><p:nvPr><p:ph type="pic" idx="999"/></p:nvPr>"#,
    );
    change(
        &mut parts,
        path,
        r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>"#,
        "",
    );
    let layout = "ppt/slideLayouts/slideLayout5.xml";
    let picture_slot = r#"<p:sp><p:nvSpPr><p:cNvPr id="99" name="图片"/><p:cNvSpPr/><p:nvPr><p:ph type="pic" idx="7"/></p:nvPr></p:nvSpPr><p:spPr><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:sp>"#;
    change(
        &mut parts,
        layout,
        "</p:spTree>",
        &format!("{picture_slot}</p:spTree>"),
    );
    bad(pack(parts.clone()), ProblemKind::PictureGeometry);
    change(&mut parts, path, "idx=\"999\"", "idx=\"7\"");
    let problems = verify::package(&pack(parts)).unwrap();
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn utf16_and_part_size_limits() {
    for little in [true, false] {
        let mut parts = unpack(&samples::report());
        let source = std::str::from_utf8(&parts[S1])
            .unwrap()
            .replace("UTF-8", "UTF-16");
        let mut bytes = if little {
            vec![0xff, 0xfe]
        } else {
            vec![0xfe, 0xff]
        };
        for unit in source.encode_utf16() {
            bytes.extend(if little {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            });
        }
        parts.insert(S1.into(), bytes);
        assert!(verify::package(&pack(parts)).unwrap().is_empty());
    }
    // 只改中央目录的声明大小，避免生成数十 MB 的测试数据。
    let mut bytes = samples::report();
    let header = bytes
        .windows(4)
        .enumerate()
        .find(|(i, sig)| {
            *sig == b"PK\x01\x02" && bytes.get(i + 46..i + 46 + S1.len()) == Some(S1.as_bytes())
        })
        .unwrap()
        .0;
    let size = (engine_ppt::Limits::default().part + 1) as u32;
    bytes[header + 24..header + 28].copy_from_slice(&size.to_le_bytes());
    bad(bytes, ProblemKind::TooLarge);
}

#[test]
fn sections_follow_the_page_list() {
    let shows = samples::shows();
    let (a, b) = (r#"<p14:sldId id="257"/>"#, r#"<p14:sldId id="258"/>"#);
    // 次序反了、漏了一页、列了两次。
    for to in [format!("{b}{a}"), a.into(), format!("{a}{a}{b}")] {
        let from = format!("{a}{b}");
        let kind = ProblemKind::Section;
        mutate(shows.clone(), PRES, &from, &to, kind);
    }
}

#[test]
fn shows_need_pages_and_links_need_shows() {
    let shows = samples::shows();
    let pages = r#"<p:sld r:id="s4"/><p:sld r:id="s7"/>"#;
    mutate(shows.clone(), PRES, pages, "", ProblemKind::CustomShow);
    let jump = r#"r:id="profile" action="ppaction://hlinksldjump""#;
    let play = |id| format!(r#"r:id="" action="ppaction://customshow?id={id}&amp;return=true""#);
    let mut parts = unpack(&shows);
    change(&mut parts, "ppt/slides/slide2.xml", jump, &play(0));
    assert_eq!(verify::package(&pack(parts)).unwrap(), []);
    let kind = ProblemKind::CustomShow;
    mutate(shows, "ppt/slides/slide2.xml", jump, &play(7), kind);
}

#[test]
fn links_reach_listed_pages() {
    let mut parts = unpack(&samples::shows());
    // 第 3 页从页清单、节里拿掉，第 2 页还跳到它。
    change(&mut parts, PRES, r#"<p:sldId id="258" r:id="s3"/>"#, "");
    change(&mut parts, PRES, r#"<p14:sldId id="258"/>"#, "");
    let rels = "ppt/_rels/presentation.xml.rels";
    let text = String::from_utf8(parts[rels].clone()).unwrap();
    let doc = Document::parse(&text).unwrap();
    let rel = doc.descendants().find(|n| n.attribute("Id") == Some("s3"));
    let gone = text[rel.unwrap().range()].to_owned();
    change(&mut parts, rels, &gone, "");
    bad(pack(parts), ProblemKind::SlideLink);
}

#[test]
fn show_settings_stay_in_range() {
    let set = |what: &str| {
        let mut parts = unpack(&samples::shows());
        let name = "ppt/presProps.xml";
        let text = String::from_utf8(parts[name].clone()).unwrap();
        let at = text.find("<p:presentationPr").unwrap();
        let end = at + text[at..].find('>').unwrap();
        let tag = text[at..end].trim_end_matches('/');
        let new = format!("{tag}><p:showPr>{what}</p:showPr></p:presentationPr>");
        parts.insert(name.into(), (text[..at].to_owned() + &new).into_bytes());
        pack(parts)
    };
    for good in [
        r#"<p:sldRg st="2" end="8"/>"#,
        r#"<p:custShow id="0"/>"#,
        "<p:sldAll/>",
    ] {
        assert_eq!(verify::package(&set(good)).unwrap(), [], "{good}");
    }
    for wrong in [r#"<p:sldRg st="2" end="9"/>"#, r#"<p:custShow id="3"/>"#] {
        bad(set(wrong), ProblemKind::ShowSettings);
    }
}

/// 工作簿的名字里有空格，PowerPoint 打开要求修复（真机试过，只差这个空格）。
#[test]
fn part_names_have_no_spaces() {
    let mut parts = unpack(&samples::report());
    let old = parts.keys().find(|n| n.ends_with(".xlsx")).unwrap().clone();
    let (_, file) = old.rsplit_once('/').unwrap();
    let data = parts.remove(&old).unwrap();
    parts.insert("ppt/embeddings/Sheet 1.xlsx".into(), data);
    change(
        &mut parts,
        "ppt/charts/_rels/chart1.xml.rels",
        file,
        "Sheet%201.xlsx",
    );
    change(
        &mut parts,
        "[Content_Types].xml",
        &format!("/ppt/embeddings/{file}"),
        "/ppt/embeddings/Sheet%201.xlsx",
    );
    bad(pack(parts), ProblemKind::PartName);
}

#[test]
fn charts_do_not_share_a_workbook() {
    let mut parts = unpack(&samples::report());
    let (one, two) = (
        "ppt/charts/_rels/chart1.xml.rels",
        "ppt/charts/_rels/chart2.xml.rels",
    );
    parts.insert(two.into(), parts[one].clone());
    let problems = verify::package(&pack(parts)).unwrap();
    assert!(
        problems
            .iter()
            .any(|p| p.kind == ProblemKind::SharedWorkbook)
    );
}

#[test]
fn p1_covered_cell_span_matches_origin() {
    let mut parts = unpack(&samples::report());
    let path = "ppt/slides/slide8.xml";
    let source = String::from_utf8(parts[path].clone()).unwrap();
    let doc = Document::parse(&source).unwrap();
    let table = doc.descendants().find(|n| n.has_tag_name("tbl")).unwrap();
    let rows: Vec<Vec<_>> = table
        .children()
        .filter(|n| n.has_tag_name("tr"))
        .map(|r| r.children().filter(|n| n.has_tag_name("tc")).collect())
        .collect();
    let mut xml = source.clone();
    for (r, c, attrs) in [
        (1, 1, r#" vMerge="1" hMerge="1""#),
        (1, 0, r#" vMerge="1" gridSpan="2""#),
        (0, 1, r#" hMerge="1" rowSpan="2""#),
        (0, 0, r#" gridSpan="2" rowSpan="2""#),
    ] {
        let at = rows[r][c].range().start;
        let end = at + xml[at..].find('>').unwrap();
        xml.replace_range(at..end, &format!("<a:tc{attrs}"));
    }
    parts.insert(path.to_owned(), xml.into_bytes());
    assert!(verify::package(&pack(parts.clone())).unwrap().is_empty());
    let mut no_extra = parts.clone();
    change(
        &mut no_extra,
        path,
        r#"hMerge="1" rowSpan="2""#,
        r#"hMerge="1""#,
    );
    change(
        &mut no_extra,
        path,
        r#"vMerge="1" gridSpan="2""#,
        r#"vMerge="1""#,
    );
    assert!(verify::package(&pack(no_extra)).unwrap().is_empty());
    let mut default_span = parts.clone();
    change(
        &mut default_span,
        path,
        r#"hMerge="1" rowSpan="2""#,
        r#"hMerge="1" rowSpan="1""#,
    );
    change(
        &mut default_span,
        path,
        r#"vMerge="1" gridSpan="2""#,
        r#"vMerge="1" gridSpan="1""#,
    );
    assert!(verify::package(&pack(default_span)).unwrap().is_empty());
    for (from, to) in [
        (r#"hMerge="1" rowSpan="2""#, r#"hMerge="1" rowSpan="3""#),
        (r#"vMerge="1" gridSpan="2""#, r#"vMerge="1" gridSpan="3""#),
    ] {
        let mut broken = parts.clone();
        change(&mut broken, path, from, to);
        bad(pack(broken), ProblemKind::TableMerge);
    }
}

#[test]
fn p1_required_presentation_relationship_ids() {
    let sample = samples::report();
    let parts = unpack(&sample);
    let pres = xml(&parts, PRES);
    for name in ["notesMasterId", "sldMasterId", "sldId", "handoutMasterId"] {
        let mut parts = parts.clone();
        if let Some(node) = pres.descendants().find(|n| n.has_tag_name(name)) {
            let text = std::str::from_utf8(&parts[PRES]).unwrap().to_owned();
            let old = &text[node.range()];
            let rid = node
                .attribute((
                    "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
                    "id",
                ))
                .unwrap();
            let bad = old.replace(&format!(" r:id=\"{rid}\""), "");
            change(&mut parts, PRES, old, &bad);
        } else {
            assert_eq!(name, "handoutMasterId");
            change(
                &mut parts,
                PRES,
                "</p:sldMasterIdLst>",
                "</p:sldMasterIdLst><p:handoutMasterIdLst><p:handoutMasterId/></p:handoutMasterIdLst>",
            );
        }
        assert!(
            verify::package(&pack(parts))
                .unwrap()
                .iter()
                .any(|p| p.kind == ProblemKind::RelationshipReference && p.part == PRES),
            "{name}"
        );
    }
}
