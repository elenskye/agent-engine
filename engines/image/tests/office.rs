//! 给 Office 三家的插图前处理：每种格式一份、转正、上限、标识、SVG 的矢量关和重新写出、取消；
//! 真实样本和真实照片各一条标 `#[ignore]`：`cargo test -p engine-image --features samples --test office -- --ignored --nocapture`。

use engine_image::office::{OfficeLimits, Prepared, prepare};
use engine_image::sniff::{self, Format};
use engine_image::verify::{self, Match};
use engine_image::{Cancel, Error, meta, samples, svg};
use image::RgbaImage;

const TOP_LEFT: [u8; 3] = [220, 30, 30];
const TOP_RIGHT: [u8; 3] = [30, 160, 40];
const BOTTOM_LEFT: [u8; 3] = [30, 60, 210];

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

fn run(bytes: &[u8], name: &str) -> Prepared {
    prepare(bytes, name, &OfficeLimits::default(), &Cancel::new()).unwrap()
}

fn fails(bytes: &[u8], name: &str) -> Error {
    prepare(bytes, name, &OfficeLimits::default(), &Cancel::new()).unwrap_err()
}

fn pixels(p: &Prepared) -> RgbaImage {
    image::load_from_memory(&p.raster.bytes)
        .unwrap()
        .into_rgba8()
}

fn close(p: &image::Rgba<u8>, c: [u8; 3]) -> bool {
    (0..3).all(|i| (i32::from(p[i]) - i32::from(c[i])).abs() <= 12)
}

/// 每一份位图都该守的：重新认一遍，格式、宽高、方向、DPI 和说的一致。
fn consistent(p: &Prepared) {
    let r = &p.raster;
    let probe = sniff::probe(&r.bytes).unwrap();
    assert_eq!(probe.format, r.format);
    assert!(matches!(r.format, Format::Png | Format::Jpeg | Format::Gif));
    assert_eq!(probe.raw_size, Some((r.width, r.height)));
    assert_eq!(probe.orientation, 1);
    assert!((f64::from(r.width) / r.dpi.0 - p.natural_inches.0).abs() < 1e-9);
    assert!((f64::from(r.height) / r.dpi.1 - p.natural_inches.1).abs() < 1e-9);
    if !r.unchanged {
        // 只换元数据的不补写：EXIF 整份去掉的，字节里就没有了，大小照 `natural_inches`
        let kept = p.notes.iter().any(|n| n.contains("没带进文档"));
        assert!(probe.dpi.is_some() || kept, "重新编码的要写 DPI");
        if let Some(written) = probe.dpi {
            assert!((written.0 - r.dpi.0).abs() < 1.0, "{written:?} {:?}", r.dpi);
            assert!((written.1 - r.dpi.1).abs() < 1.0, "{written:?} {:?}", r.dpi);
        }
        assert!(!p.notes.is_empty() || p.svg.is_some());
    }
}

fn marks(bytes: &[u8]) -> Vec<String> {
    let probe = sniff::probe(bytes).unwrap();
    let mut raw: Vec<_> = meta::extract(bytes, &probe)
        .aigc
        .into_iter()
        .map(|m| m.raw)
        .collect();
    raw.sort();
    raw
}

fn with_exif(name: &str, format: image::ImageFormat, orientation: u16) -> Vec<u8> {
    // 左上红、别处蓝的 60×40，存成 PNG 再插一块 eXIf
    let img = RgbaImage::from_fn(60, 40, |x, y| {
        if x < 20 && y < 20 {
            image::Rgba([255, 0, 0, 255])
        } else {
            image::Rgba([0, 0, 255, 255])
        }
    });
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, format).unwrap();
    let mut bytes = out.into_inner();
    let mut tiff = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01".to_vec();
    tiff.extend_from_slice(&orientation.to_be_bytes());
    tiff.extend_from_slice(&[0; 6]);
    assert_eq!(name, "png");
    let mut chunk = (tiff.len() as u32).to_be_bytes().to_vec();
    chunk.extend_from_slice(b"eXIf");
    chunk.extend_from_slice(&tiff);
    let mut crc = flate2::Crc::new();
    crc.update(&chunk[4..]);
    chunk.extend_from_slice(&crc.sum().to_be_bytes());
    bytes.splice(33..33, chunk);
    bytes
}

#[test]
fn upright_native_formats_come_back_byte_for_byte() {
    for (name, format) in [
        ("photo.png", Format::Png),
        ("deep16.png", Format::Png),
        ("alpha.png", Format::Png),
        ("oriented-1.jpg", Format::Jpeg),
        ("anim.gif", Format::Gif),
    ] {
        let bytes = sample(name);
        let p = run(&bytes, name);
        consistent(&p);
        assert!(p.raster.unchanged, "{name}");
        assert_eq!(p.raster.bytes, bytes, "{name}");
        assert_eq!(p.raster.format, format);
        assert!(p.notes.is_empty() && p.svg.is_none(), "{name}");
        // 没写 DPI 的按 96
        assert_eq!(p.raster.dpi, (96.0, 96.0), "{name}");
    }
    let p = run(&sample("photo.png"), "photo.png");
    assert_eq!(p.natural_emu(), (320.0 * 9525.0, 240.0 * 9525.0));
}

#[test]
fn other_formats_become_png_or_jpeg() {
    let photo = image::load_from_memory(&sample("photo.png"))
        .unwrap()
        .into_rgba8();
    for (name, label) in [
        ("photo.tiff", "TIFF"),
        ("photo.webp", "WebP"),
        ("photo.bmp", "BMP"),
    ] {
        let p = run(&sample(name), &format!("/some/where/{name}"));
        consistent(&p);
        assert_eq!((p.raster.width, p.raster.height), (320, 240));
        assert_eq!(p.raster.format, Format::Jpeg, "{name}");
        assert!(
            p.notes[0].starts_with(&format!("{name} 是 {label} 320×240，转成 JPEG 插入")),
            "{:?}",
            p.notes
        );
        let got = pixels(&p);
        let off: u64 = got
            .pixels()
            .zip(photo.pixels())
            .map(|(a, b)| u64::from(a[0].abs_diff(b[0])) + u64::from(a[2].abs_diff(b[2])))
            .sum();
        assert!(off / u64::from(320u32 * 240 * 2) < 6, "{name} 像素差太多");
    }
    // 截图样子的、透明的出 PNG
    let convert = |name: &str, format| {
        let mut out = std::io::Cursor::new(Vec::new());
        image::load_from_memory(&sample(name))
            .unwrap()
            .write_to(&mut out, format)
            .unwrap();
        out.into_inner()
    };
    for (name, format) in [
        ("text.png", image::ImageFormat::Bmp),
        ("alpha.png", image::ImageFormat::WebP),
    ] {
        let p = run(&convert(name, format), "x");
        consistent(&p);
        assert_eq!(p.raster.format, Format::Png, "{name}");
    }
    let alpha = run(&convert("alpha.png", image::ImageFormat::WebP), "x");
    assert!(pixels(&alpha).pixels().any(|p| p[3] != 255));
}

