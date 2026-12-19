//! 独立核对组内位置。从外往里逐层用矩阵求中心，框尺寸按 PowerPoint 的转角规则计算。
use super::*;
use crate::edit::patch::kid;

type Matrix = [[f64; 3]; 3];
const IDENTITY: Matrix = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];

fn mul(a: Matrix, b: Matrix) -> Matrix {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}

fn translation(x: f64, y: f64) -> Matrix {
    [[1., 0., x], [0., 1., y], [0., 0., 1.]]
}

fn scale(x: f64, y: f64) -> Matrix {
    [[x, 0., 0.], [0., y, 0.], [0., 0., 1.]]
}

#[derive(Clone, Copy)]
struct Group {
    frame: Frame,
    origin: [f64; 2],
    extent: [f64; 2],
}

impl Group {
    fn scales(self) -> [f64; 2] {
        let ratio = |size: i64, inner: f64| if inner > 0. { size as f64 / inner } else { 1. };
        [
            ratio(self.frame.width, self.extent[0]),
            ratio(self.frame.height, self.extent[1]),
        ]
    }
}

/// 读成小数的框，中间不舍入。
#[derive(Clone, Copy)]
struct Exact {
    center: [f64; 2],
    size: [f64; 2],
    rotation: i64,
    flip: [bool; 2],
}

impl Exact {
    fn of(f: Frame) -> Self {
        let size = [f.width as f64, f.height as f64];
        Self {
            center: [f.x as f64 + size[0] / 2., f.y as f64 + size[1] / 2.],
            size,
            rotation: f.rotation,
            flip: [f.flip_h, f.flip_v],
        }
    }

    /// 以中心为原点的框换到页上。
    fn matrix(self) -> Matrix {
        let (sin, cos) = (self.rotation as f64 * std::f64::consts::PI / 10_800_000.).sin_cos();
        let mirror = self.flip.map(|f| if f { -1. } else { 1. });
        [
            translation(self.center[0], self.center[1]),
            [[cos, -sin, 0.], [sin, cos, 0.], [0., 0., 1.]],
            scale(mirror[0], mirror[1]),
        ]
        .into_iter()
        .fold(IDENTITY, mul)
    }
}

#[derive(Debug)]
pub(super) struct Checked {
    frame: Frame,
    // 读取模型每层都把框舍入到整数 EMU，差的那一点往里传时会放大。
    tolerance: u64,
    inverse_tolerance: u64,
}

impl Checked {
    pub(super) fn matches(&self, actual: Frame) -> bool {
        let f = self.frame;
        f.rotation == actual.rotation
            && f.flip_h == actual.flip_h
            && f.flip_v == actual.flip_v
            && [f.x, f.y, f.width, f.height]
                .into_iter()
                .zip([actual.x, actual.y, actual.width, actual.height])
                .all(|(a, b)| a.abs_diff(b) <= self.tolerance)
    }

    pub(super) fn endpoint_tolerance(&self) -> u64 {
        self.tolerance
            .saturating_add(self.inverse_tolerance)
            .saturating_mul(2)
    }

    pub(super) fn matches_request(&self, requested: Frame) -> bool {
        let check = Self {
            frame: self.frame,
            tolerance: self.tolerance.saturating_add(self.inverse_tolerance),
            inverse_tolerance: self.inverse_tolerance,
        };
        check.matches(requested)
    }
}

/// 从最外层往里，每层都先求出组合在页上的框，再拿它换里面那一层。
fn evaluate(groups: &[Group], local: Frame) -> Checked {
    let mut page: Option<Exact> = None;
    let (mut error, mut inverse_error) = (0f64, 0f64);
    for (i, g) in groups.iter().enumerate() {
        let around = page.unwrap_or(Exact::of(g.frame));
        // 外层换过以后的大小，才是这一层的缩放。
        let g = Group {
            frame: Frame {
                width: around.size[0].round() as i64,
                height: around.size[1].round() as i64,
                ..g.frame
            },
            ..*g
        };
        let [sx, sy] = g.scales();
        let child = Exact::of(groups.get(i + 1).map_or(local, |next| next.frame));
        let [ox, oy] = g.origin;
        let [cx, cy] = child.center;
        let m = [
            around.matrix(),
            translation(-around.size[0] / 2., -around.size[1] / 2.),
            scale(sx, sy),
            translation(-ox, -oy),
        ]
        .into_iter()
        .fold(IDENTITY, mul);
        let [x, y, _] = m.map(|row| row[0] * cx + row[1] * cy + row[2]);
        // PowerPoint 遇到横竖不一样的缩放也留着直角，不产生剪切；接近竖过来的横竖对调。
        let upright = (child.rotation + 2_700_000)
            .div_euclid(5_400_000)
            .rem_euclid(2)
            == 0;
        let [w, h] = child.size;
        let size = if upright {
            [w * sx, h * sy]
        } else {
            [w * sy, h * sx]
        };
        let sign = if around.flip[0] == around.flip[1] {
            1
        } else {
            -1
        };
        // 这一层的框差一点，里面的照离中心多远、有多大放大。
        let reach = [cx - ox, cy - oy, w, h]
            .into_iter()
            .zip([g.extent[0], g.extent[1], g.extent[0], g.extent[1]])
            .map(|(v, e)| if e > 0. { (v / e).abs() } else { 0. })
            .fold(1., f64::max);
        error = error * (1. + 2. * reach) + 1.5;
        inverse_error = 1.5 * sx.max(sy);
        page = Some(Exact {
            center: [x, y],
            size,
            rotation: (around.rotation + sign * child.rotation).rem_euclid(21_600_000),
            flip: [0, 1].map(|k| around.flip[k] ^ child.flip[k]),
        });
    }
    let f = page.unwrap_or(Exact::of(local));
    Checked {
        frame: Frame {
            x: (f.center[0] - f.size[0] / 2.).round() as i64,
            y: (f.center[1] - f.size[1] / 2.).round() as i64,
            width: f.size[0].round() as i64,
            height: f.size[1].round() as i64,
            rotation: f.rotation,
            flip_h: f.flip[0],
            flip_v: f.flip[1],
        },
        tolerance: error.ceil() as u64,
        inverse_tolerance: inverse_error.ceil() as u64,
    }
}

