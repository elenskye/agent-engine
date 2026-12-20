//! 一页上的东西摊平、算出各占哪里。单位是磅。
use super::measure::{self, Flow, Scale};
use crate::model::{AutoFit, Element, Frame, Kind, SpanKind, TextBody};

/// 一页最多看这么多个元素：重叠要两两比。
pub(super) const LIMIT: usize = 2000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Rect {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}
impl Rect {
    fn of(frame: &Frame) -> Self {
        let [x, y, w, h] =
            [frame.x, frame.y, frame.width, frame.height].map(|v| v as f64 / measure::POINT);
        Self {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        }
    }
    pub fn width(&self) -> f64 {
        self.right - self.left
    }
    pub fn height(&self) -> f64 {
        self.bottom - self.top
    }
    pub fn area(&self) -> f64 {
        self.width().max(0.0) * self.height().max(0.0)
    }
    pub fn center(&self) -> (f64, f64) {
        (
            (self.left + self.right) / 2.0,
            (self.top + self.bottom) / 2.0,
        )
    }
    /// 不相交的面积是 0。
    pub fn cut(&self, other: &Self) -> Self {
        Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        }
    }
    pub fn contains(&self, (x, y): (f64, f64)) -> bool {
        (self.left..=self.right).contains(&x) && (self.top..=self.bottom).contains(&y)
    }
    /// 绕一点转过以后的外接矩形。
    fn turned(&self, angle: f64, about: (f64, f64)) -> Self {
        if angle == 0.0 {
            return *self;
        }
        let (x, y) = turn(self.center(), angle, about);
        let (sin, cos) = (angle.sin().abs(), angle.cos().abs());
        let w = (self.width() * cos + self.height() * sin) / 2.0;
        let h = (self.width() * sin + self.height() * cos) / 2.0;
        Self {
            left: x - w,
            top: y - h,
            right: x + w,
            bottom: y + h,
        }
    }
}
/// 文件里写的框，没转的。
pub(super) fn plain(frame: &Frame) -> Rect {
    Rect::of(frame)
}
/// 文件里写的框，转过以后的外接矩形。
pub(super) fn outer(frame: &Frame) -> Rect {
    let r = Rect::of(frame);
    r.turned(angle(frame), r.center())
}
fn angle(frame: &Frame) -> f64 {
    (frame.rotation as f64 / 60_000.0).to_radians()
}
pub(super) fn turn((x, y): (f64, f64), angle: f64, about: (f64, f64)) -> (f64, f64) {
    let (sin, cos) = angle.sin_cos();
    let (dx, dy) = (x - about.0, y - about.1);
    (about.0 + dx * cos - dy * sin, about.1 + dx * sin + dy * cos)
}

