use std::fs::{File, TryLockError};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

use engine_core::Cancel;

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{NSObject, NSObjectProtocol};
use objc2::{AnyThread, msg_send, sel};
use objc2_core_foundation::{CFData, CFMutableData, CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGBitmapInfo, CGColorRenderingIntent,
    CGColorSpace, CGContext, CGDataProvider, CGImage, CGImageAlphaInfo,
};
use objc2_foundation::{NSArray, NSData, NSDictionary, NSError, NSRange, NSString};
use objc2_vision::{
    VNBarcodeObservation, VNDetectBarcodesRequest, VNImageRequestHandler, VNRecognizeTextRequest,
    VNRecognizedTextObservation, VNRectangleObservation, VNRequest, VNRequestTextRecognitionLevel,
};

use crate::Error;
use crate::vision::barcodes::Found as Barcode;
use crate::vision::{Bounds, Gray, Line, Options, Positions};

/// 排队等识别时，隔这么久看一次轮到没有、取消没有。
const POLL: Duration = Duration::from_millis(50);

pub(super) fn gray_image(gray: &Gray<'_>, tile: bool) -> Result<CFRetained<CGImage>, Error> {
    let bad = || Error::BadArgs("灰度位图尺寸、行跨度或数据长度不正确。".into());
    let width = gray.width as usize;
    let height = gray.height as usize;
    if width == 0 || height == 0 || gray.stride < width {
        return Err(bad());
    }
    let space = CGColorSpace::new_device_gray().ok_or_else(bad)?;
    // provider 持有像素副本，Vision 即使保留 CGImage 也不会访问已释放的借用内存。
    // 切块直接从原图偏移及 stride 逐行复制到系统缓冲，仅占块内像素的空间。
    let (provider, stride) = if tile {
        let data = CFMutableData::new(None, (width * height) as isize).ok_or_else(bad)?;
        for row in 0..height {
            let start = row * gray.stride;
            let pixels = &gray.pixels[start..start + width];
            // SAFETY: pixels 是有效切片，CFDataAppendBytes 复制这行的像素；提交后不再修改 data。
            unsafe { CFMutableData::append_bytes(Some(&data), pixels.as_ptr(), width as isize) };
        }
        (CGDataProvider::with_cf_data(Some(&data)), width)
    } else {
        let len = gray.stride.checked_mul(height).ok_or_else(bad)?;
        let pixels = gray.pixels.get(..len).ok_or_else(bad)?;
        // SAFETY: pixels 是有效切片，长度不超过 isize::MAX；CFDataCreate 复制字节。
        let data = unsafe { CFData::new(None, pixels.as_ptr(), len as isize) }.ok_or_else(bad)?;
        (CGDataProvider::with_cf_data(Some(&data)), gray.stride)
    };
    let provider = provider.ok_or_else(bad)?;
    // SAFETY: 数据长度与位图布局匹配，默认 decode 为 null；provider 持有数据。
    unsafe {
        CGImage::new(
            width,
            height,
            8,
            8,
            stride,
            Some(&space),
            CGBitmapInfo(CGImageAlphaInfo::None.0),
            Some(&provider),
            null(),
            true,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }
    .ok_or_else(bad)
}

pub(crate) fn recognize(
    gray: &Gray<'_>,
    options: &Options,
    tile: bool,
    cancel: &Cancel,
) -> Result<Vec<Line>, Error> {
    autoreleasepool(|_| {
        let image = gray_image(gray, tile)?;
        let observations = request(&image, options, cancel)?;
        let mut lines = Vec::new();
        for observation in observations.iter() {
            let Some(candidate) = observation.topCandidates(1).firstObject() else {
                continue;
            };
            let text = candidate.string().to_string();
            if text.trim().is_empty() {
                continue;
            }
            // SAFETY: Vision 已经完成请求，observation 是请求结果里的有效对象。
            let visual = unsafe { observation.boundingBox() };
            // SAFETY: 同上，四角是结果里存好的值。
            let quad = unsafe {
                [
                    observation.topLeft(),
                    observation.topRight(),
                    observation.bottomRight(),
                    observation.bottomLeft(),
                ]
            }
            .map(|p| (p.x, p.y));
            let bounds = Bounds {
                x: visual.origin.x,
                y: visual.origin.y,
                width: visual.size.width,
                height: visual.size.height,
            };
            let mut spans = Vec::new();
            if !matches!(options.positions, Positions::None) && visual.size.width > 0.0 {
                let mut utf16 = 0;
                let mut previous_end: f64 = 0.0;
                for (position, ch) in text.chars().enumerate() {
                    let length = ch.len_utf16();
                    let range = NSRange::new(utf16, length);
                    utf16 += length;
                    if ch.is_whitespace() {
                        continue;
                    }
                    // SAFETY: UTF-16 范围来自 candidate 自己的字符串，错误出参可为空。
                    let rect: Option<Retained<VNRectangleObservation>> = unsafe {
                        msg_send![&*candidate, boundingBoxForRange: range, error: null_mut::<*mut NSError>()]
                    };
                    let Some(rect) = rect else {
                        continue;
                    };
                    // SAFETY: rect 是 Vision 为该字符串范围返回的观察对象。
                    let rect = unsafe { rect.boundingBox() };
                    if rect.size.width <= 0.0 {
                        continue;
                    }
                    let start = (rect.origin.x - visual.origin.x) / visual.size.width;
                    let end = start + rect.size.width / visual.size.width;
                    // Vision 有时只给词框。查找可接受相邻字符共用同一框，写入文字层仍要求独立字框。
                    if spans.last().is_some_and(|&(left, right)| {
                        let shared_word = matches!(options.positions, Positions::Search)
                            && position == spans.len()
                            && (start, end) == (left, right);
                        start <= left && !shared_word
                    }) {
                        spans.clear();
                        break;
                    }
                    let missing = position - spans.len();
                    let step = (start - previous_end).max(0.0001) / missing.max(1) as f64;
                    for _ in 0..missing {
                        spans.push((previous_end, previous_end + step));
                        previous_end += step;
                    }
                    spans.push((start, end));
                    previous_end = end;
                }
                if !spans.is_empty() {
                    let missing = text.chars().count() - spans.len();
                    let step = (1.0 - previous_end).max(0.0001) / missing.max(1) as f64;
                    for _ in 0..missing {
                        spans.push((previous_end, previous_end + step));
                        previous_end += step;
                    }
                }
                // 插补的空格、行尾的字可能退回去或超出行框，收成从左到右、都在框里。
                let mut left = 0.0;
                for (start, end) in &mut spans {
                    *start = start.clamp(left, 1.0);
                    *end = end.clamp(*start, 1.0);
                    left = *start;
                }
            }
            lines.push(Line {
                text,
                confidence: candidate.confidence(),
                bounds,
                spans,
                place: bounds,
                quad: Some(quad),
            });
        }
        Ok(lines)
    })
}

pub(crate) fn warm_up(options: &Options) -> Result<(), Error> {
    autoreleasepool(|_| {
        let space = CGColorSpace::new_device_gray().ok_or(Error::Internal)?;
        // SAFETY: 空指针让 CoreGraphics 分配位图和选取行跨度，8 位灰度无 alpha。
        let bitmap = unsafe {
            CGBitmapContextCreate(
                null_mut(),
                150,
                64,
                8,
                0,
                Some(&space),
                CGImageAlphaInfo::None.0,
            )
        }
        .ok_or(Error::Internal)?;
        CGContext::set_gray_fill_color(Some(&bitmap), 1.0, 1.0);
        CGContext::fill_rect(
            Some(&bitmap),
            CGRect::new(CGPoint::ZERO, CGSize::new(150.0, 64.0)),
        );
        CGContext::set_gray_fill_color(Some(&bitmap), 0.0, 1.0);
        // 画一行字，让 Vision 实际走到文字识别，加载模型。
        let glyphs = [
            " ###   ###  #### ",
            "#   # #   # #   #",
            "#   # #     #   #",
            "#   # #     #### ",
            "#   # #     # #  ",
            "#   # #   # #  # ",
            " ###   ###  #   #",
        ];
        for (row, glyphs) in glyphs.iter().rev().enumerate() {
            for (column, pixel) in glyphs.bytes().enumerate() {
                if pixel == b'#' {
                    CGContext::fill_rect(
                        Some(&bitmap),
                        CGRect::new(
                            CGPoint::new(16.0 + column as f64 * 6.0, 16.0 + row as f64 * 5.0),
                            CGSize::new(6.0, 5.0),
                        ),
                    );
                }
            }
        }
        let image = CGBitmapContextCreateImage(Some(&bitmap)).ok_or(Error::Internal)?;
        request(&image, options, &Cancel::new())?;
        Ok(())
    })
}

/// 认一次。系统把编好的模型按程序名存一份、按签名标识认主人：同名、标识不同的程序跑过就把它换掉，这个进程已经
/// 打开的那份从此报 `CRImageReaderError 1`，重建请求、等一等都没用，改用 CPU（另一份模型）多半认得了。
/// `engine` 命令装的时候签成固定的标识（`scripts/install.sh`），几个版本同时用也不会互相换。
fn request(
    image: &CGImage,
    options: &Options,
    cancel: &Cancel,
) -> Result<Retained<NSArray<VNRecognizedTextObservation>>, Error> {
    let _turn = machine_turn(cancel)?;
    perform(image, options, false).or_else(|_| {
        cancel.check()?;
        perform(image, options, true)
    })
}

fn perform(
    image: &CGImage,
    options: &Options,
    cpu: bool,
) -> Result<Retained<NSArray<VNRecognizedTextObservation>>, Error> {
    let request = VNRecognizeTextRequest::new();
    let languages: Retained<NSArray<NSString>> = options
        .languages
        .iter()
        .map(|language| NSString::from_str(language))
        .collect();
    request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
    request.setUsesLanguageCorrection(true);
    request.setRecognitionLanguages(&languages);
    if options.languages.len() > 1 && objc2::available!(macos = 13.0) {
        request.setAutomaticallyDetectsLanguage(true);
    }
    if cpu {
        // SAFETY: 只改新建的这个请求自己的开关。
        #[allow(deprecated)]
        unsafe {
            request.setUsesCPUOnly(true)
        };
    }
    // SAFETY: 图像在同步请求结束前有效且不写入，图像选项为空。
    let handler = unsafe {
        VNImageRequestHandler::initWithCGImage_options(
            VNImageRequestHandler::alloc(),
            image,
            &NSDictionary::new(),
        )
    };
    let requests = NSArray::<VNRequest>::from_slice(&[&request]);
    handler
        .performRequests_error(&requests)
        .map_err(|_| Error::OcrFailed)?;
    request.results().ok_or(Error::OcrFailed)
}

/// 认一块里的条码、二维码。
pub(crate) fn barcodes(gray: &Gray<'_>, cancel: &Cancel) -> Result<Vec<Barcode>, Error> {
    autoreleasepool(|_| {
        let image = gray_image(gray, true)?;
        let _turn = machine_turn(cancel)?;
        // SAFETY: 新建请求，没有别的前提。
        let request = unsafe { VNDetectBarcodesRequest::new() };
        // SAFETY: 图像在同步请求结束前有效且不写入，图像选项为空。
        let handler = unsafe {
            VNImageRequestHandler::initWithCGImage_options(
                VNImageRequestHandler::alloc(),
                &image,
                &NSDictionary::new(),
            )
        };
        let requests = NSArray::<VNRequest>::from_slice(&[&request]);
        handler
            .performRequests_error(&requests)
            .map_err(|_| Error::OcrFailed)?;
        // SAFETY: 请求已经同步跑完，结果不再变。
        let found = unsafe { request.results() }.ok_or(Error::OcrFailed)?;
        Ok(found.iter().map(|code| barcode(&code)).collect())
    })
}

fn barcode(code: &VNBarcodeObservation) -> Barcode {
    // SAFETY: code 是跑完的请求交回的有效对象，下面读的都是它存好的值。
    let (kind, text, quad, confidence) = unsafe {
        (
            code.symbology().to_string(),
            code.payloadStringValue().map(|text| text.to_string()),
            [
                code.topLeft(),
                code.topRight(),
                code.bottomRight(),
                code.bottomLeft(),
            ],
            code.confidence(),
        )
    };
    let (mut raw, mut version) = (None, None);
    // SAFETY: barcodeDescriptor 交回 CIBarcodeDescriptor 或空，它是 NSObject 的子类。
    let descriptor: Option<Retained<NSObject>> = unsafe { msg_send![code, barcodeDescriptor] };
    if let Some(descriptor) = descriptor {
        if descriptor.respondsToSelector(sel!(errorCorrectedPayload)) {
            // SAFETY: 刚问过有这个方法；四种描述里它都交回 NSData。
            let data: Option<Retained<NSData>> =
                unsafe { msg_send![&*descriptor, errorCorrectedPayload] };
            raw = data.map(|data| data.to_vec());
        }
        if descriptor.respondsToSelector(sel!(symbolVersion)) {
            // SAFETY: 刚问过有这个方法；只有 CIQRCodeDescriptor 有，交回 NSInteger。
            let number: isize = unsafe { msg_send![&*descriptor, symbolVersion] };
            version = u32::try_from(number).ok();
        }
    }
    Barcode {
        kind: symbology(&kind),
        text,
        raw,
        version,
        quad: quad.map(|p| (p.x, p.y)),
        confidence,
    }
}

/// 系统的码制名换成通行的叫法。
fn symbology(name: &str) -> &'static str {
    match name.strip_prefix("VNBarcodeSymbology").unwrap_or(name) {
        "QR" => "QR",
        "MicroQR" => "Micro QR",
        "Aztec" => "Aztec",
        "DataMatrix" => "Data Matrix",
        "PDF417" => "PDF417",
        "MicroPDF417" => "Micro PDF417",
        "EAN8" => "EAN-8",
        "EAN13" => "EAN-13",
        "UPCE" => "UPC-E",
        "Code39" | "Code39Checksum" | "Code39FullASCII" | "Code39FullASCIIChecksum" => "Code 39",
        "Code93" | "Code93i" => "Code 93",
        "Code128" => "Code 128",
        "I2of5" | "I2of5Checksum" => "ITF",
        "ITF14" => "ITF-14",
        "Codabar" => "Codabar",
        "GS1DataBar" => "GS1 DataBar",
        "GS1DataBarExpanded" => "GS1 DataBar Expanded",
        "GS1DataBarLimited" => "GS1 DataBar Limited",
        "MSIPlessey" => "MSI Plessey",
        _ => "未知码制",
    }
}

