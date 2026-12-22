//! 页内的东西：占位符里的字、表格、图片、形状、连接线。读清单里的写法、查、定位置、写成 XML；
//! 不管页从哪来（新建整份、改一页都用它）。
use super::{
    Problems, Seed,
    create::Shown,
    esc,
    picture::{Fitted, fit, svg_ext},
    place::{self, Rect},
    table::{Grid, TableSpec},
    text::{Align, Line, Look, Paint, paragraphs, parse},
};
use crate::{
    model::{self, Deck, Frame, Kind, Layer, Layout, LayoutRef, Master, Rgb, Size, SlotKind},
    template::{Miss, find_slot},
    xml::El,
};
use serde::Deserialize;
use std::{collections::BTreeMap, fmt::Write};

/// 清单里的一个对象：写了 `table`、`picture`、`shape` 哪个就是哪种，都没写是文本框。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Object {
    pub name: Option<String>,
    pub area: Option<String>,
    pub grid: Option<Vec<i64>>,
    #[serde(rename = "box")]
    pub box_: Option<Vec<f64>>,
    pub rotate: Option<f64>,
    pub layer: Option<Stack>,
    pub text: Option<String>,
    pub font_size: Option<f64>,
    pub color: Option<String>,
    pub align: Option<Align>,
    pub fill: Option<String>,
    pub outline: Option<String>,
    pub shape: Option<ShapeKind>,
    pub link: Option<Vec<String>>,
    pub table: Option<TableSpec>,
    pub picture: Option<PictureSpec>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stack {
    Front,
    Back,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShapeKind {
    Rect,
    RoundRect,
    Ellipse,
    Diamond,
    Chevron,
    RightArrow,
    Line,
    Arrow,
}
impl ShapeKind {
    pub(super) fn is_line(self) -> bool {
        matches!(self, Self::Line | Self::Arrow)
    }
    pub(super) fn geometry(self) -> &'static str {
        match self {
            Self::Rect => "rect",
            Self::RoundRect => "roundRect",
            Self::Ellipse => "ellipse",
            Self::Diamond => "diamond",
            Self::Chevron => "chevron",
            Self::RightArrow => "rightArrow",
            Self::Line | Self::Arrow => "straightConnector1",
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PictureSpec {
    pub src: Option<String>,
    pub alt: Option<String>,
    pub fit: Option<Fit>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fit {
    Contain,
    Cover,
}

/// 版式上的一个占位符。
pub(crate) struct LayoutSlot<'a> {
    pub element: &'a model::Element,
    pub kind: SlotKind,
    pub idx: u32,
    /// 版式上 `p:ph` 的属性，页上照抄这几个。
    pub mark: Vec<(&'static str, String)>,
    /// 里面的字是提示，不是内容。
    prompt: bool,
    /// 页上照编号认得到它：编号重复时只有第一个认得到。
    pub reachable: bool,
}

/// 版式上的 `p:ph` 有这几个属性要抄到页上。
pub(crate) const MARKS: [&str; 4] = ["type", "orient", "sz", "idx"];

impl LayoutSlot<'_> {
    /// 页上认它的两样：`idx` 和种类。
    pub fn key(&self) -> (u32, SlotKind) {
        (self.idx, self.kind)
    }
}

/// 一个版式上能用的东西。
pub(crate) struct Canvas<'a> {
    size: Size,
    master: &'a Master,
    layout: &'a Layout,
    pub slots: Vec<LayoutSlot<'a>>,
    /// `bg1` 在这个版式上是主题的哪种颜色。
    colors: BTreeMap<String, String>,
}

impl<'a> Canvas<'a> {
    pub fn new(deck: &'a Deck, at: LayoutRef, master_xml: &El, layout_xml: &El) -> Self {
        let master = &deck.masters[at.master];
        let layout = &master.layouts[at.layout];
        let elements = layout
            .elements
            .iter()
            .filter_map(|e| Some((e, e.slot.as_ref()?)));
        let marks = layout_xml
            .path(&["p:cSld", "p:spTree"])
            .into_iter()
            .flat_map(|tree| &tree.children)
            .filter_map(|e| e.children.iter().find_map(|n| n.path(&["p:nvPr", "p:ph"])));
        let mut slots: Vec<LayoutSlot<'_>> = Vec::new();
        for ((element, slot), mark) in elements.zip(marks) {
            slots.push(LayoutSlot {
                element,
                kind: slot.kind,
                idx: slot.idx,
                mark: MARKS
                    .iter()
                    .filter_map(|key| Some((*key, mark.attr(key)?.to_owned())))
                    .collect(),
                prompt: mark.flag("hasCustomPrompt"),
                reachable: slots.iter().all(|s| s.idx != slot.idx),
            });
        }
        let mut colors = BTreeMap::new();
        for map in [
            master_xml.child("p:clrMap"),
            layout_xml.path(&["p:clrMapOvr", "a:overrideClrMapping"]),
        ]
        .into_iter()
        .flatten()
        {
            for role in ["bg1", "tx1", "bg2", "tx2"] {
                if let Some(v) = map.attr(role) {
                    colors.insert(role.into(), v.into());
                }
            }
        }
        Self {
            size: deck.size,
            master,
            layout,
            slots,
            colors,
        }
    }

    pub fn layout(&self) -> &'a Layout {
        self.layout
    }

    pub fn slot(&self, key: &str) -> Result<usize, (&'static str, String)> {
        let found = find_slot(self.layout, key).map_err(|miss| {
            (
                "no_slot",
                missing(&miss, &format!("占位符「{key}」"), "这个版式"),
            )
        })?;
        let at = self
            .slots
            .iter()
            .position(|s| std::ptr::eq(s.element, found))
            .filter(|&i| self.slots[i].reachable)
            .ok_or_else(|| {
                (
                    "no_slot",
                    format!("占位符「{key}」的编号和别的占位符重复，用不了，请换一个"),
                )
            })?;
        match &self.slots[at].element.frame {
            Some(f) if f.value.width > 0 && f.value.height > 0 => Ok(at),
            _ => Err((
                "bad_args",
                format!("占位符「{key}」在版式里没有位置，请改用 grid 或 box"),
            )),
        }
    }

    fn rgb(&self, paint: &Paint) -> Option<[u8; 3]> {
        match paint {
            Paint::Rgb(hex) => hex.parse::<Rgb>().ok().map(|c| c.0),
            Paint::Theme(role) => {
                let name = self.colors.get(role).unwrap_or(role);
                let colors = &self.master.theme.colors;
                colors.iter().find(|(n, _)| n == name).map(|(_, c)| c.0)
            }
        }
    }

    /// 两种颜色的对比度；算不出是 1。
    fn contrast(&self, a: &Paint, b: &Paint) -> f64 {
        let light = |paint: &Paint| {
            self.rgb(paint).map(|c| {
                let [r, g, b] = c.map(|v| {
                    let v = f64::from(v) / 255.0;
                    if v <= 0.04045 {
                        v / 12.92
                    } else {
                        ((v + 0.055) / 1.055).powf(2.4)
                    }
                });
                0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
            })
        };
        match (light(a), light(b)) {
            (Some(a), Some(b)) => a.max(b) / a.min(b),
            _ => 1.0,
        }
    }

    /// 这个底色上，`bg1`、`tx1` 哪个更看得清。
    fn readable_on(&self, fill: &Paint) -> Paint {
        let [back, text] = ["bg1", "tx1"].map(|role| Paint::Theme(role.into()));
        if self.contrast(fill, &text) > self.contrast(fill, &back) {
            text
        } else {
            back
        }
    }

    /// 强调色 1 上的字：主题自己配的 `usual` 看得清就是 `None`，不然换看得清的那个。
    fn on_accent(&self, usual: &str) -> Option<Paint> {
        let accent = Paint::Theme("accent1".into());
        (self.contrast(&accent, &Paint::Theme(usual.into())) < 3.0)
            .then(|| self.readable_on(&accent))
    }
}

/// 找不到版式、占位符时的一句话，带上能用的写法。
pub(crate) fn missing(miss: &Miss, what: &str, place: &str) -> String {
    let mut choices = miss.choices.iter().take(40).cloned().collect::<Vec<_>>();
    if miss.choices.len() > choices.len() {
        choices.push("……".into());
    }
    let choices = choices.join("、");
    if miss.ambiguous {
        format!("{place}里有几个{what}，分不清，请写引用：{choices}")
    } else if choices.is_empty() {
        format!("{place}里没有{what}，也没有别的可用")
    } else {
        format!("{place}里没有{what}，能用的有：{choices}")
    }
}

pub(crate) enum What {
    /// 占位符里的字。
    Text(Vec<Line>, Look),
    /// 自动的页码，和第几页。
    Number(String),
    /// 形状；`text_box` 是文本框。
    Shape {
        geometry: &'static str,
        text_box: bool,
        lines: Vec<Line>,
        look: Look,
    },
    Line {
        arrow: bool,
        link: Option<[String; 2]>,
        /// 两头接在几号元素的第几个点。
        joints: [Option<(u32, u32)>; 2],
    },
    Table(Grid, Look),
    Picture {
        /// 包里的位图。
        part: String,
        /// 包里的矢量；位图是它的后备。
        svg: Option<String>,
        alt: String,
        crop: [i64; 4],
        /// 版式上解析不到形状，要自己写。
        geometry: bool,
    },
}

pub(crate) struct Element {
    /// 定好之前，没写名字的是空的。
    pub name: String,
    pub id: u32,
    /// 带 `p:ph` 的：版式上第几个占位符。
    pub slot: Option<usize>,
    /// 求值后的位置。
    pub frame: Frame,
    /// 位置要写在页上。
    pub(super) placed: bool,
    /// 填充和边线。
    paint: String,
    pub what: What,
    /// 是清单里写的，不是引擎补的页码、页脚。
    pub given: bool,
    pub(super) order: (i8, usize),
}

impl Element {
    /// 放了什么：字的开头，或是哪种东西。
    pub fn summary(&self) -> String {
        let words = |lines: &[Line], empty: &str| {
            let text = lines.iter().map(Line::plain).collect::<Vec<_>>().join(" ");
            if text.trim().is_empty() {
                empty.into()
            } else {
                text.chars().take(80).collect()
            }
        };
        match &self.what {
            What::Text(lines, _) => words(lines, "空"),
            What::Number(n) => n.clone(),
            What::Shape { lines, .. } => words(lines, "形状"),
            What::Line { .. } => "连线".into(),
            What::Table(grid, _) => {
                format!("表格 {} 行 {} 列", grid.heights.len(), grid.columns.len())
            }
            What::Picture { .. } => "图片".into(),
        }
    }
    /// 没写名字时叫什么。
    fn stem(&self) -> &'static str {
        match &self.what {
            What::Text(..) | What::Number(_) | What::Shape { text_box: true, .. } => "文本框",
            What::Shape { .. } => "形状",
            What::Line { .. } => "连线",
            What::Table(..) => "表格",
            What::Picture { .. } => "图片",
        }
    }
    pub(super) fn geometry(&self) -> &'static str {
        match self.what {
            What::Shape { geometry, .. } => geometry,
            _ => "rect",
        }
    }
}

