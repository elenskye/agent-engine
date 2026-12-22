//! 放进去的图：从写好的文件里自己找出位图、矢量两个部件，对内容类型、引用和内容。
//! 不看写入器和图片引擎交回的东西；位图只借 `sniff` 认文件头，和交来的文件比、读不读得出拍摄位置用
//! `engine_image::verify`。
use super::*;
use engine_image::sniff::{self, Format};

const ASVG: &str = "http://schemas.microsoft.com/office/drawing/2016/SVG/main";
const EXT: &str = "{96DAC541-7B7A-43D3-8B79-37D633B846F1}";
const SVG: &str = "http://www.w3.org/2000/svg";

/// 说好要放的：位图的部件和它的矢量（没有就是 `None`）→ 交来的文件（几份可能写成同一个部件）。
pub(crate) type Placed = BTreeMap<(String, Option<String>), Vec<Vec<u8>>>;

pub(crate) fn check(bytes: &[u8], want: &Placed) -> Result<(), String> {
    let unreadable = |_| "压缩包读不出来".to_owned();
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(unreadable)?;
    let media: BTreeSet<&str> = want
        .keys()
        .flat_map(|(part, svg)| [Some(part.as_str()), svg.as_deref()])
        .flatten()
        .collect();
    let mut parts = BTreeMap::new();
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).map_err(unreadable)?;
        let name = file.name().map_err(unreadable)?.into_owned();
        let mut data = Vec::new();
        // 别的媒体只要名字。
        if media.contains(name.as_str()) || name.ends_with(".rels") || name.ends_with(".xml") {
            file.read_to_end(&mut data)
                .map_err(|_| "部件解压不了".to_owned())?;
        }
        parts.insert(name, data);
    }
    let texts: BTreeMap<String, _> = parts
        .iter()
        .filter(|(name, data)| {
            name.ends_with(".rels")
                || name.as_str() == "[Content_Types].xml"
                || name.ends_with(".xml") && data.windows(6).any(|w| w == b":embed")
        })
        .filter_map(|(name, data)| Some((name.clone(), decode(data).ok()?)))
        .collect();
    let docs: Docs<'_> = texts
        .iter()
        .filter_map(|(name, text)| Some((name.clone(), parse(text).ok()?)))
        .collect();
    // 包本身的毛病由 `package` 查，这里只借它认类型和关系。
    let mut other = Problems::new();
    let types = graph::content_types(&parts, &docs, &mut other);
    let rels = graph::relationships(&parts, &docs, &types, &mut other);

    for part in &media {
        let data = parts
            .get(*part)
            .ok_or_else(|| format!("图片 {part} 不在包里"))?;
        let ty = types.get(*part).map_or("", String::as_str);
        if want.keys().any(|(_, svg)| svg.as_deref() == Some(part)) {
            if ty != "image/svg+xml" {
                return Err(format!("矢量 {part} 的内容类型是 {ty}"));
            }
            clean(data).map_err(|why| format!("矢量 {part} {why}"))?;
            engine_image::verify::vector(data).map_err(|why| format!("矢量 {part} {why}"))?;
        } else {
            let probe = sniff::probe(data).map_err(|_| format!("位图 {part} 认不出来"))?;
            if !matches!(probe.format, Format::Png | Format::Jpeg | Format::Gif)
                || probe.format.mime() != ty
            {
                return Err(format!("位图 {part} 的内容类型是 {ty}，和内容对不上"));
            }
            if probe.orientation != 1 {
                return Err(format!("位图 {part} 还没转正"));
            }
            let sources = want.iter().filter(|((p, _), _)| p == part);
            for source in sources.flat_map(|(_, sources)| sources) {
                engine_image::verify::bitmap(source, data)
                    .map_err(|why| format!("位图 {part} {why}"))?;
            }
        }
    }

    let mut found = BTreeSet::new();
    for (owner, doc) in &docs {
        let target = |n: roxmltree::Node<'_, '_>| {
            let id = n.attribute((R, "embed"))?;
            graph::get(&rels, owner, id)
                .filter(|r| r.kind == "image" && !r.external)
                .map(|r| r.target.clone())
        };
        for blip in doc.descendants().filter(|n| slides::a(*n, "blip")) {
            let Some(raster) = target(blip) else { continue };
            let mut vectors = blip
                .children()
                .filter(|n| slides::a(*n, "extLst"))
                .flat_map(|n| {
                    n.children()
                        .filter(|n| slides::a(*n, "ext") && n.attribute("uri") == Some(EXT))
                        .flat_map(|n| n.children().filter(|n| n.has_tag_name((ASVG, "svgBlip"))))
                });
            let svg = vectors.next().map(target);
            if vectors.next().is_some() {
                return Err(format!("{owner} 里一张图挂了两份矢量"));
            }
            match svg {
                None => found.insert((raster, None)),
                Some(Some(svg)) => found.insert((raster, Some(svg))),
                // 没点到的图写坏了不归这里管；我们的会在下面对不上。
                Some(None) => continue,
            };
        }
    }
    match want.keys().find(|pair| !found.contains(pair)) {
        Some((part, None)) => Err(format!("没有哪张图用着 {part}")),
        Some((part, Some(svg))) => Err(format!("没有哪张图同时用着 {part} 和它的矢量 {svg}")),
        None => Ok(()),
    }
}

