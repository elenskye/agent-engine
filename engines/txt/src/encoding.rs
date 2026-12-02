//! 编码识别和解码（`docs/design.md` §3.1）：v0.3 起用 engine-core 的（feature `encoding`，engine-core 的
//! `decisions/0008`），规矩、测试都在那边；这里只把它的错误换成本引擎的。
//!
//! 顺序：指定 → BOM → 没有 BOM 的 UTF-16 → 二进制判定 → 合法 UTF-8（含 7 位的 ISO-2022-JP、HZ）
//! → XML 声明的编码 → chardetng 猜。解完统一换行、去掉开头的 BOM，别的一个字不改。

use crate::Error;

pub use engine_core::encoding::Decoded;
pub(crate) use engine_core::encoding::declared;

/// 把字节解成文字。`encoding` 是 WHATWG 的编码名（`gbk`、`big5`、`utf-16le`……），`None` 就自己认。
///
/// 自己认的编码解出来替换符超过 1% 或含 NUL，报 `UnknownEncoding`；指定的照样交回，`replaced` 记着解不出的字数。
pub fn decode(bytes: &[u8], encoding: Option<&str>) -> Result<Decoded, Error> {
    engine_core::encoding::decode(bytes, encoding).map_err(Error::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DetectedBy;

    #[test]
    fn errors_are_ours() {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend(std::iter::repeat_n(0u8, 100));
        assert_eq!(decode(&png, None), Err(Error::NotText));
        assert_eq!(
            decode(b"x", Some("klingon")),
            Err(Error::BadEncodingName("klingon".into()))
        );
        let gbk = encoding_rs::GBK.encode("镇上的人说，今年的雨来得早。").0;
        let d = decode(&gbk, None).unwrap();
        assert_eq!(
            (d.encoding.name.as_str(), d.encoding.by),
            ("GBK", DetectedBy::Guess)
        );
    }
}
