//! 表格在哪、怎么分格：整张看一遍，再把每张表裁出来看一遍（系统把图缩到固定大小看，密的表裁出来才分得准），
//! 长条图、密排的大图先切块。坐标是原图的像素，左上角为原点。

use super::fill::{self, Word, distance};
use super::{Eyes, Found};
use crate::Error;
use crate::vision::{Gray, Line, Page, tiles};
use engine_core::Cancel;
use std::ops::Range;

pub(super) type Point = (f64, f64);

/// 裁出来看时四周留的白（图长边的比例，另加几个像素）。
const MARGIN: f64 = 0.015;
const MARGIN_PIXELS: f64 = 12.0;
/// 表格占到图的宽和高这么多，裁不裁一样。
const FULL: f64 = 0.8;
/// 裁出来的那遍至少要收得下整张那遍的这么多字，才用它（太扁的裁图有时把几行并成一行）。
const KEEP: f64 = 0.85;
/// 密排的大图整张看会漏掉表。一块里有这么多短行（宽不到图宽的这个比例）不在找到的表里，就切块再找。
const LOOSE: usize = 12;
const SHORT: f64 = 0.15;
/// 两块重叠到较小那块的这么多，算同一张表。
const SAME: f64 = 0.5;
/// 重叠不到这么多，只是边挨着边。
const TOUCH: f64 = 0.02;
/// 接上下两截时，列边最多差这么多（表宽的比例）；表斜过这么多度就不接。
const COLUMN: f64 = 0.04;
const LEVEL: f64 = 2.0;

/// 边偏过这么多（占边长的比例，且不止几个像素）就先拉正。
const SKEW: f64 = 0.012;
const SKEW_PIXELS: f64 = 4.0;
/// 拉正的图最大这么多像素。
const MOST_PIXELS: f64 = 60_000_000.0;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Grid {
    pub rows: usize,
    pub cols: usize,
    pub cells: Vec<Slot>,
}

/// 一格，还没放普通识别的字。
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Slot {
    pub rows: Range<usize>,
    pub cols: Range<usize>,
    pub text: String,
    pub confidence: f32,
    /// 左上、右上、右下、左下，按字的方向。
    pub quad: [Point; 4],
}

/// 横平竖直的框。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Area {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

impl Area {
    pub(super) fn around(points: impl IntoIterator<Item = Point>) -> Self {
        let mut area = Self {
            left: f64::INFINITY,
            top: f64::INFINITY,
            right: f64::NEG_INFINITY,
            bottom: f64::NEG_INFINITY,
        };
        for (x, y) in points {
            area.left = area.left.min(x);
            area.top = area.top.min(y);
            area.right = area.right.max(x);
            area.bottom = area.bottom.max(y);
        }
        area
    }

    fn size(self) -> f64 {
        (self.right - self.left).max(0.0) * (self.bottom - self.top).max(0.0)
    }

    fn union(self, other: Self) -> Self {
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    /// 两块重叠的部分占较小那块多少。
    pub(super) fn shared(self, other: Self) -> f64 {
        let both = Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        };
        both.size() / self.size().min(other.size()).max(1.0)
    }

    fn holds(self, (x, y): Point) -> bool {
        (self.left..=self.right).contains(&x) && (self.top..=self.bottom).contains(&y)
    }
}

impl Grid {
    pub(super) fn area(&self) -> Area {
        Area::around(self.cells.iter().flat_map(|cell| cell.quad))
    }

    /// 收得下几格字。一个词被竖线切开、几行并进一格，数就会少。
    fn worth(&self, words: &[Word]) -> f64 {
        let (held, split) = fill::held(self, words);
        held as f64 - 2.0 * split as f64
    }

    /// 行的方向偏了多少度，逆时针为正。
    pub(super) fn angle(&self) -> f64 {
        let first = self.cells.iter().filter(|c| c.rows.start == 0);
        let from = first.clone().min_by_key(|c| c.cols.start);
        let to = first.max_by_key(|c| c.cols.end);
        from.zip(to).map_or(0.0, |(from, to)| {
            let (a, b) = (from.quad[0], to.quad[1]);
            (a.1 - b.1).atan2(b.0 - a.0).to_degrees()
        })
    }

