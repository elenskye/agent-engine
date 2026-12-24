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

// ---- 审核修复：标识认得准、丢不了；累计解压；去位置只看该去的；坐标 ----

fn call_bytes(
    test: &str,
    name: &str,
    bytes: &[u8],
    tool: &str,
    mut args: serde_json::Value,
) -> Result<engine_core::call::Output, engine_core::call::ToolError> {
    let dir = std::env::temp_dir().join(format!("engine-image-{test}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(name);
    std::fs::write(&file, bytes).unwrap();
    args["file"] = json!(file);
    let cancel = Cancel::new();
    let out = engine_image::tools::call(tool, &args, &LocalHost { yes: true }.ctx(&cancel));
    std::fs::remove_dir_all(&dir).unwrap();
    out
}

fn png_block(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = (data.len() as u32).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc = flate2::Crc::new();
    crc.update(&out[4..]);
    out.extend_from_slice(&crc.sum().to_be_bytes());
    out
}

fn png_with(blocks: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = sample("photo.png").to_vec();
    bytes.splice(33..33, blocks.concat());
    bytes
}

fn zlib(data: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(data).unwrap();
    z.finish().unwrap()
}

fn xmp_chunk(xml: &str, compressed: bool) -> Vec<u8> {
    let mut data = b"XML:com.adobe.xmp\0".to_vec();
    if compressed {
        data.extend_from_slice(b"\x01\0\0\0");
        data.extend(zlib(xml.as_bytes()));
    } else {
        data.extend_from_slice(b"\0\0\0\0");
        data.extend_from_slice(xml.as_bytes());
    }
    png_block(b"iTXt", &data)
}

fn xmp_packet(body: &str) -> String {
    format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:t="http://www.tc260.org.cn/ns/AIGC/1.0/" xmlns:d="http://purl.org/dc/elements/1.1/">{body}</rdf:Description></rdf:RDF></x:xmpmeta>"#
    )
}

type Field = (u16, u16, u32, Vec<u8>);

/// 小端 TIFF：主表、EXIF 子表、GPS 子表。
fn tiff(mut main: Vec<Field>, exif: Vec<Field>, gps: Vec<Field>) -> Vec<u8> {
    let mut out = b"II*\0\0\0\0\0".to_vec();
    let write = |out: &mut Vec<u8>, fields: &[Field]| -> u32 {
        let at = out.len();
        let mut extra = at + 2 + fields.len() * 12 + 4;
        let mut table = (fields.len() as u16).to_le_bytes().to_vec();
        let mut values = Vec::new();
        for (tag, typ, count, data) in fields {
            table.extend_from_slice(&tag.to_le_bytes());
            table.extend_from_slice(&typ.to_le_bytes());
            table.extend_from_slice(&count.to_le_bytes());
            if data.len() <= 4 {
                let mut inline = data.clone();
                inline.resize(4, 0);
                table.extend(inline);
            } else {
                table.extend_from_slice(&(extra as u32).to_le_bytes());
                values.extend_from_slice(data);
                extra += data.len();
            }
        }
        table.extend_from_slice(&[0; 4]);
        out.extend(table);
        out.extend(values);
        at as u32
    };
    for (tag, fields) in [(0x8769, exif), (0x8825, gps)] {
        if !fields.is_empty() {
            let at = write(&mut out, &fields);
            main.push((tag, 4, 1, at.to_le_bytes().to_vec()));
        }
    }
    main.sort_by_key(|f| f.0);
    let at = write(&mut out, &main);
    out[4..8].copy_from_slice(&at.to_le_bytes());
    out
}

fn text_field(tag: u16, s: &str) -> Field {
    let data = [s.as_bytes(), b"\0"].concat();
    (tag, 2, data.len() as u32, data)
}

fn ratio_field(tag: u16, values: &[(u32, u32)]) -> Field {
    let data = values
        .iter()
        .flat_map(|(n, d)| [n.to_le_bytes(), d.to_le_bytes()].concat())
        .collect();
    (tag, 5, values.len() as u32, data)
}

fn comment_png(comment: &str) -> Vec<u8> {
    let data = [b"ASCII\0\0\0", comment.as_bytes()].concat();
    let exif = vec![(0x9286, 7, data.len() as u32, data)];
    png_with(&[png_block(b"eXIf", &tiff(Vec::new(), exif, Vec::new()))])
}

#[test]
fn a_value_that_says_aigc_is_not_a_mark() {
    for comment in [
        r#"{"topic":"AIGC","GPS":"PrivateSample"}"#,
        r#"{"list":["AIGC","PrivateSample"]}"#,
        r#"{"note":"about AIGC and tc260.org.cn PrivateSample"}"#,
    ] {
        let bytes = comment_png(comment);
        assert!(extracted(&bytes).aigc.is_empty(), "{comment}");
        let args = json!({"metadata": "strip_all"});
        let out = call_bytes("value", "c.png", &bytes, "image_prep", args).unwrap();
        let clean = attachment(&out);
        assert!(extracted(clean).exif.is_none(), "{comment}");
        assert!(!clean.windows(13).any(|w| w == b"PrivateSample"));
        let args = json!({"metadata": "keep", "max_edge": 100, "format": "png"});
        let out = call_bytes("value", "c.png", &bytes, "image_prep", args).unwrap();
        assert!(attachment(&out).windows(13).any(|w| w == b"PrivateSample"));
    }
    // 键是 AIGC 的（在哪一层、包在字符串里都算）整条留住
    for comment in [
        r#"{"AIGC":{"Label":"1"}}"#,
        r#"{"meta":{"AIGC":{"Label":"1"}}}"#,
        r#"{"data":"{\"AIGC\":{\"Label\":\"1\"}}"}"#,
        r#"{"Label":"1"}"#,
    ] {
        let bytes = comment_png(comment);
        assert_eq!(extracted(&bytes).aigc[0].raw, comment);
        let args = json!({"metadata": "strip_all"});
        let out = call_bytes("value", "c.png", &bytes, "image_prep", args).unwrap();
        assert_eq!(extracted(attachment(&out)).aigc[0].raw, comment);
    }
    // 看着像、又说不准的：不留也不丢，报错
    for comment in ["made by AIGC PrivateSample", "AIGC=1;tc260"] {
        let bytes = comment_png(comment);
        assert!(extracted(&bytes).aigc.is_empty());
        for args in [
            json!({"metadata": "strip_all"}),
            json!({"metadata": "strip_location"}),
            json!({"max_edge": 100}),
        ] {
            let e = call_bytes("value", "c.png", &bytes, "image_prep", args).unwrap_err();
            assert_eq!(e.kind, "metadata_unsupported", "{comment}");
        }
    }
}

#[test]
fn a_mark_inside_a_damaged_block_is_never_lost() {
    let xml = xmp_packet(r#"<t:AIGC>{"Label":"1"}</t:AIGC>"#);
    let break_crc = |mut b: Vec<u8>| {
        *b.last_mut().unwrap() ^= 1;
        b
    };
    let mut cut = b"XML:com.adobe.xmp\0\x01\0\0\0".to_vec();
    let packed = zlib(xmp_packet(&"<d:title>plain</d:title>".repeat(50)).as_bytes());
    cut.extend_from_slice(&packed[..packed.len() / 2]);
    let hidden = [
        &b"Comment\0\x01\0\0\0"[..],
        &zlib(b"AIGC {\"Label\":\"1\"}"),
    ]
    .concat();
    let utf16: Vec<u8> = [0xfeffu16]
        .into_iter()
        .chain(xml.encode_utf16())
        .flat_map(u16::to_be_bytes)
        .collect();
    let utf16 = [&b"XML:com.adobe.xmp\0\0\0\0\0"[..], &utf16].concat();
    for (what, block) in [
        ("压缩 XMP 的 CRC 坏了", break_crc(xmp_chunk(&xml, true))),
        ("没压缩的 CRC 坏了", break_crc(xmp_chunk(&xml, false))),
        ("压缩 XMP 截断，看不全", png_block(b"iTXt", &cut)),
        (
            "CRC 坏了的文字块里有",
            break_crc(png_block(b"iTXt", &hidden)),
        ),
        ("UTF-16 的 XMP", png_block(b"iTXt", &utf16)),
    ] {
        let bytes = png_with(&[block]);
        assert!(extracted(&bytes).aigc.is_empty(), "{what}");
        for args in [
            json!({"metadata": "strip_all"}),
            json!({"format": "jpeg"}),
            json!({"metadata": "strip_location"}),
        ] {
            let e = call_bytes("lost", "x.png", &bytes, "image_prep", args).unwrap_err();
            assert_eq!(e.kind, "metadata_unsupported", "{what}");
        }
    }
    // 看得全、没有标识的坏块照旧不搬、放行
    let plain = xmp_packet("<d:title>plain</d:title>").replace(meta::xmp::AIGC, "urn:other");
    let bytes = png_with(&[break_crc(xmp_chunk(&plain, true))]);
    let args = json!({"metadata": "strip_all"});
    call_bytes("lost", "x.png", &bytes, "image_prep", args).unwrap();
}

#[test]
fn a_mark_without_plain_text_is_refused_not_emptied() {
    for body in [
        r#"<t:AIGC rdf:resource="urn:sample:test"/>"#,
        r#"<t:AIGC rdf:nodeID="x"/>"#,
        r#"<t:AIGC/>"#,
        r#"<t:AIGC><rdf:Alt><rdf:li xml:lang="x-default">{"Label":"1"}</rdf:li><rdf:li>{"Label":"2"}</rdf:li></rdf:Alt></t:AIGC>"#,
        r#"<t:AIGC><rdf:Seq><rdf:li rdf:resource="urn:x"/></rdf:Seq></t:AIGC>"#,
    ] {
        let bytes = png_with(&[xmp_chunk(&xmp_packet(body), false)]);
        assert!(extracted(&bytes).aigc.is_empty(), "{body}");
        for args in [json!({"metadata": "strip_all"}), json!({"format": "jpeg"})] {
            let e = call_bytes("empty", "x.png", &bytes, "image_prep", args).unwrap_err();
            assert_eq!(e.kind, "metadata_unsupported", "{body}");
        }
    }
    // 空的文字块、空属性同样不能「前后都是空」就放行
    let attribute = xmp_packet("").replace("rdf:about=\"\"", "rdf:about=\"\" t:AIGC=\"\"");
    let attribute = attribute.replace("xmlns:t=", "xmlns:unused=\"u\" xmlns:t=");
    for block in [png_block(b"tEXt", b"AIGC\0"), xmp_chunk(&attribute, false)] {
        let bytes = png_with(&[block]);
        let args = json!({"metadata": "strip_all"});
        let e = call_bytes("empty", "x.png", &bytes, "image_prep", args).unwrap_err();
        assert_eq!(e.kind, "metadata_unsupported");
    }
    let li = r#"<t:AIGC><rdf:Alt><rdf:li xml:lang="x-default">{"Label":"1"}</rdf:li></rdf:Alt></t:AIGC>"#;
    let bytes = png_with(&[xmp_chunk(&xmp_packet(li), false)]);
    assert_eq!(extracted(&bytes).aigc[0].raw, r#"{"Label":"1"}"#);
}

#[test]
fn compressed_metadata_shares_one_budget_per_file() {
    let big = |i: usize| {
        let filler = format!("<!--{}-->", "x".repeat(9 << 20));
        xmp_chunk(
            &xmp_packet(&format!("<d:title>{i}</d:title>{filler}")),
            true,
        )
    };
    let bytes = png_with(&[big(1), big(2)]);
    assert!(bytes.len() < 300_000);
    let got = extracted(&bytes);
    assert_eq!(got.xmp.len(), 1);
    assert!(
        got.notes.iter().any(|n| n.contains("16 MB")),
        "{:?}",
        got.notes
    );
    // 没读完的 XMP 说不准有没有标识
    let args = json!({"metadata": "strip_all"});
    let e = call_bytes("budget", "x.png", &bytes, "image_prep", args).unwrap_err();
    assert_eq!(e.kind, "metadata_unsupported");
    // 普通文字块超了只是不搬
    let note = |c: u8| {
        let data = [&b"Comment\0\0"[..], &zlib(&vec![c; 9 << 20])].concat();
        png_block(b"zTXt", &data)
    };
    let bytes = png_with(&[note(b'a'), note(b'b'), note(b'c')]);
    let got = extracted(&bytes);
    assert_eq!(got.text.len(), 1);
    let args = json!({"metadata": "strip_all"});
    call_bytes("budget", "x.png", &bytes, "image_prep", args).unwrap();
}

#[test]
fn strip_location_checks_the_erased_places_not_equal_values_elsewhere() {
    // GPSAltitude、XResolution 都是 72/1，GPSSpeed、另一处都是 0/1
    let bytes = tiff(
        vec![
            text_field(0x0110, "Sample Phone"),
            ratio_field(0x011a, &[(72, 1)]),
        ],
        vec![
            text_field(0x9003, "2024:05:01 10:20:30"),
            ratio_field(0xa404, &[(0, 1)]),
        ],
        vec![
            text_field(1, "N"),
            ratio_field(2, &[(22, 1), (57, 1), (7, 1)]),
            text_field(3, "E"),
            ratio_field(4, &[(43, 1), (12, 1), (38, 1)]),
            ratio_field(6, &[(72, 1)]),
            ratio_field(0x0d, &[(0, 1)]),
        ],
    );
    let clean = meta::exif::edit(&bytes, false, true, 320, 240).unwrap();
    let position = [57u32.to_le_bytes(), 1u32.to_le_bytes()].concat();
    assert!(bytes.windows(8).any(|w| w == position));
    assert!(!clean.windows(8).any(|w| w == position));
    let png = png_with(&[png_block(b"eXIf", &bytes)]);
    let args = json!({"metadata": "strip_location"});
    let out = call_bytes("same", "x.png", &png, "image_prep", args).unwrap();
    let info = call_bytes("same", "x.png", attachment(&out), "image_info", json!({})).unwrap();
    let exif = &info.data["metadata"]["exif"];
    assert_eq!(exif["model"], "Sample Phone");
    assert_eq!(exif["taken"], "2024-05-01 10:20:30");
    assert!(exif["gps"].is_null());
}

#[test]
fn losing_the_whole_exif_is_said_in_the_result() {
    let args = json!({"metadata": "strip_location"});
    let out = call_sample("dropped", "review-overlap.png", "image_prep", args).unwrap();
    assert!(
        out.text.contains("没带过来") && out.text.contains("EXIF"),
        "{}",
        out.text
    );
    let args = json!({"max_edge": 100});
    let out = call_sample("dropped", "review-overlap.png", "image_prep", args).unwrap();
    assert!(
        out.text.contains("没带过来") && out.text.contains("EXIF"),
        "{}",
        out.text
    );
}

#[test]
fn degrees_minutes_seconds_keep_their_places() {
    let read = |gps: Vec<Field>| {
        let png = png_with(&[png_block(b"eXIf", &tiff(Vec::new(), Vec::new(), gps))]);
        let info = call_bytes("dms", "x.png", &png, "image_info", json!({})).unwrap();
        (
            info.data["metadata"]["exif"]["gps"].clone(),
            info.data["metadata"]["notes"].to_string(),
        )
    };
    let lat = |v: &[(u32, u32)]| ratio_field(2, v);
    let lon = || ratio_field(4, &[(43, 1), (30, 1), (0, 1)]);
    let (gps, notes) = read(vec![
        text_field(1, "S"),
        lat(&[(22, 1), (30, 1), (36, 1)]),
        text_field(3, "W"),
        lon(),
    ]);
    assert_eq!(
        (gps["latitude"].as_f64(), gps["longitude"].as_f64()),
        (Some(-22.51), Some(-43.5))
    );
    assert_eq!(notes, "[]");
    for (what, n, v, w) in [
        (
            "分的分母是 0",
            Some("S"),
            vec![(22, 1), (30, 0), (36, 1)],
            Some("W"),
        ),
        (
            "分超过 60",
            Some("S"),
            vec![(22, 1), (75, 1), (0, 1)],
            Some("W"),
        ),
        ("少一位", Some("S"), vec![(22, 1), (30, 1)], Some("W")),
        (
            "纬度超过 90",
            Some("N"),
            vec![(91, 1), (0, 1), (0, 1)],
            Some("W"),
        ),
        ("没写南北", None, vec![(22, 1), (30, 1), (36, 1)], Some("W")),
        ("没写东西", Some("S"), vec![(22, 1), (30, 1), (36, 1)], None),
        (
            "方向写错",
            Some("X"),
            vec![(22, 1), (30, 1), (36, 1)],
            Some("W"),
        ),
    ] {
        let mut fields = Vec::new();
        fields.extend(n.map(|s| text_field(1, s)));
        fields.push(lat(&v));
        fields.extend(w.map(|s| text_field(3, s)));
        fields.push(lon());
        let (gps, notes) = read(fields);
        assert!(gps.is_null(), "{what}: {gps}");
        assert!(notes.contains("位置"), "{what}: {notes}");
    }
    // 海拔不合法只丢海拔
    let (gps, notes) = read(vec![
        text_field(1, "N"),
        lat(&[(22, 1), (30, 1), (36, 1)]),
        text_field(3, "E"),
        lon(),
        ratio_field(6, &[(5, 0)]),
    ]);
    assert_eq!(gps["latitude"], 22.51);
    assert!(gps["altitude"].is_null() && notes.contains("海拔"));
}

/// `image_render_svg` 画出的 PNG 带着 SVG 自己的和内嵌图里的标识；读不全的不画。
#[test]
fn rendering_an_svg_carries_its_marks() {
    let svg = |meta: &str| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="4"><metadata><r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><r:Description xmlns:a="http://www.tc260.org.cn/ns/AIGC/1.0/">{meta}</r:Description></r:RDF></metadata><rect width="8" height="4" fill="red"/></svg>"#
        )
    };
    let mark = r#"{"Label":"1","ContentProducer":"p"}"#;
    let marked = svg(&format!("<a:AIGC>{mark}</a:AIGC>"));
    let out = call_bytes(
        "rendermarks",
        "a.svg",
        marked.as_bytes(),
        "image_render_svg",
        json!({}),
    )
    .unwrap();
    let png = attachment(&out);
    let read = meta::extract(png, &sniff::probe(png).unwrap());
    assert_eq!(read.aigc.len(), 1);
    assert_eq!(read.aigc[0].raw, mark);
    assert!(out.text.contains("AI 生成标识"), "{}", out.text);
    assert_eq!(out.data["aigc"]["marks"][0]["raw"], mark);
    assert_eq!(out.data["bytes"], png.len());

    let out = call_bytes(
        "rendermarks",
        "a.svg",
        svg("").as_bytes(),
        "image_render_svg",
        json!({}),
    )
    .unwrap();
    assert!(!out.text.contains("标识"), "{}", out.text);
    assert_eq!(out.data["aigc"]["marks"], json!([]));

    let e = call_bytes(
        "rendermarks",
        "a.svg",
        svg("<a:AIGC/>").as_bytes(),
        "image_render_svg",
        json!({}),
    )
    .unwrap_err();
    assert_eq!(e.kind, "metadata_unsupported");
}

#[test]
fn a_picture_shrunk_for_the_limit_passes_the_check() {
    use engine_image::{office, verify};
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(320, 240)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let limits = office::OfficeLimits {
        max_pixels: 20_000,
        ..Default::default()
    };
    let source = png.into_inner();
    let p = office::prepare(&source, "pic.png", &limits, &Cancel::new()).unwrap();
    assert!(p.raster.width < 320);
    assert_eq!(
        verify::bitmap_within(&source, &p.raster.bytes, &limits),
        Ok(verify::Match::Redone)
    );
    // 没超上限的不许重新编码
    assert!(verify::bitmap(&source, &p.raster.bytes).is_err());
}

#[test]
fn removing_the_location_stays_within_the_byte_limit() {
    use engine_image::office;
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(320, 240)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let mut source = png.into_inner();
    let xml = xmp_packet(&format!(
        r#"<p:City xmlns:p="http://ns.adobe.com/photoshop/1.0/">City</p:City><d:title>photo</d:title>{}"#,
        " ".repeat(4096)
    ));
    source.splice(33..33, xmp_chunk(&xml, true));
    let limits = office::OfficeLimits {
        max_bytes: source.len() + 100,
        ..Default::default()
    };
    match office::prepare(&source, "pic.png", &limits, &Cancel::new()) {
        Ok(p) => assert!(
            p.raster.bytes.len() <= limits.max_bytes,
            "{} > {}",
            p.raster.bytes.len(),
            limits.max_bytes
        ),
        Err(Error::TooLarge(_)) => (),
        Err(e) => panic!("{e:?}"),
    }
}

/// 在 GIF 结尾前加一块 XMP；`split` 时照普通子块一段段写。
fn gif_with_xmp(xml: &str, split: bool) -> Vec<u8> {
    let mut gif = sample("anim.gif").to_vec();
    let mut block = b"\x21\xff\x0bXMP DataXMP".to_vec();
    if split {
        for part in xml.as_bytes().chunks(255) {
            block.push(part.len() as u8);
            block.extend_from_slice(part);
        }
    } else {
        block.extend_from_slice(xml.as_bytes());
        block.push(1);
        block.extend((0..=255u8).rev());
    }
    block.push(0);
    let end = gif.len() - 1;
    gif.splice(end..end, block);
    gif
}

const DJI: &str = r#"<j:GpsLatitude xmlns:j="http://www.dji.com/drone-dji/1.0/">22.95</j:GpsLatitude><j:DroneSerialNumber xmlns:j="http://www.dji.com/drone-dji/1.0/">SN42</j:DroneSerialNumber>"#;

#[test]
fn marks_in_a_gif_reach_the_new_format() {
    let xml = xmp_packet(&format!(
        r#"<t:AIGC>{{"Label":"1","ProduceID":"demo"}}</t:AIGC><d:title>photo</d:title>{DJI}"#
    ));
    for split in [false, true] {
        let source = gif_with_xmp(&xml, split);
        assert_eq!(extracted(&source).aigc.len(), 1);
        for (policy, title, place) in [
            ("keep", true, true),
            ("strip_location", true, false),
            ("strip_all", false, false),
        ] {
            for format in ["png", "jpeg"] {
                let out = call_bytes(
                    "gif-mark",
                    "a.gif",
                    &source,
                    "image_prep",
                    json!({"format":format,"metadata":policy}),
                )
                .unwrap();
                let new = extracted(attachment(&out));
                assert_eq!(new.aigc.len(), 1, "{policy} {format}");
                assert_eq!(new.aigc[0].raw, r#"{"Label":"1","ProduceID":"demo"}"#);
                assert_eq!(new.xmp[0].contains("photo"), title, "{policy} {format}");
                assert_eq!(new.xmp[0].contains("Gps"), place, "{policy} {format}");
            }
        }
    }
}

#[test]
fn a_gif_is_cleaned_in_place_however_its_xmp_is_stored() {
    use engine_image::{office, verify};
    let prepare = |b: &[u8]| office::prepare(b, "a.gif", &Default::default(), &Cancel::new());
    let mark = r#"<t:AIGC>{"Label":"1"}</t:AIGC>"#;
    let located = xmp_packet(&format!("{mark}{DJI}<d:title>photo</d:title>"));
    for split in [false, true] {
        let source = gif_with_xmp(&located, split);
        assert!(verify::bitmap(&source, &source).is_err());
        let p = prepare(&source).unwrap();
        assert_eq!(p.raster.bytes.len(), source.len());
        assert_eq!(
            verify::bitmap(&source, &p.raster.bytes),
            Ok(verify::Match::Stripped)
        );
        let new = extracted(&p.raster.bytes);
        assert_eq!(new.aigc.len(), 1);
        assert!(new.xmp[0].contains("photo") && !new.xmp[0].contains("SN42"));

        // 读不懂的整份抹掉；里面疑似有标识的不插
        let p = prepare(&gif_with_xmp("<x:broken GPSLatitude", split)).unwrap();
        assert!(!p.raster.unchanged);
        assert!(!sniff::probe(&p.raster.bytes).unwrap().has_xmp());
        let e = prepare(&gif_with_xmp("<x:broken AIGC", split)).unwrap_err();
        assert_eq!(e.kind(), "metadata_unsupported");
    }
}

/// 照普通子块写的一个扩展块。
fn gif_extension(label: u8, data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x21, label];
    for part in data.chunks(255) {
        out.push(part.len() as u8);
        out.extend_from_slice(part);
    }
    out.push(0);
    out
}

/// 注释里碰巧写着 XMP 块的开头：不是元数据，一个字节不动，也不能挡住后面真的那块。
#[test]
fn an_xmp_signature_inside_another_gif_block_is_plain_data() {
    use engine_image::office;
    let prepare = |b: &[u8]| office::prepare(b, "a.gif", &Default::default(), &Cancel::new());
    let mut fake = b"\x21\xff\x0bXMP DataXMP".to_vec();
    fake.extend([b'A'; 200]);
    let decoy = gif_extension(0xfe, &fake);
    let located = xmp_packet(&format!(
        r#"<t:AIGC>{{"Label":"1"}}</t:AIGC>{DJI}<d:title>photo</d:title>"#
    ));

    let mut plain = sample("anim.gif").to_vec();
    let end = plain.len() - 1;
    plain.splice(end..end, decoy.clone());
    assert!(!sniff::probe(&plain).unwrap().has_xmp());
    assert!(prepare(&plain).unwrap().raster.unchanged);

    for split in [false, true] {
        let mut source = gif_with_xmp(&located, split);
        source.splice(end..end, decoy.clone());
        let new = prepare(&source).unwrap().raster.bytes;
        assert_eq!(new.len(), source.len());
        assert_eq!(new[..end + decoy.len()], source[..end + decoy.len()]);
        let left = extracted(&new);
        assert_eq!((left.aigc.len(), left.xmp.len()), (1, 1));
        assert!(left.xmp[0].contains("photo") && !left.xmp[0].contains("SN42"));
    }
}

/// 块之间夹了杂字节：后面的 XMP 照样找得到、去得掉；分不清是不是别的块里的字就不插。
#[test]
fn stray_bytes_between_gif_blocks_do_not_hide_the_xmp() {
    use engine_image::office;
    let prepare = |b: &[u8]| office::prepare(b, "a.gif", &Default::default(), &Cancel::new());
    let located = xmp_packet(&format!("{DJI}<d:title>photo</d:title>"));
    let end = sample("anim.gif").len() - 1;
    for split in [false, true] {
        let mut source = gif_with_xmp(&located, split);
        source.splice(end..end, *b"\0\x55");
        let new = prepare(&source).unwrap().raster.bytes;
        assert_eq!(new[..end + 2], source[..end + 2]);
        let left = extracted(&new);
        assert!(left.xmp[0].contains("photo") && !left.xmp[0].contains("SN42"));
        // 结尾之后另接的一份
        let mut after = gif_with_xmp(&located, split);
        let block = after.split_off(end);
        after.extend_from_slice(b"\x3b");
        after.extend_from_slice(&block);
        assert!(!extracted(&prepare(&after).unwrap().raster.bytes).xmp[0].contains("SN42"));
    }

    let short = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><r:Description xmlns:e="http://ns.adobe.com/exif/1.0/" e:GPSLatitude="22"/></r:RDF></x:xmpmeta>"#;
    let inner = [
        b"\x21\xff\x0bXMP DataXMP",
        short.as_bytes(),
        b"\x01\xff\xfe",
    ]
    .concat();
    assert!(inner.len() < 256);
    let mut source = sample("anim.gif").to_vec();
    source.splice(
        end..end,
        [b"\x55".to_vec(), gif_extension(0xfe, &inner)].concat(),
    );
    assert_eq!(prepare(&source).unwrap_err().kind(), "metadata_unsupported");
}

/// 杂字节后面写满假开头的：只多找前几处，不会每处都扫到文件末尾。
#[test]
fn a_gif_full_of_fake_xmp_headers_is_read_quickly() {
    let mut source = sample("anim.gif").to_vec();
    let end = source.len() - 1;
    source.splice(
        end..end,
        [vec![0x55], b"\x21\xff\x0bXMP DataXMP".repeat(200_000)].concat(),
    );
    let start = std::time::Instant::now();
    assert!(sniff::probe(&source).is_ok());
    assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
}

/// 一份小端 EXIF：主目录一条方向，缩略图目录是 `fields`（标签、个数、值或位置），后面接 `data`（从 100 起）。
fn exif_with_thumbnail(fields: &[(u16, u32, u32)], data: &[u8]) -> Vec<u8> {
    let mut out = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x01\0\0\0\x1a\0\0\0".to_vec();
    out.extend((fields.len() as u16).to_le_bytes());
    for (tag, count, value) in fields {
        out.extend(tag.to_le_bytes());
        out.extend(4u16.to_le_bytes());
        out.extend(count.to_le_bytes());
        out.extend(value.to_le_bytes());
    }
    out.extend([0; 4]);
    assert!(out.len() <= 100);
    out.resize(100, 0);
    out.extend_from_slice(data);
    out
}

#[test]
fn every_thumbnail_range_is_cleared_or_the_edit_is_refused() {
    let edit = |fields: &[(u16, u32, u32)], data: &[u8]| {
        meta::exif::edit(&exif_with_thumbnail(fields, data), false, true, 10, 10)
    };
    let gone = |bytes: Vec<u8>| !bytes.windows(5).any(|w| w == b"THUMB");
    let arrays = |a: u32, b: u32| -> Vec<u8> {
        [a, b, 5, 5]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect()
    };
    let strips = [arrays(116, 121), b"THUMBTHUMB".to_vec()].concat();
    for (at, len) in [(0x0111, 0x0117), (0x0144, 0x0145)] {
        assert!(gone(edit(&[(at, 2, 100), (len, 2, 108)], &strips).unwrap()));
    }
    assert!(gone(
        edit(&[(0x0201, 1, 100), (0x0202, 1, 5)], b"THUMB").unwrap()
    ));
    // JPEG 那段盖着条带的位置表：清了前一组，后一组也要照原来的位置清
    let both = [
        (0x0111, 2, 100),
        (0x0117, 2, 108),
        (0x0201, 1, 100),
        (0x0202, 1, 16),
    ];
    assert!(gone(edit(&both, &strips).unwrap()));

    for (fields, why) in [
        (vec![(0x0201, 1, 100)], "只有位置"),
        (vec![(0x0202, 1, 5)], "只有长度"),
        (vec![(0x0111, 2, 100), (0x0117, 1, 5)], "个数不等"),
        (vec![(0x0201, 1, 100), (0x0202, 1, 5000)], "越界"),
        (vec![(0x0201, 1, u32::MAX), (0x0202, 1, 5)], "越界"),
        (vec![(0x0201, 1, 8), (0x0202, 1, 5)], "盖着目录"),
    ] {
        let e = edit(&fields, &strips).unwrap_err();
        assert_eq!(e.kind(), "metadata_unsupported", "{why}");
    }
}

#[test]
fn image_info_reads_the_marks_in_an_svg() {
    let source = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="50"><metadata>{}</metadata><rect width="80" height="50"/></svg>"#,
        xmp_packet(r#"<t:AIGC>{"Label":"1"}</t:AIGC>"#)
    );
    let info = call_bytes("svg", "a.svg", source.as_bytes(), "image_info", json!({})).unwrap();
    let png = call_bytes(
        "svg",
        "a.svg",
        source.as_bytes(),
        "image_render_svg",
        json!({}),
    )
    .unwrap();
    assert_eq!(info.data["metadata"]["aigc"], png.data["aigc"]);
}

const GUID: &str = "DB98DCF5191AEBA61DB956F59A45E8FC";

fn app1(head: &[u8], body: &[u8]) -> Vec<u8> {
    let mut out = vec![0xff, 0xe1];
    out.extend_from_slice(&((head.len() + body.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(head);
    out.extend_from_slice(body);
    out
}

/// 扩展 XMP 拆成几段，每段一个 APP1。
fn extension(xml: &str) -> Vec<Vec<u8>> {
    let chunks = xml.as_bytes().chunks(60_000).enumerate();
    chunks
        .map(|(i, chunk)| {
            let mut head = b"http://ns.adobe.com/xmp/extension/\0".to_vec();
            head.extend_from_slice(GUID.as_bytes());
            head.extend_from_slice(&(xml.len() as u32).to_be_bytes());
            head.extend_from_slice(&((i * 60_000) as u32).to_be_bytes());
            app1(&head, chunk)
        })
        .collect()
}

fn jpeg_with(segments: &[Vec<u8>]) -> Vec<u8> {
    let mut jpeg = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(16, 16)
        .write_to(&mut jpeg, image::ImageFormat::Jpeg)
        .unwrap();
    let mut jpeg = jpeg.into_inner();
    jpeg.splice(20..20, segments.concat());
    jpeg
}

const XAP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";

/// 插进文档后读不出 `secret`，独立核对也拦得下原图、认得出只少了元数据。
fn gone(source: &[u8], name: &str, secret: &str) {
    use engine_image::{office, verify};
    let p = office::prepare(source, name, &Default::default(), &Cancel::new()).unwrap();
    assert!(!p.raster.unchanged, "{name} {secret}");
    let kept = String::from_utf8_lossy(&p.raster.bytes);
    assert!(!kept.contains(secret), "{name} {secret}");
    if sniff::probe(source).unwrap().format == p.raster.format {
        assert!(verify::bitmap(source, source).is_err(), "{name} {secret}");
        assert_eq!(
            verify::bitmap(source, &p.raster.bytes),
            Ok(verify::Match::Stripped),
            "{name} {secret}"
        );
    } else {
        assert_eq!(
            verify::bitmap(source, &p.raster.bytes),
            Ok(verify::Match::Redone)
        );
    }
}

#[test]
fn a_location_in_extended_xmp_is_removed() {
    use engine_image::{office, verify};
    let main = xmp_packet(&format!(
        r#"<n:HasExtendedXMP xmlns:n="http://ns.adobe.com/xmp/note/">{GUID}</n:HasExtendedXMP>"#
    ));
    let source = |segments: Vec<Vec<u8>>| {
        let mut all = vec![app1(XAP, main.as_bytes())];
        all.extend(segments);
        jpeg_with(&all)
    };
    let filler = format!("<d:description>{}</d:description>", "T".repeat(66_000));
    let named = |ns: &str, name: &str| {
        extension(&xmp_packet(&format!(
            r#"{filler}<any:{name} xmlns:any="{ns}">Private</any:{name}>"#
        )))
    };
    for (ns, name) in [
        ("http://ns.adobe.com/photoshop/1.0/", "State"),
        ("http://ns.adobe.com/photoshop/1.0/", "City"),
        ("http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/", "Location"),
        (
            "http://iptc.org/std/Iptc4xmpExt/2008-02-29/",
            "LocationShown",
        ),
        ("http://ns.adobe.com/exif/1.0/", "GPSLatitude"),
        ("http://ns.adobe.com/exif/1.0/aux/", "SerialNumber"),
    ] {
        let mut segments = named(ns, name);
        assert_eq!(segments.len(), 2);
        // 段的先后不管，照偏移拼
        segments.reverse();
        gone(&source(segments), "a.jpg", "Private");
    }

    // 没有位置的不动
    let plain = source(extension(&xmp_packet(&filler)));
    let p = office::prepare(&plain, "a.jpg", &Default::default(), &Cancel::new()).unwrap();
    assert!(p.raster.unchanged);
    assert_eq!(verify::bitmap(&plain, &plain), Ok(verify::Match::Same));

    // 缺一段、重一段、不是 XML 的拼不出来，整个去掉
    let segments = named("http://ns.adobe.com/photoshop/1.0/", "State");
    gone(&source(vec![segments[1].clone()]), "a.jpg", "Private");
    let segments = extension(
        &xmp_packet(&format!(
            r#"{filler}<p:State xmlns:p="http://ns.adobe.com/photoshop/1.0/">Private</p:State>"#
        ))
        .replace(r#"xmlns:t="http://www.tc260.org.cn/ns/AIGC/1.0/""#, ""),
    );
    let twice = vec![
        segments[0].clone(),
        segments[1].clone(),
        segments[1].clone(),
    ];
    gone(&source(twice), "a.jpg", "Private");
    gone(&source(extension("Private words")), "a.jpg", "Private");

    // 里面有标识的不能跟着扔
    let marked = extension(&xmp_packet(&format!(
        r#"<t:AIGC>{{"Label":"1"}}</t:AIGC>{DJI}"#
    )));
    let e = office::prepare(
        &source(marked),
        "a.jpg",
        &Default::default(),
        &Cancel::new(),
    )
    .unwrap_err();
    assert_eq!(e.kind(), "metadata_unsupported");
}

/// 别的地方也藏得住位置：哪种格式、哪种块都一样去。
#[test]
fn a_location_is_removed_wherever_it_is_written() {
    let dji = xmp_packet(DJI);
    let state = xmp_packet(
        r#"<p:State xmlns:p="http://ns.adobe.com/photoshop/1.0/">SN42</p:State><d:title>photo</d:title>"#,
    );
    gone(&jpeg_with(&[app1(XAP, dji.as_bytes())]), "a.jpg", "SN42");
    gone(&png_with(&[xmp_chunk(&dji, false)]), "a.png", "SN42");
    gone(&png_with(&[xmp_chunk(&state, true)]), "a.png", "SN42");
    // XMP 写在 tEXt、zTXt 里
    let text = [b"XML:com.adobe.xmp\0", state.as_bytes()].concat();
    gone(&png_with(&[png_block(b"tEXt", &text)]), "a.png", "SN42");
    let packed = [&b"XML:com.adobe.xmp\0\0"[..], &zlib(state.as_bytes())].concat();
    gone(
        &png_with(&[png_block(b"zTXt", &packed)]),
        "a.png",
        "com.adobe",
    );
    let key = png_block(b"tEXt", b"photoshop:State\0SN42");
    gone(&png_with(&[key]), "a.png", "SN42");

    // EXIF 主表里的 IPTC 块
    let iptc = b"\x1c\x02\x5a\0\x04SN42".to_vec();
    let exif = tiff(
        vec![text_field(0x0110, "X100"), (0x83bb, 7, 9, iptc)],
        vec![],
        vec![],
    );
    gone(&jpeg_with(&[app1(b"Exif\0\0", &exif)]), "a.jpg", "SN42");
    gone(&png_with(&[png_block(b"eXIf", &exif)]), "a.png", "SN42");

    // 结尾后面附的图只有 XMP
    let mut tail = jpeg_with(&[]);
    let unmarked = state.replace(r#"xmlns:t="http://www.tc260.org.cn/ns/AIGC/1.0/""#, "");
    tail.extend(jpeg_with(&[app1(XAP, unmarked.as_bytes())]));
    gone(&tail, "a.jpg", "SN42");

    // WebP 的 XMP 块
    let mut webp = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(16, 16)
        .write_to(&mut webp, image::ImageFormat::WebP)
        .unwrap();
    let webp = webp.into_inner();
    for xml in [dji, state] {
        let mut chunk = b"XMP ".to_vec();
        chunk.extend_from_slice(&(xml.len() as u32).to_le_bytes());
        chunk.extend_from_slice(xml.as_bytes());
        chunk.resize(chunk.len().next_multiple_of(2), 0);
        let mut source = webp.clone();
        source.extend(chunk);
        let size = (source.len() - 8) as u32;
        source[4..8].copy_from_slice(&size.to_le_bytes());
        gone(&source, "a.webp", "SN42");
    }
}

#[test]
fn a_raw_iptc_profile_counts_as_removable() {
    use engine_image::{office, verify};
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(16, 16)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let mut source = png.into_inner();
    source.splice(
        33..33,
        png_block(
            b"tEXt",
            b"Raw profile type iptc\0\niptc\n       8\n1c025a0003414243\n",
        ),
    );
    let p = office::prepare(&source, "pic.png", &Default::default(), &Cancel::new()).unwrap();
    assert!(!p.raster.unchanged);
    assert_eq!(
        verify::bitmap(&source, &p.raster.bytes),
        Ok(verify::Match::Stripped)
    );
}

/// 一份 Photoshop 资源：编号、内容，凑成偶数。
fn resource(id: u16, body: &[u8]) -> Vec<u8> {
    let mut out = b"8BIM".to_vec();
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.extend_from_slice(body);
    out.resize(out.len().next_multiple_of(2), 0);
    out
}

fn app13(body: &[u8]) -> Vec<u8> {
    let mut out = app1(b"Photoshop 3.0\0", body);
    out[1] = 0xed;
    out
}

/// ImageMagick 的写法：名字一行、长度一行，再是一行行十六进制。
fn raw_profile(name: &str, body: &[u8], compressed: bool) -> Vec<u8> {
    let mut text = format!("\n{name}\n{:8}\n", body.len());
    for row in body.chunks(36) {
        text.extend(row.iter().map(|b| format!("{b:02x}")));
        text.push('\n');
    }
    let mut data = format!("Raw profile type {name}\0").into_bytes();
    if compressed {
        data.push(0);
        data.extend(zlib(text.as_bytes()));
        png_block(b"zTXt", &data)
    } else {
        data.extend(text.into_bytes());
        png_block(b"tEXt", &data)
    }
}

/// 16×16 的 TIFF，主表里多一条。
fn tiff_with(tag: u16, body: &[u8]) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(16, 16)
        .write_to(&mut out, image::ImageFormat::Tiff)
        .unwrap();
    let mut out = out.into_inner();
    let at = u32::from_le_bytes(out[4..8].try_into().unwrap()) as usize;
    let count = u16::from_le_bytes([out[at], out[at + 1]]);
    let mut table = out[at..at + 2 + 12 * usize::from(count)].to_vec();
    table[..2].copy_from_slice(&(count + 1).to_le_bytes());
    table.extend_from_slice(&tag.to_le_bytes());
    table.extend_from_slice(&1u16.to_le_bytes());
    table.extend_from_slice(&(body.len() as u32).to_le_bytes());
    table.extend_from_slice(&(out.len() as u32).to_le_bytes());
    table.extend_from_slice(&[0; 4]);
    out.extend_from_slice(body);
    let at = out.len() as u32;
    out[4..8].copy_from_slice(&at.to_le_bytes());
    out.extend(table);
    out
}

/// 去位置时整块删掉的东西里有标识：报错，不能跟着没了；没有标识的照删。
#[test]
fn a_mark_inside_a_removed_block_is_never_lost() {
    use engine_image::{office, verify};
    let mark = r#"<t:AIGC>{"Label":"1","ProduceID":"demo"}</t:AIGC>"#;
    // 没有标识的那份也声明了标识的命名空间
    let xml = |marked: bool| xmp_packet(&format!("{}{DJI}", if marked { mark } else { "" }));
    let comment = |marked: bool| {
        let text = if marked {
            r#"{"AIGC":{"Label":"1"}}"#
        } else {
            "shot on a phone"
        };
        let data = [b"ASCII\0\0\0", text.as_bytes()].concat();
        tiff(vec![], vec![(0x9286, 7, data.len() as u32, data)], vec![])
    };
    // 前面垫一份 IPTC（写着城市）和缩略图，标识不在第一条
    let photoshop = |marked: bool| {
        [
            resource(0x0404, b"\x1c\x02\x5a\0\x04SN42"),
            resource(0x040c, &[0xd8; 301]),
            resource(0x0424, xml(marked).as_bytes()),
        ]
        .concat()
    };
    let xap = |marked: bool| [XAP, xml(marked).as_bytes()].concat();
    let split = |marked: bool| {
        let all = photoshop(marked);
        let (a, b) = all.split_at(all.len() - 250);
        jpeg_with(&[app13(a), app13(b)])
    };
    let exif = |marked: bool| {
        let body = photoshop(marked);
        tiff(vec![(0x8649, 1, body.len() as u32, body)], vec![], vec![])
    };
    type Make<'a> = Box<dyn Fn(bool) -> Vec<u8> + 'a>;
    let cases: Vec<(&str, Make<'_>)> = vec![
        (
            "xmp.png",
            Box::new(|m| png_with(&[raw_profile("xmp", xml(m).as_bytes(), true)])),
        ),
        (
            "text-xmp.png",
            Box::new(|m| png_with(&[raw_profile("xmp", xml(m).as_bytes(), false)])),
        ),
        (
            "app1.png",
            Box::new(|m| png_with(&[raw_profile("APP1", &xap(m), true)])),
        ),
        (
            "exif.png",
            Box::new(|m| {
                let body = [b"Exif\0\0".to_vec(), comment(m)].concat();
                png_with(&[raw_profile("exif", &body, true)])
            }),
        ),
        (
            "iptc.png",
            Box::new(|m| png_with(&[raw_profile("iptc", &photoshop(m), true)])),
        ),
        (
            "8bim.png",
            Box::new(|m| png_with(&[raw_profile("8bim", &photoshop(m), false)])),
        ),
        (
            "exif-block.png",
            Box::new(|m| png_with(&[png_block(b"eXIf", &exif(m))])),
        ),
        (
            "app13.jpg",
            Box::new(|m| jpeg_with(&[app13(&photoshop(m))])),
        ),
        ("split.jpg", Box::new(split)),
        (
            "exif.jpg",
            Box::new(|m| jpeg_with(&[app1(b"Exif\0\0", &exif(m))])),
        ),
        ("irb.tif", Box::new(|m| tiff_with(0x8649, &photoshop(m)))),
    ];
    for (name, make) in &cases {
        let marked = make(true);
        let prepare = |b: &[u8]| office::prepare(b, name, &Default::default(), &Cancel::new());
        let p = prepare(&make(false)).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert!(!p.raster.unchanged, "{name}");
        assert!(
            verify::bitmap(&make(false), &p.raster.bytes).is_ok(),
            "{name}"
        );
        // 独立核对自己也看得出少了标识
        assert_eq!(
            verify::bitmap(&marked, &p.raster.bytes),
            Err("的 AI 生成标识和原图不一样".into()),
            "{name}"
        );
        let e = prepare(&marked).map(|p| p.notes).unwrap_err();
        assert_eq!(e.kind(), "metadata_unsupported", "{name}");
        for policy in ["strip_location", "strip_all"] {
            for (source, ok) in [(&marked, false), (&make(false), true)] {
                let out = call_bytes(
                    "removed-mark",
                    name,
                    source,
                    "image_prep",
                    json!({"metadata":policy}),
                );
                match out {
                    Ok(_) => assert!(ok, "{name} {policy}"),
                    Err(e) => assert!(!ok && e.kind == "metadata_unsupported", "{name} {e:?}"),
                }
            }
        }
    }
    // 全留的：原样交回没事，换格式时这些块带不走
    let keep = |name: &str, source: &[u8], format: &str| {
        call_bytes(
            "removed-mark-keep",
            name,
            source,
            "image_prep",
            json!({"format":format,"metadata":"keep"}),
        )
    };
    for (name, make) in &cases {
        let (same, other) = match name.rsplit_once('.').unwrap().1 {
            "png" => ("png", "jpeg"),
            "jpg" => ("jpeg", "png"),
            // 整个文件就是 TIFF 的，换了格式只带描述性的几项
            _ => ("", "png"),
        };
        if !same.is_empty() {
            assert!(keep(name, &make(true), same).is_ok(), "{name}");
        }
        // EXIF 换格式照带，块还在里面
        let carried = name.starts_with("exif-block") || *name == "exif.jpg";
        assert_eq!(keep(name, &make(true), other).is_ok(), carried, "{name}");
        assert!(keep(name, &make(false), other).is_ok(), "{name}");
    }

    // SVG 里嵌的图也一样
    let hex = percent(&cases[7].1(true));
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="30"><image width="40" height="30" href="data:image/jpeg,{hex}"/></svg>"#
    );
    let e = office::prepare(svg.as_bytes(), "a.svg", &Default::default(), &Cancel::new());
    assert_eq!(e.unwrap_err().kind(), "metadata_unsupported");
}

fn percent(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("%{b:02X}")).collect()
}

#[test]
fn a_part_over_the_limit_is_refused_even_when_unchanged() {
    use engine_image::{office::OfficeLimits, verify};
    let source = jpeg_with(&[]);
    for limits in [
        OfficeLimits {
            max_pixels: 100,
            ..Default::default()
        },
        OfficeLimits {
            max_bytes: source.len() - 1,
            ..Default::default()
        },
    ] {
        assert!(verify::bitmap_within(&source, &source, &limits).is_err());
        assert!(verify::bitmap_within(b"<svg/>", &source, &limits).is_err());
    }
    let limits = OfficeLimits::default();
    assert_eq!(
        verify::bitmap_within(&source, &source, &limits),
        Ok(verify::Match::Same)
    );
}

/// 整块要删的东西里：写法像标识的（键、属性）才算，正文里提到 AIGC 的不算。
#[test]
fn only_something_shaped_like_a_mark_blocks_the_removal() {
    use engine_image::{office, verify};
    let wide = |text: &str, le: bool| -> Vec<u8> {
        let units = text.encode_utf16();
        let bytes = units.flat_map(|u| if le { u.to_le_bytes() } else { u.to_be_bytes() });
        b"UNICODE\0".iter().copied().chain(bytes).collect()
    };
    let ascii = |text: &str| [b"ASCII\0\0\0", text.as_bytes()].concat();
    let exif = |comment: Vec<u8>| {
        tiff(
            vec![],
            vec![(0x9286, 7, comment.len() as u32, comment)],
            vec![],
        )
    };
    let caption = |text: &str| {
        let mut out = b"\x1c\x02\x5a\0\x04Rome\x1c\x02\x78".to_vec();
        out.extend_from_slice(&(text.len() as u16).to_be_bytes());
        out.extend_from_slice(text.as_bytes());
        out
    };
    let bare = r#"{"Label":"1","ContentProducer":"示例","ProduceID":"demo"}"#;
    let xml = |body: &str| xmp_packet(body).into_bytes();
    let attribute = |value: &str| {
        xmp_packet("")
            .replace("rdf:about=\"\"", &format!("rdf:about=\"\" t:AIGC={value}"))
            .into_bytes()
    };
    // 说明、资源编号、raw profile 的名字、内容、是不是标识
    let cases: Vec<(&str, u16, &str, Vec<u8>, bool)> = vec![
        ("bare", 0x0422, "exif", exif(ascii(bare)), true),
        ("utf-16 le", 0x0422, "exif", exif(wide(bare, true)), true),
        ("utf-16 be", 0x0422, "exif", exif(wide(bare, false)), true),
        (
            "utf-16 keyed",
            0x0422,
            "exif",
            exif(wide(r#"{"AIGC" : {"Label":"1"}}"#, true)),
            true,
        ),
        (
            "escaped",
            0x0422,
            "exif",
            exif(ascii(r#"{"data":"{\"AIGC\":{\"Label\":\"1\"}}"}"#)),
            true,
        ),
        (
            "escaped as code points",
            0x0422,
            "exif",
            exif(ascii(r#"{"data":"{\u0022AIGC\u0022:{}}"}"#)),
            true,
        ),
        (
            "entities",
            0x0424,
            "xmp",
            xml(
                "<d:source>{&quot;Label&quot;:&quot;1&quot;,&quot;ProduceID&quot;:&quot;demo&quot;}</d:source>",
            ),
            true,
        ),
        ("attribute", 0x0424, "xmp", attribute("'demo'"), true),
        ("element", 0x0424, "xmp", xml("<t:AIGC>demo</t:AIGC>"), true),
        (
            "nested",
            0x0424,
            "xmp",
            xml("<t:AIGC><rdf:Alt><rdf:li>demo</rdf:li></rdf:Alt></t:AIGC>"),
            true,
        ),
        (
            "caption",
            0x0404,
            "iptc",
            caption("AIGC conference 2026"),
            false,
        ),
        (
            "quoted caption",
            0x0404,
            "iptc",
            caption(r#"The "AIGC" label, see www.tc260.org.cn"#),
            false,
        ),
        (
            "value",
            0x0422,
            "exif",
            exif(ascii(r#"{"topic":"AIGC","Label":"x"}"#)),
            false,
        ),
        (
            "utf-16 value",
            0x0422,
            "exif",
            exif(wide(r#"{"topic":"AIGC"}"#, true)),
            false,
        ),
        (
            "title",
            0x0424,
            "xmp",
            xml("<d:title>AIGC conference</d:title>"),
            false,
        ),
        ("empty attribute", 0x0424, "xmp", attribute("\"\""), false),
        (
            "empty element",
            0x0424,
            "xmp",
            xml("<t:AIGC></t:AIGC>"),
            false,
        ),
        ("closed element", 0x0424, "xmp", xml("<t:AIGC />"), false),
    ];
    let clean = |bytes: &[u8]| {
        office::prepare(bytes, "a", &Default::default(), &Cancel::new()).map(|p| p.raster.bytes)
    };
    let none = {
        let body = resource(0x0404, &caption("Rome"));
        (
            clean(&jpeg_with(&[app13(&body)])).unwrap(),
            clean(&png_with(&[raw_profile("iptc", &body, true)])).unwrap(),
        )
    };
    for (what, id, profile, body, marked) in cases {
        let block = resource(id, &body);
        let tiffs = tiff(
            vec![(0x8649, 1, block.len() as u32, block.clone())],
            vec![],
            vec![],
        );
        for (at, source, part) in [
            ("app13", jpeg_with(&[app13(&block)]), &none.0),
            ("exif", jpeg_with(&[app1(b"Exif\0\0", &tiffs)]), &none.0),
            (
                "raw",
                png_with(&[raw_profile(profile, &body, true)]),
                &none.1,
            ),
            ("tiff", tiff_with(0x8649, &block), &none.1),
        ] {
            let checked = verify::bitmap(&source, part);
            assert_eq!(checked.is_err(), marked, "{what} {at} {checked:?}");
            match clean(&source) {
                Ok(_) => assert!(!marked, "{what} {at}"),
                Err(e) => assert!(
                    marked && e.kind() == "metadata_unsupported",
                    "{what} {at} {e:?}"
                ),
            }
            let out = call_bytes(
                "shaped",
                "a",
                &source,
                "image_prep",
                json!({"metadata":"strip_location"}),
            );
            assert_eq!(out.is_err(), marked, "{what} {at}");
        }
    }
}
