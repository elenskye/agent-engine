use super::{
    color::{self, ColorMap},
    *,
};
use crate::{Error, Result, pkg::Rel, xml::El};
use std::{cell::Cell, mem::size_of};

pub(crate) struct TextContext<'a> {
    pub theme: &'a Theme,
    pub map: &'a ColorMap,
    pub rels: &'a [Rel],
    pub pages: &'a [String],
    pub budget: &'a Cell<usize>,
}
impl TextContext<'_> {
    pub fn reserve(&self, bytes: usize) -> Result<()> {
        self.budget.set(
            self.budget
                .get()
                .checked_sub(bytes)
                .ok_or(Error::TooLarge)?,
        );
        Ok(())
    }
}
pub(crate) fn link(n: &El, ctx: &TextContext<'_>) -> Result<Option<Link>> {
    let action = n.attr("action").unwrap_or("");
    if action.contains("macro") || action.contains("program") {
        return Ok(Some(Link::Dead));
    }
    if let Some(rest) = action.strip_prefix("ppaction://hlinkshowjump?jump=") {
        ctx.reserve(rest.len())?;
        return Ok(Some(Link::Jump(rest.into())));
    }
    if let Some(rest) = action.strip_prefix("ppaction://customshow?") {
        let id = rest
            .trim_start_matches("id=")
            .split('&')
            .next()
            .unwrap_or("");
        ctx.reserve(id.len())?;
        return Ok(Some(Link::Show(id.into())));
    }
    let r = ctx
        .rels
        .iter()
        .find(|r| Some(r.id.as_str()) == n.attr("r:id"));
    if let Some(r) = r {
        if r.external {
            ctx.reserve(r.target.len())?;
            return Ok(Some(Link::Url(r.target.clone())));
        }
        if let Some(i) = ctx
            .pages
            .iter()
            .position(|p| p.eq_ignore_ascii_case(&r.target))
        {
            return Ok(Some(Link::Page(i + 1)));
        }
    }
    Ok(Some(Link::Dead))
}
type Chain<'a> = Vec<(&'a El, Layer)>;
fn get<T>(chain: &[(&El, Layer)], f: impl Fn(&El) -> Option<T>, default: T) -> Sourced<T> {
    chain
        .iter()
        .find_map(|(e, l)| f(e).map(|v| sourced(v, *l)))
        .unwrap_or_else(|| sourced(default, Layer::Default))
}
fn str_attr(e: &El, k: &str) -> Option<String> {
    e.attr(k).map(str::to_owned)
}
fn boolean(e: &El, k: &str) -> Option<bool> {
    e.attr(k).map(|v| matches!(v, "1" | "true" | "on"))
}
fn spacing(e: &El, k: &str) -> Option<Spacing> {
    let e = e.child(k)?;
    if let Some(v) = e.child("a:spcPct").and_then(|n| n.percent("val")) {
        Some(Spacing::Percent(v))
    } else {
        e.child("a:spcPts")
            .and_then(|n| n.val("val"))
            .map(Spacing::Points)
    }
}
fn bullet(e: &El) -> Option<Bullet> {
    for n in &e.children {
        match n.name.as_str() {
            "a:buNone" => return Some(Bullet::None),
            "a:buChar" => return Some(Bullet::Char(n.attr("char").unwrap_or("").into())),
            "a:buAutoNum" => {
                return Some(Bullet::Number {
                    style: n.attr("type").unwrap_or("").into(),
                    start: n.val("startAt").unwrap_or(1),
                });
            }
            "a:buBlip" => return Some(Bullet::Picture),
            _ => {}
        }
    }
    None
}
fn props(
    chain: &[(&El, Layer)],
    ctx: &TextContext<'_>,
    table_default: Option<(bool, &str)>,
    hole: bool,
) -> CharProps {
    let lang = chain.iter().find_map(|(e, _)| e.attr("lang"));
    let alt = chain.iter().find_map(|(e, _)| e.attr("altLang"));
    let script = lang
        .and_then(color::east_asian_script)
        .or_else(|| alt.and_then(color::east_asian_script));
    let font_prop = |kind: &str, code: &str| {
        let base = format!("+mn-{code}");
        let mut value = get(
            chain,
            |e| {
                if let Some(n) = e.child(kind).and_then(|n| n.attr("typeface")) {
                    return Some(color::font(n, ctx.theme, script));
                }
                let reference = if e.name == "a:fontRef" {
                    Some(e)
                } else {
                    e.child("a:fontRef")
                };
                let idx = reference?.attr("idx")?;
                let role = format!("+{}-{code}", if idx == "major" { "mj" } else { "mn" });
                Some(color::font(&role, ctx.theme, script))
            },
            if hole {
                let name = if code == "lt" { "Arial" } else { "" };
                Font {
                    role: None,
                    name: name.into(),
                }
            } else {
                color::font(&base, ctx.theme, script)
            },
        );
        if !hole && value.from == Layer::Default {
            value.from = Layer::Theme;
        }
        value
    };
    let mut bold = get(
        chain,
        |e| boolean(e, "b"),
        table_default.is_some_and(|v| v.0),
    );
    if table_default.is_some() && bold.from == Layer::Default {
        bold.from = Layer::TableStyle;
    }
    let mut italic = get(chain, |e| boolean(e, "i"), false);
    if table_default.is_some() && italic.from == Layer::Default {
        italic.from = Layer::TableStyle;
    }
    let mut col = get(
        chain,
        |e| {
            if let Some(fill) = e.child("a:solidFill") {
                return Some(color::solid(fill, ctx.theme, ctx.map));
            }
            if e.children.iter().any(|n| {
                matches!(
                    n.name.as_str(),
                    "a:noFill" | "a:gradFill" | "a:blipFill" | "a:pattFill"
                )
            }) {
                return Some(None);
            }
            if e.name == "a:fontRef" || e.name == "a:tcTxStyle" {
                return color::solid(e, ctx.theme, ctx.map).map(Some);
            }
            None
        },
        Some(if hole {
            Color {
                role: None,
                changes: vec![],
                rgb: Rgb([0, 0, 0]),
                alpha: 100_000,
            }
        } else {
            color::role_color(table_default.map_or("tx1", |v| v.1), ctx.theme, ctx.map)
        }),
    );
    if table_default.is_some() && col.from == Layer::Default {
        col.from = Layer::TableStyle;
    } else if !hole && col.from == Layer::Default {
        col.from = Layer::Theme;
    }
    CharProps {
        size: get(chain, |e| e.val("sz"), 1800),
        bold,
        italic,
        underline: get(chain, |e| str_attr(e, "u"), "none".into()),
        strike: get(chain, |e| str_attr(e, "strike"), "noStrike".into()),
        baseline: get(chain, |e| e.percent("baseline"), 0),
        caps: get(chain, |e| str_attr(e, "cap"), "none".into()),
        spacing: get(chain, |e| e.val("spc"), 0),
        color: col,
        latin: font_prop("a:latin", "lt"),
        ea: font_prop("a:ea", "ea"),
        cs: font_prop("a:cs", "cs"),
        lang: lang.map(str::to_owned),
    }
}
/// 一级的段落样式。`a:defPPr` 里写的 PowerPoint 不认（实测），不看。
fn level_chain<'a>(styles: &[(&'a El, Layer)], level: u8) -> Chain<'a> {
    let key = format!("a:lvl{}pPr", level + 1);
    let mut out = Vec::new();
    for &(s, l) in styles {
        if let Some(n) = s.child(&key) {
            out.push((n, l));
        }
    }
    out
}
pub(crate) struct TextStyles<'a> {
    pub bodies: Chain<'a>,
    pub lists: Chain<'a>,
    pub font_ref: Option<&'a El>,
    pub table: Chain<'a>,
    pub table_default: Option<(bool, &'a str)>,
}
fn char_chain<'a>(chain: &[(&'a El, Layer)], style: &TextStyles<'a>) -> Chain<'a> {
    let mut chars: Chain<'_> = chain
        .iter()
        .filter_map(|(e, l)| e.child("a:defRPr").map(|n| (n, *l)))
        .collect();
    // 表格的字号和字符样式分开；形状 fontRef 在演示文稿默认样式之前。
    let i = chars
        .iter()
        .position(|(_, l)| *l == Layer::Presentation || *l == Layer::MasterText)
        .unwrap_or(chars.len());
    if let Some(f) = style.font_ref {
        chars.insert(i, (f, Layer::ShapeStyle));
    }
    if !style.table.is_empty() || style.table_default.is_some() {
        chars.splice(i..i, style.table.iter().copied());
        // 母版 otherStyle 只提供字号。其余属性由表格样式或默认主题给。
    }
    chars
}
fn eval_props(
    chars: &[(&El, Layer)],
    r: Option<&El>,
    style: &TextStyles<'_>,
    ctx: &TextContext<'_>,
    hole: bool,
) -> CharProps {
    let mut c = Vec::new();
    if let Some(n) = r {
        c.push((n, Layer::Direct));
    }
    c.extend(chars.iter().copied());
    let mut result = props(&c, ctx, style.table_default, hole);
    if style.table_default.is_some() {
        let non_master: Vec<_> = c
            .iter()
            .copied()
            .filter(|(_, l)| !matches!(l, Layer::MasterText | Layer::Presentation))
            .collect();
        let size = result.size;
        result = props(&non_master, ctx, style.table_default, false);
        result.size = size;
    }
    result
}
fn props_bytes(props: &CharProps) -> usize {
    [&props.latin.value, &props.ea.value, &props.cs.value]
        .into_iter()
        .map(|f| f.name.len() + f.role.as_ref().map_or(0, String::len))
        .sum::<usize>()
        + props.color.value.as_ref().map_or(0, color::color_bytes)
        + props.underline.value.len()
        + props.strike.value.len()
        + props.caps.value.len()
        + props.lang.as_ref().map_or(0, String::len)
}
fn bullet_bytes(bullet: &Bullet) -> usize {
    match bullet {
        Bullet::Char(s) | Bullet::Number { style: s, .. } => s.len(),
        _ => 0,
    }
}
fn paragraph_style(chain: &[(&El, Layer)], props: CharProps) -> LevelStyle {
    LevelStyle {
        props,
        align: get(chain, |e| str_attr(e, "algn"), "l".into()),
        margin_left: get(chain, |e| e.val("marL"), 0),
        indent: get(chain, |e| e.val("indent"), 0),
        line: get(chain, |e| spacing(e, "a:lnSpc"), Spacing::Percent(100000)),
        before: get(chain, |e| spacing(e, "a:spcBef"), Spacing::Points(0)),
        after: get(chain, |e| spacing(e, "a:spcAft"), Spacing::Points(0)),
        bullet: get(chain, bullet, Bullet::None),
    }
}
pub(crate) fn levels(
    body: Option<&El>,
    style: &TextStyles<'_>,
    ctx: &TextContext<'_>,
) -> Result<Vec<LevelStyle>> {
    let lists = lists(body, style);
    let hole = has_hole(&lists, style);
    (0..9)
        .map(|level| {
            let chain = level_chain(&lists, level);
            let chars = char_chain(&chain, style);
            let level = paragraph_style(&chain, eval_props(&chars, None, style, ctx, hole));
            ctx.reserve(
                size_of::<LevelStyle>()
                    + props_bytes(&level.props)
                    + level.align.value.len()
                    + bullet_bytes(&level.bullet.value),
            )?;
            Ok(level)
        })
        .collect()
}
fn lists<'a>(body: Option<&'a El>, style: &TextStyles<'a>) -> Chain<'a> {
    body.and_then(|b| b.child("a:lstStyle"))
        .map(|n| (n, Layer::Shape))
        .into_iter()
        .chain(style.lists.iter().copied())
        .collect()
}
fn has_hole(lists: &[(&El, Layer)], style: &TextStyles<'_>) -> bool {
    // 最底下那层在、却没写字体和颜色时，PowerPoint 用 Arial 和纯黑。
    style.table_default.is_none()
        && lists
            .iter()
            .any(|(_, l)| matches!(l, Layer::MasterText | Layer::Presentation))
}
#[cfg(test)]
pub(crate) fn body(body: &El, style: &TextStyles<'_>, ctx: &TextContext<'_>) -> Result<TextBody> {
    body_cancel(body, style, ctx, None)
}
pub(crate) fn body_cancel(
    body: &El,
    style: &TextStyles<'_>,
    ctx: &TextContext<'_>,
    cancel: Option<&engine_core::Cancel>,
) -> Result<TextBody> {
    ctx.reserve(size_of::<TextBody>())?;
    let mut bodies = Vec::new();
    if let Some(n) = body.child("a:bodyPr") {
        bodies.push((n, Layer::Direct));
    }
    bodies.extend(style.bodies.iter().copied());
    let lists = lists(Some(body), style);
    let hole = has_hole(&lists, style);
    let paras = body
        .kids("a:p")
        .map(|p| -> Result<Para> {
            if let Some(c) = cancel {
                c.check()?;
            }
            ctx.reserve(size_of::<Para>())?;
            let direct = p.child("a:pPr");
            let level = direct.and_then(|e| e.val::<u8>("lvl")).unwrap_or(0).min(8);
            let mut chain = Vec::new();
            if let Some(n) = direct {
                chain.push((n, Layer::Direct));
            }
            chain.extend(level_chain(&lists, level));
            let chars = char_chain(&chain, style);
            let eval = |r| eval_props(&chars, r, style, ctx, hole);
            let mut spans: Vec<Span> = Vec::new();
            for r in &p.children {
                if let Some(c) = cancel {
                    c.check()?;
                }
                let (what, value) = match r.name.as_str() {
                    "a:r" => (
                        SpanKind::Text,
                        r.child("a:t").map(|n| n.text.clone()).unwrap_or_default(),
                    ),
                    "a:br" => (SpanKind::Break, "\n".into()),
                    "a:fld" => (
                        SpanKind::Field(r.attr("type").unwrap_or("").into()),
                        r.child("a:t").map(|n| n.text.clone()).unwrap_or_default(),
                    ),
                    "a14:m" | "m:oMath" | "m:oMathPara" => (
                        SpanKind::Math,
                        r.descendants()
                            .filter(|e| e.name == "m:t")
                            .map(|e| e.text.as_str())
                            .collect(),
                    ),
                    _ => continue,
                };
                let rp = r.child("a:rPr");
                let span = Span {
                    what,
                    text: value,
                    props: eval(rp),
                    link: rp
                        .and_then(|e| e.child("a:hlinkClick"))
                        .map(|e| link(e, ctx))
                        .transpose()?
                        .flatten(),
                };
                ctx.reserve(
                    size_of::<Span>()
                        + span.text.len()
                        + props_bytes(&span.props)
                        + match &span.what {
                            SpanKind::Field(s) => s.len(),
                            _ => 0,
                        },
                )?;
                if let Some(last) = spans.last_mut()
                    && span.what == SpanKind::Text
                    && last.what == span.what
                    && last.props == span.props
                    && last.link == span.link
                {
                    last.text.push_str(&span.text);
                    continue;
                }
                spans.push(span);
            }
            let LevelStyle {
                align,
                margin_left,
                indent,
                line,
                before,
                after,
                bullet,
                ..
            } = paragraph_style(&chain, eval(None));
            ctx.reserve(align.value.len() + bullet_bytes(&bullet.value))?;
            let mut tabs = Vec::new();
            for (pr, _) in &chain {
                if let Some(list) = pr.child("a:tabLst") {
                    ctx.reserve(list.children.len() * size_of::<(i64, String)>())?;
                    for tab in list.kids("a:tab") {
                        if let Some(pos) = tab.val("pos") {
                            tabs.push((pos, tab.attr("algn").unwrap_or("l").into()));
                        }
                    }
                    tabs.sort_by_key(|t| t.0);
                    break;
                }
            }
            Ok(Para {
                tabs,
                default_tab: chain
                    .iter()
                    .find_map(|(e, _)| e.val("defTabSz"))
                    .unwrap_or(914400),
                level,
                spans,
                align,
                margin_left,
                indent,
                line,
                before,
                after,
                bullet,
                end_size: p
                    .child("a:endParaRPr")
                    .and_then(|e| e.val("sz"))
                    .map(|v| sourced(v, Layer::Direct))
                    .unwrap_or_else(|| get(&chars, |e| e.val("sz"), 1800)),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let result = TextBody {
        paras,
        insets: [
            ("lIns", 91440),
            ("tIns", 45720),
            ("rIns", 91440),
            ("bIns", 45720),
        ]
        .map(|(k, d)| get(&bodies, |e| e.val(k), d)),
        anchor: get(&bodies, |e| str_attr(e, "anchor"), "t".into()),
        vertical: get(&bodies, |e| str_attr(e, "vert"), "horz".into()),
        wrap: get(&bodies, |e| e.attr("wrap").map(|v| v != "none"), true),
        column_gap: get(&bodies, |e| e.val("spcCol"), 0),
        columns: get(&bodies, |e| e.val("numCol"), 1),
        autofit: get(
            &bodies,
            |e| {
                if let Some(n) = e.child("a:normAutofit") {
                    Some(AutoFit::Shrink {
                        scale: n.percent("fontScale").unwrap_or(100000),
                        line_cut: n.percent("lnSpcReduction").unwrap_or(0),
                    })
                } else if e.child("a:spAutoFit").is_some() {
                    Some(AutoFit::Grow)
                } else if e.child("a:noAutofit").is_some() {
                    Some(AutoFit::None)
                } else {
                    None
                }
            },
            AutoFit::None,
        ),
    };
    ctx.reserve(result.anchor.value.len() + result.vertical.value.len())?;
    Ok(result)
}

#[cfg(test)]
mod f2_tests {
    use super::*;
    #[test]
    fn f2_text_body_checks_cancel_in_paragraph() {
        let body = crate::xml::parse(br#"<a:txBody xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:p><a:r><a:t>text</a:t></a:r></a:p></a:txBody>"#, &mut 100).unwrap();
        let theme = color::theme(None, String::new());
        let budget = Cell::new(10_000);
        let ctx = TextContext {
            theme: &theme,
            map: &ColorMap::new(),
            rels: &[],
            pages: &[],
            budget: &budget,
        };
        let style = TextStyles {
            bodies: vec![],
            lists: vec![],
            font_ref: None,
            table: vec![],
            table_default: None,
        };
        let cancel = engine_core::Cancel::new();
        cancel.cancel();
        assert!(matches!(
            body_cancel(&body, &style, &ctx, Some(&cancel)),
            Err(Error::Cancelled)
        ));
    }
}