    /// 整张表的四角，按字的方向从左上角起。角上的格子缺了就没有。
    fn outline(&self) -> Option<[Point; 4]> {
        let corner = |row: usize, col: usize, at: usize| {
            let mut cells = self.cells.iter();
            let cell = cells.find(|c| c.rows.contains(&row) && c.cols.contains(&col))?;
            Some(cell.quad[at])
        };
        let (bottom, right) = (self.rows - 1, self.cols - 1);
        Some([
            corner(0, 0, 0)?,
            corner(0, right, 1)?,
            corner(bottom, right, 2)?,
            corner(bottom, 0, 3)?,
        ])
    }

    /// 这遍没认出字的格子，借另一遍同一格的字来对照。
    fn borrow(&mut self, other: &[Self]) {
        for cell in self.cells.iter_mut().filter(|c| c.text.is_empty()) {
            let area = Area::around(cell.quad);
            let same = |c: &&Slot| {
                let b = Area::around(c.quad);
                area.shared(b) > 0.8 && b.size() < area.size() * 1.5 && area.size() < b.size() * 1.5
            };
            if let Some(from) = other.iter().flat_map(|g| &g.cells).find(same) {
                cell.text.clone_from(&from.text);
                cell.confidence = from.confidence;
            }
        }
    }

    /// 各列的左边、最后一列的右边。
    fn columns(&self) -> Vec<f64> {
        let mut edges = vec![Vec::new(); self.cols + 1];
        for cell in &self.cells {
            edges[cell.cols.start].push(cell.quad[0].0);
            edges[cell.cols.end].push(cell.quad[1].0);
        }
        edges
            .into_iter()
            .map(|mut at| {
                at.sort_by(f64::total_cmp);
                at.get(at.len() / 2).copied().unwrap_or(f64::NAN)
            })
            .collect()
    }

    /// 各行的上边、最后一行的下边。
    fn row_edges(&self) -> Vec<f64> {
        let mut edges = vec![f64::NAN; self.rows + 1];
        for cell in &self.cells {
            for (at, y) in [
                (cell.rows.start, cell.quad[0].1),
                (cell.rows.end, cell.quad[3].1),
            ] {
                if edges[at].is_nan() {
                    edges[at] = y;
                }
            }
        }
        edges
    }

    /// 下面那截接到这截后面：列对得上，重叠的地方两截各有一条差不多高的行线，从那里换过去。
    fn joined(&self, below: &Self) -> Option<Self> {
        let (a, b) = (self.area(), below.area());
        let width = a.right - a.left;
        if self.cols != below.cols
            || self.angle().abs() > LEVEL
            || below.angle().abs() > LEVEL
            || b.bottom <= a.bottom
            || b.top <= a.top
            || !self
                .columns()
                .iter()
                .zip(below.columns())
                .all(|(x, y)| (x - y).abs() <= width * COLUMN)
        {
            return None;
        }
        let (upper, lower) = (self.row_edges(), below.row_edges());
        let pitch = (a.bottom - a.top) / self.rows as f64;
        let middle = (a.bottom + b.top) / 2.0;
        let (from, to) = upper
            .iter()
            .enumerate()
            .flat_map(|(i, y)| lower.iter().enumerate().map(move |(j, z)| (i, j, *y, *z)))
            .filter(|(_, _, y, z)| (y - z).abs() <= pitch * 0.35)
            // 合并的格子不能从中间切开。
            .filter(|&(i, j, ..)| !self.cuts(i) && !below.cuts(j))
            .min_by(|a, b| (a.2 - middle).abs().total_cmp(&(b.2 - middle).abs()))
            .map(|(i, j, ..)| (i, j))?;
        let shift = |rows: &Range<usize>| rows.start - to + from..rows.end - to + from;
        let kept = self.cells.iter().filter(|c| c.rows.end <= from).cloned();
        let added = below
            .cells
            .iter()
            .filter(|c| c.rows.start >= to)
            .map(|c| Slot {
                rows: shift(&c.rows),
                ..c.clone()
            });
        Some(Self {
            rows: from + below.rows - to,
            cols: self.cols,
            cells: kept.chain(added).collect(),
        })
    }

    /// 去掉和上面那张表重叠的头几行；剩不到两行就没有了。
    fn below(&self, other: &Self) -> Option<Self> {
        let (a, b) = (other.area(), self.area());
        if a.shared(b) <= TOUCH {
            return Some(self.clone());
        }
        let pitch = (b.bottom - b.top) / self.rows as f64;
        let edges = self.row_edges();
        let from = (0..self.rows)
            .find(|&row| !self.cuts(row) && edges[row] >= a.bottom - pitch * 0.35)
            .filter(|&row| self.rows - row >= 2)?;
        let kept = self.cells.iter().filter(|c| c.rows.start >= from);
        Some(Self {
            rows: self.rows - from,
            cols: self.cols,
            cells: kept
                .map(|c| Slot {
                    rows: c.rows.start - from..c.rows.end - from,
                    ..c.clone()
                })
                .collect(),
        })
    }

