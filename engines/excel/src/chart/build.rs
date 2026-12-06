//! 写新图的 XML：整张 chart 部件、一个系列、绘图区里的一种图、坐标轴、标题、drawing 里的锚点。
//! `cp`、`ap` 是 chart 和 DrawingML 命名空间在那份 XML 里的前缀（带冒号）。
use super::pkg::{A_NS, C_NS, REL_NS, XDR_NS};
use crate::xml::patch::El;
use crate::xml::{esc, esc_attr};

/// 分类：数（numRef）或文字（strRef）。
#[derive(Debug, Clone)]
pub(crate) struct Cat {
    pub reference: String,
    /// 都是数时给数，否则给字。
    pub nums: Option<Vec<Option<f64>>>,
    pub texts: Vec<Option<String>>,
}

/// 一个系列：名字、分类、值的引用和当前的值。
#[derive(Debug, Clone)]
pub(crate) struct Series {
    pub name_ref: String,
    pub name: String,
    pub cat: Option<Cat>,
    pub val_ref: String,
    pub vals: Vec<Option<f64>>,
}

fn num(x: f64) -> String {
    format!("{x}")
}

fn pts_num(cp: &str, vals: &[Option<f64>]) -> String {
    let mut out = format!(
        "<{cp}formatCode>General</{cp}formatCode><{cp}ptCount val=\"{}\"/>",
        vals.len()
    );
    for (i, v) in vals.iter().enumerate() {
        if let Some(v) = v {
            out.push_str(&format!(
                "<{cp}pt idx=\"{i}\"><{cp}v>{}</{cp}v></{cp}pt>",
                num(*v)
            ));
        }
    }
    out
}

fn pts_str(cp: &str, vals: &[Option<String>]) -> String {
    let mut out = format!("<{cp}ptCount val=\"{}\"/>", vals.len());
    for (i, v) in vals.iter().enumerate() {
        if let Some(v) = v {
            out.push_str(&format!(
                "<{cp}pt idx=\"{i}\"><{cp}v>{}</{cp}v></{cp}pt>",
                esc(v)
            ));
        }
    }
    out
}

pub(crate) fn tx_xml(cp: &str, s: &Series) -> String {
    format!(
        "<{cp}tx><{cp}strRef><{cp}f>{}</{cp}f><{cp}strCache>{}</{cp}strCache></{cp}strRef></{cp}tx>",
        esc(&s.name_ref),
        pts_str(cp, &[Some(s.name.clone()).filter(|n| !n.is_empty())])
    )
}

pub(crate) fn cat_xml(cp: &str, s: &Series) -> String {
    let Some(c) = &s.cat else {
        return String::new();
    };
    match &c.nums {
        Some(nums) => format!(
            "<{cp}cat><{cp}numRef><{cp}f>{}</{cp}f><{cp}numCache>{}</{cp}numCache></{cp}numRef></{cp}cat>",
            esc(&c.reference),
            pts_num(cp, nums)
        ),
        None => format!(
            "<{cp}cat><{cp}strRef><{cp}f>{}</{cp}f><{cp}strCache>{}</{cp}strCache></{cp}strRef></{cp}cat>",
            esc(&c.reference),
            pts_str(cp, &c.texts)
        ),
    }
}

pub(crate) fn val_xml(cp: &str, s: &Series) -> String {
    format!(
        "<{cp}val><{cp}numRef><{cp}f>{}</{cp}f><{cp}numCache>{}</{cp}numCache></{cp}numRef></{cp}val>",
        esc(&s.val_ref),
        pts_num(cp, &s.vals)
    )
}

