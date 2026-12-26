//! 公式写回（设计稿 §12.2）：`math::edit::apply` 在合成样本上的每种改动。
//! 样本：`build_math`（第 2 段一个独立公式，后面每段「名字：公式。」，最后一个 MathType 对象）、
//! `build_extras`（排版的编号公式：同一段的、编号在下一段的、表格排的）。
#![cfg(feature = "samples")]

use engine_word::math::edit::{self, MathApplied, MathOp};
use engine_word::math::{self, Formula};
use engine_word::package::Package;
use engine_word::read::{ReadOptions, Reading};
use engine_word::{Document, Error, samples};

mod common;
use common::main_xml;

fn open(pkg: &Package) -> Document {
    Document::open(&pkg.write().unwrap()).unwrap()
}

fn read(doc: &Document) -> Reading {
    doc.read(&ReadOptions::ALL).unwrap()
}

fn after(out: &MathApplied) -> (Document, Vec<Formula>, Reading) {
    assert!(!out.bytes.is_empty(), "{out:#?}");
    let doc = Document::open(&out.bytes).unwrap();
    let list = math::list(&doc).unwrap();
    let r = read(&doc);
    (doc, list, r)
}

fn same(a: &str, b: &str) -> bool {
    math::tokens(a) == math::tokens(b)
}

/// 第 `para` 段的开头几个字
fn start(r: &Reading, para: usize) -> String {
    r.paras[para - 1].plain.trim().chars().take(6).collect()
}

const GAUSS: &str = r"f(x)=\frac{1}{\sigma\sqrt{2\pi}}e^{-\frac{(x-\mu)^{2}}{2\sigma^{2}}}";