    fn cuts(&self, row: usize) -> bool {
        self.cells
            .iter()
            .any(|c| c.rows.start < row && row < c.rows.end)
    }
}

/// 裁一块图。
#[derive(Clone, Copy)]
struct Crop {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

/// 找出全部表格，从上到下。
pub(super) fn find(
    gray: &Gray<'_>,
    words: &[Word],
    page: &Page,
    eyes: &mut impl Eyes,
    cancel: &Cancel,
) -> Result<Vec<Grid>, Error> {
    let (w, h) = (gray.width as usize, gray.height as usize);
    let everything = Crop { x: 0, y: 0, w, h };
    let strip = tiles::strip(w, h);
    let mut found = if strip {
        Vec::new()
    } else {
        look(gray, everything, page, eyes)?
    };
    let windows = tiles::windows(w, h);
    if strip || windows.len() > 1 {
        let known: Vec<Area> = found.iter().map(Grid::area).collect();
        let loose = loose(&page.lines, (w as f64, h as f64), &known);
        for (x, y, w, h) in windows {
            let window = Area {
                left: x as f64,
                top: y as f64,
                right: (x + w) as f64,
                bottom: (y + h) as f64,
            };
            if loose.iter().filter(|&&p| window.holds(p)).count() >= LOOSE {
                cancel.check()?;
                found.extend(look(gray, Crop { x, y, w, h }, page, eyes)?);
            }
        }
    }
    let mut out: Vec<Grid> = Vec::new();
    for (area, first) in groups(found) {
        cancel.check()?;
        let margin = w.max(h) as f64 * MARGIN + MARGIN_PIXELS;
        let from = |at: f64| (at - margin).floor().max(0.0) as usize;
        let to = |at: f64, end: usize| ((at + margin).ceil() as usize).min(end);
        let (x, y) = (from(area.left), from(area.top));
        let crop = Crop {
            x,
            y,
            w: to(area.right, w) - x,
            h: to(area.bottom, h) - y,
        };
        let first = stitch(first);
        let outline = match &first[..] {
            [grid] => grid.outline().filter(skewed),
            _ => None,
        };
        let full = crop.w as f64 >= w as f64 * FULL && crop.h as f64 >= h as f64 * FULL;
        let mut again = match outline {
            Some(outline) => {
                cancel.check()?;
                straighten(gray, outline, margin, eyes)?
            }
            None if full => Vec::new(),
            None => look(gray, crop, page, eyes)?,
        };
        // 旁边的字、别的表也裁进来一点，不是这张的不要。
        again.retain(|grid| {
            let b = grid.area();
            area.holds(((b.left + b.right) / 2.0, (b.top + b.bottom) / 2.0))
        });
        let worth = |grids: &[Grid]| grids.iter().map(|g| g.worth(words)).sum::<f64>();
        let better = !again.is_empty() && worth(&again) >= worth(&first) * KEEP;
        if better {
            again.iter_mut().for_each(|grid| grid.borrow(&first));
        }
        for grid in if better { again } else { first } {
            if out.iter().all(|old| old.area().shared(grid.area()) < SAME) {
                out.push(grid);
            }
        }
    }
    out.sort_by(|a, b| {
        let (a, b) = (a.area(), b.area());
        (a.top, a.left)
            .partial_cmp(&(b.top, b.left))
            .expect("坐标都是有限的数")
    });
    Ok(apart(out))
}

/// 短的行的中心，已经找到的表里的不算。
fn loose(lines: &[Line], (w, h): (f64, f64), known: &[Area]) -> Vec<Point> {
    lines
        .iter()
        .map(|line| line.bounds)
        .filter(|b| (b.width * w).max(b.height * h) < w.min(h) * SHORT)
        .map(|b| ((b.x + b.width / 2.0) * w, (1.0 - b.y - b.height / 2.0) * h))
        .filter(|&p| known.iter().all(|area| !area.holds(p)))
        .collect()
}

/// 看一块，格子换回原图的像素。镜像的翻过来、横躺和倒着的转正了看：文档识别虽然哪个方向都认，
/// 合并的格子却只有正着才稳。
fn look(
    gray: &Gray<'_>,
    crop: Crop,
    page: &Page,
    eyes: &mut impl Eyes,
) -> Result<Vec<Grid>, Error> {
    let quarters = (-page.turned / 90.0).round().rem_euclid(4.0) as u8;
    // 转正后的一点（左上角为原点，0–1）在这一块里的哪里。
    let place = |(mut x, mut y): Point| {
        for _ in 0..quarters {
            (x, y) = (1.0 - y, x);
        }
        (if page.mirrored { 1.0 - x } else { x }, y)
    };
    let (w, h) = if quarters.is_multiple_of(2) {
        (crop.w, crop.h)
    } else {
        (crop.h, crop.w)
    };
    let whole = crop.w == gray.width as usize && crop.h == gray.height as usize;
    let turned: Vec<u8>;
    let view = if whole && quarters == 0 && !page.mirrored {
        Gray { ..*gray }
    } else {
        let pixel = |x: usize, y: usize| {
            let at = ((x as f64 + 0.5) / w as f64, (y as f64 + 0.5) / h as f64);
            let (x, y) = place(at);
            let (x, y) = ((x * crop.w as f64) as usize, (y * crop.h as f64) as usize);
            let (x, y) = (x.min(crop.w - 1), y.min(crop.h - 1));
            gray.pixels[(crop.y + y) * gray.stride + crop.x + x]
        };
        turned = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .map(|(x, y)| pixel(x, y))
            .collect();
        Gray {
            width: w as u32,
            height: h as u32,
            stride: w,
            pixels: &turned,
        }
    };
    let found = eyes.tables(&view)?;
    Ok(grids(found, |(x, y)| {
        let (x, y) = place((x, 1.0 - y));
        (
            crop.x as f64 + x * crop.w as f64,
            crop.y as f64 + y * crop.h as f64,
        )
    }))
}

/// 四边有一条偏得多，就是拍歪、斜放的，要拉正了再看：文档识别在歪的图上常把跨几行的格子分错。
fn skewed(quad: &[Point; 4]) -> bool {
    (0..4).any(|i| {
        let (a, b) = (quad[i], quad[(i + 1) % 4]);
        let (dx, dy) = ((b.0 - a.0).abs(), (b.1 - a.1).abs());
        dx.min(dy) > (dx.max(dy) * SKEW).max(SKEW_PIXELS)
    })
}

/// 单位正方形到任意四边形的透视变换。
struct Projection([f64; 8]);

impl Projection {
    fn new([a, b, c, d]: [Point; 4]) -> Option<Self> {
        let sum = (a.0 - b.0 + c.0 - d.0, a.1 - b.1 + c.1 - d.1);
        let (p, q) = ((b.0 - c.0, b.1 - c.1), (d.0 - c.0, d.1 - c.1));
        let area = p.0 * q.1 - q.0 * p.1;
        if area.abs() < 1.0 {
            return None;
        }
        let g = (sum.0 * q.1 - q.0 * sum.1) / area;
        let h = (p.0 * sum.1 - sum.0 * p.1) / area;
        Some(Self([
            b.0 - a.0 + g * b.0,
            d.0 - a.0 + h * d.0,
            a.0,
            b.1 - a.1 + g * b.1,
            d.1 - a.1 + h * d.1,
            a.1,
            g,
            h,
        ]))
    }

