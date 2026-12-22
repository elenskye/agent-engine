//! `excel_image` 收的别的格式（`docs/design.md` §8.5）：HEIC、WebP、TIFF、BMP 转成 PNG / JPEG，照片转正只转一次、
//! 显示大小照没缩过的像素，SVG 写成 PNG 后备加矢量两个部件，换图、删图时两个一起回收，取消，和核对查得出写坏的。
//!
//! 给真 Excel 看的两份（`for-excel.xlsx` 每种格式一张，`for-excel-edited.xlsx` 换过、删过）：
//! `ENGINE_IMAGE_LOCAL=<真实照片的文件夹> cargo test -p engine-excel --features samples --test image_formats -- --ignored`，
//! 写进 `samples/out/office-images/`。
#![cfg(feature = "samples")]

use engine_core::Cancel;
use engine_excel::edit::EditResult;
use engine_excel::image::{ImageInfo, ImageRequest, image, list};
use engine_excel::sheets::{self, SheetEdit};
use engine_excel::{Error, Open, samples, verify};
use engine_image::sniff::{self, Format};
use serde_json::json;
use std::io::{Cursor, Read};

const D1: &str = "xl/drawings/drawing1.xml";
const D1_RELS: &str = "xl/drawings/_rels/drawing1.xml.rels";
const TYPES: &str = "[Content_Types].xml";
const SVG_URI: &str = "{96DAC541-7B7A-43D3-8B79-37D633B846F1}";
const S: &str = "预算 表";

fn sample(name: &str) -> Vec<u8> {
    static ALL: std::sync::OnceLock<Vec<(String, Vec<u8>)>> = std::sync::OnceLock::new();
    ALL.get_or_init(engine_image::samples::generate)
        .iter()
        .find(|(n, _)| n == name)
        .unwrap_or_else(|| panic!("没有样本 {name}"))
        .1
        .clone()
}

/// 图标大小、宽高不是整数的 SVG。
const ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24.4" height="12.2"><path d="M0 0H24V12H0z" fill="#369"/></svg>"##;

fn open() -> Open<'static> {
    Open::new("表.xlsx")
}

fn req(v: serde_json::Value) -> ImageRequest {
    let mut r: ImageRequest = serde_json::from_value(v).unwrap();
    for path in r.paths() {
        let bytes = match path.as_str() {
            "icon.svg" => ICON.as_bytes().to_vec(),
            "logo.png" => samples::logo_png(),
            p => sample(p),
        };
        r.files.insert(path, Ok(bytes));
    }
    r
}

fn ok(source: &[u8], r: &ImageRequest) -> (Vec<u8>, EditResult) {
    let mut result = image(source, &open(), r).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    (result.bytes.take().unwrap(), result)
}

fn add(path: &str) -> ImageRequest {
    req(json!({ "add": [{ "sheet": S, "path": path, "at": "G2" }] }))
}

fn images(bytes: &[u8]) -> Vec<ImageInfo> {
    list(bytes, &open(), S).unwrap()
}

fn raw(bytes: &[u8], name: &str) -> Option<Vec<u8>> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut f = zip.by_name(name).ok()?;
    let mut b = vec![];
    f.read_to_end(&mut b).unwrap();
    Some(b)
}

fn part(bytes: &[u8], name: &str) -> String {
    String::from_utf8(raw(bytes, name).unwrap_or_else(|| panic!("没有 {name}"))).unwrap()
}

fn media(bytes: &[u8]) -> Vec<String> {
    let zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut all: Vec<String> = zip
        .file_names()
        .map(|n| n.unwrap().into_owned())
        .filter_map(|n| n.strip_prefix("xl/media/").map(String::from))
        .collect();
    all.sort();
    all
}

/// 换掉一个部件。
fn with(bytes: &[u8], name: &str, new: &[u8]) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let mut b = vec![];
        f.read_to_end(&mut b).unwrap();
        let n = f.name().unwrap().to_string();
        let b = if n == name { new.to_vec() } else { b };
        parts.push((n, b));
    }
    let refs: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    samples::zipped(&refs)
}

