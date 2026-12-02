//! 排版和 Pith docx-engine 的对照（样本，v0.4.0）：`tests/fixtures/baseline/v0.4/cases.json` 的每个用例，
//! 排出的文件、报告、核对结果和对照逐字节一样（只有格式的规范 Phase 2 起，带结构类要求的 Phase 3 起）。
//! 对照由 `tools/pith-baseline format` 生成。

#![cfg(feature = "samples")]

mod format_cases;

use std::path::Path;

use engine_word::samples;

#[test]
fn formatting_matches_pith_on_samples() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/baseline/v0.4");
    let doc = |name: &str| {
        match name {
            "sample" => samples::build(),
            "real-like" => samples::build_real_like(),
            "thesis-like" => samples::build_thesis_like(),
            _ => panic!("没有样本 {name}"),
        }
        .write()
        .unwrap()
    };
    let t = format_cases::check_all(&dir.join("cases.json"), &dir.join("format"), &doc);
    assert!(t.problems.is_empty(), "{}", t.problems.join("\n"));
    assert_eq!(t.same.len(), 10, "一样的 {:?}", t.same);
}
