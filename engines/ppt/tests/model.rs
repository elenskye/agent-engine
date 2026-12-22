use engine_ppt::{
    Document, Error, Open,
    model::{Anchor, AutoFit, ElementId, Fill, Kind, Layer, Link, Rgb, Spacing, SpanKind},
};
use std::io::{Cursor, Write};

const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const C: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
fn part(root: &str, inner: &str) -> String {
    format!(
        r#"<p:{root} xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}" xmlns:c="{C}" xmlns:mc="{MC}" xmlns:modern="http://schemas.microsoft.com/office/powerpoint/2010/main" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" xmlns:a14="http://schemas.microsoft.com/office/drawing/2010/main" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">{inner}</p:{root}>"#
    )
}
fn relations(items: &[(&str, &str, &str, bool)]) -> String {
    let mut xml = String::from(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    for (id, kind, target, external) in items {
        xml.push_str(&format!(
            r#"<Relationship Id="{id}" Type="{R}/{kind}" Target="{target}" {}/>"#,
            if *external {
                r#"TargetMode="External""#
            } else {
                ""
            }
        ));
    }
    xml.push_str("</Relationships>");
    xml
}
fn shape(id: u32, name: &str, inner: &str) -> String {
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>{inner}</p:sp>"#
    )
}
fn group(id: u32, inner: &str) -> String {
    format!(
        r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="{id}" name="组"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="100" y="100"/><a:ext cx="200" cy="300"/><a:chOff x="0" y="0"/><a:chExt cx="100" cy="100"/></a:xfrm></p:grpSpPr>{inner}</p:grpSp>"#
    )
}
fn tree(inner: &str, extra: &str) -> String {
    format!("<p:cSld><p:spTree>{inner}</p:spTree></p:cSld>{extra}")
}
fn graphic(id: u32, data: &str) -> String {
    format!(
        r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{id}" name="图形"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="0" y="0"/><a:ext cx="100" cy="100"/></p:xfrm><a:graphic><a:graphicData>{data}</a:graphicData></a:graphic></p:graphicFrame>"#
    )
}
fn package(slide: String, extra: &[(&str, String)]) -> Document {
    Document::open(package_bytes(slide, extra), &Open::default()).unwrap()
}
fn package_bytes(slide: String, extra: &[(&str, String)]) -> Vec<u8> {
    let types = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/></Types>"#;
    let presentation = part(
        "presentation",
        r#"<p:sldMasterIdLst><p:sldMasterId r:id="m"/></p:sldMasterIdLst><p:sldIdLst><p:sldId id="301" r:id="s"/></p:sldIdLst><p:sldSz cx="1000" cy="2000"/><p:custShowLst><p:custShow name="内部"><p:sldLst><p:sld r:id="s"/></p:sldLst></p:custShow></p:custShowLst><p:extLst><p:ext><modern:sectionLst><modern:section name="第一节"><modern:sldIdLst><modern:sldId id="301"/></modern:sldIdLst></modern:section></modern:sectionLst></p:ext></p:extLst>"#,
    );
    let rootrels = relations(&[("p", "officeDocument", "ppt/presentation.xml", false)]);
    let presrels = relations(&[
        ("m", "slideMaster", "master.xml", false),
        ("s", "slide", "slide.xml", false),
        ("au", "authors", "authors.xml", false),
        ("oldau", "commentAuthors", "oldauthors.xml", false),
    ]);
    let master = part(
        "sldMaster",
        &tree(
            "",
            r#"<p:clrMap tx1="dk1"/><p:sldLayoutIdLst><p:sldLayoutId r:id="l"/></p:sldLayoutIdLst>"#,
        ),
    );
    let masterrels = relations(&[
        ("l", "slideLayout", "layout.xml", false),
        ("th", "theme", "theme.xml", false),
    ]);
    let layout = part(
        "sldLayout",
        &tree(
            "",
            r#"<p:clrMapOvr><a:overrideClrMapping tx1="accent1"/></p:clrMapOvr>"#,
        ),
    );
    let theme = format!(
        r#"<a:theme xmlns:a="{A}" name="主题"><a:themeElements><a:clrScheme><a:dk1><a:srgbClr val="000000"/></a:dk1><a:accent1><a:srgbClr val="123456"/></a:accent1><a:accent2><a:srgbClr val="789ABC"/></a:accent2></a:clrScheme><a:fontScheme><a:minorFont><a:latin typeface="Arial"/><a:ea typeface=""/><a:font script="Hans" typeface="示例字体"/></a:minorFont></a:fontScheme></a:themeElements></a:theme>"#
    );
    let files = [
        ("[Content_Types].xml", types.to_string()),
        ("_rels/.rels", rootrels),
        ("ppt/presentation.xml", presentation),
        ("ppt/_rels/presentation.xml.rels", presrels),
        ("ppt/master.xml", master),
        ("ppt/_rels/master.xml.rels", masterrels),
        ("ppt/layout.xml", layout),
        ("ppt/theme.xml", theme),
        ("ppt/slide.xml", slide),
    ];
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, body) in files
        .iter()
        .filter(|(name, _)| !extra.iter().any(|(n, _)| n == name))
        .chain(extra)
    {
        z.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(body.as_bytes()).unwrap();
    }
    z.finish().unwrap().into_inner()
}
#[test]
fn elements_and_inheritance() {
    let text = r#"<p:spPr><a:xfrm><a:off x="10" y="20"/><a:ext cx="20" cy="10"/></a:xfrm><a:solidFill><a:schemeClr val="tx1"/></a:solidFill></p:spPr><p:txBody><a:bodyPr><a:normAutofit/></a:bodyPr><a:lstStyle/><a:p><a:r><a:t>甲😀乙</a:t></a:r><a:r><a:t>丙</a:t></a:r><a:br/><a:fld type="slidenum"><a:t>1</a:t></a:fld><a14:m><m:oMath><m:r><m:t>x+y</m:t></m:r></m:oMath></a14:m></a:p><a:p><a:r><a:rPr><a:hlinkClick r:id="url"/></a:rPr><a:t>网址</a:t></a:r></a:p></p:txBody>"#;
    let nested = group(6, &group(7, &shape(4, "内容", text)));
    let choices = format!(
        r#"<mc:AlternateContent><mc:Choice Requires="wps">{}</mc:Choice><mc:Choice Requires="modern">{}</mc:Choice><mc:Fallback>{}</mc:Fallback></mc:AlternateContent><mc:AlternateContent><mc:Choice Requires="wps">{}</mc:Choice><mc:Fallback>{}</mc:Fallback></mc:AlternateContent>"#,
        shape(8, "错误", ""),
        shape(9, "选择", ""),
        shape(10, "错误", ""),
        shape(11, "错误", ""),
        shape(12, "备用", "")
    );
    let slide = part(
        "sld",
        &tree(
            &(nested + &choices),
            r#"<p:clrMapOvr><a:overrideClrMapping tx1="accent2"/></p:clrMapOvr><mc:AlternateContent><mc:Choice Requires="modern"><p:transition/></mc:Choice></mc:AlternateContent><p:timing><p:tnLst><p:par><p:cTn/></p:par></p:tnLst></p:timing>"#,
        ),
    );
    let rels = relations(&[
        ("l", "slideLayout", "layout.xml", false),
        ("url", "hyperlink", "https://example.org", true),
    ]);
    let doc = package(slide, &[("ppt/_rels/slide.xml.rels", rels)]);
    let deck = doc.deck();
    let page = &deck.pages[0];
    assert_eq!(deck.sections[0].pages, vec![1]);
    assert_eq!(deck.shows[0].pages, vec![1]);
    assert!(deck.page_layout(page).is_some());
    assert_eq!(page.walk().count(), 5);
    let e = page.find(&"6/7/4".parse::<ElementId>().unwrap()).unwrap();
    assert_eq!(serde_json::to_string(&e.id).unwrap(), r#""6/7/4""#);
    let frame = e.frame.as_ref().unwrap().value;
    assert_eq!(
        (frame.x, frame.y, frame.width, frame.height),
        (340, 580, 80, 90)
    );
    assert_eq!(e.own_frame.unwrap().x, 10);
    let Fill::Solid(fill) = &e.fill.as_ref().unwrap().value else {
        panic!()
    };
    assert_eq!(fill.rgb, Rgb([0x78, 0x9a, 0xbc]));
    let t = e.text.as_ref().unwrap();
    assert_eq!(t.plain(), "甲😀乙丙\u{b}1x+y\n网址");
    assert_eq!(t.paras[0].spans.len(), 4);
    assert_eq!(t.paras[0].spans[2].what, SpanKind::Field("slidenum".into()));
    assert_eq!(t.paras[0].spans[3].what, SpanKind::Math);
    assert_eq!(t.paras[0].spans[0].props.ea.value.name, "");
    assert_eq!(
        t.autofit.value,
        engine_ppt::model::AutoFit::Shrink {
            scale: 100000,
            line_cut: 0
        }
    );
    assert_eq!(
        t.paras[1].spans[0].link,
        Some(Link::Url("https://example.org".into()))
    );
    assert_eq!(page.elements[1].name, "选择");
    assert_eq!(page.elements[2].name, "备用");
    assert!(page.elements[1].alternate && page.elements[2].alternate);
    assert!(page.transition);
    assert!(!page.animated);
    assert_eq!(
        serde_json::to_string(&Rgb([1, 2, 3])).unwrap(),
        "\"#010203\""
    );
}
#[test]
fn chart_table_comments() {
    let body = r#"<p:txBody><a:bodyPr/><a:p><a:r><a:t>甲😀乙</a:t></a:r></a:p><a:p><a:r><a:t>丙</a:t></a:r></a:p></p:txBody>"#;
    let first = shape(4, "内容", body);
    let table = graphic(
        5,
        r#"<a:tbl><a:tblGrid><a:gridCol w="1"/><a:gridCol w="1"/></a:tblGrid><a:tr h="2"><a:tc gridSpan="2"><a:txBody><a:p><a:r><a:t>合并</a:t></a:r></a:p></a:txBody></a:tc><a:tc hMerge="1"><a:txBody><a:p/></a:txBody></a:tc></a:tr></a:tbl>"#,
    );
    let chart = graphic(6, r#"<c:chart r:id="chart"/>"#);
    let slide = part("sld", &tree(&(first + &table + &chart), ""));
    let chart_xml = format!(
        r#"<c:chartSpace xmlns:c="{C}" xmlns:a="{A}"><c:chart><c:title><c:tx><c:rich><a:p><a:r><a:t>销量</a:t></a:r></a:p></c:rich></c:tx></c:title><c:plotArea><c:barChart><c:barDir val="bar"/><c:ser><c:tx><c:v>系列</c:v></c:tx><c:cat><c:strRef><c:strCache><c:ptCount val="3"/><c:pt idx="0"><c:v>A</c:v></c:pt><c:pt idx="2"><c:v>C</c:v></c:pt></c:strCache></c:strRef></c:cat><c:val><c:numRef><c:numCache><c:ptCount val="3"/><c:pt idx="2"><c:v>2.00</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser><c:axId val="2"/></c:barChart><c:valAx><c:axId val="1"/></c:valAx><c:valAx><c:axId val="2"/></c:valAx></c:plotArea></c:chart></c:chartSpace>"#
    );
    let modern = r#"<q:cmLst xmlns:q="http://schemas.microsoft.com/office/powerpoint/2018/8/main" xmlns:ac="http://schemas.microsoft.com/office/drawing/2013/main/command" xmlns:pc="http://schemas.microsoft.com/office/powerpoint/2013/main/command" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><q:cm id="c" authorId="a" status="resolved"><ac:txMkLst><pc:sldMk sldId="301"/><ac:spMk id="4"/><ac:txMk cp="1" len="2"/></ac:txMkLst><q:txBody><a:p><a:r><a:t>意见</a:t></a:r></a:p></q:txBody><q:replyLst><q:reply id="r" authorId="a"><q:txBody><a:p><a:r><a:t>回复</a:t></a:r></a:p></q:txBody></q:reply></q:replyLst></q:cm></q:cmLst>"#;
    let authors = r#"<q:authorLst xmlns:q="http://schemas.microsoft.com/office/powerpoint/2018/8/main"><q:author id="a" name="林小明"/></q:authorLst>"#;
    let old = part(
        "cmLst",
        r#"<p:cm authorId="2" idx="1" dt="2026-01-01"><p:pos x="5" y="6"/><p:text>旧批注</p:text></p:cm>"#,
    );
    let oldauthors = part("cmAuthorLst", r#"<p:cmAuthor id="2" name="周小青"/>"#);
    let rels = relations(&[
        ("l", "slideLayout", "layout.xml", false),
        ("chart", "chart", "chart.xml", false),
        ("cm", "comments", "comment.xml", false),
        ("old", "comments", "oldcomment.xml", false),
    ]);
    let doc = package(
        slide,
        &[
            ("ppt/_rels/slide.xml.rels", rels),
            ("ppt/chart.xml", chart_xml),
            ("ppt/comment.xml", modern.into()),
            ("ppt/oldcomment.xml", old),
            ("ppt/authors.xml", authors.into()),
            ("ppt/oldauthors.xml", oldauthors),
        ],
    );
    let page = &doc.deck().pages[0];
    let Kind::Table(t) = &page.elements[1].kind else {
        panic!()
    };
    assert_eq!(t.rows[0].cells[0].col_span, 2);
    assert!(t.rows[0].cells[1].covered);
    assert_eq!(
        t.rows[0].cells[0].text.paras[0].spans[0].props.color.from,
        Layer::TableStyle
    );
    let Kind::Chart(c) = &page.elements[2].kind else {
        panic!()
    };
    assert_eq!(c.title.as_deref(), Some("销量"));
    assert_eq!(c.types, vec!["bar"]);
    assert_eq!(c.categories, vec!["A", "", "C"]);
    assert_eq!(c.series[0].name, "系列");
    assert!(!c.series[0].secondary);
    assert_eq!(c.series[0].values, vec![None, None, Some("2.00".into())]);
    assert_eq!(
        page.elements[0].text.as_ref().unwrap().paras[0].spans[0]
            .props
            .color
            .value
            .as_ref()
            .unwrap()
            .rgb,
        Rgb([0x12, 0x34, 0x56])
    );
    assert_eq!(page.comments.len(), 2);
    assert_eq!(page.comments[0].author, "林小明");
    assert_eq!(page.comments[0].resolved, Some(true));
    assert_eq!(page.comments[0].replies[0].text, "回复");
    assert_eq!(
        page.comments[0].anchor,
        Anchor::Text {
            id: ElementId(vec![4]),
            cell: None,
            start: 1,
            len: 2,
            quote: "😀".into()
        }
    );
    assert_eq!(page.comments[1].id, "2:1");
    assert_eq!(page.comments[1].author, "周小青");
    assert_eq!(page.comments[1].anchor, Anchor::Point { x: 5, y: 6 });
}

#[test]
fn fill_background_and_levels() {
    let theme = format!(
        r#"<a:theme xmlns:a="{A}" xmlns:r="{R}"><a:themeElements><a:clrScheme><a:accent1><a:srgbClr val="FF0000"/></a:accent1></a:clrScheme><a:fmtScheme><a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"><a:alphaMod val="50%"/></a:schemeClr></a:solidFill><a:gradFill><a:gsLst><a:gs pos="0"><a:schemeClr val="phClr"/></a:gs><a:gs pos="55%"><a:srgbClr val="000000"/></a:gs></a:gsLst></a:gradFill><a:pattFill prst="pct5"><a:fgClr><a:schemeClr val="phClr"/></a:fgClr><a:bgClr><a:srgbClr val="FFFFFF"/></a:bgClr></a:pattFill></a:fillStyleLst><a:bgFillStyleLst><a:blipFill><a:blip r:embed="pic"/></a:blipFill></a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"#
    );
    let ph = |id, idx, body: &str| {
        shape(id, "占位符", body).replace(
            "<p:nvPr/>",
            &format!(r#"<p:nvPr><p:ph type="body" idx="{idx}"/></p:nvPr>"#),
        )
    };
    let master_shape = ph(
        2,
        1,
        r#"<p:txBody><a:lstStyle><a:lvl9pPr marL="400"/></a:lstStyle></p:txBody>"#,
    );
    let master = part(
        "sldMaster",
        &format!(
            r#"<p:cSld><p:bg><p:bgRef idx="1001"><a:srgbClr val="FFFFFF"/></p:bgRef></p:bg><p:spTree>{master_shape}</p:spTree></p:cSld><p:sldLayoutIdLst><p:sldLayoutId r:id="l"/></p:sldLayoutIdLst><p:txStyles><p:bodyStyle><a:lvl9pPr algn="r"><a:defRPr sz="6655"/></a:lvl9pPr></p:bodyStyle></p:txStyles>"#
        ),
    );
    let layout_shape = ph(
        3,
        1,
        r#"<p:txBody><a:lstStyle><a:lvl9pPr indent="30"/></a:lstStyle></p:txBody>"#,
    );
    let layout = part("sldLayout", &tree(&layout_shape, ""));
    let mut shapes = ph(
        4,
        1,
        r#"<p:txBody><a:p><a:pPr lvl="8"/><a:r><a:t>九</a:t></a:r></a:p></p:txBody>"#,
    );
    for (i, idx) in [0, 1, 2, 99, 1001].into_iter().enumerate() {
        shapes.push_str(&shape(10 + i as u32, "填充", &format!(r#"<p:spPr/><p:style><a:fillRef idx="{idx}"><a:schemeClr val="accent1"><a:alpha val="80%"/></a:schemeClr></a:fillRef></p:style>"#)));
    }
    let child = shape(22, "组内", "<p:spPr><a:grpFill/></p:spPr>");
    shapes.push_str(&group(21, &child).replace(
        "</p:grpSpPr>",
        r#"<a:solidFill><a:srgbClr val="ABCDEF"/></a:solidFill></p:grpSpPr>"#,
    ));
    let extra = [
        ("ppt/theme.xml", theme),
        (
            "ppt/_rels/theme.xml.rels",
            relations(&[("pic", "image", "media/p.png", false)]),
        ),
        ("ppt/master.xml", master),
        ("ppt/layout.xml", layout),
        (
            "ppt/_rels/slide.xml.rels",
            relations(&[("l", "slideLayout", "layout.xml", false)]),
        ),
    ];
    let slide = part("sld", &tree(&shapes, ""));
    let doc = package(slide.clone(), &extra);
    let m = &doc.deck().masters[0];
    let p = &doc.deck().pages[0];
    for bg in [&m.background, &m.layouts[0].background, &p.background] {
        let bg = bg.as_ref().unwrap();
        assert_eq!(bg.from, Layer::Master);
        assert_eq!(bg.value, Fill::Picture(Some("ppt/media/p.png".into())));
    }
    assert_eq!(m.styles.body.len(), 9);
    assert_eq!(m.styles.title.len(), 9);
    assert_eq!(m.styles.other.len(), 9);
    assert_eq!(m.styles.body[8].props.size.value, 6655);
    assert_eq!(
        m.elements[0].slot.as_ref().unwrap().levels[8]
            .margin_left
            .value,
        400
    );
    let level = &m.layouts[0].elements[0].slot.as_ref().unwrap().levels[8];
    assert_eq!(level.indent.value, 30);
    assert_eq!(level.margin_left.value, 400);
    let para = &p.elements[0].text.as_ref().unwrap().paras[0];
    assert_eq!(para.spans[0].props, level.props);
    assert_eq!(para.align, level.align);
    assert!(p.elements[0].slot.as_ref().unwrap().levels.is_empty());
    let fills: Vec<_> = p.elements[1..6]
        .iter()
        .map(|e| {
            let f = e.fill.as_ref().unwrap();
            assert_eq!(f.from, Layer::ShapeStyle);
            &f.value
        })
        .collect();
    assert_eq!(*fills[0], Fill::None);
    let Fill::Solid(c) = fills[1] else { panic!() };
    assert_eq!((c.rgb, c.alpha), (Rgb([255, 0, 0]), 40000));
    let Fill::Gradient(g) = fills[2] else {
        panic!()
    };
    assert_eq!(g[1].0, 55000);
    assert_eq!(g[0].1.rgb, Rgb([255, 0, 0]));
    assert!(matches!(fills[3], Fill::Pattern { style, .. } if style == "pct5"));
    assert_eq!(*fills[4], Fill::Picture(Some("ppt/media/p.png".into())));
    let Kind::Group(kids) = &p.elements[6].kind else {
        panic!()
    };
    assert_eq!(
        kids[0].fill.as_ref().unwrap().value,
        p.elements[6].fill.as_ref().unwrap().value
    );
    let mut extra = extra;
    extra[3].1 = extra[3].1.replace(
        "<p:spTree>",
        r#"<p:bg><p:bgPr><a:noFill/></p:bgPr></p:bg><p:spTree>"#,
    );
    let doc = package(slide.clone(), &extra);
    assert_eq!(
        doc.deck().pages[0].background.as_ref().unwrap().from,
        Layer::Layout
    );
    assert_eq!(
        doc.deck().pages[0].background.as_ref().unwrap().value,
        Fill::None
    );
    let slide = slide.replace("<p:spTree>", r#"<p:bg><p:bgPr><a:solidFill><a:srgbClr val="123456"/></a:solidFill></p:bgPr></p:bg><p:spTree>"#);
    let doc = package(slide, &extra);
    assert_eq!(
        doc.deck().pages[0].background.as_ref().unwrap().from,
        Layer::Direct
    );
}

#[test]
fn cell_style_and_bad_dimensions() {
    let table_style = r#"<a:tblStyleLst xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:tblStyle styleId="own"><a:wholeTbl><a:tcStyle><a:fill><a:solidFill><a:srgbClr val="111111"/></a:solidFill></a:fill></a:tcStyle></a:wholeTbl><a:band1H><a:tcStyle><a:fill><a:solidFill><a:srgbClr val="222222"/></a:solidFill></a:fill></a:tcStyle></a:band1H><a:firstCol><a:tcStyle><a:fill><a:solidFill><a:srgbClr val="333333"/></a:solidFill></a:fill></a:tcStyle></a:firstCol><a:firstRow><a:tcStyle><a:fill><a:solidFill><a:srgbClr val="444444"/></a:solidFill></a:fill></a:tcStyle></a:firstRow></a:tblStyle></a:tblStyleLst>"#;
    let row = r#"<a:tr h="10"><a:tc/><a:tc/><a:tc><a:tcPr marL="123" anchor="ctr"><a:noFill/></a:tcPr></a:tc></a:tr>"#;
    let table = graphic(5, &format!(r#"<a:tbl><a:tblPr firstRow="1" firstCol="1" bandRow="1"><a:tableStyleId>own</a:tableStyleId></a:tblPr><a:tblGrid><a:gridCol w="1"/><a:gridCol w="1"/><a:gridCol w="1"/></a:tblGrid>{row}{row}{}</a:tbl>"#, row.replace("<a:tc><a:tcPr", r#"<a:tc gridSpan="99" rowSpan="99"><a:tcPr"#))).replace(r#"cx="100""#, r#"cx="-100""#);
    let doc = package(
        part("sld", &tree(&table, "")),
        &[
            (
                "ppt/_rels/presentation.xml.rels",
                relations(&[
                    ("m", "slideMaster", "master.xml", false),
                    ("s", "slide", "slide.xml", false),
                    ("st", "tableStyles", "tableStyles.xml", false),
                ]),
            ),
            ("ppt/tableStyles.xml", table_style.into()),
        ],
    );
    let p = &doc.deck().pages[0];
    assert_eq!(p.elements[0].frame.as_ref().unwrap().value.width, 0);
    let Kind::Table(t) = &p.elements[0].kind else {
        panic!()
    };
    for (i, j, rgb) in [(0, 0, 0x44), (1, 0, 0x33), (1, 1, 0x22), (2, 1, 0x11)] {
        let f = t.rows[i].cells[j].fill.as_ref().unwrap();
        assert_eq!(f.from, Layer::TableStyle);
        let Fill::Solid(c) = &f.value else { panic!() };
        assert_eq!(c.rgb, Rgb([rgb; 3]));
    }
    let c = &t.rows[2].cells[2];
    assert_eq!(c.fill.as_ref().unwrap().value, Fill::None);
    assert_eq!(c.fill.as_ref().unwrap().from, Layer::Direct);
    assert_eq!(c.insets[0].value, 123);
    assert_eq!(c.anchor.value, "ctr");
    assert_eq!((c.row_span, c.col_span), (1, 1));
    assert!(doc.deck().warnings.iter().any(|w| w.contains("宽高为负")));
    assert!(doc.deck().warnings.iter().any(|w| w.contains("跨度越出")));
}

#[test]
fn fonts_percent_mapping_and_alternate() {
    let theme = format!(
        r#"<a:theme xmlns:a="{A}"><a:themeElements><a:clrScheme><a:accent1><a:srgbClr val="123456"/></a:accent1></a:clrScheme><a:fontScheme><a:minorFont><a:latin typeface="Latin"/><a:ea typeface="fallback"/><a:font script="Hans" typeface="CN"/><a:font script="Hant" typeface="TW"/><a:font script="Jpan" typeface="JP"/><a:font script="Hang" typeface="KR"/></a:minorFont><a:majorFont><a:ea typeface="major"/><a:font script="Jpan" typeface="major JP"/></a:majorFont></a:fontScheme></a:themeElements></a:theme>"#
    );
    let mut runs = String::new();
    for (attributes, role) in [
        ("", "+mn-ea"),
        (r#"lang="en" altLang="ja-JP""#, "+mn-ea"),
        (r#"lang="zh-HK" altLang="ja""#, "+mn-ea"),
        (r#"lang="zh-SG""#, "+mn-ea"),
        (r#"lang="ko""#, "+mn-ea"),
        (r#"lang="ja""#, "+mj-ea"),
        (r#"lang="zh""#, "+mj-ea"),
    ] {
        runs.push_str(&format!(r#"<a:r><a:rPr {attributes} baseline="-12.5%"><a:ea typeface="{role}"/></a:rPr><a:t>x</a:t></a:r>"#));
    }
    let s = shape(
        2,
        "文字",
        &format!(
            r#"<p:txBody><a:bodyPr><a:normAutofit fontScale="55%" lnSpcReduction="20%"/></a:bodyPr><a:p><a:pPr><a:lnSpc><a:spcPct val="110%"/></a:lnSpc></a:pPr><mc:AlternateContent><mc:Choice Requires="modern">{runs}</mc:Choice></mc:AlternateContent></a:p></p:txBody>"#
        ),
    );
    let grouped = format!(
        r#"<mc:AlternateContent><mc:Choice Requires="modern">{}</mc:Choice></mc:AlternateContent>"#,
        group(3, &shape(4, "子", ""))
    );
    let slide = part(
        "sld",
        &tree(
            &(s + &grouped),
            "<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>",
        ),
    );
    let doc = package(
        slide,
        &[
            ("ppt/theme.xml", theme),
            (
                "ppt/_rels/slide.xml.rels",
                relations(&[("l", "slideLayout", "layout.xml", false)]),
            ),
        ],
    );
    let page = &doc.deck().pages[0];
    let text = page.elements[0].text.as_ref().unwrap();
    assert!(page.elements[0].alternate);
    assert!(page.find(&ElementId(vec![3, 4])).unwrap().alternate);
    assert_eq!(
        text.autofit.value,
        AutoFit::Shrink {
            scale: 55000,
            line_cut: 20000
        }
    );
    assert_eq!(text.paras[0].line.value, Spacing::Percent(110000));
    for (span, expected) in text.paras[0]
        .spans
        .iter()
        .zip(["fallback", "JP", "TW", "CN", "KR", "major JP", "major"])
    {
        assert_eq!(span.props.ea.value.name, expected);
        assert_eq!(span.props.baseline.value, -12500);
        assert_eq!(span.props.latin.from, Layer::Theme);
        assert_eq!(span.props.color.from, Layer::Theme);
        assert_eq!(
            span.props.color.value.as_ref().unwrap().rgb,
            Rgb([0x12, 0x34, 0x56])
        );
    }
    assert_eq!(text.paras[0].spans.len(), 7);
}

#[test]
fn chart_groups_caches_and_categories() {
    let chart = format!(
        r#"<c:chartSpace xmlns:c="{C}"><c:chart><c:plotArea><c:scatterChart><c:ser><c:cat><c:strLit><c:ptCount val="1"/><c:pt idx="0"><c:v>A</c:v></c:pt></c:strLit></c:cat><c:yVal><c:numLit><c:ptCount val="100001"/><c:pt idx="100000"><c:v>5</c:v></c:pt></c:numLit></c:yVal></c:ser><c:axId val="1"/><c:axId val="2"/></c:scatterChart><c:lineChart><c:ser><c:cat><c:strLit><c:pt idx="0"><c:v>B</c:v></c:pt></c:strLit></c:cat></c:ser><c:axId val="3"/><c:axId val="4"/></c:lineChart><c:catAx><c:axId val="3"/><c:axPos val="t"/><c:crossAx val="4"/><c:crosses val="max"/></c:catAx><c:valAx><c:axId val="4"/><c:axPos val="r"/><c:crossAx val="3"/></c:valAx><c:valAx><c:axId val="1"/><c:axPos val="b"/><c:crossAx val="2"/></c:valAx><c:valAx><c:axId val="2"/><c:axPos val="l"/><c:crossAx val="1"/></c:valAx></c:plotArea></c:chart></c:chartSpace>"#
    );
    let slide = part("sld", &tree(&graphic(2, r#"<c:chart r:id="chart"/>"#), ""));
    let doc = package(
        slide,
        &[
            (
                "ppt/_rels/slide.xml.rels",
                relations(&[("chart", "chart", "chart.xml", false)]),
            ),
            ("ppt/chart.xml", chart),
        ],
    );
    let Kind::Chart(c) = &doc.deck().pages[0].elements[0].kind else {
        panic!()
    };
    assert!(!c.complete);
    assert_eq!(c.series[0].values.len(), 100000);
    assert!(!c.series[0].secondary);
    assert!(c.series[1].secondary);
    assert_eq!(c.categories, ["A"]);
    assert_eq!(c.series[1].categories.as_deref(), Some(&["B".into()][..]));
    assert!(
        doc.deck()
            .warnings
            .iter()
            .any(|w| w.contains("ppt/chart.xml") && w.contains("100000"))
    );
}

#[test]
fn comment_anchors_and_notes_relationships() {
    let shape_xml = shape(
        4,
        "文字",
        "<p:txBody><a:p><a:r><a:t>abc</a:t></a:r></a:p></p:txBody>",
    );
    let mut comments = String::new();
    let hash = "abc\r"
        .encode_utf16()
        .fold(0u32, |h, c| h.wrapping_mul(33).wrapping_add(c.into()));
    for (i, (page, marker)) in [
        (301, r#"<ac:txMk cp="0"/>"#.to_owned()),
        (302, r#"<ac:txMk cp="0" len="1"/>"#.to_owned()),
        (301, r#"<ac:txMk cp="2" len="4"/>"#.to_owned()),
        (
            301,
            r#"<ac:txMk cp="0" len="1"><ac:context len="4" hash="1"/></ac:txMk>"#.to_owned(),
        ),
        (
            301,
            format!(r#"<ac:txMk cp="1" len="1"><ac:context len="4" hash="{hash}"/></ac:txMk>"#),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        comments.push_str(&format!(r#"<q:cm id="{i}"><ac:txMkLst><pc:sldMk sldId="{page}"/><ac:spMk id="4"/>{marker}</ac:txMkLst></q:cm>"#));
    }
    let comments = format!(
        r#"<q:cmLst xmlns:q="http://schemas.microsoft.com/office/powerpoint/2018/8/main" xmlns:ac="http://schemas.microsoft.com/office/drawing/2013/main/command" xmlns:pc="http://schemas.microsoft.com/office/powerpoint/2013/main/command">{comments}</q:cmLst>"#
    );
    let notes = part("notes", &tree(&shape(5, "备注", r#"<p:txBody><a:p><a:r><a:rPr><a:hlinkClick r:id="url"/></a:rPr><a:t>网址</a:t></a:r></a:p></p:txBody>"#).replace("<p:nvPr/>", r#"<p:nvPr><p:ph type="body"/></p:nvPr>"#), ""));
    let doc = package(
        part("sld", &tree(&shape_xml, "")),
        &[
            (
                "ppt/_rels/slide.xml.rels",
                relations(&[
                    ("cm", "comments", "comment.xml", false),
                    ("nt", "notesSlide", "notes.xml", false),
                    ("url", "hyperlink", "https://slide.example", true),
                ]),
            ),
            ("ppt/comment.xml", comments),
            ("ppt/notes.xml", notes),
            (
                "ppt/_rels/notes.xml.rels",
                relations(&[("url", "hyperlink", "https://notes.example", true)]),
            ),
        ],
    );
    let p = &doc.deck().pages[0];
    let id = ElementId(vec![4]);
    assert_eq!(p.comments[0].anchor, Anchor::Element(id.clone()));
    assert_eq!(p.comments[1].anchor, Anchor::Gone);
    assert_eq!(p.comments[2].anchor, Anchor::Lost(id.clone()));
    assert_eq!(p.comments[3].anchor, Anchor::Lost(id.clone()));
    assert_eq!(
        p.comments[4].anchor,
        Anchor::Text {
            id,
            cell: None,
            start: 1,
            len: 1,
            quote: "b".into()
        }
    );
    assert_eq!(
        p.notes.as_ref().unwrap().text.paras[0].spans[0].link,
        Some(Link::Url("https://notes.example".into()))
    );
}

#[test]
fn expanded_relationship_budget() {
    let shapes: String = (1..=1030)
        .map(|id| {
            shape(id, "长链接", "").replace(
                "/><p:cNvSpPr",
                r#"><a:hlinkClick r:id="url"/></p:cNvPr><p:cNvSpPr"#,
            )
        })
        .collect();
    let url = format!("https://example.org/{}", "a".repeat(256 * 1024));
    let bytes = package_bytes(
        part("sld", &tree(&shapes, "")),
        &[(
            "ppt/_rels/slide.xml.rels",
            relations(&[("url", "hyperlink", &url, true)]),
        )],
    );
    assert_eq!(
        Document::open(bytes, &Open::default()).unwrap_err(),
        Error::TooLarge
    );
}

#[test]
fn f2_namespace_uri_limit() {
    let slide = part(
        "sld",
        &tree(&format!("<x:e xmlns:x='urn:{}'/>", "x".repeat(4096)), ""),
    );
    assert_eq!(
        Document::open(package_bytes(slide, &[]), &Open::default()).unwrap_err(),
        Error::TooLarge
    );
}

#[test]
fn f2_missing_relationship_id() {
    for (part_name, xml) in [
        (
            "ppt/presentation.xml",
            part(
                "presentation",
                r#"<p:sldMasterIdLst><p:sldMasterId/></p:sldMasterIdLst>"#,
            ),
        ),
        (
            "ppt/master.xml",
            part(
                "sldMaster",
                &tree("", "<p:sldLayoutIdLst><p:sldLayoutId/></p:sldLayoutIdLst>"),
            ),
        ),
        (
            "ppt/presentation.xml",
            part(
                "presentation",
                r#"<p:custShowLst><p:custShow><p:sldLst><p:sld/></p:sldLst></p:custShow></p:custShowLst>"#,
            ),
        ),
    ] {
        let bytes = package_bytes(part("sld", &tree("", "")), &[(part_name, xml)]);
        assert!(
            matches!(
                Document::open(bytes, &Open::default()),
                Err(Error::Damaged(_))
            ),
            "{part_name}"
        );
    }
}

#[test]
fn f2_smartart_paragraphs_and_breaks() {
    let slide = part(
        "sld",
        &tree(
            &graphic(
                3,
                r#"<dgm:relIds xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram" r:dm="d"/>"#,
            ),
            "",
        ),
    );
    let data = format!(
        r#"<dgm:dataModel xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram" xmlns:a="{A}"><dgm:ptLst><dgm:pt><dgm:t><a:p><a:r><a:t>North</a:t></a:r></a:p><a:p><a:r><a:t>America</a:t></a:r><a:br/><a:r><a:t>South</a:t></a:r></a:p></dgm:t></dgm:pt></dgm:ptLst></dgm:dataModel>"#
    );
    let doc = package(
        slide,
        &[
            (
                "ppt/_rels/slide.xml.rels",
                relations(&[("d", "diagramData", "diagram.xml", false)]),
            ),
            ("ppt/diagram.xml", data),
        ],
    );
    let Kind::SmartArt(nodes) = &doc.deck().pages[0].elements[0].kind else {
        panic!()
    };
    assert_eq!(nodes, &["North\nAmerica\u{b}South"]);
    assert_eq!(
        doc.find(
            &engine_core::find::Query::new("North America"),
            &Default::default()
        )
        .unwrap()
        .total,
        1
    );
}

#[test]
fn f2_invalid_utf16_comment_and_zero_length_cell() {
    let table = graphic(
        5,
        r#"<a:tbl xmlns:a16="http://schemas.microsoft.com/office/drawing/2014/main"><a:tblGrid><a:gridCol w="1"><a:extLst><a:ext><a16:colId val="10"/></a:ext></a:extLst></a:gridCol></a:tblGrid><a:tr h="2"><a:tc><a:txBody><a:p><a:r><a:t>😀</a:t></a:r></a:p></a:txBody></a:tc><a:extLst><a:ext><a16:rowId val="20"/></a:ext></a:extLst></a:tr></a:tbl>"#,
    );
    let slide = part(
        "sld",
        &tree(
            &(shape(
                4,
                "字",
                "<p:txBody><a:p><a:r><a:t>😀</a:t></a:r></a:p></p:txBody>",
            ) + &table),
            "",
        ),
    );
    let comments = r#"<q:cmLst xmlns:q="http://schemas.microsoft.com/office/powerpoint/2018/8/main" xmlns:ac="http://schemas.microsoft.com/office/drawing/2013/main/command"><q:cm id="1"><ac:txMkLst><ac:spMk id="4"/><ac:txMk cp="1" len="1"/></ac:txMkLst></q:cm><q:cm id="2"><ac:txMkLst><ac:graphicFrameMk id="5"/><ac:tcMk rowId="20" colId="10"/><ac:txMk cp="0" len="0"/></ac:txMkLst></q:cm></q:cmLst>"#;
    let doc = package(
        slide,
        &[
            (
                "ppt/_rels/slide.xml.rels",
                relations(&[("c", "comments", "comments.xml", false)]),
            ),
            ("ppt/comments.xml", comments.into()),
        ],
    );
    let comments = &doc.deck().pages[0].comments;
    assert_eq!(comments[0].anchor, Anchor::Lost(ElementId(vec![4])));
    assert!(matches!(&comments[1].anchor, Anchor::Text { cell: Some(c), len: 0, .. } if c == "A1"));
}

#[test]
fn f2_comments_part_over_limit() {
    let bytes = package_bytes(
        part("sld", &tree("", "")),
        &[
            (
                "ppt/_rels/slide.xml.rels",
                relations(&[("c", "comments", "comments.xml", false)]),
            ),
            ("ppt/comments.xml", format!("<cm>{}</cm>", "a".repeat(8192))),
        ],
    );
    let options = Open {
        limits: engine_ppt::Limits {
            part: 4096,
            ..Default::default()
        },
        ..Default::default()
    };
    assert_eq!(
        Document::open(bytes, &options).unwrap_err(),
        Error::TooLarge
    );
}

#[test]
fn f2_center_title_inherits_master() {
    let ph = |kind: &str, inner: &str| {
        shape(2, "标题", inner).replace(
            "<p:nvPr/>",
            &format!("<p:nvPr><p:ph type='{kind}'/></p:nvPr>"),
        )
    };
    for (master_kind, layout_kind) in [("ctrTitle", "title"), ("title", "ctrTitle")] {
        let master = part(
            "sldMaster",
            &tree(
                &ph(
                    master_kind,
                    r#"<p:spPr><a:xfrm><a:off x="11" y="22"/><a:ext cx="333" cy="444"/></a:xfrm></p:spPr><p:txBody><a:lstStyle><a:lvl1pPr><a:defRPr sz="3100"/></a:lvl1pPr></a:lstStyle><a:p/></p:txBody>"#,
                ),
                r#"<p:sldLayoutIdLst><p:sldLayoutId r:id="l"/></p:sldLayoutIdLst>"#,
            ),
        );
        let layout = part("sldLayout", &tree(&ph(layout_kind, ""), ""));
        let slide = part(
            "sld",
            &tree(
                &ph(
                    layout_kind,
                    "<p:txBody><a:p><a:r><a:t>标题</a:t></a:r></a:p></p:txBody>",
                ),
                "",
            ),
        );
        let doc = package(
            slide,
            &[
                ("ppt/master.xml", master),
                ("ppt/layout.xml", layout),
                (
                    "ppt/_rels/slide.xml.rels",
                    relations(&[("l", "slideLayout", "layout.xml", false)]),
                ),
            ],
        );
        let e = &doc.deck().pages[0].elements[0];
        assert_eq!(e.frame.as_ref().unwrap().value.x, 11);
        assert_eq!(
            e.text.as_ref().unwrap().paras[0].spans[0].props.size.value,
            3100
        );
    }
}

#[test]
fn f2_find_long_locations_and_empty_section() {
    let slide = part(
        "sld",
        &tree(
            &shape(
                2,
                &"名".repeat(4096),
                &format!(
                    "<p:txBody><a:p><a:r><a:t>{}</a:t></a:r></a:p></p:txBody>",
                    "findme ".repeat(100)
                ),
            ),
            "",
        ),
    );
    let pres = part(
        "presentation",
        r#"<p:sldIdLst><p:sldId id="301" r:id="s"/></p:sldIdLst><p:extLst><p:ext><modern:sectionLst><modern:section name="空节"/></modern:sectionLst></p:ext></p:extLst>"#,
    );
    let doc = package(slide, &[("ppt/presentation.xml", pres)]);
    let mut q = engine_core::find::Query::new("findme");
    q.max_hits = 100;
    let found = doc.find(&q, &Default::default()).unwrap();
    assert_eq!(found.total, 100);
    assert!(
        found
            .hits
            .iter()
            .all(|h| h.location.name.as_ref().unwrap().chars().count() <= 257
                && h.location.label.chars().count() <= 385)
    );
    let found = doc
        .find(&engine_core::find::Query::new("空节"), &Default::default())
        .unwrap();
    assert_eq!(found.total, 1);
    assert!(found.hits[0].location.label.contains("没有页"));
    assert!(
        serde_json::to_value(&found.hits[0].location)
            .unwrap()
            .get("page")
            .is_none()
    );
}

#[test]
fn f2_read_table_raw_page_boundary() {
    let tag = format!(
        "<a:tbl><a:tblGrid><a:gridCol w='1'/></a:tblGrid><a:tr h='2'><a:tc><a:txBody><a:p><a:r><a:t>{}BC{}|尾</a:t></a:r></a:p></a:txBody></a:tc></a:tr></a:tbl>",
        "a".repeat(498),
        "d".repeat(510)
    );
    let doc = package(part("sld", &tree(&graphic(5, &tag), "")), &[]);
    let mut options = engine_ppt::read::ReadOptions {
        scope: engine_ppt::read::Scope {
            pages: Some("1".into()),
            ..Default::default()
        },
        max_chars: 500,
        ..Default::default()
    };
    let result = doc.read(&options).unwrap();
    assert!(result.text.ends_with(&"a".repeat(498)));
    assert_eq!(result.pages[0].elements[0].text, "a".repeat(498));
    options.after = result.next;
    let next = doc.read(&options).unwrap();
    assert!(next.text.starts_with("BC"));
    assert!(next.pages[0].elements[0].text.starts_with("BC"));
    let mut raw = result.pages[0].elements[0].text.clone();
    raw.push_str(&next.pages[0].elements[0].text);
    options.after = next.next;
    while options.after.is_some() {
        let r = doc.read(&options).unwrap();
        for e in r.pages.iter().flat_map(|p| &p.elements) {
            raw.push_str(&e.text);
        }
        options.after = r.next;
    }
    assert_eq!(
        raw,
        format!("{}BC{}|尾\n", "a".repeat(498), "d".repeat(510))
    );
}

#[test]
fn f2_chart_labels_and_axis() {
    let slide = part("sld", &tree(&graphic(6, r#"<c:chart r:id="chart"/>"#), ""));
    let chart = format!(
        r#"<c:chartSpace xmlns:c="{C}" xmlns:a="{A}"><c:chart><c:plotArea><c:barChart><c:barDir val="col"/><c:ser><c:tx><c:v>系列</c:v></c:tx><c:cat><c:strRef><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>000000000001.2340</c:v></c:pt></c:strCache></c:strRef></c:cat><c:val><c:numRef><c:numCache><c:ptCount val="1"/><c:pt idx="0"><c:v>2.00</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser><c:axId val="1"/><c:axId val="2"/></c:barChart><c:catAx><c:axId val="1"/><c:axPos val="b"/><c:crossAx val="2"/></c:catAx><c:valAx><c:axId val="2"/><c:axPos val="l"/><c:title><c:tx><c:rich><a:p><a:r><a:t>累计利润</a:t></a:r></a:p></c:rich></c:tx></c:title><c:crossAx val="1"/></c:valAx></c:plotArea></c:chart></c:chartSpace>"#
    );
    let doc = package(
        slide,
        &[
            (
                "ppt/_rels/slide.xml.rels",
                relations(&[("chart", "chart", "chart.xml", false)]),
            ),
            ("ppt/chart.xml", chart),
        ],
    );
    let found = doc
        .find(
            &engine_core::find::Query::new("累计利润"),
            &Default::default(),
        )
        .unwrap();
    assert_eq!(found.total, 1);
    let r = doc
        .read(&engine_ppt::read::ReadOptions {
            scope: engine_ppt::read::Scope {
                pages: Some("1".into()),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
    assert!(r.text.contains("000000000001.2340"), "{}", r.text);
}

#[test]
fn f2_oversized_image_is_omitted() {
    let slide = part(
        "sld",
        &tree(
            r#"<p:pic><p:nvPicPr><p:cNvPr id="4" name="图"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="img"/></p:blipFill><p:spPr/></p:pic>"#,
            "",
        ),
    );
    // 完整的 PNG 头足以复现读取器对图片尺寸的判断。
    let bytes = package_bytes(
        slide,
        &[(
            "ppt/_rels/slide.xml.rels",
            relations(&[("img", "image", "img.png", false)]),
        )],
    );
    // 数值小于像素上限的损坏图，实际缩图失败也不能回原附件。
    for (size, reason) in [(20000u32, "像素"), (2000u32, "缩图")] {
        let mut zip = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
        let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for i in 0..zip.len() {
            out.raw_copy_file(zip.by_index_raw(i).unwrap()).unwrap();
        }
        out.start_file("ppt/img.png", zip::write::SimpleFileOptions::default())
            .unwrap();
        out.write_all(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR").unwrap();
        out.write_all(&size.to_be_bytes()).unwrap();
        out.write_all(&size.to_be_bytes()).unwrap();
        // 位深、颜色、压缩等五个字节，加校验和（读头不查）。
        out.write_all(&[8, 2, 0, 0, 0, 0, 0, 0, 0]).unwrap();
        let doc = Document::open(out.finish().unwrap().into_inner(), &Open::default()).unwrap();
        let r = doc
            .read(&engine_ppt::read::ReadOptions {
                scope: engine_ppt::read::Scope {
                    pages: Some("1".into()),
                    ..Default::default()
                },
                images: true,
                ..Default::default()
            })
            .unwrap();
        assert!(r.attachments.is_empty());
        assert!(
            r.context
                .iter()
                .any(|s| s.contains("第1页 [4]") && s.contains(reason)),
            "{:?}",
            r.context
        );
    }
}
