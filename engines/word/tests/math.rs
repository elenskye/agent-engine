//! 公式读成 LaTeX（v0.5 Phase 2，设计稿 §12.2）：合成样本的每个公式和期望的 LaTeX 一样（`samples::math_cases`，
//! 比的是记号：空白不算），`word_read` 带 LaTeX，嵌入对象列出来。
#![cfg(feature = "samples")]

use engine_word::math::{self, Kind};
use engine_word::read::ReadOptions;
use engine_word::{Document, NS_M, samples};

fn latex_of_fragment(xml: &str) -> (String, Vec<String>) {
    let full = xml.replacen(
        "<m:oMath>",
        &format!(
            r#"<m:oMath xmlns:m="{NS_M}" xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#
        ),
        1,
    );
    let doc = roxmltree::Document::parse(&full).unwrap();
    math::latex_of(doc.root_element())
}

#[test]
fn every_case_reads_as_expected() {
    let mut bad = Vec::new();
    for (name, xml, want) in samples::math_cases() {
        let (got, unsure) = latex_of_fragment(&xml);
        if math::tokens(&got) != math::tokens(want) || !unsure.is_empty() {
            bad.push(format!(
                "{name}: 要 {want}，读出 {got}（读不准 {unsure:?}）"
            ));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn list_the_math_sample() {
    let doc = Document::open(&samples::build_math().write().unwrap()).unwrap();
    let list = math::list(&doc).unwrap();
    let cases = samples::math_cases();
    assert_eq!(list.len(), cases.len() + 1);
    for (f, (name, _, want)) in list.iter().zip(&cases) {
        assert_eq!(f.kind, Kind::Omml, "{name}");
        assert_eq!(math::tokens(&f.latex), math::tokens(want), "{name}");
    }
    // 第一个是独立公式（m:oMathPara），别的是行内的
    assert!(list[0].display && list[0].para == 2);
    assert!(list[1..cases.len()].iter().all(|f| !f.display));
    let ole = list.last().unwrap();
    assert_eq!(ole.kind, Kind::Ole);
    assert_eq!(ole.program.as_deref(), Some("MathType"));
    assert!(ole.latex.is_empty());
    let idx: Vec<usize> = list.iter().map(|f| f.index).collect();
    assert_eq!(idx, (1..=list.len()).collect::<Vec<_>>());
}

#[test]
fn read_shows_latex_and_ole() {
    let doc = Document::open(&samples::build_math().write().unwrap()).unwrap();
    let r = doc.read(&ReadOptions::ALL).unwrap();
    let frac = r
        .paras
        .iter()
        .find(|p| p.plain.starts_with("fraction"))
        .unwrap();
    assert_eq!(frac.math, vec![r"\frac{a}{b}".to_string()]);
    let text = r.content();
    assert!(text.contains(r"公式 `$\frac{a}{b}$`"), "{text}");
    let ole = r
        .paras
        .iter()
        .find(|p| p.plain.starts_with("MathType"))
        .unwrap();
    assert!(ole.has.iter().any(|h| h == "公式（MathType 对象，读不出）"));
    assert!(!ole.has.iter().any(|h| h == "图片"));
    // 纯文字不变（word_edit 照旧）：公式不算字
    assert_eq!(frac.plain, "fraction：。");
}

#[test]
fn numbered_and_table_formulas() {
    // v0.4 的编号公式样本：同一段、下一段（段落标记隐藏）、表格排的都带编号
    let doc = Document::open(&samples::build_extras().write().unwrap()).unwrap();
    let list = math::list(&doc).unwrap();
    let numbered: Vec<&str> = list.iter().filter_map(|f| f.number.as_deref()).collect();
    assert!(numbered.len() >= 3, "{list:#?}");
    for f in list.iter().filter(|f| f.number.is_some()) {
        assert!(f.display, "{f:?}");
    }
}

#[test]
fn long_formulas_are_cut_in_read() {
    let doc = Document::open(&samples::build().write().unwrap()).unwrap();
    let r = doc.read(&ReadOptions::ALL).unwrap();
    for p in r.paras.iter().filter(|p| p.has.iter().any(|h| h == "公式")) {
        assert!(!p.math.is_empty(), "{}", p.label);
    }
}
