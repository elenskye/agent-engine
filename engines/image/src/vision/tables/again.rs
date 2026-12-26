//! 两种识别都没认出来的墨，单独再认一次。
//!
//! Vision 常把孤零零的一个数字（尤其是 `0`）当成图形跳过，裁出来、放大都没用；夹在两份认得的数字中间
//! 就认得了：`19` + 墨 + `19` 认成 `19019`，去掉两头就是它。一张表里的拼成一张图，只多认一次。

use super::Eyes;
use super::fill::{Filled, distance};
use super::grid::{Area, Grid, Point, Slot, sample};
use crate::Error;
use crate::vision::{Gray, span_range};
use engine_core::Cancel;

/// 拼图里数字画多高（像素）；比这矮的放大到这么高，更高的不缩。
const HEIGHT: f64 = 40.0;
/// 一次最多拼几段，再多的不认、照样标出来。
const MOST: usize = 240;
/// 墨和底色至少差这么多（0–255）；像素算不算墨，看过没过一半。
const CONTRAST: f64 = 60.0;
/// 和认得的数字的高比：长宽都不到这么多是污点，超过这么高、这么长的是图或几行连在一起，认不了。
const SPECK: f64 = 0.35;
const TALL: f64 = 1.8;
const LONG: f64 = 8.0;
/// 比数字矮这么多的（减号、点）放在半高处，别的照底边对齐。
const FLAT: f64 = 0.5;

/// 拉正的一格，黑字白底，255 是最浓的墨。
struct Patch {
    w: usize,
    h: usize,
    ink: Vec<u8>,
    scale: f64,
    /// 左上角，和沿行、沿列走一个像素（没放大前）在原图上走多少。
    origin: Point,
    along: Point,
    down: Point,
}

/// 一块墨在拉正的格子里的框，不含右下边。
#[derive(Clone, Copy, Debug, PartialEq)]
struct Blot {
    left: usize,
    top: usize,
    right: usize,
    bottom: usize,
}

impl Blot {
    fn w(self) -> usize {
        self.right - self.left
    }

    fn h(self) -> usize {
        self.bottom - self.top
    }

    fn union(self, o: Self) -> Self {
        Self {
            left: self.left.min(o.left),
            top: self.top.min(o.top),
            right: self.right.max(o.right),
            bottom: self.bottom.max(o.bottom),
        }
    }
}

impl Patch {
    fn new(gray: &Gray<'_>, slot: &Slot, scale: f64) -> Option<Self> {
        let [a, b, _, d] = slot.quad;
        let (width, height) = (distance(a, b), distance(a, d));
        let (w, h) = ((width * scale) as usize, (height * scale) as usize);
        if w < 4 || h < 4 || w * h > 16_000_000 {
            return None;
        }
        let step = |to: Point, long: f64| ((to.0 - a.0) / long, (to.1 - a.1) / long);
        let mut patch = Self {
            w,
            h,
            ink: Vec::with_capacity(w * h),
            scale,
            origin: a,
            along: step(b, width),
            down: step(d, height),
        };
        for y in 0..h {
            for x in 0..w {
                patch
                    .ink
                    .push(sample(gray, patch.outside(x as f64 + 0.5, y as f64 + 0.5)));
            }
        }
        // 底色是最常见的灰度，墨是离它最远的。
        let mut count = [0usize; 256];
        patch.ink.iter().for_each(|&p| count[usize::from(p)] += 1);
        let ground = (0..256).max_by_key(|&i| count[i]).unwrap_or(255) as f64;
        let far = |p: u8| (f64::from(p) - ground).abs();
        let most = patch.ink.iter().map(|&p| far(p)).fold(0.0, f64::max);
        if most < CONTRAST {
            return None;
        }
        for p in &mut patch.ink {
            *p = (far(*p) * 255.0 / most).round() as u8;
        }
        Some(patch)
    }

    /// 拉正的格子里的一点在原图上的哪里。
    fn outside(&self, x: f64, y: f64) -> Point {
        let (x, y) = (x / self.scale, y / self.scale);
        (
            self.origin.0 + self.along.0 * x + self.down.0 * y,
            self.origin.1 + self.along.1 * x + self.down.1 * y,
        )
    }

    /// 反过来（行、列两个方向当成垂直的）。
    fn inside(&self, p: Point) -> Point {
        let (dx, dy) = (p.0 - self.origin.0, p.1 - self.origin.1);
        (
            (dx * self.along.0 + dy * self.along.1) * self.scale,
            (dx * self.down.0 + dy * self.down.1) * self.scale,
        )
    }

