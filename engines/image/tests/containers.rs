//! 容器本身的写法：坏掉、没写完的文件，PNG 的 `cICP`，APNG 的封面，HEIC 的方向和裁切框。
#![cfg(feature = "samples")]

use engine_core::Cancel;
use engine_core::call::{AttachmentContent, LocalHost, Output, ToolError};
use engine_image::office::{OfficeLimits, prepare};
#[cfg(target_os = "macos")]
use engine_image::sniff;
use engine_image::{Error, decode, samples};
use image::{Rgba, RgbaImage};
use serde_json::{Value, json};

fn sample(name: &str) -> Vec<u8> {
    static SAMPLES: std::sync::OnceLock<Vec<(String, Vec<u8>)>> = std::sync::OnceLock::new();
    SAMPLES
        .get_or_init(samples::generate)
        .iter()
        .find(|(n, _)| n == name)
        .unwrap_or_else(|| panic!("没有样本 {name}"))
        .1
        .clone()
}

fn call(tool: &str, name: &str, bytes: &[u8], mut args: Value) -> Result<Output, ToolError> {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "engine-image-containers-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(name);
    std::fs::write(&file, bytes).unwrap();
    args["file"] = json!(file);
    let cancel = Cancel::new();
    let out = engine_image::tools::call(tool, &args, &LocalHost { yes: true }.ctx(&cancel));
    std::fs::remove_dir_all(&dir).unwrap();
    out
}

fn file(out: &Output) -> &[u8] {
    let AttachmentContent::Bytes(bytes) = &out.attachments[0].content else {
        panic!("附件应在内存");
    };
    bytes
}

fn pixels(bytes: &[u8]) -> RgbaImage {
    image::load_from_memory(bytes).unwrap().into_rgba8()
}

fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = (data.len() as u32).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc = flate2::Crc::new();
    crc.update(&out[4..]);
    out.extend_from_slice(&crc.sum().to_be_bytes());
    out
}

/// 压好的 RGB8 纯色像素。
fn solid(w: u32, h: u32, c: [u8; 3]) -> Vec<u8> {
    use std::io::Write;
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    for _ in 0..h {
        z.write_all(&[0]).unwrap();
        z.write_all(&c.repeat(w as usize)).unwrap();
    }
    z.finish().unwrap()
}

/// 签名和 IHDR（RGB8）加上几块。
fn png(w: u32, h: u32, chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = [w.to_be_bytes(), h.to_be_bytes()].concat();
    header.extend_from_slice(&[8, 2, 0, 0, 0]);
    out.extend(chunk(b"IHDR", &header));
    for (kind, data) in chunks {
        out.extend(chunk(kind, data));
    }
    out
}

fn has_chunk(png: &[u8], kind: &[u8; 4]) -> bool {
    let mut at = 8;
    while at + 8 <= png.len() {
        if &png[at + 4..at + 8] == kind {
            return true;
        }
        at += 12 + u32::from_be_bytes(png[at..at + 4].try_into().unwrap()) as usize;
    }
    false
}

fn near(p: &Rgba<u8>, c: [u8; 3], by: i32) -> bool {
    (0..3).all(|i| (i32::from(p[i]) - i32::from(c[i])).abs() <= by)
}

// ---- 坏掉、没写完的 ----

fn eoi(jpeg: &[u8]) -> usize {
    assert!(jpeg.ends_with(&[0xff, 0xd9]));
    jpeg.len() - 2
}

