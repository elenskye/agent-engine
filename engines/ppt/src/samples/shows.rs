use super::{base::*, objects::*};

/// 给一个元素写上 `a16:creationId`。
fn tagged(xml: &str, page: usize, n: usize) -> String {
    let at = xml.find("<p:cNvPr").expect("有编号");
    let end = at + xml[at..].find("/>").expect("没有孩子");
    format!(
        r#"{}><a:extLst><a:ext uri="{{FF2B5EF4-FFF2-40B4-BE49-F238E27FC236}}"><a16:creationId xmlns:a16="http://schemas.microsoft.com/office/drawing/2014/main" id="{{5A5A5A5A-0000-4000-8000-0000000{page:02}{n:03}}}"/></a:ext></a:extLst></p:cNvPr>{}"#,
        &xml[..end],
        &xml[end + 2..]
    )
}

fn link(text: &str, rid: &str, action: &str) -> String {
    format!(
        r#"<a:p><a:r><a:rPr><a:hlinkClick r:id="{rid}" action="ppaction://{action}"/></a:rPr><a:t>{text}</a:t></a:r></a:p>"#
    )
}

/// 八页：两个节、一个自定义放映、页间跳转、两页共用一张图、一页带图表和工作簿，元素和页都有身份号。
pub fn shows() -> Vec<u8> {
    let mut d = Deck::new(1, 1280);
    let content = |id, name: &str, idx: u32, text: &str| {
        placeholder(id, name, &format!(r#"idx="{idx}""#), None, &para(text, 0))
    };
    let slide = |d: &mut Deck, layout, shapes: Vec<String>| {
        let page = d.slides + 1;
        let shapes = shapes.iter().enumerate();
        let shapes: String = shapes.map(|(i, x)| tagged(x, page, i + 1)).collect();
        let ext = format!(
            r#"<p:extLst><p:ext uri="{{BB962C8B-B14F-4D97-AF65-F5344CB8AC3E}}"><p14:creationId xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main" val="{}"/></p:ext></p:extLst>"#,
            9_000 + page
        );
        d.slide(layout, &shapes, "", OVR, &ext)
    };
    d.pkg.binary("ppt/media/tidal.png", "image/png", tide());

    let cover = placeholder(
        2,
        "封面标题",
        r#"type="ctrTitle""#,
        None,
        &para("滨海湿地", 0),
    );
    let sub = placeholder(
        3,
        "副标题",
        r#"type="subTitle" idx="1""#,
        None,
        &para("林小柚", 0),
    );
    slide(&mut d, 1, vec![cover, sub]);

    let jumps = link("看剖面", "profile", "hlinksldjump") + &link("看结论", "end", "hlinksldjump");
    let toc = slide(
        &mut d,
        5,
        vec![
            title("目录"),
            text_box(3, "跳转", [100, 180, 1000, 300], &jumps),
        ],
    );
    d.pkg.rel(&toc, "profile", "slide", "slide3.xml");
    d.pkg.rel(&toc, "end", "slide", "slide6.xml");

    let shape = [130, 155, 1000, 440];
    let one = slide(&mut d, 5, vec![title("剖面"), picture(3, "image", shape)]);
    d.pkg.rel(&one, "image", "image", "../media/tidal.png");

    let graph = chart(&mut d.pkg, "ppt/slides/slide4.xml", 1, false);
    slide(&mut d, 5, vec![title("潮位与盐度"), graph]);

    let columns = vec![
        title("两种底质"),
        content(3, "内容", 1, "砂质"),
        content(4, "内容二", 2, "泥质"),
    ];
    slide(&mut d, 4, columns);

    let back = text_box(
        4,
        "返回",
        [100, 600, 300, 60],
        &link("回目录", "toc", "hlinksldjump"),
    );
    let two = slide(
        &mut d,
        5,
        vec![title("再看剖面"), picture(3, "image", shape), back],
    );
    d.pkg.rel(&two, "image", "image", "../media/tidal.png");
    d.pkg.rel(&two, "toc", "slide", "slide2.xml");

    let number = r#"<a:p><a:fld id="{70707070-7070-4070-8070-707070707070}" type="slidenum"><a:t>7</a:t></a:fld></a:p>"#;
    let last = vec![
        title("下一步"),
        content(3, "内容", 1, "补采冬季样品"),
        placeholder(4, "页码", r#"type="sldNum" idx="12""#, None, number),
        placeholder(
            5,
            "页脚",
            r#"type="ftr" idx="11""#,
            None,
            &para("海岸调查组", 0),
        ),
        text_box(
            6,
            "重看",
            [900, 600, 300, 60],
            &link("重看这一页", "self", "hlinksldjump"),
        ),
    ];
    let own = slide(&mut d, 3, last);
    d.pkg.rel(&own, "self", "slide", "slide7.xml");

    let thanks = text_box(2, "结语", [100, 180, 1000, 200], &para("谢谢", 0));
    slide(&mut d, 6, vec![thanks]);

    let mut sections = String::new();
    for (i, (name, range)) in [("调查", 256..261), ("结论", 261..264)]
        .into_iter()
        .enumerate()
    {
        let ids: String = range
            .map(|id| format!(r#"<p14:sldId id="{id}"/>"#))
            .collect();
        sections.push_str(&format!(
            r#"<p14:section name="{name}" id="{{ABCDEF00-0000-4000-8000-00000000000{i}}}"><p14:sldIdLst>{ids}</p14:sldIdLst></p14:section>"#
        ));
    }
    let ext = format!(
        r#"<p:extLst><p:ext uri="{{521415D9-36F7-43E2-AB2F-B90AF26B5E84}}"><p14:sectionLst xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main">{sections}</p14:sectionLst></p:ext></p:extLst>"#
    );
    let shows = r#"<p:custShowLst><p:custShow name="短版" id="0"><p:sldLst><p:sld r:id="s4"/><p:sld r:id="s7"/></p:sldLst></p:custShow></p:custShowLst>"#;
    d.finish(false, false, false, shows, &ext)
}
