//! 排版不裁图：含嵌入式图片的段不能是固定行距（`docs/decisions.md`「排版」）；改了页边距、页眉页脚里又有按固定位置
//! 放的图形时提醒；`word_style` 设固定行距照做，但说出哪几段的图会被裁。只用合成文档。

#![cfg(feature = "samples")]

use engine_word::package::Package;
use engine_word::plan::Plan;
use engine_word::samples::{compare_doc, compare_para as para, compare_run as r, sid};
use engine_word::spec::Spec;
use engine_word::style::{self, StyleSet};
use engine_word::{Document, format, report, verify};

const DOC: &str = "word/document.xml";
const ITEM: &str = "图片：所在段的行距不裁图";

/// 正文、标题、题注、表格文字、页眉都是固定 20 磅
fn spec(extra: &str) -> Spec {
    Spec::from_json(&format!(
        r#"{{ "name": "固定行距", "body": {{ "line_spacing_exact_pt": 20 }},
  "headings": [{{ "level": 1, "line_spacing_exact_pt": 20 }}],
  "caption": {{ "line_spacing_exact_pt": 20 }},
  "table_text": {{ "line_spacing_exact_pt": 20 }},
  "header_footer": {{ "line_spacing_exact_pt": 20 }}{extra} }}"#
    ))
    .unwrap()
}

/// 只有外框的画：`kind` 是 `inline`（嵌入式）或 `anchor`（浮动）
fn drawing(kind: &str, inside: &str) -> String {
    let pos = if kind == "anchor" {
        r#"<wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>-70485</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>647700</wp:posOffset></wp:positionV>"#
    } else {
        ""
    };
    format!(
        r#"<w:drawing><wp:{kind}>{pos}<wp:extent cx="2286000" cy="1285875"/><wp:docPr id="1" name="图"/><a:graphic><a:graphicData uri="x">{inside}</a:graphicData></a:graphic></wp:{kind}></w:drawing>"#
    )
}

fn run(x: &str) -> String {
    format!("<w:r>{x}</w:r>")
}

fn vml(style: &str) -> String {
    format!(
        r##"<v:shapetype id="_x0000_t75"/><v:shape type="#_x0000_t75" style="width:90pt;height:60pt{style}"/>"##
    )
}

fn style(id: &str) -> String {
    format!(r#"<w:pStyle w:val="{id}"/>"#)
}

fn with_header(mut pkg: Package, inside: &str) -> Package {
    let doc = pkg.get_str(DOC).unwrap();
    let ns = &doc[doc.find("<w:document").unwrap() + 11..];
    let ns = &ns[..ns.find('>').unwrap()];
    pkg.set(
        "word/header1.xml",
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:hdr{ns}>{inside}</w:hdr>"#
        )
        .into_bytes(),
    );
    let ct = pkg.get_str("[Content_Types].xml").unwrap().replace(
        "</Types>",
        r#"<Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/></Types>"#,
    );
    pkg.set("[Content_Types].xml", ct.into_bytes());
    let rels = pkg.get_str("word/_rels/document.xml.rels").unwrap().replace(
        "</Relationships>",
        r#"<Relationship Id="rIdH" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/></Relationships>"#,
    );
    pkg.set("word/_rels/document.xml.rels", rels.into_bytes());
    let doc = doc.replace(
        "<w:sectPr>",
        r#"<w:sectPr><w:headerReference w:type="default" r:id="rIdH"/>"#,
    );
    pkg.set(DOC, doc.into_bytes());
    pkg
}

/// 正文是 `body` 的文档，补上 VML、文本框的命名空间
fn doc_of(body: &str) -> Package {
    let mut pkg = compare_doc(body, &[]);
    let x = pkg.get_str(DOC).unwrap().replacen(
        "<w:document ",
        r#"<w:document xmlns:v="urn:schemas-microsoft-com:vml" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" "#,
        1,
    );
    pkg.set(DOC, x.into_bytes());
    pkg
}

fn read(pkg: Package) -> Package {
    Package::read(&pkg.write().unwrap()).unwrap()
}

fn apply(before: &Package, spec: &Spec, plan: &Plan) -> (Package, format::Report) {
    let mut pkg = before.clone();
    let rep = format::apply_with_plan(&mut pkg, spec, plan).unwrap();
    let after = read(pkg);
    let (problems, checks) = verify::verify_all(before, &after, spec, plan).unwrap();
    assert!(problems.is_empty(), "{problems:#?}");
    let bad: Vec<_> = checks.iter().filter(|c| !c.ok).collect();
    assert!(bad.is_empty(), "{bad:#?}");
    (after, rep)
}

