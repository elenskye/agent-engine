//! 整图识别的切块补漏，几何坐标与合并不依赖 Vision。

use super::{Bounds, Gray, Line, Options, Positions};
use crate::Error;
use engine_core::Cancel;

/// 小格边长（图长边 2400 像素时的像素数）。
const CELL: usize = 16;
/// 小格折算的参考图长边和最小格边长（像素）。
const REFERENCE_EDGE: usize = 2400;
const MIN_CELL: usize = 4;
/// 相邻像素的最小灰度差（0–255）。
const JUMP: u8 = 32;
/// 一小格内每扫描行至少几个跳变、至少几条这样的扫描行。
const JUMPS_PER_ROW: usize = 2;
const TEXT_ROWS: usize = 2;
/// 横向连续几个有跳变的小格才认为可能漏行。
const RUN: usize = 3;
/// 普通块的边长取这个像素数与图长边四分之一的较大值。
const BLOCK: usize = 1700;
const BLOCK_EDGE_DIVISOR: usize = 4;
/// 重叠宽度占块边长的比例（10%），末块新增部分小于重叠宽度时并入前块。
const OVERLAP_DIVISOR: usize = 10;
/// 长条图长短边比例及块长相对于短边的倍数。
const STRIP_RATIO: usize = 3;
const STRIP_BLOCK: usize = 2;
/// 补行最低置信度（Vision 的 0.5 档）。
const MIN_CONFIDENCE: f32 = 0.5;
/// 同一行的纵向重叠比例、重复行的横向覆盖比例、替换时字数增长比例。
const SAME_ROW: f64 = 0.5;
const COVERED: f64 = 0.8;
const MORE_TEXT: f64 = 1.2;
/// 判断漏字时行框上下左右各放宽行高的这一比例（字的上下伸出、行尾标点不算漏）。
const MARGIN: f64 = 0.35;
/// 补的行至少要有几个字母、数字或汉字：图表的线段、刻度常被认成单个字符。
const MIN_LETTERS: usize = 2;
/// 行框离块边不到这么多像素，就算被块边横着切断。
const EDGE: f64 = 2.0;
/// 完整行包住半截行的允许框误差（原行宽的比例）。
const CONTAINED: f64 = 0.95;
/// 重合字框至少要覆盖较窄字框的这一比例。
const CHAR_OVERLAP: f64 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Tile {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

impl Tile {
    fn view<'a>(self, gray: &Gray<'a>) -> Gray<'a> {
        Gray {
            width: self.w as u32,
            height: self.h as u32,
            stride: gray.stride,
            pixels: &gray.pixels[self.y * gray.stride + self.x..],
        }
    }

    fn bounds(self, width: usize, height: usize) -> Bounds {
        Bounds {
            x: self.x as f64 / width as f64,
            y: (height - self.y - self.h) as f64 / height as f64,
            width: self.w as f64 / width as f64,
            height: self.h as f64 / height as f64,
        }
    }

    fn intersects(self, other: Self) -> bool {
        self.x < other.x + other.w
            && other.x < self.x + self.w
            && self.y < other.y + other.h
            && other.y < self.y + self.h
    }
}

fn axis(length: usize, limit: usize) -> Vec<(usize, usize)> {
    let overlap = limit / OVERLAP_DIVISOR;
    let mut parts = Vec::new();
    let mut start = 0;
    while start + limit < length {
        if length - start - limit < overlap {
            break;
        }
        parts.push((start, limit));
        start += limit - overlap;
    }
    parts.push((start, length - start));
    parts
}

fn grid(width: usize, height: usize, limit: usize) -> Vec<Tile> {
    let xs = axis(width, limit);
    let ys = axis(height, limit);
    ys.into_iter()
        .flat_map(|(y, h)| xs.iter().map(move |&(x, w)| Tile { x, y, w, h }))
        .collect()
}

