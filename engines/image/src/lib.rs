//! engine-image：读图、整理图、看局部、画 SVG，另给 PDF 和三家 Office 引擎当底层库用。
//!
//! 默认只有 [`sniff`]（按文件头认格式、读尺寸和方向，不解码）；别的按 feature 开（`docs/design.md` §1）：
//! `codecs` 解码、编码、转正、缩放、裁剪、元数据；`svg` 安全检查和栅格化；`vision` 本机文字识别；`tools` 工具包。
//! `codecs`、`svg` 同开时有 [`office`]：给三家 Office 引擎的插图前处理，和它们独立核对用的 [`verify`]（§9）。
//! 图片位置用转正后的像素框（左上原点，§2）；Vision 用归一化框（左下原点）。

mod error;
pub mod limits;
pub mod sniff;

#[cfg(feature = "codecs")]
pub mod bitmap;
#[cfg(feature = "codecs")]
pub mod decode;
#[cfg(feature = "codecs")]
pub mod encode;
#[cfg(feature = "codecs")]
pub mod meta;
#[cfg(feature = "codecs")]
mod png;
#[cfg(feature = "codecs")]
pub mod transform;

#[cfg(feature = "svg")]
pub mod svg;

#[cfg(all(feature = "codecs", feature = "svg"))]
pub mod office;
#[cfg(all(feature = "codecs", feature = "svg"))]
mod pipeline;
#[cfg(all(feature = "codecs", feature = "svg"))]
pub mod verify;

#[cfg(feature = "vision")]
pub mod vision;

#[cfg(feature = "tools")]
pub mod tools;

#[cfg(feature = "samples")]
pub mod samples;

#[cfg(all(target_os = "macos", any(feature = "codecs", feature = "vision")))]
mod sys;

pub use engine_core::{Cancel, Cancelled};
pub use error::Error;

/// 本引擎的版本（和整个仓库同一个）。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    #[test]
    fn version_matches_manifest() {
        assert_eq!(super::VERSION, "1.7.0");
    }
}
