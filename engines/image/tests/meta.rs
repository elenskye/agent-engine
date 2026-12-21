//! 元数据选项、容器替换、AIGC、C2PA 和坏数据的交叉核对。

use engine_core::{
    Cancel,
    call::{AttachmentContent, LocalHost},
};
use engine_image::{
    Error, meta,
    sniff::{self, Format},
};
use serde_json::json;

#[test]
fn metadata_matrix() {
    let dir = std::env::temp_dir().join(format!("engine-image-meta-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let host = LocalHost { yes: true };
    let cancel = Cancel::new();
    let ctx = host.ctx(&cancel);
    for (name, input) in engine_image::samples::generate()
        .into_iter()
        .filter(|(n, _)| n.starts_with("meta-") && !n.starts_with("meta-bad-"))
    {
        let file = dir.join(&name);
        std::fs::write(&file, &input).unwrap();
        let probe = sniff::probe(&input).unwrap();
        let original = meta::extract(&input, &probe);
        assert!(original.notes.is_empty(), "{name}: {:?}", original.notes);
        if name.contains("c2pa") {
            assert!(original.c2pa.is_some(), "{name}");
        }
        if matches!(
            name.as_str(),
            "meta-text.png"
                | "meta-itext.png"
                | "meta-ztext.png"
                | "meta-ciText.png"
                | "meta-unicode.png"
                | "meta-comment.png"
                | "meta-xmp.png"
                | "meta-le.jpg"
                | "meta-be.jpg"
        ) {
            assert_eq!(original.aigc.len(), 1, "{name}");
        }
        for policy in ["keep", "strip_location", "strip_all"] {
            for format in ["jpeg", "png"] {
                let result = engine_image::tools::call(
                    "image_prep",
                    &json!({
                        "file":file,"format":format,"max_edge":200,"metadata":policy
                    }),
                    &ctx,
                );
                if name == "meta-nested.png" && policy == "strip_location" {
                    assert_eq!(result.unwrap_err().kind, "metadata_unsupported");
                    continue;
                }
                let output = result.unwrap_or_else(|e| panic!("{name}, {policy}, {format}: {e:?}"));
                let AttachmentContent::Bytes(bytes) = &output.attachments[0].content else {
                    panic!("附件应在内存");
                };
                let check = sniff::probe(bytes).unwrap();
                assert_eq!(check.orientation, 1);
                let extracted = meta::extract(bytes, &check);
                let mut old = original.aigc.iter().map(|m| &m.raw).collect::<Vec<_>>();
                let mut new = extracted.aigc.iter().map(|m| &m.raw).collect::<Vec<_>>();
                old.sort();
                new.sort();
                assert_eq!(old, new, "{name} {policy} {format}");
                for m in &original.aigc {
                    let place = if m.place == "png_text" && format == "jpeg" {
                        if name == "meta-conflict.png" {
                            "exif_user_comment"
                        } else {
                            "xmp"
                        }
                    } else {
                        m.place
                    };
                    assert!(
                        extracted
                            .aigc
                            .iter()
                            .any(|v| v.raw == m.raw && v.place == place),
                        "{name} {policy} {format}"
                    );
                }
                if name.starts_with("meta-prefixed") && policy == "keep" {
                    assert!(extracted.xmp[0].starts_with("<?xpacket"));
                    assert!(extracted.xmp[0].ends_with("?>"));
                    assert!(!extracted.xmp[0].contains('\0'));
                }
                if name == "meta-conflict.png" {
                    assert_eq!(meta::aigc::report(&extracted.aigc)["consistent"], false);
                    assert_eq!(extracted.aigc.len(), 2);
                    if format == "jpeg" {
                        assert!(
                            extracted
                                .aigc
                                .iter()
                                .any(|m| m.place == "exif_user_comment")
                        );
                    }
                }
                if let Some(e) = &extracted.exif {
                    let e = exif::Reader::new().read_raw(e.clone()).unwrap();
                    if let Some(f) = e.get_field(exif::Tag::Orientation, exif::In::PRIMARY) {
                        assert_eq!(f.value.get_uint(0), Some(1));
                    }
                    let (w, h) = check.raw_size.unwrap();
                    for (tag, n) in [
                        (exif::Tag::PixelXDimension, w),
                        (exif::Tag::PixelYDimension, h),
                    ] {
                        if let Some(f) = e.get_field(tag, exif::In::PRIMARY) {
                            assert_eq!(f.value.get_uint(0), Some(n));
                        }
                    }
                    if policy == "strip_location" {
                        assert!(!meta::exif::has_location(&e));
                    }
                    assert!(e.fields().all(|f| f.ifd_num == exif::In::PRIMARY));
                }
                if name == "meta-be.jpg" || name == "meta-le.jpg" {
                    let e = original.exif.as_ref().unwrap();
                    let thumbnail_at = e.windows(3).position(|b| b == b"\xff\xd8\xff").unwrap();
                    let thumbnail = &e[thumbnail_at..];
                    assert!(
                        !bytes.windows(thumbnail.len()).any(|b| b == thumbnail),
                        "{name}: 缩略图还在"
                    );
                    if policy != "keep" {
                        let gps = if name == "meta-le.jpg" {
                            [98765u32.to_le_bytes(), 100u32.to_le_bytes()].concat()
                        } else {
                            [98765u32.to_be_bytes(), 100u32.to_be_bytes()].concat()
                        };
                        assert!(e.windows(gps.len()).any(|b| b == gps.as_slice()));
                        assert!(
                            !bytes.windows(gps.len()).any(|b| b == gps.as_slice()),
                            "{name}: GPS 外部值还在"
                        );
                    }
                }
                if policy == "strip_location" {
                    for x in &extracted.xmp {
                        assert!(!meta::xmp::has_location(x).unwrap());
                    }
                    assert!(extracted.app13.is_empty());
                    for secret in [
                        b"MakerNoteSampleBytes".as_slice(),
                        b"BodySerialSample",
                        b"OldSerialSample",
                        b"SampleGPS",
                        b"IPTC Sample City",
                    ] {
                        assert!(!bytes.windows(secret.len()).any(|w| w == secret), "{name}");
                    }
                    if name == "meta-other.png" && format == "png" {
                        assert!(extracted.text.iter().any(|t| t.key == "parameters"));
                    }
                }
                if policy == "strip_all" {
                    assert!(
                        extracted.icc.is_none()
                            && extracted.c2pa.is_none()
                            && extracted.app13.is_empty()
                            && extracted.comments.is_empty()
                    );
                    assert!(extracted.text.iter().all(|t| t.key == "AIGC"));
                }
                if let Some(c) = &original.c2pa {
                    if policy != "strip_all" && probe.format == Format::Jpeg {
                        let c2 = extracted.c2pa.unwrap();
                        assert_eq!(
                            c.boxes.iter().map(|(_, b)| b).collect::<Vec<_>>(),
                            c2.boxes.iter().map(|(_, b)| b).collect::<Vec<_>>()
                        );
                    } else {
                        assert!(extracted.c2pa.is_none());
                    }
                }
                #[cfg(target_os = "macos")]
                {
                    let (w, h, o, gps, identity) =
                        engine_image::samples::imageio_metadata(bytes).unwrap();
                    assert_eq!(Some((w, h)), check.raw_size);
                    assert_eq!(o, 1);
                    if policy != "keep" {
                        assert!(!gps);
                    }
                    if policy == "strip_all" {
                        assert!(!identity);
                    }
                }
            }
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn metadata_only_keeps_pixel_chunks_and_budget() {
    let samples = engine_image::samples::generate();
    for (name, bytes) in samples
        .iter()
        .filter(|(n, _)| matches!(n.as_str(), "meta-other.png" | "gps.jpg" | "meta-c2pa.jpg"))
    {
        let p = sniff::probe(bytes).unwrap();
        let source = meta::extract(bytes, &p);
        let (width, height) = p.raw_size.unwrap();
        let target = meta::write::Target {
            format: p.format,
            width,
            height,
            converted_srgb: false,
            pixels_changed: false,
        };
        let mut plan = meta::write::plan(
            &source,
            p.format,
            meta::write::Policy::StripLocation,
            &target,
        )
        .unwrap();
        let result = meta::write::replace(bytes, p.format, &plan.blocks).unwrap();
        plan.verify(&result, &source, p.format, width, height)
            .unwrap();
        // 去掉两份图的所有元数据再逐字节比较，检查未动像素和其他段。
        assert_eq!(
            meta::write::replace(bytes, p.format, &[]).unwrap(),
            meta::write::replace(&result, p.format, &[]).unwrap(),
            "{name}"
        );
    }
    let dir = std::env::temp_dir().join(format!("engine-image-budget-{}.png", std::process::id()));
    let input = &samples
        .iter()
        .find(|(n, _)| n == "meta-itext.png")
        .unwrap()
        .1;
    std::fs::write(&dir, input).unwrap();
    let host = LocalHost { yes: true };
    let cancel = Cancel::new();
    let e = engine_image::tools::call(
        "image_prep",
        &json!({"file":dir,"format":"jpeg","max_bytes":10}),
        &host.ctx(&cancel),
    )
    .unwrap_err();
    assert_eq!(e.kind, "too_large");
    std::fs::remove_file(dir).unwrap();
}

#[test]
fn broken_metadata_is_reported_and_edits_are_rejected() {
    for (name, bytes) in engine_image::samples::generate()
        .into_iter()
        .filter(|(n, _)| n.starts_with("meta-bad-"))
    {
        let probe = sniff::probe(&bytes).unwrap();
        let data = meta::extract(&bytes, &probe);
        assert!(!data.notes.is_empty(), "{name}");
    }
    for (name, bytes) in engine_image::samples::generate()
        .into_iter()
        .filter(|(n, _)| n == "meta-comment.png" || n == "meta-c2pa.jpg" || n == "meta-itext.png")
    {
        let p = sniff::probe(&bytes).unwrap();
        for n in [8, 20, 40, bytes.len() / 2, bytes.len() - 2] {
            if let Ok(probe) = sniff::probe(&bytes[..n]) {
                let _ = meta::extract(&bytes[..n], &probe);
            }
        }
        if name == "meta-comment.png" {
            let original = meta::extract(&bytes, &p);
            let mut malformed = original.exif.unwrap();
            malformed[4..8].fill(255);
            assert!(matches!(
                meta::exif::edit(&malformed, false, true, 10, 10),
                Err(Error::MetadataUnsupported(_))
            ));
        }
    }
}

fn samples() -> &'static [(String, Vec<u8>)] {
    static SAMPLES: std::sync::OnceLock<Vec<(String, Vec<u8>)>> = std::sync::OnceLock::new();
    SAMPLES.get_or_init(engine_image::samples::generate)
}

fn sample(name: &str) -> &'static [u8] {
    &samples().iter().find(|(n, _)| n == name).unwrap().1
}

fn call_sample(
    test: &str,
    name: &str,
    tool: &str,
    mut args: serde_json::Value,
) -> Result<engine_core::call::Output, engine_core::call::ToolError> {
    let dir = std::env::temp_dir().join(format!("engine-image-{test}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(name);
    std::fs::write(&file, sample(name)).unwrap();
    args["file"] = json!(file);
    let result =
        engine_image::tools::call(tool, &args, &LocalHost { yes: true }.ctx(&Cancel::new()));
    std::fs::remove_dir_all(dir).unwrap();
    result
}

fn attachment(out: &engine_core::call::Output) -> &[u8] {
    match &out.attachments[0].content {
        AttachmentContent::Bytes(bytes) => bytes,
        _ => panic!("应返回内存附件"),
    }
}

fn extracted(bytes: &[u8]) -> meta::Extracted {
    meta::extract(bytes, &sniff::probe(bytes).unwrap())
}

#[test]
fn keep_orientation_dimensions_thumbnail_and_makernote_both_endians() {
    for name in ["meta-be.jpg", "meta-le.jpg"] {
        let before = extracted(sample(name));
        let old = exif::Reader::new().read_raw(before.exif.unwrap()).unwrap();
        let maker = old
            .get_field(exif::Tag::MakerNote, exif::In::PRIMARY)
            .unwrap();
        for format in ["png", "jpeg"] {
            let out = call_sample(
                "keep",
                name,
                "image_prep",
                json!({"format":format,"metadata":"keep","fit":"none"}),
            )
            .unwrap();
            assert_eq!(out.data["width"], 240);
            assert_eq!(out.data["height"], 320);
            let data = extracted(attachment(&out));
            let e = exif::Reader::new().read_raw(data.exif.unwrap()).unwrap();
            assert_eq!(e.little_endian(), old.little_endian());
            for (tag, value) in [
                (exif::Tag::Orientation, 1),
                (exif::Tag::ImageWidth, 240),
                (exif::Tag::ImageLength, 320),
                (exif::Tag::PixelXDimension, 240),
                (exif::Tag::PixelYDimension, 320),
            ] {
                assert_eq!(
                    e.get_field(tag, exif::In::PRIMARY)
                        .unwrap()
                        .value
                        .get_uint(0),
                    Some(value)
                );
            }
            let exif::Value::Undefined(previous, _) = &maker.value else {
                panic!("MakerNote 应为字节");
            };
            let exif::Value::Undefined(current, _) = &e
                .get_field(exif::Tag::MakerNote, exif::In::PRIMARY)
                .unwrap()
                .value
            else {
                panic!("MakerNote 应为字节");
            };
            assert_eq!(previous, current);
            assert!(e.fields().all(|f| f.ifd_num == exif::In::PRIMARY));
            assert!(
                e.get_field(exif::Tag::JPEGInterchangeFormat, exif::In::THUMBNAIL)
                    .is_none()
            );
            let doc = roxmltree::Document::parse(&data.xmp[0]).unwrap();
            let description = doc
                .descendants()
                .find(|n| {
                    n.has_tag_name(("http://www.w3.org/1999/02/22-rdf-syntax-ns#", "Description"))
                })
                .unwrap();
            for (ns, key, value) in [
                ("http://ns.adobe.com/tiff/1.0/", "Orientation", "1"),
                ("http://ns.adobe.com/tiff/1.0/", "ImageWidth", "240"),
                ("http://ns.adobe.com/tiff/1.0/", "ImageLength", "320"),
                ("http://ns.adobe.com/exif/1.0/", "PixelXDimension", "240"),
                ("http://ns.adobe.com/exif/1.0/", "PixelYDimension", "320"),
            ] {
                assert_eq!(description.attribute((ns, key)), Some(value));
            }
        }
    }
}

#[test]
fn strip_location_removes_values_and_keeps_comments_and_other_text() {
    for name in ["meta-be.jpg", "meta-le.jpg"] {
        let out = call_sample(
            "location",
            name,
            "image_prep",
            json!({"format":"jpeg","metadata":"strip_location"}),
        )
        .unwrap();
        let bytes = attachment(&out);
        let data = extracted(bytes);
        let e = exif::Reader::new().read_raw(data.exif.unwrap()).unwrap();
        for tag in [
            exif::Tag::GPSLatitude,
            exif::Tag::GPSLongitude,
            exif::Tag::GPSAltitude,
            exif::Tag::MakerNote,
            exif::Tag::BodySerialNumber,
            exif::Tag::LensSerialNumber,
            exif::Tag::CameraOwnerName,
            exif::Tag(exif::Context::Tiff, 0xc62f),
        ] {
            assert!(e.get_field(tag, exif::In::PRIMARY).is_none(), "{tag:?}");
        }
        for secret in [
            b"MakerNoteSampleBytes".as_slice(),
            b"BodySerialSample",
            b"LensSerialSample",
            b"OldSerialSample",
            b"OwnerSample",
            b"SerialSample",
            b"Sample City",
            b"12,34N",
        ] {
            assert!(!bytes.windows(secret.len()).any(|w| w == secret));
        }
        assert!(data.app13.is_empty());
        assert_eq!(data.comments, [b"CommentSample".to_vec()]);
        assert!(!meta::xmp::has_location(&data.xmp[0]).unwrap());
    }
    let out = call_sample(
        "location",
        "meta-other.png",
        "image_prep",
        json!({"format":"png","metadata":"strip_location"}),
    )
    .unwrap();
    let data = extracted(attachment(&out));
    assert_eq!(
        data.text.iter().map(|t| t.key.as_str()).collect::<Vec<_>>(),
        ["parameters"]
    );
    assert!(
        !attachment(&out)
            .windows(b"SampleGPS".len())
            .any(|w| w == b"SampleGPS")
    );
}

#[test]
fn aigc_places_raw_values_and_strip_all_minimal_blocks() {
    for (name, place) in [
        ("meta-be.jpg", "xmp"),
        ("meta-xmp.png", "xmp"),
        ("meta-prefixed.jpg", "xmp"),
        ("meta-prefixed.png", "xmp"),
        ("meta-comment.png", "exif_user_comment"),
        ("meta-unicode.png", "exif_user_comment"),
        ("meta-text.png", "png_text"),
        ("meta-itext.png", "png_text"),
        ("meta-ztext.png", "png_text"),
        ("meta-ciText.png", "png_text"),
    ] {
        let before = extracted(sample(name));
        assert_eq!(before.aigc.len(), 1, "{name}");
        assert_eq!(before.aigc[0].place, place);
        for format in ["png", "jpeg"] {
            let expected = if place == "png_text" && format == "jpeg" {
                "xmp"
            } else {
                place
            };
            let out = call_sample(
                "aigc",
                name,
                "image_prep",
                json!({"format":format,"metadata":"strip_all"}),
            )
            .unwrap();
            let data = extracted(attachment(&out));
            assert_eq!(data.aigc.len(), 1);
            assert_eq!(data.aigc[0].place, expected);
            assert_eq!(data.aigc[0].raw, before.aigc[0].raw);
            assert!(
                data.icc.is_none()
                    && data.srgb.is_none()
                    && data.comments.is_empty()
                    && data.app13.is_empty()
            );
            assert_eq!(data.text.len(), usize::from(expected == "png_text"));
            assert_eq!(data.xmp.len(), usize::from(expected == "xmp"));
            assert_eq!(data.exif.is_some(), expected == "exif_user_comment");
            if let Some(e) = data.exif {
                let e = exif::Reader::new().read_raw(e).unwrap();
                assert_eq!(
                    e.fields().map(|f| f.tag).collect::<Vec<_>>(),
                    [exif::Tag::UserComment]
                );
            }
            for x in &data.xmp {
                assert!(x.contains("rdf:about=\"\""));
                assert!(!x.contains("Orientation") && !x.contains("GPSLatitude"));
            }
            if place == "png_text" && format == "jpeg" {
                assert!(
                    !out.data["metadata"]["dropped"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|d| d.as_str().unwrap().contains("PNG 文字块"))
                );
            }
        }
    }
    let out = call_sample(
        "aigc",
        "meta-other.png",
        "image_prep",
        json!({"format":"png","metadata":"strip_all"}),
    )
    .unwrap();
    let bytes = attachment(&out);
    let mut pos = 8;
    while pos < bytes.len() {
        let len = u32::from_be_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
        assert!(matches!(
            &bytes[pos + 4..pos + 8],
            b"IHDR" | b"IDAT" | b"IEND"
        ));
        pos += len + 12;
    }
}

#[test]
fn c2pa_app11_segments_and_three_result_kinds() {
    let before = extracted(sample("meta-c2pa.jpg")).c2pa.unwrap();
    for (format, metadata, max_edge, result) in [
        ("jpeg", "keep", 400, "原文件逐字节交回"),
        ("jpeg", "strip_location", 400, "只改了元数据"),
        ("jpeg", "keep", 200, "像素改了"),
        ("png", "keep", 200, "像素改了"),
    ] {
        let out = call_sample(
            "c2pa",
            "meta-c2pa.jpg",
            "image_prep",
            json!({"format":format,"metadata":metadata,"max_edge":max_edge}),
        )
        .unwrap();
        assert_eq!(out.data["metadata"]["c2pa"]["result"], result);
        let bytes = attachment(&out);
        let after = extracted(bytes).c2pa.unwrap();
        assert_eq!(before.boxes[0].1, after.boxes[0].1);
        if format == "jpeg" {
            let mut pos = 2;
            let mut z = 0u32;
            while bytes[pos..pos + 2] != [255, 218] {
                let len = u16::from_be_bytes(bytes[pos + 2..pos + 4].try_into().unwrap()) as usize;
                if bytes[pos + 1] == 0xeb {
                    let seg = &bytes[pos + 4..pos + 2 + len];
                    z += 1;
                    assert_eq!(&seg[..4], b"JP\0\x01");
                    assert_eq!(&seg[4..8], &z.to_be_bytes());
                    assert_eq!(&seg[8..16], &before.boxes[0].1[..8]);
                }
                pos += len + 2;
            }
            assert_eq!(z, 2);
        }
    }
    for name in ["meta-c2pa.png", "meta-c2pa.webp"] {
        let out = call_sample(
            "c2pa",
            name,
            "image_prep",
            json!({"format":"jpeg","metadata":"keep"}),
        )
        .unwrap();
        assert!(extracted(attachment(&out)).c2pa.is_none());
        assert!(
            out.data["metadata"]["c2pa"]["note"]
                .as_str()
                .unwrap()
                .contains("搬不了")
        );
    }
    let out = call_sample(
        "c2pa",
        "meta-c2pa.jpg",
        "image_prep",
        json!({"metadata":"strip_all"}),
    )
    .unwrap();
    assert!(extracted(attachment(&out)).c2pa.is_none());
    assert_eq!(out.data["metadata"]["c2pa"]["note"], "删掉了内容凭证");
}

#[test]
fn icc_conversion_and_large_profile_segmentation() {
    use meta::write::{Policy, Target, plan, replace};
    let mut source = extracted(sample("meta-be.jpg"));
    let profile = source.icc.as_mut().unwrap();
    profile.resize(70_000, 42);
    for format in [Format::Jpeg, Format::Png] {
        for converted_srgb in [false, true] {
            let p = plan(
                &source,
                Format::Jpeg,
                Policy::Keep,
                &Target {
                    format,
                    width: 320,
                    height: 240,
                    converted_srgb,
                    pixels_changed: true,
                },
            )
            .unwrap();
            let base = if format == Format::Jpeg {
                sample("meta-be.jpg")
            } else {
                sample("photo.png")
            };
            let bytes = replace(base, format, &p.blocks).unwrap();
            let after = extracted(&bytes);
            assert_eq!(
                after.icc,
                if converted_srgb {
                    None
                } else {
                    source.icc.clone()
                }
            );
            assert_eq!(
                after.srgb,
                (converted_srgb && format == Format::Png).then_some(0)
            );
            if format == Format::Jpeg {
                let heads = bytes
                    .windows(14)
                    .filter(|w| w.starts_with(b"ICC_PROFILE\0"))
                    .collect::<Vec<_>>();
                if converted_srgb {
                    assert!(heads.is_empty());
                } else {
                    assert_eq!(
                        heads,
                        [
                            b"ICC_PROFILE\0\x01\x02".as_slice(),
                            b"ICC_PROFILE\0\x02\x02"
                        ]
                    );
                }
            }
        }
    }
}

#[test]
fn byte_budget_includes_metadata_and_forces_quality_step() {
    let run = |name, max: Option<usize>| {
        let mut args = json!({"format":"jpeg","quality":85});
        if let Some(max) = max {
            args["max_bytes"] = json!(max);
        }
        call_sample("budget", name, "image_prep", args)
    };
    let unlimited = run("meta-itext.png", None::<usize>).unwrap();
    let size = attachment(&unlimited).len();
    let p = extracted(attachment(&unlimited));
    assert_eq!(p.aigc.len(), 1);
    let reduced = run("meta-itext.png", Some(size - 1)).unwrap();
    assert!(attachment(&reduced).len() < size);
    assert!(
        reduced.data["steps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v.as_str().unwrap().contains("降到质量"))
    );
    let error = run("meta-itext.png", Some(10)).unwrap_err();
    assert_eq!(error.kind, "too_large");
    assert!(error.message.contains("元数据占"));
}

#[test]
fn unreadable_ordinary_blocks_dropped_and_possible_marks_rejected() {
    use meta::write::{Policy, Target, plan};
    for (name, bytes) in samples().iter().filter(|(n, _)| n.starts_with("meta-bad-")) {
        let p = sniff::probe(bytes).unwrap();
        let source = meta::extract(bytes, &p);
        let marker = name.contains("marker") || name == "meta-bad-itext.png";
        for policy in [Policy::Keep, Policy::StripLocation, Policy::StripAll] {
            let result = plan(
                &source,
                p.format,
                policy,
                &Target {
                    format: if p.format == Format::Heic {
                        Format::Png
                    } else {
                        p.format
                    },
                    width: 320,
                    height: 240,
                    converted_srgb: false,
                    pixels_changed: true,
                },
            );
            if marker {
                assert!(
                    matches!(result, Err(Error::MetadataUnsupported(_))),
                    "{name}"
                );
            } else {
                let report = result.unwrap().report;
                assert!(
                    report["dropped"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|v| v.as_str().unwrap().contains("读不懂")),
                    "{name}: {report}"
                );
            }
        }
    }
    for name in [
        "meta-bad-exif.png",
        "meta-bad-xmp.png",
        "meta-bad-ordinary-itext.png",
        "meta-bad-app11.jpg",
        "meta-bad-itext.png",
        "meta-bad-marker-xmp.png",
        "meta-bad-marker-exif.png",
    ] {
        for policy in ["keep", "strip_location", "strip_all"] {
            let result = call_sample(
                "broken",
                name,
                "image_prep",
                json!({"format":"jpeg", "metadata":policy, "max_edge":200}),
            );
            if name.contains("marker") || name == "meta-bad-itext.png" {
                assert_eq!(
                    result.unwrap_err().kind,
                    "metadata_unsupported",
                    "{name} {policy}"
                );
            } else {
                let out = result.unwrap_or_else(|e| panic!("{name} {policy}: {e:?}"));
                assert!(
                    out.data["metadata"]["dropped"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|v| v.as_str().unwrap().contains("读不懂"))
                );
            }
        }
    }
    let out = call_sample(
        "bad-with-mark",
        "meta-bad-exif-with-mark.png",
        "image_prep",
        json!({"format":"png", "metadata":"strip_all"}),
    )
    .unwrap();
    let before = extracted(sample("meta-bad-exif-with-mark.png"));
    let after = extracted(attachment(&out));
    assert_eq!(before.aigc[0].raw, after.aigc[0].raw);
    assert!(after.exif.is_none());
    for policy in ["keep", "strip_location", "strip_all"] {
        let result = call_sample(
            "nested",
            "meta-nested.png",
            "image_prep",
            json!({"format":"jpeg","metadata":policy}),
        );
        if policy == "strip_location" {
            assert_eq!(result.unwrap_err().kind, "metadata_unsupported");
        } else {
            result.unwrap();
        }
    }
}

#[test]
fn image_info_reports_mark_placements_conflict_and_c2pa_containers() {
    for (name, place, count, consistent) in [
        ("meta-xmp.png", "xmp", 1, true),
        ("meta-text.png", "png_text", 1, true),
        ("meta-comment.png", "exif_user_comment", 1, true),
        ("meta-conflict.png", "xmp", 2, false),
    ] {
        let out = call_sample("info", name, "image_info", json!({})).unwrap();
        let aigc = &out.data["metadata"]["aigc"];
        assert_eq!(aigc["marks"].as_array().unwrap().len(), count);
        assert!(
            aigc["marks"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["place"] == place)
        );
        assert_eq!(aigc["consistent"], consistent);
    }
    for (name, at, movable) in [
        ("meta-c2pa.jpg", "APP11", true),
        ("meta-c2pa.png", "caBX", false),
        ("meta-c2pa.webp", "C2PA", false),
        ("info-c2pa.heic", "uuid", false),
        ("info-c2pa.avif", "uuid", false),
    ] {
        let out = call_sample("info", name, "image_info", json!({})).unwrap();
        let c = &out.data["metadata"]["c2pa"];
        assert_eq!(c["at"], at, "{name}");
        assert_eq!(c["movable"], movable);
        assert_eq!(c["verified"], false);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn imageio_reads_normal_orientation_dimensions_and_no_gps_after_strip() {
    for format in ["jpeg", "png"] {
        let out = call_sample(
            "imageio",
            "meta-be.jpg",
            "image_prep",
            json!({"format":format,"metadata":"strip_location"}),
        )
        .unwrap();
        assert_eq!(
            engine_image::samples::imageio_metadata(attachment(&out)),
            Some((240, 320, 1, false, true))
        );
    }
}

#[test]
fn metadata_only_preserves_scan_and_idat_through_image_prep() {
    let out = call_sample(
        "scan",
        "gps.jpg",
        "image_prep",
        json!({"format":"jpeg","metadata":"strip_location"}),
    )
    .unwrap();
    assert_eq!(out.data["unchanged"], false);
    let old = sample("gps.jpg");
    let new = attachment(&out);
    // 直接按 JPEG 段长比较；遇到 SOS 便比较所有剩余字节。
    let jpeg_pixel_segments = |b: &[u8]| {
        let mut pos = 2;
        let mut result = Vec::new();
        loop {
            assert_eq!(b[pos], 0xff);
            let marker = b[pos + 1];
            if marker == 0xda {
                result.extend_from_slice(&b[pos..]);
                break;
            }
            let end =
                pos + 2 + u16::from_be_bytes(b[pos + 2..pos + 4].try_into().unwrap()) as usize;
            if !matches!(marker, 0xe1 | 0xe2 | 0xeb | 0xed | 0xfe) {
                result.extend_from_slice(&b[pos..end]);
            }
            pos = end;
        }
        result
    };
    assert_eq!(jpeg_pixel_segments(old), jpeg_pixel_segments(new));
    let out = call_sample(
        "idat",
        "meta-other.png",
        "image_prep",
        json!({"format":"png","metadata":"strip_location"}),
    )
    .unwrap();
    assert_eq!(out.data["unchanged"], false);
    let png_pixel_chunks = |bytes: &[u8]| {
        let mut pos = 8;
        let mut result = Vec::new();
        while pos < bytes.len() {
            let end =
                pos + 12 + u32::from_be_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
            if matches!(&bytes[pos + 4..pos + 8], b"IHDR" | b"IDAT" | b"IEND") {
                result.extend_from_slice(&bytes[pos..end]);
            }
            pos = end;
        }
        result
    };
    assert_eq!(
        png_pixel_chunks(sample("meta-other.png")),
        png_pixel_chunks(attachment(&out))
    );
}

#[test]
fn review_explicit_marks_and_embedded_xmp() {
    let mark = r#"{"Label":"1","ContentProducer":"sample","ProduceID":"one"}"#;
    for (name, raw) in [
        ("review-bad-aigc-text.png", "{broken-AIGC"),
        ("review-bad-aigc-xmp.png", "{broken-AIGC"),
        ("review-bad-aigc-exif.png", r#"{"AIGC":broken"#),
        ("review-unusual-xmp.png", mark),
        ("review-embedded-mark.png", mark),
        ("review-broken-embedded.png", r#"{"AIGC":{"Label":"7"}}"#),
    ] {
        for policy in ["keep", "strip_location", "strip_all"] {
            let out = call_sample(
                "review-marks",
                name,
                "image_prep",
                json!({"format":"jpeg","metadata":policy}),
            )
            .unwrap_or_else(|e| panic!("{name} {policy}: {e:?}"));
            let after = extracted(attachment(&out));
            assert_eq!(after.aigc.len(), 1, "{name}");
            assert_eq!(after.aigc[0].raw, raw, "{name}");
            if name.contains("bad-aigc") {
                assert!(
                    after.aigc[0]
                        .fields
                        .as_object()
                        .unwrap()
                        .values()
                        .all(|v| v.is_null())
                );
                assert!(
                    out.data["metadata"]["notes"]
                        .to_string()
                        .contains("AIGC 标识不是合法 JSON")
                );
            }
        }
    }
    let out = call_sample(
        "review-gps",
        "review-embedded-gps.png",
        "image_prep",
        json!({"format":"png", "metadata":"strip_location"}),
    )
    .unwrap();
    assert!(
        !attachment(&out)
            .windows(b"12,34N".len())
            .any(|w| w == b"12,34N")
    );
    assert!(
        !attachment(&out)
            .windows(b"GPSLatitude".len())
            .any(|w| w == b"GPSLatitude")
    );
}

#[test]
fn review_dropped_unknown_and_corrupt_metadata() {
    for (name, dropped) in [
        ("review-extended-ordinary.jpg", "扩展 XMP"),
        ("review-overlap.png", "EXIF（不能安全改）"),
        ("review-overlap-tables.png", "EXIF（不能安全改）"),
        ("review-crc-ordinary.png", "PNG 文字块（读不懂）"),
        ("review-mixed-app11.jpg", "APP11"),
    ] {
        let format = if name.ends_with(".jpg") {
            "jpeg"
        } else {
            "png"
        };
        let out = call_sample(
            "review-drop",
            name,
            "image_prep",
            json!({"format":format,"metadata":"strip_location"}),
        )
        .unwrap();
        assert!(
            out.data["metadata"]["dropped"]
                .to_string()
                .contains(dropped),
            "{name}: {}",
            out.data["metadata"]
        );
    }
    for name in [
        "review-extended-marker.jpg",
        "review-double-exif.webp",
        "review-crc-marker.png",
        "review-three-conflicts.png",
    ] {
        let error = call_sample(
            "review-reject",
            name,
            "image_prep",
            json!({"format":"jpeg","metadata":"strip_location","max_edge":200}),
        )
        .unwrap_err();
        assert_eq!(error.kind, "metadata_unsupported", "{name}");
        if name == "review-three-conflicts.png" {
            assert!(error.message.contains("几处 AIGC 标识互相不一致"));
        }
    }
    for name in ["review-excessive-iloc.heic", "review-excessive-iref.heic"] {
        let heif = extracted(sample(name));
        assert!(
            heif.notes
                .iter()
                .any(|n| n.contains("HEIF 元数据（读不懂）"))
        );
    }
    let duplicate = extracted(sample("review-double-exif.heic"));
    assert!(duplicate.notes.iter().any(|n| n.contains("多份结构")));
    assert!(matches!(
        meta::write::plan(
            &duplicate,
            Format::Heic,
            meta::write::Policy::StripLocation,
            &meta::write::Target {
                format: Format::Jpeg,
                width: 16,
                height: 12,
                converted_srgb: false,
                pixels_changed: true
            }
        ),
        Err(Error::MetadataUnsupported(_))
    ));
}

#[test]
fn review_metadata_only_removes_extra_payloads_and_owner_fields() {
    for (name, format, needles) in [
        (
            "review-extra.jpg",
            "jpeg",
            [b"MPFSample".as_slice(), b"Exif\0\0".as_slice()],
        ),
        (
            "review-extra.png",
            "png",
            [b"PrivateSample".as_slice(), b"AfterIENDSample".as_slice()],
        ),
    ] {
        for policy in ["strip_location", "strip_all"] {
            let out = call_sample(
                "review-extra",
                name,
                "image_prep",
                json!({"format":format,"metadata":policy}),
            )
            .unwrap();
            for needle in needles {
                assert!(
                    !attachment(&out).windows(needle.len()).any(|w| w == needle),
                    "{name}"
                );
            }
            assert!(
                out.data["metadata"]["dropped"]
                    .to_string()
                    .contains(if format == "jpeg" {
                        "EOI 之后"
                    } else {
                        "IEND 之后"
                    })
            );
        }
    }
    assert_eq!(
        call_sample(
            "review-extra-mark",
            "review-extra-marker.jpg",
            "image_prep",
            json!({"format":"jpeg","metadata":"strip_location"})
        )
        .unwrap_err()
        .kind,
        "metadata_unsupported"
    );
    let out = call_sample(
        "review-owners",
        "review-xmp-owners.png",
        "image_prep",
        json!({"format":"png","metadata":"strip_location"}),
    )
    .unwrap();
    let bytes = attachment(&out);
    for name in [
        "OwnerAuxSample",
        "LensAuxSample",
        "CameraOwnerSample",
        "SerialBodySample",
        "SerialLensSample",
    ] {
        assert!(!bytes.windows(name.len()).any(|w| w == name.as_bytes()));
    }
    assert!(
        bytes
            .windows(b"KeepImageNumber".len())
            .any(|w| w == b"KeepImageNumber")
    );
}

#[test]
fn review_tiff_rebuild_and_xmp_element_limits() {
    // 两个 TIFF 字段共享同一大值，重建时合计超过 16 MB。
    let len = 9 * 1024 * 1024u32;
    let mut tiff = b"II*\0\x08\0\0\0\x02\0".to_vec();
    for tag in [0x010e_u16, 0x010f] {
        tiff.extend_from_slice(&tag.to_le_bytes());
        tiff.extend_from_slice(&2u16.to_le_bytes());
        tiff.extend_from_slice(&len.to_le_bytes());
        tiff.extend_from_slice(&38u32.to_le_bytes());
    }
    tiff.extend_from_slice(&[0; 4]);
    tiff.resize(38 + len as usize, b'x');
    assert!(matches!(
        meta::exif::edit(&tiff, true, false, 1, 1),
        Err(Error::MetadataUnsupported(_))
    ));
    let xml = format!("<root>{}</root>", "<child/>".repeat(20_000));
    assert!(matches!(
        meta::xmp::aigc_values(&xml),
        Err(Error::MetadataUnsupported(_))
    ));
    assert!(matches!(
        meta::xmp::edit(&xml, 1, 1, true),
        Err(Error::MetadataUnsupported(_))
    ));
}

#[test]
fn review_strip_all_readback_rejects_unexpected_payload() {
    let bytes = sample("review-extra.png");
    let source = extracted(bytes);
    let p = sniff::probe(bytes).unwrap();
    let (w, h) = p.raw_size.unwrap();
    let mut plan = meta::write::plan(
        &source,
        p.format,
        meta::write::Policy::StripAll,
        &meta::write::Target {
            format: p.format,
            width: w,
            height: h,
            converted_srgb: false,
            pixels_changed: false,
        },
    )
    .unwrap();
    assert!(matches!(
        plan.verify(bytes, &source, p.format, w, h),
        Err(Error::VerifyFailed(_))
    ));
    let cleaned = plan.replace(bytes, p.format).unwrap();
    plan.verify(&cleaned, &source, p.format, w, h).unwrap();
}
