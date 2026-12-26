//! 写新图的 XML：整张 chart 部件、一个系列、绘图区里的一种图、坐标轴、标题、drawing 里的锚点。
//! `cp`、`ap` 是 chart 和 DrawingML 命名空间在那份 XML 里的前缀（带冒号）。
use super::style::Font;
use crate::pkg::{A_NS, C_NS, REL_NS};
use crate::xml::patch::El;
use crate::xml::{esc, esc_attr};

/// 分类：数（numRef）或文字（strRef）。
#[derive(Debug, Clone)]
pub(crate) struct Cat {
    pub reference: String,
    /// 都是数时给数，否则给字。
    pub nums: Option<Vec<Option<f64>>>,
    pub texts: Vec<Option<String>>,
    /// 数的格式码，写进缓存；没给是 `General`。
    pub format: Option<String>,
}

/// 一个系列：名字、分类、值的引用和当前的值。
#[derive(Debug, Clone)]
pub(crate) struct Series {
    pub name_ref: String,
    pub name: String,
    pub cat: Option<Cat>,
    pub val_ref: String,
    pub vals: Vec<Option<f64>>,
    /// 值的格式码，写进缓存；没给是 `General`。
    pub format: Option<String>,
}

fn num(x: f64) -> String {
    format!("{x}")
}

