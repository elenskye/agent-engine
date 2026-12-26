//! 换包底层（`engine_core::opc`）前后的对拍：样本和真实副本各做几步，每步的结果或错误、交回的整份字节记成一行摘要。
//! 旧版、新版各跑一遍，再比两份输出（手动跑，文件只在本机 `local/`；不写文件名）：
//!
//! ```sh
//! ENGINE_OPC_REAL=$PWD/local/excel ENGINE_OPC_OUT=/tmp/new.txt cargo test --release -p engine-excel --features samples --test opc -- --ignored --nocapture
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
    use engine_excel::edit::{Change, Edit, edit};
    use engine_excel::sheets::{self, SheetEdit};
    use engine_excel::{Book, Open, SheetKind, samples};
    use serde_json::{from_value, json};
    let steps = |bytes: &[u8]| {
        let open = Open::new("a.xlsx");
        let book = match Book::open(bytes, &open) {
            Ok(book) => book,
            Err(e) => return vec![("打开", format!("{e:?}"))],
        };
        let read = |book: &Book| {
            let mut all = fnv(format!("{:?}", book.outline()).as_bytes());
            for s in &book.sheets {
                all = all.rotate_left(1) ^ fnv(format!("{:?}", book.sheet(&s.name)).as_bytes());
            }
            format!("{all:016x}")
        };
        let mut out = vec![("读", read(&book))];
        let Some(first) = book.sheets.iter().find(|s| s.kind == SheetKind::Worksheet) else {
            return out;
        };
        let name = first.name.clone();
        let done = |r: engine_excel::Result<engine_excel::edit::EditResult>| match r {
            Err(e) => format!("{e:?}"),
            Ok(r) => match r.bytes {
                Some(b) => format!("{} {:016x}", b.len(), fnv(&b)),
                None => r.rejected.join("；").replace('\n', " "),
            },
        };
        let change = Change {
            sheet: name.clone(),
            cell: "A1".into(),
            value: "改".into(),
        };
        out.push((
            "改格子",
            done(edit(
                bytes,
                &open,
                &Edit {
                    changes: vec![change],
                    ..Edit::default()
                },
            )),
        ));
        for (step, req) in [
            (
                "复制表",
                json!({"copy": [{"sheet": name, "name": "副本x"}]}),
            ),
            ("加表", json!({"add": [{"name": "新x"}]})),
            ("改名", json!({"rename": [{"sheet": name, "to": "名x"}]})),
            ("删表", json!({"delete": [name]})),
        ] {
            let req: SheetEdit = from_value(req).unwrap();
            out.push((step, done(sheets::edit(bytes, &open, &req))));
        }
        out
    };
    let mut samples: Vec<Vec<u8>> = samples::all().into_iter().map(|s| s.bytes).collect();
    samples.push(samples::big_xlsx(20_000, 20));
    record(samples, &["xlsx", "xlsm"], &steps);
}
