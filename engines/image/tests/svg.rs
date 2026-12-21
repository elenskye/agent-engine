//! SVG 解析关、矢量关、栅格化和工具例子。
use engine_image::{
    Cancel, Error, samples,
    svg::{self, RenderOptions},
};
use resvg::tiny_skia::Pixmap;

fn sample(name: &str) -> Vec<u8> {
    static SAMPLES: std::sync::OnceLock<Vec<(String, Vec<u8>)>> = std::sync::OnceLock::new();
    SAMPLES
        .get_or_init(samples::generate)
        .iter()
        .find(|(n, _)| n == name)
        .unwrap()
        .1
        .clone()
}

fn render(name: &str, options: &RenderOptions) -> svg::Rendered {
    svg::render(&sample(name), options, &Cancel::new()).unwrap()
}

#[test]
fn vector_and_fonts() {
    let checked = svg::check(&sample("diagram.svg")).unwrap();
    assert!(svg::vector_check(&checked).0.is_empty());
    let result = render(
        "diagram.svg",
        &RenderOptions {
            width: Some(640),
            ..Default::default()
        },
    );
    assert_eq!((result.width, result.height), (640, 320));
    let png = Pixmap::decode_png(&result.png).unwrap();
    #[cfg(target_os = "macos")]
    {
        assert!(
            result
                .fonts
                .iter()
                .any(|name| ["PingFang SC", "Hiragino Sans GB", "Songti SC"]
                    .contains(&name.as_str())),
            "{:?}",
            result.fonts
        );
        assert!(
            result.missing_fonts.is_empty(),
            "{:?}",
            result.missing_fonts
        );
        assert!((20..80).any(|y| (20..450).any(|x| png.pixel(x, y).unwrap().alpha() != 0)));
    }
    assert!(png.pixel(40, 160).unwrap().alpha() > 0);
    let missing = render("missing-font.svg", &RenderOptions::default());
    assert!(missing.missing_fonts.contains(&"NoSuchFont123".into()));
}

#[test]
fn external_resources_are_ignored() {
    let checked = svg::check(&sample("script.svg")).unwrap();
    let (blocked, _) = svg::vector_check(&checked);
    for expected in [
        "script",
        "onload",
        "foreignObject",
        "example.com",
        "本机文件",
        "@import",
    ] {
        assert!(
            blocked.iter().any(|b| b.reason.contains(expected)),
            "{expected}: {blocked:?}"
        );
    }
    // 真实 PNG 和 SVG 放在同一目录；相对路径也不可取。
    let mut file = engine_core::call::NamedTempFile::new_in(".").unwrap();
    let mut red = Pixmap::new(10, 10).unwrap();
    red.fill(resvg::tiny_skia::Color::from_rgba8(255, 0, 0, 255));
    std::io::Write::write_all(&mut file, &red.encode_png().unwrap()).unwrap();
    let path = file.path().canonicalize().unwrap();
    let source = String::from_utf8(sample("script.svg"))
        .unwrap()
        .replace("text.png", path.file_name().unwrap().to_str().unwrap());
    let mut svg_file = engine_core::call::NamedTempFile::new_in(".").unwrap();
    std::io::Write::write_all(&mut svg_file, source.as_bytes()).unwrap();
    // 加一处绝对路径，验证即使资源可直接找到也不会读取。
    let source = source.replace("https://example.com/x.png", path.to_str().unwrap());
    let result = svg::render(source.as_bytes(), &RenderOptions::default(), &Cancel::new()).unwrap();
    let png = Pixmap::decode_png(&result.png).unwrap();
    assert_eq!(png.pixel(15, 15).unwrap().alpha(), 0);
    assert_eq!(png.pixel(45, 15).unwrap().alpha(), 0);
    assert_eq!(png.pixel(50, 90).unwrap().red(), 255);
    assert!(
        result
            .blocked
            .iter()
            .filter(|b| b.reason.contains("本机文件"))
            .count()
            >= 2
    );
    let external = render("script.svg", &RenderOptions::default());
    assert!(
        external
            .blocked
            .iter()
            .any(|b| b.reason.contains("example.com"))
    );
    let data = render("data-image.svg", &RenderOptions::default());
    assert!(data.blocked.is_empty(), "{:?}", data.blocked);
    let pixel = Pixmap::decode_png(&data.png)
        .unwrap()
        .pixel(10, 10)
        .unwrap();
    assert_eq!(pixel.red(), 255);
    assert_eq!(pixel.alpha(), 255);
}