    fn at(&self, (u, v): Point) -> Point {
        let [a, b, c, d, e, f, g, h] = self.0;
        let far = g * u + h * v + 1.0;
        ((a * u + b * v + c) / far, (d * u + e * v + f) / far)
    }
}

/// 把 `outline` 围着的表拉正，连同四周的 `margin` 看一遍。
fn straighten(
    gray: &Gray<'_>,
    outline: [Point; 4],
    margin: f64,
    eyes: &mut impl Eyes,
) -> Result<Vec<Grid>, Error> {
    let [a, b, c, d] = outline;
    let width = distance(a, b).max(distance(d, c));
    let height = distance(a, d).max(distance(b, c));
    let Some(projection) = Projection::new(outline) else {
        return Ok(Vec::new());
    };
    let (w, h) = (width + margin * 2.0, height + margin * 2.0);
    if !(w * h).is_finite() || w * h > MOST_PIXELS {
        return Ok(Vec::new());
    }
    // 拉正的图上的一点（像素）在原图的哪里。
    let place = |(x, y): Point| projection.at(((x - margin) / width, (y - margin) / height));
    let (columns, rows) = (w as usize, h as usize);
    let pixels: Vec<u8> = (0..rows)
        .flat_map(|y| (0..columns).map(move |x| (x as f64 + 0.5, y as f64 + 0.5)))
        .map(|at| sample(gray, place(at)))
        .collect();
    let view = Gray {
        width: columns as u32,
        height: rows as u32,
        stride: columns,
        pixels: &pixels,
    };
    let found = eyes.tables(&view)?;
    Ok(grids(found, |(x, y)| {
        place((x * columns as f64, (1.0 - y) * rows as f64))
    }))
}

/// 图上一点的灰度，两个像素之间按距离取；图外面照最近的边。
pub(super) fn sample(gray: &Gray<'_>, (x, y): Point) -> u8 {
    let clamp = |v: f64, most: u32| (v - 0.5).clamp(0.0, f64::from(most - 1));
    let (x, y) = (clamp(x, gray.width), clamp(y, gray.height));
    let (left, top) = (x as usize, y as usize);
    let (right, below) = (
        (left + 1).min(gray.width as usize - 1),
        (top + 1).min(gray.height as usize - 1),
    );
    let (fx, fy) = (x - left as f64, y - top as f64);
    let at = |x: usize, y: usize| f64::from(gray.pixels[y * gray.stride + x]);
    let upper = at(left, top) * (1.0 - fx) + at(right, top) * fx;
    let lower = at(left, below) * (1.0 - fx) + at(right, below) * fx;
    (upper * (1.0 - fy) + lower * fy).round() as u8
}

fn grids(found: Vec<Found>, place: impl Fn(Point) -> Point) -> Vec<Grid> {
    let mut out: Vec<(usize, Grid)> = Vec::new();
    for cell in found {
        if out.last().is_none_or(|(table, _)| *table != cell.table) {
            let grid = Grid {
                rows: 0,
                cols: 0,
                cells: Vec::new(),
            };
            out.push((cell.table, grid));
        }
        let (_, grid) = out.last_mut().expect("刚放进去");
        grid.rows = grid.rows.max(cell.rows.end);
        grid.cols = grid.cols.max(cell.cols.end);
        let quad = cell.corners.map(&place);
        if quad.iter().all(|p| p.0.is_finite() && p.1.is_finite()) {
            grid.cells.push(Slot {
                rows: cell.rows,
                cols: cell.cols,
                text: cell.text,
                confidence: cell.confidence,
                quad,
            });
        }
    }
    out.into_iter()
        .map(|(_, grid)| grid)
        // 一行、一列的不是表。
        .filter(|grid| grid.rows > 1 && grid.cols > 1 && !grid.cells.is_empty())
        .collect()
}

/// 挨着、叠着的归一组，连同外框。整张看的各表不重叠，一张一组；切块看的同一张表会来几截。
fn groups(found: Vec<Grid>) -> Vec<(Area, Vec<Grid>)> {
    let mut out: Vec<(Area, Vec<Grid>)> = Vec::new();
    for grid in found {
        let mut area = grid.area();
        let mut group = vec![grid];
        while let Some(at) = out.iter().position(|(old, _)| old.shared(area) > TOUCH) {
            let (old, grids) = out.remove(at);
            area = area.union(old);
            group.splice(0..0, grids);
        }
        out.push((area, group));
    }
    out
}

/// 从上到下排好的几张表，一行字只归上面那张。
fn apart(tables: Vec<Grid>) -> Vec<Grid> {
    let mut out: Vec<Grid> = Vec::new();
    for table in tables {
        let left = out
            .iter()
            .try_fold(table, |table, above| table.below(above));
        out.extend(left);
    }
    out
}

/// 同一组里几截接成一张；接不上的，重叠多的只留大的。
fn stitch(mut pieces: Vec<Grid>) -> Vec<Grid> {
    pieces.sort_by(|a, b| a.area().top.total_cmp(&b.area().top));
    let mut out: Vec<Grid> = Vec::new();
    for piece in pieces {
        if let Some(joined) = out.last().and_then(|last| last.joined(&piece)) {
            *out.last_mut().expect("刚看过") = joined;
            continue;
        }
        let area = piece.area();
        let clash = out.iter().position(|old| old.area().shared(area) >= SAME);
        match clash {
            Some(at) if out[at].area().size() < area.size() => out[at] = piece,
            Some(_) => {}
            None => out.push(piece),
        }
    }
    out
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// 一张横平竖直的空表。
    pub(in crate::vision::tables) fn grid((x, y): Point, widths: &[f64], heights: &[f64]) -> Grid {
        let mut cells = Vec::new();
        let mut top = y;
        for (row, h) in heights.iter().enumerate() {
            let mut left = x;
            for (col, w) in widths.iter().enumerate() {
                cells.push(Slot {
                    rows: row..row + 1,
                    cols: col..col + 1,
                    text: format!("{}", top + left),
                    confidence: 1.0,
                    quad: [
                        (left, top),
                        (left + w, top),
                        (left + w, top + h),
                        (left, top + h),
                    ],
                });
                left += w;
            }
            top += h;
        }
        Grid {
            rows: heights.len(),
            cols: widths.len(),
            cells,
        }
    }

    #[test]
    fn overlapping_pieces_of_a_long_table_become_one() {
        let whole = grid((10.0, 0.0), &[100.0, 80.0, 60.0], &[40.0; 12]);
        // 两截重叠四行；下面那截的列边差几个像素，头一行被切掉半截。
        let upper = grid((10.0, 0.0), &[100.0, 80.0, 60.0], &[40.0; 8]);
        let mut heights = [40.0; 9];
        heights[0] = 25.0;
        let lower = grid((12.0, 135.0), &[99.0, 80.0, 60.0], &heights);
        let joined = stitch(vec![lower.clone(), upper.clone()]);
        assert_eq!(joined.len(), 1);
        assert_eq!((joined[0].rows, joined[0].cols), (12, 3));
        for (a, b) in joined[0].cells.iter().zip(&whole.cells) {
            assert_eq!((&a.rows, &a.cols), (&b.rows, &b.cols));
            assert!((a.quad[0].1 - b.quad[0].1).abs() < 1.0);
        }
        // 列数不一样的接不上；重叠多的只留大的。
        let other = grid((10.0, 100.0), &[120.0, 120.0], &[40.0; 3]);
        assert_eq!(stitch(vec![upper.clone(), other]), [upper]);
    }

    #[test]
    fn rows_shared_by_two_tables_go_to_the_upper_one() {
        let upper = grid((0.0, 0.0), &[60.0, 60.0], &[20.0; 5]);
        let lower = grid((0.0, 60.0), &[40.0; 3], &[20.0; 6]);
        let kept = apart(vec![upper.clone(), lower.clone()]);
        assert_eq!(kept[0], upper);
        assert_eq!((kept[1].rows, kept[1].area().top), (4, 100.0));
        assert_eq!(kept[1].cells[0].rows, 0..1);
        // 只多出一行的不算表；只挨着边的不动。
        let short = grid((0.0, 60.0), &[40.0; 3], &[20.0; 3]);
        assert_eq!(apart(vec![upper.clone(), short]).len(), 1);
        let next = grid((0.0, 99.0), &[40.0; 3], &[20.0; 4]);
        assert_eq!(apart(vec![upper.clone(), next.clone()]), [upper, next]);
    }

    #[test]
    fn projection_reaches_all_four_corners() {
        let quad = [(10.0, 20.0), (210.0, 50.0), (190.0, 160.0), (0.0, 130.0)];
        let projection = Projection::new(quad).unwrap();
        for (unit, corner) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]
            .into_iter()
            .zip(quad)
        {
            assert!(distance(projection.at(unit), corner) < 1e-9);
        }
        assert!(skewed(&quad));
        assert!(!skewed(&grid((5.0, 5.0), &[100.0], &[50.0]).cells[0].quad));
        // 三点一线的不成四边形。
        assert!(Projection::new([(0.0, 0.0), (1.0, 0.0), (2.0, 0.0), (3.0, 0.0)]).is_none());
    }

    #[test]
    fn separate_tables_stay_apart() {
        let a = grid((0.0, 0.0), &[50.0; 3], &[20.0; 4]);
        let b = grid((0.0, 300.0), &[50.0; 3], &[20.0; 4]);
        let c = grid((100.0, 40.0), &[50.0; 3], &[20.0; 4]);
        assert_eq!(groups(vec![a.clone(), b.clone()]).len(), 2);
        // 和前两组都搭上的把它们并成一组。
        let groups = groups(vec![a, b, c]);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[1].1.len(), 2);
    }
}
