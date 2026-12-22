//! 竖排占多数的图哪边朝上、是不是镜像：普通识别认不出竖排，方向和镜像它也就定不了，由文档识别定。
//! 文档识别不管图怎么转都认得出竖排，还给出读的方向；镜像的字它也交回，只是拿不准。

use engine_core::Cancel;
use engine_core::find::wide;

use super::spot::{self, Found};
use super::{Stem, glyphs};
use crate::Error;
use crate::vision::pose::{self, Pass, Pose, Steps};
use crate::vision::{Gray, Line, around};

/// 普通识别的行低于这个就是没认出来（中文的最低一档是 0.3）。
const WEAK: f32 = 0.4;
/// 转正以后再认，不比原来差这么多就用。
const KEEP: f64 = 0.9;
/// 平均置信度低于这个，翻过来再认一遍；好这么多倍才算镜像。镜像的竖排 0.3–0.6，翻正以后是原来的 1.6 倍
/// 以上；发糊的正常页也只有 0.5 左右，翻过来只剩一半。
const DOUBTFUL: f64 = 0.65;
const MIRROR_TIMES: f64 = 1.25;
/// 两种识别交回的同一行，有这么多字一样才算同一句话。
const SAME: f64 = 0.3;

/// 普通识别自己认出的多数行是不是竖排。`way` 是这些行的方向。
pub(in crate::vision) fn reads_down(
    pass: &Pass<'_>,
    way: f64,
    steps: &mut impl Steps,
) -> Result<bool, Error> {
    let size = pass.size();
    let apart = |line: &Line| pose::wrap(pose::angle(line, size.0, size.1) - way).abs();
    // 横平的页只有还夹着横躺的行（横躺的竖排页的页眉）才可疑，别的不花这份时间。
    let sideways = (way / 90.0).round() as i64 % 2 != 0;
    if !sideways && !pass.lines.iter().any(|l| (45.0..135.0).contains(&apart(l))) {
        return Ok(false);
    }
    let lines = pass.lines.iter().filter(|line| apart(line) <= 45.0);
    let samples = samples(lines.filter_map(|l| Some((l.quad?, l.text.as_str(), l.confidence))));
    Ok(glyphs::kind(&pass.gray(), &samples, steps)? == glyphs::Kind::Vertical)
}

/// 有汉字的行，最有把握的在前。
fn samples<'t>(
    lines: impl Iterator<Item = (crate::vision::Quad, &'t str, f32)>,
) -> Vec<glyphs::Sample> {
    let mut lines: Vec<_> = lines
        .map(|(quad, text, confidence)| (quad, text.chars().count(), text, confidence))
        .filter(|&(_, n, text, _)| n >= 4 && text.chars().any(wide))
        .map(|(quad, n, _, confidence)| (n as f64 * f64::from(confidence), quad, n))
        .collect();
    lines.sort_by(|a, b| b.0.total_cmp(&a.0));
    lines.into_iter().map(|(_, quad, n)| (quad, n)).collect()
}

