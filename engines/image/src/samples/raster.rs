//! 位图样本：代码画的 PNG / JPEG / TIFF / WebP / BMP / GIF，八种方向标记的 JPEG，带 GPS 的 JPEG，
//! 文件头伪造得很大的 PNG；Mac 上再出 ImageIO 编的竖拍 HEIC 和 Display P3 的 JPEG。
//!
//! 同样的代码出同样的字节（Mac 系统编码器出的两份除外）。测试按这里的颜色和位置验像素：
//! - `oriented-N.jpg`：转正后 480×640 或 640×480，左上 `TOP_LEFT`、右上 `TOP_RIGHT`、左下 `BOTTOM_LEFT` 各一块
//!   `BLOCK` 见方的纯色，其余白。
//! - `portrait.heic`：转正后 480×640，色块同上。
//! - `anim.gif`：两帧，第一帧红、第二帧蓝。
//! - `deep16.png`：16 位 RGB，每个像素 (0x8080, 0x4040, 0xC0C0)。
//! - `gps.jpg`：见 `GPS`。
//! - `p3.jpg`：Display P3 里的 `P3_COLOR`。

use std::io::Cursor;

use image::codecs::gif::GifEncoder;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::{
    DynamicImage, ExtendedColorType, Frame, ImageBuffer, ImageEncoder, ImageFormat, Rgb, Rgba,
    RgbaImage,
};

use crate::transform::orient;

/// 方向样本的色块边长。
const BLOCK: u32 = 120;
const TOP_LEFT: [u8; 3] = [220, 30, 30];
const TOP_RIGHT: [u8; 3] = [30, 160, 40];
const BOTTOM_LEFT: [u8; 3] = [30, 60, 210];
/// `gps.jpg` 的纬度、经度、海拔（南纬西经，写进 EXIF 时是度分秒）。
const GPS: (f64, f64, f64) = (-22.9519, -43.2105, 704.5);
/// `p3.jpg` 的颜色（按 Display P3 解释）。
#[cfg(target_os = "macos")]
const P3_COLOR: [u8; 3] = [200, 100, 50];

pub(super) fn generate() -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    for o in 1..=8u8 {
        out.push((format!("oriented-{o}.jpg"), oriented(o)));
    }
    out.push(("text.png".into(), png(&text_image())));
    out.push(("long.png".into(), png(&long_image())));
    out.push(("alpha.png".into(), png(&alpha_image())));
    let photo = photo_image(320, 240);
    out.push(("photo.tiff".into(), encode(&photo, ImageFormat::Tiff)));
    out.push(("photo.webp".into(), encode(&photo, ImageFormat::WebP)));
    out.push(("photo.bmp".into(), encode(&photo, ImageFormat::Bmp)));
    out.push(("photo.png".into(), png(&photo)));
    out.push(("anim.gif".into(), anim_gif()));
    out.push(("deep16.png".into(), deep16()));
    out.push(("gps.jpg".into(), gps_jpeg()));
    out.push(("bomb.png".into(), bomb()));
    #[cfg(target_os = "macos")]
    {
        let display = blocks(480, 640);
        // 存的是 640×480，方向 6 = 顺时针转 90° 才正：存的图 = 正的图逆时针转 90°
        let stored = orient(display, 8);
        if let Some(heic) = crate::sys::imageio::encode_heic(&stored, 6) {
            out.push(("portrait.heic".into(), heic));
        }
        let p3 = RgbaImage::from_pixel(64, 64, rgba(P3_COLOR));
        if let Some(jpg) = crate::sys::imageio::encode_p3_jpeg(&p3) {
            out.push(("p3.jpg".into(), jpg));
        }
    }
    out
}

fn rgba(c: [u8; 3]) -> Rgba<u8> {
    Rgba([c[0], c[1], c[2], 255])
}

/// 正的图：白底，左上、右上、左下三块纯色。
fn blocks(w: u32, h: u32) -> RgbaImage {
    RgbaImage::from_fn(w, h, |x, y| {
        let (left, top) = (x < BLOCK, y < BLOCK);
        let (right, bottom) = (x >= w - BLOCK, y >= h - BLOCK);
        if left && top {
            rgba(TOP_LEFT)
        } else if right && top {
            rgba(TOP_RIGHT)
        } else if left && bottom {
            rgba(BOTTOM_LEFT)
        } else {
            Rgba([255, 255, 255, 255])
        }
    })
}

/// 方向 o 的逆变换：6、8 互逆，别的自逆。
fn inverse(o: u8) -> u8 {
    match o {
        6 => 8,
        8 => 6,
        o => o,
    }
}

fn oriented(o: u8) -> Vec<u8> {
    let (w, h) = if o >= 5 { (480, 640) } else { (640, 480) };
    let stored = orient(blocks(w, h), inverse(o));
    debug_assert_eq!(stored.dimensions(), (640, 480));
    let exif = Tiff::new()
        .ifd(vec![(0x0112, Val::Short(u16::from(o)))])
        .bytes();
    with_exif(jpeg(&stored, 92), &exif)
}

