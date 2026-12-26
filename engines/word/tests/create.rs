//! 生成（设计稿 §3）：中性文档写成 .docx，用引擎自己的「读」和 Pith 搬来的 `outline` 读回来，
//! 结构都对；素净、App 交的样子、模板三种都写得出；写错的中性文档报 `bad_doc`；中性文档能存成 JSON 再读回。

use std::collections::BTreeMap;

use engine_word::create::{self, Options};
use engine_word::neutral::{Block, Doc, Inline, ListItem, Look, Row};
use engine_word::read::{ListKind, Parts, ReadOptions};
use engine_word::{Document, Reading};

mod common;
use common::part;

fn png() -> Vec<u8> {
    // 1×1 的 PNG
    vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ]
}

fn t(s: &str) -> Inline {
    Inline::text(s)
}

fn para(list: Vec<Inline>) -> Block {
    Block::Para {
        inlines: list,
        align: None,
        bookmark: None,
    }
}

fn make(doc: &Doc) -> Vec<u8> {
    create::docx(doc, &Options::default()).unwrap().bytes
}

fn all(bytes: &[u8]) -> Reading {
    Document::open(bytes)
        .unwrap()
        .read(&ReadOptions {
            parts: Parts::ALL,
            ..ReadOptions::ALL
        })
        .unwrap()
}

