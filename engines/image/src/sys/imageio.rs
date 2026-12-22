//! ImageIO + CoreGraphics：解 HEIC、AVIF、CMYK、带非 sRGB ICC 的图，画进 sRGB 的 RGBA8（等于转 sRGB）。
//!
//! - `CGImageSourceCreateImageAtIndex` 不替你转正，交回的是文件里存的方向；转正由引擎做一次。
//! - 位图内存由 Rust 分配、交给 CoreGraphics 画；画完 CGContext 先释放，再把内存交出去。
//! - 生成样本时（`samples` feature）用 `CGImageDestination` 编 HEIC 和 Display P3 的 JPEG。

use std::ffi::c_void;

use objc2_core_foundation::{
    CFBoolean, CFData, CFDictionary, CFNumber, CFRetained, CFString, CFType, CGPoint, CGRect,
    CGSize,
};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    CGInterpolationQuality, kCGColorSpaceSRGB,
};
use objc2_image_io::{
    CGImageSource, kCGImageSourceCreateThumbnailFromImageAlways,
    kCGImageSourceCreateThumbnailWithTransform, kCGImageSourceThumbnailMaxPixelSize,
};

use crate::Error;
use crate::bitmap::RgbaImage;
use crate::limits::{MAX_DECODE_PIXELS, MAX_EDGE};

fn failed() -> Error {
    Error::DecodeFailed("系统解不开这张图".into())
}

/// 解出主图（不转正），画进 sRGB 的 RGBA8，交回不预乘的像素。
pub(crate) fn decode_srgb(bytes: &[u8]) -> Result<RgbaImage, Error> {
    // App 是长驻进程：ImageIO 里面 autorelease 的对象在这一层池子里收掉。
    objc2::rc::autoreleasepool(|_| decode_in_pool(bytes))
}

fn decode_in_pool(bytes: &[u8]) -> Result<RgbaImage, Error> {
    let data = CFData::from_bytes(bytes);
    // SAFETY: 不传选项字典；data 在 source 用完前一直活着（source 也会自己 retain）。
    let source = unsafe { CGImageSource::with_data(&data, None) }.ok_or_else(failed)?;
    // SAFETY: source 是刚建好的有效对象；主图序号来自它自己，不传选项。
    let image = unsafe {
        let index = source.primary_image_index();
        source.image_at_index(index, None)
    }
    .ok_or_else(failed)?;
    draw_srgb(&image)
}

/// 边解边缩：经 ImageIO 的缩略图接口直接解成长边不超过 `max_edge` 的主图（不转正），画进 sRGB。
/// JPEG、HEIC 这类系统能按比例解的，不会先解出整张大图。
pub(crate) fn decode_srgb_scaled(bytes: &[u8], max_edge: u32) -> Result<RgbaImage, Error> {
    objc2::rc::autoreleasepool(|_| {
        let data = CFData::from_bytes(bytes);
        // SAFETY: 不传选项字典；data 在 source 用完前一直活着。
        let source = unsafe { CGImageSource::with_data(&data, None) }.ok_or_else(failed)?;
        let edge = CFNumber::new_i64(i64::from(max_edge.max(1)));
        // SAFETY: 系统常量，进程内一直有效。
        let (k_always, k_size, k_transform) = unsafe {
            (
                kCGImageSourceCreateThumbnailFromImageAlways,
                kCGImageSourceThumbnailMaxPixelSize,
                kCGImageSourceCreateThumbnailWithTransform,
            )
        };
        let keys: [&CFString; 3] = [k_always, k_size, k_transform];
        let values: [&CFType; 3] = [
            CFBoolean::new(true).as_ref(),
            edge.as_ref(),
            CFBoolean::new(false).as_ref(),
        ];
        let options = CFDictionary::<CFString, CFType>::from_slices(&keys, &values);
        // SAFETY: 选项字典的键是 CFString、值是 CFBoolean / CFNumber，符合 ImageIO 的要求；
        // 不让 ImageIO 转正（WithTransform = false），方向由引擎转一次。
        let image = unsafe {
            let index = source.primary_image_index();
            source.thumbnail_at_index(index, Some(options.as_opaque()))
        }
        .ok_or_else(failed)?;
        draw_srgb(&image)
    })
}