/// 一个新系列。
pub(crate) fn ser_xml(cp: &str, kind: &str, idx: u32, order: u32, s: &Series) -> String {
    let head = format!(
        "<{cp}ser><{cp}idx val=\"{idx}\"/><{cp}order val=\"{order}\"/>{}",
        tx_xml(cp, s)
    );
    let mid = match kind {
        "column" | "bar" => format!("<{cp}invertIfNegative val=\"0\"/>"),
        "line" => format!("<{cp}marker><{cp}symbol val=\"none\"/></{cp}marker>"),
        _ => String::new(),
    };
    let tail = if kind == "line" {
        format!("<{cp}smooth val=\"0\"/>")
    } else {
        String::new()
    };
    format!(
        "{head}{mid}{}{}{tail}</{cp}ser>",
        cat_xml(cp, s),
        val_xml(cp, s)
    )
}

/// 系列里各种子元素在三种图里的先后（按 schema）。
fn ser_order(kind: &str) -> &'static [&'static str] {
    match kind {
        "column" | "bar" => &[
            "idx",
            "order",
            "tx",
            "spPr",
            "invertIfNegative",
            "pictureOptions",
            "dPt",
            "dLbls",
            "trendline",
            "errBars",
            "cat",
            "val",
            "shape",
            "extLst",
        ],
        "line" => &[
            "idx",
            "order",
            "tx",
            "spPr",
            "marker",
            "dPt",
            "dLbls",
            "trendline",
            "errBars",
            "cat",
            "val",
            "smooth",
            "extLst",
        ],
        _ => &[
            "idx",
            "order",
            "tx",
            "spPr",
            "explosion",
            "dPt",
            "dLbls",
            "cat",
            "val",
            "extLst",
        ],
    }
}

/// 一个已有的系列换上新数据：留着原来的格式（颜色、标记、数据标签……），换掉 tx、cat、val。
/// `keep_only` 时（换了类型）只留 idx、order、tx、spPr，再按新类型补上必要的元素。交回新 XML 和丢掉了什么。
pub(crate) fn merged_ser(
    cp: &str,
    old: &El,
    xml: &str,
    kind: &str,
    new: Option<&Series>,
    keep_only: bool,
) -> (String, Vec<&'static str>) {
    let order = ser_order(kind);
    let mut parts: Vec<(usize, String)> = vec![];
    let mut dropped = vec![];
    let rank = |l: &str| order.iter().position(|o| *o == l);
    for c in &old.children {
        let l = c.local();
        if new.is_some() && matches!(l, "tx" | "cat" | "val") {
            continue;
        }
        if keep_only && !matches!(l, "idx" | "order" | "tx" | "spPr" | "cat" | "val") {
            match l {
                "dLbls" => dropped.push("数据标签"),
                "dPt" => dropped.push("单个点的格式"),
                "trendline" => dropped.push("趋势线"),
                "errBars" => dropped.push("误差线"),
                _ => {}
            }
            continue;
        }
        match rank(l) {
            Some(r) => parts.push((r, c.raw(xml).to_string())),
            None => {
                dropped.push("认不出的系列设置");
            }
        }
    }
    if let Some(s) = new {
        parts.push((rank("tx").unwrap_or(2), tx_xml(cp, s)));
        let cat = cat_xml(cp, s);
        if !cat.is_empty() {
            parts.push((rank("cat").unwrap_or(10), cat));
        }
        parts.push((rank("val").unwrap_or(11), val_xml(cp, s)));
    }
    if keep_only {
        match kind {
            "column" | "bar" => parts.push((
                rank("invertIfNegative").unwrap(),
                format!("<{cp}invertIfNegative val=\"0\"/>"),
            )),
            "line" => parts.push((rank("smooth").unwrap(), format!("<{cp}smooth val=\"0\"/>"))),
            _ => {}
        }
    }
    parts.sort_by_key(|(r, _)| *r);
    dropped.dedup();
    let open = &xml[old.start..old.inner];
    let open = if old.empty {
        format!("<{}>", old.name)
    } else {
        open.to_string()
    };
    (
        format!(
            "{open}{}</{}>",
            parts.into_iter().map(|(_, s)| s).collect::<String>(),
            old.name
        ),
        dropped,
    )
}

