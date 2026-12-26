//! Strict 的物理量按目标属性换算。只在工具确定要写文件时借 Word。
use crate::{Document, Error, Result, xml::El};
use engine_core::Cancel;

/// 要换算量值的几种命名空间。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Space {
    Word,
    /// `a:`：百分数是千分之一个百分点
    Drawing,
    /// 图表：百分数就是整数
    Chart,
    /// `wp:`：图在正文里的位置；Word 把形状、组合、画布的元素也写在这里（见 [`Shape`]）
    Placed,
    /// 图片这类，只有长度
    Other,
}
impl Space {
    /// `tail` 是网址去掉 `http://purl.oclc.org/ooxml/` 剩下的。
    pub fn of(tail: &str) -> Option<Self> {
        Some(match tail {
            "wordprocessingml/main" => Self::Word,
            "drawingml/main" => Self::Drawing,
            "drawingml/chart" => Self::Chart,
            "drawingml/wordprocessingDrawing" => Self::Placed,
            t if t.starts_with("drawingml/") => Self::Other,
            _ => return None,
        })
    }
}
/// 常规写法里形状、组合、画布各有自己的命名空间。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    Canvas,
    Group,
    Single,
}
impl Shape {
    /// `up` 是外一层的；开头那几个元素换一种，其余跟着外一层。
    pub fn of(el: &El, up: Option<Self>) -> Option<Self> {
        match el.local() {
            "wpc" => Some(Self::Canvas),
            "wgp" | "grpSp" | "graphicFrame" => Some(Self::Group),
            "wsp" => Some(Self::Single),
            _ => up,
        }
    }
    /// 换成这一种的前缀，在元素上声明一次
    pub fn rename(self, el: &mut El) {
        let (prefix, tail) = match self {
            Self::Canvas => ("wpc", "Canvas"),
            Self::Group => ("wpg", "Group"),
            Self::Single => ("wps", "Shape"),
        };
        el.name = format!("{prefix}:{}", el.local());
        el.set_attr(
            &format!("xmlns:{prefix}"),
            &format!("http://schemas.microsoft.com/office/word/2010/wordprocessing{tail}"),
        );
        el.rebuild_start();
    }
}
pub(crate) fn convert(el: &mut El, space: Space, sides: bool) -> std::result::Result<bool, String> {
    if space == Space::Word {
        properties(el, sides)
    } else {
        coordinates(el, space)
    }
}

