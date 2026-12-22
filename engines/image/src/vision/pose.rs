//! 颠倒、横躺、斜拍、镜像的图：先照原样认一遍，按文字的方向和拿得准的字有多少，决定要不要把图转正、
//! 翻过来再认；框一律换算回原图。几何和取舍不依赖 Vision。

use std::borrow::Cow;

use super::documents::{Column, Columns, Eyes, spot, upright};
use super::{Gray, Line, Options, Page, Quad, around, order::Layout, tiles};
use crate::Error;
use engine_core::Cancel;
use engine_core::find::wide;

/// 文字方向偏离水平不到这么多度，排先后时当作没歪。
const LEVEL: f64 = 3.0;
/// 偏离 0、90、180、270 超过这么多度，就转正再认一遍。实测到 10 度认得和正着一样，20 度起有的照片开始漏字。
const TILTED: f64 = 10.0;
/// 找主方向时，差这么多度以内的行算同一个方向。
const SAME_WAY: f64 = 20.0;
/// 整张认出的字母、数字、汉字不到这么多，就等补漏完了再判断方向和镜像。
pub(super) const ENOUGH: usize = 8;
/// 拿得准的字不到这个比例，翻过来再认一遍。
const DOUBTFUL: f64 = 0.5;
/// 翻过来拿得准的字至少是原来的几倍、再多几个字，才算镜像。正常的模糊照片翻过来只剩一两成。
const MIRROR_TIMES: usize = 2;
const MIRROR_MORE: usize = 8;
/// 连拿不准的一起按置信度加权算，也要多出这么多：中英对照的页原来各行都是中间一档，光看拿得准的会误判。
const MIRROR_SCORE: f64 = 1.25;
/// 翻整张以前先翻中间几行试试，至少这么多行、这么多字。
const PROBE_LINES: usize = 4;
const PROBE_LETTERS: usize = 60;
/// 只转直角时认得差不多就用转正的：字框、切块合并在正着的图上才准。
const QUARTER_KEEP: f64 = 0.9;
/// 行的方向偏离水平超过这么多度的字达到这个比例，就是拍出来的歪纸面，栏缝也可以是斜的。
const UNEVEN: f64 = 0.5;
const UNEVEN_SHARE: f64 = 0.2;
/// 栏缝最多比行多斜几度，总共最多斜几度。
const GUTTER_MORE: f64 = 3.0;
const GUTTER_MOST: f64 = 15.0;

/// 绕中心把图转正。`angle` 是文字的方向（度，逆时针为正）。
#[derive(Clone, Copy, Debug)]
struct Turn {
    from: (f64, f64),
    to: (f64, f64),
    sin: f64,
    cos: f64,
}

impl Turn {
    fn new(width: f64, height: f64, angle: f64) -> Self {
        let (sin, cos) = if angle % 90.0 == 0.0 {
            // 直角要一个像素不差。
            [(0.0, 1.0), (1.0, 0.0), (0.0, -1.0), (-1.0, 0.0)]
                [(angle / 90.0).rem_euclid(4.0) as usize]
        } else {
            angle.to_radians().sin_cos()
        };
        let size = |a: f64, b: f64| (a * cos.abs() + b * sin.abs()).ceil().max(1.0);
        Self {
            from: (width, height),
            to: (size(width, height), size(height, width)),
            sin,
            cos,
        }
    }

    /// 原图上的点（归一化，左下原点）到转正后的图上。
    fn apply(&self, (x, y): (f64, f64)) -> (f64, f64) {
        let (x, y) = ((x - 0.5) * self.from.0, (y - 0.5) * self.from.1);
        (
            (x * self.cos + y * self.sin) / self.to.0 + 0.5,
            (y * self.cos - x * self.sin) / self.to.1 + 0.5,
        )
    }

    fn undo(&self, (x, y): (f64, f64)) -> (f64, f64) {
        let (x, y) = ((x - 0.5) * self.to.0, (y - 0.5) * self.to.1);
        (
            (x * self.cos - y * self.sin) / self.from.0 + 0.5,
            (y * self.cos + x * self.sin) / self.from.1 + 0.5,
        )
    }

