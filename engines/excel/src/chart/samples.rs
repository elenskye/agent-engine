//! 带图的样本（feature `samples`）：照 Excel 存的样子手写，不经过本引擎的写入器。

use crate::samples::zipped;

const DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PKG: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const XDR: &str = "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const C: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
const CT: &str = "application/vnd.openxmlformats-officedocument";

fn rels(items: &[(&str, &str, &str)]) -> String {
    let mut out = format!("{DECL}<Relationships xmlns=\"{PKG}\">");
    for (id, kind, target) in items {
        out.push_str(&format!(
            "<Relationship Id=\"{id}\" Type=\"{REL}/{kind}\" Target=\"{target}\"/>"
        ));
    }
    out + "</Relationships>"
}

fn types(overrides: &[(&str, &str)]) -> String {
    let mut out = format!(
        "{DECL}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/>"
    );
    for (part, ct) in overrides {
        out.push_str(&format!(
            "<Override PartName=\"/{part}\" ContentType=\"{CT}.{ct}\"/>"
        ));
    }
    out + "</Types>"
}

fn t(at: &str, s: &str) -> String {
    format!("<c r=\"{at}\" t=\"inlineStr\"><is><t>{s}</t></is></c>")
}

fn n(at: &str, v: f64) -> String {
    format!("<c r=\"{at}\"><v>{v}</v></c>")
}

fn str_cache(pts: &[String]) -> String {
    let mut out = format!("<c:strCache><c:ptCount val=\"{}\"/>", pts.len());
    for (i, p) in pts.iter().enumerate() {
        out.push_str(&format!("<c:pt idx=\"{i}\"><c:v>{p}</c:v></c:pt>"));
    }
    out + "</c:strCache>"
}

fn num_cache(pts: &[f64]) -> String {
    let mut out = format!(
        "<c:numCache><c:formatCode>General</c:formatCode><c:ptCount val=\"{}\"/>",
        pts.len()
    );
    for (i, p) in pts.iter().enumerate() {
        out.push_str(&format!("<c:pt idx=\"{i}\"><c:v>{p}</c:v></c:pt>"));
    }
    out + "</c:numCache>"
}

/// 一个系列：(名字的格子, 名字, 分类范围, 分类, 值范围, 值, 颜色)。
fn ser(
    i: usize,
    name: (&str, &str),
    cat: (&str, &[String]),
    val: (&str, &[f64]),
    extra: &str,
) -> String {
    format!(
        "<c:ser><c:idx val=\"{i}\"/><c:order val=\"{i}\"/><c:tx><c:strRef><c:f>{}</c:f>{}</c:strRef></c:tx>{extra}<c:cat><c:strRef><c:f>{}</c:f>{}</c:strRef></c:cat><c:val><c:numRef><c:f>{}</c:f>{}</c:numRef></c:val></c:ser>",
        name.0,
        str_cache(&[name.1.to_string()]),
        cat.0,
        str_cache(cat.1),
        val.0,
        num_cache(val.1)
    )
}