#[test]
fn files_without_picture_data_are_refused_everywhere() {
    let png = sample("photo.png");
    let jpeg = sample("oriented-1.jpg");
    let sos = jpeg.windows(2).position(|w| w == [0xff, 0xda]).unwrap();
    let header = usize::from(u16::from_be_bytes([jpeg[sos + 2], jpeg[sos + 3]]));
    let mut no_scan = jpeg[..sos].to_vec();
    no_scan.extend_from_slice(&[0xff, 0xd9]);
    let mut empty_scan = jpeg[..sos + 2 + header].to_vec();
    empty_scan.extend_from_slice(&[0xff, 0xd9]);
    let mut no_idat = png[..33].to_vec();
    no_idat.extend(chunk(b"IEND", &[]));
    let mut long_idat = png[..33].to_vec();
    long_idat.extend_from_slice(b"\0\xff\xff\xffIDATshort");
    let gif = sample("anim.gif");
    let gif = gif[..gif.iter().rposition(|&b| b == 0x2c).unwrap() + 11].to_vec();
    for (name, bytes) in [
        ("head.png", png[..33].to_vec()),
        ("no-idat.png", no_idat),
        ("long-idat.png", long_idat),
        ("no-scan.jpg", no_scan),
        ("empty-scan.jpg", empty_scan),
        ("cut-scan.jpg", jpeg[..sos].to_vec()),
    ] {
        for policy in ["keep", "strip_location", "strip_all"] {
            let e = call("image_prep", name, &bytes, json!({"metadata": policy})).unwrap_err();
            assert_eq!(e.kind, "decode_failed", "{name} {policy}");
        }
        let e = prepare(&bytes, name, &OfficeLimits::default(), &Cancel::new()).unwrap_err();
        assert!(matches!(e, Error::DecodeFailed(_)), "{name}: {e:?}");
        let info = call("image_info", name, &bytes, json!({})).unwrap();
        assert!(info.text.contains("不完整"), "{name}: {}", info.text);
    }
    // 第二帧截断的动图：不当完整的原样交
    let p = prepare(&gif, "cut.gif", &OfficeLimits::default(), &Cancel::new()).unwrap();
    assert!(!p.raster.unchanged);
}

#[test]
fn unfinished_files_that_still_decode_are_rewritten() {
    let jpeg = sample("oriented-1.jpg");
    let open = jpeg[..eoi(&jpeg)].to_vec();
    let whole = pixels(&jpeg);
    for policy in ["keep", "strip_all"] {
        let out = call("image_prep", "open.jpg", &open, json!({"metadata": policy})).unwrap();
        assert_eq!(out.data["unchanged"], false, "{policy}");
        assert!(file(&out).ends_with(&[0xff, 0xd9]));
        assert!(out.text.contains("没写完"), "{}", out.text);
        let got = pixels(file(&out));
        assert_eq!(got.dimensions(), whole.dimensions());
        assert!(near(got.get_pixel(20, 20), [220, 30, 30], 12));
    }
    let p = prepare(&open, "open.jpg", &OfficeLimits::default(), &Cancel::new()).unwrap();
    assert!(!p.raster.unchanged && p.raster.bytes.ends_with(&[0xff, 0xd9]));
    assert!(p.notes[0].contains("没写完"), "{:?}", p.notes);

    // PNG 少了 IEND 解码器不收，不硬救
    let png = sample("photo.png");
    let open = &png[..png.len() - 12];
    let e = call("image_prep", "open.png", open, json!({})).unwrap_err();
    assert_eq!(e.kind, "decode_failed");
    let e = prepare(open, "open.png", &OfficeLimits::default(), &Cancel::new()).unwrap_err();
    assert!(matches!(e, Error::DecodeFailed(_)));
}

#[test]
fn data_after_the_end_marker_does_not_matter() {
    let mut jpeg = sample("oriented-1.jpg");
    jpeg.extend_from_slice(b"motion photo tail");
    let mut png = sample("photo.png");
    png.extend_from_slice(b"tail");
    let mut gif = sample("anim.gif");
    gif.extend_from_slice(b"\0\0");
    for (name, bytes) in [("a.jpg", &jpeg), ("a.png", &png), ("a.gif", &gif)] {
        let p = prepare(bytes, name, &OfficeLimits::default(), &Cancel::new()).unwrap();
        assert!(p.raster.unchanged && p.raster.bytes == *bytes, "{name}");
    }
    let out = call("image_prep", "a.jpg", &jpeg, json!({})).unwrap();
    assert_eq!(out.data["unchanged"], true);
}

