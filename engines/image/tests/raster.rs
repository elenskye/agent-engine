//! 位图：转正、缩放、体积、原样交回、裁剪、上限、动图、16 位、EXIF、Mac 上的 HEIC 和转色、取消。
//! 样本由 `samples::write_all` 写进 `samples/out/`；颜色和位置见 `src/samples/raster.rs` 开头。

use std::sync::Once;
use std::time::{Duration, Instant};

use engine_core::Cancel;
use engine_core::call::{AttachmentContent, LocalHost, Output, ToolError};
use serde_json::{Value, json};

const TOP_LEFT: [u8; 3] = [220, 30, 30];
const TOP_RIGHT: [u8; 3] = [30, 160, 40];
const BOTTOM_LEFT: [u8; 3] = [30, 60, 210];

fn samples() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        engine_image::samples::write_all(std::path::Path::new("samples/out")).unwrap();
    });
}

fn call_with(name: &str, args: Value, cancel: &Cancel) -> Result<Output, ToolError> {
    samples();
    let host = LocalHost { yes: true };
    engine_image::tools::call(name, &args, &host.ctx(cancel))
}

fn call(name: &str, args: Value) -> Result<Output, ToolError> {
    call_with(name, args, &Cancel::new())
}

fn file(name: &str) -> String {
    format!("samples/out/{name}")
}

fn attachment(out: &Output) -> &[u8] {
    match &out.attachments[0].content {
        AttachmentContent::Bytes(b) => b,
        AttachmentContent::TempFile(_) => panic!("附件应在内存里"),
    }
}

fn pixels(out: &Output) -> image::RgbaImage {
    image::load_from_memory(attachment(out))
        .unwrap()
        .into_rgba8()
}

fn close(p: &image::Rgba<u8>, c: [u8; 3], tolerance: i32) -> bool {
    (0..3).all(|i| (i32::from(p[i]) - i32::from(c[i])).abs() <= tolerance)
}