#[test]
fn other_bitmaps_are_converted_and_reported() {
    let budget = samples::budget_xlsx();
    for (name, label) in [
        ("photo.tiff", "TIFF"),
        ("photo.webp", "WebP"),
        ("photo.bmp", "BMP"),
    ] {
        let (out, result) = ok(&budget, &add(name));
        assert_eq!(
            result.preview,
            [format!(
                "表「{S}」插入图片「图片 1」：{label} 320×240 像素，从 G2 起，显示 320×240 像素"
            )]
        );
        assert_eq!(
            result.warnings,
            [format!("{name} 是 {label} 320×240，转成 JPEG 插入")]
        );
        assert_eq!(media(&out), ["image1.jpeg"]);
        assert!(
            part(&out, TYPES).contains("<Default Extension=\"jpeg\" ContentType=\"image/jpeg\"/>")
        );
        assert!(!part(&out, D1).contains("svgBlip"));
        let i = &images(&out)[0];
        assert_eq!((i.format.as_str(), i.width), ("jpeg", Some(320)));
    }
}

/// 左上角那块是红的：像素已经正了，方向标记也不再写。
#[track_caller]
fn upright(bytes: &[u8]) {
    let probe = sniff::probe(bytes).unwrap();
    assert_eq!((probe.orientation, probe.raw_size), (1, Some((480, 640))));
    let img = engine_image::decode::decode(bytes, &Cancel::new())
        .unwrap()
        .bitmap
        .image;
    let p = img.get_pixel(20, 20);
    assert!(p[0] > 200 && p[1] < 60 && p[2] < 60, "{p:?}");
}

#[test]
fn turned_photos_are_turned_once() {
    let budget = samples::budget_xlsx();
    let (out, result) = ok(&budget, &add("oriented-6.jpg"));
    assert!(
        result.preview[0].contains("显示 480×640"),
        "{:?}",
        result.preview
    );
    upright(&raw(&out, "xl/media/image1.jpeg").unwrap());
    // 不靠 `a:xfrm rot` 再转一次
    assert!(!part(&out, D1).contains("rot="));
}

/// 照片里的位置不进表格：插、换都一样，时间、机型照留，说一句；原样写进去的核对要拦下来。
#[test]
fn a_photo_goes_in_without_its_location() {
    let exif = |bytes: &[u8]| {
        let probe = sniff::probe(bytes).unwrap();
        engine_image::meta::read(bytes, &probe).exif.unwrap()
    };
    let budget = samples::budget_xlsx();
    let photo = sample("gps.jpg");
    let old = exif(&photo);
    assert!(old.gps.is_some() && old.body_serial);
    let (first, _) = ok(&budget, &add("photo.png"));
    let index = images(&first)[0].image;
    let swap = req(json!({ "replace": [{ "sheet": S, "image": index, "path": "gps.jpg" }] }));
    for (source, r) in [(&budget, add("gps.jpg")), (&first, swap)] {
        let (out, result) = ok(source, &r);
        assert_eq!(
            result.warnings,
            ["图片 gps.jpg：照片里的拍摄位置和设备序列号没带进文档"]
        );
        let name = media(&out).into_iter().find(|n| n.ends_with("jpeg"));
        let name = format!("xl/media/{}", name.unwrap());
        let new = exif(&raw(&out, &name).unwrap());
        assert!(new.gps.is_none() && !new.body_serial);
        assert_eq!(
            (new.taken, new.model),
            (old.taken.clone(), old.model.clone())
        );
        assert!(verify::images(source, &out, &r, &open()).is_ok());
        let leaked = with(&out, &name, &photo);
        assert!(verify::images(source, &leaked, &r, &open()).is_err());
    }
}

#[cfg(target_os = "macos")]
#[test]
fn portrait_heic_goes_in_upright() {
    let (out, result) = ok(&samples::budget_xlsx(), &add("portrait.heic"));
    assert!(
        result.preview[0].contains("HEIC 480×640 像素") && result.warnings[0].contains("转正"),
        "{result:?}"
    );
    let name = format!("xl/media/{}", media(&out)[0]);
    upright(&raw(&out, &name).unwrap());
}

