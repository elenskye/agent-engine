//! 位置：占位符、网格、百分比换成 EMU；连接线接在元素的哪个点。
use crate::model::{Frame, Layout, Master, Size, SlotKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rect {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}
impl Rect {
    pub fn frame(self, rotation: i64) -> Frame {
        Frame {
            x: self.x,
            y: self.y,
            width: self.w,
            height: self.h,
            rotation: rotation.rem_euclid(21_600_000),
            ..Frame::default()
        }
    }
}

/// 中心不动、宽高对调：转 90 度的元素写的是转之前的框。
pub(crate) fn turn(r: Rect) -> Rect {
    Rect {
        x: r.x + (r.w - r.h) / 2,
        y: r.y + (r.h - r.w) / 2,
        w: r.h,
        h: r.w,
    }
}

/// 页面的百分比。
pub(crate) fn percent(size: Size, [x, y, w, h]: [f64; 4]) -> Rect {
    let of = |total: i64, v: f64| (total as f64 * v / 100.0).round() as i64;
    Rect {
        x: of(size.width, x),
        y: of(size.height, y),
        w: of(size.width, w),
        h: of(size.height, h),
    }
}

/// 正文区：标题以下、页脚以上，又不出母版正文的上下（页脚上面常有一道线）；左右照正文。
pub(crate) fn body_area(size: Size, master: &Master, layout: &Layout) -> Rect {
    let frames = |elements: &[crate::model::Element], kinds: &[SlotKind]| -> Vec<Frame> {
        elements
            .iter()
            .filter(|e| e.slot.as_ref().is_some_and(|s| kinds.contains(&s.kind)))
            .filter_map(|e| Some(e.frame.as_ref()?.value))
            .filter(|f| f.width > 0 && f.height > 0)
            .collect()
    };
    let margin = percent(size, [5.0, 5.0, 90.0, 90.0]);
    let title = frames(&layout.elements, &[SlotKind::Title, SlotKind::CenterTitle]);
    let top = title
        .first()
        .map_or(margin.y, |f| f.y + f.height + size.width * 15 / 1000);
    let bottom = frames(
        &layout.elements,
        &[SlotKind::Footer, SlotKind::Number, SlotKind::Date],
    )
    .iter()
    .map(|f| f.y)
    // 页脚摆在页顶的版式，它们不挡正文。
    .filter(|y| *y > top)
    .min()
    .unwrap_or(margin.y + margin.h);
    let main = frames(&master.elements, &[SlotKind::Body]).first().copied();
    // 没有标题的版式整页都能用。
    let inner = main
        .filter(|_| !title.is_empty())
        .map_or((top, bottom), |m| {
            (top.max(m.y), bottom.min(m.y + m.height))
        });
    let (y, h) = [inner, (top, bottom)]
        .into_iter()
        .map(|(top, bottom)| (top, bottom - top))
        .find(|(_, h)| *h >= size.height / 4)
        .unwrap_or((margin.y, margin.h));
    let mut body = frames(&layout.elements, &[SlotKind::Body, SlotKind::Object]);
    if body.is_empty() {
        body.extend(main);
    }
    let left = body.iter().map(|f| f.x).min();
    let right = body.iter().map(|f| f.x + f.width).max();
    let (x, w) = match left.zip(right) {
        Some((l, r)) if r - l >= size.width / 4 => (l, r - l),
        _ => (margin.x, margin.w),
    };
    Rect { x, y, w, h }
}

/// 格子之间的缝：放得下一个箭头。
fn gap(size: Size) -> i64 {
    (size.width as f64 * 0.025).round() as i64
}

/// 网格里的一格：`[几列, 几行, 第几列, 第几行, 占几列, 占几行]`，已经查过不越界。
pub(crate) fn cell(size: Size, area: Rect, [cols, rows, col, row, wide, tall]: [i64; 6]) -> Rect {
    let gap = gap(size);
    let span = |start: i64, total: i64, n: i64, at: i64, len: i64| {
        let one = (total - gap * (n - 1)) as f64 / n as f64;
        let edge = |k: i64| start + (k as f64 * (one + gap as f64)).round() as i64;
        (edge(at - 1), edge(at - 1 + len) - gap - edge(at - 1))
    };
    let (x, w) = span(area.x, area.w, cols, col, wide);
    let (y, h) = span(area.y, area.h, rows, row, tall);
    Rect { x, y, w, h }
}

/// 元素上能接线的点：编号和坐标（已经跟着元素转过）。编号和坐标照 OOXML 预设形状的 `cxnLst`，
/// 图片、表格同矩形。
pub(crate) fn sites(f: &Frame, geometry: &str) -> [(u32, f64, f64); 4] {
    let (w, h) = (f.width as f64, f.height as f64);
    // 尖头占掉多长：调整值用默认的 50 000。
    let head = (w.min(h) / 2.0).min(w);
    let points = match geometry {
        "ellipse" => [
            (0, w / 2.0, 0.0),
            (2, 0.0, h / 2.0),
            (4, w / 2.0, h),
            (6, w, h / 2.0),
        ],
        // 上下两点在上边、下边的中点，不在肩上（真 PowerPoint 上挪形状量的）。
        "chevron" => [
            (0, (w - head) / 2.0, 0.0),
            (1, head, h / 2.0),
            (2, (w - head) / 2.0, h),
            (3, w, h / 2.0),
        ],
        "rightArrow" => [
            (0, w - head, 0.0),
            (1, 0.0, h / 2.0),
            (2, w - head, h),
            (3, w, h / 2.0),
        ],
        _ => [
            (0, w / 2.0, 0.0),
            (1, 0.0, h / 2.0),
            (2, w / 2.0, h),
            (3, w, h / 2.0),
        ],
    };
    points.map(|(n, x, y)| {
        let (x, y) = point(f, x, y);
        (n, x, y)
    })
}

/// 局部框上的坐标先翻转，再绕中心转。
pub(super) fn point(f: &Frame, x: f64, y: f64) -> (f64, f64) {
    let (w, h) = (f.width as f64, f.height as f64);
    let (sin, cos) = (f.rotation as f64 / 60_000.0).to_radians().sin_cos();
    let dx = (x - w / 2.0) * if f.flip_h { -1.0 } else { 1.0 };
    let dy = (y - h / 2.0) * if f.flip_v { -1.0 } else { 1.0 };
    (
        f.x as f64 + w / 2.0 + dx * cos - dy * sin,
        f.y as f64 + h / 2.0 + dx * sin + dy * cos,
    )
}

pub(super) fn endpoints(f: &Frame) -> [(i64, i64); 2] {
    [(0., 0.), (f.width as f64, f.height as f64)].map(|(x, y)| {
        let (x, y) = point(f, x, y);
        (x.round() as i64, y.round() as i64)
    })
}

/// 自定义几何的连接点用实际的 guide 定义。任何坐标无法求值时，不猜连接点编号。
pub(super) fn custom_sites(
    f: &Frame,
    own: Frame,
    geom: roxmltree::Node<'_, '_>,
) -> Option<Vec<(u32, f64, f64)>> {
    use super::{A, patch::kid};
    use std::collections::BTreeMap;
    let (w, h) = (own.width as f64, own.height as f64);
    if w <= 0. || h <= 0. {
        return None;
    }
    let ss = w.min(h);
    let mut values: BTreeMap<&str, f64> = [
        ("l", 0.),
        ("t", 0.),
        ("r", w),
        ("b", h),
        ("w", w),
        ("h", h),
        ("hc", w / 2.),
        ("vc", h / 2.),
        ("ss", ss),
        ("ls", w.max(h)),
        ("cd2", 10800000.),
        ("cd4", 5400000.),
        ("cd8", 2700000.),
        ("3cd4", 16200000.),
        ("3cd8", 8100000.),
        ("5cd8", 13500000.),
        ("7cd8", 18900000.),
    ]
    .into_iter()
    .collect();
    let value = |s: &str, values: &BTreeMap<&str, f64>| {
        s.parse::<f64>()
            .ok()
            .or_else(|| values.get(s).copied())
            .or_else(|| {
                let (prefix, dim) = [("wd", w), ("hd", h), ("ssd", ss), ("cd", 21600000.)]
                    .into_iter()
                    .find(|(p, _)| s.starts_with(p))?;
                let divisor = s.strip_prefix(prefix)?.parse::<f64>().ok()?;
                (divisor > 0.).then_some(dim / divisor)
            })
    };
    for list in ["avLst", "gdLst"] {
        if let Some(list) = kid(geom, A, list) {
            for gd in list.children().filter(|n| n.has_tag_name((A, "gd"))) {
                let mut formula = gd.attribute("fmla")?.split_whitespace();
                let op = formula.next()?;
                let args = formula
                    .map(|s| value(s, &values))
                    .collect::<Option<Vec<_>>>();
                let Some(args) = args else { continue };
                let radians = |a: f64| (a / 60000.).to_radians();
                let result = match (op, args.as_slice()) {
                    ("val", [a]) => *a,
                    ("+-", [a, b, c]) => a + b - c,
                    ("*/", [a, b, c]) => a * b / c,
                    ("+/", [a, b, c]) => (a + b) / c,
                    ("?:", [a, b, c]) => {
                        if *a > 0. {
                            *b
                        } else {
                            *c
                        }
                    }
                    ("abs", [a]) => a.abs(),
                    ("sqrt", [a]) => a.sqrt(),
                    ("max", [a, b]) => a.max(*b),
                    ("min", [a, b]) => a.min(*b),
                    ("mod", [a, b, c]) => a.hypot(*b).hypot(*c),
                    ("pin", [a, b, c]) => b.max(*a).min(*c),
                    ("sin", [a, b]) => a * radians(*b).sin(),
                    ("cos", [a, b]) => a * radians(*b).cos(),
                    ("tan", [a, b]) => a * radians(*b).tan(),
                    ("at2", [a, b]) => b.atan2(*a).to_degrees() * 60000.,
                    ("cat2", [a, b, c]) => a * c.atan2(*b).cos(),
                    ("sat2", [a, b, c]) => a * c.atan2(*b).sin(),
                    _ => continue,
                };
                if result.is_finite() {
                    values.insert(gd.attribute("name")?, result);
                }
            }
        }
    }
    let list = kid(geom, A, "cxnLst")?;
    let points = list
        .children()
        .filter(|n| n.has_tag_name((A, "cxn")))
        .enumerate()
        .map(|(i, n)| {
            let pos = kid(n, A, "pos")?;
            let x = value(pos.attribute("x")?, &values)? * f.width as f64 / w;
            let y = value(pos.attribute("y")?, &values)? * f.height as f64 / h;
            let (x, y) = point(f, x, y);
            (x.is_finite() && y.is_finite()).then_some((i as u32, x, y))
        })
        .collect::<Option<Vec<_>>>()?;
    (!points.is_empty()).then_some(points)
}

pub(super) type Site = (Option<u32>, f64, f64);

/// 两个元素之间最近的一对点：两头的编号，和线的框。
pub(super) fn join(a: &[Site], b: &[Site]) -> (Option<u32>, Option<u32>, Frame) {
    let mut best = (f64::INFINITY, None, None, Frame::default());
    for &(i, x1, y1) in a {
        for &(j, x2, y2) in b {
            let far = (x2 - x1).hypot(y2 - y1);
            // 差不到一个 EMU 当一样远，取编号在前的：不让浮点误差定先后。
            if far + 1.0 < best.0 {
                let [x1, y1, x2, y2] = [x1, y1, x2, y2].map(|v| v.round() as i64);
                best = (
                    far,
                    i,
                    j,
                    Frame {
                        x: x1.min(x2),
                        y: y1.min(y2),
                        width: (x2 - x1).abs(),
                        height: (y2 - y1).abs(),
                        rotation: 0,
                        flip_h: x2 < x1,
                        flip_v: y2 < y1,
                    },
                );
            }
        }
    }
    (best.1, best.2, best.3)
}
