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
        let inner = inner(&self.frame, body);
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
        let inner = inner(&item.frame, body);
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
                let inner = self::inner(&item.frame, body);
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