// ---- PNG 的 cICP ----

fn cicp_png(cicp: [u8; 4], extra: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut chunks = vec![(b"cICP", cicp.to_vec())];
    chunks.extend(extra.iter().cloned());
    chunks.push((b"IDAT", solid(64, 48, [200, 100, 50])));
    chunks.push((b"IEND", Vec::new()));
    png(64, 48, &chunks)
}

#[cfg(target_os = "macos")]
#[test]
fn cicp_beats_the_other_colour_chunks_and_is_converted() {
    for extra in [vec![], vec![(b"sRGB", vec![0u8])]] {
        let bytes = cicp_png([12, 13, 0, 1], &extra);
        let info = call("image_info", "p3.png", &bytes, json!({})).unwrap();
        assert_eq!(info.data["color_space"], "Display P3");
        for format in ["png", "jpeg"] {
            let out = call("image_prep", "p3.png", &bytes, json!({"format": format})).unwrap();
            assert_eq!(out.data["unchanged"], false);
            assert!(out.text.contains("从 Display P3 转成 sRGB"), "{}", out.text);
            let got = pixels(file(&out));
            assert!(near(got.get_pixel(9, 9), [215, 93, 31], 6), "{format}");
            assert!(!has_chunk(file(&out), b"cICP"));
        }
        let crop = json!({"box": {"x": 0, "y": 0, "w": 8, "h": 8}});
        let out = call("image_crop", "p3.png", &bytes, crop).unwrap();
        assert!(near(pixels(file(&out)).get_pixel(1, 1), [215, 93, 31], 3));
    }
    // 旁边的 ICC 不作数：BT.2020 的按 BT.2020 转，写明 sRGB 的不照 ICC 转
    let p3 = sample("p3.jpg");
    let icc = engine_image::meta::extract(&p3, &sniff::probe(&p3).unwrap())
        .icc
        .unwrap();
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut z, &icc).unwrap();
    let iccp = vec![(b"iCCP", [&b"p3\0\0"[..], &z.finish().unwrap()].concat())];
    for (cicp, want) in [
        ([9, 14, 0, 1], [239, 63, 6]),
        ([1, 13, 0, 1], [200, 100, 50]),
    ] {
        let bytes = cicp_png(cicp, &iccp);
        let args = json!({"format": "png", "max_edge": 32});
        let out = call("image_prep", "both.png", &bytes, args).unwrap();
        assert!(
            near(pixels(file(&out)).get_pixel(9, 9), want, 3),
            "{cicp:?}"
        );
        assert!(!has_chunk(file(&out), b"iCCP"));
    }
    let out = call(
        "image_prep",
        "hdr.png",
        &cicp_png([9, 16, 0, 1], &[]),
        json!({"format": "png"}),
    )
    .unwrap();
    assert!(
        out.text.contains("PQ") && out.text.contains("高光"),
        "{}",
        out.text
    );
}

#[test]
fn srgb_cicp_is_left_alone() {
    let bytes = cicp_png([1, 13, 0, 1], &[]);
    let info = call("image_info", "s.png", &bytes, json!({})).unwrap();
    assert_eq!(info.data["color_space"], "sRGB");
    let out = call("image_prep", "s.png", &bytes, json!({})).unwrap();
    assert_eq!(out.data["unchanged"], true);
}

