//! 守结构上的规矩：核对写出的文件时，读包和路径换算用自己的一份（`src/verify/pkg.rs`），不碰读入、写出共用的底层。

use std::path::{Path, PathBuf};

/// 读入、写出共用的：核对里出现就算违反。
const SHARED: &[&str] = &[
    "engine_core::opc",
    "Document::open(",
    "Package::read(",
    "resolve_target",
    "relative_target",
    "source_of_rels",
    "patch::rels_path",
];

/// 整个文件都是核对的。
fn checkers() -> Vec<PathBuf> {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files: Vec<PathBuf> = std::fs::read_dir(src.join("verify"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    for dir in std::fs::read_dir(&src).unwrap() {
        let check = dir.unwrap().path().join("check.rs");
        if check.exists() {
            files.push(check);
        }
    }
    files
}

/// 去掉注释和测试。
fn code(text: &str) -> String {
    text.split("\nmod tests {")
        .next()
        .unwrap()
        .lines()
        .map(|line| format!("{}\n", line.split("//").next().unwrap()))
        .collect()
}

#[test]
fn checks_read_packages_their_own_way() {
    let files = checkers();
    assert!(files.len() > 10, "{}", files.len());
    for file in files {
        let code = code(&std::fs::read_to_string(&file).unwrap());
        for shared in SHARED {
            assert!(!code.contains(shared), "{} 用了 {shared}", file.display());
        }
    }
    // 核对写在写工具自己文件里的：打开新文件只走核对那条路
    let patch = include_str!("../src/patch.rs");
    let from = patch.find("fn verify_change(").unwrap();
    let body = &patch[from..from + patch[from..].find("\n}\n").unwrap()];
    for shared in SHARED {
        assert!(!body.contains(shared), "verify_change 用了 {shared}");
    }
}