/// 把已识别行的框换成像素区间；逐扫描行只统计未覆盖范围内的跳变。
fn missing(gray: &Gray<'_>, lines: &[Line], cancel: &Cancel) -> Result<Vec<Tile>, Error> {
    let (w, h) = (gray.width as usize, gray.height as usize);
    let cell = (w.max(h) * CELL / REFERENCE_EDGE).max(MIN_CELL);
    let cols = w.div_ceil(cell);
    let mut covered = vec![Vec::new(); h];
    for line in lines {
        let b = line.bounds;
        let margin = b.height * MARGIN;
        let side = margin * h as f64 / w as f64;
        let b = Bounds {
            x: b.x - side,
            y: b.y - margin,
            width: b.width + side * 2.0,
            height: b.height + margin * 2.0,
        };
        let left = (b.x * w as f64).floor().clamp(0.0, w as f64) as usize;
        let right = ((b.x + b.width) * w as f64).ceil().clamp(0.0, w as f64) as usize;
        let top = ((1.0 - b.y - b.height) * h as f64).floor().max(0.0) as usize;
        let bottom = ((1.0 - b.y) * h as f64).ceil().clamp(0.0, h as f64) as usize;
        for row in covered.iter_mut().take(bottom).skip(top) {
            row.push((left, right));
        }
    }
    let mut leaks = Vec::new();
    let mut counts = vec![0; cols];
    let mut jumps = vec![0; cols];
    for (y, intervals) in covered.iter_mut().enumerate() {
        if y % cell == 0 {
            cancel.check()?;
        }
        intervals.sort_unstable();
        jumps.fill(0);
        let row = &gray.pixels[y * gray.stride..y * gray.stride + w];
        let mut start = 0;
        for (left, right) in intervals.iter().copied().chain([(w, w)]) {
            for x in start + 1..left {
                if row[x].abs_diff(row[x - 1]) >= JUMP {
                    jumps[x / cell] += 1;
                }
            }
            start = start.max(right);
        }
        for (count, jump) in counts.iter_mut().zip(&jumps) {
            *count += usize::from(*jump >= JUMPS_PER_ROW);
        }
        if (y + 1) % cell == 0 || y + 1 == h {
            let mut x = 0;
            while x < cols {
                let start = x;
                while x < cols && counts[x] >= TEXT_ROWS {
                    x += 1;
                }
                if x - start >= RUN {
                    let top = y / cell * cell;
                    leaks.push(Tile {
                        x: start * cell,
                        y: top,
                        w: (x * cell).min(w) - start * cell,
                        h: y + 1 - top,
                    });
                }
                if x == start {
                    x += 1;
                }
            }
            counts.fill(0);
        }
    }
    Ok(leaks)
}

