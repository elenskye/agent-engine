//! 转正、裁剪、缩放（Lanczos3，单线程），和几样看像素的小判断。框一律在转正以后的图上（§2）。

use image::imageops::{self, FilterType};

use crate::Error;
use crate::bitmap::RgbaImage;

/// 像素框：左上角为原点，整数像素。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    /// 框是不是完整落在 `width`×`height` 的图里（宽高至少 1）。
    pub fn fits(&self, width: u32, height: u32) -> bool {
        self.w > 0
            && self.h > 0
            && u64::from(self.x) + u64::from(self.w) <= u64::from(width)
            && u64::from(self.y) + u64::from(self.h) <= u64::from(height)
    }

    /// 框出界报 `BadArgs`，说清（转正后的）图多大。
    pub fn check(&self, width: u32, height: u32) -> Result<(), Error> {
        if self.fits(width, height) {
            return Ok(());
        }
        Err(Error::BadArgs(format!(
            "框（x {}、y {}、宽 {}、高 {}）超出图片，转正后的图是 {width}×{height}",
            self.x, self.y, self.w, self.h
        )))
    }
}

/// 转正后图上的框 → 原图（转正前）上的框。`width`×`height` 是转正后的宽高；框要先 `check` 过。
pub fn raw_rect(r: Rect, orientation: u8, width: u32, height: u32) -> Rect {
    // 原图宽高：5–8 转正时宽高互换
    let (rw, rh) = if (5..=8).contains(&orientation) {
        (height, width)
    } else {
        (width, height)
    };
    // 转正后的像素 (x, y) 在原图里的位置（和 `orient` 用的 imageops 一致，测试逐像素核对）
    let point = |x: u32, y: u32| -> (u32, u32) {
        match orientation {
            2 => (rw - 1 - x, y),
            3 => (rw - 1 - x, rh - 1 - y),
            4 => (x, rh - 1 - y),
            5 => (y, x),
            6 => (y, rh - 1 - x),
            7 => (rw - 1 - y, rh - 1 - x),
            8 => (rw - 1 - y, x),
            _ => (x, y),
        }
    };
    let (ax, ay) = point(r.x, r.y);
    let (bx, by) = point(r.x + r.w - 1, r.y + r.h - 1);
    Rect {
        x: ax.min(bx),
        y: ay.min(by),
        w: ax.abs_diff(bx) + 1,
        h: ay.abs_diff(by) + 1,
    }
}

/// 按方向标记 1–8 转正（含镜像四种）。别的值当 1。
pub fn orient(img: RgbaImage, orientation: u8) -> RgbaImage {
    match orientation {
        2 => imageops::flip_horizontal(&img),
        3 => imageops::rotate180(&img),
        4 => imageops::flip_vertical(&img),
        // 5 = 转置：顺时针 90° 再左右翻
        5 => imageops::flip_horizontal(&imageops::rotate90(&img)),
        6 => imageops::rotate90(&img),
        // 7 = 反转置：顺时针 270° 再左右翻
        7 => imageops::flip_horizontal(&imageops::rotate270(&img)),
        8 => imageops::rotate270(&img),
        _ => img,
    }
}

/// 裁出一块；框出界报 `BadArgs`，说清图多大。
pub fn crop(img: &RgbaImage, r: Rect) -> Result<RgbaImage, Error> {
    r.check(img.width(), img.height())?;
    Ok(imageops::crop_imm(img, r.x, r.y, r.w, r.h).to_image())
}