/// 在摆正的图上补竖排。`vertical` 进来时是普通识别看没看出是竖排页，出去时是最后的结论；
/// 摆得不对就改 `pose`，重新认横排。交回竖排的行（四角在摆正的图上）和还有没有没认出来的。
pub(in crate::vision) fn settle<'a>(
    gray: &Gray<'a>,
    best: &mut Pass<'a>,
    pose: &mut Pose,
    vertical: &mut bool,
    steps: &mut impl Steps,
    cancel: &Cancel,
) -> Result<(Vec<Line>, bool), Error> {
    // 补漏以后行多了，再看一次。
    let main = pose::direction(&best.lines, best.size().0, best.size().1);
    if !*vertical && reads_down(best, main, steps)? {
        *vertical = true;
        let mut next = pose.turned(main + 90.0);
        let mut pass = pose::view(gray, &mut next, cancel)?;
        pose::read_whole(&mut pass, steps)?;
        *pose = next;
        *best = pass;
    }
    if *vertical {
        drop_weak(best);
    }
    let mut left = left(best, steps)?;
    if left.is_empty() && !lying(best, steps)? {
        return Ok((own_columns(best, *vertical), false));
    }
    let mut found = ask(&best.gray(), steps)?;
    let sure = sure(best);
    if let Some(list) = found.as_ref()
        && let Some((way, weight)) = main_way(list, &sure, best.size())
        && weight > pose::score(&best.lines)
    {
        // 摆法一样样试：先转正，再看是不是镜像。
        let mut now = (weight, mean(list, &sure, best.size(), way));
        let mut better = None;
        let mut down = way == -90.0;
        if !down && !flat(best, list, &sure, way, steps)? {
            let mut next = pose.turned(way + 90.0);
            let pass = pose::view(gray, &mut next, cancel)?;
            if let Some(list) = ask(&pass.gray(), steps)? {
                let weight = weigh(&list, &[], pass.size(), -90.0);
                if weight >= now.0 * KEEP {
                    now = (weight, mean(&list, &[], pass.size(), -90.0));
                    better = Some((next, pass, list));
                    down = true;
                }
            }
        }
        if down && now.1 < DOUBTFUL {
            let mut next = better.as_ref().map_or(*pose, |b| b.0).flipped();
            let pass = pose::view(gray, &mut next, cancel)?;
            if let Some(list) = ask(&pass.gray(), steps)?
                && weigh(&list, &[], pass.size(), -90.0) >= now.0 * MIRROR_TIMES
            {
                better = Some((next, pass, list));
            }
        }
        *vertical = down;
        if let Some((next, mut pass, list)) = better {
            pose::read_whole(&mut pass, steps)?;
            *pose = next;
            *best = pass;
            found = Some(list);
        }
        if down {
            drop_weak(best);
            left = self::left(best, steps)?;
        }
    }
    let (mut columns, missed) = spot::collect(best.size(), &best.lines, &left, found.as_deref());
    columns.extend(own_columns(best, *vertical));
    Ok((columns, missed))
}

fn ask(gray: &Gray<'_>, steps: &mut impl Steps) -> Result<Option<Vec<Found>>, Error> {
    match steps.documents(gray) {
        Some(Ok(found)) => Ok(Some(found)),
        Some(Err(Error::Cancelled)) => Err(Error::Cancelled),
        // 横排已经认好，竖排出错不连累它，当作认不了。
        Some(Err(_)) | None => Ok(None),
    }
}

/// 漏下的列。找字出错也不连累横排，取消照样交回。
fn left(pass: &Pass<'_>, steps: &mut impl Steps) -> Result<Vec<spot::Left>, Error> {
    let strips = quiet(steps.strips(&pass.gray(), true))?;
    Ok(spot::left(pass.size(), &pass.lines, &strips))
}

/// 普通识别没认出什么，图上却有更多成行的字：可能是横躺的竖排页。
fn lying(pass: &Pass<'_>, steps: &mut impl Steps) -> Result<bool, Error> {
    let read = pose::letters(&pass.lines);
    if read >= pose::ENOUGH && !pose::doubtful(&pass.lines) {
        return Ok(false);
    }
    let strips = quiet(steps.strips(&pass.gray(), false))?;
    Ok(spot::unread(pass.size(), &sure(pass), &strips) >= read.max(pose::ENOUGH))
}

/// 拿得准的行。竖着的、镜像的字普通识别偶尔也交回一行乱码，不能算认过了。
fn sure(pass: &Pass<'_>) -> Vec<Line> {
    let sure = |line: &&Line| line.confidence > WEAK;
    pass.lines.iter().filter(sure).cloned().collect()
}

fn quiet<T: Default>(result: Result<T, Error>) -> Result<T, Error> {
    match result {
        Err(Error::Cancelled) => Err(Error::Cancelled),
        other => Ok(other.unwrap_or_default()),
    }
}

/// 文档识别的一行朝哪边读（取整到直角，-180 算 180）。
fn way(one: &Found, (w, h): (f64, f64)) -> f64 {
    let [a, b, ..] = one.corners;
    let angle = ((b.1 - a.1) * h).atan2((b.0 - a.0) * w).to_degrees();
    pose::wrap((angle / 90.0).round() * 90.0)
}