#[test]
fn errors_and_limits() {
    assert!(matches!(svg::check(b"hello"), Err(Error::NotImage)));
    assert!(matches!(svg::check(b"<html/>"), Err(Error::NotImage)));
    assert!(matches!(svg::check(b"<svg>"), Err(Error::UnsafeSvg(_))));
    assert!(matches!(
        svg::check(&sample("entity.svg")),
        Err(Error::UnsafeSvg(_))
    ));
    assert!(matches!(
        svg::check(&sample("laughs.svg")),
        Err(Error::UnsafeSvg(_))
    ));
    assert!(matches!(
        svg::check(&sample("deep.svg")),
        Err(Error::TooLarge(_))
    ));
    // 外部 DTD 不取、照常画（只拒外部实体）
    assert!(svg::check(b"<!DOCTYPE svg SYSTEM 'example.dtd'><svg/>").is_ok());
    assert!(
        svg::check(b"<!DOCTYPE svg [<!ENTITY label 'hello'>]><svg><text>&label;</text></svg>")
            .is_ok()
    );
    let huge = sample("huge.svg");
    assert!(matches!(
        svg::render(&huge, &RenderOptions::default(), &Cancel::new()),
        Err(Error::TooLarge(_))
    ));
    let reduced = render(
        "huge.svg",
        &RenderOptions {
            width: Some(800),
            ..Default::default()
        },
    );
    assert_eq!((reduced.width, reduced.height), (800, 800));
    for options in [
        RenderOptions {
            width: Some(10),
            height: Some(10),
            ..Default::default()
        },
        RenderOptions {
            width: Some(10),
            dpi: Some(96.),
            ..Default::default()
        },
        RenderOptions {
            height: Some(10),
            dpi: Some(96.),
            ..Default::default()
        },
        RenderOptions {
            background: Some("red".into()),
            ..Default::default()
        },
    ] {
        assert!(matches!(
            svg::render(&huge, &options, &Cancel::new()),
            Err(Error::BadArgs(_))
        ));
    }
    let cancel = Cancel::new();
    cancel.cancel();
    assert!(matches!(
        svg::render(&huge, &RenderOptions::default(), &cancel),
        Err(Error::Cancelled)
    ));
}

#[test]
fn dpi_background_and_animation() {
    let result = render(
        "diagram.svg",
        &RenderOptions {
            dpi: Some(192.),
            background: Some("#123".into()),
            ..Default::default()
        },
    );
    assert_eq!((result.width, result.height), (640, 320));
    let pixel = Pixmap::decode_png(&result.png)
        .unwrap()
        .pixel(0, 0)
        .unwrap();
    assert_eq!(
        (pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()),
        (17, 34, 51, 255)
    );
    let anim = render("anim.svg", &RenderOptions::default());
    assert!(anim.blocked.is_empty());
    assert!(
        anim.unsupported_features
            .iter()
            .any(|s| s.contains("animate"))
    );
}

