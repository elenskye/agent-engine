//! 1.2.0 第 14 期补的编号公式写法（`docs/decisions/0028`）：两个公式中间有字的、手打点线的照制表位排，
//! Word 自己的编号写法认出来不改；独立核对查得出改坏的。只用合成文档（`samples::build_equations`）。

#![cfg(feature = "samples")]

use engine_word::package::Package;
use engine_word::plan::Plan;
use engine_word::spec::Spec;
use engine_word::{format, outline, samples, verify};

/// 只排编号公式（不带目录，段落编号不挪）
const SPEC: &str = r#"{
  "name": "编号公式",
  "page": { "paper": "A4", "margins_cm": { "top": 3.0, "bottom": 2.5, "left": 2.5, "right": 2.5 }, "gutter_cm": 1.0 },
  "structure": { "equation_numbers": true }
}"#;

fn read(pkg: Package) -> Package {
    Package::read(&pkg.write().unwrap()).unwrap()
}

fn para_of(o: &outline::Outline, has: &str) -> usize {
    o.paragraphs
        .iter()
        .find(|p| p.text.contains(has))
        .unwrap_or_else(|| panic!("没有段落「{has}」"))
        .index
}

fn run(before: &Package) -> (Package, format::Report) {
    let spec = Spec::from_json(SPEC).unwrap();
    let mut pkg = before.clone();
    let rep = format::apply_with_plan(&mut pkg, &spec, &Plan::default()).unwrap();
    (read(pkg), rep)
}

fn failed(before: &Package, after: &Package) -> (Vec<String>, Vec<String>) {
    let spec = Spec::from_json(SPEC).unwrap();
    let (problems, checks) = verify::verify_all(before, after, &spec, &Plan::default()).unwrap();
    (
        problems.iter().map(|p| p.kind.clone()).collect(),
        checks
            .iter()
            .filter(|c| !c.ok)
            .map(|c| c.item.clone())
            .collect(),
    )
}

fn broken(after: &Package, from: &str, to: &str) -> Package {
    let doc = after.get_str("word/document.xml").unwrap();
    assert!(doc.contains(from), "排好的文件里没有「{from}」");
    let mut pkg = after.clone();
    pkg.set("word/document.xml", doc.replacen(from, to, 1).into_bytes());
    read(pkg)
}

const ITEM: &str = "编号公式：公式居中、编号靠右";

#[test]
fn words_leaders_and_word_numbers_are_recognised() {
    let before = read(samples::build_equations());
    let o = outline::read(&before).unwrap();
    let (after, rep) = run(&before);
    let st = rep.structure.as_ref().unwrap();
    let at = |n: &str| para_of(&o, n);
    // 两个公式中间有字的
    assert_eq!(st.equations_words, [at("（3.1）"), at("（3.2）")]);
    // 手打点线的：删了几个点线的字
    assert_eq!(
        st.equations_leader,
        [
            (at("（3.5）"), "……………………".chars().count()),
            (at("(3.6)"), 6),
            (at("(3.7)"), 6)
        ]
    );
    for n in ["（3.1）", "（3.2）", "（3.5）", "(3.6)", "(3.7)"] {
        assert!(st.equations.contains(&at(n)), "{n}");
    }
    // 中间的字太长、带句号的不算
    for n in ["（3.3）", "（3.4）"] {
        assert!(!st.equations.contains(&at(n)), "{n}");
    }
    // Word 自己的编号写法：认出来、不在要排的里面；没写 maxDist 的提醒
    // 最后三段（样本里排在最后的分节前面）
    let n = o.paragraphs.len();
    let natives = vec![n - 2, n - 1, n];
    assert_eq!(st.equations_native, natives);
    assert!(natives.iter().all(|n| !st.equations.contains(n)));
    let last = *natives.last().unwrap();
    assert_eq!(
        st.notes
            .iter()
            .filter(|n| n.contains("m:maxDist"))
            .collect::<Vec<_>>()
            .len(),
        1
    );
    assert!(
        st.notes
            .iter()
            .any(|n| n.contains(&format!("第 {last} 段")))
    );
    // 排出来的字：中间的字留着，点线没了
    let texts: Vec<String> = outline::read(&after)
        .unwrap()
        .paragraphs
        .into_iter()
        .map(|p| p.text)
        .collect();
    for want in [
        "\t，\t（3.1）",
        "\t  和 \t（3.2）",
        "\t\t（3.5）",
        "\t\t(3.6)",
        "\t\t(3.7)",
        "，这里夹的字太长已经成句（3.3）",
        "。（3.4）",
    ] {
        assert!(texts.iter().any(|t| t == want), "{want:?} 不在 {texts:#?}");
    }
    // Word 自己的写法原样
    let grab = |p: &Package| {
        let x = p.get_str("word/document.xml").unwrap();
        let a = x.find("x+y=z").unwrap();
        let a = x[..a].rfind("<m:oMathPara").unwrap();
        x[a..].to_string()
    };
    let (b, a) = (grab(&before), grab(&after));
    assert_eq!(
        &a[..a.find("<w:sectPr").unwrap()].replace(|c: char| c.is_whitespace(), ""),
        &b[..b.find("<w:sectPr").unwrap()].replace(|c: char| c.is_whitespace(), "")
    );
    // 报告写了几种
    let md = engine_word::report::markdown(Some(&rep), &[], &[]);
    assert!(md.contains("两个公式中间有字"), "{md}");
    let dropped: usize = st.equations_leader.iter().map(|x| x.1).sum();
    assert!(md.contains(&format!("共删 {dropped} 个字")), "{md}");
    assert!(md.contains("Word 自己的编号写法"), "{md}");
    let (p, c) = failed(&before, &after);
    assert!(p.is_empty(), "{p:?}");
    assert!(c.is_empty(), "{c:?}");
    // 再排一遍：排好的都成了「同一段的」，字不变
    let (twice, rep2) = run(&after);
    let st2 = rep2.structure.unwrap();
    assert!(st2.equations_leader.is_empty() && st2.equations_words.len() == 2);
    assert_eq!(st2.equations_native, st.equations_native);
    assert_eq!(failed(&after, &twice), (vec![], vec![]));
}

