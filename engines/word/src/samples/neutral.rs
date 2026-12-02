//! 生成用的中性文档样本（v0.3 Phase 2）：每种块、每种行内都有一份，全部是虚构内容。
//! `word_samples` 用素净、App 交的样子、模板三种写成 `created-*.docx`，测试也用它。

use std::collections::BTreeMap;

use crate::neutral::{
    Align, Block, Colors, Doc, Font, Fonts, Inline, ListItem, Look, Margins, Meta, Page, Paper, Row,
};

fn t(s: &str) -> Inline {
    Inline::text(s)
}

fn styled(s: &str, f: impl FnOnce(&mut Inline)) -> Inline {
    let mut i = t(s);
    f(&mut i);
    i
}

fn item(level: u8, s: &str) -> ListItem {
    ListItem {
        level,
        inlines: vec![t(s)],
        ordered: None,
        done: None,
    }
}

/// 图片：`png`、`jpeg`、`gif` 三个名字
pub fn neutral_media() -> BTreeMap<String, Vec<u8>> {
    BTreeMap::from([
        ("png".to_string(), super::png()),
        (
            "jpeg".to_string(),
            include_bytes!("../../samples/media/sample.jpg").to_vec(),
        ),
        (
            "gif".to_string(),
            include_bytes!("../../samples/media/sample.gif").to_vec(),
        ),
    ])
}

/// 一份各种块、各种行内都有的文档
pub fn neutral_doc() -> Doc {
    let bold = |s: &str| Inline::bold(s);
    Doc {
        title: "示例市青年就业调查 <合成> & 报告".into(),
        meta: Meta {
            subtitle: Some("第 2 次调查 · 合成数据".into()),
            byline: Some("engine-word 样本".into()),
            date: Some("2026 年 11 月 30 日".into()),
            tags: vec!["调查".into(), "#就业".into()],
            author: Some("engine-word".into()),
        },
        blocks: vec![
            Block::Toc { title: None },
            Block::Heading {
                level: 1,
                inlines: vec![t("短答")],
                bookmark: None,
            },
            Block::Para {
                inlines: vec![
                    t("16–24 岁青年的调查失业率 2024 年是 "),
                    Inline::Ref {
                        to: "F1".into(),
                        inlines: vec![bold("12.3%")],
                    },
                    t("，比上一年低 "),
                    Inline::Ref {
                        to: "计算 C1".into(),
                        inlines: vec![t("1.1 个百分点")],
                    },
                    t("。"),
                    Inline::Footnote {
                        inlines: vec![
                            t("口径见"),
                            Inline::Link {
                                url: "https://stats.example.invalid/notes?a=1&b=2".into(),
                                inlines: vec![t("统计局的说明")],
                            },
                            t("。"),
                        ],
                    },
                    t("对不上的数："),
                    styled("17.6%", |i| {
                        if let Inline::Text {
                            bold, highlight, ..
                        } = i
                        {
                            *bold = true;
                            *highlight = Some("yellow".into());
                        }
                    }),
                    styled("（两处来源不一致）", |i| {
                        if let Inline::Text { color, .. } = i {
                            *color = Some("#C00000".into());
                        }
                    }),
                ],
                align: Some(Align::Justify),
                bookmark: Some("lead".into()),
            },
            Block::Para {
                inlines: vec![
                    styled("斜体", |i| {
                        if let Inline::Text { italic, .. } = i {
                            *italic = true;
                        }
                    }),
                    t("、"),
                    styled("下划线", |i| {
                        if let Inline::Text { underline, .. } = i {
                            *underline = true;
                        }
                    }),
                    t("、"),
                    styled("删除线", |i| {
                        if let Inline::Text { strike, .. } = i {
                            *strike = true;
                        }
                    }),
                    t("、"),
                    styled("let x = a < b && c;", |i| {
                        if let Inline::Text { code, .. } = i {
                            *code = true;
                        }
                    }),
                    t("、m"),
                    styled("2", |i| {
                        if let Inline::Text { sup, .. } = i {
                            *sup = true;
                        }
                    }),
                    t("、H"),
                    styled("2", |i| {
                        if let Inline::Text { sub, .. } = i {
                            *sub = true;
                        }
                    }),
                    t("O、"),
                    styled("薄荷色高亮", |i| {
                        if let Inline::Text { highlight, .. } = i {
                            *highlight = Some("mint".into());
                        }
                    }),
                    t("、"),
                    styled("任意颜色高亮", |i| {
                        if let Inline::Text { highlight, .. } = i {
                            *highlight = Some("#D8F0E4".into());
                        }
                    }),
                    t("；行内的图 "),
                    Inline::Picture {
                        src: "gif".into(),
                        width_pt: 32.0,
                        height_pt: 18.0,
                    },
                    t("。\n段内换行之后，\t制表符之后。"),
                    Inline::Bookmark { name: "mid".into() },
                ],
                align: None,
                bookmark: None,
            },
            Block::Heading {
                level: 2,
                inlines: vec![t("列表")],
                bookmark: Some("sec-lists".into()),
            },
            Block::List {
                ordered: true,
                start: None,
                items: vec![
                    item(0, "第一条"),
                    item(1, "第一条下面的 a"),
                    item(1, "第一条下面的 b"),
                    item(2, "再下一层"),
                    item(0, "第二条"),
                ],
            },
            Block::List {
                ordered: false,
                start: None,
                items: vec![
                    item(0, "项目符号"),
                    ListItem {
                        level: 1,
                        inlines: vec![t("里面一层是编号")],
                        ordered: Some(true),
                        done: None,
                    },
                    item(0, "又一个项目符号"),
                ],
            },
            Block::List {
                ordered: true,
                start: Some(5),
                items: vec![item(0, "从 5 开始"), item(0, "第六")],
            },
            Block::List {
                ordered: false,
                start: None,
                items: vec![
                    ListItem {
                        level: 0,
                        inlines: vec![t("明信片 × 3")],
                        ordered: None,
                        done: Some(true),
                    },
                    ListItem {
                        level: 0,
                        inlines: vec![t("还没买的")],
                        ordered: None,
                        done: Some(false),
                    },
                ],
            },
            Block::Heading {
                level: 2,
                inlines: vec![t("表格和图")],
                bookmark: None,
            },
            Block::Table {
                head: Some(vec![vec![t("编号")], vec![t("来源")], vec![t("摘录")]]),
                rows: vec![
                    Row {
                        cells: vec![
                            vec![t("F1")],
                            vec![Inline::Link {
                                url: "https://stats.example.invalid/2024".into(),
                                inlines: vec![t("2024 年公报")],
                            }],
                            vec![t("16–24 岁\t12.3%")],
                        ],
                        bookmark: Some("F1".into()),
                    },
                    Row {
                        cells: vec![vec![t("F2")], vec![t("年鉴（扫描件）")]],
                        bookmark: None,
                    },
                ],
            },
            Block::Table {
                head: None,
                rows: vec![Row {
                    cells: vec![vec![t("C1")], vec![t("13.4 − 12.3 = "), bold("1.1")]],
                    bookmark: Some("计算 C1".into()),
                }],
            },
            Block::Picture {
                src: "png".into(),
                width_pt: 900.0,
                height_pt: 506.0,
                caption: Some("图 1 条纹（太宽，缩到版心宽）".into()),
                alt: Some("一张条纹图".into()),
            },
            Block::Picture {
                src: "jpeg".into(),
                width_pt: 160.0,
                height_pt: 90.0,
                caption: None,
                alt: None,
            },
            Block::Heading {
                level: 2,
                inlines: vec![t("引用和代码")],
                bookmark: None,
            },
            Block::Quote {
                inlines: vec![t("周四一半的店休息。\n第二行。")],
                label: Some("提示".into()),
                tint: Some("mint".into()),
            },
            Block::Quote {
                inlines: vec![t("“青年就业形势总体稳定。”——示例市统计公报")],
                label: None,
                tint: None,
            },
            Block::Code {
                lines: vec![
                    "fn main() {".into(),
                    "\tprintln!(\"<hi> & bye\");".into(),
                    String::new(),
                    "}".into(),
                ],
                lang: Some("rust".into()),
            },
            Block::Note {
                inlines: vec![t("1. 后来查了，数据以年鉴为准。")],
            },
            Block::Rule,
            Block::Heading {
                level: 3,
                inlines: vec![t("第三级")],
                bookmark: None,
            },
            Block::Heading {
                level: 4,
                inlines: vec![t("第四级（不进目录）")],
                bookmark: None,
            },
            Block::Para {
                inlines: vec![
                    t("跳回"),
                    Inline::Ref {
                        to: "sec-lists".into(),
                        inlines: vec![t("列表那一节")],
                    },
                    t("，或者"),
                    Inline::Ref {
                        to: "mid".into(),
                        inlines: vec![t("那个书签")],
                    },
                    t("。邮件："),
                    Inline::Link {
                        url: "mailto:someone@example.invalid".into(),
                        inlines: vec![t("写信")],
                    },
                    t("。"),
                ],
                align: Some(Align::Center),
                bookmark: None,
            },
            Block::PageBreak,
            Block::Heading {
                level: 1,
                inlines: vec![t("新的一页")],
                bookmark: None,
            },
            Block::Para {
                inlines: vec![
                    t("最后一段"),
                    Inline::Footnote {
                        inlines: vec![t("第二条脚注，含 English。")],
                    },
                    t("。"),
                ],
                align: None,
                bookmark: None,
            },
        ],
        look: Look::default(),
    }
}