#[test]
fn cicp_the_system_cannot_convert_is_said_and_kept_in_png() {
    // 4 / 4 系统不认；窄范围的系统会当成全范围
    for (cicp, name) in [([4, 4, 0, 1], "cICP 4/4"), ([12, 13, 0, 0], "窄范围")] {
        let bytes = cicp_png(cicp, &[]);
        let args = json!({"format": "png", "max_edge": 32});
        let out = call("image_prep", "x.png", &bytes, args).unwrap();
        assert!(
            out.text.contains(name) && out.text.contains("没转 sRGB"),
            "{}",
            out.text
        );
        assert!(has_chunk(file(&out), b"cICP"), "{name}");
        assert!(near(pixels(file(&out)).get_pixel(9, 9), [200, 100, 50], 1));
        let args = json!({"format": "jpeg"});
        let out = call("image_prep", "x.png", &bytes, args).unwrap();
        assert!(out.text.contains("颜色可能"), "{}", out.text);
        let crop = json!({"box": {"x": 0, "y": 0, "w": 8, "h": 8}});
        let out = call("image_crop", "x.png", &bytes, crop).unwrap();
        assert!(out.text.contains("没转 sRGB"), "{}", out.text);
        let small = OfficeLimits {
            max_pixels: 1000,
            ..OfficeLimits::default()
        };
        let p = prepare(&bytes, "x.png", &small, &Cancel::new()).unwrap();
        assert!(has_chunk(&p.raster.bytes, b"cICP"));
        assert!(p.notes[0].contains("没转 sRGB"), "{:?}", p.notes);
    }
}

// ---- APNG 的封面 ----

fn fctl(seq: u32, (w, h, x, y): (u32, u32, u32, u32)) -> Vec<u8> {
    let mut out: Vec<u8> = [seq, w, h, x, y]
        .iter()
        .flat_map(|v| v.to_be_bytes())
        .collect();
    out.extend_from_slice(&[0, 1, 0, 10, 0, 0]);
    out
}

fn fdat(seq: u32, data: Vec<u8>) -> Vec<u8> {
    [seq.to_be_bytes().to_vec(), data].concat()
}

/// 红封面，后面是绿、蓝……各一帧；`first` 是第一帧的框。
fn covered(frames: u32, first: (u32, u32, u32, u32), color: Option<[u8; 4]>) -> Vec<u8> {
    let mut chunks: Vec<(&[u8; 4], Vec<u8>)> = Vec::new();
    if let Some(c) = color {
        chunks.push((b"cICP", c.to_vec()));
    }
    chunks.push((b"acTL", [frames.to_be_bytes(), [0; 4]].concat()));
    chunks.push((b"IDAT", solid(40, 30, [255, 0, 0])));
    for i in 0..frames {
        let (region, c) = if i == 0 {
            (first, [0, 200, 0])
        } else {
            ((40, 30, 0, 0), [0, 0, 255])
        };
        chunks.push((b"fcTL", fctl(i * 2, region)));
        chunks.push((b"fdAT", fdat(i * 2 + 1, solid(region.0, region.1, c))));
    }
    chunks.push((b"IEND", Vec::new()));
    png(40, 30, &chunks)
}

#[test]
fn an_animation_with_a_separate_cover_gives_its_first_frame() {
    for frames in [1, 2] {
        let bytes = covered(frames, (40, 30, 0, 0), None);
        let info = call("image_info", "a.png", &bytes, json!({})).unwrap();
        assert_eq!(info.data["frames"], frames);
        assert!(info.text.contains("封面"), "{}", info.text);
        for policy in ["keep", "strip_all"] {
            let args = json!({"format": "png", "metadata": policy});
            let out = call("image_prep", "a.png", &bytes, args).unwrap();
            assert_eq!(out.data["unchanged"], false);
            assert_eq!(pixels(file(&out)).get_pixel(5, 5), &Rgba([0, 200, 0, 255]));
            assert!(
                out.text.contains("只取") && out.text.contains("封面"),
                "{}",
                out.text
            );
            assert!(!has_chunk(file(&out), b"acTL"));
        }
        let crop = json!({"box": {"x": 0, "y": 0, "w": 8, "h": 8}});
        let out = call("image_crop", "a.png", &bytes, crop).unwrap();
        assert_eq!(pixels(file(&out)).get_pixel(5, 5), &Rgba([0, 200, 0, 255]));
        // 文档里原样放动图；放不下时不能悄悄换成静图
        let p = prepare(&bytes, "a.png", &OfficeLimits::default(), &Cancel::new()).unwrap();
        assert!(p.raster.unchanged);
        let small = OfficeLimits {
            max_pixels: 100,
            ..OfficeLimits::default()
        };
        let e = prepare(&bytes, "a.png", &small, &Cancel::new()).unwrap_err();
        assert!(matches!(e, Error::TooLarge(_)));
    }
}

