use super::{base::*, objects::*};

const AUTHOR1: &str = "{10101010-1010-4010-8010-101010101010}";
const AUTHOR2: &str = "{20202020-2020-4020-8020-202020202020}";
const MODERN: &str = "http://schemas.microsoft.com/office/powerpoint/2018/8/main";
const MR: &str = "http://schemas.microsoft.com/office/2018/10/relationships";

fn comments(pkg: &mut Package, page: usize) -> String {
    let slide = format!("ppt/slides/slide{page}.xml");
    let path = format!("ppt/comments/modernComment_{page}_0.xml");
    pkg.rel(
        &slide,
        "comment",
        &format!("{MR}/comments"),
        &format!("../comments/modernComment_{page}_0.xml"),
    );
    let anchor = |id, kind: &str, inner: &str| {
        format!(
            r#"<ac:{kind} xmlns:ac="http://schemas.microsoft.com/office/drawing/2013/main/command"><pc:docMk xmlns:pc="http://schemas.microsoft.com/office/powerpoint/2013/main/command"/><pc:sldMk xmlns:pc="http://schemas.microsoft.com/office/powerpoint/2013/main/command" cId="0" sldId="{}"/><ac:spMk id="{id}" creationId="{{00000000-0000-0000-0000-000000000000}}"/>{inner}</ac:{kind}>"#,
            255 + page
        )
    };
    let tx = |text| {
        format!(
            "<p188:txBody><a:bodyPr/><a:lstStyle/>{}</p188:txBody>",
            para(text, 0)
        )
    };
    let mut list = String::new();
    if page == 3 {
        list.push_str(&format!(r#"<p188:cm id="{{30303030-3030-4030-8030-303030303030}}" authorId="{AUTHOR1}" created="2026-01-02T10:00:00">{}</p188:cm>"#,anchor(2,"deMkLst","")+&tx("标题很清楚")));
        let content = "潮汐决定暴露时间\r水动力改变颗粒分布\r";
        let hash = content
            .encode_utf16()
            .fold(0u32, |h, c| h.wrapping_mul(33).wrapping_add(u32::from(c)));
        let mark = format!(
            r#"<ac:txMk cp="0" len="2"><ac:context len="{}" hash="{hash}"/></ac:txMk>"#,
            content.encode_utf16().count()
        );
        list.push_str(&format!(r#"<p188:cm id="{{40404040-4040-4040-8040-404040404040}}" authorId="{AUTHOR2}" created="2026-01-02T10:01:00">{}<p188:pos x="800000" y="500000"/><p188:replyLst><p188:reply id="{{50505050-5050-4050-8050-505050505050}}" authorId="{AUTHOR1}" created="2026-01-02T11:00:00">{}</p188:reply></p188:replyLst>{}</p188:cm>"#,anchor(3,"txMkLst",&mark),tx("已补充观测记录"),tx("补充潮差依据")));
    } else {
        list.push_str(&format!(r#"<p188:cm id="{{60606060-6060-4060-8060-606060606060}}" authorId="{AUTHOR2}" created="2026-01-02T10:02:00" status="resolved">{}</p188:cm>"#,anchor(2,"deMkLst","")+&tx("检查完成")));
    }
    pkg.xml(
        &path,
        "application/vnd.ms-powerpoint.comments+xml",
        format!(
            r#"<p188:cmLst xmlns:p188="{MODERN}" xmlns:a="{A}" xmlns:r="{R}">{list}</p188:cmLst>"#
        ),
    );
    format!(
        r#"<p:extLst><p:ext uri="{{6950BFC3-D8DA-4A85-94F7-54DA5524770B}}"><p188:commentRel xmlns:p188="{MODERN}" r:id="comment"/></p:ext></p:extLst>"#
    )
}

fn notes(pkg: &mut Package) {
    let master = "ppt/notesMasters/notesMaster1.xml";
    let shapes = placeholder(
        2,
        "幻灯片图像",
        r#"type="sldImg" idx="2""#,
        Some([70, 100, 575, 324]),
        "<a:p/>",
    ) + &placeholder(
        3,
        "备注",
        r#"type="body" idx="3""#,
        Some([70, 460, 575, 360]),
        "<a:p/>",
    );
    pkg.ppt(
        master,
        "notesMaster",
        root(
            "notesMaster",
            "",
            &format!(r#"{}<p:clrMap {MAP}/><p:notesStyle/>"#, common("", &shapes)),
        ),
    );
    // 备注母版要有自己的主题：和幻灯片母版共用一份，PowerPoint 要修复才打得开。
    pkg.xml("ppt/theme/theme2.xml", &format!("{CT}.theme+xml"), theme(1));
    pkg.rel(master, "rId1", "theme", "../theme/theme2.xml");
    pkg.rel(
        "ppt/presentation.xml",
        "notes",
        "notesMaster",
        "notesMasters/notesMaster1.xml",
    );
    for (page, text) in [
        (1, "介绍调查动机与采样地点。"),
        (3, "现场说明涨落潮时间。"),
        (8, "提醒听众单位和采样误差。"),
    ] {
        let path = format!("ppt/notesSlides/notesSlide{page}.xml");
        let slide = format!("ppt/slides/slide{page}.xml");
        let shapes = placeholder(2, "幻灯片图像", r#"type="sldImg" idx="2""#, None, "<a:p/>")
            + &placeholder(3, "备注", r#"type="body" idx="3""#, None, &para(text, 0));
        pkg.ppt(
            &path,
            "notesSlide",
            root("notes", "", &(common("", &shapes) + OVR)),
        );
        pkg.rel(
            &path,
            "rId1",
            "notesMaster",
            "../notesMasters/notesMaster1.xml",
        );
        pkg.rel(
            &path,
            "rId2",
            "slide",
            &format!("../slides/slide{page}.xml"),
        );
        pkg.rel(
            &slide,
            "notes",
            "notesSlide",
            &format!("../notesSlides/notesSlide{page}.xml"),
        );
    }
}

/// 十二页课题汇报：版式继承、多级正文、图表与工作簿、图片、连接线、表格、备注、节和新式批注。
pub fn report() -> Vec<u8> {
    let mut d = Deck::new(1, 1280);
    let cover = placeholder(
        2,
        "封面标题",
        r#"type="ctrTitle""#,
        None,
        &para("潮间带沉积物调查", 0),
    ) + &placeholder(
        3,
        "副标题",
        r#"type="subTitle" idx="1""#,
        None,
        &para("林小柚 · 陈知远", 0),
    );
    d.slide(1, &cover, "", OVR, "");
    d.slide(
        2,
        &(title("第一部分：采样设计")
            + &placeholder(
                3,
                "章节",
                r#"type="body" idx="1""#,
                None,
                &para("沿岸剖面与潮位", 0),
            )),
        "",
        OVR,
        "",
    );
    let ext = comments(&mut d.pkg, 3);
    let body = placeholder(
        3,
        "内容",
        r#"idx="1""#,
        None,
        &(para("潮汐决定暴露时间", 0) + &para("水动力改变颗粒分布", 1)),
    );
    d.slide(3, &(title("为什么潮间带不同") + &body), "", OVR, &ext);
    let ext = comments(&mut d.pkg, 4);
    let rich = r#"<a:p><a:pPr lvl="0"><a:buChar char="•"/></a:pPr><a:r><a:rPr b="1" i="1" sz="2800"><a:solidFill><a:srgbClr val="BD572F"/></a:solidFill></a:rPr><a:t>沉积物缺氧</a:t></a:r><a:br/><a:r><a:t>氧扩散受限，记录 O</a:t></a:r><a:r><a:rPr baseline="30000"/><a:t>2</a:t></a:r></a:p>"#;
    d.slide(
        3,
        &(title("潮滩过程") + &placeholder(3, "内容", r#"idx="1""#, None, rich)),
        "",
        OVR,
        &ext,
    );
    let chart1 = chart(&mut d.pkg, "ppt/slides/slide5.xml", 1, false);
    d.slide(5, &(title("潮位与含水率") + &chart1), "", OVR, "");
    let chart2 = chart(&mut d.pkg, "ppt/slides/slide6.xml", 2, true);
    d.slide(5, &(title("颗粒组成") + &chart2), "", OVR, "");
    d.pkg.binary("ppt/media/tidal.png", "image/png", tide());
    d.pkg.rel(
        "ppt/slides/slide7.xml",
        "image",
        "image",
        "../media/tidal.png",
    );
    d.slide(
        5,
        &(title("现场剖面") + &picture(3, "image", [130, 155, 1000, 440])),
        "",
        OVR,
        "",
    );
    let rows = [
        ["采样位置", "", "浓度"].as_slice(),
        ["潮位", "有机碳", "含氮量"].as_slice(),
        ["高潮位", "2.6", "1.2"].as_slice(),
        ["低潮位", "4.2", "2.1"].as_slice(),
    ]
    .iter()
    .map(|r| r.iter().map(|s| s.to_string()).collect())
    .collect::<Vec<_>>();
    d.slide(
        5,
        &(title("实验记录") + &table(3, &rows, true)),
        "",
        OVR,
        "",
    );
    let shapes = title("隐藏的补充页")
        + &rectangle(3, "采样", [100, 210, 270, 120], "采样")
        + &rectangle(4, "分析", [670, 210, 270, 120], "分析")
        + &connector();
    d.slide(5, &shapes, r#" show="0""#, OVR, "");
    let links = r#"<a:p><a:r><a:rPr><a:hlinkClick r:id="web"/></a:rPr><a:t>调查网站</a:t></a:r></a:p><a:p><a:r><a:rPr><a:hlinkClick r:id="jump" action="ppaction://hlinksldjump"/></a:rPr><a:t>返回实验记录</a:t></a:r></a:p>"#;
    d.pkg.relationship(
        "ppt/slides/slide10.xml",
        "web",
        &format!("{R}/hyperlink"),
        "https://example.org/tides",
        true,
    );
    d.pkg
        .rel("ppt/slides/slide10.xml", "jump", "slide", "slide8.xml");
    d.slide(
        5,
        &(title("第二部分：资料与结论") + &text_box(3, "参考链接", [100, 180, 1000, 300], links)),
        "",
        OVR,
        "",
    );
    let mut paras = para("后续观测", 0)
        + &para("重复采样以辨别季节波动。", 1)
        + &para(&"延长观测窗口，记录潮汐及温度变化。".repeat(8), 2);
    paras.push_str(r#"<a:p><a:pPr lvl="1"><a:buAutoNum type="arabicPeriod"/></a:pPr><a:r><a:t>记录时间</a:t></a:r></a:p>"#);
    d.slide(
        4,
        &(title("下阶段计划")
            + &placeholder(3, "内容", r#"idx="1""#, None, &paras)
            + &placeholder(4, "内容二", r#"idx="2""#, None, "<a:p/>")),
        "",
        OVR,
        "",
    );
    let fields = placeholder(
        3,
        "页码",
        r#"type="sldNum" idx="12""#,
        None,
        r#"<a:p><a:fld id="{70707070-7070-4070-8070-707070707070}" type="slidenum"><a:t>12</a:t></a:fld></a:p>"#,
    ) + &placeholder(
        4,
        "日期",
        r#"type="dt" idx="10""#,
        None,
        r#"<a:p><a:fld id="{80808080-8080-4080-8080-808080808080}" type="datetime1"><a:t>2026/01/02</a:t></a:fld></a:p>"#,
    ) + &placeholder(
        5,
        "页脚",
        r#"type="ftr" idx="11""#,
        None,
        &para("海岸调查组", 0),
    );
    d.slide(
        6,
        &(text_box(2, "结语", [100, 180, 1000, 200], &para("感谢聆听", 0)) + &fields),
        "",
        OVR,
        "",
    );
    notes(&mut d.pkg);
    d.pkg.xml("ppt/authors.xml","application/vnd.ms-powerpoint.authors+xml",format!(r#"<p188:authorLst xmlns:p188="{MODERN}"><p188:author id="{AUTHOR1}" name="林小柚" initials="林" userId="林小柚" providerId="None"/><p188:author id="{AUTHOR2}" name="陈知远" initials="陈" userId="陈知远" providerId="None"/></p188:authorLst>"#));
    d.pkg.rel(
        "ppt/presentation.xml",
        "authors",
        &format!("{MR}/authors"),
        "authors.xml",
    );
    let mut sections = String::new();
    for (i, (name, range)) in [("调查", 256..265), ("结论", 265..268)]
        .into_iter()
        .enumerate()
    {
        let ids: String = range
            .map(|id| format!(r#"<p14:sldId id="{id}"/>"#))
            .collect();
        sections.push_str(&format!(r#"<p14:section name="{name}" id="{{ABCDEF00-0000-4000-8000-00000000000{i}}}"><p14:sldIdLst>{ids}</p14:sldIdLst></p14:section>"#));
    }
    let ext = format!(
        r#"<p:extLst><p:ext uri="{{521415D9-36F7-43E2-AB2F-B90AF26B5E84}}"><p14:sectionLst xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main">{sections}</p14:sectionLst></p:ext></p:extLst>"#
    );
    d.finish(false,false,true,r#"<p:custShowLst><p:custShow name="简要汇报" id="0"><p:sldLst><p:sld r:id="s1"/><p:sld r:id="s3"/><p:sld r:id="s8"/><p:sld r:id="s12"/></p:sldLst></p:custShow></p:custShowLst>"#,&ext)
}
