//! 把普通识别的字按位置放进格子，再和文档识别的字对照。

use super::grid::{Area, Grid, Point};
use super::{Cell, DOUBTFUL, Table};
use crate::vision::{Bounds, Line, Quad, part, span_range};
use engine_core::find::{normalize, wide};
use std::collections::BTreeSet;
use std::ops::Range;

/// 字的中心出格不到行高的这么多，仍算最近的那格（框线和字的框都有几个像素的误差）。
const NEAR: f64 = 0.5;
/// 上下差不到行高的这么多，算格子里的同一行。
const SAME_ROW: f64 = 0.5;

/// 两个词隔得不到行高的这么多，算一句话里的空格。
const SPACE: f64 = 0.8;

/// 一个字在行文字里的字节区间和四角（像素）。
type Glyph = (Range<usize>, [Point; 4]);

/// 一行里空格隔开的一段字。
pub(super) struct Word<'a> {
    pub line: usize,
    /// 整行的文字。
    text: &'a str,
    confidence: f32,
    chars: Vec<Glyph>,
    /// 行高（像素）。
    height: f64,
}

/// 格子里一行里挨着的一段字。
#[derive(Clone, Debug)]
pub(super) struct Piece {
    /// 第几行认出来的；单独再认的没有。
    line: Option<usize>,
    range: Range<usize>,
    pub text: String,
    pub confidence: f32,
    pub height: f64,
    pub corners: Vec<Point>,
}

/// `angle` 是行的斜度（度，逆时针为正），给只有外框的行用。
pub(super) fn words<'a>(lines: &'a [Line], (w, h): (f64, f64), angle: f64) -> Vec<Word<'a>> {
    let pixels = |quad: Quad| quad.map(|(x, y)| (x * w, (1.0 - y) * h));
    let mut out = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let guessed;
        let spans = if line.spans.is_empty() {
            guessed = guess(&line.text);
            &guessed
        } else {
            &line.spans
        };
        let whole = line
            .quad
            .unwrap_or_else(|| corners(line.bounds, (w, h), angle));
        let at = |range: Range<usize>| {
            let (from, to) = span_range(&line.text, range, spans).unwrap_or((0.0, 1.0));
            pixels(part(whole, from, to))
        };
        let quad = pixels(whole);
        let height = distance(middle(quad[0], quad[1]), middle(quad[3], quad[2]));
        for text in line.text.split_whitespace() {
            let start = text.as_ptr() as usize - line.text.as_ptr() as usize;
            let chars = text
                .char_indices()
                .map(|(i, c)| {
                    let range = start + i..start + i + c.len_utf8();
                    (range.clone(), at(range))
                })
                .collect();
            out.push(Word {
                line: index,
                text: &line.text,
                confidence: line.confidence,
                chars,
                height,
            });
        }
    }
    out
}

/// 斜过这么多度，外框就推不出原来的长宽了；这样的图多半已经转正再认，行自己带着四角。
const STEEP: f64 = 35.0;

/// 从外框推回斜着的那一行的四角。
fn corners(b: Bounds, (w, h): (f64, f64), angle: f64) -> Quad {
    let (sin, cos) = angle.to_radians().sin_cos();
    let (wide, tall) = (b.width * w, b.height * h);
    let (long, high) = if angle.abs() > STEEP {
        (wide, tall)
    } else {
        // 外框的宽 = 长·cos + 高·sin，高 = 长·sin + 高·cos。
        let turn = cos * cos - sin * sin;
        let sin = sin.abs();
        (
            (wide * cos - tall * sin) / turn,
            (tall * cos - wide * sin) / turn,
        )
    };
    // 推出来不成样子的（单个字、没歪的行）照外框。
    let ((sin, cos), long, high) = if high >= tall * 0.2 && long > 0.0 && angle.abs() <= STEEP {
        ((sin, cos), long, high)
    } else {
        ((0.0, 1.0), wide, tall)
    };
    let (x, y) = (b.x + b.width / 2.0, b.y + b.height / 2.0);
    [(-1.0, 1.0), (1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)].map(|(along, up)| {
        let (along, up) = (along * long / 2.0, up * high / 2.0);
        (
            x + (along * cos - up * sin) / w,
            y + (along * sin + up * cos) / h,
        )
    })
}