fn chart(title: &str, plot: &str, axes: bool) -> String {
    let title = if title.is_empty() {
        "<c:autoTitleDeleted val=\"1\"/>".to_string()
    } else {
        format!(
            "<c:title><c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:defRPr/></a:pPr><a:r><a:rPr lang=\"zh-CN\"/><a:t>{title}</a:t></a:r></a:p></c:rich></c:tx><c:overlay val=\"0\"/></c:title><c:autoTitleDeleted val=\"0\"/>"
        )
    };
    let axes = if axes {
        "<c:catAx><c:axId val=\"10\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"b\"/><c:numFmt formatCode=\"General\" sourceLinked=\"1\"/><c:majorTickMark val=\"out\"/><c:minorTickMark val=\"none\"/><c:tickLblPos val=\"nextTo\"/><c:crossAx val=\"20\"/><c:crosses val=\"autoZero\"/><c:auto val=\"1\"/><c:lblAlgn val=\"ctr\"/><c:lblOffset val=\"100\"/><c:noMultiLvlLbl val=\"0\"/></c:catAx><c:valAx><c:axId val=\"20\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"l\"/><c:majorGridlines/><c:numFmt formatCode=\"General\" sourceLinked=\"1\"/><c:majorTickMark val=\"out\"/><c:minorTickMark val=\"none\"/><c:tickLblPos val=\"nextTo\"/><c:crossAx val=\"10\"/><c:crosses val=\"autoZero\"/><c:crossBetween val=\"between\"/></c:valAx>"
    } else {
        ""
    };
    format!(
        "{DECL}<c:chartSpace xmlns:c=\"{C}\" xmlns:a=\"{A}\" xmlns:r=\"{REL}\"><c:date1904 val=\"0\"/><c:lang val=\"zh-CN\"/><c:roundedCorners val=\"0\"/><c:style val=\"2\"/><c:chart>{title}<c:plotArea><c:layout/>{plot}{axes}</c:plotArea><c:legend><c:legendPos val=\"r\"/><c:overlay val=\"0\"/></c:legend><c:plotVisOnly val=\"1\"/><c:dispBlanksAs val=\"gap\"/></c:chart><c:printSettings><c:headerFooter/><c:pageMargins b=\"0.75\" l=\"0.7\" r=\"0.7\" t=\"0.75\" header=\"0.3\" footer=\"0.3\"/><c:pageSetup/></c:printSettings></c:chartSpace>"
    )
}

fn pos(tag: &str, col: u32, row: u32) -> String {
    format!(
        "<xdr:{tag}><xdr:col>{col}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{row}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:{tag}>"
    )
}

fn frame(id: u32, rid: &str) -> String {
    format!(
        "<xdr:graphicFrame macro=\"\"><xdr:nvGraphicFramePr><xdr:cNvPr id=\"{id}\" name=\"图表 {id}\"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr><xdr:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/></xdr:xfrm><a:graphic><a:graphicData uri=\"{C}\"><c:chart xmlns:c=\"{C}\" xmlns:r=\"{REL}\" r:id=\"{rid}\"/></a:graphicData></a:graphic></xdr:graphicFrame>"
    )
}

fn two(edit_as: &str, from: (u32, u32), to: (u32, u32), body: &str) -> String {
    let edit_as = if edit_as.is_empty() {
        String::new()
    } else {
        format!(" editAs=\"{edit_as}\"")
    };
    format!(
        "<xdr:twoCellAnchor{edit_as}>{}{}{body}<xdr:clientData/></xdr:twoCellAnchor>",
        pos("from", from.0, from.1),
        pos("to", to.0, to.1)
    )
}

fn months() -> Vec<String> {
    (1..=12).map(|m| format!("{m}月")).collect()
}

const INCOME: [f64; 12] = [
    120.0, 132.0, 101.0, 134.0, 90.0, 230.0, 210.0, 182.0, 191.0, 234.0, 290.0, 330.0,
];
const SPEND: [f64; 12] = [
    80.0, 92.0, 61.0, 94.0, 70.0, 130.0, 110.0, 102.0, 101.0, 124.0, 150.0, 180.0,
];

