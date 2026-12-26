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
//! - `heic-N.heic`：240×160 存的图，系统编码器写方向 N（`irot` / `imir`）；`heic-exif.heic`、`heic-miaf.heic`：没有
//!   `irot` / `imir`、只有 EXIF 方向 6，后一份带 `miaf` 品牌。
//! - `clap.heic`：存 240×160，`clap` 裁成 200×101、中心偏 (10, -5)，方向 6。

use std::io::{Cursor, Write};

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
    out.extend(metadata_samples());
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
        out.extend(heic_boxes());
    }
    out
}

/// 系统编的 HEIC 改盒子：方向的几种写法、裁切框。
#[cfg(target_os = "macos")]
fn heic_boxes() -> Vec<(String, Vec<u8>)> {
    let stored = RgbaImage::from_fn(240, 160, |x, y| Rgba([x as u8, y as u8, 80, 255]));
    let mut out = Vec::new();
    for o in 1..=8 {
        if let Some(heic) = crate::sys::imageio::encode_heic(&stored, o) {
            out.push((format!("heic-{o}.heic"), heic));
        }
    }
    let Some((_, turned)) = out.iter().find(|(n, _)| n == "heic-6.heic").cloned() else {
        return out;
    };
    if let Some(miaf) = without_irot(&turned) {
        let mut exif = miaf.clone();
        let end = u32::from_be_bytes(exif[..4].try_into().unwrap()) as usize;
        for at in (16..end).step_by(4) {
            if &exif[at..at + 4] == b"miaf" {
                exif[at..at + 4].copy_from_slice(b"heic");
            }
        }
        out.push(("heic-miaf.heic".into(), miaf));
        out.push(("heic-exif.heic".into(), exif));
    }
    if let Some(clap) = with_clap(&turned, [200, 1, 101, 1, 10, 1, -5, 1]) {
        out.push(("clap.heic".into(), clap));
    }
    out
}

/// `[start, end)` 里的盒子：类型、起止。
#[cfg(target_os = "macos")]
fn box_list(b: &[u8], mut at: usize, end: usize) -> Vec<([u8; 4], usize, usize)> {
    let mut out = Vec::new();
    while at + 8 <= end {
        let n = u32::from_be_bytes(b[at..at + 4].try_into().unwrap()) as usize;
        if n < 8 || at + n > end {
            break;
        }
        out.push((b[at + 4..at + 8].try_into().unwrap(), at, at + n));
        at += n;
    }
    out
}

/// 从外到里按类型找一个盒子（`meta` 是 FullBox，里面跳过 4 字节）。
#[cfg(target_os = "macos")]
fn find_box(b: &[u8], path: &[&[u8; 4]]) -> Option<(usize, usize)> {
    let (mut start, mut end) = (0, b.len());
    for kind in path {
        let (_, s, e) = box_list(b, start, end)
            .into_iter()
            .find(|(k, _, _)| k == *kind)?;
        start = s + 8 + if *kind == b"meta" { 4 } else { 0 };
        end = e;
    }
    Some((start, end))
}

/// 把 `irot` 换成没人用的盒子，关联改指 `ispe`；长度不变。
#[cfg(target_os = "macos")]
fn without_irot(heic: &[u8]) -> Option<Vec<u8>> {
    let mut out = heic.to_vec();
    let (s, e) = find_box(heic, &[b"meta", b"iprp", b"ipco"])?;
    let props = box_list(heic, s, e);
    let index = |kind: &[u8; 4]| props.iter().position(|(k, _, _)| k == kind);
    let (irot, ispe) = (index(b"irot")?, index(b"ispe")?);
    out[props[irot].1 + 4..props[irot].1 + 8].copy_from_slice(b"free");
    let (s, e) = find_box(heic, &[b"meta", b"iprp", b"ipma"])?;
    for v in &mut out[s + 11..e] {
        if usize::from(*v & 0x7f) == irot + 1 {
            *v = ispe as u8 + 1;
        }
    }
    Some(out)
}