fn properties(el: &mut El, sides: bool) -> std::result::Result<bool, String> {
    let prefix = el.prefix().to_string();
    let tag = el.local().to_owned();
    let mut changed = false;
    if tag == "document"
        && let Some(v) = el.attr(&format!("{prefix}:conformance"))
        && !matches!(v, "strict" | "transitional")
    {
        return Err("conformance".into());
    }
    let mut rename = |s: &mut String| {
        let new = match s.as_str() {
            "start" => "left",
            "end" => "right",
            "startChars" => "leftChars",
            "endChars" => "rightChars",
            _ => return,
        };
        changed = true;
        *s = new.into();
    };
    let border = sides && matches!(tag.as_str(), "start" | "end");
    if border {
        let side = if tag == "start" { "left" } else { "right" };
        el.name = if prefix.is_empty() {
            side.to_owned()
        } else {
            format!("{prefix}:{side}")
        };
    }
    for (key, _) in &mut el.attrs {
        let Some((ns, k)) = key.split_once(':') else {
            continue;
        };
        if ns != prefix {
            continue;
        }
        if tag == "ind" && matches!(k, "start" | "end" | "startChars" | "endChars") {
            let mut name = k.to_owned();
            rename(&mut name);
            *key = format!("{prefix}:{name}");
        }
    }
    changed |= border;
    for (key, v) in &mut el.attrs {
        let Some((ns, k)) = key.split_once(':') else {
            continue;
        };
        if ns != prefix {
            continue;
        }
        let next = match (tag.as_str(), k, v.as_str()) {
            ("document", "conformance", "strict") => Some("transitional".into()),
            ("jc" | "tab" | "tblJc", "val", "start") => Some("left".into()),
            ("jc" | "tab" | "tblJc", "val", "end") => Some("right".into()),
            ("textDirection", "val", x) => Some(
                match x {
                    // 真 Word 存出来对过
                    "tb" => "lrTb",
                    "rl" => "tbRl",
                    "lr" => "btLr",
                    "tbV" => "lrTbV",
                    "rlV" => "tbRlV",
                    "lrV" => "tbLrV",
                    _ => return Err(key.clone()),
                }
                .into(),
            ),
            ("pgSz", "orient", "portrait" | "landscape") => None,
            ("spacing", "lineRule", x) if !matches!(x, "auto" | "atLeast" | "exact") => {
                return Err(key.clone());
            }
            ("tblW" | "tcW" | "tblInd" | "tblCellSpacing" | "wBefore" | "wAfter", "type", x)
                if !matches!(x, "dxa" | "pct" | "nil" | "auto") =>
            {
                return Err(key.clone());
            }
            ("spacing", k, _)
                if !matches!(
                    k,
                    "before"
                        | "after"
                        | "beforeLines"
                        | "afterLines"
                        | "beforeAutospacing"
                        | "afterAutospacing"
                        | "line"
                        | "lineRule"
                        | "val"
                ) =>
            {
                return Err(key.clone());
            }
            ("ind", k, _)
                if !matches!(
                    k,
                    "left"
                        | "right"
                        | "firstLine"
                        | "hanging"
                        | "leftChars"
                        | "rightChars"
                        | "firstLineChars"
                        | "hangingChars"
                ) =>
            {
                return Err(key.clone());
            }
            ("pgMar", k, _)
                if !matches!(
                    k,
                    "top" | "bottom" | "left" | "right" | "header" | "footer" | "gutter"
                ) =>
            {
                return Err(key.clone());
            }
            ("jc", "val", x)
                if !matches!(
                    x,
                    "left"
                        | "right"
                        | "both"
                        | "center"
                        | "distribute"
                        | "mediumKashida"
                        | "highKashida"
                        | "lowKashida"
                        | "numTab"
                        | "thaiDistribute"
                ) =>
            {
                return Err(key.clone());
            }
            ("pgSz", "orient", _) => return Err(key.clone()),
            ("pgSz", k, _) if !matches!(k, "w" | "h" | "code") => return Err(key.clone()),
            ("tblW" | "tcW" | "tblInd" | "tblCellSpacing" | "wBefore" | "wAfter", "w", x)
                if x.ends_with('%') =>
            {
                Some(number(&x[..x.len() - 1], 50.).ok_or_else(|| key.clone())?)
            }
            ("zoom", "percent", x) | ("w", "val", x) if x.ends_with('%') => {
                Some(number(&x[..x.len() - 1], 1.).ok_or_else(|| key.clone())?)
            }
            (_, _, x) if x.parse::<i64>().is_ok() => None,
            (_, _, x) => {
                let factor = match (tag.as_str(), k) {
                    ("sz" | "szCs" | "kern" | "position" | "szBase" | "szRail", "val") => 2.,
                    ("pgSz", "w" | "h")
                    | (
                        "pgMar",
                        "top" | "bottom" | "left" | "right" | "gutter" | "header" | "footer",
                    )
                    | ("spacing", "before" | "after" | "line" | "val")
                    | ("ind", "firstLine" | "hanging" | "left" | "right")
                    | ("tab", "pos")
                    | ("cols" | "col", "space")
                    | (
                        "col" | "gridCol" | "tcW" | "tblW" | "tblInd" | "tblCellSpacing" | "start"
                        | "end" | "left" | "right" | "top" | "bottom" | "wBefore" | "wAfter",
                        "w",
                    )
                    | ("framePr", "x" | "y" | "w" | "h" | "hSpace" | "vSpace")
                    | ("object", "dxaOrig" | "dyaOrig")
                    | (
                        "trHeight"
                        | "defaultTabStop"
                        | "drawingGridVerticalSpacing"
                        | "drawingGridHorizontalSpacing"
                        | "drawingGridHorizontalOrigin"
                        | "drawingGridVerticalOrigin"
                        | "fitText"
                        | "marLeft"
                        | "marRight"
                        | "marTop"
                        | "marBottom"
                        | "hyphenationZone"
                        | "pgNumType"
                        | "hpsMeasure",
                        "val",
                    )
                    | ("docGrid", "linePitch")
                    | (
                        "tblpPr",
                        "tblpX" | "tblpY" | "leftFromText" | "rightFromText" | "topFromText"
                        | "bottomFromText",
                    ) => 20.,
                    _ => continue,
                };
                Some(measure(x, factor).ok_or_else(|| key.clone())?)
            }
        };
        if let Some(new) = next {
            *v = new;
            changed = true;
        }
    }
    if changed {
        el.rebuild_start();
    }
    Ok(changed)
}
fn coordinates(el: &mut El, space: Space) -> std::result::Result<bool, String> {
    let tag = el.local().to_owned();
    let mut changed = false;
    for (k, x) in &mut el.attrs {
        let percent = match (space, tag.as_str(), k.as_str()) {
            (
                Space::Chart,
                "gapWidth" | "gapDepth" | "overlap" | "holeSize" | "bubbleScale" | "hPercent"
                | "depthPercent",
                "val",
            ) => Some(1.),
            (
                Space::Drawing,
                "srcRect" | "fillRect" | "fillToRect" | "tileRect" | "stretchRect",
                "l" | "r" | "t" | "b",
            )
            | (
                Space::Drawing,
                "alpha" | "alphaMod" | "alphaOff" | "lum" | "lumMod" | "lumOff" | "sat" | "satMod"
                | "satOff" | "red" | "green" | "blue" | "redMod" | "greenMod" | "blueMod"
                | "redOff" | "greenOff" | "blueOff" | "tint" | "shade" | "hueMod" | "spcPct"
                | "buSzPct",
                "val",
            )
            | (Space::Drawing, "hslClr", "sat" | "lum")
            | (Space::Drawing, "scrgbClr", "r" | "g" | "b")
            | (Space::Drawing, "gs", "pos")
            | (Space::Drawing, "tile" | "outerShdw" | "reflection", "sx" | "sy")
            | (Space::Drawing, "lum", "bright" | "contrast")
            | (Space::Drawing, "alphaModFix", "amt")
            | (Space::Drawing, "normAutofit", "fontScale" | "lnSpcReduction")
            | (Space::Drawing, "rPr" | "defRPr" | "endParaRPr", "baseline")
            | (Space::Drawing, "ds", "d" | "sp") => Some(1000.),
            _ => None,
        };
        if let Some(mult) = percent
            && let Some(raw) = x.strip_suffix('%')
            && let Some(new) = number(raw, mult)
        {
            *x = new;
            changed = true;
            continue;
        }
        if matches!(
            (tag.as_str(), k.as_str()),
            ("extent" | "ext" | "chExt", "cx" | "cy")
                | ("off" | "chOff", "x" | "y")
                | ("anchor" | "inline", "distT" | "distB" | "distL" | "distR")
                | ("effectExtent", "l" | "t" | "r" | "b")
        ) && x.parse::<i64>().is_err()
        {
            *x = measure(x, 12700.).ok_or_else(|| k.clone())?;
            changed = true;
        }
    }
    if changed {
        el.rebuild_start();
    }
    Ok(changed)
}
fn measure(x: &str, factor: f64) -> Option<String> {
    let unit = x.len().checked_sub(2).and_then(|i| x.get(i..))?;
    let points = match unit {
        "pt" => 1.,
        "cm" => 72. / 2.54,
        "mm" => 72. / 25.4,
        "in" => 72.,
        "pc" | "pi" => 12.,
        _ => return None,
    };
    number(&x[..x.len() - 2], factor * points)
}
fn number(raw: &str, mult: f64) -> Option<String> {
    let n = (raw.parse::<f64>().ok()? * mult).round();
    (n.abs() <= i32::MAX as f64).then(|| (n as i32).to_string())
}

pub(crate) fn writable(
    doc: Document,
    bytes: &[u8],
    preview: bool,
    cancel: &Cancel,
) -> Result<Document> {
    let Some(reason) = &doc.package().strict_error else {
        return Ok(doc);
    };
    let why = if reason.is_empty() {
        match crate::verify::strict::check(bytes, &doc.package().write()?) {
            Ok(()) => return Ok(doc),
            Err(Error::VerifyFailed(detail)) => detail,
            Err(e) => return Err(e),
        }
    } else {
        format!("Strict 无法直接转换{reason}，请在 Word 里另存为普通 .docx 再改。")
    };
    if preview {
        return Err(Error::Unsupported(why));
    }
    let mut converted = crate::update::convert_strict(bytes, crate::update::word(), cancel)
        .map_err(|e| match e {
            Error::Unsupported(_) => Error::Unsupported(why),
            _ => e,
        })?;
    if converted.package().is_strict() || doc.text()? != converted.text()? {
        return Err(Error::VerifyFailed("Word 另存后正文不符".into()));
    }
    converted.pkg.via_word = true;
    Ok(converted)
}
