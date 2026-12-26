//! 换包底层（`engine_core::opc`）前后的对拍：样本和真实副本各做几步，每步的结果或错误、交回的整份字节记成一行摘要。
//! 旧版、新版各跑一遍，再比两份输出（手动跑，文件只在本机 `local/`；不写文件名）：
//!
//! ```sh
//! ENGINE_OPC_REAL=$PWD/local/ppt ENGINE_OPC_OUT=/tmp/new.txt cargo test --release -p engine-ppt --features samples --test opc -- --ignored --nocapture
//! ```
#![cfg(feature = "samples")]

use std::path::{Path, PathBuf};

fn fnv(bytes: &[u8]) -> u64 {
    let hash = |h: u64, b: &u8| (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3);
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, hash)
}

fn files(dir: &Path, exts: &[&str], out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            files(&path, exts, out);
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| exts.contains(&e))
        {
            out.push(path);
        }
    }
    out.sort();
}

/// 一份文件的每一步：名字和结果摘要。
type Steps = Vec<(&'static str, String)>;

/// 一份一份跑 `steps`，写成 `第几份 原文件摘要 哪一步 结果摘要`。
fn record(samples: Vec<Vec<u8>>, exts: &[&str], steps: &dyn Fn(&[u8]) -> Steps) {
    let mut paths = vec![];
    if let Some(root) = std::env::var_os("ENGINE_OPC_REAL") {
        files(Path::new(&root), exts, &mut paths);
    }
    let count = (samples.len(), paths.len());
    let real = paths.into_iter().map(|p| std::fs::read(p).unwrap());
    let started = std::time::Instant::now();
    let mut lines = String::new();
    for (i, bytes) in samples.into_iter().chain(real).enumerate() {
        for (step, result) in steps(&bytes) {
            lines += &format!("{i} {:016x} {step} {result}\n", fnv(&bytes));
        }
    }
    println!(
        "样本 {} 份，真实副本 {} 份，{} 步，{:?}",
        count.0,
        count.1,
        lines.lines().count(),
        started.elapsed()
    );
    if let Some(out) = std::env::var_os("ENGINE_OPC_OUT") {
        std::fs::write(out, lines).unwrap();
    }
}

#[test]
#[ignore]
fn digests() {
    use engine_core::Cancel;
    use engine_ppt::{Document, Limits, Open, edit, office, samples};
    use serde_json::{from_value, json};
    let cancel = Cancel::new();
    let limits = Limits::default();
    let made = |bytes: Vec<u8>| format!("{} {:016x}", bytes.len(), fnv(&bytes));
    let steps = |bytes: &[u8]| {
        let doc = match Document::open(bytes.to_vec(), &Open::default()) {
            Ok(doc) => doc,
            Err(e) => return vec![("打开", format!("{e:?}"))],
        };
        let mut out = vec![(
            "打开",
            format!("{:016x}", fnv(format!("{:?}", doc.deck()).as_bytes())),
        )];
        for (name, edits) in [
            ("隐藏页", json!([{"action": "hide_page", "page": 1}])),
            ("复制页", json!([{"action": "copy_page", "page": 1}])),
            ("删页", json!([{"action": "delete_page", "page": 1}])),
            (
                "写备注",
                json!([{"action": "set_notes", "page": 1, "text": "备注"}]),
            ),
        ] {
            let spec = from_value(json!({ "edits": edits })).unwrap();
            let done = edit::edit(bytes, &spec, limits, &cancel);
            out.push((
                name,
                done.map_or_else(|e| e.to_string().replace('\n', " "), |e| made(e.bytes)),
            ));
        }
        let spec = from_value(json!({"name": "x", "pages": [{"layout": "M1/L1"}]})).unwrap();
        let done = edit::create(bytes, &spec, &|_| Err("没有".into()), limits, &cancel);
        out.push((
            "当模板",
            done.map_or_else(|e| e.to_string().replace('\n', " "), |e| made(e.bytes)),
        ));
        out.push((
            "副本",
            office::prepared(bytes, &cancel).map_or_else(|e| format!("{e:?}"), made),
        ));
        out
    };
    let samples = samples::all().into_iter().map(|(_, bytes)| bytes).collect();
    record(samples, &["pptx", "pptm", "potx", "ppsx"], &steps);
}
