//! 改字段：在原来的节点上只动那个属性或孩子。
use super::*;
use crate::edit::{
    object::{Fit, ShapeKind, xfrm},
    patch::{Patch, declare, inside, kids, qualify},
    picture::{self, Shape, fit, sideways, svg_ext, upright},
    place::{self, Rect},
    retext::{Ask, Style, retext},
    text::{Align, Paint},
};
use crate::model::{Inner, SlotKind};

pub(in crate::edit) struct Xml<'a> {
    pub text: &'a str,
    pub patches: Vec<Patch>,
    children: BTreeMap<(usize, usize), Vec<(usize, String)>>,
    empty_names: BTreeMap<usize, String>,
}
impl<'a> Xml<'a> {
    pub fn new(text: &'a str) -> Self {
        Self {
            text,
            patches: vec![],
            children: BTreeMap::new(),
            empty_names: BTreeMap::new(),
        }
    }
    pub fn attr(&mut self, n: Node<'_, '_>, key: &str, value: Option<&str>) {
        self.patches.extend(set_attr(self.text, n, key, value));
    }
    pub fn replace(&mut self, n: Node<'_, '_>, xml: String) {
        if self.text[n.range()] != xml {
            self.patches.push((n.range(), xml));
        }
    }
    pub fn child(&mut self, parent: Node<'_, '_>, before: Option<Node<'_, '_>>, xml: String) {
        if xml.is_empty() {
            return;
        }
        let t = tag(self.text, parent);
        let name = xml[1..].split([' ', '/', '>']).next().unwrap_or_default();
        let rank = child_rank(parent, name.rsplit(':').next().unwrap_or_default());
        let range = if t.empty {
            self.empty_names.insert(t.end, self.text[t.name].into());
            t.end - 2..t.end
        } else {
            let before = if let Some(rank) = rank {
                let next = parent.children().find(|n| {
                    matches!(n.tag_name().namespace(), Some(A | P))
                        && child_rank(parent, n.tag_name().name()).is_some_and(|v| v > rank)
                });
                // 重复元素（表格的行等）可以指定插在同一等级的哪一个前面。
                before
                    .filter(|n| child_rank(parent, n.tag_name().name()) == Some(rank))
                    .or(next)
            } else {
                before
            };
            let at = before.map_or_else(|| close(self.text, parent), |n| n.range().start);
            at..at
        };
        self.children
            .entry((range.start, range.end))
            .or_default()
            .push((rank.unwrap_or(0), xml));
    }
    pub fn finish(mut self) -> Vec<Patch> {
        for ((start, end), mut children) in self.children {
            children.sort_by_key(|(rank, _)| *rank);
            let xml: String = children.into_iter().map(|(_, xml)| xml).collect();
            let xml = if let Some(name) = self.empty_names.get(&end).filter(|_| start != end) {
                format!(">{xml}</{name}>")
            } else {
                xml
            };
            self.patches.push((start..end, xml));
        }
        self.patches
    }
}

// 选择组里的各项占同一个位置，新增节点在同一个插入点也得按 Schema 排。
fn child_rank(parent: Node<'_, '_>, name: &str) -> Option<usize> {
    let order: &[&[&str]] = match (parent.tag_name().namespace(), parent.tag_name().name()) {
        (Some(P), "spPr") => &[
            &["xfrm"],
            &["prstGeom", "custGeom"],
            FILLS,
            &["ln"],
            &["effectLst", "effectDag"],
            &["scene3d"],
            &["sp3d"],
            &["extLst"],
        ],
        (Some(P), "grpSpPr") => &[
            &["xfrm"],
            FILLS,
            &["effectLst", "effectDag"],
            &["scene3d"],
            &["extLst"],
        ],
        (Some(P), "nvPr") => &[
            &["ph"],
            &[
                "audioCd",
                "wavAudioFile",
                "audioFile",
                "videoFile",
                "quickTimeFile",
            ],
            &["custDataLst"],
            &["extLst"],
        ],
        (Some(A), "tblPr") => &[
            FILLS,
            &["effectLst", "effectDag"],
            &["tableStyle", "tableStyleId"],
            &["extLst"],
        ],
        (Some(A), "tcPr") => &[
            &["lnL"],
            &["lnR"],
            &["lnT"],
            &["lnB"],
            &["lnTlToBr"],
            &["lnBlToTr"],
            &["cell3D"],
            FILLS,
            &["extLst"],
        ],
        (Some(A), "bodyPr") => &[
            &["prstTxWarp"],
            &["noAutofit", "normAutofit", "spAutoFit"],
            &["scene3d"],
            &["sp3d", "flatTx"],
            &["extLst"],
        ],
        (Some(A), "rPr" | "defRPr" | "endParaRPr") => &[
            &["ln"],
            FILLS,
            &["effectLst", "effectDag"],
            &["highlight"],
            &["uLnTx", "uLn"],
            &["uFillTx", "uFill"],
            &["latin"],
            &["ea"],
            &["cs"],
            &["sym"],
            &["hlinkClick"],
            &["hlinkMouseOver"],
            &["rtl"],
            &["extLst"],
        ],
        (Some(A), "ln") => &[
            FILLS,
            &["prstDash", "custDash"],
            &["round", "bevel", "miter"],
            &["headEnd"],
            &["tailEnd"],
            &["extLst"],
        ],
        (Some(P | A), "blipFill") => &[&["blip"], &["srcRect"], &["tile", "stretch"]],
        (Some(A), "p") => &[&["pPr"], &["r", "br", "fld"], &["endParaRPr"]],
        (Some(A), "r" | "br") => &[&["rPr"], &["t"]],
        (Some(A), "fld") => &[&["rPr"], &["pPr"], &["t"]],
        (Some(A), "tbl") => &[&["tblPr"], &["tblGrid"], &["tr"], &["extLst"]],
        (Some(A), "tblGrid") => &[&["gridCol"], &["extLst"]],
        (Some(A), "tr") => &[&["tc"], &["extLst"]],
        (Some(A), "tc") => &[&["txBody"], &["tcPr"], &["extLst"]],
        _ => return None,
    };
    order.iter().position(|group| group.contains(&name))
}

fn axml(xml: &str) -> String {
    let at = xml.find([' ', '>', '/']).unwrap_or(xml.len());
    format!("{} xmlns:a=\"{A}\"{}", &xml[..at], &xml[at..])
}
fn props<'a, 'i>(n: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    kid(n, P, "spPr").or_else(|| kid(n, P, "grpSpPr"))
}
fn transform<'a, 'i>(n: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    kid(n, P, "xfrm").or_else(|| props(n).and_then(|n| kid(n, A, "xfrm")))
}
fn rect(f: Frame) -> Rect {
    Rect {
        x: f.x,
        y: f.y,
        w: f.width,
        h: f.height,
    }
}
pub(super) fn geom(e: &Element) -> &str {
    match &e.kind {
        Kind::Shape { geometry } | Kind::Connector { geometry, .. } => &geometry.value,
        _ => "rect",
    }
}