/// 绘图区里的一种图（系列已写好）。`ax` 是两根坐标轴的编号（饼图没有）；`grouping` 是原来的堆积方式。
pub(crate) fn plot_xml(
    cp: &str,
    kind: &str,
    sers: &str,
    ax: Option<(u32, u32)>,
    grouping: Option<&str>,
) -> String {
    let axes = ax.map_or(String::new(), |(a, b)| {
        format!("<{cp}axId val=\"{a}\"/><{cp}axId val=\"{b}\"/>")
    });
    let stacked = matches!(grouping, Some("stacked" | "percentStacked"));
    match kind {
        "column" | "bar" => {
            let dir = if kind == "bar" { "bar" } else { "col" };
            let g = if stacked {
                grouping.unwrap()
            } else {
                "clustered"
            };
            let overlap = if stacked {
                format!("<{cp}overlap val=\"100\"/>")
            } else {
                String::new()
            };
            format!(
                "<{cp}barChart><{cp}barDir val=\"{dir}\"/><{cp}grouping val=\"{g}\"/><{cp}varyColors val=\"0\"/>{sers}<{cp}gapWidth val=\"150\"/>{overlap}{axes}</{cp}barChart>"
            )
        }
        "line" => {
            let g = if stacked {
                grouping.unwrap()
            } else {
                "standard"
            };
            format!(
                "<{cp}lineChart><{cp}grouping val=\"{g}\"/><{cp}varyColors val=\"0\"/>{sers}<{cp}marker val=\"1\"/>{axes}</{cp}lineChart>"
            )
        }
        _ => format!(
            "<{cp}pieChart><{cp}varyColors val=\"1\"/>{sers}<{cp}firstSliceAng val=\"0\"/></{cp}pieChart>"
        ),
    }
}

/// 分类轴和数值轴。条形图的分类轴在左边。
pub(crate) fn axes_xml(cp: &str, kind: &str, (cat, val): (u32, u32)) -> String {
    let (cat_pos, val_pos) = if kind == "bar" {
        ("l", "b")
    } else {
        ("b", "l")
    };
    format!(
        "<{cp}catAx><{cp}axId val=\"{cat}\"/><{cp}scaling><{cp}orientation val=\"minMax\"/></{cp}scaling><{cp}delete val=\"0\"/><{cp}axPos val=\"{cat_pos}\"/><{cp}numFmt formatCode=\"General\" sourceLinked=\"1\"/><{cp}majorTickMark val=\"out\"/><{cp}minorTickMark val=\"none\"/><{cp}tickLblPos val=\"nextTo\"/><{cp}crossAx val=\"{val}\"/><{cp}crosses val=\"autoZero\"/><{cp}auto val=\"1\"/><{cp}lblAlgn val=\"ctr\"/><{cp}lblOffset val=\"100\"/><{cp}noMultiLvlLbl val=\"0\"/></{cp}catAx><{cp}valAx><{cp}axId val=\"{val}\"/><{cp}scaling><{cp}orientation val=\"minMax\"/></{cp}scaling><{cp}delete val=\"0\"/><{cp}axPos val=\"{val_pos}\"/><{cp}majorGridlines/><{cp}numFmt formatCode=\"General\" sourceLinked=\"1\"/><{cp}majorTickMark val=\"out\"/><{cp}minorTickMark val=\"none\"/><{cp}tickLblPos val=\"nextTo\"/><{cp}crossAx val=\"{cat}\"/><{cp}crosses val=\"autoZero\"/><{cp}crossBetween val=\"between\"/></{cp}valAx>"
    )
}

