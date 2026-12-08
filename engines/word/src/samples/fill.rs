//! 1.2.0 第 12 期 `word_fill` 的样本（写出时带 `v12-` 前缀），全部虚构：
//!
//! - `fill-resume`：带 `{{…}}` 占位的简历模板。拆在几个 run 里（夹着拼写标记、书签）的占位、跨段的区块套区块
//!   （工作经历 → 要点）、表格行区块（技能，一行里两格）、跨几行的区块（语言，开头结尾各占一行）、行内的反向区块和
//!   可有可无的一行、文本框里的（带兼容副本）、页眉页脚、脚注里的占位。
//! - `fill-contract`：带内容控件的合同：纯文本（占位文字状态）、日期、下拉、组合框、复选框、块级富文本、表格里的
//!   重复区（每项一行，行里两个纯文本控件），另有一个 `{{note}}` 占位。
//! - `fill-sample`：「照第 N 段」用的简历样板（照 Pomelo 内置模板的写法：制表符分两列、粗体标题、项目符号行），
//!   第 10 段带分节符。

use super::{DECL, styles_xml};
use crate::package::Package;

const NS: &str = concat!(
    r#"xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" "#,
    r#"xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" "#,
    r#"xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" "#,
    r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" "#,
    r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" "#,
    r#"xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml" "#,
    r#"xmlns:w15="http://schemas.microsoft.com/office/word/2012/wordml" "#,
    r#"xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" "#,
    r#"xmlns:v="urn:schemas-microsoft-com:vml" "#,
    r#"xmlns:o="urn:schemas-microsoft-com:office:office" "#,
    r#"mc:Ignorable="w14 w15""#
);
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const RELS_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const CT_MAIN: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";

fn esc(s: &str) -> String {
    crate::xml::escape_text(s)
}

fn r(text: &str) -> String {
    format!(
        r#"<w:r><w:t xml:space="preserve">{}</w:t></w:r>"#,
        esc(text)
    )
}

fn rb(text: &str) -> String {
    format!(
        r#"<w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r>"#,
        esc(text)
    )
}

fn p(ppr: &str, body: &str) -> String {
    if ppr.is_empty() {
        format!("<w:p>{body}</w:p>")
    } else {
        format!("<w:p><w:pPr>{ppr}</w:pPr>{body}</w:p>")
    }
}