pub(super) struct Item<'a> {
    pub element: &'a Element,
    /// 在哪个最外层的元素里（`Page::elements` 的下标）；自己就是最外层的也算。
    pub outermost: usize,
    /// 没转的框；跟着字长高的框、表格是长高以后的。
    pub frame: Rect,
    /// 弧度，顺时针。
    pub angle: f64,
    /// 排出来的字；没有字、排不了（竖排、公式）的是 `None`。
    pub flow: Option<Flow>,
    /// 转过以后，字实际占的地方；没有字的是 `None`。
    pub text: Option<Rect>,
}
impl<'a> Item<'a> {
    /// 形状定义的写字矩形（还没扣内边距），以及是否用了矩形的后备估算。
    pub fn text_frame(&self) -> (Rect, bool) {
        let Kind::Shape { geometry } = &self.element.kind else {
            return (self.frame, false);
        };
        let (w, h) = (self.frame.width(), self.frame.height());
        if w <= 0.0 || h <= 0.0 {
            return (self.frame, false);
        }
        // 非等比缩放的组合仍以原形状的长宽比求形状内的矩形。
        let (gw, gh) = self
            .element
            .own_frame
            .filter(|f| f.width > 0 && f.height > 0)
            .map_or((w, h), |f| (f.width as f64, f.height as f64));
        let short = gw.min(gh);
        let ratio = short / gw;
        // ECMA-376 presetShapeDefinitions.xml 的 text rectangle。
        let adj = |name: &str, default: i64, max: f64| {
            (*self
                .element
                .geometry_adjustments
                .get(name)
                .unwrap_or(&default) as f64
                / 100_000.0)
                .clamp(0.0, max)
        };
        let (left, top, right, bottom) = match geometry.value.as_str() {
            "rect" => (0.0, 0.0, 0.0, 0.0),
            "ellipse" => {
                let d = (1.0 - std::f64::consts::FRAC_1_SQRT_2) / 2.0;
                (d, d, d, d)
            }
            "roundRect" => {
                let d = short * adj("adj", 16667, 0.5) * 0.29289;
                (d / gw, d / gh, d / gw, d / gh)
            }
            "triangle" => {
                let left = adj("adj", 50000, 1.0) / 2.0;
                (left, 0.5, 0.5 - left, 0.0)
            }
            "diamond" => (0.25, 0.25, 0.25, 0.25),
            "rightArrow" | "leftArrow" => {
                let shaft = adj("adj1", 50000, 1.0);
                let head = adj("adj2", 50000, 1.0 / ratio) * ratio;
                let vertical = (1.0 - shaft) / 2.0;
                let inset = head * shaft;
                if geometry.value == "rightArrow" {
                    (0.0, vertical, inset, vertical)
                } else {
                    (inset, vertical, 0.0, vertical)
                }
            }
            "hexagon" => {
                let a = adj("adj", 25000, 0.5 / ratio) * ratio / 0.5;
                let d = if a <= 0.5 {
                    (2.0 + 4.0 * a) / 24.0
                } else {
                    (1.0 + 6.0 * a) / 24.0
                };
                (d, d, d, d)
            }
            "parallelogram" => {
                let a = adj("adj", 25000, 1.0 / ratio) * ratio;
                let d = (1.0 + 5.0 * a) / 12.0;
                (d, d, d, d)
            }
            _ => return (self.frame, true),
        };
        (
            Rect {
                left: self.frame.left + w * left,
                top: self.frame.top + h * top,
                right: self.frame.right - w * right,
                bottom: self.frame.bottom - h * bottom,
            },
            false,
        )
    }

    pub fn outer(&self) -> Rect {
        self.frame.turned(self.angle, self.frame.center())
    }
    /// 占的地方里，和 `other` 一样高的那几行字；不是横排的字就是整块。
    pub fn band(&self, other: &Rect) -> Rect {
        let (Some(text), Some(flow), Some(body)) = (self.text, &self.flow, &self.element.text)
        else {
            return self.text.unwrap_or_else(|| self.outer());
        };
        if self.angle != 0.0 || body.columns.value > 1 {
            return text;
        }
        let mut top = text.top - flow.lead;
        let mut width = 0.0_f64;
        for &(bottom, line) in &flow.lines {
            let bottom = text.top - flow.lead + bottom;
            if bottom > other.top && top < other.bottom {
                width = width.max(line);
            }
            top = bottom;
        }
        let inner = inner(&self.text_frame().0, body);
        let placed = place(width, text.height(), &inner, body);
        Rect {
            left: placed.left,
            right: placed.right,
            ..text
        }
    }
    /// 转得不是横平竖直：外接矩形比实际占的大得多。
    pub fn slanted(&self) -> bool {
        (self.angle.sin() * self.angle.cos()).abs() > 0.02
    }

