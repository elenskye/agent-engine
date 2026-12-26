//! 真实论文才有的情况：粘贴来的正文样式、手动题注、靠直接格式排版的封面。只用合成文档。
//!
//! 从 Pith docx-engine `tests/` 原样搬来，只换了路径（`fixture` → `samples`）。

#![cfg(feature = "samples")]

mod common;

use engine_word::package::Package;
use engine_word::plan::Plan;
use engine_word::spec::{Spec, same_font};
use engine_word::{format, samples, verify};

const SPEC: &str = r#"{
  "name": "测试规范（仿某校要求）",
  "page": { "paper": "A4", "margins_cm": { "top": 3.0, "bottom": 2.5, "left": 2.5, "right": 2.5 }, "gutter_cm": 1.0, "header_cm": 1.6, "footer_cm": 1.5 },
  "body": { "font_latin": "Times New Roman", "font_east_asia": "宋体", "size_pt": 12, "align": "both", "line_spacing_exact_pt": 20, "space_before_pt": 0, "space_after_pt": 0, "first_line_indent_chars": 2 },
  "headings": [
    { "level": 1, "font_east_asia": "黑体", "size_pt": 16, "align": "center", "line_spacing_exact_pt": 20, "space_before_pt": 20, "space_after_pt": 20, "first_line_indent_chars": 0, "page_break_before": true }
  ],
  "caption": { "font_east_asia": "宋体", "size_pt": 10.5, "align": "center", "line_spacing_exact_pt": 20, "first_line_indent_chars": 0 },
  "bibliography": { "size_pt": 10.5, "line_spacing_exact_pt": 20 },
  "direct_formatting": { "strip_fonts": true, "strip_sizes": true, "strip_colors": true, "strip_paragraph_spacing": true }
}"#;

const PLAN: &str = r#"{
  "style_map": { "Normal (Web)": "Normal", "p1": "Normal" },
  "paragraph_rules": [ { "pattern": "^(图|表)\\s*\\d+(\\s|：)", "max_chars": 40, "style": "caption" } ],
  "protect_sections": [1]
}"#;

fn spec() -> Spec {
    Spec::from_json(SPEC).unwrap()
}

fn plan() -> Plan {
    Plan::from_json(PLAN).unwrap()
}

fn real_like() -> Package {
    Package::read(&samples::build_real_like().write().unwrap()).unwrap()
}

fn run(plan: &Plan) -> (Package, Package, format::Report) {
    let original = real_like();
    let mut pkg = original.clone();
    let rep = format::apply_with_plan(&mut pkg, &spec(), plan).unwrap();
    let after = Package::read(&pkg.write().unwrap()).unwrap();
    (original, after, rep)
}