/// 这一行不顺着表格的方向（竖在页边的书名、水印），不是表里的字。
pub(super) fn astray(line: &Line, (w, h): (f64, f64), angle: f64) -> bool {
    if line.text.chars().count() < 3 {
        return false;
    }
    match line.quad {
        Some([a, b, ..]) => {
            let own = ((b.1 - a.1) * h).atan2((b.0 - a.0) * w).to_degrees();
            let off = (own - angle).rem_euclid(360.0);
            off.min(360.0 - off) > STEEP
        }
        None => angle.abs() <= STEEP && line.bounds.height * h > line.bounds.width * w * 1.5,
    }
}

/// 没有逐字的位置时按字宽估。
fn guess(text: &str) -> Vec<(f64, f64)> {
    let unit = |c: char| if wide(c) { 2.0 } else { 1.0 };
    let total: f64 = text.chars().map(unit).sum();
    let mut at = 0.0;
    text.chars()
        .map(|c| {
            let start = at;
            at += unit(c);
            (start / total, at / total)
        })
        .collect()
}

pub(super) fn middle(a: Point, b: Point) -> Point {
    ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0)
}

pub(super) fn distance(a: Point, b: Point) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn center(quad: &[Point; 4]) -> Point {
    middle(middle(quad[0], quad[2]), middle(quad[1], quad[3]))
}

