#![cfg(feature = "samples")]
//! 图片：每种格式放进去、换、删，SVG 的两个部件，照片转正只一次，读回不把重画的后备图当改动。

use engine_core::Cancel;
use engine_ppt::{
    Document, Limits, Open,
    edit::{Created, Edited, ObjectEdits, Refused, Spec, change, create},
    model::{Element, Frame, Kind, Page},
    read, readback, samples, verify,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Read, Write},
    sync::OnceLock,
};

type Parts = BTreeMap<String, Vec<u8>>;

const VECTOR: &str = "{96DAC541-7B7A-43D3-8B79-37D633B846F1}";
const OTHER: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"><rect width="200" height="100" fill="#197E80"/></svg>"##;

fn sample(name: &str) -> Result<Vec<u8>, String> {
    static SAMPLES: OnceLock<Vec<(String, Vec<u8>)>> = OnceLock::new();
    if name == "other.svg" {
        return Ok(OTHER.into());
    }
    let all = SAMPLES.get_or_init(engine_image::samples::generate);
    let found = all.iter().find(|(n, _)| n == name);
    found.map(|(_, b)| b.clone()).ok_or("读不了".into())
}

fn unpack(bytes: &[u8]) -> Parts {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    (0..zip.len())
        .map(|i| {
            let mut file = zip.by_index(i).unwrap();
            let mut data = Vec::new();
            file.read_to_end(&mut data).unwrap();
            (file.name().unwrap().into_owned(), data)
        })
        .collect()
}