/// App 交的样子：像 Pomelo 的「柚儿园」（纸色、手写体标题、苹方正文、配色），横向 Letter、页眉页码、标题居中
pub fn neutral_look() -> Look {
    Look {
        fonts: Fonts {
            body: Font {
                latin: "Helvetica Neue".into(),
                east_asia: "PingFang SC".into(),
            },
            heading: Font {
                latin: "Helvetica Neue".into(),
                east_asia: "PingFang SC".into(),
            },
            title: Some(Font {
                latin: "Hannotate SC".into(),
                east_asia: "Hannotate SC".into(),
            }),
            code: "Menlo".into(),
        },
        colors: Colors {
            ink: Some("#2b2a26".into()),
            soft: Some("#6d6a60".into()),
            link: Some("#3a4a8a".into()),
            accent: Some("#555555".into()),
            line: Some("#c9c9c2".into()),
            code: Some("#eeeeea".into()),
            paper: Some("#fbf7ee".into()),
            highlights: BTreeMap::from([("mint".to_string(), "#d8f0e4".to_string())]),
            tints: BTreeMap::from([("mint".to_string(), "#e6f5ee".to_string())]),
        },
        size_pt: 11.0,
        line: 1.4,
        title_align: Align::Center,
        page: Page {
            paper: Paper::Letter,
            landscape: true,
            margins_cm: Margins {
                top: 2.0,
                right: 2.5,
                bottom: 2.0,
                left: 2.5,
            },
        },
        header: Some("示例市青年就业调查 · 见字如面".into()),
        header_on_first_page: false,
        page_numbers: true,
        toc: false,
    }
}