/// Lanczos3 缩放到 `w`×`h`（至少 1×1）。尺寸不变时交回一份副本。
pub fn resize(img: &RgbaImage, w: u32, h: u32) -> RgbaImage {
    let (w, h) = (w.max(1), h.max(1));
    if (w, h) == img.dimensions() {
        return img.clone();
    }
    if img.pixels().all(|p| p[3] == 255) {
        return imageops::resize(img, w, h, FilterType::Lanczos3);
    }
    // 有透明的先预乘再缩，免得全透明处的颜色渗进边缘（色晕），缩完再除回去。
    let mut pre = img.clone();
    for p in pre.pixels_mut() {
        let a = u16::from(p[3]);
        for c in &mut p.0[..3] {
            *c = ((u16::from(*c) * a + 127) / 255) as u8;
        }
    }
    let mut out = imageops::resize(&pre, w, h, FilterType::Lanczos3);
    for p in out.pixels_mut() {
        let a = u16::from(p[3]);
        if a == 0 {
            p.0[..3].fill(0);
        } else if a < 255 {
            for c in &mut p.0[..3] {
                *c = ((u16::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    out
}

/// 在长边和总像素上限内等比缩小后的尺寸（只缩不放；不用缩就是原尺寸）。
pub fn fit(width: u32, height: u32, max_edge: Option<u32>, max_pixels: Option<u64>) -> (u32, u32) {
    let mut s: f64 = 1.0;
    if let Some(edge) = max_edge {
        s = s.min(f64::from(edge) / f64::from(width.max(height)));
    }
    let pixels = u64::from(width) * u64::from(height);
    if let Some(limit) = max_pixels {
        s = s.min((limit as f64 / pixels as f64).sqrt());
    }
    scaled(width, height, s, max_edge, max_pixels)
}

/// 按比例 `s` 缩（向下取整，至少 1），再确保不超上限。
pub(crate) fn scaled(
    width: u32,
    height: u32,
    s: f64,
    max_edge: Option<u32>,
    max_pixels: Option<u64>,
) -> (u32, u32) {
    if s >= 1.0 {
        return (width, height);
    }
    let dim = |v: u32| (((f64::from(v) * s) + 1e-6).floor() as u32).clamp(1, v);
    let (mut w, mut h) = (dim(width), dim(height));
    let edge = max_edge.unwrap_or(u32::MAX);
    let limit = max_pixels.unwrap_or(u64::MAX);
    while (w.max(h) > edge || u64::from(w) * u64::from(h) > limit) && (w > 1 || h > 1) {
        // 浮点误差兜底：长边先减
        if w >= h {
            w -= 1;
        } else {
            h -= 1;
        }
    }
    (w, h)
}

/// 给人看的方位：三行三列，框中心落在哪格写哪格。
pub fn position(r: Rect, width: u32, height: u32) -> &'static str {
    const NAMES: [[&str; 3]; 3] = [
        ["上部偏左", "上部正中", "上部偏右"],
        ["中部偏左", "正中", "中部偏右"],
        ["下部偏左", "下部正中", "下部偏右"],
    ];
    let cell = |start: u32, len: u32, total: u32| -> usize {
        if total == 0 {
            return 1;
        }
        let center = f64::from(start) + f64::from(len) / 2.0;
        ((center * 3.0 / f64::from(total)).floor() as usize).min(2)
    };
    NAMES[cell(r.y, r.h, height)][cell(r.x, r.w, width)]
}

/// 透明像素铺到白底上（出 JPEG 用）；交回不透明的图。
pub fn flatten_white(img: &RgbaImage) -> image::RgbImage {
    image::RgbImage::from_fn(img.width(), img.height(), |x, y| {
        let p = img.get_pixel(x, y).0;
        let a = u32::from(p[3]);
        let mix = |c: u8| ((u32::from(c) * a + 255 * (255 - a) + 127) / 255) as u8;
        image::Rgb([mix(p[0]), mix(p[1]), mix(p[2])])
    })
}

/// 看起来像截图（`format: auto` 用）：抽样最多约 25 万个像素，
/// 颜色不超过 256 种；或和右邻完全相同的占六成以上、颜色不超过 1.6 万种（大块纯色）。
pub fn looks_like_screenshot(img: &RgbaImage) -> bool {
    use std::collections::HashSet;
    let (w, h) = img.dimensions();
    if w < 2 || h < 1 {
        return true;
    }
    let total = u64::from(w) * u64::from(h);
    let step = ((total as f64 / 250_000.0).sqrt().ceil() as u32).max(1);
    let mut colors: HashSet<[u8; 3]> = HashSet::new();
    let (mut samples, mut same) = (0u64, 0u64);
    let mut y = 0;
    while y < h {
        let mut x = 0;
        while x + 1 < w {
            let p = img.get_pixel(x, y).0;
            let q = img.get_pixel(x + 1, y).0;
            samples += 1;
            if p == q {
                same += 1;
            }
            if colors.len() <= 16_384 {
                colors.insert([p[0], p[1], p[2]]);
            }
            x += step;
        }
        y += step;
    }
    let flat = same as f64 / samples.max(1) as f64;
    colors.len() <= 256 || (flat >= 0.6 && colors.len() <= 16_384)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions() {
        let r = |x, y| Rect { x, y, w: 10, h: 10 };
        assert_eq!(position(r(0, 0), 300, 300), "上部偏左");
        assert_eq!(position(r(145, 145), 300, 300), "正中");
        assert_eq!(position(r(290, 290), 300, 300), "下部偏右");
        assert_eq!(position(r(145, 0), 300, 300), "上部正中");
    }

    #[test]
    fn fit_only_shrinks() {
        assert_eq!(fit(1000, 500, Some(2000), None), (1000, 500));
        assert_eq!(fit(3136, 1000, Some(1568), None), (1568, 500));
        let (w, h) = fit(4000, 3000, Some(1568), Some(1_150_000));
        assert!(w.max(h) <= 1568 && u64::from(w) * u64::from(h) <= 1_150_000);
        assert!(w >= 1230);
    }

    /// 3×2、每个像素不同：转正后左上角来自 EXIF 规定的原图角；框换算回原图裁再转正，和先转正再裁逐像素一样。
    #[test]
    fn orientations_and_raw_rects_on_3x2() {
        let img = RgbaImage::from_fn(3, 2, |x, y| {
            image::Rgba([x as u8 * 10, y as u8 * 10, 0, 255])
        });
        // EXIF：转正后左上角在原图的哪个角
        let corner = [
            (0, 0),
            (2, 0),
            (2, 1),
            (0, 1),
            (0, 0),
            (0, 1),
            (2, 1),
            (2, 0),
        ];
        for o in 1..=8u8 {
            let oriented = orient(img.clone(), o);
            let (cx, cy) = corner[usize::from(o) - 1];
            assert_eq!(oriented.get_pixel(0, 0), img.get_pixel(cx, cy), "方向 {o}");
            let (w, h) = oriented.dimensions();
            for r in [
                Rect {
                    x: 0,
                    y: 0,
                    w: 1,
                    h: 1,
                },
                Rect {
                    x: 1,
                    y: 0,
                    w: w - 1,
                    h: 1,
                },
                Rect {
                    x: 0,
                    y: 1,
                    w,
                    h: h - 1,
                },
                Rect { x: 0, y: 0, w, h },
            ] {
                let want = crop(&oriented, r).unwrap();
                let raw = raw_rect(r, o, w, h);
                let got = orient(crop(&img, raw).unwrap(), o);
                assert_eq!(got, want, "方向 {o}、框 {r:?}");
            }
        }
    }

    #[test]
    fn eight_orientations_move_the_top_left_pixel() {
        // 2×1 的图：左红右蓝
        let mut img = RgbaImage::new(2, 1);
        img.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
        img.put_pixel(1, 0, image::Rgba([0, 0, 255, 255]));
        assert_eq!(orient(img.clone(), 2).get_pixel(0, 0)[2], 255);
        assert_eq!(orient(img.clone(), 6).dimensions(), (1, 2));
        // 6：顺时针 90°，原来左边的红到上面
        assert_eq!(orient(img.clone(), 6).get_pixel(0, 0)[0], 255);
        // 8：逆时针 90°，原来右边的蓝到上面
        assert_eq!(orient(img.clone(), 8).get_pixel(0, 0)[2], 255);
        // 5：转置，红仍在左上
        assert_eq!(orient(img.clone(), 5).get_pixel(0, 0)[0], 255);
        // 7：反转置，蓝到左上
        assert_eq!(orient(img, 7).get_pixel(0, 0)[2], 255);
    }
}
