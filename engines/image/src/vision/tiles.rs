//! 整图识别的切块补漏，几何坐标与合并不依赖 Vision。

use super::{Bounds, Gray, Line, Options, Positions, part};
use crate::Error;
use engine_core::Cancel;
use engine_core::find::wide;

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
/// 长条图：长短边比例超过这个，而且长边超过 `BLOCK`（横幅、单行的裁图整张认就好）。
/// 块长是短边的几倍，不短于 `STRIP_MIN`：太短会把一行字切成好几截。
const STRIP_RATIO: usize = 3;
const STRIP_BLOCK: usize = 2;
const STRIP_MIN: usize = 1000;
/// 补行最低置信度（Vision 的 0.5 档）。
const MIN_CONFIDENCE: f32 = 0.5;
/// 同一行的纵向重叠比例。
const SAME_ROW: f64 = 0.5;
/// 补的行换掉半截行：字数、框宽至少是原来的几倍。
const MORE_TEXT: f64 = 1.2;
const WIDER: f64 = 1.1;
/// 判断漏字时行框上下左右各放宽行高的这一比例（字的上下伸出、行尾标点不算漏）。
const MARGIN: f64 = 0.35;
/// 补的行至少要有几个字母、数字或汉字：图表的线段、刻度常被认成单个字符。
const MIN_LETTERS: usize = 2;
/// 行框离块边不到这么多像素，就算被块边横着切断。
const EDGE: f64 = 2.0;
/// 完整行包住半截行的允许框误差（原行宽的比例）。
const CONTAINED: f64 = 0.95;
/// 按文字接两半时，缝两边各最多丢掉几个切坏的字；丢了字就至少要有这么多个字相同。
const BROKEN: usize = 2;
const COMMON: usize = 2;
/// 按文字找切口时，相同的字到这么多个就够了，再多不加分：重复的字以位置为准。
const ENOUGH_SAME: usize = 4;
/// 两个字之间空出这么多个汉字宽，就是隔着一道栏缝，不接成一行。
const GUTTER: f64 = 1.2;
/// 重合字框至少要覆盖较窄字框的这一比例。
const CHAR_OVERLAP: f64 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Tile {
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
pub(super) fn missing(
    gray: &Gray<'_>,
    lines: &[Line],
    cancel: &Cancel,
) -> Result<Vec<Tile>, Error> {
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

/// 尺寸、行跨度和数据长度要对得上。
pub(super) fn check(gray: &Gray<'_>) -> Result<(), Error> {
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
    Ok(())
}

/// 是不是长条图，以及块的边长。
fn blocks(w: usize, h: usize) -> (bool, usize) {
    let long = w.max(h);
    let short = w.min(h);
    let strip = long > short * STRIP_RATIO && long > BLOCK;
    let block = BLOCK.max(long / BLOCK_EDGE_DIVISOR);
    let limit = if strip {
        (short * STRIP_BLOCK).clamp(STRIP_MIN, block)
    } else {
        block
    };
    (strip, limit)
}

/// 是不是长条图：整张识别没有用。
pub(super) fn strip(w: usize, h: usize) -> bool {
    blocks(w, h).0
}

/// 一半一半重叠的窗口（x、y、宽、高）：表格、条码不能像行那样切开再接，得整个落进某一块里。
/// 窗口的边长照补漏的块。
pub(super) fn windows(w: usize, h: usize) -> Vec<(usize, usize, usize, usize)> {
    halves(w, h, blocks(w, h).1)
}

/// 同上，边长是 `limit`。
pub(super) fn halves(w: usize, h: usize, limit: usize) -> Vec<(usize, usize, usize, usize)> {
    let steps = |length: usize| {
        let mut at = Vec::new();
        let mut start = 0;
        while start + limit < length {
            at.push((start, limit));
            start += limit / 2;
        }
        // 最后一块贴着边，不留窄条。
        at.push((length.saturating_sub(limit), length.min(limit)));
        at
    };
    let xs = steps(w);
    steps(h)
        .into_iter()
        .flat_map(|(y, h)| xs.iter().map(move |&(x, w)| (x, y, w, h)))
        .collect()
}

/// 第一步：照调用方的选项整张认一遍。长条图整张认没有用，交回 None。
pub(super) fn whole(
    gray: &Gray<'_>,
    options: &Options,
    cancel: &Cancel,
    recognize: &mut impl FnMut(&Gray<'_>, &Options) -> Result<Vec<Line>, Error>,
) -> Result<Option<Vec<Line>>, Error> {
    cancel.check()?;
    if blocks(gray.width as usize, gray.height as usize).0 {
        return Ok(None);
    }
    let lines = recognize(gray, options)?;
    cancel.check()?;
    Ok(Some(lines))
}

/// 第二步：整张认的有漏就切块补上，长条图全部切块。块内要求逐字框，最后再按调用方的精度交回。
pub(super) fn fill(
    gray: &Gray<'_>,
    initial: Option<Vec<Line>>,
    options: &Options,
    cancel: &Cancel,
    recognize_tile: &mut impl FnMut(&Gray<'_>, &Options) -> Result<Vec<Line>, Error>,
) -> Result<Vec<Line>, Error> {
    let (w, h) = (gray.width as usize, gray.height as usize);
    let (_, limit) = blocks(w, h);
    let mut tiles = grid(w, h, limit);
    let strip = initial.is_none();
    let initial = initial.unwrap_or_default();
    if !strip {
        // 只有一块就是整张，再认一遍也一样。
        if tiles.len() == 1 {
            return Ok(initial);
        }
        let leaks = missing(gray, &initial, cancel)?;
        if leaks.is_empty() {
            return Ok(initial);
        }
        tiles.retain(|tile| leaks.iter().any(|&leak| tile.intersects(leak)));
    }
    let tile_options = Options {
        straighten: options.straighten,
        vertical: options.vertical,
        languages: options.languages.clone(),
        positions: if options.positions == Positions::Search {
            Positions::Search
        } else {
            Positions::Characters
        },
    };
    let mut lines: Vec<_> = initial
        .into_iter()
        .map(|line| Entry {
            line,
            area: None,
            weak: false,
        })
        .collect();
    // 碰到块上下边的行，等全部认完看隔壁有没有整行。
    let mut cut = Vec::new();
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
            line.quad = line
                .quad
                .map(|quad| quad.map(|(x, y)| (area.x + x * area.width, area.y + y * area.height)));
            // 长条图没有整张识别兜底，单字和拿不准的行都留着。别的先看是不是被竖切的半行：
            // 切坏的半个字会把整行的置信度拉到最低一档，和隔壁接上才算数，接不上最后再丢。
            let weak = !strip
                && (line.confidence < MIN_CONFIDENCE
                    || letters(&line.text).chars().count() < MIN_LETTERS);
            if cut_off(line.bounds, tile, h, (limit / OVERLAP_DIVISOR) as f64) {
                if !weak {
                    cut.push((line, area));
                }
                continue;
            }
            if weak && !cut_sideways(line.bounds, tile, w) {
                continue;
            }
            merge(&mut lines, line, area, weak);
        }
    }
    cancel.check()?;
    lines.retain(|entry| !entry.weak);
    for (line, area) in cut {
        // 隔壁认出来的那一段不要，只有还剩下几个字没盖住才并进来。
        let kept: Vec<_> = lines
            .iter()
            .map(|entry| &entry.line)
            .filter(|old| {
                let (a, b) = (old.bounds, line.bounds);
                same_row(a, b) && overlap(a.x, a.width, b.x, b.width) > 0.0
            })
            .collect();
        let left = uncovered(&line, &kept);
        if left
            .iter()
            .any(|piece| kept.is_empty() || letters(&piece.text).chars().count() >= MIN_LETTERS)
        {
            merge(&mut lines, line, area, false);
        }
    }
    Ok(lines
        .into_iter()
        .map(|Entry { mut line, .. }| {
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

/// 行碰到块的上边或下边，而重叠的相邻那块看得到整行：多半是被横切的半行。
fn cut_off(line: Bounds, tile: Tile, h: usize, overlap: f64) -> bool {
    let top = (1.0 - line.y - line.height) * h as f64;
    let bottom = (1.0 - line.y) * h as f64;
    let (from, to) = (tile.y as f64, (tile.y + tile.h) as f64);
    (tile.y > 0 && top <= from + EDGE && bottom < from + overlap - EDGE)
        || (tile.y + tile.h < h && bottom >= to - EDGE && top > to - overlap + EDGE)
}

/// 行碰到块的左边或右边，而那边还有图：可能是被竖切的半行。
fn cut_sideways(line: Bounds, tile: Tile, w: usize) -> bool {
    let (left, right) = (line.x * w as f64, (line.x + line.width) * w as f64);
    (tile.x > 0 && left <= tile.x as f64 + EDGE)
        || (tile.x + tile.w < w && right >= (tile.x + tile.w) as f64 - EDGE)
}

/// 合并中的一行。
struct Entry {
    line: Line,
    /// 来自哪一块；整张识别的是 `None`。
    area: Option<Bounds>,
    /// 拿不准的半行：接上隔壁才留。
    weak: bool,
}

fn letters(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).collect()
}

fn same_row(a: Bounds, b: Bounds) -> bool {
    overlap(a.y, a.height, b.y, b.height) >= SAME_ROW * a.height.min(b.height)
}

/// `old` 只是 `new` 的一截：`new` 含着它的字、多两成以上，框也确实更宽。
/// 只多认出一个字符、框没变的（`2010` 认成 `20100`）不算。
fn completes(new: &Line, old: &Line) -> bool {
    let (new_text, old_text) = (letters(&new.text), letters(&old.text));
    new.bounds.width >= WIDER * old.bounds.width
        && new_text.contains(&old_text)
        && new_text.chars().count() as f64 >= MORE_TEXT * old_text.chars().count().max(1) as f64
}

/// 行首漏掉的编号（`8.`、`3、`、`(2)`）：只有一个字也要补。
fn numbered(text: &str) -> bool {
    text.ends_with(['.', '、', ')', '）', '．'])
        && text.chars().any(|c| c.is_ascii_digit())
        && letters(text).chars().all(|c| c.is_ascii_digit())
}

/// 一行里一个汉字大约多宽。
fn em(line: &Line) -> f64 {
    let units: f64 = line.text.chars().map(units).sum();
    2.0 * line.bounds.width / units.max(1.0)
}

fn units(c: char) -> f64 {
    if wide(c) { 2.0 } else { 1.0 }
}

/// 拿得准的旧行只是新行的一截：旧行的字、符号和位置照旧，只把新行多出来的头尾接上。
/// 位置对不上，或中间隔着一道宽缝（那是另一栏），就不接。
fn grow(old: &Line, new: &Line) -> Option<Line> {
    if !completes(new, old) {
        return None;
    }
    let chars: Vec<_> = new.text.chars().collect();
    let at: Vec<_> = (0..chars.len())
        .filter(|&i| chars[i].is_alphanumeric())
        .collect();
    let old_chars: Vec<_> = old.text.chars().collect();
    let Some(first) = old_chars.iter().position(|c| c.is_alphanumeric()) else {
        return new.text.contains(&old.text).then(|| new.clone());
    };
    let last = old_chars.iter().rposition(|c| c.is_alphanumeric())?;
    let word: Vec<_> = letters(&old.text).chars().collect();
    let (place, old_place) = (extents(new), extents(old));
    let start = old_place[first].0;
    // 新行里和旧行位置最近的那一处。
    let from = (0..=at.len().checked_sub(word.len())?)
        .filter(|&k| (0..word.len()).all(|i| chars[at[k + i]] == word[i]))
        .min_by(|&a, &b| {
            let off = |k: usize| (place[at[k]].0 - start).abs();
            off(a).total_cmp(&off(b))
        })?;
    let (from, to) = (at[from], at[from + word.len() - 1] + 1);
    let em = em(old);
    let exact = new.spans.len() == chars.len();
    let slack = if exact {
        em
    } else {
        2.0 * em + 0.1 * old.bounds.width
    };
    if (place[from].0 - start).abs() > slack || (place[to - 1].1 - old_place[last].1).abs() > slack
    {
        return None;
    }
    let gapped = if exact {
        let solid = |i: &usize| !chars[*i].is_whitespace();
        let before = (0..from).rev().find(solid);
        let after = (to..chars.len()).find(solid);
        before.is_some_and(|i| place[from].0 - place[i].1 > GUTTER * em)
            || after.is_some_and(|i| place[i].0 - place[to - 1].1 > GUTTER * em)
    } else {
        // 没有逐字框就看整行比按字数算的宽出多少；西文字宽不一，放得宽些。
        let expected = chars.iter().copied().map(units).sum::<f64>() * em / 2.0;
        let chinese = chars.iter().filter(|&&c| wide(c)).count() * 2 > chars.len();
        let allowed = if chinese {
            GUTTER * em
        } else {
            2.0 * em + 0.1 * new.bounds.width
        };
        new.bounds.width - expected > allowed
    };
    if gapped {
        return None;
    }
    if new.text.contains(&old.text) && old.spans.len() != old_chars.len() {
        return Some(new.clone());
    }
    // 旧行自己带着头尾的符号，新行同一处的符号就不要了。
    let symbol = |i: &usize| !chars[*i].is_alphanumeric() && !chars[*i].is_whitespace();
    let mut head = from;
    if first > 0 {
        while head > 0 && symbol(&(head - 1)) {
            head -= 1;
        }
    }
    let mut tail = to;
    if last + 1 < old_chars.len() {
        while tail < chars.len() && symbol(&tail) {
            tail += 1;
        }
    }
    let left = if head > 0 {
        place[0].0.min(old.bounds.x)
    } else {
        old.bounds.x
    };
    let old_right = old.bounds.x + old.bounds.width;
    let right = if tail < chars.len() {
        place[chars.len() - 1].1.max(old_right)
    } else {
        old_right
    };
    let width = right - left;
    let spans = if exact && old.spans.len() == old_chars.len() {
        place[..head]
            .iter()
            .chain(&old_place)
            .chain(&place[tail..])
            .map(|(s, e)| ((s - left) / width, (e - left) / width))
            .collect()
    } else {
        Vec::new()
    };
    let bounds = Bounds {
        x: left,
        width,
        ..old.bounds
    };
    Some(Line {
        text: chars[..head]
            .iter()
            .chain(&old_chars)
            .chain(&chars[tail..])
            .collect(),
        confidence: old.confidence.min(new.confidence),
        bounds,
        spans: legal(spans),
        quad: old.quad.zip(new.quad).map(|(old, new)| {
            let (a, d) = if head > 0 {
                (new[0], new[3])
            } else {
                (old[0], old[3])
            };
            let (b, c) = if tail < chars.len() {
                (new[1], new[2])
            } else {
                (old[1], old[2])
            };
            [a, b, c, d]
        }),
        place: bounds,
    })
}

/// 在旧行两头紧挨着的宽缝处断开；没有逐字框看不出缝，原样交回。
fn split_beside(line: &Line, old: Bounds) -> Vec<Line> {
    let count = line.text.chars().count();
    if line.spans.len() != count {
        return vec![line.clone()];
    }
    let (place, em) = (extents(line), em(line));
    let solid: Vec<_> = line
        .text
        .char_indices()
        .enumerate()
        .filter(|(_, (_, c))| !c.is_whitespace())
        .map(|(i, _)| i)
        .collect();
    let mut out = Vec::new();
    let mut from = 0;
    for pair in solid.windows(2) {
        let (end, start) = (place[pair[0]].1, place[pair[1]].0);
        let beside = (end - old.x - old.width).abs() <= em || (start - old.x).abs() <= em;
        if start - end > GUTTER * em && beside {
            out.extend(cut_out(line, &place, from, pair[1]));
            from = pair[1];
        }
    }
    if from == 0 {
        return vec![line.clone()];
    }
    out.extend(cut_out(line, &place, from, count));
    out
}

/// 把块里认出的一行并进来。整张识别时拿得准的行一律不动：块里认的不见得更准，还可能把左右两栏连成一行。
/// 新行和它们重叠时，只把没被盖住的那几段加进来。
fn merge(lines: &mut Vec<Entry>, mut new: Line, mut area: Bounds, mut weak: bool) {
    let mut at = None;
    let mut i = 0;
    while i < lines.len() {
        // 跨缝的两半，共同的文字能接上就合成一行。
        let joined = lines[i]
            .area
            .filter(|_| same_row(lines[i].line.bounds, new.bounds))
            .and_then(|old| {
                let seam = vertical_seam(lines[i].line.bounds, old, new.bounds, area)?;
                Some((stitch(&lines[i].line, &new, seam)?, union(old, area)))
            });
        if let Some(joined) = joined {
            (new, area) = joined;
            weak = false;
            lines.remove(i);
            at.get_or_insert(i);
        } else {
            i += 1;
        }
    }
    let inside = |old: &Line, new: &Line| {
        overlap(
            old.bounds.x,
            old.bounds.width,
            new.bounds.x,
            new.bounds.width,
        ) >= CONTAINED * old.bounds.width
    };
    let row: Vec<_> = (0..lines.len())
        .filter(|&i| {
            let old = lines[i].line.bounds;
            same_row(old, new.bounds)
                && overlap(old.x, old.width, new.bounds.x, new.bounds.width) > 0.0
        })
        .collect();
    let poor = |entry: &Entry| entry.weak || entry.line.confidence < MIN_CONFIDENCE;
    let whole = match row[..] {
        [one] if inside(&lines[one].line, &new) => {
            if poor(&lines[one]) {
                completes(&new, &lines[one].line)
            } else if let Some(grown) = grow(&lines[one].line, &new) {
                if !weak {
                    new = grown;
                }
                true
            } else {
                false
            }
        }
        _ => false,
    };
    let keep: Vec<Line> = row
        .iter()
        .filter(|&&i| {
            !whole && !(poor(&lines[i]) && inside(&lines[i].line, &new)) && !lines[i].weak
        })
        .map(|&i| lines[i].line.clone())
        .collect();
    let mut pieces = uncovered(&new, &keep.iter().collect::<Vec<_>>());
    if !weak {
        // 拿不准的旧行只有半边，新行却隔着一道宽缝连到了另一栏：在缝上断开。
        for &i in row.iter().filter(|&&i| poor(&lines[i])) {
            let old = lines[i].line.bounds;
            pieces = pieces
                .iter()
                .flat_map(|piece| split_beside(piece, old))
                .collect();
        }
    }
    if weak {
        // 半行先不顶掉别的行，等隔壁那块来接。
        if pieces.iter().any(|piece| !letters(&piece.text).is_empty()) {
            lines.push(Entry {
                line: new,
                area: Some(area),
                weak,
            });
        }
        return;
    }
    for piece in pieces {
        if !keep.is_empty()
            && piece.text != new.text
            && letters(&piece.text).chars().count() < MIN_LETTERS
            && !numbered(&piece.text)
        {
            continue;
        }
        let mut i = 0;
        while i < lines.len() {
            let old = &lines[i];
            if same_row(old.line.bounds, piece.bounds)
                && inside(&old.line, &piece)
                && (whole || poor(old))
            {
                lines.remove(i);
                at.get_or_insert(i);
            } else {
                i += 1;
            }
        }
        let place = at.map_or(lines.len(), |at| at.min(lines.len()));
        lines.insert(
            place,
            Entry {
                line: piece,
                area: Some(area),
                weak,
            },
        );
        at = at.map(|at| at + 1);
    }
}

/// 每个字在整图里的左右边界；没有逐字框就按字宽估（汉字、全角算两份）。
fn extents(line: &Line) -> Vec<(f64, f64)> {
    let b = line.bounds;
    let count = line.text.chars().count();
    let place = |(s, e): (f64, f64)| (b.x + s * b.width, b.x + e * b.width);
    if line.spans.len() == count {
        return line.spans.iter().copied().map(place).collect();
    }
    let total: f64 = line.text.chars().map(units).sum();
    let mut x = 0.0;
    line.text
        .chars()
        .map(|c| {
            let start = x;
            x += units(c) / total;
            place((start, x))
        })
        .collect()
}

/// 去掉已有的行盖住的字，剩下连着的几段各成一行。一个字都没去掉就原样交回。
fn uncovered(line: &Line, kept: &[&Line]) -> Vec<Line> {
    let chars: Vec<_> = line.text.chars().collect();
    let place = extents(line);
    let mut free = vec![true; chars.len()];
    for old in kept {
        let b = old.bounds;
        if line.spans.len() == chars.len() {
            for (free, (s, e)) in free.iter_mut().zip(&place) {
                let middle = (s + e) / 2.0;
                *free &= !(b.x <= middle && middle <= b.x + b.width);
            }
        } else {
            free[covered(&chars, &place, old)].fill(false);
        }
    }
    if free.iter().all(|&free| free) {
        return vec![line.clone()];
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let mut end = i;
        while end < chars.len() && free[end] {
            end += 1;
        }
        out.extend(cut_out(line, &place, i, end));
        i = end.max(i + 1);
    }
    out
}

/// 没有逐字框时，旧行盖住新行的哪几个字。位置是估的，切口会偏几个字，
/// 就在切口附近找旧行的头、尾，对得上就从那里切；只看切口附近，别处重复的字不算。
fn covered(chars: &[char], place: &[(f64, f64)], old: &Line) -> std::ops::Range<usize> {
    let at: Vec<_> = (0..chars.len())
        .filter(|&i| chars[i].is_alphanumeric())
        .collect();
    let word: Vec<_> = old.text.chars().filter(|c| c.is_alphanumeric()).collect();
    let middle = |&i: &usize| (place[i].0 + place[i].1) / 2.0;
    let left = at.iter().filter(|i| middle(i) < old.bounds.x).count();
    let right = at
        .iter()
        .filter(|i| middle(i) <= old.bounds.x + old.bounds.width)
        .count();
    if left >= right {
        return 0..0;
    }
    let near = BROKEN + (right - left) / 4;
    // 切在 `guess` 附近时两边相同的字最多，一样多就取最近的。
    let settle = |guess: usize, same: &dyn Fn(usize) -> usize| {
        (guess.saturating_sub(near)..=(guess + near).min(at.len()))
            .map(|cut| (same(cut).min(ENOUGH_SAME), cut))
            .filter(|&(same, _)| same >= COMMON)
            .max_by_key(|&(same, cut)| (same, std::cmp::Reverse(cut.abs_diff(guess))))
            .map_or(guess, |(_, cut)| cut)
    };
    let from = if left == 0 {
        0
    } else {
        settle(left, &|cut| {
            let new = at[cut..].iter().map(|&i| chars[i]);
            new.zip(&word).take_while(|(a, b)| a == *b).count()
        })
    };
    let to = if right == at.len() {
        right
    } else {
        settle(right, &|cut| {
            let new = at[..cut].iter().rev().map(|&i| chars[i]);
            new.zip(word.iter().rev())
                .take_while(|(a, b)| a == *b)
                .count()
        })
    };
    if from >= to {
        return 0..0;
    }
    // 旧行自己带着头尾的符号，新行同一处的符号也算盖住。
    let symbol = |c: Option<char>| c.is_some_and(|c| !c.is_alphanumeric());
    let start = match from.checked_sub(1) {
        Some(before) if symbol(old.text.chars().next()) => at[before] + 1,
        Some(_) => at[from],
        None => 0,
    };
    let end = if to == at.len() || symbol(old.text.chars().last()) {
        at.get(to).copied().unwrap_or(chars.len())
    } else {
        at[to - 1] + 1
    };
    start..end
}

/// 截出一段字单独成行，两头的空格不要。
fn cut_out(line: &Line, place: &[(f64, f64)], mut from: usize, mut to: usize) -> Option<Line> {
    let chars: Vec<_> = line.text.chars().collect();
    while from < to && chars[from].is_whitespace() {
        from += 1;
    }
    while from < to && chars[to - 1].is_whitespace() {
        to -= 1;
    }
    if from >= to {
        return None;
    }
    let left = place[from].0;
    let right = place[from..to].iter().fold(left, |x, e| x.max(e.1));
    let width = (right - left).max(f64::EPSILON);
    let spans = if line.spans.len() == chars.len() {
        place[from..to]
            .iter()
            .map(|(s, e)| ((s - left) / width, (e - left) / width))
            .collect()
    } else {
        Vec::new()
    };
    Some(Line {
        text: chars[from..to].iter().collect(),
        confidence: line.confidence,
        bounds: Bounds {
            x: left,
            width,
            ..line.bounds
        },
        spans: legal(spans),
        quad: line.quad.map(|quad| {
            let across = |x: f64| (x - line.bounds.x) / line.bounds.width;
            part(quad, across(left), across(right))
        }),
        place: line.place,
    })
}

/// 字框要从左到右、都在行框里；不合法就整行不给，调用方退回行框。
fn legal(spans: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    const SLACK: f64 = 1e-6;
    let fine = spans.windows(2).all(|pair| pair[0].0 <= pair[1].0)
        && spans
            .iter()
            .all(|&(s, e)| s >= -SLACK && s <= e && e <= 1.0 + SLACK);
    if fine { spans } else { Vec::new() }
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
    let mut cut = None;
    if has_positions {
        // 在重叠区找同一个字的两份框，用最靠近缝中线的字边界做切点。
        // 切口以外的识别即使有错字也不用完全相同。
        let mut best = f64::INFINITY;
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
                    if distance < best {
                        best = distance;
                        cut = Some((li, ri));
                    }
                }
            }
        }
    }
    let (left_count, right_start) = match cut {
        Some((li, ri)) => {
            for (line, range) in [(left, 0..li), (right, ri..r.len())] {
                spans.extend(range.map(|i| {
                    let (s, e) = absolute(line, i);
                    ((s - bounds.x) / bounds.width, (e - bounds.x) / bounds.width)
                }));
            }
            (li, ri)
        }
        // Vision 只给词框或没给字框：按文字接。
        None => {
            let middle = |(s, e): &(f64, f64)| (s + e) / 2.0;
            let shared = (
                extents(left)
                    .iter()
                    .filter(|e| middle(e) > right.bounds.x)
                    .count(),
                extents(right)
                    .iter()
                    .filter(|e| middle(e) < left.bounds.x + left.bounds.width)
                    .count(),
            );
            common_text(&l, &r, shared)?
        }
    };
    Some(Line {
        text: l[..left_count].iter().chain(&r[right_start..]).collect(),
        confidence: left.confidence.min(right.confidence),
        bounds,
        spans: legal(spans),
        quad: left
            .quad
            .zip(right.quad)
            .map(|(l, r)| [l[0], r[1], r[2], l[3]]),
        place: bounds,
    })
}

/// 左半的末尾和右半的开头共同的文字，缝两边各容许几个切坏的字。重复的字（`AAAA`、一串数字）有好几种接法，
/// 取和重叠区里的字数（`shared`：左半几个、右半几个）最接近的；差太多就不接。
/// 交回左半留几个字、右半从第几个字接起。
fn common_text(l: &[char], r: &[char], shared: (usize, usize)) -> Option<(usize, usize)> {
    let most = 2 + (shared.0 + shared.1) / 4;
    let mut best = None;
    for lost in 0..=BROKEN.min(l.len()) {
        for skipped in 0..=BROKEN.min(r.len()) {
            let (a, b) = (&l[..l.len() - lost], &r[skipped..]);
            let least = if lost + skipped == 0 { 1 } else { COMMON };
            for n in least..=a.len().min(b.len()) {
                if a[a.len() - n..] != b[..n] {
                    continue;
                }
                let off = (n + lost).abs_diff(shared.0) + (n + skipped).abs_diff(shared.1);
                let cost = (off, lost + skipped);
                if off <= most && best.is_none_or(|(least, _, _)| cost < least) {
                    best = Some((cost, a.len(), skipped + n));
                }
            }
        }
    }
    best.map(|(_, left, right)| (left, right))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(
        gray: &Gray<'_>,
        options: &Options,
        cancel: &Cancel,
        mut recognize: impl FnMut(&Gray<'_>, &Options) -> Result<Vec<Line>, Error>,
        mut recognize_tile: impl FnMut(&Gray<'_>, &Options) -> Result<Vec<Line>, Error>,
    ) -> Result<Vec<Line>, Error> {
        check(gray)?;
        let initial = super::whole(gray, options, cancel, &mut recognize)?;
        fill(gray, initial, options, cancel, &mut recognize_tile)
    }

    /// 整张识别出来的一行。
    fn whole(line: Line) -> Entry {
        Entry {
            line,
            area: None,
            weak: false,
        }
    }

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
            place: Bounds {
                x,
                y: 0.5,
                width,
                height: 0.05,
            },
            quad: None,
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
    fn half_windows_hold_everything_up_to_half_a_window() {
        for (w, h) in [(300, 200), (1000, 2500), (2600, 1001)] {
            let all = halves(w, h, 1000);
            assert!(all.iter().all(|&(x, y, a, b)| x + a <= w && y + b <= h));
            for x in (0..w.saturating_sub(500).max(1)).step_by(37) {
                for y in (0..h.saturating_sub(500).max(1)).step_by(41) {
                    let (right, bottom) = ((x + 500).min(w), (y + 500).min(h));
                    assert!(
                        all.iter().any(|&(a, b, c, d)| a <= x
                            && b <= y
                            && right <= a + c
                            && bottom <= b + d),
                        "{x} {y}"
                    );
                }
            }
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
        let pixels = vec![0; 4002 * 100];
        let gray = Gray {
            width: 4000,
            height: 100,
            stride: 4002,
            pixels: &pixels,
        };
        let mut calls = 0;
        let result = read(
            &gray,
            &Options::default(),
            &Cancel::new(),
            |_, _| panic!("长条不整图识别"),
            |tile, opts| {
                assert_eq!(tile.stride, 4002);
                assert_eq!(opts.positions, Positions::Characters);
                assert_eq!(tile.pixels.as_ptr(), pixels[900 * calls..].as_ptr());
                calls += 1;
                Ok(vec![line("字", 0.0, 0.05, true)])
            },
        )
        .unwrap();
        assert!(calls > 1);
        assert_eq!(result[1].bounds.x, 0.225);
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
        let mut lines = vec![whole(line("半截", 0.1, 0.2, true))];
        merge(&mut lines, line("半截", 0.1, 0.2, true), area, false);
        assert_eq!(lines.len(), 1);
        merge(&mut lines, line("半截完整", 0.1, 0.4, true), area, false);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].line.text, "半截完整");
        merge(&mut lines, line("新行", 0.8, 0.1, false), area, false);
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
        let texts = |lines: &[Entry]| -> Vec<String> {
            lines.iter().map(|e| e.line.text.clone()).collect()
        };
        // 左右两栏在块里被连成一行：不要。
        let columns = || {
            vec![
                whole(line("左栏文字", 0.1, 0.3, true)),
                whole(line("右栏文字", 0.5, 0.3, true)),
            ]
        };
        let mut lines = columns();
        let mut both = line("左栏文字右栏文字", 0.1, 0.7, true);
        for (i, span) in both.spans.iter_mut().enumerate() {
            let x = i as f64 * 0.075 + if i < 4 { 0.0 } else { 0.1 };
            *span = (x / 0.7, (x + 0.075) / 0.7);
        }
        merge(&mut lines, both, area, false);
        merge(
            &mut lines,
            line("左栏文字右栏文字", 0.1, 0.7, false),
            area,
            false,
        );
        assert_eq!(texts(&lines), ["左栏文字", "右栏文字"]);
        // 块里认成了别的字，或只多个符号：不换。
        let mut lines = vec![whole(line("may", 0.1, 0.2, true))];
        merge(&mut lines, line("mav be", 0.1, 0.2, true), area, false);
        merge(&mut lines, line("_ may", 0.09, 0.22, true), area, false);
        assert_eq!(texts(&lines), ["may"]);
        // 最低一档的换成拿得准的。
        lines[0].line.confidence = 0.3;
        merge(&mut lines, line("mav", 0.1, 0.2, true), area, false);
        assert_eq!(texts(&lines), ["mav"]);
    }

    /// 只有补漏时才丢单字和最低一档；长条图全留。
    #[test]
    fn strips_keep_short_and_uncertain_lines() {
        for (w, h, kept) in [(400usize, 2000usize, 2), (2000, 2000, 0)] {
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
            merge(&mut lines, line("甲乙丙丁", 0.2, 0.4, spans), left, false);
            merge(&mut lines, line("丙丁戊己", 0.4, 0.4, spans), right, false);
            assert_eq!(lines.len(), 1);
            let joined = &lines[0].line;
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
        merge(&mut lines, line("甲乙丙丁", 0.2, 0.4, true), left, false);
        merge(&mut lines, line("戊己庚辛", 0.4, 0.4, true), right, false);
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
        merge(&mut lines, line("甲乙丙丁错", 0.2, 0.5, true), left, false);
        merge(&mut lines, line("误丙丁戊己", 0.3, 0.5, true), right, false);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].line.text, "甲乙丙丁戊己");
        assert_eq!(lines[0].line.spans.len(), 6);
    }

    /// 审核找出的几种：新认出的尾巴不能丢，认对的数字不能换。
    #[test]
    fn overlapping_lines_keep_the_old_text_and_add_the_rest() {
        let area = Bounds {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        };
        let texts = |lines: &[Entry]| -> Vec<String> {
            lines.iter().map(|e| e.line.text.clone()).collect()
        };
        for spans in [true, false] {
            let mut lines = vec![whole(line("ABCDEFGH", 0.125, 0.5, spans))];
            merge(
                &mut lines,
                line("BCDEFGHIJK", 0.1875, 0.625, spans),
                area,
                false,
            );
            assert_eq!(texts(&lines), ["ABCDEFGH", "IJK"]);
            let tail = &lines[1].line;
            assert!((tail.bounds.x - 0.625).abs() < 1e-9);
            assert!((tail.bounds.width - 0.1875).abs() < 1e-9);
            assert_eq!(tail.spans.len(), if spans { 3 } else { 0 });
        }
        let mut lines = vec![whole(line("2010", 0.1, 0.2, true))];
        merge(&mut lines, line("20100", 0.1, 0.2, true), area, false);
        assert_eq!(texts(&lines), ["2010"]);
    }

    fn whole_page() -> Bounds {
        Bounds {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        }
    }

    fn texts(lines: &[Entry]) -> Vec<&str> {
        lines.iter().map(|e| e.line.text.as_str()).collect()
    }

    /// 拿得准的金额不能被少了符号的补行换掉，只接上多出来的字。
    #[test]
    fn growing_a_confident_line_keeps_its_symbols_and_position() {
        for spans in [true, false] {
            let old = line("-12.50", 0.1, 0.2, spans);
            let mut lines = vec![whole(old.clone())];
            let mut new = line("1250元", 0.1, 0.25, spans);
            new.confidence = 0.5;
            merge(&mut lines, new, whole_page(), false);
            assert_eq!(texts(&lines), ["-12.50元"], "{spans}");
            let grown = &lines[0].line;
            assert_eq!((grown.bounds.x, grown.bounds.y), (0.1, 0.5));
            assert!((grown.bounds.width - 0.25).abs() < 1e-9);
            assert_eq!(grown.spans.len(), if spans { 7 } else { 0 });
        }
    }

    /// 整张只认出左栏时，横跨两栏的补行只补上右栏，不把两栏连成一行。
    #[test]
    fn a_line_across_the_gutter_only_adds_the_other_column() {
        for confidence in [1.0, 0.3] {
            for spans in [true, false] {
                if confidence < 0.5 && !spans {
                    continue; // 旧行拿不准、新行又没有字框：看不出缝。
                }
                let mut old = line("左栏文字", 0.1, 0.3, true);
                old.confidence = confidence;
                let mut lines = vec![whole(old)];
                let mut both = line("左栏文字右栏文字", 0.1, 0.72, spans);
                for (i, span) in both.spans.iter_mut().enumerate() {
                    let x = i as f64 * 0.075 + if i < 4 { 0.0 } else { 0.12 };
                    *span = (x / 0.72, (x + 0.075) / 0.72);
                }
                merge(&mut lines, both, whole_page(), false);
                let mut found = texts(&lines);
                found.sort_unstable();
                assert_eq!(found, ["右栏文字", "左栏文字"], "{confidence} {spans}");
            }
        }
    }

    /// 没有逐字框时只在接缝附近看重复，旧行别处有的字照样要补。
    #[test]
    fn repeated_text_away_from_the_seam_is_added() {
        let mut lines = vec![whole(line("ABCD", 0.0, 0.4, false))];
        merge(
            &mut lines,
            line("CDAB", 0.2, 0.4, false),
            whole_page(),
            false,
        );
        assert_eq!(texts(&lines), ["ABCD", "AB"]);
        assert!((lines[1].line.bounds.x - 0.4).abs() < 1e-9);
        // 估的位置偏了一个字：尾巴其实都在旧行里。
        let mut lines = vec![whole(line("ABCDEFGH", 0.0, 0.4, false))];
        merge(
            &mut lines,
            line("EFGH", 0.22, 0.25, false),
            whole_page(),
            false,
        );
        assert_eq!(texts(&lines), ["ABCDEFGH"]);
    }

    /// 行首只漏了编号：补上编号，不重复后面的字。
    #[test]
    fn a_missed_list_number_is_added_without_repeating_text() {
        for (new, expected) in [
            ("8. We keep the number", vec!["We keep the number", "8."]),
            ("x We keep the number", vec!["We keep the number"]),
        ] {
            let mut lines = vec![whole(line("We keep the number", 0.13, 0.54, false))];
            merge(&mut lines, line(new, 0.07, 0.6, false), whole_page(), false);
            assert_eq!(texts(&lines), expected);
        }
    }

    /// 贴着块边的半行，隔壁只认出开头一截：没盖住的字要并进来。
    #[test]
    fn the_uncovered_part_of_a_cut_line_survives() {
        let (w, h) = (500usize, 1900usize);
        let pixels = vec![0; w * h];
        let gray = Gray {
            width: w as u32,
            height: h as u32,
            stride: w,
            pixels: &pixels,
        };
        for (spans, seen, width) in [
            (true, "AB", 0.1),
            (false, "AB", 0.1),
            (true, "XY", 0.1),
            (true, "ABCDEFGH", 0.4),
        ] {
            let mut calls = 0;
            let lines = read(
                &gray,
                &Options::default(),
                &Cancel::new(),
                |_, _| panic!("长条"),
                |tile, _| {
                    calls += 1;
                    let height = f64::from(tile.height);
                    // 整行在 965–1005，第一块到 1000 为止，第二块从 900 起。
                    let mut l = match calls {
                        1 => line("ABCDEFGH", 0.1, 0.4, spans),
                        2 => line(seen, 0.1, width, spans),
                        _ => return Ok(vec![]),
                    };
                    (l.bounds.y, l.bounds.height) = match calls {
                        1 => (0.0, 35.0 / height),
                        _ => (1.0 - 105.0 / height, 40.0 / height),
                    };
                    Ok(vec![l])
                },
            )
            .unwrap();
            let found: Vec<_> = lines.iter().map(|l| l.text.as_str()).collect();
            let expected: &[_] = if seen == "XY" {
                &["XY", "CDEFGH"]
            } else {
                &["ABCDEFGH"]
            };
            assert_eq!(found, expected, "{seen} {spans}");
        }
    }

    #[test]
    fn illegal_spans_are_dropped() {
        assert!(legal(vec![(0.49, 0.5), (0.46, 0.57)]).is_empty());
        assert!(legal(vec![(0.0, 1.2)]).is_empty());
        assert_eq!(legal(vec![(0.0, 0.5), (0.5, 1.0)]).len(), 2);
    }

    /// 贴着块底的整行，隔壁没认出来就留着，认出来了就用隔壁的。
    #[test]
    fn a_line_touching_the_block_edge_survives_when_the_next_block_misses_it() {
        let (w, h) = (500usize, 1900usize);
        let pixels = vec![0; w * h];
        let gray = Gray {
            width: w as u32,
            height: h as u32,
            stride: w,
            pixels: &pixels,
        };
        for (second, expected) in [(None, "半行"), (Some("整行"), "整行")] {
            let mut calls = 0;
            let lines = read(
                &gray,
                &Options::default(),
                &Cancel::new(),
                |_, _| panic!("长条"),
                |tile, _| {
                    calls += 1;
                    let mut l = line("半行", 0.1, 0.5, false);
                    if calls == 1 {
                        l.bounds.y = 0.0;
                        l.bounds.height = 30.0 / f64::from(tile.height);
                        return Ok(vec![l]);
                    }
                    let Some(text) = second.filter(|_| calls == 2) else {
                        return Ok(vec![]);
                    };
                    // 第二块从 900 起，整行在 965–1005。
                    l.text = text.into();
                    l.bounds.y = 1.0 - 105.0 / f64::from(tile.height);
                    l.bounds.height = 40.0 / f64::from(tile.height);
                    Ok(vec![l])
                },
            )
            .unwrap();
            let texts: Vec<_> = lines.iter().map(|l| l.text.as_str()).collect();
            assert_eq!(texts, [expected]);
        }
    }

    /// 竖切把字切成半个：右半的置信度掉到最低一档，接上就留、接不上就丢。
    #[test]
    fn weak_halves_are_kept_only_when_joined() {
        let (w, h) = (3000usize, 2000usize);
        let pixels: Vec<u8> = (0..w * h)
            .map(|i| if i % 4 < 2 { 0 } else { 255 })
            .collect();
        let gray = Gray {
            width: w as u32,
            height: h as u32,
            stride: w,
            pixels: &pixels,
        };
        // 两块：x 0–1700、1530–3000。左半的字到 1700 为止，右半从 1530 起。
        for (left, right, expected) in [
            (
                "像素框和置信度长图切",
                "］图切块后再合并",
                vec!["像素框和置信度长图切块后再合并"],
            ),
            ("像素框和置信度", "完全不同的另一句", vec!["像素框和置信度"]),
        ] {
            let result = read(
                &gray,
                &Options::default(),
                &Cancel::new(),
                |_, _| Ok(Vec::new()),
                |tile, _| {
                    let top = tile.pixels.as_ptr() as usize - pixels.as_ptr() as usize;
                    if top >= w {
                        return Ok(Vec::new());
                    }
                    Ok(vec![if tile.width == 1700 {
                        line(left, 0.5, 0.5, false)
                    } else {
                        let mut half = line(right, 0.0, 0.5, false);
                        half.confidence = 0.3;
                        half
                    }])
                },
            )
            .unwrap();
            let texts: Vec<_> = result.iter().map(|l| l.text.as_str()).collect();
            assert_eq!(texts, expected);
        }
    }

    #[test]
    fn common_text_tolerates_broken_characters() {
        let find = |l: &str, r: &str, shared: (usize, usize)| {
            let (l, r): (Vec<_>, Vec<_>) = (l.chars().collect(), r.chars().collect());
            common_text(&l, &r, shared)
        };
        assert_eq!(find("甲乙丙", "乙丙丁", (2, 2)), Some((3, 2)));
        assert_eq!(find("甲乙丙土", "1乙丙丁", (3, 3)), Some((3, 3)));
        assert_eq!(find("甲乙", "丙丁", (1, 1)), None);
        // 丢了字又只有一个字相同：不可靠。
        assert_eq!(find("甲乙土", "1乙丁", (2, 2)), None);
        // 重复的字按重叠区的宽度取，不取最长的。
        assert_eq!(find("AAAAAA", "AAAAAA", (1, 1)), Some((6, 1)));
    }

    /// 横幅、单行的裁图、小图都整张认一遍就交回，不切。
    #[test]
    fn small_images_are_read_once() {
        for (w, h) in [(800usize, 200usize), (1700, 60), (1200, 1600)] {
            let pixels: Vec<u8> = (0..w * h)
                .map(|i| if i % 4 < 2 { 0 } else { 255 })
                .collect();
            let gray = Gray {
                width: w as u32,
                height: h as u32,
                stride: w,
                pixels: &pixels,
            };
            let lines = read(
                &gray,
                &Options::default(),
                &Cancel::new(),
                |_, _| Ok(vec![line("字", 0.1, 0.05, false)]),
                |_, _| panic!("不切块"),
            )
            .unwrap();
            assert_eq!(lines.len(), 1, "{w}×{h}");
        }
    }

    #[test]
    fn cancellation_between_tiles() {
        let pixels = vec![0; 4000 * 100];
        let gray = Gray {
            width: 4000,
            height: 100,
            stride: 4000,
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