    /// 连在一起的墨，去掉框线和伸进来的邻格的边角。
    fn blots(&self) -> Vec<Blot> {
        let mut seen = vec![false; self.ink.len()];
        let mut out = Vec::new();
        let mut stack = Vec::new();
        for start in 0..self.ink.len() {
            if seen[start] || self.ink[start] < 128 {
                continue;
            }
            seen[start] = true;
            stack.push(start);
            let mut count = 0;
            let mut blot = Blot {
                left: self.w,
                top: self.h,
                right: 0,
                bottom: 0,
            };
            while let Some(at) = stack.pop() {
                let (x, y) = (at % self.w, at / self.w);
                count += 1;
                blot = blot.union(Blot {
                    left: x,
                    top: y,
                    right: x + 1,
                    bottom: y + 1,
                });
                for ny in y.saturating_sub(1)..(y + 2).min(self.h) {
                    for nx in x.saturating_sub(1)..(x + 2).min(self.w) {
                        let next = ny * self.w + nx;
                        if !seen[next] && self.ink[next] >= 128 {
                            seen[next] = true;
                            stack.push(next);
                        }
                    }
                }
            }
            let flat = blot.h() * 6 < blot.w() || blot.h() as f64 <= 4.0 * self.scale;
            let across = blot.w() * 2 >= self.w && flat;
            let upright = blot.h() * 10 >= self.h * 7 && blot.w() * 8 < blot.h();
            let frame = blot.w() * 10 >= self.w * 9 && blot.h() * 10 >= self.h * 8;
            let edge =
                blot.top == 0 || blot.bottom == self.h || blot.left == 0 || blot.right == self.w;
            let sliver = edge && (blot.h() * 4 < self.h || blot.w() as f64 <= 4.0 * self.scale);
            // 拐角连着的两三条边：框大、墨少。
            let hollow = edge
                && count * 5 < blot.w() * blot.h()
                && (blot.w() * 3 >= self.w || blot.h() * 2 >= self.h);
            // 从一边通到对边的也是线，带着两头的横线接头。
            let through =
                blot.top == 0 && blot.bottom == self.h || blot.left == 0 && blot.right == self.w;
            if !through && !across && !upright && !frame && !sliver && !hollow {
                out.push(blot);
            }
        }
        out
    }

    fn quad(&self, b: Blot) -> [Point; 4] {
        let at = |x: usize, y: usize| self.outside(x as f64, y as f64);
        [
            at(b.left, b.top),
            at(b.right, b.top),
            at(b.right, b.bottom),
            at(b.left, b.bottom),
        ]
    }
}

/// 挨着的墨并成一段：上下搭着、左右空得不到 `gap`。
fn runs(mut blots: Vec<Blot>, gap: f64) -> Vec<Blot> {
    blots.sort_by_key(|b| b.left);
    let mut out: Vec<Blot> = Vec::new();
    for blot in blots {
        let touching = |old: &Blot| {
            let both = old.bottom.min(blot.bottom) as f64 - old.top.max(blot.top) as f64;
            // 一上一下的两截（`=`、`i` 的点）也算。
            let stacked = -both <= gap * 0.5 && blot.left < old.right;
            (both > 0.0 && blot.left as f64 - old.right as f64 <= gap) || stacked
        };
        match out.iter().rposition(touching) {
            Some(at) => out[at] = out[at].union(blot),
            None => out.push(blot),
        }
    }
    out
}

/// 夹在两边的数字。
struct Anchor {
    text: String,
    patch: Patch,
    blot: Blot,
}

/// 一段没认出来的墨。
struct Piece {
    cell: usize,
    patch: usize,
    blot: Blot,
}