/// 组合里面的坐标系，从原文取；没有的当 0，和读取一样。
pub(super) fn inner(doc: &roxmltree::Document<'_>, group: &ElementId) -> Result<Inner, Reason> {
    let t = transform(node(doc, group)?).ok_or_else(missing)?;
    let pair = |name, keys: [&str; 2]| {
        let [a, b] = keys.map(|k| {
            kid(t, A, name)
                .and_then(|n| n.attribute(k)?.trim().parse().ok())
                .unwrap_or(0.)
        });
        (a, b)
    };
    Ok(Inner {
        origin: pair("chOff", ["x", "y"]),
        extent: pair("chExt", ["cx", "cy"]),
    })
}

/// 页上的框换回写在文件里的局部框。元素在页上的位置只看它所在的组合在页上的框，退一层就够。
pub(in crate::edit) fn local_frame(
    page: &Page,
    doc: &roxmltree::Document<'_>,
    id: &ElementId,
    f: Frame,
) -> Result<Frame, Reason> {
    Ok(local_frame_scale(page, doc, id, f)?.0)
}

/// 另交回高度的换算比例：页上的高乘它是局部的高。
pub(super) fn local_frame_scale(
    page: &Page,
    doc: &roxmltree::Document<'_>,
    id: &ElementId,
    f: Frame,
) -> Result<(Frame, f64), Reason> {
    let Some(depth) = id.0.len().checked_sub(1).filter(|n| *n > 0) else {
        return Ok((f, 1.));
    };
    let group = ElementId(id.0[..depth].to_vec());
    let g = page
        .find(&group)
        .and_then(|g| g.frame.as_ref())
        .ok_or_else(missing)?
        .value;
    let Inner { origin, extent } = inner(doc, &group)?;
    let (sx, sy) = (extent.0 / g.width as f64, extent.1 / g.height as f64);
    if !sx.is_finite() || !sy.is_finite() || sx <= 0. || sy <= 0. {
        return Err(refused("组合没有有效的坐标范围"));
    }
    let (sin, cos) = (g.rotation as f64 / 60000.).to_radians().sin_cos();
    let dx = f.x as f64 + f.width as f64 / 2. - g.x as f64 - g.width as f64 / 2.;
    let dy = f.y as f64 + f.height as f64 / 2. - g.y as f64 - g.height as f64 / 2.;
    let x = (dx * cos + dy * sin) * if g.flip_h { -1. } else { 1. };
    let y = (-dx * sin + dy * cos) * if g.flip_v { -1. } else { 1. };
    let turn = if g.flip_h ^ g.flip_v { -1 } else { 1 };
    let rotation = ((f.rotation - g.rotation) * turn).rem_euclid(21600000);
    let (wx, hy) = if (2_700_000..8_100_000).contains(&(rotation % 10_800_000)) {
        (sy, sx)
    } else {
        (sx, sy)
    };
    let w = f.width as f64 * wx;
    let h = f.height as f64 * hy;
    let local = Frame {
        x: ((x + g.width as f64 / 2.) * sx + origin.0 - w / 2.).round() as i64,
        y: ((y + g.height as f64 / 2.) * sy + origin.1 - h / 2.).round() as i64,
        width: w.round() as i64,
        height: h.round() as i64,
        rotation,
        flip_h: f.flip_h ^ g.flip_h,
        flip_v: f.flip_v ^ g.flip_v,
    };
    Ok((local, hy))
}

pub(in crate::edit) fn frame_patch(
    x: &mut Xml<'_>,
    n: Node<'_, '_>,
    f: Frame,
    reset: bool,
) -> Result<(), Reason> {
    if let Some(t) = transform(n) {
        if reset && !n.has_tag_name((P, "graphicFrame")) {
            x.replace(t, String::new());
            return Ok(());
        }
        let (off, ext) = (
            kid(t, A, "off").ok_or_else(missing)?,
            kid(t, A, "ext").ok_or_else(missing)?,
        );
        for (node, k, v) in [
            (off, "x", f.x),
            (off, "y", f.y),
            (ext, "cx", f.width),
            (ext, "cy", f.height),
        ] {
            if node.attribute(k).and_then(|s| s.parse::<i64>().ok()) != Some(v) {
                x.attr(node, k, Some(&v.to_string()));
            }
        }
        if t.attribute("rot")
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0)
            .rem_euclid(21600000)
            != f.rotation
        {
            x.attr(t, "rot", Some(&f.rotation.to_string()));
        }
        for (key, on) in [("flipH", f.flip_h), ("flipV", f.flip_v)] {
            if t.attribute(key).is_some_and(|v| matches!(v, "1" | "true")) != on {
                x.attr(t, key, Some(if on { "1" } else { "0" }));
            }
        }
    } else if !reset {
        let p = props(n).ok_or_else(missing)?;
        x.child(
            p,
            p.children().find(|n| n.is_element()),
            declared(&xfrm("a", &f)),
        );
    }
    Ok(())
}

const FILLS: &[&str] = &[
    "noFill",
    "solidFill",
    "gradFill",
    "blipFill",
    "pattFill",
    "grpFill",
];
fn fill(x: &mut Xml<'_>, n: Node<'_, '_>, paint: &str, before: &[&str]) -> Result<(), Reason> {
    let xml = match paint.trim() {
        "" => String::new(),
        "none" => axml("<a:noFill/>"),
        v => axml(
            &Paint::parse(v)
                .ok_or_else(|| bad(format!("颜色「{v}」不认得")))?
                .xml(),
        ),
    };
    let mut old = n
        .children()
        .filter(|c| c.tag_name().namespace() == Some(A) && FILLS.contains(&c.tag_name().name()));
    if let Some(c) = old.next() {
        x.replace(c, xml);
        for c in old {
            x.replace(c, String::new());
        }
    } else {
        x.child(
            n,
            n.children().find(|c| {
                c.tag_name().namespace() == Some(A) && before.contains(&c.tag_name().name())
            }),
            xml,
        );
    }
    Ok(())
}

