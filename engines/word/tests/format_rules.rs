//! 1.2.0 第 14 期的小项（`docs/decisions/0030`）：四线表合计线的粗细（`four_line_rule_pt`）、脚注接续分隔线跟着改、
//! 摘要字数的两种数法（`method`）。排得对不对、独立核对查不查得出改坏的。只用合成文档。

#![cfg(feature = "samples")]

use engine_word::checks::{self, Kind, Method};
use engine_word::package::Package;
use engine_word::plan::Plan;
use engine_word::spec::Spec;
use engine_word::{format, outline, report, samples, verify};

fn spec(structure_extra: &str, separator_extra: &str) -> Spec {
    Spec::from_json(&format!(
        r#"{{
  "name": "第 14 期小项",
  "page": {{ "paper": "A4", "margins_cm": {{ "top": 3.0, "bottom": 2.5, "left": 2.5, "right": 2.5 }}, "gutter_cm": 1.0 }},
  "structure": {{
    "three_line_tables": true,
    "four_line_tables": true,
    "footnote_separator": {{ "length_ratio": 0.25, "width_pt": 0.75{separator_extra} }}{structure_extra}
  }}
}}"#
    ))
    .unwrap()
}

fn read(pkg: Package) -> Package {
    Package::read(&pkg.write().unwrap()).unwrap()
}

fn run(spec: &Spec) -> (Package, Package, format::Report) {
    let before = read(samples::build_extras());
    let mut pkg = before.clone();
    let rep = format::apply_with_plan(&mut pkg, spec, &Plan::default()).unwrap();
    (before, read(pkg), rep)
}

/// 核对不过的项（保真的问题、规范的项）
fn failed(before: &Package, after: &Package, spec: &Spec) -> (Vec<String>, Vec<String>) {
    let (problems, checks) = verify::verify_all(before, after, spec, &Plan::default()).unwrap();
    (
        problems.iter().map(|p| p.kind.clone()).collect(),
        checks
            .iter()
            .filter(|c| !c.ok)
            .map(|c| c.item.clone())
            .collect(),
    )
}

fn items(before: &Package, after: &Package, spec: &Spec) -> Vec<String> {
    let (_, checks) = verify::verify_all(before, after, spec, &Plan::default()).unwrap();
    checks.into_iter().map(|c| c.item).collect()
}

/// 第一张表的各行
fn rows(after: &Package) -> Vec<String> {
    let doc = after.get_str("word/document.xml").unwrap();
    let t1 = &doc[doc.find("<w:tbl>").unwrap()..doc.find("</w:tbl>").unwrap()];
    t1.split("<w:tr>").skip(1).map(String::from).collect()
}

