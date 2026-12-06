//! 全文字数和 Word 一字不差（v0.4 Phase 7，`src/wordcount.rs`）：规矩样本逐段、各个合成样本整份，
//! 和 2026-12-01 借本机 Word「字数统计」数出来的一样。真实副本的核对在 `tests/real.rs` 的 `real_word_count`。

#![cfg(feature = "samples")]

use engine_word::create::{self, Options};
use engine_word::package::Package;
use engine_word::{samples, wordcount};

fn words(pkg: &Package) -> usize {
    wordcount::document(&Package::read(&pkg.write().unwrap()).unwrap())
        .unwrap()
        .0
}

#[test]
fn each_rule_counts_like_word() {
    let pkg = Package::read(&samples::build_wordcount().write().unwrap()).unwrap();
    let got = wordcount::paragraphs(&pkg).unwrap();
    let cases = samples::wordcount_cases();
    assert_eq!(got.len(), cases.len());
    let bad: Vec<String> = cases
        .iter()
        .zip(&got)
        .filter(|((_, _, want), g)| g.words != *want)
        .map(|((what, _, want), g)| format!("{what}：Word {want}，引擎 {}", g.words))
        .collect();
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn samples_count_like_word() {
    // Word 自己数的（samples/out 里 word_samples 写出的文件）
    for (name, pkg, want) in [
        ("sample", samples::build(), 302),
        ("real-like", samples::build_real_like(), 62),
        ("thesis-like", samples::build_thesis_like(), 181),
        ("polish", samples::build_polish(), 274),
        ("extras", samples::build_extras(), 204),
    ] {
        assert_eq!(words(&pkg), want, "{name}");
    }
    let doc = samples::neutral_doc();
    let made = create::docx(
        &doc,
        &Options {
            media: samples::neutral_media(),
            template: None,
        },
    )
    .unwrap();
    assert_eq!(
        words(&Package::read(&made.bytes).unwrap()),
        382,
        "created-plain"
    );
}

#[test]
fn word_check_reports_the_same_number() {
    use engine_core::call::LocalHost;
    let dir = std::env::temp_dir().join(format!("engine-word-wc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("thesis-like.docx");
    std::fs::write(&file, samples::build_thesis_like().write().unwrap()).unwrap();
    let cancel = engine_word::Cancel::new();
    let host = LocalHost { yes: false };
    let out = engine_word::tools::call(
        "word_check",
        &serde_json::json!({ "file": file, "items": [{ "kind": "word_count", "min": 100 }] }),
        &host.ctx(&cancel),
    )
    .unwrap();
    let item = &out.data["items"][0];
    assert_eq!(item["value"], "181 字");
    assert_eq!(item["ok"], true);
    let _ = std::fs::remove_dir_all(&dir);
}