pub(super) fn format_text(x: &mut Xml<'_>, body: Node<'_, '_>, o: &Object) -> Result<(), Reason> {
    let size = o
        .font_size
        .map(|v| {
            if v == 0. || (1. ..=400.).contains(&v) {
                Ok((v * 100.).round() as u32)
            } else {
                Err(bad("font_size 要在 1 到 400，或 0"))
            }
        })
        .transpose()?;
    if o.color.as_deref() == Some("none") {
        return Err(bad("color 要写颜色或空字符串"));
    }
    let align = o.align.map(|a| match a {
        Align::Left => "l",
        Align::Center => "ctr",
        Align::Right => "r",
    });
    for p in kids(body, A, "p") {
        if let Some(a) = align {
            if let Some(pr) = kid(p, A, "pPr") {
                x.attr(pr, "algn", Some(a));
            } else {
                x.child(
                    p,
                    p.children().find(|n| n.is_element()),
                    axml(&format!("<a:pPr algn=\"{a}\"/>")),
                );
            }
        }
        if size.is_none() && o.color.is_none() {
            continue;
        }
        let color = o.color.as_deref();
        let new_pr = |name: &str| -> Result<String, Reason> {
            let sz = size
                .filter(|v| *v != 0)
                .map_or(String::new(), |v| format!(" sz=\"{v}\""));
            let clr = color
                .filter(|v| !v.is_empty())
                .map(|v| Paint::parse(v).ok_or_else(|| bad(format!("颜色「{v}」不认得"))))
                .transpose()?
                .map_or(String::new(), |p| p.xml());
            Ok(axml(&format!("<a:{name}{sz}>{clr}</a:{name}>")))
        };
        for run in p.children().filter(|n| {
            n.tag_name().namespace() == Some(A)
                && matches!(n.tag_name().name(), "r" | "br" | "fld" | "endParaRPr")
        }) {
            let pr = if run.has_tag_name((A, "endParaRPr")) {
                Some(run)
            } else {
                kid(run, A, "rPr")
            };
            if let Some(pr) = pr {
                apply_pr(x, pr, size, color)?;
            } else if size.is_some_and(|v| v > 0) || color.is_some_and(|c| !c.is_empty()) {
                x.child(run, run.children().find(|n| n.is_element()), new_pr("rPr")?);
            }
        }
        if let Some(pr) = kid(p, A, "pPr").and_then(|p| kid(p, A, "defRPr")) {
            apply_pr(x, pr, size, color)?;
        }
        if kid(p, A, "endParaRPr").is_none()
            && (size.is_some_and(|v| v > 0) || color.is_some_and(|c| !c.is_empty()))
        {
            x.child(p, None, new_pr("endParaRPr")?);
        }
    }
    Ok(())
}

fn apply_pr(
    x: &mut Xml<'_>,
    pr: Node<'_, '_>,
    size: Option<u32>,
    color: Option<&str>,
) -> Result<(), Reason> {
    if let Some(size) = size {
        x.attr(pr, "sz", (size != 0).then(|| size.to_string()).as_deref());
    }
    if let Some(c) = color {
        fill(
            x,
            pr,
            c,
            &[
                "effectLst",
                "effectDag",
                "highlight",
                "uLnTx",
                "uLn",
                "uFillTx",
                "uFill",
                "latin",
                "ea",
                "cs",
                "sym",
                "hlinkClick",
                "hlinkMouseOver",
                "rtl",
                "extLst",
            ],
        )?;
    }
    Ok(())
}

fn crop(x: &mut Xml<'_>, n: Node<'_, '_>, v: [i64; 4]) -> Result<(), Reason> {
    let b = kid(n, P, "blipFill").ok_or_else(missing)?;
    let xml = if v == [0; 4] {
        String::new()
    } else {
        axml(&format!(
            "<a:srcRect l=\"{}\" t=\"{}\" r=\"{}\" b=\"{}\"/>",
            v[0], v[1], v[2], v[3]
        ))
    };
    if let Some(old) = kid(b, A, "srcRect") {
        x.replace(old, xml);
    } else {
        x.child(b, kid(b, A, "stretch").or_else(|| kid(b, A, "tile")), xml);
    }
    Ok(())
}

/// 这张图存着的样子；不是图、外链的、认不出的是 `None`。
pub(super) fn stored_shape(s: &mut Session, e: &Element) -> Option<Shape> {
    let Kind::Picture(p) = &e.kind else {
        return None;
    };
    let bytes = s.package.media(p.part.as_ref()?).ok()?;
    picture::stored(&bytes).ok()
}

