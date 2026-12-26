//! 生成里的公式（设计稿 §3、§12.2）：中性文档的 `math` 块和行内、Markdown 的 `$…$`、`$$…$$`
//! 写成 Word 公式，`math::list` 读回来对得上；带编号的用 Word 自己的编号写法（公式里 `#` 后面）；Markdown 里写不成的
//! 留成字加提醒，`doc` 里写不成的报 `bad_latex`；不是公式的美元号照旧是字。

use engine_word::create::{self, Created, Options};
use engine_word::equation_numbers as equations;
use engine_word::math::edit::{self, MathOp};
use engine_word::math::{self, Formula};
use engine_word::neutral::{self, Block, Doc, Inline, Row};
use engine_word::package::Package;
use engine_word::read::{Parts, ReadOptions, Reading};
use engine_word::{Document, NS_M, NS_W};

fn make(doc: &Doc) -> Created {
    create::docx(doc, &Options::default()).unwrap()
}

fn formulas(bytes: &[u8]) -> Vec<Formula> {
    math::list(&Document::open(bytes).unwrap()).unwrap()
}

fn read(bytes: &[u8]) -> Reading {
    Document::open(bytes)
        .unwrap()
        .read(&ReadOptions {
            parts: Parts::ALL,
            ..ReadOptions::ALL
        })
        .unwrap()
}

fn same(a: &str, b: &str) -> bool {
    math::tokens(a) == math::tokens(b)
}

fn m(latex: &str) -> Inline {
    Inline::Math {
        latex: latex.into(),
    }
}

fn para(list: Vec<Inline>) -> Block {
    Block::Para {
        inlines: list,
        align: None,
        bookmark: None,
    }
}

fn main_xml(bytes: &[u8]) -> String {
    Package::read(bytes)
        .unwrap()
        .get_str("word/document.xml")
        .unwrap()
}

const GAUSS: &str = r"f(x)=\frac{1}{\sigma\sqrt{2\pi}}e^{-\frac{(x-\mu)^{2}}{2\sigma^{2}}}";

#[test]
fn a_neutral_doc_with_every_kind_of_formula() {
    let doc = Doc {
        blocks: vec![
            Block::Heading {
                level: 1,
                inlines: vec![Inline::text("能量 "), m("E=mc^{2}")],
                bookmark: None,
            },
            para(vec![
                Inline::text("设 "),
                m(r"\alpha+\beta"),
                Inline::text(" 是角。"),
            ]),
            Block::Math {
                latex: GAUSS.into(),
                number: None,
            },
            Block::Math {
                latex: "a^{2}+b^{2}=c^{2}".into(),
                number: Some("(3.1)".into()),
            },
            Block::List {
                ordered: false,
                start: None,
                items: vec![neutral::ListItem {
                    level: 0,
                    inlines: vec![Inline::text("项 "), m("x_{1}")],
                    ordered: None,
                    done: None,
                }],
            },
            Block::Table {
                head: None,
                rows: vec![Row {
                    cells: vec![vec![Inline::text("面积")], vec![m(r"\pi r^{2}")]],
                    bookmark: None,
                }],
            },
            Block::Quote {
                inlines: vec![Inline::text("引 "), m(r"\sqrt{2}")],
                label: None,
                tint: None,
            },
            para(vec![
                Inline::text("脚注里也有"),
                Inline::Footnote {
                    inlines: vec![Inline::text("注 "), m(r"\frac{1}{2}")],
                },
            ]),
        ],
        ..Doc::default()
    };
    let c = make(&doc);
    // 脚注里的也算
    assert_eq!(c.formulas, 8);
    assert!(c.warnings.is_empty());
    let list = formulas(&c.bytes);
    assert_eq!(list.len(), 7, "{list:#?}");
    let latex: Vec<&str> = list.iter().map(|f| f.latex.as_str()).collect();
    for (got, want) in latex.iter().zip([
        "E=mc^{2}",
        r"\alpha+\beta",
        GAUSS,
        r"a^{2}+b^{2}=c^{2} \tag{3.1}",
        "x_{1}",
        r"\pi r^{2}",
        r"\sqrt{2}",
    ]) {
        assert!(same(got, want), "{got} ≠ {want}");
    }
    assert!(!list[1].display);
    assert!(list[2].display && list[2].number.is_none());
    assert!(list[3].display);
    assert_eq!(list[3].number.as_deref(), Some("(3.1)"));
    // 字不算公式：标题、段的纯文字里没有公式的字
    let r = read(&c.bytes);
    assert_eq!(r.paras[0].plain, "能量 ");
    assert_eq!(r.paras[1].plain, "设  是角。");
    // 编号在公式里：段的字是空的
    assert_eq!(r.paras[3].plain, "");
    // 脚注里的公式写进了 footnotes.xml，根上声明了 m
    let notes = Package::read(&c.bytes)
        .unwrap()
        .get_str("word/footnotes.xml")
        .unwrap();
    assert!(notes.contains("<m:oMath>") && notes.contains("xmlns:m="));
    let xml = main_xml(&c.bytes);
    assert_eq!(xml.matches("<m:oMathPara>").count(), 2);
}

