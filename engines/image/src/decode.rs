//! 解码成 RGBA8（`docs/design.md` §1、§5）：
//!
//! - PNG、JPEG、GIF 首帧、WebP、TIFF、BMP 用纯 Rust 的 `image`；16 位的转 8 位。
//! - HEIC、AVIF、CMYK、带非 sRGB ICC 的：Mac 上经 ImageIO 解、CoreGraphics 画进 sRGB 的 RGBA8（等于转 sRGB）；
//!   非 Mac 上 HEIC、AVIF、CMYK 报 `Unsupported`，非 sRGB 的 ICC 像素照原样（`ColorSpace::Unconverted`）。
//! - PNG 的 `cICP` 比 ICC 优先：系统认得的转 sRGB；认不得的、窄范围的像素照原样（`Unconverted`）。
//! - APNG 的 IDAT 只是封面时，解第一个动画帧。
//! - 不转正：方向由调用方按 `Probe::orientation` 用 `transform::orient` 转一次（ImageIO 也不替你转）。
//! - 解码前先 `Probe::check_limits`，文件头写的宽高超上限就不解。

use std::io::Cursor;

use engine_core::Cancel;

use crate::Error;
use crate::bitmap::{Bitmap, ColorSpace, RgbaImage};
use crate::limits::{MAX_DECODE_PIXELS, MAX_EDGE};
use crate::meta;
use crate::png;
use crate::sniff::{self, ColorModel, Format, Probe};
use crate::transform::Rect;

/// 解码结果：文件头和位图（未转正）。
#[derive(Debug, Clone)]
pub struct Decoded {
    pub probe: Probe,
    pub bitmap: Bitmap,
}

/// 认格式、查上限、解码（只要第一帧 / 主图）。
pub fn decode(bytes: &[u8], cancel: &Cancel) -> Result<Decoded, Error> {
    let mut probe = sniff::probe(bytes)?;
    probe.check_limits()?;
    cancel.check()?;
    let bitmap = if probe.blocks.apng_cover {
        let canvas = probe.raw_size.unwrap_or((0, 0));
        let still = png::first_frame(bytes, canvas)?;
        let mut bitmap = decode_probed(bytes, &still.bytes, &probe)?;
        if still.size != canvas {
            let mut whole = RgbaImage::new(canvas.0, canvas.1);
            image::imageops::replace(
                &mut whole,
                &bitmap.image,
                i64::from(still.x),
                i64::from(still.y),
            );
            bitmap.image = whole;
        }
        bitmap
    } else {
        decode_probed(bytes, bytes, &probe)?
    };
    cancel.check()?;
    let got = (bitmap.width(), bitmap.height());
    if probe.raw_size != Some(got) {
        // HEIC、AVIF 的裁切框（clap）已照系统的算法折进 raw_size；还不一致的以解出来的为准
        if matches!(probe.format, Format::Heic | Format::Avif) {
            probe.raw_size = Some(got);
        } else {
            return Err(Error::DecodeFailed("解出来的宽高和文件头不一致".into()));
        }
    }
    Ok(Decoded { probe, bitmap })
}

/// 边解边缩（站主 2026-12-21 定）：超 5000 万像素、要缩小的图，Mac 上经系统直接解成长边不超过
/// `max_edge` 的位图（转 sRGB，不转正）；原图最多 2 亿像素。非 Mac 上照常查 5000 万的上限。
pub fn decode_scaled(bytes: &[u8], max_edge: u32, cancel: &Cancel) -> Result<Decoded, Error> {
    let probe = sniff::probe(bytes)?;
    if !probe.over_decode_limit() {
        return decode(bytes, cancel);
    }
    scaled_probed(bytes, probe, max_edge, cancel)
}

#[cfg(target_os = "macos")]
fn scaled_probed(
    bytes: &[u8],
    probe: Probe,
    max_edge: u32,
    cancel: &Cancel,
) -> Result<Decoded, Error> {
    probe.check_scaled_limits()?;
    if probe.format == Format::Svg {
        return Err(Error::BadArgs(
            "SVG 先用 image_render_svg 画成 PNG，再处理".into(),
        ));
    }
    cancel.check()?;
    let color = system_color(bytes, &probe);
    let source = system_source(bytes, &probe, &color)?;
    let image = crate::sys::imageio::decode_srgb_scaled(&source, max_edge)?;
    cancel.check()?;
    let source_depth = probe.bit_depth.unwrap_or(8);
    Ok(Decoded {
        probe,
        bitmap: Bitmap {
            image,
            color,
            source_depth,
        },
    })
}

#[cfg(not(target_os = "macos"))]
fn scaled_probed(_: &[u8], probe: Probe, _: u32, _: &Cancel) -> Result<Decoded, Error> {
    Err(probe
        .check_limits()
        .err()
        .unwrap_or_else(|| Error::TooLarge("图片超过 5000 万像素".into())))
}