/// 首次识别使用调用方原有选项；块内要求逐字框，最后再按调用方的精度交回。
pub(super) fn read(
    gray: &Gray<'_>,
    options: &Options,
    cancel: &Cancel,
    recognize: impl Fn(&Gray<'_>, &Options) -> Result<Vec<Line>, Error>,
    mut recognize_tile: impl FnMut(&Gray<'_>, &Options) -> Result<Vec<Line>, Error>,
) -> Result<Vec<Line>, Error> {
    let (w, h) = (gray.width as usize, gray.height as usize);
    if w == 0
        || h == 0
        || gray.stride < w
        || gray
            .stride
            .checked_mul(h)
            .is_none_or(|len| len > gray.pixels.len())
    {
        return Err(Error::BadArgs(
            "灰度位图尺寸、行跨度或数据长度不正确。".into(),
        ));
    }
    cancel.check()?;
    let long = w.max(h);
    let short = w.min(h);
    let strip = long > short * STRIP_RATIO;
    let limit = if strip {
        short * STRIP_BLOCK
    } else {
        BLOCK.max(long / BLOCK_EDGE_DIVISOR)
    };
    let (initial, tiles) = if strip {
        (Vec::new(), grid(w, h, limit))
    } else {
        let initial = recognize(gray, options)?;
        cancel.check()?;
        let leaks = missing(gray, &initial, cancel)?;
        if leaks.is_empty() {
            return Ok(initial);
        }
        let tiles = grid(w, h, limit)
            .into_iter()
            .filter(|tile| leaks.iter().any(|&leak| tile.intersects(leak)))
            .collect();
        (initial, tiles)
    };
    let tile_options = Options {
        languages: options.languages.clone(),
        positions: if options.positions == Positions::Search {
            Positions::Search
        } else {
            Positions::Characters
        },
    };
    let mut lines: Vec<_> = initial.into_iter().map(|line| (line, None)).collect();
    for tile in tiles {
        cancel.check()?;
        let area = tile.bounds(w, h);
        for mut line in recognize_tile(&tile.view(gray), &tile_options)? {
            line.bounds = Bounds {
                x: area.x + line.bounds.x * area.width,
                y: area.y + line.bounds.y * area.height,
                width: line.bounds.width * area.width,
                height: line.bounds.height * area.height,
            };
            if cut_off(line.bounds, tile, h, (limit / OVERLAP_DIVISOR) as f64) {
                continue;
            }
            // 长条图没有整张识别兜底，单字和拿不准的行都留着。
            if !strip
                && (line.confidence < MIN_CONFIDENCE
                    || letters(&line.text).chars().count() < MIN_LETTERS)
            {
                continue;
            }
            merge(&mut lines, line, area);
        }
    }
    cancel.check()?;
    Ok(lines
        .into_iter()
        .map(|(mut line, _)| {
            if options.positions == Positions::None {
                line.spans.clear();
            }
            line
        })
        .collect())
}

fn overlap(a: f64, aw: f64, b: f64, bw: f64) -> f64 {
    ((a + aw).min(b + bw) - a.max(b)).max(0.0)
}

fn union(a: Bounds, b: Bounds) -> Bounds {
    let x = a.x.min(b.x);
    let y = a.y.min(b.y);
    Bounds {
        x,
        y,
        width: (a.x + a.width).max(b.x + b.width) - x,
        height: (a.y + a.height).max(b.y + b.height) - y,
    }
}

/// 行被块的上边或下边切断，而重叠的相邻那块看得到整行：这半行不要。
fn cut_off(line: Bounds, tile: Tile, h: usize, overlap: f64) -> bool {
    let top = (1.0 - line.y - line.height) * h as f64;
    let bottom = (1.0 - line.y) * h as f64;
    let (from, to) = (tile.y as f64, (tile.y + tile.h) as f64);
    (tile.y > 0 && top <= from + EDGE && bottom < from + overlap - EDGE)
        || (tile.y + tile.h < h && bottom >= to - EDGE && top > to - overlap + EDGE)
}

fn letters(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// 补的行 `new` 能不能换掉它整个包住的 `old`：`old` 是最低一档的，或者只是 `new` 的一截（`new` 含着它的字、
/// 又多两成以上）。别的情况一律信整张识别的结果：块里认的不见得更准，还可能把左右两栏连成一行。
fn completes(new: &Line, old: &Line) -> bool {
    if old.confidence < MIN_CONFIDENCE {
        return true;
    }
    let (new, old) = (letters(&new.text), letters(&old.text));
    new.contains(&old)
        && new.chars().count() as f64 >= MORE_TEXT * old.chars().count().max(1) as f64
}

fn merge(lines: &mut Vec<(Line, Option<Bounds>)>, mut new: Line, mut area: Bounds) {
    let mut contained = Vec::new();
    let mut joined_with = Vec::new();
    for (i, (old, old_area)) in lines.iter().enumerate() {
        let (a, b) = (old.bounds, new.bounds);
        if overlap(a.y, a.height, b.y, b.height) < SAME_ROW * a.height.min(b.height) {
            continue;
        }
        let shared = overlap(a.x, a.width, b.x, b.width);
        if let Some(old_area) = old_area
            && let Some(seam) = vertical_seam(a, *old_area, b, area)
        {
            // 跨缝的两半只有共同文字能接上才合并，否则各自保留。
            if let Some(joined) = stitch(old, &new, seam) {
                new = joined;
                area = union(*old_area, area);
                joined_with.push(i);
            }
        } else if shared >= CONTAINED * a.width {
            contained.push(i);
        } else if shared >= COVERED * a.width.min(b.width) {
            return;
        }
    }
    // 包住好几行（表格的几格、左右两栏）时，只有全是最低一档才换。
    let replaceable = match contained[..] {
        [] => true,
        [one] => completes(&new, &lines[one].0),
        _ => contained
            .iter()
            .all(|&i| lines[i].0.confidence < MIN_CONFIDENCE),
    };
    if !replaceable {
        return;
    }
    let mut replaced = contained;
    replaced.extend(joined_with);
    replaced.sort_unstable();
    if let Some(&first) = replaced.first() {
        for &i in replaced[1..].iter().rev() {
            lines.remove(i);
        }
        lines[first] = (new, Some(area));
    } else {
        lines.push((new, Some(area)));
    }
}

/// 两个行框各自伸出重叠区的一侧，才可能是一条被竖切的行。
fn vertical_seam(a: Bounds, a_area: Bounds, b: Bounds, b_area: Bounds) -> Option<(f64, f64)> {
    let (left, la, right, ra) = if a_area.x < b_area.x {
        (a, a_area, b, b_area)
    } else {
        (b, b_area, a, a_area)
    };
    let seam_left = ra.x;
    let seam_right = la.x + la.width;
    (la.x < ra.x
        && seam_left < seam_right
        && left.x < seam_left
        && right.x + right.width > seam_right
        && left.x < right.x
        && left.x + left.width < right.x + right.width
        && overlap(left.x, left.width, right.x, right.width) > 0.0)
        .then_some((seam_left, seam_right))
}

/// 共同文字在缝附近，按共同字的边界接起来。
fn stitch(a: &Line, b: &Line, (seam_left, seam_right): (f64, f64)) -> Option<Line> {
    let (left, right) = if a.bounds.x < b.bounds.x {
        (a, b)
    } else {
        (b, a)
    };
    let l: Vec<_> = left.text.chars().collect();
    let r: Vec<_> = right.text.chars().collect();
    let seam = (seam_left + seam_right) / 2.0;
    let absolute = |line: &Line, i: usize| {
        let (s, e) = line.spans[i];
        (
            line.bounds.x + s * line.bounds.width,
            line.bounds.x + e * line.bounds.width,
        )
    };
    let independent = |line: &Line, count: usize| {
        line.spans.len() == count && line.spans.windows(2).all(|pair| pair[0].0 < pair[1].0)
    };
    let has_positions = independent(left, l.len()) && independent(right, r.len());
    let bounds = union(left.bounds, right.bounds);
    let mut spans = Vec::new();
    let (left_count, right_start) = if has_positions {
        // 在重叠区找同一个字的两份框，用最靠近缝中线的字边界做切点。
        // 切口以外的识别即使有错字也不用完全相同。
        let mut best = None;
        for (i, &lc) in l.iter().enumerate() {
            let (ls, le) = absolute(left, i);
            if ls >= seam_right || le <= seam_left {
                continue;
            }
            for (j, &rc) in r.iter().enumerate() {
                let (rs, re) = absolute(right, j);
                if lc != rc
                    || rs >= seam_right
                    || re <= seam_left
                    || overlap(ls, le - ls, rs, re - rs) < CHAR_OVERLAP * (le - ls).min(re - rs)
                {
                    continue;
                }
                for (x, li, ri) in [((ls + rs) / 2.0, i, j), ((le + re) / 2.0, i + 1, j + 1)] {
                    let distance = (x - seam).abs();
                    if best.is_none_or(|(d, _, _)| distance < d) {
                        best = Some((distance, li, ri));
                    }
                }
            }
        }
        let (_, li, ri) = best?;
        for (line, range) in [(left, 0..li), (right, ri..r.len())] {
            spans.extend(range.map(|i| {
                let (s, e) = absolute(line, i);
                ((s - bounds.x) / bounds.width, (e - bounds.x) / bounds.width)
            }));
        }
        (li, ri)
    } else {
        // Vision 只有词框或没有字框时，用最长相同前后缀去重。
        let n = (1..=l.len().min(r.len()))
            .rev()
            .find(|&n| l[l.len() - n..] == r[..n])?;
        (l.len(), n)
    };
    Some(Line {
        text: l[..left_count].iter().chain(&r[right_start..]).collect(),
        confidence: left.confidence.min(right.confidence),
        bounds,
        spans,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, x: f64, width: f64, spans: bool) -> Line {
        let n = text.chars().count();
        Line {
            text: text.into(),
            confidence: 1.0,
            bounds: Bounds {
                x,
                y: 0.5,
                width,
                height: 0.05,
            },
            spans: if spans {
                (0..n)
                    .map(|i| (i as f64 / n as f64, (i + 1) as f64 / n as f64))
                    .collect()
            } else {
                vec![]
            },
        }
    }

    #[test]
    fn detection_and_no_missing_exact_result() {
        let (w, h) = (2400, 2000);
        for invert in [false, true] {
            let mut pixels = vec![if invert { 0 } else { 255 }; w * h];
            for (top, x) in [(100, 100), (1800, 1800)] {
                for y in top..top + 12 {
                    for x in x..x + 120 {
                        if x % 8 < 3 {
                            pixels[y * w + x] = if invert { 255 } else { 0 };
                        }
                    }
                }
            }
            let gray = Gray {
                width: w as u32,
                height: h as u32,
                stride: w,
                pixels: &pixels,
            };
            let make_lines = || {
                [(100, 100), (1800, 1800)]
                    .into_iter()
                    .map(|(top, x)| {
                        let mut l = line("文字", x as f64 / w as f64, 120.0 / w as f64, true);
                        l.bounds.y = 1.0 - (top + 12) as f64 / h as f64;
                        l.bounds.height = 12.0 / h as f64;
                        l
                    })
                    .collect::<Vec<_>>()
            };
            let initial = make_lines();
            assert!(missing(&gray, &initial, &Cancel::new()).unwrap().is_empty());
            let leaks = missing(&gray, &initial[..1], &Cancel::new()).unwrap();
            assert!(!leaks.is_empty());
            let chosen: Vec<_> = grid(w, h, BLOCK)
                .into_iter()
                .filter(|tile| leaks.iter().any(|&leak| tile.intersects(leak)))
                .collect();
            assert_eq!(
                chosen,
                [Tile {
                    x: 1530,
                    y: 1530,
                    w: 870,
                    h: 470
                }]
            );
            for positions in [Positions::None, Positions::Characters, Positions::Search] {
                let single = || {
                    let mut lines = make_lines();
                    lines.reverse();
                    if positions == Positions::None {
                        for line in &mut lines {
                            line.spans.clear();
                        }
                    }
                    lines
                };
                let result = read(
                    &gray,
                    &Options {
                        positions,
                        ..Options::default()
                    },
                    &Cancel::new(),
                    |_, opts| {
                        assert_eq!(opts.positions, positions);
                        Ok(single())
                    },
                    |_, _| panic!("不应补漏"),
                )
                .unwrap();
                assert_eq!(result, single());
            }
        }
    }

    #[test]
    fn flat_and_gradient_have_no_leaks() {
        let (w, h) = (240, 200);
        for gradient in [false, true] {
            let pixels: Vec<_> = (0..w * h)
                .map(|i| if gradient { (i % w) as u8 } else { 10 })
                .collect();
            let gray = Gray {
                width: w as u32,
                height: h as u32,
                stride: w,
                pixels: &pixels,
            };
            assert!(missing(&gray, &[], &Cancel::new()).unwrap().is_empty());
        }
    }

    #[test]
    fn grids_overlap_and_merge_thin_tail() {
        assert_eq!(axis(2400, 1700), [(0, 1700), (1530, 870)]);
        assert_eq!(axis(1750, 1700), [(0, 1750)]);
        assert_eq!(axis(3300, 1700), [(0, 1700), (1530, 1770)]);
        for (w, h) in [(540, 9881), (9881, 540)] {
            let tiles = grid(w, h, 1080);
            assert_eq!(
                tiles[0],
                Tile {
                    x: 0,
                    y: 0,
                    w: w.min(1080),
                    h: h.min(1080)
                }
            );
            let end = tiles.last().unwrap();
            assert_eq!((end.x + end.w, end.y + end.h), (w, h));
            if w > h {
                assert_eq!(tiles[1].x, 972);
            } else {
                assert_eq!(tiles[1].y, 972);
            }
        }
    }

    #[test]
    fn tile_views_and_coords_are_mapped_for_horizontal_strip() {
        let pixels = vec![0; 102 * 10];
        let gray = Gray {
            width: 100,
            height: 10,
            stride: 102,
            pixels: &pixels,
        };
        let mut calls = 0;
        let result = read(
            &gray,
            &Options::default(),
            &Cancel::new(),
            |_, _| panic!("长条不整图识别"),
            |tile, opts| {
                assert_eq!(tile.stride, 102);
                assert_eq!(opts.positions, Positions::Characters);
                assert_eq!(tile.pixels.as_ptr(), pixels[18 * calls..].as_ptr());
                calls += 1;
                Ok(vec![line("字", 0.0, 0.05, true)])
            },
        )
        .unwrap();
        assert!(calls > 1);
        assert_eq!(result[1].bounds.x, 0.18);
        assert!(result.iter().all(|l| l.spans.is_empty()));
    }

    #[test]
    fn merge_duplicates_replace_partial_and_drop_low() {
        let area = Bounds {
            x: 0.0,
            y: 0.0,
            width: 0.7,
            height: 1.0,
        };
        let mut lines = vec![(line("半截", 0.1, 0.2, true), None)];
        merge(&mut lines, line("半截", 0.1, 0.2, true), area);
        assert_eq!(lines.len(), 1);
        merge(&mut lines, line("半截完整", 0.1, 0.4, true), area);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].0.text, "半截完整");
        merge(&mut lines, line("新行", 0.8, 0.1, false), area);
        assert_eq!(lines.len(), 2);
    }

    #[test]
    fn confident_lines_from_the_whole_page_are_kept() {
        let area = Bounds {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        };
        let texts = |lines: &[(Line, Option<Bounds>)]| -> Vec<String> {
            lines.iter().map(|(l, _)| l.text.clone()).collect()
        };
        // 左右两栏在块里被连成一行：不要。
        let columns = || {
            vec![
                (line("左栏文字", 0.1, 0.3, true), None),
                (line("右栏文字", 0.5, 0.3, true), None),
            ]
        };
        let mut lines = columns();
        merge(&mut lines, line("左栏文字右栏文字", 0.1, 0.7, true), area);
        assert_eq!(texts(&lines), ["左栏文字", "右栏文字"]);
        // 块里认成了别的字，或只多个符号：不换。
        let mut lines = vec![(line("may", 0.1, 0.2, true), None)];
        merge(&mut lines, line("mav be", 0.1, 0.2, true), area);
        merge(&mut lines, line("_ may", 0.09, 0.22, true), area);
        assert_eq!(texts(&lines), ["may"]);
        // 最低一档的换成拿得准的。
        lines[0].0.confidence = 0.3;
        merge(&mut lines, line("mav", 0.1, 0.2, true), area);
        assert_eq!(texts(&lines), ["mav"]);
    }

    /// 只有补漏时才丢单字和最低一档；长条图全留。
    #[test]
    fn strips_keep_short_and_uncertain_lines() {
        for (w, h, kept) in [(400usize, 1600usize, 2), (2000, 2000, 0)] {
            let pixels: Vec<u8> = (0..w * h)
                .map(|i| if i % 4 < 2 { 0 } else { 255 })
                .collect();
            let gray = Gray {
                width: w as u32,
                height: h as u32,
                stride: w,
                pixels: &pixels,
            };
            let mut calls = 0;
            let lines = read(
                &gray,
                &Options::default(),
                &Cancel::new(),
                |_, _| Ok(Vec::new()),
                |_, _| {
                    calls += 1;
                    if calls > 1 {
                        return Ok(Vec::new());
                    }
                    let mut low = line("拿不准", 0.6, 0.2, false);
                    low.confidence = 0.3;
                    Ok(vec![line("好", 0.1, 0.05, false), low])
                },
            )
            .unwrap();
            assert_eq!(lines.len(), kept, "{w}×{h}");
        }
    }

    #[test]
    fn lines_cut_by_a_horizontal_edge_are_left_to_the_next_block() {
        let tile = Tile {
            x: 0,
            y: 0,
            w: 500,
            h: 1000,
        };
        let at = |top: f64, bottom: f64| Bounds {
            x: 0.1,
            y: 1.0 - bottom / 1900.0,
            width: 0.5,
            height: (bottom - top) / 1900.0,
        };
        assert!(cut_off(at(980.0, 1000.0), tile, 1900, 100.0));
        assert!(!cut_off(at(960.0, 985.0), tile, 1900, 100.0));
        // 比重叠区还高的大字，隔壁也看不全：留着。
        assert!(!cut_off(at(850.0, 1000.0), tile, 1900, 100.0));
        let next = Tile { y: 900, ..tile };
        assert!(cut_off(at(900.0, 915.0), next, 1900, 100.0));
        assert!(!cut_off(at(1880.0, 1900.0), next, 1900, 100.0));
    }

    #[test]
    fn joins_across_vertical_seam_with_or_without_spans() {
        let left = Bounds {
            x: 0.0,
            y: 0.0,
            width: 0.6,
            height: 1.0,
        };
        let right = Bounds {
            x: 0.4,
            y: 0.0,
            width: 0.6,
            height: 1.0,
        };
        for spans in [true, false] {
            let mut lines = Vec::new();
            merge(&mut lines, line("甲乙丙丁", 0.2, 0.4, spans), left);
            merge(&mut lines, line("丙丁戊己", 0.4, 0.4, spans), right);
            assert_eq!(lines.len(), 1);
            let joined = &lines[0].0;
            assert_eq!(joined.text, "甲乙丙丁戊己");
            assert!((joined.bounds.width - 0.6).abs() < 1e-9);
            if spans {
                assert_eq!(joined.spans.len(), 6);
                for (i, &(s, e)) in joined.spans.iter().enumerate() {
                    assert!((s - i as f64 / 6.0).abs() < 1e-9);
                    assert!((e - (i + 1) as f64 / 6.0).abs() < 1e-9);
                }
            } else {
                assert!(joined.spans.is_empty());
            }
        }
        let mut lines = Vec::new();
        merge(&mut lines, line("甲乙丙丁", 0.2, 0.4, true), left);
        merge(&mut lines, line("戊己庚辛", 0.4, 0.4, true), right);
        assert_eq!(lines.len(), 2);
    }

    #[test]
    fn position_stitch_can_discard_misrecognized_edges() {
        let left = Bounds {
            x: 0.0,
            y: 0.0,
            width: 0.7,
            height: 1.0,
        };
        let right = Bounds {
            x: 0.3,
            y: 0.0,
            width: 0.7,
            height: 1.0,
        };
        let mut lines = Vec::new();
        merge(&mut lines, line("甲乙丙丁错", 0.2, 0.5, true), left);
        merge(&mut lines, line("误丙丁戊己", 0.3, 0.5, true), right);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].0.text, "甲乙丙丁戊己");
        assert_eq!(lines[0].0.spans.len(), 6);
    }

    #[test]
    fn cancellation_between_tiles() {
        let pixels = vec![0; 1000];
        let gray = Gray {
            width: 100,
            height: 10,
            stride: 100,
            pixels: &pixels,
        };
        let cancel = Cancel::new();
        let result = read(
            &gray,
            &Options::default(),
            &cancel,
            |_, _| panic!("长条"),
            |_, _| {
                assert!(!cancel.is_cancelled());
                cancel.cancel();
                Ok(vec![])
            },
        );
        assert_eq!(result.unwrap_err(), Error::Cancelled);
    }
}
