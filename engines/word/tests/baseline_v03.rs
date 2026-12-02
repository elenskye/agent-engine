//! v0.3 的对照（`tests/fixtures/baseline/v0.3/`，`tools/old-baseline` 用旧代码生成，Phase 1）自己对得上：
//! 旧代码生成的每份文件，引擎读出的 `outline`、`doc_text`、各部件和 Pith docx-engine 读的逐字段一样；
//! 润色用例存下的 `document.xml` 就是那次改出的文件里的那一份。Phase 3、4 拿这些对照比新代码。

use std::path::{Path, PathBuf};

use engine_word::Document;
use engine_word::package::Package;
use serde_json::Value;
use sha2::{Digest, Sha256};

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/baseline/v0.3")
}

fn hex(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

fn json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn generated_files_read_like_pith() {
    let gen_dir = dir().join("gen");
    let mut names: Vec<PathBuf> = std::fs::read_dir(&gen_dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "docx"))
        .collect();
    names.sort();
    assert_eq!(
        names.len(),
        12,
        "Pith 报告 3 份、Pomelo 回复 6 份、见字如面 3 份"
    );
    for path in names {
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        let bytes = std::fs::read(&path).unwrap();
        let want = json(&gen_dir.join(format!("{name}.out.json")));
        let input = gen_dir.join(format!("{name}.json"));
        assert!(input.exists(), "{name} 没有输入");
        let pkg = Package::read(&bytes).unwrap();
        let parts: Vec<Value> = pkg
            .entries
            .iter()
            .map(|e| serde_json::json!([e.name, hex(&e.data)]))
            .collect();
        assert_eq!(Value::Array(parts), want["parts"], "{name}：部件");
        let doc = Document::open(&bytes).unwrap();
        assert_eq!(doc.text().unwrap(), want["doc_text"], "{name}：doc_text");
        assert_eq!(
            serde_json::to_value(doc.outline().unwrap()).unwrap(),
            want["outline"],
            "{name}：outline"
        );
    }
}

#[test]
fn edit_cases_are_complete() {
    let edit = dir().join("edit");
    let cases = json(&edit.join("cases.json"));
    let cases = cases.as_array().unwrap();
    assert_eq!(cases.len(), 25);
    let (mut ok, mut err) = (0, 0);
    for c in cases {
        let name = c["name"].as_str().unwrap();
        let input = c["input"].as_str().unwrap();
        if let Some(prev) = input.strip_prefix("case:") {
            assert!(cases.iter().any(|x| x["name"] == prev), "{name}");
        } else {
            assert!(edit.join(format!("{input}.docx")).exists(), "{name}");
            assert!(edit.join(format!("{input}.items.json")).exists(), "{name}");
        }
        if let Some(r) = c["result"].get("ok") {
            ok += 1;
            let doc = std::fs::read(edit.join(format!("{name}.document.xml"))).unwrap();
            let sha = r["parts"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p[0] == "word/document.xml")
                .unwrap()[1]
                .clone();
            assert_eq!(sha, hex(&doc), "{name}");
        } else {
            err += 1;
            assert!(c["result"]["err"].is_string(), "{name}");
        }
    }
    assert_eq!((ok, err), (16, 9));
}
