//! 两份集成测试共用的。

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// 编出来的 `engine`，换了个名字：macOS 按程序名存识别模型，和装着的 `engine` 同名会互相换掉，
/// 两边都可能认不了字。
pub fn bin() -> &'static Path {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let built = Path::new(env!("CARGO_BIN_EXE_engine"));
        let name = |tail: &str| {
            built.with_file_name(format!(
                "engine-cli-test{tail}{}",
                std::env::consts::EXE_SUFFIX
            ))
        };
        // 几个测试程序同时来：各自链一份再换名。
        let (own, shared) = (name(&format!("-{}", std::process::id())), name(""));
        std::fs::hard_link(built, &own).expect("链一份测试用的 engine");
        std::fs::rename(&own, &shared).expect("换名");
        let _ = std::fs::remove_file(&own);
        shared
    })
}