/// `word_math` 读的一侧也认中间有字的、手打点线的编号（中间有字的编号给最后一个公式）
#[test]
fn word_math_reads_words_and_leader_numbers() {
    let doc = engine_word::Document::open(&samples::build_equations().write().unwrap()).unwrap();
    let list = engine_word::math::list(&doc).unwrap();
    let number = |latex: &str| {
        list.iter()
            .find(|f| f.latex.replace(' ', "") == latex)
            .unwrap_or_else(|| panic!("没有公式 {latex}：{list:#?}"))
            .number
            .clone()
    };
    for (latex, want) in [
        ("a=b", None),
        ("c=d", Some("（3.1）")),
        ("u=v", None),
        ("w=z", Some("（3.2）")),
        ("p=q", None),
        ("r=s", None),
        ("g=h", None),
        ("k=l", None),
        ("x=1", Some("（3.5）")),
        ("y=2", Some("(3.6)")),
        ("z=3", Some("(3.7)")),
    ] {
        assert_eq!(number(latex).as_deref(), want, "{latex}");
    }
    // 中间有字的两个公式都算独立公式
    assert!(
        list.iter()
            .filter(|f| ["a=b", "c=d"].contains(&f.latex.replace(' ', "").as_str()))
            .all(|f| f.display)
    );
    // 改编号：两种写法都在同一段里改，读回新编号
    use engine_word::math::edit::{self, MathOp};
    let pick = |latex: &str| {
        list.iter()
            .find(|f| f.latex.replace(' ', "") == latex)
            .unwrap()
    };
    let (cd, x1) = (pick("c=d"), pick("x=1"));
    let out = edit::apply(
        &doc,
        &[
            MathOp::renumber(cd.index, &cd.latex, "（4.1）"),
            MathOp::renumber(x1.index, &x1.latex, "（4.5）"),
        ],
    )
    .unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    let new = engine_word::Document::open(&out.bytes).unwrap();
    let list2 = engine_word::math::list(&new).unwrap();
    let got = |i: usize| list2.iter().find(|f| f.index == i).unwrap().number.clone();
    assert_eq!(got(cd.index).as_deref(), Some("（4.1）"));
    assert_eq!(got(x1.index).as_deref(), Some("（4.5）"));
    let xml = new.package().get_str("word/document.xml").unwrap();
    assert!(xml.contains("……………………"), "点线留着");
}

#[test]
fn verifier_catches_broken_new_equations() {
    let before = read(samples::build_equations());
    let (after, _) = run(&before);
    let doc = after.get_str("word/document.xml").unwrap();
    assert!(!doc.contains('…') && !doc.contains('．'), "点线删干净了");
    // 点线又回来了：保真放行点线，排法查得出
    let bad = broken(&after, ">（3.5）<", ">……（3.5）<");
    assert_eq!(failed(&before, &bad), (vec![], vec![ITEM.to_string()]));
    // 点线的段编号改了：保真查得出
    let bad = broken(&after, ">(3.6)<", ">(3.5)<");
    let (p, c) = failed(&before, &bad);
    assert_eq!(p, ["正文文字变化"]);
    assert_eq!(c, [ITEM]);
    // 点线的段多删了一个括号
    let bad = broken(&after, ">(3.7)<", ">(3.7<");
    assert_eq!(failed(&before, &bad).0, ["正文文字变化"]);
    // 不是点线的段删了点：保真不放行（「（1.1）」→「（11）」）
    let bad = broken(&after, "（1.1）", "（11）");
    assert_eq!(failed(&before, &bad).0, ["正文文字变化"]);
    // 两个公式中间的字改了、删了
    let bad = broken(&after, ">，<", ">；<");
    assert_eq!(failed(&before, &bad).0, ["正文文字变化"]);
    let bad = broken(&after, ">和<", "><");
    assert_eq!(failed(&before, &bad).0, ["正文文字变化"]);
    // 中间有字的：编号前的制表符没了
    let bad = broken(
        &after,
        "<w:r><w:tab/></w:r><w:r><w:t xml:space=\"preserve\">（3.1）",
        "<w:r><w:t xml:space=\"preserve\">（3.1）",
    );
    assert_eq!(failed(&before, &bad).1, [ITEM]);
    // Word 自己的写法：编号改了（公式的字变了，保真也查得出）、maxDist 去掉了（只有排法查得出）
    let bad = broken(&after, "3.9</m:t>", "3.0</m:t>");
    assert!(failed(&before, &bad).1.contains(&ITEM.to_string()));
    let at = doc.find("x+y=z").unwrap();
    let from = doc[..at].rfind("<m:maxDist").unwrap();
    let end = from + doc[from..].find("/>").unwrap() + 2;
    let mut d = doc.clone();
    d.replace_range(from..end, "");
    let mut pkg = after.clone();
    pkg.set("word/document.xml", d.into_bytes());
    assert_eq!(
        failed(&before, &read(pkg)),
        (vec![], vec![ITEM.to_string()])
    );
}