#[test]
fn every_orientation_is_baked_in_once() {
    for o in 2..=8 {
        let p = run(&sample(&format!("oriented-{o}.jpg")), "照片.jpg");
        consistent(&p);
        assert!(!p.raster.unchanged);
        assert_eq!(p.raster.format, Format::Jpeg);
        let img = pixels(&p);
        let (w, h) = img.dimensions();
        assert_eq!((w, h), if o >= 5 { (480, 640) } else { (640, 480) });
        assert!(close(img.get_pixel(40, 40), TOP_LEFT), "方向 {o} 左上");
        assert!(close(img.get_pixel(w - 40, 40), TOP_RIGHT), "方向 {o} 右上");
        assert!(
            close(img.get_pixel(40, h - 40), BOTTOM_LEFT),
            "方向 {o} 左下"
        );
        assert!(p.notes[0].contains("转正"), "{:?}", p.notes);
        // 再交一次就是原样：文档里没有第二次可转
        assert!(run(&p.raster.bytes, "照片.jpg").raster.unchanged);
    }
    // PNG 也会带方向：转正后仍是 PNG，像素无损
    let p = run(&with_exif("png", image::ImageFormat::Png, 6), "x.png");
    consistent(&p);
    assert_eq!(p.raster.format, Format::Png);
    let img = pixels(&p);
    assert_eq!(img.dimensions(), (40, 60));
    assert_eq!(img.get_pixel(39, 0).0, [255, 0, 0, 255]);
    assert_eq!(img.get_pixel(0, 0).0, [0, 0, 255, 255]);
}

/// 位置、序列号读不出，拍摄时间、机型还在，说一句；独立核对也认。
fn private_gone(source: &[u8], p: &Prepared, said: &str) {
    consistent(p);
    assert!(!p.raster.unchanged);
    let probe = sniff::probe(&p.raster.bytes).unwrap();
    let new = meta::read(&p.raster.bytes, &probe).exif.unwrap();
    assert_eq!(
        (new.gps, new.body_serial, new.lens_serial),
        (None, false, false)
    );
    let old = meta::read(source, &sniff::probe(source).unwrap())
        .exif
        .unwrap();
    assert!(old.gps.is_some());
    assert_eq!(
        (new.taken, new.make, new.model),
        (old.taken, old.make, old.model)
    );
    assert_eq!(marks(&p.raster.bytes), marks(source));
    let said_in: Vec<_> = p.notes.iter().filter(|n| n.contains(said)).collect();
    assert_eq!(said_in.len(), 1, "{:?}", p.notes);
    // 原样写进去的，核对要拦下来
    if sniff::probe(source).unwrap().format == p.raster.format {
        assert!(verify::bitmap(source, source).is_err());
    }
}

/// `gps.jpg` 里的 EXIF（TIFF 结构）。
fn gps_exif() -> Vec<u8> {
    let jpeg = sample("gps.jpg");
    meta::extract(&jpeg, &sniff::probe(&jpeg).unwrap())
        .exif
        .unwrap()
}

/// 紧跟 `IHDR` 插一块。
fn png_plus(mut png: Vec<u8>, kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut chunk = (data.len() as u32).to_be_bytes().to_vec();
    chunk.extend_from_slice(kind);
    chunk.extend_from_slice(data);
    let mut crc = flate2::Crc::new();
    crc.update(&chunk[4..]);
    chunk.extend_from_slice(&crc.sum().to_be_bytes());
    png.splice(33..33, chunk);
    png
}

const GONE: &str = "照片里的拍摄位置和设备序列号没带进文档。";

#[test]
fn a_located_photo_loses_only_its_private_metadata() {
    let jpeg = sample("gps.jpg");
    let png = png_plus(sample("photo.png"), b"eXIf", &gps_exif());
    for (name, source) in [("a.jpg", jpeg), ("a.png", png)] {
        let p = run(&source, name);
        private_gone(&source, &p, "拍摄位置");
        assert_eq!(p.notes, [GONE], "{name}");
        assert_eq!(
            verify::bitmap(&source, &p.raster.bytes),
            Ok(Match::Stripped),
            "{name}"
        );
        // 已经干净的再插一次原样
        let again = run(&p.raster.bytes, name);
        assert!(again.raster.unchanged && again.notes.is_empty(), "{name}");
        assert_eq!(
            verify::bitmap(&p.raster.bytes, &again.raster.bytes),
            Ok(Match::Same)
        );
    }
}