#[test]
fn tool_examples() {
    let dir = engine_core::call::NamedTempFile::new().unwrap();
    let folder = dir.path().with_extension("samples");
    samples::write_all(&folder).unwrap();
    let host = engine_core::call::LocalHost { yes: false };
    let cancel = Cancel::new();
    let toolkit = engine_image::tools::toolkit();
    let spec = toolkit
        .manifest()
        .iter()
        .find(|tool| tool.name == "image_render_svg")
        .unwrap();
    for example in &spec.examples {
        let mut args = example.args.clone();
        let name = args["file"].as_str().unwrap().rsplit('/').next().unwrap();
        args["file"] = serde_json::json!(folder.join(name));
        let output = toolkit.call(&spec.name, &args, &host.ctx(&cancel));
        if let Some(error) = &example.expect.error {
            assert_eq!(&output.unwrap_err().kind, error);
        } else {
            let output = output.unwrap();
            for (key, value) in example.expect.data.as_ref().unwrap() {
                assert_eq!(&output.data[key], value);
            }
            assert_eq!(output.attachments.len(), 1);
        }
    }
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn svgz_and_reference_checks() {
    // gzip 压缩的 2×3 SVG。
    let gzip = [
        31, 139, 8, 0, 0, 0, 0, 0, 2, 255, 179, 41, 46, 75, 87, 168, 200, 205, 201, 43, 182, 85,
        202, 40, 41, 41, 176, 210, 215, 47, 47, 47, 215, 43, 55, 214, 203, 47, 74, 215, 55, 50, 48,
        48, 208, 7, 170, 80, 82, 40, 203, 76, 45, 119, 202, 175, 176, 85, 50, 80, 48, 80, 48, 82,
        48, 86, 210, 183, 3, 0, 42, 77, 97, 37, 59, 0, 0, 0,
    ];
    let rendered = svg::render(&gzip, &RenderOptions::default(), &Cancel::new()).unwrap();
    assert_eq!((rendered.width, rendered.height), (2, 3));
    let xml =
        br##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:other="urn:test" width="10" height="10">
        <style>rect { fill: URL('https://example.org/a'); }</style>
        <rect other:href="https://example.net/a" width="10" height="10"/>
        <image href="data:image/svg+xml,%3Csvg/%3E"/>
        <filter><feUnsupported/></filter>
    </svg>"##;
    let checked = svg::check(xml).unwrap();
    let (blocked, _) = svg::vector_check(&checked);
    for expected in ["example.org", "example.net", "内嵌数据", "feUnsupported"] {
        assert!(
            blocked.iter().any(|b| b.reason.contains(expected)),
            "{blocked:?}"
        );
    }
}

#[test]
fn svgz_bomb_stops_at_the_limit() {
    use std::io::Write;
    // 自报大小写的是 0，解开有 11 MB：边解边数，到 10 MB 就停。
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    gz.write_all(br#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1">"#)
        .unwrap();
    gz.write_all(&vec![b' '; 11 * 1024 * 1024]).unwrap();
    gz.write_all(b"</svg>").unwrap();
    let mut bytes = gz.finish().unwrap();
    let n = bytes.len();
    bytes[n - 4..].copy_from_slice(&0u32.to_le_bytes());
    let error = svg::check(&bytes).unwrap_err();
    assert_eq!(error.kind(), "too_large", "{error}");
}

#[test]
fn illustrator_header_is_drawn_and_noted() {
    // Illustrator 的写法：PUBLIC 外部 DTD + 内部实体 + metadata + 自己命名空间的元素
    let xml = br##"<?xml version="1.0" encoding="utf-8"?>
<!-- Generator: Adobe Illustrator -->
<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd" [
    <!ENTITY ns_svg "http://www.w3.org/2000/svg">
]>
<svg xmlns="&ns_svg;" xmlns:i="http://ns.adobe.com/AdobeIllustrator/10.0/" width="20" height="10">
<metadata><x:xmpmeta xmlns:x="adobe:ns:meta/"><x:note x:about="a"/></x:xmpmeta></metadata>
<i:pgf>abc</i:pgf>
<rect width="20" height="10" fill="#f00"/>
</svg>"##;
    let rendered = svg::render(xml, &RenderOptions::default(), &Cancel::new()).unwrap();
    let blocked: Vec<String> = rendered.blocked.iter().map(ToString::to_string).collect();
    assert_eq!(blocked, ["文件头：外部 DTD（没取）"]);
    let checked = svg::check(xml).unwrap();
    let (vector, _) = svg::vector_check(&checked);
    assert!(
        vector.iter().any(|b| b.reason.contains("pgf")),
        "{vector:?}"
    );
    assert!(
        !vector.iter().any(|b| b.reason.contains("note")),
        "{vector:?}"
    );
    let pixmap = Pixmap::decode_png(&rendered.png).unwrap();
    assert_eq!(pixmap.pixel(10, 5).unwrap().red(), 255);

    let system = br#"<!DOCTYPE svg SYSTEM "svg.dtd"><svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>"#;
    assert!(svg::check(system).is_ok());
    for bad in [
        &br#"<!DOCTYPE svg SYSTEM "x" [<!ENTITY e SYSTEM "file:///etc/hosts">]><svg>&e;</svg>"#[..],
        &br#"<!DOCTYPE svg PUBLIC "only-one-id"><svg/>"#[..],
    ] {
        assert_eq!(svg::check(bad).unwrap_err().kind(), "unsafe_svg");
    }
}

#[test]
fn text_without_font_family_uses_a_real_font() {
    let xml = r#"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="30">
        <text x="2" y="22" font-size="20">Hi 你好</text></svg>"#;
    let rendered = svg::render(xml.as_bytes(), &RenderOptions::default(), &Cancel::new()).unwrap();
    assert!(
        rendered.missing_fonts.is_empty(),
        "{:?}",
        rendered.missing_fonts
    );
    assert!(!rendered.fonts.is_empty());
    let pixmap = Pixmap::decode_png(&rendered.png).unwrap();
    assert!(pixmap.pixels().iter().any(|p| p.alpha() > 0));
}

#[test]
fn long_lists_are_capped_with_a_total() {
    let mut xml = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1">"#);
    for _ in 0..300 {
        xml.push_str("<script>x</script>");
    }
    xml.push_str("</svg>");
    let rendered = svg::render(xml.as_bytes(), &RenderOptions::default(), &Cancel::new()).unwrap();
    assert_eq!(
        (rendered.blocked.len(), rendered.blocked_total),
        (svg::LIST_CAP, 300)
    );
}

#[test]
fn embedded_pixels_are_capped_in_total() {
    // 只有图头的 PNG：6000×6000（3600 万像素，单张在限内），三张合计超 8000 万
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    png.extend_from_slice(&6000u32.to_be_bytes());
    png.extend_from_slice(&6000u32.to_be_bytes());
    png.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    let data: String = png.iter().map(|b| format!("%{b:02X}")).collect();
    let mut xml =
        String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">"#);
    for _ in 0..3 {
        xml.push_str(&format!(
            r#"<image width="10" height="10" href="data:image/png,{data}"/>"#
        ));
    }
    xml.push_str("</svg>");
    let error = svg::render(xml.as_bytes(), &RenderOptions::default(), &Cancel::new()).unwrap_err();
    assert_eq!(error.kind(), "too_large", "{error}");
}