/// 找一格两到四位的数字，两种识别认得一样、墨也只有这一段。
fn anchor(gray: &Gray<'_>, grid: &Grid, filled: &Filled) -> Option<Anchor> {
    let mut tried = 0;
    for digits in [true, false] {
        for (slot, pieces) in grid.cells.iter().zip(&filled.cells) {
            let [piece] = pieces.as_slice() else {
                continue;
            };
            let fits = (2..=4).contains(&piece.text.len())
                && piece.text.chars().all(|c| {
                    if digits {
                        c.is_ascii_digit()
                    } else {
                        c.is_ascii_alphanumeric()
                    }
                });
            if !fits || piece.confidence < 0.5 || slot.text.trim() != piece.text || tried > 20 {
                continue;
            }
            tried += 1;
            // 先量一遍墨有多高，再按要的高度取一遍。
            let measure = |scale: f64| {
                let patch = Patch::new(gray, slot, scale)?;
                let found = runs(patch.blots(), f64::INFINITY);
                match found[..] {
                    // 比行还高的带着框线，不是单独的数字。
                    [blot] if blot.h() as f64 <= piece.height * scale * 1.2 => Some((patch, blot)),
                    _ => None,
                }
            };
            let Some((_, rough)) = measure(1.0) else {
                continue;
            };
            let Some((patch, blot)) = measure((HEIGHT / rough.h() as f64).clamp(1.0, 4.0)) else {
                continue;
            };
            return Some(Anchor {
                text: piece.text.clone(),
                patch,
                blot,
            });
        }
    }
    None
}

/// 把没认出来的墨补上，补不上的在 `filled.unread` 里标出来。
pub(super) fn read(
    gray: &Gray<'_>,
    grid: &Grid,
    filled: &mut Filled,
    eyes: &mut impl Eyes,
    cancel: &Cancel,
) -> Result<(), Error> {
    let anchor = anchor(gray, grid, filled);
    // 没有认得的数字可比，就按表里字的行高估（数字的高约是行高的七成）。
    let typical = {
        let mut heights: Vec<f64> = filled.cells.iter().flatten().map(|p| p.height).collect();
        heights.sort_by(f64::total_cmp);
        heights.get(heights.len() / 2).copied()
    };
    let (scale, tall) = match (&anchor, typical) {
        (Some(a), _) => (a.patch.scale, a.blot.h() as f64),
        (None, Some(height)) => (1.0, height * 0.7),
        (None, None) => return Ok(()),
    };
    let placed: Vec<_> = filled
        .cells
        .iter()
        .flatten()
        .map(|p| {
            (
                Area::around(p.corners.iter().copied()),
                p.corners.clone(),
                p.height,
            )
        })
        .collect();
    let mut patches = Vec::new();
    let mut pieces = Vec::new();
    for (cell, slot) in grid.cells.iter().enumerate() {
        cancel.check()?;
        let Some(patch) = Patch::new(gray, slot, scale) else {
            continue;
        };
        // 认出来的字占的地方，四周放宽一点（上下标、标点常在框外）。伸进来的邻格的字也算。
        let bounds = Area::around(slot.quad);
        let known: Vec<_> = placed
            .iter()
            .filter(|(area, ..)| area.shared(bounds) > 0.0)
            .map(|(_, corners, height)| {
                let area = Area::around(corners.iter().map(|&c| patch.inside(c)));
                (area, height * scale * 0.35)
            })
            .collect();
        let left = patch.blots().into_iter().filter(|b| {
            let x = (b.left + b.right) as f64 / 2.0;
            let y = (b.top + b.bottom) as f64 / 2.0;
            !known.iter().any(|(a, by)| {
                (a.left - by..a.right + by).contains(&x) && (a.top - by..a.bottom + by).contains(&y)
            })
        });
        for blot in runs(left.collect(), tall * 0.6) {
            let (w, h) = (blot.w() as f64, blot.h() as f64);
            // 已经有字的格子里，矮的多半是漏下的标点、下划线。
            if h.max(w) < tall * SPECK || !filled.cells[cell].is_empty() && h < tall * FLAT {
                continue;
            }
            if h <= tall * TALL && w <= tall * LONG && pieces.len() < MOST {
                pieces.push(Piece {
                    cell,
                    patch: patches.len(),
                    blot,
                });
            } else {
                filled.unread[cell] = true;
            }
        }
        patches.push(patch);
    }
    if pieces.is_empty() {
        return Ok(());
    }
    let texts = match anchor {
        Some(anchor) => {
            let sheet = Sheet::new(&anchor, &patches, &pieces);
            cancel.check()?;
            sheet.read(&eyes.lines(&sheet.gray())?, &anchor.text)
        }
        None => vec![None; pieces.len()],
    };
    for (piece, text) in pieces.iter().zip(texts) {
        match text {
            Some((text, confidence)) => {
                let quad = patches[piece.patch].quad(piece.blot);
                filled.add(piece.cell, text, confidence, quad);
            }
            None => filled.unread[piece.cell] = true,
        }
    }
    Ok(())
}