#[test]
fn shrunk_pictures_keep_their_natural_size() {
    // 3000×2000 存成 TIFF：长边缩到 2400，显示大小照 3000×2000
    let mut tiff = b"II*\0".to_vec();
    let (w, h) = (3000u32, 2000u32);
    tiff.extend(8u32.to_le_bytes());
    let entries: [(u16, u16, u32); 9] = [
        (256, 4, w),
        (257, 4, h),
        (258, 3, 8),
        (259, 3, 1),
        (262, 3, 1),
        (273, 4, 8 + 2 + 9 * 12 + 4),
        (277, 3, 1),
        (278, 4, h),
        (279, 4, w * h),
    ];
    tiff.extend(9u16.to_le_bytes());
    for (tag, ty, v) in entries {
        tiff.extend(tag.to_le_bytes());
        tiff.extend(ty.to_le_bytes());
        tiff.extend(1u32.to_le_bytes());
        tiff.extend(v.to_le_bytes());
    }
    tiff.extend(0u32.to_le_bytes());
    tiff.extend((0..w * h).map(|i| (i % 251) as u8));
    let budget = samples::budget_xlsx();
    let mut r: ImageRequest = serde_json::from_value(json!({ "add": [
        { "sheet": S, "path": "big.tiff", "at": "G2" },
        { "sheet": S, "path": "big.tiff", "at": "G9", "width": 300 },
    ] }))
    .unwrap();
    r.files.insert("big.tiff".into(), Ok(tiff));
    let (out, result) = ok(&budget, &r);
    let all = images(&out);
    assert_eq!((all[0].width, all[0].height), (Some(2400), Some(1600)));
    assert_eq!(
        (all[0].shown_width, all[0].shown_height),
        (Some(3000), Some(2000))
    );
    assert_eq!(
        (all[1].shown_width, all[1].shown_height),
        (Some(300), Some(200))
    );
    assert_eq!(media(&out).len(), 1, "同一个文件只放一份");
    // 同一个文件用两次，转了什么只说一遍
    let said = |w: &&String| w.contains("缩到 2400×1600");
    assert_eq!(
        result.warnings.iter().filter(said).count(),
        1,
        "{:?}",
        result.warnings
    );
}

#[test]
fn svg_goes_in_as_a_picture_and_a_vector() {
    let budget = samples::budget_xlsx();
    let r = req(json!({ "add": [
        { "sheet": S, "path": "diagram.svg", "at": "G2" },
        { "sheet": S, "path": "diagram.svg", "at": "G20", "width": 160 },
        { "sheet": S, "path": "icon.svg", "at": "G30" },
        { "sheet": S, "path": "icon.svg", "at": "G40", "width": 500 },
    ] }));
    let (out, result) = ok(&budget, &r);
    assert!(
        result.preview[0].contains("SVG 320×160 像素") && result.preview[1].contains("160×80"),
        "{:?}",
        result.preview
    );
    assert!(result.warnings.is_empty(), "{:?}", result.warnings);
    // 图标自己的宽高取整成 24×12，比例照画出来的位图算
    assert!(
        result.preview[2].contains("显示 24×12") && result.preview[3].contains("显示 500×250"),
        "{:?}",
        result.preview
    );
    // 每个文件两个部件、两条关系，几处共用
    assert_eq!(
        media(&out),
        ["image1.png", "image2.svg", "image3.png", "image4.svg"]
    );
    let rels = part(&out, D1_RELS);
    assert_eq!(rels.matches("relationships/image\"").count(), 4);
    assert!(
        part(&out, TYPES).contains("<Default Extension=\"svg\" ContentType=\"image/svg+xml\"/>")
    );
    let d = part(&out, D1);
    assert_eq!(d.matches(&format!("<a:ext uri=\"{SVG_URI}\">")).count(), 4);
    let svg = part(&out, "xl/media/image2.svg");
    assert!(svg.contains("流程图") && svg.contains("linearGradient"));
    assert_eq!(
        sniff::image_format(&raw(&out, "xl/media/image1.png").unwrap()),
        Some(Format::Png)
    );
    let all = images(&out);
    assert!(all.iter().all(|i| i.format == "svg"));
}

#[test]
fn unsafe_svg_goes_in_as_a_picture_only() {
    let budget = samples::budget_xlsx();
    let (out, result) = ok(&budget, &add("script.svg"));
    assert_eq!(media(&out), ["image1.png"]);
    assert!(!part(&out, D1).contains("extLst"));
    assert!(
        result.warnings[0].starts_with("script.svg 没留矢量，只插画好的 PNG"),
        "{:?}",
        result.warnings
    );
    // 外部实体的整个拒绝
    let result = image(&budget, &open(), &add("entity.svg")).unwrap();
    assert!(result.bytes.is_none());
    assert!(
        result.rejected[0].contains("图片 entity.svg 插不了：SVG 带外部实体"),
        "{:?}",
        result.rejected
    );
}