/// `a:blip` 里挂矢量的扩展换成 `ext`；空的就去掉，扩展清单因此空了也去掉。
fn vector(x: &mut Xml<'_>, blip: Node<'_, '_>, ext: String) {
    let text = x.text;
    let list = kid(blip, A, "extLst");
    let mut old: Vec<_> = blip
        .descendants()
        .filter(|n| n.tag_name().name() == "svgBlip")
        .map(|n| {
            n.parent()
                .filter(|n| n.has_tag_name((A, "ext")))
                .unwrap_or(n)
        })
        .collect();
    old.dedup();
    if !old.is_empty() {
        let bare = list.filter(|list| {
            list.children()
                .filter(Node::is_element)
                .all(|n| old.contains(&n))
        });
        if ext.is_empty()
            && let Some(list) = bare
        {
            x.replace(list, ext);
            return;
        }
        for (i, n) in old.into_iter().enumerate() {
            x.replace(n, if i == 0 { ext.clone() } else { String::new() });
        }
    } else if !ext.is_empty() {
        x.patches.push(match list {
            Some(list) => inside(text, list, false, ext),
            None => {
                let list = declare(blip, &[("a", A)], &format!("<a:extLst>{ext}</a:extLst>"));
                inside(text, blip, false, list)
            }
        });
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn apply(
    s: &mut Session,
    page: usize,
    i: usize,
    e: &Element,
    n: Node<'_, '_>,
    text: &str,
    canvas: &Canvas<'_>,
    o: &Object,
    raw: &Map<String, Value>,
    media: &mut Media<'_>,
) -> Result<Option<Frame>, Reason> {
    let source = s.source.clone();
    let old = &source.deck().pages[page];
    let part = &old.part;
    let tx = e.text.is_some() || matches!(e.kind, Kind::Table(_));
    let shape = matches!(e.kind, Kind::Shape { .. } | Kind::TextBox);
    let picture = matches!(e.kind, Kind::Picture(_));
    let connector = matches!(e.kind, Kind::Connector { .. });
    let table = matches!(e.kind, Kind::Table(_));
    let for_alt = o
        .picture
        .as_ref()
        .is_some_and(|p| p.src.is_none() && p.fit.is_none() && p.alt.is_some());
    for (field, on, allowed) in [
        ("text", o.text.is_some(), e.text.is_some()),
        ("font_size", o.font_size.is_some(), tx),
        ("color", o.color.is_some(), tx),
        ("align", o.align.is_some(), tx),
        ("fill", o.fill.is_some(), shape),
        (
            "outline",
            o.outline.is_some(),
            shape || picture || connector,
        ),
        (
            "shape",
            o.shape.is_some(),
            matches!(e.kind, Kind::Shape { .. }) || connector,
        ),
        ("link", o.link.is_some(), false),
        ("table", o.table.is_some(), table),
        ("picture", o.picture.is_some(), picture || for_alt),
    ] {
        if on && !allowed {
            return Err(bad(format!("[{}] 是{}，没有 {field}", e.id, kind_name(e))));
        }
    }
    if [o.fill.as_deref(), o.outline.as_deref()]
        .into_iter()
        .flatten()
        .any(|v| v.trim().is_empty())
    {
        return Err(bad("fill、outline 要写颜色或 none"));
    }
    let mut x = Xml::new(text);
    let meta = meta(n)?;
    if let Some(name) = &o.name {
        let name = name.trim();
        if name.is_empty()
            || name
                .chars()
                .any(|c| c.is_control() || !super::super::allowed(c))
        {
            return Err(bad("name 不能为空或有控制字符"));
        }
        if old
            .walk()
            .any(|other| other.id != e.id && other.name == name)
        {
            return Err(bad(format!("名字「{name}」同一页里不能重")));
        }
        x.attr(meta, "name", Some(name));
    }
    if let Some(alt) = o.picture.as_ref().and_then(|p| p.alt.as_deref()) {
        x.attr(meta, "descr", Some(alt));
    }
    let positioned = o.area.is_some() || o.box_.is_some() || o.grid.is_some();
    let old_frame = e.frame.as_ref().map(|f| f.value);
    let mut frame = old_frame.unwrap_or_default();
    let mut reset = false;
    if positioned {
        let mut b = Board::new(canvas, page + 1);
        let pos = b.place(o, connector).map_err(|(k, w)| Reason::new(k, w))?;
        reset = pos.slot.is_some_and(|at| {
            e.slot
                .as_ref()
                .is_some_and(|slot| slot.idx == canvas.slots[at].idx)
        }) && o.rotate.is_none();
        let f = pos.rect.frame(pos.rotation);
        frame = Frame {
            rotation: if o.rotate.is_some() || o.area.is_some() {
                f.rotation
            } else {
                frame.rotation
            },
            flip_h: frame.flip_h,
            flip_v: frame.flip_v,
            ..f
        };
        if reset
            && let Some(slot) = pos.slot
            && let Some(f) = &canvas.slots[slot].element.frame
        {
            frame = f.value;
        }
    }
    if let Some(r) = o.rotate {
        if !(-360. ..=360.).contains(&r) {
            return Err(bad("rotate 不在 −360 到 360 之间"));
        }
        frame.rotation = ((r * 60000.).round() as i64).rem_euclid(21600000);
    }
    if !positioned && o.rotate.is_some() && old_frame.is_none() {
        return Err(refused("原来没有位置，请先写 box 或 grid"));
    }
    let mut frame_changed = positioned || o.rotate.is_some();
    let mut expect_crop = None;
    let mut expect_image = None;
    if let Kind::Picture(pic) = &e.kind {
        let spec = o.picture.as_ref();
        let src = spec.and_then(|p| p.src.as_deref());
        let mode = spec.and_then(|p| p.fit);
        if let Some(src) = src {
            let old = stored_shape(s, e);
            let shown = media
                .get(src, &mut s.package)
                .map_err(|w| Reason::new("bad_image", w))?;
            let id = relation(s, part, &shown.part)?;
            let blip = kid(n, P, "blipFill")
                .and_then(|b| kid(b, A, "blip"))
                .ok_or_else(missing)?;
            // 保住图的效果，只去掉旧图、外链与 SVG 替身。
            for at in blip
                .attributes()
                .filter(|a| a.namespace() == Some(R) && matches!(a.name(), "embed" | "link"))
            {
                let r = at.range();
                x.patches
                    .push((text[..r.start].trim_end().len()..r.end, String::new()));
            }
            let at = tag(text, blip).name.end;
            let (r, decl) = qualify(blip, R, "r");
            let (r, decl) = if r.is_empty() {
                ("r:".into(), format!(" xmlns:r=\"{R}\""))
            } else {
                (r, decl)
            };
            x.patches
                .push((at..at, format!("{decl} {r}embed=\"{}\"", esc(&id))));
            let ext = match &shown.svg {
                Some(svg) => svg_ext(&relation(s, part, svg)?, Some(blip)),
                None => String::new(),
            };
            vector(&mut x, blip, ext);
            // 原来那张靠对象转正的，换上来的已经是正的：不跟着转。
            if let Some(old) = &old
                && let Some(was) = old_frame
                && o.rotate.is_none()
                && o.area.is_none()
            {
                let seen = upright(was, old);
                if positioned && seen != was {
                    frame.rotation = 0;
                } else if !positioned {
                    frame = seen;
                }
            }
            let fitted = fit(
                &shown.shape,
                rect(frame),
                mode.map_or(e.slot.is_some(), |m| m == Fit::Cover),
            );
            frame.x = fitted.rect.x;
            frame.y = fitted.rect.y;
            frame.width = fitted.rect.w;
            frame.height = fitted.rect.h;
            crop(&mut x, n, fitted.crop)?;
            expect_crop = Some(fitted.crop);
            expect_image = Some((shown.part, shown.svg));
            frame_changed = true;
            reset = false;
        } else if positioned || mode.is_some() {
            let different = old_frame.is_some_and(|f| {
                ((frame.width as f64 / frame.height as f64) / (f.width as f64 / f.height as f64)
                    - 1.)
                    .abs()
                    > 0.01
            });
            if mode.is_some() || different && !reset {
                let image = pic
                    .part
                    .as_ref()
                    .ok_or_else(|| refused("外链图片无法计算裁切，请先换图"))?;
                let shape = picture::stored(&s.package.media(image)?)
                    .map_err(|w| refused(format!("原图{w}")))?;
                // 对象照拍摄方向转着的才按转过的摆：没写位置时 frame 是没转之前的框。
                let turned = frame.rotation == shape.rotation;
                let shape = Shape {
                    rotation: if turned { shape.rotation } else { 0 },
                    ..shape
                };
                let area = if !positioned && sideways(shape.rotation) {
                    place::turn(rect(frame))
                } else {
                    rect(frame)
                };
                let fitted = fit(&shape, area, mode == Some(Fit::Cover));
                frame.x = fitted.rect.x;
                frame.y = fitted.rect.y;
                frame.width = fitted.rect.w;
                frame.height = fitted.rect.h;
                crop(&mut x, n, fitted.crop)?;
                expect_crop = Some(fitted.crop);
                frame_changed = true;
            }
        }
    }
    if let Some(kind) = o.shape {
        if kind.is_line() != connector {
            return Err(bad("线和面之间不能换 shape，请用 replace"));
        }
        let p = props(n).ok_or_else(missing)?;
        let xml = axml(&format!(
            "<a:prstGeom prst=\"{}\"><a:avLst/></a:prstGeom>",
            kind.geometry()
        ));
        if let Some(g) = kid(p, A, "prstGeom").or_else(|| kid(p, A, "custGeom")) {
            if g.attribute("prst") != Some(kind.geometry()) {
                x.replace(g, xml);
            }
        } else {
            x.child(
                p,
                p.children()
                    .find(|c| c.is_element() && !c.has_tag_name((A, "xfrm"))),
                xml,
            );
        }
    }
    if let Some(paint) = &o.fill {
        fill(
            &mut x,
            props(n).ok_or_else(missing)?,
            paint,
            &["ln", "effectLst", "effectDag", "scene3d", "sp3d", "extLst"],
        )?;
    }
    let arrow = connector && o.shape == Some(ShapeKind::Arrow);
    if o.outline.is_some() || arrow {
        let p = props(n).ok_or_else(missing)?;
        if let Some(ln) = kid(p, A, "ln") {
            if let Some(paint) = &o.outline {
                fill(
                    &mut x,
                    ln,
                    paint,
                    &[
                        "prstDash", "custDash", "round", "bevel", "miter", "headEnd", "tailEnd",
                        "extLst",
                    ],
                )?;
            }
        } else {
            let f = match o.outline.as_deref() {
                Some("none") => "<a:noFill/>".into(),
                Some(paint) => Paint::parse(paint)
                    .ok_or_else(|| bad("outline 颜色不认得"))?
                    .xml(),
                None => String::new(),
            };
            let tail = if arrow {
                "<a:tailEnd type=\"triangle\"/>"
            } else {
                ""
            };
            x.child(
                p,
                p.children().find(|c| {
                    c.tag_name().namespace() == Some(A)
                        && matches!(
                            c.tag_name().name(),
                            "effectLst" | "effectDag" | "scene3d" | "sp3d" | "extLst"
                        )
                }),
                axml(&format!("<a:ln>{f}{tail}</a:ln>")),
            );
        }
    }
    if connector
        && let Some(kind) = o.shape
        && let Some(ln) = props(n).and_then(|p| kid(p, A, "ln"))
    {
        if let Some(tail) = kid(ln, A, "tailEnd") {
            x.attr(
                tail,
                "type",
                Some(if kind == ShapeKind::Arrow {
                    "triangle"
                } else {
                    "none"
                }),
            );
        } else if arrow {
            x.child(
                ln,
                kid(ln, A, "extLst"),
                axml("<a:tailEnd type=\"triangle\"/>"),
            );
        }
    }
    let formatting = o.font_size.is_some() || o.color.is_some() || o.align.is_some();
    if let Some(body) = &e.text
        && let Some(new) = o.text.as_deref()
    {
        let spot = Touch::Text {
            id: e.id.clone(),
            cell: None,
        };
        let b = kid(n, P, "txBody").ok_or_else(missing)?;
        s.anchors_hold(page, &e.id)?;
        let style = Style {
            cell: false,
            levels: !e
                .slot
                .as_ref()
                .is_some_and(|s| matches!(s.kind, SlotKind::Title | SlotKind::CenterTitle)),
            indent: 2 * (e.id.0.len() - 1),
        };
        let mut result = retext(text, b, body, style, &[(i, Ask::All(new))])
            .map_err(|list| refused(list[0].1.clone()))?;
        if formatting {
            // 换字后再统一格式，避免在已经换掉的 run 上打补丁。
            let intermediate = patch(text, std::mem::take(&mut result.patches));
            let parsed = parse(&intermediate)?;
            let b2 = kid(node(&parsed, &e.id)?, P, "txBody").ok_or_else(missing)?;
            let mut fmt = Xml::new(&intermediate);
            format_text(&mut fmt, b2, o)?;
            let rel = fmt
                .finish()
                .into_iter()
                .map(|(r, v)| (r.start - b2.range().start..r.end - b2.range().start, v))
                .collect();
            x.replace(b, patch(&intermediate[b2.range()], rel));
            for want in &mut result.want {
                want.same = None;
            }
        }
        s.put_text(i, page, spot, result)?;
    } else if formatting && let Some(b) = kid(n, P, "txBody") {
        format_text(&mut x, b, o)?;
    }
    let table_local = if let Kind::Table(t) = &e.kind {
        super::tables::apply(s, page, i, e, n, t, o, raw, &mut x, &mut frame)?
    } else {
        None
    };
    frame_changed |= table_local.is_some();
    let local = if frame_changed {
        let f = match table_local {
            Some(f) => f,
            None => local_frame(old, n.document(), &e.id, frame)?,
        };
        frame_patch(&mut x, n, f, reset)?;
        Some(f)
    } else {
        None
    };
    s.patch(part, i, x.finish());
    if let Some(outline) = o.outline.clone() {
        let id = e.id.clone();
        s.check_object_xml(
            part,
            Box::new(move |text| {
                let doc = parse(text).map_err(|e| e.detail)?;
                let n = node(&doc, &id).map_err(|e| e.detail)?;
                let ln = props(n).and_then(|n| kid(n, A, "ln"));
                let ok = if outline == "none" {
                    ln.is_some_and(|n| kid(n, A, "noFill").is_some())
                } else {
                    let wanted = Paint::parse(&outline);
                    ln.and_then(|n| kid(n, A, "solidFill"))
                        .is_some_and(|f| match wanted {
                            Some(Paint::Theme(role)) => {
                                kid(f, A, "schemeClr").and_then(|n| n.attribute("val"))
                                    == Some(role.as_str())
                            }
                            Some(Paint::Rgb(hex)) => {
                                kid(f, A, "srgbClr").and_then(|n| n.attribute("val"))
                                    == Some(hex.as_str())
                            }
                            None => false,
                        })
                };
                if ok {
                    Ok(())
                } else {
                    Err(format!("[{id}] 的边线颜色不对"))
                }
            }),
        );
    }
    let id = e.id.clone();
    let name = o
        .name
        .as_deref()
        .map(str::trim)
        .unwrap_or(&e.name)
        .to_owned();
    let alt = o
        .picture
        .as_ref()
        .and_then(|p| p.alt.clone())
        .or(e.alt.clone());
    let expected = frame_changed.then_some(frame);
    let font = o
        .font_size
        .filter(|v| *v > 0.)
        .map(|v| (v * 100.).round() as u32);
    let align = o.align.map(|a| match a {
        Align::Left => "l",
        Align::Center => "ctr",
        Align::Right => "r",
    });
    let color = o.color.as_ref().and_then(|v| Paint::parse(v));
    let color_matches = move |got: Option<&crate::model::Color>| {
        color.as_ref().is_none_or(|p| {
            got.is_some_and(|got| match p {
                Paint::Rgb(hex) => got.rgb == hex.parse::<crate::model::Rgb>().unwrap(),
                Paint::Theme(role) => got.role.as_ref() == Some(role),
            })
        })
    };
    let geometry = o.shape.map(ShapeKind::geometry);
    let nested = e.id.0.len() > 1;
    let checked = local
        .filter(|_| nested)
        .map(|local| super::position_check::position(n.document(), &e.id, local, None))
        .transpose()?;
    if checked
        .as_ref()
        .is_some_and(|want| !want.matches_request(frame))
    {
        return Err(refused("组内位置换算与指定的页面位置对不上"));
    }
    let old_text = e.text.as_ref().map(|t| t.plain());
    let preserve_text = o.text.is_none();
    let reset_size = o.font_size == Some(0.);
    let reset_color = o.color.as_deref() == Some("");
    let fill_want = o.fill.clone();
    let old_element = e.clone();
    let fields = o.clone();
    s.check(Box::new(move |deck, place| {
        let made = deck.pages[place(page).unwrap()]
            .find(&id)
            .ok_or_else(|| format!("[{id}] 不见了"))?;
        let fail = |what: &str| Err(format!("[{id}] 的{what}和要的不一样"));
        if made.name != name || made.alt != alt {
            return fail("名字或替代文字");
        }
        if let Some(f) = expected
            && (if nested {
                made.own_frame != local
                    || checked.as_ref().is_some_and(|want| {
                        made.frame.as_ref().is_none_or(|v| !want.matches(v.value))
                    })
            } else {
                made.frame.as_ref().is_none_or(|v| v.value != f)
            })
        {
            return fail("位置");
        }
        if let Some(g) = geometry
            && geom(made) != g
        {
            return fail("几何形状");
        }
        if let Kind::Picture(p) = &made.kind
            && (expect_crop.is_some_and(|c| p.crop != c)
                || expect_image
                    .as_ref()
                    .is_some_and(|(part, svg)| p.part.as_ref() != Some(part) || p.svg != *svg))
        {
            return fail("图片");
        }
        if let Some(fill) = &fill_want {
            use crate::model::Fill;
            let ok = match (fill.as_str(), made.fill.as_ref().map(|f| &f.value)) {
                ("none", Some(Fill::None) | None) => true,
                (v, Some(Fill::Solid(c))) => match Paint::parse(v) {
                    Some(Paint::Rgb(hex)) => hex.parse::<crate::model::Rgb>().ok() == Some(c.rgb),
                    Some(Paint::Theme(role)) => c.role.as_ref() == Some(&role),
                    None => false,
                },
                _ => false,
            };
            if !ok {
                return fail("填充色");
            }
        }
        if !same_other(&old_element, made, &fields, frame_changed) {
            return fail("未指定的属性");
        }
        if preserve_text && old_text != made.text.as_ref().map(|t| t.plain()) {
            return fail("文字");
        }
        let bodies: Vec<_> = match &made.kind {
            Kind::Table(t) => t
                .rows
                .iter()
                .flat_map(|r| r.cells.iter().map(|c| &c.text))
                .collect(),
            _ => made.text.iter().collect(),
        };
        for body in bodies {
            for para in &body.paras {
                if align.is_some_and(|a| para.align.value != a) {
                    return fail("对齐");
                }
                if font.is_some_and(|f| para.end_size.value != f)
                    || reset_size && para.end_size.from == crate::model::Layer::Direct
                {
                    return fail("字号");
                }
                for span in &para.spans {
                    if font.is_some_and(|f| span.props.size.value != f)
                        || !color_matches(span.props.color.value.as_ref())
                        || reset_size && span.props.size.from == crate::model::Layer::Direct
                        || reset_color && span.props.color.from == crate::model::Layer::Direct
                    {
                        return fail("字号或颜色");
                    }
                }
            }
        }
        Ok(())
    }));
    Ok((frame_changed || o.shape.is_some()).then_some(frame))
}

// 文字格式会使相邻 run 合并。先抹去要求改的字段，再按字比较其余格式。
fn body_view(body: &crate::model::TextBody, o: &Object) -> Value {
    let mut v = serde_json::to_value(body).unwrap();
    if let Some(paras) = v["paras"].as_array_mut() {
        for para in paras {
            if o.align.is_some() {
                para["align"] = Value::Null;
            }
            if o.font_size.is_some() {
                para["end_size"] = Value::Null;
            }
            if let Some(spans) = para["spans"].as_array_mut() {
                let mut normalized: Vec<Value> = Vec::new();
                for mut span in std::mem::take(spans) {
                    if o.font_size.is_some() {
                        span["props"]["size"] = Value::Null;
                    }
                    if o.color.is_some() {
                        span["props"]["color"] = Value::Null;
                    }
                    if let Some(last) = normalized.last_mut()
                        && last["what"] == Value::String("text".into())
                        && span["what"] == last["what"]
                        && last["props"] == span["props"]
                        && last["link"] == span["link"]
                    {
                        let mut text = last["text"].as_str().unwrap_or_default().to_owned();
                        text.push_str(span["text"].as_str().unwrap_or_default());
                        last["text"] = Value::String(text);
                    } else {
                        normalized.push(span);
                    }
                }
                *spans = normalized;
            }
        }
    }
    v
}

fn same_other(old: &Element, new: &Element, o: &Object, frame_changed: bool) -> bool {
    if old.id != new.id
        || old.hidden != new.hidden
        || old.creation_id != new.creation_id
        || old.slot != new.slot
        || old.link != new.link
        || old.alternate != new.alternate
    {
        return false;
    }
    if !frame_changed
        && !matches!(old.kind, Kind::Connector { .. })
        && (old.own_frame != new.own_frame || old.id.0.len() == 1 && old.frame != new.frame)
    {
        return false;
    }
    if o.fill.is_none()
        && old.fill != new.fill
        && o.picture.as_ref().is_none_or(|p| p.src.is_none())
    {
        return false;
    }
    if o.text.is_none()
        && old.text.as_ref().map(|t| body_view(t, o)) != new.text.as_ref().map(|t| body_view(t, o))
    {
        return false;
    }
    match (&old.kind, &new.kind) {
        (Kind::Shape { geometry: a }, Kind::Shape { geometry: b }) => o.shape.is_some() || a == b,
        (Kind::Picture(a), Kind::Picture(b)) => {
            let replacing = o.picture.as_ref().is_some_and(|p| p.src.is_some());
            (replacing || a.part == b.part && a.svg == b.svg && a.external == b.external)
                && (frame_changed || a.crop == b.crop)
        }
        (Kind::Table(_), Kind::Table(_))
        | (Kind::Group(_), Kind::Group(_))
        | (Kind::Connector { .. }, Kind::Connector { .. }) => true,
        _ => serde_json::to_value(&old.kind).ok() == serde_json::to_value(&new.kind).ok(),
    }
}

// 组自己的变换改了，孩子 XML 不动。用读模型的正向换算求孩子的新页面位置。
/// 组合换了位置，里面的元素（连几层的）各到页上的哪里。
pub(super) fn group_positions(
    doc: &roxmltree::Document<'_>,
    group: &Element,
    frame: Frame,
) -> Result<Vec<(ElementId, Frame, String)>, Reason> {
    let mut todo = vec![(group, frame)];
    let mut positions = Vec::new();
    while let Some((g, frame)) = todo.pop() {
        let Kind::Group(children) = &g.kind else {
            continue;
        };
        let inner = inner(doc, &g.id)?;
        for child in children {
            let Some(own) = child.own_frame else { continue };
            let f = crate::model::onto_page(own, frame, inner);
            positions.push((child.id.clone(), f, geom(child).into()));
            todo.push((child, f));
        }
    }
    Ok(positions)
}

fn known_sites(g: &str) -> bool {
    matches!(
        g,
        "rect" | "roundRect" | "ellipse" | "diamond" | "chevron" | "rightArrow"
    )
}

fn site(f: &Frame, g: &str, id: u32) -> Option<(f64, f64)> {
    if !known_sites(g) {
        return None;
    }
    let unrotated = Frame {
        rotation: 0,
        flip_h: false,
        flip_v: false,
        ..*f
    };
    let cx = f.x as f64 + f.width as f64 / 2.;
    let cy = f.y as f64 + f.height as f64 / 2.;
    let (x, y) = if g == "ellipse" && matches!(id, 1 | 3 | 5 | 7) {
        let dx = f.width as f64 / 2. * std::f64::consts::FRAC_1_SQRT_2;
        let dy = f.height as f64 / 2. * std::f64::consts::FRAC_1_SQRT_2;
        (
            cx + if id <= 3 { -dx } else { dx },
            cy + if matches!(id, 1 | 7) { -dy } else { dy },
        )
    } else {
        let (_, x, y) = place::sites(&unrotated, g)
            .into_iter()
            .find(|(i, _, _)| *i == id)?;
        (x, y)
    };
    Some(place::point(f, x - f.x as f64, y - f.y as f64))
}

/// 四个正方向的编号按位对应；椭圆斜接点换成其他几何时取新框上最近的点。
fn remap_site(f: &Frame, old: &str, new: &str, id: u32) -> Option<u32> {
    if !known_sites(old) || !known_sites(new) {
        return None;
    }
    if old == new {
        return Some(id);
    }
    if old == "ellipse" && matches!(id, 1 | 3 | 5 | 7) {
        let (x, y) = site(f, old, id)?;
        return (0..4)
            .filter_map(|i| {
                let (a, b) = site(f, new, i)?;
                Some((i, (x - a).hypot(y - b)))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i);
    }
    let direction = if old == "ellipse" && id.is_multiple_of(2) {
        id / 2
    } else {
        id
    };
    (direction < 4).then_some(if new == "ellipse" {
        direction * 2
    } else {
        direction
    })
}

pub(in crate::edit) fn connections(
    s: &mut Session,
    page: usize,
    doc: &roxmltree::Document<'_>,
    text: &str,
    removed: &BTreeSet<ElementId>,
    moved: &BTreeMap<ElementId, (Frame, String)>,
    (plans, first_edit): (&[Change], usize),
) -> Result<(), Reason> {
    let source = s.source.clone();
    let old = &source.deck().pages[page];
    let gone = |id: &ElementId| removed.iter().any(|r| id.0.starts_with(&r.0));
    let (mut followed, mut unknown, mut detached) =
        (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    for e in old.walk() {
        let Kind::Connector {
            mut start, mut end, ..
        } = e.kind
        else {
            continue;
        };
        if gone(&e.id)
            || plans
                .iter()
                .any(|p| p.id.as_ref() == Some(&e.id) && p.action == Some(ObjectAction::Replace))
        {
            continue;
        }
        let moves_group_with = |target: &Element| {
            plans.iter().any(|p| {
                p.id.as_ref().is_some_and(|id| {
                    id.0.len() < e.id.0.len()
                        && e.id.0.starts_with(&id.0)
                        && id.0.len() < target.id.0.len()
                        && target.id.0.starts_with(&id.0)
                        && moved.contains_key(id)
                }) && !plans.iter().any(|p| {
                    p.id.as_ref() == Some(&target.id)
                        && p.owners
                            .keys()
                            .any(|k| matches!(k.as_str(), "位置" | "rotate" | "shape"))
                })
            })
        };
        let affected = [start, end].into_iter().flatten().any(|j| {
            old.walk().any(|target| {
                target.id.0.last() == Some(&j.id)
                    && (gone(&target.id)
                        || moved.contains_key(&target.id) && !moves_group_with(target))
            })
        });
        if !affected {
            continue;
        }
        if e.alternate {
            return Err(refused(format!(
                "连线 [{}] 在 AlternateContent，不能随着元素改",
                e.id
            )));
        }
        let n = node(doc, &e.id)?;
        let mut x = Xml::new(text);
        let Some(f) = e.frame.as_ref().map(|f| f.value) else {
            continue;
        };
        let [mut a, mut b] = place::endpoints(&f);
        let mut follow = false;
        for (joint, name, point) in [(&mut start, "stCxn", &mut a), (&mut end, "endCxn", &mut b)] {
            let Some(j) = *joint else { continue };
            let Some(target) = old.walk().find(|e| e.id.0.last() == Some(&j.id)) else {
                continue;
            };
            if gone(&target.id) {
                if let Some(el) = n.descendants().find(|n| n.has_tag_name((A, name))) {
                    x.replace(el, String::new());
                }
                *joint = None;
                detached.insert(e.id.clone());
            } else if let Some((f, g)) = moved.get(&target.id) {
                let hit = if g == "custom" && geom(target) == "custom" {
                    let geometry = node(doc, &target.id)
                        .ok()
                        .and_then(props)
                        .and_then(|p| kid(p, A, "custGeom"));
                    let own = if target.id.0.len() == 1 {
                        *f
                    } else if plans.iter().any(|p| {
                        p.id.as_ref() == Some(&target.id)
                            && p.owners
                                .keys()
                                .any(|k| matches!(k.as_str(), "位置" | "rotate"))
                    }) {
                        local_frame(old, doc, &target.id, *f)?
                    } else {
                        target.own_frame.unwrap_or(*f)
                    };
                    geometry
                        .and_then(|g| place::custom_sites(f, own, g))
                        .and_then(|points| points.into_iter().find(|(idx, _, _)| *idx == j.site))
                } else {
                    remap_site(f, geom(target), g, j.site)
                        .and_then(|idx| site(f, g, idx).map(|(x, y)| (idx, x, y)))
                };
                if let Some((idx, sx, sy)) = hit {
                    if idx != j.site {
                        let el = n
                            .descendants()
                            .find(|n| n.has_tag_name((A, name)))
                            .ok_or_else(missing)?;
                        x.attr(el, "idx", Some(&idx.to_string()));
                        *joint = Some(crate::model::Joint { site: idx, ..j });
                    }
                    *point = (sx.round() as i64, sy.round() as i64);
                } else if let Some(oldf) = target.frame.as_ref().map(|v| v.value) {
                    if oldf.width != 0 && oldf.height != 0 {
                        *point = (
                            f.x + ((point.0 - oldf.x) as f64 * f.width as f64 / oldf.width as f64)
                                .round() as i64,
                            f.y + ((point.1 - oldf.y) as f64 * f.height as f64 / oldf.height as f64)
                                .round() as i64,
                        );
                    }
                    unknown.insert(e.id.clone());
                }
                follow = true;
            }
        }
        let mut expected = None;
        if follow {
            let frame = Frame {
                x: a.0.min(b.0),
                y: a.1.min(b.1),
                width: (a.0 - b.0).abs(),
                height: (a.1 - b.1).abs(),
                flip_h: a.0 > b.0,
                flip_v: a.1 > b.1,
                rotation: 0,
            };
            let local = local_frame(old, doc, &e.id, frame)?;
            let want = super::position_check::position(doc, &e.id, local, None)?;
            if !want.matches_request(frame) {
                return Err(refused("连线端点换算与页面位置对不上"));
            }
            frame_patch(&mut x, n, local, false)?;
            expected = Some(([a, b], want.endpoint_tolerance()));
            followed.insert(e.id.clone());
        }
        let patches = x.finish();
        if !patches.is_empty() {
            s.patch(&old.part, first_edit, patches);
            s.touch(page, Touch::Element(e.id.clone()));
            let id = e.id.clone();
            let joints = (start, end);
            s.check(Box::new(move |deck, place| {
                let made = deck.pages[place(page).unwrap()]
                    .find(&id)
                    .ok_or_else(|| format!("连线 [{id}] 不见了"))?;
                if !matches!(&made.kind,Kind::Connector{start,end,..} if (*start,*end)==joints)
                    || expected.is_some_and(|(points, tolerance)| {
                        made.frame.as_ref().is_none_or(|v| {
                            place::endpoints(&v.value).into_iter().zip(points).any(
                                |(actual, expected)| {
                                    actual.0.abs_diff(expected.0) > tolerance
                                        || actual.1.abs_diff(expected.1) > tolerance
                                },
                            )
                        })
                    })
                {
                    return Err(format!("连线 [{id}] 的接点或位置不对"));
                }
                Ok(())
            }));
        }
    }
    for (ids, what) in [
        (followed, "跟着元素挪了"),
        (unknown, "的接点编号不认得，按外框比例挪"),
        (detached, "与被删元素的接点已断开"),
    ] {
        if !ids.is_empty() {
            let ids = ids
                .iter()
                .map(|id| format!("[{id}]"))
                .collect::<Vec<_>>()
                .join("、");
            s.warnings
                .push(format!("第 {} 页的连线 {ids} {what}。", page + 1));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_children_follow_schema_for_every_property_parent() {
        for (parent, names) in [
            (
                "p:spPr",
                &["a:xfrm", "a:custGeom", "a:solidFill", "a:ln", "a:extLst"][..],
            ),
            (
                "a:tblPr",
                &["a:solidFill", "a:tableStyleId", "a:extLst"][..],
            ),
            (
                "a:tcPr",
                &["a:lnL", "a:lnR", "a:cell3D", "a:solidFill", "a:extLst"][..],
            ),
            (
                "a:bodyPr",
                &[
                    "a:prstTxWarp",
                    "a:normAutofit",
                    "a:scene3d",
                    "a:flatTx",
                    "a:extLst",
                ][..],
            ),
            (
                "a:rPr",
                &["a:ln", "a:solidFill", "a:highlight", "a:latin", "a:extLst"][..],
            ),
            (
                "p:nvPr",
                &["p:ph", "a:videoFile", "p:custDataLst", "p:extLst"][..],
            ),
            (
                "a:ln",
                &[
                    "a:solidFill",
                    "a:prstDash",
                    "a:headEnd",
                    "a:tailEnd",
                    "a:extLst",
                ][..],
            ),
        ] {
            for mode in 0..3 {
                let attrs = format!(r#"xmlns:a="{A}" xmlns:p="{P}""#);
                let text = match mode {
                    0 => format!("<{parent} {attrs}/>"),
                    1 => format!("<{parent} {attrs}></{parent}>"),
                    _ => format!("<{parent} {attrs}><{}/></{parent}>", names[1]),
                };
                let doc = roxmltree::Document::parse(&text).unwrap();
                let p = doc.root_element();
                let mut x = Xml::new(&text);
                for name in names.iter().rev() {
                    if mode != 2 || *name != names[1] {
                        x.child(p, None, format!("<{name}/>"));
                    }
                }
                let result = patch(&text, x.finish());
                let doc = roxmltree::Document::parse(&result).unwrap();
                let actual: Vec<_> = doc
                    .root_element()
                    .children()
                    .filter(|n| n.is_element())
                    .map(|n| n.tag_name().name())
                    .collect();
                let expected: Vec<_> = names.iter().map(|n| n.split_once(':').unwrap().1).collect();
                assert_eq!(actual, expected, "{parent} mode {mode}: {result}");
            }
        }
    }
}