/// 点到格子的距离，在里面是 0。
fn away(quad: &[Point; 4], p: Point) -> f64 {
    let sides = || (0..4).map(|i| (quad[i], quad[(i + 1) % 4]));
    let cross = |(a, b): (Point, Point)| (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
    if sides().all(|s| cross(s) >= 0.0) || sides().all(|s| cross(s) <= 0.0) {
        return 0.0;
    }
    sides()
        .map(|(a, b)| {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let along = ((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy).max(1e-9);
            let along = along.clamp(0.0, 1.0);
            distance(p, (a.0 + dx * along, a.1 + dy * along))
        })
        .fold(f64::INFINITY, f64::min)
}

/// 一个词落在哪几格（从头到尾，每段的字序区间）；None 是哪格都不在。
fn split(grid: &Grid, word: &Word) -> Vec<(Option<usize>, Range<usize>)> {
    let locate = |p: Point| {
        let mut best = None;
        for (index, cell) in grid.cells.iter().enumerate() {
            let away = away(&cell.quad, p);
            if away <= word.height * NEAR && best.is_none_or(|(_, least)| away < least) {
                best = Some((index, away));
            }
        }
        best.map(|(index, _)| index)
    };
    let mut runs: Vec<(Option<usize>, Range<usize>)> = Vec::new();
    for (i, (_, quad)) in word.chars.iter().enumerate() {
        let cell = locate(center(quad));
        match runs.last_mut() {
            Some((last, range)) if *last == cell => range.end = i + 1,
            _ => runs.push((cell, i..i + 1)),
        }
    }
    // 压着格线的单个字母、数字跟着它那个词走。
    while runs.len() > 1 && word.chars.len() > 2 {
        let Some((at, to)) = runs.iter().enumerate().find_map(|(at, (cell, range))| {
            if range.len() != 1 {
                return None;
            }
            let quad = &word.chars[range.start].1;
            [at.checked_sub(1), Some(at + 1)]
                .into_iter()
                .flatten()
                .find(|&into| {
                    let Some((Some(target), _)) = runs.get(into) else {
                        return false;
                    };
                    let other = &grid.cells[*target];
                    let Some(index) = cell else {
                        return quad.iter().any(|&p| away(&other.quad, p) == 0.);
                    };
                    let here = &grid.cells[*index];
                    let side = if here.cols.end == other.cols.start {
                        [1, 2]
                    } else if here.cols.start == other.cols.end {
                        [0, 3]
                    } else {
                        return false;
                    };
                    if here.rows.start >= other.rows.end || other.rows.start >= here.rows.end {
                        return false;
                    }
                    let [a, b] = side.map(|i| here.quad[i]);
                    let cross = |p: Point| (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
                    // 两个凸四边形在每条边的法线上的投影都得有正长度的重叠。
                    let overlaps = |q: &Quad, r: &Quad| {
                        (0..4).all(|i| {
                            let (u, v) = (q[i], q[(i + 1) % 4]);
                            let signed =
                                |p: Point| (v.0 - u.0) * (p.1 - u.1) - (v.1 - u.1) * (p.0 - u.0);
                            let inside = signed(q[(i + 2) % 4]);
                            r.iter().any(|&p| signed(p) * inside > 0.)
                        })
                    };
                    let inside = cross(center(&here.quad));
                    quad.iter().any(|&p| cross(p) * inside < 0.)
                        && quad.iter().any(|&p| cross(p) * inside > 0.)
                        && overlaps(quad, &other.quad)
                        && overlaps(&other.quad, quad)
                })
                .map(|to| (at, to))
        }) else {
            break;
        };
        let (_, lone) = runs.remove(at);
        let into = if to > at { to - 1 } else { to };
        let range = &mut runs[into].1;
        *range = range.start.min(lone.start)..range.end.max(lone.end);
        if at > 0 && at < runs.len() && runs[at].0 == runs[at - 1].0 {
            let (_, next) = runs.remove(at);
            runs[at - 1].1.end = next.end;
        }
    }
    runs
}

/// 收下了字的格子数，和被切开的词数（中文本来就能断开，不算）。
pub(super) fn held(grid: &Grid, words: &[Word]) -> (usize, usize) {
    let mut cells = BTreeSet::new();
    let mut cut = 0;
    let area = grid.area();
    for word in words.iter().filter(|w| near(area, w)) {
        let runs = split(grid, word);
        cells.extend(runs.iter().filter_map(|r| r.0));
        let first = &word.chars[0].0;
        let last = &word.chars[word.chars.len() - 1].0;
        cut += usize::from(runs.len() > 1 && !word.text[first.start..last.end].chars().any(wide));
    }
    (cells.len(), cut)
}

fn near(area: Area, word: &Word) -> bool {
    let b = Area::around(word.chars.iter().flat_map(|c| c.1));
    b.right >= area.left - word.height
        && b.left <= area.right + word.height
        && b.bottom >= area.top - word.height
        && b.top <= area.bottom + word.height
}

/// 表格自己的方向：沿行走、沿列走的单位向量。
struct Frame {
    along: Point,
    down: Point,
}

impl Frame {
    fn new(quad: &[Point; 4]) -> Self {
        let unit = |a: Point, b: Point| {
            let d = distance(a, b).max(1e-9);
            ((b.0 - a.0) / d, (b.1 - a.1) / d)
        };
        Self {
            along: unit(quad[0], quad[1]),
            down: unit(quad[0], quad[3]),
        }
    }

    fn place(&self, p: Point) -> Point {
        (
            p.0 * self.along.0 + p.1 * self.along.1,
            p.0 * self.down.0 + p.1 * self.down.1,
        )
    }

    fn area(&self, points: impl IntoIterator<Item = Point>) -> Area {
        Area::around(points.into_iter().map(|p| self.place(p)))
    }
}

/// 放好字的一张表。
pub(super) struct Filled {
    /// 每格的字，和 `Grid::cells` 一一对应。
    pub cells: Vec<Vec<Piece>>,
    /// 格子里还有没认出来的墨。
    pub unread: Vec<bool>,
    missed: Vec<String>,
    lines: BTreeSet<usize>,
}

impl Filled {
    pub(super) fn new(grid: &Grid, words: &[Word]) -> Self {
        let mut out = Self {
            cells: vec![Vec::new(); grid.cells.len()],
            unread: vec![false; grid.cells.len()],
            missed: Vec::new(),
            lines: BTreeSet::new(),
        };
        let frame = Frame::new(&grid.cells[0].quad);
        let whole = frame.area(grid.cells.iter().flat_map(|c| c.quad));
        let area = grid.area();
        // 搭着表的行整行都看，伸出去的那截才不会没了着落。
        let touching: BTreeSet<usize> = words
            .iter()
            .filter(|w| near(area, w))
            .map(|w| w.line)
            .collect();
        let words: Vec<&Word> = words
            .iter()
            .filter(|w| touching.contains(&w.line))
            .collect();
        for line in words.chunk_by(|a, b| a.line == b.line) {
            let mut runs: Vec<(Option<usize>, Range<usize>, &[Glyph])> = Vec::new();
            for word in line {
                for (cell, run) in split(grid, word) {
                    let chars = &word.chars[run];
                    let range = chars[0].0.start..chars[chars.len() - 1].0.end;
                    runs.push((cell, range, chars));
                }
            }
            out.settle(grid, line[0].text, &mut runs);
            let mut missed = Vec::new();
            // 这一行里进了表的字，和整行的字比，少了就是还有一截在表外面。
            let mut placed = 0;
            for (cell, range, chars) in runs {
                let corners = chars.iter().flat_map(|c| c.1);
                let count = chars.len();
                let Some(cell) = cell else {
                    let (x, y) = frame.place(center(&chars[chars.len() / 2].1));
                    if (whole.left..whole.right).contains(&x)
                        && (whole.top..whole.bottom).contains(&y)
                    {
                        missed.push(&line[0].text[range]);
                        placed += count;
                    }
                    continue;
                };
                placed += count;
                match out.cells[cell].last_mut() {
                    // 同一行里挨着的几个词连原来的空格一起接上。
                    Some(old) if old.line == Some(line[0].line) => {
                        old.range.end = range.end;
                        old.text = line[0].text[old.range.clone()].to_owned();
                        old.corners.extend(corners);
                    }
                    _ => out.cells[cell].push(Piece {
                        line: Some(line[0].line),
                        text: line[0].text[range.clone()].to_owned(),
                        range,
                        confidence: line[0].confidence,
                        height: line[0].height,
                        corners: corners.collect(),
                    }),
                }
            }
            if !missed.is_empty() {
                out.missed.push(missed.join(" "));
            }
            let all = line[0].text.chars().filter(|c| !c.is_whitespace()).count();
            if placed == all {
                out.lines.insert(line[0].line);
            }
        }
        out
    }

    /// 挨着的几个词（中间只隔一个空格）落在几格里，文档识别却把它们一起认在其中一格（通栏的一句话、
    /// 压着格线的数）：照它的，不拆开。
    fn settle(
        &self,
        grid: &Grid,
        text: &str,
        runs: &mut [(Option<usize>, Range<usize>, &[Glyph])],
    ) {
        for group in runs.chunk_by_mut(|a, b| {
            let (left, right) = (a.2[a.2.len() - 1].1, b.2[0].1);
            distance(left[1], right[0]) <= distance(left[1], left[2]) * SPACE
        }) {
            // 一句话伸出格子、伸出表边一截的，跟着前面（开头的跟着后面）那几个词走。
            for i in 1..group.len() {
                group[i].0 = group[i].0.or(group[i - 1].0);
            }
            for i in (1..group.len()).rev() {
                group[i - 1].0 = group[i - 1].0.or(group[i].0);
            }
            let cells: BTreeSet<usize> = group.iter().filter_map(|r| r.0).collect();
            if cells.len() < 2 {
                continue;
            }
            let whole = &text[group[0].1.start..group[group.len() - 1].1.end];
            // 只有两个词、各在各的格里的是挨得近的两列，文档识别并错了。
            let words = whole.split_whitespace().count();
            if words < 3 && group.len() <= words {
                continue;
            }
            if let Some(owner) = cells.iter().find(|&&c| same(&grid.cells[c].text, whole)) {
                group.iter_mut().for_each(|run| run.0 = Some(*owner));
            }
        }
    }

    /// 单独再认出来的一段。
    pub(super) fn add(&mut self, cell: usize, text: String, confidence: f32, area: [Point; 4]) {
        self.cells[cell].push(Piece {
            line: None,
            range: 0..0,
            text,
            confidence,
            height: distance(area[0], area[3]),
            corners: area.into(),
        });
    }

    pub(super) fn table(self, grid: &Grid, (w, h): (f64, f64)) -> Table {
        let bounds = |a: Area| Bounds {
            x: a.left / w,
            y: 1.0 - a.bottom / h,
            width: (a.right - a.left) / w,
            height: (a.bottom - a.top) / h,
        };
        let mut read: Vec<(String, f32)> = grid
            .cells
            .iter()
            .zip(self.cells)
            .map(|(slot, pieces)| {
                let confidence = pieces.iter().map(|p| p.confidence).fold(1.0, f32::min);
                (assemble(pieces, &Frame::new(&slot.quad)), confidence)
            })
            .collect();
        gather(grid, &mut read);
        let cells = grid
            .cells
            .iter()
            .enumerate()
            .map(|(index, slot)| {
                let (text, confidence) = read[index].clone();
                let system = slot.text.trim();
                let agreed = system.is_empty() || same(&text, system) || {
                    // 文档识别把同一行隔壁几格的字也并了进来，拆开以后都对得上。
                    !text.is_empty() && aligned(system, &text, index, grid, &read)
                };
                let only_system = text.is_empty() && !system.is_empty();
                Cell {
                    rows: slot.rows.clone(),
                    cols: slot.cols.clone(),
                    bounds: bounds(Area::around(slot.quad)),
                    doubtful: !agreed || confidence < DOUBTFUL,
                    other: (!only_system && !agreed).then(|| system.to_owned()),
                    unread: self.unread[index] && !only_system,
                    confidence: if only_system {
                        slot.confidence
                    } else {
                        confidence
                    },
                    text: if only_system { system.to_owned() } else { text },
                }
            })
            .collect();
        Table {
            rows: grid.rows,
            cols: grid.cols,
            bounds: bounds(grid.area()),
            cells,
            missed: self.missed,
            lines: self.lines.into_iter().collect(),
        }
    }
}

/// 文档识别把通栏的一句话认在一格里、左右几格空着，普通识别的字却散在这几格：并回那一格。
fn gather(grid: &Grid, read: &mut [(String, f32)]) {
    for (index, slot) in grid.cells.iter().enumerate() {
        if slot.text.split_whitespace().nth(1).is_none() || same(&read[index].0, &slot.text) {
            continue;
        }
        let mut row: Vec<usize> = (0..grid.cells.len())
            .filter(|&i| grid.cells[i].rows == slot.rows)
            .collect();
        row.sort_by_key(|&i| grid.cells[i].cols.start);
        let runs = row.chunk_by(|&a, &b| {
            let free = |i: usize| i == index || grid.cells[i].text.trim().is_empty();
            free(a) && free(b)
        });
        let Some(run) = runs.into_iter().find(|run| run.contains(&index)) else {
            continue;
        };
        let texts = run.iter().map(|&i| read[i].0.as_str());
        let whole = texts
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if same(&whole, &slot.text) {
            let least = run.iter().map(|&i| read[i].1).fold(1.0, f32::min);
            for &i in run {
                read[i] = (String::new(), 1.0);
            }
            read[index] = (whole, least);
        }
    }
}

/// 一格里的几段：从上到下，同一行从左到右。
fn assemble(pieces: Vec<Piece>, frame: &Frame) -> String {
    let mut placed: Vec<(Point, f64, String)> = pieces
        .into_iter()
        .map(|p| {
            let a = frame.area(p.corners);
            ((a.left, (a.top + a.bottom) / 2.0), p.height, p.text)
        })
        .collect();
    placed.sort_by(|a, b| a.0.1.total_cmp(&b.0.1));
    /// 中线的高度、行高、从哪里起是什么字。
    type Row = (f64, f64, Vec<(f64, String)>);
    let mut rows: Vec<Row> = Vec::new();
    for ((x, y), height, text) in placed {
        match rows.last_mut() {
            Some((at, tall, row)) if y - *at <= tall.max(height) * SAME_ROW => {
                row.push((x, text));
            }
            _ => rows.push((y, height, vec![(x, text)])),
        }
    }
    let rows: Vec<String> = rows
        .into_iter()
        .map(|(_, _, mut row)| {
            row.sort_by(|a, b| a.0.total_cmp(&b.0));
            row.into_iter().fold(String::new(), |mut out, (_, text)| {
                let joined = out.chars().next_back().is_none_or(wide)
                    && text.chars().next().is_some_and(wide);
                if !out.is_empty() && !joined {
                    out.push(' ');
                }
                out + &text
            })
        })
        .collect();
    rows.join("\n")
}

/// 本格必须完整出现在原来的列序位置，两边按列向外核对。
fn aligned(all: &str, part: &str, index: usize, grid: &Grid, read: &[(String, f32)]) -> bool {
    let slot = &grid.cells[index];
    let tokens: Vec<_> = all.split_whitespace().collect();
    let own: Vec<_> = part.split_whitespace().collect();
    let mut row: Vec<_> = grid
        .cells
        .iter()
        .enumerate()
        .filter(|(_, c)| c.rows.contains(&slot.rows.start))
        .collect();
    row.sort_by_key(|(_, c)| c.cols.start);
    let words = |&(i, _): &(usize, &super::grid::Slot)| read[i].0.split_whitespace();
    let at = row.iter().position(|&(i, _)| i == index).unwrap();
    !own.is_empty()
        && tokens.windows(own.len()).enumerate().any(|(k, seq)| {
            seq.iter().zip(&own).all(|(a, b)| same(a, b))
                && tokens[..k]
                    .iter()
                    .rev()
                    .zip(row[..at].iter().flat_map(words).rev())
                    .filter(|(a, b)| same(a, b))
                    .count()
                    == k
                && tokens[k + own.len()..]
                    .iter()
                    .zip(row[at + 1..].iter().flat_map(words))
                    .filter(|(a, b)| same(a, b))
                    .count()
                    == tokens.len() - k - own.len()
        })
}

/// 归一化以后一样：空白、全角半角、大小写、几种点和横线不算不一样。
fn same(a: &str, b: &str) -> bool {
    let plain = |text: &str| -> String {
        normalize(text)
            .text
            .chars()
            .filter(|c| !c.is_whitespace())
            .map(|c| match c {
                '•' | '・' | '∙' | '⋅' | '●' => '·',
                '–' | '—' | '−' | '一' | 'ー' | '_' => '-',
                c => c,
            })
            .collect()
    };
    plain(a) == plain(b)
}

#[test]
fn three_digits() {
    // 顶角落在上一行的底边。
    let grid = Grid {
        rows: 2,
        cols: 3,
        cells: (0..6)
            .map(|i| {
                let x = (i % 3) as f64 * 20.;
                let y = if i < 3 { -20. } else { 0. };
                super::grid::Slot {
                    rows: i / 3..i / 3 + 1,
                    cols: i % 3..i % 3 + 1,
                    text: (i + 1).to_string(),
                    confidence: 1.,
                    quad: [(x, y), (x + 20., y), (x + 20., y + 20.), (x, y + 20.)],
                }
            })
            .collect(),
    };
    let word = Word {
        line: 0,
        text: "123",
        confidence: 1.,
        height: 20.,
        chars: (0..3)
            .map(|i| {
                let x = i as f64 * 20. + 5.;
                (i..i + 1, [(x, 0.), (x + 10., 0.), (x + 10., 20.), (x, 20.)])
            })
            .collect(),
    };
    assert_eq!(split(&grid, &word).len(), 3);
    let mut word = word;
    word.chars[0].1 = [(1., 0.), (7., 0.), (7., 20.), (1., 20.)];
    word.chars[1].1 = [(8., 0.), (16., 0.), (16., 20.), (8., 20.)];
    for (x, y, count) in [(17., -1., 1), (20., -1., 2), (17., 20., 2)] {
        word.chars[2].1 = [(x, y), (25., y), (25., 21.), (x, 21.)];
        assert_eq!(split(&grid, &word).len(), count);
    }
}

#[test]
fn reversed_numbers() {
    let grid = Grid {
        rows: 1,
        cols: 2,
        cells: (0..2)
            .map(|i| super::grid::Slot {
                rows: 0..1,
                cols: i..i + 1,
                text: String::new(),
                confidence: 1.,
                quad: [(0., 0.); 4],
            })
            .collect(),
    };
    let read = [("12".into(), 1.), ("34".into(), 1.)];
    assert!(!aligned("34 12", "12", 0, &grid, &read));
    assert!(!aligned("12 34 34", "12", 0, &grid, &read));
    assert!(aligned("12 34", "12", 0, &grid, &read));
    assert!(aligned("12 34", "34", 1, &grid, &read));
}