#[test]
fn replacing_and_deleting_svg_takes_both_parts() {
    let budget = samples::budget_xlsx();
    let two = req(json!({ "add": [
        { "sheet": S, "path": "diagram.svg", "at": "G2" },
        { "sheet": S, "path": "diagram.svg", "at": "G20" },
    ] }));
    let (both, _) = ok(&budget, &two);
    let swap = |n: u32, path: &str, fit: &str| {
        req(json!({ "replace": [{ "sheet": S, "image": n, "path": path, "fit": fit }] }))
    };
    // 换掉一张：另一张还用着，两个部件都留
    let (out, result) = ok(&both, &swap(1, "logo.png", "ratio"));
    assert_eq!(media(&out), ["image1.png", "image2.svg", "image3.png"]);
    assert!(
        result.warnings.iter().any(|w| w.contains("SVG 去掉了")),
        "{:?}",
        result.warnings
    );
    assert_eq!(part(&out, D1).matches("svgBlip ").count(), 1);
    assert_eq!(images(&out)[0].shown_height, Some(107));
    // 另一张也换掉：两个部件、两条关系都回收
    let (out, _) = ok(&out, &swap(2, "logo.png", "box"));
    assert!(!media(&out).iter().any(|n| n.ends_with(".svg")));
    assert!(!part(&out, D1).contains("extLst"));
    assert_eq!(
        part(&out, D1_RELS).matches("relationships/image\"").count(),
        2
    );
    // 位图换成 SVG（原来没有扩展），再换成另一份 SVG：旧的两个都换掉，不说「只有 PNG」
    let (svg, _) = ok(&out, &swap(1, "icon.svg", "ratio"));
    assert_eq!(images(&svg)[0].format, "svg");
    assert_eq!(images(&svg)[0].shown_height, Some(160));
    let (again, result) = ok(&svg, &swap(1, "diagram.svg", "box"));
    assert!(
        !result.warnings.iter().any(|w| w.contains("去掉了")),
        "{:?}",
        result.warnings
    );
    assert_eq!(part(&again, D1).matches("svgBlip ").count(), 1);
    let vectors: Vec<String> = media(&again)
        .into_iter()
        .filter(|n| n.ends_with(".svg"))
        .collect();
    assert_eq!(vectors.len(), 1, "{:?}", media(&again));
    assert!(part(&again, &format!("xl/media/{}", vectors[0])).contains("流程图"));
    // 一批里删前面的、换后面的
    let (out, _) = ok(
        &both,
        &req(json!({
            "delete": [{ "sheet": S, "image": 1 }],
            "replace": [{ "sheet": S, "image": 2, "path": "icon.svg", "fit": "ratio" }]
        })),
    );
    assert_eq!(images(&out).len(), 1);
    assert_eq!(media(&out).len(), 2);
    // 删：先删一张都留着，删光两个都去掉
    let del = |n: u32| req(json!({ "delete": [{ "sheet": S, "image": n }] }));
    let (out, _) = ok(&both, &del(1));
    assert_eq!(media(&out), ["image1.png", "image2.svg"]);
    let (out, _) = ok(&out, &del(1));
    assert!(media(&out).is_empty());
}

/// `a:blip` 里原来就有别的扩展、别的子元素、空的 `extLst`：都留着，新扩展接在该在的地方。
#[test]
fn the_vector_joins_whatever_the_picture_already_has() {
    let g = samples::gallery_xlsx();
    let d = part(&g, D1);
    let blip = "r:embed=\"rId4\"/>";
    let dpi = "<a:ext uri=\"{28A0092B-C50C-407E-A947-70E740481C1C}\"/>";
    let r = req(json!({ "replace": [{ "sheet": "月度", "image": 2, "path": "diagram.svg" }] }));
    let ext = format!("<a:ext uri=\"{SVG_URI}\"><asvg:svgBlip ");
    for (inner, want) in [
        (
            format!("<a:extLst>{dpi}</a:extLst>"),
            format!("<a:extLst>{dpi}{ext}"),
        ),
        (
            "<a:grayscl/>".to_string(),
            format!("<a:grayscl/><a:extLst>{ext}"),
        ),
        ("<a:extLst/>".to_string(), format!("<a:extLst>{ext}")),
        (
            "<a:grayscl/><a:extLst></a:extLst>".to_string(),
            format!("<a:grayscl/><a:extLst>{ext}"),
        ),
    ] {
        let new = d.replacen(blip, &format!("r:embed=\"rId4\">{inner}</a:blip>"), 1);
        let (out, _) = ok(&with(&g, D1, new.as_bytes()), &r);
        let got = part(&out, D1);
        assert!(got.contains(&want), "{inner}: {got}");
    }
}

