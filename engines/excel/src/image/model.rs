//! 每张表（工作表、图表页）drawing 里的图片：编号照 drawing 里的先后（组合里的也数，`mc:AlternateContent` 只看
//! `Choice`），名字、替代文字、图片数据在哪、格式和像素、在哪、显示多大。规划（`apply`）和概况共用。
use super::ImageInfo;
use crate::drawing::{Drawing, anchor_of, read_drawing};
use crate::pkg::{Package, SheetKind, SheetPart};
use crate::{Cancel, Result};
use engine_image::sniff::{self, Format, Kind};

/// `a:blip` 里 SVG 那份扩展的 `uri`。
pub(crate) const SVG_EXT: &str = "{96DAC541-7B7A-43D3-8B79-37D633B846F1}";

/// EMU 换像素（96 DPI）。
pub(crate) const EMU: i64 = 9525;

/// 表上的一张图片。
#[derive(Debug, Clone)]
pub(crate) struct Pic {
    /// drawing 里第几个东西、从它往下到 `pic` 的路径。
    pub obj: usize,
    pub path: Vec<usize>,
    pub embed: Option<String>,
    pub link: Option<String>,
    pub grouped: bool,
    pub name: String,
    pub alt: Option<String>,
    /// `embed` 指着的图片数据部件（包里有的）。
    pub part: Option<String>,
    /// `a:blip` 里带着 SVG 的扩展。
    pub svg: bool,
}

/// 一张表和上面的图片。
#[derive(Debug, Clone)]
pub(crate) struct OnSheet {
    pub sheet: SheetPart,
    pub drawing: Option<Drawing>,
    pub pics: Vec<Pic>,
}

pub(crate) fn read_all(pkg: &Package<'_>, cancel: Option<&Cancel>) -> Result<Vec<OnSheet>> {
    let mut out = vec![];
    for sheet in pkg.sheets(cancel)? {
        if let Some(c) = cancel {
            c.check()?;
        }
        let (mut drawing, mut pics) = (None, vec![]);
        if let (Some(part), SheetKind::Work | SheetKind::Chart) = (&sheet.part, sheet.kind) {
            let rel = pkg
                .rels(part)?
                .into_iter()
                .find(|r| !r.external && r.is("drawing") && pkg.has(&r.target));
            if let Some(rel) = rel {
                let d = read_drawing(pkg, &rel.target)?;
                for (i, obj) in d.objs.iter().enumerate() {
                    for p in &obj.pics {
                        let Some(el) = d.at(i, &p.path) else { continue };
                        let nv = el.path(&["nvPicPr", "cNvPr"]);
                        let part = p.embed.as_ref().and_then(|id| {
                            d.rels
                                .iter()
                                .find(|r| &r.id == id && !r.external && pkg.has(&r.target))
                                .map(|r| r.target.clone())
                        });
                        let svg = el.path(&["blipFill", "blip", "extLst"]).is_some_and(|x| {
                            x.kids("ext").any(|e| {
                                e.attr("uri") == Some(SVG_EXT) || e.child("svgBlip").is_some()
                            })
                        });
                        pics.push(Pic {
                            obj: i,
                            path: p.path.clone(),
                            embed: p.embed.clone(),
                            link: p.link.clone(),
                            grouped: p.grouped,
                            name: nv.and_then(|n| n.attr("name")).unwrap_or("").to_string(),
                            alt: nv
                                .and_then(|n| n.attr("descr"))
                                .filter(|s| !s.is_empty())
                                .map(String::from),
                            part,
                            svg,
                        });
                    }
                }
                drawing = Some(d);
            }
        }
        out.push(OnSheet {
            sheet,
            drawing,
            pics,
        });
    }
    Ok(out)
}

/// 显示的大小（EMU）：`oneCellAnchor`、`absoluteAnchor` 的 `ext`，不然取 `pic` 的 `a:xfrm` `a:ext`。
pub(crate) fn shown(d: &Drawing, p: &Pic) -> Option<(i64, i64)> {
    let num =
        |e: &crate::xml::patch::El, k: &str| e.attr(k).and_then(|v| v.trim().parse::<i64>().ok());
    let top = d.root.children.get(p.obj)?;
    let anchor = anchor_of(top)?;
    if !p.grouped
        && matches!(anchor.local(), "oneCellAnchor" | "absoluteAnchor")
        && let Some(e) = anchor.child("ext")
    {
        return Some((num(e, "cx")?, num(e, "cy")?));
    }
    let e = d.at(p.obj, &p.path)?.path(&["spPr", "xfrm", "ext"])?;
    Some((num(e, "cx")?, num(e, "cy")?))
}

/// 列出时的一张图片。
pub(crate) fn info(pkg: &Package<'_>, on: &OnSheet, n: usize) -> Result<ImageInfo> {
    let p = &on.pics[n];
    let d = on.drawing.as_ref().ok_or_else(crate::pkg::damaged)?;
    let obj = &d.objs[p.obj];
    let linked = p.embed.is_none() && p.link.is_some();
    let (mut format, mut size) = ("other".to_string(), None);
    if linked {
        format = "linked".into();
    } else if p.svg {
        format = "svg".into();
    } else if let Some(part) = &p.part
        && let Some(bytes) = pkg.bytes(part)?
        && let Some(k) = sniff::recognize(&bytes)
    {
        format = k.name().into();
        // 存的宽高：Excel 不照方向标记转
        if let Kind::Image(Format::Png | Format::Jpeg | Format::Gif) = k {
            size = sniff::probe(&bytes).ok().and_then(|p| p.raw_size);
        }
    }
    let px = |emu: i64| u32::try_from((emu + EMU / 2) / EMU).ok();
    let shown = shown(d, p);
    let chartsheet = on.sheet.kind == SheetKind::Chart;
    let corner = obj.to.is_none();
    let at = if chartsheet || obj.anchor == "absoluteAnchor" {
        None
    } else if corner {
        obj.from
            .map(|f| crate::addr::cell_name(f.col + 1, f.row + 1))
    } else {
        obj.at_text()
    };
    Ok(ImageInfo {
        sheet: on.sheet.name.clone(),
        image: n as u32 + 1,
        name: p.name.clone(),
        alt: p.alt.clone(),
        format,
        width: size.map(|s| s.0),
        height: size.map(|s| s.1),
        shown_width: shown.and_then(|s| px(s.0)),
        shown_height: shown.and_then(|s| px(s.1)),
        at,
        grouped: p.grouped,
        linked,
        corner,
    })
}