/// 加一个 `clap`，关联排在 `irot` 前面；`iloc`（版本 0、4 字节偏移）跟着往后挪。
#[cfg(target_os = "macos")]
fn with_clap(heic: &[u8], clap: [i32; 8]) -> Option<Vec<u8>> {
    let data: Vec<u8> = clap.iter().flat_map(|v| v.to_be_bytes()).collect();
    let property = sample_box(b"clap", &data);
    let grow = property.len() + 1;
    let (cs, ce) = find_box(heic, &[b"meta", b"iprp", b"ipco"])?;
    let (ms, me) = find_box(heic, &[b"meta", b"iprp", b"ipma"])?;
    let (is, _) = find_box(heic, &[b"meta", b"iloc"])?;
    let props = box_list(heic, cs, ce);
    let irot = props.iter().position(|(k, _, _)| k == b"irot")? as u8 + 1;
    let mut out = heic.to_vec();
    if heic[is..is + 4] != [0; 4] || heic[is + 4] != 0x44 || ce + 8 != ms {
        return None;
    }
    let items = u16::from_be_bytes(heic[is + 6..is + 8].try_into().ok()?);
    let moved = |out: &mut [u8], at: usize, by: usize| {
        let n = u32::from_be_bytes(out[at..at + 4].try_into().unwrap()) + by as u32;
        out[at..at + 4].copy_from_slice(&n.to_be_bytes());
    };
    for i in 0..usize::from(items) {
        moved(&mut out, is + 8 + i * 14 + 6, grow);
    }
    for (path, by) in [
        (&[b"meta"][..], grow),
        (&[b"meta", b"iprp"], grow),
        (&[b"meta", b"iprp", b"ipco"], property.len()),
        (&[b"meta", b"iprp", b"ipma"], 1),
    ] {
        let start = find_box(heic, path)?.0 - 8 - if path.len() == 1 { 4 } else { 0 };
        moved(&mut out, start, by);
    }
    let at = (ms + 11..me).find(|&i| heic[i] & 0x7f == irot)?;
    out[ms + 10] += 1;
    out.insert(at, 0x80 | (props.len() as u8 + 1));
    out.splice(ce..ce, property);
    Some(out)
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
    oriented_jpeg(&blocks(w, h), o)
}

pub(super) fn oriented_jpeg(display: &RgbaImage, o: u8) -> Vec<u8> {
    let stored = orient(display.clone(), inverse(o));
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

pub(super) fn png(img: &RgbaImage) -> Vec<u8> {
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
    gif([[255, 0, 0], [0, 0, 255]].map(|c| RgbaImage::from_pixel(64, 48, rgba(c))))
}

pub(super) fn gif(frames: [RgbaImage; 2]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = GifEncoder::new(&mut out);
        enc.encode_frames(frames.map(Frame::new)).expect("编 GIF");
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
    Long(u32),
    Undefined(Vec<u8>),
    Bytes(Vec<u8>),
    Rational(Vec<(u32, u32)>),
    /// 指向第 n 个 IFD（从 0 起）。
    Sub(usize),
}

/// 小端的 TIFF 结构，几个 IFD 顺序排；IFD0 在 8，后面的 IFD 只被 `Val::Sub` 指到。
struct Tiff {
    ifds: Vec<Vec<(u16, Val)>>,
    le: bool,
    thumbnail: Option<Vec<u8>>,
}

impl Tiff {
    fn new() -> Self {
        Tiff {
            ifds: Vec::new(),
            le: true,
            thumbnail: None,
        }
    }

    fn ifd(mut self, mut entries: Vec<(u16, Val)>) -> Self {
        entries.sort_by_key(|(tag, _)| *tag);
        self.ifds.push(entries);
        self
    }

    fn u16(&self, n: u16) -> [u8; 2] {
        if self.le {
            n.to_le_bytes()
        } else {
            n.to_be_bytes()
        }
    }
    fn u32(&self, n: u32) -> [u8; 4] {
        if self.le {
            n.to_le_bytes()
        } else {
            n.to_be_bytes()
        }
    }
    fn encoded(&self, v: &Val) -> (u16, u32, Vec<u8>) {
        match v {
            Val::Ascii(s) => {
                let mut b = s.as_bytes().to_vec();
                b.push(0);
                (2, b.len() as u32, b)
            }
            Val::Short(n) => (3, 1, self.u16(*n).to_vec()),
            Val::Long(n) => (4, 1, self.u32(*n).to_vec()),
            Val::Undefined(b) => (7, b.len() as u32, b.clone()),
            Val::Bytes(b) => (1, b.len() as u32, b.clone()),
            Val::Rational(list) => (
                5,
                list.len() as u32,
                list.iter()
                    .flat_map(|(n, d)| [self.u32(*n), self.u32(*d)].concat())
                    .collect(),
            ),
            Val::Sub(_) => (4, 1, vec![0; 4]),
        }
    }

    /// IFD 自己加上放不进条目的值一共多大。
    fn size(&self, entries: &[(u16, Val)]) -> usize {
        let extra: usize = entries
            .iter()
            .map(|(_, v)| self.encoded(v).2.len())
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
            at += self.size(ifd);
        }
        let mut out = if self.le {
            b"II*\0".to_vec()
        } else {
            b"MM\0*".to_vec()
        };
        out.extend_from_slice(&self.u32(8));
        for (i, ifd) in self.ifds.iter().enumerate() {
            let start = starts[i];
            let mut data_at = start + 2 + ifd.len() * 12 + 4;
            let mut table = self.u16(ifd.len() as u16).to_vec();
            let mut data = Vec::new();
            for (tag, v) in ifd {
                let (typ, count, mut bytes) = self.encoded(v);
                if let Val::Sub(n) = v {
                    bytes = self.u32(starts[*n] as u32).to_vec();
                }
                if *tag == 0x0201 && self.thumbnail.is_some() {
                    bytes = self.u32(at as u32).to_vec();
                }
                table.extend_from_slice(&self.u16(*tag));
                table.extend_from_slice(&self.u16(typ));
                table.extend_from_slice(&self.u32(count));
                if bytes.len() <= 4 {
                    bytes.resize(4, 0);
                    table.extend_from_slice(&bytes);
                } else {
                    table.extend_from_slice(&self.u32(data_at as u32));
                    if bytes.len() & 1 == 1 {
                        bytes.push(0);
                    }
                    data_at += bytes.len();
                    data.extend_from_slice(&bytes);
                }
            }
            let next = if i == 0 && self.thumbnail.is_some() {
                *starts.last().unwrap() as u32
            } else {
                0
            };
            table.extend_from_slice(&self.u32(next));
            out.extend_from_slice(&table);
            out.extend_from_slice(&data);
        }
        if let Some(thumb) = &self.thumbnail {
            out.extend_from_slice(thumb);
        }
        out
    }
}