/// 带编号的公式是 Word 自己的编号写法：独立公式里一行方程组（带 maxDist），`#` 后面是编号；不写制表位。
/// 全角括号的编号是正文字，半角的是公式里的括号；读回来的编号和写进去的一样
#[test]
fn numbered_formula_is_words_own() {
    for (number, inside) in [("（2.1）", "<m:nor/>"), ("(2.1)", "<m:d>")] {
        let doc = Doc {
            blocks: vec![Block::Math {
                latex: "x+y".into(),
                number: Some(number.into()),
            }],
            ..Doc::default()
        };
        let c = make(&doc);
        let xml = main_xml(&c.bytes);
        assert_eq!(xml.matches("<m:oMathPara>").count(), 1, "{xml}");
        assert!(
            xml.contains(r#"<m:eqArrPr><m:maxDist m:val="1"/>"#),
            "{xml}"
        );
        assert!(xml.contains("#</m:t>") && xml.contains(inside), "{xml}");
        assert!(
            !xml.contains("<w:tabs>") && !xml.contains("<w:tab/>"),
            "{xml}"
        );
        let list = formulas(&c.bytes);
        assert!(list[0].display);
        assert_eq!(list[0].number.as_deref(), Some(number));
        // 按字认编号（`equations::number_of`）认不出这种
        let tree = roxmltree::Document::parse(&xml).unwrap();
        let p = tree
            .descendants()
            .find(|n| {
                n.tag_name().namespace() == Some(NS_W)
                    && n.tag_name().name() == "p"
                    && n.descendants()
                        .any(|d| d.tag_name().namespace() == Some(NS_M))
            })
            .unwrap();
        assert_eq!(equations::number_of(&equations::tokens(p)), None);
    }
}

#[test]
fn markdown_inline_display_and_tag() {
    let md = "# 第三章 $E=mc^2$\n\n勾股定理 $a^2+b^2=c^2$ 很有名。\n\n$$\n\\int_0^1 x\\,dx = \\frac{1}{2} \\tag{3.1}\n$$\n\n$$x^2$$\n\n字中间 $$y=1$$ 也行。\n\n| 量 | 式 |\n|---|---|\n| 圆 | $\\pi r^2$ |\n";
    let (doc, warnings) = neutral::from_markdown_noted(md, &[]);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(doc.blocks.iter().any(|b| matches!(
        b,
        Block::Math { number: Some(n), latex } if n == "(3.1)" && !latex.contains("tag")
    )));
    assert!(
        doc.blocks
            .iter()
            .any(|b| matches!(b, Block::Math { number: None, .. }))
    );
    let c = make(&doc);
    assert_eq!(c.formulas, 6);
    let list = formulas(&c.bytes);
    assert_eq!(list.len(), 6);
    let numbered = list.iter().find(|f| f.number.is_some()).unwrap();
    assert!(numbered.display);
    assert_eq!(numbered.number.as_deref(), Some("(3.1)"));
    assert!(
        same(
            &numbered.latex,
            r"\int_{0}^{1}{x\,dx}=\frac{1}{2} \tag{3.1}"
        ),
        "{}",
        numbered.latex
    );
    // 夹在字中间的 $$…$$ 是行内的
    let mid = list.iter().find(|f| same(&f.latex, "y=1")).unwrap();
    assert!(!mid.display);
    // 标题、表格格子里的行内公式
    let r = read(&c.bytes);
    assert_eq!(r.paras[0].plain, "第三章 ");
    assert!(list.iter().any(|f| same(&f.latex, r"\pi r^{2}")));
}

#[test]
fn tag_star_and_odd_tags() {
    let (doc, _) = neutral::from_markdown_noted("$$x=1 \\tag*{(A.1)}$$\n\n$$y=2 \\tag{foo}$$", &[]);
    let nums: Vec<Option<&str>> = doc
        .blocks
        .iter()
        .map(|b| match b {
            Block::Math { number, .. } => number.as_deref(),
            _ => panic!("{b:?}"),
        })
        .collect();
    // \tag*{X} 原样；排版认不出的编号留在公式里（Word 自己的编号）
    assert_eq!(nums, [Some("(A.1)"), None]);
    let c = make(&doc);
    let list = formulas(&c.bytes);
    assert_eq!(list[0].number.as_deref(), Some("(A.1)"));
    assert_eq!(list[1].number.as_deref(), Some("(foo)"));
}

#[test]
fn bad_latex_in_markdown_stays_text_with_a_warning() {
    let md = "好的 $x+1$，坏的 $x+\\foo$。\n\n$$\\frac{1}{2}\\bar$$";
    let (doc, warnings) = neutral::from_markdown_noted(md, &[]);
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    assert!(warnings[0].contains(r"x+\foo") && warnings[0].contains("LaTeX 写不成公式"));
    assert_eq!(
        neutral::plain(match &doc.blocks[0] {
            Block::Para { inlines, .. } => inlines,
            b => panic!("{b:?}"),
        }),
        "好的 ，坏的 $x+\\foo$。"
    );
    assert_eq!(
        doc.blocks[1],
        para(vec![Inline::text("$$\\frac{1}{2}\\bar$$")])
    );
    // 旧的接口照旧，只是不交提醒
    assert_eq!(neutral::from_markdown(md, &[]), doc);
    let c = make(&doc);
    assert_eq!(c.formulas, 1);
    // 长的 LaTeX 在提醒里截到 30 个字
    let long = format!("${}\\foo$", "x+".repeat(40));
    let (_, w) = neutral::from_markdown_noted(&long, &[]);
    assert!(w[0].contains('…'), "{w:?}");
}

#[test]
fn dollars_that_are_not_formulas_stay_text() {
    for (md, want) in [
        ("价格是 $5 到 $10", "价格是 $5 到 $10"),
        ("$100", "$100"),
        ("a $ b $ c", "a $ b $ c"),
        ("只有数 $12$ 不算", "只有数 $12$ 不算"),
        ("代码 `$x$` 照写", "代码 $x$ 照写"),
    ] {
        let (doc, w) = neutral::from_markdown_noted(md, &[]);
        assert!(w.is_empty());
        let Block::Para { inlines, .. } = &doc.blocks[0] else {
            panic!("{doc:?}")
        };
        assert!(
            !inlines.iter().any(|i| matches!(i, Inline::Math { .. })),
            "{md}: {inlines:?}"
        );
        assert_eq!(neutral::plain(inlines), want, "{md}");
    }
    let (doc, _) = neutral::from_markdown_noted("```\n$x$\n```", &[]);
    assert!(matches!(&doc.blocks[0], Block::Code { lines, .. } if lines == &["$x$"]));
}

#[test]
fn display_math_in_list_and_quote_becomes_inline() {
    let md = "- 项\n\n  $$x^2 \\tag{1.1}$$\n\n> 引\n>\n> $$y$$\n";
    let (doc, w) = neutral::from_markdown_noted(md, &[]);
    assert!(w.is_empty());
    let Block::List { items, .. } = &doc.blocks[0] else {
        panic!("{doc:?}")
    };
    assert!(
        items[0]
            .inlines
            .iter()
            .any(|i| matches!(i, Inline::Math { .. }))
    );
    assert!(neutral::plain(&items[0].inlines).ends_with(" (1.1)"));
    let Block::Quote { inlines, .. } = &doc.blocks[1] else {
        panic!("{doc:?}")
    };
    assert!(inlines.iter().any(|i| matches!(i, Inline::Math { .. })));
    let c = make(&doc);
    assert_eq!(c.formulas, 2);
}

#[test]
fn bad_latex_in_doc_is_an_error() {
    for b in [
        para(vec![m(r"x+\foo")]),
        Block::Math {
            latex: r"\frac{1}{".into(),
            number: None,
        },
    ] {
        let e = create::docx(
            &Doc {
                blocks: vec![b],
                ..Doc::default()
            },
            &Options::default(),
        )
        .unwrap_err();
        assert_eq!(e.kind(), "bad_latex", "{e}");
    }
    // 编号写法不对、number 和 \tag 都写了：bad_doc
    for (latex, number) in [("x", "三点一"), (r"x \tag{1}", "(1)")] {
        let e = create::docx(
            &Doc {
                blocks: vec![Block::Math {
                    latex: latex.into(),
                    number: Some(number.into()),
                }],
                ..Doc::default()
            },
            &Options::default(),
        )
        .unwrap_err();
        assert_eq!(e.kind(), "bad_doc", "{e}");
    }
}

#[test]
fn no_formula_no_math_namespace() {
    let c = make(&neutral::from_markdown("# 题\n\n正文 $5 到 $10。", &[]));
    assert_eq!(c.formulas, 0);
    assert!(!main_xml(&c.bytes).contains("xmlns:m="));
}

#[test]
fn the_result_can_be_edited_by_word_math_edit() {
    let c = make(&neutral::from_markdown(
        "前文。\n\n$$a+b \\tag{1.1}$$\n\n行内 $x$ 一个。",
        &[],
    ));
    let doc = Document::open(&c.bytes).unwrap();
    let list = math::list(&doc).unwrap();
    let out = edit::apply(&doc, &[MathOp::replace(1, "a+b", "a-b")]).unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    let after = formulas(&out.bytes);
    assert_eq!(after.len(), list.len());
    assert!(same(&after[0].latex, r"a-b \tag{1.1}"));
    assert_eq!(after[0].number.as_deref(), Some("(1.1)"));
}

#[cfg(feature = "samples")]
#[test]
fn with_a_template() {
    let tpl = engine_word::samples::build_polish().write().unwrap();
    let doc = neutral::from_markdown("# 一\n\n$$E=mc^2 \\tag{1.1}$$\n\n正文 $x$。", &[]);
    let c = create::docx(
        &doc,
        &Options {
            media: std::collections::BTreeMap::new(),
            template: Some(tpl),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(c.page.from_template);
    let list = formulas(&c.bytes);
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].number.as_deref(), Some("(1.1)"));
}
