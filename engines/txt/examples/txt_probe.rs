//! 把一个目录（默认 `local/`）下的真实文件逐个读一遍，打印格式、编码、单元数、行数，给人看：
//! `cargo run --example txt_probe -- [目录]`

use std::path::{Path, PathBuf};

fn main() {
    let root = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "local".into()));
    if !root.is_dir() {
        eprintln!("没有 {}，跳过", root.display());
        return;
    }
    let mut files = vec![];
    walk(&root, &mut files);
    files.sort();
    println!("| 文件 | 格式 | 编码 | 单元 | 行 | 字数 |\n| --- | --- | --- | --- | --- | --- |");
    for f in files {
        let rel = f.strip_prefix(&root).unwrap_or(&f).display().to_string();
        match engine_txt::open(&f, &engine_txt::Options::default()) {
            Ok(doc) => {
                let enc = doc
                    .meta
                    .encoding
                    .as_ref()
                    .map(|e| e.label())
                    .unwrap_or_default();
                println!(
                    "| {rel} | {} | {enc} | {} | {} | {} |",
                    doc.format.label(),
                    doc.units.len(),
                    doc.meta.lines,
                    doc.chars()
                );
            }
            Err(e) => println!("| {rel} | 读不了：{e}（{}） | | | | |", e.kind()),
        }
    }
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with('.'))
        {
            continue;
        }
        // 对照程序和存下的结果不是资料
        if p.is_dir()
            && p.file_name()
                .is_some_and(|n| n == "compare" || n == "baseline")
        {
            continue;
        }
        // Apple Books 存成文件夹的 EPUB 算一个文件
        if p.is_dir() && p.extension().is_none_or(|x| x != "epub") {
            walk(&p, out);
        } else {
            out.push(p);
        }
    }
}