#[test]
fn insert_a_display_formula_after_a_paragraph() {
    let doc = open(&samples::build_math());
    let (before, r) = (math::list(&doc).unwrap(), read(&doc));
    let out = edit::apply(&doc, &[MathOp::display(3, &start(&r, 3), GAUSS, None)]).unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    assert_eq!(out.changed.len(), 1);
    assert!(out.changed[0].display && same(&out.changed[0].latex, GAUSS));
    assert_eq!(out.parts, vec![doc.main_part().to_string()]);
    assert_eq!(out.shifts.len(), 1);
    assert_eq!((out.shifts[0].after, out.shifts[0].by), (3, 1));
    let (new, list, r2) = after(&out);
    assert_eq!(list.len(), before.len() + 1);
    assert_eq!(r2.total, r.total + 1);
    let f = list.iter().find(|f| f.para == 4).unwrap();
    assert!(f.display && f.number.is_none() && f.unsure.is_empty());
    assert!(same(&f.latex, GAUSS), "{}", f.latex);
    assert_eq!(r2.paras[3].plain, "");
    // 独立公式段是 m:oMathPara，照 Word 的写法带 Cambria Math
    let xml = main_xml(&new);
    assert_eq!(xml.matches("<m:oMathPara>").count(), 2);
    assert!(xml.contains(r#"w:ascii="Cambria Math""#));
    // 别的公式一个没变
    for (a, b) in before.iter().zip(list.iter().filter(|f| f.para != 4)) {
        assert_eq!(
            (&a.latex, &a.number, a.display),
            (&b.latex, &b.number, b.display)
        );
    }
}

#[test]
fn numbered_formulas_use_words_own_numbering_and_auto_goes_on() {
    let doc = open(&samples::build_extras());
    let (before, r) = (math::list(&doc).unwrap(), read(&doc));
    // 第 12 段是「公式 （1.4）」；在它后面加两个：auto 接着编成（1.5）、（1.6）
    let first = before.iter().find(|f| f.para == 12).unwrap();
    assert_eq!(first.number.as_deref(), Some("（1.4）"));
    let out = edit::apply(
        &doc,
        &[
            MathOp::display(12, &start(&r, 12), "a^{2}+b^{2}=c^{2}", Some("auto")),
            MathOp::display(
                13,
                &start(&r, 13),
                r"\sum_{i=1}^{n}i=\frac{n(n+1)}{2}",
                Some("auto"),
            ),
        ],
    )
    .unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    let numbers: Vec<_> = out
        .changed
        .iter()
        .map(|c| c.number.clone().unwrap())
        .collect();
    assert_eq!(numbers, vec!["（1.5）", "（1.6）"]);
    let (new, list, r2) = after(&out);
    let a = list.iter().find(|f| f.para == 13).unwrap();
    assert!(a.display && a.number.as_deref() == Some("（1.5）"), "{a:?}");
    let b = list.iter().find(|f| f.para == 15).unwrap();
    assert!(b.display && b.number.as_deref() == Some("（1.6）"), "{b:?}");
    // 编号在公式里（`#` 后面）：段的字是空的；独立公式段带 maxDist，不写制表位
    assert_eq!(r2.paras[12].plain, "");
    assert!(
        same(&a.latex, r"a^{2}+b^{2}=c^{2} \tag*{（1.5）}"),
        "{}",
        a.latex
    );
    let xml = main_xml(&new);
    let old = main_xml(&doc);
    assert_eq!(
        xml.matches(r#"<m:maxDist m:val="1"/>"#).count(),
        old.matches(r#"<m:maxDist m:val="1"/>"#).count() + 2
    );
    assert_eq!(
        xml.matches("<m:oMathPara>").count(),
        old.matches("<m:oMathPara>").count() + 2
    );
    assert_eq!(
        xml.matches(r#"<w:tab w:val="center""#).count(),
        old.matches(r#"<w:tab w:val="center""#).count()
    );
    // 跨了一章的 auto：第 44 段前面隔着一级标题
    let out = edit::apply(
        &doc,
        &[MathOp::display(43, &start(&r, 43), "x=1", Some("auto"))],
    )
    .unwrap();
    if out.changed.is_empty() {
        panic!("{:#?}", out.rejected);
    }
    assert!(out.changed[0].number.is_some());
}

#[test]
fn an_explicit_number_and_a_duplicate_warning() {
    let doc = open(&samples::build_extras());
    let r = read(&doc);
    let out = edit::apply(
        &doc,
        &[MathOp::display(8, &start(&r, 8), "p=mv", Some("（1.1）"))],
    )
    .unwrap();
    assert_eq!(out.changed[0].number.as_deref(), Some("（1.1）"));
    assert!(
        out.warnings.iter().any(|w| w.contains("编号重了")),
        "{:?}",
        out.warnings
    );
    let (_, list, _) = after(&out);
    assert_eq!(
        list.iter()
            .filter(|f| f.number.as_deref() == Some("（1.1）"))
            .count(),
        2
    );
    // 写法不认的编号、行内带编号
    let out = edit::apply(
        &doc,
        &[MathOp::display(8, &start(&r, 8), "p=mv", Some("见式 3"))],
    )
    .unwrap();
    assert!(out.changed.is_empty());
    assert_eq!(out.rejected[0].kind, "bad_range");
}

#[test]
fn inline_formulas_go_where_the_words_say() {
    let doc = open(&samples::build_math());
    let r = read(&doc);
    let k = r
        .paras
        .iter()
        .position(|p| p.plain.starts_with("fraction"))
        .unwrap();
    let para = k + 1;
    let out = edit::apply(
        &doc,
        &[
            MathOp {
                before: Some("fraction".into()),
                ..MathOp::inline(para, "fraction", r"\alpha", None)
            },
            MathOp::inline(para, "fraction", r"\beta", None),
        ],
    )
    .unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    assert!(out.shifts.is_empty());
    let (_, _, r2) = after(&out);
    let p = &r2.paras[k];
    assert_eq!(p.plain, r.paras[k].plain);
    assert_eq!(
        p.math,
        vec![
            r"\alpha".to_string(),
            r"\frac{a}{b}".into(),
            r"\beta".into()
        ]
    );
    // 找不到的字、第几处超了
    let out = edit::apply(
        &doc,
        &[MathOp::inline(para, "fraction", "x", Some("没有的字"))],
    )
    .unwrap();
    assert_eq!(out.rejected[0].kind, "bad_range");
    assert!(out.bytes.is_empty());
    let out = edit::apply(
        &doc,
        &[MathOp {
            occurrence: Some(3),
            ..MathOp::inline(para, "fraction", "x", Some("fraction"))
        }],
    )
    .unwrap();
    assert!(
        out.rejected[0].why.contains("只有 1 处"),
        "{}",
        out.rejected[0].why
    );
}

#[test]
fn inline_in_the_middle_of_a_run_keeps_the_format() {
    let doc = open(&samples::build_polish());
    let r = read(&doc);
    // 找一段有十个字以上、没有不能动的东西的正文
    let p = r
        .paras
        .iter()
        .find(|p| p.fixed.is_none() && p.locked.is_empty() && p.plain.chars().count() > 12)
        .unwrap();
    let words: String = p.plain.chars().skip(3).take(4).collect();
    let out = edit::apply(
        &doc,
        &[MathOp::inline(
            p.para,
            &start(&r, p.para),
            "E=mc^{2}",
            Some(&words),
        )],
    )
    .unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    let (_, _, r2) = after(&out);
    assert_eq!(r2.paras[p.para - 1].plain, p.plain);
    assert_eq!(r2.paras[p.para - 1].math, vec!["E=mc^{2}".to_string()]);
}

#[test]
fn replace_checks_what_is_there() {
    let doc = open(&samples::build_math());
    let before = math::list(&doc).unwrap();
    let frac = before.iter().find(|f| f.latex == r"\frac{a}{b}").unwrap();
    let out = edit::apply(
        &doc,
        &[
            MathOp::replace(frac.index, r"\frac{a}", r"\frac{c}{d+1}"),
            MathOp::replace(1, "y", "z"),
        ],
    )
    .unwrap();
    assert_eq!(out.changed.len(), 1);
    assert_eq!(out.rejected.len(), 1);
    assert_eq!(
        (out.rejected[0].op, out.rejected[0].kind),
        (1, "para_mismatch")
    );
    let (_, list, r2) = after(&out);
    assert_eq!(list.len(), before.len());
    assert!(same(&list[frac.index - 1].latex, r"\frac{c}{d+1}"));
    assert_eq!(list[frac.index - 1].para, frac.para);
    assert_eq!(r2.total, read(&doc).total);
    // 独立公式换了还是独立的
    let out = edit::apply(&doc, &[MathOp::replace(1, "x", r"\int_{0}^{1}x^{2}\,dx")]).unwrap();
    let (_, list, _) = after(&out);
    assert!(list[0].display && list[0].latex.contains(r"\int"));
    // 嵌入对象不能改
    let ole = before.last().unwrap();
    let out = edit::apply(&doc, &[MathOp::replace(ole.index, "x", "y")]).unwrap();
    assert_eq!(out.rejected[0].kind, "not_editable");
}

#[test]
fn delete_inline_display_and_numbered() {
    let doc = open(&samples::build_math());
    let (before, r) = (math::list(&doc).unwrap(), read(&doc));
    let frac = before.iter().find(|f| f.latex == r"\frac{a}{b}").unwrap();
    let out = edit::apply(
        &doc,
        &[
            MathOp::delete(frac.index, r"\frac{a}{b}"),
            MathOp::delete(1, "x"),
        ],
    )
    .unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    let (_, list, r2) = after(&out);
    assert_eq!(list.len(), before.len() - 2);
    // 独立公式整段删，行内的只去掉公式
    assert_eq!(r2.total, r.total - 1);
    assert_eq!((out.shifts[0].after, out.shifts[0].by), (2, -1));
    let p = r2
        .paras
        .iter()
        .find(|p| p.plain.starts_with("fraction"))
        .unwrap();
    assert!(p.math.is_empty());

    // 带编号的：同一段的连编号删；编号在下一段的两段一起删；表格排的拒绝
    let doc = open(&samples::build_extras());
    let (before, r) = (math::list(&doc).unwrap(), read(&doc));
    let f = |para: usize| before.iter().find(|f| f.para == para).unwrap();
    let out = edit::apply(
        &doc,
        &[
            MathOp::delete(f(9).index, &f(9).latex),
            MathOp::delete(f(44).index, &f(44).latex),
            MathOp::delete(f(47).index, &f(47).latex),
        ],
    )
    .unwrap();
    assert_eq!(out.changed.len(), 2, "{:#?}", out.rejected);
    assert_eq!(out.rejected[0].kind, "not_editable");
    assert!(out.rejected[0].why.contains("表格排的"));
    let (_, list, r2) = after(&out);
    assert_eq!(r2.total, r.total - 3);
    assert!(!list.iter().any(|f| f.number.as_deref() == Some("（1.1）")));
    assert!(!list.iter().any(|f| f.number.as_deref() == Some("（2.1）")));
    assert!(out.warnings.iter().any(|w| w.contains("没有顺延")));
}

#[test]
fn a_bookmarked_formula_paragraph_stays_as_an_empty_one() {
    let mut pkg = samples::build_math();
    let xml = pkg.get_str("word/document.xml").unwrap();
    let at = xml.find("<m:oMathPara>").unwrap();
    let marked = format!(
        r#"{}<w:bookmarkStart w:id="77" w:name="eq_one"/><w:bookmarkEnd w:id="77"/>{}"#,
        &xml[..at],
        &xml[at..]
    );
    pkg.set("word/document.xml", marked.into_bytes());
    let doc = open(&pkg);
    let r = read(&doc);
    let out = edit::apply(&doc, &[MathOp::delete(1, "x")]).unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    assert!(out.shifts.is_empty());
    let (new, list, r2) = after(&out);
    assert_eq!(r2.total, r.total);
    assert_eq!(list.len(), math::list(&doc).unwrap().len() - 1);
    assert!(main_xml(&new).contains(r#"w:name="eq_one""#));
}

#[test]
fn change_numbers_in_all_three_layouts() {
    let doc = open(&samples::build_extras());
    let before = math::list(&doc).unwrap();
    let f = |para: usize| before.iter().find(|f| f.para == para).unwrap();
    let out = edit::apply(
        &doc,
        &[
            MathOp::renumber(f(9).index, &f(9).latex, "（1.2）"),
            MathOp::renumber(f(44).index, &f(44).latex, "（2.5）"),
            MathOp::renumber(f(47).index, &f(47).latex, "(2.6)"),
            MathOp::renumber(f(13).index, &f(13).latex, "（9.9）"),
        ],
    )
    .unwrap();
    assert_eq!(out.changed.len(), 3, "{:#?}", out.rejected);
    assert_eq!(out.rejected[0].kind, "not_editable");
    let (_, list, r2) = after(&out);
    assert_eq!(r2.total, read(&doc).total);
    let n = |para: usize| list.iter().find(|f| f.para == para).unwrap().number.clone();
    assert_eq!(n(9).as_deref(), Some("（1.2）"));
    assert_eq!(n(44).as_deref(), Some("（2.5）"));
    assert_eq!(n(47).as_deref(), Some("(2.6)"));
    // 公式本身没变
    for (a, b) in before.iter().zip(&list) {
        assert_eq!(a.latex, b.latex);
    }
}

#[test]
fn bad_latex_and_clashes() {
    let doc = open(&samples::build_math());
    let r = read(&doc);
    let out = edit::apply(
        &doc,
        &[
            MathOp::display(3, &start(&r, 3), r"\frac{a}{b} + \nosuchcommand{x}", None),
            MathOp::display(3, &start(&r, 3), r"\frac{a}{", None),
        ],
    )
    .unwrap();
    assert!(out.changed.is_empty() && out.bytes.is_empty());
    assert!(
        out.rejected.iter().all(|x| x.kind == "bad_latex"),
        "{:#?}",
        out.rejected
    );
    assert!(
        out.rejected[0].why.contains(r"\nosuchcommand"),
        "{}",
        out.rejected[0].why
    );
    // 开头对不上、没有这一段
    let out = edit::apply(&doc, &[MathOp::display(3, "不是这个开头", "x", None)]).unwrap();
    assert_eq!(out.rejected[0].kind, "para_mismatch");
    let out = edit::apply(&doc, &[MathOp::display(9999, "x", "x", None)]).unwrap();
    assert_eq!(out.rejected[0].kind, "bad_range");
    let out = edit::apply(&doc, &[MathOp::delete(9999, "x")]).unwrap();
    assert_eq!(out.rejected[0].kind, "bad_range");
    // 同一个公式两处改动：整次拒绝
    let e = edit::apply(
        &doc,
        &[MathOp::delete(1, "x"), MathOp::replace(1, "x", "y")],
    )
    .unwrap_err();
    assert!(matches!(e, Error::BadRange(_)), "{e:?}");
    // 行内插进要删的那一段：整次拒绝
    let e = edit::apply(
        &doc,
        &[MathOp::delete(1, "x"), MathOp::inline(2, "", "y", None)],
    );
    assert!(e.is_err() || e.unwrap().changed.len() < 2);
}

#[test]
fn a_document_without_the_math_prefix_still_gets_valid_xml() {
    // 自己生成的文档根上没声明 xmlns:m：公式元素自己声明
    let created = engine_word::create::docx(
        &engine_word::neutral::from_markdown("# 标题\n\n第一段正文，用来放公式。\n", &[]),
        &engine_word::create::Options::default(),
    )
    .unwrap();
    let doc = Document::open(&created.bytes).unwrap();
    let r = read(&doc);
    let k = r
        .paras
        .iter()
        .position(|p| p.plain.starts_with("第一段"))
        .unwrap();
    let out = edit::apply(
        &doc,
        &[
            MathOp::display(k + 1, "第一段", GAUSS, Some("（1）")),
            MathOp::inline(k + 1, "第一段", r"\alpha+\beta", Some("正文")),
        ],
    )
    .unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    let (_, list, _) = after(&out);
    assert_eq!(list.len(), 2);
    assert_eq!(list[1].number.as_deref(), Some("（1）"));
}

#[test]
fn a_new_number_keeps_the_spaces_next_to_it() {
    let mut pkg = samples::build_extras();
    let xml = pkg.get_str("word/document.xml").unwrap();
    let old = r#"<w:t xml:space="preserve"> （2.1）</w:t>"#;
    assert!(xml.contains(old), "{xml}");
    let xml = xml.replacen(old, r#"<w:t xml:space = 'default'> （2.1）</w:t>"#, 1);
    pkg.set("word/document.xml", xml.into_bytes());
    let doc = open(&pkg);
    let list = math::list(&doc).unwrap();
    let f = list.iter().find(|f| f.para == 44).unwrap();
    let out = edit::apply(&doc, &[MathOp::renumber(f.index, &f.latex, "（2.5）")]).unwrap();
    let (new, ..) = after(&out);
    let xml = common::main_xml(&new);
    assert!(
        xml.contains(r#"<w:t xml:space = "preserve"> （2.5）</w:t>"#),
        "{xml}"
    );
}

// ---------- 审核提的几条 ----------

/// 数学样本的 document.xml 改一改再打开
fn patched(f: impl FnOnce(String) -> String) -> Document {
    let mut pkg = samples::build_math();
    let xml = pkg.get_str("word/document.xml").unwrap();
    pkg.set("word/document.xml", f(xml).into_bytes());
    open(&pkg)
}

fn formula(latex: &str) -> String {
    format!("<m:oMath><m:r><m:t>{latex}</m:t></m:r></m:oMath>")
}

const FIRST: &str = r#"<w:p><w:r><w:t xml:space="preserve">italic</w:t></w:r></w:p>"#;
const SECOND_OPEN: &str = "<w:p><m:oMathPara>";

#[test]
fn a_text_box_with_its_compat_copy_is_left_alone_and_does_not_break_the_check() {
    // Word 2010 起的文本框：Choice 和 Fallback 里各一份，都有公式
    let inner = format!("<w:txbxContent><w:p>{}</w:p></w:txbxContent>", formula("q"));
    let boxed = format!(
        r#"<w:p><w:r><w:t xml:space="preserve">italic</w:t></w:r><w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><wp:inline><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:txbx>{inner}</wps:txbx></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></mc:Choice><mc:Fallback><w:pict><v:shape xmlns:v="urn:schemas-microsoft-com:vml"><v:textbox>{inner}</v:textbox></v:shape></w:pict></mc:Fallback></mc:AlternateContent></w:r></w:p>"#
    );
    let doc = patched(|x| x.replacen(FIRST, &boxed, 1));
    let (before, r) = (math::list(&doc).unwrap(), read(&doc));
    let q = before.iter().find(|f| f.latex == "q").unwrap();
    let frac = r
        .paras
        .iter()
        .find(|p| p.plain.starts_with("fraction"))
        .unwrap();
    // 别处照常能改（兼容副本里的公式不列、不比）
    let out = edit::apply(&doc, &[MathOp::display(frac.para, "fraction", "a+b", None)]).unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    let (_, list, _) = after(&out);
    assert_eq!(list.len(), before.len() + 1);
    // 文本框里的不换、不删，文本框里的段不插
    for op in [
        MathOp::replace(q.index, "q", "z"),
        MathOp::delete(q.index, "q"),
        MathOp::inline(q.para, "", "z", None),
    ] {
        let out = edit::apply(&doc, &[op]).unwrap();
        assert!(out.bytes.is_empty());
        assert_eq!(out.rejected[0].kind, "not_editable", "{:#?}", out.rejected);
        assert!(
            out.rejected[0].why.contains("文本框"),
            "{}",
            out.rejected[0].why
        );
    }
}

#[test]
fn content_controls_and_revisions_are_left_alone() {
    // 独立公式段包在内容控件里
    let doc = patched(|x| {
        let at = x.find(SECOND_OPEN).unwrap();
        let end = at + x[at..].find("</w:p>").unwrap() + 6;
        format!(
            "{}<w:sdt><w:sdtContent>{}</w:sdtContent></w:sdt>{}",
            &x[..at],
            &x[at..end],
            &x[end..]
        )
    });
    for op in [MathOp::delete(1, "x"), MathOp::replace(1, "x", "y")] {
        let out = edit::apply(&doc, &[op]).unwrap();
        assert_eq!(out.rejected[0].kind, "not_editable", "{:#?}", out.rejected);
        assert!(
            out.rejected[0].why.contains("内容控件"),
            "{}",
            out.rejected[0].why
        );
    }
    // 段里有修订（带公式的段「读」只标「公式」）：不往里插、后面不加段；整段不删
    let doc = patched(|x| {
        x.replacen(
            r#"<w:r><w:t xml:space="preserve">fraction：</w:t></w:r>"#,
            r#"<w:ins w:id="901" w:author="甲" w:date="2026-01-01T00:00:00Z"><w:r><w:t xml:space="preserve">fraction：</w:t></w:r></w:ins>"#,
            1,
        )
    });
    let r = read(&doc);
    let para = r
        .paras
        .iter()
        .find(|p| p.plain.starts_with("fraction"))
        .unwrap()
        .para;
    for op in [
        MathOp::inline(para, "fraction", "z", Some("fraction")),
        MathOp::inline(para, "fraction", "z", None),
        MathOp::display(para, "fraction", "z", None),
    ] {
        let out = edit::apply(&doc, &[op]).unwrap();
        assert_eq!(out.rejected[0].kind, "not_editable", "{:#?}", out.rejected);
        assert!(
            out.rejected[0].why.contains("修订"),
            "{}",
            out.rejected[0].why
        );
    }
    // 公式自己在修订里、公式里面有修订：不换
    let doc = patched(|x| {
        x.replacen(
            SECOND_OPEN,
            &format!(
                r#"<w:p><w:ins w:id="902" w:author="甲" w:date="2026-01-01T00:00:00Z">{}</w:ins></w:p><w:p><m:oMath><m:r><w:rPr><w:ins w:id="903" w:author="甲" w:date="2026-01-01T00:00:00Z"/></w:rPr><m:t>h</m:t></m:r></m:oMath></w:p>{SECOND_OPEN}"#,
                formula("g")
            ),
            1,
        )
    });
    let list = math::list(&doc).unwrap();
    for name in ["g", "h"] {
        let f = list.iter().find(|f| f.latex == name).unwrap();
        for op in [
            MathOp::replace(f.index, name, "y"),
            MathOp::delete(f.index, name),
        ] {
            let out = edit::apply(&doc, &[op]).unwrap();
            assert_eq!(
                out.rejected[0].kind, "not_editable",
                "{name}: {:#?}",
                out.rejected
            );
            assert!(
                out.rejected[0].why.contains("修订"),
                "{}",
                out.rejected[0].why
            );
        }
    }
}

#[test]
fn a_number_in_the_next_table_cell_is_not_deleted_with_the_formula() {
    // 段落标记隐藏的公式段，后面紧跟一张表格，第一格只有「(1)」
    let doc = patched(|x| {
        x.replacen(
            SECOND_OPEN,
            &format!(
                "<w:p><w:pPr><w:rPr><w:vanish/><w:specVanish/></w:rPr></w:pPr>{}</w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>(1)</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>甲</w:t></w:r></w:p></w:tc></w:tr></w:tbl>{SECOND_OPEN}",
                formula("k")
            ),
            1,
        )
    });
    let r = read(&doc);
    let f = math::list(&doc)
        .unwrap()
        .into_iter()
        .find(|f| f.latex == "k")
        .unwrap();
    let out = edit::apply(&doc, &[MathOp::delete(f.index, "k")]).unwrap();
    if out.changed.is_empty() {
        assert_eq!(out.rejected[0].kind, "not_editable");
        assert!(
            out.rejected[0].why.contains("不挨着"),
            "{}",
            out.rejected[0].why
        );
    } else {
        // 没把它当编号：只删公式段，格子里的字还在
        let (_, _, r2) = after(&out);
        assert_eq!(r2.total, r.total - 1);
        assert!(r2.paras.iter().any(|p| p.plain == "(1)"));
    }
}

#[test]
fn after_a_section_break_the_new_paragraph_uses_the_next_section_and_says_so() {
    // 第 1 段带分节符（横向的一节），正文最后的一节是纵向 A4、页边距 1440
    let doc = patched(|x| {
        x.replacen(
            FIRST,
            r#"<w:p><w:pPr><w:sectPr><w:pgSz w:w="16838" w:h="11906" w:orient="landscape"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:pPr><w:r><w:t xml:space="preserve">italic</w:t></w:r></w:p>"#,
            1,
        )
    });
    let out = edit::apply(&doc, &[MathOp::display(1, "italic", "a=b", Some("（1）"))]).unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    assert!(
        out.warnings.iter().any(|w| w.contains("分节符")),
        "{:?}",
        out.warnings
    );
    let (new, _, _) = after(&out);
    let xml = main_xml(&new);
    // 编号在公式里，不写制表位
    assert!(!xml.contains("<w:tabs>"), "{xml}");
    assert!(xml.contains(r#"<m:maxDist m:val="1"/>"#), "{xml}");
    assert_eq!(xml.matches("<w:sectPr>").count(), 2);
}

#[test]
fn the_end_of_a_paragraph_is_after_everything_in_it() {
    let doc = patched(|x| {
        x.replacen(
            FIRST,
            &format!(
                r#"<w:p><w:r><w:t xml:space="preserve">速度为 </w:t></w:r>{}</w:p>"#,
                formula("v")
            ),
            1,
        )
    });
    // 段末：在段尾原有的公式后面；after 那几个字：贴着字，在原有的公式前面
    let out = edit::apply(&doc, &[MathOp::inline(1, "速度为", "t", None)]).unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    assert_eq!(
        after(&out).2.paras[0].math,
        vec!["v".to_string(), "t".into()]
    );
    let out = edit::apply(&doc, &[MathOp::inline(1, "速度为", "t", Some("速度为 "))]).unwrap();
    assert_eq!(
        after(&out).2.paras[0].math,
        vec!["t".to_string(), "v".into()]
    );
    // 两处一起：字后面的、段末的各归各位
    let out = edit::apply(
        &doc,
        &[
            MathOp::inline(1, "速度为", "s", None),
            MathOp::inline(1, "速度为", "t", Some("速度为 ")),
        ],
    )
    .unwrap();
    assert_eq!(
        after(&out).2.paras[0].math,
        vec!["t".to_string(), "v".into(), "s".into()]
    );
}

#[test]
fn auto_follows_what_this_batch_deletes_and_renumbers() {
    let doc = open(&samples::build_extras());
    let (before, r) = (math::list(&doc).unwrap(), read(&doc));
    let f = |para: usize| before.iter().find(|f| f.para == para).unwrap();
    // （1.4）删了：接着 (1.3) 编
    let out = edit::apply(
        &doc,
        &[
            MathOp::delete(f(12).index, &f(12).latex),
            MathOp::display(13, &start(&r, 13), "p=q", Some("auto")),
        ],
    )
    .unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    assert_eq!(out.changed[1].number.as_deref(), Some("(1.4)"));
    // （1.4）改成（3.1）：接着编成（3.2）
    let out = edit::apply(
        &doc,
        &[
            MathOp::renumber(f(12).index, &f(12).latex, "（3.1）"),
            MathOp::display(13, &start(&r, 13), "p=q", Some("auto")),
        ],
    )
    .unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    assert_eq!(out.changed[1].number.as_deref(), Some("（3.2）"));
}

#[test]
fn tags_and_text_numbers_do_not_double_up() {
    let doc = open(&samples::build_extras());
    let before = math::list(&doc).unwrap();
    let f = before.iter().find(|f| f.para == 9).unwrap();
    // 编号是公式外面的字：新的 LaTeX 里不能再写 \tag
    let out = edit::apply(
        &doc,
        &[MathOp::replace(f.index, &f.latex, r"a=b \tag{1.2}")],
    )
    .unwrap();
    assert_eq!(out.rejected[0].kind, "bad_range", "{:#?}", out.rejected);
    assert!(out.rejected[0].why.contains(r"\tag"));
    // 编号写在公式里的：换的时候带着 \[ \] 也照旧留住编号
    let r = read(&doc);
    let out = edit::apply(
        &doc,
        &[MathOp::display(8, &start(&r, 8), r"a=b \tag{7.1}", None)],
    )
    .unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    let (tagged, list, _) = after(&out);
    let g = list.iter().find(|f| f.para == 9).unwrap();
    assert_eq!(g.number.as_deref(), Some("(7.1)"), "{g:?}");
    let out = edit::apply(&tagged, &[MathOp::replace(g.index, "a=b", r"\[ c=d \]")]).unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    let (_, list, _) = after(&out);
    let g = list.iter().find(|f| f.para == 9).unwrap();
    assert!(
        same(&g.latex, r"c=d \tag{7.1}") || g.number.as_deref() == Some("(7.1)"),
        "{g:?}"
    );
    assert!(g.latex.contains("c=d"));
}

#[test]
fn display_formula_paragraphs_take_no_inline_formulas() {
    // 再插一个就不成一条编号公式了：同一段的、编号在下一段的两段、只有公式的段
    let doc = open(&samples::build_extras());
    let r = read(&doc);
    for para in [9, 44, 45] {
        let out = edit::apply(&doc, &[MathOp::inline(para, &start(&r, para), "t", None)]).unwrap();
        assert!(out.bytes.is_empty(), "第 {para} 段");
        assert_eq!(out.rejected[0].kind, "not_editable", "{:#?}", out.rejected);
        assert!(
            out.rejected[0].why.contains("独立公式"),
            "{}",
            out.rejected[0].why
        );
    }
    let doc = open(&samples::build_math());
    let out = edit::apply(&doc, &[MathOp::inline(2, "", "t", None)]).unwrap();
    assert_eq!(out.rejected[0].kind, "not_editable", "{:#?}", out.rejected);
    // 有字的段不写开头：不放行
    let out = edit::apply(&doc, &[MathOp::inline(9, "", "t", None)]).unwrap();
    assert_eq!(out.rejected[0].kind, "para_mismatch", "{:#?}", out.rejected);
}

#[test]
fn numbers_that_only_look_alike_are_not_called_duplicates() {
    let doc = open(&samples::build_math());
    let r = read(&doc);
    let out = edit::apply(
        &doc,
        &[
            MathOp::display(3, &start(&r, 3), "a", Some("（1.12）")),
            MathOp::display(4, &start(&r, 4), "b", Some("（11.2）")),
        ],
    )
    .unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    assert!(
        !out.warnings.iter().any(|w| w.contains("编号重了")),
        "{:?}",
        out.warnings
    );
    // 全角半角的括号算同一个编号
    let out = edit::apply(
        &doc,
        &[
            MathOp::display(3, &start(&r, 3), "a", Some("（1.2）")),
            MathOp::display(4, &start(&r, 4), "b", Some("(1.2)")),
        ],
    )
    .unwrap();
    assert!(
        out.warnings.iter().any(|w| w.contains("编号重了")),
        "{:?}",
        out.warnings
    );
}

#[test]
fn the_last_paragraph_after_a_table_stays_as_an_empty_one() {
    let doc = patched(|x| {
        let at = x.rfind("<w:sectPr>").unwrap();
        format!(
            "{}<w:tbl><w:tr><w:tc><w:p><w:r><w:t>格</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><m:oMathPara>{}</m:oMathPara></w:p>{}",
            &x[..at],
            formula("z"),
            &x[at..]
        )
    });
    let r = read(&doc);
    let f = math::list(&doc)
        .unwrap()
        .into_iter()
        .find(|f| f.latex == "z")
        .unwrap();
    let out = edit::apply(&doc, &[MathOp::delete(f.index, "z")]).unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    assert!(out.shifts.is_empty());
    let (new, list, r2) = after(&out);
    assert_eq!(r2.total, r.total);
    assert!(!list.iter().any(|f| f.latex == "z"));
    assert!(main_xml(&new).contains("</w:tbl><w:p></w:p><w:sectPr>"));
}

#[test]
fn an_empty_shell_is_not_a_formula() {
    let doc = open(&samples::build_math());
    for latex in ["$$", "$ $", r"\[ \]"] {
        let e = edit::apply(&doc, &[MathOp::display(3, "roman", latex, None)]).unwrap_err();
        assert!(matches!(e, Error::BadRange(_)), "{latex}: {e:?}");
    }
}

// ---------- 编号写在公式里 ----------

/// 公式里的编号（`#` 后面）能直接改：只换编号那一截，公式别的不动；半角的写成公式里的括号，全角的是正文字
#[test]
fn numbers_inside_the_formula_can_be_changed() {
    let doc = open(&samples::build_math());
    let r = read(&doc);
    let out = edit::apply(
        &doc,
        &[
            MathOp::display(3, &start(&r, 3), r"\frac{a}{b}=c", Some("(2.1)")),
            MathOp::display(4, &start(&r, 4), r"x+y", Some("（2.2）")),
        ],
    )
    .unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    let (tagged, list, _) = after(&out);
    let f1 = list
        .iter()
        .find(|f| f.number.as_deref() == Some("(2.1)"))
        .unwrap();
    let f2 = list
        .iter()
        .find(|f| f.number.as_deref() == Some("（2.2）"))
        .unwrap();
    assert!(same(&f1.latex, r"\frac{a}{b}=c \tag{2.1}"), "{}", f1.latex);
    let out = edit::apply(
        &tagged,
        &[
            MathOp::renumber(f1.index, &f1.latex, "（3.1）"),
            MathOp::renumber(f2.index, &f2.latex, "(3.2)"),
        ],
    )
    .unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    assert_eq!(out.changed[0].number.as_deref(), Some("（3.1）"));
    assert!(same(&out.changed[0].latex, r"\frac{a}{b}=c \tag*{（3.1）}"));
    let (new, list2, r2) = after(&out);
    let g1 = list2.iter().find(|f| f.index == f1.index).unwrap();
    let g2 = list2.iter().find(|f| f.index == f2.index).unwrap();
    assert_eq!(g1.number.as_deref(), Some("（3.1）"));
    assert_eq!(g2.number.as_deref(), Some("(3.2)"));
    assert!(
        same(&g1.latex, r"\frac{a}{b}=c \tag*{（3.1）}"),
        "{}",
        g1.latex
    );
    assert!(same(&g2.latex, r"x+y \tag{3.2}"), "{}", g2.latex);
    assert_eq!(r2.total, read(&tagged).total);
    // 公式本身（分数那一截）的字节没动
    let frac = |x: &str| {
        let a = x.find("<m:f>").unwrap();
        x[a..a + x[a..].find("</m:f>").unwrap()].to_string()
    };
    assert_eq!(frac(&main_xml(&new)), frac(&main_xml(&tagged)));
}

/// Word 自己写的编号：`#` 和编号在同一个字里（「x=1#(2)」）也能改；几行各带编号的拒绝
#[test]
fn word_written_numbers_inside_the_formula() {
    let row = |t: &str| format!("<m:e><m:r><m:t>{t}</m:t></m:r></m:e>");
    let para = |rows: &str| {
        format!(
            r#"<w:p><m:oMathPara><m:oMath><m:eqArr><m:eqArrPr><m:maxDist m:val="1"/></m:eqArrPr>{rows}</m:eqArr></m:oMath></m:oMathPara></w:p>"#
        )
    };
    let one = para(&row("x=1#(2)"));
    let two = para(&format!("{}{}", row("a=1#(3)"), row("b=2#(4)")));
    let doc = patched(|x| x.replacen(FIRST, &format!("{one}{two}"), 1));
    let list = math::list(&doc).unwrap();
    let f = &list[0];
    assert_eq!(f.number.as_deref(), Some("(2)"), "{f:?}");
    let g = &list[1];
    let out = edit::apply(
        &doc,
        &[
            MathOp::renumber(f.index, &f.latex, "(5)"),
            MathOp::renumber(g.index, &g.latex, "(6)"),
        ],
    )
    .unwrap();
    assert_eq!(out.changed.len(), 1, "{:#?}", out.rejected);
    assert_eq!(out.rejected[0].kind, "not_editable");
    // 几行各带编号的读成 `\qquad (X)`，不算一个编号
    assert!(g.number.is_none(), "{g:?}");
    let (new, list, _) = after(&out);
    assert_eq!(list[0].number.as_deref(), Some("(5)"));
    assert!(same(&list[0].latex, r"x=1 \tag{5}"), "{}", list[0].latex);
    assert!(main_xml(&new).contains("<m:t>x=1#</m:t>"));
}

/// 换掉带编号的公式：写在公式里的编号照旧带上；排版那三种排法的换完还是原来的排法（段里的字、编号都不动）
#[test]
fn replace_keeps_the_numbering_layout() {
    let doc = open(&samples::build_extras());
    let before = math::list(&doc).unwrap();
    let f = before.iter().find(|f| f.para == 9).unwrap();
    let r = read(&doc);
    let out = edit::apply(&doc, &[MathOp::replace(f.index, &f.latex, "p=mv")]).unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    let (_, list, r2) = after(&out);
    let g = list.iter().find(|g| g.para == 9).unwrap();
    assert_eq!(g.number, f.number);
    assert!(same(&g.latex, "p=mv"), "{}", g.latex);
    assert_eq!(r2.paras[8].plain, r.paras[8].plain);
}

/// 删 `#` 编号的独立公式：整段删
#[test]
fn deleting_a_formula_numbered_inside_removes_the_paragraph() {
    let doc = open(&samples::build_math());
    let r = read(&doc);
    let out = edit::apply(
        &doc,
        &[MathOp::display(3, &start(&r, 3), "x=1", Some("(1)"))],
    )
    .unwrap();
    let (tagged, list, r1) = after(&out);
    let f = list.iter().find(|f| f.number.is_some()).unwrap();
    let out = edit::apply(&tagged, &[MathOp::delete(f.index, "x=1")]).unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    let (_, list2, r2) = after(&out);
    assert_eq!(r2.total, r1.total - 1);
    assert_eq!(list2.len(), list.len() - 1);
    assert!(
        out.warnings.iter().any(|w| w.contains("(1)")),
        "{:?}",
        out.warnings
    );
}

// ---------- 编号是 SEQ 域的公式 ----------

/// 删一个编号是 SEQ 域的公式：后面的编号引擎重算，不再提醒没顺延
#[test]
fn deleting_a_seq_numbered_formula_renumbers_the_rest() {
    // build_extras 第 9 段的编号换成「（{SEQ 式}）」，后面再抄一段，存着的结果是 2
    let mut pkg = samples::build_extras();
    let xml = pkg.get_str("word/document.xml").unwrap();
    let old = r#"<w:r><w:t xml:space="preserve">                    （1.1）</w:t></w:r>"#;
    let at = xml.find(old).unwrap();
    let start = xml[..at].rfind("<w:p>").unwrap();
    let end = at + xml[at..].find("</w:p>").unwrap() + "</w:p>".len();
    let num = |n: u32| {
        format!(
            r#"<w:r><w:t xml:space="preserve">                    （</w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> SEQ 式 \* ARABIC </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>{n}</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t>）</w:t></w:r>"#
        )
    };
    let para = &xml[start..end];
    let two = format!(
        "{}{}",
        para.replace(old, &num(1)),
        para.replace(old, &num(2))
    );
    let xml = format!("{}{two}{}", &xml[..start], &xml[end..]);
    pkg.set("word/document.xml", xml.into_bytes());
    let doc = open(&pkg);
    let before = math::list(&doc).unwrap();
    let f = before.iter().find(|f| f.para == 9).unwrap();
    assert_eq!(f.number.as_deref(), Some("（1）"), "{f:?}");
    let out = edit::apply(&doc, &[MathOp::delete(f.index, &f.latex)]).unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    let (_, list, _) = after(&out);
    let g = list.iter().find(|f| f.para == 9).unwrap();
    assert_eq!(g.number.as_deref(), Some("（1）"), "{g:?}");
    // 全文一起重算：样本第 10 段「SEQ 公式」存着的 1.2 也改成 Word 会显示的 1
    let got: Vec<(Option<usize>, &str, &str)> = out
        .fields
        .iter()
        .map(|c| (c.para, c.before.as_str(), c.after.as_str()))
        .collect();
    assert_eq!(got, vec![(Some(9), "2", "1"), (Some(10), "1.2", "1")]);
    assert!(
        out.warnings
            .iter()
            .any(|w| w.starts_with("后面的编号和引用都已改好")),
        "{:?}",
        out.warnings
    );
    assert!(
        !out.warnings.iter().any(|w| w.contains("没有顺延")),
        "{:?}",
        out.warnings
    );
}

#[test]
fn seq_in_native_tag() {
    let doc = open(&samples::build_math());
    let ops: Vec<MathOp> = serde_json::from_value(serde_json::json!([
        {"op":"insert","para":1,"starts_with":"italic","latex":"x","number":"auto","number_mode":"seq"},
        {"op":"insert","para":1,"starts_with":"italic","latex":"y","number":"(3)"},
        {"op":"insert","para":1,"starts_with":"italic","latex":"z","number":"auto","number_mode":"seq"}
    ])).unwrap();
    let out = edit::apply(&doc, &ops).unwrap();
    let (d, list, _) = after(&out);
    assert_eq!(list[0].number.as_deref(), Some("(1)"));
    assert_eq!(list[2].number.as_deref(), Some("(4)"));
    assert!(!list[0].latex.contains("SEQ"));
    let refs: Vec<engine_word::refs::RefOp> = serde_json::from_value(serde_json::json!([
        {"op":"add_cross_ref","para":1,"starts_with":"italic","to":{"math":3}},
        {"op":"add_cross_ref","para":1,"starts_with":"italic","to":{"math":3},"show":"number"}
    ]))
    .unwrap();
    let linked = engine_word::refs::apply(&d, &refs, &engine_core::Cancel::new()).unwrap();
    assert!(linked.rejected.is_empty(), "{linked:#?}");
    let linked_doc = Document::open(&linked.bytes).unwrap();
    let numbered = edit::apply(&linked_doc, &[MathOp::renumber(3, "z", "(6)")]).unwrap();
    let (renumbered, _, _) = after(&numbered);
    let changed = main_xml(&renumbered);
    assert!(changed.contains("<m:t>(6)</m:t>"));
    let replaced = edit::apply(&renumbered, &[MathOp::replace(3, "z", "a+b")]).unwrap();
    let (new, _, _) = after(&replaced);
    assert!(main_xml(&new).contains(r"SEQ Equation \r 6"));
    let blocked = edit::apply(&new, &[MathOp::delete(3, "a")]).unwrap();
    assert!(!blocked.rejected.is_empty());
    let listed = math::list(&Document::open(&linked.bytes).unwrap()).unwrap();
    assert_eq!(listed[2].number_mode, Some("seq"));
    assert_eq!(listed[2].bookmarks.len(), 2);
    let raw = main_xml(&Document::open(&linked.bytes).unwrap());
    assert!(raw.contains(" REF _Ref"));
    assert!(raw.contains("<m:t>(4)</m:t>"));
    let stale = raw
        .replace("<m:t>(4)</m:t>", "<m:t>(0)</m:t>")
        .replace("<m:t>4</m:t>", "<m:t>8</m:t>");
    let mut pkg = Document::open(&linked.bytes).unwrap().package().clone();
    pkg.set(d.main_part(), stale.into_bytes());
    let fresh = engine_word::fields::refresh(&open(&pkg)).unwrap();
    assert!(fresh.changes.len() >= 2, "{fresh:?}");
    let failed = engine_word::fields::refresh_tampered(&open(&pkg), |pkg| {
        let s = pkg
            .get_str("word/document.xml")
            .unwrap()
            .replace("SEQ Equation", "SEQ Other");
        pkg.set("word/document.xml", s.into_bytes());
    });
    assert!(matches!(failed, Err(Error::VerifyFailed(_))));
    let wrong = engine_word::fields::refresh_tampered(&open(&pkg), |pkg| {
        let s = pkg
            .get_str("word/document.xml")
            .unwrap()
            .replace("<m:t>(4)</m:t>", "<m:t>(7)</m:t>");
        pkg.set("word/document.xml", s.into_bytes());
    });
    assert!(matches!(wrong, Err(Error::VerifyFailed(_))));
    assert!(main_xml(&Document::open(&fresh.bytes).unwrap()).contains("<m:t>(4)</m:t>"));
    assert!(main_xml(&d).contains(r"SEQ Equation \r 4"));
}

#[test]
fn convert_native_tag_to_field_and_renumber() {
    let d = open(&samples::build_math());
    let first = edit::apply(&d, &[MathOp::display(1, "italic", "x", Some("(3)"))]).unwrap();
    let (d, _, _) = after(&first);
    let mut op = MathOp::renumber(1, "x", "auto");
    op.number_mode = Some("seq".into());
    let out = edit::apply(&d, &[op]).unwrap();
    let (d, list, _) = after(&out);
    assert_eq!(list[0].number.as_deref(), Some("(1)"));
    assert!(main_xml(&d).contains("SEQ Equation"));
    let out = edit::apply(&d, &[MathOp::renumber(1, "x", "(6)")]).unwrap();
    let (d, list, _) = after(&out);
    assert_eq!(list[0].number.as_deref(), Some("(6)"));
    assert!(main_xml(&d).contains(r"SEQ Equation \r 6"));
}

#[test]
fn seq_chapter_switches() {
    let d = open(&samples::build_fields());
    let ops:Vec<MathOp>=serde_json::from_value(serde_json::json!([
        {"op":"insert","para":1,"starts_with":"绪论","latex":"x","number":"(1.1)","number_mode":"seq"},
        {"op":"insert","para":9,"starts_with":"方法","latex":"z","number":"auto","number_mode":"seq"}
    ])).unwrap();
    let out = edit::apply(&d, &ops).unwrap();
    let (d, list, _) = after(&out);
    assert_eq!(list[1].number.as_deref(), Some("(2.1)"));
    assert!(
        main_xml(&d).contains(r"\s 1") && main_xml(&d).contains("SEQ Equation"),
        "{:?}",
        engine_word::fields::refresh(&d).unwrap().changes
    );
    assert!(main_xml(&d).contains(r"STYLEREF 1 \s"));
}

#[test]
fn seq_reserves_later_numbers_and_refuses_new_duplicates() {
    let d = open(&samples::build_math());
    let ops:Vec<MathOp>=serde_json::from_value(serde_json::json!([
        {"op":"insert","para":1,"starts_with":"italic","latex":"x","number":"auto","number_mode":"seq"},
        {"op":"insert","para":3,"starts_with":"","latex":"y","number":"（1）"}
    ])).unwrap();
    let mut batch = ops;
    batch[1].starts_with = Some(start(&read(&d), 3));
    let out = edit::apply(&d, &batch).unwrap();
    let (d, list, _) = after(&out);
    assert_eq!(list[0].number.as_deref(), Some("(2)"));
    let err = edit::apply(&d, &[MathOp::renumber(1, "x", "(1)")]).unwrap_err();
    assert!(matches!(err, Error::BadRange(_)));
}

#[test]
fn field_number_without_auto_label_is_rejected() {
    let d = open(&samples::build_math());
    let mut op = MathOp::display(1, "italic", "x", Some("(2.1)"));
    op.number_mode = Some("seq".to_string());
    let out = edit::apply(&d, &[op]).unwrap();
    assert!(out.bytes.is_empty() && out.rejected.len() == 1);
}

#[test]
fn seq_delete_updates_following_math_and_forward_refs() {
    let d = open(&samples::build_math());
    let mut a = MathOp::display(1, "italic", "u", Some("(1)"));
    a.number_mode = Some("seq".into());
    let mut b = MathOp::display(1, "italic", "v", Some("auto"));
    b.number_mode = Some("seq".into());
    let inserted = edit::apply(&d, &[a, b]).unwrap();
    let (d, _, _) = after(&inserted);
    let refs: Vec<engine_word::refs::RefOp> = serde_json::from_value(serde_json::json!([
        {"op":"add_cross_ref","para":1,"starts_with":"italic","to":{"math":2}}
    ]))
    .unwrap();
    let out = engine_word::refs::apply(&d, &refs, &engine_core::Cancel::new()).unwrap();
    let prev = Document::open(&out.bytes).unwrap();
    let gone = edit::apply(&prev, &[MathOp::delete(1, "u")]).unwrap();
    let (d, fs, _) = after(&gone);
    assert_eq!(fs[0].number.as_deref(), Some("(1)"));
    assert!(main_xml(&d).contains("<m:t>(1)</m:t>"));
    assert!(gone.fields.iter().any(|f| f.code.starts_with("REF ")));
}

#[test]
fn seq_insert_and_delete_in_the_same_batch() {
    let d = open(&samples::build_math());
    let mut a = MathOp::display(1, "italic", "u", Some("(5)"));
    a.number_mode = Some("seq".into());
    let mut b = MathOp::display(1, "italic", "v", Some("auto"));
    b.number_mode = Some("seq".into());
    let (d, _, _) = after(&edit::apply(&d, &[a, b.clone()]).unwrap());
    b.latex = Some("w".into());
    let out = edit::apply(&d, &[MathOp::delete(1, "u"), b]).unwrap();
    let (_, f, _) = after(&out);
    assert_eq!(f[0].number.as_deref(), Some("(1)"));
    assert_eq!(f[1].number.as_deref(), Some("(2)"));
}

#[test]
fn separate_sequences() {
    let d = open(&samples::build_math());
    let mut a = MathOp::display(1, "italic", "u", Some("(3)"));
    a.number_mode = Some("seq".into());
    let mut b = MathOp::display(1, "italic", "v", Some("(1)"));
    b.number_mode = Some("seq".into());
    let (d, _, _) = after(&edit::apply(&d, &[a, b]).unwrap());
    let src = main_xml(&d)
        .replacen("SEQ Equation", "SEQ A", 1)
        .replace("SEQ Equation", "SEQ B");
    let mut p = d.into_package();
    p.set("word/document.xml", src.into_bytes());
    let (new, _, _) = after(&edit::apply(&open(&p), &[MathOp::renumber(1, "u", "(5)")]).unwrap());
    assert!(main_xml(&new).contains(r"SEQ A \r 5"));
}

#[test]
fn delimiter_reference() {
    let d = open(&samples::build_math());
    let (d, _, _) =
        after(&edit::apply(&d, &[MathOp::display(1, "italic", "u", Some("(3)"))]).unwrap());
    let ops: Vec<engine_word::refs::RefOp> = serde_json::from_value(
        serde_json::json!([{"op":"add_cross_ref","para":1,"starts_with":"italic","to":{"math":1}}]),
    )
    .unwrap();
    let out = engine_word::refs::apply(&d, &ops, &engine_core::Cancel::new()).unwrap();
    assert!(main_xml(&Document::open(&out.bytes).unwrap()).contains("<m:t>(3)</m:t>"));
    let broken = engine_word::refs::apply_tampered(&d, &ops, &engine_core::Cancel::new(), |pkg| {
        let xml = pkg.get_str("word/document.xml").unwrap();
        pkg.set(
            "word/document.xml",
            xml.replace("<m:d>", "<m:d><m:dPr><m:begChr m:val=\"[\"/></m:dPr>")
                .replace("<m:t>(3)</m:t>", "<m:t>3</m:t>")
                .into_bytes(),
        );
    });
    assert!(broken.is_err());
}

#[test]
fn a3_pending_delete() {
    let d = open(&samples::build_math());
    let mut a = MathOp::display(1, "italic", "u", Some("(1)"));
    a.number_mode = Some("seq".into());
    let mut b = MathOp::display(1, "italic", "v", Some("auto"));
    b.number_mode = Some("seq".into());
    let (d, _, _) = after(&edit::apply(&d, &[a, b]).unwrap());
    let xml = main_xml(&d);
    let pos = xml.find("<m:t>2</m:t>").unwrap();
    let left = xml[..pos].rfind("<m:r>").unwrap();
    let right = pos + xml[pos..].find("</m:r>").unwrap() + 6;
    let mut pkg = d.into_package();
    pkg.set(
        "word/document.xml",
        format!(
            "{}<w:ins w:id=\"8\">{}</w:ins>{}",
            &xml[..left],
            &xml[left..right],
            &xml[right..]
        )
        .into_bytes(),
    );
    assert!(matches!(
        edit::apply(&open(&pkg), &[MathOp::delete(1, "u")]),
        Err(Error::BadRange(_))
    ));
}

#[test]
fn a3_stale_reference() {
    let d = open(&samples::build_math());
    let mut a = MathOp::display(1, "italic", "u", Some("(1)"));
    a.number_mode = Some("seq".into());
    let (d, _, _) = after(&edit::apply(&d, &[a]).unwrap());
    let xml = main_xml(&d).replacen("<m:t>1</m:t>", "<m:t>2</m:t>", 1);
    let mut pkg = d.into_package();
    pkg.set("word/document.xml", xml.into_bytes());
    let d = open(&pkg);
    assert_eq!(math::list(&d).unwrap()[0].number.as_deref(), Some("(2)"));
    let ops: Vec<engine_word::refs::RefOp> = serde_json::from_value(
        serde_json::json!([{"op":"add_cross_ref","para":1,"starts_with":"italic","to":{"math":1}}]),
    )
    .unwrap();
    let out = engine_word::refs::apply(&d, &ops, &engine_core::Cancel::new()).unwrap();
    assert!(main_xml(&Document::open(&out.bytes).unwrap()).contains("<m:t>(1)</m:t>"));
}

#[test]
fn a3_unrelated_series() {
    let d = open(&samples::build_math());
    let mut a = MathOp::display(1, "italic", "u", Some("(1)"));
    a.number_mode = Some("seq".into());
    let (d, _, _) = after(&edit::apply(&d, &[a]).unwrap());
    let xml = main_xml(&d);
    let at = xml.find("SEQ Equation").unwrap();
    let end = at + xml[at..].find("</w:p>").unwrap();
    let mut pkg = d.into_package();
    pkg.set(
        "word/document.xml",
        format!(
            r#"{}<w:fldSimple w:instr=" SEQ Other "><w:r><w:t>1</w:t></w:r></w:fldSimple>{}"#,
            &xml[..end],
            &xml[end..]
        )
        .into_bytes(),
    );
    let d = open(&pkg);
    assert!(edit::apply(&d, &[MathOp::renumber(1, "u", "(4)")]).is_err());
    after(&edit::apply(&d, &[MathOp::replace(2, "x", "z")]).unwrap());
}
