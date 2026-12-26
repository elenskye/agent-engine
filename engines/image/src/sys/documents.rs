//! 竖排中文、表格要用的系统识别：找出一列列的字在哪（老接口，各版本系统都有），认出它们、认出表格的格子
//! （macOS 26 的文档识别，经 `documents.swift` 的 C 函数调）。

use engine_core::Cancel;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2::{AnyThread, msg_send};
use objc2_foundation::{NSArray, NSDictionary, NSString};
use objc2_vision::{VNDetectTextRectanglesRequest, VNImageRequestHandler, VNRequest};

use super::vision::{gray_image, machine_turn};
use crate::Error;
use crate::vision::documents::spot::{Found, Strip};
use crate::vision::tables::Found as FoundCell;
use crate::vision::{Bounds, Gray, Options};

/// 找成行的字，只交回框和字数，不认字，几十毫秒。`down` 时把图转 90 度再找：竖着的一列转过去就是一行，
/// 坐标已换回没转的图。`gray` 可以很大，Vision 自己会缩。
pub(crate) fn strips(gray: &Gray<'_>, down: bool, cancel: &Cancel) -> Result<Vec<Strip>, Error> {
    /// `kCGImagePropertyOrientationUp`，和 `Left`：当成要逆时针转 90 度的图看。
    const UP: u32 = 1;
    const LEFT: u32 = 8;
    let orientation = if down { LEFT } else { UP };
    autoreleasepool(|_| {
        let image = gray_image(gray, false)?;
        // SAFETY: 新建一个没有回调的请求，只改它自己的一个开关。
        let request = unsafe {
            let request = VNDetectTextRectanglesRequest::new();
            request.setReportCharacterBoxes(true);
            request
        };
        // SAFETY: 图像在同步请求结束前有效且不写入，方向是合法的 EXIF 值，图像选项为空。
        let handler: Retained<VNImageRequestHandler> = unsafe {
            msg_send![
                VNImageRequestHandler::alloc(),
                initWithCGImage: &*image,
                orientation: orientation,
                options: &*NSDictionary::<NSString, AnyObject>::new()
            ]
        };
        let requests = NSArray::<VNRequest>::from_slice(&[&request]);
        let _turn = machine_turn(cancel)?;
        handler
            .performRequests_error(&requests)
            .map_err(|_| Error::OcrFailed)?;
        // SAFETY: 请求已经完成，结果和字框都是它交回的有效对象。
        let found = unsafe { request.results() }.unwrap_or_default();
        Ok(found
            .iter()
            .map(|one| {
                // SAFETY: 同上。
                let (b, characters) = unsafe { (one.boundingBox(), one.characterBoxes()) };
                Strip {
                    bounds: if down {
                        Bounds {
                            x: b.origin.y,
                            y: 1.0 - b.origin.x - b.size.width,
                            width: b.size.height,
                            height: b.size.width,
                        }
                    } else {
                        Bounds {
                            x: b.origin.x,
                            y: b.origin.y,
                            width: b.size.width,
                            height: b.size.height,
                        }
                    },
                    characters: characters.map_or(0, |c| c.count()),
                }
            })
            .collect())
    })
}

/// 这个系统、这次编译能不能用文档识别（竖排、表格）。
pub(crate) fn available() -> bool {
    #[cfg(documents_shim)]
    {
        shim::available()
    }
    #[cfg(not(documents_shim))]
    {
        false
    }
}

/// 整张图用文档识别认一遍，交回全部行（横的竖的都有）。新装的程序第一次调要等系统编译模型，
/// 可能二十秒，等的时候照样能取消。
pub(crate) fn recognize(
    gray: &Gray<'_>,
    options: &Options,
    cancel: &Cancel,
) -> Result<Vec<Found>, Error> {
    #[cfg(documents_shim)]
    {
        shim::recognize(gray, options, cancel)
    }
    #[cfg(not(documents_shim))]
    {
        let _ = (gray, options, cancel);
        Err(Error::Unsupported("这次编译没带竖排识别。"))
    }
}

/// 整张图用文档识别认一遍，只要各张表的格子；同一张表的挨着，从上到下、从左到右。等的时候同上。
pub(crate) fn tables(
    gray: &Gray<'_>,
    options: &Options,
    cancel: &Cancel,
) -> Result<Vec<FoundCell>, Error> {
    #[cfg(documents_shim)]
    {
        shim::tables(gray, options, cancel)
    }
    #[cfg(not(documents_shim))]
    {
        let _ = (gray, options, cancel);
        Err(Error::Unsupported("这次编译没带表格识别。"))
    }
}