    /// 双线性取样，图外的地方垫整张的平均灰度。
    fn image(&self, gray: &Gray<'_>, cancel: &Cancel) -> Result<Vec<u8>, Error> {
        let (w, h) = (gray.width as i64, gray.height as i64);
        let (tw, th) = (self.to.0 as usize, self.to.1 as usize);
        let rows = || (0..h as usize).map(|y| &gray.pixels[y * gray.stride..][..w as usize]);
        let sum: u64 = rows().flatten().map(|&p| u64::from(p)).sum();
        let ground = (sum / (w * h) as u64) as u8;
        let mut out = vec![ground; tw * th];
        // 首行在上：图上的 y 向下，和归一化坐标相反。源坐标按 1/256 像素取整。
        let (cx, cy) = (self.from.0 / 2.0 - 0.5, self.from.1 / 2.0 - 0.5);
        let at = |x: i64, y: i64| i64::from(gray.pixels[y as usize * gray.stride + x as usize]);
        for (row, line) in out.chunks_exact_mut(tw).enumerate() {
            if row % 256 == 0 {
                cancel.check()?;
            }
            let y = row as f64 + 0.5 - self.to.1 / 2.0;
            for (column, pixel) in line.iter_mut().enumerate() {
                let x = column as f64 + 0.5 - self.to.0 / 2.0;
                let sx = ((x * self.cos + y * self.sin + cx) * 256.0).round() as i64;
                let sy = ((y * self.cos - x * self.sin + cy) * 256.0).round() as i64;
                let (x, y, fx, fy) = (sx >> 8, sy >> 8, sx & 255, sy & 255);
                if x < 0 || y < 0 || x >= w || y >= h {
                    continue;
                }
                let (right, below) = ((x + 1).min(w - 1), (y + 1).min(h - 1));
                let top = at(x, y) * (256 - fx) + at(right, y) * fx;
                let bottom = at(x, below) * (256 - fx) + at(right, below) * fx;
                *pixel = ((top * (256 - fy) + bottom * fy + (1 << 15)) >> 16) as u8;
            }
        }
        Ok(out)
    }
}

/// 图怎么摆正：先左右翻（`mirrored`），再转（`angle` 是文字的方向，度）。
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Pose {
    mirrored: bool,
    angle: f64,
    turn: Option<Turn>,
}

impl Pose {
    /// 摆好的图里字还偏着 `by` 度，再转过来。
    pub(super) fn turned(self, by: f64) -> Self {
        Self {
            mirrored: self.mirrored,
            angle: wrap(self.angle + by),
            turn: None,
        }
    }

    /// 摆好的图是镜像的：先翻再转，转的方向就反过来。
    pub(super) fn flipped(self) -> Self {
        Self {
            mirrored: !self.mirrored,
            angle: wrap(-self.angle),
            turn: None,
        }
    }

    /// 摆好的图上的四角换回原图。
    fn undo(&self, quad: Quad) -> Quad {
        quad.map(|p| {
            let (x, y) = self.turn.map_or(p, |turn| turn.undo(p));
            (if self.mirrored { 1.0 - x } else { x }, y)
        })
    }
}

/// 收到 -180（不含）到 180 度之间。
pub(super) fn wrap(angle: f64) -> f64 {
    let angle = (angle + 180.0).rem_euclid(360.0) - 180.0;
    if angle == -180.0 { 180.0 } else { angle }
}

/// 照 `pose` 摆好的图，还没认；`pose` 的变换也填上。
pub(super) fn view<'a>(
    gray: &Gray<'a>,
    pose: &mut Pose,
    cancel: &Cancel,
) -> Result<Pass<'a>, Error> {
    let mut pass = Pass {
        width: gray.width,
        height: gray.height,
        stride: gray.stride,
        pixels: Cow::Borrowed(gray.pixels),
        lines: Vec::new(),
        full: false,
    };
    if pose.mirrored {
        pass.pixels = Cow::Owned(pass.mirrored());
        pass.stride = pass.width as usize;
    }
    pose.turn = None;
    if pose.angle != 0.0 {
        let by = Turn::new(f64::from(gray.width), f64::from(gray.height), pose.angle);
        pass.pixels = Cow::Owned(by.image(&pass.gray(), cancel)?);
        (pass.width, pass.height) = (by.to.0 as u32, by.to.1 as u32);
        pass.stride = pass.width as usize;
        pose.turn = Some(by);
    }
    Ok(pass)
}

/// 整张认一遍，再补漏。
pub(super) fn read_whole(pass: &mut Pass<'_>, steps: &mut impl Steps) -> Result<(), Error> {
    let lines = steps.whole(&pass.gray())?;
    pass.lines = steps.fill(&pass.gray(), lines)?;
    pass.full = true;
    Ok(())
}

/// 一遍识别：看的是哪张图，认出了什么。
pub(super) struct Pass<'a> {
    width: u32,
    height: u32,
    stride: usize,
    pixels: Cow<'a, [u8]>,
    pub(super) lines: Vec<Line>,
    /// 补漏做过了。
    full: bool,
}

impl Pass<'_> {
    pub(super) fn size(&self) -> (f64, f64) {
        (f64::from(self.width), f64::from(self.height))
    }

    pub(super) fn gray(&self) -> Gray<'_> {
        Gray {
            width: self.width,
            height: self.height,
            stride: self.stride,
            pixels: &self.pixels,
        }
    }

    fn mirrored(&self) -> Vec<u8> {
        self.pixels
            .chunks(self.stride)
            .take(self.height as usize)
            .flat_map(|row| row[..self.width as usize].iter().rev().copied())
            .collect()
    }
}

