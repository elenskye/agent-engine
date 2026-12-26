//! 排版前后的段落编号对应（`format::Report::para_map`）：目录更新、新生成都对得上，独立核对查得出对错了的。
#![cfg(feature = "samples")]

use engine_word::package::Package;
use engine_word::plan::Plan;
use engine_word::spec::Spec;
use engine_word::{format, outline, samples, verify};

const TOC: &str = r#"{ "name": "目录", "structure": { "toc": {} } }"#;

fn run(before: &Package, spec: &str, plan: &Plan) -> (Package, format::Report) {
    let mut pkg = before.clone();
    let rep = format::apply_with_plan(&mut pkg, &Spec::from_json(spec).unwrap(), plan).unwrap();
    (Package::read(&pkg.write().unwrap()).unwrap(), rep)
}

fn texts(pkg: &Package) -> Vec<String> {
    outline::read(pkg)
        .unwrap()
        .paragraphs
        .into_iter()
        .map(|p| p.text.split_whitespace().collect())
        .collect()
}

#[test]
fn unchanged_when_no_paragraph_moves() {
    let before = samples::build_thesis_like();
    let (after, rep) = run(
        &before,
        r#"{ "name": "正文", "body": { "size_pt": 12 } }"#,
        &Plan::default(),
    );
    assert!(rep.para_map.is_identity());
    assert_eq!(rep.para_map.old_to_new(5), Some(5));
    assert_eq!(texts(&before).len(), texts(&after).len());
}

#[test]
fn updated_tocs_map_every_other_paragraph() {
    let before = samples::build_tocs();
    let (after, rep) = run(&before, TOC, &Plan::default());
    let (b, a) = (texts(&before), texts(&after));
    let m = &rep.para_map;
    assert!(m.edits().len() > 1, "几个目录各一处：{:?}", m.edits());
    let mut kept = 0;
    for (i, t) in b.iter().enumerate() {
        if let Some(n) = m.old_to_new(i + 1) {
            assert_eq!(&a[n - 1], t, "旧 {} → 新 {n}", i + 1);
            assert_eq!(m.new_to_old(n), Some(i + 1));
            kept += 1;
        }
    }
    let inserted = (1..=a.len()).filter(|n| m.inserted(*n)).count();
    assert_eq!(kept + inserted, a.len());
    assert!(inserted > 0 && kept < b.len());
    assert!(
        verify::check_para_map(&before, &after, m)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn generated_toc_is_inserted() {
    let before = samples::build_thesis_like();
    let b = texts(&before);
    let o = outline::read(&before).unwrap();
    let at = o
        .paragraphs
        .iter()
        .find(|p| p.style.eq_ignore_ascii_case("heading 1") && !p.text.trim().is_empty())
        .unwrap();
    let plan = Plan::from_json(
        &serde_json::json!({ "layout": { "toc_at": { "paragraph": at.index, "text": at.text } } })
            .to_string(),
    )
    .unwrap();
    let (after, rep) = run(&before, TOC, &plan);
    let a = texts(&after);
    let m = &rep.para_map;
    let first = at.index;
    let added = a.len() - b.len();
    assert!(added > 1);
    // 标题「目  录」和条目都是插进的，后面的整体挪
    assert!((first..first + added).all(|n| m.inserted(n)));
    assert_eq!(a[first - 1], "目录");
    assert_eq!(m.old_to_new(first), Some(first + added));
    assert!((1..=b.len()).all(|n| m.old_to_new(n).is_some()));
    assert!(
        verify::check_para_map(&before, &after, m)
            .unwrap()
            .is_empty()
    );
    // 拿没排的对应表来对：段数、段里的字都对不上
    let wrong = format::Report::default().para_map;
    let kinds: Vec<String> = verify::check_para_map(&before, &after, &wrong)
        .unwrap()
        .into_iter()
        .map(|p| p.kind)
        .collect();
    assert!(kinds.iter().any(|k| k == "段落编号对应不对"), "{kinds:?}");
}

/// 编号公式把编号从下一段挪上来、点线换成制表符：段落不多不少，对应照样成立
#[test]
fn every_sample_keeps_its_map() {
    let all = r#"{ "name": "全", "body": { "size_pt": 12 }, "structure": { "toc": {}, "equation_numbers": true, "three_line_tables": true } }"#;
    for (name, before) in samples::all().into_iter().chain([
        ("equations", samples::build_equations()),
        ("tocs", samples::build_tocs()),
    ]) {
        let (after, rep) = run(&before, all, &Plan::default());
        let bad = verify::check_para_map(&before, &after, &rep.para_map).unwrap();
        assert!(bad.is_empty(), "{name}：{bad:?}");
    }
}
