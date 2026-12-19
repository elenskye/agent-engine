use super::{base::*, objects::*};

fn group(id: u32, attrs: &str, shapes: &str) -> String {
    format!(
        r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="{id}" name="组合 {id}"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm{attrs}><a:off x="952500" y="1905000"/><a:ext cx="7620000" cy="3810000"/><a:chOff x="0" y="0"/><a:chExt cx="7620000" cy="3810000"/></a:xfrm></p:grpSpPr>{shapes}</p:grpSp>"#
    )
}

/// 组合的层级编号、坐标换算、旋转与翻转。
pub fn groups() -> Vec<u8> {
    let mut d = Deck::new(1, 1280);
    d.slide(5, &title("采样流程"), "", OVR, "");
    let children = rectangle(4, "步骤", [0, 0, 250, 100], "步骤 1")
        + &group(
            7,
            r#" rot="1800000" flipH="1""#,
            &rectangle(8, "嵌套", [0, 0, 200, 100], "步骤 2"),
        );
    d.slide(
        5,
        &(title("组合流程") + &group(6, "", &children)),
        "",
        OVR,
        "",
    );
    d.slide(
        5,
        &(title("翻转流程")
            + &group(
                6,
                r#" rot="2700000" flipV="1""#,
                &rectangle(4, "样品", [0, 0, 260, 100], "样品"),
            )),
        "",
        OVR,
        "",
    );
    d.finish(false, false, false, "", "")
}

