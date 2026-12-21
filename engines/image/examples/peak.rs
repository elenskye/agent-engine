//! 量大图的内存峰值（`docs/design.md` §3），每种单独跑一个进程：
//!
//! - `/usr/bin/time -l cargo run --release --example peak --features samples`：约 5000 万像素（7071×7071）的 PNG，
//!   照 `image_prep` 的管线解码 → 缩到一半（Lanczos3）→ 编 JPEG。
//! - `… --example peak --features samples -- crop-gen <文件>`：写一张 1 亿像素（10000×10000）的 JPEG（`.png` 结尾的写 PNG），
//!   500 像素一格、每格颜色不同。
//! - `/usr/bin/time -l … -- crop <文件>`：照 `image_crop` 裁 x 7000、y 3000 起 1000×800 一块，核对颜色（只在 Mac）。

use engine_core::Cancel;
use engine_core::call::{AttachmentContent, LocalHost};
use engine_image::bitmap::RgbaImage;
use engine_image::{decode, encode, transform};

const BIG: u32 = 10_000;

fn cell(x: u32, y: u32) -> [u8; 3] {
    let (cx, cy) = (x / 500, y / 500);
    [(cx * 12) as u8, (cy * 12) as u8, ((cx + cy) * 6) as u8]
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("crop-gen") => crop_gen(&args[1]),
        Some("crop") => crop(&args[1]),
        _ => prep(),
    }
}

fn prep() {
    let side = 7071;
    let png = {
        let img = RgbaImage::from_fn(side, side, |x, y| {
            image::Rgba([(x % 251) as u8, (y % 241) as u8, ((x ^ y) % 239) as u8, 255])
        });
        encode::png(&img).expect("编 PNG")
    };
    println!("PNG {} MB", png.len() / (1024 * 1024));
    let started = std::time::Instant::now();
    let cancel = Cancel::new();
    let decoded = decode::decode(&png, &cancel).expect("解码");
    drop(png);
    let img = transform::orient(decoded.bitmap.image, decoded.probe.orientation);
    let half = transform::resize(&img, side / 2, side / 2);
    drop(img);
    let jpg = encode::jpeg(&half, 85).expect("编 JPEG");
    println!(
        "{}×{} → {}×{} JPEG {} KB，用时 {:.1}s",
        side,
        side,
        half.width(),
        half.height(),
        jpg.len() / 1024,
        started.elapsed().as_secs_f64()
    );
}

fn crop_gen(path: &str) {
    let img = RgbaImage::from_fn(BIG, BIG, |x, y| {
        let [r, g, b] = cell(x, y);
        image::Rgba([r, g, b, 255])
    });
    let bytes = if path.ends_with(".png") {
        encode::png(&img).expect("编 PNG")
    } else {
        encode::jpeg(&img, 90).expect("编 JPEG")
    };
    std::fs::write(path, &bytes).expect("写文件");
    println!("{BIG}×{BIG} {path} {} MB", bytes.len() / (1024 * 1024));
}

fn crop(path: &str) {
    let started = std::time::Instant::now();
    let host = LocalHost { yes: true };
    let cancel = Cancel::new();
    let args = serde_json::json!({
        "file": path,
        "box": { "x": 7000, "y": 3000, "w": 1000, "h": 800 },
    });
    let out = engine_image::tools::call("image_crop", &args, &host.ctx(&cancel)).expect("裁切");
    let AttachmentContent::Bytes(png) = &out.attachments[0].content else {
        panic!("附件应在内存里");
    };
    let piece = image::load_from_memory(png).expect("读回").into_rgba8();
    // 裁出的一块（交回时长边缩到 1568 以内，这里 1000×800 不缩）每格中心核对颜色
    for (px, py) in [(250, 250), (750, 250), (250, 650)] {
        let want = cell(7000 + px, 3000 + py);
        let got = piece.get_pixel(px, py);
        let ok = (0..3).all(|i| (i32::from(got[i]) - i32::from(want[i])).abs() <= 6);
        assert!(ok, "({px}, {py}) 应是 {want:?}，得 {got:?}");
    }
    println!("{}；用时 {:.2}s", out.text, started.elapsed().as_secs_f64());
}