/// 规范：`cICP`、`acTL` 排在图像数据后面的不算。首帧就是 IDAT（`fcTL` 在它前面）时也一样。
#[test]
fn colour_and_animation_chunks_after_the_picture_data_do_not_count() {
    let idat = (b"IDAT", solid(40, 30, [255, 0, 0]));
    let head = (b"fcTL", fctl(0, (40, 30, 0, 0)));
    let control = (b"acTL", [1u32.to_be_bytes(), [0; 4]].concat());
    let p3 = (b"cICP", vec![12, 13, 0, 1]);
    let end = (b"IEND", Vec::new());
    let late = png(
        40,
        30,
        &[control.clone(), head.clone(), idat.clone(), p3, end.clone()],
    );
    let info = call("image_info", "a.png", &late, json!({})).unwrap();
    assert_eq!(info.data["color_space"], "sRGB");
    assert!(!info.text.contains("封面"), "{}", info.text);
    let out = call("image_prep", "a.png", &late, json!({"format": "png"})).unwrap();
    assert_eq!(pixels(file(&out)).get_pixel(5, 5), &Rgba([255, 0, 0, 255]));

    let frames = (b"acTL", [7u32.to_be_bytes(), [0; 4]].concat());
    let late = png(40, 30, &[head, idat, frames, end]);
    let info = call("image_info", "a.png", &late, json!({})).unwrap();
    assert_eq!(info.data["frames"], 1);
}

#[test]
fn a_first_frame_smaller_than_the_canvas_is_placed() {
    let d = decode::decode(&covered(2, (10, 6, 4, 3), None), &Cancel::new()).unwrap();
    assert_eq!(d.bitmap.image.dimensions(), (40, 30));
    assert_eq!(d.bitmap.image.get_pixel(3, 3)[3], 0);
    assert_eq!(d.bitmap.image.get_pixel(4, 3), &Rgba([0, 200, 0, 255]));
    assert_eq!(d.bitmap.image.get_pixel(13, 8), &Rgba([0, 200, 0, 255]));
    assert_eq!(d.bitmap.image.get_pixel(14, 8)[3], 0);
    // 框出了画布
    let e = decode::decode(&covered(1, (40, 30, 1, 0), None), &Cancel::new()).unwrap_err();
    assert!(matches!(e, Error::DecodeFailed(_)));
}

#[cfg(target_os = "macos")]
#[test]
fn a_covered_animation_in_p3_is_converted_from_the_right_frame() {
    let bytes = covered(2, (40, 30, 0, 0), Some([12, 13, 0, 1]));
    let d = decode::decode(&bytes, &Cancel::new()).unwrap();
    let p = d.bitmap.image.get_pixel(5, 5);
    assert!(p[0] < 5 && p[1] > 200 && p[2] < 5, "{p:?}");
}

// ---- HEIC 的方向和裁切框 ----