/// 标题。`ap` 是 DrawingML 的前缀；`declare` 时在 `rich` 上声明它。
pub(crate) fn title_xml(cp: &str, ap: &str, declare: bool, text: &str) -> String {
    let ns = if declare {
        format!(" xmlns:{}=\"{A_NS}\"", ap.trim_end_matches(':'))
    } else {
        String::new()
    };
    let paras: String = text
        .split('\n')
        .map(|line| {
            format!(
                "<{ap}p><{ap}pPr><{ap}defRPr/></{ap}pPr><{ap}r><{ap}t>{}</{ap}t></{ap}r></{ap}p>",
                esc(line)
            )
        })
        .collect();
    format!(
        "<{cp}title><{cp}tx><{cp}rich{ns}><{ap}bodyPr/><{ap}lstStyle/>{paras}</{cp}rich></{cp}tx><{cp}overlay val=\"0\"/></{cp}title>"
    )
}

/// 改已有标题的字：只换 `c:tx`。原来是 `c:rich` 的，留着它的 `bodyPr`、`lstStyle`，第一段的 `pPr` 和第一段字的
/// `rPr`（字体、字号、颜色）套到每一段；没有的照新标题写。标题的位置、底色这些在 `c:tx` 外面，不动。
pub(crate) fn title_tx(
    cp: &str,
    ap: &str,
    declare: bool,
    text: &str,
    rich: Option<&El>,
    xml: &str,
) -> String {
    let Some(rich) = rich.filter(|r| !r.empty) else {
        let ns = if declare {
            format!(" xmlns:{}=\"{A_NS}\"", ap.trim_end_matches(':'))
        } else {
            String::new()
        };
        let paras: String = text
            .split('\n')
            .map(|line| {
                format!(
                    "<{ap}p><{ap}pPr><{ap}defRPr/></{ap}pPr><{ap}r><{ap}t>{}</{ap}t></{ap}r></{ap}p>",
                    esc(line)
                )
            })
            .collect();
        return format!(
            "<{cp}tx><{cp}rich{ns}><{ap}bodyPr/><{ap}lstStyle/>{paras}</{cp}rich></{cp}tx>"
        );
    };
    let first_p = rich.child("p");
    // 用原来那段 rich 里 DrawingML 的前缀（声明在它自己或更外面）。
    let ap = rich
        .child("bodyPr")
        .or(first_p)
        .map_or(ap.to_string(), |e| e.prefix().to_string());
    let raw = |e: Option<&El>| e.map_or(String::new(), |e| e.raw(xml).to_string());
    let body = match rich.child("bodyPr") {
        Some(b) => b.raw(xml).to_string(),
        None => format!("<{ap}bodyPr/>"),
    };
    let ppr = match first_p.and_then(|p| p.child("pPr")) {
        Some(x) => x.raw(xml).to_string(),
        None => format!("<{ap}pPr><{ap}defRPr/></{ap}pPr>"),
    };
    let rpr = raw(first_p
        .and_then(|p| p.child("r"))
        .and_then(|r| r.child("rPr")));
    let paras: String = text
        .split('\n')
        .map(|line| {
            format!(
                "<{ap}p>{ppr}<{ap}r>{rpr}<{ap}t>{}</{ap}t></{ap}r></{ap}p>",
                esc(line)
            )
        })
        .collect();
    format!(
        "<{cp}tx>{}{body}{}{paras}</{}></{cp}tx>",
        &xml[rich.start..rich.inner],
        raw(rich.child("lstStyle")),
        rich.name
    )
}

/// 新图的坐标轴编号。
pub(crate) const AXES: (u32, u32) = (500_000_001, 500_000_002);