fn steps(out: &Output) -> Vec<String> {
    out.data["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().to_string())
        .collect()
}

fn assert_blocks(img: &image::RgbaImage, label: &str) {
    let (w, h) = img.dimensions();
    let at = |x, y| img.get_pixel(x, y);
    assert!(
        close(at(60, 60), TOP_LEFT, 16),
        "{label} 左上 {:?}",
        at(60, 60)
    );
    assert!(
        close(at(w - 60, 60), TOP_RIGHT, 16),
        "{label} 右上 {:?}",
        at(w - 60, 60)
    );
    assert!(
        close(at(60, h - 60), BOTTOM_LEFT, 16),
        "{label} 左下 {:?}",
        at(60, h - 60)
    );
    assert!(
        close(at(w - 60, h - 60), [255, 255, 255], 16),
        "{label} 右下"
    );
}

#[test]
fn eight_orientations_come_out_upright() {
    for o in 1..=8 {
        let name = file(&format!("oriented-{o}.jpg"));
        let (w, h) = if o >= 5 { (480, 640) } else { (640, 480) };
        let info = call("image_info", json!({ "file": name })).unwrap();
        assert_eq!(info.data["orientation"], o);
        assert_eq!(
            (info.data["width"].as_u64(), info.data["height"].as_u64()),
            (Some(w), Some(h))
        );
        let out = call("image_prep", json!({ "file": name, "format": "png" })).unwrap();
        let img = pixels(&out);
        assert_eq!(img.dimensions(), (w as u32, h as u32), "方向 {o}");
        assert_blocks(&img, &format!("方向 {o}"));
        let check = engine_image::sniff::probe(attachment(&out)).unwrap();
        assert_eq!(check.orientation, 1);
    }
}

#[test]
fn fit_presets_and_explicit_limits_only_tighten() {
    let size = |args: Value| {
        let out = call("image_prep", args).unwrap();
        let img = pixels(&out);
        assert_eq!(
            img.dimensions(),
            (
                out.data["width"].as_u64().unwrap() as u32,
                out.data["height"].as_u64().unwrap() as u32
            )
        );
        img.dimensions()
    };
    let long = file("long.png");
    let (w, h) = size(json!({ "file": long, "fit": "model" }));
    assert!(h <= 1568 && u64::from(w) * u64::from(h) <= 1_150_000);
    assert_eq!(h, 1568);
    assert_eq!(size(json!({ "file": long, "fit": "office" })), (288, 2400));
    assert_eq!(size(json!({ "file": long, "max_edge": 1000 })), (120, 1000));
    // 显式写松了不放宽
    assert_eq!(
        size(json!({ "file": long, "fit": "model", "max_edge": 3000 })).1,
        1568
    );
    let (w, h) = size(json!({ "file": long, "fit": "office", "max_pixels": 100_000 }));
    assert!(u64::from(w) * u64::from(h) <= 100_000 && h < 2400);
}

#[test]
fn max_bytes_shrinks_or_reports_too_large() {
    let photo = file("photo.webp");
    let out = call(
        "image_prep",
        json!({ "file": photo, "format": "jpeg", "max_bytes": 6000 }),
    )
    .unwrap();
    assert!(attachment(&out).len() <= 6000);
    assert_eq!(
        out.data["bytes"].as_u64().unwrap() as usize,
        attachment(&out).len()
    );
    assert!(
        steps(&out).iter().any(|s| s.contains("质量 60")),
        "{:?}",
        steps(&out)
    );
    let png = call(
        "image_prep",
        json!({ "file": file("text.png"), "format": "png", "max_bytes": 1200 }),
    )
    .unwrap();
    assert!(attachment(&png).len() <= 1200);
    assert!(png.data["width"].as_u64().unwrap() < 800);
    let err = call(
        "image_prep",
        json!({ "file": photo, "format": "jpeg", "max_bytes": 100 }),
    )
    .unwrap_err();
    assert_eq!(err.kind, "too_large");
}

#[test]
fn nothing_to_do_returns_the_original_bytes() {
    for name in ["text.png", "oriented-1.jpg", "gps.jpg"] {
        let path = file(name);
        let out = call("image_prep", json!({ "file": path })).unwrap();
        assert_eq!(out.data["unchanged"], true, "{name}");
        assert_eq!(attachment(&out), std::fs::read(&path).unwrap().as_slice());
        assert_eq!(out.attachments[0].filename, name);
    }
    // 要去掉位置时不把带 GPS 的原文件交回去
    let out = call(
        "image_prep",
        json!({ "file": file("gps.jpg"), "metadata": "strip_location" }),
    )
    .unwrap();
    assert_eq!(out.data["unchanged"], false);
    assert_eq!(out.data["metadata"]["carried"], json!(["EXIF"]));
    let check = engine_image::sniff::probe(attachment(&out)).unwrap();
    let summary = engine_image::meta::read(attachment(&out), &check);
    assert!(summary.exif.unwrap().gps.is_none());
    // 要的格式不同就要重新编码
    let out = call(
        "image_prep",
        json!({ "file": file("text.png"), "format": "jpeg" }),
    )
    .unwrap();
    assert_eq!(out.data["unchanged"], false);
    assert_eq!(out.attachments[0].filename, "text.jpg");
}

#[test]
fn auto_format_and_white_background() {
    let fmt = |name: &str, extra: Value| {
        let mut args = json!({ "file": file(name) });
        args.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        call("image_prep", args).unwrap()
    };
    assert_eq!(fmt("photo.webp", json!({})).data["format"], "jpeg");
    assert_eq!(fmt("photo.tiff", json!({})).data["format"], "jpeg");
    // 照片出 JPEG，不管原来存成什么（站主 2026-12-21 定）；截图那类仍出 PNG
    assert_eq!(fmt("photo.bmp", json!({})).data["format"], "jpeg");
    assert_eq!(
        fmt("text.png", json!({ "fit": "model", "max_edge": 300 })).data["format"],
        "png"
    );
    assert_eq!(
        fmt("alpha.png", json!({ "fit": "model", "max_edge": 100 })).data["format"],
        "png"
    );
    // 给模型看的 PNG 照片，尺寸在限内也转 JPEG；fit 是 office、像截图的、透明的原样交回
    let model = fmt("photo.png", json!({ "fit": "model" }));
    assert_eq!(
        (
            model.data["format"].as_str(),
            model.data["unchanged"].as_bool()
        ),
        (Some("jpeg"), Some(false))
    );
    for (name, fit) in [
        ("photo.png", "office"),
        ("text.png", "model"),
        ("alpha.png", "model"),
    ] {
        let out = fmt(name, json!({ "fit": fit }));
        assert_eq!(out.data["unchanged"], true, "{name} {fit}");
        assert_eq!(
            attachment(&out),
            std::fs::read(file(name)).unwrap(),
            "{name} {fit}"
        );
    }
    let jpg = fmt("alpha.png", json!({ "format": "jpeg" }));
    assert!(steps(&jpg).iter().any(|s| s.contains("白底")));
    // 左上角 alpha 是 0：铺白底后是白的
    assert!(close(pixels(&jpg).get_pixel(0, 0), [255, 255, 255], 8));
}

#[test]
fn crop_boxes_must_fit_and_be_exactly_one() {
    let text = file("text.png");
    let err = call(
        "image_prep",
        json!({ "file": text, "crop": { "x": 700, "y": 0, "w": 200, "h": 10 } }),
    )
    .unwrap_err();
    assert_eq!(err.kind, "bad_args");
    assert!(err.message.contains("800×400"), "{}", err.message);
    for args in [
        json!({ "file": text }),
        json!({ "file": text, "box": { "x": 0, "y": 0, "w": 10, "h": 10 }, "region": { "x": 0, "y": 0, "w": 0.1, "h": 0.1 } }),
        json!({ "file": text, "box": { "x": 790, "y": 0, "w": 20, "h": 10 } }),
        json!({ "file": text, "region": { "x": 0.6, "y": 0, "w": 0.5, "h": 0.1 } }),
    ] {
        assert_eq!(call("image_crop", args).unwrap_err().kind, "bad_args");
    }
}

#[test]
fn crop_keeps_full_resolution_zooms_and_shrinks() {
    let text = file("text.png");
    let out = call(
        "image_crop",
        json!({ "file": text, "box": { "x": 40, "y": 40, "w": 100, "h": 50 }, "zoom": 4 }),
    )
    .unwrap();
    assert_eq!(pixels(&out).dimensions(), (400, 200));
    assert_eq!(out.data["scale"], 4.0);
    assert!(out.text.contains("上部偏左"), "{}", out.text);
    assert_eq!(out.attachments[0].filename, "text-crop.png");
    // 色块里的像素原样
    assert!(close(pixels(&out).get_pixel(20, 20), [250, 220, 80], 0));
    let out = call(
        "image_crop",
        json!({ "file": file("long.png"), "box": { "x": 0, "y": 0, "w": 1080, "h": 9000 } }),
    )
    .unwrap();
    let (w, h) = pixels(&out).dimensions();
    assert_eq!(h, 1568);
    assert!(w <= 189);
    assert!(out.data["scale"].as_f64().unwrap() < 0.2);
    assert!(out.text.contains("缩成"));
    // 比例框四舍五入，至少 1 像素
    let out = call(
        "image_crop",
        json!({ "file": text, "region": { "x": 0.999, "y": 0.999, "w": 0.0001, "h": 0.0001 } }),
    )
    .unwrap();
    assert_eq!(pixels(&out).dimensions(), (1, 1));
}

#[test]
fn bomb_is_refused_before_decoding() {
    samples();
    let started = Instant::now();
    let info = call("image_info", json!({ "file": file("bomb.png") })).unwrap();
    assert_eq!(info.data["raw_width"], 70_000);
    let err = call("image_prep", json!({ "file": file("bomb.png") })).unwrap_err();
    assert_eq!(err.kind, "too_large");
    assert!(err.message.contains("70000×70000"), "{}", err.message);
    assert_eq!(
        call(
            "image_crop",
            json!({ "file": file("bomb.png"), "region": { "x": 0, "y": 0, "w": 1, "h": 1 } })
        )
        .unwrap_err()
        .kind,
        "too_large"
    );
    // 真去解码 49 亿像素要分配十几 GB、跑很久
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn animated_gif_takes_the_first_frame() {
    let gif = file("anim.gif");
    let info = call("image_info", json!({ "file": gif })).unwrap();
    assert_eq!(info.data["frames"], 2);
    let out = call("image_prep", json!({ "file": gif })).unwrap();
    assert_eq!(out.data["format"], "png");
    assert!(close(pixels(&out).get_pixel(10, 10), [255, 0, 0], 0));
    assert!(steps(&out).iter().any(|s| s.contains("第一帧")));
}

#[test]
fn sixteen_bit_becomes_eight() {
    let out = call("image_prep", json!({ "file": file("deep16.png") })).unwrap();
    assert_eq!(out.data["unchanged"], false);
    assert!(steps(&out).iter().any(|s| s.contains("16 位转 8 位")));
    assert!(close(pixels(&out).get_pixel(5, 5), [0x80, 0x40, 0xC0], 0));
    let check = engine_image::sniff::probe(attachment(&out)).unwrap();
    assert_eq!(check.bit_depth, Some(8));
}

#[test]
fn gps_exif_is_read() {
    let info = call("image_info", json!({ "file": file("gps.jpg") })).unwrap();
    let exif = &info.data["metadata"]["exif"];
    let gps = &exif["gps"];
    assert!(
        (gps["latitude"].as_f64().unwrap() + 22.9519).abs() < 1e-4,
        "{gps}"
    );
    assert!(
        (gps["longitude"].as_f64().unwrap() + 43.2105).abs() < 1e-4,
        "{gps}"
    );
    assert_eq!(gps["altitude"], 704.5);
    assert_eq!(exif["taken"], "2024-05-01 10:20:30");
    assert_eq!(exif["make"], "Example Camera Co.");
    assert_eq!(exif["lens"], "Lens 24-70mm");
    assert_eq!(
        exif["serial_numbers"],
        json!({ "body": true, "lens": false })
    );
    assert!(info.text.contains("南纬 22.9519"), "{}", info.text);
    // 没有 EXIF 的是 null
    let info = call("image_info", json!({ "file": file("text.png") })).unwrap();
    assert!(info.data["metadata"]["exif"].is_null());
}

#[test]
fn cancelled_calls_stop() {
    let cancel = Cancel::new();
    cancel.cancel();
    let err = call_with("image_prep", json!({ "file": file("photo.tiff") }), &cancel).unwrap_err();
    assert_eq!(err.kind, "cancelled");
    let err = engine_image::decode::decode(&std::fs::read(file("photo.tiff")).unwrap(), &cancel)
        .unwrap_err();
    assert_eq!(err, engine_image::Error::Cancelled);
}

#[test]
fn not_an_image_and_truncated() {
    std::fs::create_dir_all("samples/out").unwrap();
    std::fs::write("samples/out/not-image.txt", b"hello").unwrap();
    assert_eq!(
        call("image_info", json!({ "file": file("not-image.txt") }))
            .unwrap_err()
            .kind,
        "not_image"
    );
    let jpg = std::fs::read(file("photo.webp")).unwrap();
    std::fs::write("samples/out/cut.webp", &jpg[..jpg.len() / 3]).unwrap();
    let err = call(
        "image_prep",
        json!({ "file": file("cut.webp"), "format": "png" }),
    )
    .unwrap_err();
    assert_eq!(err.kind, "decode_failed");
}

#[cfg(target_os = "macos")]
#[test]
fn heic_portrait_is_turned_upright() {
    let heic = file("portrait.heic");
    let info = call("image_info", json!({ "file": heic })).unwrap();
    assert_eq!(info.data["format"], "heic");
    assert_eq!(info.data["orientation"], 6);
    assert_eq!(
        (info.data["width"].as_u64(), info.data["height"].as_u64()),
        (Some(480), Some(640))
    );
    let out = call("image_prep", json!({ "file": heic, "format": "png" })).unwrap();
    let img = pixels(&out);
    assert_eq!(img.dimensions(), (480, 640));
    assert_blocks(&img, "HEIC");
}

#[cfg(target_os = "macos")]
#[test]
fn display_p3_is_converted_to_srgb() {
    let p3 = file("p3.jpg");
    let info = call("image_info", json!({ "file": p3 })).unwrap();
    assert_eq!(info.data["color_space"], "Display P3");
    let out = call("image_prep", json!({ "file": p3, "format": "png" })).unwrap();
    assert!(
        steps(&out).iter().any(|s| s.contains("Display P3")),
        "{:?}",
        steps(&out)
    );
    let p = *pixels(&out).get_pixel(32, 32);
    // P3 的 (200, 100, 50) 在 sRGB 里更饱和：红更高、蓝更低
    assert!(p[0] >= 210 && p[2] <= 40, "{p:?}");
}

/// 有透明的图缩小时先预乘：全透明处的颜色不渗进不透明的一边。
#[test]
fn resize_premultiplies_alpha() {
    use engine_image::bitmap::RgbaImage;
    // 左半全透明的纯红，右半不透明的纯白
    let raw: Vec<u8> = (0..64 * 8)
        .flat_map(|i| {
            if i % 64 < 32 {
                [255, 0, 0, 0]
            } else {
                [255, 255, 255, 255]
            }
        })
        .collect();
    let img = RgbaImage::from_raw(64, 8, raw).unwrap();
    let out = engine_image::transform::resize(&img, 16, 2);
    for p in out.pixels().filter(|p| p[3] > 128) {
        assert!(p[1] > 230 && p[2] > 230, "边缘渗进了红色：{p:?}");
    }
}
