//! 公式写回（1.2.0 第 8 期，设计稿 §12.2）：`math::edit::apply` 在合成样本上的每种改动。
//! 样本：`build_math`（第 2 段一个独立公式，后面每段「名字：公式。」，最后一个 MathType 对象）、
//! `build_extras`（v0.4 的编号公式：同一段的、编号在下一段的、表格排的）。
#![cfg(feature = "samples")]

use engine_word::math::edit::{self, MathApplied, MathOp};
use engine_word::math::{self, Formula};
use engine_word::package::Package;
use engine_word::read::{ReadOptions, Reading};
use engine_word::{Document, Error, samples};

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
    r.paras[para - 1].plain.chars().take(6).collect()
}

fn main_xml(doc: &Document) -> String {
    doc.package().get_str(doc.main_part()).unwrap()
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
fn numbered_formulas_use_the_v04_layout_and_auto_goes_on() {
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
    assert_eq!(r2.paras[12].plain, "\t\t（1.5）");
    // 居中、靠右两个制表位，公式是行内的 m:oMath（v0.4 的排法，排版和核对认得出）
    let xml = main_xml(&new);
    assert_eq!(
        xml.matches(r#"w:val="center""#).count(),
        main_xml(&doc).matches(r#"w:val="center""#).count() + 2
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
