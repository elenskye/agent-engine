//! 样本和 Pith docx-engine 的对照（`tests/fixtures/baseline/`，由 `tools/pith-baseline` 用 Pith c723c11 生成）：
//! 生成的文件、各部件、读进来直接写回的文件都逐字节一样。

#![cfg(feature = "samples")]

use engine_word::package::Package;
use engine_word::{Document, Format, samples, sniff};
use serde_json::Value;
use sha2::{Digest, Sha256};

fn hex(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

fn baseline(name: &str) -> Value {
    let text = match name {
        "sample" => include_str!("fixtures/baseline/sample.json"),
        "real-like" => include_str!("fixtures/baseline/real-like.json"),
        "thesis-like" => include_str!("fixtures/baseline/thesis-like.json"),
        _ => panic!("没有 {name} 的对照"),
    };
    serde_json::from_str(text).unwrap()
}

#[test]
fn samples_match_pith_byte_for_byte() {
    for (name, pkg) in samples::all() {
        let base = baseline(name);
        let bytes = pkg.write().unwrap();
        let parts: Vec<(String, String)> = pkg
            .entries
            .iter()
            .map(|e| (e.name.clone(), hex(&e.data)))
            .collect();
        let want: Vec<(String, String)> = base["parts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                (
                    p[0].as_str().unwrap().to_string(),
                    p[1].as_str().unwrap().to_string(),
                )
            })
            .collect();
        assert_eq!(parts, want, "{name}：部件和 Pith 不一样");
        assert_eq!(
            hex(&bytes),
            base["sha256"],
            "{name}：整份文件和 Pith 不一样"
        );

        let back = Package::read(&bytes).unwrap();
        let again = back.write().unwrap();
        assert_eq!(
            hex(&again),
            base["roundtrip"]["sha256"],
            "{name}：读进来直接写回和 Pith 不一样"
        );
        assert_eq!(again, bytes, "{name}：读进来直接写回应和原文件逐字节一样");
    }
}

#[test]
fn samples_open_as_word() {
    for (name, pkg) in samples::all() {
        let bytes = pkg.write().unwrap();
        assert_eq!(sniff(&bytes), Format::Docx, "{name}");
        let doc = Document::open(&bytes).unwrap_or_else(|e| panic!("{name}：{e}"));
        assert_eq!(doc.main_part(), "word/document.xml");
        assert!(doc.package().changed_parts().is_empty());
    }
}

#[test]
fn thesis_spec_is_the_synthetic_one() {
    let spec: Value = serde_json::from_str(samples::THESIS_SPEC).unwrap();
    assert!(spec["name"].as_str().unwrap().contains("合成"));
    assert_eq!(spec["headings"].as_array().unwrap().len(), 3);
}