/// 大图裁切：解出主图，只把原图（转正前）上 `x, y` 起 `w`×`h` 的一块画进 sRGB（不转正）。
/// 主图的宽高要和 `raw`（文件头写的）一致，否则框对不上。
pub(crate) fn decode_srgb_rect(
    bytes: &[u8],
    raw: (u32, u32),
    (x, y, w, h): (u32, u32, u32, u32),
) -> Result<RgbaImage, Error> {
    objc2::rc::autoreleasepool(|_| {
        let data = CFData::from_bytes(bytes);
        // SAFETY: 不传选项字典；data 在 source 用完前一直活着。
        let source = unsafe { CGImageSource::with_data(&data, None) }.ok_or_else(failed)?;
        // SAFETY: source 是刚建好的有效对象；主图序号来自它自己，不传选项。
        let image = unsafe {
            let index = source.primary_image_index();
            source.image_at_index(index, None)
        }
        .ok_or_else(failed)?;
        let size = (
            CGImage::width(Some(&image)) as u32,
            CGImage::height(Some(&image)) as u32,
        );
        if size != raw {
            return Err(Error::DecodeFailed("解出来的宽高和文件头不一致".into()));
        }
        let rect = CGRect::new(
            CGPoint::new(f64::from(x), f64::from(y)),
            CGSize::new(f64::from(w), f64::from(h)),
        );
        let piece = CGImage::with_image_in_rect(Some(&image), rect).ok_or_else(failed)?;
        drop(image);
        draw_srgb(&piece)
    })
}

/// 系统给这张图配的色彩空间是不是 sRGB 以外的（不认得的 `cICP` 会悄悄当成 sRGB）。
pub(crate) fn has_other_space(bytes: &[u8]) -> bool {
    objc2::rc::autoreleasepool(|_| {
        let data = CFData::from_bytes(bytes);
        // SAFETY: 不传选项字典；data 在 source 用完前一直活着；序号 0 不存在时交回空。
        let image = unsafe {
            CGImageSource::with_data(&data, None).and_then(|source| source.image_at_index(0, None))
        };
        let name = CGColorSpace::name(CGImage::color_space(image.as_deref()).as_deref());
        name.is_some_and(|n| *n != *kCGColorSpaceSRGB_ref())
    })
}