/// 拼好的图：每段一格，两边各夹一份认得的数字。
struct Sheet {
    w: usize,
    h: usize,
    pixels: Vec<u8>,
    columns: usize,
    pitch: (usize, usize),
    count: usize,
}

impl Sheet {
    fn new(anchor: &Anchor, patches: &[Patch], pieces: &[Piece]) -> Self {
        let tall = anchor.blot.h();
        let gap = (tall / 7).max(2);
        let widest = pieces.iter().map(|p| p.blot.w()).max().unwrap_or(0);
        // 各段之间空出三个字高，不会被认成一行。
        let pitch = (
            anchor.blot.w() * 2 + widest + gap * 2 + tall * 3,
            tall * 5 / 2,
        );
        let square = (pieces.len() * pitch.1) as f64 / pitch.0 as f64;
        let columns = (square.sqrt().ceil() as usize).clamp(1, pieces.len());
        let (w, h) = (
            columns * pitch.0 + tall,
            pieces.len().div_ceil(columns) * pitch.1 + tall,
        );
        let mut sheet = Self {
            w,
            h,
            pixels: vec![255; w * h],
            columns,
            pitch,
            count: pieces.len(),
        };
        for (index, piece) in pieces.iter().enumerate() {
            let mut x = index % columns * pitch.0 + tall * 3 / 2;
            let bottom = index / columns * pitch.1 + tall * 9 / 4;
            sheet.draw(&anchor.patch, anchor.blot, x, bottom);
            x += anchor.blot.w() + gap;
            let blot = piece.blot;
            let lift = if (blot.h() as f64) < tall as f64 * FLAT {
                (tall - blot.h()) / 2
            } else {
                0
            };
            sheet.draw(&patches[piece.patch], blot, x, bottom - lift);
            x += blot.w() + gap;
            sheet.draw(&anchor.patch, anchor.blot, x, bottom);
        }
        sheet
    }

    /// 底边对着 `bottom` 画上一块墨，带一圈抗锯齿的边。
    fn draw(&mut self, patch: &Patch, blot: Blot, x: usize, bottom: usize) {
        let top = bottom.saturating_sub(blot.h());
        for row in blot.top.saturating_sub(1)..(blot.bottom + 1).min(patch.h) {
            for column in blot.left.saturating_sub(1)..(blot.right + 1).min(patch.w) {
                let (to_x, to_y) = (x + column, top + row);
                if to_x < blot.left || to_y < blot.top {
                    continue;
                }
                let (to_x, to_y) = (to_x - blot.left, to_y - blot.top);
                if to_x < self.w && to_y < self.h {
                    let pixel = &mut self.pixels[to_y * self.w + to_x];
                    *pixel = (*pixel).min(255 - patch.ink[row * patch.w + column]);
                }
            }
        }
    }

    fn gray(&self) -> Gray<'_> {
        Gray {
            width: self.w as u32,
            height: self.h as u32,
            stride: self.w,
            pixels: &self.pixels,
        }
    }

    /// 每段认成了什么：两头正好是夹的数字，中间就是它。
    fn read(&self, lines: &[crate::vision::Line], anchor: &str) -> Vec<Option<(String, f32)>> {
        let mut slots = vec![(Vec::new(), 1f32); self.count];
        for line in lines {
            for (at, c) in line.text.char_indices().filter(|(_, c)| !c.is_whitespace()) {
                let (from, to) = span_range(&line.text, at..at + c.len_utf8(), &line.spans)
                    .unwrap_or((0.0, 1.0));
                let b = line.bounds;
                let x = (b.x + b.width * (from + to) / 2.0) * self.w as f64;
                let y = (1.0 - b.y - b.height / 2.0) * self.h as f64;
                let column = (x / self.pitch.0 as f64) as usize;
                let row = (y / self.pitch.1 as f64) as usize;
                let index = row * self.columns + column;
                if column < self.columns && index < self.count {
                    slots[index].0.push((x, c));
                    slots[index].1 = slots[index].1.min(line.confidence);
                }
            }
        }
        slots
            .into_iter()
            .map(|(mut chars, confidence)| {
                chars.sort_by(|a: &(f64, char), b| a.0.total_cmp(&b.0));
                let text: String = chars.into_iter().map(|c| c.1).collect();
                let inner = text.strip_prefix(anchor)?.strip_suffix(anchor)?;
                (!inner.is_empty()).then(|| (inner.to_owned(), confidence))
            })
            .collect()
    }
}
