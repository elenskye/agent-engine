//! 「读」：Pomelo `read_docx` 的测试样本读出来内容一样（编号按设计稿 §4：表格每格的段落各有编号）；
//! 编号和纯文字和 `outline` 一样；不能改的段标原因；脚注、页眉页脚、批注分开列；分段读。

use engine_word::package::Package;
use engine_word::read::{Container, ListKind, Para, ReadOptions, View};
use engine_word::{Document, Reading};

// ---------- Pomelo 的测试样本（照抄 pomelo src-tauri/src/youzi/word.rs 的 tests） ----------

const CONTENT_TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/></Types>"#;
const RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;

fn docx(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut p = Package::new();
    p.set("[Content_Types].xml", CONTENT_TYPES.as_bytes().to_vec());
    p.set("_rels/.rels", RELS.as_bytes().to_vec());
    for (name, text) in parts {
        p.set(name, text.as_bytes().to_vec());
    }
    p.write().unwrap()
}

/// Pomelo `sample_docx`：段内格式、一个表格、制表符、一个域
fn pomelo_sample() -> Vec<u8> {
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {W}><w:body><w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>求职信</w:t></w:r></w:p><w:p><w:r><w:t xml:space="preserve">我对贵公司的 </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>产品经理</w:t></w:r><w:r><w:t xml:space="preserve"> 岗位很感兴趣。</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>技能</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Rust &amp; SQL</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:t>电话</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t>123</w:t></w:r></w:p><w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>PAGE</w:instrText></w:r><w:r><w:t>1</w:t></w:r></w:p><w:p/><w:sectPr/></w:body></w:document>"#
    );
    docx(&[
        ("word/document.xml", &document),
        ("word/extra.bin", "keep me"),
    ])
}

/// Pomelo `styled_docx`：中文版 Word 的样式 ID（标题 1–2、列表段落）、项目符号和编号列表、书签
fn pomelo_styled() -> Vec<u8> {
    let styles = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles {W}><w:style w:type="paragraph" w:styleId="a"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="1"><w:name w:val="heading 1"/></w:style><w:style w:type="paragraph" w:styleId="2"><w:name w:val="heading 2"/></w:style><w:style w:type="paragraph" w:styleId="a3"><w:name w:val="List Paragraph"/></w:style></w:styles>"#
    );
    let numbering = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:numbering {W}><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/></w:lvl></w:abstractNum><w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/></w:lvl></w:abstractNum><w:num w:numId="5"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="6"><w:abstractNumId w:val="1"/></w:num></w:numbering>"#
    );
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {W}><w:body><w:p><w:pPr><w:pStyle w:val="1"/></w:pPr><w:r><w:t>周报</w:t></w:r></w:p><w:p><w:pPr><w:jc w:val="both"/></w:pPr><w:r><w:rPr><w:color w:val="FF0000"/></w:rPr><w:t>这周做完了知识库。</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="a3"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="5"/></w:numPr></w:pPr><w:r><w:t>测试通过</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="a3"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="6"/></w:numPr></w:pPr><w:r><w:t>第一步</w:t></w:r></w:p><w:p><w:bookmarkStart w:id="0" w:name="x"/><w:r><w:t>有书签的一段</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p><w:p><w:r><w:t>下周计划</w:t></w:r></w:p><w:sectPr/></w:body></w:document>"#
    );
    docx(&[
        ("word/document.xml", &document),
        ("word/styles.xml", &styles),
        ("word/numbering.xml", &numbering),
    ])
}