/// 识别的两步，由 `tiles` 做；找字和认竖排由 `documents` 做。
pub(super) trait Steps: Eyes {
    fn whole(&mut self, gray: &Gray<'_>) -> Result<Option<Vec<Line>>, Error>;
    fn fill(&mut self, gray: &Gray<'_>, lines: Option<Vec<Line>>) -> Result<Vec<Line>, Error>;
    /// 不管长宽比，直接认一遍。
    fn glance(&mut self, gray: &Gray<'_>) -> Result<Vec<Line>, Error>;
    /// 还有没有像字、却没认出来的地方。
    fn unread(&mut self, gray: &Gray<'_>, lines: &[Line]) -> Result<bool, Error>;
}

struct Vision<'a, R, T, E> {
    options: &'a Options,
    cancel: &'a Cancel,
    recognize: R,
    recognize_tile: T,
    eyes: E,
}

impl<R, T, E: Eyes> Eyes for Vision<'_, R, T, E> {
    fn strips(&mut self, gray: &Gray<'_>, down: bool) -> Result<Vec<spot::Strip>, Error> {
        self.eyes.strips(gray, down)
    }

    fn documents(&mut self, gray: &Gray<'_>) -> Option<Result<Vec<spot::Found>, Error>> {
        self.eyes.documents(gray)
    }
}

impl<R, T, E> Steps for Vision<'_, R, T, E>
where
    E: Eyes,
    R: FnMut(&Gray<'_>, &Options) -> Result<Vec<Line>, Error>,
    T: FnMut(&Gray<'_>, &Options) -> Result<Vec<Line>, Error>,
{
    fn whole(&mut self, gray: &Gray<'_>) -> Result<Option<Vec<Line>>, Error> {
        tiles::whole(gray, self.options, self.cancel, &mut self.recognize)
    }

    fn fill(&mut self, gray: &Gray<'_>, lines: Option<Vec<Line>>) -> Result<Vec<Line>, Error> {
        tiles::fill(
            gray,
            lines,
            self.options,
            self.cancel,
            &mut self.recognize_tile,
        )
    }

    fn glance(&mut self, gray: &Gray<'_>) -> Result<Vec<Line>, Error> {
        self.cancel.check()?;
        (self.recognize)(gray, self.options)
    }

    fn unread(&mut self, gray: &Gray<'_>, lines: &[Line]) -> Result<bool, Error> {
        Ok(!tiles::missing(gray, lines, self.cancel)?.is_empty())
    }
}

/// 只整张认一遍。
fn whole<'a>(
    pixels: Cow<'a, [u8]>,
    (width, height, stride): (u32, u32, usize),
    steps: &mut impl Steps,
) -> Result<Pass<'a>, Error> {
    let mut pass = Pass {
        width,
        height,
        stride,
        pixels,
        lines: Vec::new(),
        full: false,
    };
    pass.lines = steps.whole(&pass.gray())?.unwrap_or_default();
    Ok(pass)
}

/// 认一张图：整张认一遍，字太少就接着补漏。
fn pass<'a>(
    pixels: Cow<'a, [u8]>,
    (width, height, stride): (u32, u32, usize),
    steps: &mut impl Steps,
) -> Result<Pass<'a>, Error> {
    let mut pass = Pass {
        width,
        height,
        stride,
        pixels,
        lines: Vec::new(),
        full: false,
    };
    match steps.whole(&pass.gray())? {
        Some(lines) if letters(&lines) >= ENOUGH => pass.lines = lines,
        few => {
            pass.lines = steps.fill(&pass.gray(), few)?;
            pass.full = true;
        }
    }
    Ok(pass)
}

fn finish(pass: &mut Pass<'_>, steps: &mut impl Steps) -> Result<(), Error> {
    if !pass.full {
        let lines = std::mem::take(&mut pass.lines);
        pass.lines = steps.fill(&pass.gray(), Some(lines))?;
        pass.full = true;
    }
    Ok(())
}

