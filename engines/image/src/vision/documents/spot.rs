//! 找出普通识别漏下的一列列字，挑出文档识别认出来的竖排列。几何都在这里，不依赖 Vision。

use super::Stem;
use crate::vision::{Bounds, Line, Quad, around};
use engine_core::find::wide;

/// 一列的长至少是宽的几倍（两个字的列约为 2）。
const TALL: f64 = 1.5;
/// 列最多斜多少（左右偏移和上下长度之比，约 30 度）。
const LEAN: f64 = 0.6;
/// 找出来的框要像一列字：至少几个字、长是宽的几倍、宽不小于图长边的多少。木纹、栏杆、图里的细线也会被
/// 找出来，多半又细又零散；更细的要凑够几列才算（字宽 0.8% 时文档识别还能对七八成，0.6% 就认不出了）。
const STRIP_CHARACTERS: usize = 4;
const STRIP_TALL: f64 = 3.0;
const STRIP_WIDTH: f64 = 0.01;
const FINE_WIDTH: f64 = 0.005;
const FINE_STRIPS: usize = 3;
/// 中轴线有这么多落在已认出的行里，就算认过了。
const COVERED: f64 = 0.5;
/// 列宽至少是认出的最细那列的这么多，才算同一批字。
const ALIKE: f64 = 0.5;
/// 沿中轴线取几个点看盖没盖住。
const SAMPLES: usize = 24;
/// 文档识别的置信度低于这个的不要（多半的字是错的），算没认出来。
const MIN_CONFIDENCE: f32 = 0.4;

/// 转 90 度找到的一行字，框已换回没转的图。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Strip {
    pub bounds: Bounds,
    pub characters: usize,
}

/// 文档识别交回的一行。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Found {
    pub text: String,
    pub confidence: f32,
    /// 左上、右上、右下、左下，按读的方向：竖排的「上边」是这一列的右侧，从头到尾。
    pub corners: Quad,
    /// 每个 Unicode 字符的框；取不全时为空。
    pub characters: Vec<Bounds>,
}

impl Stem {
    /// 点在这一列上，左右各放宽一整列宽（找出来的框常把斜着的几列连在一起）。
    fn covers(&self, x: f64, y: f64) -> bool {
        let [start, end] = self.axis;
        let down = (start.1 - y) / (start.1 - end.1);
        let middle = start.0 + (end.0 - start.0) * down;
        (0.0..=1.0).contains(&down) && (x - middle).abs() <= self.thickness * 1.5
    }
}

/// 普通识别漏下的一列：宽（图长边的比例）和中轴线。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Left {
    width: f64,
    axis: [(f64, f64); 2],
}

/// 找出来的列里，像一列字、又没被认出的行盖住的。
pub(super) fn left(size: (f64, f64), lines: &[Line], strips: &[Strip]) -> Vec<Left> {
    let mut left: Vec<Left> = strips
        .iter()
        .filter(|s| {
            s.characters >= STRIP_CHARACTERS
                && s.bounds.height * size.1 >= s.bounds.width * size.0 * STRIP_TALL
        })
        .map(|s| {
            let x = s.bounds.x + s.bounds.width / 2.0;
            Left {
                width: s.bounds.width * size.0 / size.0.max(size.1),
                axis: [(x, s.bounds.y + s.bounds.height), (x, s.bounds.y)],
            }
        })
        .filter(|one| one.width >= FINE_WIDTH && !read_already(one.axis, lines))
        .collect();
    if left.len() < FINE_STRIPS {
        left.retain(|one| one.width >= STRIP_WIDTH);
    }
    left
}

/// 找出来的横行里，没被认出的行盖住的一共几个字。横躺的竖排页就是这样：一列成了一行，普通识别认不出。
pub(super) fn unread(size: (f64, f64), lines: &[Line], strips: &[Strip]) -> usize {
    strips
        .iter()
        .filter(|s| {
            let b = s.bounds;
            let y = b.y + b.height / 2.0;
            s.characters >= STRIP_CHARACTERS
                && b.width * size.0 >= b.height * size.1 * STRIP_TALL
                && b.height * size.1 >= size.0.max(size.1) * FINE_WIDTH
                && !read_already([(b.x, y), (b.x + b.width, y)], lines)
        })
        .map(|s| s.characters)
        .sum()
}

