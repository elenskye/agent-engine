//! 看字朝哪边：同一行字，读的方向定了，还分不出是横躺的横排还是竖排（字的上边一个朝侧面、一个朝行首）。
//! 把字一个个剪下来重新摆成一横行，猜它是竖排；猜对了普通识别就认得出，猜错了字是躺着的，认不出。

use crate::Error;
use crate::vision::pose::{Steps, score};
use crate::vision::{Gray, Quad};

/// 剪出来的字高和行距、字距（像素），四周留的白边和字高一样。
const SIDE: usize = 48;
const GAP: usize = 4;
/// 剪几行、每行最多几个字。
const ROWS: usize = 3;
const LETTERS: usize = 16;
/// 按置信度加权认出的字不到剪的这么多，就算认不出。
const LEAST: f64 = 0.1;

/// 一行字：四角（从文字自己的左上角起）和字数。
pub(super) type Sample = (Quad, usize);

/// 是哪一种。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Kind {
    /// 字的上边朝着行首：竖排。
    Vertical,
    /// 字的上边垂直于读的方向：横排。
    Horizontal,
    /// 两样都认不出。
    Unclear,
}

/// `samples` 先给最有把握的，只看前几行。
pub(super) fn kind(
    gray: &Gray<'_>,
    samples: &[Sample],
    steps: &mut impl Steps,
) -> Result<Kind, Error> {
    let samples = &samples[..samples.len().min(ROWS)];
    let letters: usize = samples.iter().map(|&(_, n)| n.min(LETTERS)).sum();
    let mut read = |vertical| {
        let (pixels, width, height) = lay(gray, samples, vertical);
        let lines = steps.glance(&Gray {
            width: width as u32,
            height: height as u32,
            stride: width,
            pixels: &pixels,
        })?;
        Ok::<_, Error>(score(&lines) / letters.max(1) as f64)
    };
    if letters == 0 {
        return Ok(Kind::Unclear);
    }
    let vertical = read(true)?;
    let horizontal = read(false)?;
    Ok(if vertical.max(horizontal) < LEAST {
        Kind::Unclear
    } else if vertical > horizontal {
        Kind::Vertical
    } else {
        Kind::Horizontal
    })
}

/// 每个样本摆成一横行。`vertical` 时一个字一个字转正，不然整行拉平。
fn lay(gray: &Gray<'_>, samples: &[Sample], vertical: bool) -> (Vec<u8>, usize, usize) {
    let (w, h) = (f64::from(gray.width), f64::from(gray.height));
    let pixel = |x: f64, y: f64| {
        let inside = x >= 0.0 && y >= 0.0 && x < w && y < h;
        inside.then(|| gray.pixels[y as usize * gray.stride + x as usize])
    };
    // 字宽窄不一，拉平的行按两倍字高算最宽。
    let width = LETTERS * SIDE * 2 + SIDE * 2;
    let height = samples.len() * SIDE * 2 + SIDE;
    let mut out = vec![255; width * height];
    let mut used = 0;
    for (row, &(quad, count)) in samples.iter().enumerate() {
        // 图上的像素，y 向下。
        let [tl, tr, br, bl] = quad.map(|(x, y)| (x * w, (1.0 - y) * h));
        let middle = |a: (f64, f64), b: (f64, f64)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        let (start, end) = (middle(tl, bl), middle(tr, br));
        let long = (end.0 - start.0).hypot(end.1 - start.1);
        let thick = ((tl.0 - bl.0).hypot(tl.1 - bl.1) + (tr.0 - br.0).hypot(tr.1 - br.1)) / 2.0;
        if long < 1.0 || thick < 1.0 {
            continue;
        }
        // 沿着读的方向，和往行的下边（竖排是往左）的方向。
        let along = ((end.0 - start.0) / long, (end.1 - start.1) / long);
        let across = (-along.1, along.0);
        let pitch = long / count as f64;
        let scale = thick / SIDE as f64;
        let at = |a: f64, c: f64| {
            pixel(
                start.0 + along.0 * a + across.0 * c,
                start.1 + along.1 * a + across.1 * c,
            )
        };
        let top = SIDE + row * SIDE * 2;
        let half = SIDE as f64 / 2.0;
        let shown = count.min(LETTERS);
        if vertical {
            let tall = ((pitch / scale) as usize).min(SIDE * 3 / 2);
            for (n, x) in (0..shown).flat_map(|n| (0..SIDE).map(move |x| (n, x))) {
                let column = SIDE + n * (SIDE + GAP) + x;
                for y in 0..tall {
                    let a = n as f64 * pitch + y as f64 * scale;
                    if let Some(p) = at(a, (half - x as f64) * scale) {
                        out[(top + y) * width + column] = p;
                    }
                }
                used = used.max(column + 1);
            }
        } else {
            let wide = ((pitch * shown as f64 / scale) as usize).min(width - SIDE * 2);
            for y in 0..SIDE {
                for x in 0..wide {
                    if let Some(p) = at(x as f64 * scale, (y as f64 - half) * scale) {
                        out[(top + y) * width + SIDE + x] = p;
                    }
                }
            }
            used = used.max(SIDE + wide);
        }
    }
    // 右边多出来的空白剪掉。
    let kept = (used + SIDE).min(width);
    let out = out
        .chunks_exact(width)
        .flat_map(|row| row[..kept].iter().copied())
        .collect();
    (out, kept, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一列四个字，每个字 10×10，上半黑下半白：转正以后每个字还是上半黑。
    #[test]
    fn letters_are_cut_out_and_set_upright() {
        let (w, h) = (30, 60);
        let mut pixels = vec![255; w * h];
        for y in 10..50 {
            for x in 10..20 {
                if (y - 10) % 10 < 5 {
                    pixels[y * w + x] = 0;
                }
            }
        }
        let gray = Gray {
            width: w as u32,
            height: h as u32,
            stride: w,
            pixels: &pixels,
        };
        let at = |x: f64, y: f64| (x / w as f64, 1.0 - y / h as f64);
        // 竖排的「上边」是这一列的右侧。
        let quad = [
            at(20.0, 10.0),
            at(20.0, 50.0),
            at(10.0, 50.0),
            at(10.0, 10.0),
        ];
        let (out, width, height) = lay(&gray, &[(quad, 4)], true);
        assert_eq!((width, height), (SIDE * 6 + GAP * 3, SIDE * 3));
        for n in 0..4 {
            let x = SIDE + n * (SIDE + GAP) + SIDE / 2;
            assert_eq!(out[(SIDE + 5) * width + x], 0, "第 {n} 个字的上半");
            assert_eq!(out[(SIDE * 2 - 5) * width + x], 255, "第 {n} 个字的下半");
        }
        // 当横排拉平：黑白变成左右相间。
        let (out, width, _) = lay(&gray, &[(quad, 4)], false);
        let row = &out[(SIDE + SIDE / 2) * width..][..width];
        assert_eq!((row[SIDE + 5], row[SIDE * 2 - 5]), (0, 255));
    }
}
