//! 守结构上的规矩：核对（`src/edit/verify.rs`）不许用写入器（`src/edit/write.rs`）的代码，也不用写入器靠的行索引，
//! 只能用找到的几处（`Hit`）、core 的 `decode` 和公开的读法。

/// 写入器的模块和它的东西。核对的代码里出现这些就算违反。
const FORBIDDEN: &[&str] = &[
    "write::",
    "write;",
    "write}",
    "Codec",
    "splice",
    "split_lines",
    "new_rows",
    "main_ending",
    "unencodable",
    "four_bytes",
    "LineIndex",
];

/// 去掉注释和空白，只留代码。
fn code(text: &str) -> String {
    text.lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect::<String>()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

fn violations(source: &str) -> Vec<&'static str> {
    let code = code(source);
    FORBIDDEN
        .iter()
        .copied()
        .filter(|f| code.contains(f))
        .collect()
}

#[test]
fn verify_does_not_use_the_writer() {
    let source = include_str!("../src/edit/verify.rs");
    assert_eq!(violations(source), Vec::<&str>::new());
    // 从父模块只拿 `Hit`（单元测试那块的 `use super::*` 不算）
    let code = code(source);
    let code = code.split("#[cfg(test)]").next().unwrap_or_default();
    for at in code.match_indices("usesuper::").map(|(i, _)| i) {
        assert!(
            code[at..].starts_with("usesuper::Hit;"),
            "{}",
            &code[at..at + 40]
        );
    }
    assert!(!code.contains("crate::edit::"));
}

#[test]
fn the_guard_catches_violations() {
    assert_eq!(violations("use super::write::Codec;"), ["write::", "Codec"]);
    assert_eq!(violations("use super::{Hit, write};"), ["write}"]);
    assert!(violations("// write::splice 只在注释里\nfn rows() {}").is_empty());
}