#[cfg(documents_shim)]
mod shim {
    use std::ffi::{CString, c_char, c_void};
    use std::fs::File;

    use super::*;

    // 和 documents.swift 的 `@_cdecl` 函数逐个对应。
    unsafe extern "C" {
        fn engine_image_documents_available() -> bool;
        fn engine_image_documents_read(
            image: *const c_void,
            languages: *const c_char,
            context: *mut c_void,
            cancelled: extern "C" fn(*mut c_void) -> bool,
            emit: unsafe extern "C" fn(
                *mut c_void,
                *const u8,
                isize,
                f32,
                *const f64,
                *const f64,
                isize,
            ),
            turn: *mut c_void,
            release: unsafe extern "C" fn(*mut c_void),
        ) -> i32;
        fn engine_image_documents_tables(
            image: *const c_void,
            languages: *const c_char,
            context: *mut c_void,
            cancelled: extern "C" fn(*mut c_void) -> bool,
            emit: unsafe extern "C" fn(
                *mut c_void,
                *const isize,
                *const u8,
                isize,
                f32,
                *const f64,
            ),
            turn: *mut c_void,
            release: unsafe extern "C" fn(*mut c_void),
        ) -> i32;
    }

    /// `cancel` 放在最前面、按 C 的布局，`cancelled` 不管收的是哪种都读得到。
    #[repr(C)]
    struct Context<'a, T> {
        cancel: &'a Cancel,
        found: Vec<T>,
    }

    extern "C" fn cancelled(context: *mut c_void) -> bool {
        // SAFETY: context 是 `perform` 栈上的 Context（`repr(C)`，第一个字段是 `&Cancel`），垫片只在那次调用
        // 返回之前、在同一线程上用它。
        unsafe { *context.cast::<&Cancel>() }.is_cancelled()
    }

    /// SAFETY（调用方，即垫片）：指针和个数照 documents.swift 的 `Emit` 说的给，调用期间有效。
    unsafe extern "C" fn emit(
        context: *mut c_void,
        text: *const u8,
        len: isize,
        confidence: f32,
        corners: *const f64,
        boxes: *const f64,
        count: isize,
    ) {
        // SAFETY: context 同 `cancelled`，此时没有别的引用；text 有 len 字节，corners 有 8 个数，
        // boxes 有 count × 4 个数（count 为 0 时不读）。这里当场复制，不留指针。
        let (context, text, corners, boxes) = unsafe {
            (
                &mut *context.cast::<Context<'_, Found>>(),
                std::slice::from_raw_parts(text, len as usize),
                std::slice::from_raw_parts(corners, 8),
                if count == 0 {
                    &[]
                } else {
                    std::slice::from_raw_parts(boxes, count as usize * 4)
                },
            )
        };
        context.found.push(Found {
            text: String::from_utf8_lossy(text).into_owned(),
            confidence,
            corners: std::array::from_fn(|i| (corners[i * 2], corners[i * 2 + 1])),
            characters: boxes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| Bounds {
                    x: b[0],
                    y: b[1],
                    width: b[2],
                    height: b[3],
                })
                .collect(),
        });
    }

    /// SAFETY（调用方，即垫片）：指针和个数照 documents.swift 的 `EmitCell` 说的给，调用期间有效。
    unsafe extern "C" fn emit_cell(
        context: *mut c_void,
        place: *const isize,
        text: *const u8,
        len: isize,
        confidence: f32,
        corners: *const f64,
    ) {
        // SAFETY: context 同 `cancelled`，此时没有别的引用；place 有 5 个数，text 有 len 字节，corners 有 8 个数。
        // 这里当场复制，不留指针。
        let (context, place, text, corners) = unsafe {
            (
                &mut *context.cast::<Context<'_, FoundCell>>(),
                std::slice::from_raw_parts(place, 5),
                std::slice::from_raw_parts(text, len as usize),
                std::slice::from_raw_parts(corners, 8),
            )
        };
        let [table, top, bottom, left, right] = std::array::from_fn(|i| place[i].max(0) as usize);
        context.found.push(FoundCell {
            table,
            rows: top..bottom.max(top) + 1,
            cols: left..right.max(left) + 1,
            text: String::from_utf8_lossy(text).into_owned(),
            confidence,
            corners: std::array::from_fn(|i| (corners[i * 2], corners[i * 2 + 1])),
        });
    }

    /// SAFETY（调用方，即垫片）：turn 是 `perform` 交出去的那个指针，只调一次。
    unsafe extern "C" fn release(turn: *mut c_void) {
        // SAFETY: 指针来自 Box::into_raw，恰好收回一次；File 可以在别的线程上关。
        drop(unsafe { Box::from_raw(turn.cast::<Option<File>>()) });
    }

    pub(super) fn available() -> bool {
        // SAFETY: 没有参数，只查系统版本。
        unsafe { engine_image_documents_available() }
    }

    pub(super) fn recognize(
        gray: &Gray<'_>,
        options: &Options,
        cancel: &Cancel,
    ) -> Result<Vec<Found>, Error> {
        perform(gray, options, cancel, |image, languages, context, turn| {
            // SAFETY: `perform` 保证各指针有效；emit 收的正是它建的 `Context<Found>`。
            unsafe {
                engine_image_documents_read(
                    image, languages, context, cancelled, emit, turn, release,
                )
            }
        })
    }

    pub(super) fn tables(
        gray: &Gray<'_>,
        options: &Options,
        cancel: &Cancel,
    ) -> Result<Vec<FoundCell>, Error> {
        perform(gray, options, cancel, |image, languages, context, turn| {
            // SAFETY: 同上；emit_cell 收的正是 `Context<FoundCell>`。
            unsafe {
                engine_image_documents_tables(
                    image, languages, context, cancelled, emit_cell, turn, release,
                )
            }
        })
    }

    /// 备好图、语言、取消和整机的锁，交给垫片认一遍。`call` 的四个指针依次是：有效的 CGImage（垫片自己再留一份
    /// 引用）、以 0 结尾的语言标记、`Context<T>`（只在这次调用返回之前用）、由 `release` 恰好收回一次的锁。
    fn perform<T>(
        gray: &Gray<'_>,
        options: &Options,
        cancel: &Cancel,
        call: impl FnOnce(*const c_void, *const c_char, *mut c_void, *mut c_void) -> i32,
    ) -> Result<Vec<T>, Error> {
        autoreleasepool(|_| {
            let image = gray_image(gray, false)?;
            let languages = CString::new(options.languages.join(","))
                .map_err(|_| Error::BadArgs("语言标记不合法。".into()))?;
            let mut context = Context {
                cancel,
                found: Vec::<T>::new(),
            };
            // 整机排队的锁交给垫片：取消以后识别还会在后台收尾，真正结束了才放开。
            let turn: Box<Option<File>> = Box::new(machine_turn(cancel)?);
            let status = call(
                (&raw const *image).cast(),
                languages.as_ptr(),
                (&raw mut context).cast(),
                Box::into_raw(turn).cast(),
            );
            match status {
                0 => Ok(context.found),
                1 => Err(Error::Unsupported("竖排、表格识别要 macOS 26。")),
                3 => Err(Error::Cancelled),
                _ => Err(Error::OcrFailed),
            }
        })
    }
}

#[cfg(all(test, documents_shim))]
mod tests {
    use super::*;

    #[test]
    fn cancelling_returns_at_once_and_still_gives_the_turn_back() {
        if !available() {
            return;
        }
        let pixels = vec![255; 400 * 300];
        let gray = Gray {
            width: 400,
            height: 300,
            stride: 400,
            pixels: &pixels,
        };
        let cancel = Cancel::new();
        cancel.cancel();
        let options = Options::default();
        assert_eq!(recognize(&gray, &options, &cancel), Err(Error::Cancelled));
        // 后台那次收尾以后放开整机的锁，下一次才排得上；空白图没有字。
        assert_eq!(recognize(&gray, &options, &Cancel::new()), Ok(Vec::new()));
        assert_eq!(strips(&gray, true, &Cancel::new()), Ok(Vec::new()));
        assert_eq!(strips(&gray, true, &cancel), Err(Error::Cancelled));
        assert_eq!(tables(&gray, &options, &cancel), Err(Error::Cancelled));
        assert_eq!(tables(&gray, &options, &Cancel::new()), Ok(Vec::new()));
    }
}