#[test]
fn a_small_document_reads_back() {
    let doc = Doc {
        title: "标题 <1> & 2".into(),
        blocks: vec![
            Block::Heading {
                level: 1,
                inlines: vec![t("第一章")],
                bookmark: None,
            },
            para(vec![t("正文，"), Inline::bold("加粗"), t("。")]),
            Block::List {
                ordered: false,
                start: None,
                items: vec![ListItem {
                    level: 0,
                    inlines: vec![t("一项")],
                    ordered: None,
                    done: None,
                }],
            },
        ],
        ..Doc::default()
    };
    let made = create::docx(&doc, &Options::default()).unwrap();
    assert_eq!(
        (made.paragraphs, made.headings, made.lists, made.tables),
        (4, 1, 1, 0)
    );
    let r = Document::open(&made.bytes)
        .unwrap()
        .read(&ReadOptions::default())
        .unwrap();
    let shown: Vec<&str> = r.paras.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(
        shown,
        ["标题 <1> & 2", "# 第一章", "正文，**加粗**。", "- 一项"]
    );
    assert_eq!(r.paras[3].list, Some(ListKind::Bullet));
    let styles = part(&made.bytes, "word/styles.xml");
    assert!(styles.contains(r#"w:eastAsia="宋体""#) && styles.contains(r#"w:eastAsia="黑体""#));
    assert!(styles.contains(r#"<w:name w:val="heading 1"/>"#));
    let page = made.page;
    assert_eq!(
        (page.width_cm, page.height_cm, page.landscape),
        (21.0, 29.7, false)
    );
}

#[cfg(feature = "samples")]
mod on_samples {
    use super::*;
    use engine_word::package::Package;
    use engine_word::read::Container;
    use engine_word::samples;

    fn opts() -> Options {
        Options {
            media: samples::neutral_media(),
            ..Options::default()
        }
    }

    #[test]
    fn every_block_and_inline_reads_back() {
        let made = create::docx(&samples::neutral_doc(), &opts()).unwrap();
        assert_eq!(
            (
                made.paragraphs,
                made.headings,
                made.lists,
                made.tables,
                made.pictures,
                made.footnotes
            ),
            (57, 7, 3, 2, 3, 2)
        );
        let r = all(&made.bytes);
        let headings: Vec<(u8, &str)> = r
            .paras
            .iter()
            .filter(|p| p.heading > 0)
            .map(|p| (p.heading, p.plain.as_str()))
            .collect();
        assert_eq!(
            headings,
            [
                (1, "短答"),
                (2, "列表"),
                (2, "表格和图"),
                (2, "引用和代码"),
                (3, "第三级"),
                (4, "第四级（不进目录）"),
                (1, "新的一页")
            ]
        );
        // 列表：有序、项目符号（里面一层是编号）、从 5 开始、任务项不用编号
        let lists: Vec<(Option<ListKind>, &str)> = r.paras[14..26]
            .iter()
            .map(|p| (p.list, p.plain.as_str()))
            .collect();
        assert_eq!(lists[0], (Some(ListKind::Number), "第一条"));
        assert_eq!(lists[5], (Some(ListKind::Bullet), "项目符号"));
        assert_eq!(lists[6], (Some(ListKind::Bullet), "里面一层是编号"));
        assert_eq!(lists[10], (None, "☑ 明信片 × 3"));
        let numbering = part(&made.bytes, "word/numbering.xml");
        assert_eq!(numbering.matches("<w:num ").count(), 3, "每个列表从头编");
        assert!(numbering.contains(r#"<w:start w:val="5"/>"#));
        // 有序的每层都是「1.」（和页面上一样），不是 a.、i.
        assert!(!numbering.contains("lowerLetter") && !numbering.contains("lowerRoman"));
        assert!(numbering.contains(r#"<w:numFmt w:val="decimal"/><w:lvlText w:val="%2."/>"#));
        // 目录：目录域，先写好 1–3 级的标题，跳到标题的书签
        let doc = part(&made.bytes, "word/document.xml");
        assert!(doc.contains(r#" TOC \o "1-3" \h \z \u "#));
        assert_eq!(doc.matches(r#"w:anchor="_Toc_ew"#).count(), 6);
        assert!(doc.contains(r#"w:name="_Toc_ew6""#));
        // 跳转和书签：合格的名字原样，不合格的换成 b_…，两边对得上
        let odd = create::bookmark_name("计算 C1");
        assert!(odd.starts_with("b_C1_"));
        assert!(
            doc.contains(&format!(r#"w:anchor="{odd}""#))
                && doc.contains(&format!(r#"w:name="{odd}""#))
        );
        assert!(doc.contains(r#"w:anchor="F1""#) && doc.contains(r#"w:name="F1""#));
        // 外部链接走关系（脚注里的链接在脚注的关系里）；图片三种格式
        let rels = part(&made.bytes, "word/_rels/document.xml.rels");
        assert!(
            rels.contains(r#"Target="https://stats.example.invalid/2024" TargetMode="External""#)
        );
        assert!(rels.contains("mailto:someone@example.invalid"));
        let note_rels = part(&made.bytes, "word/_rels/footnotes.xml.rels");
        assert!(note_rels.contains("https://stats.example.invalid/notes?a=1&amp;b=2"));
        let pkg = Package::read(&made.bytes).unwrap();
        for f in [
            "word/media/ew-image1.gif",
            "word/media/ew-image2.png",
            "word/media/ew-image3.jpeg",
        ] {
            assert!(pkg.get(f).is_some(), "{f}");
        }
        // 太宽的图缩到版心宽（A4 减去左右 2.2 厘米）
        let max_emu = ((11906 - 2 * 1247) as f64 / 20.0 * 12_700.0).round() as i64;
        assert!(doc.contains(&format!(r#"cx="{max_emu}""#)), "{max_emu}");
        // 脚注
        let notes: Vec<&str> = r
            .notes
            .iter()
            .filter(|p| matches!(p.container, Container::Footnote { .. }))
            .map(|p| p.plain.as_str())
            .collect();
        assert_eq!(
            notes,
            [" 口径见统计局的说明。", " 第二条脚注，含 English。"]
        );
        // 引擎的读法和 Pith 搬来的 outline 一样认得出
        let o = Document::open(&made.bytes).unwrap().outline().unwrap();
        assert_eq!((o.tables, o.figures, o.footnotes), (2, 3, 2));
    }

    #[test]
    fn an_app_look_changes_fonts_colors_page_and_chrome() {
        let mut doc = samples::neutral_doc();
        doc.look = samples::neutral_look();
        let made = create::docx(&doc, &opts()).unwrap();
        let p = &made.page;
        assert_eq!(
            (
                p.width_cm,
                p.height_cm,
                p.landscape,
                p.header,
                p.page_numbers
            ),
            (27.94, 21.59, true, true, true)
        );
        let styles = part(&made.bytes, "word/styles.xml");
        for want in [
            "PingFang SC",
            "Hannotate SC",
            "Menlo",
            r#"w:val="2B2A26""#,
            r#"<w:jc w:val="center"/>"#,
        ] {
            assert!(styles.contains(want), "{want}");
        }
        let doc_xml = part(&made.bytes, "word/document.xml");
        assert!(doc_xml.contains(r#"<w:background w:color="FBF7EE"/>"#));
        assert!(doc_xml.contains(r#"w:orient="landscape""#) && doc_xml.contains("<w:titlePg/>"));
        assert!(
            doc_xml.contains(r#"w:fill="D8F0E4""#),
            "高亮用 Look 里的名字"
        );
        assert!(
            doc_xml.contains(r#"w:fill="E6F5EE""#),
            "引用的底色用 Look 里的名字"
        );
        assert!(part(&made.bytes, "word/settings.xml").contains("<w:displayBackgroundShape/>"));
        // 页眉从第二页起，页码每页都有
        assert!(part(&made.bytes, "word/header1.xml").contains("见字如面"));
        assert!(!part(&made.bytes, "word/header2.xml").contains("<w:t"));
        assert!(part(&made.bytes, "word/footer1.xml").contains(" PAGE "));
        assert!(part(&made.bytes, "word/footer2.xml").contains(" PAGE "));
        let r = all(&made.bytes);
        assert_eq!(r.headers.len(), 4);
    }

    #[test]
    fn a_template_gives_its_styles_numbering_page_and_headers() {
        let template = samples::build().write().unwrap();
        let made = create::docx(
            &samples::neutral_doc(),
            &Options {
                media: samples::neutral_media(),
                template: Some(template.clone()),
                ..Options::default()
            },
        )
        .unwrap();
        assert!(made.page.from_template && made.page.header);
        // 样式按名字对上模板的 ID（中文版 Word 的「1」「2」……），模板没有的补上
        let doc_xml = part(&made.bytes, "word/document.xml");
        assert!(
            doc_xml.contains(r#"<w:pStyle w:val="1"/>"#)
                && doc_xml.contains(r#"<w:pStyle w:val="2"/>"#)
        );
        assert!(
            doc_xml.contains(r#"<w:pStyle w:val="a5"/>"#),
            "题注用模板的"
        );
        let styles = part(&made.bytes, "word/styles.xml");
        let tpl_styles = Package::read(&template)
            .unwrap()
            .get_str("word/styles.xml")
            .unwrap();
        assert!(styles.starts_with(&tpl_styles[..tpl_styles.len() - "</w:styles>".len()]));
        assert!(
            styles.contains(r#"w:styleId="Heading4""#)
                && styles.contains(r#"<w:basedOn w:val="a"/>"#)
        );
        // 编号：模板的 numId 1 留着，引擎的接在后面
        let numbering = part(&made.bytes, "word/numbering.xml");
        assert!(
            numbering.contains(r#"<w:num w:numId="1">"#)
                && numbering.contains(r#"<w:num w:numId="4">"#)
        );
        assert!(
            numbering.find(r#"w:abstractNumId="3""#) < numbering.find(r#"<w:num w:numId="1">"#)
        );
        // 页面和页眉页脚是模板的（它最后一节是横向的）
        assert!(made.page.landscape);
        assert!(doc_xml.contains(r#"<w:pgSz w:w="16838" w:h="11906" w:orient="landscape"/><w:pgMar w:top="1800" w:right="1440" w:bottom="1800" w:left="1440""#));
        assert!(part(&made.bytes, "word/header1.xml").contains("合成学位论文"));
        let r = all(&made.bytes);
        assert_eq!(r.paras.iter().filter(|p| p.heading == 2).count(), 3);

        // 润色样本当模板：首页、奇数、偶数三种页眉都带过来，settings 带上奇偶页不同
        let made = create::docx(
            &samples::neutral_doc(),
            &Options {
                media: samples::neutral_media(),
                template: Some(samples::build_polish().write().unwrap()),
                ..Options::default()
            },
        )
        .unwrap();
        let r = all(&made.bytes);
        assert_eq!(r.headers.len(), 5);
        let settings = part(&made.bytes, "word/settings.xml");
        assert!(settings.contains("<w:evenAndOddHeaders/>"));
        assert!(
            settings.contains("<w:compat><w:doNotExpandShiftReturn/>"),
            "{settings}"
        );
    }
}

#[test]
fn wrong_documents_are_refused() {
    let with = |blocks: Vec<Block>, media: BTreeMap<String, Vec<u8>>| {
        let doc = Doc {
            blocks,
            ..Doc::default()
        };
        create::docx(
            &doc,
            &Options {
                media,
                ..Options::default()
            },
        )
        .unwrap_err()
    };
    let pic = |src: &str| {
        para(vec![Inline::Picture {
            src: src.into(),
            width_pt: 10.0,
            height_pt: 10.0,
        }])
    };
    let cases: Vec<(engine_word::Error, &str)> = vec![
        (with(vec![pic("x")], BTreeMap::new()), "图片「x」没有交来"),
        (
            with(
                vec![pic("x")],
                BTreeMap::from([("x".into(), b"not an image".to_vec())]),
            ),
            "图片「x」用不了：这不是能读的图片",
        ),
        (
            with(
                vec![Block::Heading {
                    level: 7,
                    inlines: vec![t("x")],
                    bookmark: None,
                }],
                BTreeMap::new(),
            ),
            "标题级别要在 1–6",
        ),
        (
            with(
                vec![para(vec![Inline::Ref {
                    to: "nowhere".into(),
                    inlines: vec![t("x")],
                }])],
                BTreeMap::new(),
            ),
            "书签「nowhere」不存在",
        ),
        (
            with(
                vec![para(vec![Inline::Footnote {
                    inlines: vec![Inline::Footnote {
                        inlines: vec![t("x")],
                    }],
                }])],
                BTreeMap::new(),
            ),
            "脚注里不能再有脚注",
        ),
        (
            with(
                vec![
                    para(vec![Inline::Bookmark { name: "a".into() }]),
                    para(vec![Inline::Bookmark { name: "a".into() }]),
                ],
                BTreeMap::new(),
            ),
            "书签「a」重复了",
        ),
        (
            with(
                vec![para(vec![Inline::Link {
                    url: "javascript:alert(1)".into(),
                    inlines: vec![t("x")],
                }])],
                BTreeMap::new(),
            ),
            "不是 http、https 或 mailto",
        ),
        (
            with(
                vec![para(vec![Inline::Text {
                    text: "x".into(),
                    bold: false,
                    italic: false,
                    underline: false,
                    strike: false,
                    code: false,
                    sup: false,
                    sub: false,
                    highlight: None,
                    color: Some("#12345".into()),
                }])],
                BTreeMap::new(),
            ),
            "颜色「#12345」写法不对",
        ),
        (
            with(
                vec![Block::List {
                    ordered: true,
                    start: None,
                    items: vec![ListItem {
                        level: 9,
                        inlines: vec![t("x")],
                        ordered: None,
                        done: None,
                    }],
                }],
                BTreeMap::new(),
            ),
            "列表最多 9 层",
        ),
    ];
    for (e, want) in cases {
        assert_eq!(e.kind(), "bad_doc", "{e}");
        assert!(e.to_string().contains(want), "{e}");
    }
    // 认不出的高亮名字不算错（当黄色）；图片宽高不对报错
    let ok = Doc {
        blocks: vec![para(vec![Inline::Text {
            text: "x".into(),
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            code: false,
            sup: false,
            sub: false,
            highlight: Some("whatever".into()),
            color: None,
        }])],
        ..Doc::default()
    };
    assert!(part(&make(&ok), "word/document.xml").contains(r#"<w:highlight w:val="yellow"/>"#));
    let bad_size = Doc {
        blocks: vec![para(vec![Inline::Picture {
            src: "p".into(),
            width_pt: 0.0,
            height_pt: 10.0,
        }])],
        ..Doc::default()
    };
    let e = create::docx(
        &bad_size,
        &Options {
            media: BTreeMap::from([("p".into(), png())]),
            ..Options::default()
        },
    )
    .unwrap_err();
    assert!(e.to_string().contains("宽高要是正数"), "{e}");
}

#[test]
fn neutral_documents_go_through_json() {
    let doc = Doc {
        title: "x".into(),
        blocks: vec![
            Block::Table {
                head: None,
                rows: vec![Row {
                    cells: vec![vec![t("a")]],
                    bookmark: Some("r1".into()),
                }],
            },
            Block::Rule,
            Block::PageBreak,
        ],
        look: Look {
            toc: true,
            ..Look::default()
        },
        ..Doc::default()
    };
    let json = serde_json::to_value(&doc).unwrap();
    assert_eq!(json["blocks"][1], serde_json::json!({ "type": "rule" }));
    assert_eq!(
        json["blocks"][0]["rows"][0]["cells"][0][0],
        serde_json::json!({ "type": "text", "text": "a" })
    );
    assert_eq!(serde_json::from_value::<Doc>(json).unwrap(), doc);
    // 认不出的字段不收
    let e = serde_json::from_value::<Doc>(
        serde_json::json!({ "blocks": [{ "type": "para", "inlines": [], "colour": "red" }] }),
    );
    assert!(e.is_err());
    // 空文档也写得出（一个空段）
    let r = all(&make(&Doc::default()));
    assert_eq!(r.total, 1);
}

#[test]
fn not_a_template() {
    let e = create::docx(
        &Doc::default(),
        &Options {
            media: BTreeMap::new(),
            template: Some(b"plain text".to_vec()),
            ..Options::default()
        },
    )
    .unwrap_err();
    assert_eq!(e.kind(), "bad_doc");
}

/// `tools/schemas/neutral-doc.json` 和代码对得上：样本文档存成 JSON 后照这份 Schema 核对一遍
/// （只认这份 Schema 用到的关键字），每种块、每种行内都出现过
#[cfg(feature = "samples")]
#[test]
fn the_schema_matches_the_code() {
    use serde_json::Value;
    let schema: Value =
        serde_json::from_str(include_str!("../tools/schemas/neutral-doc.json")).unwrap();
    fn resolve<'a>(root: &'a Value, s: &'a Value) -> &'a Value {
        match s.get("$ref").and_then(Value::as_str) {
            Some(r) => {
                let name = r.trim_start_matches("#/$defs/");
                resolve(root, &root["$defs"][name])
            }
            None => s,
        }
    }
    fn check(root: &Value, s: &Value, v: &Value, path: &str, seen: &mut Vec<String>) {
        let s = resolve(root, s);
        if let Some(options) = s.get("oneOf").and_then(Value::as_array) {
            let t = v["type"]
                .as_str()
                .unwrap_or_else(|| panic!("{path} 没有 type"));
            let one = options
                .iter()
                .find(|o| o["properties"]["type"]["const"] == t)
                .unwrap_or_else(|| panic!("{path}：Schema 里没有 type = {t}"));
            seen.push(t.to_string());
            return check(root, one, v, path, seen);
        }
        if let Some(c) = s.get("const") {
            assert_eq!(v, c, "{path}");
        }
        if let Some(e) = s.get("enum").and_then(Value::as_array) {
            assert!(e.contains(v), "{path}：{v} 不在 {e:?}");
        }
        match s.get("type").and_then(Value::as_str) {
            Some("object") => {
                let obj = v.as_object().unwrap_or_else(|| panic!("{path} 应是对象"));
                for r in s["required"].as_array().into_iter().flatten() {
                    assert!(obj.contains_key(r.as_str().unwrap()), "{path} 缺 {r}");
                }
                for (k, x) in obj {
                    match s["properties"].get(k) {
                        Some(ps) => check(root, ps, x, &format!("{path}.{k}"), seen),
                        None => match s.get("additionalProperties") {
                            Some(Value::Bool(false)) => panic!("{path}：Schema 不收 {k}"),
                            Some(ap) if ap.is_object() => {
                                check(root, ap, x, &format!("{path}.{k}"), seen)
                            }
                            _ => {}
                        },
                    }
                }
            }
            Some("array") => {
                for (i, x) in v.as_array().unwrap().iter().enumerate() {
                    check(root, &s["items"], x, &format!("{path}[{i}]"), seen);
                }
            }
            Some("string") => assert!(v.is_string(), "{path}"),
            Some("boolean") => assert!(v.is_boolean(), "{path}"),
            Some("integer") => assert!(v.is_u64() || v.is_i64(), "{path}"),
            Some("number") => assert!(v.is_number(), "{path}"),
            _ => {}
        }
    }
    let mut doc = engine_word::samples::neutral_doc();
    doc.look = engine_word::samples::neutral_look();
    // 公式不进样本（生成的字节要和 v0.3 的基线一样），这里补上
    doc.blocks.push(Block::Math {
        latex: "a^{2}+b^{2}=c^{2}".into(),
        number: Some("(1.1)".into()),
    });
    doc.blocks.push(para(vec![Inline::Math {
        latex: r"\alpha".into(),
    }]));
    let v = serde_json::to_value(&doc).unwrap();
    let mut seen = Vec::new();
    check(&schema, &schema, &v, "doc", &mut seen);
    let all_types = |def: &str| -> Vec<String> {
        schema["$defs"][def]["oneOf"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| {
                o["properties"]["type"]["const"]
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect()
    };
    for t in all_types("block").into_iter().chain(all_types("inline")) {
        assert!(seen.contains(&t), "样本里没有 {t}");
    }
}