fn pts_num(cp: &str, vals: &[Option<f64>], format: Option<&str>) -> String {
    let mut out = format!(
        "<{cp}formatCode>{}</{cp}formatCode><{cp}ptCount val=\"{}\"/>",
        esc(format.unwrap_or("General")),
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

/// 分类（`tag` 是 `cat`，散点图是 `xVal`）。
fn cat_as(cp: &str, s: &Series, tag: &str) -> String {
    let Some(c) = &s.cat else {
        return String::new();
    };
    match &c.nums {
        Some(nums) => format!(
            "<{cp}{tag}><{cp}numRef><{cp}f>{}</{cp}f><{cp}numCache>{}</{cp}numCache></{cp}numRef></{cp}{tag}>",
            esc(&c.reference),
            pts_num(cp, nums, c.format.as_deref())
        ),
        None => format!(
            "<{cp}{tag}><{cp}strRef><{cp}f>{}</{cp}f><{cp}strCache>{}</{cp}strCache></{cp}strRef></{cp}{tag}>",
            esc(&c.reference),
            pts_str(cp, &c.texts)
        ),
    }
}

fn val_as(cp: &str, s: &Series, tag: &str) -> String {
    format!(
        "<{cp}{tag}><{cp}numRef><{cp}f>{}</{cp}f><{cp}numCache>{}</{cp}numCache></{cp}numRef></{cp}{tag}>",
        esc(&s.val_ref),
        pts_num(cp, &s.vals, s.format.as_deref())
    )
}

/// 系列的数据：(分类那个元素, 值那个元素)，散点图是 `xVal`、`yVal`。
fn data_tags(kind: &str) -> (&'static str, &'static str) {
    if kind == "scatter" {
        ("xVal", "yVal")
    } else {
        ("cat", "val")
    }
}

/// 新的折线系列明确关闭标记，避免 Office 自动选择形状和颜色。
fn line_marker(cp: &str) -> String {
    format!("<{cp}marker><{cp}symbol val=\"none\"/></{cp}marker>")
}

/// 一个新系列。
pub(crate) fn ser_xml(cp: &str, kind: &str, idx: u32, order: u32, s: &Series) -> String {
    let head = format!(
        "<{cp}ser><{cp}idx val=\"{idx}\"/><{cp}order val=\"{order}\"/>{}",
        tx_xml(cp, s)
    );
    let mid = match kind {
        "column" | "bar" => format!("<{cp}invertIfNegative val=\"0\"/>"),
        "line" => line_marker(cp),
        // 散点图只有标记：线是 noFill。
        "scatter" => format!(
            "<{cp}spPr><a:ln w=\"19050\" cap=\"rnd\" xmlns:a=\"{A_NS}\"><a:noFill/><a:round/></a:ln></{cp}spPr><{cp}marker><{cp}symbol val=\"circle\"/><{cp}size val=\"5\"/></{cp}marker>"
        ),
        _ => String::new(),
    };
    let tail = if matches!(kind, "line" | "scatter") {
        format!("<{cp}smooth val=\"0\"/>")
    } else {
        String::new()
    };
    let (ct, vt) = data_tags(kind);
    format!(
        "{head}{mid}{}{}{tail}</{cp}ser>",
        cat_as(cp, s, ct),
        val_as(cp, s, vt)
    )
}

/// 系列里各种子元素在各种图里的先后（按 schema）。
pub(crate) fn ser_order(kind: &str) -> &'static [&'static str] {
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
        "area" => &[
            "idx",
            "order",
            "tx",
            "spPr",
            "pictureOptions",
            "dPt",
            "dLbls",
            "trendline",
            "errBars",
            "cat",
            "val",
            "extLst",
        ],
        "scatter" => &[
            "idx",
            "order",
            "tx",
            "spPr",
            "marker",
            "dPt",
            "dLbls",
            "trendline",
            "errBars",
            "xVal",
            "yVal",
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

/// 一个已有的系列换上新数据：留着原来的格式（颜色、标记、数据标签……），换掉 tx、cat、val（散点图 xVal、yVal）。
/// `keep_only` 时（换了绘图元素）只留通用元素（柱、条、面积之间换时也留逐点设置），再按新类型补上必要的元素（数据
/// 标签的位置合不合新类型由 `combo` 再看）。交回新 XML 和丢掉了什么。
pub(crate) fn merged_ser(
    cp: &str,
    old: &El,
    xml: &str,
    kind: &str,
    new: Option<&Series>,
    old_kind: &str,
    preserve_points: bool,
) -> (String, Vec<&'static str>) {
    let keep_only = element(old_kind) != element(kind);
    let keep_points = preserve_points
        && matches!(old_kind, "column" | "bar" | "area")
        && matches!(kind, "column" | "bar" | "area");
    let order = ser_order(kind);
    let mut parts: Vec<(usize, String)> = vec![];
    let mut dropped = vec![];
    let rank = |l: &str| order.iter().position(|o| *o == l);
    let mut last = 0;
    for c in &old.children {
        let l = c.local();
        if l.is_empty() {
            parts.push((last, c.raw(xml).to_string()));
            continue;
        }
        if new.is_some() && matches!(l, "tx" | "cat" | "val" | "xVal" | "yVal") {
            continue;
        }
        if keep_only
            && !(matches!(l, "idx" | "order" | "tx" | "spPr" | "dLbls" | "cat" | "val")
                || (l == "dPt" && keep_points))
        {
            match l {
                "dPt" => dropped.push("单个点的格式"),
                "trendline" => dropped.push("趋势线"),
                "errBars" => dropped.push("误差线"),
                _ => {}
            }
            continue;
        }
        match rank(l) {
            Some(r) => {
                last = r;
                parts.push((r, c.raw(xml).to_string()));
            }
            None => {
                dropped.push("认不出的系列设置");
            }
        }
    }
    if let Some(s) = new {
        let (ct, vt) = data_tags(kind);
        parts.push((rank("tx").unwrap_or(2), tx_xml(cp, s)));
        let cat = cat_as(cp, s, ct);
        if !cat.is_empty() {
            parts.push((rank(ct).unwrap_or(10), cat));
        }
        parts.push((rank(vt).unwrap_or(11), val_as(cp, s, vt)));
    }
    if keep_only {
        match kind {
            "column" | "bar" => parts.push((
                rank("invertIfNegative").unwrap(),
                format!("<{cp}invertIfNegative val=\"0\"/>"),
            )),
            "line" => {
                if matches!(old_kind, "column" | "bar" | "area" | "pie") {
                    parts.push((rank("marker").unwrap(), line_marker(cp)));
                }
                parts.push((rank("smooth").unwrap(), format!("<{cp}smooth val=\"0\"/>")));
            }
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

/// 绘图区里的一种图（系列已写好）。`ax` 是两根坐标轴的编号（饼图没有）；`grouping` 是原来的堆积方式；`ext` 是
/// 接在最后的 `c:extLst`（隐藏的系列，没有就空）。
pub(crate) fn plot_xml(
    cp: &str,
    kind: &str,
    sers: &str,
    ax: Option<(u32, u32)>,
    grouping: Option<&str>,
    ext: &str,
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
                "<{cp}barChart><{cp}barDir val=\"{dir}\"/><{cp}grouping val=\"{g}\"/><{cp}varyColors val=\"0\"/>{sers}<{cp}gapWidth val=\"150\"/>{overlap}{axes}{ext}</{cp}barChart>"
            )
        }
        "line" | "area" => {
            let g = if stacked {
                grouping.unwrap()
            } else {
                "standard"
            };
            let (tag, marker) = if kind == "line" {
                ("lineChart", format!("<{cp}marker val=\"1\"/>"))
            } else {
                ("areaChart", String::new())
            };
            format!(
                "<{cp}{tag}><{cp}grouping val=\"{g}\"/><{cp}varyColors val=\"0\"/>{sers}{marker}{axes}{ext}</{cp}{tag}>"
            )
        }
        "scatter" => format!(
            "<{cp}scatterChart><{cp}scatterStyle val=\"lineMarker\"/><{cp}varyColors val=\"0\"/>{sers}{axes}{ext}</{cp}scatterChart>"
        ),
        _ => format!(
            "<{cp}pieChart><{cp}varyColors val=\"1\"/>{sers}<{cp}firstSliceAng val=\"0\"/>{ext}</{cp}pieChart>"
        ),
    }
}

/// 绘图元素的名字。
pub(crate) fn element(kind: &str) -> &'static str {
    match kind {
        "column" | "bar" => "barChart",
        "line" => "lineChart",
        "area" => "areaChart",
        "scatter" => "scatterChart",
        _ => "pieChart",
    }
}

/// 数值轴的 `crossBetween`：只有面积（散点）的 `midCat`，有柱、折线的 `between`。
pub(crate) fn cross_between(kinds: &[&str]) -> &'static str {
    if !kinds.is_empty() && kinds.iter().all(|k| matches!(*k, "area" | "scatter")) {
        "midCat"
    } else {
        "between"
    }
}

/// 分类轴和数值轴。条形图的分类轴在左边；散点图是两根数值轴。`between` 是数值轴的 `crossBetween`。
pub(crate) fn axes_xml(cp: &str, kind: &str, ids: (u32, u32), between: &str) -> String {
    if kind == "scatter" {
        return scatter_axes_xml(cp, ids);
    }
    let (cat, val) = ids;
    let (cat_pos, val_pos) = if kind == "bar" {
        ("l", "b")
    } else {
        ("b", "l")
    };
    format!(
        "<{cp}catAx><{cp}axId val=\"{cat}\"/><{cp}scaling><{cp}orientation val=\"minMax\"/></{cp}scaling><{cp}delete val=\"0\"/><{cp}axPos val=\"{cat_pos}\"/><{cp}numFmt formatCode=\"General\" sourceLinked=\"1\"/><{cp}majorTickMark val=\"out\"/><{cp}minorTickMark val=\"none\"/><{cp}tickLblPos val=\"nextTo\"/><{cp}crossAx val=\"{val}\"/><{cp}crosses val=\"autoZero\"/><{cp}auto val=\"1\"/><{cp}lblAlgn val=\"ctr\"/><{cp}lblOffset val=\"100\"/><{cp}noMultiLvlLbl val=\"0\"/></{cp}catAx><{cp}valAx><{cp}axId val=\"{val}\"/><{cp}scaling><{cp}orientation val=\"minMax\"/></{cp}scaling><{cp}delete val=\"0\"/><{cp}axPos val=\"{val_pos}\"/><{cp}majorGridlines/><{cp}numFmt formatCode=\"General\" sourceLinked=\"1\"/><{cp}majorTickMark val=\"out\"/><{cp}minorTickMark val=\"none\"/><{cp}tickLblPos val=\"nextTo\"/><{cp}crossAx val=\"{cat}\"/><{cp}crosses val=\"autoZero\"/><{cp}crossBetween val=\"{between}\"/></{cp}valAx>"
    )
}

/// 散点图的两根数值轴：x 在下，y 在左带主网格线。
fn scatter_axes_xml(cp: &str, (x, y): (u32, u32)) -> String {
    let ax = |id: u32, pos: &str, grid: &str, cross: u32| {
        format!(
            "<{cp}valAx><{cp}axId val=\"{id}\"/><{cp}scaling><{cp}orientation val=\"minMax\"/></{cp}scaling><{cp}delete val=\"0\"/><{cp}axPos val=\"{pos}\"/>{grid}<{cp}numFmt formatCode=\"General\" sourceLinked=\"1\"/><{cp}majorTickMark val=\"out\"/><{cp}minorTickMark val=\"none\"/><{cp}tickLblPos val=\"nextTo\"/><{cp}crossAx val=\"{cross}\"/><{cp}crosses val=\"autoZero\"/><{cp}crossBetween val=\"midCat\"/></{cp}valAx>"
        )
    };
    format!(
        "{}{}",
        ax(x, "b", "", y),
        ax(y, "l", &format!("<{cp}majorGridlines/>"), x)
    )
}

/// 次坐标轴那一组：数值轴在右边（条形图在上面）、和分类轴在最大处交叉、没有网格线；分类轴藏着（`delete` 1）。
/// 照 Excel 存的先后，数值轴在前。
pub(crate) fn secondary_axes_xml(
    cp: &str,
    kind: &str,
    (cat, val): (u32, u32),
    between: &str,
) -> String {
    let (cat_pos, val_pos) = if kind == "bar" {
        ("r", "t")
    } else {
        ("b", "r")
    };
    format!(
        "<{cp}valAx><{cp}axId val=\"{val}\"/><{cp}scaling><{cp}orientation val=\"minMax\"/></{cp}scaling><{cp}delete val=\"0\"/><{cp}axPos val=\"{val_pos}\"/><{cp}numFmt formatCode=\"General\" sourceLinked=\"1\"/><{cp}majorTickMark val=\"out\"/><{cp}minorTickMark val=\"none\"/><{cp}tickLblPos val=\"nextTo\"/><{cp}crossAx val=\"{cat}\"/><{cp}crosses val=\"max\"/><{cp}crossBetween val=\"{between}\"/></{cp}valAx><{cp}catAx><{cp}axId val=\"{cat}\"/><{cp}scaling><{cp}orientation val=\"minMax\"/></{cp}scaling><{cp}delete val=\"1\"/><{cp}axPos val=\"{cat_pos}\"/><{cp}majorTickMark val=\"out\"/><{cp}minorTickMark val=\"none\"/><{cp}tickLblPos val=\"nextTo\"/><{cp}crossAx val=\"{val}\"/><{cp}crosses val=\"autoZero\"/><{cp}auto val=\"1\"/><{cp}lblAlgn val=\"ctr\"/><{cp}lblOffset val=\"100\"/><{cp}noMultiLvlLbl val=\"0\"/></{cp}catAx>"
    )
}

/// 标题。`ap` 是 DrawingML 的前缀；`declare` 时在 `rich` 上声明它。
pub(crate) fn title_xml(
    cp: &str,
    ap: &str,
    declare: bool,
    text: &str,
    font: Option<Font>,
) -> String {
    titled(cp, ap, declare, text, false, font)
}

/// 标题（坐标轴的也用）：`vertical` 时字转 90°（竖着的轴），照 Excel 写 `bodyPr rot="-5400000" vert="horz"`。
/// `font` 没给就照 Excel 默认的大小和粗细。
pub(crate) fn titled(
    cp: &str,
    ap: &str,
    declare: bool,
    text: &str,
    vertical: bool,
    font: Option<Font>,
) -> String {
    let ns = if declare {
        format!(" xmlns:{}=\"{A_NS}\"", ap.trim_end_matches(':'))
    } else {
        String::new()
    };
    let (defaults, rpr) = match font {
        None => (format!("<{ap}defRPr/>"), String::new()),
        Some(f) => {
            let fill = format!("<{ap}solidFill><{ap}schemeClr val=\"tx1\"/></{ap}solidFill>");
            (
                format!(r#"<{ap}defRPr sz="{}" b="0">{fill}</{ap}defRPr>"#, f.size),
                format!(
                    r#"<{ap}rPr lang="zh-CN" sz="{}" b="0">{fill}</{ap}rPr>"#,
                    f.size
                ),
            )
        }
    };
    let paras: String = text
        .split('\n')
        .map(|line| {
            format!(
                "<{ap}p><{ap}pPr>{defaults}</{ap}pPr><{ap}r>{rpr}<{ap}t>{}</{ap}t></{ap}r></{ap}p>",
                esc(line)
            )
        })
        .collect();
    let body = if vertical {
        format!("<{ap}bodyPr rot=\"-5400000\" vert=\"horz\"/>")
    } else {
        format!("<{ap}bodyPr/>")
    };
    format!(
        "<{cp}title><{cp}tx><{cp}rich{ns}>{body}<{ap}lstStyle/>{paras}</{cp}rich></{cp}tx><{cp}overlay val=\"0\"/></{cp}title>"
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

/// 一整个新的 chart 部件（一种图；组合、样子由 `combo`、`style` 再改）。
pub(crate) fn chart_xml(
    kind: &str,
    title: Option<&str>,
    series: &[Series],
    cancel: Option<&crate::Cancel>,
) -> crate::Result<String> {
    let cp = "c:";
    let sers: String = series
        .iter()
        .enumerate()
        .map(|(i, s)| {
            crate::cancel::check(cancel)?;
            Ok(ser_xml(cp, kind, i as u32, i as u32, s))
        })
        .collect::<crate::Result<String>>()?;
    let pie = kind == "pie";
    let ax = (!pie).then_some(AXES);
    let plot = plot_xml(cp, kind, &sers, ax, None, "");
    let axes = ax.map_or(String::new(), |a| {
        axes_xml(cp, kind, a, cross_between(&[kind]))
    });
    let (title, deleted) = match title.filter(|t| !t.is_empty()) {
        Some(t) => (title_xml(cp, "a:", false, t, None), "0"),
        None => (String::new(), if series.len() == 1 { "0" } else { "1" }),
    };
    let legend = if series.len() > 1 || pie {
        "<c:legend><c:legendPos val=\"r\"/><c:overlay val=\"0\"/></c:legend>"
    } else {
        ""
    };
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<c:chartSpace xmlns:c=\"{C_NS}\" xmlns:a=\"{A_NS}\" xmlns:r=\"{REL_NS}\"><c:roundedCorners val=\"0\"/><c:chart>{title}<c:autoTitleDeleted val=\"{deleted}\"/><c:plotArea><c:layout/>{plot}{axes}</c:plotArea>{legend}<c:plotVisOnly val=\"1\"/><c:dispBlanksAs val=\"gap\"/></c:chart></c:chartSpace>"
    ))
}

/// 图在 drawing 里的外壳：普通图是 `graphicFrame`；新式图表包一层 `mc:AlternateContent`，老版本看到的是一个
/// 写着说明的框（照 Excel 写的，框的编号写 0，不和别的重复）。`nv`、`xfrm` 是 `graphicFrame` 里那两段的原文。
/// `ns` 是写在 DrawingML 元素上的声明（外面已经声明了 `a` 的给空串），`ex` 是新式图表的图型。
fn host_xml(xp: &str, nv: &str, xfrm: &str, rid: &str, ns: &str, ex: Option<&str>) -> String {
    let frame = |uri: &str, cp: &str| {
        format!(
            "<{xp}graphicFrame macro=\"\">{nv}{xfrm}<a:graphic{ns}><a:graphicData uri=\"{uri}\"><{cp}:chart xmlns:{cp}=\"{uri}\" xmlns:r=\"{REL_NS}\" r:id=\"{}\"/></a:graphicData></a:graphic></{xp}graphicFrame>",
            esc_attr(rid)
        )
    };
    let Some(kind) = ex else {
        return frame(C_NS, "c");
    };
    // 漏斗图比另外几种晚一版。
    let (need, uri) = if kind == "funnel" {
        (
            "cx2",
            "http://schemas.microsoft.com/office/drawing/2015/10/21/chartex",
        )
    } else {
        (
            "cx1",
            "http://schemas.microsoft.com/office/drawing/2015/9/8/chartex",
        )
    };
    format!(
        "<mc:AlternateContent xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\"><mc:Choice xmlns:{need}=\"{uri}\" Requires=\"{need}\">{}</mc:Choice><mc:Fallback><{xp}sp macro=\"\" textlink=\"\"><{xp}nvSpPr><{xp}cNvPr id=\"0\" name=\"\"/><{xp}cNvSpPr><a:spLocks{ns} noTextEdit=\"1\"/></{xp}cNvSpPr></{xp}nvSpPr><{xp}spPr{ns}><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"4572000\" cy=\"2743200\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:solidFill><a:prstClr val=\"white\"/></a:solidFill><a:ln w=\"1\"><a:solidFill><a:prstClr val=\"green\"/></a:solidFill></a:ln></{xp}spPr><{xp}txBody{ns}><a:bodyPr vertOverflow=\"clip\" horzOverflow=\"clip\"/><a:lstStyle/><a:p><a:r><a:rPr lang=\"zh-CN\" sz=\"1100\"/><a:t>这个版本的 Excel 画不了这种图表。编辑这个框或另存成别的格式会让图表再也打不开。</a:t></a:r></a:p></{xp}txBody></{xp}sp></mc:Fallback></mc:AlternateContent>",
        frame(
            "http://schemas.microsoft.com/office/drawing/2014/chartex",
            "cx"
        )
    )
}

/// drawing 里的一个锚点：`from`、`to` 是 (列, 行)，从 0 数。`xp` 是 drawing 里 spreadsheetDrawing 的前缀；
/// `ex` 是新式图表的图型。
pub(crate) fn anchor_xml(
    xp: &str,
    from: (u32, u32),
    to: (u32, u32),
    id: u32,
    rid: &str,
    ex: Option<&str>,
) -> String {
    let pos = |tag: &str, (c, r): (u32, u32)| {
        format!(
            "<{xp}{tag}><{xp}col>{c}</{xp}col><{xp}colOff>0</{xp}colOff><{xp}row>{r}</{xp}row><{xp}rowOff>0</{xp}rowOff></{xp}{tag}>"
        )
    };
    let nv = format!(
        "<{xp}nvGraphicFramePr><{xp}cNvPr id=\"{id}\" name=\"{}\"/><{xp}cNvGraphicFramePr/></{xp}nvGraphicFramePr>",
        esc_attr(&format!("Chart {id}"))
    );
    let xfrm = format!("<{xp}xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/></{xp}xfrm>");
    format!(
        "<{xp}twoCellAnchor xmlns:a=\"{A_NS}\">{}{}{}<{xp}clientData/></{xp}twoCellAnchor>",
        pos("from", from),
        pos("to", to),
        host_xml(xp, &nv, &xfrm, rid, "", ex)
    )
}

/// 已有的 `graphicFrame` 换成另一类图的外壳：编号、名字、说明、位置照旧。
pub(crate) fn rehosted(xml: &str, frame: &El, ex: Option<&str>, rid: &str) -> Option<String> {
    Some(host_xml(
        frame.prefix(),
        frame.child("nvGraphicFramePr")?.raw(xml),
        frame.child("xfrm")?.raw(xml),
        rid,
        &format!(" xmlns:a=\"{A_NS}\""),
        ex,
    ))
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
                format: None,
            }),
            val_ref: "'销售'!$B$2:$B$3".into(),
            vals: vec![Some(3.5), None],
            format: None,
        }]
    }

    #[test]
    fn a_new_chart_parses_and_escapes() {
        let xml = chart_xml("column", Some("A<B"), &series(), None).unwrap();
        let root = crate::xml::patch::parse(&xml).unwrap();
        let doc = super::super::model::chart_doc(&xml).unwrap();
        assert_eq!(doc.kind, "column");
        assert_eq!(doc.title.as_deref(), Some("A<B"));
        assert_eq!(doc.series[0].name.as_deref(), Some("收入 & 其他"));
        assert_eq!(doc.series[0].values.as_deref(), Some("'销售'!$B$2:$B$3"));
        assert!(root.path(&["chart", "plotArea", "catAx"]).is_some());
        let pie = chart_xml("pie", None, &series(), None).unwrap();
        assert!(!pie.contains("catAx") && pie.contains("varyColors val=\"1\""));
    }
}
