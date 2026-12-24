//! engine-audio：录音和视频音轨的信息、裁切转码、转写成带时间点的逐字稿、逐字稿的留底和读、找。
//!
//! 默认只有逐字稿、字幕、留底（各平台都能用）；别的按 feature 开（`docs/design.md` §1）。
//! 时间一律相对原媒体的时间线，内部只用 16 kHz 的整数采样帧（§2）。

pub mod backend;
#[cfg(feature = "cloud")]
pub mod cloud;
#[cfg(feature = "decode")]
pub mod decode;
mod error;
pub mod job;
pub mod limits;
#[cfg(feature = "local-sensevoice")]
pub mod local;
pub mod merge;
pub mod pcm;
pub mod plan;
#[cfg(feature = "samples")]
pub mod samples;
pub mod store;
#[cfg(feature = "stream")]
pub mod stream;
#[cfg(all(target_os = "macos", feature = "decode"))]
mod sys;
pub mod time;
#[cfg(feature = "tools")]
pub mod tools;
pub mod transcript;
#[cfg(feature = "decode")]
pub mod vad;

pub use engine_core::{Cancel, Cancelled};
pub use error::Error;

/// 本引擎的版本（和整个仓库同一个）。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    #[test]
    fn version_matches_manifest() {
        assert_eq!(super::VERSION, "1.7.1");
    }
}
