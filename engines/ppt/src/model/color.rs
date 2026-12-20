use super::*;
use crate::xml::El;
use std::collections::HashMap;

pub(crate) type ColorMap = HashMap<String, String>;
pub(crate) fn mapping(parent: &ColorMap, root: &El) -> ColorMap {
    // 页上的 masterClrMapping 仍沿用版式的覆盖（PowerPoint 实测）。
    let mut map = parent.clone();
    if let Some(e) = root
        .child("p:clrMap")
        .or_else(|| root.path(&["p:clrMapOvr", "a:overrideClrMapping"]))
    {
        for k in [
            "bg1", "bg2", "tx1", "tx2", "accent1", "accent2", "accent3", "accent4", "accent5",
            "accent6", "hlink", "folHlink",
        ] {
            if let Some(v) = e.attr(k).filter(|v| {
                matches!(
                    *v,
                    "dk1"
                        | "dk2"
                        | "lt1"
                        | "lt2"
                        | "accent1"
                        | "accent2"
                        | "accent3"
                        | "accent4"
                        | "accent5"
                        | "accent6"
                        | "hlink"
                        | "folHlink"
                )
            }) {
                map.insert(k.into(), v.into());
            }
        }
    }
    map
}
pub(crate) fn tint(rgb: Rgb, value: i64) -> Rgb {
    Rgb(rgb.0.map(|v| {
        (encode(1.0 - (1.0 - decode(f64::from(v) / 255.0)) * value as f64 / 100000.0) * 255.0)
            .round() as u8
    }))
}
fn decode(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}
fn encode(c: f64) -> f64 {
    if c <= 0.0031308 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}