fn text_image() -> RgbaImage {
    let mut img = RgbaImage::from_pixel(800, 400, Rgba([255, 255, 255, 255]));
    let rect = |img: &mut RgbaImage, x0: u32, y0: u32, w: u32, h: u32, c: [u8; 3]| {
        for y in y0..y0 + h {
            for x in x0..x0 + w {
                img.put_pixel(x, y, rgba(c));
            }
        }
    };
    rect(&mut img, 40, 40, 300, 120, [250, 220, 80]);
    rect(&mut img, 460, 60, 280, 260, [60, 120, 200]);
    rect(&mut img, 40, 240, 340, 100, [230, 90, 60]);
    // 细线：像一行行字
    for row in 0..8 {
        rect(&mut img, 60, 52 + row * 12, 260, 1, [20, 20, 20]);
    }
    for x in (0..800).step_by(50) {
        rect(&mut img, x, 380, 1, 20, [0, 0, 0]);
    }
    img
}

fn long_image() -> RgbaImage {
    const BANDS: [[u8; 3]; 6] = [
        [240, 240, 240],
        [200, 230, 255],
        [255, 230, 200],
        [210, 255, 210],
        [255, 210, 230],
        [230, 230, 160],
    ];
    RgbaImage::from_fn(1080, 9000, |x, y| {
        if y % 100 == 50 && (100..980).contains(&x) {
            return Rgba([40, 40, 40, 255]);
        }
        rgba(BANDS[(y / 500) as usize % BANDS.len()])
    })
}

fn alpha_image() -> RgbaImage {
    RgbaImage::from_fn(200, 200, |x, y| {
        let a = ((x + y) * 255 / 398) as u8;
        Rgba([30, 120, 220, a])
    })
}

/// 像照片：渐变加确定的噪点（颜色多、相邻像素几乎都不同）。
fn photo_image(w: u32, h: u32) -> RgbaImage {
    let mut seed: u32 = 0x1234_5678;
    RgbaImage::from_fn(w, h, |x, y| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let n = (seed >> 24) as i32 % 24 - 12;
        let c = |v: u32| (v as i32 + n).clamp(0, 255) as u8;
        Rgba([
            c(x * 200 / w + 30),
            c(y * 180 / h + 40),
            c((x + y) * 120 / (w + h) + 60),
            255,
        ])
    })
}

fn png(img: &RgbaImage) -> Vec<u8> {
    crate::encode::png(img).expect("编 PNG")
}

fn jpeg(img: &RgbaImage, quality: u8) -> Vec<u8> {
    let rgb = DynamicImage::ImageRgba8(img.clone()).into_rgb8();
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, quality)
        .write_image(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            ExtendedColorType::Rgb8,
        )
        .expect("编 JPEG");
    out
}

fn encode(img: &RgbaImage, format: ImageFormat) -> Vec<u8> {
    let rgb = DynamicImage::ImageRgba8(img.clone()).into_rgb8();
    let mut out = Cursor::new(Vec::new());
    rgb.write_to(&mut out, format).expect("编样本");
    out.into_inner()
}

fn anim_gif() -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = GifEncoder::new(&mut out);
        let frames =
            [[255, 0, 0], [0, 0, 255]].map(|c| Frame::new(RgbaImage::from_pixel(64, 48, rgba(c))));
        enc.encode_frames(frames).expect("编 GIF");
    }
    out
}

fn deep16() -> Vec<u8> {
    let img: ImageBuffer<Rgb<u16>, Vec<u16>> =
        ImageBuffer::from_pixel(100, 80, Rgb([0x8080, 0x4040, 0xC0C0]));
    let bytes: Vec<u8> = img.as_raw().iter().flat_map(|v| v.to_be_bytes()).collect();
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(&bytes, 100, 80, ExtendedColorType::Rgb16)
        .expect("编 16 位 PNG");
    out
}

/// 十进制度 → 度分秒（秒保留两位小数）。
fn dms(v: f64) -> Val {
    let v = v.abs();
    let d = v.floor();
    let m = ((v - d) * 60.0).floor();
    let s = ((v - d) * 60.0 - m) * 60.0;
    Val::Rational(vec![
        (d as u32, 1),
        (m as u32, 1),
        ((s * 100.0).round() as u32, 100),
    ])
}

fn gps_jpeg() -> Vec<u8> {
    let (lat, lon, alt) = GPS;
    let exif = Tiff::new()
        .ifd(vec![
            (0x010F, Val::Ascii("Example Camera Co.".into())),
            (0x0110, Val::Ascii("Model X1".into())),
            (0x0112, Val::Short(1)),
            (0x8769, Val::Sub(1)),
            (0x8825, Val::Sub(2)),
        ])
        .ifd(vec![
            (0x9003, Val::Ascii("2024:05:01 10:20:30".into())),
            (0xA431, Val::Ascii("SN0001".into())),
            (0xA434, Val::Ascii("Lens 24-70mm".into())),
        ])
        .ifd(vec![
            (0x0000, Val::Bytes(vec![2, 3, 0, 0])),
            (0x0001, Val::Ascii(if lat < 0.0 { "S" } else { "N" }.into())),
            (0x0002, dms(lat)),
            (0x0003, Val::Ascii(if lon < 0.0 { "W" } else { "E" }.into())),
            (0x0004, dms(lon)),
            (0x0005, Val::Bytes(vec![0])),
            (0x0006, Val::Rational(vec![((alt * 10.0) as u32, 10)])),
        ])
        .bytes();
    with_exif(jpeg(&photo_image(320, 240), 90), &exif)
}