pub(super) struct Place {
    pub rect: Rect,
    pub rotation: i64,
    pub slot: Option<usize>,
}

type Wrong = (&'static str, String);
fn bad(detail: impl Into<String>) -> Wrong {
    ("bad_args", detail.into())
}

/// 取图：交回它在包里的部件和摆放要的宽高；用不了的交回整句原因。
pub(crate) type Images<'a> = dyn FnMut(&str) -> Result<Shown, String> + 'a;

/// 正在排的一页。
pub(crate) struct Board<'a> {
    canvas: &'a Canvas<'a>,
    /// 报错里的「第几页」。
    at: String,
    /// 每个占位符放过东西没有（有意留空的也算）。
    used: Vec<bool>,
    pub elements: Vec<Element>,
    pub warnings: Vec<String>,
    /// 照抄版式的页脚：占位符的名字和字。
    pub footers: Vec<(String, String)>,
}

pub(super) fn numbered(names: &[String], stem: &str, from: usize) -> String {
    (from..)
        .map(|n| format!("{stem} {n}"))
        .find(|name| !names.contains(name))
        .unwrap_or_default()
}

impl<'a> Board<'a> {
    pub fn new(canvas: &'a Canvas<'a>, page: usize) -> Self {
        Self {
            canvas,
            at: format!("第 {page} 页"),
            used: vec![false; canvas.slots.len()],
            elements: vec![],
            warnings: vec![],
            footers: vec![],
        }
    }

