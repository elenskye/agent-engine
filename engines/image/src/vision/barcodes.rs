//! 条码和二维码：Vision 认，长图、大图里的小码切块再认，重复的合并。
//!
//! 内容是图里的数据，只照抄，不打开、不执行。

#[cfg(any(target_os = "macos", test))]
mod find;
#[cfg(target_os = "macos")]
pub(crate) use find::Found;

use super::{Bounds, Gray};
use crate::Error;
use engine_core::Cancel;

/// 一个码。
#[derive(Clone, Debug, PartialEq)]
pub struct Barcode {
    /// 码制，如 `QR`、`EAN-13`。
    pub kind: &'static str,
    pub content: Content,
    pub bounds: Bounds,
    pub confidence: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Text(String),
    /// 不是文字的内容。
    Bytes(Vec<u8>),
    /// 码里的原始码字（还带着模式、长度和填充），拆不出内容。
    Codewords(Vec<u8>),
    /// 认出有码，读不出内容。
    Unreadable,
}

/// 找出图里的条码、二维码，从上到下、从左到右。
pub fn read(gray: &Gray<'_>, cancel: &Cancel) -> Result<Vec<Barcode>, Error> {
    #[cfg(target_os = "macos")]
    {
        find::find(gray, cancel, |tile| {
            crate::sys::vision::barcodes(tile, cancel)
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (gray, cancel);
        Err(Error::Unsupported("本机条码识别只在 macOS 上可用。"))
    }
}