    fn new(element: &'a Element, frame: &Frame, outermost: usize) -> Self {
        let mut item = Self {
            element,
            outermost,
            frame: Rect::of(frame),
            angle: angle(frame),
            flow: None,
            text: None,
        };
        if let Kind::Table(table) = &element.kind {
            let tall: f64 = super::table::rows(table).iter().map(|r| r.needed).sum();
            item.frame.bottom = item.frame.bottom.max(item.frame.top + tall);
        }
        let Some(body) = element.text.as_ref().filter(|t| has_text(t)) else {
            return item;
        };
        let pivot = item.frame.center();
        let inner = inner(&item.text_frame().0, body);
        item.flow = measure::flow(body, inner.width(), Scale::NONE);
        let text = match &item.flow {
            None => item.frame,
            Some(flow) => {
                let height = flow.height - flow.lead;
                if body.autofit.value == AutoFit::Grow {
                    let more = (height - inner.height()).max(0.0);
                    let (up, down) = match body.anchor.value.as_str() {
                        "b" => (more, 0.0),
                        "ctr" => (more / 2.0, more / 2.0),
                        _ => (0.0, more),
                    };
                    item.frame.top -= up;
                    item.frame.bottom += down;
                }
                let inner = self::inner(&item.text_frame().0, body);
                place(flow.width, height, &inner, body).cut(&Rect {
                    // 不折行的字左右都可以伸出去；上下超出的另报装不下，这里只看框里的。
                    left: f64::NEG_INFINITY,
                    right: f64::INFINITY,
                    ..item.frame
                })
            }
        };
        item.text = Some(text.turned(item.angle, pivot));
        item
    }
}

/// 去掉内边距。
pub(super) fn inner(frame: &Rect, body: &TextBody) -> Rect {
    let [left, top, right, bottom] =
        [0, 1, 2, 3].map(|i| body.insets[i].value as f64 / measure::POINT);
    Rect {
        left: frame.left + left,
        top: frame.top + top,
        right: frame.right - right,
        bottom: frame.bottom - bottom,
    }
}

/// 这么大的一块字按对齐方式放在哪。
fn place(width: f64, height: f64, inner: &Rect, body: &TextBody) -> Rect {
    let slack = inner.width() - width;
    let mut aligns = body
        .paras
        .iter()
        .filter(|p| !p.spans.is_empty())
        .map(|p| p.align.value.as_str());
    let first = aligns.next().unwrap_or("l");
    let same = body.columns.value <= 1 && aligns.all(|a| a == first);
    let (left, right) = match first {
        "l" if same => (0.0, slack),
        "ctr" if same => (slack / 2.0, slack / 2.0),
        "r" if same => (slack, 0.0),
        _ => (0.0, 0.0),
    };
    let top = match body.anchor.value.as_str() {
        "b" => inner.bottom - height,
        "ctr" => (inner.top + inner.bottom - height) / 2.0,
        _ => inner.top,
    };
    Rect {
        left: inner.left + left,
        top,
        right: inner.right - right,
        bottom: top + height,
    }
}

pub(super) fn has_text(body: &TextBody) -> bool {
    body.paras
        .iter()
        .flat_map(|p| &p.spans)
        .any(|s| s.what == SpanKind::Math || !s.text.trim().is_empty())
}

/// 从底到上摊平，藏起来的、没有位置的不要；组合只留里面的元素。超过上限的不看，交回 `true`。
pub(super) fn flatten(elements: &[Element]) -> (Vec<Item<'_>>, bool) {
    let mut out = vec![];
    for (outermost, element) in elements.iter().enumerate() {
        let mut stack = vec![element];
        while let Some(e) = stack.pop() {
            if e.hidden {
                continue;
            }
            if let Kind::Group(children) = &e.kind {
                stack.extend(children.iter().rev());
            } else if let Some(frame) = &e.frame {
                if out.len() >= LIMIT {
                    return (out, true);
                }
                out.push(Item::new(e, &frame.value, outermost));
            }
        }
    }
    (out, false)
}

/// 母版、版式上画着的东西（占位符只是样子，不画），给对比度找底。
pub(super) fn artwork(elements: &[Element]) -> Vec<Item<'_>> {
    flatten(elements)
        .0
        .into_iter()
        .filter(|i| i.element.slot.is_none())
        .collect()
}

#[cfg(all(test, feature = "samples"))]
mod tests {
    use super::*;
    use crate::{Document, Open};