fn draw_srgb(image: &CGImage) -> Result<RgbaImage, Error> {
    let w = CGImage::width(Some(image));
    let h = CGImage::height(Some(image));
    if w == 0 || h == 0 {
        return Err(failed());
    }
    if w > MAX_EDGE as usize || h > MAX_EDGE as usize || (w as u64) * (h as u64) > MAX_DECODE_PIXELS
    {
        return Err(Error::TooLarge(format!("图片 {w}×{h}，超过上限")));
    }
    let alpha = !matches!(
        CGImage::alpha_info(Some(image)),
        CGImageAlphaInfo::None | CGImageAlphaInfo::NoneSkipLast | CGImageAlphaInfo::NoneSkipFirst
    );
    let space = CGColorSpace::with_name(Some(kCGColorSpaceSRGB_ref())).ok_or_else(failed)?;
    let mut pixels = vec![0u8; w * h * 4];
    let info = if alpha {
        CGImageAlphaInfo::PremultipliedLast
    } else {
        CGImageAlphaInfo::NoneSkipLast
    };
    {
        // SAFETY: pixels 有 w×h×4 字节、行跨度 w×4，8 位 RGBA 与 sRGB 色彩空间和 alpha 布局匹配；
        // 上下文在这个块里用完就释放，之后才读写 pixels。
        let context: CFRetained<CGContext> = unsafe {
            CGBitmapContextCreate(
                pixels.as_mut_ptr().cast::<c_void>(),
                w,
                h,
                8,
                w * 4,
                Some(&space),
                info.0,
            )
        }
        .ok_or_else(failed)?;
        CGContext::set_interpolation_quality(Some(&context), CGInterpolationQuality::None);
        let rect = CGRect::new(CGPoint::ZERO, CGSize::new(w as f64, h as f64));
        CGContext::draw_image(Some(&context), rect, Some(image));
    }
    if alpha {
        for p in pixels.as_chunks_mut::<4>().0 {
            let a = u32::from(p[3]);
            if a != 0 && a != 255 {
                for c in &mut p[..3] {
                    *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
    } else {
        for p in pixels.as_chunks_mut::<4>().0 {
            p[3] = 255;
        }
    }
    RgbaImage::from_raw(w as u32, h as u32, pixels).ok_or_else(failed)
}

#[allow(non_snake_case)]
fn kCGColorSpaceSRGB_ref() -> &'static objc2_core_foundation::CFString {
    // SAFETY: 系统常量，进程内一直有效。
    unsafe { kCGColorSpaceSRGB }
}

#[cfg(feature = "samples")]
pub(crate) use samples::{encode_heic, encode_p3_jpeg};

#[cfg(feature = "samples")]
mod samples {
    use std::ffi::c_void;

    use objc2_core_foundation::{CFDictionary, CFMutableData, CFNumber, CFString, CFType};
    use objc2_core_graphics::{
        CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace, CGImageAlphaInfo,
        kCGColorSpaceDisplayP3, kCGColorSpaceSRGB,
    };
    use objc2_image_io::{
        CGImageDestination, kCGImageDestinationLossyCompressionQuality, kCGImagePropertyOrientation,
    };

    use crate::bitmap::RgbaImage;

    /// 把不透明的 RGBA 按 `space` 解释，编成 `uti`，带方向标记和质量。
    fn encode(
        img: &RgbaImage,
        space: &CFString,
        uti: &str,
        orientation: Option<i32>,
    ) -> Option<Vec<u8>> {
        let (w, h) = (img.width() as usize, img.height() as usize);
        let space = CGColorSpace::with_name(Some(space))?;
        let mut pixels = img.as_raw().clone();
        // SAFETY: pixels 有 w×h×4 字节、行跨度 w×4，8 位 RGBX 与 RGB 色彩空间匹配；
        // 位图上下文和由它生成的 CGImage 都在 pixels 释放之前用完（CGImage 会复制像素）。
        let context = unsafe {
            CGBitmapContextCreate(
                pixels.as_mut_ptr().cast::<c_void>(),
                w,
                h,
                8,
                w * 4,
                Some(&space),
                CGImageAlphaInfo::NoneSkipLast.0,
            )
        }?;
        let image = CGBitmapContextCreateImage(Some(&context))?;
        let out = CFMutableData::new(None, 0)?;
        let quality = CFNumber::new_f64(0.92);
        let orient = CFNumber::new_i32(orientation.unwrap_or(1));
        // SAFETY: 系统常量，进程内一直有效。
        let (k_quality, k_orient) = unsafe {
            (
                kCGImageDestinationLossyCompressionQuality,
                kCGImagePropertyOrientation,
            )
        };
        let keys: Vec<&CFString> = vec![k_quality, k_orient];
        let values: Vec<&CFType> = vec![quality.as_ref(), orient.as_ref()];
        let props = CFDictionary::<CFString, CFType>::from_slices(&keys, &values);
        let uti = CFString::from_str(uti);
        // SAFETY: 属性字典的键是 CFString、值是 CFNumber，符合 ImageIO 的要求；out 在 finalize 后才读。
        unsafe {
            let dest = CGImageDestination::with_data(&out, &uti, 1, None)?;
            dest.add_image(&image, Some(props.as_opaque()));
            if !dest.finalize() {
                return None;
            }
        }
        drop(context);
        Some(out.to_vec())
    }

    /// 经 ImageIO 编 HEIC（sRGB），写方向标记。
    pub(crate) fn encode_heic(img: &RgbaImage, orientation: i32) -> Option<Vec<u8>> {
        // SAFETY: 系统常量，进程内一直有效。
        encode(
            img,
            unsafe { kCGColorSpaceSRGB },
            "public.heic",
            Some(orientation),
        )
    }

    /// 像素按 Display P3 解释，编成带 ICC 的 JPEG。
    pub(crate) fn encode_p3_jpeg(img: &RgbaImage) -> Option<Vec<u8>> {
        // SAFETY: 系统常量，进程内一直有效。
        encode(img, unsafe { kCGColorSpaceDisplayP3 }, "public.jpeg", None)
    }
}

/// 生成样本核对：从系统属性字典独立读宽高、方向和 GPS。
#[cfg(feature = "samples")]
pub(crate) fn metadata_properties(bytes: &[u8]) -> Option<(u32, u32, u32, bool, bool)> {
    // SAFETY: 这些是 CoreFoundation / ImageIO 的 C ABI；只传本函数中仍存活的对象，
    // Copy 返回值由本函数释放，字典里的 Get 返回值只在字典活着时访问。
    unsafe extern "C" {
        fn CGImageSourceCopyPropertiesAtIndex(
            source: *const c_void,
            index: usize,
            options: *const c_void,
        ) -> *const c_void;
        fn CFDictionaryGetValue(dict: *const c_void, key: *const c_void) -> *const c_void;
        fn CFGetTypeID(value: *const c_void) -> usize;
        fn CFNumberGetTypeID() -> usize;
        fn CFNumberGetValue(number: *const c_void, kind: isize, value: *mut c_void) -> u8;
        fn CFRelease(value: *const c_void);
    }
    objc2::rc::autoreleasepool(|_| {
        let data = CFData::from_bytes(bytes);
        // SAFETY: data 活到 source 释放；无选项。
        let source = unsafe { CGImageSource::with_data(&data, None) }?;
        // SAFETY: source 有效；主图编号由 ImageIO 给出。
        let dict = unsafe {
            CGImageSourceCopyPropertiesAtIndex(
                std::ptr::from_ref(&*source).cast(),
                source.primary_image_index(),
                std::ptr::null(),
            )
        };
        if dict.is_null() {
            return None;
        }
        let get = |name: &str| {
            let key = CFString::from_str(name);
            // SAFETY: dict、key 在调用中有效，结果借用 dict。
            unsafe { CFDictionaryGetValue(dict, std::ptr::from_ref(&*key).cast()) }
        };
        let number = |name: &str| -> Option<u32> {
            let v = get(name);
            // SAFETY: 非空的 v 是字典里的 CF 对象；只有 CFNumber 才按数字读取。
            unsafe {
                if v.is_null() || CFGetTypeID(v) != CFNumberGetTypeID() {
                    return None;
                }
                let mut n = 0i64;
                // 4 = kCFNumberSInt64Type；n 的类型、大小匹配。
                if CFNumberGetValue(v, 4, std::ptr::from_mut(&mut n).cast()) == 0 {
                    return None;
                }
                u32::try_from(n).ok()
            }
        };
        let present = |group: &str, name: &str| {
            let dict = get(group);
            if dict.is_null() {
                return false;
            }
            let key = CFString::from_str(name);
            // SAFETY: ImageIO 的 TIFF、Exif 属性为字典；借用仍有效。
            unsafe { !CFDictionaryGetValue(dict, std::ptr::from_ref(&*key).cast()).is_null() }
        };
        let identity = ["Make", "Model"].iter().any(|name| present("{TIFF}", name))
            || ["BodySerialNumber", "LensSerialNumber", "CameraOwnerName"]
                .iter()
                .any(|name| present("{Exif}", name))
            || ["SerialNumber", "LensSerialNumber"]
                .iter()
                .any(|name| present("{ExifAux}", name));
        let result = number("PixelWidth")
            .zip(number("PixelHeight"))
            .map(|(w, h)| {
                (
                    w,
                    h,
                    number("Orientation").unwrap_or(1),
                    !get("{GPS}").is_null(),
                    identity,
                )
            });
        // SAFETY: Copy 返回非空拥有的字典，所有借用已结束。
        unsafe {
            CFRelease(dict);
        }
        result
    })
}