/// 一张「销售」表：月份、收入、支出 12 行，第 15 行合计；上面一张柱形图（两个系列，带缓存的值和颜色）、
/// 一张折线图（`editAs="oneCell"`）、一个形状；另一张「汇总」表上有一张饼图，数据点到「销售」。
pub fn charts_xlsx() -> Vec<u8> {
    let mut rows = format!(
        "<row r=\"1\">{}{}{}</row>",
        t("A1", "月份"),
        t("B1", "收入"),
        t("C1", "支出")
    );
    for (i, m) in months().iter().enumerate() {
        let r = i + 2;
        rows.push_str(&format!(
            "<row r=\"{r}\">{}{}{}</row>",
            t(&format!("A{r}"), m),
            n(&format!("B{r}"), INCOME[i]),
            n(&format!("C{r}"), SPEND[i])
        ));
    }
    let total: f64 = INCOME.iter().sum();
    rows.push_str(&format!(
        "<row r=\"15\">{}<c r=\"B15\"><f>SUM(B2:B13)</f><v>{total}</v></c></row>",
        t("A15", "合计")
    ));
    let sales = format!(
        "{DECL}<worksheet xmlns=\"{MAIN}\" xmlns:r=\"{REL}\"><dimension ref=\"A1:C15\"/><sheetViews><sheetView workbookViewId=\"0\"/></sheetViews><sheetFormatPr defaultRowHeight=\"15\"/><sheetData>{rows}</sheetData><pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/><drawing r:id=\"rId1\"/></worksheet>"
    );
    let summary = format!(
        "{DECL}<worksheet xmlns=\"{MAIN}\" xmlns:r=\"{REL}\"><sheetData><row r=\"1\">{}<c r=\"B1\"><f>'销售'!B15</f><v>{total}</v></c></row></sheetData><drawing r:id=\"rId1\"/></worksheet>",
        t("A1", "全年收入")
    );
    let m = months();
    let color = |rgb: &str| {
        format!("<c:spPr><a:solidFill><a:srgbClr val=\"{rgb}\"/></a:solidFill></c:spPr>")
    };
    let column = chart(
        "月度收支",
        &format!(
            "<c:barChart><c:barDir val=\"col\"/><c:grouping val=\"clustered\"/><c:varyColors val=\"0\"/>{}{}<c:gapWidth val=\"150\"/><c:axId val=\"10\"/><c:axId val=\"20\"/></c:barChart>",
            ser(
                0,
                ("'销售'!$B$1", "收入"),
                ("'销售'!$A$2:$A$13", &m),
                ("'销售'!$B$2:$B$13", &INCOME),
                &format!("{}<c:invertIfNegative val=\"0\"/>", color("4472C4"))
            ),
            ser(
                1,
                ("'销售'!$C$1", "支出"),
                ("'销售'!$A$2:$A$13", &m),
                ("'销售'!$C$2:$C$13", &SPEND),
                &format!("{}<c:invertIfNegative val=\"0\"/>", color("ED7D31"))
            )
        ),
        true,
    );
    let line = chart(
        "",
        &format!(
            "<c:lineChart><c:grouping val=\"standard\"/><c:varyColors val=\"0\"/>{}<c:marker val=\"1\"/><c:axId val=\"10\"/><c:axId val=\"20\"/></c:lineChart>",
            ser(
                0,
                ("'销售'!$C$1", "支出"),
                ("'销售'!$A$2:$A$13", &m),
                ("'销售'!$C$2:$C$13", &SPEND),
                "<c:marker><c:symbol val=\"none\"/></c:marker>"
            )
        ),
        true,
    );
    let pie = chart(
        "收入构成",
        &format!(
            "<c:pieChart><c:varyColors val=\"1\"/>{}<c:firstSliceAng val=\"0\"/></c:pieChart>",
            ser(
                0,
                ("'销售'!$B$1", "收入"),
                ("'销售'!$A$2:$A$13", &m),
                ("'销售'!$B$2:$B$13", &INCOME),
                ""
            )
        ),
        false,
    );
    let shape = "<xdr:sp macro=\"\" textlink=\"\"><xdr:nvSpPr><xdr:cNvPr id=\"4\" name=\"说明\"/><xdr:cNvSpPr/></xdr:nvSpPr><xdr:spPr><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></xdr:spPr><xdr:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>旺季</a:t></a:r></a:p></xdr:txBody></xdr:sp>"
        .to_string();
    let drawing1 = format!(
        "{DECL}<xdr:wsDr xmlns:xdr=\"{XDR}\" xmlns:a=\"{A}\">{}{}{}</xdr:wsDr>",
        two("", (4, 1), (12, 16), &frame(2, "rId1")),
        two("oneCell", (4, 17), (12, 32), &frame(3, "rId2")),
        two("", (13, 1), (15, 4), &shape)
    );
    let drawing2 = format!(
        "{DECL}<xdr:wsDr xmlns:xdr=\"{XDR}\" xmlns:a=\"{A}\">{}</xdr:wsDr>",
        two("", (3, 0), (10, 14), &frame(2, "rId1"))
    );
    let workbook = format!(
        "{DECL}<workbook xmlns=\"{MAIN}\" xmlns:r=\"{REL}\"><bookViews><workbookView/></bookViews><sheets><sheet name=\"销售\" sheetId=\"1\" r:id=\"rId1\"/><sheet name=\"汇总\" sheetId=\"2\" r:id=\"rId2\"/></sheets><calcPr calcId=\"191029\"/></workbook>"
    );
    let parts: Vec<(&str, String)> = vec![
        (
            "[Content_Types].xml",
            types(&[
                ("xl/workbook.xml", "spreadsheetml.sheet.main+xml"),
                ("xl/worksheets/sheet1.xml", "spreadsheetml.worksheet+xml"),
                ("xl/worksheets/sheet2.xml", "spreadsheetml.worksheet+xml"),
                ("xl/drawings/drawing1.xml", "drawing+xml"),
                ("xl/drawings/drawing2.xml", "drawing+xml"),
                ("xl/charts/chart1.xml", "drawingml.chart+xml"),
                ("xl/charts/chart2.xml", "drawingml.chart+xml"),
                ("xl/charts/chart3.xml", "drawingml.chart+xml"),
            ]),
        ),
        (
            "_rels/.rels",
            rels(&[("rId1", "officeDocument", "xl/workbook.xml")]),
        ),
        ("xl/workbook.xml", workbook),
        (
            "xl/_rels/workbook.xml.rels",
            rels(&[
                ("rId1", "worksheet", "worksheets/sheet1.xml"),
                ("rId2", "worksheet", "worksheets/sheet2.xml"),
            ]),
        ),
        ("xl/worksheets/sheet1.xml", sales),
        ("xl/worksheets/sheet2.xml", summary),
        (
            "xl/worksheets/_rels/sheet1.xml.rels",
            rels(&[("rId1", "drawing", "../drawings/drawing1.xml")]),
        ),
        (
            "xl/worksheets/_rels/sheet2.xml.rels",
            rels(&[("rId1", "drawing", "../drawings/drawing2.xml")]),
        ),
        ("xl/drawings/drawing1.xml", drawing1),
        ("xl/drawings/drawing2.xml", drawing2),
        (
            "xl/drawings/_rels/drawing1.xml.rels",
            rels(&[
                ("rId1", "chart", "../charts/chart1.xml"),
                ("rId2", "chart", "../charts/chart2.xml"),
            ]),
        ),
        (
            "xl/drawings/_rels/drawing2.xml.rels",
            rels(&[("rId1", "chart", "../charts/chart3.xml")]),
        ),
        ("xl/charts/chart1.xml", column),
        ("xl/charts/chart2.xml", line),
        ("xl/charts/chart3.xml", pie),
    ];
    let refs: Vec<(&str, &[u8])> = parts.iter().map(|(n, x)| (*n, x.as_bytes())).collect();
    zipped(&refs)
}