    /// 往占位符里填字。
    pub fn fill(&mut self, key: &str, text: &str, problems: &mut Problems) {
        if let Err((kind, why)) = self.put_text(key, text, Look::default()) {
            problems.add(kind, format!("{}：{why}。", self.at));
        }
    }

    /// 有意留空的（空串）交回 `false`，一个元素都不放。
    fn put_text(&mut self, key: &str, text: &str, look: Look) -> Result<bool, Wrong> {
        let at = self.claim(key)?;
        let slot = &self.canvas.slots[at];
        let instead = match slot.kind {
            SlotKind::Picture | SlotKind::ClipArt => "用 objects 里的 picture 加 area",
            SlotKind::Table => "用 objects 里的 table 加 area",
            SlotKind::Chart => "做好以后用 ppt_chart 放图表",
            SlotKind::Media | SlotKind::Diagram | SlotKind::SlideImage => {
                "请用户在 PowerPoint 里放"
            }
            _ => "",
        };
        if !instead.is_empty() {
            return Err(bad(format!("占位符「{key}」不能填字，{instead}")));
        }
        if text.trim().is_empty() {
            return Ok(false);
        }
        let levels = !matches!(slot.kind, SlotKind::Title | SlotKind::CenterTitle);
        self.put_slot(at, What::Text(parse(text, levels), look), true);
        Ok(true)
    }

    fn claim(&mut self, key: &str) -> Result<usize, Wrong> {
        let at = self.canvas.slot(key)?;
        if std::mem::replace(&mut self.used[at], true) {
            return Err(bad(format!("占位符「{key}」放了两次，只能放一样")));
        }
        Ok(at)
    }

    fn put_slot(&mut self, at: usize, what: What, given: bool) {
        let element = self.canvas.slots[at].element;
        self.elements.push(Element {
            name: String::new(),
            id: 0,
            slot: Some(at),
            frame: element.frame.as_ref().map(|f| f.value).unwrap_or_default(),
            placed: false,
            paint: String::new(),
            what,
            given,
            order: (0, at),
        });
    }

    /// 页脚照抄版式上的字，页码照 `number` 写；剩下没填的提醒。
    pub fn finish_slots(&mut self, number: Option<String>) {
        let mut empty = Vec::new();
        let canvas = self.canvas;
        for (at, slot) in canvas.slots.iter().enumerate() {
            let usable = slot.reachable && slot.element.frame.is_some();
            if self.used[at] {
                continue;
            }
            match slot.kind {
                SlotKind::Number => {
                    if let Some(number) = number.clone().filter(|_| usable) {
                        self.put_slot(at, What::Number(number), false);
                    }
                }
                SlotKind::Footer => {
                    let text = slot.element.text.as_ref().map(|t| t.plain());
                    if let Some(text) =
                        text.filter(|t| usable && !slot.prompt && !t.trim().is_empty())
                    {
                        let lines = text
                            .lines()
                            .map(|line| Line {
                                level: 0,
                                runs: vec![(line.replace('\u{b}', " "), false)],
                            })
                            .collect();
                        self.put_slot(at, What::Text(lines, Look::default()), false);
                        self.footers
                            .push((crate::template::slot_key(canvas.layout, slot.element), text));
                    }
                }
                SlotKind::Date | SlotKind::Header | SlotKind::SlideImage => {}
                kind => {
                    let key = crate::template::slot_key(canvas.layout, slot.element);
                    if kind == SlotKind::Chart || (kind == SlotKind::Object && key == "图表") {
                        self.warnings.push(format!(
                            "{}的图表占位符「{key}」空着，没写进页里；交回文件以后用 ppt_chart 写 area「{key}」放图表。",
                            self.at
                        ));
                    } else {
                        empty.push(format!("「{key}」"));
                    }
                }
            }
        }
        if !empty.is_empty() {
            self.warnings.push(format!(
                "{}没填的占位符已去掉：{}。",
                self.at,
                empty.join("、")
            ));
        }
    }

    /// 放第 `index` 个对象。
    pub fn object(
        &mut self,
        index: usize,
        o: &Object,
        images: &mut Images<'_>,
        problems: &mut Problems,
    ) {
        self.object_at(index, o, None, images, problems);
    }

