//! 生成样本（进 Git 的是生成它们的代码，`samples/out/` 不进）：位图一份（`raster`）、SVG 一份（`svg`）。

use std::path::{Path, PathBuf};

mod raster;
mod svg;

/// 全部生成样本：（文件名，字节）。
pub fn generate() -> Vec<(String, Vec<u8>)> {
    let mut all = raster::generate();
    all.extend(svg::generate());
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
