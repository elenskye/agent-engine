//! 生成样本（进 Git 的是生成它们的代码，`samples/out/` 不进）：位图一份（`raster`）、SVG 一份（`svg`）。

use std::path::{Path, PathBuf};

mod codes;
mod ocr;
mod raster;
mod svg;
mod tables;

pub use codes::BARS;
pub use ocr::VERTICAL_COLUMNS;
pub use tables::{PLAIN, RULED};

/// 全部生成样本：（文件名，字节）。
pub fn generate() -> Vec<(String, Vec<u8>)> {
    let mut all = raster::generate();
    all.extend(svg::generate());
    all.extend(ocr::generate());
    all
}

/// 把全部生成样本写进 `dir`，交回写了哪些。
pub fn write_all(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    std::fs::create_dir_all(dir)?;
    generate()
        .into_iter()
        .map(|(name, bytes)| {
            let path = dir.join(name);
            std::fs::write(&path, bytes)?;
            Ok(path)
        })
        .collect()
}

/// 生成样本测试的独立系统读回（宽、高、方向、有无 GPS、有无设备或所有者信息）。
#[cfg(target_os = "macos")]
pub fn imageio_metadata(bytes: &[u8]) -> Option<(u32, u32, u32, bool, bool)> {
    crate::sys::imageio::metadata_properties(bytes)
}