fn pack(parts: &Parts) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in parts {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn text(parts: &Parts, part: &str) -> String {
    String::from_utf8(parts[part].clone()).unwrap()
}

/// 一页一张图。
#[track_caller]
fn make(files: &[&str]) -> Created {
    let pages: Vec<_> = files
        .iter()
        .map(|src| json!({"layout": "空白", "objects": [{"name": "图", "box": [10, 10, 60, 60], "picture": {"src": src, "alt": "图"}}]}))
        .collect();
    let spec: Spec = serde_json::from_value(json!({"name": "a", "pages": pages})).unwrap();
    let template = samples::report();
    create(&template, &spec, &sample, Limits::default(), &Cancel::new())
        .unwrap_or_else(|e| panic!("{e}"))
}

fn edit(bytes: &[u8], edits: Value) -> Result<Edited, Refused> {
    let spec: ObjectEdits = serde_json::from_value(json!({"edits": edits})).unwrap();
    change(bytes, &spec, &sample, Limits::default(), &Cancel::new())
}

fn swap(page: usize, src: &str) -> Value {
    json!({"action": "edit", "page": page, "id": "3", "expect": "图", "object": {"picture": {"src": src}}})
}

fn open(bytes: &[u8]) -> Document {
    Document::open(bytes.to_vec(), &Open::default()).unwrap()
}

fn picture(page: &Page) -> (&Element, String, Option<String>, Frame) {
    let e = page.elements.iter().find(|e| e.name == "图").unwrap();
    let Kind::Picture(p) = &e.kind else {
        panic!("不是图片")
    };
    let frame = e.frame.as_ref().unwrap().value;
    (e, p.part.clone().unwrap(), p.svg.clone(), frame)
}

fn media(parts: &Parts) -> BTreeSet<&str> {
    parts
        .keys()
        .filter_map(|n| n.strip_prefix("ppt/media/"))
        .collect()
}

fn image_rels(parts: &Parts, page: usize) -> usize {
    text(parts, &format!("ppt/slides/_rels/slide{page}.xml.rels"))
        .matches("/relationships/image\"")
        .count()
}

#[test]
fn every_format_goes_in_upright() {
    let mut files = vec!["photo.tiff", "photo.webp", "photo.bmp", "oriented-6.jpg"];
    if cfg!(target_os = "macos") {
        files.push("portrait.heic");
    }
    let made = make(&files);
    let doc = open(&made.bytes);
    for (page, name) in doc.deck().pages.iter().zip(&files) {
        let (_, part, svg, frame) = picture(page);
        assert!(svg.is_none());
        let bytes = doc.media(&part).unwrap();
        let probe = engine_image::sniff::probe(&bytes).unwrap();
        assert_eq!(probe.orientation, 1, "{name}");
        assert!(["png", "jpeg"].contains(&probe.format.name()), "{name}");
        let portrait = name.contains("heic") || name.contains("oriented");
        let (w, h) = if portrait { (3, 4) } else { (4, 3) };
        assert_eq!(frame.rotation, 0, "{name}");
        assert!(
            (frame.width * h - frame.height * w).abs() < 10,
            "{name} {frame:?}"
        );
        let told = made.warnings.iter().filter(|w| w.contains(name)).count();
        assert_eq!(told, 1, "{name} {:?}", made.warnings);
    }
}

/// 照片里的位置不进演示文稿：生成、换图都一样，时间、机型照留，说一句。
#[test]
fn a_photo_goes_in_without_its_location() {
    let exif = |bytes: &[u8]| {
        let probe = engine_image::sniff::probe(bytes).unwrap();
        engine_image::meta::read(bytes, &probe).exif.unwrap()
    };
    let old = exif(&sample("gps.jpg").unwrap());
    assert!(old.gps.is_some() && old.body_serial);
    let made = make(&["gps.jpg", "photo.png"]);
    let edited = edit(&made.bytes, json!([swap(2, "gps.jpg")])).unwrap();
    for (bytes, said, page) in [
        (&made.bytes, &made.warnings, 0),
        (&edited.bytes, &edited.warnings, 1),
    ] {
        let doc = open(bytes);
        let (_, part, _, _) = picture(&doc.deck().pages[page]);
        let new = exif(&doc.media(&part).unwrap());
        assert!(new.gps.is_none() && !new.body_serial);
        assert_eq!((&new.taken, &new.model), (&old.taken, &old.model));
        let told = said.iter().filter(|w| w.contains("拍摄位置")).count();
        assert_eq!(told, 1, "{said:?}");
    }
}

#[test]
fn svg_is_written_as_two_parts() {
    // 同一份放两页只存一份。
    let made = make(&["diagram.svg", "diagram.svg"]);
    let parts = unpack(&made.bytes);
    let doc = open(&made.bytes);
    let (_, png, svg, frame) = picture(&doc.deck().pages[0]);
    let svg = svg.expect("要有矢量");
    assert!(png.ends_with(".png") && svg.ends_with(".svg"));
    assert_eq!(picture(&doc.deck().pages[1]).1, png);
    assert_eq!(parts.keys().filter(|n| n.ends_with(".svg")).count(), 1);
    assert_eq!(frame.rotation, 0);

    let xml = text(&parts, "ppt/slides/slide1.xml");
    let tree = roxmltree::Document::parse(&xml).unwrap();
    let blip = tree.descendants().find(|n| n.has_tag_name("blip")).unwrap();
    let ext = blip.first_element_child().unwrap().first_element_child();
    assert_eq!(ext.unwrap().attribute("uri"), Some(VECTOR));
    assert_eq!(image_rels(&parts, 1), 2);
    let types = text(&parts, "[Content_Types].xml");
    assert!(types.contains(&format!(r#"PartName="/{svg}" ContentType="image/svg+xml""#)));
    assert_eq!(verify::package(&made.bytes).unwrap(), []);

    // 附给模型看的是 PNG 后备。
    let options = read::ReadOptions {
        scope: read::Scope {
            pages: Some("1".into()),
            ..Default::default()
        },
        images: true,
        ..Default::default()
    };
    let seen = doc.read(&options).unwrap();
    assert_eq!(seen.attachments.len(), 1);
    assert_eq!(seen.attachments[0].mime_type, "image/png");
}

#[test]
fn svg_with_scripts_keeps_only_the_bitmap() {
    let made = make(&["script.svg"]);
    let parts = unpack(&made.bytes);
    assert!(picture(&open(&made.bytes).deck().pages[0]).2.is_none());
    assert!(!parts.keys().any(|n| n.ends_with(".svg")));
    assert!(!text(&parts, "ppt/slides/slide1.xml").contains("extLst><a:ext uri=\"{96DAC541"));
    assert!(
        made.warnings
            .iter()
            .any(|w| w.contains("script.svg 没留矢量")),
        "{:?}",
        made.warnings
    );
}

#[test]
fn replacing_and_deleting_recycle_both_parts() {
    let first = make(&["diagram.svg", "diagram.svg", "photo.png"]).bytes;
    let old = {
        let doc = open(&first);
        let (_, png, svg, _) = picture(&doc.deck().pages[0]);
        [png, svg.unwrap()]
    };
    // 矢量换矢量、位图换矢量；另一页还用着旧的，留着。
    let made = edit(&first, json!([swap(1, "other.svg"), swap(3, "other.svg")])).unwrap();
    let parts = unpack(&made.bytes);
    let doc = open(&made.bytes);
    let (_, png, svg, _) = picture(&doc.deck().pages[0]);
    assert!(!old.contains(&png) && !old.contains(svg.as_ref().unwrap()));
    let third = picture(&doc.deck().pages[2]);
    assert_eq!((&third.1, &third.2), (&png, &svg));
    assert!(old.iter().all(|part| parts.contains_key(part)));
    assert_eq!((image_rels(&parts, 1), image_rels(&parts, 3)), (2, 2));
    for page in [1, 3] {
        let xml = text(&parts, &format!("ppt/slides/slide{page}.xml"));
        assert_eq!(xml.matches("svgBlip").count(), 1, "{xml}");
    }
    assert_eq!(verify::package(&made.bytes).unwrap(), []);

    // 最后一处也不用了：两个部件、两条关系一起走；换成位图的把扩展去掉。
    let made = edit(
        &made.bytes,
        json!([
            swap(1, "photo.png"),
            {"action": "delete", "page": 2, "id": "3", "expect": "图"},
            {"action": "replace", "page": 3, "id": "3", "expect": "图", "object": {"picture": {"src": "photo.webp", "alt": "图"}}}
        ]),
    )
    .unwrap();
    let parts = unpack(&made.bytes);
    let xml = text(&parts, "ppt/slides/slide1.xml");
    assert!(!xml.contains("svgBlip"), "{xml}");
    let tree = roxmltree::Document::parse(&xml).unwrap();
    let blip = tree.descendants().find(|n| n.has_tag_name("blip")).unwrap();
    assert!(!blip.has_children(), "{xml}");
    assert_eq!([1, 2, 3].map(|page| image_rels(&parts, page)), [1, 0, 1]);
    assert!(!parts.keys().any(|n| n.ends_with(".svg")));
    assert!(!parts.contains_key(&old[0]));
    let used: BTreeSet<_> = open(&made.bytes)
        .deck()
        .pages
        .iter()
        .flat_map(|p| &p.elements)
        .filter_map(|e| match &e.kind {
            Kind::Picture(p) => p.part.clone(),
            _ => None,
        })
        .collect();
    assert!(
        used.iter()
            .all(|p| media(&parts).contains(p.strip_prefix("ppt/media/").unwrap()))
    );
    assert_eq!(verify::package(&made.bytes).unwrap(), []);
}

#[test]
fn other_extensions_stay_when_the_vector_changes() {
    let mut parts = unpack(&make(&["photo.png"]).bytes);
    let xml = text(&parts, "ppt/slides/slide1.xml");
    let dpi = r#"<a:ext uri="{28A0092B-C50C-407E-A947-70E740481C1C}"><a14:useLocalDpi xmlns:a14="http://schemas.microsoft.com/office/drawing/2010/main" val="0"/></a:ext>"#;
    let at = xml.find("<a:blip ").unwrap();
    let end = at + xml[at..].find("/>").unwrap();
    let xml = format!(
        "{}><a:lum bright=\"1000\"/><a:extLst>{dpi}</a:extLst></a:blip>{}",
        &xml[..end],
        &xml[end + 2..]
    );
    parts.insert("ppt/slides/slide1.xml".into(), xml.into_bytes());
    let made = edit(&pack(&parts), json!([swap(1, "other.svg")])).unwrap();
    let xml = text(&unpack(&made.bytes), "ppt/slides/slide1.xml");
    assert!(
        xml.contains(dpi) && xml.contains("<a:lum") && xml.contains(VECTOR),
        "{xml}"
    );
    let made = edit(&made.bytes, json!([swap(1, "photo.png")])).unwrap();
    let xml = text(&unpack(&made.bytes), "ppt/slides/slide1.xml");
    assert!(
        xml.contains(dpi) && xml.contains("<a:lum") && !xml.contains(VECTOR),
        "{xml}"
    );
}

/// 以前放的照片和 PowerPoint 自己插的：字节躺着、对象转 90 度。换上来的图是正的，不能跟着转。
#[test]
fn a_photo_turned_by_its_object_is_replaced_upright() {
    let mut parts = unpack(&make(&["oriented-6.jpg"]).bytes);
    let (part, seen) = {
        let doc = open(&pack(&parts));
        let (_, part, _, frame) = picture(&doc.deck().pages[0]);
        (part, frame)
    };
    parts.insert(part, sample("oriented-6.jpg").unwrap());
    let xml = text(&parts, "ppt/slides/slide1.xml");
    let at = |f: &Frame| {
        format!(
            r#"><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/>"#,
            f.x, f.y, f.width, f.height
        )
    };
    let lying = Frame {
        x: seen.x + (seen.width - seen.height) / 2,
        y: seen.y + (seen.height - seen.width) / 2,
        width: seen.height,
        height: seen.width,
        ..seen
    };
    let turned = xml.replace(&at(&seen), &format!(r#" rot="5400000"{}"#, at(&lying)));
    assert_ne!(xml, turned);
    parts.insert("ppt/slides/slide1.xml".into(), turned.into_bytes());
    let source = pack(&parts);

    let near = |f: Frame| {
        assert_eq!(f.rotation, 0);
        for (a, b) in [
            (f.x, seen.x),
            (f.y, seen.y),
            (f.width, seen.width),
            (f.height, seen.height),
        ] {
            assert!((a - b).abs() <= 2, "{f:?} {seen:?}");
        }
    };
    for edits in [
        json!([swap(1, "oriented-6.jpg")]),
        json!([{"action": "replace", "page": 1, "id": "3", "expect": "图", "object": {"picture": {"src": "oriented-8.jpg", "alt": "图"}}}]),
    ] {
        let made = edit(&source, edits).unwrap();
        near(picture(&open(&made.bytes).deck().pages[0]).3);
    }
    // 只重摆、不换图的，还是靠对象转正。
    let made = edit(&source, json!([{"action": "edit", "page": 1, "id": "3", "expect": "图", "object": {"picture": {"fit": "contain"}}}])).unwrap();
    let f = picture(&open(&made.bytes).deck().pages[0]).3;
    assert_eq!(f.rotation, 5_400_000);
    assert!(
        (f.width - lying.width).abs() <= 2 && (f.height - lying.height).abs() <= 2,
        "{f:?}"
    );
}

/// PowerPoint 另存会重画后备的 PNG、补默认图片 DPI；换了矢量才是改动。
#[test]
fn a_redrawn_preview_is_not_an_edit() {
    let bytes = make(&["diagram.svg"]).bytes;
    let (_, png, svg, _) = picture(&open(&bytes).deck().pages[0]);
    let svg = svg.unwrap();
    let with = |part: &str, data: Vec<u8>| {
        let mut parts = unpack(&bytes);
        assert_ne!(parts.insert(part.into(), data), None);
        pack(&parts)
    };
    let same =
        |other: &[u8]| readback::same_content(&open(&bytes), &open(other), &Cancel::new()).unwrap();
    assert!(same(&with(&png, sample("photo.png").unwrap())));
    let changed = with(&svg, OTHER.into());
    assert!(!same(&changed));
    let found = readback::run(&open(&bytes), &open(&changed), &Cancel::new()).unwrap();
    assert!(
        !found.same_content && found.incomplete.is_empty(),
        "{:?}",
        found.incomplete
    );
}

#[test]
fn a_cancelled_picture_is_not_a_bad_picture() {
    let cancel = Cancel::new();
    let stop = |name: &str| {
        cancel.cancel();
        sample(name)
    };
    let spec: ObjectEdits = serde_json::from_value(json!({"edits": [
        {"action": "add", "page": 7, "object": {"box": [5, 5, 25, 25], "picture": {"src": "photo.webp", "alt": "图"}}}
    ]}))
    .unwrap();
    let e = change(&samples::report(), &spec, &stop, Limits::default(), &cancel).unwrap_err();
    assert_eq!(e.kind, "cancelled");
}