/// 正文里第 n 段（从 1 起）自己的段落属性
fn ppr(xml: &str, n: usize) -> String {
    let tree = roxmltree::Document::parse(xml).unwrap();
    let p = tree
        .descendants()
        .filter(|d| d.tag_name().name() == "p")
        .nth(n - 1)
        .unwrap();
    p.children()
        .find(|c| c.tag_name().name() == "pPr")
        .map(|x| xml[x.range()].to_string())
        .unwrap_or_default()
}

const LOOSE: &str = r#"w:line="400" w:lineRule="atLeast""#;

#[test]
fn pictures_are_not_cut_by_exact_spacing() {
    let pic = run(&drawing("inline", ""));
    let float = run(&drawing("anchor", ""));
    let boxed = drawing(
        "anchor",
        &format!(
            "<wps:wsp><wps:txbx><w:txbxContent>{}</w:txbxContent></wps:txbx></wps:wsp>",
            para(&style(sid::LIST_PARA), &pic)
        ),
    );
    let mixed = format!(
        r#"<mc:AlternateContent><mc:Choice Requires="wps">{}</mc:Choice><mc:Fallback><w:pict>{}</w:pict></mc:Fallback></mc:AlternateContent>"#,
        drawing("anchor", ""),
        vml("")
    );
    let body = [
        para("", &r("没有图的一段。")),
        para(&style(sid::LIST_PARA), &pic),
        para(&style(sid::H1), &format!("{}{pic}", r("标题里夹图"))),
        para(&style(sid::CAPTION), &format!("{}{pic}", r("图 1 "))),
        // 公式预览、VML 图：行内的
        para("", &format!("{}{}", r("设"), run(&format!("<w:object>{}</w:object>", vml(""))))),
        para(&style(sid::LIST_PARA), &run(&format!("<w:pict>{}</w:pict>", vml("")))),
        // 浮动的不受行距影响
        para(&style(sid::LIST_PARA), &format!("{}{float}", r("浮动图锚在这段"))),
        para(&style(sid::LIST_PARA), &run(&format!("<w:pict>{}</w:pict>", vml(";position:absolute")))),
        para(&style(sid::LIST_PARA), &run(&mixed)),
        // 文本框里的段（第 11 段）有图，外面的段没有
        para(&style(sid::LIST_PARA), &run(&boxed)),
        format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>{}{}</w:tc></w:tr></w:tbl>"#,
            para("", &pic),
            para("", &r("格子里的字"))
        ),
        para("", &r("结尾。")),
    ]
    .concat();
    let logo = para(&style(sid::HEADER), &pic);
    let before = read(with_header(doc_of(&body), &logo));
    for extra in [r#", "figure": { "line_spacing": 1.0 }"#, ""] {
        let spec = spec(extra);
        let (after, rep) = apply(&before, &spec, &Plan::default());
        let doc = after.get_str(DOC).unwrap();
        for n in [2, 3, 4, 5, 6, 11, 12] {
            assert!(ppr(&doc, n).contains(LOOSE), "第 {n} 段：{}", ppr(&doc, n));
        }
        for n in [1, 7, 8, 9, 10, 13, 14] {
            assert!(
                !ppr(&doc, n).contains("w:spacing"),
                "第 {n} 段：{}",
                ppr(&doc, n)
            );
        }
        let head = after.get_str("word/header1.xml").unwrap();
        assert!(ppr(&head, 1).contains(LOOSE), "{head}");
        assert_eq!(rep.picture_lines_relaxed, 8);
        let md = report::markdown(Some(&rep), &[], &[]);
        assert!(md.contains("固定行距会裁掉图片"), "{md}");
        // 再排一遍不变
        let (again, _) = apply(&after, &spec, &Plan::default());
        assert_eq!(again.get_str(DOC).unwrap(), doc);
        // 独立核对查得出：正文一处、页眉一处改回固定行距
        for part in [DOC, "word/header1.xml"] {
            let mut broken = after.clone();
            let x = after.get_str(part).unwrap().replacen("atLeast", "exact", 1);
            broken.set(part, x.into_bytes());
            let checks = verify::check_spec(&broken, &spec).unwrap();
            let c = checks.iter().find(|c| c.item == ITEM).unwrap();
            assert!(!c.ok, "{c:?}");
        }
    }
}

