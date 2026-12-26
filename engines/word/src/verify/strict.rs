//! 另一条路读转换前后的包，逐个核对文字、链接和量值。
use crate::{Error, Result};
pub(crate) fn check(input: &[u8], output: &[u8]) -> Result<()> {
    let before = super::pkg::read(input)?;
    let after = super::pkg::open(output)?;
    if before.names() != after.package().names() {
        return Err(Error::VerifyFailed("Strict 部件清单改变".into()));
    }
    for part in &before.entries {
        let fail = || Error::VerifyFailed(format!("Strict 转换后 {} 内容不符", part.name));
        let got = after.package().get(&part.name).ok_or_else(fail)?;
        if !part.name.ends_with(".xml")
            && !part.name.ends_with(".rels")
            && part.name != after.main_part()
        {
            if got != part.data {
                return Err(fail());
            }
            continue;
        }
        if got == part.data
            && !part
                .data
                .windows(b"http://purl.oclc.org/ooxml/".len())
                .any(|s| s == b"http://purl.oclc.org/ooxml/")
        {
            continue;
        }
        let src = before.get_str(&part.name)?;
        let dst = after.package().get_str(&part.name)?;
        let a = super::parse(&src)?;
        let b = super::parse(&dst)?;
        let mut nodes = b.descendants().filter(|n| n.is_element() || n.is_text());
        for old in a.descendants().filter(|n| n.is_element() || n.is_text()) {
            let n = nodes.next().ok_or_else(fail)?;
            if let Some(want) = shape_home(old) {
                if n.tag_name().namespace() != Some(want) {
                    return Err(fail());
                }
            } else if let Some(uri) = old.tag_name().namespace()
                && !uri.starts_with("http://purl.oclc.org/ooxml/")
            {
                if n.tag_name().namespace() != Some(uri) {
                    return Err(fail());
                }
            } else if let Some(uri) = old.tag_name().namespace()
                && !n.tag_name().namespace().is_some_and(|ns| {
                    ns.starts_with("http://schemas.openxmlformats.org/")
                        && ns.rsplit('/').next() == uri.rsplit('/').next()
                })
            {
                return Err(fail());
            }
            if old.text() != n.text()
                || old.attributes().len() != n.attributes().len()
                || old.tag_name().name() != n.tag_name().name()
                    && !(old.has_tag_name((
                        "http://purl.oclc.org/ooxml/wordprocessingml/main",
                        old.tag_name().name(),
                    )) && old.parent_element().is_some_and(|p| {
                        p.tag_name().namespace() == old.tag_name().namespace()
                            && matches!(
                                p.tag_name().name(),
                                "pBdr"
                                    | "tblBorders"
                                    | "tcBorders"
                                    | "tblCellMar"
                                    | "tcMar"
                                    | "pgBorders"
                            )
                    }) && matches!(
                        (old.tag_name().name(), n.tag_name().name()),
                        ("start", "left") | ("end", "right")
                    ))
            {
                return Err(fail());
            }
            for (x, y) in old.attributes().zip(n.attributes()) {
                let v = x.value();
                let w = y.value();
                if x.name() != y.name()
                    && !(old.tag_name().name() == "ind"
                        && matches!(
                            (x.name(), y.name()),
                            ("start", "left")
                                | ("end", "right")
                                | ("startChars", "leftChars")
                                | ("endChars", "rightChars")
                        ))
                {
                    return Err(fail());
                }
                if matches!(old.tag_name().name(), "numFmt" | "numFormat")
                    && matches!(x.name(), "formatCode" | "format")
                    && v != w
                {
                    return Err(fail());
                }
                if v == w {
                    continue;
                }
                if matches!(x.name(), "Target" | "name" | "descr" | "title" | "tooltip") {
                    return Err(fail());
                }
                if v.starts_with("http://purl.oclc.org/ooxml/")
                    && w.starts_with("http://schemas.openxmlformats.org/")
                    && v.rsplit('/').next() == w.rsplit('/').next()
                {
                    continue;
                }
                if old.tag_name().namespace()
                    == Some("http://purl.oclc.org/ooxml/wordprocessingml/main")
                    && x.namespace() == old.tag_name().namespace()
                    && matches!(
                        (old.tag_name().name(), x.name(), v, w),
                        ("document", "conformance", "strict", "transitional")
                            | ("jc" | "tab" | "tblJc", "val", "start", "left")
                            | ("jc" | "tab" | "tblJc", "val", "end", "right")
                            | ("textDirection", "val", "tb", "lrTb")
                            | ("textDirection", "val", "rl", "tbRl")
                            | ("textDirection", "val", "lr", "btLr")
                            | ("textDirection", "val", "tbV", "lrTbV")
                            | ("textDirection", "val", "rlV", "tbRlV")
                            | ("textDirection", "val", "lrV", "tbLrV")
                    )
                {
                    continue;
                }
                let raw = v.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%');
                let scale = match &v[raw.len()..] {
                    "cm" => 1440. / 2.54,
                    "mm" => 1440. / 25.4,
                    "in" => 1440.,
                    "pt" => 20.,
                    "pc" | "pi" => 240.,
                    "%" => {
                        let space = old.tag_name().namespace().unwrap_or_default();
                        if x.namespace().is_some() && space.contains("/drawingml/") {
                            return Err(fail());
                        }
                        if space == "http://purl.oclc.org/ooxml/drawingml/main" {
                            if !matches!(
                                (old.tag_name().name(), x.name()),
                                (
                                    "srcRect"
                                        | "fillRect"
                                        | "fillToRect"
                                        | "tileRect"
                                        | "stretchRect",
                                    "l" | "r" | "t" | "b"
                                ) | (
                                    "alpha"
                                        | "alphaMod"
                                        | "alphaOff"
                                        | "lum"
                                        | "lumMod"
                                        | "lumOff"
                                        | "sat"
                                        | "satMod"
                                        | "satOff"
                                        | "red"
                                        | "green"
                                        | "blue"
                                        | "redMod"
                                        | "greenMod"
                                        | "blueMod"
                                        | "redOff"
                                        | "greenOff"
                                        | "blueOff"
                                        | "tint"
                                        | "shade"
                                        | "hueMod"
                                        | "spcPct"
                                        | "buSzPct",
                                    "val"
                                ) | ("hslClr", "sat" | "lum")
                                    | ("scrgbClr", "r" | "g" | "b")
                                    | ("gs", "pos")
                                    | ("tile" | "outerShdw" | "reflection", "sx" | "sy")
                                    | ("lum", "bright" | "contrast")
                                    | ("alphaModFix", "amt")
                                    | ("normAutofit", "fontScale" | "lnSpcReduction")
                                    | ("rPr" | "defRPr" | "endParaRPr", "baseline")
                                    | ("ds", "d" | "sp")
                            ) {
                                return Err(fail());
                            }
                            // 下面对图形的长度除以 1/635，这里先抵掉
                            1000. / 635.
                        } else if space == "http://purl.oclc.org/ooxml/drawingml/chart" {
                            if x.name() != "val"
                                || !matches!(
                                    old.tag_name().name(),
                                    "gapWidth"
                                        | "gapDepth"
                                        | "overlap"
                                        | "holeSize"
                                        | "bubbleScale"
                                        | "hPercent"
                                        | "depthPercent"
                                )
                            {
                                return Err(fail());
                            }
                            1. / 635.
                        } else if space == "http://purl.oclc.org/ooxml/wordprocessingml/main" {
                            match (old.tag_name().name(), x.name()) {
                                ("zoom", "percent") | ("w", "val") => 1.,
                                (
                                    "tblW" | "tcW" | "tblInd" | "tblCellSpacing" | "wBefore"
                                    | "wAfter",
                                    "w",
                                ) => 50.,
                                _ => return Err(fail()),
                            }
                        } else {
                            return Err(fail());
                        }
                    }
                    _ => return Err(fail()),
                };
                let div = if old
                    .tag_name()
                    .namespace()
                    .is_some_and(|ns| ns.contains("/drawingml/"))
                {
                    1. / 635.
                } else if matches!(
                    old.tag_name().name(),
                    "sz" | "szCs" | "kern" | "position" | "szBase" | "szRail"
                ) {
                    10.
                } else {
                    1.
                };
                let want = raw.parse::<f64>().map_err(|_| fail())? * scale / div;
                if (want - w.parse::<f64>().map_err(|_| fail())?).abs() > 0.500001 {
                    return Err(fail());
                }
            }
        }
        if nodes.next().is_some() {
            return Err(fail());
        }
    }
    Ok(())
}

