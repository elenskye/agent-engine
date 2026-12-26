//! 各种格式的图写进 .docx（`word_image`、`word_create`）：转格式、转正、SVG 的两个部件、换和删时两个部件都回收、
//! 转不了的点名拒绝。样本由 engine-image 生成。
//!
//! 给真 Word 看的两份（`#[ignore]`，不开 Word，只写文件）：
//! `ENGINE_WORD_PICTURES_OUT=<文件夹> ENGINE_IMAGE_REAL=<仓库>/local/image cargo test -p engine-word --features samples \
//!  --test pictures -- --ignored`

#![cfg(feature = "samples")]

use std::collections::BTreeMap;
use std::sync::OnceLock;

use engine_image::sniff::{self, Format};
use engine_word::create::{self, Options};
use engine_word::images::{self, Image, ImageApplied, ImageOp, OpKind};
use engine_word::neutral::{Block, Doc, Inline, Row};
use engine_word::package::Package;
use engine_word::{Cancel, Document, Error, samples};
use serde_json::json;

mod common;
use common::call;

const DOC: &str = "word/document.xml";
const RELS: &str = "word/_rels/document.xml.rels";
const BARS: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 160">
  <defs><linearGradient id="bar"><stop stop-color="#def"/><stop offset="1" stop-color="#69a"/></linearGradient></defs>
  <rect x="16" y="40" width="112" height="80" rx="8" fill="url(#bar)"/>
  <rect x="192" y="20" width="112" height="100" fill="url('#bar')"/>
</svg>"##;
/// 渐变加 `marker` 箭头，只给真 Word 看
const ARROW: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 160">
  <defs>
    <linearGradient id="g"><stop stop-color="#def"/><stop offset="1" stop-color="#69a"/></linearGradient>
    <marker id="m" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="8" markerHeight="8" orient="auto"><path d="M0 0 L10 5 L0 10 z" fill="#345"/></marker>
  </defs>
  <rect x="16" y="40" width="112" height="80" rx="8" fill="url(#g)"/>
  <path d="M132 80 H188" stroke="#345" stroke-width="3" marker-end="url(#m)"/>
  <rect x="192" y="40" width="112" height="80" rx="8" fill="url(#g)"/>
</svg>"##;

type Media = BTreeMap<String, Vec<u8>>;

fn media() -> &'static Media {
    static ALL: OnceLock<Media> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut all: Media = engine_image::samples::generate().into_iter().collect();
        all.extend(
            samples::sample_images()
                .into_iter()
                .map(|(n, b)| (n.to_string(), b)),
        );
        all.insert("bars.svg".into(), BARS.into());
        all.insert("arrow.svg".into(), ARROW.into());
        all
    })
}

fn sample_doc() -> Document {
    Document::open(&samples::build_image_doc().write().unwrap()).unwrap()
}

fn replace(index: usize, src: &str) -> ImageOp {
    ImageOp {
        op: Some(OpKind::Replace),
        index: Some(index),
        src: Some(src.into()),
        ..ImageOp::default()
    }
}

fn insert(para: usize, starts: &str, src: &str) -> ImageOp {
    ImageOp {
        op: Some(OpKind::Insert),
        para: Some(para),
        starts_with: Some(starts.into()),
        src: Some(src.into()),
        ..ImageOp::default()
    }
}

fn delete(index: usize) -> ImageOp {
    ImageOp {
        op: Some(OpKind::Delete),
        index: Some(index),
        ..ImageOp::default()
    }
}

fn run(doc: &Document, ops: &[ImageOp]) -> ImageApplied {
    let a = images::apply(doc, ops, media()).unwrap();
    assert!(a.rejected.is_empty(), "{:?}", a.rejected);
    a
}

fn open(bytes: &[u8]) -> (Vec<Image>, Package) {
    let doc = Document::open(bytes).unwrap();
    (images::list(&doc).unwrap().images, doc.into_package())
}