/// 大图裁切（站主 2026-12-21 定）：超 5000 万像素的图，Mac 上经系统只把 `rect`（转正后图上的框）
/// 那块画出来，转 sRGB、转正后交回；原图最多 1 亿像素，这一块最多 5000 万。非 Mac 上照常查 5000 万的上限。
/// 交回的 `bitmap` 已转正，`probe` 是原图的文件头。
pub fn decode_piece(bytes: &[u8], rect: Rect, cancel: &Cancel) -> Result<Decoded, Error> {
    let probe = sniff::probe(bytes)?;
    piece_probed(bytes, probe, rect, cancel)
}

#[cfg(target_os = "macos")]
fn piece_probed(bytes: &[u8], probe: Probe, rect: Rect, cancel: &Cancel) -> Result<Decoded, Error> {
    probe.check_crop_limits()?;
    if probe.format == Format::Svg {
        return Err(Error::BadArgs(
            "SVG 先用 image_render_svg 画成 PNG，再处理".into(),
        ));
    }
    let (Some(raw), Some((w, h))) = (probe.raw_size, probe.size()) else {
        return Err(Error::DecodeFailed("读不出宽高".into()));
    };
    rect.check(w, h)?;
    if u64::from(rect.w) * u64::from(rect.h) > MAX_DECODE_PIXELS {
        return Err(Error::TooLarge(format!(
            "要裁的这块 {}×{} 超过 5000 万像素",
            rect.w, rect.h
        )));
    }
    cancel.check()?;
    let r = crate::transform::raw_rect(rect, probe.orientation, w, h);
    let color = system_color(bytes, &probe);
    let source = system_source(bytes, &probe, &color)?;
    let image = crate::sys::imageio::decode_srgb_rect(&source, raw, (r.x, r.y, r.w, r.h))?;
    cancel.check()?;
    let image = crate::transform::orient(image, probe.orientation);
    let source_depth = probe.bit_depth.unwrap_or(8);
    Ok(Decoded {
        probe,
        bitmap: Bitmap {
            image,
            color,
            source_depth,
        },
    })
}

#[cfg(not(target_os = "macos"))]
fn piece_probed(_: &[u8], probe: Probe, _: Rect, _: &Cancel) -> Result<Decoded, Error> {
    Err(probe
        .check_limits()
        .err()
        .unwrap_or_else(|| Error::TooLarge("图片超过 5000 万像素".into())))
}

/// 整张经系统解的大图的色彩。
#[cfg(target_os = "macos")]
fn system_color(bytes: &[u8], probe: &Probe) -> ColorSpace {
    match (cicp_color(probe), meta::icc_name(bytes, probe).0) {
        (Some(color), _) => color,
        (None, Some(name)) if !meta::is_srgb_name(&name) => ColorSpace::Converted(name),
        _ => ColorSpace::Srgb,
    }
}

/// 交给系统的字节：动画换成首帧；转不对的色彩先去掉色彩块。
#[cfg(target_os = "macos")]
fn system_source<'a>(
    bytes: &'a [u8],
    probe: &Probe,
    color: &ColorSpace,
) -> Result<std::borrow::Cow<'a, [u8]>, Error> {
    let mut source = std::borrow::Cow::Borrowed(bytes);
    if probe.blocks.apng_cover {
        let canvas = probe.raw_size.unwrap_or((0, 0));
        let still = png::first_frame(bytes, canvas)?;
        if still.size != canvas {
            return Err(Error::TooLarge(
                "超过 5000 万像素的动图，首帧只画一部分，处理不了".into(),
            ));
        }
        source = still.bytes.into();
    }
    if matches!(color, ColorSpace::Unconverted(_)) {
        source = png::without_colour(&source).into();
    }
    Ok(source)
}

/// PNG 写了 `cICP` 时的色彩（它比 ICC 优先）；没写是 `None`。
fn cicp_color(probe: &Probe) -> Option<ColorSpace> {
    let cicp = probe.blocks.png_cicp?;
    let name = meta::png_cicp_name(cicp);
    Some(if meta::is_srgb_name(&name) {
        ColorSpace::Srgb
    } else if system_converts(cicp) {
        ColorSpace::Converted(name)
    } else {
        ColorSpace::Unconverted(name)
    })
}

/// 系统转得对这种 `cICP`：认不得的它当 sRGB，窄范围的它当全范围，都不算。
#[cfg(target_os = "macos")]
fn system_converts(cicp: [u8; 4]) -> bool {
    cicp[3] == 1 && png::tiny(cicp).is_ok_and(|b| crate::sys::imageio::has_other_space(&b))
}

#[cfg(not(target_os = "macos"))]
fn system_converts(_: [u8; 4]) -> bool {
    false
}