/// 从文档识别的结果里挑出漏下的列；`found` 是 None 就是认不了。另交回还有没有没认出来的。
pub(super) fn collect(
    size: (f64, f64),
    lines: &[Line],
    left: &[Left],
    found: Option<&[Found]>,
) -> (Vec<Line>, bool) {
    let Some(found) = found else {
        return (Vec::new(), !left.is_empty());
    };
    let mut columns: Vec<(Line, Stem)> = Vec::new();
    let mut missed = false;
    for one in found {
        let stem = Stem::new(one.corners);
        if !upright(one, stem, size)
            || read_already(stem.axis, lines)
            || !one.text.chars().any(wide)
        {
            continue;
        }
        if one.confidence >= MIN_CONFIDENCE {
            columns.push((line(one, stem), stem));
        } else {
            missed = true;
        }
    }
    // 一列都没认出来，多半是花纹；认出了几列，剩下的里字差不多大的才当成漏了的。
    let finest = columns
        .iter()
        .map(|(_, stem)| stem.thickness * size.0 / size.0.max(size.1))
        .fold(f64::INFINITY, f64::min);
    missed |= left.iter().any(|one| {
        one.width >= finest * ALIKE
            && share(one.axis, |x, y| {
                columns.iter().any(|(_, stem)| stem.covers(x, y))
            }) < COVERED
    });
    (columns.into_iter().map(|(line, _)| line).collect(), missed)
}

/// 中轴线多半落在已认出的行里。
pub(super) fn read_already(axis: [(f64, f64); 2], lines: &[Line]) -> bool {
    let inside = |x: f64, y: f64| {
        lines
            .iter()
            .map(|line| line.bounds)
            .any(|b| b.x <= x && x <= b.x + b.width && b.y <= y && y <= b.y + b.height)
    };
    share(axis, inside) >= COVERED
}