fn line(side: &str, sz: u32) -> String {
    format!(r#"<w:{side} w:val="single" w:sz="{sz}" w:space="0" w:color="auto"/>"#)
}

/// 脚注部件里某一种分隔符（separator / continuationSeparator）那条脚注
fn note_of(after: &Package, kind: &str) -> String {
    let f = after.get_str("word/footnotes.xml").unwrap();
    let at = f.find(&format!(r#"w:type="{kind}""#)).unwrap();
    let s = &f[at..];
    s[..s.find("</w:footnote>").unwrap()].to_string()
}

fn with_footnotes(after: &Package, from: &str, to: &str) -> Package {
    let f = after.get_str("word/footnotes.xml").unwrap();
    assert!(f.contains(from), "脚注部件里没有「{from}」");
    let mut pkg = after.clone();
    pkg.set("word/footnotes.xml", f.replacen(from, to, 1).into_bytes());
    read(pkg)
}

// ---------- 四线表合计线 ----------

#[test]
fn total_rule_defaults_to_the_old_width() {
    // 不写和写 0.75 排出的文件一样（报告里多记一笔粗细）
    let (_, a, rep_a) = run(&spec("", ""));
    let (_, b, rep_b) = run(&spec(r#", "four_line_rule_pt": 0.75"#, ""));
    assert_eq!(a.write().unwrap(), b.write().unwrap());
    assert_eq!(rep_a.structure.as_ref().unwrap().four_line_rule_pt, None);
    assert_eq!(
        rep_b.structure.as_ref().unwrap().four_line_rule_pt,
        Some(0.75)
    );
    let r = rows(&a);
    assert!(r[2].contains(&line("bottom", 6)) && r[3].contains(&line("top", 6)));
}

#[test]
fn total_rule_width_follows_the_spec() {
    let spec = spec(r#", "four_line_rule_pt": 1"#, "");
    let (before, after, rep) = run(&spec);
    assert_eq!(failed(&before, &after, &spec), (vec![], vec![]));
    let st = rep.structure.as_ref().unwrap();
    assert_eq!(st.four_line, vec![1]);
    // 栏目线照旧 0.75 磅；合计线 1 磅（倒数第二行下边、合计行上边）；顶线、底线 1.5 磅
    let r = rows(&after);
    assert_eq!(r.len(), 4);
    assert!(r[0].contains(&line("top", 12)) && r[0].contains(&line("bottom", 6)));
    assert!(r[2].contains(&line("bottom", 8)), "{}", r[2]);
    assert!(r[3].contains(&line("top", 8)) && r[3].contains(&line("bottom", 12)));
    let md = report::markdown(Some(&rep), &[], &[]);
    assert!(md.contains("合计行上面加了一条 1 磅的线"), "{md}");
    assert!(
        items(&before, &after, &spec)
            .iter()
            .any(|i| i == "第 1 个表格：四线表")
    );
}

#[test]
fn verifier_catches_wrong_total_rule() {
    let spec = spec(r#", "four_line_rule_pt": 1"#, "");
    let (before, after, _) = run(&spec);
    let doc = after.get_str("word/document.xml").unwrap();
    let t_end = doc.find("</w:tbl>").unwrap();
    let last = doc[..t_end].rfind("<w:tr>").unwrap();
    let before_last = doc[..last].rfind("<w:tr>").unwrap();
    let first_end = doc.find("</w:tr>").unwrap();
    // 合计线写成了 0.75 磅（上下两边都改）、合计行上边粗细不对、栏目线写成了合计线的粗细
    type Swaps = Vec<(String, String)>;
    let cases: Vec<(std::ops::Range<usize>, Swaps)> = vec![
        (
            before_last..t_end,
            vec![
                (line("bottom", 8), line("bottom", 6)),
                (line("top", 8), line("top", 6)),
            ],
        ),
        (last..t_end, vec![(line("top", 8), line("top", 4))]),
        (0..first_end, vec![(line("bottom", 6), line("bottom", 8))]),
    ];
    for (range, swaps) in cases {
        let mut d = doc.clone();
        let mut part = d[range.clone()].to_string();
        for (from, to) in &swaps {
            assert!(part.contains(from.as_str()), "{from}");
            part = part.replace(from.as_str(), to);
        }
        d.replace_range(range, &part);
        let mut pkg = after.clone();
        pkg.set("word/document.xml", d.into_bytes());
        assert_eq!(
            failed(&before, &read(pkg), &spec).1,
            ["第 1 个表格：四线表"],
            "{swaps:?}"
        );
    }
}

#[test]
fn bad_total_rules_are_refused() {
    for (bad, why) in [
        (
            r#"{ "name": "x", "structure": { "three_line_tables": true, "four_line_rule_pt": 1 } }"#,
            "要和四线表一起写",
        ),
        (
            r#"{ "name": "x", "structure": { "three_line_tables": true, "four_line_tables": true, "four_line_rule_pt": 0 } }"#,
            "粗细大于 0",
        ),
        (
            r#"{ "name": "x", "structure": { "three_line_tables": true, "four_line_tables": true, "four_line_rule_pt": 7 } }"#,
            "粗细不超过 6 磅",
        ),
    ] {
        assert!(Spec::from_json(bad).is_err(), "{why}");
    }
}

// ---------- 脚注接续分隔线 ----------

#[test]
fn continuation_separator_follows_the_separator() {
    let spec = spec("", "");
    let (before, after, rep) = run(&spec);
    assert_eq!(failed(&before, &after, &spec), (vec![], vec![]));
    // 分隔线：版心 8505 的四分之一；接续分隔线：同样粗、版心全宽（右缩进 0）
    let sep = note_of(&after, "separator");
    assert!(sep.contains(r#"w:right="6379""#), "{sep}");
    let cont = note_of(&after, "continuationSeparator");
    assert!(!cont.contains("<w:continuationSeparator/>"), "{cont}");
    assert!(
        cont.contains(r#"<w:bottom w:val="single" w:sz="6" w:space="1" w:color="auto"/>"#),
        "{cont}"
    );
    assert!(
        cont.contains(r#"w:left="0""#) && cont.contains(r#"w:right="0""#),
        "{cont}"
    );
    let st = rep.structure.as_ref().unwrap();
    assert!(st.footnote_continuation);
    let md = report::markdown(Some(&rep), &[], &[]);
    assert!(md.contains("接续分隔线同样粗、版心全宽"), "{md}");
    let all = items(&before, &after, &spec);
    assert!(all.iter().any(|i| i == "脚注分隔线"));
    assert!(all.iter().any(|i| i == "脚注接续分隔线"));
    // 尾注的接续分隔符不动
    assert!(
        after
            .get_str("word/endnotes.xml")
            .unwrap()
            .contains("<w:continuationSeparator/>")
    );
}

#[test]
fn continuation_false_leaves_it_alone() {
    let spec = spec("", r#", "continuation": false"#);
    let (before, after, rep) = run(&spec);
    assert_eq!(failed(&before, &after, &spec), (vec![], vec![]));
    let cont = note_of(&after, "continuationSeparator");
    assert!(
        cont.contains("<w:continuationSeparator/>") && !cont.contains("<w:pBdr>"),
        "{cont}"
    );
    let st = rep.structure.as_ref().unwrap();
    assert!(!st.footnote_continuation);
    assert!(report::markdown(Some(&rep), &[], &[]).contains("（接续分隔线没动）"));
    assert!(
        !items(&before, &after, &spec)
            .iter()
            .any(|i| i == "脚注接续分隔线")
    );
    // 写了 false、和没有接续分隔符一样：分隔线照改，和不写 continuation 时分隔符那条一样
    let (_, default_after, _) = run(&self::spec("", ""));
    assert_eq!(
        note_of(&after, "separator"),
        note_of(&default_after, "separator")
    );
}

#[test]
fn verifier_catches_broken_continuation() {
    let spec = spec("", "");
    let (before, after, _) = run(&spec);
    let cont = note_of(&after, "continuationSeparator");
    let close = cont.find("</w:p>").unwrap();
    let fixes = [
        // 粗细不对
        (
            cont.clone(),
            cont.replace(r#"w:sz="6" w:space="1""#, r#"w:sz="4" w:space="1""#),
        ),
        // 不是全宽
        (
            cont.clone(),
            cont.replace(r#"w:right="0""#, r#"w:right="1000""#),
        ),
        // Word 的线又回来了
        (cont.clone(), {
            let mut c = cont.clone();
            c.insert_str(close, "<w:r><w:continuationSeparator/></w:r>");
            c
        }),
        // 下边框没了
        (cont.clone(), {
            let a = cont.find("<w:pBdr>").unwrap();
            let b = cont.find("</w:pBdr>").unwrap() + "</w:pBdr>".len();
            let mut c = cont.clone();
            c.replace_range(a..b, "");
            c
        }),
    ];
    for (from, to) in fixes {
        assert_ne!(from, to);
        let pkg = with_footnotes(&after, &from, &to);
        assert_eq!(failed(&before, &pkg, &spec).1, ["脚注接续分隔线"], "{to}");
    }
}

// ---------- 摘要字数的两种数法 ----------

#[test]
fn abstract_can_be_counted_like_word() {
    let pkg = read(samples::build_abstract());
    let o = outline::read(&pkg).unwrap();
    let (pith, word) = samples::ABSTRACT_COUNTS;
    let n = |out: checks::Outcome| out.value;
    // 默认（run、run_in、run_with 的 pith）照旧
    assert_eq!(
        n(checks::run(&o, Kind::AbstractZhChars, None, None)),
        format!("{pith} 字")
    );
    assert_eq!(
        n(checks::run_in(&pkg, &o, Kind::AbstractZhChars, None, None).unwrap()),
        format!("{pith} 字")
    );
    assert_eq!(
        n(checks::run_with(&pkg, &o, Kind::AbstractZhChars, None, None, Method::Pith).unwrap()),
        format!("{pith} 字")
    );
    let w = checks::run_with(
        &pkg,
        &o,
        Kind::AbstractZhChars,
        Some(20.0),
        None,
        Method::Word,
    )
    .unwrap();
    assert_eq!(w.value, format!("{word} 字"));
    assert_eq!(w.ok, Some(true));
    assert!(w.detail.contains("摘要正文 2 段"), "{}", w.detail);
    // 没有「摘要」标题：两种都说没找到
    let none = read(samples::build_real_like());
    let o2 = outline::read(&none).unwrap();
    let no = checks::run_with(&none, &o2, Kind::AbstractZhChars, None, None, Method::Word).unwrap();
    assert_eq!((no.ok, no.value.as_str()), (None, "没找到"));
    // 别的项不看 method
    for kind in [Kind::KeywordsCount, Kind::WordCount] {
        assert_eq!(
            checks::run_with(&pkg, &o, kind, None, None, Method::Word).unwrap(),
            checks::run_in(&pkg, &o, kind, None, None).unwrap()
        );
    }
}

#[test]
fn spec_takes_the_abstract_method() {
    let s = Spec::from_json(r#"{ "name": "x", "abstract_zh_chars_method": "word" }"#).unwrap();
    assert_eq!(s.abstract_zh_chars_method, Some(Method::Word));
    let v = serde_json::to_value(&s).unwrap();
    assert_eq!(v["abstract_zh_chars_method"], "word");
    let s = Spec::from_json(r#"{ "name": "x" }"#).unwrap();
    assert_eq!(s.abstract_zh_chars_method, None);
    assert!(
        serde_json::to_value(&s)
            .unwrap()
            .get("abstract_zh_chars_method")
            .is_none()
    );
    assert!(Spec::from_json(r#"{ "name": "x", "abstract_zh_chars_method": "guess" }"#).is_err());
}