    /// 替换时可直接给原有的局部框。
    pub(super) fn object_at(
        &mut self,
        index: usize,
        o: &Object,
        frame: Option<Frame>,
        images: &mut Images<'_>,
        problems: &mut Problems,
    ) {
        let label = match o.name.as_deref().map(str::trim) {
            Some(name) if !name.is_empty() => format!("{}「{name}」", self.at),
            _ => format!("{}第 {} 个对象", self.at, index + 1),
        };
        let mut wrong = Vec::new();
        if let Some(mut element) = self.build(o, frame, images, &mut wrong) {
            // 字填进占位符的照占位符的先后，别的照写的先后盖在上面。
            element.order = match (o.layer, &element.what) {
                (Some(Stack::Back), _) => (-1, index),
                (Some(Stack::Front), _) => (2, index),
                (None, What::Text(..)) => element.order,
                (None, _) => (1, index),
            };
            element.name = o
                .name
                .as_deref()
                .unwrap_or_default()
                .chars()
                .filter(|c| !c.is_control() && super::allowed(*c))
                .collect::<String>()
                .trim()
                .into();
            self.elements.push(element);
        }
        for (kind, why) in wrong {
            problems.add(kind, format!("{label}：{why}。"));
        }
    }

    fn build(
        &mut self,
        o: &Object,
        frame: Option<Frame>,
        images: &mut Images<'_>,
        wrong: &mut Vec<Wrong>,
    ) -> Option<Element> {
        let kinds: Vec<_> = [
            ("table", o.table.is_some()),
            ("picture", o.picture.is_some()),
            ("shape", o.shape.is_some()),
        ]
        .into_iter()
        .filter_map(|(k, on)| on.then_some(k))
        .collect();
        if kinds.len() > 1 {
            wrong.push(bad(format!("写了 {}，只留一种", kinds.join("、"))));
            return None;
        }
        let line = o.shape.is_some_and(ShapeKind::is_line);
        let (what, extra): (_, &[(&str, bool)]) = if o.table.is_some() {
            (
                "表格",
                &[
                    ("text（字写在 table.rows 里）", o.text.is_some()),
                    ("fill", o.fill.is_some()),
                    ("outline", o.outline.is_some()),
                    ("rotate", o.rotate.is_some_and(|r| r != 0.0)),
                ],
            )
        } else if o.picture.is_some() {
            (
                "图片",
                &[
                    ("text", o.text.is_some()),
                    ("fill", o.fill.is_some()),
                    ("font_size", o.font_size.is_some()),
                    ("color", o.color.is_some()),
                    ("align", o.align.is_some()),
                ],
            )
        } else if line {
            (
                "线",
                &[
                    ("text", o.text.is_some()),
                    ("fill（颜色用 outline）", o.fill.is_some()),
                    ("font_size", o.font_size.is_some()),
                    ("align", o.align.is_some()),
                    (
                        "rotate（有 link 时）",
                        o.rotate.is_some() && o.link.is_some(),
                    ),
                ],
            )
        } else {
            if o.shape.is_none() && o.text.is_none() {
                wrong.push(bad("要写 table、picture、shape 或 text 里的一种"));
                return None;
            }
            ("文本框和形状", &[])
        };
        for (key, _) in extra.iter().filter(|(_, on)| *on) {
            wrong.push(bad(format!("{what}没有 {key}，请去掉")));
        }
        if o.link.is_some() && !line {
            wrong.push(bad("link 只给 shape 是 line、arrow 的用"));
        }

        let mut paint = |key: &str, value: &Option<String>| -> Option<Paint> {
            let value = value.as_deref().map(str::trim).filter(|v| !v.is_empty())?;
            let paint = Paint::parse(value);
            if paint.is_none() && !(value == "none" && key != "color") {
                wrong.push(bad(format!(
                    "{key}「{value}」不认得，写 accent1–accent6、text1、text2、bg1、bg2 或 #RRGGBB"
                )));
            }
            paint
        };
        let none = |value: &Option<String>| value.as_deref().map(str::trim) == Some("none");
        let color = paint("color", &o.color);
        let fill = paint("fill", &o.fill);
        let outline = paint("outline", &o.outline);
        let size = match o.font_size {
            None | Some(0.0) => None,
            Some(v) if (1.0..=400.0).contains(&v) => Some((v * 100.0).round() as u32),
            Some(v) => {
                wrong.push(bad(format!("font_size {v} 不在 1 到 400 磅之间")));
                None
            }
        };
        let look = Look {
            size,
            color,
            align: o.align,
            theme_fonts: false,
        };

        // 只有字、写了 area 的就是往占位符里填。
        if kinds.is_empty()
            && let (Some(text), Some(area), None, None) = (&o.text, &o.area, &o.grid, &o.box_)
        {
            let rotation = self.rotation(o).unwrap_or_else(|e| {
                wrong.push(e);
                0
            });
            let painted = paint_xml(
                fill.as_ref()
                    .map(Paint::xml)
                    .or_else(|| none(&o.fill).then(no_fill)),
                outline
                    .as_ref()
                    .map(|p| ln(12_700, &p.xml()))
                    .or_else(|| none(&o.outline).then(no_line)),
            );
            return match self.put_text(area, text, look) {
                Ok(false) => None,
                Ok(true) => {
                    let mut element = self.elements.pop()?;
                    element.paint = painted;
                    if rotation != 0 {
                        element.placed = true;
                        element.frame.rotation =
                            (element.frame.rotation + rotation).rem_euclid(21_600_000);
                    }
                    if let Some(frame) = frame {
                        element.frame = frame;
                        if o.rotate.is_some() {
                            element.frame.rotation = rotation.rem_euclid(21_600_000);
                        }
                    }
                    Some(element)
                }
                Err(e) => {
                    wrong.push(e);
                    None
                }
            };
        }

        let link = match &o.link {
            Some(names) if line => match &names[..] {
                [a, b] if a.trim() != b.trim() => Some([a.trim().to_owned(), b.trim().to_owned()]),
                [_, _] => {
                    wrong.push(bad("link 的两头是同一个元素"));
                    None
                }
                _ => {
                    wrong.push(bad("link 要写两个元素的名字"));
                    None
                }
            },
            _ => None,
        };
        let place = if line && o.link.is_some() {
            if o.area.is_some() || o.grid.is_some() || o.box_.is_some() {
                wrong.push(bad("写了 link 就不用写位置，请去掉 area、grid、box"));
            }
            Place {
                rect: Rect {
                    x: 0,
                    y: 0,
                    w: 0,
                    h: 0,
                },
                rotation: 0,
                slot: None,
            }
        } else if let Some(frame) = frame {
            let rotation = self.rotation(o).unwrap_or_else(|e| {
                wrong.push(e);
                0
            });
            let slot = o.area.as_deref().and_then(|area| match self.claim(area) {
                Ok(slot) => Some(slot),
                Err(e) => {
                    wrong.push(e);
                    None
                }
            });
            Place {
                rect: Rect {
                    x: frame.x,
                    y: frame.y,
                    w: frame.width,
                    h: frame.height,
                },
                rotation: if o.rotate.is_some() {
                    rotation
                } else {
                    frame.rotation
                },
                slot,
            }
        } else {
            match self.place(o, line) {
                Ok(place) => place,
                Err(e) => {
                    wrong.push(e);
                    // 位置错了也把内容查完，一次说全。
                    Place {
                        rect: place::percent(self.canvas.size, [10.0, 10.0, 80.0, 80.0]),
                        rotation: 0,
                        slot: None,
                    }
                }
            }
        };
        let slot_kind = place.slot.map(|i| self.canvas.slots[i].kind);

        let mut rotation = place.rotation;
        let mut rect = place.rect;
        let mut placed = true;
        let mut slot = None;
        let mut painted = String::new();
        let outlined = outline.as_ref().map(|p| ln(12_700, &p.xml()));
        let what = if let Some(spec) = &o.table {
            // 表格的字号平常跟母版走；母版不是 18 磅的写明。
            let inherited = self.canvas.master.styles.other.first();
            let points = size.unwrap_or(1800);
            let look = Look {
                size: size
                    .or((inherited.map(|s| s.props.size.value) != Some(1800)).then_some(1800)),
                ..look
            };
            let fonts = &self.canvas.master.theme.minor;
            match Grid::plan(spec, (rect.w, rect.h), f64::from(points) / 100.0, fonts) {
                Ok(mut grid) => {
                    // 表格样式的表头是强调色 1 的底、`lt1` 的字。
                    grid.header_color = self.canvas.on_accent("lt1");
                    if matches!(slot_kind, Some(SlotKind::Object | SlotKind::Table)) {
                        slot = place.slot;
                    }
                    if let Some(frame) = frame {
                        rotation = frame.rotation;
                        grid.heights = super::table::split(
                            frame.height,
                            &grid.heights.iter().map(|h| *h as f64).collect::<Vec<_>>(),
                        );
                    } else {
                        rotation = 0;
                        rect.h = grid.heights.iter().sum();
                    }
                    What::Table(grid, look)
                }
                Err(list) => {
                    wrong.extend(list.into_iter().map(bad));
                    return None;
                }
            }
        } else if let Some(spec) = &o.picture {
            let alt = spec.alt.as_deref().map(str::trim).filter(|s| !s.is_empty());
            let src = spec.src.as_deref().filter(|s| !s.trim().is_empty());
            let lack: Vec<_> = [("src", src.is_none()), ("alt", alt.is_none())]
                .into_iter()
                .filter_map(|(k, on)| on.then_some(k))
                .collect();
            if !lack.is_empty() {
                wrong.push(bad(format!(
                    "新建图片要有 src 和 alt，缺 {}",
                    lack.join("、")
                )));
            }
            let Shown { part, svg, shape } = match images(src?) {
                Ok(found) => found,
                Err(why) => {
                    wrong.push(("bad_image", why));
                    return None;
                }
            };
            let alt = alt?;
            if matches!(slot_kind, Some(SlotKind::Object | SlotKind::Picture)) {
                slot = place.slot;
            }
            let cover = match spec.fit {
                Some(fit) => fit == Fit::Cover,
                None => slot_kind == Some(SlotKind::Picture),
            };
            let fitted: Fitted = fit(&shape, rect, cover);
            placed = slot.is_none() || !cover || o.rotate.is_some();
            rect = fitted.rect;
            painted = outlined.unwrap_or_default();
            let geometry = slot.is_none_or(|i| {
                !matches!(&self.canvas.slots[i].element.kind,
                    Kind::Shape { geometry } if geometry.from != Layer::Default)
            });
            What::Picture {
                part,
                svg,
                alt: alt.chars().filter(|c| super::allowed(*c)).collect(),
                crop: fitted.crop,
                geometry,
            }
        } else if line {
            let color = outline.or(look.color);
            painted = color.unwrap_or_else(|| Paint::Theme("tx1".into())).xml();
            What::Line {
                arrow: o.shape == Some(ShapeKind::Arrow),
                link,
                joints: [None; 2],
            }
        } else {
            let text_box = o.shape.is_none();
            let text = o.text.as_deref().unwrap_or_default();
            if text_box && text.trim().is_empty() {
                wrong.push(bad("文本框的 text 是空的"));
                return None;
            }
            let fill = fill
                .or_else(|| (!text_box && !none(&o.fill)).then(|| Paint::Theme("accent1".into())));
            let color = look.color.unwrap_or_else(|| match &fill {
                // 没写颜色的默认填充配 bg1，是主题自己定的搭配；看不清才换。
                Some(_) if o.fill.is_none() => self
                    .canvas
                    .on_accent("bg1")
                    .unwrap_or_else(|| Paint::Theme("bg1".into())),
                Some(fill) => self.canvas.readable_on(fill),
                None => Paint::Theme("tx1".into()),
            });
            painted = paint_xml(
                Some(fill.as_ref().map_or_else(no_fill, Paint::xml)),
                Some(outlined.unwrap_or_else(no_line)),
            );
            What::Shape {
                geometry: o.shape.map_or("rect", ShapeKind::geometry),
                text_box,
                lines: parse(text, true),
                look: Look {
                    size: Some(size.unwrap_or(1800)),
                    color: Some(color),
                    align: Some(o.align.unwrap_or(if text_box {
                        Align::Left
                    } else {
                        Align::Center
                    })),
                    theme_fonts: true,
                },
            }
        };
        let previous_frame = frame;
        let mut frame = rect.frame(rotation);
        if let Some(old) = previous_frame {
            frame.flip_h = old.flip_h;
            frame.flip_v = old.flip_v;
            placed = true;
        }
        if !placed && let Some(f) = slot.and_then(|i| self.canvas.slots[i].element.frame.as_ref()) {
            frame = f.value;
        }
        Some(Element {
            name: String::new(),
            id: 0,
            slot,
            frame,
            placed,
            paint: painted,
            what,
            given: true,
            order: (1, 0),
        })
    }

