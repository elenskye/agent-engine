//! 旧行为的对照（设计稿 §11）。
//!
//! `tests/baseline/` 里是 Pomelo（b35b3f6）`youzi/excel.rs` 的读、`youzi/office.rs` 的表格部分，和 Pith（7405d78）
//! `research/content.rs` 的表格和 CSV，原样复制，只在测试里用、不进库。下面几个空模块是垫片，让它们原来的
//! `use` 不用改。两家原来用 calamine 0.36 / 0.38，这里都用本仓库的 0.38。
//!
//! - 样本：`cargo test --features samples --test baseline` 把旧代码在每份样本上的输出和
//!   `tests/fixtures/baseline/` 比；样本改了就 `ENGINE_EXCEL_BLESS=1` 再跑一遍重存。
//! - 真实副本：`ENGINE_EXCEL_REAL=<目录> cargo test --features samples --test baseline -- --ignored`，
//!   输出只写进 `local/excel/baseline/`（不进 Git）。
#![cfg(feature = "samples")]

#[rustfmt::skip]
#[path = "baseline/shim.rs"]
mod shim;
#[rustfmt::skip]
#[path = "baseline/pomelo_excel.rs"]
mod pomelo_excel;
#[rustfmt::skip]
#[path = "baseline/pomelo_office.rs"]
mod pomelo_office;
#[rustfmt::skip]
#[path = "baseline/pith_content.rs"]
mod pith_content;

mod word {
    pub(crate) use crate::shim::{attr, esc};
}
mod context {
    pub use crate::shim::estimate;
}
mod files {
    pub use crate::shim::decode;
}
mod modules {
    pub mod common {
        pub use crate::shim::{civil_from_days, days_from_civil};
    }
}

use std::path::{Path, PathBuf};

const SOURCES: &str = "来源：Pomelo b35b3f6 youzi/excel.rs、youzi/office.rs；Pith 7405d78 research/content.rs（calamine 0.38）";

/// 旧代码在一份文件上的全部输出。`name` 只用来定扩展名和 CSV 的表名。
fn baseline(name: &str, bytes: &[u8]) -> String {
    let ext = name
        .rsplit_once('.')
        .map_or(String::new(), |(_, e)| e.to_lowercase());
    let mut out = format!("# {name}\n{SOURCES}\n");
    let mut section = |title: &str, body: Result<String, String>| {
        out.push_str(&format!("\n## {title}\n"));
        match body {
            Ok(text) => out.push_str(&text),
            Err(e) => out.push_str(&format!("错误：{e}")),
        }
        out.push('\n');
    };
    if matches!(ext.as_str(), "xlsx" | "xlsm") {
        match pomelo_excel::Book::open(bytes) {
            Ok(book) => {
                section("pomelo excel.rs · outline", Ok(book.outline()));
                let names: Vec<String> = book
                    .outline()
                    .lines()
                    .filter_map(|l| {
                        l.split_once('「')
                            .and_then(|(_, r)| r.rsplit_once('」'))
                            .map(|(n, _)| n.to_string())
                    })
                    .collect();
                for n in names {
                    section(
                        &format!("pomelo excel.rs · read_rows「{n}」"),
                        book.read_rows(&n, 1, 1_048_576, "", i64::MAX / 4)
                            .map(|(_, text, _)| text),
                    );
                    section(
                        &format!("pomelo excel.rs · merged_text「{n}」"),
                        book.merged_text(&n),
                    );
                }
            }
            Err(e) => section("pomelo excel.rs · Book::open", Err(e)),
        }
    }
    let table_ext = if ext == "tsv" {
        "csv".to_string()
    } else {
        ext.clone()
    };
    if pomelo_office::is_table(&table_ext) || ext == "xlsb" {
        let path = temp_file(name, bytes);
        match pomelo_office::read_table(&path, &table_ext) {
            Ok(sheets) => {
                let mut text = String::new();
                for s in &sheets {
                    text.push_str(&format!("### {}（{} 行数据）\n", s.name, s.data_rows()));
                    for r in &s.rows {
                        text.push_str(&serde_json::to_string(r).unwrap());
                        text.push('\n');
                    }
                }
                section(
                    "pomelo office.rs · read_table",
                    Ok(text.trim_end().to_string()),
                );
                section(
                    "pomelo office.rs · table_query rows",
                    pomelo_office::table_query(&sheets, &serde_json::json!({ "view": "rows" })),
                );
            }
            Err(e) => section("pomelo office.rs · read_table", Err(e)),
        }
        let _ = std::fs::remove_file(&path);
    }
    if matches!(ext.as_str(), "csv" | "tsv") {
        let text = pith_content::decode(bytes, None);
        let rows = pith_content::csv_rows(&text);
        section(
            "pith content.rs · decode + csv_rows",
            Ok(rows
                .iter()
                .map(|r| serde_json::to_string(r).unwrap())
                .collect::<Vec<_>>()
                .join("\n")),
        );
        section("pith content.rs · table_text", Ok(pith_table_text(&rows)));
    } else {
        section("pith content.rs · sheet_text", pith_sheet_text(bytes));
    }
    out
}