/// 一整个新的 chart 部件。
pub(crate) fn chart_xml(kind: &str, title: Option<&str>, series: &[Series]) -> String {
    let cp = "c:";
    let sers: String = series
        .iter()
        .enumerate()
        .map(|(i, s)| ser_xml(cp, kind, i as u32, i as u32, s))
        .collect();
    let pie = kind == "pie";
    let ax = (!pie).then_some(AXES);
    let plot = plot_xml(cp, kind, &sers, ax, None);
    let axes = ax.map_or(String::new(), |a| axes_xml(cp, kind, a));
    let (title, deleted) = match title.filter(|t| !t.is_empty()) {
        Some(t) => (title_xml(cp, "a:", false, t), "0"),
        None => (String::new(), if series.len() == 1 { "0" } else { "1" }),
    };
    let legend = if series.len() > 1 || pie {
        "<c:legend><c:legendPos val=\"r\"/><c:overlay val=\"0\"/></c:legend>"
    } else {
        ""
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<c:chartSpace xmlns:c=\"{C_NS}\" xmlns:a=\"{A_NS}\" xmlns:r=\"{REL_NS}\"><c:roundedCorners val=\"0\"/><c:chart>{title}<c:autoTitleDeleted val=\"{deleted}\"/><c:plotArea><c:layout/>{plot}{axes}</c:plotArea>{legend}<c:plotVisOnly val=\"1\"/><c:dispBlanksAs val=\"gap\"/></c:chart></c:chartSpace>"
    )
}

/// drawing 里的一个锚点：`from`、`to` 是 (列, 行)，从 0 数。`xp` 是 drawing 里 spreadsheetDrawing 的前缀。
pub(crate) fn anchor_xml(xp: &str, from: (u32, u32), to: (u32, u32), id: u32, rid: &str) -> String {
    let pos = |tag: &str, (c, r): (u32, u32)| {
        format!(
            "<{xp}{tag}><{xp}col>{c}</{xp}col><{xp}colOff>0</{xp}colOff><{xp}row>{r}</{xp}row><{xp}rowOff>0</{xp}rowOff></{xp}{tag}>"
        )
    };
    format!(
        "<{xp}twoCellAnchor xmlns:a=\"{A_NS}\">{}{}<{xp}graphicFrame macro=\"\"><{xp}nvGraphicFramePr><{xp}cNvPr id=\"{id}\" name=\"{}\"/><{xp}cNvGraphicFramePr/></{xp}nvGraphicFramePr><{xp}xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/></{xp}xfrm><a:graphic><a:graphicData uri=\"{C_NS}\"><c:chart xmlns:c=\"{C_NS}\" xmlns:r=\"{REL_NS}\" r:id=\"{}\"/></a:graphicData></a:graphic></{xp}graphicFrame><{xp}clientData/></{xp}twoCellAnchor>",
        pos("from", from),
        pos("to", to),
        esc_attr(&format!("Chart {id}")),
        esc_attr(rid)
    )
}

/// 一份新的 drawing。
pub(crate) fn drawing_xml(anchors: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<xdr:wsDr xmlns:xdr=\"{XDR_NS}\" xmlns:a=\"{A_NS}\">{anchors}</xdr:wsDr>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn series() -> Vec<Series> {
        vec![Series {
            name_ref: "'销售'!$B$1".into(),
            name: "收入 & 其他".into(),
            cat: Some(Cat {
                reference: "'销售'!$A$2:$A$3".into(),
                nums: None,
                texts: vec![Some("一月".into()), None],
            }),
            val_ref: "'销售'!$B$2:$B$3".into(),
            vals: vec![Some(3.5), None],
        }]
    }

    #[test]
    fn a_new_chart_parses_and_escapes() {
        let xml = chart_xml("column", Some("A<B"), &series());
        let root = crate::xml::patch::parse(&xml).unwrap();
        let doc = super::super::model::chart_doc(&xml, false).unwrap();
        assert_eq!(doc.kind, "column");
        assert_eq!(doc.title.as_deref(), Some("A<B"));
        assert_eq!(doc.series[0].name.as_deref(), Some("收入 & 其他"));
        assert_eq!(doc.series[0].values.as_deref(), Some("'销售'!$B$2:$B$3"));
        assert!(root.path(&["chart", "plotArea", "catAx"]).is_some());
        let pie = chart_xml("pie", None, &series());
        assert!(!pie.contains("catAx") && pie.contains("varyColors val=\"1\""));
    }
}