/// `bytes` 是原文件（查色彩用），`data` 是真要解的（一般就是它；APNG 有封面时是首帧单独成的图）。
fn decode_probed(bytes: &[u8], data: &[u8], probe: &Probe) -> Result<Bitmap, Error> {
    let depth = probe.bit_depth.unwrap_or(8);
    if let Some(color) = cicp_color(probe) {
        if let ColorSpace::Converted(name) = color {
            return system(data, depth, name, "只在 macOS 上能转 sRGB");
        }
        let mut b = pure(data, probe.format, depth)?;
        b.color = color;
        return Ok(b);
    }
    let (icc, _) = meta::icc_name(bytes, probe);
    let non_srgb = icc.as_deref().filter(|n| !meta::is_srgb_name(n));
    match probe.format {
        Format::Svg => Err(Error::BadArgs(
            "SVG 先用 image_render_svg 画成 PNG，再处理".into(),
        )),
        Format::Heic | Format::Avif => {
            let from = icc.clone().unwrap_or_else(|| "原来的色彩空间".into());
            system(data, depth, from, "HEIC、AVIF 只在 macOS 上能解")
        }
        _ if probe.color == ColorModel::Cmyk => {
            system(data, depth, "CMYK".into(), "CMYK 只在 macOS 上能转成 sRGB")
        }
        _ => match non_srgb {
            Some(name) if cfg!(target_os = "macos") => {
                system(data, depth, name.to_string(), "只在 macOS 上能转 sRGB")
            }
            Some(name) => {
                let mut b = pure(data, probe.format, depth)?;
                b.color = ColorSpace::Unconverted(name.to_string());
                Ok(b)
            }
            None => {
                let mut b = pure(data, probe.format, depth)?;
                if probe.color == ColorModel::Gray {
                    b.color = ColorSpace::Gray;
                }
                Ok(b)
            }
        },
    }
}

/// 色彩这一步的说法，`image_prep` 和 `office` 共用；没什么好说的是 `None`。
#[cfg_attr(not(feature = "svg"), allow(dead_code))]
pub(crate) fn color_step(probe: &Probe, color: &ColorSpace) -> Option<String> {
    match color {
        ColorSpace::Converted(from) if from.ends_with("PQ") || from.ends_with("HLG") => {
            Some(format!("从 {from} 转成 sRGB（HDR 的高光会丢）"))
        }
        ColorSpace::Converted(from) => Some(format!("从 {from} 转成 sRGB")),
        ColorSpace::Unconverted(from) if probe.blocks.png_cicp.is_some() => Some(format!(
            "色彩声明是 {from}，没转 sRGB（{}）",
            if cfg!(target_os = "macos") {
                "系统转不了"
            } else {
                "只在 macOS 上能转"
            }
        )),
        ColorSpace::Unconverted(from) => {
            Some(format!("带 {from} 的 ICC，没转 sRGB（只在 macOS 上能转）"))
        }
        _ => None,
    }
}

/// `cICP` 没转、又要出 JPEG 时补一句：JPEG 写不下它。
#[cfg_attr(not(feature = "svg"), allow(dead_code))]
pub(crate) fn lost_cicp(probe: &Probe, color: &ColorSpace) -> Option<&'static str> {
    (matches!(color, ColorSpace::Unconverted(_)) && probe.blocks.png_cicp.is_some())
        .then_some("JPEG 写不下这种色彩声明，颜色可能变")
}

/// 经系统（Mac 的 ImageIO + CoreGraphics）解码并转 sRGB。
#[cfg(target_os = "macos")]
fn system(bytes: &[u8], depth: u8, from: String, _: &'static str) -> Result<Bitmap, Error> {
    let image = crate::sys::imageio::decode_srgb(bytes)?;
    let color = if meta::is_srgb_name(&from) {
        ColorSpace::Srgb
    } else {
        ColorSpace::Converted(from)
    };
    Ok(Bitmap {
        image,
        color,
        source_depth: depth,
    })
}

#[cfg(not(target_os = "macos"))]
fn system(_: &[u8], _: u8, _: String, why: &'static str) -> Result<Bitmap, Error> {
    Err(Error::Unsupported(why))
}

fn pure(bytes: &[u8], format: Format, depth: u8) -> Result<Bitmap, Error> {
    let fmt = match format {
        Format::Jpeg => image::ImageFormat::Jpeg,
        Format::Png => image::ImageFormat::Png,
        Format::Gif => image::ImageFormat::Gif,
        Format::Webp => image::ImageFormat::WebP,
        Format::Tiff => image::ImageFormat::Tiff,
        Format::Bmp => image::ImageFormat::Bmp,
        _ => return Err(Error::NotImage),
    };
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), fmt);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_EDGE);
    limits.max_image_height = Some(MAX_EDGE);
    // 16 位 RGBA 的 5000 万像素约 400 MB，再留一点给解码器自己
    limits.max_alloc = Some(MAX_DECODE_PIXELS * 8 + (256 << 20));
    reader.limits(limits);
    let image = reader.decode().map_err(|e| match e {
        image::ImageError::Limits(_) => Error::TooLarge("解码要的内存超过上限".into()),
        image::ImageError::Unsupported(_) => Error::DecodeFailed("这种编码方式不支持".into()),
        _ => Error::DecodeFailed(String::new()),
    })?;
    Ok(Bitmap {
        image: image.into_rgba8(),
        color: ColorSpace::Srgb,
        source_depth: depth,
    })
}