    fn rotation(&self, o: &Object) -> Result<i64, Wrong> {
        match o.rotate {
            None => Ok(0),
            Some(v) if (-360.0..=360.0).contains(&v) => Ok((v * 60_000.0).round() as i64),
            Some(v) => Err(bad(format!("rotate {v} 不在 −360 到 360 之间"))),
        }
    }

    pub(super) fn place(&mut self, o: &Object, line: bool) -> Result<Place, Wrong> {
        let rotation = self.rotation(o)?;
        let size = self.canvas.size;
        let free = |rect| {
            Ok(Place {
                rect,
                rotation,
                slot: None,
            })
        };
        match (&o.area, &o.grid, &o.box_) {
            (Some(key), None, None) => {
                let at = self.claim(key)?;
                let f = self.canvas.slots[at]
                    .element
                    .frame
                    .as_ref()
                    .map(|f| f.value)
                    .unwrap_or_default();
                Ok(Place {
                    rect: Rect {
                        x: f.x,
                        y: f.y,
                        w: f.width,
                        h: f.height,
                    },
                    rotation: f.rotation + rotation,
                    slot: Some(at),
                })
            }
            (None, Some(grid), None) => {
                let [cols, rows, col, row, wide, tall] = match grid[..] {
                    [a, b, c, d] => [a, b, c, d, 1, 1],
                    [a, b, c, d, e, f] => [a, b, c, d, e, f],
                    _ => {
                        return Err(bad(
                            "grid 要写 4 个或 6 个数：[几列, 几行, 第几列, 第几行, 占几列, 占几行]",
                        ));
                    }
                };
                let inside = |n: i64, at: i64, len: i64| {
                    (1..=12).contains(&n)
                        && (1..=n).contains(&at)
                        && (1..=n).contains(&len)
                        && at + len - 1 <= n
                };
                if !inside(cols, col, wide) || !inside(rows, row, tall) {
                    return Err(bad(format!(
                        "grid {grid:?} 越界：最多 12 列 12 行，第几列、第几行从 1 起，占的格子不能出去"
                    )));
                }
                let area = place::body_area(size, self.canvas.master, self.canvas.layout);
                free(place::cell(size, area, [cols, rows, col, row, wide, tall]))
            }
            (None, None, Some(values)) => {
                let values = <[f64; 4]>::try_from(&values[..])
                    .map_err(|_| bad("box 要写 4 个数：[左, 上, 宽, 高]，页面的百分比"))?;
                if values.iter().any(|v| !(-50.0..=150.0).contains(v)) {
                    return Err(bad(format!("box {values:?} 里的数要在 −50 到 150 之间")));
                }
                let rect = place::percent(size, values);
                // 横线、竖线有一边是 0。
                if if line {
                    rect.w < 0 || rect.h < 0 || rect.w + rect.h == 0
                } else {
                    rect.w <= 0 || rect.h <= 0
                } {
                    return Err(bad(format!("box {values:?} 的宽、高要大于 0")));
                }
                free(rect)
            }
            (None, None, None) => Err(bad("要写位置：area、grid、box 选一种")),
            _ => Err(bad("位置写了两种：area、grid、box 只留一种")),
        }
    }

