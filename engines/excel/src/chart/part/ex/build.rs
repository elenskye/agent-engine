//! 写新的 ChartEx：数据、系列、坐标轴。写法照 Excel、PowerPoint 自己写的样本；样本里没有的几种照规范，真机验过。
use super::read::CX;
use super::{Cats, Feed, Vals, hierarchy, num};
use crate::pkg::{A_NS, REL_NS};
use crate::xml::{esc, esc_attr};

pub(crate) fn formula(cp: &str, reference: &str, by_rows: bool) -> String {
    let dir = if by_rows { " dir=\"row\"" } else { "" };
    format!("<{cp}f{dir}>{}</{cp}f>", esc(reference))
}

/// 分类的几级缓存，最细一级在前。
pub(crate) fn cat_levels(cp: &str, cats: &Cats) -> String {
    cats.levels
        .iter()
        .rev()
        .map(|l| {
            let pts: String = l
                .iter()
                .enumerate()
                .filter_map(|(i, t)| {
                    Some(format!(
                        "<{cp}pt idx=\"{i}\">{}</{cp}pt>",
                        esc(t.as_deref()?)
                    ))
                })
                .collect();
            format!("<{cp}lvl ptCount=\"{}\">{pts}</{cp}lvl>", l.len())
        })
        .collect()
}

/// 数值的缓存。
pub(crate) fn val_level(cp: &str, vals: &[Option<f64>], format: Option<&str>) -> String {
    let pts: String = vals
        .iter()
        .enumerate()
        .filter_map(|(i, v)| Some(format!("<{cp}pt idx=\"{i}\">{}</{cp}pt>", num((*v)?))))
        .collect();
    format!(
        "<{cp}lvl ptCount=\"{}\" formatCode=\"{}\">{pts}</{cp}lvl>",
        vals.len(),
        esc_attr(format.unwrap_or("General"))
    )
}

/// 一份数据。
pub(crate) fn data_xml(cp: &str, kind: &str, id: u32, cats: Option<&Cats>, v: &Vals) -> String {
    let cat = cats.map_or(String::new(), |c| {
        format!(
            "<{cp}strDim type=\"cat\">{}{}</{cp}strDim>",
            formula(cp, &c.reference, c.by_rows),
            cat_levels(cp, c)
        )
    });
    let role = if hierarchy(kind) { "size" } else { "val" };
    format!(
        "<{cp}data id=\"{id}\">{cat}<{cp}numDim type=\"{role}\">{}{}</{cp}numDim></{cp}data>",
        formula(cp, &v.reference, v.by_rows),
        val_level(cp, &v.values, v.format.as_deref())
    )
}

pub(crate) fn tx_xml(cp: &str, v: &Vals) -> String {
    let f = v
        .name_ref
        .as_deref()
        .map_or(String::new(), |r| format!("<{cp}f>{}</{cp}f>", esc(r)));
    format!(
        "<{cp}tx><{cp}txData>{f}<{cp}v>{}</{cp}v></{cp}txData></{cp}tx>",
        esc(&v.name)
    )
}

/// 系列的 GUID：从内容算出来，同一份请求每次写的字节一样。
pub(crate) fn unique_id(kind: &str, k: usize, cats: Option<&Cats>, v: &Vals) -> String {
    let seed = format!("{kind}|{k}|{cats:?}|{v:?}");
    let hash = |salt: u64| {
        seed.bytes().fold(0xcbf2_9ce4_8422_2325 ^ salt, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        })
    };
    let (a, b) = (hash(0), hash(0x9e37_79b9_7f4a_7c15));
    format!(
        "{{{:08X}-{:04X}-4{:03X}-{:04X}-{:012X}}}",
        a >> 32,
        (a >> 16) & 0xffff,
        a & 0xfff,
        0x8000 | ((b >> 48) & 0x3fff),
        b & 0xffff_ffff_ffff
    )
}

