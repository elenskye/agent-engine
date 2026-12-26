//! 换包底层（`engine_core::opc`）前后的对拍：样本和真实副本各做几步，每步的结果或错误、交回的整份字节记成一行摘要。
//! 旧版、新版各跑一遍，再比两份输出（手动跑，文件只在本机 `local/`；不写文件名）：
//!
//! ```sh
//! ENGINE_OPC_REAL=$PWD/local/word ENGINE_OPC_OUT=/tmp/new.txt cargo test --release -p engine-word --features samples --test opc -- --ignored --nocapture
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
    use engine_word::{Document, clean, package::Package, read::ReadOptions, samples};
    let made = |r: engine_word::Result<Vec<u8>>| match r {
        Ok(bytes) => format!("{} {:016x}", bytes.len(), fnv(&bytes)),
        Err(e) => format!("{e:?}"),
    };
    let steps = |bytes: &[u8]| {
        let mut pkg = match Package::read(bytes) {
            Ok(pkg) => pkg,
            Err(e) => return vec![("打开", format!("{e:?}"))],
        };
        let parts: Vec<_> = pkg
            .entries
            .iter()
            .map(|e| (e.name.clone(), fnv(&e.data)))
            .collect();
        let mut out = vec![
            (
                "打开",
                format!("{:016x}", fnv(format!("{parts:?}").as_bytes())),
            ),
            ("原样写", made(pkg.write())),
        ];
        let last = pkg.entries.len() - 1;
        pkg.set("word/new.xml", b"<n/>".to_vec());
        let mut text = pkg.entries[last].data.clone();
        text.push(b'\n');
        let name = pkg.entries[last].name.clone();
        pkg.set(&name, text);
        out.push(("改一件", made(pkg.write())));
        let doc = match Document::open(bytes) {
            Ok(doc) => doc,
            Err(e) => {
                out.push(("读", format!("{e:?}")));
                return out;
            }
        };
        let read = format!("{:?}", doc.read(&ReadOptions::ALL));
        out.push(("读", format!("{:016x}", fnv(read.as_bytes()))));
        out.push((
            "清稿",
            made(clean::run(&doc, &clean::Options::default()).map(|c| c.bytes)),
        ));
        out
    };
    let samples = samples::all()
        .into_iter()
        .map(|(_, p)| p.write().unwrap())
        .collect();
    record(samples, &["docx", "docm", "dotx"], &steps);
}