fn media_parts(pkg: &Package) -> Vec<String> {
    pkg.names()
        .into_iter()
        .filter(|n| n.contains("/media/"))
        .map(str::to_string)
        .collect()
}

fn part<'a>(pkg: &'a Package, name: &Option<String>) -> &'a [u8] {
    pkg.get(name.as_deref().unwrap()).unwrap()
}

/// 图上一点的颜色（0–1 的位置）
fn color(bytes: &[u8], x: f64, y: f64) -> [u8; 3] {
    let img = engine_image::decode::decode(bytes, &Cancel::new())
        .unwrap()
        .bitmap
        .image;
    let p = img.get_pixel(
        (f64::from(img.width()) * x) as u32,
        (f64::from(img.height()) * y) as u32,
    );
    [p[0], p[1], p[2]]
}

fn assert_close(a: [u8; 3], b: [u8; 3]) {
    assert!(
        a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 12),
        "{a:?} {b:?}"
    );
}

#[test]
fn every_format_goes_in_and_says_what_was_converted() {
    let mut cases = vec![
        ("photo.png", Format::Png, None),
        ("anim.gif", Format::Gif, None),
        ("photo.webp", Format::Jpeg, Some("WebP")),
        ("photo.tiff", Format::Jpeg, Some("TIFF")),
        ("photo.bmp", Format::Jpeg, Some("BMP")),
        ("diagram.svg", Format::Png, None),
    ];
    if cfg!(target_os = "macos") {
        cases.push(("portrait.heic", Format::Png, Some("HEIC")));
    }
    for (name, _, said) in cases {
        for op in [replace(2, name), insert(15, "结尾", name)] {
            let a = run(&sample_doc(), &[op]);
            let (list, pkg) = open(&a.bytes);
            let got = &list[a.changed[0].index - 1];
            let bytes = part(&pkg, &got.part);
            let head = sniff::probe(bytes).unwrap();
            assert!(
                matches!(head.format, Format::Png | Format::Jpeg | Format::Gif),
                "{name}"
            );
            assert_eq!(head.orientation, 1, "{name}");
            assert_eq!(got.svg.is_some(), name.ends_with(".svg"), "{name}");
            match said {
                Some(kind) => assert!(
                    a.warnings
                        .iter()
                        .any(|w| w.contains(name) && w.contains(kind)),
                    "{name} {:?}",
                    a.warnings
                ),
                None if got.svg.is_none() => assert_eq!(bytes, media()[name], "{name}"),
                None => {}
            }
        }
    }
}

#[test]
fn photos_are_turned_upright_once() {
    let mut names = vec!["oriented-6.jpg"];
    if cfg!(target_os = "macos") {
        names.push("portrait.heic");
    }
    for name in names {
        let a = run(&sample_doc(), &[insert(15, "结尾", name)]);
        let (list, pkg) = open(&a.bytes);
        let got = &list[a.changed[0].index - 1];
        assert_eq!(got.pixels, Some([480, 640]), "{name}");
        // 竖的：96 DPI 的 480×640
        assert_eq!((got.width_cm, got.height_cm), (12.7, 16.93), "{name}");
        let bytes = part(&pkg, &got.part);
        assert_eq!(sniff::probe(bytes).unwrap().orientation, 1);
        assert_close(color(bytes, 0.1, 0.1), [220, 30, 30]);
        assert_close(color(bytes, 0.9, 0.1), [30, 160, 40]);
        assert_close(color(bytes, 0.1, 0.9), [30, 60, 210]);
        assert!(
            a.warnings.iter().any(|w| w.contains("转正")),
            "{:?}",
            a.warnings
        );
        // 没有另外转的写法
        let xml = pkg.get_str(DOC).unwrap();
        assert!(!xml.contains(" rot="), "{name}");
    }
    // Pith 照 `probe` 的宽高排版：也是转正以后的
    assert_eq!(
        images::probe(&media()["oriented-6.jpg"]).pixels,
        Some((480, 640))
    );
}