pub(super) fn read<'a>(
    gray: &Gray<'a>,
    options: &Options,
    cancel: &Cancel,
    recognize: impl FnMut(&Gray<'_>, &Options) -> Result<Vec<Line>, Error>,
    recognize_tile: impl FnMut(&Gray<'_>, &Options) -> Result<Vec<Line>, Error>,
    eyes: impl Eyes,
) -> Result<Page, Error> {
    tiles::check(gray)?;
    let mut steps = Vision {
        options,
        cancel,
        recognize,
        recognize_tile,
        eyes,
    };
    let mut best: Pass<'a> = pass(
        Cow::Borrowed(gray.pixels),
        (gray.width, gray.height, gray.stride),
        &mut steps,
    )?;
    let mut pose = Pose::default();
    // 多数字是竖排。
    let mut vertical = false;
    if options.straighten {
        let few = letters(&best.lines) < ENOUGH;
        let suspect = if few {
            steps.unread(&best.gray(), &best.lines)?
        } else {
            doubtful(&best.lines) && better_flipped(&best, &mut steps)?
        };
        if suspect {
            let size = (best.width, best.height, best.width as usize);
            let pixels = Cow::Owned(best.mirrored());
            let flipped = if few {
                // 工整的镜像英文会一个字都不给。没有字的照片也走到这里，只多认一遍整张。
                whole(pixels, size, &mut steps)?
            } else {
                let mut flipped = pass(pixels, size, &mut steps)?;
                level(&mut best, &mut flipped, &mut steps)?;
                flipped
            };
            if trusted(&flipped.lines) >= trusted(&best.lines) * MIRROR_TIMES + MIRROR_MORE
                && score(&flipped.lines) >= score(&best.lines) * MIRROR_SCORE
            {
                best = flipped;
                pose.mirrored = true;
            }
        }
        let (w, h) = (f64::from(best.width), f64::from(best.height));
        let mut angle = direction(&best.lines, w, h);
        if options.vertical && upright::reads_down(&best, angle, &mut steps)? {
            vertical = true;
            angle = wrap(angle + 90.0);
        }
        let quarter = (angle / 90.0).round() * 90.0;
        let tilted = (angle - quarter).abs() > TILTED;
        let angle = if tilted { angle } else { quarter };
        if angle != 0.0 {
            let by = Turn::new(w, h, angle);
            let size = (by.to.0 as u32, by.to.1 as u32, by.to.0 as usize);
            let pixels = by.image(&best.gray(), cancel)?;
            let mut upright = pass(Cow::Owned(pixels), size, &mut steps)?;
            level(&mut best, &mut upright, &mut steps)?;
            let least = if tilted { 1.0 } else { QUARTER_KEEP };
            if score(&upright.lines) >= score(&best.lines) * least {
                best = upright;
                pose.angle = angle;
                pose.turn = Some(by);
            } else {
                vertical = false;
            }
        }
    }
    finish(&mut best, &mut steps)?;
    let mut columns = (Vec::new(), false);
    if options.vertical {
        columns = upright::settle(
            gray,
            &mut best,
            &mut pose,
            &mut vertical,
            &mut steps,
            cancel,
        )?;
    }
    let (columns, missed) = columns;
    let (w, h) = best.size();
    let mut lines = best.lines;
    for line in &mut lines {
        line.place = line.bounds;
    }
    let layout = layout(&lines, w, h);
    let mut turned = pose.angle;
    let mut rest = direction(&lines, w, h);
    if vertical && rest.abs() > TILTED {
        // 竖排页上剩下的几行横排（页眉、页码）说了不算。
        rest = 0.0;
    }
    let mut level = None;
    if rest.abs() > LEVEL {
        // 没有转过图：只把框转正了排先后。
        let by = Turn::new(w, h, rest);
        level = Some(by);
        for line in &mut lines {
            if let Some(quad) = line.quad {
                line.place = around(quad.map(|p| by.apply(p)));
            }
        }
        turned += rest;
    }
    let sideways = rest.abs() > 45.0;
    for line in &mut lines {
        if !pose.mirrored && pose.turn.is_none() && !sideways {
            line.quad = None;
            continue;
        }
        if sideways {
            // 字框是按从左到右量的，横躺、颠倒的行用不了。
            line.spans.clear();
        }
        let Some(quad) = &mut line.quad else { continue };
        *quad = pose.undo(*quad);
        line.bounds = around(*quad);
    }
    let columns = columns
        .into_iter()
        .filter_map(|mut line| {
            let quad = line.quad?;
            let upright = level.map_or(quad, |by| quad.map(|p| by.apply(p)));
            let quad = pose.undo(quad);
            line.quad = Some(quad);
            line.bounds = around(quad);
            line.place = around(upright);
            Some(Column::new(line, upright))
        })
        .collect();
    Ok(Page {
        lines,
        turned: wrap(turned),
        mirrored: pose.mirrored,
        layout,
        columns: Columns {
            columns,
            missed,
            size: level.map_or((w, h), |by| by.to),
        },
    })
}

