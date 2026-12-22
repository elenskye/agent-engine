//! OCR 样本用 SVG 和系统字体画真正的文字，生成的 PNG 不进 Git。

use std::fmt::Write;

use crate::{Cancel, svg};

pub(super) fn generate() -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut draw = |name: &str, w: u32, h: u32, body: &str| {
        let source = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}">
            <rect width="{w}" height="{h}" fill="white"/>
            <g font-family="Arial, sans-serif" fill="#182030">{body}</g></svg>"##
        );
        let rendered = svg::render(
            source.as_bytes(),
            &svg::RenderOptions::default(),
            &Cancel::new(),
        )
        .expect("画 OCR 样本");
        out.push((name.to_owned(), rendered.png));
    };
    draw(
        "ocr-text.png",
        800,
        400,
        r#"<text x="60" y="100" font-size="48">HELLO WORLD</text>
           <text x="60" y="160" font-size="48">GOOD MORNING</text>
           <text x="420" y="320" font-size="36">BOTTOM RIGHT</text>"#,
    );
    let mut body = String::new();
    for n in 1..=8 {
        let x = if n % 2 == 1 { 30 } else { 475 };
        let y = 20 + (n - 1) * 100;
        let _ = write!(
            body,
            r##"<rect x="{x}" y="{y}" width="395" height="72" rx="16" fill="#d8eee2"/>
            <text x="{}" y="{}" font-size="30">Message {n}: Hello!</text>"##,
            x + 16,
            y + 46
        );
    }
    draw("ocr-chat.png", 900, 820, &body);
    body.clear();
    for n in 1..=30 {
        let _ = write!(
            body,
            r#"<text x="60" y="{}" font-size="32" font-family="Menlo, monospace">Line {n:02}  The quick brown fox jumps over the lazy dog near the bright morning river.</text>"#,
            70 + (n - 1) * 62
        );
    }
    draw("ocr-dense.png", 3000, 2000, &body);
    body.clear();
    for n in 1..=60 {
        let _ = write!(
            body,
            r#"<text x="30" y="{}" font-size="34">Row {n:03}  A numbered entry</text>"#,
            65 + (n - 1) * 100
        );
    }
    draw("ocr-long.png", 600, 6000, &body);
    body.clear();
    for (x, label) in [(40, "LEFT"), (640, "RIGHT")] {
        for n in 1..=8 {
            let _ = write!(
                body,
                r#"<text x="{x}" y="{}" font-size="30">{label} {n:02} Column text example</text>"#,
                70 + (n - 1) * 55
            );
        }
    }
    draw("ocr-columns.png", 1200, 520, &body);
    // 同样两栏，翻过来、倒着、斜着。
    for (name, w, h, transform) in [
        ("mirrored", 1200, 520, "translate(1200 0) scale(-1 1)"),
        ("upside-down", 1200, 520, "rotate(180 600 260)"),
        ("tilted", 1300, 1100, "translate(260 20) rotate(30)"),
    ] {
        let turned = format!(r#"<g transform="{transform}">{body}</g>"#);
        draw(&format!("ocr-columns-{name}.png"), w, h, &turned);
    }
    draw("ocr-empty.png", 800, 400, "");
    // 同一份文字正图存成八种方向的 JPEG。
    let text = crate::decode::decode(&out[0].1, &Cancel::new())
        .unwrap()
        .bitmap
        .image;
    for orientation in 1..=8 {
        out.push((
            format!("ocr-oriented-{orientation}.jpg"),
            super::raster::oriented_jpeg(&text, orientation),
        ));
    }
    out
}
