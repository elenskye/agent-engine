//! 编码：只出 PNG、JPEG（`decisions.md`）。透明图出 JPEG 铺白底；不透明的 PNG 写成 RGB 省体积。

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ExtendedColorType, ImageEncoder};

use crate::Error;
use crate::bitmap::RgbaImage;
use crate::transform::flatten_white;

fn failed(_: image::ImageError) -> Error {
    Error::DecodeFailed("编码失败".into())
}

/// 编 PNG：没有透明像素时写成 RGB。
pub fn png(img: &RgbaImage) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    let encoder =
        PngEncoder::new_with_quality(&mut out, CompressionType::Default, FilterType::Adaptive);
    let (w, h) = img.dimensions();
    if img.pixels().all(|p| p[3] == 255) {
        let rgb: Vec<u8> = img.pixels().flat_map(|p| [p[0], p[1], p[2]]).collect();
        encoder
            .write_image(&rgb, w, h, ExtendedColorType::Rgb8)
            .map_err(failed)?;
    } else {
        encoder
            .write_image(img.as_raw(), w, h, ExtendedColorType::Rgba8)
            .map_err(failed)?;
    }
    Ok(out)
}

/// 编 JPEG（质量 1–100）；透明像素铺白底。
pub fn jpeg(img: &RgbaImage, quality: u8) -> Result<Vec<u8>, Error> {
    let rgb = flatten_white(img);
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100))
        .write_image(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            ExtendedColorType::Rgb8,
        )
        .map_err(failed)?;
    Ok(out)
}