pub(super) fn position(
    doc: &roxmltree::Document<'_>,
    id: &ElementId,
    local: Frame,
    changed: Option<(&ElementId, Frame)>,
) -> Result<Checked, Reason> {
    let mut groups = Vec::new();
    for depth in 1..id.0.len() {
        let parent = ElementId(id.0[..depth].to_vec());
        let group = node(doc, &parent)?;
        let t = kid(group, P, "grpSpPr")
            .and_then(|n| kid(n, A, "xfrm"))
            .ok_or_else(missing)?;
        let pair = |name, keys: [&str; 2]| {
            keys.map(|key| {
                kid(t, A, name)
                    .and_then(|n| n.attribute(key))
                    .and_then(|v| v.parse::<f64>().ok())
                    .unwrap_or(0.)
            })
        };
        let frame = changed
            .filter(|(id, _)| *id == &parent)
            .map(|(_, f)| f)
            .unwrap_or_else(|| {
                let [x, y] = pair("off", ["x", "y"]).map(|v| v as i64);
                let [width, height] = pair("ext", ["cx", "cy"]).map(|v| v as i64);
                Frame {
                    x,
                    y,
                    width,
                    height,
                    rotation: t
                        .attribute("rot")
                        .and_then(|v| v.parse::<i64>().ok())
                        .unwrap_or(0)
                        .rem_euclid(21600000),
                    flip_h: matches!(t.attribute("flipH"), Some("1" | "true")),
                    flip_v: matches!(t.attribute("flipV"), Some("1" | "true")),
                }
            });
        groups.push(Group {
            frame,
            origin: pair("chOff", ["x", "y"]),
            extent: pair("chExt", ["cx", "cy"]),
        });
    }
    Ok(evaluate(&groups, local))
}

#[cfg(all(test, feature = "samples"))]
mod tests {
    use super::*;

    #[test]
    fn affine_matches_nested_groups() {
        let angles = [0, 30, 90, 270];
        // 两层、三层，每层独立选择旋转、翻转和非等比缩放。
        let cases: Vec<_> = angles
            .into_iter()
            .flat_map(|angle| (0..4).map(move |flip| (angle, flip)))
            .collect();
        for depth in [2, 3] {
            for &a in &cases {
                for &b in &cases {
                    for &c in if depth == 3 {
                        cases.as_slice()
                    } else {
                        &cases[..1]
                    } {
                        let mut groups = Vec::new();
                        for (i, (angle, flip)) in [a, b, c].into_iter().take(depth).enumerate() {
                            groups.push(Group {
                                frame: Frame {
                                    x: 123457 + i as i64 * 54121,
                                    y: 238943 - i as i64 * 64211,
                                    width: [2000000, 3000000, 1250000][i],
                                    height: [3000000, 1500000, 2700000][i],
                                    rotation: angle * 60000,
                                    flip_h: flip & 1 != 0,
                                    flip_v: flip & 2 != 0,
                                },
                                origin: [1231., -4321.],
                                extent: [1000000., 1000000.],
                            });
                        }
                        for angle in angles {
                            let local = Frame {
                                x: 157123,
                                y: 318542,
                                width: 333333,
                                height: 211111,
                                rotation: angle * 60000,
                                ..Frame::default()
                            };
                            let expected = evaluate(&groups, local);
                            let mut frames = groups.iter().map(|g| g.frame).skip(1).chain([local]);
                            let actual = groups.iter().fold(groups[0].frame, |page, g| {
                                let inner = crate::model::Inner {
                                    origin: g.origin.into(),
                                    extent: g.extent.into(),
                                };
                                crate::model::onto_page(frames.next().unwrap(), page, inner)
                            });
                            assert!(
                                expected.matches(actual),
                                "{depth} {a:?} {b:?} {c:?} {angle}: {expected:?} != {actual:?}"
                            );
                        }
                    }
                }
            }
        }
    }
}