fn pith_table_text(rows: &[Vec<String>]) -> String {
    // table_text 是私有的：同一个模块里的 sheet_text 用它；CSV 这边照 Pith 的 extract 那样调
    pith_content::table_text_for_baseline(rows)
}

fn pith_sheet_text(bytes: &[u8]) -> Result<String, String> {
    pith_content::sheet_text_for_baseline(bytes)
}

fn temp_file(name: &str, bytes: &[u8]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("engine-excel-baseline-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = Path::new(name).file_name().unwrap();
    let path = dir.join(file);
    std::fs::write(&path, bytes).unwrap();
    path
}

fn saved_name(path: &str) -> String {
    format!("{}.txt", path.replace('/', "__"))
}

/// 样本和借 Excel 转的固定样本。
fn samples() -> Vec<(String, Vec<u8>)> {
    let mut all: Vec<(String, Vec<u8>)> = engine_excel::samples::all()
        .into_iter()
        // 图片不是表格，旧代码不读
        .filter(|s| !s.path.starts_with("images/"))
        .map(|s| (s.path.to_string(), s.bytes))
        .collect();
    let fixed = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/fixed");
    if let Ok(dir) = std::fs::read_dir(&fixed) {
        let mut files: Vec<PathBuf> = dir
            .flatten()
            .map(|e| e.path())
            // .numbers 旧代码读不了，本引擎要借 Numbers 读（手动测试），不算
            .filter(|p| p.extension().is_some_and(|e| e != "md" && e != "numbers"))
            .collect();
        files.sort();
        for p in files {
            all.push((
                format!("fixed/{}", p.file_name().unwrap().to_string_lossy()),
                std::fs::read(&p).unwrap(),
            ));
        }
    }
    all
}

#[test]
fn old_code_on_samples_matches_saved() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/baseline");
    let bless = std::env::var_os("ENGINE_EXCEL_BLESS").is_some();
    let mut wrong = vec![];
    let mut names = vec![];
    for (path, bytes) in samples() {
        let text = baseline(&path, &bytes);
        let file = dir.join(saved_name(&path));
        names.push(saved_name(&path));
        if bless {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&file, &text).unwrap();
        } else if std::fs::read_to_string(&file).ok().as_deref() != Some(text.as_str()) {
            wrong.push(path);
        }
    }
    assert!(
        wrong.is_empty(),
        "旧代码的输出和存的对照不一样（样本改了就 ENGINE_EXCEL_BLESS=1 重存）：{wrong:?}"
    );
    // 存着、但已经没有这份样本的对照
    let stale: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.ends_with(".txt") && !names.contains(n))
        .collect();
    assert!(stale.is_empty(), "多出来的对照：{stale:?}");
}

/// 真实副本上的旧输出，写进 `local/excel/baseline/`。
#[test]
#[ignore]
fn old_code_on_real_copies() {
    let root = PathBuf::from(std::env::var("ENGINE_EXCEL_REAL").expect("ENGINE_EXCEL_REAL=<目录>"));
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/excel/baseline");
    let mut n = 0;
    for path in real_files(&root) {
        let rel = path
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .to_string();
        let bytes = std::fs::read(&path).unwrap();
        let text = std::panic::catch_unwind(|| baseline(&rel, &bytes))
            .unwrap_or_else(|_| format!("# {rel}\n旧代码崩溃了\n"));
        let file = out.join(format!("{rel}.txt"));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, text).unwrap();
        n += 1;
    }
    println!("写了 {n} 份对照到 {}", out.display());
}

/// 目录里所有表格文件（按扩展名），排好序。
pub fn real_files(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                matches!(
                    e.to_lowercase().as_str(),
                    "xlsx" | "xlsm" | "xls" | "xlsb" | "ods" | "csv" | "tsv" | "numbers"
                )
            }) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}