/// Pomelo `table_cells_change_their_text` 的表格：加粗的格、空格子、两段的格、合并的格
fn pomelo_table() -> Vec<u8> {
    let cell = |inner: &str| format!("<w:tc>{inner}</w:tc>");
    let para = |t: &str| format!("<w:p><w:r><w:t>{t}</w:t></w:r></w:p>");
    let rows = [
        format!(
            "<w:tr>{}{}</w:tr>",
            cell(&para("技能")),
            cell(&para("程度"))
        ),
        format!(
            "<w:tr>{}{}</w:tr>",
            cell(&para("SQL")),
            cell(r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>熟练</w:t></w:r></w:p>"#)
        ),
        format!(
            "<w:tr>{}{}</w:tr>",
            cell(&para("Figma")),
            cell(r#"<w:p><w:pPr><w:rPr><w:i/></w:rPr></w:pPr></w:p>"#)
        ),
        format!(
            "<w:tr>{}{}</w:tr>",
            cell(&format!("{}{}", para("Go"), para("（在学）"))),
            cell(r#"<w:tcPr><w:vMerge/></w:tcPr><w:p/>"#)
        ),
    ];
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {W}><w:body><w:p><w:r><w:t>技能表</w:t></w:r></w:p><w:tbl>{}</w:tbl><w:sectPr/></w:body></w:document>"#,
        rows.concat()
    );
    docx(&[("word/document.xml", &document)])
}

fn read(bytes: &[u8], opts: ReadOptions) -> Reading {
    Document::open(bytes).unwrap().read(&opts).unwrap()
}

/// 引擎的段落按 Pomelo 的「项」拼回去：一段一项，一个表格一项（一行「| a | b |」，格里一段且能改就带标记，
/// 否则各段的纯文字用空格连起来），好和 Pomelo 测试里写的比内容。
fn as_pomelo_items(paras: &[Para]) -> Vec<(String, Option<&'static str>)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < paras.len() {
        let Container::Table { table, .. } = paras[i].container else {
            out.push((paras[i].text.clone(), paras[i].fixed));
            i += 1;
            continue;
        };
        let mut cells: Vec<((usize, usize), Vec<&Para>)> = Vec::new();
        while i < paras.len()
            && let Container::Table { table: t, row, col } = paras[i].container
            && t == table
        {
            match cells.iter_mut().find(|c| c.0 == (row, col)) {
                Some(c) => c.1.push(&paras[i]),
                None => cells.push(((row, col), vec![&paras[i]])),
            }
            i += 1;
        }
        let cell_text = |ps: &Vec<&Para>| match ps.as_slice() {
            [p] if p.fixed.is_none() => p.text.clone(),
            ps => ps
                .iter()
                .map(|p| p.plain.trim())
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
                .join(" "),
        };
        let rows = cells.iter().map(|c| c.0.0).max().unwrap_or(0);
        let text = (1..=rows)
            .map(|r| {
                format!(
                    "| {} |",
                    cells
                        .iter()
                        .filter(|c| c.0.0 == r)
                        .map(|c| cell_text(&c.1))
                        .collect::<Vec<_>>()
                        .join(" | ")
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        out.push((text, None));
    }
    out
}

fn items(bytes: &[u8]) -> Vec<(String, Option<&'static str>)> {
    as_pomelo_items(&read(bytes, ReadOptions::default()).paras)
}

#[test]
fn pomelo_sample_reads_the_same() {
    let want = [
        ("# 求职信", None),
        ("我对贵公司的 **产品经理** 岗位很感兴趣。", None),
        ("| 技能 | Rust & SQL |", None),
        ("电话\t123", None),
        // 不能改的原因比 Pomelo 细：写出是哪种域（Pomelo 一律写「域（页码、目录这类）」）
        ("1", Some("域（页码）")),
        ("", Some("空段")),
    ];
    let got = items(&pomelo_sample());
    assert_eq!(got, want.map(|(t, f)| (t.to_string(), f)));
    // 编号按新规矩：表格的两格各一段
    let r = read(&pomelo_sample(), ReadOptions::default());
    assert_eq!(r.total, 7);
    assert_eq!(
        r.paras[3].container,
        Container::Table {
            table: 1,
            row: 1,
            col: 2
        }
    );
    assert_eq!(r.paras[3].label, "表格 1 第 1 行第 2 格（第 4 段）");
    assert_eq!(r.paras[3].text, "Rust & SQL");
}

#[test]
fn pomelo_styled_reads_the_same() {
    let got = items(&pomelo_styled());
    let want = [
        "# 周报",
        "这周做完了知识库。",
        "- 测试通过",
        "1. 第一步",
        "有书签的一段",
        "下周计划",
    ];
    assert_eq!(got.iter().map(|g| g.0.as_str()).collect::<Vec<_>>(), want);
    assert!(got.iter().all(|g| g.1.is_none()));
    let r = read(&pomelo_styled(), ReadOptions::default());
    assert_eq!(r.paras[0].style, "heading 1");
    assert_eq!(
        (r.paras[2].list, r.paras[3].list),
        (Some(ListKind::Bullet), Some(ListKind::Number))
    );
    assert_eq!(r.paras[4].keep, Some("书签或批注"));
}

#[test]
fn pomelo_table_reads_the_same() {
    let got = items(&pomelo_table());
    assert_eq!(got.len(), 2);
    assert_eq!(
        got[1].0,
        "| 技能 | 程度 |\n| SQL | **熟练** |\n| Figma |  |\n| Go （在学） |  |"
    );
    let r = read(&pomelo_table(), ReadOptions::default());
    // 两段的格各有编号，都能改；合并的格不能改
    let go: Vec<&Para> = r
        .paras
        .iter()
        .filter(|p| {
            p.container
                == Container::Table {
                    table: 1,
                    row: 4,
                    col: 1,
                }
        })
        .collect();
    assert_eq!(
        go.iter()
            .map(|p| (p.text.as_str(), p.fixed))
            .collect::<Vec<_>>(),
        [("Go", None), ("（在学）", None)]
    );
    let merged = r
        .paras
        .iter()
        .find(|p| {
            p.container
                == Container::Table {
                    table: 1,
                    row: 4,
                    col: 2,
                }
        })
        .unwrap();
    assert_eq!(merged.fixed, Some("和上面的格子合并了"));
    assert_eq!(r.tables.len(), 1);
    assert_eq!((r.tables[0].rows, r.tables[0].cols), (4, 2));
}

#[test]
fn plain_view_has_no_marks() {
    let r = read(
        &pomelo_styled(),
        ReadOptions {
            view: View::Plain,
            ..Default::default()
        },
    );
    assert_eq!(
        r.paras.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(),
        [
            "周报",
            "这周做完了知识库。",
            "测试通过",
            "第一步",
            "有书签的一段",
            "下周计划"
        ]
    );
    let r = read(
        &pomelo_sample(),
        ReadOptions {
            view: View::Plain,
            ..Default::default()
        },
    );
    assert_eq!(r.paras[1].text, "我对贵公司的 产品经理 岗位很感兴趣。");
}

#[test]
fn literal_marks_are_escaped() {
    let document = format!(
        r#"<?xml version="1.0"?><w:document {W}><w:body><w:p><w:r><w:t># 不是标题</w:t></w:r></w:p><w:p><w:r><w:t>- 不是列表</w:t></w:r></w:p><w:p><w:r><w:t>2. 不是编号</w:t></w:r></w:p><w:p><w:r><w:t>2*3=6</w:t></w:r></w:p><w:p><w:r><w:rPr><w:b/><w:i/><w:u w:val="single"/></w:rPr><w:t>全都有</w:t></w:r><w:r><w:rPr><w:b w:val="0"/><w:u w:val="none"/></w:rPr><w:t>都没有</w:t></w:r></w:p></w:body></w:document>"#
    );
    let r = read(
        &docx(&[("word/document.xml", &document)]),
        ReadOptions::default(),
    );
    assert_eq!(
        r.paras.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(),
        [
            "\\# 不是标题",
            "\\- 不是列表",
            "\\2. 不是编号",
            "2\\*3=6",
            "***<u>全都有</u>***都没有"
        ]
    );
}

// ---------- 引擎自己的样本 ----------

/// 域：说清是哪种；参考文献表这种结果跨好几段的，中间的段也不能改；坏了的域（没有结果、没有结尾）不往下带
#[test]
fn fields_are_named_and_followed_across_paragraphs() {
    let run = |t: &str| format!("<w:r><w:t xml:space=\"preserve\">{t}</w:t></w:r>");
    let fld = |ty: &str| format!(r#"<w:r><w:fldChar w:fldCharType="{ty}"/></w:r>"#);
    let instr =
        |t: &str| format!(r#"<w:r><w:instrText xml:space="preserve">{t}</w:instrText></w:r>"#);
    let p = |inner: String| format!("<w:p>{inner}</w:p>");
    let body = [
        p(format!(
            "{}{}{}{}{}{}",
            run("如前人所说"),
            fld("begin"),
            instr(r#" ADDIN ZOTERO_ITEM CSL_CITATION {"citationID":"x"} "#),
            fld("separate"),
            run("（张三，2020）"),
            fld("end")
        )),
        p(format!(
            "{}{}{}{}",
            fld("begin"),
            instr(" ADDIN ZOTERO_BIBL {} CSL_BIBLIOGRAPHY "),
            fld("separate"),
            run("张三. 2020. 书名.")
        )),
        p(run("李四. 2021. 另一本书.")),
        p(format!("{}{}", run("王五. 2022. 第三本."), fld("end"))),
        p(run("正文接着写。")),
        p(format!(
            "{}{}{}",
            fld("begin"),
            instr(" HYPERLINK \"https://example.org\" "),
            run("坏了的域")
        )),
        p(run("下一段照常能改。")),
    ]
    .concat();
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {W}><w:body>{body}<w:sectPr/></w:body></w:document>"#
    );
    let r = read(
        &docx(&[("word/document.xml", &document)]),
        ReadOptions::default(),
    );
    let fixed: Vec<Option<&str>> = r.paras.iter().map(|p| p.fixed).collect();
    assert_eq!(
        fixed,
        vec![
            // 段内的引文：不再整段不能改（v0.3 Phase 5），引文的字列在 locked 里
            None,
            Some("域（参考文献表）"),
            Some("域（参考文献表）"),
            Some("域（参考文献表）"),
            None,
            Some("域（超链接）"),
            None,
        ]
    );
    // 域代码不算字，结果算
    assert_eq!(r.paras[0].plain, "如前人所说（张三，2020）");
    assert_eq!(
        r.paras[0]
            .locked
            .iter()
            .map(|l| (l.kind, l.text.as_str()))
            .collect::<Vec<_>>(),
        [("引文", "（张三，2020）")]
    );
    assert!(
        r.to_text()
            .contains("[1]（引文不能改：（张三，2020））如前人所说（张三，2020）")
    );
    // 跨段的、坏了的域整段不能改，不列 locked
    assert!(r.paras[1].locked.is_empty() && r.paras[5].locked.is_empty());
}

/// 正文部件不叫 word/document.xml 时，读、结构摘要、找、快照照样能用
#[cfg(feature = "samples")]
#[test]
fn main_part_with_another_name_reads_the_same() {
    use engine_core::find::Query;
    use engine_word::{Cancel, Scope};
    let pkg = engine_word::samples::build();
    let mut moved = Package::new();
    for e in &pkg.entries {
        let name = match e.name.as_str() {
            "word/document.xml" => "word/main.xml",
            "word/_rels/document.xml.rels" => "word/_rels/main.xml.rels",
            n => n,
        };
        let data = match name {
            "_rels/.rels" | "[Content_Types].xml" => String::from_utf8(e.data.clone())
                .unwrap()
                .replace("word/document.xml", "word/main.xml")
                .into_bytes(),
            _ => e.data.clone(),
        };
        moved.set(name, data);
    }
    let a = Document::open(&pkg.write().unwrap()).unwrap();
    let b = Document::open(&moved.write().unwrap()).unwrap();
    assert_eq!(b.main_part(), "word/main.xml");
    let all = ReadOptions {
        parts: engine_word::read::Parts::ALL,
        ..ReadOptions::ALL
    };
    assert_eq!(
        serde_json::to_value(b.read(&all).unwrap()).unwrap(),
        serde_json::to_value(a.read(&all).unwrap()).unwrap()
    );
    assert_eq!(b.text().unwrap(), a.text().unwrap());
    assert_eq!(
        serde_json::to_value(b.outline().unwrap()).unwrap(),
        serde_json::to_value(a.outline().unwrap()).unwrap()
    );
    let q = Query::new("合成学位论文");
    let found = b.find(&q, &Scope::default(), &Cancel::new()).unwrap();
    assert_eq!(found.total, 1);
    assert_eq!(
        b.snapshot().unwrap().stories.len(),
        a.snapshot().unwrap().stories.len()
    );
}

#[cfg(feature = "samples")]
mod on_samples {
    use super::*;
    use engine_word::read::Parts;
    use engine_word::{outline, samples};

    fn sample() -> Vec<u8> {
        samples::build().write().unwrap()
    }

    fn all(bytes: &[u8]) -> Reading {
        read(
            bytes,
            ReadOptions {
                limit: 10_000,
                parts: Parts::ALL,
                ..Default::default()
            },
        )
    }

    fn find<'a>(r: &'a Reading, starts: &str) -> &'a Para {
        r.paras
            .iter()
            .find(|p| p.plain.starts_with(starts))
            .unwrap_or_else(|| panic!("没有以「{starts}」开头的段"))
    }

    #[test]
    fn numbering_and_text_are_outlines() {
        for (name, pkg) in samples::all() {
            let bytes = pkg.write().unwrap();
            let o = outline::read(&Package::read(&bytes).unwrap()).unwrap();
            let r = all(&bytes);
            assert_eq!(r.total, o.paragraphs.len(), "{name}");
            assert_eq!(r.paras.len(), o.paragraphs.len(), "{name}");
            for (p, q) in r.paras.iter().zip(&o.paragraphs) {
                assert_eq!(
                    (p.para, p.plain.as_str(), p.style.as_str()),
                    (q.index, q.text.as_str(), q.style.as_str()),
                    "{name}"
                );
                assert_eq!(
                    matches!(p.container, Container::Table { .. }),
                    q.in_table,
                    "{name} 第 {} 段",
                    p.para
                );
            }
        }
    }

    #[test]
    fn marks_headings_lists_and_reasons() {
        let r = all(&sample());
        assert_eq!(
            r.paras
                .iter()
                .find(|p| p.plain == "第一章 绪论")
                .unwrap()
                .text,
            "# 第一章 绪论"
        );
        assert_eq!(
            r.paras
                .iter()
                .find(|p| p.plain == "1.1 研究背景")
                .unwrap()
                .text,
            "## 1.1 研究背景"
        );
        assert_eq!(find(&r, "1.1.1").text, "### 1.1.1 数据来源");
        // 目录标题的样式基于标题 1，但自己写了大纲级别 9（正文）
        assert_eq!(find(&r, "目录").text, "目录");
        assert_eq!(find(&r, "问卷量表法").text, "1. 问卷量表法");
        let p = find(&r, "政治效能感（");
        assert_eq!(
            p.text,
            "政治效能感（*political efficacy*）是政治行为研究中的核心概念。本文用合成数据比较三种测量方法。"
        );
        assert_eq!((p.fixed, p.keep), (None, Some("脚注")));
        assert_eq!(p.has, ["脚注 1", "批注 1"]);
        assert_eq!(
            find(&r, "样本量").text,
            "样本量 N=1000，拟合优度 R2=0.31；排放量单位 CO2。English sentence with <u>underline</u>"
        );
        // 修订：插入的字算、删除的不算，不能改
        let rev = find(&r, "已有研究");
        assert_eq!(
            (rev.plain.as_str(), rev.fixed),
            (
                "已有研究大多使用问卷测量。这一句的加粗必须保留。",
                Some("修订")
            )
        );
        // 有字又有行内公式的段（1.2.0）：段能改，引文和公式不能动；公式在给模型的字里写成 `$…$`，纯文字里没有
        let review = find(&r, "已有综述");
        assert_eq!(review.fixed, None);
        assert_eq!(
            review.locked.iter().map(|l| l.kind).collect::<Vec<_>>(),
            ["引文", "公式"]
        );
        assert_eq!(review.locked[1].text, "$\\alpha=0.05$");
        assert_eq!(review.locked[1].at, Some(review.plain.chars().count() - 1));
        assert!(
            review.text.ends_with("显著性水平取 $\\alpha=0.05$。"),
            "{}",
            review.text
        );
        assert!(!review.plain.contains('$'));
        // 题注编号是段内的域：段能改，编号的字不能动
        let cap = find(&r, "表 1");
        assert_eq!(cap.fixed, None);
        assert_eq!(
            cap.locked.iter().map(|l| l.kind).collect::<Vec<_>>(),
            ["题注编号"]
        );
        assert_eq!(find(&r, "第一章 绪论\t").fixed, Some("域（目录）"));
        let math = r
            .paras
            .iter()
            .find(|p| p.has.contains(&"公式".to_string()) && p.plain.is_empty())
            .unwrap();
        assert_eq!(math.fixed, Some("公式"));
        let pic = r
            .paras
            .iter()
            .find(|p| p.has.contains(&"图片".to_string()))
            .unwrap();
        assert_eq!((pic.fixed, pic.keep), (Some("只有图片"), Some("图片")));
        let br = r.paras.iter().find(|p| p.keep == Some("分节符")).unwrap();
        assert_eq!(br.fixed, Some("空段"));
        assert_eq!(find(&r, "（参考文献").fixed, Some("内容控件"));
    }

    #[test]
    fn tables_are_listed_cell_by_cell() {
        let r = all(&sample());
        let cells: Vec<(&Container, &str)> = r
            .paras
            .iter()
            .filter(|p| matches!(p.container, Container::Table { .. }))
            .map(|p| (&p.container, p.text.as_str()))
            .collect();
        assert_eq!(cells.len(), 8);
        assert_eq!(
            cells[0],
            (
                &Container::Table {
                    table: 1,
                    row: 1,
                    col: 1
                },
                "**变量**"
            )
        );
        assert_eq!(
            cells[7],
            (
                &Container::Table {
                    table: 1,
                    row: 3,
                    col: 2
                },
                "—"
            )
        );
        let text = r.to_text();
        assert!(
            text.contains("表格 1：3 行 3 列\n[20]（表格 1 第 1 行第 1 格）**变量**\n"),
            "{text}"
        );
    }

    #[test]
    fn notes_headers_and_comments_are_separate() {
        let r = all(&sample());
        assert_eq!(
            (
                r.counts.footnotes,
                r.counts.endnotes,
                r.counts.comments,
                r.counts.headers
            ),
            (2, 1, 1, 2)
        );
        let notes: Vec<(&str, &Container, &str)> = r
            .notes
            .iter()
            .map(|p| (p.label.as_str(), &p.container, p.plain.as_str()))
            .collect();
        assert_eq!(
            notes,
            [
                (
                    "脚注 1",
                    &Container::Footnote { id: 1 },
                    " 合成脚注：本文所有数据均为虚构。"
                ),
                (
                    "脚注 2",
                    &Container::Footnote { id: 2 },
                    " 第二条脚注，含 English text。"
                ),
                (
                    "尾注 1",
                    &Container::Endnote { id: 1 },
                    " 合成尾注：横向页面中的说明。"
                )
            ]
        );
        let at = find(&r, "政治效能感（").para;
        let c = &r.comments[0];
        assert_eq!(
            (c.label.as_str(), c.container.clone(), c.plain.as_str()),
            (
                "批注 1",
                Container::Comment { id: 0 },
                "请确认这三种方法的名称。"
            )
        );
        assert_eq!(
            c.about.as_deref(),
            Some(format!("Synthetic Reviewer，批在第 {at} 段「三种测量方法」").as_str())
        );
        let h: Vec<(&str, &str, Option<&str>)> = r
            .headers
            .iter()
            .map(|p| (p.label.as_str(), p.plain.as_str(), p.fixed))
            .collect();
        assert_eq!(
            h,
            [
                ("第 1–2 节页眉", "合成学位论文（排版测试）", None),
                ("第 1–2 节页脚", "第 1 页", Some("域（页码）"))
            ]
        );
        assert!(matches!(
            r.headers[0].container,
            Container::Header { section: 1, .. }
        ));
    }

    #[test]
    fn reading_in_parts_keeps_tables_whole() {
        let bytes = sample();
        let first = read(
            &bytes,
            ReadOptions {
                limit: 5,
                ..Default::default()
            },
        );
        assert_eq!((first.paras.len(), first.next), (5, Some(6)));
        assert!(first.notes.is_empty() && first.comments.is_empty());
        let text = first.to_text();
        assert!(
            text.starts_with("正文第 1–5 段（共 35 段）。\n[1] # 合成论文"),
            "{text}"
        );
        assert!(
            text.contains(
                "还有脚注 2 条、尾注 1 条、页眉页脚 2 个、批注 1 条、修订 2 条没列出来。"
            ) && text.contains("接着读：从第 6 段起。"),
            "{text}"
        );
        // 读到表格中间：读完这个表格再停
        let t = read(
            &bytes,
            ReadOptions {
                from: 18,
                limit: 6,
                ..Default::default()
            },
        );
        assert_eq!(t.paras.first().unwrap().para, 18);
        assert_eq!(
            t.paras.last().unwrap().container,
            Container::Table {
                table: 1,
                row: 3,
                col: 2
            }
        );
        assert_eq!(t.next, Some(28));
        // 剩下的表格比又一份 limit 还长：停在一行的末尾
        let t = read(
            &bytes,
            ReadOptions {
                from: 18,
                limit: 3,
                ..Default::default()
            },
        );
        assert_eq!(
            t.paras.last().unwrap().container,
            Container::Table {
                table: 1,
                row: 2,
                col: 3
            }
        );
        assert_eq!(t.next, Some(26));
        // 字数到了也停
        let t = read(
            &bytes,
            ReadOptions {
                max_chars: 20,
                ..Default::default()
            },
        );
        assert_eq!((t.paras.len(), t.next), (1, Some(2)));
        // 读过头：报 bad_range，说清一共几段
        let e = engine_word::Document::open(&bytes)
            .unwrap()
            .read(&ReadOptions {
                from: 99,
                ..Default::default()
            })
            .unwrap_err();
        assert_eq!(
            (e.kind(), e.to_string().as_str()),
            ("bad_range", "没有第 99 段：正文一共 35 段")
        );
        // 只读批注
        let only = read(
            &bytes,
            ReadOptions {
                parts: Parts {
                    body: false,
                    notes: false,
                    headers: false,
                    comments: true,
                    revisions: false,
                },
                ..Default::default()
            },
        );
        assert!(only.paras.is_empty() && only.comments.len() == 1);
        assert!(
            only.to_text()
                .starts_with("\n批注：\n[批注 1]（Synthetic Reviewer"),
            "{}",
            only.to_text()
        );
    }

    #[test]
    fn reading_serializes_for_the_toolkit() {
        let r = read(
            &sample(),
            ReadOptions {
                limit: 7,
                ..Default::default()
            },
        );
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(
            v["paras"][6]["container"],
            serde_json::json!({ "in": "body" })
        );
        assert_eq!(
            v["paras"][6]["has"],
            serde_json::json!(["脚注 1", "批注 1"])
        );
        assert_eq!(v["view"], "marked");
        assert_eq!(v["next"], 8);
    }
}