    #[test]
    fn adjustable_preset_text_rectangles() {
        let doc = Document::open(crate::samples::report(), &Open::default()).unwrap();
        let mut element = doc.deck().masters[0].elements[0].clone();
        element.text = None;
        let frame = Frame {
            width: 200 * 12700,
            height: 100 * 12700,
            ..Frame::default()
        };
        // 三角形的宽不变、水平位置变；箭头的两个调整值独立改变水平和竖直边距。
        for (shape, guides, expected) in [
            (
                "roundRect",
                vec![("adj", 50000)],
                [14.6445, 14.6445, 185.3555, 85.3555],
            ),
            (
                "roundRect",
                vec![("adj", 90000)],
                [14.6445, 14.6445, 185.3555, 85.3555],
            ),
            ("roundRect", vec![("adj", -1)], [0.0, 0.0, 200.0, 100.0]),
            ("triangle", vec![("adj", 90000)], [90.0, 50.0, 190.0, 100.0]),
            (
                "triangle",
                vec![("adj", 150000)],
                [100.0, 50.0, 200.0, 100.0],
            ),
            ("triangle", vec![("adj", -1)], [0.0, 50.0, 100.0, 100.0]),
            (
                "rightArrow",
                vec![("adj1", 25000)],
                [0.0, 37.5, 187.5, 62.5],
            ),
            (
                "rightArrow",
                vec![("adj2", 100000)],
                [0.0, 25.0, 150.0, 75.0],
            ),
            (
                "rightArrow",
                vec![("adj1", 120000), ("adj2", 500000)],
                [0.0, 0.0, 0.0, 100.0],
            ),
            (
                "leftArrow",
                vec![("adj1", 25000)],
                [12.5, 37.5, 200.0, 62.5],
            ),
            (
                "leftArrow",
                vec![("adj2", 100000)],
                [50.0, 25.0, 200.0, 75.0],
            ),
            (
                "leftArrow",
                vec![("adj1", -1), ("adj2", -1)],
                [0.0, 50.0, 200.0, 50.0],
            ),
            (
                "hexagon",
                vec![("adj", 50000)],
                [
                    200.0 / 6.0,
                    100.0 / 6.0,
                    200.0 * 5.0 / 6.0,
                    100.0 * 5.0 / 6.0,
                ],
            ),
            (
                "hexagon",
                vec![("adj", 75000)],
                [
                    200.0 * 5.5 / 24.0,
                    100.0 * 5.5 / 24.0,
                    200.0 * 18.5 / 24.0,
                    100.0 * 18.5 / 24.0,
                ],
            ),
            (
                "hexagon",
                vec![("adj", 200000)],
                [
                    200.0 * 7.0 / 24.0,
                    100.0 * 7.0 / 24.0,
                    200.0 * 17.0 / 24.0,
                    100.0 * 17.0 / 24.0,
                ],
            ),
            (
                "parallelogram",
                vec![("adj", 100000)],
                [
                    200.0 * 3.5 / 12.0,
                    100.0 * 3.5 / 12.0,
                    200.0 * 8.5 / 12.0,
                    100.0 * 8.5 / 12.0,
                ],
            ),
            (
                "parallelogram",
                vec![("adj", 300000)],
                [50.0 * 2.0, 50.0, 50.0 * 2.0, 50.0],
            ),
        ] {
            element.kind = Kind::Shape {
                geometry: crate::model::Sourced {
                    value: shape.into(),
                    from: crate::model::Layer::Direct,
                },
            };
            element.geometry_adjustments = guides.iter().map(|(k, v)| ((*k).into(), *v)).collect();
            let (r, fallback) = Item::new(&element, &frame, 0).text_frame();
            assert!(!fallback);
            let actual = [r.left, r.top, r.right, r.bottom];
            for (a, e) in actual.into_iter().zip(expected) {
                assert!(
                    (a - e).abs() < 0.001,
                    "{shape} {guides:?}: {actual:?} != {expected:?}"
                );
            }
        }
    }
}
