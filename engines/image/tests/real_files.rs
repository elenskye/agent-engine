//! 真实样本的本机批量核对（不进 Git，手动跑）：
//! `ENGINE_IMAGE_LOCAL=<目录> cargo test -p engine-image --features samples --test real_files -- --ignored --nocapture`
//! 目录默认 `../../local/image/samples`，没有就跳过。每张图跑 `image_info` 和 `image_prep`（`fit: model`、`office`），
//! 核对交回的图方向是 1、宽高比和转正后的一致、不超上限、不 panic，打印一张表。

use std::path::{Path, PathBuf};
use std::time::Instant;

use engine_core::Cancel;
use engine_core::call::{AttachmentContent, LocalHost, Output};
use serde_json::json;

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            files(&p, out);
        } else if !p
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with('.'))
        {
            out.push(p);
        }
    }
}

fn bytes(out: &Output) -> &[u8] {
    match &out.attachments[0].content {
        AttachmentContent::Bytes(b) => b,
        AttachmentContent::TempFile(_) => panic!("附件应在内存里"),
    }
}

#[test]
#[ignore]
fn real_samples_come_out_upright_and_within_limits() {
    let dir =
        std::env::var("ENGINE_IMAGE_LOCAL").unwrap_or_else(|_| "../../local/image/samples".into());
    let dir = PathBuf::from(dir);
    if !dir.is_dir() {
        eprintln!("没有真实样本目录，跳过");
        return;
    }
    let mut list = Vec::new();
    files(&dir, &mut list);
    let host = LocalHost { yes: true };
    let cancel = Cancel::new();
    let ctx = host.ctx(&cancel);
    let mut problems = Vec::new();
    println!("| 文件 | 格式 | 原始 | 转正后 | 方向 | model 交回 | office 交回 | 中间一块 | 用时 |");
    println!("| --- | --- | --- | --- | --- | --- | --- | --- | --- |");
    for path in list {
        let label = path
            .strip_prefix(&dir)
            .unwrap_or(&path)
            .display()
            .to_string();
        let file = path.to_string_lossy().to_string();
        let started = Instant::now();
        let info = match engine_image::tools::call("image_info", &json!({ "file": file }), &ctx) {
            Ok(o) => o,
            Err(e) => {
                println!("| {label} | 出错 {} | | | | | | | |", e.kind);
                problems.push(format!("{label}: image_info {}", e.kind));
                continue;
            }
        };
        let d = &info.data;
        let (w, h) = (d["width"].as_u64().unwrap(), d["height"].as_u64().unwrap());
        let mut cells = Vec::new();
        for (fit, edge, pixels) in [("model", 1568, 1_150_000u64), ("office", 2400, u64::MAX)] {
            match engine_image::tools::call(
                "image_prep",
                &json!({ "file": file, "fit": fit }),
                &ctx,
            ) {
                Ok(out) => {
                    let check = engine_image::sniff::probe(bytes(&out)).unwrap();
                    let (ow, oh) = check.raw_size.unwrap();
                    let (ow, oh) = (u64::from(ow), u64::from(oh));
                    if check.orientation != 1 {
                        problems.push(format!("{label}: {fit} 方向 {}", check.orientation));
                    }
                    if ow.max(oh) > edge || ow * oh > pixels {
                        problems.push(format!("{label}: {fit} 超上限 {ow}×{oh}"));
                    }
                    let ratio = (ow as f64 / oh as f64) / (w as f64 / h as f64);
                    let tolerance = 1.5 / ow.min(oh) as f64 + 0.002;
                    if (ratio - 1.0).abs() > tolerance {
                        problems.push(format!("{label}: {fit} 宽高比不对 {ow}×{oh} vs {w}×{h}"));
                    }
                    cells.push(format!(
                        "{} {ow}×{oh} {} KB{}",
                        out.data["format"].as_str().unwrap(),
                        bytes(&out).len() / 1024,
                        if out.data["unchanged"] == true {
                            "（原样）"
                        } else {
                            ""
                        }
                    ));
                }
                Err(e)
                    if e.kind == "too_large" && w * h > engine_image::limits::MAX_DECODE_PIXELS =>
                {
                    cells.push("超 5000 万像素，按上限拒".into());
                }
                Err(e) => {
                    problems.push(format!("{label}: {fit} {}", e.kind));
                    cells.push(format!("出错 {}", e.kind));
                }
            }
        }
        // 中间四分之一：超 5000 万像素的在 Mac 上走「只画框里那块」
        let region = json!({ "x": 0.25, "y": 0.25, "w": 0.5, "h": 0.5 });
        match engine_image::tools::call(
            "image_crop",
            &json!({ "file": file, "region": region }),
            &ctx,
        ) {
            Ok(out) => {
                let b = &out.data["box"];
                let (bw, bh) = (b["w"].as_u64().unwrap(), b["h"].as_u64().unwrap());
                if bw.abs_diff(w / 2) > 1 || bh.abs_diff(h / 2) > 1 {
                    problems.push(format!("{label}: 裁切框不对 {bw}×{bh}"));
                }
                cells.push(format!(
                    "{}×{} ×{}",
                    out.data["width"], out.data["height"], out.data["scale"]
                ));
            }
            Err(e) => {
                problems.push(format!("{label}: crop {}", e.kind));
                cells.push(format!("出错 {}", e.kind));
            }
        }
        println!(
            "| {label} | {} | {}×{} | {w}×{h} | {} | {} | {} | {} | {:.2}s |",
            d["format"].as_str().unwrap(),
            d["raw_width"],
            d["raw_height"],
            d["orientation"],
            cells[0],
            cells[1],
            cells[2],
            started.elapsed().as_secs_f64()
        );
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