/// 是一份 SVG，没有脚本、动画、网页片段，不去取外面的东西。
fn clean(data: &[u8]) -> Result<(), String> {
    let text = decode(data).map_err(|()| "不是 UTF-8".to_owned())?;
    let doc = parse(&text).map_err(|()| "不是合格的 XML".to_owned())?;
    if !doc.root_element().has_tag_name((SVG, "svg")) {
        return Err("不是 SVG".into());
    }
    for n in doc.descendants().filter(|n| n.is_element()) {
        // `metadata` 里是 AI 生成标识，不画。
        if n.ancestors().any(|n| n.has_tag_name((SVG, "metadata"))) {
            continue;
        }
        let name = n.tag_name().name();
        if n.tag_name().namespace() != Some(SVG)
            || matches!(
                name,
                "script"
                    | "foreignObject"
                    | "set"
                    | "handler"
                    | "listener"
                    | "iframe"
                    | "audio"
                    | "video"
            )
            || name.starts_with("animate")
        {
            return Err(format!("里有 {name}"));
        }
        for a in n.attributes() {
            let value = a.value().trim();
            if a.name().starts_with("on") {
                return Err(format!("里有 {}", a.name()));
            }
            if a.name() == "href" && !value.starts_with('#') && !value.starts_with("data:image/") {
                return Err("引用了外面的文件".into());
            }
            css(value)?;
        }
        if name == "style" {
            for text in n.children().filter_map(|n| n.text()) {
                css(text)?;
            }
        }
    }
    Ok(())
}

fn css(text: &str) -> Result<(), String> {
    let text = text.to_ascii_lowercase();
    if text.contains("@import") || text.contains("javascript:") {
        return Err("的样式引用了外面的东西".into());
    }
    let local = |rest: &str| {
        let rest = rest.trim_start().trim_start_matches(['"', '\'']);
        rest.starts_with('#') || rest.starts_with("data:")
    };
    match text.split("url(").skip(1).all(local) {
        true => Ok(()),
        false => Err("的样式引用了外面的东西".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::clean;

    #[test]
    fn dirty_vectors_are_caught() {
        let svg = |inner: &str| {
            format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">{inner}</svg>"#
            )
        };
        for good in [
            r##"<path fill="url(#g)" marker-end="url('#m')"/><use xlink:href="#p"/>"##,
            r#"<image xlink:href="data:image/png;base64,AAAA"/><style>a{fill:red}</style>"#,
            r#"<metadata><x:xmpmeta xmlns:x="adobe:ns:meta/"/></metadata><text>on</text>"#,
        ] {
            assert_eq!(clean(svg(good).as_bytes()), Ok(()), "{good}");
        }
        for bad in [
            "<script/>",
            "<g><foreignObject/></g>",
            "<animateTransform/>",
            r#"<rect onclick="x()"/>"#,
            r#"<image xlink:href="https://example.org/a.png"/>"#,
            r#"<rect style="fill:url(https://example.org/a)"/>"#,
            r#"<style>@import "a.css";</style>"#,
            r#"<h:p xmlns:h="http://www.w3.org/1999/xhtml"/>"#,
        ] {
            assert!(clean(svg(bad).as_bytes()).is_err(), "{bad}");
        }
        assert!(clean(b"<a/>").is_err() && clean(b"\x89PNG").is_err());
        let doctype = format!("<!DOCTYPE svg [<!ENTITY a \"b\">]>{}", svg(""));
        assert!(clean(doctype.as_bytes()).is_err());
    }
}