/// 固定行距写在图片样式里、直接写在段上（规范说不清直接格式）的也不行；多倍行距不动
#[test]
fn exact_spacing_from_other_places_is_relaxed_too() {
    let pic = run(&drawing("inline", ""));
    let doc = |ppr: &str| read(doc_of(&para(ppr, &pic)));
    let fig = spec(r#", "figure": { "line_spacing_exact_pt": 18 }"#);
    let (after, _) = apply(&doc(""), &fig, &Plan::default());
    let x = ppr(&after.get_str(DOC).unwrap(), 1);
    assert!(x.contains(r#"w:line="360" w:lineRule="atLeast""#), "{x}");

    let keep = Spec::from_json(
        r#"{ "name": "留直接格式", "body": { "line_spacing": 1.5 }, "direct_formatting": { "strip_fonts": true, "strip_sizes": true, "strip_colors": true, "strip_paragraph_spacing": false } }"#,
    )
    .unwrap();
    let own = r#"<w:spacing w:before="120" w:line="300" w:lineRule="exact"/>"#;
    let (after, _) = apply(&doc(own), &keep, &Plan::default());
    let x = ppr(&after.get_str(DOC).unwrap(), 1);
    assert!(
        x.contains(r#"<w:spacing w:before="120" w:line="300" w:lineRule="atLeast"/>"#),
        "{x}"
    );
    let (after, rep) = apply(&doc(""), &keep, &Plan::default());
    assert!(!ppr(&after.get_str(DOC).unwrap(), 1).contains("w:line="));
    assert_eq!(rep.picture_lines_relaxed, 0);
}

/// 受保护的分节照原样（原来就是固定行距的也不动），核对不算它
#[test]
fn protected_sections_keep_their_spacing() {
    let pic = run(&drawing("inline", ""));
    let own = r#"<w:spacing w:line="300" w:lineRule="exact"/>"#;
    let cover = format!(
        "{}{}",
        para(own, &pic),
        para(
            r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#,
            &r("封面")
        )
    );
    let before = read(doc_of(&format!("{cover}{}", para("", &r("正文")))));
    let mut plan: Plan = serde_json::from_str(r#"{ "protect_sections": [1] }"#).unwrap();
    plan.compile().unwrap();
    let (after, _) = apply(&before, &spec(""), &plan);
    assert!(ppr(&after.get_str(DOC).unwrap(), 1).contains(r#"w:lineRule="exact""#));
}

#[test]
fn moved_margins_warn_about_header_drawings() {
    let float = |x: &str| para(&style(sid::HEADER), &run(x));
    let body = para("", &r("正文"));
    let doc = |head: &str| read(with_header(doc_of(&body), head));
    let margins = |cm: f64| {
        spec(&format!(
            r#", "page": {{ "margins_cm": {{ "top": {cm}, "bottom": {cm}, "left": {cm}, "right": {cm} }} }}"#
        ))
    };
    let notes = |before: &Package, spec: &Spec| {
        let (_, rep) = apply(before, spec, &Plan::default());
        rep.notes
            .iter()
            .filter(|n| n.contains("旧边距"))
            .cloned()
            .collect::<Vec<_>>()
    };
    let line = drawing("anchor", "");
    let got = notes(&doc(&float(&line)), &margins(3.0));
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(got[0].contains("1 处"), "{got:?}");
    let shape = format!(
        "<w:pict>{}</w:pict>",
        vml(";position:absolute;margin-left:-5pt")
    );
    assert_eq!(notes(&doc(&float(&shape)), &margins(3.0)).len(), 1);
    // 边距没变（1440 缇 = 2.54 厘米）、只有嵌入式的图、两个方向都按对齐放的（水印）：不提醒
    assert!(notes(&doc(&float(&line)), &margins(2.54)).is_empty());
    assert!(notes(&doc(&float(&drawing("inline", ""))), &margins(3.0)).is_empty());
    let mark = r#"<w:pict><v:shape style="position:absolute;width:400pt;height:100pt;mso-position-horizontal:center;mso-position-horizontal-relative:margin;mso-position-vertical:center;mso-position-vertical-relative:margin"/></w:pict>"#;
    assert!(notes(&doc(&float(mark)), &margins(3.0)).is_empty());
}

fn restyle(pkg: &Package, name: &str, set: &str) -> style::Styled {
    let mut s: serde_json::Value = serde_json::from_str(set).unwrap();
    s["style"] = name.into();
    let s: StyleSet = serde_json::from_value(s).unwrap();
    let doc = Document::open(&pkg.write().unwrap()).unwrap();
    style::apply(&doc, &[s], None).unwrap()
}

/// `word_style` 设固定行距：照做，说出哪几段的嵌入式图会被裁；浮动的、不比一行高的、别的样式的不提
#[test]
fn a_style_with_exact_spacing_warns_about_clipped_pictures() {
    let small = vml("").replace("height:60pt", "height:15pt");
    let body = [
        para(
            "",
            &format!("{}{}", r("流程见图"), run(&drawing("inline", ""))),
        ),
        para("", &run(&drawing("anchor", ""))),
        para("", &run(&format!("<w:pict>{small}</w:pict>"))),
        para("", &run(&format!("<w:pict>{}</w:pict>", vml("")))),
        // 直接写的行距会清掉，也变成样式的固定值
        para(
            r#"<w:spacing w:line="360" w:lineRule="auto"/>"#,
            &run(&drawing("inline", "")),
        ),
        // 标题 1 自己写了倍数行距以后不跟着正文
        para(&style(sid::H1), &run(&drawing("inline", ""))),
    ]
    .concat();
    let pkg = doc_of(&body);
    let exact = r#"{ "line_spacing_exact_pt": 20 }"#;
    let pkg = Package::read(&restyle(&pkg, "标题 1", r#"{ "line_spacing": 1.5 }"#).bytes).unwrap();
    let out = restyle(&pkg, "正文", exact);
    assert_eq!(out.warnings.len(), 1);
    let w = &out.warnings[0];
    assert!(
        w.contains("第 1 段「流程见图」、第 4 段、第 5 段有图"),
        "{w}"
    );
    assert!(w.contains("atLeast"), "{w}");
    // 没替用户改别的：段上没有写行距
    let after = Package::read(&out.bytes).unwrap();
    assert!(!after.get_str(DOC).unwrap().contains("atLeast"));
    // 倍数行距、别的项不提
    assert!(
        restyle(&pkg, "正文", r#"{ "line_spacing": 1.5 }"#)
            .warnings
            .is_empty()
    );
    assert!(
        restyle(&pkg, "正文", r#"{ "size_pt": 12 }"#)
            .warnings
            .is_empty()
    );
}

/// 继承的样式跟着变成固定行距也提；最多列 5 处
#[test]
fn clipped_pictures_follow_inherited_styles_and_are_capped() {
    let pic = run(&drawing("inline", ""));
    let pkg = doc_of(&para(&style(sid::CAPTION), &pic).repeat(7));
    let out = restyle(&pkg, "正文", r#"{ "line_spacing_exact_pt": 20 }"#);
    let w = out.warnings.first().map(String::as_str).unwrap_or("");
    assert!(w.contains("第 5 段等 7 段有图"), "{w}");
    assert!(!w.contains("第 6 段"), "{w}");
}

/// 默认段落样式的 `w:default` 写成 1、true、on 都认：没写样式的图片段照样改成「最小值」，`word_style` 照样提醒
#[test]
fn every_spelling_of_the_default_style_counts() {
    let body = para("", &run(&drawing("inline", ""))) + &para("", &r("后面的一段。"));
    for on in ["1", "true", "on"] {
        let mut pkg = doc_of(&body);
        let styles = pkg.get_str("word/styles.xml").unwrap();
        let named = styles.replace(r#"w:default="1""#, &format!(r#"w:default="{on}""#));
        assert_eq!(named == styles, on == "1");
        pkg.set("word/styles.xml", named.into_bytes());
        let (after, _) = apply(&pkg, &spec(""), &Plan::default());
        let first = ppr(&after.get_str(DOC).unwrap(), 1);
        assert!(first.contains(LOOSE), "{on}：{first}");
        let out = restyle(&pkg, "正文", r#"{ "line_spacing_exact_pt": 20 }"#);
        assert!(
            out.warnings.iter().any(|w| w.contains("第 1 段")),
            "{on}：{:?}",
            out.warnings
        );
    }
}
