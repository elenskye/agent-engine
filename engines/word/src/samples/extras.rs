//! v0.4 新补几样用的合成论文（引擎自己加的样本，不在 Pith 的对照里）：没有目录（要生成）、
//! 几种写法的编号公式（Word 公式用空格顶到右边、图片公式带制表符和 SEQ 域编号、全角空格、计划排除的一个、
//! 前后有字不算的一个；Phase 7 加：编号在下一段的（段落标记隐藏）、表格排的）、带合计行的数据表格和紧跟的
//! 「注：」、不紧跟表格的「注：」、脚注。全部为虚构内容。

use super::{build, cell, fld, p, r, sid};
use crate::package::Package;

fn omath(text: &str) -> String {
    format!(
        "<m:oMath><m:r><m:t>{}</m:t></m:r></m:oMath>",
        crate::xml::escape_text(text)
    )
}

/// 一个当公式用的小图（和 `build()` 的图片同一个部件）
const PICTURE: &str = r#"<w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="914400" cy="228600"/><wp:docPr id="7" name="公式图片" descr="合成公式图片"/><wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect="1"/></wp:cNvGraphicFramePr><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="7" name="image1.png"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rIdImg1"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="228600"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#;

fn table(rows: &[[&str; 3]]) -> String {
    let grid = r#"<w:tblGrid><w:gridCol w:w="2765"/><w:gridCol w:w="2765"/><w:gridCol w:w="2765"/></w:tblGrid>"#;
    let body: String = rows
        .iter()
        .enumerate()
        .map(|(i, row)| {
            format!(
                "<w:tr>{}</w:tr>",
                row.iter().map(|c| cell(c, "", i == 0)).collect::<String>()
            )
        })
        .collect();
    format!(
        r#"<w:tbl><w:tblPr><w:tblStyle w:val="{}"/><w:tblW w:w="0" w:type="auto"/><w:jc w:val="center"/></w:tblPr>{grid}{body}</w:tbl>"#,
        sid::TABLE_GRID
    )
}

pub fn build_extras() -> Package {
    use sid::*;
    let mut pkg = build();
    let sect = r#"<w:sectPr><w:headerReference w:type="default" r:id="rIdHeader1"/><w:footerReference w:type="default" r:id="rIdFooter1"/><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1701" w:right="1418" w:bottom="1418" w:left="1418" w:header="907" w:footer="850" w:gutter="567"/><w:cols w:space="708"/><w:docGrid w:linePitch="360"/></w:sectPr>"#;
    let center = r#"<w:jc w:val="center"/>"#;
    let footnote = format!(
        "{}<w:r><w:rPr><w:rStyle w:val=\"{FOOTNOTE_REF}\"/></w:rPr><w:footnoteReference w:id=\"1\"/></w:r>",
        r("正文第一段，带一条脚注。")
    );
    let body = [
        p(None, center, &r("某某大学本科毕业论文")),
        p(Some(H1), "", &r("摘  要")),
        p(
            None,
            "",
            &r("本文是用来测试新补排版的合成论文，没有真实内容。"),
        ),
        p(None, "", &r("关键词：合成；排版；测试")),
        p(Some(H1), "", &r("1 引言")),
        p(None, "", &footnote),
        p(Some(H2), "", &r("1.1 模型")),
        p(None, "", &r("模型写成下面几个式子。")),
        // Word 公式，前后用空格顶开、段落居中
        p(
            None,
            center,
            &format!(
                "{}{}{}",
                r("        "),
                omath("y=ax+b"),
                r("                    （1.1）")
            ),
        ),
        // 图片公式，原来就有制表符，编号是 SEQ 域
        p(
            None,
            "",
            &format!(
                "<w:r><w:tab/></w:r>{PICTURE}<w:r><w:tab/></w:r>{}{}{}",
                r("("),
                fld(" SEQ 公式 \\* ARABIC ", "1.2"),
                r(")")
            ),
        ),
        // 全角空格、半角括号，编号后面还有空格
        p(
            None,
            "",
            &format!(
                "{}{}{}",
                r("\u{3000}\u{3000}"),
                omath("E=mc^2"),
                r("\u{3000}(1.3)  ")
            ),
        ),
        // 计划里排除的
        p(None, "", &format!("{}{}", omath("a+b=c"), r("    （1.4）"))),
        // 前后有字：不是编号公式
        p(
            None,
            "",
            &format!("{}{}{}", r("设 "), omath("x>0"), r("，则（1.5）")),
        ),
        p(Some(H2), "", &r("1.2 数据")),
        p(None, center, &r("表 1.1 样本构成")),
        table(&[
            ["类别", "人数", "占比"],
            ["男", "40", "40%"],
            ["女", "60", "60%"],
            ["合计", "100", "100%"],
        ]),
        p(None, "", &r("注：数据为虚构。")),
        p(None, "", &r("下面一个表格没有合计行。")),
        table(&[
            ["变量", "均值", "标准差"],
            ["年龄", "21.3", "1.8"],
            ["成绩", "84.2", "6.5"],
        ]),
        p(None, "", &r("正文，夹在表格和注中间。")),
        p(None, "", &r("注：这一条不紧跟表格。")),
        p(Some(H1), "", &r("2 结论")),
        p(Some(H2), "", &r("2.1 小结")),
        p(None, "", &r("正文第二段。")),
        // 编号在下一段：公式段的段落标记隐藏（样式分隔符），制表位靠左、前面是空格
        p(
            None,
            r#"<w:tabs><w:tab w:val="left" w:pos="3150"/></w:tabs><w:rPr><w:vanish/><w:specVanish/></w:rPr>"#,
            &format!("{}{}<w:r><w:tab/></w:r>", r("    "), omath("z=x^2+y^2")),
        ),
        p(None, "", &r(" （2.1）")),
        // 表格排的：没有边框的一行三格，公式那格首行缩进、编号那格靠左
        format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="pct"/></w:tblPr><w:tblGrid><w:gridCol w:w="2835"/><w:gridCol w:w="2835"/><w:gridCol w:w="2835"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="1666" w:type="pct"/></w:tcPr><w:p/></w:tc><w:tc><w:tcPr><w:tcW w:w="1667" w:type="pct"/></w:tcPr>{}</w:tc><w:tc><w:tcPr><w:tcW w:w="1667" w:type="pct"/></w:tcPr>{}</w:tc></w:tr></w:tbl>"#,
            p(
                None,
                r#"<w:ind w:firstLine="420"/>"#,
                &format!("{}<m:oMathPara>{}</m:oMathPara>", r("  "), omath("S=πr^2"))
            ),
            p(None, r#"<w:jc w:val="left"/>"#, &r("(2.2)"))
        ),
        p(Some(H1), "", &r("致  谢")),
        p(None, "", &r("感谢所有人。")),
        sect.to_string(),
    ]
    .concat();
    let doc = pkg.get_str("word/document.xml").unwrap();
    let (head, _) = doc.split_once("<w:body>").unwrap();
    pkg.set(
        "word/document.xml",
        format!("{head}<w:body>{body}</w:body></w:document>").into_bytes(),
    );
    pkg
}