/// 只把中间几行翻过来认，不比原来差才值得翻整张：正常的页拿不准的行多，不必每页都多认一遍。
/// 字不是横着的、行太少的不试，直接翻整张。
fn better_flipped(pass: &Pass<'_>, steps: &mut impl Steps) -> Result<bool, Error> {
    let (w, h) = (f64::from(pass.width), f64::from(pass.height));
    let main = direction(&pass.lines, w, h).abs();
    let mut lines: Vec<_> = pass.lines.iter().filter(|line| count(line) > 0).collect();
    lines.sort_by(|a, b| b.bounds.y.total_cmp(&a.bounds.y));
    let (mut from, mut to) = (lines.len() / 2, lines.len() / 2);
    while to - from < PROBE_LINES
        || lines[from..to].iter().map(|l| count(l)).sum::<usize>() < PROBE_LETTERS
    {
        if from == 0 && to == lines.len() {
            return Ok(true);
        }
        from = from.saturating_sub(1);
        to = (to + 1).min(lines.len());
    }
    let picked = &lines[from..to];
    let height = picked.iter().map(|l| l.bounds.height).sum::<f64>() / picked.len() as f64;
    let low = picked.iter().map(|l| l.bounds.y).fold(1.0, f64::min) - height / 2.0;
    let high = picked
        .iter()
        .map(|l| l.bounds.y + l.bounds.height)
        .fold(0.0, f64::max)
        + height / 2.0;
    if main.min(180.0 - main) > TILTED || high - low > 0.5 {
        return Ok(true);
    }
    let top = ((1.0 - high) * h).max(0.0) as usize;
    let bottom = (((1.0 - low) * h).ceil() as usize).min(pass.height as usize);
    let width = pass.width as usize;
    let pixels: Vec<u8> = pass
        .pixels
        .chunks(pass.stride)
        .take(bottom)
        .skip(top)
        .flat_map(|row| row[..width].iter().rev().copied())
        .collect();
    let flipped = steps.glance(&Gray {
        width: pass.width,
        height: (bottom - top) as u32,
        stride: width,
        pixels: &pixels,
    })?;
    let inside = |line: &&&Line| {
        let middle = line.bounds.y + line.bounds.height / 2.0;
        low <= middle && middle <= high
    };
    let before: f64 = lines.iter().filter(inside).map(|line| weight(line)).sum();
    Ok(score(&flipped) >= before)
}

/// 两遍要么都只整张认过，要么都补过漏，才好比。
fn level(a: &mut Pass<'_>, b: &mut Pass<'_>, steps: &mut impl Steps) -> Result<(), Error> {
    if a.full != b.full {
        finish(a, steps)?;
        finish(b, steps)?;
    }
    Ok(())
}

fn count(line: &Line) -> usize {
    line.text.chars().filter(|c| c.is_alphanumeric()).count()
}

pub(super) fn letters(lines: &[Line]) -> usize {
    lines.iter().map(count).sum()
}

/// 拿得准的字：最高一档，或中文的中间一档。镜像的英文常给中间一档，中文几乎都是最低一档。
fn trusted(lines: &[Line]) -> usize {
    let sure = |line: &Line| {
        let chinese = line.text.chars().filter(|&c| wide(c)).count() * 2 > count(line);
        line.confidence > if chinese { 0.4 } else { 0.9 }
    };
    lines.iter().filter(|line| sure(line)).map(count).sum()
}

pub(super) fn doubtful(lines: &[Line]) -> bool {
    let all = letters(lines);
    all >= ENOUGH && (trusted(lines) as f64) < DOUBTFUL * all as f64
}

pub(super) fn score(lines: &[Line]) -> f64 {
    lines.iter().map(weight).sum()
}

fn weight(line: &Line) -> f64 {
    count(line) as f64 * f64::from(line.confidence)
}

/// 一行文字的方向（度，逆时针为正，-180–180），按像素的宽高算。
pub(super) fn angle(line: &Line, w: f64, h: f64) -> f64 {
    line.quad.map_or(0.0, |[a, b, ..]| {
        ((b.1 - a.1) * h).atan2((b.0 - a.0) * w).to_degrees()
    })
}

/// 占字数最多的方向：先找最多字朝着的一簇，再取这一簇按字数的中位数。
pub(super) fn direction(lines: &[Line], w: f64, h: f64) -> f64 {
    let angles: Vec<_> = lines
        .iter()
        .map(|line| (angle(line, w, h), count(line)))
        .filter(|&(_, n)| n > 0)
        .collect();
    let apart = |a: f64, b: f64| (a - b + 180.0).rem_euclid(360.0) - 180.0;
    let near = |center: f64| {
        angles
            .iter()
            .map(move |&(a, n)| (apart(a, center), n))
            .filter(|(d, _)| d.abs() <= SAME_WAY)
    };
    let Some(center) = angles
        .iter()
        .map(|&(a, _)| a)
        .max_by_key(|&a| (near(a).map(|(_, n)| n).sum::<usize>(), -a.abs() as i64))
    else {
        return 0.0;
    };
    let mut cluster: Vec<_> = near(center).collect();
    cluster.sort_by(|a, b| a.0.total_cmp(&b.0));
    let half = cluster.iter().map(|&(_, n)| n).sum::<usize>().div_ceil(2);
    let mut seen = 0;
    for (d, n) in cluster {
        seen += n;
        if seen >= half {
            return apart(center + d, 0.0);
        }
    }
    center
}