fn rgb_hsl([r, g, b]: [f64; 3]) -> [f64; 3] {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let l = (max + min) / 2.0;
    if d == 0.0 {
        return [0.0, 0.0, l];
    }
    let h = if max == r {
        (g - b) / d
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    [
        h.rem_euclid(6.0) * 60.0,
        d / (1.0 - (2.0 * l - 1.0).abs()).max(f64::EPSILON),
        l,
    ]
}
fn hsl_rgb([h, s, l]: [f64; 3]) -> [f64; 3] {
    let h = h.rem_euclid(360.0) / 60.0;
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - (h.rem_euclid(2.0) - 1.0).abs());
    let m = l - c / 2.0;
    (match h as u32 {
        0 => [c, x, 0.0],
        1 => [x, c, 0.0],
        2 => [0.0, c, x],
        3 => [0.0, x, c],
        4 => [x, 0.0, c],
        _ => [c, 0.0, x],
    })
    .map(|v| v + m)
}
pub(crate) fn role_color(role: &str, theme: &Theme, map: &ColorMap) -> Color {
    let key = map.get(role).map(String::as_str).unwrap_or(match role {
        "tx1" => "dk1",
        "tx2" => "dk2",
        "bg1" => "lt1",
        "bg2" => "lt2",
        _ => role,
    });
    let rgb = theme
        .colors
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| *v)
        .unwrap_or(Rgb(if key.starts_with("lt") {
            [255; 3]
        } else {
            [0; 3]
        }));
    Color {
        role: Some(role.into()),
        changes: vec![],
        rgb,
        alpha: 100000,
    }
}
pub(crate) fn color(node: &El, theme: &Theme, map: &ColorMap) -> Option<Color> {
    color_with_placeholder(node, theme, map, None)
}
fn color_with_placeholder(
    node: &El,
    theme: &Theme,
    map: &ColorMap,
    placeholder: Option<&El>,
) -> Option<Color> {
    let base = if node.name == "a:schemeClr" && node.attr("val") == Some("phClr") {
        placeholder?
    } else {
        node
    };
    let val = base.attr("val").unwrap_or("");
    let mut result = Color {
        role: None,
        changes: vec![],
        rgb: Rgb([0; 3]),
        alpha: 100000,
    };
    let pct = |key| base.percent(key).unwrap_or(0) as f64 / 100000.0;
    let mut rgb = match base.name.as_str() {
        "a:schemeClr" => {
            result = role_color(val, theme, map);
            result.rgb.0.map(|v| f64::from(v) / 255.0)
        }
        "a:srgbClr" => val.parse::<Rgb>().ok()?.0.map(|v| f64::from(v) / 255.0),
        "a:sysClr" => base
            .attr("lastClr")?
            .parse::<Rgb>()
            .ok()?
            .0
            .map(|v| f64::from(v) / 255.0),
        "a:prstClr" => preset(val)?.0.map(|v| f64::from(v) / 255.0),
        "a:scrgbClr" => [pct("r"), pct("g"), pct("b")].map(encode),
        "a:hslClr" => hsl_rgb([
            base.val::<f64>("hue").unwrap_or(0.0) / 60000.0,
            pct("sat"),
            pct("lum"),
        ]),
        _ => return None,
    };
    let mut hsl = None;
    for child in base.children.iter().chain(
        (!std::ptr::eq(base, node))
            .then_some(node)
            .into_iter()
            .flat_map(|n| &n.children),
    ) {
        let key = child.name.strip_prefix("a:").unwrap_or(&child.name);
        let raw = if matches!(key, "hue" | "hueOff") {
            child.val("val")
        } else {
            child.percent("val")
        }
        .unwrap_or(0);
        let v = raw as f64 / 100000.0;
        result.changes.push((key.into(), raw));
        if matches!(
            key,
            "lumMod"
                | "lumOff"
                | "satMod"
                | "satOff"
                | "hueMod"
                | "hueOff"
                | "lum"
                | "sat"
                | "hue"
                | "comp"
        ) {
            let [h, s, l] = hsl.get_or_insert_with(|| rgb_hsl(rgb));
            match key {
                "lumMod" => *l *= v,
                "lumOff" => *l += v,
                "satMod" => *s *= v,
                "satOff" => *s += v,
                "hueMod" => *h *= v,
                "hueOff" => *h += raw as f64 / 60000.0,
                "lum" => *l = v,
                "sat" => *s = v,
                "hue" => *h = raw as f64 / 60000.0,
                "comp" => *h += 180.0,
                _ => {}
            }
            *l = l.clamp(0.0, 1.0);
            continue;
        }
        if let Some(h) = hsl.take() {
            rgb = hsl_rgb(h);
        }
        match key {
            "alpha" => result.alpha = raw,
            "alphaMod" => result.alpha = ((result.alpha as f64) * v) as i64,
            "alphaOff" => result.alpha = result.alpha.saturating_add(raw),
            "gamma" => rgb = rgb.map(encode),
            "invGamma" => rgb = rgb.map(decode),
            // 灰度用感知亮度近似，实测容差见 eval。
            "gray" => {
                let g = rgb[0] * 0.2126 + rgb[1] * 0.7152 + rgb[2] * 0.0722;
                rgb = [g; 3];
            }
            _ => {
                let mut linear = rgb.map(decode);
                match key {
                    "tint" => linear = linear.map(|c| 1.0 - (1.0 - c) * v),
                    "shade" => linear = linear.map(|c| c * v),
                    "inv" => linear = linear.map(|c| 1.0 - c),
                    _ => {
                        for (i, channel) in ["red", "green", "blue"].iter().enumerate() {
                            if key == *channel {
                                linear[i] = v;
                            } else if key.strip_suffix("Mod") == Some(channel) {
                                linear[i] *= v;
                            } else if key.strip_suffix("Off") == Some(channel) {
                                linear[i] += v;
                            }
                        }
                    }
                }
                rgb = linear.map(encode);
            }
        }
    }
    if let Some(h) = hsl {
        rgb = hsl_rgb(h);
    }
    result.rgb = Rgb(rgb.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8));
    result.alpha = result.alpha.clamp(0, 100000);
    Some(result)
}
pub(crate) fn solid(node: &El, theme: &Theme, map: &ColorMap) -> Option<Color> {
    node.children.iter().find_map(|e| color(e, theme, map))
}
pub(crate) fn color_bytes(c: &Color) -> usize {
    c.role.as_ref().map_or(0, String::len)
        + c.changes
            .iter()
            .map(|(k, _)| k.len() + std::mem::size_of::<(String, i64)>())
            .sum::<usize>()
}