#[test]
fn copied_sheets_share_the_vector() {
    let (with_svg, _) = ok(&samples::budget_xlsx(), &add("diagram.svg"));
    let copy: SheetEdit =
        serde_json::from_value(json!({ "copy": [{ "sheet": S, "name": "副本" }] })).unwrap();
    let mut result = sheets::edit(&with_svg, &open(), &copy).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    let out = result.bytes.take().unwrap();
    assert_eq!(list(&out, &open(), "副本").unwrap()[0].format, "svg");
    // 删掉原表那张：副本还用着
    let (out, _) = ok(
        &out,
        &req(json!({ "delete": [{ "sheet": S, "image": 1 }] })),
    );
    assert_eq!(media(&out), ["image1.png", "image2.svg"]);
}

#[test]
fn cancelling_stops_the_conversion() {
    let cancel = Cancel::new();
    cancel.cancel();
    let budget = samples::budget_xlsx();
    let open = Open {
        cancel: Some(&cancel),
        ..Open::new("表.xlsx")
    };
    assert!(matches!(
        image(&budget, &open, &add("photo.webp")),
        Err(Error::Cancelled)
    ));
}

#[test]
fn verify_catches_broken_conversions() {
    let budget = samples::budget_xlsx();
    let r = req(json!({ "add": [
        { "sheet": S, "path": "diagram.svg", "at": "G2" },
        { "sheet": S, "path": "oriented-6.jpg", "at": "G20" },
    ] }));
    let (out, _) = ok(&budget, &r);
    assert_eq!(media(&out), ["image1.png", "image2.svg", "image3.jpeg"]);
    assert!(verify::images(&budget, &out, &r, &open()).is_ok());
    let svg = part(&out, "xl/media/image2.svg");
    let bad_svg = |inner: &str| {
        with(
            &out,
            "xl/media/image2.svg",
            svg.replacen("</svg>", &format!("{inner}</svg>"), 1)
                .as_bytes(),
        )
    };
    let swap = |name: &str, from: &str, to: &str| {
        let xml = part(&out, name);
        assert!(xml.contains(from), "{name} 里没有 {from}");
        with(&out, name, xml.replacen(from, to, 1).as_bytes())
    };
    let rels = part(&out, D1_RELS);
    assert!(rels.contains("image2.svg"));
    for (what, bad) in [
        ("脚本", bad_svg("<script>1</script>")),
        (
            "外链",
            bad_svg(r#"<use href="https://example.com/a.svg#b"/>"#),
        ),
        ("事件", bad_svg(r#"<g onload="x()"/>"#)),
        (
            "样式外链",
            bad_svg("<style>@import 'https://example.com/a.css';</style>"),
        ),
        (
            "样式 url",
            bad_svg(r#"<g style="fill:url(https://example.com/a)"/>"#),
        ),
        (
            "没转正的原图",
            with(&out, "xl/media/image3.jpeg", &sample("oriented-6.jpg")),
        ),
        (
            "转正了但标记没去",
            with(&out, "xl/media/image3.jpeg", &sample("oriented-3.jpg")),
        ),
        (
            "比例不对",
            with(&out, "xl/media/image3.jpeg", &sample("oriented-1.jpg")),
        ),
        ("SVG 的内容类型", swap(TYPES, "image/svg+xml", "image/png")),
        (
            "矢量的关系指着位图",
            swap(D1_RELS, "image2.svg", "image1.png"),
        ),
        ("扩展的 uri", swap(D1, SVG_URI, "{0}")),
        (
            "SVG 的显示大小",
            swap(D1, "cx=\"3048000\"", "cx=\"3067050\""),
        ),
    ] {
        assert!(
            verify::images(&budget, &bad, &r, &open()).is_err(),
            "{what}"
        );
    }
}

/// 带中文字、宽高写在根上的 SVG。
const TEXT_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="240" height="90"><rect x="2" y="2" width="236" height="86" rx="10" fill="#eef" stroke="#369" stroke-width="2"/><text x="120" y="52" text-anchor="middle" font-family="PingFang SC" font-size="22" fill="#123">普通矢量图 SVG</text></svg>"##;
/// 渐变加 `marker` 箭头。
const ARROW_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="240" height="90"><defs><linearGradient id="g"><stop stop-color="#fc6"/><stop offset="1" stop-color="#c36"/></linearGradient><marker id="m" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="6" markerHeight="6" orient="auto"><path d="M0 0L10 5L0 10z"/></marker></defs><rect x="10" y="20" width="80" height="50" fill="url(#g)"/><path d="M95 45H220" stroke="#000" stroke-width="3" marker-end="url(#m)"/></svg>"##;

#[test]
#[ignore = "给真 Excel 看的文件，要真实照片"]
fn files_for_the_real_excel() {
    let photos = std::path::PathBuf::from(std::env::var("ENGINE_IMAGE_LOCAL").unwrap());
    let dir = std::path::Path::new("samples/out/office-images");
    std::fs::create_dir_all(dir).unwrap();
    let heic = std::fs::read_dir(photos.join("heic"))
        .unwrap()
        .map(|e| std::fs::read(e.unwrap().path()).unwrap())
        .find(|b| {
            sniff::probe(b)
                .ok()
                .and_then(|p| p.size())
                .is_some_and(|(w, h)| h > w)
        })
        .unwrap_or_else(|| sample("portrait.heic"));
    let files: Vec<(&str, &str, Vec<u8>)> = vec![
        ("竖拍 HEIC", "竖拍.heic", heic),
        (
            "EXIF 方向 6 的 JPEG（红块在左上）",
            "方向6.jpg",
            sample("oriented-6.jpg"),
        ),
        ("WebP", "photo.webp", sample("photo.webp")),
        ("TIFF", "photo.tiff", sample("photo.tiff")),
        ("BMP", "photo.bmp", sample("photo.bmp")),
        ("普通 SVG", "文字.svg", TEXT_SVG.into()),
        ("渐变和 marker 箭头的 SVG", "箭头.svg", ARROW_SVG.into()),
        ("带脚本的 SVG（只剩 PNG）", "脚本.svg", sample("script.svg")),
        ("PNG（扩展名是 .jpg，原样插）", "豆包.jpg", {
            std::fs::read(photos.join("doubao/Doubao_1.jpg")).unwrap()
        }),
    ];
    const STEP: usize = 14;
    let mut rows: Vec<serde_json::Value> = vec![json!(["格式", "说明"])];
    for (label, name, _) in &files {
        rows.push(json!([name, label]));
        rows.extend((1..STEP).map(|_| json!(["", ""])));
    }
    let toolkit = engine_excel::tools::toolkit();
    let host = engine_core::call::LocalHost { yes: false };
    let cancel = Cancel::new();
    let mut made = toolkit
        .call(
            "excel_create",
            &json!({ "name": "图片", "sheets": [{ "name": S, "rows": rows }] }),
            &host.ctx(&cancel),
        )
        .unwrap();
    let engine_core::call::AttachmentContent::Bytes(start) =
        made.attachments.pop().unwrap().content
    else {
        panic!("应交回附件字节");
    };
    let request = |v: serde_json::Value| {
        let mut r: ImageRequest = serde_json::from_value(v).unwrap();
        for path in r.paths() {
            let bytes = &files.iter().find(|(_, n, _)| *n == path).unwrap().2;
            r.files.insert(path, Ok(bytes.clone()));
        }
        r
    };
    let adds: Vec<_> = files
        .iter()
        .enumerate()
        .map(|(k, (label, name, _))| {
            json!({ "sheet": S, "path": name, "at": format!("D{}", 2 + k * STEP), "height": 240, "alt": label })
        })
        .collect();
    let (first, result) = ok(&start, &request(json!({ "add": adds })));
    eprintln!(
        "{}\n{}\n{:?}",
        result.preview.join("\n"),
        result.warnings.join("\n"),
        media(&first)
    );
    std::fs::write(dir.join("for-excel.xlsx"), &first).unwrap();
    // 换：HEIC → 普通 SVG，普通 SVG → WebP，箭头 → HEIC；删：TIFF、带脚本的
    let (second, result) = ok(
        &first,
        &request(json!({
            "replace": [
                { "sheet": S, "image": 1, "path": "文字.svg", "fit": "ratio" },
                { "sheet": S, "image": 6, "path": "photo.webp", "fit": "ratio" },
                { "sheet": S, "image": 7, "path": "竖拍.heic", "fit": "ratio" },
            ],
            "delete": [{ "sheet": S, "image": 4 }, { "sheet": S, "image": 8 }],
        })),
    );
    eprintln!(
        "{}\n{}\n{:?}",
        result.preview.join("\n"),
        result.warnings.join("\n"),
        media(&second)
    );
    std::fs::write(dir.join("for-excel-edited.xlsx"), &second).unwrap();
}