/// 一个系列，`id` 是它那份数据的编号。
pub(crate) fn series_xml(
    cp: &str,
    kind: &str,
    k: usize,
    id: u32,
    cats: Option<&Cats>,
    v: &Vals,
) -> String {
    let see = |value: u8, cat: u8, pos: &str| {
        format!(
            "<{cp}dataLabels{pos}><{cp}visibility seriesName=\"0\" categoryName=\"{cat}\" value=\"{value}\"/></{cp}dataLabels>"
        )
    };
    let (layout, labels, more) = match kind {
        "waterfall" => (
            "waterfall",
            see(1, 0, " pos=\"outEnd\""),
            format!("<{cp}layoutPr><{cp}subtotals/></{cp}layoutPr>"),
        ),
        "funnel" => ("funnel", see(1, 0, ""), String::new()),
        "sunburst" => ("sunburst", see(0, 1, " pos=\"ctr\""), String::new()),
        // 大类名也压在色块上（Excel 新建时的写法）：写成横幅的话，它在块外面，和标签同色就看不见。
        "treemap" => (
            "treemap",
            see(0, 1, " pos=\"inEnd\""),
            format!("<{cp}layoutPr><{cp}parentLabelLayout val=\"overlapping\"/></{cp}layoutPr>"),
        ),
        "box_whisker" => (
            "boxWhisker",
            String::new(),
            format!(
                "<{cp}layoutPr><{cp}visibility meanLine=\"0\" meanMarker=\"1\" nonoutliers=\"0\" outliers=\"1\"/><{cp}statistics quartileMethod=\"exclusive\"/></{cp}layoutPr>"
            ),
        ),
        _ => {
            let how = if cats.is_some() {
                format!("<{cp}aggregation/>")
            } else {
                format!("<{cp}binning intervalClosed=\"r\"/>")
            };
            let axis = if kind == "pareto" {
                format!("<{cp}axisId val=\"1\"/>")
            } else {
                String::new()
            };
            (
                "clusteredColumn",
                String::new(),
                format!("<{cp}layoutPr>{how}</{cp}layoutPr>{axis}"),
            )
        }
    };
    let mut out = format!(
        "<{cp}series layoutId=\"{layout}\" uniqueId=\"{}\">{}{labels}<{cp}dataId val=\"{id}\"/>{more}</{cp}series>",
        unique_id(kind, k, cats, v),
        tx_xml(cp, v)
    );
    if kind == "pareto" {
        out.push_str(&format!(
            "<{cp}series layoutId=\"paretoLine\" ownerIdx=\"0\" uniqueId=\"{}\"><{cp}axisId val=\"2\"/></{cp}series>",
            unique_id("pareto_line", k, cats, v)
        ));
    }
    out
}

fn axes_xml(cp: &str, kind: &str) -> String {
    let cat = |id: u8, gap: &str| {
        format!(
            "<{cp}axis id=\"{id}\"><{cp}catScaling gapWidth=\"{gap}\"/><{cp}tickLabels/></{cp}axis>"
        )
    };
    let gap = match kind {
        "sunburst" | "treemap" => return String::new(),
        "funnel" => return cat(1, "0.06"),
        "waterfall" => "0.5",
        "box_whisker" => "1",
        _ => "0",
    };
    let value = format!(
        "<{cp}axis id=\"1\"><{cp}valScaling/><{cp}majorGridlines/><{cp}tickLabels/></{cp}axis>"
    );
    let percent = if kind == "pareto" {
        format!(
            "<{cp}axis id=\"2\"><{cp}valScaling max=\"1\" min=\"0\"/><{cp}units unit=\"percentage\"/><{cp}tickLabels/></{cp}axis>"
        )
    } else {
        String::new()
    };
    format!("{}{value}{percent}", cat(0, gap))
}

/// 一整份新的部件，还没加样子。
pub(crate) fn chart_xml(kind: &str, feed: &Feed) -> String {
    let cp = "cx:";
    let cats = feed.cats.as_ref();
    let (mut data, mut sers) = (String::new(), String::new());
    for (k, v) in feed.series.iter().enumerate() {
        data.push_str(&data_xml(cp, kind, k as u32, cats, v));
        sers.push_str(&series_xml(cp, kind, k, k as u32, cats, v));
    }
    let legend = if kind == "waterfall" || feed.series.len() > 1 {
        "<cx:legend pos=\"t\" align=\"ctr\" overlay=\"0\"/>"
    } else {
        ""
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<cx:chartSpace xmlns:a=\"{A_NS}\" xmlns:r=\"{REL_NS}\" xmlns:cx=\"{CX}\"><cx:chartData>{data}</cx:chartData><cx:chart><cx:plotArea><cx:plotAreaRegion>{sers}</cx:plotAreaRegion>{}</cx:plotArea>{legend}</cx:chart></cx:chartSpace>",
        axes_xml(cp, kind)
    )
}