/// 照片里的位置不进文档：换、插、生成都一样，时间、机型照留，说一句
#[test]
fn a_photo_goes_in_without_its_location() {
    let exif = |bytes: &[u8]| {
        let probe = sniff::probe(bytes).unwrap();
        engine_image::meta::read(bytes, &probe).exif.unwrap()
    };
    let old = exif(&media()["gps.jpg"]);
    assert!(old.gps.is_some() && old.body_serial);
    let made = create::docx(
        &pictures(&["gps.jpg", "photo.png"]),
        &Options {
            media: media().clone(),
            ..Default::default()
        },
    )
    .unwrap();
    let edited = [replace(2, "gps.jpg"), insert(15, "结尾", "gps.jpg")]
        .map(|op| run(&sample_doc(), &[op]))
        .map(|a| (a.changed[0].index, a.bytes, a.warnings));
    for (index, bytes, said) in edited.into_iter().chain([(1, made.bytes, made.warnings)]) {
        let (list, pkg) = open(&bytes);
        let new = exif(part(&pkg, &list[index - 1].part));
        assert!(new.gps.is_none() && !new.body_serial);
        assert_eq!((&new.taken, &new.model), (&old.taken, &old.model));
        let told = said.iter().filter(|w| w.contains("拍摄位置")).count();
        assert_eq!(told, 1, "{said:?}");
    }
}

