//! 真实样本的本机批量核对（不进 Git，手动跑）：
//! `ENGINE_IMAGE_LOCAL=<目录> cargo test -p engine-image --features samples --test real_files -- --ignored --nocapture`
//! 目录默认 `../../local/image/samples`，没有就跳过。每张图跑 `image_info` 和 `image_prep`（`fit: model`、`office`），
//! 各跑三种元数据选项，核对像素及元数据。设 ENGINE_IMAGE_CHECKS 另用 exiftool/c2patool 核对。

use engine_image::meta;
use std::path::{Path, PathBuf};
use std::process::Command;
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
        } else if !p.file_name().is_some_and(|n| {
            // 来源说明是 .md
            let n = n.to_string_lossy();
            n.starts_with('.') || n.ends_with(".md")
        }) {
            out.push(p);
        }
    }
}

/// 拍摄时间和机型。
fn shot(b: &[u8], probe: &engine_image::sniff::Probe) -> Option<(Option<String>, Option<String>)> {
    meta::read(b, probe).exif.map(|e| (e.taken, e.model))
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
        let source_bytes = std::fs::read(&path).unwrap();
        let source_probe = engine_image::sniff::probe(&source_bytes).unwrap();
        let original = meta::extract(&source_bytes, &source_probe);
        // 方向、宽高照系统显示的（HEIC、AVIF 的 irot / imir / clap / EXIF 谁算数）
        #[cfg(target_os = "macos")]
        if let Some((sw, sh, turn, ..)) = engine_image::samples::imageio_metadata(&source_bytes)
            && (source_probe.raw_size != Some((sw, sh))
                || u32::from(source_probe.orientation) != turn)
        {
            problems.push(format!("{label}: 系统报 {sw}×{sh} 方向 {turn}"));
        }
        for (fit, edge, pixels, policy) in
            [("model", 1568, 1_150_000u64), ("office", 2400, u64::MAX)]
                .into_iter()
                .flat_map(|(fit, edge, pixels)| {
                    ["keep", "strip_location", "strip_all"].map(|p| (fit, edge, pixels, p))
                })
        {
            match engine_image::tools::call(
                "image_prep",
                &json!({ "file": file, "fit": fit, "metadata":policy }),
                &ctx,
            ) {
                Ok(out) => {
                    let check = engine_image::sniff::probe(bytes(&out)).unwrap();
                    let (ow, oh) = check.raw_size.unwrap();
                    let (ow, oh) = (u64::from(ow), u64::from(oh));
                    if check.orientation != 1 {
                        problems.push(format!(
                            "{label}: {fit}/{policy} 方向 {}",
                            check.orientation
                        ));
                    }
                    if ow.max(oh) > edge || ow * oh > pixels {
                        problems.push(format!("{label}: {fit}/{policy} 超上限 {ow}×{oh}"));
                    }
                    let ratio = (ow as f64 / oh as f64) / (w as f64 / h as f64);
                    let tolerance = 1.5 / ow.min(oh) as f64 + 0.002;
                    if (ratio - 1.0).abs() > tolerance {
                        problems.push(format!(
                            "{label}: {fit}/{policy} 宽高比不对 {ow}×{oh} vs {w}×{h}"
                        ));
                    }
                    let observed = meta::extract(bytes(&out), &check);
                    let mut old = original
                        .aigc
                        .iter()
                        .map(|m| m.raw.as_str())
                        .collect::<Vec<_>>();
                    let mut new = observed
                        .aigc
                        .iter()
                        .map(|m| m.raw.as_str())
                        .collect::<Vec<_>>();
                    old.sort_unstable();
                    new.sort_unstable();
                    if old != new {
                        problems.push(format!("{label}: {fit}/{policy} AIGC 核对失败"));
                    }
                    if policy != "strip_all"
                        && shot(&source_bytes, &source_probe) != shot(bytes(&out), &check)
                        && !out.text.contains("没带过来")
                    {
                        problems.push(format!("{label}: {fit}/{policy} 时间、设备没了又没说"));
                    }
                    if policy == "strip_location" {
                        if let Some(b) = &observed.exif {
                            match exif::Reader::new().read_raw(b.clone()) {
                                Ok(e) if !meta::exif::has_location(&e) => {}
                                _ => {
                                    problems.push(format!("{label}: {fit}/{policy} EXIF 核对失败"))
                                }
                            }
                        }
                        if observed
                            .xmp
                            .iter()
                            .any(|x| meta::xmp::has_location(x).unwrap_or(true))
                            || !observed.app13.is_empty()
                            || observed.text.iter().any(|t| {
                                let key = t.key.to_ascii_lowercase();
                                [
                                    "gps",
                                    "location",
                                    "city",
                                    "country",
                                    "serialnumber",
                                    "ownername",
                                ]
                                .iter()
                                .any(|name| key.contains(name))
                            })
                        {
                            problems
                                .push(format!("{label}: {fit}/{policy} XMP/APP13/文字块核对失败"));
                        }
                    }
                    if policy == "strip_all"
                        && (observed.icc.is_some()
                            || observed.c2pa.is_some()
                            || !observed.comments.is_empty()
                            || !observed.app13.is_empty()
                            || observed.text.iter().any(|t| t.key != "AIGC"))
                    {
                        problems.push(format!("{label}: {fit}/{policy} 还有非 AIGC 元数据"));
                    }
                    if let Some(c) = &original.c2pa {
                        if out.data["unchanged"] == true || (c.movable && policy != "strip_all") {
                            if observed.c2pa.as_ref().is_none_or(|o| {
                                o.boxes
                                    .iter()
                                    .map(|(_, b)| b)
                                    .ne(c.boxes.iter().map(|(_, b)| b))
                            }) {
                                problems.push(format!("{label}: {fit}/{policy} 凭证核对失败"));
                            }
                        } else if observed.c2pa.is_some() {
                            problems.push(format!("{label}: {fit}/{policy} 凭证未去掉"));
                        }
                    }
                    #[cfg(target_os = "macos")]
                    if engine_image::samples::imageio_metadata(bytes(&out)).is_none_or(
                        |(w, h, o, g, identity)| {
                            (u64::from(w), u64::from(h)) != (ow, oh)
                                || o != 1
                                || (policy != "keep" && g)
                                || (policy == "strip_all" && identity)
                        },
                    ) {
                        problems.push(format!("{label}: {fit}/{policy} ImageIO 核对失败"));
                    }
                    if let Ok(checks) = std::env::var("ENGINE_IMAGE_CHECKS")
                        && let Err(e) =
                            independent_checks(Path::new(&checks), &path, &out, &original, policy)
                    {
                        problems.push(format!("{label}: {fit}/{policy} {e}"));
                    }
                    cells.push(format!(
                        "{} {} {ow}×{oh} {} KB{}",
                        policy,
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
                    problems.push(format!("{label}: {fit}/{policy} {}", e.kind));
                    cells.push(format!("{policy} 出错 {}", e.kind));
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
            cells[..3].join("；"),
            cells[3..6].join("；"),
            cells[6],
            started.elapsed().as_secs_f64()
        );
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

fn independent_checks(
    checks: &Path,
    source: &Path,
    out: &Output,
    original: &meta::Extracted,
    policy: &str,
) -> Result<(), String> {
    let filename = std::env::temp_dir().join(format!(
        "engine-image-readback-{}.{}",
        std::process::id(),
        if out.data["format"] == "jpeg" {
            "jpg"
        } else {
            "png"
        }
    ));
    std::fs::write(&filename, bytes(out)).map_err(|_| "写临时核对文件失败".to_string())?;
    let result = (|| {
        let exiftool = checks.join("exiftool/Image-ExifTool-13.69/exiftool");
        let raw = Command::new(&exiftool)
            .args(["-j", "-G1:4", "-a"])
            .arg(&filename)
            .output()
            .map_err(|_| "exiftool 启动失败".to_string())?;
        let data: serde_json::Value = serde_json::from_slice(&raw.stdout)
            .map_err(|_| "exiftool JSON 读回失败".to_string())?;
        let fields = data[0]
            .as_object()
            .ok_or_else(|| "exiftool 未读回属性".to_string())?;
        if policy != "keep"
            && fields.keys().any(|key| {
                let key = key.to_ascii_lowercase();
                key.starts_with("gps:")
                    || (key.starts_with("ifd0:") || key.starts_with("exififd:"))
                        && (key.contains("serialnumber") || key.contains("ownername"))
                    || key.starts_with("xmp-")
                        && (key.contains(":gps")
                            || [
                                ":location",
                                ":locationshown",
                                ":locationcreated",
                                ":city",
                                ":state",
                                ":country",
                                ":serialnumber",
                                ":bodyserialnumber",
                                ":lensserialnumber",
                            ]
                            .iter()
                            .any(|name| key.ends_with(name)))
                    || key.starts_with("png:") && key.contains("gps")
            })
        {
            return Err("exiftool 仍发现位置或序列号".into());
        }
        for (key, value) in fields {
            if (key.eq_ignore_ascii_case("IFD0:Orientation")
                || key.eq_ignore_ascii_case("XMP-tiff:Orientation"))
                && value != "Horizontal (normal)"
                && value != 1
            {
                return Err("exiftool 方向核对失败".into());
            }
        }
        // 独立读取原图的标识，避免引擎漏读时两边同时遗漏。
        let source_raw = Command::new(&exiftool)
            .args(["-j", "-G1:4", "-a"])
            .arg(source)
            .output()
            .map_err(|_| "exiftool 原图读取失败".to_string())?;
        let source_data: serde_json::Value = serde_json::from_slice(&source_raw.stdout)
            .map_err(|_| "exiftool 原图 JSON 读取失败".to_string())?;
        let source_fields = source_data[0]
            .as_object()
            .ok_or("exiftool 未读到原图属性")?;
        let mark = |k: &str, v: &serde_json::Value| {
            let tag = k.rsplit(':').next().unwrap_or(k);
            tag.eq_ignore_ascii_case("AIGC")
                || tag.eq_ignore_ascii_case("UserComment")
                    && v.as_str().is_some_and(|s| s.contains("\"AIGC\""))
        };
        let mut marks = fields
            .iter()
            .filter(|(k, v)| mark(k, v))
            .map(|(_, v)| v)
            .collect::<Vec<_>>();
        for (key, value) in source_fields.iter().filter(|(k, v)| mark(k, v)) {
            let Some(i) = marks.iter().position(|v| *v == value) else {
                return Err(format!("exiftool 未读到原图的 AIGC 原文 ({key})"));
            };
            marks.swap_remove(i);
        }
        if policy == "strip_all" {
            for (key, value) in fields {
                if mark(key, value) || key == "SourceFile" {
                    continue;
                }
                let group = key.split(':').next().unwrap_or("");
                let tag = key.rsplit(':').next().unwrap_or(key);
                if matches!(
                    group,
                    "File" | "ExifTool" | "System" | "Composite" | "JFIF" | "ICC_Profile"
                ) || matches!(group, "PNG" | "PNG-pHYs")
                    && matches!(
                        tag,
                        "ImageWidth"
                            | "ImageHeight"
                            | "BitDepth"
                            | "ColorType"
                            | "Compression"
                            | "Filter"
                            | "Interlace"
                            | "PixelsPerUnitX"
                            | "PixelsPerUnitY"
                            | "PixelUnits"
                            | "Gamma"
                            | "BackgroundColor"
                            | "Transparency"
                            | "Palette"
                            | "SignificantBits"
                            | "Chromaticities"
                    )
                {
                    continue;
                }
                return Err(format!("exiftool strip_all 仍有 {key}"));
            }
        }
        if original.c2pa.is_some()
            && out.data["metadata"]["c2pa"]["carried"] == true
            && out.data["unchanged"] != true
        {
            let tool = checks.join("c2patool/c2patool/c2patool");
            let active = |p: &Path| -> Result<serde_json::Value, String> {
                let raw = Command::new(&tool)
                    .arg(p)
                    .output()
                    .map_err(|_| "c2patool 启动失败".to_string())?;
                let d: serde_json::Value = serde_json::from_slice(&raw.stdout)
                    .map_err(|_| "c2patool 未读出清单".to_string())?;
                if d["active_manifest"].is_null() {
                    return Err("c2patool 无 active_manifest".into());
                }
                Ok(d["active_manifest"].clone())
            };
            if active(source)? != active(&filename)? {
                return Err("c2patool active_manifest 不一致".into());
            }
        }
        Ok(())
    })();
    std::fs::remove_file(filename).map_err(|_| "删除临时核对文件失败".to_string())?;
    result
}
