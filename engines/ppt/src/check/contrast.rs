//! 对比度：字的颜色和它底下那一层的颜色（WCAG 的算法）。
use super::{
    Paper,
    scene::{Item, has_text, turn},
    table::address,
};
use crate::model::{Cell, Element, Fill, Kind, Layer, Page, Rgb, TextBody, Theme};

const LOWEST: f64 = 3.0;

/// 字底下是什么。
#[derive(Clone, Copy)]
enum Base {
    Color(Rgb),
    Picture,
    /// 模板里的图片：版式、母版、背景带着的。
    Backdrop,
    /// 渐变、图案、半透明、图表这些，说不准。
    Unknown,
}

pub(super) enum Verdict {
    Low(String),
    OnPicture,
    OnBackdrop,
}

/// 一个元素里最差的一处；够清楚、判断不了的是 `None`（压在图片上的除外）。
pub(super) fn judge(
    items: &[Item<'_>],
    at: usize,
    paper: &Paper<'_>,
    page: &Page,
) -> Option<Verdict> {
    let theme = paper.theme;
    let item = &items[at];
    let below = |point| {
        let backdrop = || {
            let layers = paper.artwork.iter().flat_map(|layer| layer.iter().rev());
            let drawn = layers.into_iter().find_map(|i| base(i, point));
            let base = drawn.or_else(|| from_fill(Some(&page.background.as_ref()?.value)))?;
            let own = page
                .background
                .as_ref()
                .is_some_and(|b| b.from == Layer::Direct);
            Some(match base {
                Base::Picture if drawn.is_some() || !own => Base::Backdrop,
                base => base,
            })
        };
        let page = items[..at].iter().rev().find_map(|i| base(i, point));
        page.or_else(backdrop).unwrap_or(Base::Unknown)
    };
    if let Kind::Table(table) = &item.element.kind {
        let cells = || {
            table.rows.iter().enumerate().flat_map(|(r, row)| {
                let visible = |(_, c): &(usize, &Cell)| !c.covered && has_text(&c.text);
                let cells = row.cells.iter().enumerate().filter(visible);
                cells.map(move |(c, cell)| (r, c, cell))
            })
        };
        // 没填色的格子都看表格中心底下是什么。
        let under = below(item.frame.center());
        let worst = cells()
            .filter_map(|(r, c, cell)| {
                let base = match from_fill(cell.fill.as_ref().map(|f| &f.value)) {
                    Some(base) => base,
                    None if cell.fill.is_none() && !table.style_known => return None,
                    None => under,
                };
                let Base::Color(base) = base else {
                    return None;
                };
                let found = worst(&cell.text, base, theme, !table.style_known)?;
                Some((found, base, address(r, c)))
            })
            .min_by(|a, b| a.0.ratio.total_cmp(&b.0.ratio))?;
        let (found, base, address) = worst;
        return Some(Verdict::Low(format!(
            "{address} 格{}",
            describe(&found, base)
        )));
    }
    let text = item.text?;
    let body = item.element.text.as_ref()?;
    let own = item.element.fill.as_ref().map(|f| &f.value);
    match from_fill(own).unwrap_or_else(|| below(text.center())) {
        Base::Color(base) => {
            let found = worst(body, base, theme, false)?;
            Some(Verdict::Low(describe(&found, base)))
        }
        Base::Picture => Some(Verdict::OnPicture),
        Base::Backdrop => Some(Verdict::OnBackdrop),
        Base::Unknown => None,
    }
}

/// 不填、全透明的是 `None`：接着往下找。
fn from_fill(fill: Option<&Fill>) -> Option<Base> {
    match fill? {
        Fill::None => None,
        Fill::Solid(c) if c.alpha <= 0 => None,
        Fill::Solid(c) if c.alpha >= 100_000 => Some(Base::Color(c.rgb)),
        Fill::Picture(_) => Some(Base::Picture),
        _ => Some(Base::Unknown),
    }
}

/// 这个元素在这一点上露出什么；没盖住、透明的是 `None`。
fn base(item: &Item<'_>, point: (f64, f64)) -> Option<Base> {
    let center = item.frame.center();
    let (x, y) = turn(point, -item.angle, center);
    if !item.frame.contains((x, y)) {
        return None;
    }
    let Element { kind, fill, .. } = item.element;
    match kind {
        Kind::TextBox => from_fill(fill.as_ref().map(|f| &f.value)),
        Kind::Shape { geometry } => {
            let base = from_fill(fill.as_ref().map(|f| &f.value))?;
            let shape = geometry.value.as_str();
            if shape == "ellipse" {
                let dx = (x - center.0) / (item.frame.width() / 2.0);
                let dy = (y - center.1) / (item.frame.height() / 2.0);
                return (dx * dx + dy * dy <= 1.0).then_some(base);
            }
            let full = shape == "rect" || shape.ends_with("Rect");
            Some(if full { base } else { Base::Unknown })
        }
        Kind::Picture(_) => Some(Base::Picture),
        Kind::Connector { .. } | Kind::Ink | Kind::Audio | Kind::Group(_) => None,
        _ => Some(Base::Unknown),
    }
}

struct Found {
    ratio: f64,
    color: Rgb,
    quote: String,
}

/// 低于 3:1 的字里最差的一处。`unsure`：从表格样式来的颜色求不准，不看。
fn worst(body: &TextBody, base: Rgb, theme: Option<&Theme>, unsure: bool) -> Option<Found> {
    let spans = body.paras.iter().flat_map(|p| &p.spans);
    spans
        .filter(|s| !s.text.trim().is_empty())
        .filter_map(|span| {
            let set = &span.props.color;
            // 带链接的字 PowerPoint 画成主题的链接色，不管自己写的。
            let color = if span.link.is_some() {
                let colors = &theme?.colors;
                colors.iter().find(|(name, _)| name == "hlink")?.1
            } else {
                let color = set.value.as_ref()?;
                if color.alpha < 100_000 || unsure && set.from == Layer::TableStyle {
                    return None;
                }
                color.rgb
            };
            Some((ratio(color, base), color, &span.text))
        })
        .filter(|(ratio, ..)| *ratio < LOWEST)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(ratio, color, text)| Found {
            ratio,
            color,
            quote: super::quote(text),
        })
}

fn describe(found: &Found, base: Rgb) -> String {
    format!(
        "「{}」的字色 {} 压在底色 {base} 上，对比度约 {:.1}:1，不到 3:1，看不清：换深浅差得多的颜色。",
        found.quote, found.color, found.ratio
    )
}

fn ratio(a: Rgb, b: Rgb) -> f64 {
    let luminance = |Rgb(c): Rgb| {
        let [r, g, b] = c.map(|v| {
            let v = f64::from(v) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