/// 一张「数据」表和一张图表页「图表1」，图表页上是一张饼图（`absoluteAnchor`），数据点到「数据」。
pub fn chartsheet_xlsx() -> Vec<u8> {
    let items = [
        ("房租", 3000.0),
        ("水电", 120.5),
        ("网费", 80.0),
        ("交通", 200.0),
    ];
    let mut rows = format!("<row r=\"1\">{}{}</row>", t("A1", "项目"), t("B1", "金额"));
    for (i, (name, v)) in items.iter().enumerate() {
        let r = i + 2;
        rows.push_str(&format!(
            "<row r=\"{r}\">{}{}</row>",
            t(&format!("A{r}"), name),
            n(&format!("B{r}"), *v)
        ));
    }
    let data =
        format!("{DECL}<worksheet xmlns=\"{MAIN}\"><sheetData>{rows}</sheetData></worksheet>");
    let sheet = format!(
        "{DECL}<chartsheet xmlns=\"{MAIN}\" xmlns:r=\"{REL}\"><sheetPr/><sheetViews><sheetView zoomScale=\"100\" workbookViewId=\"0\"/></sheetViews><pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/><drawing r:id=\"rId1\"/></chartsheet>"
    );
    let names: Vec<String> = items.iter().map(|(n, _)| n.to_string()).collect();
    let vals: Vec<f64> = items.iter().map(|(_, v)| *v).collect();
    let pie = chart(
        "十月开销",
        &format!(
            "<c:pieChart><c:varyColors val=\"1\"/>{}<c:firstSliceAng val=\"0\"/></c:pieChart>",
            ser(
                0,
                ("'数据'!$B$1", "金额"),
                ("'数据'!$A$2:$A$5", &names),
                ("'数据'!$B$2:$B$5", &vals),
                ""
            )
        ),
        false,
    );
    let drawing = format!(
        "{DECL}<xdr:wsDr xmlns:xdr=\"{XDR}\" xmlns:a=\"{A}\"><xdr:absoluteAnchor><xdr:pos x=\"0\" y=\"0\"/><xdr:ext cx=\"8666667\" cy=\"6300000\"/>{}<xdr:clientData/></xdr:absoluteAnchor></xdr:wsDr>",
        frame(2, "rId1")
    );
    let workbook = format!(
        "{DECL}<workbook xmlns=\"{MAIN}\" xmlns:r=\"{REL}\"><bookViews><workbookView activeTab=\"1\"/></bookViews><sheets><sheet name=\"数据\" sheetId=\"1\" r:id=\"rId1\"/><sheet name=\"图表1\" sheetId=\"2\" r:id=\"rId2\"/></sheets><calcPr calcId=\"191029\"/></workbook>"
    );
    let parts: Vec<(&str, String)> = vec![
        (
            "[Content_Types].xml",
            types(&[
                ("xl/workbook.xml", "spreadsheetml.sheet.main+xml"),
                ("xl/worksheets/sheet1.xml", "spreadsheetml.worksheet+xml"),
                ("xl/chartsheets/sheet1.xml", "spreadsheetml.chartsheet+xml"),
                ("xl/drawings/drawing1.xml", "drawing+xml"),
                ("xl/charts/chart1.xml", "drawingml.chart+xml"),
            ]),
        ),
        (
            "_rels/.rels",
            rels(&[("rId1", "officeDocument", "xl/workbook.xml")]),
        ),
        ("xl/workbook.xml", workbook),
        (
            "xl/_rels/workbook.xml.rels",
            rels(&[
                ("rId1", "worksheet", "worksheets/sheet1.xml"),
                ("rId2", "chartsheet", "chartsheets/sheet1.xml"),
            ]),
        ),
        ("xl/worksheets/sheet1.xml", data),
        ("xl/chartsheets/sheet1.xml", sheet),
        (
            "xl/chartsheets/_rels/sheet1.xml.rels",
            rels(&[("rId1", "drawing", "../drawings/drawing1.xml")]),
        ),
        ("xl/drawings/drawing1.xml", drawing),
        (
            "xl/drawings/_rels/drawing1.xml.rels",
            rels(&[("rId1", "chart", "../charts/chart1.xml")]),
        ),
        ("xl/charts/chart1.xml", pie),
    ];
    let refs: Vec<(&str, &[u8])> = parts.iter().map(|(n, x)| (*n, x.as_bytes())).collect();
    zipped(&refs)
}