/// 整台机器上同一时刻只识别一页：几个进程同时调 Vision 的文字识别，后来的大多报
/// `CRImageReaderError`。锁在系统临时目录的一个文件上，进程退出时自动放开；拿不到锁文件就照旧识别。
/// 保留 engine-pdf-ocr.lock 文件名，已安装的旧版 PDF 引擎也通过这把锁排队。等的时候照样能取消。
pub(super) fn machine_turn(cancel: &Cancel) -> Result<Option<File>, Error> {
    turn(&std::env::temp_dir().join("engine-pdf-ocr.lock"), cancel)
}

fn turn(path: &Path, cancel: &Cancel) -> Result<Option<File>, Error> {
    let Ok(file) = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
    else {
        return Ok(None);
    };
    cancel.check()?;
    match file.try_lock() {
        Ok(()) => return Ok(Some(file)),
        Err(TryLockError::WouldBlock) => {}
        Err(TryLockError::Error(_)) => return Ok(None),
    }
    // 有人占着：另起一个线程真排进系统的队（隔一会儿试一次的会一直被排着队的插到前面），这边等着、照样能取消。
    // 取消以后那个线程排到了没人收，文件随即关掉，锁就放开了。
    let (sender, receiver) = std::sync::mpsc::channel();
    let waiting = std::thread::Builder::new().spawn(move || {
        let locked = file.lock().is_ok();
        let _ = sender.send(locked.then_some(file));
    });
    if waiting.is_err() {
        return Ok(None);
    }
    loop {
        cancel.check()?;
        match receiver.recv_timeout(POLL) {
            Ok(file) => return Ok(file),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_core_graphics::{CGBitmapContextGetBytesPerRow, CGBitmapContextGetData};

    #[test]
    fn waiting_for_a_turn_can_be_cancelled() {
        let path = std::env::temp_dir().join(format!("engine-image-turn-{}", std::process::id()));
        let held = turn(&path, &Cancel::new()).unwrap().expect("没人占着");
        let cancel = Cancel::new();
        let other = cancel.clone();
        let start = std::time::Instant::now();
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| turn(&path, &cancel).map(|_| ()));
            std::thread::sleep(POLL * 2);
            assert!(!waiting.is_finished());
            other.cancel();
            assert_eq!(waiting.join().unwrap(), Err(Error::Cancelled));
        });
        assert!(start.elapsed() < Duration::from_secs(2));
        // 放开以后下一个马上轮到。
        drop(held);
        assert!(turn(&path, &Cancel::new()).unwrap().is_some());
        let _ = std::fs::remove_file(&path);
    }

    /// 别的进程（旧版）一直阻塞着排队时，也轮得到这边。
    #[test]
    fn a_turn_comes_even_behind_blocking_waiters() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let path = std::env::temp_dir().join(format!("engine-image-fair-{}", std::process::id()));
        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            for _ in 0..3 {
                scope.spawn(|| {
                    while !stop.load(Ordering::Relaxed) {
                        let file = File::options()
                            .create(true)
                            .truncate(false)
                            .write(true)
                            .open(&path)
                            .unwrap();
                        file.lock().unwrap();
                        std::thread::sleep(Duration::from_millis(20));
                    }
                });
            }
            let start = std::time::Instant::now();
            for _ in 0..5 {
                std::thread::sleep(Duration::from_millis(5));
                assert!(turn(&path, &Cancel::new()).unwrap().is_some());
            }
            let took = start.elapsed();
            stop.store(true, Ordering::Relaxed);
            assert!(took < Duration::from_secs(3), "排了 {took:?}");
        });
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn tile_image_copies_only_visible_rows_from_offset() {
        let pixels = [1, 2, 3, 4, 5, 99, 6, 7, 8, 9, 10, 99];
        let image = gray_image(
            &Gray {
                width: 3,
                height: 2,
                stride: 6,
                pixels: &pixels[2..],
            },
            true,
        )
        .unwrap();
        assert_eq!(CGImage::bytes_per_row(Some(&image)), 3);
        let bytes = CGDataProvider::data(CGImage::data_provider(Some(&image)).as_deref())
            .unwrap()
            .to_vec();
        assert_eq!(bytes, [3, 4, 5, 8, 9, 10]);
    }

    #[test]
    fn gray_image_matches_bitmap_context_image() {
        let width = 13;
        let height = 5;
        let space = CGColorSpace::new_device_gray().unwrap();
        // SAFETY: 与 PDF 的 white_bitmap 一样，CoreGraphics 分配并持有 8 位灰度位图。
        let bitmap = unsafe {
            CGBitmapContextCreate(
                null_mut(),
                width,
                height,
                8,
                0,
                Some(&space),
                CGImageAlphaInfo::None.0,
            )
        }
        .unwrap();
        CGContext::set_gray_fill_color(Some(&bitmap), 1.0, 1.0);
        CGContext::fill_rect(
            Some(&bitmap),
            CGRect::new(CGPoint::ZERO, CGSize::new(width as f64, height as f64)),
        );
        CGContext::set_gray_fill_color(Some(&bitmap), 0.0, 1.0);
        CGContext::fill_rect(
            Some(&bitmap),
            CGRect::new(CGPoint::new(2.0, 3.0), CGSize::new(4.0, 2.0)),
        );
        let old = CGBitmapContextCreateImage(Some(&bitmap)).unwrap();
        let stride = CGBitmapContextGetBytesPerRow(Some(&bitmap));
        // SAFETY: 位图在使用这些字节时存活且不写入。
        let pixels = unsafe {
            std::slice::from_raw_parts(
                CGBitmapContextGetData(Some(&bitmap)).cast::<u8>(),
                stride * height,
            )
        };
        let new = gray_image(
            &Gray {
                width: width as u32,
                height: height as u32,
                stride,
                pixels,
            },
            false,
        )
        .unwrap();

        let old = Some(&*old);
        let new = Some(&*new);
        assert_eq!(CGImage::width(old), CGImage::width(new));
        assert_eq!(CGImage::height(old), CGImage::height(new));
        assert_eq!(CGImage::bytes_per_row(old), CGImage::bytes_per_row(new));
        assert_eq!(
            CGImage::bits_per_component(old),
            CGImage::bits_per_component(new)
        );
        assert_eq!(CGImage::bits_per_pixel(old), CGImage::bits_per_pixel(new));
        assert_eq!(CGImage::bitmap_info(old), CGImage::bitmap_info(new));
        assert_eq!(
            CGImage::should_interpolate(old),
            CGImage::should_interpolate(new)
        );
        assert_eq!(
            CGImage::rendering_intent(old),
            CGImage::rendering_intent(new)
        );
        assert_eq!(
            CGColorSpace::model(CGImage::color_space(old).as_deref()),
            CGColorSpace::model(CGImage::color_space(new).as_deref())
        );
        let old_bytes = CGDataProvider::data(CGImage::data_provider(old).as_deref())
            .unwrap()
            .to_vec();
        let new_bytes = CGDataProvider::data(CGImage::data_provider(new).as_deref())
            .unwrap()
            .to_vec();
        assert_eq!(old_bytes, new_bytes);
        assert_eq!(
            &new_bytes[..width],
            &[255, 255, 0, 0, 0, 0, 255, 255, 255, 255, 255, 255, 255]
        );
        assert_eq!(&new_bytes[4 * stride..4 * stride + width], &[255; 13]);
    }
}