// 元数据样本由独立的 TIFF 和容器小写出器拼出。
const MARK: &str = r#"{"Label":"1","ContentProducer":"sample","ProduceID":"one"}"#;

fn metadata_samples() -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let photo = photo_image(320, 240);
    let base_jpeg = jpeg(&photo, 90);
    let base_png = png(&photo);
    let thumb = jpeg(&photo_image(16, 12), 85);
    let attr_mark = MARK.replace('"', "&quot;");
    let xml = format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:a="http://www.tc260.org.cn/ns/AIGC/1.0/" xmlns:t="http://ns.adobe.com/tiff/1.0/" xmlns:e="http://ns.adobe.com/exif/1.0/" xmlns:p="http://ns.adobe.com/photoshop/1.0/" xmlns:aux="http://ns.adobe.com/exif/1.0/aux/" a:AIGC="{}" t:Orientation="6" t:ImageWidth="320" t:ImageLength="240" e:PixelXDimension="320" e:PixelYDimension="240" e:GPSLatitude="12,34N" p:City="Sample City" aux:SerialNumber="SerialSample"/></rdf:RDF></x:xmpmeta>"#,
        attr_mark
    );
    let element_xml = xml
        .replace(&format!(r#" a:AIGC="{attr_mark}""#), "")
        .replace(
            "/></rdf:RDF>",
            &format!("><a:AIGC>{MARK}</a:AIGC></rdf:Description></rdf:RDF>"),
        );
    let mut icc = [0u8; 160];
    icc[16..20].copy_from_slice(b"RGB ");
    icc[128..132].copy_from_slice(&1u32.to_be_bytes());
    icc[132..136].copy_from_slice(b"desc");
    icc[136..140].copy_from_slice(&144u32.to_be_bytes());
    icc[140..144].copy_from_slice(&16u32.to_be_bytes());
    icc[144..148].copy_from_slice(b"desc");
    icc[152..156].copy_from_slice(&4u32.to_be_bytes());
    icc[156..160].copy_from_slice(b"sRGB");
    for le in [false, true] {
        let mut t = Tiff::new()
            .ifd(vec![
                (0x0100, Val::Long(320)),
                (0x0101, Val::Long(240)),
                (0x0112, Val::Short(6)),
                (0x010f, Val::Ascii("Sample Camera".into())),
                (0x8769, Val::Sub(1)),
                (0x8825, Val::Sub(2)),
                (0xc62f, Val::Ascii("OldSerialSample".into())),
            ])
            .ifd(vec![
                (0x927c, Val::Undefined(b"MakerNoteSampleBytes".to_vec())),
                (0xa002, Val::Long(320)),
                (0xa003, Val::Long(240)),
                (0xa430, Val::Ascii("OwnerSample".into())),
                (0xa431, Val::Ascii("BodySerialSample".into())),
                (0xa435, Val::Ascii("LensSerialSample".into())),
            ])
            .ifd(vec![
                (1, Val::Ascii("N".into())),
                (2, dms(12.3456)),
                (3, Val::Ascii("E".into())),
                (4, dms(23.4567)),
                (5, Val::Bytes(vec![0])),
                (6, Val::Rational(vec![(98765, 100)])),
            ])
            .ifd(vec![
                (0x0103, Val::Short(6)),
                (0x0201, Val::Long(0)),
                (0x0202, Val::Long(thumb.len() as u32)),
            ]);
        t.le = le;
        t.thumbnail = Some(thumb.clone());
        let mut image = with_exif(base_jpeg.clone(), &t.bytes());
        let mut blocks = Vec::new();
        sample_segment(
            &mut blocks,
            0xe1,
            b"http://ns.adobe.com/xap/1.0/\0",
            xml.as_bytes(),
        );
        sample_segment(&mut blocks, 0xe2, b"ICC_PROFILE\0\x01\x01", &icc);
        sample_segment(&mut blocks, 0xed, b"", b"IPTC Sample City");
        sample_segment(&mut blocks, 0xfe, b"", b"CommentSample");
        image.splice(2..2, blocks);
        out.push((format!("meta-{}.jpg", if le { "le" } else { "be" }), image));
    }
    let mut comment = b"ASCII\0\0\0".to_vec();
    comment.extend_from_slice(format!(r#"{{"AIGC":{MARK}}}"#).as_bytes());
    let mut be = Tiff::new()
        .ifd(vec![(0x8769, Val::Sub(1))])
        .ifd(vec![(0x9286, Val::Undefined(comment))]);
    be.le = false;
    let text = format!("AIGC\0{MARK}");
    let itext = format!("AIGC\0\0\0\0\0{MARK}");
    let xpacket = format!("XML:com.adobe.xmp\0\0\0\0\0{element_xml}");
    let prefixed_xml = format!(
        "http://ns.adobe.com/xap/1.0/\0<?xpacket begin=\"\"?>{xml}<?xpacket end=\"w\"?>\0  "
    );
    let prefixed_png = format!("XML:com.adobe.xmp\0\0\0\0\0{prefixed_xml}");
    let mut prefixed_jpeg = base_jpeg.clone();
    let mut prefix_segment = Vec::new();
    sample_segment(
        &mut prefix_segment,
        0xe1,
        b"http://ns.adobe.com/xap/1.0/\0",
        prefixed_xml.as_bytes(),
    );
    prefixed_jpeg.splice(2..2, prefix_segment);
    out.push(("meta-prefixed.jpg".into(), prefixed_jpeg));
    let conflict = r#"AIGC"#;
    let mut conflict_data = conflict.as_bytes().to_vec();
    conflict_data.extend_from_slice(b"\0{\"Label\":\"2\"}");
    let nested=xml.replace(" e:GPSLatitude=\"12,34N\"","").replace("/></rdf:RDF>"," ><aux:Resource rdf:parseType=\"Resource\"><e:GPSLatitude>12</e:GPSLatitude></aux:Resource></rdf:Description></rdf:RDF>");
    let nested = format!("XML:com.adobe.xmp\0\0\0\0\0{nested}");
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(MARK.as_bytes()).unwrap();
    let compressed = z.finish().unwrap();
    let mut ztext = b"AIGC\0\0".to_vec();
    ztext.extend_from_slice(&compressed);
    let mut citext = b"AIGC\0\x01\0\0\0".to_vec();
    citext.extend_from_slice(&compressed);
    let mut comment = b"UNICODE\0".to_vec();
    for u in MARK.encode_utf16() {
        comment.extend_from_slice(&u.to_le_bytes());
    }
    let unicode = Tiff::new()
        .ifd(vec![(0x8769, Val::Sub(1))])
        .ifd(vec![(0x9286, Val::Undefined(comment))])
        .bytes();
    let comment_tiff = be.bytes();
    type PngCase<'a> = (&'a str, Vec<(&'a [u8; 4], &'a [u8])>);
    let cases: Vec<PngCase<'_>> = vec![
        ("meta-text.png", vec![(b"tEXt", text.as_bytes())]),
        ("meta-itext.png", vec![(b"iTXt", itext.as_bytes())]),
        ("meta-ztext.png", vec![(b"zTXt", &ztext)]),
        ("meta-ciText.png", vec![(b"iTXt", &citext)]),
        ("meta-unicode.png", vec![(b"eXIf", &unicode)]),
        ("meta-comment.png", vec![(b"eXIf", &comment_tiff)]),
        ("meta-xmp.png", vec![(b"iTXt", xpacket.as_bytes())]),
        (
            "meta-prefixed.png",
            vec![(b"iTXt", prefixed_png.as_bytes())],
        ),
        (
            "meta-conflict.png",
            vec![(b"iTXt", xpacket.as_bytes()), (b"tEXt", &conflict_data)],
        ),
        (
            "meta-other.png",
            vec![
                (b"tEXt", b"exif:GPSLatitude\0SampleGPS"),
                (b"tEXt", b"parameters\0Sample parameters"),
            ],
        ),
        ("meta-nested.png", vec![(b"iTXt", nested.as_bytes())]),
    ];
    for (name, chunks) in cases {
        let mut blocks = Vec::new();
        for (kind, data) in chunks {
            png_chunk(&mut blocks, kind, data);
        }
        let mut bytes = base_png.clone();
        bytes.splice(33..33, blocks);
        out.push((name.into(), bytes));
    }

    for (name, kind, data) in [
        (
            "meta-bad-exif.png",
            b"eXIf",
            b"II*\0\xff\xff\xff\xff".as_slice(),
        ),
        ("meta-bad-itext.png", b"iTXt", b"AIGC\0\x01".as_slice()),
        (
            "meta-bad-ordinary-itext.png",
            b"iTXt",
            b"comment\0\x01".as_slice(),
        ),
        (
            "meta-bad-xmp.png",
            b"iTXt",
            b"XML:com.adobe.xmp\0\0\0\0\0<x:xmpmeta".as_slice(),
        ),
        (
            "meta-bad-marker-xmp.png",
            b"iTXt",
            b"XML:com.adobe.xmp\0\0\0\0\0<x:xmpmeta Tc260.ORG.CN".as_slice(),
        ),
        (
            "meta-bad-marker-exif.png",
            b"eXIf",
            b"II*\0\xff\xff\xff\xffAiGc".as_slice(),
        ),
    ] {
        let mut chunks = Vec::new();
        png_chunk(&mut chunks, kind, data);
        let mut bytes = base_png.clone();
        bytes.splice(33..33, chunks);
        out.push((name.into(), bytes));
    }
    let mut bytes = base_png.clone();
    let mut chunks = Vec::new();
    png_chunk(&mut chunks, b"eXIf", b"II*\0\xff\xff\xff\xff");
    png_chunk(&mut chunks, b"tEXt", text.as_bytes());
    bytes.splice(33..33, chunks);
    out.push(("meta-bad-exif-with-mark.png".into(), bytes));

    let mut bytes = base_jpeg.clone();
    let mut broken = Vec::new();
    sample_segment(&mut broken, 0xeb, b"JP", b"\0\x01\0\0\0\x02\0\0\0\x18jumb");
    bytes.splice(2..2, broken);
    out.push(("meta-bad-app11.jpg".into(), bytes));

    // 审核回归：各自只有一种异常，避免依赖提取器生成期望值。
    for (name, value) in [
        ("ordinary", "ordinary extended metadata"),
        ("marker", "AIGC broken"),
    ] {
        let mut jpeg = base_jpeg.clone();
        let mut blocks = Vec::new();
        for (offset, data) in [(0, &value.as_bytes()[..2]), (2, &value.as_bytes()[2..])] {
            let mut body = b"0123456789ABCDEF0123456789ABCDEF".to_vec();
            body.extend_from_slice(&(value.len() as u32).to_be_bytes());
            body.extend_from_slice(&(offset as u32).to_be_bytes());
            body.extend_from_slice(data);
            sample_segment(
                &mut blocks,
                0xe1,
                b"http://ns.adobe.com/xmp/extension/\0",
                &body,
            );
        }
        jpeg.splice(2..2, blocks);
        out.push((format!("review-extended-{name}.jpg"), jpeg));
    }
    let invalid_xml = xml.replace(&attr_mark, "{broken-AIGC");
    let invalid_text = format!("XML:com.adobe.xmp\0\0\0\0\0{invalid_xml}");
    let unusual = format!(
        "<wrapper xmlns:r=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">{}</wrapper>",
        xml.replace("rdf:", "r:").replace("xmlns:rdf=", "xmlns:r=")
    );
    let unusual = format!("XML:com.adobe.xmp\0\0\0\0\0{unusual}");
    let bad_comment = Tiff::new()
        .ifd(vec![(0x8769, Val::Sub(1))])
        .ifd(vec![(
            0x9286,
            Val::Undefined(b"ASCII\0\0\0{\"AIGC\":broken".to_vec()),
        )])
        .bytes();
    let embedded = Tiff::new()
        .ifd(vec![(700, Val::Bytes(xml.as_bytes().to_vec()))])
        .bytes();
    let gps_xml = xml.replace(&format!(" a:AIGC=\"{attr_mark}\""), "");
    let gps_embedded = Tiff::new()
        .ifd(vec![(700, Val::Bytes(gps_xml.as_bytes().to_vec()))])
        .bytes();
    let owners = xml.replace("aux:SerialNumber=\"SerialSample\"", "aux:SerialNumber=\"SerialSample\" aux:OwnerName=\"OwnerAuxSample\" aux:LensSerialNumber=\"LensAuxSample\" aux:ImageNumber=\"KeepImageNumber\" xmlns:exifEX=\"http://cipa.jp/exif/1.0/\" exifEX:CameraOwnerName=\"CameraOwnerSample\" exifEX:BodySerialNumber=\"SerialBodySample\" exifEX:LensSerialNumber=\"SerialLensSample\"");
    let owners = format!("XML:com.adobe.xmp\0\0\0\0\0{owners}");
    let mut overlap = Tiff::new()
        .ifd(vec![
            (0x010f, Val::Ascii("overlap sample".into())),
            (0x8769, Val::Sub(1)),
        ])
        .ifd(vec![(0xa431, Val::Ascii("SerialOverlapSample".into()))])
        .bytes();
    // Exif IFD 的序列号值和 IFD0 表重叠。
    let child = u32::from_le_bytes(overlap[30..34].try_into().unwrap());
    overlap[child as usize + 10..child as usize + 14].copy_from_slice(&8u32.to_le_bytes());
    // Exif IFD 为空，从 IFD0 的 next 指针开始，两个表本身重叠。
    let overlap_tables = b"II*\0\x08\0\0\0\x01\0\x69\x87\x04\0\x01\0\0\0\x16\0\0\0\0\0\0\0\0\0";
    let broken_embedded = Tiff::new()
        .ifd(vec![
            (700, Val::Bytes(b"<broken XML".to_vec())),
            (0x8769, Val::Sub(1)),
        ])
        .ifd(vec![(
            0x9286,
            Val::Undefined(b"ASCII\0\0\0{\"AIGC\":{\"Label\":\"7\"}}".to_vec()),
        )])
        .bytes();
    for (name, kind, data) in [
        (
            "review-bad-aigc-text.png",
            b"tEXt",
            b"AIGC\0{broken-AIGC".as_slice(),
        ),
        ("review-bad-aigc-xmp.png", b"iTXt", invalid_text.as_bytes()),
        ("review-bad-aigc-exif.png", b"eXIf", &bad_comment),
        ("review-unusual-xmp.png", b"iTXt", unusual.as_bytes()),
        ("review-embedded-mark.png", b"eXIf", &embedded),
        ("review-embedded-gps.png", b"eXIf", &gps_embedded),
        ("review-overlap.png", b"eXIf", &overlap),
        ("review-overlap-tables.png", b"eXIf", overlap_tables),
        ("review-broken-embedded.png", b"eXIf", &broken_embedded),
        ("review-xmp-owners.png", b"iTXt", owners.as_bytes()),
        (
            "review-crc-ordinary.png",
            b"tEXt",
            b"Comment\0CorruptComment",
        ),
        ("review-crc-marker.png", b"tEXt", b"AIGC\0{broken-AIGC"),
    ] {
        let mut blocks = Vec::new();
        png_chunk(&mut blocks, kind, data);
        if name.contains("-crc-") {
            *blocks.last_mut().unwrap() ^= 1;
        }
        let mut bytes = base_png.clone();
        bytes.splice(33..33, blocks);
        out.push((name.into(), bytes));
    }
    let mut bytes = base_png.clone();
    let mut blocks = Vec::new();
    png_chunk(&mut blocks, b"prIv", b"PrivateSample");
    bytes.splice(33..33, blocks);
    bytes.extend_from_slice(b"AfterIENDSample");
    out.push(("review-extra.png".into(), bytes));
    let gps = Tiff::new()
        .ifd(vec![(0x8825, Val::Sub(1))])
        .ifd(vec![(1, Val::Ascii("N".into())), (2, dms(12.3456))])
        .bytes();
    let mut bytes = base_jpeg.clone();
    let mut blocks = Vec::new();
    sample_segment(&mut blocks, 0xe2, b"MPF\0", b"MPFSample");
    bytes.splice(2..2, blocks);
    bytes.extend(with_exif(thumb.clone(), &gps));
    let mut marked = bytes.clone();
    marked.extend_from_slice(b"Extra AIGC");
    out.push(("review-extra-marker.jpg".into(), marked));
    out.push(("review-extra.jpg".into(), bytes));
    let mut bytes = encode(&photo, ImageFormat::WebP);
    for tiff in [&gps, &comment_tiff] {
        bytes.extend_from_slice(b"EXIF");
        bytes.extend_from_slice(&(tiff.len() as u32).to_le_bytes());
        bytes.extend_from_slice(tiff);
        if !tiff.len().is_multiple_of(2) {
            bytes.push(0);
        }
    }
    let size = (bytes.len() - 8) as u32;
    bytes[4..8].copy_from_slice(&size.to_le_bytes());
    out.push(("review-double-exif.webp".into(), bytes));
    let mut bytes = base_png.clone();
    let mut blocks = Vec::new();
    png_chunk(&mut blocks, b"eXIf", &comment_tiff);
    png_chunk(&mut blocks, b"iTXt", invalid_text.as_bytes());
    png_chunk(&mut blocks, b"tEXt", b"AIGC\0{\"Label\":\"3\"}");
    bytes.splice(33..33, blocks);
    out.push(("review-three-conflicts.png".into(), bytes));

    // 模拟 JUMBF 超级盒，标签与真实凭证同样，不含签名。
    let mut desc = vec![0; 17];
    desc[..16].copy_from_slice(&[
        0x63, 0x32, 0x70, 0x61, 0, 0x11, 0, 0x10, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
    ]);
    desc[16] = 3;
    desc.extend_from_slice(b"c2pa\0");
    let mut body = sample_box(b"jumd", &desc);
    body.extend(sample_box(b"json", b"{\"sample\":true}"));
    // 大于一段 APP11 的负载，重写时也必须分成两段。
    body.extend(sample_box(b"free", &vec![42; 70_000]));
    let jumb = sample_box(b"jumb", &body);
    let mut segments = Vec::new();
    for (i, part) in jumb[8..].chunks((jumb.len() - 8).div_ceil(2)).enumerate() {
        let mut head = b"JP\0\x01".to_vec();
        head.extend_from_slice(&((i + 1) as u32).to_be_bytes());
        head.extend_from_slice(&jumb[..8]);
        sample_segment(&mut segments, 0xeb, &head, part);
    }
    let mut bytes = base_jpeg;
    bytes.splice(2..2, segments);
    let mut mixed = bytes.clone();
    let mut unknown = Vec::new();
    sample_segment(&mut unknown, 0xeb, b"", b"UnknownApp11");
    mixed.splice(2..2, unknown);
    out.push(("review-mixed-app11.jpg".into(), mixed));
    out.push(("meta-c2pa.jpg".into(), bytes));
    let mut blocks = Vec::new();
    png_chunk(&mut blocks, b"caBX", &jumb);
    let mut bytes = base_png;
    bytes.splice(33..33, blocks);
    out.push(("meta-c2pa.png".into(), bytes));
    let mut bytes = encode(&photo, ImageFormat::WebP);
    bytes.extend_from_slice(b"C2PA");
    bytes.extend_from_slice(&(jumb.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&jumb);
    if !jumb.len().is_multiple_of(2) {
        bytes.push(0);
    }
    let size = (bytes.len() - 8) as u32;
    bytes[4..8].copy_from_slice(&size.to_le_bytes());
    out.push(("meta-c2pa.webp".into(), bytes));
    for brand in [b"heic", b"avif"] {
        let mut file = sample_box(
            b"ftyp",
            &[brand.as_slice(), &[0; 4], brand.as_slice()].concat(),
        );
        let mut metadata = vec![0; 4];
        metadata.extend(sample_box(b"pitm", &[0, 0, 0, 0, 0, 1]));
        let ispe = sample_box(b"ispe", &[0, 0, 0, 0, 0, 0, 0, 16, 0, 0, 0, 12]);
        let mut iprp = sample_box(b"ipco", &ispe);
        iprp.extend(sample_box(b"ipma", &[0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 1, 1]));
        metadata.extend(sample_box(b"iprp", &iprp));
        if brand == b"heic" {
            let mut excessive = file.clone();
            let mut m = metadata.clone();
            let mut iloc = b"\0\0\0\0\x44\0\0\x01\0\x02\0\0\x10\x01".to_vec();
            iloc.extend(vec![0; 4097 * 8]);
            m.extend(sample_box(b"iloc", &iloc));
            excessive.extend(sample_box(b"meta", &m));
            out.push(("review-excessive-iloc.heic".into(), excessive));
            // 两个 EXIF 项（第二项带标识），用 idat 构造方式。
            let mut duplicate = file.clone();
            let mut m = metadata.clone();
            let mut iinf = vec![0, 0, 0, 0, 0, 2];
            let mut iloc = b"\x01\0\0\0\x44\0\0\x02".to_vec();
            let mut idat = Vec::new();
            for (i, tiff) in [&gps, &comment_tiff].into_iter().enumerate() {
                let id = i as u16 + 2;
                let mut infe = vec![2, 0, 0, 0];
                infe.extend_from_slice(&id.to_be_bytes());
                infe.extend_from_slice(b"\0\0Exif\0");
                iinf.extend(sample_box(b"infe", &infe));
                iloc.extend_from_slice(&id.to_be_bytes());
                iloc.extend_from_slice(b"\0\x01\0\0\0\x01");
                iloc.extend_from_slice(&(idat.len() as u32).to_be_bytes());
                iloc.extend_from_slice(&((4 + tiff.len()) as u32).to_be_bytes());
                idat.extend_from_slice(&[0; 4]);
                idat.extend_from_slice(tiff);
            }
            m.extend(sample_box(b"iinf", &iinf));
            m.extend(sample_box(b"iloc", &iloc));
            m.extend(sample_box(b"idat", &idat));
            duplicate.extend(sample_box(b"meta", &m));
            out.push(("review-double-exif.heic".into(), duplicate));
            let mut excessive = file.clone();
            let mut m = metadata.clone();
            let mut refs = vec![0; 4];
            let mut targets = b"\0\x01\x10\x01".to_vec();
            targets.extend(vec![0; 4097 * 2]);
            refs.extend(sample_box(b"cdsc", &targets));
            m.extend(sample_box(b"iref", &refs));
            excessive.extend(sample_box(b"meta", &m));
            out.push(("review-excessive-iref.heic".into(), excessive));
            // iloc 的 extent 指向文件外，另有一个截断的 iloc。
            let mut infe = vec![2, 0, 0, 0, 0, 2, 0, 0];
            infe.extend_from_slice(b"mimeXMP\0application/rdf+xml\0");
            let mut iinf = vec![0, 0, 0, 0, 0, 1];
            iinf.extend(sample_box(b"infe", &infe));
            for (suffix, iloc, payload) in [
                (
                    "range",
                    b"\0\0\0\0\x44\0\0\x01\0\x02\0\0\0\x01\xff\xff\xff\xff\0\0\0\x20".as_slice(),
                    b"ordinary".as_slice(),
                ),
                (
                    "marker",
                    b"\0\0\0\0\x44\0\0\x01\0\x02".as_slice(),
                    b"Tc260.ORG.CN".as_slice(),
                ),
            ] {
                let mut bad = file.clone();
                let mut m = metadata.clone();
                m.extend(sample_box(b"iinf", &iinf));
                m.extend(sample_box(b"iloc", iloc));
                bad.extend(sample_box(b"meta", &m));
                bad.extend(sample_box(b"mdat", payload));
                out.push((format!("meta-bad-iloc-{suffix}.heic"), bad));
            }
        }
        file.extend(sample_box(b"meta", &metadata));
        let mut uuid = vec![
            0xd8, 0xfe, 0xc3, 0xd6, 0x1b, 0x0e, 0x48, 0x3c, 0x92, 0x97, 0x58, 0x28, 0x87, 0x7e,
            0xc4, 0x81,
        ];
        uuid.extend_from_slice(&[0; 13]);
        uuid.extend_from_slice(&jumb);
        file.extend(sample_box(b"uuid", &uuid));
        out.push((
            format!("info-c2pa.{}", std::str::from_utf8(brand).unwrap()),
            file,
        ));
    }
    out
}

fn sample_segment(out: &mut Vec<u8>, marker: u8, head: &[u8], data: &[u8]) {
    out.extend_from_slice(&[255, marker]);
    out.extend_from_slice(&((head.len() + data.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(head);
    out.extend_from_slice(data);
}

fn sample_box(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = ((8 + data.len()) as u32).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out
}
