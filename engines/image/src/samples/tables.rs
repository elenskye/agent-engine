//! 表格样本：有线带合并格、三线、无线、连着两页、歪的、手机拍的。

use std::fmt::Write;

use image::{Rgba, RgbaImage};

/// `ocr-table*.png` 有线的那张，「〃」是并进左边或上边那格的，空的是真空着。
pub const RULED: [[&str; 4]; 6] = [
    ["城市", "销售额（万元）", "〃", "增长率"],
    ["〃", "2024", "2025", "〃"],
    ["北京", "12.5", "13.8", "4.1%"],
    ["上海", "18.2", "", "-1.6%"],
    ["广州", "9.7", "11.3", "2.9%"],
    ["深圳", "21.4", "22.0", "5.0%"],
];

/// `ocr-table-plain.png`（无线）和 `ocr-table-rules.png`（三线）。
pub const PLAIN: [[&str; 4]; 6] = [
    ["Name", "Quantity", "Unit price", "Total"],
    ["Apples", "12", "3.50", "42.00"],
    ["Oranges", "8", "4.25", "34.00"],
    ["Pears", "20", "2.10", "42.00"],
    ["Grapes", "5", "9.80", "49.00"],
    ["Melons", "0", "15.00", "0.00"],
];

fn text(out: &mut String, x: u32, y: u32, size: u32, text: &str) {
    let _ = write!(
        out,
        r#"<text x="{x}" y="{y}" font-size="{size}">{text}</text>"#
    );
}

/// 左上角在 (80, 140)，800×360，上下各有一行正文。
pub(super) fn ruled() -> String {
    let mut out = String::new();
    text(&mut out, 80, 90, 32, "表一 各城市销售情况");
    text(&mut out, 80, 620, 24, "注：数据为虚构，仅供测试。");
    for (row, cells) in RULED.iter().enumerate() {
        for (col, cell) in cells.iter().enumerate() {
            if *cell == "〃" {
                continue;
            }
            let across = 1 + u32::from(cells.get(col + 1) == Some(&"〃"));
            let down = 1 + u32::from(row == 0 && RULED[1][col] == "〃");
            let (x, y) = (80 + 200 * col as u32, 140 + 60 * row as u32);
            let _ = write!(
                out,
                r##"<rect x="{x}" y="{y}" width="{}" height="{}" fill="none" stroke="#182030" stroke-width="2"/>"##,
                200 * across,
                60 * down
            );
            text(&mut out, x + 16, y + 30 * down + 10, 28, cell);
        }
    }
    out
}

/// 从 `top` 起一行 56 高。
pub(super) fn plain(rows: &[[&str; 4]], top: u32) -> String {
    let mut out = String::new();
    for (row, cells) in rows.iter().enumerate() {
        for (col, cell) in cells.iter().enumerate() {
            let (x, y) = (96 + 200 * col as u32, top + 56 * row as u32 + 38);
            text(&mut out, x, y, 28, cell);
        }
    }
    out
}

pub(super) fn rule(y: u32) -> String {
    format!(r#"<rect x="80" y="{y}" width="800" height="2"/>"#)
}

/// 像手机斜着拍的：纸歪、近大远小、光一边亮一边暗、背景是桌面。
pub(super) fn photo(page: &RgbaImage) -> RgbaImage {
    let (w, h) = (f64::from(page.width()), f64::from(page.height()));
    // 照片上一点到纸上：先转，再除以远近。
    let (sin, cos) = (-6f64).to_radians().sin_cos();
    RgbaImage::from_fn(1400, 1200, |x, y| {
        let (dx, dy) = (f64::from(x) - 700.0, f64::from(y) - 600.0);
        let depth = 1.0 + dx * 0.00012 - dy * 0.00022;
        let (dx, dy) = (dx * depth, dy * depth);
        let px = (dx * cos - dy * sin) * 0.85 + w / 2.0;
        let py = (dx * sin + dy * cos) * 0.85 + h / 2.0;
        let light = 0.95 - f64::from(x) * 0.00025;
        let shade = |v: f64| (v * light) as u8;
        if px < 0.0 || py < 0.0 || px >= w - 1.0 || py >= h - 1.0 {
            return Rgba([shade(120.0), shade(95.0), shade(70.0), 255]);
        }
        let (left, top) = (px as u32, py as u32);
        let (fx, fy) = (px.fract(), py.fract());
        let channel = |c: usize| {
            let at = |x, y| f64::from(page.get_pixel(x, y).0[c]);
            let upper = at(left, top) * (1.0 - fx) + at(left + 1, top) * fx;
            let lower = at(left, top + 1) * (1.0 - fx) + at(left + 1, top + 1) * fx;
            shade(upper * (1.0 - fy) + lower * fy)
        };
        Rgba([channel(0), channel(1), channel(2), 255])
    })
}