#[test]
fn animations_keep_moving_without_the_location() {
    let count = |b: &[u8]| sniff::probe(b).unwrap().frames;
    // 两帧的 APNG：借静态图的 IDAT 当第二帧
    let still = sample("photo.png");
    let at = still.windows(4).position(|w| w == b"IDAT").unwrap();
    let len = u32::from_be_bytes(still[at - 4..at].try_into().unwrap()) as usize;
    let mut fdat = 2u32.to_be_bytes().to_vec();
    fdat.extend_from_slice(&still[at + 4..at + 4 + len]);
    let control = |n: u32| {
        let mut c = Vec::new();
        for v in [n, 320, 240, 0, 0] {
            c.extend_from_slice(&v.to_be_bytes());
        }
        c.extend_from_slice(&[0, 1, 0, 10, 0, 0]);
        c
    };
    let mut frames = png_plus(
        png_plus(still.clone(), b"fdAT", &fdat),
        b"fcTL",
        &control(1),
    );
    // 第二帧要排在 IDAT 后面
    let extra = frames.len() - still.len();
    let second: Vec<u8> = frames.splice(33..33 + extra, []).collect();
    frames.splice(frames.len() - 12..frames.len() - 12, second);
    let frames = png_plus(frames, b"fcTL", &control(0));
    let apng = png_plus(frames, b"acTL", &[0, 0, 0, 2, 0, 0, 0, 0]);
    assert_eq!(count(&apng), 2);
    assert!(run(&apng, "a.png").raster.unchanged);
    let located = png_plus(apng, b"eXIf", &gps_exif());
    let p = run(&located, "a.png");
    private_gone(&located, &p, "拍摄位置");
    assert_eq!(count(&p.raster.bytes), 2);
    assert_eq!(
        verify::bitmap(&located, &p.raster.bytes),
        Ok(Match::Stripped)
    );

    // GIF 的位置只会在 XMP 里：原处抹掉，长度不变
    let mut gif = sample("anim.gif");
    let packet = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><r:Description xmlns:e="http://ns.adobe.com/exif/1.0/" xmlns:p="http://ns.adobe.com/xap/1.0/" p:CreatorTool="Tool" e:GPSLatitude="22,57.114S" e:GPSLongitude="43,12.63W"/></r:RDF></x:xmpmeta>"#;
    let mut block = b"\x21\xff\x0bXMP DataXMP".to_vec();
    block.extend_from_slice(packet.as_bytes());
    block.push(1);
    block.extend((0..=255u8).rev());
    block.push(0);
    let end = gif.len() - 1;
    gif.splice(end..end, block);
    let p = run(&gif, "a.gif");
    consistent(&p);
    assert_eq!(p.notes, ["照片里的拍摄位置没带进文档。"]);
    assert_eq!(p.raster.bytes.len(), gif.len());
    assert_eq!(count(&p.raster.bytes), count(&gif));
    let text = String::from_utf8_lossy(&p.raster.bytes).into_owned();
    assert!(!text.contains("GPS") && text.contains(r#"CreatorTool="Tool""#));
    assert_eq!(verify::bitmap(&gif, &p.raster.bytes), Ok(Match::Stripped));
    assert!(verify::bitmap(&gif, &gif).is_err());
}

#[test]
fn marks_stay_when_the_location_goes() {
    // 方向 6、EXIF 和 XMP 都写了位置、XMP 里有标识：重新编码
    let turned = sample("meta-le.jpg");
    let p = run(&turned, "照片.jpg");
    private_gone(&turned, &p, "去掉拍摄位置和设备序列号");
    assert!(
        p.notes[0].contains("重新编码后插入：转正、去掉拍摄位置和设备序列号"),
        "{:?}",
        p.notes
    );
    assert_eq!((p.raster.width, p.raster.height), (240, 320));
    assert!(!marks(&turned).is_empty());
    assert_eq!(verify::bitmap(&turned, &p.raster.bytes), Ok(Match::Redone));

    // 方向正的：只换元数据
    let mut upright = png_plus(sample("photo.png"), b"eXIf", &gps_exif());
    upright = png_plus(upright, b"tEXt", b"AIGC\0{\"Label\":\"1\"}");
    let p = run(&upright, "a.png");
    private_gone(&upright, &p, "拍摄位置");
    assert_eq!(p.notes, [GONE]);
    assert_eq!(marks(&p.raster.bytes), [r#"{"Label":"1"}"#]);
}

/// 位置写在认不得的结构里、单独抽不掉：EXIF、XMP 整份不要，标识留着，图照插。
#[test]
fn what_cannot_be_edited_goes_whole() {
    let nested = sample("meta-nested.png");
    let p = run(&nested, "a.png");
    consistent(&p);
    assert_eq!(p.notes.len(), 2, "{:?}", p.notes);
    assert!(p.notes[0].contains("拍摄位置") && p.notes[1].contains("整份没带"));
    assert!(!String::from_utf8_lossy(&p.raster.bytes).contains("GPSLatitude"));
    assert_eq!(marks(&p.raster.bytes), marks(&nested));
    assert_eq!(
        verify::bitmap(&nested, &p.raster.bytes),
        Ok(Match::Stripped)
    );
    // 标识也读不全的才不插
    let broken = png_plus(nested, b"tEXt", b"x\0y");
    let bad = png_plus(broken, b"iTXt", b"AIGC\0\x01");
    assert_eq!(fails(&bad, "a.png").kind(), "metadata_unsupported");
}

/// 只写了国家代码的也算位置。
#[test]
fn a_country_code_is_a_location() {
    let xmp = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:c="http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/" c:CountryCode="CN"/></rdf:RDF></x:xmpmeta>"#;
    let chunk = [b"XML:com.adobe.xmp\0\0\0\0\0", xmp.as_bytes()].concat();
    let source = png_plus(sample("photo.png"), b"iTXt", &chunk);
    let p = run(&source, "a.png");
    assert_eq!(p.notes, ["照片里的拍摄位置没带进文档。"]);
    assert!(!String::from_utf8_lossy(&p.raster.bytes).contains("CountryCode"));
    assert!(verify::bitmap(&source, &source).is_err());
}

/// 结束标记后面附的图（实况照片、增益图）也带位置；附的视频里凑巧有 aigc 四个字母不算标识。
#[test]
fn trailing_pictures_do_not_smuggle_a_location() {
    let mut source = sample("oriented-1.jpg");
    let clean = source.clone();
    source.extend(sample("gps.jpg"));
    source.extend_from_slice(b"\x07aIgC\x99");
    let p = run(&source, "a.jpg");
    assert_eq!(p.notes, [GONE]);
    assert_eq!(p.raster.bytes.len(), clean.len());
    assert_eq!(
        verify::bitmap(&source, &p.raster.bytes),
        Ok(Match::Stripped)
    );
    assert!(verify::bitmap(&source, &source).is_err());
    // 附的东西没有位置：不动
    let mut plain = clean.clone();
    plain.extend(clean);
    assert!(run(&plain, "a.jpg").raster.unchanged);
}

#[test]
fn photos_inside_an_svg_lose_their_location() {
    let hex: String = sample("gps.jpg")
        .iter()
        .map(|b| format!("%{b:02X}"))
        .collect();
    let source = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="30"><image width="40" height="30" href="data:image/jpeg,{hex}"/></svg>"#
    );
    let p = run(source.as_bytes(), "a.svg");
    consistent(&p);
    assert_eq!(p.notes, [GONE]);
    let kept = p.svg.unwrap();
    assert_eq!(verify::vector(kept.as_bytes()), Ok(()));
    assert!(verify::vector(source.as_bytes()).is_err());
    same_picture(source.as_bytes(), kept.as_bytes());
    assert_eq!(run(kept.as_bytes(), "a.svg").svg.unwrap(), kept);
}

#[test]
fn the_check_catches_wrong_parts() {
    let source = sample("gps.jpg");
    let good = run(&source, "a.jpg").raster.bytes;
    let scan = good.windows(2).rposition(|w| w == [0xff, 0xda]).unwrap();
    let mut pixels = good.clone();
    pixels[scan + 40] ^= 1;
    assert!(verify::bitmap(&source, &pixels).is_err());
    // 没有要去掉的，一个字节都不许变
    let plain = sample("oriented-1.jpg");
    let mut touched = plain.clone();
    touched.splice(2..2, *b"\xff\xfe\0\x04hi");
    assert!(verify::bitmap(&plain, &touched).is_err());
    // 标识丢了
    let marked = sample("meta-text.png");
    assert!(verify::bitmap(&marked, &sample("photo.png")).is_err());
    assert_eq!(verify::bitmap(&marked, &marked), Ok(Match::Same));
}

/// 系统编的 HEIC 自带一份 EXIF：换成 `gps.jpg` 的，接在文件尾，`iloc` 改指过去。
#[test]
#[cfg(target_os = "macos")]
fn a_located_heic_loses_it_too() {
    let mut heic = sample("portrait.heic");
    let at = heic.windows(4).position(|w| w == b"iloc").unwrap() + 4;
    let be = |b: &[u8], at: usize| u32::from_be_bytes(b[at..at + 4].try_into().unwrap());
    assert_eq!(
        (&heic[at..at + 5], heic[at + 5]),
        (&[0, 0, 0, 0, 0x44][..], 0)
    );
    let count = usize::from(u16::from_be_bytes([heic[at + 6], heic[at + 7]]));
    let entry = (0..count)
        .map(|i| at + 8 + i * 14)
        .find(|&e| {
            let from = be(&heic, e + 6) as usize;
            heic[from..].len() > 16
                && heic[from..from + 16]
                    .windows(4)
                    .any(|w| w == b"MM\0*" || w == b"II*\0")
        })
        .unwrap();
    let mut item = 6u32.to_be_bytes().to_vec();
    item.extend_from_slice(b"Exif\0\0");
    item.extend(gps_exif());
    let end = heic.len() as u32;
    heic[entry + 6..entry + 10].copy_from_slice(&end.to_be_bytes());
    heic[entry + 10..entry + 14].copy_from_slice(&(item.len() as u32).to_be_bytes());
    heic.extend(item);
    let p = run(&heic, "IMG_0001.HEIC");
    private_gone(&heic, &p, "去掉拍摄位置和设备序列号");
    assert_eq!(p.notes.len(), 1, "{:?}", p.notes);
    assert_eq!(verify::bitmap(&heic, &p.raster.bytes), Ok(Match::Redone));
}

#[test]
#[cfg(target_os = "macos")]
fn heic_is_upright_and_srgb() {
    let p = run(&sample("portrait.heic"), "IMG_0001.HEIC");
    consistent(&p);
    let img = pixels(&p);
    assert_eq!(img.dimensions(), (480, 640));
    assert!(close(img.get_pixel(40, 40), TOP_LEFT));
    assert!(close(img.get_pixel(440, 40), TOP_RIGHT));
    assert!(close(img.get_pixel(40, 600), BOTTOM_LEFT));
}

#[test]
fn natural_size_follows_the_written_dpi() {
    // TIFF 写 300 DPI、方向 6：自然大小按转正后的横竖
    let mut entries: Vec<(u16, u16, u32, u32)> = vec![
        (256, 4, 1, 600),
        (257, 4, 1, 300),
        (258, 3, 1, 8 << 16),
        (259, 3, 1, 1 << 16),
        (262, 3, 1, 1 << 16),
        (273, 4, 1, 0),
        (274, 3, 1, 6 << 16),
        (277, 3, 1, 1 << 16),
        (278, 4, 1, 300),
        (279, 4, 1, 180_000),
        (282, 5, 1, 0),
        (283, 5, 1, 0),
        (296, 3, 1, 2 << 16),
    ];
    let end = 8 + 2 + entries.len() as u32 * 12 + 4;
    entries[10].3 = end;
    entries[11].3 = end + 8;
    entries[5].3 = end + 16;
    let mut tiff = b"MM\0*\0\0\0\x08".to_vec();
    tiff.extend_from_slice(&(entries.len() as u16).to_be_bytes());
    for (tag, typ, n, v) in entries {
        tiff.extend_from_slice(&tag.to_be_bytes());
        tiff.extend_from_slice(&typ.to_be_bytes());
        tiff.extend_from_slice(&n.to_be_bytes());
        tiff.extend_from_slice(&v.to_be_bytes());
    }
    tiff.extend_from_slice(&[0; 4]);
    for v in [300u32, 1, 150, 1] {
        tiff.extend_from_slice(&v.to_be_bytes());
    }
    tiff.resize(tiff.len() + 180_000, 200);
    let p = run(&tiff, "scan.tif");
    consistent(&p);
    // 存的是横 600 ÷ 300 = 2 英寸、竖 300 ÷ 150 = 2 英寸；转正后宽 300 像素、150 DPI
    assert_eq!((p.raster.width, p.raster.height), (300, 600));
    assert_eq!(p.natural_inches, (2.0, 2.0));
    assert_eq!(p.raster.dpi, (150.0, 300.0));

    // 缩了像素，自然大小不变
    let limits = OfficeLimits {
        max_edge: 150,
        ..Default::default()
    };
    let small = prepare(&tiff, "scan.tif", &limits, &Cancel::new()).unwrap();
    consistent(&small);
    assert_eq!((small.raster.width, small.raster.height), (75, 150));
    assert_eq!(small.natural_inches, (2.0, 2.0));
}

/// 有的手机软件把原图的像素数写进 JFIF 的 DPI；照它算会成一厘米大、还变形。
#[test]
fn unbelievable_dpi_counts_as_none() {
    let mut jpeg = sample("oriented-1.jpg");
    assert_eq!(&jpeg[6..11], b"JFIF\0");
    for (x, y, inches) in [
        (300u16, 300u16, (640.0 / 300.0, 480.0 / 300.0)),
        (4624, 3468, (640.0 / 96.0, 480.0 / 96.0)),
        (1920, 1080, (640.0 / 96.0, 480.0 / 96.0)),
        (1, 1, (640.0 / 96.0, 480.0 / 96.0)),
    ] {
        jpeg[13] = 1;
        jpeg[14..16].copy_from_slice(&x.to_be_bytes());
        jpeg[16..18].copy_from_slice(&y.to_be_bytes());
        let p = run(&jpeg, "a.jpg");
        assert!(p.raster.unchanged);
        assert_eq!(p.natural_inches, inches, "{x}×{y}");
    }
}

#[test]
fn limits_apply_to_what_comes_in_and_what_goes_out() {
    let bytes = sample("photo.png");
    let cancel = Cancel::new();
    let limits = OfficeLimits {
        max_input_bytes: 1000,
        ..Default::default()
    };
    assert_eq!(
        prepare(&bytes, "a.png", &limits, &cancel)
            .unwrap_err()
            .kind(),
        "too_large"
    );
    // 放不下的静态图缩到放得下，并说明
    for limits in [
        OfficeLimits {
            max_bytes: bytes.len() / 2,
            ..Default::default()
        },
        OfficeLimits {
            max_pixels: 20_000,
            ..Default::default()
        },
    ] {
        let p = prepare(&bytes, "a.png", &limits, &cancel).unwrap();
        consistent(&p);
        assert!(p.raster.bytes.len() <= limits.max_bytes);
        assert!(u64::from(p.raster.width) * u64::from(p.raster.height) <= limits.max_pixels);
        assert!(p.notes[0].contains("缩到"), "{:?}", p.notes);
    }
    // 动图不缩
    let gif = sample("anim.gif");
    let limits = OfficeLimits {
        max_bytes: gif.len() - 1,
        ..Default::default()
    };
    assert_eq!(
        prepare(&gif, "a.gif", &limits, &cancel).unwrap_err().kind(),
        "too_large"
    );
    // SVG 的后备图也查
    let limits = OfficeLimits {
        max_bytes: 9000,
        ..Default::default()
    };
    let p = prepare(&sample("diagram.svg"), "a.svg", &limits, &cancel).unwrap();
    consistent(&p);
    assert!(p.raster.bytes.len() <= 9000);
    // 宽高各自四舍五入以后也不许超：4∶3 正好会多出几个像素；极窄的一边至少占 1 像素
    for (w, h) in [(400, 300), (300, 400), (3000, 1), (1, 1)] {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}"><rect width="{w}" height="{h}"/></svg>"#
        );
        let limits = OfficeLimits {
            max_pixels: 100,
            ..Default::default()
        };
        let p = prepare(svg.as_bytes(), "a.svg", &limits, &cancel).unwrap();
        let pixels = u64::from(p.raster.width) * u64::from(p.raster.height);
        assert!((80..=100).contains(&pixels), "{w}×{h} → {pixels}");
    }
    // 文件头伪造的大图
    assert_eq!(fails(&sample("bomb.png"), "a.png").kind(), "too_large");
}

#[test]
fn what_is_not_a_usable_picture_is_named() {
    assert_eq!(fails(b"hello", "a.png"), Error::NotImage);
    assert_eq!(fails(b"%PDF-1.7", "a.pdf").kind(), "unsupported");
    assert_eq!(fails(&[1, 0, 9, 0, 0, 3], "a.wmf").kind(), "unsupported");
    assert_eq!(
        fails(b"\x89PNG\r\n\x1a\n\0\0", "a.png").kind(),
        "decode_failed"
    );
    assert_eq!(fails(&sample("entity.svg"), "a.svg").kind(), "unsafe_svg");
    assert_eq!(fails(b"<svg><g></svg>", "a.svg").kind(), "unsafe_svg");
    assert_eq!(fails(b"<html/>", "a.svg"), Error::NotImage);
}

#[test]
fn aigc_marks_travel_with_every_conversion() {
    let mut seen = 0;
    for (name, bytes) in samples::generate() {
        let Ok(probe) = sniff::probe(&bytes) else {
            continue;
        };
        let source = marks(&bytes);
        if source.is_empty() || probe.format == Format::Svg {
            continue;
        }
        // 限到一半像素，逼着重新编码
        let (w, h) = probe.raw_size.unwrap();
        let limits = OfficeLimits {
            max_pixels: u64::from(w) * u64::from(h) / 2,
            ..Default::default()
        };
        match prepare(&bytes, &name, &limits, &Cancel::new()) {
            Ok(p) => {
                consistent(&p);
                assert!(!p.raster.unchanged);
                assert_eq!(marks(&p.raster.bytes), source, "{name}");
                assert!(p.notes.iter().any(|n| n.contains("AI 生成标识")), "{name}");
                seen += 1;
            }
            // 标识保证不了完整的，宁可不交；有几份样本只有元数据、没有像素
            Err(e) => assert!(
                e.kind() == "metadata_unsupported"
                    || engine_image::decode::decode(&bytes, &Cancel::new()).is_err(),
                "{name}：{e}"
            ),
        }
    }
    assert!(seen >= 5, "只核对了 {seen} 份");
}

const MARK: &str = r#"{"Label":"1","ContentProducer":"示例"}"#;

#[test]
fn aigc_marks_in_svg_reach_both_copies() {
    let quoted = MARK.replace('"', "&quot;");
    let own = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><metadata><r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><r:Description xmlns:a="http://www.tc260.org.cn/ns/AIGC/1.0/" a:AIGC="{quoted}"/></r:RDF></metadata><rect width="40" height="20" fill="red"/></svg>"#
    );
    // 内嵌图自己带的标识
    let (inner, raw) = samples::generate()
        .into_iter()
        .filter(|(n, _)| n.ends_with(".png"))
        .find_map(|(_, b)| {
            let probe = sniff::probe(&b).ok()?;
            let found = meta::extract(&b, &probe).aigc;
            (found.len() == 1 && meta::aigc::Mark::parse("xmp", found[0].raw.clone()).is_some())
                .then(|| (b, found[0].raw.clone()))
        })
        .unwrap();
    let hex: String = inner.iter().map(|b| format!("%{b:02X}")).collect();
    let nested = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><image width="40" height="20" href="data:image/png,{hex}"/></svg>"#
    );
    for (source, raw) in [(own, MARK.to_string()), (nested, raw)] {
        let p = run(source.as_bytes(), "a.svg");
        consistent(&p);
        assert_eq!(marks(&p.raster.bytes), std::slice::from_ref(&raw));
        let kept = p.svg.unwrap();
        assert!(
            kept.as_str()
                .contains("http://www.tc260.org.cn/ns/AIGC/1.0/")
        );
        // 再走一遍仍在
        let again = run(kept.as_bytes(), "a.svg");
        assert_eq!(marks(&again.raster.bytes), [raw]);
        assert!(p.notes.iter().any(|n| n.contains("AI 生成标识")));
    }
}