/// 行都平就照截图排；行歪着就是拍的纸面，栏缝可以跟着斜。
fn layout(lines: &[Line], w: f64, h: f64) -> Layout {
    let main = direction(lines, w, h);
    let main = if main.abs() > LEVEL { main } else { 0.0 };
    let (tw, th) = Turn::new(w, h, main).to;
    let mut off: Vec<_> = lines
        .iter()
        .map(|line| {
            (
                (angle(line, w, h) - main + 180.0).rem_euclid(360.0) - 180.0,
                count(line),
            )
        })
        .map(|(a, n)| (a.abs(), n))
        .filter(|&(a, _)| a <= SAME_WAY)
        .collect();
    off.sort_by(|a, b| a.0.total_cmp(&b.0));
    let all: usize = off.iter().map(|&(_, n)| n).sum();
    let uneven: usize = off.iter().filter(|a| a.0 > UNEVEN).map(|&(_, n)| n).sum();
    if all == 0 || (uneven as f64) < UNEVEN_SHARE * all as f64 {
        return Layout::Image;
    }
    let mut seen = 0;
    let steep = off
        .iter()
        .find(|&&(_, n)| {
            seen += n;
            seen * 10 >= all * 9
        })
        .map_or(0.0, |a| a.0);
    let most = (steep + GUTTER_MORE).min(GUTTER_MOST);
    Layout::Photo {
        slant: most.to_radians().tan() * th / tw,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vision::Bounds;
    use std::cell::RefCell;

    /// 没要竖排，就一次都不找。
    struct Blind;

    impl Eyes for Blind {
        fn strips(&mut self, _: &Gray<'_>, _: bool) -> Result<Vec<spot::Strip>, Error> {
            panic!("没要竖排")
        }

        fn documents(&mut self, _: &Gray<'_>) -> Option<Result<Vec<spot::Found>, Error>> {
            panic!("没要竖排")
        }
    }

    /// 正着看时的两行：上面一行、下面一行。
    fn upright(confidence: f32) -> Vec<Line> {
        let line = |text: &str, x: f64, y: f64| {
            let (w, h) = (0.4, 0.1);
            let bounds = Bounds {
                x,
                y,
                width: w,
                height: h,
            };
            Line {
                text: text.into(),
                confidence,
                bounds,
                spans: (0..8)
                    .map(|i| (f64::from(i) / 8.0, f64::from(i + 1) / 8.0))
                    .collect(),
                place: bounds,
                quad: Some([(x, y + h), (x + w, y + h), (x + w, y), (x, y)]),
            }
        };
        vec![
            line("下面这行八个大字", 0.1, 0.2),
            line("上面这行八个大字", 0.1, 0.7),
        ]
    }

    /// 左上角有个黑点的白图，按 `change` 改过。
    fn dotted(change: impl Fn(&mut Vec<u8>) -> (u32, u32)) -> (Vec<u8>, u32, u32) {
        let mut pixels = vec![255; 60 * 40];
        pixels[0] = 0;
        let (w, h) = change(&mut pixels);
        (pixels, w, h)
    }

    /// 假的识别：黑点在左上角就是正着，认得准；在别的角就按 `wrong` 交回。
    fn run(
        (pixels, width, height): &(Vec<u8>, u32, u32),
        straighten: bool,
        wrong: impl Fn(&Gray<'_>) -> Vec<Line>,
    ) -> (Page, usize) {
        let calls = RefCell::new(0);
        let page = read(
            &Gray {
                width: *width,
                height: *height,
                stride: *width as usize,
                pixels,
            },
            &Options {
                straighten,
                ..Options::default()
            },
            &Cancel::new(),
            |gray, _| {
                *calls.borrow_mut() += 1;
                Ok(if gray.pixels[0] == 0 {
                    upright(1.0)
                } else {
                    wrong(gray)
                })
            },
            |_, _| panic!("小图不切块"),
            Blind,
        )
        .unwrap();
        (page, calls.into_inner())
    }

    fn close(a: Bounds, b: Bounds) {
        for (a, b) in [
            (a.x, b.x),
            (a.y, b.y),
            (a.width, b.width),
            (a.height, b.height),
        ] {
            assert!((a - b).abs() < 1e-9, "{a} {b}");
        }
    }

    /// 正着的行转到原图上的样子。
    fn turned(angle: f64, w: f64, h: f64) -> Vec<Line> {
        let mut lines = upright(1.0);
        let turn = Turn::new(w, h, angle);
        for line in &mut lines {
            line.quad = line.quad.map(|q| q.map(|p| turn.undo(p)));
            line.bounds = around(line.quad.unwrap());
        }
        lines
    }

    #[test]
    fn a_level_page_is_read_once_and_left_alone() {
        let (page, calls) = run(&dotted(|_| (60, 40)), true, |_| panic!("正着"));
        assert_eq!(calls, 1);
        let mut expected = upright(1.0);
        for line in &mut expected {
            line.quad = None;
        }
        assert_eq!(page.lines, expected);
        assert_eq!((page.turned, page.mirrored), (0.0, false));
        assert_eq!(page.layout, Layout::Image);
    }

    #[test]
    fn upside_down_and_sideways_pages_are_read_upright() {
        for (angle, width, height, dot) in [
            (180.0, 60, 40, 60 * 40 - 1),
            (90.0, 40, 60, 40 * 59),
            (-90.0, 40, 60, 39),
        ] {
            let image = dotted(|pixels| {
                pixels.fill(255);
                pixels[dot] = 0;
                (width, height)
            });
            let lines = || turned(angle, f64::from(width), f64::from(height));
            let (page, calls) = run(&image, true, |_| lines());
            assert_eq!((calls, page.turned, page.mirrored), (2, angle, false));
            for (line, (original, level)) in page.lines.iter().zip(lines().iter().zip(upright(1.0)))
            {
                close(line.bounds, original.bounds);
                close(line.place, level.bounds);
                // 前四个字的框是整行靠文字开头的那一半。
                let half = line.part(0..line.text.char_indices().nth(4).unwrap().0);
                let quad = original.quad.unwrap();
                close(half, around(super::super::part(quad, 0.0, 0.5)));
            }
            // 不转正再认的路线：只认一遍，先后照样按转正的排，字框不作数。
            let (page, calls) = run(&image, false, |_| lines());
            assert_eq!((calls, page.turned), (1, angle));
            for (line, level) in page.lines.iter().zip(upright(1.0)) {
                close(line.place, level.bounds);
                assert!(line.spans.is_empty());
            }
        }
    }

    #[test]
    fn mirrored_pages_are_flipped_and_blurry_ones_are_not() {
        let mirrored = dotted(|pixels| {
            pixels.swap(0, 59);
            (60, 40)
        });
        let (page, calls) = run(&mirrored, true, |_| upright(0.3));
        assert_eq!((calls, page.mirrored, page.turned), (2, true, 0.0));
        for (line, level) in page.lines.iter().zip(upright(1.0)) {
            assert_eq!(line.confidence, 1.0);
            close(
                line.bounds,
                Bounds {
                    x: 1.0 - level.bounds.x - level.bounds.width,
                    ..level.bounds
                },
            );
            // 第一个字在镜像图的右端。
            let first = line.part(0..3);
            assert!((first.x + first.width - 0.9).abs() < 1e-9);
        }
        let blurry = dotted(|pixels| {
            pixels[0] = 255;
            (60, 40)
        });
        let (page, calls) = run(&blurry, true, |_| upright(0.3));
        assert_eq!((calls, page.mirrored), (2, false));
        assert_eq!(page.lines[0].confidence, 0.3);
    }

    /// 中英对照的页：原来各行都是中间一档，翻过来是带汉字的乱码，不能当成镜像。
    #[test]
    fn a_bilingual_page_is_not_taken_for_a_mirror() {
        let lines = |text: &str, confidence| {
            let mut lines = upright(confidence);
            lines.iter_mut().for_each(|line| line.text = text.into());
            lines
        };
        let image = dotted(|pixels| {
            pixels.swap(0, 1);
            (60, 40)
        });
        let (page, _) = run(&image, true, |gray| {
            if gray.pixels[1] == 0 {
                lines("added the same sum to 也是如此", 0.5)
            } else {
                lines("市业民个业山收县出山收县 of", 0.5)
            }
        });
        assert!(!page.mirrored);
        assert!(page.lines[0].text.starts_with("added"));
    }

    /// 拿不准的行多的正常页：翻中间几行试过就够了，不翻整张。
    #[test]
    fn an_ordinary_page_only_tries_a_few_lines_flipped() {
        let page_lines = |confidence: f32| -> Vec<Line> {
            (0..12)
                .map(|row| {
                    let mut line = upright(confidence).remove(0);
                    line.text = "several small boats carry fresh bread".into();
                    line.bounds.y = 0.05 + 0.075 * f64::from(row);
                    line.bounds.height = 0.05;
                    line
                })
                .collect()
        };
        for (after, passes) in [(0.3, 2), (1.0, 3)] {
            let heights = RefCell::new(Vec::new());
            let pixels = vec![255; 100 * 200];
            let gray = Gray {
                width: 100,
                height: 200,
                stride: 100,
                pixels: &pixels,
            };
            let page = read(
                &gray,
                &Options::default(),
                &Cancel::new(),
                |gray, _| {
                    let mut heights = heights.borrow_mut();
                    heights.push(gray.height);
                    Ok(page_lines(if heights.len() == 1 { 0.5 } else { after })
                        .into_iter()
                        .take(if gray.height < 200 { 4 } else { 12 })
                        .collect())
                },
                |_, _| panic!("小图不切块"),
                Blind,
            )
            .unwrap();
            let heights = heights.into_inner();
            assert_eq!(heights.len(), passes, "{heights:?}");
            assert!(heights[1] < 100, "{heights:?}");
            assert_eq!(page.mirrored, after == 1.0);
        }
    }

    /// 图上明明有字的纹理，却一个字都没认出来：也翻过来试。
    #[test]
    fn a_page_that_reads_as_nothing_is_flipped_when_it_looks_like_text() {
        let striped = |dot: usize| {
            let mut pixels = vec![255; 400 * 200];
            for y in 60..140 {
                for x in (40..360).step_by(4) {
                    pixels[y * 400 + x..y * 400 + x + 2].fill(0);
                }
            }
            pixels[dot] = 0;
            (pixels, 400, 200)
        };
        let (page, calls) = run(&striped(399), true, |_| Vec::new());
        assert_eq!((calls, page.mirrored, page.lines.len()), (2, true, 2));
        let (page, calls) = run(&striped(1000), true, |_| Vec::new());
        assert_eq!((calls, page.mirrored, page.lines.len()), (2, false, 0));
        let blank = (vec![255; 400 * 200], 400, 200);
        assert_eq!(run(&blank, true, |_| Vec::new()).1, 1);
    }

    #[test]
    fn a_tilted_page_keeps_the_better_reading() {
        // 转正后的图不再有那个黑点，识别按图的大小分辨是哪一遍。
        for (again, kept) in [(1.0, true), (0.3, false)] {
            let image = dotted(|pixels| {
                pixels[0] = 255;
                (60, 40)
            });
            let (page, calls) = run(&image, true, |gray| {
                if gray.width == 60 {
                    let mut lines = turned(-35.0, 60.0, 40.0);
                    lines.iter_mut().for_each(|line| line.confidence = 0.5);
                    lines
                } else {
                    upright(again)
                }
            });
            assert_eq!(calls, 2);
            assert!((page.turned + 35.0).abs() < 1e-6);
            assert_eq!(page.lines[0].confidence == 1.0, kept);
            assert!(page.lines[0].place.y < page.lines[1].place.y);
            for (line, original) in page.lines.iter().zip(turned(-35.0, 60.0, 40.0)) {
                close(line.bounds, original.bounds);
            }
        }
    }

    #[test]
    fn turning_moves_points_there_and_back_and_quarter_turns_keep_every_pixel() {
        for angle in [-141.0, -35.0, 12.5, 90.0, 180.0] {
            let turn = Turn::new(300.0, 200.0, angle);
            let (x, y) = turn.undo(turn.apply((0.2, 0.9)));
            assert!((x - 0.2).abs() < 1e-9 && (y - 0.9).abs() < 1e-9);
        }
        // 3×2，行跨度 4。字朝上（90 度）的图要顺时针转才正。
        let pixels = [1, 2, 3, 99, 4, 5, 6, 99];
        let gray = Gray {
            width: 3,
            height: 2,
            stride: 4,
            pixels: &pixels,
        };
        let image = |angle| {
            Turn::new(3.0, 2.0, angle)
                .image(&gray, &Cancel::new())
                .unwrap()
        };
        assert_eq!(image(90.0), [4, 1, 5, 2, 6, 3]);
        assert_eq!(image(180.0), [6, 5, 4, 3, 2, 1]);
        assert_eq!(image(-90.0), [3, 6, 2, 5, 1, 4]);
    }

    #[test]
    fn the_direction_is_the_one_most_characters_follow() {
        let mut lines = turned(-90.0, 100.0, 100.0);
        lines.extend(turned(-88.0, 100.0, 100.0));
        let mut label = upright(1.0).remove(0);
        label.text = "水印".into();
        lines.push(label);
        let main = direction(&lines, 100.0, 100.0);
        assert!((-90.0..=-88.0).contains(&main.round()), "{main}");
        assert_eq!(direction(&[], 100.0, 100.0), 0.0);
        // 178 度和 -178 度是同一个方向。
        let mut lines = turned(178.0, 100.0, 100.0);
        lines.extend(turned(-178.0, 100.0, 100.0));
        assert!(direction(&lines, 100.0, 100.0).abs() >= 178.0);
    }

    #[test]
    fn uneven_lines_let_the_gutter_lean() {
        let level = upright(1.0);
        assert_eq!(layout(&level, 100.0, 100.0), Layout::Image);
        let tilted = turned(2.0, 100.0, 100.0);
        let Layout::Photo { slant } = layout(&tilted, 100.0, 100.0) else {
            panic!("歪的")
        };
        assert!((slant - 5.0_f64.to_radians().tan()).abs() < 1e-6);
    }
}