    /// 东西放齐了：定名字、先后、编号，接好连线。
    pub fn settle(&mut self, problems: &mut Problems) {
        self.settle_with(&[], None, &mut |_, kind, why| problems.add(kind, why));
    }

    pub(super) fn settle_with(
        &mut self,
        existing: &[&model::Element],
        doc: Option<&roxmltree::Document<'_>>,
        report: &mut dyn FnMut(usize, &'static str, String),
    ) {
        let canvas = self.canvas;
        let mut names: Vec<String> = existing.iter().map(|e| e.name.clone()).collect();
        // 填过的占位符先占名字，再是写明的，然后是引擎补的页码、页脚，最后给没名字的起。
        let turns: Vec<_> = self
            .elements
            .iter()
            .map(|e| match e.what {
                _ if !e.name.is_empty() => 1,
                What::Text(..) | What::Number(_) => 2 * u8::from(!e.given),
                _ => 3,
            })
            .collect();
        for turn in 0..4 {
            for (e, _) in self
                .elements
                .iter_mut()
                .zip(&turns)
                .filter(|(_, t)| **t == turn)
            {
                if turn == 1 {
                    if names.contains(&e.name) {
                        report(
                            e.order.1,
                            "bad_args",
                            format!("{}有两个「{}」：名字同一页里不能重。", self.at, e.name),
                        );
                    }
                } else if turn == 3 {
                    e.name = numbered(&names, e.stem(), 1);
                } else {
                    let slot = &canvas.slots[e.slot.unwrap_or_default()];
                    e.name = slot.element.name.trim().into();
                    if e.name.is_empty() {
                        e.name = format!("占位符 {}", slot.idx);
                    }
                    if names.contains(&e.name) {
                        e.name = numbered(&names, &e.name, 2);
                    }
                }
                names.push(e.name.clone());
            }
        }
        self.elements.sort_by_key(|e| e.order);
        for (i, e) in self.elements.iter_mut().enumerate() {
            if e.id == 0 {
                e.id = i as u32 + 2;
            }
        }
        for i in 0..self.elements.len() {
            let What::Line {
                link: Some(link), ..
            } = &self.elements[i].what
            else {
                continue;
            };
            let mut ends = Vec::new();
            for name in link {
                let new = self.elements.iter().find(|e| e.name == *name);
                let mut found = existing.iter().filter(|e| e.name == *name);
                let old = found.next();
                if found.next().is_some() {
                    report(
                        self.elements[i].order.1,
                        "bad_args",
                        format!("{}：连线要接的「{name}」重名，请先改名字。", self.at),
                    );
                    continue;
                }
                let endpoint = match (new, old) {
                    (Some(e), _) if !matches!(e.what, What::Line { .. }) => {
                        Some((e.id, e.frame, e.geometry()))
                    }
                    (None, Some(e)) if !matches!(e.kind, Kind::Connector { .. }) => {
                        e.frame.as_ref().map(|f| {
                            (
                                e.id.0[e.id.0.len() - 1],
                                f.value,
                                match &e.kind {
                                    Kind::Shape { geometry } => geometry.value.as_str(),
                                    _ => "rect",
                                },
                            )
                        })
                    }
                    _ => None,
                };
                match endpoint {
                    Some((id, f, geometry)) => {
                        let points = if geometry == "custom" {
                            old.and_then(|e| {
                                let node = super::session::node(doc?, &e.id).ok()?;
                                let props = super::patch::kid(node, super::P, "spPr")?;
                                let geom = super::patch::kid(props, super::A, "custGeom")?;
                                let own = if e.id.0.len() == 1 {
                                    f
                                } else {
                                    e.own_frame.unwrap_or(f)
                                };
                                place::custom_sites(&f, own, geom)
                            })
                        } else {
                            Some(place::sites(&f, geometry).into())
                        };
                        let points: Vec<_> = if let Some(points) = points {
                            points
                                .into_iter()
                                .map(|(i, x, y)| (Some(i), x, y))
                                .collect()
                        } else {
                            self.warnings.push(format!(
                                "{}：「{name}」的自定义几何连接点算不出来，连线只放自由端点。",
                                self.at
                            ));
                            vec![(
                                None,
                                f.x as f64 + f.width as f64 / 2.,
                                f.y as f64 + f.height as f64 / 2.,
                            )]
                        };
                        ends.push((id, points));
                    }
                    None if new.is_some() || old.is_some() => report(
                        self.elements[i].order.1,
                        "bad_args",
                        format!("{}：连线不能接在另一条线「{name}」上。", self.at),
                    ),
                    None => {
                        let all: Vec<_> = self
                            .elements
                            .iter()
                            .filter(|e| !matches!(e.what, What::Line { .. }))
                            .map(|e| format!("「{}」", e.name))
                            .chain(
                                existing
                                    .iter()
                                    .filter(|e| !matches!(e.kind, Kind::Connector { .. }))
                                    .map(|e| format!("「{}」", e.name)),
                            )
                            .collect();
                        report(
                            self.elements[i].order.1,
                            "bad_args",
                            format!(
                                "{}：连线要接的「{name}」不在这一页，这一页有：{}。",
                                self.at,
                                all.join("、")
                            ),
                        );
                    }
                }
            }
            let [a, b] = ends.as_slice() else { continue };
            let (from, to, frame) = place::join(&a.1, &b.1);
            let ends = [from.map(|i| (a.0, i)), to.map(|i| (b.0, i))];
            self.elements[i].frame = frame;
            if let What::Line { joints, .. } = &mut self.elements[i].what {
                *joints = ends;
            }
        }
    }

    /// 一个元素的 XML；`rel` 给图片的部件找关系编号。
    pub fn xml(&self, e: &Element, seed: &Seed, rel: &mut dyn FnMut(&str) -> String) -> String {
        let seed = seed.with(&e.name);
        let alt = match &e.what {
            What::Picture { alt, .. } => format!(r#" descr="{}""#, esc(alt)),
            _ => String::new(),
        };
        let meta = metadata(e.id, &e.name, &alt, &seed);
        let ph = placeholder(e.slot.map(|i| &self.canvas.slots[i]));
        let xfrm = if e.placed {
            xfrm("a", &e.frame)
        } else {
            String::new()
        };
        let shape =
            |geometry: &str| format!(r#"<a:prstGeom prst="{geometry}"><a:avLst/></a:prstGeom>"#);
        let paint = &e.paint;
        match &e.what {
            What::Text(lines, look) => format!(
                r#"<p:sp><p:nvSpPr>{meta}<p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr>{ph}</p:nvSpPr><p:spPr>{xfrm}{paint}</p:spPr><p:txBody><a:bodyPr/><a:lstStyle/>{}</p:txBody></p:sp>"#,
                paragraphs(lines, look)
            ),
            What::Number(n) => format!(
                r#"<p:sp><p:nvSpPr>{meta}<p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr>{ph}</p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:fld id="{}" type="slidenum"><a:rPr lang="en-US"/><a:t>{n}</a:t></a:fld></a:p></p:txBody></p:sp>"#,
                seed.with("页码").guid()
            ),
            What::Shape {
                geometry,
                text_box,
                lines,
                look,
            } => {
                let (kind, body) = if *text_box {
                    (
                        r#"<p:cNvSpPr txBox="1"/>"#,
                        r#"<a:bodyPr wrap="square" rtlCol="0" anchor="t"><a:noAutofit/></a:bodyPr>"#,
                    )
                } else {
                    (
                        "<p:cNvSpPr/>",
                        r#"<a:bodyPr wrap="square" rtlCol="0" anchor="ctr"/>"#,
                    )
                };
                format!(
                    r#"<p:sp><p:nvSpPr>{meta}{kind}{ph}</p:nvSpPr><p:spPr>{xfrm}{}{paint}</p:spPr><p:txBody>{body}<a:lstStyle/>{}</p:txBody></p:sp>"#,
                    shape(geometry),
                    paragraphs(lines, look)
                )
            }
            What::Line { arrow, joints, .. } => {
                let ends: String = ["stCxn", "endCxn"]
                    .into_iter()
                    .zip(joints)
                    .filter_map(|(name, joint)| {
                        joint.map(|(id, idx)| format!(r#"<a:{name} id="{id}" idx="{idx}"/>"#))
                    })
                    .collect();
                let tail = if *arrow {
                    r#"<a:tailEnd type="triangle"/>"#
                } else {
                    ""
                };
                format!(
                    r#"<p:cxnSp><p:nvCxnSpPr>{meta}<p:cNvCxnSpPr>{ends}</p:cNvCxnSpPr>{ph}</p:nvCxnSpPr><p:spPr>{xfrm}{}{}</p:spPr></p:cxnSp>"#,
                    shape("straightConnector1"),
                    ln(19_050, &format!("{paint}{tail}"))
                )
            }
            What::Table(grid, look) => format!(
                r#"<p:graphicFrame><p:nvGraphicFramePr>{meta}<p:cNvGraphicFramePr><a:graphicFrameLocks noGrp="1"/></p:cNvGraphicFramePr>{ph}</p:nvGraphicFramePr>{}<a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table">{}</a:graphicData></a:graphic></p:graphicFrame>"#,
                self::xfrm("p", &e.frame),
                grid.xml(look, &seed)
            ),
            What::Picture {
                part,
                svg,
                crop,
                geometry,
                ..
            } => {
                let mut cut = String::new();
                for (key, v) in ["l", "t", "r", "b"].iter().zip(crop) {
                    if *v != 0 {
                        let _ = write!(cut, r#" {key}="{v}""#);
                    }
                }
                if !cut.is_empty() {
                    cut = format!("<a:srcRect{cut}/>");
                }
                let raster = rel(part);
                let vector = match svg {
                    Some(svg) => {
                        format!(
                            "><a:extLst>{}</a:extLst></a:blip>",
                            svg_ext(&rel(svg), None)
                        )
                    }
                    None => "/>".into(),
                };
                let locks = if e.slot.is_some() {
                    r#" noGrp="1""#
                } else {
                    ""
                };
                format!(
                    r#"<p:pic><p:nvPicPr>{meta}<p:cNvPicPr><a:picLocks{locks} noChangeAspect="1"/></p:cNvPicPr>{ph}</p:nvPicPr><p:blipFill><a:blip r:embed="{}"{vector}{cut}<a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr>{xfrm}{}{paint}</p:spPr></p:pic>"#,
                    raster,
                    if *geometry {
                        shape("rect")
                    } else {
                        String::new()
                    }
                )
            }
        }
    }
}

fn no_fill() -> String {
    "<a:noFill/>".into()
}
fn no_line() -> String {
    "<a:ln><a:noFill/></a:ln>".into()
}
fn ln(width: u32, inner: &str) -> String {
    format!(r#"<a:ln w="{width}">{inner}</a:ln>"#)
}
fn paint_xml(fill: Option<String>, line: Option<String>) -> String {
    fill.unwrap_or_default() + &line.unwrap_or_default()
}
pub(super) fn metadata(id: u32, name: &str, alt: &str, seed: &Seed) -> String {
    format!(
        r#"<p:cNvPr id="{id}" name="{}"{alt}><a:extLst><a:ext uri="{{FF2B5EF4-FFF2-40B4-BE49-F238E27FC236}}"><a16:creationId xmlns:a16="http://schemas.microsoft.com/office/drawing/2014/main" id="{}"/></a:ext></a:extLst></p:cNvPr>"#,
        esc(name),
        seed.guid()
    )
}

pub(super) fn slot_marker(slot: &LayoutSlot<'_>) -> String {
    let mark: String = slot
        .mark
        .iter()
        .map(|(key, v)| format!(r#" {key}="{}""#, esc(v)))
        .collect();
    format!("<p:ph{mark}/>")
}

pub(super) fn placeholder(slot: Option<&LayoutSlot<'_>>) -> String {
    match slot {
        Some(slot) => format!("<p:nvPr>{}</p:nvPr>", slot_marker(slot)),
        None => "<p:nvPr/>".into(),
    }
}

pub(super) fn xfrm(prefix: &str, f: &Frame) -> String {
    let mut attrs = String::new();
    if f.rotation != 0 {
        let _ = write!(attrs, r#" rot="{}""#, f.rotation);
    }
    for (key, on) in [("flipH", f.flip_h), ("flipV", f.flip_v)] {
        if on {
            let _ = write!(attrs, r#" {key}="1""#);
        }
    }
    format!(
        r#"<{prefix}:xfrm{attrs}><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></{prefix}:xfrm>"#,
        f.x, f.y, f.width, f.height
    )
}