#[test]
fn svg_is_written_as_a_png_and_a_vector() {
    for (name, needle) in [("diagram.svg", "流程图"), ("bars.svg", "#bar")] {
        let a = run(&sample_doc(), &[insert(15, "结尾", name)]);
        assert!(a.warnings.is_empty(), "{:?}", a.warnings);
        let (list, pkg) = open(&a.bytes);
        let got = &list[a.changed[0].index - 1];
        assert_eq!(got.format, "png");
        // 自己的宽高 320×160，96 DPI
        assert_eq!((got.width_cm, got.height_cm), (8.47, 4.23));
        let (png, svg) = (got.part.clone().unwrap(), got.svg.clone().unwrap());
        assert!(png.ends_with(".png") && svg.ends_with(".svg"));
        assert!(
            pkg.get_str(&svg).unwrap().contains(needle),
            "{name} 的矢量里要有 {needle}"
        );
        assert!(a.parts.contains(&png) && a.parts.contains(&svg));
        // 照 Office 的写法
        let rels = pkg.get_str(RELS).unwrap();
        let rid = |part: &str| {
            let target = part.strip_prefix("word/").unwrap();
            let rel = rels
                .split("<Relationship ")
                .find(|r| r.contains(&format!(r#"Target="{target}""#)))
                .unwrap();
            assert!(rel.contains(r#"relationships/image""#), "{rel}");
            let id = rel.split(r#"Id=""#).nth(1).unwrap();
            id.split('"').next().unwrap().to_string()
        };
        let want = format!(
            r#"<a:blip r:embed="{}"><a:extLst><a:ext uri="{{96DAC541-7B7A-43D3-8B79-37D633B846F1}}"><asvg:svgBlip xmlns:asvg="http://schemas.microsoft.com/office/drawing/2016/SVG/main" r:embed="{}"/></a:ext></a:extLst></a:blip>"#,
            rid(&png),
            rid(&svg)
        );
        assert!(pkg.get_str(DOC).unwrap().contains(&want), "{want}");
        assert!(
            pkg.get_str("[Content_Types].xml")
                .unwrap()
                .contains(r#"<Default Extension="svg" ContentType="image/svg+xml"/>"#)
        );
        assert!(
            images::line(got).contains("带 SVG 矢量"),
            "{}",
            images::line(got)
        );
    }
}

#[test]
fn unsafe_svg_keeps_only_the_drawn_png() {
    let a = run(&sample_doc(), &[insert(15, "结尾", "script.svg")]);
    let (list, pkg) = open(&a.bytes);
    let got = &list[a.changed[0].index - 1];
    assert_eq!((got.format.as_str(), &got.svg), ("png", &None));
    assert!(!media_parts(&pkg).iter().any(|n| n.ends_with(".svg")));
    assert!(!pkg.get_str(DOC).unwrap().contains("svgBlip"));
    assert!(
        a.warnings.iter().any(|w| w.contains("script.svg 没留矢量")),
        "{:?}",
        a.warnings
    );
}

#[test]
fn replacing_and_deleting_svg_recycles_both_parts() {
    let before = media_parts(&samples::build_image_doc());
    // 浮动图换成 SVG：旧的那张没人用了
    let a = run(&sample_doc(), &[replace(2, "diagram.svg")]);
    let doc = Document::open(&a.bytes).unwrap();
    let (list, pkg) = open(&a.bytes);
    let (png, svg) = (list[1].part.clone().unwrap(), list[1].svg.clone().unwrap());
    assert_eq!(media_parts(&pkg).len(), before.len() + 1);

    // SVG 换 SVG：两个部件都是新的
    let b = run(&doc, &[replace(2, "bars.svg")]);
    let (list, pkg) = open(&b.bytes);
    let vector = part(&pkg, &list[1].svg);
    assert!(String::from_utf8_lossy(vector).contains("bar"));
    assert_eq!(media_parts(&pkg).len(), before.len() + 1);
    assert_eq!(pkg.get_str(DOC).unwrap().matches("svgBlip").count(), 1);
    assert!(b.warnings.is_empty() || !b.warnings.iter().any(|w| w.contains("SVG 版本")));

    // 换成 PNG：扩展、两个旧部件、两条关系都没了
    let c = run(&doc, &[replace(2, "wide.png")]);
    let (list, pkg) = open(&c.bytes);
    assert_eq!(list[1].svg, None);
    assert!(!pkg.get_str(DOC).unwrap().contains("svgBlip"));
    assert!(pkg.get(&png).is_none() || part(&pkg, &list[1].part) == media()["wide.png"]);
    assert!(pkg.get(&svg).is_none());
    assert!(!pkg.get_str(RELS).unwrap().contains(".svg"));
    assert_eq!(media_parts(&pkg).len(), before.len());
    assert!(
        c.warnings.iter().any(|w| w.contains("SVG 版本去掉了")),
        "{:?}",
        c.warnings
    );

    // 删掉：两个部件、两条关系都没了
    let d = run(&doc, &[delete(2)]);
    let pkg = open(&d.bytes).1;
    assert!(pkg.get(&png).is_none() && pkg.get(&svg).is_none());
    let rels = pkg.get_str(RELS).unwrap();
    assert!(!rels.contains(png.strip_prefix("word/").unwrap()) && !rels.contains(".svg"));
    assert!(d.parts.contains(&png) && d.parts.contains(&svg));
}

#[test]
fn a_shared_vector_stays_while_someone_uses_it() {
    // 第 1 张换成 SVG，第 3 张（表格里的）也指同一对关系
    let a = run(&sample_doc(), &[replace(1, "diagram.svg")]);
    let (list, mut pkg) = open(&a.bytes);
    let (png, svg) = (list[0].part.clone().unwrap(), list[0].svg.clone().unwrap());
    let xml = pkg.get_str(DOC).unwrap();
    let start = xml.find("<a:blip ").unwrap();
    let end = start + xml[start..].find("</a:blip>").unwrap() + "</a:blip>".len();
    let blip = xml[start..end].to_string();
    let cell = xml.find("<w:tbl>").unwrap();
    let old = r#"<a:blip r:embed="rIdPng"/>"#;
    let xml = format!("{}{}", &xml[..cell], xml[cell..].replacen(old, &blip, 1));
    pkg.set(DOC, xml.into_bytes());
    let doc = Document::open(&pkg.write().unwrap()).unwrap();
    assert!(images::list(&doc).unwrap().images[2].shared);
    for ops in [vec![delete(1)], vec![replace(1, "wide.png")]] {
        let pkg = open(&run(&doc, &ops).bytes).1;
        assert!(pkg.get(&png).is_some() && pkg.get(&svg).is_some());
        assert!(pkg.get_str(RELS).unwrap().contains(".svg"));
    }
    // 两处都不用了才删
    let pkg = open(&run(&doc, &[delete(1), delete(3)]).bytes).1;
    assert!(pkg.get(&png).is_none() && pkg.get(&svg).is_none());
}

#[test]
fn text_box_and_header_pictures_take_svg_too() {
    let a = run(
        &sample_doc(),
        &[replace(7, "diagram.svg"), replace(8, "bars.svg")],
    );
    let (list, pkg) = open(&a.bytes);
    assert!(list[6].svg.is_some() && list[7].svg.is_some());
    // 兼容副本里的那一份也换了
    let xml = pkg.get_str(DOC).unwrap();
    let fallback = &xml[xml.find("<mc:Fallback>").unwrap()..];
    assert!(fallback[..fallback.find("</mc:Fallback>").unwrap()].contains("svgBlip"));
    let rels = pkg.get_str("word/_rels/header1.xml.rels").unwrap();
    assert!(rels.contains(".svg") && !rels.contains("rIdHdrPng"));
}

#[test]
fn what_cannot_be_converted_is_named() {
    let mut m = media().clone();
    let mut emf = vec![0; 100];
    emf[0] = 1;
    emf[40..44].copy_from_slice(b" EMF");
    m.insert("a/图.emf".into(), emf);
    m.insert("b.wmf".into(), vec![0xD7, 0xCD, 0xC6, 0x9A, 0, 0, 0, 0]);
    m.insert("c.pdf".into(), b"%PDF-1.7\n".to_vec());
    m.insert("cut.webp".into(), m["photo.webp"][..40].to_vec());
    let names = ["a/图.emf", "b.wmf", "c.pdf", "entity.svg", "cut.webp"];
    let ops: Vec<ImageOp> = names.iter().map(|n| insert(15, "结尾", n)).collect();
    let a = images::apply(&sample_doc(), &ops, &m).unwrap();
    assert!(a.changed.is_empty() && a.bytes.is_empty());
    let why: Vec<&str> = a.rejected.iter().map(|r| r.why.as_str()).collect();
    assert!(a.rejected.iter().all(|r| r.kind == "bad_image"), "{why:?}");
    for (w, said) in why.iter().zip([
        "图片「图.emf」是 EMF，",
        "图片「b.wmf」是 WMF，",
        "图片「c.pdf」是 PDF，",
        "图片「entity.svg」用不了：",
        "图片「cut.webp」用不了：",
    ]) {
        assert!(w.starts_with(said), "{w}");
    }
    // 生成也一样
    let e = create::docx(
        &pictures(&["a/图.emf"]),
        &Options {
            media: m,
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(
        matches!(&e, Error::BadDoc(why) if why.contains("是 EMF")),
        "{e:?}"
    );
}

#[test]
fn a_cancelled_conversion_stops_the_whole_call() {
    let cancel = Cancel::new();
    cancel.cancel();
    let e = images::apply_cancellable(
        &sample_doc(),
        &[insert(15, "结尾", "photo.webp")],
        media(),
        &cancel,
    )
    .unwrap_err();
    assert_eq!(e.kind(), "cancelled");
}

fn picture(src: &str) -> Block {
    Block::Picture {
        src: src.into(),
        width_pt: 120.0,
        height_pt: 60.0,
        caption: Some(src.into()),
        alt: Some(format!("{src} 的说明")),
    }
}

fn pictures(names: &[&str]) -> Doc {
    Doc {
        blocks: names.iter().map(|n| picture(n)).collect(),
        ..Doc::default()
    }
}

#[test]
fn create_takes_every_format_wherever_a_picture_can_be() {
    let small = |src: &str| Inline::Picture {
        src: src.into(),
        width_pt: 20.0,
        height_pt: 10.0,
    };
    let mut doc = pictures(&["diagram.svg", "oriented-6.jpg", "photo.webp", "wide.png"]);
    doc.blocks.push(Block::Para {
        inlines: vec![
            Inline::text("脚注里也有图"),
            Inline::Footnote {
                inlines: vec![small("bars.svg")],
            },
        ],
        align: None,
        bookmark: None,
    });
    doc.blocks.push(Block::Table {
        head: None,
        rows: vec![Row {
            cells: vec![vec![small("diagram.svg")], vec![small("photo.bmp")]],
            bookmark: None,
        }],
    });
    let made = create::docx(
        &doc,
        &Options {
            media: media().clone(),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(made.pictures, 7);
    let said = made.warnings.join("\n");
    assert!(
        said.contains("oriented-6.jpg")
            && said.contains("photo.webp")
            && !said.contains("wide.png"),
        "{said}"
    );
    let (list, pkg) = open(&made.bytes);
    let vector: Vec<bool> = list.iter().map(|i| i.svg.is_some()).collect();
    assert_eq!(vector, [true, false, false, false, true, false, true]);
    assert_eq!(list[1].pixels, Some([480, 640]));
    assert_eq!(list[1].alt.as_deref(), Some("oriented-6.jpg 的说明"));
    assert_eq!(part(&pkg, &list[3].part), media()["wide.png"]);
    // 同一张用两处只存一份
    assert_eq!((&list[0].part, &list[0].svg), (&list[4].part, &list[4].svg));
    assert_eq!(media_parts(&pkg).len(), 6 + 2);
    assert!(
        pkg.get_str("word/_rels/footnotes.xml.rels")
            .unwrap()
            .contains(".svg")
    );
}

#[test]
fn tools_report_conversions() {
    let dir = std::env::temp_dir().join(format!("engine-word-pictures-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let save = |name: &str, bytes: &[u8]| {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path.to_str().unwrap().to_string()
    };
    let doc = save("图.docx", &samples::build_image_doc().write().unwrap());
    let webp = save("photo.webp", &media()["photo.webp"]);
    let svg = save("script.svg", &media()["script.svg"]);
    let out = call(
        "word_image",
        json!({ "file": doc, "ops": [{ "op": "replace", "image": 1, "src": webp }] }),
    )
    .unwrap();
    assert!(
        out.text.contains("提醒：photo.webp 是 WebP 320×240"),
        "{}",
        out.text
    );
    let made = call(
        "word_create",
        json!({ "doc": { "title": "图", "blocks": [
            { "type": "picture", "src": svg, "width_pt": 100, "height_pt": 100 },
            { "type": "para", "inlines": [{ "type": "text", "text": "完" }] }
        ] } }),
    )
    .unwrap();
    assert!(
        made.text.contains("提醒：script.svg 没留矢量") && !made.text.contains("处公式没写成"),
        "{}",
        made.text
    );
    assert_eq!(made.data["warnings"].as_array().unwrap().len(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// 给真 Word 打开看的：一份新插的、一份生成的、一份换过删过的
#[test]
#[ignore = "写文件给真 Word 看，要真实样本"]
fn files_for_real_word() {
    let out = std::path::PathBuf::from(std::env::var("ENGINE_WORD_PICTURES_OUT").unwrap());
    let real = std::path::PathBuf::from(std::env::var("ENGINE_IMAGE_REAL").unwrap());
    std::fs::create_dir_all(&out).unwrap();
    let mut m = media().clone();
    for (name, path) in [
        ("iphone.heic", "samples/heic/iphone_15_pro.heic"),
        ("doubao.jpg", "samples/doubao/Doubao_1.jpg"),
        ("sample1.webp", "samples/c2pa/sample1.webp"),
        ("sample1.avif", "samples/c2pa/sample1.avif"),
    ] {
        m.insert(name.into(), std::fs::read(real.join(path)).unwrap());
    }
    let order = [
        "portrait.heic",
        "iphone.heic",
        "oriented-6.jpg",
        "photo.webp",
        "sample1.webp",
        "photo.tiff",
        "photo.bmp",
        "sample1.avif",
        "doubao.jpg",
        "diagram.svg",
        "arrow.svg",
        "script.svg",
    ];
    // 1：往空文档里依次插，带图题
    let mut doc = Document::open(
        &create::docx(
            &Doc {
                title: "各种格式的图".into(),
                blocks: vec![Block::Para {
                    inlines: vec![Inline::text("开头的一段。")],
                    align: None,
                    bookmark: None,
                }],
                ..Doc::default()
            },
            &Options::default(),
        )
        .unwrap()
        .bytes,
    )
    .unwrap();
    let mut last = Vec::new();
    for (i, name) in order.iter().enumerate() {
        let (para, starts) = if i == 0 {
            (2, "开头".to_string())
        } else {
            (2 + 2 * i, format!("图 {i}"))
        };
        let mut op = insert(para, &starts, name);
        op.caption = Some((*name).into());
        op.width_cm = Some(8.0);
        let a = images::apply(&doc, &[op], &m).unwrap();
        assert!(a.rejected.is_empty(), "{name} {:?}", a.rejected);
        println!("{name}: {} {:?}", a.changed[0].label, a.warnings);
        doc = Document::open(&a.bytes).unwrap();
        last = a.bytes;
    }
    std::fs::write(out.join("1-插入.docx"), &last).unwrap();
    // 2：生成，表格和脚注里也有
    let mut made = pictures(&order);
    made.title = "生成的".into();
    for b in &mut made.blocks {
        let Block::Picture {
            src,
            width_pt,
            height_pt,
            ..
        } = b
        else {
            unreachable!()
        };
        let p = engine_image::office::prepare(
            &m[src.as_str()],
            src,
            &Default::default(),
            &Cancel::new(),
        )
        .unwrap();
        *width_pt = 200.0;
        *height_pt = 200.0 * p.natural_inches.1 / p.natural_inches.0;
    }
    made.blocks.push(Block::Para {
        inlines: vec![
            Inline::text("脚注里也有一张 SVG"),
            Inline::Footnote {
                inlines: vec![Inline::Picture {
                    src: "arrow.svg".into(),
                    width_pt: 60.0,
                    height_pt: 30.0,
                }],
            },
        ],
        align: None,
        bookmark: None,
    });
    let made = create::docx(
        &made,
        &Options {
            media: m.clone(),
            ..Default::default()
        },
    )
    .unwrap();
    std::fs::write(out.join("2-生成.docx"), &made.bytes).unwrap();
    // 3：已有的文档：先把几张换成 SVG，再换、再删
    let first = run(
        &sample_doc(),
        &[
            replace(1, "diagram.svg"),
            replace(2, "arrow.svg"),
            replace(6, "diagram.svg"),
            replace(7, "arrow.svg"),
            replace(8, "diagram.svg"),
        ],
    );
    std::fs::write(out.join("3-换成SVG.docx"), &first.bytes).unwrap();
    let second = images::apply(
        &Document::open(&first.bytes).unwrap(),
        &[
            replace(1, "iphone.heic"),
            replace(2, "diagram.svg"),
            delete(4),
            delete(6),
        ],
        &m,
    )
    .unwrap();
    assert!(second.rejected.is_empty(), "{:?}", second.rejected);
    println!("{:?}", second.warnings);
    std::fs::write(out.join("4-再换再删.docx"), &second.bytes).unwrap();
}