/// IHDR 写 70000×70000，实际只有几十字节。
fn bomb() -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&70_000u32.to_be_bytes());
    ihdr.extend_from_slice(&70_000u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    png_chunk(&mut out, b"IHDR", &ihdr);
    png_chunk(
        &mut out,
        b"IDAT",
        &[0x78, 0x9c, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01],
    );
    png_chunk(&mut out, b"IEND", &[]);
    out
}

fn png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// 把 EXIF（TIFF 结构）作为 APP1 插在 JFIF 的 APP0 后面（没有 APP0 就紧跟 SOI）。
fn with_exif(jpeg: Vec<u8>, tiff: &[u8]) -> Vec<u8> {
    let mut at = 2;
    if jpeg.get(2..4) == Some(&[0xFF, 0xE0]) {
        at = 4 + usize::from(u16::from_be_bytes([jpeg[4], jpeg[5]]));
    }
    let mut seg = vec![0xFF, 0xE1];
    seg.extend_from_slice(&((tiff.len() + 8) as u16).to_be_bytes());
    seg.extend_from_slice(b"Exif\0\0");
    seg.extend_from_slice(tiff);
    let mut out = jpeg[..at].to_vec();
    out.extend_from_slice(&seg);
    out.extend_from_slice(&jpeg[at..]);
    out
}

/// 一个 EXIF 值。
enum Val {
    Ascii(String),
    Short(u16),
    Bytes(Vec<u8>),
    Rational(Vec<(u32, u32)>),
    /// 指向第 n 个 IFD（从 0 起）。
    Sub(usize),
}

/// 小端的 TIFF 结构，几个 IFD 顺序排；IFD0 在 8，后面的 IFD 只被 `Val::Sub` 指到。
struct Tiff {
    ifds: Vec<Vec<(u16, Val)>>,
}

impl Tiff {
    fn new() -> Self {
        Tiff { ifds: Vec::new() }
    }

    fn ifd(mut self, mut entries: Vec<(u16, Val)>) -> Self {
        entries.sort_by_key(|(tag, _)| *tag);
        self.ifds.push(entries);
        self
    }

    fn encoded(v: &Val) -> (u16, u32, Vec<u8>) {
        match v {
            Val::Ascii(s) => {
                let mut b = s.as_bytes().to_vec();
                b.push(0);
                (2, b.len() as u32, b)
            }
            Val::Short(n) => (3, 1, n.to_le_bytes().to_vec()),
            Val::Bytes(b) => (1, b.len() as u32, b.clone()),
            Val::Rational(list) => (
                5,
                list.len() as u32,
                list.iter()
                    .flat_map(|(n, d)| [n.to_le_bytes(), d.to_le_bytes()].concat())
                    .collect(),
            ),
            Val::Sub(_) => (4, 1, vec![0; 4]),
        }
    }

    /// IFD 自己加上放不进条目的值一共多大。
    fn size(entries: &[(u16, Val)]) -> usize {
        let extra: usize = entries
            .iter()
            .map(|(_, v)| Self::encoded(v).2.len())
            .filter(|&n| n > 4)
            .map(|n| n + (n & 1))
            .sum();
        2 + entries.len() * 12 + 4 + extra
    }

    fn bytes(&self) -> Vec<u8> {
        let mut starts = Vec::new();
        let mut at = 8;
        for ifd in &self.ifds {
            starts.push(at);
            at += Self::size(ifd);
        }
        let mut out = b"II*\0".to_vec();
        out.extend_from_slice(&8u32.to_le_bytes());
        for (i, ifd) in self.ifds.iter().enumerate() {
            let start = starts[i];
            let mut data_at = start + 2 + ifd.len() * 12 + 4;
            let mut table = (ifd.len() as u16).to_le_bytes().to_vec();
            let mut data = Vec::new();
            for (tag, v) in ifd {
                let (typ, count, mut bytes) = Self::encoded(v);
                if let Val::Sub(n) = v {
                    bytes = (starts[*n] as u32).to_le_bytes().to_vec();
                }
                table.extend_from_slice(&tag.to_le_bytes());
                table.extend_from_slice(&typ.to_le_bytes());
                table.extend_from_slice(&count.to_le_bytes());
                if bytes.len() <= 4 {
                    bytes.resize(4, 0);
                    table.extend_from_slice(&bytes);
                } else {
                    table.extend_from_slice(&(data_at as u32).to_le_bytes());
                    if bytes.len() & 1 == 1 {
                        bytes.push(0);
                    }
                    data_at += bytes.len();
                    data.extend_from_slice(&bytes);
                }
            }
            table.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&table);
            out.extend_from_slice(&data);
        }
        out
    }
}