#[test]
fn real_like_document_is_formatted_with_plan() {
    let (before, after, rep) = run(&plan());
    let fidelity = verify::compare(
        &verify::snapshot(&before).unwrap(),
        &verify::snapshot(&after).unwrap(),
    );
    assert!(fidelity.is_empty(), "{fidelity:?}");
    let protected = verify::check_protected(&before, &after, &plan()).unwrap();
    assert!(protected.is_empty(), "{protected:?}");
    let checks = verify::check_spec_with_plan(&after, &spec(), &plan()).unwrap();
    let failed: Vec<_> = checks.iter().filter(|c| !c.ok).collect();
    assert!(failed.is_empty(), "{failed:?}");
    assert!(
        checks.iter().any(|c| c.item == "正文：行距")
            && checks.iter().any(|c| c.item == "1 级标题：段前分页")
    );

    assert_eq!(
        rep.remapped.get("normal (web) → normal（样式映射）"),
        Some(&2),
        "{:?}",
        rep.remapped
    );
    assert_eq!(rep.remapped.get("p1 → normal（样式映射）"), Some(&1));
    assert_eq!(
        rep.remapped.get("normal (web) → caption（文字规则）"),
        Some(&1)
    );
    assert_eq!(rep.protected_paragraphs, 4);
    assert!(rep.frozen_properties > 0);

    let doc = after.get_str("word/document.xml").unwrap();
    assert!(
        doc.contains(r#"<w:rFonts w:ascii="SimHei" w:eastAsia="SimHei" w:hAnsi="SimHei"/><w:b/>"#),
        "「关键词：」的黑体是有意的，应保留"
    );
    assert!(
        !doc.contains(r#"w:eastAsia="SimSun""#),
        "与正文相同的直接字体应清除"
    );
    assert!(doc.contains(r#"<w:pgMar w:top="1701" w:right="1417" w:bottom="1417" w:left="1417" w:header="907" w:footer="850" w:gutter="567"/>"#), "{doc}");
    // 封面的空标题 1 不应因「标题换页」而多出一页
    assert!(doc.contains(r#"<w:pageBreakBefore w:val="0"/>"#));
    let styles = after.get_str("word/styles.xml").unwrap();
    assert!(styles.contains(r#"w:line="400" w:lineRule="exact""#));
}

#[test]
fn caption_rule_skips_long_sentences() {
    let (_, after, _) = run(&plan());
    let doc = after.get_str("word/document.xml").unwrap();
    let caption = doc
        .split("<w:p>")
        .find(|p| p.contains("图1   示例图"))
        .unwrap();
    assert!(caption.contains(r#"<w:pStyle w:val="a5"/>"#), "{caption}");
    let sentence = doc
        .split("<w:p>")
        .find(|p| p.contains("图 1 展示了"))
        .unwrap();
    assert!(!sentence.contains("pStyle"), "{sentence}");
}

#[test]
fn cover_changes_without_protection_are_caught() {
    let mut no_protect = plan();
    no_protect.protect_sections.clear();
    let (before, after, rep) = run(&no_protect);
    assert_eq!(rep.protected_paragraphs, 0);
    let problems = verify::check_protected(&before, &after, &plan()).unwrap();
    assert!(problems.len() >= 3, "封面三段都应被发现：{problems:?}");
    assert!(problems.iter().all(|p| p.kind == "保护区域外观变化"));
}

#[test]
fn unformatted_document_fails_new_checks() {
    let doc = real_like();
    let checks = verify::check_spec_with_plan(&doc, &spec(), &plan()).unwrap();
    let failed: Vec<&str> = checks
        .iter()
        .filter(|c| !c.ok)
        .map(|c| c.item.as_str())
        .collect();
    for item in [
        "正文：行距",
        "1 级标题：段前分页",
        "第 2 节：页边距",
        "排版计划：需映射的样式已不再使用",
        "排版计划：按文字识别的段落已套用目标样式",
    ] {
        assert!(failed.contains(&item), "{item} 应不通过：{failed:?}");
    }
}

#[test]
fn formatting_with_plan_is_idempotent() {
    let (_, once, _) = run(&plan());
    let mut twice = once.clone();
    let rep = format::apply_with_plan(&mut twice, &spec(), &plan()).unwrap();
    assert!(
        rep.parts_changed.is_empty(),
        "第二次又改了：{:?}",
        rep.parts_changed
    );
    assert_eq!(rep.frozen_properties, 0);
}

#[test]
fn bad_plans_are_rejected() {
    assert!(Plan::from_json(r#"{"paragraph_rules":[{"pattern":"(","style":"caption"}]}"#).is_err());
    assert!(Plan::from_json(r#"{"protect_sections":[0]}"#).is_err());
    assert!(Plan::from_json(r#"{"unknown":1}"#).is_err());
    let odd = Plan::from_json(r#"{"style_map":{"p1":"no such style"}}"#).unwrap();
    let mut pkg = real_like();
    assert!(format::apply_with_plan(&mut pkg, &spec(), &odd).is_err());
    assert!(Spec::from_json(&SPEC.replace(r#""line_spacing_exact_pt": 20, "space_before_pt": 0, "space_after_pt": 0, "first_line_indent_chars": 2"#, r#""line_spacing_exact_pt": 20, "line_spacing": 1.5"#)).is_err());
}

#[test]
fn chinese_font_names_have_aliases() {
    assert!(
        same_font("宋体", "SimSun")
            && same_font("黑体", "simhei")
            && same_font("Times New Roman", "times new roman")
    );
    assert!(!same_font("宋体", "黑体"));
}

fn styled(para: &str, bytes: &[u8]) -> bool {
    let pkg = Package::read(bytes).unwrap();
    pkg.get_str("word/document.xml").unwrap().contains(para)
}

/// 没有标题样式、靠文字规则认标题的论文：生成的目录条目和标题同字，不照文字规则查
#[test]
fn rules_skip_the_generated_toc() {
    let mut body = String::new();
    for t in [
        "题目",
        "1 绪论",
        "正文一。",
        "1.1 背景",
        "正文二。",
        "2 方法",
        "正文三。",
    ] {
        body.push_str(&format!("<w:p><w:r><w:t>{t}</w:t></w:r></w:p>"));
    }
    let bytes = common::docx_of(&format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
    ));
    let doc = engine_word::Document::open(&bytes).unwrap();
    let spec = Spec::from_json(
        r#"{ "name": "目录", "headings": [ { "level": 1, "size_pt": 16 }, { "level": 2, "size_pt": 14 } ], "structure": { "toc": { "depth": 2 } } }"#,
    )
    .unwrap();
    let plan = |second: &str| {
        Plan::from_json(&format!(
            r#"{{ "paragraph_rules": [ {{ "pattern": "^\\d+ \\S+", "style": "heading 1" }}, {{ "pattern": "^\\d+\\.\\d+ \\S+", "style": "{second}" }} ],
              "layout": {{ "toc_at": {{ "paragraph": 2, "text": "1 绪论" }} }} }}"#
        ))
        .unwrap()
    };
    let out = format::run(&doc, &spec, &plan("heading 2")).unwrap();
    assert!(out.problems.is_empty(), "{:?}", out.problems);
    assert!(out.report.para_map.inserted(2));
    let bad: Vec<_> = out.checks.iter().filter(|c| !c.ok).collect();
    assert!(bad.is_empty(), "{bad:?}");
    // 正文里没套上的照样报
    let after = Package::read(&out.bytes.unwrap()).unwrap();
    let (_, checks) = verify::verify_all(doc.package(), &after, &spec, &plan("heading 1")).unwrap();
    assert!(
        checks.iter().any(|c| !c.ok && c.detail == "未套用 1 段"),
        "{checks:?}"
    );
}

/// 只有正文一个部件的最简文档（常规、Strict）：排版补上样式、设置部件，核对只放行这两件
#[test]
fn minimal_package_can_be_formatted() {
    let plain = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>第一段。</w:t></w:r></w:p><w:p><w:r><w:t>第二段。</w:t></w:r></w:p></w:body></w:document>"#;
    let strict = plain.replace(
        "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
        "http://purl.oclc.org/ooxml/wordprocessingml/main",
    );
    let simple = r#"{ "name": "简", "body": { "font_east_asia": "宋体", "size_pt": 12 } }"#;
    let page = r#"{ "name": "页", "page": { "paper": "A4", "margins_cm": { "top": 3, "bottom": 3, "left": 3 } } }"#;
    let full = r#"{ "name": "全", "page": { "margins_cm": { "top": 3 }, "mirror_margins": true }, "body": { "font_east_asia": "宋体", "size_pt": 12 }, "update_fields_on_open": true,
      "structure": { "header": { "single": { "center": "页眉" } }, "page_numbers": { "align": "center", "body_format": "decimal" } } }"#;
    let plan = Plan::from_json(
        r#"{ "layout": { "body_start": { "paragraph": 2, "text": "第二段。" } } }"#,
    )
    .unwrap();
    for source in [plain, strict.as_str()] {
        let doc = engine_word::Document::open(&common::docx_of(source)).unwrap();
        for (json, plan, settings) in [
            (simple, &Plan::default(), false),
            (page, &Plan::default(), false),
            (full, &plan, true),
        ] {
            let spec = Spec::from_json(json).unwrap();
            let out = format::run(&doc, &spec, plan).unwrap();
            assert!(out.problems.is_empty(), "{:?}", out.problems);
            assert_eq!(out.failed(), 0, "{:?}", out.checks);
            let bytes = out.bytes.unwrap();
            let after = Package::read(&bytes).unwrap();
            assert_eq!(after.get("word/settings.xml").is_some(), settings);
            assert!(after.get("word/styles.xml").is_some());
            assert!(styled("第一段。", &bytes));
            assert_eq!(styled(r#"w:right="1440""#, &bytes), json != simple);
            // 多出别的部件、关系不对的照样拦
            let mut extra = after.clone();
            extra.set("word/theme/x.xml", b"<x/>".to_vec());
            let mut rels = after.clone();
            rels.remove("word/_rels/document.xml.rels");
            for bad in [extra, rels] {
                let (problems, _) = verify::verify_all(doc.package(), &bad, &spec, plan).unwrap();
                assert!(!problems.is_empty());
            }
        }
    }
}
