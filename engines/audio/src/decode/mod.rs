//! 顺序解码和裁切。损坏文件在系统报告解码错误时返回错误；系统把截断当作 EOF 时，保留已解出的部分。
use std::{collections::BTreeMap, ops::Range, path::Path};

use crate::{Cancel, Error, pcm::Pcm, time::Frame};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Media {
    pub duration_ms: u64,
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u32,
    pub bitrate: Option<u32>,
    pub video: bool,
    pub tracks: Vec<Track>,
    pub metadata: BTreeMap<String, String>,
    pub chapters: Vec<Chapter>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    pub n: u32,
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u32,
    pub bitrate: Option<u32>,
    pub language: Option<String>,
    pub start_ms: u64,
    pub duration_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chapter {
    pub title: String,
    pub start_ms: u64,
    pub end_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Wav16k,
    M4a,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exported {
    pub frames: Frame,
    pub delay: Frame,
}

#[cfg(target_os = "macos")]
pub(crate) mod mac;
#[cfg(target_os = "macos")]
pub use mac::{export, info, open};

#[cfg(not(target_os = "macos"))]
pub fn info(_: &Path, _: &Cancel) -> Result<Media, Error> {
    Err(Error::Unsupported("解码只在 macOS 上能做。"))
}

#[cfg(not(target_os = "macos"))]
pub fn open(_: &Path, _: u32, _: &Cancel) -> Result<Box<dyn Pcm>, Error> {
    Err(Error::Unsupported("解码只在 macOS 上能做。"))
}

#[cfg(not(target_os = "macos"))]
pub fn export(
    _: &mut dyn Pcm,
    _: Range<Frame>,
    _: Format,
    _: &Path,
    _: &Cancel,
) -> Result<Exported, Error> {
    Err(Error::Unsupported("解码只在 macOS 上能做。"))
}