fn styled(style: &str, body: &str) -> String {
    p(&format!(r#"<w:pStyle w:val="{style}"/>"#), body)
}

fn cell(body: &str) -> String {
    format!(r#"<w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>{body}</w:tc>"#)
}

fn table(rows: &[String]) -> String {
    format!(
        r#"<w:tbl><w:tblPr><w:tblStyle w:val="af"/><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/><w:gridCol w:w="4000"/></w:tblGrid>{}</w:tbl>"#,
        rows.concat()
    )
}

fn row(cells: &[&str]) -> String {
    format!(
        "<w:tr>{}</w:tr>",
        cells.iter().map(|c| cell(&p("", c))).collect::<String>()
    )
}

/// 文本框（wps 和兼容的 VML 各一份，里面同一段）
fn text_box(inner: &str) -> String {
    let content = format!("<w:txbxContent>{inner}</w:txbxContent>");
    format!(
        r##"<w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><wp:anchor distT="0" distB="0" distL="114300" distR="114300" simplePos="0" relativeHeight="251660288" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>3600000</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="1800000" cy="360000"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:wrapSquare wrapText="bothSides"/><wp:docPr id="20" name="文本框 20"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1800000" cy="360000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx>{content}</wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></mc:Choice><mc:Fallback><w:pict><v:shape id="文本框 20" o:spid="_x0000_s1026" type="#_x0000_t202" style="position:absolute;width:141.75pt;height:28.35pt"><v:textbox>{content}</v:textbox></v:shape></w:pict></mc:Fallback></mc:AlternateContent></w:r>"##
    )
}

const SECT: &str = r#"<w:sectPr><w:headerReference w:type="default" r:id="rIdH"/><w:footerReference w:type="default" r:id="rIdF"/><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#;

/// 多加的样式：占位符文本（字符样式）、列表段落
fn styles() -> String {
    let base = styles_xml();
    let extra = r#"<w:style w:type="character" w:styleId="PlaceholderText"><w:name w:val="Placeholder Text"/><w:basedOn w:val="a0"/><w:uiPriority w:val="99"/><w:semiHidden/><w:rPr><w:color w:val="808080"/></w:rPr></w:style>"#;
    base.replace("</w:styles>", &format!("{extra}</w:styles>"))
}

/// 一份包：正文、样式，`extra` 是另加的部件（名字、内容类型、关系类型、XML）
fn package(body: &str, extra: &[(&str, &str, &str, String)]) -> Package {
    let mut pkg = Package::new();
    let mut ct = format!(
        r#"{DECL}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="{CT_MAIN}.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="{CT_MAIN}.styles+xml"/>"#
    );
    let mut rels =
        format!(r#"<Relationship Id="rIdStyles" Type="{REL}/styles" Target="styles.xml"/>"#);
    for (name, ctype, rtype, xml) in extra {
        ct.push_str(&format!(
            r#"<Override PartName="/word/{name}" ContentType="{CT_MAIN}.{ctype}+xml"/>"#
        ));
        let id = match *rtype {
            "header" => "rIdH",
            "footer" => "rIdF",
            "footnotes" => "rIdFn",
            _ => "rIdX",
        };
        rels.push_str(&format!(
            r#"<Relationship Id="{id}" Type="{REL}/{rtype}" Target="{name}"/>"#
        ));
        pkg.set(&format!("word/{name}"), xml.clone().into_bytes());
    }
    ct.push_str("</Types>");
    pkg.set("[Content_Types].xml", ct.into_bytes());
    pkg.set(
        "_rels/.rels",
        format!(
            r#"{DECL}<Relationships xmlns="{RELS_NS}"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="word/document.xml"/></Relationships>"#
        )
        .into_bytes(),
    );
    pkg.set(
        "word/_rels/document.xml.rels",
        format!(r#"{DECL}<Relationships xmlns="{RELS_NS}">{rels}</Relationships>"#).into_bytes(),
    );
    pkg.set("word/styles.xml", styles().into_bytes());
    pkg.set(
        "word/document.xml",
        format!(r#"{DECL}<w:document {NS}><w:body>{body}</w:body></w:document>"#).into_bytes(),
    );
    pkg
}

/// 带占位的简历模板（`v12-fill-resume.docx`）
///
/// 段落编号：1 姓名（`{{name}}` 拆在三个 run 里，夹着拼写标记和书签）；2 电话、邮箱；3 `{{#jobs}}`；4 公司（粗）\t 时间；
/// 5 `{{#points}}`；6 「• {{.}}」；7 `{{/points}}`；8 `{{/jobs}}`；9 技能表头两格；10 技能行（`{{#skills}}{{name}}` |
/// `{{level}}{{/skills}}`）；11–16 语言表（开头一行、内容一行、结尾一行，各两格）；17 获奖（反向区块 + 区块）；
/// 18 可有可无的微信一行；19 带文本框和脚注的段；20 文本框里的段；21 兼容副本里的同一段；22 结尾。
/// 页眉「{{name}} · 简历」，页脚「电话 {{phone}}」，脚注「毕业于 {{school}}」。
pub fn build_fill_resume() -> Package {
    let big = r#"<w:rPr><w:b/><w:sz w:val="36"/></w:rPr>"#;
    let mut body = String::new();
    body.push_str(&p(
        r#"<w:jc w:val="center"/>"#,
        &format!(
            r#"<w:r>{big}<w:t>{{{{</w:t></w:r><w:proofErr w:type="spellStart"/><w:r>{big}<w:t>na</w:t></w:r><w:bookmarkStart w:id="1" w:name="姓名"/><w:r><w:rPr><w:b/></w:rPr><w:t>me}}}}</w:t></w:r><w:bookmarkEnd w:id="1"/><w:proofErr w:type="spellEnd"/>"#
        ),
    ));
    body.push_str(&p(
        "",
        &format!("{}{}", r("电话：{{phone}}　邮箱：{{"), r("email}}")),
    ));
    body.push_str(&p("", &r("{{#jobs}}")));
    body.push_str(&p(
        r#"<w:tabs><w:tab w:val="right" w:pos="8306"/></w:tabs>"#,
        &format!(
            "{}<w:r><w:tab/></w:r>{}",
            rb("{{company}}"),
            r("{{period}}")
        ),
    ));
    body.push_str(&p("", &r("{{#points}}")));
    body.push_str(&p(r#"<w:ind w:left="420"/>"#, &r("• {{.}}")));
    body.push_str(&p("", &r("{{/points}}")));
    body.push_str(&p("", &r("{{/jobs}}")));
    body.push_str(&table(&[
        row(&[&rb("技能"), &rb("熟练度")]),
        row(&[&r("{{#skills}}{{name}}"), &r("{{level}}{{/skills}}")]),
    ]));
    body.push_str(&p("", &r("语言：")));
    body.push_str(&table(&[
        row(&[&r("{{#langs}}"), &r("")]),
        row(&[&r("{{lang}}"), &r("{{score}}")]),
        row(&[&r(""), &r("{{/langs}}")]),
    ]));
    body.push_str(&p(
        "",
        &r("获奖：{{^awards}}暂无{{/awards}}{{#awards}}{{.}}；{{/awards}}"),
    ));
    body.push_str(&p("", &r("{{#wechat}}微信：{{wechat}}{{/wechat}}")));
    body.push_str(&p(
        "",
        &format!(
            r#"{}{}<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:id="1"/></w:r>"#,
            r("教育：{{school}}"),
            text_box(&p("", &r("{{name}}")))
        ),
    ));
    body.push_str(&p("", &r("结尾不动的一段。")));
    body.push_str(SECT);
    let hdr = format!(
        r#"{DECL}<w:hdr {NS}>{}</w:hdr>"#,
        p("", &format!("{}{}", r("{{na"), r("me}} · 简历")))
    );
    let ftr = format!(
        r#"{DECL}<w:ftr {NS}>{}</w:ftr>"#,
        p("", &r("电话 {{phone}}"))
    );
    let notes = format!(
        r#"{DECL}<w:footnotes {NS}><w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote><w:footnote w:id="1">{}</w:footnote></w:footnotes>"#,
        p(
            "",
            &format!(
                r#"<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteRef/></w:r>{}"#,
                r(" 毕业于 {{school}}。")
            )
        )
    );
    package(
        &body,
        &[
            ("header1.xml", "header", "header", hdr),
            ("footer1.xml", "footer", "footer", ftr),
            ("footnotes.xml", "footnotes", "footnotes", notes),
        ],
    )
}

fn sdt(pr: &str, content: &str) -> String {
    format!("<w:sdt><w:sdtPr>{pr}</w:sdtPr><w:sdtContent>{content}</w:sdtContent></w:sdt>")
}

fn ph(text: &str) -> String {
    format!(
        r#"<w:r><w:rPr><w:rStyle w:val="PlaceholderText"/></w:rPr><w:t>{}</w:t></w:r>"#,
        esc(text)
    )
}

/// 带内容控件的合同（`v12-fill-contract.docx`）
///
/// 段落编号：1 标题；2 甲方（纯文本，tag `party_a`，占位文字状态）；3 签订日期（日期，tag `signed`）；4 付款方式
/// （下拉，tag `pay`）；5 城市（组合框，只有标题「城市」）；6 加急（复选框，tag `urgent`）；7 条款（块级富文本，
/// tag `terms`）；8–9 表头两格；10–11 重复区（tag `items`）的一项：品名（`item`）、数量（`qty`）；12 备注 `{{note}}`；
/// 13 结尾。
pub fn build_fill_contract() -> Package {
    let mut body = String::new();
    body.push_str(&p(r#"<w:jc w:val="center"/>"#, &rb("示例采购合同")));
    body.push_str(&p(
        "",
        &format!(
            "{}{}",
            r("甲方："),
            sdt(
                r#"<w:rPr><w:b/></w:rPr><w:alias w:val="甲方"/><w:tag w:val="party_a"/><w:id w:val="101"/><w:showingPlcHdr/><w:text/>"#,
                &ph("单击输入甲方")
            )
        ),
    ));
    body.push_str(&p(
        "",
        &format!(
            "{}{}",
            r("签订日期："),
            sdt(
                r#"<w:tag w:val="signed"/><w:id w:val="102"/><w:showingPlcHdr/><w:date><w:dateFormat w:val="yyyy年M月d日"/><w:lid w:val="zh-CN"/><w:storeMappedDataAs w:val="dateTime"/><w:calendar w:val="gregorian"/></w:date>"#,
                &ph("选择日期")
            )
        ),
    ));
    body.push_str(&p(
        "",
        &format!(
            "{}{}",
            r("付款方式："),
            sdt(
                r#"<w:tag w:val="pay"/><w:id w:val="103"/><w:dropDownList><w:listItem w:displayText="银行转账" w:value="bank"/><w:listItem w:displayText="现金" w:value="cash"/><w:listItem w:displayText="支票" w:value="check"/></w:dropDownList>"#,
                &r("银行转账")
            )
        ),
    ));
    body.push_str(&p(
        "",
        &format!(
            "{}{}",
            r("城市："),
            sdt(
                r#"<w:alias w:val="城市"/><w:id w:val="104"/><w:showingPlcHdr/><w:comboBox><w:listItem w:displayText="北京" w:value="北京"/><w:listItem w:displayText="上海" w:value="上海"/></w:comboBox>"#,
                &ph("选一个城市")
            )
        ),
    ));
    body.push_str(&p(
        "",
        &format!(
            "{}{}",
            sdt(
                r#"<w:tag w:val="urgent"/><w:id w:val="105"/><w14:checkbox><w14:checked w14:val="0"/><w14:checkedState w14:val="2612" w14:font="MS Gothic"/><w14:uncheckedState w14:val="2610" w14:font="MS Gothic"/></w14:checkbox>"#,
                r#"<w:r><w:rPr><w:rFonts w:ascii="MS Gothic" w:eastAsia="MS Gothic" w:hAnsi="MS Gothic" w:hint="eastAsia"/></w:rPr><w:t>☐</w:t></w:r>"#
            ),
            r(" 加急")
        ),
    ));
    body.push_str(&sdt(
        r#"<w:tag w:val="terms"/><w:id w:val="106"/><w:showingPlcHdr/>"#,
        &p(r#"<w:ind w:firstLine="420"/>"#, &ph("在这里写条款")),
    ));
    let item = sdt(
        r#"<w:id w:val="108"/><w15:repeatingSectionItem/>"#,
        &format!(
            "<w:tr>{}{}</w:tr>",
            cell(&p(
                "",
                &sdt(
                    r#"<w:tag w:val="item"/><w:id w:val="109"/><w:showingPlcHdr/><w:text/>"#,
                    &ph("品名")
                )
            )),
            cell(&p(
                "",
                &sdt(
                    r#"<w:tag w:val="qty"/><w:id w:val="110"/><w:showingPlcHdr/><w:text/>"#,
                    &ph("数量")
                )
            ))
        ),
    );
    body.push_str(&format!(
        r#"<w:tbl><w:tblPr><w:tblStyle w:val="af"/><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/><w:gridCol w:w="4000"/></w:tblGrid>{}{}</w:tbl>"#,
        row(&[&rb("品名"), &rb("数量")]),
        sdt(
            r#"<w:tag w:val="items"/><w:id w:val="107"/><w15:repeatingSection/>"#,
            &item
        )
    ));
    body.push_str(&p("", &r("备注：{{note}}")));
    body.push_str(&p("", &r("合同结尾。")));
    body.push_str(r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#);
    package(&body, &[])
}

/// 「照第 N 段」用的简历样板（`v12-fill-sample.docx`）
///
/// 段落编号：1 姓名（标题样式、粗）；2 「电话 …\t邮箱 …」（两列）；3 空段；4 「工作经历」（标题 1）；
/// 5 「**柚子科技**\t2023.07 – 至今」（第一列粗、第二列不粗，右对齐制表位）；6 「• 负责……」（项目符号在自己的 run 里）；
/// 7 「教育经历」（标题 1）；8 「**示例大学** 计算机科学\t2019 – 2023」（第一列粗细混着）；9 「• 课程：……」；
/// 10 「第一节最后一段」（带分节符）；11 「第二节」。
pub fn build_fill_sample() -> Package {
    use super::sid::*;
    let tabs = r#"<w:tabs><w:tab w:val="right" w:pos="8306"/></w:tabs>"#;
    let bullet =
        r#"<w:r><w:rPr><w:color w:val="C00000"/></w:rPr><w:t xml:space="preserve">• </w:t></w:r>"#;
    let mut body = String::new();
    body.push_str(&p(
        &format!(r#"<w:pStyle w:val="{TITLE}"/><w:jc w:val="center"/>"#),
        &rb("林小柚"),
    ));
    body.push_str(&p(
        tabs,
        &format!(
            "{}<w:r><w:tab/></w:r>{}",
            r("电话 138-0000-0000"),
            r("邮箱 xiaoyou@example.com")
        ),
    ));
    body.push_str(&p("", ""));
    body.push_str(&styled(H1, &r("工作经历")));
    body.push_str(&p(
        tabs,
        &format!(
            "{}<w:r><w:tab/></w:r>{}",
            rb("柚子科技"),
            r(r#"2023.07 – 至今"#)
        ),
    ));
    body.push_str(&p(
        r#"<w:ind w:left="420" w:hanging="210"/>"#,
        &format!("{bullet}{}", r("负责引擎开发，做了很多事")),
    ));
    body.push_str(&styled(H1, &r("教育经历")));
    body.push_str(&p(
        tabs,
        &format!(
            "{}{}<w:r><w:tab/></w:r>{}",
            rb("示例大学"),
            r(" 计算机科学"),
            r("2019 – 2023")
        ),
    ));
    body.push_str(&p(
        r#"<w:ind w:left="420" w:hanging="210"/>"#,
        &format!("{bullet}{}", r("课程：数据结构")),
    ));
    body.push_str(&p(
        r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1000" w:right="1000" w:bottom="1000" w:left="1000" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#,
        &r("第一节最后一段"),
    ));
    body.push_str(&p("", &r("第二节")));
    body.push_str(r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#);
    package(&body, &[])
}

/// 1.2.0 第 12 期 `word_fill` 的样本（写出时带 `v12-` 前缀）
pub fn v12_fill() -> Vec<(&'static str, Package)> {
    vec![
        ("fill-resume", build_fill_resume()),
        ("fill-contract", build_fill_contract()),
        ("fill-sample", build_fill_sample()),
    ]
}