pub(crate) fn fill_bytes(fill: &Fill) -> usize {
    match fill {
        Fill::Solid(c) => color_bytes(c),
        Fill::Gradient(stops) => stops
            .iter()
            .map(|(_, c)| std::mem::size_of::<(i64, Color)>() + color_bytes(c))
            .sum(),
        Fill::Picture(part) => part.as_ref().map_or(0, String::len),
        Fill::Pattern { style, fore, back } => {
            style.len()
                + fore.as_ref().map_or(0, color_bytes)
                + back.as_ref().map_or(0, color_bytes)
        }
        _ => 0,
    }
}

pub(crate) fn fill_node(node: &El) -> Option<&El> {
    node.children.iter().find(|n| {
        matches!(
            n.name.as_str(),
            "a:noFill" | "a:solidFill" | "a:gradFill" | "a:blipFill" | "a:pattFill" | "a:grpFill"
        )
    })
}

/// 填充里的颜色变换会随主题引用反复展开，先扣预算再建颜色。
pub(crate) fn fill(
    node: &El,
    ctx: &super::text::TextContext<'_>,
    rels: &[crate::pkg::Rel],
    placeholder: Option<&El>,
) -> crate::Result<Fill> {
    let bytes = |n: &El| {
        n.attr("val").map_or(0, str::len)
            + n.children
                .iter()
                .map(|c| std::mem::size_of::<(String, i64)>() + c.name.len())
                .sum::<usize>()
    };
    let placeholder_bytes = placeholder.map_or(0, bytes);
    let solid = |n: &El| -> crate::Result<Option<Color>> {
        for e in &n.children {
            let extra = if e.name == "a:schemeClr" && e.attr("val") == Some("phClr") {
                placeholder_bytes
            } else {
                0
            };
            ctx.reserve(bytes(e) + extra)?;
            if let Some(c) = color_with_placeholder(e, ctx.theme, ctx.map, placeholder) {
                return Ok(Some(c));
            }
        }
        Ok(None)
    };
    Ok(match node.name.as_str() {
        "a:noFill" => Fill::None,
        "a:solidFill" => solid(node)?.map(Fill::Solid).unwrap_or(Fill::Unknown),
        "a:gradFill" => {
            let mut stops = Vec::new();
            for n in node
                .child("a:gsLst")
                .into_iter()
                .flat_map(|n| n.kids("a:gs"))
            {
                if let Some(pos) = n.percent("pos") {
                    ctx.reserve(std::mem::size_of::<(i64, Color)>())?;
                    if let Some(c) = solid(n)? {
                        stops.push((pos, c));
                    }
                }
            }
            Fill::Gradient(stops)
        }
        "a:blipFill" => {
            let target = node.child("a:blip").and_then(|n| {
                let id = n.attr("r:link").or_else(|| n.attr("r:embed"))?;
                rels.iter()
                    .find(|r| r.id == id && !r.external)
                    .map(|r| r.target.as_str())
            });
            ctx.reserve(target.map_or(0, str::len))?;
            Fill::Picture(target.map(str::to_owned))
        }
        "a:pattFill" => {
            let style = node.attr("prst").unwrap_or("");
            ctx.reserve(style.len())?;
            Fill::Pattern {
                style: style.into(),
                fore: node.child("a:fgClr").map(solid).transpose()?.flatten(),
                back: node.child("a:bgClr").map(solid).transpose()?.flatten(),
            }
        }
        _ => Fill::Unknown,
    })
}