/// 普通识别没认过的、有汉字的、朝 `to` 读的行。
fn unread<'f>(
    found: &'f [Found],
    lines: &'f [Line],
    size: (f64, f64),
    to: f64,
) -> impl Iterator<Item = &'f Found> {
    found.iter().filter(move |one| {
        way(one, size) == to
            && one.text.chars().filter(|&c| wide(c)).count() >= 2
            && !spot::read_already(Stem::new(one.corners).axis, lines)
    })
}

fn count(one: &Found) -> f64 {
    one.text.chars().filter(|c| c.is_alphanumeric()).count() as f64
}

fn weigh(found: &[Found], lines: &[Line], size: (f64, f64), to: f64) -> f64 {
    unread(found, lines, size, to)
        .map(|one| count(one) * f64::from(one.confidence))
        .sum()
}

fn mean(found: &[Found], lines: &[Line], size: (f64, f64), to: f64) -> f64 {
    let all: f64 = unread(found, lines, size, to).map(count).sum();
    weigh(found, lines, size, to) / all.max(1.0)
}

/// 多数字朝哪边读，和按置信度加权的字数。
fn main_way(found: &[Found], lines: &[Line], size: (f64, f64)) -> Option<(f64, f64)> {
    [-90.0, 90.0, 0.0, 180.0]
        .map(|to| (to, weigh(found, lines, size, to)))
        .into_iter()
        .filter(|&(_, weight)| weight > 0.0)
        .max_by(|a, b| a.1.total_cmp(&b.1))
}

/// 文档识别认出的这些行其实是横排，只是普通识别漏了或拿不准。
fn flat(
    pass: &Pass<'_>,
    found: &[Found],
    sure: &[Line],
    to: f64,
    steps: &mut impl Steps,
) -> Result<bool, Error> {
    let size = pass.size();
    let lines = unread(found, sure, size, to);
    let samples = samples(lines.map(|one| (one.corners, one.text.as_str(), one.confidence)));
    Ok(match glyphs::kind(&pass.gray(), &samples, steps)? {
        glyphs::Kind::Horizontal => true,
        glyphs::Kind::Vertical => false,
        glyphs::Kind::Unclear => agree(pass, unread(found, sure, size, to)),
    })
}

/// 发糊的字剪出来认不出，就看两种识别说的像不像：横排的字两边多半一样，竖排的普通识别只会给乱码。
fn agree<'f>(pass: &Pass<'_>, found: impl Iterator<Item = &'f Found>) -> bool {
    let (mut same, mut all) = (0, 0);
    for one in found {
        let axis = Stem::new(one.corners).axis;
        for line in &pass.lines {
            if spot::read_already(axis, std::slice::from_ref(line)) {
                let letters = || line.text.chars().filter(|&c| wide(c));
                all += letters().count();
                same += letters().filter(|&c| one.text.contains(c)).count();
            }
        }
    }
    same as f64 > all as f64 * SAME
}

/// 普通识别交回的一行是从上往下读的。
fn runs_down(line: &Line, (w, h): (f64, f64)) -> bool {
    line.quad.is_some() && (pose::angle(line, w, h) + 90.0).abs() <= 45.0
}

/// 竖排页上普通识别认错的列不要，让给文档识别。
fn drop_weak(pass: &mut Pass<'_>) {
    let size = pass.size();
    pass.lines
        .retain(|line| line.confidence > WEAK || !runs_down(line, size));
}

/// 竖排页上普通识别认对了的列（干净的截图、排版图）从横排里拿出来。
fn own_columns(pass: &mut Pass<'_>, vertical: bool) -> Vec<Line> {
    if !vertical {
        return Vec::new();
    }
    let size = pass.size();
    let (mut columns, rest) = std::mem::take(&mut pass.lines)
        .into_iter()
        .partition::<Vec<_>, _>(|line| runs_down(line, size));
    pass.lines = rest;
    for line in &mut columns {
        // 字框是横着量的，用不了。
        line.spans.clear();
        line.bounds = line.quad.map_or(line.bounds, around);
    }
    columns
}
