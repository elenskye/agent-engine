use super::{
    chart,
    color::{self, ColorMap},
    text::{self, TextContext, TextStyles},
    *,
};
use crate::Result;
use crate::{
    pkg::{Package, Rel},
    xml::El,
};
use engine_core::Cancel;
use std::{
    cell::Cell as BudgetCell,
    collections::{BTreeMap, HashSet},
};
pub(crate) fn tree(root: &El) -> Option<&El> {
    root.path(&["p:cSld", "p:spTree"])
}
fn nv(e: &El) -> Option<&El> {
    e.children.iter().find(|n| {
        (n.name.starts_with("p:nv") || n.name.starts_with("p14:nv"))
            && !matches!(n.name.as_str(), "p:nvPr" | "p14:nvPr")
    })
}
fn meta(e: &El) -> Option<&El> {
    nv(e)?
        .child("p:cNvPr")
        .or_else(|| nv(e)?.child("p14:cNvPr"))
}
fn name(e: &El) -> String {
    meta(e).and_then(|n| n.attr("name")).unwrap_or("").into()
}
pub(crate) fn slot(e: &El) -> Option<Slot> {
    let ph = nv(e)?.path(&["p:nvPr", "p:ph"])?;
    let kind = match ph.attr("type").unwrap_or("obj") {
        "title" => SlotKind::Title,
        "ctrTitle" => SlotKind::CenterTitle,
        "subTitle" => SlotKind::Subtitle,
        "body" => SlotKind::Body,
        "chart" => SlotKind::Chart,
        "tbl" => SlotKind::Table,
        "pic" => SlotKind::Picture,
        "clipArt" => SlotKind::ClipArt,
        "dgm" => SlotKind::Diagram,
        "media" => SlotKind::Media,
        "dt" => SlotKind::Date,
        "ftr" => SlotKind::Footer,
        "sldNum" => SlotKind::Number,
        "hdr" => SlotKind::Header,
        "sldImg" => SlotKind::SlideImage,
        _ => SlotKind::Object,
    };
    Some(Slot {
        levels: vec![],
        kind,
        idx: ph.val("idx").unwrap_or(0),
        layout_name: None,
    })
}
fn master_kind(kind: SlotKind) -> SlotKind {
    match kind {
        SlotKind::Title | SlotKind::CenterTitle => SlotKind::Title,
        SlotKind::Number | SlotKind::Date | SlotKind::Footer => kind,
        _ => SlotKind::Body,
    }
}
fn transform(e: &El) -> Option<&El> {
    e.child("p:xfrm")
        .or_else(|| e.path(&["p:spPr", "a:xfrm"]))
        .or_else(|| e.path(&["p:grpSpPr", "a:xfrm"]))
}
fn frame(e: &El, warnings: &mut Vec<String>) -> Option<Frame> {
    let t = transform(e)?;
    let off = t.child("a:off")?;
    let ext = t.child("a:ext")?;
    let width = ext.val::<i64>("cx").unwrap_or(0);
    let height = ext.val::<i64>("cy").unwrap_or(0);
    if width < 0 || height < 0 {
        warnings.push("元素宽高为负，按 0 处理".into());
    }
    Some(Frame {
        x: off.val("x").unwrap_or(0),
        y: off.val("y").unwrap_or(0),
        width: width.max(0),
        height: height.max(0),
        rotation: t.val::<i64>("rot").unwrap_or(0).rem_euclid(21600000),
        flip_h: t.flag("flipH"),
        flip_v: t.flag("flipV"),
    })
}
/// 组合里面的坐标系：`a:chOff` 和 `a:chExt`。
#[derive(Clone, Copy)]
pub(crate) struct Inner {
    pub origin: (f64, f64),
    pub extent: (f64, f64),
}
impl Inner {
    fn of(t: &El) -> Self {
        let pair = |name, x, y| {
            t.child(name).map_or((0., 0.), |n| {
                (n.val(x).unwrap_or(0.), n.val(y).unwrap_or(0.))
            })
        };
        Self {
            origin: pair("a:chOff", "x", "y"),
            extent: pair("a:chExt", "cx", "cy"),
        }
    }
}
/// 组合里的框换到页上，`g` 是这个组合在页上的框。几层组合从外往里一层层算，不能先把里面的合起来再套外层：
/// 中间一层转了斜角、外层横竖缩放不一样时两种算法差得出来，PowerPoint 画的是前一种。
pub(crate) fn onto_page(f: Frame, g: Frame, inner: Inner) -> Frame {
    let ((ox, oy), (ex, ey)) = (inner.origin, inner.extent);
    let sx = if ex <= 0.0 { 1.0 } else { g.width as f64 / ex };
    let sy = if ey <= 0.0 { 1.0 } else { g.height as f64 / ey };
    // 元素自己转得接近竖过来（45°–135°、225°–315°，含头不含尾）时，宽照竖向缩、高照横向缩；
    // 中心点照常换算。真 PowerPoint 就是这样算的（`tests/fixtures/eval`）。
    let (wx, hy) = if (2_700_000..8_100_000).contains(&(f.rotation % 10_800_000)) {
        (sy, sx)
    } else {
        (sx, sy)
    };
    let w = f.width as f64 * wx;
    let h = f.height as f64 * hy;
    let mut x = (f.x as f64 + f.width as f64 / 2.0 - ox) * sx - g.width as f64 / 2.0;
    let mut y = (f.y as f64 + f.height as f64 / 2.0 - oy) * sy - g.height as f64 / 2.0;
    if g.flip_h {
        x = -x;
    }
    if g.flip_v {
        y = -y;
    }
    let (sin, cos) = (g.rotation as f64 / 60000.0).to_radians().sin_cos();
    let turn = if g.flip_h ^ g.flip_v { -1 } else { 1 };
    Frame {
        x: (g.x as f64 + g.width as f64 / 2.0 + x * cos - y * sin - w / 2.0).round() as i64,
        y: (g.y as f64 + g.height as f64 / 2.0 + x * sin + y * cos - h / 2.0).round() as i64,
        width: w.round() as i64,
        height: h.round() as i64,
        rotation: (g.rotation + turn * f.rotation).rem_euclid(21600000),
        flip_h: f.flip_h ^ g.flip_h,
        flip_v: f.flip_v ^ g.flip_v,
    }
}
pub(crate) struct Eval<'a> {
    pub theme: &'a Theme,
    pub format: Option<&'a El>,
    pub theme_rels: &'a [Rel],
    pub master_rels: &'a [Rel],
    pub layout_rels: &'a [Rel],
    pub style_rels: &'a [Rel],
    pub cancel: Option<&'a Cancel>,
    pub map: &'a ColorMap,
    pub master: Option<&'a El>,
    pub layout: Option<&'a El>,
    pub presentation: &'a El,
    pub rels: &'a [Rel],
    pub pages: &'a [String],
    pub styles: Option<&'a El>,
    pub layer: Layer,
    pub budget: &'a BudgetCell<usize>,
}
impl Eval<'_> {
    fn layer_rels(&self, layer: Layer) -> &[Rel] {
        match layer {
            Layer::Master => self.master_rels,
            Layer::Layout => self.layout_rels,
            _ => self.rels,
        }
    }
    fn fill_ref(&self, node: &El) -> Result<Fill> {
        color::fill_ref(node, &self.text_context(), self.format, self.theme_rels)
    }
    pub fn background(&self, root: &El, layer: Layer) -> Result<Option<Sourced<Fill>>> {
        let Some(bg) = root.path(&["p:cSld", "p:bg"]) else {
            return Ok(None);
        };
        let value = if let Some(pr) = bg.child("p:bgPr") {
            color::fill_node(pr)
                .map(|n| color::fill(n, &self.text_context(), self.layer_rels(layer), None))
                .transpose()?
                .unwrap_or(Fill::Unknown)
        } else if let Some(reference) = bg
            .child("p:bgRef")
            .filter(|n| n.val::<u32>("idx").is_some_and(|i| i >= 1001))
        {
            self.fill_ref(reference)?
        } else {
            Fill::Unknown
        };
        Ok(Some(sourced(value, layer)))
    }
    pub fn check_cancel(&self) -> Result<()> {
        if let Some(c) = self.cancel {
            c.check()?;
        }
        Ok(())
    }

    pub fn text_context(&self) -> TextContext<'_> {
        TextContext {
            theme: self.theme,
            map: self.map,
            rels: self.rels,
            pages: self.pages,
            budget: self.budget,
        }
    }
}
pub(crate) fn elements(
    root: &El,
    eval: &Eval<'_>,
    pkg: &mut Package,
    warnings: &mut Vec<String>,
) -> Result<Vec<Element>> {
    Ok(tree(root)
        .map(|t| children(t, eval, pkg, warnings, &[], &mut HashSet::new(), None, None))
        .transpose()?
        .unwrap_or_default())
}
#[allow(clippy::too_many_arguments)]
fn children(
    root: &El,
    eval: &Eval<'_>,
    pkg: &mut Package,
    warnings: &mut Vec<String>,
    parent: &[u32],
    ids: &mut HashSet<u32>,
    group_fill: Option<&Sourced<Fill>>,
    outer: Option<(Frame, Inner)>,
) -> Result<Vec<Element>> {
    if parent.len() >= 64 {
        warnings.push("组合层次过深".into());
        return Ok(vec![]);
    }
    root.children
        .iter()
        .filter(|e| {
            matches!(
                e.name.as_str(),
                "p:sp"
                    | "p:cxnSp"
                    | "p:pic"
                    | "p:graphicFrame"
                    | "p:grpSp"
                    | "p:contentPart"
                    | "p14:contentPart"
                    | "am3d:model3d"
            ) || meta(e).is_some()
        })
        .map(|e| -> Result<Element> {
            eval.check_cancel()?;
            eval.text_context()
                .reserve(std::mem::size_of::<Element>())?;
            let meta = meta(e);
            let id = meta.and_then(|n| n.val::<u32>("id"));
            if id.is_none() || !ids.insert(id.unwrap_or(0)) {
                warnings.push("元素编号缺失或重复".into());
            }
            let mut path = parent.to_vec();
            path.push(id.unwrap_or(0));
            let mut slot = slot(e);
            let layout = slot.as_ref().and_then(|s| {
                eval.layout
                    .and_then(tree)?
                    .children
                    .iter()
                    .find(|n| self::slot(n).is_some_and(|p| p.idx == s.idx))
            });
            if let Some(s) = &mut slot {
                s.layout_name = layout.map(name);
            }
            let matched_kind = layout
                .and_then(self::slot)
                .or_else(|| slot.clone())
                .map(|s| s.kind);
            let master = if eval.layer == Layer::Layout || layout.is_some() {
                matched_kind.and_then(|k| {
                    let shapes = &eval.master.and_then(tree)?.children;
                    let kind = master_kind(k);
                    shapes
                        .iter()
                        .find(|n| self::slot(n).is_some_and(|p| p.kind == kind))
                        .or_else(|| {
                            if kind == SlotKind::Title {
                                shapes.iter().find(|n| {
                                    self::slot(n).is_some_and(|p| p.kind == SlotKind::CenterTitle)
                                })
                            } else {
                                None
                            }
                        })
                })
            } else {
                None
            };
            let inherited = [(e, Layer::Direct)]
                .into_iter()
                .chain(layout.map(|n| (n, Layer::Layout)))
                .chain(master.map(|n| (n, Layer::Master)))
                .collect::<Vec<_>>();
            let own = self::frame(e, warnings);
            let frame = inherited.iter().find_map(|(n, l)| {
                if *l == Layer::Direct {
                    own
                } else {
                    self::frame(n, warnings)
                }
                .map(|f| sourced(outer.map_or(f, |(g, inner)| onto_page(f, g, inner)), *l))
            });
            let ctx = eval.text_context();
            let mut bodies = Vec::new();
            let mut lists = Vec::new();
            for &(n, l) in inherited.iter().skip(1) {
                if let Some(b) = n.child("p:txBody") {
                    if let Some(p) = b.child("a:bodyPr") {
                        bodies.push((p, l));
                    }
                    if let Some(s) = b.child("a:lstStyle") {
                        lists.push((s, l));
                    }
                }
            }
            let key = match matched_kind {
                Some(SlotKind::Title | SlotKind::CenterTitle) => Some("p:titleStyle"),
                Some(SlotKind::Date | SlotKind::Footer | SlotKind::Number) | None => None,
                _ => Some("p:bodyStyle"),
            };
            // 标题、正文只到母版的 txStyles 为止，不再往下落到 defaultTextStyle（PowerPoint 实测）。
            let base = match key {
                Some(k) => eval
                    .master
                    .and_then(|m| m.path(&["p:txStyles", k]))
                    .map(|s| (s, Layer::MasterText)),
                None => eval
                    .presentation
                    .child("p:defaultTextStyle")
                    .map(|s| (s, Layer::Presentation)),
            };
            lists.extend(base);
            let style = TextStyles {
                bodies,
                lists,
                font_ref: e.path(&["p:style", "a:fontRef"]),
                table: vec![],
                table_default: None,
            };
            if eval.layer != Layer::Direct
                && let Some(s) = &mut slot
            {
                s.levels = text::levels(e.child("p:txBody"), &style, &ctx)?;
            }
            let text = e
                .child("p:txBody")
                .map(|b| text::body_cancel(b, &style, &ctx, eval.cancel))
                .transpose()?;
            let mut geometry_adjustments = BTreeMap::new();
            let geometry = inherited
                .iter()
                .find_map(|(n, l)| {
                    let sp = n.child("p:spPr")?;
                    if let Some(g) = sp.child("a:prstGeom")
                        && let Some(v) = g.attr("prst")
                    {
                        Some((sourced(v.into(), *l), g.child("a:avLst")))
                    } else if sp.child("a:custGeom").is_some() {
                        Some((sourced("custom".into(), *l), None))
                    } else {
                        None
                    }
                })
                .unwrap_or_else(|| (sourced("rect".into(), Layer::Default), None));
            if let Some(list) = geometry.1 {
                for gd in list.kids("a:gd") {
                    eval.check_cancel()?;
                    if let Some(name) = gd.attr("name")
                        && let Some(value) = gd.attr("fmla").and_then(|f| {
                            let mut words = f.split_whitespace();
                            if words.next()? != "val" {
                                return None;
                            }
                            let value = words.next()?.parse::<i64>().ok()?;
                            words.next().is_none().then_some(value)
                        })
                    {
                        ctx.reserve(name.len() + std::mem::size_of::<(String, i64)>())?;
                        geometry_adjustments.insert(name.to_owned(), value);
                    }
                }
            }
            let geometry = geometry.0;
            let mut fill = None;
            if let Some((f, layer)) = inherited.iter().find_map(|(n, l)| {
                let p = n.child("p:spPr").or_else(|| n.child("p:grpSpPr"))?;
                Some((color::fill_node(p)?, *l))
            }) {
                let value = if f.name == "a:grpFill" {
                    if let Some(g) = group_fill {
                        ctx.reserve(color::fill_bytes(&g.value))?;
                        g.value.clone()
                    } else {
                        Fill::None
                    }
                } else {
                    color::fill(f, &ctx, eval.layer_rels(layer), None)?
                };
                fill = Some(sourced(value, layer));
            } else if let Some(r) = inherited
                .iter()
                .find_map(|(n, _)| n.path(&["p:style", "a:fillRef"]))
            {
                fill = Some(sourced(eval.fill_ref(r)?, Layer::ShapeStyle));
            }
            let kind = match e.name.as_str() {
                "p:sp"
                    if nv(e)
                        .and_then(|n| n.child("p:cNvSpPr"))
                        .is_some_and(|n| n.flag("txBox")) =>
                {
                    Kind::TextBox
                }
                "p:sp" => Kind::Shape { geometry },
                "p:cxnSp" => {
                    let joint = |tag| {
                        let n = nv(e)?.path(&["p:cNvCxnSpPr", tag])?;
                        Some(Joint {
                            id: n.val("id")?,
                            site: n.val("idx")?,
                        })
                    };
                    Kind::Connector {
                        geometry,
                        start: joint("a:stCxn"),
                        end: joint("a:endCxn"),
                    }
                }
                "p:grpSp" => {
                    let mut around = outer;
                    if let (Some(_), Some(g), Some(t)) = (own, &frame, transform(e)) {
                        if t.child("a:chExt").is_some_and(|n| {
                            n.val::<i64>("cx").unwrap_or(0) < 0
                                || n.val::<i64>("cy").unwrap_or(0) < 0
                        }) {
                            warnings.push("组合内部宽高为负".into());
                        }
                        around = Some((g.value, Inner::of(t)));
                    }
                    let kids = children(
                        e,
                        eval,
                        pkg,
                        warnings,
                        &path,
                        ids,
                        fill.as_ref().or(group_fill),
                        around,
                    )?;
                    Kind::Group(kids)
                }
                "p:pic" => picture(e, eval.rels),
                "p:graphicFrame" => graphic(e, eval, pkg, warnings)?,
                "p:contentPart" | "p14:contentPart" => Kind::Ink,
                "am3d:model3d" => Kind::Model3d,
                _ => Kind::Unknown,
            };
            if let Kind::Picture(p) = &kind
                && [p.part.as_deref(), p.svg.as_deref()]
                    .into_iter()
                    .flatten()
                    .any(|part| !pkg.has(part))
            {
                warnings.push("图片部件缺失".into());
            }
            let result = Element {
                id: ElementId(path),
                name: name(e),
                alt: meta.and_then(|n| n.attr("descr")).map(str::to_owned),
                hidden: meta.is_some_and(|n| n.flag("hidden")),
                creation_id: meta
                    .and_then(|n| n.descendants().find(|n| n.name == "a16:creationId"))
                    .and_then(|n| n.attr("id"))
                    .filter(|s| s.chars().any(|c| c.is_ascii_hexdigit() && c != '0'))
                    .map(str::to_owned),
                slot,
                frame,
                own_frame: if parent.is_empty() { None } else { own },
                kind,
                geometry_adjustments,
                fill,
                text,
                link: meta
                    .and_then(|n| n.child("a:hlinkClick"))
                    .map(|n| text::link(n, &ctx))
                    .transpose()?
                    .flatten(),
                alternate: e.alternate
                    || if e.name == "p:grpSp" {
                        e.children
                            .iter()
                            .filter(|n| matches!(n.name.as_str(), "p:nvGrpSpPr" | "p:grpSpPr"))
                            .any(|n| n.descendants().any(|n| n.alternate))
                    } else {
                        e.descendants().any(|n| n.alternate)
                    },
            };
            ctx.reserve(
                result.name.len()
                    + result.alt.as_ref().map_or(0, String::len)
                    + result.creation_id.as_ref().map_or(0, String::len)
                    + result
                        .slot
                        .as_ref()
                        .and_then(|s| s.layout_name.as_ref())
                        .map_or(0, String::len)
                    + result.id.0.len() * std::mem::size_of::<u32>(),
            )?;
            ctx.reserve(match &result.kind {
                Kind::Shape { geometry } | Kind::Connector { geometry, .. } => geometry.value.len(),
                Kind::Picture(p) => {
                    p.part.as_ref().map_or(0, String::len) + p.svg.as_ref().map_or(0, String::len)
                }
                Kind::SmartArt(nodes) => nodes
                    .iter()
                    .map(|n| n.len() + std::mem::size_of::<String>())
                    .sum(),
                Kind::Embedded(id) => id.as_ref().map_or(0, String::len),
                _ => 0,
            })?;
            Ok(result)
        })
        .collect()
}
fn rel<'a>(rels: &'a [Rel], id: Option<&str>) -> Option<&'a Rel> {
    rels.iter().find(|r| Some(r.id.as_str()) == id)
}
fn picture(e: &El, rels: &[Rel]) -> Kind {
    if e.descendants().any(|n| n.name == "a:videoFile") {
        return Kind::Video;
    }
    if e.descendants().any(|n| {
        matches!(
            n.name.as_str(),
            "a:audioFile" | "a:wavAudioFile" | "p14:media"
        )
    }) {
        return Kind::Audio;
    }
    let blip = e.path(&["p:blipFill", "a:blip"]);
    let r = blip.and_then(|n| {
        rel(rels, n.attr("r:link"))
            .filter(|r| r.external)
            .or_else(|| rel(rels, n.attr("r:embed").or_else(|| n.attr("r:link"))))
    });
    let crop = e.path(&["p:blipFill", "a:srcRect"]);
    let svg = e
        .descendants()
        .find(|n| n.name == "asvg:svgBlip")
        .and_then(|n| rel(rels, n.attr("r:embed")))
        .filter(|r| !r.external)
        .map(|r| r.target.clone());
    Kind::Picture(Picture {
        part: r.filter(|r| !r.external).map(|r| r.target.clone()),
        svg,
        external: r.is_some_and(|r| r.external),
        crop: ["l", "t", "r", "b"].map(|k| crop.and_then(|n| n.percent(k)).unwrap_or(0)),
    })
}
fn graphic(e: &El, eval: &Eval<'_>, pkg: &mut Package, warnings: &mut Vec<String>) -> Result<Kind> {
    let Some(d) = e.path(&["a:graphic", "a:graphicData"]) else {
        return Ok(Kind::Unknown);
    };
    if let Some(t) = d.child("a:tbl") {
        return Ok(Kind::Table(table(t, eval, warnings)?));
    }
    if let Some(c) = d
        .children
        .iter()
        .find(|n| matches!(n.name.as_str(), "c:chart" | "cx:chart"))
    {
        return Ok(Kind::Chart(chart::read(
            rel(eval.rels, c.attr("r:id")),
            pkg,
            warnings,
            eval,
        )?));
    }
    if let Some(n) = d.child("dgm:relIds") {
        let data = match rel(eval.rels, n.attr("r:dm")).filter(|r| !r.external) {
            Some(r) => match pkg.xml(&r.target) {
                Ok(root) => Some(root),
                Err(crate::Error::Damaged(_)) => None,
                Err(e) => return Err(e),
            },
            None => None,
        };
        if data.is_none() {
            warnings.push("SmartArt 数据部件读不了".into());
        }
        return Ok(Kind::SmartArt(
            data.map(|r| {
                r.descendants()
                    .filter(|n| n.name == "dgm:pt" && n.attr("type") != Some("pres"))
                    .filter_map(|n| n.child("dgm:t"))
                    .map(|n| {
                        n.kids("a:p")
                            .map(|p| {
                                p.descendants()
                                    .filter(|n| matches!(n.name.as_str(), "a:t" | "a:br"))
                                    .map(|n| {
                                        if n.name == "a:br" {
                                            "\u{b}"
                                        } else {
                                            n.text.as_str()
                                        }
                                    })
                                    .collect::<String>()
                            })
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .collect()
            })
            .unwrap_or_default(),
        ));
    }
    if let Some(n) = d.descendants().find(|n| n.name == "p:oleObj") {
        return Ok(Kind::Embedded(n.attr("progId").map(str::to_owned)));
    }
    if d.descendants().any(|n| n.name.starts_with("am3d:")) {
        return Ok(Kind::Model3d);
    }
    Ok(Kind::Unknown)
}
fn table(t: &El, eval: &Eval<'_>, warnings: &mut Vec<String>) -> Result<Table> {
    let pr = t.child("a:tblPr");
    let style_id = pr
        .and_then(|n| n.child("a:tableStyleId"))
        .map(|n| n.text.clone())
        .filter(|s| !s.is_empty());
    let own = style_id.as_ref().and_then(|id| {
        eval.styles?.kids("a:tblStyle").find(|n| {
            n.attr("styleId")
                .is_some_and(|s| s.eq_ignore_ascii_case(id))
        })
    });
    let builtin = style_id
        .as_ref()
        .is_some_and(|s| s.eq_ignore_ascii_case("{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}"));
    let columns: Vec<i64> = t
        .child("a:tblGrid")
        .map(|g| {
            g.kids("a:gridCol")
                .map(|n| n.val("w").unwrap_or(0))
                .collect()
        })
        .unwrap_or_default();
    let column_ids: Vec<Option<String>> = t
        .child("a:tblGrid")
        .map(|g| {
            let id = |n: &El| {
                let id = n.descendants().find(|n| n.name == "a16:colId")?;
                id.attr("val").map(str::to_owned)
            };
            g.kids("a:gridCol").map(id).collect()
        })
        .unwrap_or_default();
    let rows: Vec<_> = t.kids("a:tr").collect();
    let flag = |k| pr.is_some_and(|n| n.flag(k));
    let ctx = eval.text_context();
    let row_count = rows.len();
    ctx.reserve(
        style_id.as_ref().map_or(0, String::len)
            + columns.len() * std::mem::size_of::<(i64, Option<String>)>()
            + column_ids.iter().flatten().map(String::len).sum::<usize>(),
    )?;
    let rows = rows
        .into_iter()
        .enumerate()
        .map(|(i, r)| -> Result<Row> {
            eval.check_cancel()?;
            ctx.reserve(std::mem::size_of::<Row>())?;
            let cells: Vec<_> = r.kids("a:tc").collect();
            let count = cells.len();
            let row = Row {
                height: r.val("h").unwrap_or(0),
                id: r
                    .descendants()
                    .find(|n| n.name == "a16:rowId")
                    .and_then(|n| n.attr("val"))
                    .map(str::to_owned),
                cells: cells
                    .into_iter()
                    .enumerate()
                    .map(|(j, c)| -> Result<Cell> {
                        eval.check_cancel()?;
                        let first_r = i == 0 && flag("firstRow");
                        let last_r = i + 1 == row_count && flag("lastRow");
                        let first_c = j == 0 && flag("firstCol");
                        let last_c = j + 1 == count && flag("lastCol");
                        let mut part = vec![];
                        let mut fill = None;
                        for (active, key) in [
                            (first_r && first_c, "a:nwCell"),
                            (first_r && last_c, "a:neCell"),
                            (last_r && first_c, "a:swCell"),
                            (last_r && last_c, "a:seCell"),
                            (first_r, "a:firstRow"),
                            (last_r, "a:lastRow"),
                            (first_c, "a:firstCol"),
                            (last_c, "a:lastCol"),
                            (
                                flag("bandRow") && !first_r && !last_r,
                                if i.saturating_sub(usize::from(flag("firstRow"))) % 2 == 0 {
                                    "a:band1H"
                                } else {
                                    "a:band2H"
                                },
                            ),
                            (
                                flag("bandCol") && !first_c && !last_c,
                                if j.saturating_sub(usize::from(flag("firstCol"))) % 2 == 0 {
                                    "a:band1V"
                                } else {
                                    "a:band2V"
                                },
                            ),
                            (true, "a:wholeTbl"),
                        ] {
                            if !active {
                                continue;
                            }
                            if let Some(n) = own.and_then(|s| s.child(key)) {
                                if let Some(tx) = n.child("a:tcTxStyle") {
                                    part.push((tx, Layer::TableStyle));
                                }
                                if fill.is_none()
                                    && let Some(pr) = n.child("a:tcStyle")
                                {
                                    let value = if let Some(f) =
                                        pr.child("a:fill").and_then(color::fill_node)
                                    {
                                        Some(color::fill(f, &ctx, eval.style_rels, None)?)
                                    } else if let Some(r) = pr.child("a:fillRef") {
                                        Some(eval.fill_ref(r)?)
                                    } else {
                                        None
                                    };
                                    fill = value.map(|v| sourced(v, Layer::TableStyle));
                                }
                            } else if own.is_none() && builtin && fill.is_none() {
                                // Medium Style 2 – Accent 1 的样式定义。
                                let tint = match key {
                                    "a:firstRow" | "a:lastRow" | "a:firstCol" | "a:lastCol" => {
                                        Some(100000)
                                    }
                                    "a:band1H" | "a:band1V" => Some(40000),
                                    "a:wholeTbl" => Some(20000),
                                    _ => None,
                                };
                                if let Some(tint) = tint {
                                    let mut c = color::role_color("accent1", eval.theme, eval.map);
                                    if tint != 100000 {
                                        c.changes.push(("tint".into(), tint));
                                        c.rgb = color::tint(c.rgb, tint);
                                    }
                                    ctx.reserve(color::color_bytes(&c))?;
                                    fill = Some(sourced(Fill::Solid(c), Layer::TableStyle));
                                }
                            }
                        }
                        let lists = eval
                            .master
                            .and_then(|e| e.path(&["p:txStyles", "p:otherStyle"]))
                            .map(|e| vec![(e, Layer::MasterText)])
                            .unwrap_or_default();
                        let style = TextStyles {
                            bodies: vec![],
                            lists,
                            font_ref: None,
                            table: part,
                            table_default: Some((
                                builtin && (first_r || last_r || first_c || last_c),
                                if builtin && first_r { "lt1" } else { "dk1" },
                            )),
                        };
                        let pr = c.child("a:tcPr");
                        let fill = if let Some(f) = pr.and_then(color::fill_node) {
                            Some(sourced(
                                color::fill(f, &ctx, eval.rels, None)?,
                                Layer::Direct,
                            ))
                        } else {
                            fill
                        };
                        let col_span = c.val::<u32>("gridSpan").unwrap_or(1).max(1);
                        let row_span = c.val::<u32>("rowSpan").unwrap_or(1).max(1);
                        let max_cols = if columns.is_empty() {
                            count
                        } else {
                            columns.len()
                        }
                        .saturating_sub(j)
                        .max(1) as u32;
                        let max_rows = (row_count - i) as u32;
                        if col_span > max_cols || row_span > max_rows {
                            warnings.push("合并跨度越出表格，已截到表格边".into());
                        }
                        let anchor: Sourced<String> = pr
                            .and_then(|n| n.attr("anchor"))
                            .map(|v| sourced(v.into(), Layer::Direct))
                            .unwrap_or_else(|| sourced("t".into(), Layer::Default));
                        ctx.reserve(std::mem::size_of::<Cell>() + anchor.value.len())?;
                        Ok(Cell {
                            text: text::body_cancel(
                                c.child("a:txBody").unwrap_or(c),
                                &style,
                                &ctx,
                                eval.cancel,
                            )?,
                            col_span: col_span.min(max_cols),
                            row_span: row_span.min(max_rows),
                            fill,
                            insets: [
                                ("marL", 91440),
                                ("marT", 45720),
                                ("marR", 91440),
                                ("marB", 45720),
                            ]
                            .map(|(k, v)| {
                                pr.and_then(|n| n.val(k))
                                    .map(|v| sourced(v, Layer::Direct))
                                    .unwrap_or_else(|| sourced(v, Layer::Default))
                            }),
                            anchor,
                            covered: c.flag("hMerge") || c.flag("vMerge"),
                        })
                    })
                    .collect::<Result<Vec<_>>>()?,
            };
            ctx.reserve(row.id.as_ref().map_or(0, String::len))?;
            Ok(row)
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Table {
        columns,
        column_ids,
        rows,
        style_known: style_id.is_none() || own.is_some() || builtin,
        style_id,
    })
}