pub(crate) fn fill_ref(
    node: &El,
    ctx: &super::text::TextContext<'_>,
    format: Option<&El>,
    rels: &[crate::pkg::Rel],
) -> crate::Result<Fill> {
    let Some(idx) = node.val::<usize>("idx") else {
        return Ok(Fill::Unknown);
    };
    if idx == 0 {
        return Ok(Fill::None);
    }
    let (list, index) = if idx >= 1001 {
        ("a:bgFillStyleLst", idx - 1001)
    } else {
        ("a:fillStyleLst", idx - 1)
    };
    let Some(list) = format.and_then(|n| n.child(list)) else {
        return Ok(Fill::Unknown);
    };
    let Some(n) = list.children.get(index).or_else(|| list.children.last()) else {
        return Ok(Fill::Unknown);
    };
    let placeholder = node.children.iter().find(|n| {
        matches!(
            n.name.as_str(),
            "a:schemeClr" | "a:srgbClr" | "a:sysClr" | "a:prstClr" | "a:scrgbClr" | "a:hslClr"
        )
    });
    fill(n, ctx, rels, placeholder)
}

pub(crate) fn theme(root: Option<&El>, part: String) -> Theme {
    let mut theme = Theme {
        part,
        name: root.and_then(|e| e.attr("name")).unwrap_or("").into(),
        colors: vec![],
        major: ThemeFonts::default(),
        minor: ThemeFonts::default(),
    };
    if let Some(e) = root.and_then(|e| e.path(&["a:themeElements", "a:clrScheme"])) {
        for n in &e.children {
            if let Some(c) = solid(n, &theme, &ColorMap::new()) {
                theme
                    .colors
                    .push((n.name.trim_start_matches("a:").into(), c.rgb));
            }
        }
    }
    if let Some(e) = root.and_then(|e| e.path(&["a:themeElements", "a:fontScheme"])) {
        for (key, fonts) in [
            ("a:majorFont", &mut theme.major),
            ("a:minorFont", &mut theme.minor),
        ] {
            if let Some(n) = e.child(key) {
                for (tag, value) in [
                    ("a:latin", &mut fonts.latin),
                    ("a:ea", &mut fonts.ea),
                    ("a:cs", &mut fonts.cs),
                ] {
                    *value = n
                        .child(tag)
                        .and_then(|e| e.attr("typeface"))
                        .unwrap_or("")
                        .into();
                }
                fonts.scripts = n
                    .kids("a:font")
                    .filter_map(|e| Some((e.attr("script")?.into(), e.attr("typeface")?.into())))
                    .collect();
            }
        }
    }
    theme
}
pub(crate) fn east_asian_script(lang: &str) -> Option<&'static str> {
    let lang = lang.to_ascii_lowercase();
    let mut parts = lang.split('-');
    match parts.next()? {
        "zh" => Some(if parts.any(|p| matches!(p, "tw" | "hk" | "mo" | "hant")) {
            "Hant"
        } else {
            "Hans"
        }),
        "ja" => Some("Jpan"),
        "ko" => Some("Hang"),
        _ => None,
    }
}
pub(crate) fn font(value: &str, theme: &Theme, script: Option<&str>) -> Font {
    let Some(code) = value.strip_prefix('+') else {
        return Font {
            role: None,
            name: value.into(),
        };
    };
    let fonts = if code.starts_with("mj-") {
        &theme.major
    } else {
        &theme.minor
    };
    let name = match code.rsplit('-').next() {
        Some("ea") => fonts
            .scripts
            .iter()
            .find(|(k, _)| Some(k.as_str()) == script)
            .map(|(_, v)| v.as_str())
            .unwrap_or(&fonts.ea),
        Some("cs") => &fonts.cs,
        _ => &fonts.latin,
    };
    Font {
        role: Some(value.into()),
        name: name.into(),
    }
}
fn preset(value: &str) -> Option<Rgb> {
    let lower = value.to_ascii_lowercase();
    let expanded = if let Some(s) = lower.strip_prefix("dk") {
        format!("dark{s}")
    } else if let Some(s) = lower.strip_prefix("lt") {
        format!("light{s}")
    } else if let Some(s) = lower.strip_prefix("med") {
        if lower.starts_with("medium") {
            lower
        } else {
            format!("medium{s}")
        }
    } else {
        lower
    };
    let hex = match expanded.as_str() {
        "aliceblue" => "F0F8FF",
        "antiquewhite" => "FAEBD7",
        "aqua" | "cyan" => "00FFFF",
        "aquamarine" => "7FFFD4",
        "azure" => "F0FFFF",
        "beige" => "F5F5DC",
        "bisque" => "FFE4C4",
        "black" => "000000",
        "blanchedalmond" => "FFEBCD",
        "blue" => "0000FF",
        "blueviolet" => "8A2BE2",
        "brown" => "A52A2A",
        "burlywood" => "DEB887",
        "cadetblue" => "5F9EA0",
        "chartreuse" => "7FFF00",
        "chocolate" => "D2691E",
        "coral" => "FF7F50",
        "cornflowerblue" => "6495ED",
        "cornsilk" => "FFF8DC",
        "crimson" => "DC143C",
        "darkblue" => "00008B",
        "darkcyan" => "008B8B",
        "darkgoldenrod" => "B8860B",
        "darkgray" | "darkgrey" => "A9A9A9",
        "darkgreen" => "006400",
        "darkkhaki" => "BDB76B",
        "darkmagenta" => "8B008B",
        "darkolivegreen" => "556B2F",
        "darkorange" => "FF8C00",
        "darkorchid" => "9932CC",
        "darkred" => "8B0000",
        "darksalmon" => "E9967A",
        "darkseagreen" => "8FBC8F",
        "darkslateblue" => "483D8B",
        "darkslategray" | "darkslategrey" => "2F4F4F",
        "darkturquoise" => "00CED1",
        "darkviolet" => "9400D3",
        "deeppink" => "FF1493",
        "deepskyblue" => "00BFFF",
        "dimgray" | "dimgrey" => "696969",
        "dodgerblue" => "1E90FF",
        "firebrick" => "B22222",
        "floralwhite" => "FFFAF0",
        "forestgreen" => "228B22",
        "fuchsia" | "magenta" => "FF00FF",
        "gainsboro" => "DCDCDC",
        "ghostwhite" => "F8F8FF",
        "gold" => "FFD700",
        "goldenrod" => "DAA520",
        "gray" | "grey" => "808080",
        "green" => "008000",
        "greenyellow" => "ADFF2F",
        "honeydew" => "F0FFF0",
        "hotpink" => "FF69B4",
        "indianred" => "CD5C5C",
        "indigo" => "4B0082",
        "ivory" => "FFFFF0",
        "khaki" => "F0E68C",
        "lavender" => "E6E6FA",
        "lavenderblush" => "FFF0F5",
        "lawngreen" => "7CFC00",
        "lemonchiffon" => "FFFACD",
        "lightblue" => "ADD8E6",
        "lightcoral" => "F08080",
        "lightcyan" => "E0FFFF",
        "lightgoldenrodyellow" => "FAFAD2",
        "lightgray" | "lightgrey" => "D3D3D3",
        "lightgreen" => "90EE90",
        "lightpink" => "FFB6C1",
        "lightsalmon" => "FFA07A",
        "lightseagreen" => "20B2AA",
        "lightskyblue" => "87CEFA",
        "lightslategray" | "lightslategrey" => "778899",
        "lightsteelblue" => "B0C4DE",
        "lightyellow" => "FFFFE0",
        "lime" => "00FF00",
        "limegreen" => "32CD32",
        "linen" => "FAF0E6",
        "maroon" => "800000",
        "mediumaquamarine" => "66CDAA",
        "mediumblue" => "0000CD",
        "mediumorchid" => "BA55D3",
        "mediumpurple" => "9370DB",
        "mediumseagreen" => "3CB371",
        "mediumslateblue" => "7B68EE",
        "mediumspringgreen" => "00FA9A",
        "mediumturquoise" => "48D1CC",
        "mediumvioletred" => "C71585",
        "midnightblue" => "191970",
        "mintcream" => "F5FFFA",
        "mistyrose" => "FFE4E1",
        "moccasin" => "FFE4B5",
        "navajowhite" => "FFDEAD",
        "navy" => "000080",
        "oldlace" => "FDF5E6",
        "olive" => "808000",
        "olivedrab" => "6B8E23",
        "orange" => "FFA500",
        "orangered" => "FF4500",
        "orchid" => "DA70D6",
        "palegoldenrod" => "EEE8AA",
        "palegreen" => "98FB98",
        "paleturquoise" => "AFEEEE",
        "palevioletred" => "DB7093",
        "papayawhip" => "FFEFD5",
        "peachpuff" => "FFDAB9",
        "peru" => "CD853F",
        "pink" => "FFC0CB",
        "plum" => "DDA0DD",
        "powderblue" => "B0E0E6",
        "purple" => "800080",
        "red" => "FF0000",
        "rosybrown" => "BC8F8F",
        "royalblue" => "4169E1",
        "saddlebrown" => "8B4513",
        "salmon" => "FA8072",
        "sandybrown" => "F4A460",
        "seagreen" => "2E8B57",
        "seashell" => "FFF5EE",
        "sienna" => "A0522D",
        "silver" => "C0C0C0",
        "skyblue" => "87CEEB",
        "slateblue" => "6A5ACD",
        "slategray" | "slategrey" => "708090",
        "snow" => "FFFAFA",
        "springgreen" => "00FF7F",
        "steelblue" => "4682B4",
        "tan" => "D2B48C",
        "teal" => "008080",
        "thistle" => "D8BFD8",
        "tomato" => "FF6347",
        "turquoise" => "40E0D0",
        "violet" => "EE82EE",
        "wheat" => "F5DEB3",
        "white" => "FFFFFF",
        "whitesmoke" => "F5F5F5",
        "yellow" => "FFFF00",
        "yellowgreen" => "9ACD32",
        _ => return None,
    };
    hex.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Error, model::text::TextContext, xml};
    use std::cell::Cell;

    #[test]
    fn f2_gradient_budget_before_color_expansion() {
        let root = xml::parse(format!(r#"<a:gradFill xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:gsLst>{}</a:gsLst></a:gradFill>"#, r#"<a:gs pos="0"><a:schemeClr val="phClr"/></a:gs>"#.repeat(20)).as_bytes(), &mut 1000).unwrap();
        let placeholder = xml::parse(format!(r#"<a:srgbClr xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" val="123456">{}</a:srgbClr>"#, r#"<a:tint val="100000"/>"#.repeat(20)).as_bytes(), &mut 1000).unwrap();
        let theme = theme(None, String::new());
        let budget = Cell::new(2048);
        let ctx = TextContext {
            theme: &theme,
            map: &ColorMap::new(),
            rels: &[],
            pages: &[],
            budget: &budget,
        };
        assert!(matches!(
            fill(&root, &ctx, &[], Some(&placeholder)),
            Err(Error::TooLarge)
        ));
        assert!(budget.get() < 1024);
        budget.set(100_000);
        let Fill::Gradient(stops) = fill(&root, &ctx, &[], Some(&placeholder)).unwrap() else {
            panic!()
        };
        assert_eq!(stops.len(), 20);
        assert!(stops.iter().all(|(_, c)| c.changes.len() == 20));
    }
}