/// 中轴线上有多少落在 `inside` 里。
fn share([a, b]: [(f64, f64); 2], inside: impl Fn(f64, f64) -> bool) -> f64 {
    let count = (0..SAMPLES)
        .filter(|&i| {
            let t = (i as f64 + 0.5) / SAMPLES as f64;
            inside(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
        })
        .count();
    count as f64 / SAMPLES as f64
}

/// 是一列正着的字：从上往下、够长、不太斜。
fn upright(one: &Found, stem: Stem, (w, h): (f64, f64)) -> bool {
    let [start, end] = stem.axis;
    let (dx, dy) = ((end.0 - start.0) * w, (start.1 - end.1) * h);
    !one.text.trim().is_empty()
        && stem.thickness > 0.0
        && dy > 0.0
        && dx.abs() <= dy * LEAN
        && dy >= stem.thickness * w * TALL
}

fn line(one: &Found, stem: Stem) -> Line {
    let [start, end] = stem.axis;
    let mut spans = Vec::new();
    if one.characters.len() == one.text.chars().count() {
        let along = |y: f64| (start.1 - y) / (start.1 - end.1);
        let mut from = 0.0;
        for c in &one.characters {
            let top = along(c.y + c.height).clamp(from, 1.0);
            spans.push((top, along(c.y).clamp(top, 1.0)));
            from = top;
        }
    }
    let bounds = around(one.corners);
    Line {
        text: one.text.clone(),
        confidence: one.confidence,
        bounds,
        spans,
        place: bounds,
        quad: Some(one.corners),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (f64, f64) = (1000.0, 1000.0);

    fn strip(x: f64, y: f64, w: f64, h: f64, characters: usize) -> Strip {
        Strip {
            bounds: Bounds {
                x,
                y,
                width: w,
                height: h,
            },
            characters,
        }
    }

    /// 从上到下读的一列，框照文档识别的给法：右边是「上边」。
    fn found(text: &str, x: f64, w: f64, confidence: f32) -> Found {
        let n = text.chars().count() as f64;
        Found {
            text: text.into(),
            confidence,
            corners: [(x + w, 0.9), (x + w, 0.1), (x, 0.1), (x, 0.9)],
            characters: (0..n as usize)
                .map(|i| Bounds {
                    x,
                    y: 0.9 - 0.8 * (i as f64 + 1.0) / n,
                    width: w,
                    height: 0.8 / n,
                })
                .collect(),
        }
    }

    fn horizontal(x: f64, y: f64, w: f64, h: f64) -> Line {
        Line {
            text: "横排".into(),
            confidence: 1.0,
            bounds: Bounds {
                x,
                y,
                width: w,
                height: h,
            },
            spans: Vec::new(),
            place: Bounds {
                x,
                y,
                width: w,
                height: h,
            },
            quad: None,
        }
    }

    /// 有没有漏下的，加上文档识别认出来的。
    fn fill(lines: &[Line], strips: &[Strip], found: Option<&[Found]>) -> (Vec<Line>, bool) {
        collect(SIZE, lines, &left(SIZE, lines, strips), found)
    }

    #[test]
    fn covered_or_unlike_text_is_not_left_over() {
        // 横排正文转过去也会找到些行，都被认出的行盖着。
        let page = [horizontal(0.1, 0.1, 0.8, 0.8)];
        let covered = [strip(0.4, 0.2, 0.04, 0.5, 12)];
        // 太细、太短、字太少的不像一列字。
        let texture = [
            strip(0.4, 0.2, 0.008, 0.5, 12),
            strip(0.5, 0.2, 0.004, 0.5, 12),
            strip(0.4, 0.2, 0.1, 0.2, 12),
            strip(0.4, 0.2, 0.04, 0.5, 3),
        ];
        for (lines, strips) in [(&page[..], &covered[..]), (&[], &texture), (&page, &[])] {
            assert!(left(SIZE, lines, strips).is_empty());
        }
    }

    #[test]
    fn fine_columns_count_only_in_numbers() {
        let strips = [0.3, 0.4, 0.5].map(|x| strip(x, 0.1, 0.008, 0.8, 10));
        assert!(!fill(&[], &strips[..2], None).1);
        assert!(fill(&[], &strips, None).1);
    }

    #[test]
    fn keeps_only_vertical_columns_not_read_before() {
        let strips = [strip(0.8, 0.1, 0.04, 0.8, 10)];
        let lines = [horizontal(0.38, 0.05, 0.1, 0.9)];
        let mut across = found("横排的一行", 0.1, 0.04, 1.0);
        across.corners = [(0.1, 0.95), (0.5, 0.95), (0.5, 0.9), (0.1, 0.9)];
        let mut upward = found("朝上写的字", 0.6, 0.04, 1.0);
        upward.corners = [(0.6, 0.1), (0.6, 0.9), (0.64, 0.9), (0.64, 0.1)];
        let answer = vec![
            found("天地玄黄", 0.8, 0.04, 0.9),
            found("已经认过", 0.4, 0.04, 0.9),
            found("Axis", 0.2, 0.04, 0.9),
            across,
            upward,
        ];
        let (columns, missed) = fill(&lines, &strips, Some(&answer));
        assert!(!missed);
        assert_eq!(columns.len(), 1);
        let line = &columns[0];
        assert_eq!(line.text, "天地玄黄");
        assert_eq!(line.spans.len(), 4);
        assert!((line.spans[1].0 - 0.25).abs() < 1e-9 && (line.spans[1].1 - 0.5).abs() < 1e-9);
    }

    #[test]
    fn says_so_when_columns_stay_unread() {
        let strips = [
            strip(0.8, 0.1, 0.04, 0.8, 10),
            strip(0.2, 0.1, 0.04, 0.8, 10),
        ];
        let ask = |found: &[Found]| {
            let (columns, missed) = fill(&[], &strips, Some(found));
            (columns.len(), missed)
        };
        // 系统认不了、识别出错。
        assert_eq!(fill(&[], &strips, None), (Vec::new(), true));
        // 认出一列、另一列没有。
        let one = found("天地玄黄", 0.8, 0.04, 0.9);
        assert_eq!(ask(std::slice::from_ref(&one)), (1, true));
        // 剩下的细得多，是花纹。
        let texture = [strips[0], strip(0.2, 0.1, 0.012, 0.8, 10)];
        assert!(!fill(&[], &texture, Some(std::slice::from_ref(&one))).1);
        assert_eq!(
            ask(&[one.clone(), found("宇宙洪荒", 0.2, 0.04, 0.9)]),
            (2, false)
        );
        // 太拿不准的不收，算漏。
        assert_eq!(ask(&[one, found("乱码乱码", 0.2, 0.04, 0.35)]), (1, true));
        // 文档识别什么竖排都没看到：多半是花纹。
        assert_eq!(ask(&[]), (0, false));
    }

    #[test]
    fn rows_nobody_read_are_counted() {
        let rows = [
            strip(0.1, 0.8, 0.8, 0.04, 12),
            strip(0.1, 0.6, 0.8, 0.04, 11),
        ];
        let lines = [horizontal(0.1, 0.78, 0.8, 0.08)];
        assert_eq!(unread(SIZE, &lines, &rows), 11);
        assert_eq!(unread(SIZE, &[], &[strip(0.4, 0.1, 0.04, 0.8, 12)]), 0);
    }
}
