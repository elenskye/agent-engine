//! 模板透视：有哪些版式、每个版式的占位符叫什么、大约放多少字、什么时候用。只看语义模型。
use super::{layout_key, slot_key};
use crate::{Document, Format, check::fonts, model::*, read::render::flat, xml};
use serde::{Serialize, Serializer};
use std::collections::BTreeSet;

/// 名字长过这些字就改用引用：模型要照抄它，太长的抄不准。
const MAX_KEY: usize = 60;
const MAX_PURPOSE: usize = 200;
/// 一个版式最多列这么多占位符：认重名要两两比，文件里塞几十万个会卡死。
const MAX_SLOTS: usize = 300;

#[derive(Debug, Clone, Serialize)]
pub struct Info {
    pub size: Size,
    /// 第一套母版的主题。
    pub theme: ThemeInfo,
    pub layouts: Vec<LayoutInfo>,
    /// 一句中文一条。里面有文件里的名字，当资料看。
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ThemeInfo {
    pub name: String,
    /// 写颜色参数时用的名字（`text1`、`bg1`、`accent1`……），已经过了母版的颜色映射。
    #[serde(serialize_with = "as_map")]
    pub colors: Vec<(&'static str, Rgb)>,
    pub title_font: FontPair,
    pub body_font: FontPair,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct FontPair {
    pub latin: Font,
    /// 简体中文实际用的：主题按文字配了（`Hans`）就是它，没配才是 `a:ea`。
    pub ea: Font,
}

/// 名字是空的：主题没写，PowerPoint 用自己的默认。
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Font {
    pub name: String,
    /// PowerPoint 不认得时会换成的字体；认得的没有这一项。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaced: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LayoutInfo {
    pub name: String,
    /// `M1/L3`。
    #[serde(rename = "ref")]
    pub reference: String,
    /// 写参数用的：名字唯一就是名字，重名、没名字、太长的是引用。
    pub key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub purpose: Option<String>,
    /// 第一个用这个版式的页。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sample_page: Option<usize>,
    pub slots: Vec<SlotInfo>,
    /// 页脚、页码、日期：不进 `slots`，按 `#idx` 仍能用。
    #[serde(skip)]
    pub(crate) fields: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SlotInfo {
    pub name: String,
    /// `#13`。
    #[serde(rename = "ref")]
    pub reference: String,
    pub key: String,
    pub kind: &'static str,
    /// 左、上、宽、高，页面的百分比。哪一层都没写位置的是 `None`：PowerPoint 当成 0×0。
    #[serde(rename = "box", skip_serializing_if = "Option::is_none")]
    pub box_: Option<[f64; 4]>,
    /// 第一级的字号，磅。
    pub font_size: f64,
    /// 大约放多少个中文字；图片、图表、表格这些没有。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub about_chars: Option<u32>,
}

fn as_map<S: Serializer>(colors: &[(&'static str, Rgb)], s: S) -> Result<S::Ok, S::Error> {
    s.collect_map(colors.iter().map(|(k, v)| (k, v)))
}

pub fn info(doc: &Document) -> Info {
    let deck = doc.deck();
    let themes: Vec<_> = deck.masters.iter().map(|m| theme(doc, m)).collect();
    let mut layouts = vec![];
    for (m, master) in deck.masters.iter().enumerate() {
        for (l, layout) in master.layouts.iter().enumerate() {
            let at = LayoutRef {
                master: m,
                layout: l,
            };
            layouts.push(layout_info(deck, at, layout));
        }
    }
    let mut warnings = warnings(doc, &themes);
    for layout in layouts.iter().filter(|l| l.slots.len() == MAX_SLOTS) {
        warnings.push(format!(
            "版式「{}」的占位符太多，只列了前 {MAX_SLOTS} 个。",
            layout.key
        ));
    }
    Info {
        size: deck.size,
        warnings,
        theme: themes.into_iter().next().unwrap_or_default(),
        layouts,
    }
}

fn theme(doc: &Document, master: &Master) -> ThemeInfo {
    // 语义模型里没有颜色映射：深色模板常把 bg1 指到 dk1，照主题里的名字报就反了。
    let root = doc
        .media(&master.part)
        .ok()
        .and_then(|bytes| xml::parse(&bytes, &mut 1_000_000).ok());
    let map = root.as_ref().and_then(|r| r.child("p:clrMap"));
    let colors = [
        ("text1", "tx1", "dk1"),
        ("bg1", "bg1", "lt1"),
        ("text2", "tx2", "dk2"),
        ("bg2", "bg2", "lt2"),
        ("accent1", "accent1", "accent1"),
        ("accent2", "accent2", "accent2"),
        ("accent3", "accent3", "accent3"),
        ("accent4", "accent4", "accent4"),
        ("accent5", "accent5", "accent5"),
        ("accent6", "accent6", "accent6"),
    ]
    .into_iter()
    .filter_map(|(name, attr, usual)| {
        let role = map.and_then(|m| m.attr(attr)).unwrap_or(usual);
        let (_, rgb) = master.theme.colors.iter().find(|(k, _)| k == role)?;
        Some((name, *rgb))
    })
    .collect();
    let pair = |fonts: &ThemeFonts| {
        let hans = fonts.scripts.iter().find(|(k, _)| k == "Hans");
        FontPair {
            latin: font(&fonts.latin, false),
            ea: font(hans.map_or(&fonts.ea, |(_, name)| name), true),
        }
    };
    ThemeInfo {
        name: master.theme.name.clone(),
        colors,
        title_font: pair(&master.theme.major),
        body_font: pair(&master.theme.minor),
    }
}

fn font(name: &str, east_asian: bool) -> Font {
    Font {
        name: name.into(),
        replaced: if name.is_empty() {
            None
        } else {
            fonts::replaced(name, east_asian)
        },
    }
}

fn warnings(doc: &Document, themes: &[ThemeInfo]) -> Vec<String> {
    let deck = doc.deck();
    let mut out = vec![];
    if deck.strict {
        out.push("这是 Strict Open XML，不能照它生成：请用户在 PowerPoint 里另存成普通的 .pptx 或 .potx。".into());
    }
    if matches!(doc.format(), Format::Pptm | Format::Potm | Format::Ppsm) {
        out.push("模板带宏：照它生成的成品是 .pptx，宏不带进去。".into());
    }
    for (i, other) in themes.iter().enumerate().skip(1) {
        let first = &themes[0];
        let colors = other.colors != first.colors;
        let fonts = (&other.title_font, &other.body_font) != (&first.title_font, &first.body_font);
        let what = match (colors, fonts) {
            (true, true) => "主题色和字体",
            (true, false) => "主题色",
            (false, true) => "字体",
            (false, false) => continue,
        };
        out.push(format!(
            "第 {0} 套母版（M{0}）的{what}和第一套不一样，上面列的是第一套的。",
            i + 1
        ));
    }
    // 版式上直接写了字体名的也算，不只是主题里的。
    let mut used = BTreeSet::new();
    for pair in themes.iter().flat_map(|t| [&t.title_font, &t.body_font]) {
        used.insert((pair.latin.name.as_str(), false));
        used.insert((pair.ea.name.as_str(), true));
    }
    let layouts = deck.masters.iter().flat_map(|m| &m.layouts);
    for level in layouts
        .flat_map(|l| &l.elements)
        .filter_map(|e| e.slot.as_ref()?.levels.first())
    {
        used.insert((level.props.latin.value.name.as_str(), false));
        used.insert((level.props.ea.value.name.as_str(), true));
    }
    for (name, east_asian) in used {
        if let Some(to) = font(name, east_asian).replaced {
            out.push(format!(
                "PowerPoint 不认得字体「{}」，会换成「{to}」。",
                clip(name, MAX_KEY)
            ));
        }
    }
    out.extend(deck.warnings.iter().cloned());
    out
}

fn layout_info(deck: &Deck, at: LayoutRef, layout: &Layout) -> LayoutInfo {
    let sample = deck.pages.iter().find(|p| p.layout == at);
    let mut slots = vec![];
    let mut fields = vec![];
    for element in &layout.elements {
        let Some(slot) = &element.slot else { continue };
        if slots.len() == MAX_SLOTS {
            break;
        }
        let reference = format!("#{}", slot.idx);
        let kind = match slot.kind {
            SlotKind::Title | SlotKind::CenterTitle => "标题",
            SlotKind::Subtitle => "副标题",
            SlotKind::Body => "文字",
            SlotKind::Object => "内容",
            SlotKind::Chart => "图表",
            SlotKind::Table => "表格",
            SlotKind::Picture => "图片",
            SlotKind::ClipArt => "剪贴画",
            SlotKind::Diagram => "SmartArt",
            SlotKind::Media => "媒体",
            SlotKind::Footer => {
                fields.push(format!("页脚 {reference}"));
                continue;
            }
            SlotKind::Number => {
                fields.push(format!("页码 {reference}"));
                continue;
            }
            SlotKind::Date => {
                fields.push(format!("日期 {reference}"));
                continue;
            }
            SlotKind::Header | SlotKind::SlideImage => continue,
        };
        slots.push(SlotInfo {
            name: element.name.clone(),
            key: short(slot_key(layout, element), &reference),
            reference,
            kind,
            box_: percent(deck.size, element),
            font_size: slot
                .levels
                .first()
                .map_or(18.0, |l| f64::from(l.props.size.value) / 100.0),
            about_chars: matches!(
                slot.kind,
                SlotKind::Title
                    | SlotKind::CenterTitle
                    | SlotKind::Subtitle
                    | SlotKind::Body
                    | SlotKind::Object
            )
            .then(|| about_chars(element))
            .flatten(),
        });
    }
    LayoutInfo {
        name: layout.name.clone(),
        reference: layout.reference.clone(),
        key: short(layout_key(deck, at), &layout.reference),
        purpose: sample.and_then(purpose),
        sample_page: sample.map(|p| p.number),
        slots,
        fields,
    }
}

/// 名字里有换行、连着的空格，或太长，列出来就抄不回去。
fn short(key: String, reference: &str) -> String {
    if key.chars().count() <= MAX_KEY && flat(&key) == key {
        key
    } else {
        reference.into()
    }
}

pub(crate) fn clip(text: &str, max: usize) -> String {
    let text = flat(text);
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

fn purpose(page: &Page) -> Option<String> {
    let text = page.notes.as_ref()?.text.plain();
    text.split(['\n', '\u{b}'])
        .find_map(|line| {
            let line = line.trim();
            line.strip_prefix("用途：")
                .or_else(|| line.strip_prefix("用途:"))
        })
        .map(|line| clip(line, MAX_PURPOSE))
        .filter(|line| !line.is_empty())
}

fn percent(size: Size, element: &Element) -> Option<[f64; 4]> {
    let f = element.frame.as_ref()?.value;
    let of = |n: i64, all: i64| (1000.0 * n as f64 / all.max(1) as f64).round() / 10.0;
    Some([
        of(f.x, size.width),
        of(f.y, size.height),
        of(f.width, size.width),
        of(f.height, size.height),
    ])
}

/// 照第一级的字号估：中文一个字一个字号宽，一行高是字号的 1.2 倍再乘行距（PowerPoint 上量的，不分字体）。
/// 每一行都当成新的一段算段前距，宁可少报。
fn about_chars(element: &Element) -> Option<u32> {
    const POINT: f64 = 12_700.0;
    let frame = element.frame.as_ref()?.value;
    let level = element.slot.as_ref()?.levels.first()?;
    let size = f64::from(level.props.size.value) / 100.0;
    if size <= 0.0 {
        return None;
    }
    let body = element.text.as_ref();
    let [left, top, right, bottom] = body.map_or([91_440, 45_720, 91_440, 45_720], |b| {
        b.insets.each_ref().map(|i| i.value)
    });
    let mut width = (frame.width as f64 - left as f64 - right as f64) / POINT;
    let mut height = (frame.height as f64 - top as f64 - bottom as f64) / POINT;
    if body.is_some_and(|b| b.vertical.value != "horz") {
        (width, height) = (height, width);
    }
    let columns = f64::from(body.map_or(1, |b| b.columns.value).clamp(1, 16));
    let room = |spacing: Spacing| match spacing {
        Spacing::Percent(p) => size * 1.2 * p as f64 / 100_000.0,
        Spacing::Points(p) => p as f64 / 100.0,
    };
    let line = room(level.line.value) + room(level.before.value);
    if line <= 0.0 {
        return None;
    }
    let in_line = (width / columns - level.margin_left.value as f64 / POINT) / size;
    // 浮点误差会把刚好放得下的一行算没。
    let whole = |n: f64| (n + 1e-6).floor().max(1.0);
    Some((columns * whole(in_line) * whole(height / line)) as u32)
}
