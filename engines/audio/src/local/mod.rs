//! 本机转写：安装位置、可用性检查和 SenseVoice 后端。

use std::path::{Path, PathBuf};

use crate::Error;

mod sensevoice;
pub use sensevoice::SenseVoice;

#[cfg(any(target_os = "macos", test))]
const SHERPA_VERSION: &str = "2.0.4";
#[cfg(any(target_os = "macos", test))]
pub(crate) const LIBRARY: &str = "lib/libsherpa-onnx-c-api.dylib";
#[cfg(any(target_os = "macos", test))]
pub(crate) const MODEL: &str = "sensevoice/model.int8.onnx";
#[cfg(any(target_os = "macos", test))]
pub(crate) const TOKENS: &str = "sensevoice/tokens.txt";
#[cfg(not(target_os = "macos"))]
const UNSUPPORTED: Error = Error::Unsupported("本机转写只在 macOS 上能用。");

/// 本机库和模型的安装目录。
pub fn dir() -> PathBuf {
    std::env::var_os("ENGINE_AUDIO_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::home_dir()
                .unwrap_or_default()
                .join(".local/share/engine/audio")
        })
}

#[cfg(any(target_os = "macos", test))]
fn check_files(dir: &Path) -> Result<(), Error> {
    for (file, reason) in [
        (LIBRARY, "缺少 sherpa-onnx 库"),
        ("lib/libonnxruntime.dylib", "缺少 ONNX Runtime 库"),
        (MODEL, "缺少 SenseVoice 模型"),
        (TOKENS, "缺少 SenseVoice 词表"),
    ] {
        if !dir.join(file).is_file() {
            return Err(Error::NoLocalModel(reason.into()));
        }
    }
    Ok(())
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn check_version(version: &str) -> Result<(), Error> {
    if version == SHERPA_VERSION {
        Ok(())
    } else {
        Err(Error::NoLocalModel(format!(
            "需要 sherpa-onnx {SHERPA_VERSION}"
        )))
    }
}

/// 检查安装的文件和原生库版本，不载入模型。
pub fn check(dir: &Path) -> Result<(), Error> {
    #[cfg(target_os = "macos")]
    {
        check_files(dir)?;
        crate::sys::sherpa::check(&dir.join(LIBRARY))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = dir;
        Err(UNSUPPORTED)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_files_and_wrong_version() {
        let dir = tempfile::tempdir().unwrap();
        for file in [LIBRARY, "lib/libonnxruntime.dylib", MODEL, TOKENS] {
            assert!(matches!(
                check_files(dir.path()),
                Err(Error::NoLocalModel(_))
            ));
            let path = dir.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, []).unwrap();
        }
        check_files(dir.path()).unwrap();
        assert!(matches!(
            check_version("2.0.3"),
            Err(Error::NoLocalModel(_))
        ));
        assert!(matches!(
            check_version("2.0.4-dev"),
            Err(Error::NoLocalModel(_))
        ));
        check_version("2.0.4").unwrap();
        #[cfg(target_os = "macos")]
        assert!(matches!(check(dir.path()), Err(Error::NoLocalModel(_))));
        #[cfg(not(target_os = "macos"))]
        {
            assert_eq!(check(dir.path()), Err(UNSUPPORTED));
            assert!(matches!(SenseVoice::new(dir.path()), Err(UNSUPPORTED)));
        }
    }
}
