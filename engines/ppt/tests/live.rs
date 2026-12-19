//! 和真 PowerPoint 报的值逐个比：位置、旋转、第一个字的字号、字体、粗斜体、颜色。
//! 值由 `local/ppt/checks/t11_live.py` 导出（每份一个 .tsv，第一行是文件路径）。

use engine_ppt::{Document, Open, model::AutoFit};
use std::fs;

#[test]
#[ignore = "要先借 PowerPoint 导出"]
fn live() {
    let dir = std::env::var("ENGINE_PPT_LIVE").unwrap_or("../../local/ppt/live".into());
    let (mut shapes, mut fonts, mut wrong) = (0, 0, 0);
    for entry in fs::read_dir(dir).unwrap().flatten() {
        if entry.path().extension().is_none_or(|e| e != "tsv") {
            continue;
        }
        let tsv = fs::read_to_string(entry.path()).unwrap();
        let mut lines = tsv.lines();
        let path = lines.next().unwrap();
        let name = path.rsplit('/').next().unwrap();
        let doc = Document::open(fs::read(path).unwrap(), &Open::default()).unwrap();
        let mut count = 0;
        for line in lines.filter(|l| !l.is_empty()) {
            count += 1;
            let f: Vec<_> = line.split('\t').collect();
            let num = |i: usize| f[i].parse::<f64>().unwrap();
            let page = &doc.deck().pages[num(0) as usize - 1];
            let Some(e) = page.elements.get(num(1) as usize - 1) else {
                wrong += 1;
                println!("{name} {line}: 没有这个元素");
                continue;
            };
            let mut bad = vec![];
            shapes += 1;
            match &e.frame {
                Some(b) => {
                    let b = b.value;
                    for (i, v) in [b.x, b.y, b.width, b.height].into_iter().enumerate() {
                        if (v as f64 / 12700.0 - num(i + 2)).abs() > 0.02 {
                            bad.push(format!("框{i} {} ≠ {}", v as f64 / 12700.0, f[i + 2]));
                        }
                    }
                    let turn = (b.rotation as f64 / 60000.0 - num(6)).rem_euclid(360.0);
                    if turn.min(360.0 - turn) > 0.01 {
                        bad.push(format!("旋转 {} ≠ {}", b.rotation, f[6]));
                    }
                }
                None => bad.push("没有框".into()),
            }
            // 第一段是空的时，PowerPoint 报的「第一个字」是段落标记，不比。
            if let (true, Some(body)) = (f.len() > 11, &e.text)
                && let Some(s) = body
                    .paras
                    .first()
                    .and_then(|p| p.spans.iter().find(|s| !s.text.is_empty()))
            {
                fonts += 1;
                let scale = match body.autofit.value {
                    AutoFit::Shrink { scale, .. } => scale as f64 / 100_000.0,
                    _ => 1.0,
                };
                // 缩过的字号 PowerPoint 报整数附近的值。
                let size = s.props.size.value as f64 / 100.0 * scale;
                if (size - num(7)).abs() > if scale < 1.0 { 0.6 } else { 0.01 } {
                    bad.push(format!("字号 {size} ≠ {}", f[7]));
                }
                if s.props.latin.value.name != f[8] && f[8] != "missing value" {
                    bad.push(format!("字体 {} ≠ {}", s.props.latin.value.name, f[8]));
                }
                if s.props.bold.value.to_string() != f[9] {
                    bad.push(format!("粗 ≠ {}", f[9]));
                }
                if s.props.italic.value.to_string() != f[10] {
                    bad.push(format!("斜 ≠ {}", f[10]));
                }
                if let Some(c) = &s.props.color.value {
                    let want: Vec<u8> = f[11].split(',').filter_map(|v| v.parse().ok()).collect();
                    if want.len() == 3 && c.rgb.0.iter().zip(&want).any(|(a, b)| a.abs_diff(*b) > 1)
                    {
                        bad.push(format!("颜色 {:?} ≠ {want:?}", c.rgb.0));
                    }
                }
            }
            if !bad.is_empty() {
                wrong += 1;
                println!(
                    "{name} 第 {} 页 [{}] {}：{}",
                    f[0],
                    e.id,
                    e.name,
                    bad.join("；")
                );
            }
        }
        let ours: usize = doc.deck().pages.iter().map(|p| p.elements.len()).sum();
        if ours != count {
            println!("{name}: 元素 {ours} ≠ {count}");
        }
    }
    println!("比了 {shapes} 个元素、{fonts} 处字，{wrong} 个不一样");
    assert_eq!(wrong, 0);
}