/// 两套母版、两个主题，版式重名、同类占位符与颜色映射。
pub fn masters() -> Vec<u8> {
    let mut d = Deck::new(2, 1280);
    let content = placeholder(3, "内容", r#"idx="1""#, None, &para("东岸站点", 0));
    d.slide(3, &(title("第一套") + &content), "", OVR, "");
    let map = format!(
        r#"<p:clrMapOvr><a:overrideClrMapping {}/></p:clrMapOvr>"#,
        MAP.replace(r#"bg1="lt1" tx1="dk1""#, r#"bg1="dk1" tx1="lt1""#)
    );
    d.slide(
        9,
        &(title("第二套")
            + &content
            + &placeholder(4, "内容二", r#"idx="2""#, None, &para("西岸站点", 0))),
        "",
        &map,
        "",
    );
    d.finish(false, false, false, "", "")
}

/// 老式批注，两位作者及页内坐标。
pub fn legacy_comments() -> Vec<u8> {
    let mut d = Deck::new(1, 1280);
    let slide = d.slide(5, &title("历史观测记录"), "", OVR, "");
    d.pkg.ppt("ppt/commentAuthors.xml","commentAuthors",root("cmAuthorLst","",r#"<p:cmAuthor id="0" name="林小柚" initials="林" lastIdx="1" clrIdx="0"/><p:cmAuthor id="1" name="陈知远" initials="陈" lastIdx="1" clrIdx="1"/>"#));
    d.pkg.rel(
        "ppt/presentation.xml",
        "authors",
        "commentAuthors",
        "commentAuthors.xml",
    );
    d.pkg.ppt("ppt/comments/comment1.xml","comments",root("cmLst","",r#"<p:cm authorId="0" dt="2026-01-02T10:00:00" idx="1"><p:pos x="100" y="200"/><p:text>复核时间</p:text></p:cm><p:cm authorId="1" dt="2026-01-02T10:01:00" idx="1"><p:pos x="300" y="400"/><p:text>确认地点</p:text></p:cm>"#));
    d.pkg
        .rel(&slide, "rId2", "comments", "../comments/comment1.xml");
    d.finish(false, false, false, "", "")
}

fn choice(prefix: &str, uri: &str, chosen: &str, fallback: &str) -> String {
    format!(
        r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:{prefix}="{uri}"><mc:Choice Requires="{prefix}">{chosen}</mc:Choice><mc:Fallback>{fallback}</mc:Fallback></mc:AlternateContent>"#
    )
}

fn smartart(pkg: &mut Package, slide: &str) -> String {
    let ns = "http://schemas.openxmlformats.org/drawingml/2006/diagram";
    let dsp = "http://schemas.microsoft.com/office/drawing/2008/diagram";
    let doc = "{11111111-1111-4111-8111-111111111111}";
    let node = "{22222222-2222-4222-8222-222222222222}";
    let pres = "{33333333-3333-4333-8333-333333333333}";
    let pres_root = "{66666666-6666-4666-8666-666666666666}";
    let edge = "{44444444-4444-4444-8444-444444444444}";
    let par = "{99999999-9999-4999-8999-999999999999}";
    let sib = "{AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA}";
    let layout = "urn:example:tidal:layout";
    let style = "urn:example:tidal:style";
    let colors = "urn:example:tidal:colors";
    let text = format!("<a:bodyPr/><a:lstStyle/>{}", para("样品分类", 0));
    let data = format!(
        r#"<dgm:dataModel xmlns:dgm="{ns}" xmlns:a="{A}" xmlns:dsp="{dsp}"><dgm:ptLst><dgm:pt modelId="{doc}" type="doc"><dgm:prSet loTypeId="{layout}" qsTypeId="{style}" csTypeId="{colors}"/></dgm:pt><dgm:pt modelId="{node}"><dgm:prSet/><dgm:spPr/><dgm:t>{text}</dgm:t></dgm:pt><dgm:pt modelId="{par}" type="parTrans" cxnId="{edge}"/><dgm:pt modelId="{sib}" type="sibTrans" cxnId="{edge}"/><dgm:pt modelId="{pres_root}" type="pres"><dgm:prSet presAssocID="{doc}" presName="root" presStyleCnt="0"/></dgm:pt><dgm:pt modelId="{pres}" type="pres"><dgm:prSet presAssocID="{node}" presName="node" presStyleLbl="node0" presStyleIdx="0" presStyleCnt="1"/></dgm:pt></dgm:ptLst><dgm:cxnLst><dgm:cxn modelId="{edge}" srcId="{doc}" destId="{node}" srcOrd="0" destOrd="0" parTransId="{par}" sibTransId="{sib}"/><dgm:cxn modelId="{{55555555-5555-4555-8555-555555555555}}" type="presOf" srcId="{node}" destId="{pres}" srcOrd="0" destOrd="0" presId="{layout}"/><dgm:cxn modelId="{{77777777-7777-4777-8777-777777777777}}" type="presOf" srcId="{doc}" destId="{pres_root}" srcOrd="0" destOrd="0" presId="{layout}"/><dgm:cxn modelId="{{88888888-8888-4888-8888-888888888888}}" type="presParOf" srcId="{pres_root}" destId="{pres}" srcOrd="0" destOrd="0" presId="{layout}"/></dgm:cxnLst><dgm:bg/><dgm:whole/><dgm:extLst><a:ext uri="{dsp}"><dsp:dataModelExt relId="draw" minVer="{ns}"/></a:ext></dgm:extLst></dgm:dataModel>"#
    );
    let l = format!(
        r#"<dgm:layoutDef xmlns:dgm="{ns}" xmlns:a="{A}" uniqueId="{layout}"><dgm:title val="潮滩分类"/><dgm:desc val="单节点"/><dgm:catLst><dgm:cat type="list" pri="1"/></dgm:catLst><dgm:layoutNode name="root"><dgm:alg type="composite"/><dgm:forEach name="items" axis="ch" ptType="node"><dgm:layoutNode name="node" styleLbl="node0"><dgm:alg type="tx"/><dgm:shape type="rect"/><dgm:presOf axis="self"/></dgm:layoutNode></dgm:forEach></dgm:layoutNode></dgm:layoutDef>"#
    );
    let s = format!(
        r#"<dgm:styleDef xmlns:dgm="{ns}" xmlns:a="{A}" uniqueId="{style}"><dgm:title val="简单"/><dgm:desc val="矩形"/><dgm:styleLbl name="node0"><dgm:style><a:lnRef idx="1"><a:schemeClr val="accent1"/></a:lnRef><a:fillRef idx="1"><a:schemeClr val="accent1"/></a:fillRef><a:effectRef idx="0"><a:schemeClr val="accent1"/></a:effectRef><a:fontRef idx="minor"><a:schemeClr val="lt1"/></a:fontRef></dgm:style></dgm:styleLbl></dgm:styleDef>"#
    );
    let c = format!(
        r#"<dgm:colorsDef xmlns:dgm="{ns}" xmlns:a="{A}" uniqueId="{colors}"><dgm:title val="潮水"/><dgm:desc val="主题色"/><dgm:styleLbl name="node0"><dgm:fillClrLst meth="repeat"><a:schemeClr val="accent1"/></dgm:fillClrLst><dgm:linClrLst/><dgm:effectClrLst/><dgm:txLinClrLst/><dgm:txFillClrLst/><dgm:txEffectClrLst/></dgm:styleLbl></dgm:colorsDef>"#
    );
    let draw = format!(
        r#"<dsp:drawing xmlns:dsp="{dsp}" xmlns:a="{A}"><dsp:spTree><dsp:nvGrpSpPr><dsp:cNvPr id="0" name=""/><dsp:cNvGrpSpPr/></dsp:nvGrpSpPr><dsp:grpSpPr/><dsp:sp modelId="{pres}"><dsp:nvSpPr><dsp:cNvPr id="1" name="分类"/><dsp:cNvSpPr/></dsp:nvSpPr><dsp:spPr>{}{GEOM}<a:solidFill><a:schemeClr val="accent1"/></a:solidFill></dsp:spPr><dsp:txBody>{text}</dsp:txBody></dsp:sp></dsp:spTree></dsp:drawing>"#,
        transform("a:xfrm", [0, 0, 500, 220])
    );
    for (id, name, kind, ct, xml) in [
        ("dm", "data1", "diagramData", "diagramData", data),
        ("lo", "layout1", "diagramLayout", "diagramLayout", l),
        ("qs", "quickStyle1", "diagramQuickStyle", "diagramStyle", s),
        ("cs", "colors1", "diagramColors", "diagramColors", c),
    ] {
        pkg.xml(
            &format!("ppt/diagrams/{name}.xml"),
            &format!("{CT}.drawingml.{ct}+xml"),
            xml,
        );
        pkg.rel(slide, id, kind, &format!("../diagrams/{name}.xml"));
    }
    pkg.xml(
        "ppt/diagrams/drawing1.xml",
        "application/vnd.ms-office.drawingml.diagramDrawing+xml",
        draw,
    );
    pkg.rel(
        slide,
        "draw",
        "http://schemas.microsoft.com/office/2007/relationships/diagramDrawing",
        "../diagrams/drawing1.xml",
    );
    frame(
        3,
        "分类图",
        [150, 150, 950, 440],
        ns,
        &format!(r#"<dgm:relIds xmlns:dgm="{ns}" r:dm="dm" r:lo="lo" r:qs="qs" r:cs="cs"/>"#),
    )
}

/// 兼容性分支、公式、瀑布图与回退图片、SmartArt。
pub fn alternate() -> Vec<u8> {
    let mut d = Deck::new(1, 1280);
    let chosen = rectangle(3, "已知分支", [100, 160, 400, 100], "p14 分支");
    let fallback = rectangle(3, "回退分支", [100, 160, 400, 100], "旧版回退");
    let other = choice(
        "unknown",
        "urn:example:unknown",
        &rectangle(4, "未知", [100, 300, 400, 100], "未知分支"),
        &rectangle(4, "回退", [100, 300, 400, 100], "未知 URI 的回退"),
    );
    d.slide(
        5,
        &(title("兼容性")
            + &choice(
                "p14",
                "http://schemas.microsoft.com/office/powerpoint/2010/main",
                &chosen,
                &fallback,
            )
            + &other),
        "",
        OVR,
        "",
    );
    let formula = choice(
        "a14",
        "http://schemas.microsoft.com/office/drawing/2010/main",
        r#"<a14:m><m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:r><m:t>x+1</m:t></m:r></m:oMath></a14:m>"#,
        &run("x+1"),
    );
    d.slide(
        5,
        &(title("观测公式")
            + &text_box(
                3,
                "公式",
                [100, 180, 1000, 200],
                &format!("<a:p>{formula}</a:p>"),
            )),
        "",
        OVR,
        "",
    );
    let slide = "ppt/slides/slide3.xml";
    let cx = "http://schemas.microsoft.com/office/drawing/2014/chartex";
    let chart = frame(
        3,
        "瀑布图",
        [100, 140, 1000, 480],
        cx,
        &format!(r#"<cx:chart xmlns:cx="{cx}" r:id="cx"/>"#),
    );
    d.pkg.rel(
        slide,
        "cx",
        "http://schemas.microsoft.com/office/2014/relationships/chartEx",
        "../charts/chartEx1.xml",
    );
    let level = |points: [&str; 3], format: &str| {
        let points: String = points
            .iter()
            .enumerate()
            .map(|(i, v)| format!(r#"<cx:pt idx="{i}">{v}</cx:pt>"#))
            .collect();
        format!(r#"<cx:lvl ptCount="3"{format}>{points}</cx:lvl>"#)
    };
    let data = format!(
        r#"<cx:data id="0"><cx:strDim type="cat"><cx:f>Sheet1!$A$2:$A$4</cx:f>{}</cx:strDim><cx:numDim type="val"><cx:f>Sheet1!$B$2:$B$4</cx:f>{}</cx:numDim></cx:data>"#,
        level(["初始", "增加", "减少"], ""),
        level(["5", "3", "-2"], r#" formatCode="General""#)
    );
    let series = r#"<cx:series layoutId="waterfall" uniqueId="{A0A0A0A0-1111-4222-8333-444444444444}"><cx:tx><cx:txData><cx:f>Sheet1!$B$1</cx:f><cx:v>变化</cx:v></cx:txData></cx:tx><cx:dataLabels pos="outEnd"><cx:visibility seriesName="0" categoryName="0" value="1"/></cx:dataLabels><cx:dataId val="0"/><cx:layoutPr><cx:subtotals/></cx:layoutPr></cx:series>"#;
    let axes = r#"<cx:axis id="0"><cx:catScaling gapWidth="0.5"/><cx:tickLabels/></cx:axis><cx:axis id="1"><cx:valScaling/><cx:majorGridlines/><cx:tickLabels/></cx:axis>"#;
    d.pkg.xml(
        "ppt/charts/chartEx1.xml",
        "application/vnd.ms-office.chartex+xml",
        format!(
            r#"<cx:chartSpace xmlns:cx="{cx}" xmlns:a="{A}" xmlns:r="{R}"><cx:chartData><cx:externalData r:id="book" cx:autoUpdate="0"/>{data}</cx:chartData><cx:chart><cx:plotArea><cx:plotAreaRegion>{series}</cx:plotAreaRegion>{axes}</cx:plotArea></cx:chart></cx:chartSpace>"#
        ),
    );
    chart_style(&mut d.pkg, "ppt/charts/chartEx1.xml");
    d.pkg.binary(
        "ppt/embeddings/waterfall.xlsx",
        &format!("{CT}.spreadsheetml.sheet"),
        workbook(&[
            vec!["阶段", "变化"],
            vec!["初始", "5"],
            vec!["增加", "3"],
            vec!["减少", "-2"],
        ]),
    );
    d.pkg.rel(
        "ppt/charts/chartEx1.xml",
        "book",
        "package",
        "../embeddings/waterfall.xlsx",
    );
    d.pkg.binary("ppt/media/fallback.png", "image/png", tide());
    d.pkg.rel(slide, "img", "image", "../media/fallback.png");
    d.slide(
        5,
        &(title("沉积变化") + &choice("cx", cx, &chart, &picture(3, "img", [100, 140, 1000, 480]))),
        "",
        OVR,
        "",
    );
    let art = smartart(&mut d.pkg, "ppt/slides/slide4.xml");
    d.slide(5, &(title("样品分类") + &art), "", OVR, "");
    d.finish(false, false, false, "", "")
}

/// 新式图表的样式和配色部件：缺一个，PowerPoint 就打不开整份文稿。
fn chart_style(pkg: &mut Package, chart: &str) {
    const ENTRIES: &str = "axisTitle categoryAxis chartArea dataLabel dataLabelCallout dataPoint dataPoint3D dataPointLine dataPointMarker dataPointMarkerLayout dataPointWireframe dataTable downBar dropLine errorBar floor gridlineMajor gridlineMinor hiLoLine leaderLine legend plotArea plotArea3D seriesAxis seriesLine title trendline trendlineLabel upBar valueAxis wall";
    let ns = format!(
        r#"xmlns:cs="http://schemas.microsoft.com/office/drawing/2012/chartStyle" xmlns:a="{A}""#
    );
    let entries: String = ENTRIES
        .split(' ')
        .map(|name| match name {
            "dataPointMarkerLayout" => format!("<cs:{name}/>"),
            "dataPoint" => r#"<cs:dataPoint><cs:lnRef idx="0"/><cs:fillRef idx="0"><cs:styleClr val="auto"/></cs:fillRef><cs:effectRef idx="0"/><cs:fontRef idx="minor"/><cs:spPr><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></cs:spPr></cs:dataPoint>"#.into(),
            _ => format!(
                r#"<cs:{name}><cs:lnRef idx="0"/><cs:fillRef idx="0"/><cs:effectRef idx="0"/><cs:fontRef idx="minor"/></cs:{name}>"#
            ),
        })
        .collect();
    let colors: String = (1..=6)
        .map(|i| format!(r#"<a:schemeClr val="accent{i}"/>"#))
        .collect();
    for (id, kind, file, ty, xml) in [
        (
            "style",
            "chartStyle",
            "style1.xml",
            "chartstyle",
            format!(r#"<cs:chartStyle {ns} id="419">{entries}</cs:chartStyle>"#),
        ),
        (
            "colors",
            "chartColorStyle",
            "colors1.xml",
            "chartcolorstyle",
            format!(
                r#"<cs:colorStyle {ns} meth="cycle" id="10">{colors}<cs:variation/></cs:colorStyle>"#
            ),
        ),
    ] {
        pkg.xml(
            &format!("ppt/charts/{file}"),
            &format!("application/vnd.ms-office.{ty}+xml"),
            xml,
        );
        pkg.rel(
            chart,
            id,
            &format!("http://schemas.microsoft.com/office/2011/relationships/{kind}"),
            file,
        );
    }
}

/// Strict 命名空间及关系类型，两页。
pub fn strict() -> Vec<u8> {
    let mut d = Deck::new(1, 1280);
    for n in 1..=2 {
        d.slide(
            3,
            &(title(&format!("Strict 第 {n} 页"))
                + &placeholder(3, "内容", r#"idx="1""#, None, &para("沉积物观测", 0))),
            "",
            OVR,
            "",
        );
    }
    d.finish(false, true, false, "", "")
}

/// 六十页，长正文、两万字单框、四十行八列表格。
pub fn long() -> Vec<u8> {
    let mut d = Deck::new(1, 1280);
    let sentence = "每次观测记录潮位温度流速粒径盐度和样点编号。";
    let words: String = sentence.chars().cycle().take(800).collect();
    let huge: String = sentence.chars().cycle().take(20000).collect();
    for n in 1..=60 {
        let mut shapes = title(&format!("观测记录 {n}"))
            + &placeholder(3, "内容", r#"idx="1""#, None, &para(&words, 0));
        if n == 30 {
            shapes.push_str(&text_box(
                4,
                "长文本",
                [80, 150, 1000, 450],
                &para(&huge, 0),
            ));
        }
        if n == 60 {
            let rows: Vec<Vec<String>> = (1..=40)
                .map(|r| (1..=8).map(|c| format!("记录 {r}-{c}")).collect())
                .collect();
            shapes.push_str(&table(4, &rows, false));
        }
        d.slide(3, &shapes, "", OVR, "");
    }
    d.finish(false, false, false, "", "")
}

fn english(template: bool) -> Vec<u8> {
    let mut d = Deck::new(1, 960);
    d.slide(
        3,
        &(title("Intertidal sediments")
            + &placeholder(
                3,
                "Content",
                r#"idx="1""#,
                None,
                &(para("Sampling design", 0)
                    + &para("Tidal elevation", 1)
                    + &para("Grain size", 2)),
            )),
        "",
        OVR,
        "",
    );
    d.finish(template, false, false, "", "")
}

/// 4:3 英文正文，项目符号继承自母版。
pub fn wide43() -> Vec<u8> {
    english(false)
}

/// 4:3 模板，主部件使用 template 内容类型。
pub fn template() -> Vec<u8> {
    english(true)
}