#[cfg(target_os = "macos")]
#[test]
fn heic_orientation_is_what_the_system_shows() {
    let mut names: Vec<_> = (1..=8).map(|o| format!("heic-{o}.heic")).collect();
    names.extend(["heic-exif.heic", "heic-miaf.heic", "clap.heic"].map(String::from));
    for name in names {
        let bytes = sample(&name);
        let system = samples::imageio_metadata(&bytes).unwrap();
        let probe = sniff::probe(&bytes).unwrap();
        assert_eq!(u32::from(probe.orientation), system.2, "{name}");
        assert_eq!(probe.raw_size, Some((system.0, system.1)), "{name}");
        let info = call("image_info", &name, &bytes, json!({})).unwrap();
        assert_eq!(info.data["orientation"], system.2, "{name}");
    }
    for (name, o) in [("heic-exif.heic", 6), ("heic-miaf.heic", 1)] {
        assert_eq!(
            sniff::probe(&sample(name)).unwrap().orientation,
            o,
            "{name}"
        );
    }
}

/// `irot`、`imir` 的每种组合、两种先后，都照系统报的。
#[cfg(target_os = "macos")]
#[test]
fn every_rotation_and_mirror_pair_matches_the_system() {
    let bytes = sample("heic-5.heic");
    let find = |kind: &[u8; 4]| bytes.windows(4).position(|w| w == kind).unwrap();
    let (irot, imir, ipma) = (find(b"irot"), find(b"imir"), find(b"ipma"));
    let end = ipma - 4 + u32::from_be_bytes(bytes[ipma - 4..ipma].try_into().unwrap()) as usize;
    // 系统编的两个属性挨着排：irot 是第 4 个，imir 是第 5 个
    let at = (ipma + 15..end)
        .find(|&i| bytes[i..i + 2] == [0x84, 0x85])
        .unwrap();
    for swapped in [false, true] {
        for turn in 0..4u8 {
            for axis in 0..2u8 {
                let mut b = bytes.clone();
                (b[irot + 4], b[imir + 4]) = (turn, axis);
                if swapped {
                    b.swap(at, at + 1);
                }
                let system = samples::imageio_metadata(&b).unwrap().2;
                let ours = sniff::probe(&b).unwrap().orientation;
                assert_eq!(u32::from(ours), system, "{turn} {axis} {swapped}");
            }
        }
    }
}

#[cfg(target_os = "macos")]
#[test]
fn info_prep_crop_and_office_agree_on_heic() {
    // 存的图 r = x、g = y；转正后左上角应是存的图的左下角
    for (name, (w, h), corner) in [
        ("heic-exif.heic", (160, 240), [0, 159, 80]),
        ("clap.heic", (101, 200), [30, 125, 80]),
    ] {
        let bytes = sample(name);
        let info = call("image_info", name, &bytes, json!({})).unwrap();
        assert_eq!(
            (&info.data["width"], &info.data["height"]),
            (&json!(w), &json!(h))
        );
        let d = decode::decode(&bytes, &Cancel::new()).unwrap();
        assert_eq!(d.probe.size(), Some((w, h)), "{name}");
        assert_eq!(
            d.probe.raw_size,
            Some(d.bitmap.image.dimensions()),
            "{name}"
        );
        let prep = call("image_prep", name, &bytes, json!({"format": "png"})).unwrap();
        let office = prepare(&bytes, name, &OfficeLimits::default(), &Cancel::new()).unwrap();
        let whole = json!({"box": {"x": 0, "y": 0, "w": w, "h": h}});
        let crop = call("image_crop", name, &bytes, whole).unwrap();
        for (what, got) in [
            ("prep", pixels(file(&prep))),
            ("office", pixels(&office.raster.bytes)),
            ("crop", pixels(file(&crop))),
        ] {
            assert_eq!(got.dimensions(), (w, h), "{name} {what}");
            let p = got.get_pixel(0, 0);
            assert!(near(p, corner, 14), "{name} {what} {p:?}");
        }
        // 照 image_info 的尺寸裁右下角，不越界
        let corner = json!({"box": {"x": w - 8, "y": h - 8, "w": 8, "h": 8}});
        call("image_crop", name, &bytes, corner).unwrap();
    }
}