/// 写在 `wp:` 里的形状、组合、画布，转完该在哪个命名空间；别的元素返回 `None`
fn shape_home(n: roxmltree::Node) -> Option<&'static str> {
    const PLACED: &str = "http://purl.oclc.org/ooxml/drawingml/wordprocessingDrawing";
    let tag = n.tag_name();
    let up = n.parent_element();
    if tag.name() == "txbxContent"
        && tag.namespace() == Some("http://schemas.microsoft.com/office/word/2006/wordml")
        && up.is_some_and(|p| p.has_tag_name((PLACED, "txbx")))
    {
        return Some("http://schemas.openxmlformats.org/wordprocessingml/2006/main");
    }
    if tag.namespace() != Some(PLACED) {
        return None;
    }
    match tag.name() {
        "wsp" | "cNvSpPr" | "cNvCnPr" | "spPr" | "style" | "txbx" | "linkedTxbx" | "bodyPr" => {
            Some("http://schemas.microsoft.com/office/word/2010/wordprocessingShape")
        }
        "wgp" | "grpSp" | "cNvGrpSpPr" | "grpSpPr" | "graphicFrame" | "cNvFrPr" | "xfrm" => {
            Some("http://schemas.microsoft.com/office/word/2010/wordprocessingGroup")
        }
        "wpc" | "bg" | "whole" => {
            Some("http://schemas.microsoft.com/office/word/2010/wordprocessingCanvas")
        }
        "cNvPr" | "extLst" => up.and_then(shape_home),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catches_dimensions_text_and_links() {
        let mut p = crate::package::Package::new();
        p.set("[Content_Types].xml", b"<Types/>".to_vec());
        let original = r#"<w:document xmlns:w="http://purl.oclc.org/ooxml/wordprocessingml/main"><w:body><w:p><w:r><w:t>正文</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="21cm"/></w:sectPr></w:body></w:document>"#;
        p.set("word/document.xml", original.as_bytes().to_vec());
        p.set("word/_rels/document.xml.rels",br#"<Relationships><Relationship Target="a" Id="id" Type="http://purl.oclc.org/ooxml/officeDocument/relationships/image"/></Relationships>"#.to_vec());
        let input = p.write().unwrap();
        let mut pkg = crate::Document::open(&input).unwrap().into_package();
        let out = pkg.write().unwrap();
        check(&input, &out).unwrap();
        for (part, was, now) in [
            ("word/document.xml", "11906", "21"),
            ("word/document.xml", "正文", "改坏"),
            (
                "word/_rels/document.xml.rels",
                "Target=\"a\"",
                "Target=\"b\"",
            ),
        ] {
            let src = pkg.get_str(part).unwrap();
            pkg.set(part, src.replace(was, now).into_bytes());
            assert!(check(&input, &pkg.write().unwrap()).is_err());
            pkg.set(part, src.into_bytes());
        }
    }
}

#[cfg(test)]
#[test]
fn strict_non_quantities() {
    for (node, good, bad) in [
        (
            r#"<w:lvl><w:start w:val="5"/></w:lvl>"#,
            "w:start",
            "w:left",
        ),
        (
            r#"<c:numFmt xmlns:c="http://purl.oclc.org/ooxml/drawingml/chart" formatCode="0%"/>"#,
            "0%",
            "0",
        ),
    ] {
        let mut p = crate::package::Package::new();
        p.set("[Content_Types].xml", b"<Types/>".to_vec());
        let part = "word/document.xml";
        let xml = format!(
            r#"<w:document xmlns:w="http://purl.oclc.org/ooxml/wordprocessingml/main"><w:body><w:p>{node}</w:p></w:body></w:document>"#
        );
        p.set(part, xml.into_bytes());
        let bytes = p.write().unwrap();
        let mut out = crate::Document::open(&bytes).unwrap().into_package();
        check(&bytes, &out.write().unwrap()).unwrap();
        let src = out.get_str(part).unwrap();
        let broken = src.replace(good, bad);
        out.set(part, broken.into_bytes());
        assert!(check(&bytes, &out.write().unwrap()).is_err());
        assert!(src.contains(good));
    }
}