#[test]
fn clean_svg_keeps_vector_and_fallback() {
    let source = sample("diagram.svg");
    let p = run(&source, "流程图.svg");
    consistent(&p);
    assert_eq!(p.raster.format, Format::Png);
    // 320×160：300 DPI 是 1000 像素，不到最低的 1200
    assert_eq!((p.raster.width, p.raster.height), (1200, 600));
    assert_eq!(p.natural_inches, (320.0 / 96.0, 160.0 / 96.0));
    let kept = p.svg.unwrap();
    let text = kept.as_str();
    assert!(text.contains(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="320" height="160" viewBox="0 0 320 160""#
    ), "{text}");
    assert!(text.contains(r#"font-family="PingFang SC, sans-serif""#));
    assert!(text.contains("流程图：读取 → 整理"));
    same_picture(&source, kept.as_bytes());
}

/// 两份 SVG 画出来逐像素一样。
fn same_picture(a: &[u8], b: &[u8]) {
    let draw = |bytes| svg::render(bytes, &Default::default(), &Cancel::new()).unwrap();
    let (a, b) = (draw(a), draw(b));
    assert_eq!((a.width, a.height), (b.width, b.height));
    let load = |png: &[u8]| image::load_from_memory(png).unwrap().into_rgba8();
    assert!(load(&a.png) == load(&b.png), "重新写出后画的不一样");
}

#[test]
fn rewritten_svg_is_complete_and_draws_the_same() {
    // 实体、DTD、注释、处理指令、前缀写法、CSS 类、转义、没有 viewBox、编辑器的属性、内嵌图、嵌套 svg
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";
    let source = format!(
        r##"<?xml version="1.0"?>
<!-- 注释里有 secret -->
<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd" [<!ENTITY who "A - B">]>
<s:svg xmlns:s="http://www.w3.org/2000/svg" xmlns:l="http://www.w3.org/1999/xlink" xmlns:ink="http://www.inkscape.org/namespaces/inkscape" width="2in" height="1in" ink:version="1.3">
  <s:metadata><any xmlns="urn:x">secret</any></s:metadata>
  <s:style>/* 注释 */ .a &gt; .b {{ fill: #0a0 }} .t {{ font-family: Helvetica; font-size: 14px }}</s:style>
  <s:g class="a" ink:label="secret"><s:rect class="b" width="60" height="40"/></s:g>
  <s:defs><s:circle id="dot" r="8" fill="blue"/></s:defs>
  <s:use l:href="#dot" x="90" y="20"/>
  <s:image x="110" y="5" width="30" height="30" l:href="data:image/png;base64,
     {png}"/>
  <s:svg x="150" y="0" width="40" height="40" viewBox="0 0 10 10"><s:rect width="10" height="10" fill="orange"/></s:svg>
  <s:text class="t" x="5" y="80" xml:space="preserve">&who; &lt;1&gt;  <s:tspan font-weight="bold">粗</s:tspan></s:text>
</s:svg>"##
    );
    // 外部 DTD 没取，重写时也不写
    let p = run(source.as_bytes(), "a.svg");
    consistent(&p);
    assert_eq!(p.natural_inches, (2.0, 1.0));
    let kept = p.svg.unwrap();
    let text = kept.as_str();
    for gone in [
        "secret",
        "DOCTYPE",
        "w3.org/Graphics",
        "ENTITY",
        "<!--",
        "/*",
        "inkscape",
        "<s:",
        "&who;",
    ] {
        assert!(!text.contains(gone), "{gone}：{text}");
    }
    assert!(text.contains(r#"width="192" height="96" viewBox="0 0 192 96""#));
    assert!(text.contains("A - B &lt;1&gt;  <tspan"), "{text}");
    assert!(text.contains(&format!(r#"xlink:href="data:image/png;base64,{png}""#)));
    same_picture(source.as_bytes(), kept.as_bytes());
    // 写出来的再写一遍不变
    assert_eq!(run(kept.as_bytes(), "a.svg").svg.unwrap(), kept);
}

#[test]
fn size_comes_from_the_svg_itself() {
    for (attrs, inches) in [
        (r#"width="50mm" height="25.4mm""#, (50.0 / 25.4, 1.0)),
        (r#"viewBox="0 0 192 96""#, (2.0, 1.0)),
        (r#"width="96" viewBox="0 0 200 100""#, (1.0, 0.5)),
        (
            r#"width="100%" height="100%" viewBox="10 10 96 48""#,
            (1.0, 0.5),
        ),
        // 什么都没写：按画出来的范围
        ("", (1.0, 0.5)),
    ] {
        let source = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" {attrs}><rect width="96" height="48" fill="red"/></svg>"#
        );
        let p = run(source.as_bytes(), "a.svg");
        consistent(&p);
        assert!(
            (p.natural_inches.0 - inches.0).abs() < 1e-4
                && (p.natural_inches.1 - inches.1).abs() < 1e-4,
            "{attrs}：{:?}",
            p.natural_inches
        );
        let kept = p.svg.unwrap();
        assert!(kept.as_str().contains("viewBox=\""), "{attrs}");
        same_picture(source.as_bytes(), kept.as_bytes());
    }
}

#[test]
fn anything_off_the_whitelist_leaves_only_the_png() {
    let inner_svg = "data:image/svg+xml;base64,PHN2Zy8+";
    for (body, reason) in [
        ("<script>void(0)</script>", "script"),
        (r#"<g onclick="void(0)"/>"#, "onclick"),
        (r#"<g ONLOAD="void(0)"/>"#, "ONLOAD"),
        (
            r#"<image href="https://example.com/x.png" width="9" height="9"/>"#,
            "example.com",
        ),
        (
            r#"<image xlink:href="//example.com/x.png" width="9" height="9"/>"#,
            "example.com",
        ),
        (
            r#"<use href="https://example.com/x.svg#a"/>"#,
            "example.com",
        ),
        (
            r#"<use xmlns:q="http://www.w3.org/1999/xlink" q:href="other.svg#a"/>"#,
            "本机文件",
        ),
        (
            r#"<image href="file:///etc/hosts" width="9" height="9"/>"#,
            "本机文件",
        ),
        (
            r#"<image href="../x.png" width="9" height="9"/>"#,
            "本机文件",
        ),
        (
            r#"<image href="C:\x.png" width="9" height="9"/>"#,
            "本机文件",
        ),
        (
            r#"<rect width="9" height="9" fill="url(https://example.com/p#a)"/>"#,
            "example.com",
        ),
        (
            r#"<rect width="9" height="9" style="filter:URL('file:///x#f')"/>"#,
            "本机文件",
        ),
        (
            "<style>.z{fill:u/**/rl(https://example.com/a)}</style>",
            "example.com",
        ),
        (
            r"<style>.z{fill:\75rl(https://example.com/a)}</style>",
            "转义",
        ),
        (
            r#"<style>@import "https://example.com/a.css";</style>"#,
            "@import",
        ),
        (
            "<style>@font-face{font-family:x;src:url(https://example.com/a.woff)}</style>",
            "example.com",
        ),
        (
            r#"<style>.z{mask-image:image-set("https://example.com/a.png" 1x)}</style>"#,
            "image-set",
        ),
        (
            r#"<foreignObject width="9" height="9"><p xmlns="http://www.w3.org/1999/xhtml">x</p></foreignObject>"#,
            "foreignObject",
        ),
        (
            r#"<iframe xmlns="http://www.w3.org/1999/xhtml" src="https://example.com"/>"#,
            "iframe",
        ),
        // 样式按元素名选 a，换成 g 会变样
        (
            r##"<style>.k > a{fill:#00f}</style><a href="#x"><path/></a>"##,
            "a 元素",
        ),
        (r#"<switch><path/></switch>"#, "switch"),
        (r#"<animate attributeName="x"/>"#, "animate"),
        (r#"<set attributeName="href" to="x"/>"#, "set"),
        (r#"<g xml:base="https://example.com/"/>"#, "xml:base"),
    ] {
        let source = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="20" height="20"><rect width="20" height="20" fill="green"/>{body}</svg>"#
        );
        let p = run(source.as_bytes(), "坏.svg");
        consistent(&p);
        assert!(p.svg.is_none(), "{body} 留了矢量");
        let note = &p.notes[0];
        assert!(
            note.contains("没留矢量") && note.contains(reason),
            "{body}：{note}"
        );
        assert_eq!(p.raster.format, Format::Png);
        assert_eq!(pixels(&p).get_pixel(600, 600).0, [0, 128, 0, 255], "{body}");
    }
    let nested = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><image href="{inner_svg}" width="9" height="9"/></svg>"#
    );
    let p = run(nested.as_bytes(), "a.svg");
    assert!(p.svg.is_none() && p.notes[0].contains("内嵌数据"));
    let p = run(&sample("script.svg"), "a.svg");
    assert!(p.svg.is_none());
    assert!(p.notes[0].contains("等"), "{:?}", p.notes);
}

/// Inkscape、Illustrator 存出来的样子：箭头用 marker，带编辑器自己的元素、属性和链接。
#[test]
fn editor_files_with_arrows_keep_the_vector() {
    let inkscape = r##"<?xml version="1.0" encoding="UTF-8" standalone="no"?>
<svg width="60mm" height="30mm" viewBox="0 0 60 30" version="1.1" id="svg1" inkscape:version="1.3.2" sodipodi:docname="流程.svg"
   inkscape:export-filename="url(file:///secret.png)"
   xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" xmlns:sodipodi="http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd"
   xmlns:xlink="http://www.w3.org/1999/xlink" xmlns="http://www.w3.org/2000/svg" xmlns:svg="http://www.w3.org/2000/svg">
  <sodipodi:namedview id="namedview1" pagecolor="#ffffff"><inkscape:grid type="xygrid" id="grid1"/></sodipodi:namedview>
  <defs id="defs1">
    <inkscape:path-effect effect="spiro" id="path-effect1" is_visible="true"/>
    <marker style="overflow:visible" id="ArrowWide" refX="0" refY="0" orient="auto-start-reverse" inkscape:stockid="Wide arrow" markerWidth="4" markerHeight="4" viewBox="0 0 1 1" preserveAspectRatio="xMidYMid">
      <path style="fill:none;stroke:context-stroke;stroke-width:1" d="M 3,-3 0,0 3,3" transform="rotate(180,0.125,0)" sodipodi:nodetypes="ccc" id="p1"/>
    </marker>
    <marker id="Dot" refX="2" refY="2" markerWidth="4" markerHeight="4"><circle cx="2" cy="2" r="1.5" fill="#c00"/></marker>
  </defs>
  <g inkscape:label="图层 1" inkscape:groupmode="layer" id="layer1">
    <rect style="fill:#fff;stroke:#036;stroke-width:0.6" id="r1" width="16" height="10" x="3" y="10"/>
    <a xlink:href="https://example.com/secret" target="_blank" id="a1" style="fill:#fc0" xlink:title="secret"><rect id="r2" width="16" height="10" x="41" y="10"/></a>
    <path style="fill:none;stroke:#036;stroke-width:0.6;marker-start:url(#Dot);marker-end:url(#ArrowWide)" d="M 20,15 H 38" inkscape:connector-type="polyline" inkscape:path-effect="#path-effect1" id="p2"/>
    <polyline points="5,5 20,3 35,6 50,4" fill="none" stroke="#080" stroke-width="0.5" marker-mid="url(#Dot)" marker-end="url(#ArrowWide)"/>
    <text x="4" y="16" font-size="4" font-family="Helvetica" xml:space="preserve">in <a xlink:href="https://example.com/t"><tspan font-weight="bold" sodipodi:role="line">link</tspan></a> z</text>
  </g>
</svg>"##;
    let illustrator = r##"<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd" [
  <!ENTITY ns_ai "http://ns.adobe.com/AdobeIllustrator/10.0/">
]>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:i="&ns_ai;" width="80" height="40" i:viewOrigin="0 0">
  <i:pgfRef href="#adobe_illustrator_pgf"/><i:pgf id="adobe_illustrator_pgf"><i:part>secret</i:part><rect width="80" height="40"/></i:pgf>
  <g i:extraneous="self" i:layer="yes"><circle cx="20" cy="20" r="12" fill="#808"/><rect x="40" y="8" width="30" height="24" fill="none" stroke="#000" stroke-width="2"/></g>
</svg>"##;
    for (name, source, links) in [("inkscape", inkscape, 2), ("illustrator", illustrator, 0)] {
        let p = run(source.as_bytes(), "图.svg");
        consistent(&p);
        let notes = p.notes.join("");
        let kept = p.svg.unwrap_or_else(|| panic!("{name}：{notes}"));
        let text = kept.as_str();
        for gone in [
            "secret",
            "inkscape",
            "sodipodi",
            "example.com",
            "<a",
            "target=",
            "i:",
            "DOCTYPE",
        ] {
            assert!(!text.contains(gone), "{name} {gone}：{text}");
        }
        assert_eq!(notes.contains("链接没带（共 2 处）"), links == 2, "{notes}");
        same_picture(source.as_bytes(), kept.as_bytes());
        assert_eq!(run(kept.as_bytes(), "a.svg").svg.unwrap(), kept);
    }
    let kept = run(inkscape.as_bytes(), "a.svg").svg.unwrap();
    let text = kept.as_str();
    for has in [
        "<marker ",
        "marker-end:url(#ArrowWide)",
        r##"marker-mid="url(#Dot)""##,
        r#"<g id="a1""#,
        "<tspan><tspan ",
    ] {
        assert!(text.contains(has), "{has}：{text}");
    }
    // 箭头真的画出来了：去掉 marker 就不一样
    let bare = inkscape.replace("marker-end", "x-end");
    let draw = |s: &str| {
        svg::render(s.as_bytes(), &Default::default(), &Cancel::new())
            .unwrap()
            .png
    };
    assert_ne!(draw(inkscape), draw(&bare));
    // marker 只许指本文件的
    let outside = inkscape.replace("url(#Dot)", "url(https://example.com/m#d)");
    assert!(run(outside.as_bytes(), "a.svg").svg.is_none());
}

#[test]
fn compressed_and_unmarked_svg_are_found() {
    use std::io::Write;
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), Default::default());
    gz.write_all(&sample("diagram.svg")).unwrap();
    let p = run(&gz.finish().unwrap(), "a.svgz");
    assert!(p.svg.unwrap().as_str().contains("流程图"));
    // 根元素在很后面，文件头里看不到
    let mut far = format!("<!--{}-->", "x".repeat(5000)).into_bytes();
    far.extend(sample("diagram.svg"));
    assert!(run(&far, "A.SVG").svg.is_some());
}

#[test]
fn missing_fonts_are_reported() {
    let p = run(&sample("missing-font.svg"), "a.svg");
    assert!(p.svg.unwrap().as_str().contains("NoSuchFont123"));
    assert!(
        p.notes.iter().any(|n| n.contains("NoSuchFont123")),
        "{:?}",
        p.notes
    );
}

#[test]
fn cancel_stops_before_and_during() {
    let cancel = Cancel::new();
    cancel.cancel();
    for name in ["photo.png", "photo.tiff", "diagram.svg"] {
        assert_eq!(
            prepare(&sample(name), name, &OfficeLimits::default(), &cancel).unwrap_err(),
            Error::Cancelled,
            "{name}"
        );
    }
    // 跑到一半取消：4000 万像素的 BMP，解完、缩完、编完之间都会查
    let (w, h) = (8000u32, 5000u32);
    let size = w * h * 3;
    let mut bmp = b"BM".to_vec();
    for v in [
        size + 54,
        0,
        54,
        40,
        w,
        h,
        1 | 24 << 16,
        0,
        size,
        0,
        0,
        0,
        0,
    ] {
        bmp.extend_from_slice(&v.to_le_bytes());
    }
    bmp.extend((0..size).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8));
    let cancel = Cancel::new();
    let handle = std::thread::spawn({
        let cancel = cancel.clone();
        move || prepare(&bmp, "a.bmp", &OfficeLimits::default(), &cancel)
    });
    std::thread::sleep(std::time::Duration::from_millis(30));
    cancel.cancel();
    assert_eq!(handle.join().unwrap().unwrap_err(), Error::Cancelled);
}

/// 真实样本：每张都能处理，转正、标识、自然大小对得上。
#[test]
#[ignore]
fn real_samples() {
    let dir = std::path::PathBuf::from(
        std::env::var("ENGINE_IMAGE_LOCAL").unwrap_or_else(|_| "../../local/image/samples".into()),
    );
    if !dir.is_dir() {
        eprintln!("没有真实样本目录，跳过");
        return;
    }
    let mut stack = vec![dir.clone()];
    let mut files = Vec::new();
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let path = e.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files.sort();
    let mut problems = Vec::new();
    println!("| 文件 | 原图 | 方向 | 交回 | 自然大小（厘米） | 用时 | 说明 |");
    println!("| --- | --- | --- | --- | --- | --- | --- |");
    for path in files {
        let label = path.strip_prefix(&dir).unwrap().display().to_string();
        let bytes = std::fs::read(&path).unwrap();
        let Ok(probe) = sniff::probe(&bytes) else {
            continue;
        };
        let started = std::time::Instant::now();
        let p = match prepare(&bytes, &label, &OfficeLimits::default(), &Cancel::new()) {
            Ok(p) => p,
            Err(e) => {
                problems.push(format!("{label}：{e}"));
                continue;
            }
        };
        let took = started.elapsed();
        consistent(&p);
        let (w, h) = probe.size().unwrap();
        let ratio = (f64::from(p.raster.width) / f64::from(p.raster.height))
            / (f64::from(w) / f64::from(h));
        if (ratio - 1.0).abs() > 0.01 {
            problems.push(format!("{label}：宽高比不对"));
        }
        if marks(&bytes) != marks(&p.raster.bytes) {
            problems.push(format!("{label}：标识没带全"));
        }
        let inches = p.natural_inches;
        println!(
            "| {label} | {} {w}×{h} | {} | {} {}×{} {} KB{} | {:.1}×{:.1} | {took:.2?} | {} |",
            probe.format.label(),
            probe.orientation,
            p.raster.format.label(),
            p.raster.width,
            p.raster.height,
            p.raster.bytes.len() / 1024,
            if p.raster.unchanged {
                "（原样）"
            } else {
                ""
            },
            inches.0 * 2.54,
            inches.1 * 2.54,
            p.notes.join(" ")
        );
        if let Ok(out) = std::env::var("ENGINE_IMAGE_OUT") {
            let name = format!("{}.{}", label.replace('/', "-"), p.raster.extension());
            std::fs::write(std::path::Path::new(&out).join(name), &p.raster.bytes).unwrap();
        }
    }
    assert!(problems.is_empty(), "{problems:#?}");
}

/// 真实照片里的位置：插进文档的都读不出，像素、标识、时间、机型照旧。`ENGINE_IMAGE_PHOTOS` 是几个文件夹，用冒号隔开。
#[test]
#[ignore]
fn real_photos_lose_their_location() {
    let dirs =
        std::env::var("ENGINE_IMAGE_PHOTOS").unwrap_or_else(|_| "../../local/image/samples".into());
    let mut stack: Vec<_> = dirs.split(':').map(std::path::PathBuf::from).collect();
    let (mut kinds, mut problems) = (std::collections::BTreeMap::new(), Vec::new());
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            stack.extend(std::fs::read_dir(path).unwrap().flatten().map(|e| e.path()));
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let Ok(probe) = sniff::probe(&bytes) else {
            continue;
        };
        let name = path.display().to_string();
        let old = meta::read(&bytes, &probe).exif.unwrap_or_default();
        let kind = match prepare(&bytes, &name, &OfficeLimits::default(), &Cancel::new()) {
            Err(e) => {
                println!("报错 {name}：{e}");
                format!("报错 {}", e.kind())
            }
            Ok(p) => {
                match verify::bitmap(&bytes, &p.raster.bytes) {
                    Ok(m) if p.raster.unchanged == (m == Match::Same) => {}
                    other => problems.push(format!("{name}：核对 {other:?}")),
                }
                let new = meta::read(&p.raster.bytes, &sniff::probe(&p.raster.bytes).unwrap())
                    .exif
                    .unwrap_or_default();
                let bare = p.notes.iter().any(|n| n.contains("整份没带"));
                if new.gps.is_some() || new.body_serial || new.lens_serial {
                    problems.push(format!("{name}：还读得出"));
                }
                if (&old.taken, &old.make, &old.model) != (&new.taken, &new.make, &new.model) {
                    println!("时间、机型没了 {name}：{:?}", p.notes);
                }
                if let Ok(out) = std::env::var("ENGINE_IMAGE_OUT") {
                    let file = format!("{}.{}", name.replace('/', "-"), p.raster.extension());
                    std::fs::write(std::path::Path::new(&out).join(file), &p.raster.bytes).unwrap();
                }
                if bare || old.gps.is_some() {
                    println!("{name}：{:?}", p.notes);
                }
                format!(
                    "{} {}{}",
                    probe.format.label(),
                    match (p.raster.unchanged, probe.orientation == 1) {
                        (true, _) => "原样",
                        (false, true) if p.raster.format == probe.format => "只换元数据",
                        _ => "重新编码",
                    },
                    if bare { "，整份去掉" } else { "" }
                )
            }
        };
        *kinds.entry(kind).or_insert(0) += 1;
    }
    println!("{kinds:#?}");
    assert!(problems.is_empty(), "{problems:#?}");
}
